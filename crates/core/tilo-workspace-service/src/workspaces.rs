//! Workspaces this server hosts.
//!
//! A shared workspace needs one authority that decides who is in it: it issues
//! invitations, admits the device that redeems one, changes roles and removes
//! members, and publishes each decision as signed workspace governance every
//! member verifies. Here that authority is the service. Its own device is the
//! workspace's host: it keeps the workspace's [`StatePeer`], publishes
//! governance as its own retained changes of the workspace, and hands the
//! member list to the service's admission after every decision, so a
//! member it admits can subscribe at once and a member it removes is cut off.
//!
//! Workspaces are administered as their own `tilo.workspace` governance actions,
//! and the service's own operations (creating, listing and entering workspaces)
//! as `tilo.host` actions (`actions`), or, from a page, over HTTPS: by devices
//! of the server's own user, and by other members as far as the workspace's
//! governance lets them (`authority`, one decision for every entry). Any device
//! redeems an invitation over the shared workspace-join protocol, and a page
//! over HTTPS, where someone the workspace lets invite then admits it.

pub mod actions;
#[cfg(feature = "apps")]
pub use actions::agents::FollowedAgents;
/// The servers keeping a workspace, as its owners read and choose them.
pub use actions::{ADD_SERVER, REMOVE_SERVER, SERVERS};
/// The invitation actions a member asks a workspace for, beside its `invite`.
pub use actions::{CANCEL_INVITATION, IF_ABSENT, INVITATIONS, signed_changes};
/// The route a workspace's record is addressed at, as this service's record reads take it: a
/// program answers with its app's route without naming the store's own crates.
pub use collab_types::DocumentRoute;
mod admissions;
mod admitting;
#[cfg(feature = "apps")]
mod agents_list;
pub mod app_files;
#[cfg(feature = "agents")]
mod applications;
// The grant a person gives with an approve of an asked record.
#[cfg(not(target_arch = "wasm32"))]
mod asked_grants;
// The asked calls that wait, kept in their workspaces' records across the host's restarts.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod asked_kept;
pub use asked_kept::NotAtRoot;
// The record of asked calls a site of another operator is placed for in a workspace it keeps.
#[cfg(not(target_arch = "wasm32"))]
pub mod asks_placed;
mod authored;
mod authority;
pub(crate) mod blocked;
mod branch;
mod once_grants;
pub use branch::{BranchContent, BranchFileKeys, Branched};
mod channel_governance;
mod collaboration;
mod content;
mod pushes;
pub use pushes::{HandedOn, content_of};
/// The records of the content a host stopped keeping, which its members read.
pub use refused::Refusal as ContentRefusalRecord;
pub use resources::KeptDocument;
mod creating;
mod default_apps;
pub use default_apps::{held_release, release_of_held};
pub use installed_apps::install_arguments;
mod delete;
#[cfg(any(test, feature = "test-support"))]
#[cfg(any(test, feature = "test-support"))]
pub mod fixtures;
mod machines;
mod mcp_server;
mod refused;
pub use machines::WorkspaceMachines;
mod names;
pub use names::PersonNames;
mod web_ui;
pub mod webhooks;
pub use web_ui::WebUi;
mod surfaces;
#[cfg(feature = "agents")]
pub use views::ViewReadPolicy;
#[cfg(feature = "agents")]
pub mod terminal;
#[cfg(all(test, feature = "agents"))]
mod terminal_tests;
pub use content::{ContentHeld, ContentKeeper, ContentRefusal, WholeDocuments, WorkspaceContent};
#[cfg(test)]
mod delegation_tests;
pub(crate) mod device_actions;
mod follow;
mod founding;
#[cfg(all(feature = "agents", not(target_arch = "wasm32")))]
mod offers;
pub mod providers;
mod removals;
mod replacing;
pub mod sync;
pub mod task_programs;
#[cfg(test)]
pub(crate) mod test_holds;
#[cfg(test)]
mod work_tests;
pub use follow::ResourceWrite;
#[cfg(test)]
mod device_rejoin_tests;
mod hibernation;
mod holding;
#[cfg(test)]
mod member_action_tests;
#[cfg(test)]
mod returning_person_tests;
pub(crate) use holding::{HostWorkspaceRequest, decode_hex, owner, work_takes};
mod links;
mod member;
mod own_group;
pub use member::describe;
pub use member::{AdmittedWrite, CONFINED_HOLDS_NONE, MemberDevice, MemberMaterial, holds_copies};
pub mod remake;
mod run_admission;
pub mod still_arriving;
pub use run_admission::{DelegatedRun, Refusal, SessionAdmission};
mod carried;
mod host_invitations;
mod hosts;
mod installed_apps;
use carried::Carried;
mod clock;
pub(crate) use clock::system_time;
mod listing;
pub use listing::Listed;
pub(crate) mod memberships;
/// The operator's kill switch, held while a host offers one.
pub mod mode;
mod own;
mod own_admissions;
mod ownership;
#[cfg(not(target_arch = "wasm32"))]
mod packaged_model;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use packaged_model::keep_surface;
#[cfg(not(target_arch = "wasm32"))]
pub use packaged_model::package_surface;
#[cfg(not(target_arch = "wasm32"))]
pub mod asking;
#[cfg(not(target_arch = "wasm32"))]
pub mod at_root;
mod change_log;
mod pages;
mod peer_parts;
mod reads;
mod writes;
#[cfg(not(target_arch = "wasm32"))]
mod writes_thread;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use writes_thread::WritesThread;
#[cfg(not(target_arch = "wasm32"))]
mod reads_threads;

thread_local! {
    /// This thread waits for no workspace's store ([`waits_for_no_store`]).
    static WAITS_FOR_NO_STORE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Mark the thread that calls this as one that waits for no workspace's store: one every app's
/// commands are answered on, as the app broker's. A read of a store a write holds is then made
/// on the reads threads while this thread answers other commands, rather than here behind the
/// write. Every other thread waits for the write itself, as it waits for any lock.
pub fn waits_for_no_store() {
    WAITS_FOR_NO_STORE.set(true);
}
#[cfg(not(target_arch = "wasm32"))]
use reads_threads::{CarriedRead, Reads, ReadsThreads};
// The workspace's one vault, Passwords' document, as this device holds it.
#[cfg(not(target_arch = "wasm32"))]
pub mod vault;
mod vault_entries;
// What a workspace keeps on the host beside its records, and who reaches it.
#[cfg(not(target_arch = "wasm32"))]
pub mod workspace_stores;
#[cfg(not(target_arch = "wasm32"))]
pub use workspace_stores::{Reach, Store};
// Whether the run a person's press started is still open where the call it made runs.
#[cfg(not(target_arch = "wasm32"))]
pub mod press_runs;
// The vault items a workspace's machine hands the programs it starts.
#[cfg(all(feature = "apps", not(target_arch = "wasm32")))]
pub mod app_invocations;
pub mod record_reads;
pub use record_reads::{DeviceJobReads, OtherDeviceReads, RecordReads};
mod personal;
pub use personal::{PresentDevices, on_presence_change, presence_changed, present_on};
mod weak;
pub use weak::WeakWorkspaces;
mod document_format;
mod record_authority;
pub(crate) mod record_workers;
mod resources;
#[cfg(all(feature = "apps", target_os = "linux"))]
pub use resources::{PAGE_MEMORY_BYTES, PageWindow, RetainedPage};
mod shared_store;
pub use resources::RecordFailure;
pub use resources::person_reading;
mod operation_status;
mod revocations;
mod wanted_keys;
pub use own::OwnWorkspaceOffer;
pub(crate) mod sealed_documents;
/// How a workspace service holds a workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Held {
    /// The service hosts it: it settles the workspace's changes itself.
    Hosts,
    /// A member copy of a workspace another device serves.
    MemberCopy,
}
pub use crate::documents::device_keys::{
    AskingBehind, DeviceKeyGroups, DeviceKeys, GroupKeys, GroupKeysAnswer, GroupKeysAnswerFuture,
    KeySink, KeysChangedFuture, KeysFuture, KeysNowFuture,
};
#[cfg(test)]
mod asked_kept_tests;
#[cfg(test)]
mod copy_now_tests;
#[cfg(test)]
mod creating_tests;
#[cfg(test)]
mod durability_tests;
#[cfg(test)]
mod kept_record_tests;
#[cfg(test)]
mod member_grants_tests;
pub mod membership;
#[cfg(test)]
mod naming_tests;
pub mod person_list;
pub mod person_workspace;
pub mod record_offers;
#[cfg(test)]
mod surfaces_tests;
/// The record kinds the system itself keeps, as one declaration: what judges each, what search
/// reads of it and how a row of it opens.
pub(crate) mod system_records;
// One record followed as it changes: what a part of the daemon reads without waiting.
#[cfg(not(target_arch = "wasm32"))]
mod followed_record;
#[cfg(not(target_arch = "wasm32"))]
pub use followed_record::{FollowedRecord, Saved};
// The person's region and formats and their zone: what a view rendered here for them shows
// dates in.
mod readings;
pub use readings::HeldCopy;
// The workspace's backup plans, and the devices that run them.
#[cfg(not(target_arch = "wasm32"))]
pub mod backups;
#[cfg(not(target_arch = "wasm32"))]
pub mod region;
#[cfg(test)]
mod region_tests;
// What a request names and what its caller is answered.
#[cfg(not(target_arch = "wasm32"))]
pub mod requests;
pub mod server_controls;
pub mod servers;
mod shares;
pub mod standing;
#[cfg(test)]
pub(crate) mod tests;
mod unattended;
#[cfg(feature = "agents")]
mod views;
mod wait_list;

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tilo_peer_state::store::{Appetite, Store as LinkStore};

use ed25519_dalek::SigningKey;
use serde::{Deserialize, Serialize};
use tilo_peer_state::replica::PeerGuard;

use tilo_peer_state::TransportOrigin;
use tilo_peer_state::direct::Replica;
use tilo_peer_state::{MemberListAccess, StatePeer};
use tilo_user_identity::{DeviceCert, RevocationList};
use tokio::sync::Mutex as AsyncMutex;
use web_time::SystemTime;

#[cfg(all(feature = "apps", not(target_arch = "wasm32")))]
pub use actions::ADD_MEMBER as ADD_MEMBER_ACTION;
pub(crate) use actions::{HostActionServer, ServiceWorkspaceActions};
pub(crate) use admissions::DEFAULT_MAX_PRE_ADMISSIONS;
pub use collaboration::{
    AddMemberRequest, CollaborationError, DeviceChange, GovernanceCompletion, MemberPlace,
    SignedAsk, Signing, signed_through,
};
pub use listing::EntryRefusal;
pub use pages::PreAdmitRequest;
#[cfg(feature = "apps")]
mod profile_memberships;
#[cfg(feature = "apps")]
pub use profile_memberships::ProfileMemberships;
use tilo_server_protocol::WorkspaceId;
pub use wait_list::{Mailbox, Secrets as WaitListSecrets, WaitListMail, WaitListed};

// The administration vocabulary (the actions' names and answers), under the
// daemon's historic paths.
pub use tilo_server_protocol::workspaces::{
    ActionInvitation, CREATE_WORKSPACE, CancelInvitationRequest, CreatedWorkspace, ENTER_WORKSPACE,
    EnteredWorkspace, HOST_ACTIONS_PROVIDER, HOST_WORKSPACE, HOST_WORKSPACES_RESOURCE,
    IssueInvitationRequest, IssuedInvitation, LIST_WORKSPACES, PendingInvitation, UNHOST_WORKSPACE,
    WorkspaceHosted, WorkspaceListing, WorkspaceSummary,
};

use crate::registry::WorkspaceRegistry;
use tilo_lock::{MutexRecover as _, RwLockRecover as _};

/// The record's version this build writes, and the one it reads: it keeps no
/// name of its own, the governance's being the one (see [`document_format`]).
const DOCUMENT_VERSION: u32 = 6;
/// How long members' writes the host took in may wait to be written
/// through to the workspace file. A hard stop loses at most these; replaying
/// what the server retains brings them back.
const KEEP_FOLLOWED: Duration = Duration::from_secs(1);

/// Everything a hosted workspace keeps across restarts: each decision's change appended to the
/// workspace's change log before it is carried or answered, and the whole written into the
/// workspace file as the log's compaction ([`document_format::StoredResource`]), the large parts
/// of `peer` files of their own ([`peer_parts`]).
#[derive(Clone, Debug, Serialize, Deserialize)]
struct WorkspaceDocumentEntry {
    version: u32,
    workspace: String,
    workspace_id: WorkspaceId,
    owner: DeviceCert,
    peer: Vec<peer_parts::PeerPart>,
    collaboration: collaboration::CollaborationState,
}

/// A workspace this server hosts.
pub struct HostedWorkspace {
    record: WorkspaceDocumentEntry,
    peer: Replica,
    /// When the workspace was made, ms since the epoch: the time of the first
    /// change its governance holds, read once as it opens. A listing says it,
    /// and a later change to the workspace does not move it.
    made_at_ms: Option<i64>,
    path: PathBuf,
    /// The files of `record.peer`'s large parts.
    parts: peer_parts::PeerParts,
    /// How far the change log holds the join receipts of `record.collaboration`.
    receipts: document_format::LoggedReceipts,
    /// The bytes of the last change of the record appended to the change log.
    #[cfg(test)]
    record_change: usize,
    /// The channel keys of the device this host runs on, asked for the
    /// records of this workspace: `None` when that device keeps no channel
    /// keys, and the workspace's records are then held in the clear.
    device: Option<DeviceKeys>,
    /// The owner's pre-admissions and notices.
    admissions: admissions::Admissions,
    /// The addresses people left at its entry without an invitation.
    wait_list: wait_list::WaitList,
    /// The invitations it honours, kept current for the card a page reads
    /// without taking its lock ([`readings::Invitations`]).
    invitations: readings::Invitations,
    /// Whom moderation removed, and when: the public entry keeps them out for
    /// the day, or until the workspace admits them again.
    removals: removals::Removals,
    /// Member writes to follow before compacting a sealed record history
    /// again, after a compaction failed: each attempt opens and merges the
    /// whole history.
    #[cfg_attr(
        not(feature = "device-keys"),
        allow(
            dead_code,
            reason = "sealed histories are followed only where they are read"
        )
    )]
    compaction_wait: usize,
    /// The checkpoint this host checked last of each sealed record, by app and record: the one
    /// it kept its check of, so a write after it does not check the same one again.
    #[cfg_attr(
        not(feature = "device-keys"),
        allow(
            dead_code,
            reason = "sealed histories are followed only where they are read"
        )
    )]
    checked_checkpoints: std::collections::BTreeMap<(String, String), [u8; 64]>,
    /// Members' writes the host took in that the workspace file lacks.
    unkept: bool,
    /// Whether writing them through is due already ([`Workspaces::keep_soon`]).
    keeping: bool,
    /// The channels of this workspace's records whose key holders this host
    /// is asking to admit it, by app and record: a burst of writes to a
    /// record the host holds no keys of yet asks once
    /// ([`Workspaces::join_soon`]).
    #[cfg(feature = "device-keys")]
    asking: std::collections::BTreeSet<(String, String)>,
    /// The groups, with their readers, whose keys this copy asked for because it took in a
    /// write sealed under them it could not open ([`HostedWorkspace::ask_to_read`]): asked once.
    asked_keys: std::collections::BTreeSet<(String, String)>,
    /// Where the workspace's own document stood when its file was last
    /// written, or it was opened. The workspace's link takes a member's change
    /// into the replica without the workspace's lock, so the replica moves past
    /// it between writes; a change taken in that no write holds yet is written
    /// with the next one ([`Workspaces::take_members_change`]).
    kept_heads: Option<Vec<automerge::ChangeHash>>,
    /// This host's own changes of the workspace's document, signed by its
    /// device, that the next settle carries to the workspace's devices
    /// ([`Workspaces::settle`]): only what this device wrote. A member's change
    /// reaches the others as its own device sent it, carried unchanged.
    unsent: Vec<neighbour_wire::NeighbourMsg>,
    /// The workspace's changes this host's copy took in that no link of its
    /// brought: a device's own signed admission, which the entry hands the
    /// host here. The next settle sends them to the devices on the host's
    /// link, as it sends the host's own changes: the devices sent them to the
    /// host, not to each other.
    arriving: Vec<Vec<u8>>,
    /// This host's sessions to the workspace's other holders
    /// ([`Workspaces::dial_holders`]).
    holders: holding::Holders,
    /// The holder that handed the workspace to this host, dialled whether or
    /// not the governance names its address yet.
    handed_by: Option<tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1>,
    /// For a member copy, the address of the device serving the workspace.
    member: Option<member::Member>,
    /// Serializes an invitation with automatic entry on this copy. Neither
    /// operation holds the workspace lock while waiting for the serving device.
    joining: Arc<tokio::sync::Mutex<()>>,
    /// For a member copy, how far each line of the frames its store keeps was taken into its
    /// resources ([`Workspaces::recall_member_resources`]): a recall takes in only what was kept
    /// after. A line stops at a frame that waits for keys, so the recall after them takes it in.
    recalled: Vec<tilo_peer_state::store::Cursor>,
    /// How far each line of the writes the store keeps was settled in this copy by a replay
    /// ([`Workspaces::replay`]): the next replay reads only what was kept after. A line stops at
    /// a write the copy does not hold for good yet (one waiting for keys or for its app's
    /// surface, or one let go), so the replay after what it waits for takes it in. Kept in
    /// memory: a start reads the whole history once anyway.
    replayed: Vec<tilo_peer_state::store::Cursor>,
    /// For a member copy, the frames it kept and could not take in yet, by line and number:
    /// sealed under keys this device does not hold, or under a genesis that lost
    /// ([`Workspaces::take_in_what_keys_open`] tries them again as its keys change). `None` until
    /// that first runs, reading the whole history the store keeps.
    unopened: Option<member::Unopened>,
    /// Wakes [`Workspaces::take_part_in_keys`] when a kept write arrives that this device's keys
    /// cannot open yet: the pass that takes such writes in runs again once they can.
    keys_wanted: Arc<tokio::sync::Notify>,
    /// Whether a take-in of the kept writes waits for the key service's pass to end
    /// ([`Workspaces::take_in_after_the_pass`]): one take-in reads every kept write, so however
    /// many writes met the pass, one waits.
    after_the_pass: bool,
    /// The workspace's resources, in the framework's store.
    resources: resources::Resources,
}

/// The generation of the base `peer`'s workspace document starts from: `0`
/// for one that never started over.
fn base_generation(peer: &StatePeer) -> u64 {
    peer.admitted_workspace()
        .map_or(0, tilo_peer_state::workspace::base::generation)
}

/// Keep exact admission evidence in this host's copy of the workspace. A
/// member of a workspace whose channels are sealed writes its records sealed,
/// and the host follows those writes into its copy: with exact evidence it
/// keeps each one as the record's ciphertext history and acknowledges it in
/// its next change of the workspace. Without it a sealed write only marks the
/// record encrypted, and every later change of the workspace (letting the
/// next person in among them) is refused as incomplete encryption state.
///
/// The copy also writes under the host's own actor
/// ([`tilo_peer_state::workspace_host_actor`]): a device hosting its own workspaces
/// never writes one workspace from two documents under one actor.
fn select_exact_admission(peer: &mut StatePeer) -> Result<(), String> {
    peer.write_as_workspace_host();
    peer.select_exact_admissions()
        .map_err(|error| format!("workspace exceeds exact admission bounds: {error}"))
}

/// The changes `candidate`, built from `replica`, holds beyond it: `device`'s own, as the
/// one frame its device signs and sends, and the other devices' changes this host's copy
/// took in past `replica` without a link bringing them — a device's own signed admission,
/// which the entry hands the host here, and which no other device hears unless this host
/// tells it.
fn changes_taken(
    replica: &StatePeer,
    candidate: &StatePeer,
    device: &[u8; 32],
) -> (Option<neighbour_wire::NeighbourMsg>, Vec<Vec<u8>>) {
    let actor = candidate.workspace_actor_for(device);
    let (mut own, mut theirs) = (Vec::new(), Vec::new());
    for bytes in candidate.workspace_changes_since(&replica.workspace_heads().unwrap_or_default()) {
        let of_device = automerge::Change::try_from(bytes.as_slice())
            .is_ok_and(|change| *change.actor_id() == actor);
        if of_device {
            own.push(bytes);
        } else {
            theirs.push(bytes);
        }
    }
    let own = (!own.is_empty()).then(|| neighbour_wire::NeighbourMsg::SyncResp {
        changes: own,
        workspace: candidate.workspace_id().to_owned(),
    });
    (own, theirs)
}

/// The people `peer`'s governance admits now.
fn member_roots(peer: &StatePeer, now: SystemTime) -> std::collections::BTreeSet<[u8; 32]> {
    peer.governance()
        .member_list_access(now)
        .map(|access| access.member_user_roots)
        .unwrap_or_default()
        .into_iter()
        .collect()
}

/// What the workspace record kept at `path` holds where its types' rules do not place it, and
/// how many members it has: read from its stored documents without opening it and without
/// writing anything, not even the files an open would make beside it ([`crate::readers_report`]).
/// `surfaces` are the app surfaces the kinds' readers are declared from.
///
/// # Errors
/// The record cannot be read, is of an older layout that opening would rewrite, or one of its
/// stored documents does not read.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn kept_report(
    path: &Path,
    surfaces: &[(String, tilo_actions::surface::Surface)],
) -> Result<(String, crate::readers_report::WorkspaceReport), String> {
    // A record or state of an older layout is brought up by opening it, which writes: a report
    // never writes, so it says what it found instead.
    let (stored, peer, older) = read_kept(path, &peer_parts::PeerParts::reading(path), false)?;
    if older {
        return Err(format!(
            "{}: a peer state of an older layout, which this build opens by writing it",
            path.display()
        ));
    }
    let (members, name) = workspace_summary(&peer, &stored.workspace);
    let resources = resources::Resources::reading(path, stored.workspace_id)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    let mut store = resources.store_mut();
    crate::readers_report::declare_surfaces(&mut store, surfaces);
    Ok((
        name,
        crate::readers_report::WorkspaceReport::of(&store, members),
    ))
}

#[derive(Clone, Copy)]
enum ReadMode {
    Open,
    Report,
    Preflight,
}

/// Check every hosted and member copy before startup can change any of them.
/// Protocols 77 and 78 wrote the same record and peer versions. Only verification
/// of the effective governance, including the change log, distinguishes them.
///
/// # Errors
/// A saved workspace cannot be read or its membership does not verify.
#[cfg(not(target_arch = "wasm32"))]
pub fn preflight_workspaces(dir: &Path) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    let entries = match std::fs::read_dir(dir) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        result => result?,
    };
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "workspace") {
            preflight_record(&path).map_err(|error| {
                Error::new(
                    ErrorKind::InvalidData,
                    format!(
                        "Cannot start Tilo. Saved workspace {} failed verification. \
                         All workspaces in this profile are offline, including compatible ones. \
                         Keep the entire profile intact. Do not open a mixed-version profile \
                         with an older build. {error}",
                        path.display()
                    ),
                )
            })?;
        }
    }
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn preflight_record(path: &Path) -> Result<(), String> {
    let parts = peer_parts::PeerParts::reading(path);
    let record = read_record(path, &parts, ReadMode::Preflight)?;
    let mut header = Vec::new();
    let mut remaining = record.peer.iter().peekable();
    while let Some(part) = remaining.next() {
        header.extend(parts.load(std::slice::from_ref(part))?);
        if StatePeer::preflight_membership(&header, &record.workspace, remaining.peek().is_none())?
        {
            return Ok(());
        }
    }
    Err("missing workspace governance".into())
}

fn read_record(
    path: &Path,
    parts: &peer_parts::PeerParts,
    mode: ReadMode,
) -> Result<WorkspaceDocumentEntry, String> {
    let at = |error: String| format!("{}: {error}", path.display());
    let bytes = std::fs::read(path).map_err(|error| at(error.to_string()))?;
    // What the change log beside the file follows it by.
    let file = (blake3::hash(&bytes), bytes.len() as u64);
    let (version, _) = postcard::take_from_bytes::<u32>(&bytes).map_err(|error| {
        at(format!(
            "a workspace record names its version first: {error}"
        ))
    })?;
    let stored = if matches!(mode, ReadMode::Preflight) && version == 5 {
        document_format::read_version_five(&bytes).map_err(at)?
    } else {
        let bytes = if matches!(mode, ReadMode::Open) {
            document_format::FORMAT
                .bring_up(path, bytes, version)
                .map_err(|error| error.to_string())?
        } else if version == DOCUMENT_VERSION {
            bytes
        } else {
            return Err(at(format!(
                "a workspace record of version {version}, which this build opens by writing it"
            )));
        };
        postcard::from_bytes(&bytes).map_err(|error| {
            at(format!(
                "{} version {version}: {error}",
                document_format::FORMAT.name
            ))
        })?
    };
    // Once the record names no receipts in the file beside it, nothing reads that file: an
    // opening removes what an earlier build left of it.
    if matches!(mode, ReadMode::Open) && stored.filed_receipts == 0 {
        let receipts = path.with_extension(document_format::RECEIPTS);
        if let Err(error) = std::fs::remove_file(&receipts)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(path = %receipts.display(), %error, "an earlier build's receipts file stays");
        }
    }
    let mut record = WorkspaceDocumentEntry::read(stored, path).map_err(at)?;
    let collaboration = &mut record.collaboration;
    parts
        .logged(file, &mut record.peer, &mut |change| {
            document_format::take_change(collaboration, change)
        })
        .map_err(|error| at(format!("workspace change log: {error}")))?;
    Ok(record)
}

/// The record kept at `path`, with the changes its log kept after the file was last written
/// whole, and the replica restored from the durable state its parts name, and whether that
/// state is of an older layout, which an opening writes again in this build's: what an opening
/// starts from, and what a report reads. The record names the workspace's owner, a fact of its membership that every holder
/// keeps as it was handed over: the device opening it only writes what this host changes, and is
/// never taken for the owner. A record of an older version loads through
/// [`document_format`]'s declaration when `bring_up` (the file left as it is), and is refused
/// otherwise.
fn read_kept(
    path: &Path,
    parts: &peer_parts::PeerParts,
    bring_up: bool,
) -> Result<(WorkspaceDocumentEntry, StatePeer, bool), String> {
    let mode = if bring_up {
        ReadMode::Open
    } else {
        ReadMode::Report
    };
    let record = read_record(path, parts, mode)?;
    let kept = parts
        .load(&record.peer)
        .map_err(|error| format!("{}: peer state parts: {error}", path.display()))?;
    let at = |error: String| format!("{}: {error}", path.display());
    let older = postcard::take_from_bytes::<u32>(&kept)
        .is_ok_and(|(version, _)| version < tilo_peer_state::DURABLE_VERSION);
    let peer = StatePeer::restore(
        &kept,
        &record.workspace,
        record.owner.clone(),
        vec![record.owner.clone()],
        RevocationList::new(),
        tilo_clock::wall(),
    )
    .map_err(|error| at(format!("peer state: {error}")))?;
    if !peer.has_governance() {
        return Err(at("restored workspace has no governance".into()));
    }
    Ok((record, peer, older))
}

/// The count of `peer`'s members that stand now, and the name its governance gives the
/// workspace, as [`kept_report`] reports them: what `peer`'s governance says, read under the
/// peer's lock. `workspace` names the workspace its record does.
#[cfg(not(target_arch = "wasm32"))]
fn workspace_summary(peer: &StatePeer, workspace: &str) -> (usize, String) {
    let governance = peer.governance();
    let members = governance
        .member_list(tilo_clock::wall())
        .map_or(0, |members| members.members.len());
    let name = governance
        .workspace_name()
        .unwrap_or_else(|| workspace.to_owned());
    (members, name)
}

impl HostedWorkspace {
    /// Whether this workspace's records are sealed channels its device holds the
    /// keys of: from the moment the device this host runs on takes part in
    /// the workspace's channels.
    fn seals(&self) -> bool {
        self.device.is_some()
    }
    fn open(path: PathBuf, device: Option<&DeviceKeys>) -> Result<Self, String> {
        let parts = peer_parts::PeerParts::open(&path)?;
        let log = parts.files().change_log();
        let opened = Self::opened(path, device, parts);
        if opened.is_err() {
            // This part never opened the workspace: its opening is given back, so a record that
            // does not read is left on disk exactly as it was.
            log.give_back_opening();
        }
        opened
    }

    fn opened(
        path: PathBuf,
        device: Option<&DeviceKeys>,
        mut parts: peer_parts::PeerParts,
    ) -> Result<Self, String> {
        let (mut record, mut peer, older) = read_kept(&path, &parts, true)?;
        // A member copy writes as its own device, as it did when it joined: only a workspace this
        // device serves writes under its host's actor, which the workspace lists as its host's.
        if member::member_of(&path)?.is_some() {
            peer.select_exact_admissions()
                .map_err(|error| format!("workspace exceeds exact admission bounds: {error}"))?;
        } else {
            select_exact_admission(&mut peer)?;
        }
        // The file and its log's changes are the state as it was kept: changes go on being
        // logged against the list they name, part for part, and the log keeps its changes until
        // the next whole write takes them in. Only a state of an older layout, or one a restore
        // holds split otherwise, is written whole again now, its parts before the file.
        parts.follow(&peer)?;
        let again = older || !parts.written(&mut record.peer);
        if again {
            record.peer = parts.stage(&peer)?;
        } else {
            // Parts an interrupted write left behind.
            parts.collect(&record.peer);
        }
        let mut workspace = Self::assemble(record, peer, path, parts, device)?;
        if again {
            workspace
                .write_whole()
                .map_err(|error| format!("workspace written again whole: {error}"))?;
        }
        Ok(workspace)
    }

    /// A workspace of `entry` and its replica `peer`, kept at `path` with
    /// its `parts`.
    fn assemble(
        entry: WorkspaceDocumentEntry,
        peer: StatePeer,
        path: PathBuf,
        parts: peer_parts::PeerParts,
        device: Option<&DeviceKeys>,
    ) -> Result<Self, String> {
        let kept_heads = peer.workspace_heads();
        let made_at_ms = peer.governance().made_at_ms();
        let invitations = readings::Invitations::default();
        let resources =
            resources::Resources::open_on(&path, entry.workspace_id, parts.files().change_log())
                .map_err(|error| format!("store: {error}"))?;
        let workspace = Self {
            admissions: admissions::Admissions::open(&path)
                .map_err(|error| format!("admissions: {error}"))?,
            wait_list: wait_list::WaitList::open(&path, invitations.clone())
                .map_err(|error| format!("wait list: {error}"))?,
            removals: removals::Removals::open(&path)
                .map_err(|error| format!("removals: {error}"))?,
            resources,
            receipts: document_format::LoggedReceipts::of(&entry.collaboration),
            #[cfg(test)]
            record_change: 0,
            record: entry,
            peer: Replica::new(peer),
            made_at_ms,
            parts,
            // Read before the path moves into the workspace.
            handed_by: holding::handed_by(&path),
            member: member::member_of(&path)?,
            joining: Arc::default(),
            recalled: Vec::new(),
            replayed: Vec::new(),
            unopened: None,
            keys_wanted: Arc::new(tokio::sync::Notify::new()),
            after_the_pass: false,
            path,
            device: device.cloned(),
            compaction_wait: 0,
            checked_checkpoints: std::collections::BTreeMap::new(),
            unkept: false,
            keeping: false,
            #[cfg(feature = "device-keys")]
            asking: std::collections::BTreeSet::new(),
            asked_keys: std::collections::BTreeSet::new(),
            kept_heads,
            unsent: Vec::new(),
            arriving: Vec::new(),
            holders: holding::Holders::default(),
            invitations,
        };
        workspace.publish_invitations();
        // Admission decides by the apps the workspace runs as its store holds them.
        let _read = workspace.read_apps();
        Ok(workspace)
    }

    /// Keep the record as it stands, its copy the replica as it stands ([`Self::keep_record`]).
    fn persist(&mut self) -> Result<(), String> {
        let shared = self.peer.shared();
        let peer = shared.lock();
        self.keep_record(&peer)
    }

    /// Keep the record as it stands, `peer` its copy: what changed since it was last kept, the
    /// copy and the join log, appended to the change log as one change, on disk before this
    /// answers. A change costs what it changed, not the workspace's size. A record whose copy
    /// the log cannot follow is written whole instead ([`Self::write_whole`]).
    fn keep_record(&mut self, peer: &StatePeer) -> Result<(), String> {
        let change = self.receipts.change(&self.record.collaboration)?;
        #[cfg(test)]
        {
            self.record_change = change.len();
        }
        match self.parts.log(peer, &mut self.record.peer, Some(&change)) {
            Ok(Some(change)) => {
                let kept = self.kept(change).finish();
                kept.inspect_err(|error| self.not_kept(error))?;
                self.publish_invitations();
                Ok(())
            }
            Ok(None) => Ok(()),
            Err(error) => {
                tracing::debug!(workspace = %self.workspace(), %error, "the record is written whole");
                self.record.peer = self.parts.stage(peer)?;
                self.write_whole()
            }
        }
    }

    /// Write the record whole into the workspace file, the parts it names before it: the
    /// change log's compaction, made where a workspace starts and where its log cannot follow.
    fn write_whole(&mut self) -> Result<(), String> {
        let write = self.file_write()?;
        if let Err(error) = self.parts.files().write(&write) {
            self.unsure();
            return Err(error);
        }
        self.parts.written(&mut self.record.peer);
        self.receipts = document_format::LoggedReceipts::of(&self.record.collaboration);
        self.publish_invitations();
        Ok(())
    }

    /// Keep what a page reads of this workspace's invitations current
    /// ([`readings::Invitations`]): the log's word on each invitation it
    /// keeps, and which of them someone redeemed.
    fn publish_invitations(&self) {
        let now = tilo_clock::unix_now_ns();
        let log = self.collaboration();
        let offered = log
            .invitations
            .iter()
            .map(|entry| (entry.issued.invite_id, entry.cancellation.is_some()))
            .collect();
        let redeemed = log
            .join_completions
            .iter()
            .map(|completion| completion.bootstrap.invite_id)
            .collect();
        // An owner invitation carries the owner's place: the member list shows its person by it.
        let owner_invitations = log
            .pending(now)
            .into_iter()
            .filter(|invitation| invitation.owner)
            .filter_map(|invitation| {
                invitation
                    .recipient_user_public_key
                    .map(|root| (root, invitation.invitee_name))
            })
            .collect();
        self.invitations.change(|issued| {
            issued.offered = offered;
            issued.redeemed = redeemed;
            issued.owner_invitations = owner_invitations;
        });
    }

    /// A change of the record may not have reached the change log: the next names every join
    /// receipt again.
    fn unsure(&mut self) {
        self.receipts.unsure();
    }

    /// The workspace file as the record stands, to write.
    fn file_write(&mut self) -> Result<peer_parts::FileWrite, String> {
        let record = document_format::StoredDocumentRef {
            version: DOCUMENT_VERSION,
            workspace: &self.record.workspace,
            workspace_id: self.record.workspace_id,
            owner: &self.record.owner,
            peer: &self.record.peer,
            collaboration: document_format::LogRef::of(&self.record.collaboration, 0),
            filed_receipts: 0,
        };
        let bytes = postcard::to_stdvec(&record).map_err(|error| error.to_string())?;
        Ok(self.parts.file_write(&self.path, bytes, &self.record.peer))
    }

    pub fn peer(&self) -> PeerGuard<'_> {
        self.peer.lock()
    }

    /// Change the workspace's own document in place as `change` does, and keep what it changed
    /// for the next settle to send ([`Workspaces::settle_staged`]): a change made straight in the
    /// copy, as a verdict on a write is, is otherwise on no link until the workspace changes
    /// again. The copy is held throughout, so what is kept is `change`'s alone.
    pub(super) fn change_sent<T>(&mut self, change: impl FnOnce(&mut StatePeer) -> T) -> T {
        let mut peer = self.peer.lock();
        let heads = peer.workspace_heads().unwrap_or_default();
        let answer = change(&mut peer);
        let changes = peer.workspace_changes_since(&heads);
        let workspace = peer.workspace_id().to_owned();
        drop(peer);
        if !changes.is_empty() {
            self.unsent
                .push(neighbour_wire::NeighbourMsg::SyncResp { changes, workspace });
        }
        answer
    }

    /// Whether `device` administers the workspace's applications: the device its
    /// governance names to make the compacted base
    /// ([`tilo_peer_state::PeerGovernance::base_maker`]), so every host
    /// agrees on one and the next of the owner's devices takes over when that
    /// one stops serving the workspace; the device it was made on while its
    /// governance names no such device.
    #[cfg(feature = "agents")]
    fn administers_applications(&self, device: &DeviceCert) -> bool {
        let hosting_device = self
            .peer()
            .governance()
            .base_maker()
            .unwrap_or(self.record.owner.device_public_key);
        hosting_device == device.device_public_key
    }

    fn workspace(&self) -> &str {
        &self.record.workspace
    }

    const fn workspace_id(&self) -> WorkspaceId {
        self.record.workspace_id
    }

    fn collaboration(&self) -> &collaboration::CollaborationState {
        &self.record.collaboration
    }

    /// The signed invitation the workspace issued `person` that is still
    /// redeemable at `now_ns`: the entry of a workspace that takes people by
    /// invitation hands that one back rather than minting one.
    fn invitation_for(&self, person: [u8; 32], now_ns: u64) -> Option<IssuedInvitation> {
        self.collaboration().invitation_for(person, now_ns)
    }

    /// Record `state` alone: challenges, invitations, receipts. The workspace's
    /// document is unchanged.
    fn commit_state(&mut self, state: collaboration::CollaborationState) -> Result<(), String> {
        let prior = std::mem::replace(&mut self.record.collaboration, state);
        if let Err(error) = self.persist() {
            self.record.collaboration = prior;
            return Err(error);
        }
        Ok(())
    }

    /// Make `change` to the workspace as its copy stands, and keep it as
    /// [`Self::keep`] does, the copy held from the build to the write: a
    /// member's write the workspace's link takes in meanwhile waits, rather
    /// than landing between the copy the change was made on and its write.
    /// Answers what `change` answers; nothing is kept when it changed nothing.
    fn change<T>(
        &mut self,
        key: &SigningKey,
        now: SystemTime,
        change: impl FnOnce(&StatePeer, &mut StatePeer) -> Result<(T, bool), String>,
        state: impl FnOnce(
            &WorkspaceDocumentEntry,
            &StatePeer,
        ) -> Result<collaboration::CollaborationState, String>,
    ) -> Result<T, String> {
        let shared = self.peer.shared();
        let mut replica = shared.lock();
        let mut candidate = replica.clone();
        let changed = change(&replica, &mut candidate).map_err(|error| {
            // Refused for giving someone else a place in a person's own workspace, as its copy
            // judged it: they read what to do instead.
            if candidate.refused_as_own() {
                collaboration::own_takes_no_one()
            } else {
                error
            }
        });
        let (answer, changed) = changed?;
        if changed {
            self.keep_held(&mut replica, candidate, (key, now), false, state)?;
        }
        drop(replica);
        Ok(answer)
    }

    /// Keep `candidate`, the workspace's copy with a change made to it, as
    /// the workspace: written with the collaboration state `state` derives
    /// from it, in one write before anything is answered. What this host's
    /// own device wrote in it the next settle carries; nothing else of it is
    /// sent from here.
    fn keep(
        &mut self,
        candidate: StatePeer,
        key: &SigningKey,
        now: SystemTime,
        state: impl FnOnce(
            &WorkspaceDocumentEntry,
            &StatePeer,
        ) -> Result<collaboration::CollaborationState, String>,
    ) -> Result<(), String> {
        let shared = self.peer.shared();
        let mut replica = shared.lock();
        self.keep_held(&mut replica, candidate, (key, now), false, state)
    }

    /// Start the workspace's history over from a base this host signs, as the device its
    /// governance names to make bases does once that is due, whichever device that is: a
    /// workspace handed over in whole carries its governance in one frame, and a history no base
    /// cut short (its maker gone quiet) outgrows it. Nothing changes when this host's device is
    /// of no one who administers the workspace's history.
    ///
    /// # Errors
    /// The base could not be built, signed or kept.
    pub(super) fn start_history_over(
        &mut self,
        key: &SigningKey,
        now: SystemTime,
    ) -> Result<(), String> {
        let shared = self.peer.shared();
        let mut replica = shared.lock();
        let candidate = replica.clone();
        let kept = self.keep_held(&mut replica, candidate, (key, now), true, |record, _| {
            Ok(record.collaboration.clone())
        });
        drop(replica);
        kept
    }

    /// Keep `candidate`, a change built from `replica`, which the caller
    /// holds: a member's write taken into the replica meanwhile waits, so it is
    /// neither lost to the change nor leaves the change unkeepable.
    ///
    /// When the workspace's history is due to start over
    /// ([`StatePeer::compaction_due`]) and this host's device is one of a
    /// person the member list names as its owner or an administrator, it
    /// starts it over from a base it signs ([`StatePeer::compact_workspace`]):
    /// the host acts through its own row, as any of their devices does. It
    /// starts it over now, whichever device the governance names, when
    /// `start_over`.
    fn keep_held(
        &mut self,
        replica: &mut PeerGuard<'_>,
        mut candidate: StatePeer,
        (key, now): (&SigningKey, SystemTime),
        start_over: bool,
        state: impl FnOnce(
            &WorkspaceDocumentEntry,
            &StatePeer,
        ) -> Result<collaboration::CollaborationState, String>,
    ) -> Result<(), String> {
        let device = key.verifying_key().to_bytes();
        // The owner changes only by a transfer the workspace's member list
        // replays; any other owner is another workspace.
        if candidate.workspace_id() != replica.workspace_id() || !candidate.keeps_owner_of(replica)
        {
            return Err("a workspace change cannot replace the workspace".into());
        }
        // A base an owner's or administrator's device made, taken in here: what
        // this host wrote against the history it replaced and the base does not
        // hold, it writes again on the base, as its own change.
        if base_generation(&candidate) > base_generation(replica) {
            candidate.carry_onto_base(replica, &device)?;
        }
        let arriving = !member_roots(&candidate, now).is_subset(&member_roots(replica, now));
        // A history starting from a base that names no maker is one no server takes in as it is
        // handed the workspace: any device of an administering person's starts it over from a
        // base it signs, whichever one the governance names to make bases.
        let restarts = candidate.base_names_no_maker() || start_over;
        let compacts = match self.compacts(&candidate, &device, restarts) {
            Some(cert) if restarts || candidate.compaction_due(arriving) => {
                candidate.compact_workspace(&cert, key, now)?
            }
            _ => false,
        };
        let (own, arriving) = changes_taken(replica, &candidate, &device);
        let own = if compacts {
            Some(candidate.workspace_message())
        } else {
            own
        };
        // Written with the replica's state let go and its writers' turn kept: a sync of the
        // disk can take seconds, and every read of the workspace, the broker's among them,
        // answers meanwhile from the state as it stood.
        replica.unlocked(|| {
            let collaboration = state(&self.record, &candidate)?;
            let prior = std::mem::replace(&mut self.record.collaboration, collaboration);
            let kept = self.keep_record(&candidate);
            if kept.is_err() {
                self.record.collaboration = prior;
            }
            kept
        })?;
        self.kept_heads = candidate.workspace_heads();
        **replica = candidate;
        self.unsent.extend(own);
        self.arriving.extend(arriving);
        // The workspace's governance, which every decision here about who may do what in it
        // reads, moved: whatever decides by it (the broker's admitted windows among them) checks
        // again, reading it once the caller lets go of the replica.
        #[cfg(feature = "device-keys")]
        tilo_identity::policy_change::announce();
        Ok(())
    }

    /// The certificate of `device`, this host's, when it starts `candidate`'s
    /// history over once that is due: the device's person is one the member
    /// list names to administer the workspace's history, and the device is the
    /// one its governance names to do it
    /// ([`tilo_peer_state::PeerGovernance::base_maker`]), so two devices do not
    /// each start it over; the device the workspace was made on while its
    /// governance names none. Any such device does when `any_device`.
    fn compacts(
        &self,
        candidate: &StatePeer,
        device: &[u8; 32],
        any_device: bool,
    ) -> Option<DeviceCert> {
        let maker = candidate
            .governance()
            .base_maker()
            .unwrap_or(self.record.owner.device_public_key);
        if maker != *device && !any_device {
            return None;
        }
        candidate
            .certificates()
            .into_iter()
            .find(|cert| cert.device_public_key == *device)
            .filter(|cert| candidate.administers_history(&cert.user_public_key))
    }

    /// The workspace's name: the one its governance records, which its
    /// founding wrote and every rename writes, wherever the rename was made.
    /// Every listing and every member's device reads this one name.
    fn name(&self) -> String {
        self.peer()
            .governance()
            .workspace_name()
            .unwrap_or_default()
    }

    /// The people the workspace's governance has, its owner among them, as
    /// [`Workspaces::people`] shows them.
    fn summary(&self) -> WorkspaceSummary {
        let list = self
            .peer()
            .governance()
            .member_list(tilo_clock::wall())
            .unwrap_or_default();
        WorkspaceSummary {
            workspace: self.record.workspace.clone(),
            workspace_id: self.record.workspace_id,
            name: self.name(),
            generation: self.peer().governance().generation(),
            members: list.members,
            devices: list.devices,
        }
    }

    /// This workspace as a listing names it: what it is called and which
    /// generation it stands at, without the people a summary answers, which
    /// a listing does not, and when it was made.
    fn listing(&self) -> WorkspaceListing {
        WorkspaceListing {
            workspace: self.record.workspace.clone(),
            workspace_id: self.record.workspace_id,
            name: self.name(),
            generation: self.peer().governance().generation(),
            role: None,
            labels: tilo_server_protocol::workspaces::WorkspaceLabels::new(),
            unattended: false,
            made_at_ms: self.made_at_ms,
        }
    }
}

/// Why a call waiting for a workspace to be held here never is: the part that served on this
/// service ended, and the part that starts next holds it.
fn stopped_before_held() -> String {
    "this device's workspace service stopped before it held that workspace; its next part holds \
     it"
    .to_owned()
}

/// The extension of the marker beside a workspace file this host released.
const RELEASED: &str = "released";

/// What the [`RELEASED`] marker holds when the workspace's hosts named this host no more as it let
/// it go: it was taken out, and only being added again has it keep the workspace.
const TAKEN_OUT: &[u8] = b"taken out";

/// What the workspace authority needs from the server hosting its workspaces.
#[derive(Clone)]
pub(crate) struct WorkspaceServices {
    pub(crate) workspaces: WorkspaceRegistry,
    pub(crate) access: crate::service::MemberListAccessWriter,
    pub(crate) endpoint: iroh::Endpoint,
    pub(crate) cert: DeviceCert,
    pub(crate) key: SigningKey,
    pub(crate) revocations: Arc<std::sync::RwLock<RevocationList>>,
    /// Pre-admissions each workspace keeps, spent ones included.
    pub(crate) max_pre_admissions: usize,
    /// The live handshake trust policy, which an admission is decided with
    /// ([`crate::workspace_access::decide_in`]), and whom the host's own operations answer.
    pub(crate) trust_policy: Arc<std::sync::RwLock<crate::policy::TrustPolicy>>,
    /// The devices and people this host's operator blocks, as the record of
    /// their own workspace says ([`blocked`]): refused on every protocol here.
    pub(crate) blocked: Arc<std::sync::RwLock<blocked::BlockedKeys>>,
    /// The devices this server certified and placed itself, for the windows in its workspaces'
    /// machines ([`crate::environment`]): none of them is a device of a person's own.
    pub(crate) environments: crate::environment::EnvironmentRegistry,
    /// The work this device takes: it serves a workspace placed on it only when the setting
    /// takes the placing person's work. Its person changes it while the device runs
    /// ([`Workspaces::take_work`]).
    pub(crate) work: Arc<std::sync::RwLock<tilo_server_protocol::WorkSetting>>,
    /// Held while a changed work setting is taken ([`Workspaces::take_work`]), so each change
    /// is taken in turn, as the setting stands when its turn comes.
    pub(crate) work_turn: Arc<tokio::sync::Mutex<()>>,
    /// The relays this device holds back until something needs it reachable.
    pub(crate) reachability: tilo_endpoint_reachability::Reachability,
    /// Whether the endpoint had named where it is reached when the service opened, or names it
    /// only later ([`crate::service::ServiceConfig::reaching`]).
    pub(crate) reaching: tilo_endpoint_reachability::Reaching,
    /// What this keeper says of itself among the holders of the workspaces it serves, which
    /// its signed address carries.
    pub(crate) holder: Arc<std::sync::RwLock<HolderClaim>>,
    /// The channel service of the device this host runs on, when the
    /// embedder runs one: the host seals and opens the records of the
    /// workspaces it hosts with its keys and admits nobody.
    pub(crate) channels: Option<DeviceKeyGroups>,
    /// The device this embedder's member copies act as, when it keeps any:
    /// what the copies kept from an earlier run sync as, from the open on.
    pub(crate) member: Option<Arc<member::MemberDevice>>,
    /// The registries a workspace made here starts with
    /// ([`crate::service::ServiceConfig::founding_registries`]).
    pub(crate) founding_registries: crate::service::RegistriesFile,
    /// The app surfaces this device knows, which its workspaces' stores judge resource writes
    /// by ([`crate::service::ServiceConfig::surfaces`]).
    pub(crate) surfaces: Arc<collab_types::app_surface::Surfaces>,
    /// The apps this host serves, when its embedder serves any: what its
    /// devices reach on its action service ([`crate::app_serving::Served`]).
    pub(crate) apps: Option<Arc<dyn crate::app_serving::AppActionServer>>,
    /// The tokens this host's fetch proxy takes, which the host mints for a
    /// page that asks it ([`tilo_server_protocol::workspaces::FETCH_GRANT`]).
    pub(crate) fetch_grants: Arc<crate::fetch_grants::Grants>,
    /// The release this device installs an app at, in a workspace that runs no version of it
    /// before its program connects ([`crate::service::ServiceConfig::app_releases`]).
    #[cfg(all(feature = "apps", not(target_arch = "wasm32")))]
    pub(crate) app_releases: fn(&str) -> Option<tilo_peer_state::workspace_membership::AppRelease>,
}

impl WorkspaceServices {
    /// What this keeper says of itself among a workspace's holders.
    pub(crate) fn holder(&self) -> HolderClaim {
        self.holder.read_recover().clone()
    }

    /// The key this device's endpoint is keyed by, which its device actions sign as, and the
    /// certificate of that key: the device's own, whose one key signs the records it writes,
    /// serves its links and answers its content.
    pub(crate) fn endpoint_identity(
        &self,
    ) -> (Arc<dyn collab_types::signer::DeviceSigner>, DeviceCert) {
        (Arc::new(self.key.clone()), self.cert.clone())
    }
}

/// Who reads a resource this device publishes of its own ([`Workspaces::publish_own`]), beside
/// this device's own person acting as themselves on it, who always does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnReaders {
    /// Nobody else: what stands on this computer alone, as where its folders stand.
    ThisDevice,
    /// Whoever the person's own workspace lets read its records, by its own read rules: what
    /// the person reads anywhere they are, as the styles the device's packages offer, read by a
    /// page of theirs, a member's view and an agent alike.
    Workspace,
    /// The policy decision at each record's own node: the workspace's owner reads as their own
    /// record (`OwnRecord`), and anyone else only by a member grant naming them there. What a
    /// device's own settings follow: its person reads them from any of their devices, and
    /// whoever they granted a setting reads that setting in their own workspace.
    OwnRecords,
}

/// Starts an app (its id) with no window on a record of a workspace (`app`, `workspace`,
/// `record`), answering why should it end before it took a call. A start that runs may answer
/// `Ok` or nothing at all: whoever waits on the record looks for the process that holds it.
pub type AppStarts = Arc<
    dyn Fn(
            &str,
            &str,
            &str,
        )
            -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send>>
        + Send
        + Sync,
>;

/// The workspaces this server hosts.
#[derive(Clone)]
pub struct Workspaces {
    inner: Arc<WorkspacesInner>,
}

#[cfg(feature = "files")]
/// A write a store refused for the record's own history, and what it refused: the heads its
/// change built on and whether it was a founding of its own. A word about a change the tree no
/// longer holds, or about a founding it does not stand on, is the old tree's.
#[derive(Clone, Debug)]
pub(crate) struct RefusedWrite {
    /// Why the store refused it, in its words.
    pub why: String,
    /// The founding its changes carry of their own, when they carry one.
    pub founding: Option<[u8; 32]>,
}

#[cfg(any(test, feature = "files"))]
/// The founding a batch of changes carries of its own, when it carries one: a Genesis change
/// after the first, which is the one every copy derives. It is the change that says a word
/// about a record's history is about the tree the record left.
pub(crate) fn stray_founding(changes: &[automerge::Change]) -> Option<[u8; 32]> {
    stray_founding_of(changes.iter())
}

#[cfg(feature = "files")]
/// [`stray_founding`] of the content writes of `writes` that the record `record` holds: a batch
/// may carry several records, each founded with the one every copy derives, and only its own
/// changes say what the word is about.
fn stray_founding_of_writes(
    writes: &[tilo_resource_store::Written],
    record: &str,
) -> Option<[u8; 32]> {
    stray_founding_of(writes.iter().filter_map(|write| {
        let (_, id) = collab_types::touch::content_resource(&write.doc)?;
        (id == record).then_some(&write.change)
    }))
}

#[cfg(any(test, feature = "files"))]
fn stray_founding_of<'a>(
    mut changes: impl Iterator<Item = &'a automerge::Change>,
) -> Option<[u8; 32]> {
    let genesis = tilo_actions::FrameworkChange::Genesis.change_message();
    // A founding of the record's own has changes before it; the one every copy derives has none.
    // The batch may start at either: a member joining a workspace that holds the record already
    // is sent only the changes after the heads its workspace has.
    changes
        .find(|change| change.message() == Some(genesis.as_str()) && !change.deps().is_empty())
        .map(|change| change.hash().0)
}

#[cfg(feature = "files")]
/// The note a folder reads of `writes`, a batch the store refused for the record `record`'s own
/// history, in `why`: the founding its changes carry, when one of them is its own.
pub(crate) fn refused_write(
    writes: &[tilo_resource_store::Written],
    record: &str,
    why: String,
) -> RefusedWrite {
    RefusedWrite {
        why,
        founding: stray_founding_of_writes(writes, record),
    }
}

#[cfg(feature = "files")]
/// The content records `writes` carry, each once: a batch may found or change several.
pub(crate) fn content_records(
    writes: &[tilo_resource_store::Written],
) -> std::collections::BTreeSet<String> {
    writes
        .iter()
        .filter_map(|write| collab_types::touch::content_resource(&write.doc))
        .map(|(_, record)| record)
        .collect()
}

/// What a keeper says of itself among the holders of the workspaces it serves.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct HolderClaim {
    /// What it calls itself: its server's name from its person's admin workspace, or its site's
    /// name. Empty for its device's own label.
    pub(crate) label: String,
    /// Whether the machine under it is rented from a cloud provider, whose operator can read
    /// what it holds.
    pub(crate) cloud: bool,
    /// The web origin its site answers at, when it serves one.
    pub(crate) origin: Option<String>,
}

/// The resources this device publishes of its own, by the app they are read at, each with the
/// readers that may see it.
type OwnReadings = std::sync::RwLock<
    std::collections::BTreeMap<
        &'static str,
        (OwnReaders, Arc<dyn tilo_actions::remote::ResourceReads>),
    >,
>;

/// How a hand-on of what this device keeps ended, once it did ([`Workspaces::hand_on_before_leaving`]).
type HandOnEnded = tokio::sync::watch::Receiver<Option<Result<(), String>>>;

/// The pieces of rounds of frames devices handing workspaces over sent so far, by the device and
/// the workspace: the round they belong to, and its bytes.
type FramesArriving = HashMap<([u8; 32], String), (String, Vec<u8>)>;

/// Where a served workspace's follower is asked to answer once it took in what its link told it.
type Follower = tokio::sync::mpsc::UnboundedSender<tokio::sync::oneshot::Sender<()>>;

/// [`WorkspacesInner::entries_answered`]'s map.
type EntriesAnswered = HashMap<(String, [u8; 32], [u8; 32]), (DeviceCert, u64)>;

struct WorkspacesInner {
    /// What a crate built on these workspaces keeps beside them while they live, one value of
    /// each type ([`Workspaces::kept`]).
    kept: std::sync::Mutex<HashMap<std::any::TypeId, Arc<dyn std::any::Any + Send + Sync>>>,
    /// What hears of each device revoked here, by its person's and its own key
    /// ([`Workspaces::on_device_revoked`]).
    revoked: std::sync::RwLock<Vec<DeviceRevoked>>,
    /// What ends its share of the calls of callers that may act no more
    /// ([`Workspaces::on_callers_ended`]).
    callers_ended: std::sync::RwLock<Vec<CallersEnded>>,
    host: WorkspaceServices,
    /// The registries a workspace made here starts with
    /// ([`crate::service::ServiceConfig::founding_registries`]).
    founding_registries: crate::service::RegistriesFile,
    /// Where the workspaces' live resources are shown, once the session asks for them
    /// ([`Workspaces::show_live`]).
    live: std::sync::OnceLock<crate::live::LiveRows>,
    /// The sealed history of every workspace hosted here, which their
    /// member devices catch up from over the direct link.
    store: Arc<tilo_peer_state::store::Store>,
    /// The direct links of the workspaces hosted here, one per workspace,
    /// answering a device's dial by the workspace it names.
    direct: tilo_peer_state::direct::Serving,
    /// The devices each workspace's link admitted, by workspace: what
    /// [`Workspaces::watch_link_access`] re-checks when what admission reads
    /// changes.
    link_remotes: std::sync::Mutex<
        std::collections::BTreeMap<WorkspaceId, std::collections::BTreeSet<[u8; 32]>>,
    >,
    /// The links whose device signs its own row onto the workspace's member
    /// list before it is a member device's, by workspace and device
    /// ([`tilo_peer_state::direct::LinkScope::lists_itself`]).
    listing_themselves: std::sync::Mutex<std::collections::BTreeSet<(WorkspaceId, [u8; 32])>>,
    /// The entries this host answered that their device may sign its own admission, by
    /// workspace, device and the entry's request id: the certificate the entry was asked with,
    /// and until when the join service gives that device the member list for it
    /// ([`Workspaces::entry_answer_stands`]).
    entries_answered: std::sync::Mutex<EntriesAnswered>,
    /// What hears a device whose frames this build does not take in for a reason the person is
    /// told of ([`Workspaces::observing_versions`]).
    versions:
        std::sync::Arc<std::sync::Mutex<Vec<std::sync::Arc<tilo_peer_state::direct::Versions>>>>,
    /// The agent sessions this device serves, present on it while each connection lasts.
    agent_sessions: personal::AgentSessions,
    /// What the workspaces kept here hold, read and written in process.
    records: crate::workspace_documents::WorkspaceDocuments,
    /// The apps this host serves, when its embedder serves any: what a request
    /// handed to another device is reported to ([`crate::app_serving::Hand`]).
    /// The app server the embedder handed these workspaces: it reaches the device's apps, which
    /// reach back here, so it is let go of as the part that filled it ends.
    applications: std::sync::RwLock<Option<Arc<dyn crate::app_serving::AppActionServer>>>,
    /// The member copies this device holds ([`member`]).
    member: member::Members,
    /// The runs admitted to this service's workspaces, whose calls are
    /// checked against the material each was admitted under
    /// ([`run_admission`]).
    executions: Arc<run_admission::ExecutionPins>,
    /// What devices handing a workspace over sent of a round of its frames so far
    /// ([`Workspaces::take_frames_from`]), by the device and the upload it named.
    frames_arriving: std::sync::Mutex<FramesArriving>,
    /// What this device still waits for, and from which device ([`still_arriving`]).
    arrivals: still_arriving::Arrivals,
    remakes: remake::Remakes,
    /// What each served workspace's follower answers once it took in every frame its link told
    /// it before the ask ([`Workspaces::followed`]), by the workspace.
    followers: std::sync::Mutex<HashMap<String, Follower>>,
    /// What each member copy's reader answers once it took in every frame its link told it
    /// before the ask ([`Workspaces::member_caught_up`]), by the workspace.
    member_followers: std::sync::Mutex<HashMap<String, Follower>>,
    /// Whether each member copy is caught up, as [`Workspaces::member_caught_up`] says it, by the
    /// workspace: one watch every reader of it shares, kept while its link lasts.
    member_caught: std::sync::Mutex<HashMap<String, tokio::sync::watch::Sender<bool>>>,
    /// Whether this service takes no handed frames in, as a build before the hand-over carried
    /// them does not ([`Workspaces::take_no_frames`]).
    #[cfg(any(test, feature = "test-support"))]
    takes_no_frames: std::sync::atomic::AtomicBool,
    /// Whether this service never finishes handing a workspace on ([`Workspaces::hold_hand_on`]).
    #[cfg(any(test, feature = "test-support"))]
    holds_hand_on: std::sync::atomic::AtomicBool,
    /// How many bytes one ask carrying a workspace's frames to another host holds, when a test
    /// sets it ([`Workspaces::send_frames_in_pieces_of`]); `0` keeps the build's own.
    #[cfg(any(test, feature = "test-support"))]
    frame_piece_bytes: std::sync::atomic::AtomicUsize,
    /// Whether this server is about to restart and hands its work to the
    /// other holders: it takes and renews no lease ([`Workspaces::drain`]).
    draining: std::sync::atomic::AtomicBool,
    /// How many passes this host made over its person's list ([`servers::keeping::keep_listed`]),
    /// for the test that a burst of writes is read by a pass per pass it spans, not one each: a
    /// count of the process's passes would take in the passes of every other test's host.
    #[cfg(test)]
    list_passes: std::sync::atomic::AtomicU64,
    /// Whether the part that served on this service has ended: every copy of it a task still
    /// holds builds, numbers and keeps no change any more, and the part that starts next opens
    /// these stores as the device's one writer ([`Workspaces::stop`]).
    stopped: std::sync::atomic::AtomicBool,
    /// Moves when [`Self::stopped`] becomes true, so a write waiting on the workspaces ends
    /// rather than wait for a part that is gone ([`Workspaces::stops_changed`]).
    stops: tokio::sync::watch::Sender<bool>,
    /// Moves whenever a workspace is taken into the held workspaces here: what a call waiting for
    /// one to be held hears, instead of looking again ([`Workspaces::workspace_kept`]).
    kept_workspaces: tokio::sync::watch::Sender<u64>,
    /// The mode the host runs under, when its operator offers a kill switch: what its entry
    /// admits follows it ([`Workspaces::hold_mode`]).
    mode: std::sync::RwLock<Option<Arc<mode::HostMode>>>,
    dir: PathBuf,
    /// The workspaces hosted here, each under its id spelled out: the one
    /// id a workspace has, which its channels carry too ([`Workspaces::held`]).
    workspaces: Arc<device_actions::WorkspacesMap>,
    /// Cold workspaces evicted from RAM to disk, retaining only a compact
    /// routing stub + metadata summary until woken on demand.
    hibernated: hibernation::HibernatedMap,
    /// Coalesces concurrent wake requests for the same hibernated workspace.
    waking: hibernation::WakingSlots,
    /// Per-workspace background task abort handles (follower, content, push,
    /// surface tasks) aborted on hibernation or teardown.
    workspace_tasks: hibernation::WorkspaceTasks,
    /// The app releases whose roots this device confirmed, so a bring-over opens each release's
    /// record once.
    roots_confirmed: std::sync::Mutex<std::collections::BTreeSet<installed_apps::RootedRelease>>,
    #[cfg(feature = "files")]
    /// The records whose store refused their own history, by workspace and record, with the
    /// words it refused them in: a founding that is not the one their kind and id derive,
    /// which no later write of them passes until they are written again. Held with this
    /// device's copy, which met the refusal; a write that lands lets it go.
    refused_for_good: std::sync::Mutex<std::collections::BTreeMap<(String, String), RefusedWrite>>,
    /// What each hosted workspace is read through without its lock
    /// ([`Workspaces::reading`]).
    readings: readings::Readings,
    /// The grants given once a call admitted here spent and that are not yet taken back
    /// ([`Workspaces::spend_once`]).
    once_claims: once_grants::OnceClaims,
    /// What this device opened of the sealed resources its own roles read
    /// ([`Workspaces::own_read`]).
    own_opened: reads::OwnOpened,
    /// The language runtime the daemon's program mounted, where it mounted one
    /// ([`Workspaces::provide_tilolang`]): what reads and changes the records of the tilolang
    /// apps built into the build.
    #[cfg(not(target_arch = "wasm32"))]
    tilolang: std::sync::OnceLock<crate::tl_records::Tilolang>,
    /// Who reads a record served with no window open ([`Workspaces::decide_record_reads_by`]).
    #[cfg(feature = "content")]
    record_reads: std::sync::OnceLock<tilo_workspace_search::MayRead>,
    /// How this host starts an app with no window on one of its records, where its program can
    /// ([`Workspaces::start_apps_with`]): what runs an action on a record no app process holds.
    app_starts: std::sync::OnceLock<AppStarts>,
    /// The action service the workspaces answer their members' devices on, as this
    /// host's own device ([`device_actions`]).
    action_service: tilo_peer_state::actions::ActionService,
    /// The work this host runs for its workspaces' devices: none until an
    /// embedder says what content it keeps ([`Workspaces::run_jobs`]).
    jobs: Arc<device_actions::DeviceWork>,
    /// The runtime an embedder's own writes of a record are carried by: the service's writes
    /// thread ([`crate::service::WorkspaceService::writes_runtime`]), whose thread nothing else
    /// uses, so a write that waits on the key service or a link never waits on the thread that
    /// asked for it — nor on the reactor a record's read was made on. `None` when the embedder
    /// named none, in which case the service's own writes thread serves
    /// ([`WorkspacesInner::own_writes`]).
    ///
    /// The thread is kept, not only its runtime: a copy of these workspaces outlives the service
    /// that named it, and a write made through the copy is still one that thread has to run.
    #[cfg(not(target_arch = "wasm32"))]
    record_writes: std::sync::OnceLock<Option<std::sync::Arc<WritesThread>>>,
    /// [`WorkspacesInner::record_writes`] where this device keeps no thread of its own: the
    /// runtime is all it has.
    #[cfg(target_arch = "wasm32")]
    record_writes: std::sync::OnceLock<Option<tokio::runtime::Handle>>,
    /// The writes thread this host starts for itself when its embedder names no runtime for its
    /// writes: a host that keeps workspaces without a [`crate::service::WorkspaceService`], as a
    /// device's daemon does. A record's write is made on a thread nothing else uses, never on the
    /// one that asked, whose thread may be one that something else waits on.
    #[cfg(not(target_arch = "wasm32"))]
    own_writes: std::sync::OnceLock<Option<WritesThread>>,
    /// The threads the reads of a store that take its lock are carried on ([`ReadsThreads`]),
    /// started with the first: never the thread that asked, which may be one every app's commands
    /// wait on.
    #[cfg(not(target_arch = "wasm32"))]
    reads: std::sync::OnceLock<Option<ReadsThreads>>,
    /// Who waits for whom while workspaces are created ([`Creating`]).
    creating: creating::Creating,
    /// The workspace UUID after each settled governance decision.
    changes: tokio::sync::broadcast::Sender<String>,
    /// The servers being handed a workspace now, by workspace and device: named among those
    /// keeping it, but not yet saying they keep all of it ([`Workspaces::handing_to`]).
    handing: std::sync::Mutex<std::collections::BTreeSet<(String, [u8; 32])>>,
    /// The hand-ons of what this device keeps, started as an owner takes it
    /// out of a workspace, by workspace: how each ended, once it did
    /// ([`Workspaces::hand_on_before_leaving`]).
    handing_on: std::sync::Mutex<std::collections::HashMap<String, HandOnEnded>>,
    /// The servers being taken out of a workspace now, by workspace and device, each waiting
    /// for the server to hand what it keeps on ([`Workspaces::remove_server`]).
    removing: std::sync::Mutex<std::collections::HashMap<(String, [u8; 32]), hosts::Removing>>,
    /// Each workspace deleted here, and its server workspace
    /// ([`Workspaces::deletions`]).
    deletions: tokio::sync::broadcast::Sender<(String, WorkspaceId)>,
    /// Each branch made here ([`Workspaces::branches`]).
    branches: tokio::sync::broadcast::Sender<Branched>,
    /// What copies a source's content into a branch of it
    /// ([`Workspaces::branch_content`]).
    branch_content: std::sync::RwLock<Option<Arc<dyn BranchContent>>>,
    /// Where calls that wait for a person's yes are kept as their asked records
    /// ([`Workspaces::asked_store`]).
    asked_records: std::sync::OnceLock<Arc<dyn tilo_actions::remote::asked::AskedRecords>>,
    /// Where calls other devices bring this one's providers wait for a person's yes, kept in
    /// the same store ([`Workspaces::device_call_records`]).
    asked_device_calls: std::sync::OnceLock<Arc<dyn tilo_actions::remote::asked::AskedRecords>>,
    /// What the records this host's dispatch writes its asked calls through are wrapped in, once
    /// a crate built on these workspaces says ([`Workspaces::wrap_asked_records`]).
    asked_wrap: std::sync::OnceLock<asking::AskedWrap>,
    /// The store those records are kept in, which admits a person's answer to one.
    asked_store: std::sync::OnceLock<Arc<tilo_remote_actions::asked::AskedStore>>,
    /// The presses of people's in their apps' windows that calls were admitted on, each call once.
    #[cfg(not(target_arch = "wasm32"))]
    presses_spent: workspace_stores::PressesSpent,
    /// The runs of the presses whose calls this device's broker delivered, while it serves them.
    #[cfg(not(target_arch = "wasm32"))]
    press_runs: press_runs::Served,
    /// This host's dispatch, as that store hands it back the calls it keeps.
    asked_dispatch: std::sync::OnceLock<Arc<dyn tilo_actions::remote::asked::AskedDispatch>>,
    /// What runs here the calls kept for a device that keeps the person's root, once this host
    /// keeps it ([`Workspaces::serve_at_root`], [`Workspaces::runs_at_root`]).
    #[cfg(not(target_arch = "wasm32"))]
    at_root: std::sync::OnceLock<at_root::HeldAtRoot>,
    /// The record of asked calls this site is placed for in each workspace it keeps for another
    /// operator's person ([`asks_placed`]).
    #[cfg(not(target_arch = "wasm32"))]
    asks_placed: asks_placed::AsksPlaced,
    /// The calls this host kept for a device that keeps the person's root whose record could
    /// not be written, each ended with why, until whoever follows them reads that
    /// ([`asked_kept`]).
    #[cfg(not(target_arch = "wasm32"))]
    unkept_asks: std::sync::Mutex<Vec<tilo_actions::remote::asked::KeptAsk>>,
    /// The calls this device kept for a device that keeps its person's root and waits on itself
    /// ([`Workspaces::ask_at_root`]): their records are its own to read and forget.
    awaited_at_root: std::sync::Mutex<std::collections::HashSet<tilo_actions::InvocationId>>,
    /// What runs the workspaces' Linux machines, as a branch takes its
    /// source's and a deletion takes the workspace's ([`Workspaces::machines`]).
    machines: std::sync::RwLock<Option<Arc<dyn WorkspaceMachines>>>,
    /// The resources this device publishes of its own, by the app they are read at
    /// ([`Workspaces::publish_own`]).
    own_readings: OwnReadings,
    /// Where the name each person gave themselves is kept ([`Workspaces::person_names`]).
    person_names: std::sync::RwLock<Option<Arc<dyn PersonNames>>>,
    /// What starts and stops this device's own web UI
    /// ([`Workspaces::serve_web_with`]).
    web_ui: std::sync::RwLock<Option<Arc<dyn WebUi>>>,
    /// Each record write of a member the host's copy took in.
    document_writes: tokio::sync::broadcast::Sender<ResourceWrite>,
    /// How the retire this device's store carried out for each workspace and app ended, until
    /// the app asks again ([`Workspaces::carry_out_retire`]). An app asks for its retired fields
    /// again on each frame until they are dropped, and the store answers that they are not yet
    /// and does the work behind the answer, so the app's store command never waits on a key pass
    /// or on the route to the device serving the workspace.
    #[cfg(feature = "apps")]
    retiring: std::sync::Mutex<std::collections::BTreeMap<(String, String), Retiring>>,
    /// The workspaces the person's list shows here that this device could not take in yet
    /// ([`Workspaces::not_here`]).
    not_here: tokio::sync::watch::Sender<Vec<servers::keeping::NotHere>>,
    /// How many writes each workspace's list of its agents has begun, by workspace: moved
    /// before the write lands, so a list read before it is known to be behind
    /// ([`Workspaces::agents_written`]).
    agents_written: std::sync::Mutex<std::collections::HashMap<String, u64>>,
    /// The agents this device follows its workspaces' lists of ([`FollowedAgents`]): what an
    /// agent's key is admitted on, every call.
    #[cfg(feature = "apps")]
    followed_agents: std::sync::Mutex<std::sync::Weak<FollowedAgents>>,
    /// What members asking for content are answered from.
    content: content::ContentSlot,
    /// Channel access requests and commits of members waiting for the device's
    /// channel service, by workspace.
    channel_notices: std::sync::Mutex<HashMap<String, Vec<neighbour_wire::NeighbourMsg>>>,
    /// Pre-admitted redemptions waiting for their workspace's next admission
    /// pass, by workspace.
    queued_admissions: std::sync::Mutex<HashMap<String, Vec<pages::QueuedAdmission>>>,
    /// Those waiting for their workspace's next write of the changes it staged,
    /// by workspace.
    queued_writes: std::sync::Mutex<HashMap<String, Vec<collaboration::Written>>>,
    /// How many times a workspace replayed what the store keeps for it
    /// ([`Workspaces::replays`]).
    replays: std::sync::atomic::AtomicU64,
    /// The workspaces a replay runs for, each with whether another was asked for while it runs
    /// ([`Workspaces::replay_soon`]).
    replaying: std::sync::Mutex<HashMap<String, bool>>,
    /// How many replays each workspace finished ([`Workspaces::replay_soon`]): what a read that
    /// waits for the replays its copy's frames asked for counts to ([`Workspaces::took_in_what_was_told`]).
    replay_passes: std::sync::Mutex<HashMap<String, u64>>,
    /// A ping each time a workspace's replays start or end: what a member copy's caught-up watch
    /// reads `replaying` again on ([`Workspaces::member_caught_up`]).
    replays_moved: tokio::sync::watch::Sender<()>,
    /// When each workspace was last written to, and a ping after each entry
    /// that changed: the directory's own, beside the entries' governance.
    directory: listing::Directory,
    /// The entry's mail, once whoever runs the server offers it
    /// ([`Workspaces::mail_wait_list`]).
    entry: wait_list::EntrySettings,
    /// Held while a workspace is let go ([`Workspaces::release`]): whoever
    /// asks after it waits until what the host served of it is gone.
    releasing: AsyncMutex<()>,
    /// The workspaces whose record this service could not read as it opened, by id, with the
    /// file and what reading it said: each stays on disk exactly as it was, closed, while every
    /// other workspace serves ([`Workspaces::closed`]).
    closed: std::sync::Mutex<std::collections::BTreeMap<String, ClosedWorkspace>>,
    /// Held from the reads of the blocked-keys and devices records through
    /// keeping what they say (`blocked::refresh_blocked`): a refresh that read
    /// them before a write landed cannot keep its older snapshot after one that
    /// read the newer.
    blocked_refreshes: AsyncMutex<()>,
    /// The workspaces of people's own, once the host's operator offers them
    /// ([`Workspaces::offer_own_workspaces`]).
    own: std::sync::OnceLock<own::OwnWorkspaces>,
    /// The trees this service puts files into when no folder of a device holds them
    /// ([`Workspaces::puts`]).
    #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
    puts: std::sync::OnceLock<Arc<crate::files::Puts>>,
    /// Which people each workspace here lists, by person, as its governance
    /// settled last ([`memberships`]).
    memberships: Arc<memberships::Memberships>,
    /// Each person's devices as their own workspace lists them, by device key:
    /// the name each reads by and whether a revocation here refuses it. Kept
    /// beside the resource so the host answers a pairing synchronously.
    device_names: std::sync::Mutex<HashMap<[u8; 32], personal::DeviceNames>>,
    /// The devices the host's own person runs an agent on, and their open
    /// sessions ([`mcp_server`]).
    mcp_server: mcp_server::McpServer,
    /// The task following where this host answers ([`hosts::Workspaces::follow_own_address`]),
    /// aborted with the host: it holds the endpoint's address watcher, which keeps the
    /// endpoint's socket open until it goes.
    own_address: std::sync::OnceLock<tokio::task::AbortHandle>,
}

impl Drop for WorkspacesInner {
    fn drop(&mut self) {
        if let Some(following) = self.own_address.get() {
            following.abort();
        }
    }
}

/// A message as its own record holds it ([`Workspaces::store_sent`]): what a turn the message
/// started may read of what it carries is decided by it, never by what the turn says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SentMessage {
    /// The person who sent it, as its first version's stamp names them.
    pub by: String,
    /// When they sent it, ISO-8601 UTC, as their send recorded it; empty where it names no time.
    pub at: String,
    /// The content of each file its sender attached to it, by hash.
    pub carries: Vec<String>,
}

/// A resource that names content by its address ([`Workspaces::store_naming_content`]): whoever
/// may read it may read that content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NamingResource {
    /// The app that keeps it, whose rules decide who reads it.
    pub app: String,
    pub kind: String,
    pub id: String,
}

/// How a retire this device's store carried out behind its answer ended
/// ([`WorkspacesInner::retiring`]), as the app's next ask is answered.
#[cfg(feature = "apps")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Retiring {
    /// Its writes are being kept: the fields are not dropped yet.
    Underway,
    /// It landed: the fields are dropped, and the ask that hears so needs no work done.
    Landed,
    /// It was refused, with the reason the ask that hears it is refused with.
    Refused(String),
}

/// A workspace this service left closed as it opened: the record it is kept in could not be
/// read. Its file stays on disk exactly as it was, and every other workspace serves around it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClosedWorkspace {
    /// The record file that did not open.
    pub file: PathBuf,
    /// What reading it said, as the error gave it.
    pub reason: String,
}

/// One person's place in a hosted workspace, as installed bots compare it
/// between passes to see who joined, left, changed role or was banned.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MemberMark {
    /// `viewer`, `commenter`, `editor`, `moderator`, or `owner` for an
    /// administrator.
    pub role: String,
    /// They were removed (or left).
    pub removed: bool,
    /// They are kept out until unbanned.
    pub banned: bool,
}

/// The authority governing one workspace, as the workspace's governance refers to it.
#[derive(Clone)]
pub struct WorkspaceAuthority {
    workspaces: std::sync::Weak<WorkspacesInner>,
    workspace: String,
}

impl WorkspaceAuthority {
    /// The workspaces, while the server still hosts them.
    pub fn workspaces(&self) -> Option<Workspaces> {
        self.workspaces.upgrade().map(|inner| Workspaces { inner })
    }

    pub fn workspace(&self) -> &str {
        &self.workspace
    }
}

impl std::fmt::Debug for Workspaces {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Workspaces")
            .field("dir", &self.inner.dir)
            .finish_non_exhaustive()
    }
}

/// Whether `message` is a notice the host keeps already rather than a record write or
/// governance: what the server's own device sends.
fn only_a_notice(message: &neighbour_wire::NeighbourMsg) -> bool {
    message.governance_workspace().is_none()
        && !matches!(
            message,
            neighbour_wire::NeighbourMsg::AppDocument { .. }
                | neighbour_wire::NeighbourMsg::SyncResp { .. }
        )
}

/// What a crate built on the workspaces registers on them as they open: its providers on their
/// one actions registry, before the first call reaches them
/// ([`crate::service::ServiceConfig::registers`]).
pub type Register = fn(&Workspaces);

/// What hears of a device revoked, by its person's key and its own ([`Workspaces::on_device_revoked`]).
pub type DeviceRevoked = Arc<dyn Fn(&[u8; 32], &[u8; 32]) + Send + Sync>;

/// Which callers may act no more ([`Workspaces::end_callers`]): the words each one's client
/// reads, or `None` for a caller that acts on.
pub type EndsCaller<'a> = &'a dyn Fn(&tilo_actions::remote::Caller) -> Option<String>;

/// What ends its share of the calls of callers that may act no more, in one workspace or (`None`)
/// in all of them ([`Workspaces::on_callers_ended`]).
pub type CallersEnded = Arc<dyn Fn(Option<&str>, EndsCaller<'_>) + Send + Sync>;

/// What a read of a record found ([`Workspaces::resource_document_after`]): it, or the news that
/// it is on its way here.
pub enum RecordRead {
    /// The record, as the reader asked it: `None` where the workspace holds nothing of it.
    Kept(Option<KeptDocument>),
    /// It is on its way: its frames or the keys that open it have not arrived.
    Arriving,
}

/// What woke a read waiting for a record on its way ([`Workspaces::resource_document`]): a change
/// of the workspace's keys, or a write of the record's route.
enum Woken {
    /// Where the workspace's keys stand now, or that this device's key service never says.
    Keys(Option<u64>),
    /// A write of the record's route is in hand: read it again.
    Wrote,
    /// The workspace stopped before the record arrived, and nothing more can wake the read.
    Closed,
}

/// Wait for what may bring `record` in: a change of the workspace's keys (`changed`, made before
/// the read so a change since answers at once) or a write of its route. Writes of other routes
/// pass; a receiver that fell behind missed writes, which is no answer but asks for the read
/// again. `Woken::Closed` is the one end: the workspace stopped.
async fn arrival(
    changed: Option<KeysChangedFuture<'_>>,
    writes: &mut tokio::sync::broadcast::Receiver<ResourceWrite>,
    (workspace, app, record): (&str, &str, &str),
) -> Woken {
    match changed {
        Some(mut changed) => loop {
            tokio::select! {
                change = &mut changed => return Woken::Keys(change),
                write = writes.recv() => match write {
                    Ok(write) if write.is(workspace, app, record) => return Woken::Wrote,
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                        return Woken::Closed;
                    }
                },
            }
        },
        None => loop {
            match writes.recv().await {
                Ok(write) if write.is(workspace, app, record) => return Woken::Wrote,
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return Woken::Closed,
            }
        },
    }
}

impl Workspaces {
    /// What a crate built on these workspaces keeps beside them, of type `T`: made the first
    /// time it is asked for, and the same value every time after, for as long as the workspaces
    /// live.
    #[must_use]
    #[expect(
        clippy::expect_used,
        reason = "each value is kept under its own type's id, so it is always of that type"
    )]
    pub fn kept<T: Default + Send + Sync + 'static>(&self) -> Arc<T> {
        let value = Arc::clone(
            self.inner
                .kept
                .lock_recover()
                .entry(std::any::TypeId::of::<T>())
                .or_insert_with(|| Arc::new(T::default())),
        );
        value
            .downcast::<T>()
            .map_err(|_| "kept under another type's id")
            .expect("a value is kept under its own type")
    }

    /// The key this device signs its changes to its workspaces with.
    #[must_use]
    pub fn host_key(&self) -> &SigningKey {
        &self.inner.host.key
    }

    /// Whether `device` is one this host placed, in an environment that stands at `now_ns`.
    #[must_use]
    pub fn placed_here(&self, device: &[u8; 32], now_ns: u64) -> bool {
        self.inner.host.environments.of(device, now_ns).is_some()
    }

    /// The directory this host keeps its workspaces and their people's settings in.
    #[must_use]
    pub fn dir(&self) -> &std::path::Path {
        &self.inner.dir
    }

    #[cfg(feature = "files")]
    /// Note that the store refused `record`'s own history for good, in `why`: a founding that is
    /// not the one its kind and id derive, which no later write of it passes until it is written
    /// again. Held with this device's copy, whose folder answers the write it refused at once.
    pub(crate) fn note_refused_for_good(
        &self,
        workspace: &str,
        record: &str,
        refused: RefusedWrite,
    ) {
        self.inner
            .refused_for_good
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert((workspace.to_owned(), (record.to_owned())), refused);
    }

    #[cfg(feature = "files")]
    /// Note a refusal of the records' own history for every record `writes` carries: the batch
    /// says itself which change the word is about, one record's among several.
    pub(crate) fn note_refused_writes(
        &self,
        workspace: &str,
        writes: &[tilo_resource_store::Written],
        why: &str,
    ) {
        for record in content_records(writes) {
            self.note_refused_for_good(
                workspace,
                &record,
                refused_write(writes, &record, why.to_owned()),
            );
        }
    }

    #[cfg(feature = "files")]
    /// The refusal of `record`'s own history, handed out once: it belongs to the write the store
    /// refused, not to whatever wait or refusal comes after it.
    pub(crate) fn take_refused_for_good(
        &self,
        workspace: &str,
        record: &str,
    ) -> Option<RefusedWrite> {
        self.inner
            .refused_for_good
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&(workspace.to_owned(), (record.to_owned())))
    }

    #[cfg(feature = "files")]
    /// `record`'s write landed here, or was written again: what its store refused before no
    /// longer stands.
    pub(crate) fn refused_history_is_written_again(&self, workspace: &str, record: &str) {
        self.inner
            .refused_for_good
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&(workspace.to_owned(), (record.to_owned())));
    }

    /// The workspaces something reads the device's own settings in now.
    #[must_use]
    pub fn reading_workspaces(&self) -> Vec<String> {
        self.inner.readings.workspaces()
    }

    /// Moves whenever something starts or stops reading the device's own settings, while it
    /// reads them.
    #[must_use]
    pub fn reading_holds(&self) -> tokio::sync::watch::Receiver<u64> {
        self.inner.readings.holds()
    }

    /// Hand `heard` each device revoked here from now on, by its person's key and its own: what
    /// a crate keeps by a device's key goes with it, and a connection the key holds open there
    /// ends ([`Self::end_key`]).
    pub fn on_device_revoked(&self, heard: DeviceRevoked) {
        self.inner.revoked.write_recover().push(heard);
    }

    /// End now everything that callers `ends` gives words for started in `workspace` (`None`: in
    /// every workspace), each with them: what its client reads on its next look. The one way
    /// what a caller started ends when it may act no more, whatever the reason: its runs here
    /// end, and everything registered with [`Self::on_callers_ended`] ends its share (a broker's
    /// jobs, live views, asks and tools).
    pub fn end_callers(&self, workspace: Option<WorkspaceId>, ends: EndsCaller<'_>) {
        self.inner.executions.end_runs_because(workspace, ends);
        let workspace = workspace.map(|workspace| workspace.to_string());
        let ended = self.inner.callers_ended.read_recover().clone();
        for ended in ended {
            ended(workspace.as_deref(), ends);
        }
    }

    /// Hand `ended` the callers [`Self::end_callers`] ends from now on, to end what it keeps for
    /// them beside the workspaces.
    pub fn on_callers_ended(&self, ended: CallersEnded) {
        self.inner.callers_ended.write_recover().push(ended);
    }

    /// End at once every live link the key `device` of the person `user` holds here, as its
    /// person revoked it: each workspace's device link to it ends, refused as revoked; each agent
    /// run it holds on its own device link stops; and everything that heard of revoked keys
    /// ([`Self::on_device_revoked`]) ends what it keeps open for it, as the daemon its
    /// connections. Nothing written after the revocation reaches the key over any of them, and
    /// a dial or call it makes again is refused by its admission.
    pub(crate) fn end_key(&self, user: &[u8; 32], device: &[u8; 32]) {
        let linked = self
            .inner
            .link_remotes
            .lock_recover()
            .iter()
            .filter(|(_, remotes)| remotes.contains(device))
            .map(|(workspace, _)| *workspace)
            .collect::<Vec<_>>();
        for workspace in linked {
            if let Some(link) = self.inner.direct.link(workspace) {
                link.end_link(
                    *device,
                    tilo_server_protocol::refusal::Refusal::DeviceRevoked,
                );
            }
        }
        // The MCP server holds only the host's own person's agents.
        if *user == self.inner.host.cert.user_public_key {
            self.inner.mcp_server.forget(device);
        }
        for heard in self.inner.revoked.read_recover().iter() {
            heard(user, device);
        }
        presence_changed();
    }

    /// The MCP server as the person reads it: every agent it let in, the reach each was let in
    /// for, and the sessions open now. A device's daemon publishes it to the apps attached to
    /// it as `mcp.server` ([`tilo_action_services::mcp_server`]).
    #[must_use]
    pub fn mcp_reading(&self) -> serde_json::Value {
        match serde_json::to_value(self.inner.mcp_server.server()) {
            Ok(reading) => reading,
            Err(error) => {
                tracing::warn!(%error, "the MCP server's reading does not encode");
                serde_json::Value::Null
            }
        }
    }

    /// Moves whenever the MCP server's reading may read differently.
    #[must_use]
    pub fn mcp_changes(&self) -> tokio::sync::watch::Receiver<u64> {
        self.inner.mcp_server.changes()
    }

    /// What the workspaces kept here hold, read and written in process: what
    /// a service the embedder runs beside them reads and writes through.
    #[must_use]
    pub fn documents(&self) -> crate::workspace_documents::WorkspaceDocuments {
        self.inner.records.clone()
    }

    /// The direct links of the workspaces hosted here, as the host's own
    /// device: a member device of a workspace syncs with it here, and catches
    /// up from the history the host keeps.
    #[must_use]
    pub fn direct(&self) -> tilo_peer_state::direct::Serving {
        self.inner.direct.clone()
    }

    /// Whether `device` holds a link to `workspace_id` here now: one the
    /// workspace's host admitted and has not refused. A device whose links the
    /// host ended stays among the link's remotes, so a later widening can open
    /// them again, but holds no link until then.
    #[must_use]
    pub fn linked(&self, workspace_id: WorkspaceId, device: &[u8; 32]) -> bool {
        self.inner
            .link_remotes
            .lock_recover()
            .get(&workspace_id)
            .is_some_and(|remotes| remotes.contains(device))
            && self
                .inner
                .direct
                .link(workspace_id)
                .is_some_and(|link| link.ended_link(*device).is_none())
    }

    /// In-process access to the records of the workspaces this host keeps, for
    /// a service embedded in the host process.
    #[must_use]
    pub fn workspace_documents(&self) -> crate::workspace_documents::WorkspaceDocuments {
        self.inner.records.clone()
    }

    /// The address this device answers at, as its endpoint has it now.
    pub(super) fn endpoint_addr(&self) -> iroh_base::EndpointAddr {
        self.inner.host.endpoint.addr()
    }

    /// The relays this device holds back until something needs it reachable.
    pub(super) fn reachability(&self) -> &tilo_endpoint_reachability::Reachability {
        &self.inner.host.reachability
    }

    /// The device key this service answers as: what its own hints name, and what founds the
    /// workspaces it creates.
    #[must_use]
    pub fn host_device(&self) -> [u8; 32] {
        self.inner.host.cert.device_public_key
    }

    /// The `https://` origin this keeper's site answers at (`https://eu1.tilo.sh`), when it
    /// serves one: where the public addresses it mints for its members' pictures point. `None`
    /// on a device that serves no site, which serves no picture to the outside.
    #[must_use]
    pub fn public_origin(&self) -> Option<String> {
        self.inner.host.holder().origin
    }

    /// Set the `https://` origin this keeper's site answers at (`https://eu1.tilo.sh`).
    pub fn set_public_origin(&self, origin: String) {
        self.inner
            .host
            .holder
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .origin = Some(origin);
    }

    /// Make this keeper advertise its site at `origin`, as a deployment's
    /// [`crate::service::ServiceConfig::origin`] does, so the public addresses it mints for its
    /// members' pictures point there.
    #[cfg(any(test, feature = "test-support"))]
    pub fn advertises_at(&self, origin: &str) {
        self.inner
            .host
            .holder
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .origin = Some(origin.to_owned());
    }

    /// Read `workspace`'s replica as it stands now, without waiting for its lock: how it is held
    /// here, and what `read` makes of it. `None` for a workspace not held here. What reads on a
    /// thread of its own reads here, as the device's key service reads who takes part in a group.
    pub fn read_now<R>(
        &self,
        workspace: &str,
        read: impl FnOnce(&StatePeer) -> R,
    ) -> Option<(Held, R)> {
        let reading = self.inner.readings.held(workspace)?;
        let held = if reading.member {
            Held::MemberCopy
        } else {
            Held::Hosts
        };
        Some((held, reading.replica.read(read)))
    }

    /// The trees files are put into where this service holds them: the one writer of a
    /// workspace's tree for a caller that has the content and no folder
    /// ([`crate::files::Puts`]).
    #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
    #[must_use]
    pub fn puts(&self) -> Arc<crate::files::Puts> {
        Arc::clone(self.inner.puts.get_or_init(|| {
            Arc::new(crate::files::Puts::new(
                self,
                self.inner.host.access.state_root().join("files-puts"),
            ))
        }))
    }

    /// The channel keys of the device this host runs on, when its embedder
    /// runs that device's channel service beside it: the host asks it for the
    /// records of the workspaces it holds and keeps no keys of its own.
    #[must_use]
    pub fn device_keys(&self) -> Option<DeviceKeys> {
        self.inner
            .host
            .channels
            .as_ref()
            .map(|channels| Arc::clone(&channels.keys))
    }

    /// Every record this host holds of `workspace`, by the app whose document
    /// it is and its id: what its members' pages and agents may name there,
    /// whether or not a device's session has been sent it. A public workspace
    /// sends a device its records only when it opens one, so this is what a
    /// service listing the workspace's apps goes by. `None` for a workspace
    /// this host does not hold.
    ///
    /// Read from the replica without the workspace's lock ([`Workspaces::reading`]): the lock is
    /// held across each commit's writes, so under a long change of many files a listing waited
    /// seconds behind them, up to the half minute after which a device takes the server for gone.
    pub async fn records(&self, workspace: &str) -> Option<Vec<(String, String)>> {
        let reading = self.reading(WorkspaceId::parse(workspace)?).await?;
        Some(reading.replica.read(StatePeer::records))
    }

    /// The registries a workspace made here starts with
    /// ([`crate::service::ServiceConfig::founding_registries`]).
    pub(crate) fn founding_registries(&self) -> crate::service::RegistriesFile {
        self.inner.founding_registries.clone()
    }

    /// Open every workspace recorded under `dir` and bind each to the server, pinned.
    #[expect(
        clippy::too_many_lines,
        reason = "opening a workspace walks every step of its state in order"
    )]
    pub(crate) async fn open(
        host: WorkspaceServices,
        dir: PathBuf,
        store: PathBuf,
    ) -> Result<Self, String> {
        std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        // A workspace a host made keeps the certificate it made it with: a host
        // renamed since serves with the record's own, verified.
        let host = record_authority::host_serving(host, &dir);
        let workspaces = Arc::new(device_actions::WorkspacesMap::default());
        // The device actions answer on the endpoint, so they sign as the key it is keyed by, and
        // hand whoever asks the certificate of that key.
        let (signer, answering) = host.endpoint_identity();
        let (action_service, jobs, answers) = device_actions::action_service(
            Arc::clone(&workspaces),
            Arc::clone(&host.surfaces),
            signer,
            host.cert.user_public_key,
        );
        action_service.answer_under(answering);
        // The apps this host serves answer on the same action service its workspaces' devices
        // reach it on, beside the work and governance it answers itself.
        if let Some(apps) = host.apps.clone() {
            answers.serve_apps(crate::app_serving::Served::new(
                &apps,
                Arc::clone(&workspaces),
                &action_service,
            ));
        }
        let store =
            LinkStore::open(store, Appetite::StoreAll).map_err(|error| error.to_string())?;
        // A host from before the device store kept its changes in a store of its own, which
        // this build does not read: it is refused, saying where, rather than started without it.
        if let Some(earlier) = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .find(|entry| {
                let path = entry.path();
                path.join("retained").is_dir() && !path.join("moved-into-store").exists()
            })
        {
            return Err(format!(
                "{}: a workspace's history in the layout before the device store, which this \
                 build does not read",
                earlier.path().display()
            ));
        }
        let store = Arc::new(store);
        // The host's links admit the device at their other end before they
        // listen, by the one admission rule asked of the workspace's replica
        // ([`Workspaces::admit_link`]); the slot holds these workspaces once
        // they exist, the [`Serving`](tilo_peer_state::direct::Serving) being
        // built before them.
        let admitting = Arc::new(std::sync::OnceLock::new());
        let direct = tilo_peer_state::direct::Serving::new()
            .admitting(Workspaces::admitting(&admitting))
            .waking(
                host.key.clone(),
                host.cert.clone(),
                Workspaces::waking_hook(&admitting),
            );
        let records = crate::workspace_documents::WorkspaceDocuments::new(
            host.workspaces.clone(),
            Arc::clone(&store),
            direct.clone(),
            host.cert.device_public_key,
            host.cert.user_public_key,
            host.key.clone(),
        );
        let memberships = host.access.memberships();
        let this = Self {
            inner: Arc::new(WorkspacesInner {
                kept: std::sync::Mutex::default(),
                revoked: std::sync::RwLock::default(),
                callers_ended: std::sync::RwLock::default(),
                founding_registries: host.founding_registries.clone(),
                live: std::sync::OnceLock::new(),
                frames_arriving: std::sync::Mutex::default(),
                arrivals: still_arriving::Arrivals::default(),
                remakes: remake::Remakes::default(),
                followers: std::sync::Mutex::default(),
                member_followers: std::sync::Mutex::default(),
                member_caught: std::sync::Mutex::default(),
                #[cfg(any(test, feature = "test-support"))]
                takes_no_frames: std::sync::atomic::AtomicBool::new(false),
                #[cfg(any(test, feature = "test-support"))]
                holds_hand_on: std::sync::atomic::AtomicBool::new(false),
                #[cfg(any(test, feature = "test-support"))]
                frame_piece_bytes: std::sync::atomic::AtomicUsize::new(0),
                draining: std::sync::atomic::AtomicBool::new(false),
                #[cfg(test)]
                list_passes: std::sync::atomic::AtomicU64::new(0),
                stopped: std::sync::atomic::AtomicBool::new(false),
                stops: tokio::sync::watch::channel(false).0,
                kept_workspaces: tokio::sync::watch::channel(0).0,
                mode: std::sync::RwLock::new(None),
                store,
                direct,
                link_remotes: std::sync::Mutex::default(),
                listing_themselves: std::sync::Mutex::default(),
                entries_answered: std::sync::Mutex::default(),
                versions: std::sync::Arc::default(),
                agent_sessions: personal::AgentSessions::default(),
                records,
                member: member::Members::default(),
                roots_confirmed: std::sync::Mutex::default(),
                #[cfg(feature = "files")]
                refused_for_good: std::sync::Mutex::default(),
                executions: Arc::new(run_admission::ExecutionPins::new()),
                dir: dir.clone(),
                action_service,
                jobs,
                record_writes: std::sync::OnceLock::new(),
                #[cfg(not(target_arch = "wasm32"))]
                own_writes: std::sync::OnceLock::new(),
                #[cfg(not(target_arch = "wasm32"))]
                reads: std::sync::OnceLock::new(),
                applications: std::sync::RwLock::new(host.apps.clone()),
                workspaces,
                hibernated: hibernation::HibernatedMap::default(),
                waking: hibernation::WakingSlots::default(),
                workspace_tasks: hibernation::WorkspaceTasks::default(),
                readings: readings::Readings::default(),
                once_claims: once_grants::OnceClaims::default(),
                own_opened: reads::OwnOpened::default(),
                #[cfg(not(target_arch = "wasm32"))]
                tilolang: std::sync::OnceLock::new(),
                #[cfg(feature = "content")]
                record_reads: std::sync::OnceLock::new(),
                app_starts: std::sync::OnceLock::new(),
                creating: creating::Creating::default(),
                changes: tokio::sync::broadcast::channel(64).0,
                handing: std::sync::Mutex::default(),
                handing_on: std::sync::Mutex::default(),
                removing: std::sync::Mutex::default(),
                deletions: tokio::sync::broadcast::channel(64).0,
                branches: tokio::sync::broadcast::channel(64).0,
                branch_content: std::sync::RwLock::default(),
                asked_records: std::sync::OnceLock::new(),
                asked_device_calls: std::sync::OnceLock::new(),
                asked_wrap: std::sync::OnceLock::new(),
                asked_store: std::sync::OnceLock::new(),
                #[cfg(not(target_arch = "wasm32"))]
                presses_spent: workspace_stores::PressesSpent::default(),
                #[cfg(not(target_arch = "wasm32"))]
                press_runs: press_runs::Served::default(),
                asked_dispatch: std::sync::OnceLock::new(),
                #[cfg(not(target_arch = "wasm32"))]
                at_root: std::sync::OnceLock::new(),
                #[cfg(not(target_arch = "wasm32"))]
                asks_placed: asks_placed::AsksPlaced::default(),
                #[cfg(not(target_arch = "wasm32"))]
                unkept_asks: std::sync::Mutex::default(),
                awaited_at_root: std::sync::Mutex::default(),
                machines: std::sync::RwLock::default(),
                own_readings: std::sync::RwLock::default(),
                person_names: std::sync::RwLock::default(),
                web_ui: std::sync::RwLock::default(),
                document_writes: tokio::sync::broadcast::channel(256).0,
                #[cfg(feature = "apps")]
                retiring: std::sync::Mutex::default(),
                not_here: tokio::sync::watch::channel(Vec::new()).0,
                agents_written: std::sync::Mutex::default(),
                #[cfg(feature = "apps")]
                followed_agents: std::sync::Mutex::default(),
                content: content::ContentSlot::default(),
                channel_notices: std::sync::Mutex::default(),
                queued_admissions: std::sync::Mutex::default(),
                queued_writes: std::sync::Mutex::default(),
                replays: std::sync::atomic::AtomicU64::default(),
                replaying: std::sync::Mutex::default(),
                replay_passes: std::sync::Mutex::default(),
                replays_moved: tokio::sync::watch::channel(()).0,
                directory: listing::Directory::default(),
                host,
                entry: wait_list::EntrySettings::default(),
                releasing: AsyncMutex::new(()),
                closed: std::sync::Mutex::default(),
                blocked_refreshes: AsyncMutex::new(()),
                own: std::sync::OnceLock::new(),
                #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
                puts: std::sync::OnceLock::new(),
                memberships,
                device_names: std::sync::Mutex::default(),
                mcp_server: mcp_server::McpServer::default(),
                own_address: std::sync::OnceLock::new(),
            }),
        };
        if let Some(device) = this.inner.host.member.clone() {
            this.inner.member.set_device(device);
        }
        let _ = admitting.set(this.downgrade());
        this.inner.jobs.claim_in(this.downgrade());
        if let Some(sink) = this
            .inner
            .host
            .channels
            .as_ref()
            .and_then(|channels| channels.sink.as_ref())
        {
            sink.attach(&this);
        }
        // Every workspace this part opened is held from here on: whoever waited for one to be
        // held hears it now.
        let opened = Box::pin(this.open_kept(&dir)).await?;
        for (name, state) in opened {
            this.keep_held(&name, &state).await;
        }
        let kept = this.served_kept().await;
        this.serve_kept(&kept).await?;
        // A page reading an invitation answers without a workspace's lock
        // from its first read on.
        for workspace in &kept {
            this.keep_reading(workspace).await;
        }
        this.serve_kept_members().await;
        this.start_following();
        // What its links admitted is re-checked whenever what admission reads
        // narrows: a device that no longer reaches the workspace is let go.
        this.watch_link_access();
        Ok(this)
    }

    /// Serve each workspace this host kept from its last run: bring it up,
    /// settle its governance, name this host's address in it, and recall what
    /// it left running.
    #[allow(
        clippy::significant_drop_tightening,
        reason = "each workspace stays locked through its whole start, up to its revocations"
    )]
    async fn serve_kept(
        &self,
        workspaces: &[Arc<AsyncMutex<HostedWorkspace>>],
    ) -> Result<(), String> {
        for workspace in workspaces {
            let mut workspace = workspace.lock().await;
            self.bind(&workspace)
                .await
                .map_err(|e| format!("bind: {e}"))?;
            tracing::info!("bound");
            self.settle(&mut workspace)
                .await
                .map_err(|e| format!("settle: {e}"))?;
            tracing::info!("settled");
            // The rows this host writes as itself (its verdicts on the writes the recall below
            // refuses, the checkpoints it checks, the leases it claims) are judged by the
            // certificate the workspace holds for it: one its person's root issued since is put
            // in its place first.
            if let Err(error) = self.renew_own_certificate(&mut workspace).await {
                tracing::warn!(workspace = %workspace.workspace(), %error, "this host's renewed certificate was not taken into the workspace");
            }
        }
        // The name this host goes by is its entry's in its person's own workspace, which is open
        // by now: taken before it names its address anywhere, a restart names the address it
        // named before, and changes no workspace's governance.
        if let Some(label) = servers::name(self, &self.inner.host.cert.device_public_key).await {
            self.inner.host.holder.write_recover().label = label;
        }
        for workspace in workspaces {
            let mut workspace = workspace.lock().await;
            // Where members reach the host is advice: a workspace whose
            // governance does not take this host's new address keeps the one
            // it names, and is served all the same.
            if let Err(error) = self.name_own_host(&mut workspace).await {
                tracing::error!(workspace = %workspace.workspace(), %error, "the host's address is not named in the workspace's governance");
            }
            self.recall(&mut workspace)
                .await
                .map_err(|e| format!("recall: {e}"))?;
            tracing::info!("recalled");
            // What the server's log revoked while the workspace was closed.
            self.carry_revocations(&mut workspace, &[]).await?;
            let workspace_id = workspace.workspace().to_owned();
            drop(workspace);
            // A record written where its type's rule does not place it moves into the document
            // its rule gives, so what it holds and its history reach its readers alone.
            if let Err(error) = self.replace_misplaced(&workspace_id).await {
                tracing::warn!(workspace = %workspace_id, %error, "a misplaced record was not moved");
            }
        }
        Ok(())
    }

    /// Follow what a host watches once its workspaces are open: their
    /// activity, each record's repair, and the address it answers at, then whatever its hosted
    /// workspaces left running.
    fn start_following(&self) {
        self.follow_activity();
        self.follow_own_address();
        // The keys the operator blocks are a record of their own workspace, read
        // again as it changes ([`blocked`]).
        self.follow_blocked();
        // The servers the person's document names hold the workspaces it
        // says they do, on every device of theirs that holds it.
        self.follow_servers();
        // A server of the person keeps every workspace of their list it is
        // not told to leave.
        self.follow_person_list();
        // A removal of a server this device ran when it stopped goes on.
        self.resume_removals();
    }

    /// Stop taking work under leases until this process ends: the server is
    /// about to restart, and every lease it lets lapse is taken by another
    /// holder of the workspace. Nothing undoes it; the restart does.
    pub fn drain(&self) {
        self.inner
            .draining
            .store(true, std::sync::atomic::Ordering::Release);
    }

    /// Whether this server is draining ([`Workspaces::drain`]): whoever takes
    /// work under a lease here neither takes nor renews it.
    #[must_use]
    pub fn draining(&self) -> bool {
        self.inner
            .draining
            .load(std::sync::atomic::Ordering::Acquire)
    }

    /// Stop building, numbering and keeping changes: the part that served on this service has
    /// ended and the part that starts next opens these same stores as the device's one writer.
    ///
    /// Every copy of these workspaces a task still holds — the person's services run on a
    /// runtime that outlives the part, so one that waited there is still holding one — answers
    /// no workspace after this: a change is never built and numbered here while the next part
    /// numbers its own under the same device key. Nothing undoes it; the next part opens a
    /// service of its own.
    pub fn stop(&self) {
        if self
            .inner
            .stopped
            .swap(true, std::sync::atomic::Ordering::AcqRel)
        {
            return;
        }
        // What the part that ends filled in is let go of with it: the work it ran, which reaches
        // the device's broker back, so the broker outlives the part while it is kept.
        self.inner.jobs.let_go();
        // The trees files were put into hold these workspaces: they go with the part too.
        #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
        if let Some(puts) = self.inner.puts.get() {
            puts.let_go();
        }
        self.inner.stops.send_replace(true);
        // An idle record reader can keep this store and its network
        // endpoint alive until the next request or its idle timeout.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(language) = self.inner.tilolang.get() {
            language.records.release_stopped();
        }
        // The links to the devices serving this device's member copies end with the part: a
        // link left running would hold the endpoint it was dialled from open.
        self.let_go_members();
    }

    /// Whether the part that served on this service has ended ([`Workspaces::stop`]).
    #[must_use]
    pub fn stopped(&self) -> bool {
        self.inner
            .stopped
            .load(std::sync::atomic::Ordering::Acquire)
    }

    /// Moves when this service stops ([`Workspaces::stop`]), so a write that waits for a
    /// workspace ends rather than wait for a part that is gone.
    #[must_use]
    pub fn stops_changed(&self) -> tokio::sync::watch::Receiver<bool> {
        self.inner.stops.subscribe()
    }

    /// How many wait for this service to stop: the follower of the person's list, each loop that
    /// waits out a retry, and whoever else asked. One fewer once a waiter has ended.
    #[must_use]
    pub fn stops_watched(&self) -> usize {
        self.inner.stops.receiver_count()
    }

    /// Hold the operator's kill switch: from now on the entry admits nobody new while the mode
    /// pauses joins ([`mode::Mode::allows_joins`]), and the people already in work on.
    pub fn hold_mode(&self, held: Arc<mode::HostMode>) {
        *self
            .inner
            .mode
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(held);
    }

    /// The mode the host admits under now: what its operator set, or normal while it set none.
    #[must_use]
    pub fn mode(&self) -> mode::Mode {
        let held = self
            .inner
            .mode
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        held.map_or_else(mode::Mode::default, |held| held.current())
    }

    /// Stop hosting and serving `workspace`: its workspace admits nobody from
    /// now on, which ends its sessions here, and the host leaves it closed
    /// when it opens again. Its files stay on disk. A device releases a
    /// workspace after moving it to another host, whose hints its members follow,
    /// and a server lets go of one its entry no longer keeps
    /// ([`servers::keeping`]); a member copy stops syncing.
    ///
    /// What this device pushed of the workspace's content and its hosts did
    /// not say they keep yet goes first: the release waits for it, and is
    /// refused, naming how many files are still going, when it does not
    /// arrive in time. Leaving would take the only copy of them along.
    ///
    /// # Errors
    ///
    /// The workspace is not held here, files of it are still on this device
    /// alone, or the release could not be recorded or its access narrowed.
    pub async fn release(&self, workspace: &str) -> Result<(), String> {
        self.release_unless(workspace, |_| false, false)
            .await
            .map(drop)
    }

    /// [`Self::release`], unless `keeps` says, of the copy as it stands once no other release or
    /// re-keeping of it runs ([`ownership`]), that it is kept here after all. Whether it was let go.
    /// A host copy is marked [`TAKEN_OUT`] when `taken_out`, as its owner told it to stop, or when
    /// its hosts name this host no more.
    ///
    /// # Errors
    ///
    /// As [`Self::release`].
    pub(crate) async fn release_unless(
        &self,
        workspace: &str,
        keeps: impl FnOnce(&HostedWorkspace) -> bool,
        taken_out: bool,
    ) -> Result<bool, String> {
        let going = self
            .content_delivered(workspace, hosts::CONTENT_SETTLES_WITHIN)
            .await;
        if going > 0 {
            return Err(format!(
                "{going} files are still going to the workspace's server: this device keeps \
                 the only copy of them until the server says it keeps them"
            ));
        }
        let _releasing = self.inner.releasing.lock().await;
        let hosted = match self.inner.workspaces.get(workspace) {
            Some(hosted) => hosted,
            None => self
                .wake(workspace)
                .await
                .map_err(|why| Self::did_not_open(workspace, &why))?
                .ok_or_else(|| self.missing_or_closed(workspace))?,
        };
        let mut hosted = hosted.lock().await;
        if keeps(&hosted) {
            return Ok(false);
        }
        // Every write it answered is on disk, and none made after lands: a copy that holds it
        // here again reads the same files.
        let files = hosted.parts.files();
        tokio::task::spawn_blocking(move || files.close())
            .await
            .map_err(|error| error.to_string())??;
        // Recorded first: a host stopped halfway keeps it released.
        let marker = hosted.path.with_extension(RELEASED);
        let own = self.inner.host.cert.device_public_key;
        let taken_out =
            hosted.member.is_none() && (taken_out || !hosted.peer().governance().lists_host(&own));
        let said: &[u8] = if taken_out { TAKEN_OUT } else { b"" };
        tilo_files::native::atomic::write(&marker, said).map_err(|error| error.to_string())?;
        self.inner.workspaces.remove(workspace);
        self.abort_workspace_tasks(workspace);
        // The receipts of the calls this host admitted there are signed no longer.
        tilo_invocation_journal::closed(workspace);
        self.inner.readings.forget(workspace);
        self.inner.direct.release(hosted.workspace_id());
        // A member copy stops syncing with the device serving it.
        self.let_go_member(hosted.workspace_id());
        // Its sessions to the other holders end with it.
        drop(std::mem::take(&mut hosted.holders));
        // Nobody lists a workspace this host serves no more.
        self.inner.memberships.forget(workspace);
        self.stop_serving(hosted.workspace_id()).await;
        tracing::info!(%workspace, workspace_id = %hosted.workspace_id(), "hosted workspace released");
        drop(hosted);
        // The person's list enters it here no more.
        self.unreach_here(workspace).await;
        let _ = self.inner.changes.send(workspace.to_owned());
        // What this device decides for others no longer covers the workspace: whoever follows
        // that, the Files mounts among them, is woken to make what it enforces again. A build
        // without the device's keys decides nothing for others, so it has nobody to wake.
        #[cfg(feature = "device-keys")]
        tilo_identity::policy_change::announce();
        Ok(true)
    }

    /// Stop serving the workspace `workspace_id` here: nobody is admitted to it
    /// any more, and then what this host served of it goes, so nothing a
    /// session still carried opens it again. Its files stay for whenever it
    /// is held here again.
    ///
    /// # Errors
    ///
    /// Its access could not be narrowed.
    pub(super) async fn stop_serving(&self, workspace_id: WorkspaceId) {
        self.inner.host.access.stop(workspace_id).await;
        crate::workspace_io::evict(&self.inner.host.workspaces, workspace_id).await;
    }

    /// Every workspace kept here, served from here or taken part in.
    #[allow(
        clippy::unused_async,
        reason = "preserves public async API after sharding WorkspacesMap"
    )]
    pub async fn ids(&self) -> Vec<WorkspaceId> {
        let mut ids: Vec<WorkspaceId> = self
            .inner
            .workspaces
            .keys()
            .into_iter()
            .filter_map(|workspace| WorkspaceId::parse(&workspace))
            .collect();
        for workspace in self.inner.hibernated.keys() {
            if let Some(id) = WorkspaceId::parse(&workspace)
                && !ids.contains(&id)
            {
                ids.push(id);
            }
        }
        ids
    }

    /// The workspaces hosted here whose signed governance has `person` as a member now: who
    /// the server queues a device certificate for, beside its own person's devices.
    pub async fn member_of(&self, person: [u8; 32]) -> Vec<WorkspaceId> {
        let now = tilo_clock::wall();
        let mut member_of = Vec::new();
        for id in self.ids().await {
            let Some((_, peer)) = self.hosted_copy(id).await else {
                continue;
            };
            let member = peer
                .governance()
                .member_list_access(now)
                .is_ok_and(|access| access.member_user_roots.contains(&person));
            if member {
                member_of.push(id);
            }
        }
        member_of
    }

    /// Whether a workspace hosted here has `person` as a member now.
    pub async fn admits_person(&self, person: [u8; 32]) -> bool {
        !self.member_of(person).await.is_empty()
    }

    /// Every workspace this server hosts.
    pub async fn list(&self) -> Vec<WorkspaceSummary> {
        let workspaces = self.inner.workspaces.values();
        let hibernated = self.inner.hibernated.values();
        let mut summaries = Vec::with_capacity(workspaces.len().saturating_add(hibernated.len()));
        let mut seen = std::collections::HashSet::with_capacity(workspaces.len());
        for workspace in workspaces {
            let (name, summary) = {
                let guard = workspace.lock().await;
                (guard.workspace().to_owned(), self.people(&guard))
            };
            seen.insert(name);
            summaries.push(summary);
        }
        for stub in hibernated {
            if !seen.contains(&stub.workspace) {
                // The stub keeps the list a sleeping workspace refuses with, which names this
                // host's person where its governance holds them: a listing leaves them out of a
                // sleeping workspace as it does of an awake one.
                let mut summary = stub.summary;
                self.without_host(&stub.workspace, &mut summary);
                summaries.push(summary);
            }
        }
        summaries
    }

    /// The delegated agents on `workspace`'s roster, acting or not now.    ///
    /// # Errors
    ///
    /// Returns why the workspace's roster could not be read.
    pub async fn agents(
        &self,
        workspace: &str,
    ) -> Result<Vec<tilo_peer_state::DelegatedAgent>, CollaborationError> {
        let workspace = self.workspace(workspace).await?;
        let agents = workspace
            .lock()
            .await
            .peer()
            .governance()
            .delegated_agents(tilo_clock::wall());
        agents.map_err(CollaborationError::new)
    }

    /// The person this server's device belongs to: who it runs the workspace's hosted agents
    /// as, and who it counts what they spend as.
    #[must_use]
    pub fn device_person(&self) -> [u8; 32] {
        self.inner.host.cert.user_public_key
    }

    /// This server's own device: what it signs and serves the workspaces here as.
    #[must_use]
    pub fn device_cert(&self) -> &DeviceCert {
        &self.inner.host.cert
    }

    /// The release this device installs an app at, in a workspace that runs no version of it
    /// ([`crate::service::ServiceConfig::app_releases`]): what the device's package store holds.
    #[cfg(all(feature = "apps", not(target_arch = "wasm32")))]
    pub(crate) fn app_releases(
        &self,
    ) -> fn(&str) -> Option<tilo_peer_state::workspace_membership::AppRelease> {
        self.inner.host.app_releases
    }

    /// Whether this server's own person administers `hosted`: its signed member list makes
    /// them its owner or one of its administrators. The server writes what a deployment asks
    /// for as that administrator, and the list decides it again on every device, so what only
    /// its owner may change stays theirs, and an owner who takes the grant back is obeyed.
    #[must_use]
    fn administers(&self, hosted: &HostedWorkspace) -> bool {
        let host = hex::encode(self.inner.host.cert.user_public_key);
        hosted
            .peer()
            .governance()
            .member_policy()
            .is_ok_and(|policy| policy.is_owner(&host) || policy.is_administrator(&host))
    }

    /// Whether the server decides `device`'s changes in `workspace_id` by what the member list
    /// gives it now. A workspace not opened here yet is settled by the bind that opens it, so it
    /// counts as deciding them.
    async fn decides_for(&self, workspace_id: WorkspaceId, device: [u8; 32]) -> bool {
        let runtime = self
            .inner
            .host
            .workspaces
            .lock()
            .await
            .get(&workspace_id)
            .cloned();
        let Some(runtime) = runtime else {
            return true;
        };
        runtime
            .lock()
            .await
            .device_access
            .as_ref()
            .is_none_or(|device_access| device_access.contains_key(&device))
    }

    /// Whether this server's own person administers `workspace` here
    /// ([`Self::administers`]); `false` for a workspace not held here.
    pub async fn administers_workspace(&self, workspace: &str) -> bool {
        let Ok(hosted) = self.workspace(workspace).await else {
            return false;
        };
        let hosted = hosted.lock().await;
        self.administers(&hosted)
    }

    /// What answers the workspace-join exchange for these workspaces.
    #[must_use]
    pub fn join_service(&self) -> crate::join_answer::JoinAnswer {
        crate::join_answer::JoinAnswer(self.clone())
    }

    /// The action service the host answers its workspaces' member devices on, as its
    /// own device: what another device of a workspace asks it where no member
    /// session runs in between ([`device_actions`]).
    #[must_use]
    pub fn action_service(&self) -> tilo_peer_state::actions::ActionService {
        self.inner.action_service.clone()
    }

    /// Where this host hands a request to a device of its workspaces, over the
    /// link that device holds to it ([`crate::app_serving::Hand`]).
    #[must_use]
    pub fn hand(&self) -> crate::app_serving::Hand {
        crate::app_serving::Hand::new(
            self.action_service(),
            self.inner
                .applications
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone(),
        )
    }

    /// Let go of the app server the embedder handed these workspaces, as the part that filled it
    /// ends: it reaches the device's apps, which reach back here, so these workspaces keep it
    /// only while they serve.
    pub fn drop_applications(&self) {
        *self
            .inner
            .applications
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    /// Take the turns of work this device may for its workspaces' devices over
    /// the content `content` says it keeps ([`crate::work`]): whether a turn is
    /// this device's is [`takes_turn`](crate::work::takes_turn)'s to say, live,
    /// each time.
    pub fn run_jobs(&self, content: Arc<dyn crate::work::KeepsContent>) {
        self.inner.jobs.serve(content);
    }

    /// Answer workspace content uploads and reads for certified peers reaching this device's action service.
    pub fn serve_action_content(
        &self,
        puts: Option<Arc<dyn tilo_actions::remote::ContentPuts>>,
        gets: Option<Arc<dyn tilo_actions::remote::ContentGets>>,
    ) {
        self.inner.jobs.serve_content(puts, gets);
    }

    /// Take the Linux turns of this device's workspaces' devices on `linux`
    /// ([`crate::work::Turn::Linux`]): a workspace's shell commands, terminals,
    /// machine and Browser.
    pub fn run_linux(&self, linux: Arc<dyn crate::work::HostLinux>) {
        self.inner.jobs.serve_linux(linux);
    }

    /// Answer the calls that name `provider` with `answers`: another device's over the device
    /// action service (`tilo-actions/1`), admitted by the workspace's grants for that device under
    /// the application `provider`, and this device's own through its dispatch, admitted by the
    /// same grants ([`providers`]). `answers` decides no grant itself.
    pub fn provide(
        &self,
        provider: &'static str,
        answers: Arc<dyn tilo_actions::remote::ActionProvider + Send + Sync>,
    ) {
        self.inner
            .jobs
            .providers
            .provide(provider, provider, providers::Reach::Devices, answers);
    }

    /// [`Self::provide`] for a device's own provider listed under the app `app`, whose grants
    /// decide what is asked of it: named apart from that app, so a caller tells it from the app's
    /// own (a change through it shows no window of the app).
    pub fn provide_under(
        &self,
        provider: &'static str,
        app: &'static str,
        answers: Arc<dyn tilo_actions::remote::ActionProvider + Send + Sync>,
    ) {
        self.inner
            .jobs
            .providers
            .provide(provider, app, providers::Reach::Devices, answers);
    }

    /// [`Self::provide`] for a provider that is the installed app `app`'s own code, which this
    /// device runs for it under its grants: the app's own calls of it are its own
    /// ([`providers::Providers::provide_own`]).
    pub fn provide_own(
        &self,
        provider: &'static str,
        app: &'static str,
        answers: Arc<dyn tilo_actions::remote::ActionProvider + Send + Sync>,
    ) {
        self.inner
            .jobs
            .providers
            .provide_own(provider, app, providers::Reach::Devices, answers);
    }

    /// Answer the reads of `app` with `reads` from now on: a resource of this device's own (where
    /// its folders stand, the styles its packages offer), read in the person's own workspace by
    /// this device's own person and, as `readers` says, by whoever else that workspace lets read
    /// it ([`record_reads::RecordReads`]).
    pub fn publish_own(
        &self,
        app: &'static str,
        readers: OwnReaders,
        reads: Arc<dyn tilo_actions::remote::ResourceReads>,
    ) {
        self.inner
            .own_readings
            .write_recover()
            .insert(app, (readers, reads));
    }

    /// What answers the reads of `app`, when it is a resource of this device's own, and who reads
    /// it.
    pub(crate) fn own_reading(
        &self,
        app: &str,
    ) -> Option<(OwnReaders, Arc<dyn tilo_actions::remote::ResourceReads>)> {
        self.inner.own_readings.read_recover().get(app).cloned()
    }

    /// The providers registered on this device ([`Self::provide`]): the one registry this device's
    /// dispatch and its action service reach them in.
    #[must_use]
    pub fn providers(&self) -> providers::Providers {
        self.inner.jobs.providers.clone()
    }

    /// Hand this service the language runtime the daemon's program mounted
    /// ([`crate::workspaces::WorkspaceServices`]): from now on its own roles read and change
    /// the records of the tilolang apps built into the build, offer the styles the device's
    /// installed packages declare, and write rich text through it. Called once, as the service
    /// is configured.
    ///
    /// A built-in tilolang app's record is written with no package installed, so its types and
    /// verbs are named here, as an installed app's surface names them: the store judges its
    /// writes by them from the moment the runtime is mounted.
    ///
    /// # Errors
    /// A built-in app's surface does not compile: the service cannot judge its records.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn provide_tilolang(&self, tilolang: crate::tl_records::Tilolang) -> Result<(), String> {
        for (app, bytes) in tilolang.records.surfaces() {
            packaged_model::keep_built_in_surface(&self.inner.host.surfaces, &app, &bytes)?;
        }
        let _ = self.inner.tilolang.set(tilolang);
        Ok(())
    }

    /// Decide who reads a record served here with no window open (a built-in app's page, rows
    /// and history) by `may_read`, the decision search makes of each of its results.
    #[cfg(feature = "content")]
    pub fn decide_record_reads_by(&self, may_read: tilo_workspace_search::MayRead) {
        let _ = self.inner.record_reads.set(may_read);
    }

    /// Whether `caller` reads `app`'s record `record` of `workspace`, as decided
    /// ([`Self::decide_record_reads_by`]).
    ///
    /// # Errors
    /// The read is refused, saying nothing of the record.
    ///
    /// # Panics
    /// The program served a record before it decided who reads records.
    #[cfg(feature = "content")]
    #[expect(clippy::expect_used, reason = "a wiring bug of the program")]
    pub async fn may_read_record(
        &self,
        caller: &tilo_actions::remote::Caller,
        workspace: &str,
        app: &str,
        record: &str,
    ) -> Result<(), tilo_actions::remote::ActionCallError> {
        let decided = self.inner.record_reads.get();
        let may_read = decided.expect("records are read once decided");
        let key = tilo_workspace_search::IndexKey::new(app, workspace, record);
        let refused = tilo_actions::remote::ActionCallError::Refused {
            reason: tilo_actions::remote::RESOURCE_READ_REFUSED.into(),
        };
        may_read(caller, &key).await.then_some(()).ok_or(refused)
    }

    /// Start apps with no window through `starts` from now on: the app's process opens the
    /// record a call names, so an action on a record no window shows still runs in its app.
    pub fn start_apps_with(&self, starts: AppStarts) {
        let _ = self.inner.app_starts.set(starts);
    }

    /// How this host starts an app with no window on a record, where its program can.
    #[cfg(feature = "agents")]
    pub(crate) fn app_starts(&self) -> Option<&AppStarts> {
        self.inner.app_starts.get()
    }

    /// The language runtime this service's program mounted, where one did.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn tilolang(&self) -> Option<crate::tl_records::Tilolang> {
        self.inner.tilolang.get().cloned()
    }

    /// Answer the workspaces' governance actions their member devices ask on the device action
    /// service through `governance`.
    pub(crate) fn govern_device_actions_with(&self, governance: std::sync::Weak<actions::Shared>) {
        self.inner.jobs.govern_with(governance);
    }

    /// What this device answers a device of its workspaces on the device action service: the
    /// turns of work it takes, and the workspaces' governance. A device whose session answers that
    /// service in the host's place hands these requests here.
    #[must_use]
    pub fn device_actions(&self) -> Arc<dyn tilo_actions::remote::ActionProvider + Send + Sync> {
        device_actions::Answers::over(Arc::clone(&self.inner.jobs))
    }

    /// Workspace UUIDs, each sent after a governance decision on that workspace was
    /// committed and published. A slow receiver may lag; it then re-reads.
    #[must_use]
    pub fn governance_changes(&self) -> tokio::sync::broadcast::Receiver<String> {
        self.inner.changes.subscribe()
    }

    /// What moves whenever a workspace is held here that was not before, or is hosted here that
    /// was held as a member copy before: what a follower of what the workspaces name reads again
    /// on, a device that enters its person's workspace after it started among them, and what a
    /// login waiting on a workspace handed to this device hears.
    #[must_use]
    pub fn holds_changed(&self) -> tokio::sync::watch::Receiver<u64> {
        self.inner.readings.holds()
    }

    /// Resolves once `workspace` is held here, as what a founding waits for rather than looking
    /// again: a workspace created, adopted or entered is taken into the held workspaces before
    /// this answers.
    ///
    /// # Errors
    /// This service stopped before it held `workspace`: the part that starts next holds it.
    pub async fn workspace_kept(&self, workspace: &str) -> Result<(), String> {
        let mut kept = self.inner.kept_workspaces.subscribe();
        loop {
            if self.inner.workspaces.contains_key(workspace) {
                return Ok(());
            }
            if self.stopped() {
                return Err(stopped_before_held());
            }
            if kept.changed().await.is_err() {
                return Err(stopped_before_held());
            }
        }
    }

    /// `envelopes`, this device's write of `record`, numbered from its line's reservation.
    ///
    /// # Errors
    ///
    /// The device could not sign.
    pub(crate) fn number_envelopes(
        &self,
        peer: &tilo_peer_state::StatePeer,
        (workspace, app, document, author): (WorkspaceId, &str, &str, [u8; 32]),
        signer: &dyn collab_types::signer::DeviceSigner,
        envelopes: &mut [collab_types::SignedOp],
    ) -> Result<(), String> {
        let floor = peer.replay_floor(app, document, &author);
        let count = u64::try_from(envelopes.len()).unwrap_or(u64::MAX);
        let start = self.inner.store.reserve_sequence(
            workspace,
            tilo_peer_state::store::Lineage::of(app, document, author),
            floor,
            count,
        );
        // Signed here, once: an envelope is drafted unsigned, and this is where it takes the
        // number its signature names and is signed as this device's write of the record.
        for (drafted, envelope) in envelopes.iter_mut().enumerate() {
            let seq = start.saturating_add(u64::try_from(drafted).unwrap_or(u64::MAX));
            envelope.seq = seq;
            collab_types::sign_op(envelope, signer).map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    /// Hand back the numbers [`Self::number_envelopes`] gave `envelopes`, this device's write of
    /// `record`, which it drops before any of it is kept (it was refused, or is made again once
    /// the keys it waits for are here): the record's next write takes them again.
    pub(crate) fn unnumber_envelopes(
        &self,
        line: (WorkspaceId, &str, &str, [u8; 32]),
        envelopes: &[collab_types::SignedOp],
    ) {
        let Some(first) = envelopes.first() else {
            return;
        };
        self.unnumber(
            line,
            first.seq,
            u64::try_from(envelopes.len()).unwrap_or(u64::MAX),
        );
    }

    /// [`Self::unnumber_envelopes`] for a caller that kept the numbers rather than the envelopes:
    /// the first number [`Self::number_envelopes`] gave and how many it gave.
    pub(crate) fn unnumber(
        &self,
        (workspace, app, document, author): (WorkspaceId, &str, &str, [u8; 32]),
        first: u64,
        count: u64,
    ) {
        self.inner.store.release_sequence(
            workspace,
            tilo_peer_state::store::Lineage::of(app, document, author),
            first,
            count,
        );
    }

    /// Each write to a record a workspace held here took in: a member's write to
    /// a workspace hosted here, and every write the device serving a
    /// member copy here sends it, and this device's own writes into a member
    /// copy. A slow receiver may lag, and then reads again every record it
    /// follows: a write it missed is in the copy, never told again.
    #[must_use]
    pub fn document_writes(&self) -> tokio::sync::broadcast::Receiver<ResourceWrite> {
        self.inner.document_writes.subscribe()
    }

    /// How many writes `workspace`'s list of its agents has begun here: a list read when this
    /// was lower is behind it, and an agent it names may have been retired since.
    #[must_use]
    pub fn agents_written(&self, workspace: &str) -> u64 {
        self.inner
            .agents_written
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(workspace)
            .copied()
            .unwrap_or(0)
    }

    /// Count a write of `app`'s record `record` in `workspace` that begins now, when it is the
    /// workspace's list of its agents ([`Self::agents_written`]).
    pub(crate) fn begins_write(&self, workspace: &str, app: &str, record: &str) {
        let write = ResourceWrite {
            workspace: workspace.to_owned(),
            app: app.to_owned(),
            record: record.to_owned(),
            together: std::sync::Arc::default(),
        };
        if write.is_agents_list() {
            self.inner
                .agents_written
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .entry(workspace.to_owned())
                .and_modify(|count| *count = count.saturating_add(1))
                .or_insert(1);
        }
    }

    /// Told whenever a write this device made to a member copy is noted, answered or refused.
    #[must_use]
    pub fn member_writes_answered(&self) -> tokio::sync::watch::Receiver<u64> {
        self.inner.member.answers_changed()
    }

    /// `app`'s record `record` of `workspace` as the workspace's store holds it, saved; a
    /// document the store placed ([`collab_types::is_store_document`]) by its own id. A document
    /// the workspace keeps outside its store, which the device's own roles write (the desktop's
    /// layout), reads as this device reads it ([`Self::own_read`]). `None` for a record held in
    /// neither.
    ///
    /// # Errors
    ///
    /// The workspace is not held here, the record's document does not read, or it is still
    /// arriving.
    pub async fn resource_document(
        &self,
        workspace: &str,
        app: &str,
        record: &str,
    ) -> Result<Option<Vec<u8>>, CollaborationError> {
        self.resource_document_for(workspace, app, record, self.service_reader())
            .await
    }

    async fn resource_document_for(
        &self,
        workspace: &str,
        app: &str,
        record: &str,
        device: resources::DeviceReader,
    ) -> Result<Option<Vec<u8>>, CollaborationError> {
        match self
            .document_after_for(workspace, app, record, &[], device)
            .await?
        {
            RecordRead::Kept(kept) => Ok(kept.map(KeptDocument::into_bytes)),
            RecordRead::Arriving => Err(CollaborationError::new(format!(
                "{record} of {app} is still arriving"
            ))),
        }
    }

    /// [`Self::resource_document`] for a reader that must not act on a record half arrived: the
    /// read answers [`RecordRead::Arriving`], and this waits on what carries the record in, a
    /// write of its route or a change of the workspace's keys, reading again when it wakes. Both
    /// are watched before the read, so a write or key that lands between the read and the wait
    /// still wakes it, and the wait ends when the caller's future does. A reader that asks of a
    /// join, or the port that answers peers, reads [`Self::resource_document_after`] instead.
    pub async fn resource_document_waiting(
        &self,
        workspace: &str,
        app: &str,
        record: &str,
    ) -> Result<Option<Vec<u8>>, CollaborationError> {
        let keys = self.device_keys();
        let mut keys_says = keys.is_some();
        let mut writes = self.document_writes();
        let mut keys_after = 0;
        loop {
            let changed = keys
                .as_ref()
                .filter(|_| keys_says)
                .map(|keys| keys.keys_changed(workspace, keys_after));
            match self
                .resource_document_after(workspace, app, record, &[])
                .await?
            {
                RecordRead::Kept(kept) => return Ok(kept.map(KeptDocument::into_bytes)),
                RecordRead::Arriving => {}
            }
            match arrival(changed, &mut writes, (workspace, app, record)).await {
                Woken::Keys(Some(after)) => keys_after = after,
                Woken::Keys(None) => keys_says = false,
                Woken::Wrote => {}
                Woken::Closed => {
                    return Err(CollaborationError::new(format!(
                        "{record} of {app} is arriving, and this workspace stopped before it did"
                    )));
                }
            }
        }
    }

    /// [`Self::resource_document`] for a reader that holds `since` of the record: the changes
    /// after those heads when the workspace holds all of them, else the whole record.
    ///
    /// # Errors
    ///
    /// As [`Self::resource_document`].
    pub async fn resource_document_after(
        &self,
        workspace: &str,
        app: &str,
        record: &str,
        since: &[automerge::ChangeHash],
    ) -> Result<RecordRead, CollaborationError> {
        self.document_after_for(workspace, app, record, since, self.service_reader())
            .await
    }

    async fn document_after_for(
        &self,
        workspace: &str,
        app: &str,
        record: &str,
        since: &[automerge::ChangeHash],
        device: resources::DeviceReader,
    ) -> Result<RecordRead, CollaborationError> {
        // Every read answers from the workspace's reading: its store and its copy, a command or a
        // read at a time. A write holds the workspace across what takes long (asking the key
        // service, a link), and the change read here was kept before the write told anyone of it.
        let reading = self.reading_now(workspace).await?;
        let surfaces = std::sync::Arc::clone(&self.inner.host.surfaces);
        // A record of a kind its app declares is the store's, read under the store's lock
        // ([`Self::read_held_store`]); one the store's index holds none of is not waited for at all.
        // The kind is `None` for a document of the store's own.
        let stored = if collab_types::is_store_document(record) {
            Some(None)
        } else {
            resources::stored_kind(&reading.store, &surfaces, app, record).map(Some)
        };
        if let Some(kind) = stored {
            let (root, record, held) = (reading.root.clone(), record.to_owned(), since.to_vec());
            let kept = self
                .read_held_store(&reading.store, move |store| match kind {
                    // The index that admitted the read can have changed. Check
                    // placement again under the lock that supplies the bytes.
                    None if !device.permits_document(store.index(), &record) => Some(None),
                    None => Some(resources::document_after_in(store, &root, &record, &held)),
                    Some(kind) if !device.permits_record(store.index(), &kind, &record) => {
                        Some(None)
                    }
                    Some(kind) => {
                        resources::record_after_in(store, &kind, &record, &held).map(Some)
                    }
                })
                .await;
            if let Some(kept) = kept {
                return Ok(RecordRead::Kept(kept));
            }
        }
        let held: Vec<[u8; 32]> = since.iter().map(|head| head.0).collect();
        match self
            .read_for(workspace, (app, record), &held, usize::MAX, device)
            .await
            .map_err(CollaborationError::new)?
        {
            tilo_peer_state::workspace_documents::DocumentRead::Whole { bytes, .. } => {
                Ok(RecordRead::Kept(Some(KeptDocument::Whole(bytes))))
            }
            tilo_peer_state::workspace_documents::DocumentRead::Changes {
                heads, bytes, ..
            } => Ok(RecordRead::Kept(Some(KeptDocument::After {
                heads: heads.into_iter().map(automerge::ChangeHash).collect(),
                changes: bytes,
            }))),
            tilo_peer_state::workspace_documents::DocumentRead::Unchanged(_) => {
                Ok(RecordRead::Kept(Some(KeptDocument::After {
                    heads: since.to_vec(),
                    changes: Vec::new(),
                })))
            }
            tilo_peer_state::workspace_documents::DocumentRead::Absent => {
                Ok(RecordRead::Kept(None))
            }
            // On its way: the keys that open it or the frames that complete it have not come.
            tilo_peer_state::workspace_documents::DocumentRead::Pending
            | tilo_peer_state::workspace_documents::DocumentRead::Arriving
            | tilo_peer_state::workspace_documents::DocumentRead::CheckpointPending
            | tilo_peer_state::workspace_documents::DocumentRead::Later => Ok(RecordRead::Arriving),
            // A listing's word for a record it holds is no document a reader asked for.
            tilo_peer_state::workspace_documents::DocumentRead::Held => Err(
                CollaborationError::new(format!("{record} of {app} is still arriving")),
            ),
        }
    }

    /// What `app`'s record `record` of `workspace` holds while nothing was written to its
    /// content: its indexed fields, as the store keeps them. A record of a kind its app declares
    /// is the store's from its first write, which may name its fields alone (a tilolang app's
    /// root, an item with no text of its own); [`Self::resource_document`] answers it once its
    /// content is written. `None` for a record the store holds nothing of.
    ///
    /// # Errors
    ///
    /// The workspace is not held here.
    pub async fn resource_fields(
        &self,
        workspace: &str,
        app: &str,
        record: &str,
    ) -> Result<Option<serde_json::Map<String, serde_json::Value>>, CollaborationError> {
        self.resource_fields_for(workspace, app, record, self.service_reader())
            .await
    }

    async fn resource_fields_for(
        &self,
        workspace: &str,
        app: &str,
        record: &str,
        device: resources::DeviceReader,
    ) -> Result<Option<serde_json::Map<String, serde_json::Value>>, CollaborationError> {
        if collab_types::is_store_document(record) {
            return Ok(None);
        }
        let reading = self.reading_now(workspace).await?;
        Ok(reading.fields(&self.inner.host.surfaces, app, record, device))
    }

    /// The store's document that holds `app`'s record `record` of `workspace` now: a record the
    /// store keeps with others of its kind is written as that document, so whoever follows the
    /// record follows its writes. `None` for a record the store holds nothing of, or a workspace
    /// not kept here.
    pub async fn resource_holder(
        &self,
        workspace: &str,
        app: &str,
        record: &str,
    ) -> Option<String> {
        if collab_types::is_store_document(record) {
            return None;
        }
        let reading = self.reading_now(workspace).await.ok()?;
        reading.holder(&self.inner.host.surfaces, app, record)
    }

    /// A host's internal index at one committed revision. Use this for
    /// related decisions that must agree, such as a task and its worker receipt.
    /// Like `store_held`, this is an unfiltered local read. A caller's access to
    /// any resource is still decided by the broker, never by this index.
    ///
    /// # Errors
    /// The workspace is unavailable on this device.
    #[cfg(feature = "agents")]
    pub async fn store_index(
        &self,
        workspace: &str,
    ) -> Result<Arc<tilo_resource_store::Index>, String> {
        self.reading_now(workspace)
            .await
            .map(|reading| reading.store.index())
            .map_err(|why| why.to_string())
    }

    /// Whether `workspace`'s store holds the resource `id` of `kind` now: false for a workspace
    /// not kept here.
    pub async fn store_holds(&self, workspace: &str, kind: &str, id: &str) -> bool {
        let Ok(reading) = self.reading_now(workspace).await else {
            return false;
        };
        reading.store.index().get(kind, id).is_some()
    }

    /// What the change `hash` of the resource store's document `doc` of `workspace` wrote: each
    /// resource, with what it holds as the change left it ([`tilo_resource_store::Store::wrote`]).
    /// None for a workspace not kept here.
    pub async fn store_wrote(
        &self,
        workspace: &str,
        doc: &str,
        hash: automerge::ChangeHash,
    ) -> Vec<tilo_resource_store::Wrote> {
        let Ok(reading) = self.reading_now(workspace).await else {
            return Vec::new();
        };
        if reading.document(doc).is_none() {
            return Vec::new();
        }
        reading.store().wrote(doc, hash)
    }

    /// Every resource of `workspace`'s store that `query` finds, by id, with what the store's
    /// index holds of it: the records this device holds, read for its own work (the agent
    /// engine's look round, a wait an automation ends).
    ///
    /// # Errors
    /// The workspace is not kept here: what is not read is never taken for gone.
    pub async fn store_found(
        &self,
        workspace: &str,
        query: collab_types::store::Query,
    ) -> Result<Vec<(String, collab_types::store::Indexed)>, String> {
        let reading = self
            .reading_now(workspace)
            .await
            .map_err(|error| error.to_string())?;
        Ok(reading.found(query))
    }

    /// The resource `id` of `kind` in `workspace`'s store, as the store's index holds it; none
    /// where this device holds no such resource.
    pub async fn store_held(
        &self,
        workspace: &str,
        kind: &str,
        id: &str,
    ) -> Option<collab_types::store::Indexed> {
        let reading = self.reading_now(workspace).await.ok()?;
        reading.store.index().get(kind, id).cloned()
    }

    /// The message `id` of `workspace`, as its own record holds it: who sent it and when, and
    /// the content of each file nested in it. `in_record` is the resource the turn that names it
    /// says it is nested in; a message nested elsewhere is not the one asked for. `None` where
    /// this device holds no such message, or no person sent it.
    pub async fn store_sent(
        &self,
        workspace: &str,
        in_record: &str,
        id: &str,
    ) -> Option<SentMessage> {
        let reading = self.reading_now(workspace).await.ok()?;
        let store = reading.store();
        let kind = store.index().kind_anywhere(id)?;
        let held = store.get(&kind, id, &|_| true)?;
        if !in_record.is_empty() && held.parent.as_deref() != Some(in_record) {
            return None;
        }
        let by = store.author_person(&kind, id)?;
        let at = store
            .version_end(&kind, id, false)
            .and_then(|made| made.stamp)
            .map(|stamp| stamp.at)
            .unwrap_or_default();
        // A file a message carries is `Attached { name, media, size, blob }`, its content named
        // by `tilo-blob://<hash>`: the address the turn is told it at. Only what its sender
        // attached is theirs to share; a file someone else nested in it later is not.
        let carries = store
            .nested(&kind, id)
            .into_iter()
            .filter(|(kind, file, _)| store.author_person(kind, file).as_ref() == Some(&by))
            .filter_map(|(_, _, file)| match file.scalar("blob") {
                collab_types::store::Value::Text(blob) => Some(
                    blob.strip_prefix(tilo_content::BLOB_SCHEME)
                        .unwrap_or(&blob)
                        .to_owned(),
                ),
                _ => None,
            })
            .filter(|hash| !hash.is_empty())
            .collect();
        drop(store);
        Some(SentMessage { by, at, carries })
    }

    /// The resources of `workspace` whose fields name the content at `address` (its lowercase
    /// hash, [`tilo_actions::named_content`]) and whose readers include `reader` (a person's key,
    /// hex) as the workspace's governance has them now, each by the app that keeps it, its kind
    /// and its id. Read from the store's index of what each resource names, as every write leaves
    /// it: whoever may read one of them may read that content by its address, and nobody else.
    /// None where this device does not hold the workspace, or nothing `reader` reads names it.
    /// Asked from another device, a resource that stays on this device names nothing.
    pub async fn store_naming_content(
        &self,
        workspace: &str,
        reader: &str,
        address: &str,
        asked: Asked,
    ) -> Vec<NamingResource> {
        let Ok(reading) = self.reading_now(workspace).await else {
            return Vec::new();
        };
        let mut named = BTreeSet::new();
        self.naming_content_in(&reading, reader, address, asked, &mut |app, kind, id| {
            named.insert((app.to_owned(), kind.to_owned(), id.to_owned()));
            false
        });
        named
            .into_iter()
            .map(|(app, kind, id)| NamingResource { app, kind, id })
            .collect()
    }

    /// Whether `reads` reads one of the resources [`Self::store_naming_content`] lists, each
    /// handed to it by its app, kind and id until one is read: a hash many resources name costs
    /// as little as the first one read. False where this device does not hold the workspace.
    pub async fn store_reads_named_content(
        &self,
        workspace: &str,
        reader: &str,
        address: &str,
        asked: Asked,
        reads: &mut (dyn FnMut(&str, &str, &str) -> bool + Send),
    ) -> bool {
        let Ok(reading) = self.reading_now(workspace).await else {
            return false;
        };
        self.naming_content_in(&reading, reader, address, asked, reads)
    }

    /// [`Self::store_reads_named_content`] from `reading`, the copy a link's answer holds already:
    /// read without the workspace's lock, on a thread of its own. Asked from another device, a
    /// resource whose readers stay on this device ([`collab_types::Readers::Device`]) names
    /// nothing: its person reads it here alone, never on another device of theirs.
    fn naming_content_in(
        &self,
        reading: &readings::Reading,
        reader: &str,
        address: &str,
        asked: Asked,
        reads: &mut (dyn FnMut(&str, &str, &str) -> bool + Send),
    ) -> bool {
        let device = match asked {
            Asked::Here => self.service_reader(),
            Asked::FromAnotherDevice => resources::DeviceReader::default(),
        };
        let may_read = resources::may_read_in(reading, reader, device);
        let kinds = self.inner.host.surfaces.kinds();
        let store = reading.store();
        // A resource whose kind no app here declares is decided by no app's rules: it names
        // nothing anyone reads by its address.
        store
            .naming_content_each(address, &may_read)
            .any(|(kind, id)| {
                kinds
                    .iter()
                    .find(|(_, known)| known.as_str() == kind)
                    .is_some_and(|(app, _)| reads(app, kind, id))
            })
    }

    /// The `(app, record)` of every record of `workspace` the host's copy
    /// holds readable: in the clear, or sealed under channels this server
    /// takes part in ([`Self::resource_document`] opens those).
    ///
    /// # Errors
    ///
    /// The workspace is not hosted here.
    pub async fn document_routes(
        &self,
        workspace: &str,
    ) -> Result<Vec<(String, String)>, CollaborationError> {
        let state = self.workspace(workspace).await?;
        let hosted = state.lock().await;
        let mut routes = hosted.peer().plaintext_routes();
        if hosted.seals() {
            routes.extend(hosted.peer().sealed_routes());
        }
        drop(hosted);
        Ok(routes)
    }

    /// [`Self::document_routes`] and the records the workspace's store keeps.
    ///
    /// # Errors
    /// As [`Self::document_routes`].
    pub async fn workspace_document_routes(
        &self,
        workspace: &str,
    ) -> Result<Vec<(String, String)>, CollaborationError> {
        let state = self.workspace(workspace).await?;
        let mut hosted = state.lock().await;
        let mut routes = hosted.peer().plaintext_routes();
        if hosted.seals() {
            routes.extend(hosted.peer().sealed_routes());
        }
        // The records the workspace's store keeps, by their app and id.
        {
            let store = self.store_of(&mut hosted);
            for (app, kind) in self.inner.host.surfaces.kinds() {
                routes.extend(store.ids_of(&kind).map(|id| (app.clone(), id.to_owned())));
            }
        }
        drop(hosted);
        Ok(routes)
    }

    /// Every workspace this service left closed as it opened, by id, with the file that would
    /// not read and why: each stays on disk exactly as it was, and no other workspace waits on
    /// it. Empty for a service whose every workspace opened.
    #[must_use]
    pub fn closed(&self) -> std::collections::BTreeMap<String, ClosedWorkspace> {
        self.inner.closed.lock_recover().clone()
    }

    /// [`Self::closed`]'s entry for `workspace`: why it stays closed, when its record did not
    /// read.
    #[must_use]
    pub fn closed_workspace(&self, workspace: &str) -> Option<ClosedWorkspace> {
        self.inner.closed.lock_recover().get(workspace).cloned()
    }

    /// What `workspace` is answered with where this device holds no copy of it: that it did not
    /// open, for one a restart left closed here, and otherwise that it is not here.
    fn missing_or_closed(&self, workspace: &str) -> String {
        self.closed_workspace(workspace).map_or_else(
            || "this device does not have that workspace".to_owned(),
            |closed| Self::did_not_open(workspace, &closed.reason),
        )
    }

    /// What a person reads when `workspace`, which is here on this device, does not open: one
    /// wording for every path that finds one it cannot open, made again over it included. `why`
    /// is what kept it from opening, which names a file and a version no person can act on, so
    /// it is logged and not shown. A deletion gives it only where the workspace's list admits the
    /// caller ([`Self::lists_to`]), and anyone else hears what a workspace that is not here is
    /// answered with; the page's other calls answer with it before they ask who is calling.
    fn did_not_open(workspace: &str, why: &str) -> String {
        tracing::warn!(
            %workspace,
            %why,
            "a workspace that is here does not open, and its files stay as they are"
        );
        crate::i18n::message(
            None,
            "workspace-did-not-open",
            &tilo_history::FluentArgs::new(),
        )
    }

    /// Record `workspace`, whose record `file` did not read for `reason`, as closed: what this
    /// service reports and refuses to make again over those files.
    pub(super) fn closed_workspace_at(&self, workspace: &str, file: PathBuf, reason: String) {
        tracing::error!(
            %workspace,
            file = %file.display(),
            %reason,
            "a workspace's record could not be read: it stays closed on disk as it is, and the \
             other workspaces serve"
        );
        self.inner
            .closed
            .lock_recover()
            .insert(workspace.to_owned(), ClosedWorkspace { file, reason });
    }

    /// The state of `workspace` as this host holds it now: what a channel
    /// service reads who may read the workspace's channels from, and what a record's read
    /// answers from.
    pub async fn state(&self, workspace: &str) -> Option<StatePeer> {
        // The workspace's copy answers without its lock, as every read does: a write holds the
        // workspace across what takes long, and every read of a record and every agent's look
        // would otherwise wait for it.
        let reading = self.reading_now(workspace).await.ok()?;
        Some(reading.replica.read(StatePeer::clone))
    }

    /// Cheap `Arc`-shared snapshot of `workspace`'s [`StatePeer`] without deep-cloning
    /// the Automerge document on every read-only authorization check.
    pub(super) async fn state_snapshot(&self, workspace: &str) -> Option<Arc<StatePeer>> {
        let reading = self.reading_now(workspace).await.ok()?;
        Some(reading.replica.snapshot())
    }

    /// `workspace` as governance records it now.
    ///
    /// # Errors
    ///
    /// The workspace is not hosted here.
    pub async fn summary(&self, workspace: &str) -> Result<WorkspaceSummary, CollaborationError> {
        let hosted = self.workspace(workspace).await?;
        let hosted = hosted.lock().await;
        Ok(self.people(&hosted))
    }

    /// `hosted`'s people as every list showing them has them: the ones its
    /// governance has, its owner among them — without this host's own person
    /// where it runs workspaces of people's own and this one is no workspace of
    /// theirs ([`Self::member_list_without`]).
    fn people(&self, hosted: &HostedWorkspace) -> WorkspaceSummary {
        let mut summary = hosted.summary();
        self.without_host(hosted.workspace(), &mut summary);
        summary
    }

    /// `summary` of `workspace`, with this host's own person left out where it runs workspaces of
    /// people's own and this one is no workspace of theirs ([`Self::member_list_without`]).
    fn without_host(&self, workspace: &str, summary: &mut WorkspaceSummary) {
        let Some(host) = self.member_list_without(workspace) else {
            return;
        };
        summary
            .members
            .retain(|member| member.id.person_id() != Some(host.as_str()));
        summary
            .devices
            .retain(|id, _| id.person_id() != Some(host.as_str()));
    }

    /// The one person a listing of `workspace`'s people leaves out: this host's own person, where
    /// it keeps the workspace as another person's own. There the host runs it for them and is no
    /// person of theirs, though its device founded it. Anywhere else the host's person is a member
    /// as any other: in a workspace they joined, and in their own after they hand it on.
    fn member_list_without(&self, workspace: &str) -> Option<String> {
        let host = self.inner.host.cert.user_public_key;
        let owner = self.own()?.person_of(workspace)?;
        (owner != host).then(|| hex::encode(host))
    }

    /// `workspace` as a listing names it: its name and generation, read
    /// without its people.
    ///
    /// # Errors
    ///
    /// The workspace is not hosted here.
    pub async fn listing_of(
        &self,
        workspace: &str,
    ) -> Result<WorkspaceListing, CollaborationError> {
        Ok(self.workspace(workspace).await?.lock().await.listing())
    }

    /// Every person `workspace`'s governance has, by person (hex root), with the
    /// workspace's governance generation: its owner among them, also where the owner is
    /// this host's own person. What the server decides who acts here by, an agent through
    /// the person it acts for, never what [`Self::membership`] shows a person: that leaves the
    /// server's own account out.
    ///
    /// # Errors
    ///
    /// The workspace is not hosted here.
    pub async fn kept_membership(
        &self,
        workspace: &str,
    ) -> Result<(u64, std::collections::BTreeMap<String, MemberMark>), CollaborationError> {
        let now = tilo_clock::wall();
        let state = self.workspace(workspace).await?;
        let hosted = state.lock().await;
        let reader = self.own_reader();
        let policy = hosted.peer().permissions(reader, now)?.policy;
        let people = hosted.summary();
        drop(hosted);
        Ok((
            people.generation,
            Self::marks(people, |person| policy.is_blocked(person)),
        ))
    }

    /// Every person `workspace` has, as [`Self::people`] lists them, by person
    /// (hex root), with the workspace's governance generation: its owner among
    /// them, also where the owner is this host's own person.
    ///
    /// # Errors
    ///
    /// The workspace is not hosted here.
    pub async fn membership(
        &self,
        workspace: &str,
    ) -> Result<(u64, std::collections::BTreeMap<String, MemberMark>), CollaborationError> {
        let now = tilo_clock::wall();
        let state = self.workspace(workspace).await?;
        let hosted = state.lock().await;
        let reader = self.own_reader();
        let policy = hosted.peer().permissions(reader, now)?.policy;
        let people = self.people(&hosted);
        drop(hosted);
        Ok((
            people.generation,
            Self::marks(people, |person| policy.is_blocked(person)),
        ))
    }

    /// `people` as [`Self::membership`] and [`Self::kept_membership`] answer them: each
    /// person's role, whether they were removed, and whether the host's policy keeps them
    /// out now (`banned`).
    fn marks(
        people: WorkspaceSummary,
        banned: impl Fn(&str) -> bool,
    ) -> std::collections::BTreeMap<String, MemberMark> {
        people
            .members
            .into_iter()
            .map(|member| {
                let person = member.id.person_id().unwrap_or_default().to_owned();
                let role = match member.role {
                    Some(_) if member.administrator => "owner",
                    Some(role) => role.key(),
                    None => "",
                };
                let mark = MemberMark {
                    role: role.to_owned(),
                    removed: member.removed,
                    banned: banned(&person),
                };
                (person, mark)
            })
            .collect()
    }

    /// Carry this device's writes of a record on `thread`'s runtime from now on
    /// ([`WorkspacesInner::record_writes`]): the runtime of the service's writes thread, which
    /// nothing else drives. The first embedder to name one decides it. The thread itself is kept
    /// here, not only its runtime: a copy of these workspaces outlives the service that started
    /// it, and a write made through the copy is still one a thread has to run.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn carry_record_writes_on(&self, thread: std::sync::Arc<WritesThread>) {
        let _ = self.inner.record_writes.set(Some(thread));
    }

    /// The runtime an embedder named for this device's writes of a record
    /// ([`WorkspacesInner::record_writes`]), when it named one.
    #[cfg(not(target_arch = "wasm32"))]
    fn named_writes_runtime(&self) -> Option<tokio::runtime::Handle> {
        self.inner
            .record_writes
            .get()
            .and_then(|named| named.as_ref())
            .map(|thread| thread.runtime())
    }

    /// [`Self::named_writes_runtime`] where this device keeps no thread of its own.
    #[cfg(target_arch = "wasm32")]
    fn named_writes_runtime(&self) -> Option<tokio::runtime::Handle> {
        self.inner.record_writes.get().cloned().flatten()
    }

    /// The runtime a record's writes are carried on: the one the embedder named, else this host's
    /// own writes thread, else the reactor that asks. A host that keeps workspaces without a
    /// [`crate::service::WorkspaceService`] — a device's daemon — starts its own thread here, so a
    /// write never runs on the runtime that asked for it.
    #[must_use]
    pub(crate) fn record_writes_runtime(&self) -> Option<tokio::runtime::Handle> {
        self.named_writes_runtime()
            .or_else(|| self.own_writes_runtime())
            .or_else(|| tokio::runtime::Handle::try_current().ok())
    }

    /// The runtime of this host's own writes thread ([`WorkspacesInner::own_writes`]), started on
    /// the first write that needs one: a thread nothing else uses, so a write that waits on the
    /// key service, a link or the disk finishes whatever the thread that asked it is waiting for.
    #[cfg(not(target_arch = "wasm32"))]
    fn own_writes_runtime(&self) -> Option<tokio::runtime::Handle> {
        self.inner
            .own_writes
            .get_or_init(|| {
                WritesThread::start()
                    .inspect_err(|error| {
                        tracing::warn!(%error, "the workspace service's writes thread did not start");
                    })
                    .ok()
            })
            .as_ref()
            .map(WritesThread::runtime)
    }

    /// A page's writes are kept on the page's own runtime, which drives what it awaits.
    #[cfg(target_arch = "wasm32")]
    fn own_writes_runtime(&self) -> Option<tokio::runtime::Handle> {
        None
    }

    /// The reads the store's locked reads are carried on ([`ReadsThreads`]), started with the
    /// first; `None` where none could start, and the caller reads itself.
    #[cfg(not(target_arch = "wasm32"))]
    fn reads_threads(&self) -> Option<Reads> {
        self.inner
            .reads
            .get_or_init(|| {
                ReadsThreads::start()
                    .inspect_err(|error| {
                        tracing::warn!(%error, "the workspace service's reads threads did not start");
                    })
                    .ok()
            })
            .as_ref()
            .map(ReadsThreads::reads)
    }

    /// The runtime the reads of a store that take its lock are carried on ([`ReadsThreads`]),
    /// started with the first; `None` where none could start, and the caller reads itself.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn reads_runtime(&self) -> Option<tokio::runtime::Handle> {
        self.reads_threads().map(|reads| reads.runtime())
    }

    /// `read`, a read of a store that takes its lock, made on the reads threads
    /// ([`Self::reads_runtime`]) and answered here. A write holds the store's lock while it
    /// commits, and the thread that asks may be one every app's commands wait on: the read waits
    /// for the write there, never here. Where no reads thread runs, or theirs is ending, it is
    /// read here.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) async fn carry_read<T: Send + 'static>(
        &self,
        read: impl FnOnce() -> T + Send + 'static,
    ) -> T {
        let Some(threads) = self.reads_threads() else {
            return read();
        };
        match threads.carry(read) {
            CarriedRead::Here(answer) => answer,
            CarriedRead::Spawned(spawned) => match spawned.await {
                Ok(answer) => answer,
                Err(error) => std::panic::resume_unwind(error.into_panic()),
            },
        }
    }

    /// `read` of `store`, made under the store's lock. A thread that waits for no store
    /// ([`waits_for_no_store`]), one every app's commands wait on, has every such read made on
    /// the reads threads ([`Self::carry_read`]) and goes on with other work: the read may wait
    /// for a write that holds the store, and reading itself (a page of records decrypted, a
    /// document's changes) takes seconds right after a start, while the store's first reads
    /// fill what it keeps. Any other thread reads here, at once where no one holds the store, or
    /// waits for the write here, as every read of the store did: a caller that blocks its thread
    /// on another one's answer finds that thread's reads made, not parked behind it.
    async fn read_held_store<T: Send + 'static>(
        &self,
        store: &std::sync::Arc<shared_store::SharedStore>,
        read: impl for<'a> FnOnce(&mut shared_store::StoreGuard<'a>) -> T + Send + 'static,
    ) -> T {
        if !WAITS_FOR_NO_STORE.get() {
            if let Some(mut held) = store.try_lock() {
                return read(&mut held);
            }
            return read(&mut store.lock());
        }
        let store = std::sync::Arc::clone(store);
        self.carry_read(move || read(&mut store.lock())).await
    }

    /// A page reads on its own runtime, which drives what it awaits: `read` is read here.
    #[cfg(target_arch = "wasm32")]
    #[allow(clippy::unused_async, reason = "the same call as the native build's")]
    pub(crate) async fn carry_read<T: Send + 'static>(
        &self,
        read: impl FnOnce() -> T + Send + 'static,
    ) -> T {
        read()
    }

    /// Carry `work`, this device's write of a record, on the runtime the service named for its
    /// writes ([`WorkspacesInner::record_writes`]) and answer what it answered. A write waits on
    /// the key service or a link, and the reactor that asked for it may be the very thread that
    /// has to run what it awaits — the daemon answering the call this write belongs to: on the
    /// writes thread the write never needs the thread that asked. Where the service named none,
    /// its reactor is all there is, and `work` is awaited where it is.
    ///
    /// # Errors
    /// `work`'s refusal, or the service stopping before it answered.
    pub(crate) async fn carry_write<T: Send + 'static>(
        &self,
        work: impl std::future::Future<Output = Result<T, String>> + Send + 'static,
    ) -> Result<T, String> {
        match self.named_writes_runtime() {
            Some(runtime) => runtime
                .spawn(work)
                .await
                .map_err(|_| "the workspace service stopped before it answered".to_owned())?,
            None => work.await,
        }
    }

    pub async fn workspace(
        &self,
        workspace: &str,
    ) -> Result<Arc<AsyncMutex<HostedWorkspace>>, CollaborationError> {
        // A copy of the service the part that served on it left behind builds nothing more: a
        // change numbered here would take a number the part that starts next gives one of its
        // own, and the workspace would keep two changes at one (device, number) for good.
        if self.stopped() {
            return Err(CollaborationError::new(
                "this device's workspace service has stopped; its next part holds it",
            ));
        }
        let held = self.inner.workspaces.get(workspace);
        if let Some(held) = held {
            return Ok(held);
        }
        if let Some(woken) = self
            .wake(workspace)
            .await
            .map_err(|why| CollaborationError::new(Self::did_not_open(workspace, &why)))?
        {
            return Ok(woken);
        }
        // A workspace this service did not open because its record did not read is not one it
        // never had: whoever asks for it hears why it does not open.
        match self.closed_workspace(workspace) {
            Some(closed) => Err(CollaborationError::new(Self::did_not_open(
                workspace,
                &closed.reason,
            ))),
            None => Err(collaboration::not_here()),
        }
    }

    /// Hold the workspace, admitting only the members its signed list names,
    /// and follow its members' writes: create the records they start and keep the
    /// host's copy of the others current.
    ///
    /// Members' changes stay retained as signed tails: members write directly,
    /// not through the host, so the owner-baseline selection that retires
    /// a native owner's covered tails does not apply.
    #[expect(
        clippy::significant_drop_tightening,
        reason = "the workspace is configured under one lock so no subscriber sees it half bound"
    )]
    async fn bind(&self, hosted: &HostedWorkspace) -> Result<(), String> {
        let host = &self.inner.host;
        let workspace = hosted.workspace().to_owned();
        let workspace_id = hosted.workspace_id();
        let runtime_state = crate::workspace_io::get_or_initialize(
            &host.workspaces,
            host.access.state_root().to_path_buf(),
            workspace_id,
            crate::registry::MAX_HELD_WORKSPACES,
        )
        .await
        .map_err(|error| error.to_string())?;
        let mut runtime = runtime_state.lock().await;
        runtime.workspace_authority = Some(WorkspaceAuthority {
            workspaces: Arc::downgrade(&self.inner),
            workspace: workspace.clone(),
        });
        if !runtime.followed {
            runtime.followed = true;
            self.follow(workspace);
        }
        Ok(())
    }

    /// Replay what the device store keeps each time an app surface arrives, on a
    /// copy this device hosts or a member's copy alike: the writes held for it,
    /// those let go past the held queue's bound included, are taken in then
    /// rather than when the next write lands.
    fn follow(&self, workspace: String) {
        let workspaces = Arc::downgrade(&self.inner);
        let mut arrivals = crate::surfaces::arrivals();
        arrivals.mark_unchanged();
        let name = workspace.clone();
        let handle = tokio::spawn(async move {
            while arrivals.changed().await.is_ok() {
                let Some(inner) = workspaces.upgrade() else {
                    break;
                };
                (Self { inner }).replay_soon(workspace.clone());
            }
        });
        self.track_workspace_task(&name, handle.abort_handle());
    }

    /// Replay what the server retains for `workspace` into the host's
    /// copy now: [`Self::replay_soon`] in the caller's own time. Answers a replayed write sealed
    /// under an epoch whose key this device does not hold yet, by the metadata naming that epoch.
    async fn replay(&self, workspace: &str) -> Option<collab_types::EncryptionMetadata> {
        self.inner
            .replays
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let Ok(state) = self.workspace(workspace).await else {
            return None;
        };
        let (workspace_id, peer) = {
            let hosted = state.lock().await;
            (hosted.workspace_id(), hosted.peer().clone())
        };
        let replayed = state.lock().await.replayed.clone();
        let retained = match self
            .inner
            .records
            .retained_settled(workspace_id, &replayed)
            .await
        {
            Ok(retained) => retained,
            Err(error) => {
                tracing::warn!(%workspace, %error, "hosted workspace did not replay what its members wrote");
                return None;
            }
        };
        #[cfg(feature = "device-keys")]
        self.found_retained(workspace, &state, &retained).await;
        // The governance an older write names is forked from the whole history: read ahead on a
        // copy of the state, with the workspace let go, so the writes and reads of everyone else
        // do not wait behind it while the replay judges them.
        let writes: Vec<(String, String, collab_types::SignedOp)> = retained
            .iter()
            .filter_map(|retained| {
                match neighbour_wire::NeighbourMsg::decode(&retained.body).ok()? {
                    neighbour_wire::NeighbourMsg::AppDocument {
                        app_id,
                        document_id,
                        envelope,
                        ..
                    } => Some((app_id, document_id, *envelope)),
                    _ => None,
                }
            })
            .collect();
        if !writes.is_empty()
            && let Err(error) = tokio::task::spawn_blocking(move || {
                peer.read_ahead(
                    writes
                        .iter()
                        .map(|(app, document, write)| (app.as_str(), document.as_str(), write)),
                );
            })
            .await
        {
            tracing::warn!(%workspace, %error, "the governance a replay judges by was not read ahead");
        }
        #[cfg(test)]
        replays::read(workspace, &retained);
        let mut hosted = state.lock().await;
        self.recall_retained(&mut hosted, retained, follow::Replayed::Marked)
            .await
    }

    /// Ask the key holders of `app`'s `record`'s channel in `workspace` to
    /// admit this host's device ([`Self::join_channel`]), apart from whatever
    /// asked for it: the group's answer arrives as another write of the
    /// workspace, which waits for the writes ahead of it, a notice in this
    /// one's queue included. Once it is admitted, what the server retains of
    /// the record is replayed ([`Self::replay_soon`]), so its copy starts
    /// from its first write. Asked once per record until the first answer.
    #[cfg(feature = "device-keys")]
    fn join_soon(&self, workspace: &mut HostedWorkspace, app: String, record: String) {
        // A store of the workspace's ciphertext is never let into its group.
        if self.holds_as_store(workspace) {
            return;
        }
        if !workspace.asking.insert((app.clone(), record.clone())) {
            return;
        }
        let name = workspace.workspace().to_owned();
        let workspaces = Arc::downgrade(&self.inner);
        tokio::spawn(async move {
            let Some(inner) = workspaces.upgrade() else {
                return;
            };
            let workspaces = Self { inner };
            // Still asking until what the channel's keys open is replayed:
            // whoever waits for them ([`Self::waits_for_keys`]) reads the
            // record once that is in the host's copy.
            if workspaces.join_keys(&name).await {
                let _ = workspaces.replay(&name).await;
            }
            let Ok(workspace) = workspaces.workspace(&name).await else {
                return;
            };
            workspace.lock().await.asking.remove(&(app, record));
        });
    }

    /// Whether this host waits to be let into the channel that seals `record`
    /// of `app` in `workspace`: it runs on a device that takes part in the
    /// workspace's channels, and holds none of that channel's keys yet. Once
    /// it holds them, every write of the record reaches it readable and is
    /// followed as it lands, so nothing about the record is worth asking
    /// again. It waits while it is let in and replays what the keys open.
    /// `false` for a workspace not hosted here.
    pub async fn waits_for_keys(&self, workspace: &str, app: &str, record: &str) -> bool {
        let Ok(state) = self.workspace(workspace).await else {
            return false;
        };
        let hosted = state.lock().await;
        #[cfg(feature = "device-keys")]
        let waits = hosted.seals()
            && (hosted.asking.contains(&(app.to_owned(), record.to_owned()))
                || !hosted.holds_keys().await);
        #[cfg(not(feature = "device-keys"))]
        let waits = {
            let _ = (&hosted, app, record);
            false
        };
        drop(hosted);
        waits
    }

    /// Take in `message` if it is a notice rather than a record write: an
    /// access request, a channel commit, the revocations an identity hello
    /// carries, or the workspace's topology. Hands a record write back.
    async fn absorb_notice(
        &self,
        workspace: &str,
        author: [u8; 32],
        message: neighbour_wire::NeighbourMsg,
        carried: Carried,
    ) -> Result<Option<neighbour_wire::NeighbourMsg>, String> {
        if message.governance_workspace().is_some() {
            self.take_governance(workspace, author, message, carried)
                .await?;
            return Ok(None);
        }
        match message {
            // The transport authenticated the author, but the entries are
            // the roots' own signatures: who carries them does not matter.
            neighbour_wire::NeighbourMsg::IdentityHello { revocations, .. } => {
                self.take_revocations(revocations).await
            }
            neighbour_wire::NeighbourMsg::SyncResp {
                workspace: ref named,
                ..
            } if named == workspace => self.take_members_change(workspace, author, message).await,
            // A resource's document is the store's, which hands any other write back.
            _ => return self.absorb_resources(workspace, author, message).await,
        }
        .map(|()| None)
    }

    /// Take in the record write `body` of `author`, which the device store
    /// keeps: it came over the workspace's link, or is replayed from the
    /// store ([`Self::absorb_carried`]).
    async fn absorb(&self, workspace: &str, author: [u8; 32], body: &[u8]) -> Result<(), String> {
        self.absorb_carried(workspace, author, body, Carried::Kept, false)
            .await
    }

    /// Hear every device whose frames this build does not take in for a reason the person is told
    /// of, by `hook`: another peer protocol, or member changes no operation signed. The daemon
    /// tells the person, once for each device and reason.
    pub fn observing_versions(&self, hook: std::sync::Arc<tilo_peer_state::direct::Versions>) {
        self.inner.versions.lock_recover().push(hook);
    }

    /// How many times this device's workspaces replayed what the store keeps
    /// for them: once each time an app surface arrives or a write let go can
    /// be taken in, so a count that keeps growing is a replay arming itself.
    #[cfg(feature = "test-support")]
    #[must_use]
    pub fn replays(&self) -> u64 {
        self.inner
            .replays
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// [`Self::absorb`] for a test that hands a member's device's write to the host as the
    /// workspace's link does.
    ///
    /// # Errors
    /// As [`Self::absorb`].
    #[cfg(any(feature = "test-support", all(test, feature = "apps")))]
    pub async fn absorb_member_write(
        &self,
        workspace: &str,
        author: [u8; 32],
        body: &[u8],
    ) -> Result<(), String> {
        self.absorb(workspace, author, body).await
    }

    /// Take in the record write `body` of `author`. A record the workspace lacks
    /// is created from it, if `author` is a device of an editor. A write to a
    /// record the workspace has updates this host's copy, written through to
    /// the workspace file soon after ([`Self::keep_soon`]).
    /// Note the app version a change's op names when this host does not keep it: the change is
    /// decided against the version its op names, the one this host runs the app with or one the
    /// workspace keeps for it ([`crate::surfaces`]), and what it lacks it asks the workspace's
    /// members for, holding the change until one answers. The record the version's change was
    /// written to is noted with it, so a member that reads the record reads the version's code
    /// ([`Self::content_answer_each`]).
    fn note_named_surface(
        &self,
        workspace: &str,
        app_id: &str,
        document: &str,
        surface: Option<&[u8; 32]>,
    ) {
        if let Some(surface) = surface
            && crate::surfaces::kept(app_id, &hex::encode(surface)).is_none()
        {
            self.note_missing_surface(workspace, app_id, document, &hex::encode(surface));
        }
    }

    /// The message `body` of `author` carries, or `None` when nothing of it is taken in here: a
    /// notice this host's own device made itself, or one handed to the host's notice service.
    ///
    /// Every member's record write reaches the host here, so this is where one that does not
    /// decode is reported (the content classifier reads the same body before it leaves it to
    /// this). The server's own device writes records through the workspace too: the actions it
    /// runs for members (a visitor linking their Discord account) are committed as that device,
    /// and the host's copy, which the workspace's bots read, must take them in like any
    /// member's. Its notices it made itself, so it has them already. A host told of its device's
    /// channel service retains its own device's channel governance like any member's, for the
    /// other key holders: the host keeps no channels to have it already.
    ///
    /// # Errors
    /// The body does not decode, or the notice it carries is not taken in.
    async fn carried_message(
        &self,
        workspace: &str,
        author: [u8; 32],
        body: &[u8],
        carried: Carried,
        own: [u8; 32],
    ) -> Result<Option<neighbour_wire::NeighbourMsg>, String> {
        let message = neighbour_wire::NeighbourMsg::decode(body)
            .map_err(|error| format!("a member's write does not decode: {error}"))?;
        if author == own && only_a_notice(&message) {
            return Ok(None);
        }
        // Asked for before anything takes the write: a store record's write is the store's, which
        // waits for the surface as the record's write does, and asks no one for it.
        if let neighbour_wire::NeighbourMsg::AppDocument {
            app_id,
            document_id,
            envelope,
            ..
        } = &message
        {
            self.note_named_surface(workspace, app_id, document_id, envelope.surface.as_ref());
        }
        self.absorb_notice(workspace, author, message, carried)
            .await
    }

    /// Take in the write `body` of `author`, which reached the host as `carried` says. `landed`
    /// says the workspace's link admitted it into the workspace's copy just now, before this: the
    /// copy changed by it, though taking it in here changes nothing more.
    async fn absorb_carried(
        &self,
        workspace: &str,
        author: [u8; 32],
        body: &[u8],
        carried: Carried,
        landed: bool,
    ) -> Result<(), String> {
        let host = &self.inner.host;
        let Some(message) = self
            .carried_message(
                workspace,
                author,
                body,
                carried,
                host.cert.device_public_key,
            )
            .await?
        else {
            return Ok(());
        };
        let neighbour_wire::NeighbourMsg::AppDocument {
            app_id,
            document_id,
            envelope,
            ..
        } = &message
        else {
            return Ok(());
        };
        let (app_id, document_id) = (app_id.clone(), document_id.clone());
        let held = self
            .workspace(workspace)
            .await
            .map_err(|error| error.to_string())?;
        let mut workspace = held.lock().await;
        let mut staged = Vec::new();
        if workspace.peer().holds_document(&app_id, &document_id) {
            let refused = self
                .follow_write(
                    &mut workspace,
                    author,
                    message,
                    (app_id, document_id),
                    // Compact the record's sealed histories, and raise its notice.
                    (true, true, landed),
                    &mut staged,
                )
                .await;
            // On disk before it is answered: a part that ends now leaves the workspace opening as
            // it stands. Flushed with the workspace let go, together with whatever other writes
            // were appended meanwhile.
            let kept = if workspace.unkept {
                workspace.keep_later()
            } else {
                Ok(None)
            };
            drop(workspace);
            // The changes this settled are made durable with the lock let go: the store's sync
            // waits for the disk, and a member's write is still kept before it is answered.
            let finished = self.inner.records.finish(staged);
            Self::write_kept(&held, kept).await?;
            finished?;
            // This host's own write is answered to whoever made it: a change the workspace
            // refuses here is an error of the write, not a verdict to file for another device.
            // A member's reaches it as their driver's answer, filed where they read it.
            return match refused {
                Some(reason) if author == host.cert.device_public_key => Err(reason.to_string()),
                _ => Ok(()),
            };
        }
        let sealed = envelope.encryption.is_some();
        // Only the record's channel members read a sealed write: a record that
        // starts sealed, as each new part of a chained record does, is followed
        // like any other where this host takes part in its channel. One it may
        // read and holds no keys of yet is joined, and the write is taken in
        // when the group admits this host's device: the record's copy starts
        // from its first write, so it is not kept by not asking.
        #[cfg(feature = "device-keys")]
        let readable = !sealed || workspace.holds_keys().await;
        #[cfg(not(feature = "device-keys"))]
        let readable = !sealed;
        if !readable {
            #[cfg(feature = "device-keys")]
            self.join_soon(&mut workspace, app_id, document_id);
            return Ok(());
        }
        let now = tilo_clock::wall();
        workspace.may_start(author, (&app_id, &document_id), now)?;
        // A record starts from the write that founds it, as its writer's device sent it: this
        // host neither writes a start of its own before it nor folds it into a copy it signs.
        // A record this host's own device founds starts from the write itself: that write is the
        // whole record, and the coverage row that covers the workspace's checkpoints is
        // published with it, as a snapshot this device publishes itself has it
        // ([`StatePeer::cover_own_checkpoint`]).
        let own = author == host.cert.device_public_key;
        workspace.change(
            &host.key,
            now,
            |_, candidate| {
                if own {
                    candidate.cover_own_checkpoint(
                        &app_id,
                        &document_id,
                        envelope.as_ref(),
                        now,
                    )?;
                }
                candidate
                    .receive_from(
                        TransportOrigin::RetainedServerDelta(author),
                        message.clone(),
                        now,
                    )
                    .map_err(|error| error.to_string())?;
                Ok(((), true))
            },
            |record, _| Ok(record.collaboration.clone()),
        )?;
        // The write that starts a document is told like every write after
        // it: an agent a person's first message asks is woken by it.
        self.tell_followers(&workspace, author, &message, false)
            .await;
        self.wrote_frame(workspace.workspace(), &message);
        self.settle_staged(&mut workspace, &mut staged).await?;
        drop(workspace);
        self.inner.records.finish(staged)
    }

    /// Take `message`, `author`'s change to the workspace's own document, into
    /// the workspace and keep it: a window a member opened, a member removed.
    /// The workspace's admission decides it as every member's device does.
    /// One that builds on history this device lacks waits in the copy for
    /// that history, and its sender is asked for it.
    async fn take_members_change(
        &self,
        workspace: &str,
        author: [u8; 32],
        message: neighbour_wire::NeighbourMsg,
    ) -> Result<(), String> {
        let mut workspace = self
            .workspace(workspace)
            .await
            .map_err(|error| error.to_string())?
            .lock_owned()
            .await;
        let host = &self.inner.host;
        let now = tilo_clock::wall();
        // What the workspace's link admitted is in the replica before it comes
        // here, and is on disk only once a write of the workspace holds it: a
        // change already taken in that no write holds yet is written now. Left
        // for whichever change came next, a restart before that dropped it,
        // and every later change of its member built on a change the
        // workspace no longer had.
        let uncommitted = workspace.peer().workspace_heads() != workspace.kept_heads;
        let removed = std::cell::RefCell::new(std::collections::BTreeSet::new());
        let mut author_person = None;
        let changed = workspace.change(
            &host.key,
            now,
            |replica, candidate| {
                let outcome = candidate
                    .receive_from(TransportOrigin::RetainedServerDelta(author), message, now)
                    .map_err(|error| error.to_string())?;
                if !outcome.changed && !uncommitted {
                    return Ok((false, false));
                }
                // A member removed takes every way in the workspace handed them
                // with them: an invitation issued to them before, still
                // unredeemed, would otherwise admit them again at once.
                *removed.borrow_mut() = member_roots(replica, now)
                    .difference(&member_roots(candidate, now))
                    .copied()
                    .collect();
                // The person `author` writes for, when `author` is one of them:
                // who left the workspace themselves is not kept out of it.
                author_person = replica.governance().member_list(now).ok().and_then(|list| {
                    list.member_of(&author)
                        .and_then(tilo_workspace_join::Member::root)
                });
                Ok((true, true))
            },
            |record, _| {
                let mut state = record.collaboration.clone();
                state.withdraw_invitations(&removed.borrow());
                Ok(state)
            },
        )?;
        if !changed {
            return Ok(());
        }
        let removed = removed.into_inner();
        workspace.keep_out_removed(&removed, author_person, tilo_clock::unix_now_ns())?;
        // The change may have named another owner: the index follows it.
        let owner = workspace.peer().governance().owner_user_public_key();
        self.follow_owner(workspace.workspace(), owner)?;
        let mut staged = Vec::new();
        let settled = self.settle_staged(&mut workspace, &mut staged).await;
        drop(workspace);
        // The changes this settled are made durable with the lock let go, before it answers.
        settled.and_then(|()| self.inner.records.finish(staged))
    }

    /// Take `message`, `author`'s write to the record `(app, record)` the
    /// host keeps, into its copy, compact the workspace's sealed histories
    /// before one is full (past its bound the copy would stop following
    /// the record), tell whoever follows the workspace's documents when it changed the copy, here
    /// or as the link `landed` it, and file its verdict on a write admission refused. `notice` raises the record's notice to whoever
    /// follows the workspace's writes here; a write kept with the rest of its action raises it
    /// once the action's every document is kept ([`Self::wrote_together`]). Answers the
    /// refusal, for the writer this host itself is.
    async fn follow_write(
        &self,
        workspace: &mut HostedWorkspace,
        author: [u8; 32],
        message: neighbour_wire::NeighbourMsg,
        (app, record): (String, String),
        (compact, notice, landed): (bool, bool, bool),
        staged: &mut Vec<crate::workspace_documents::Carrying>,
    ) -> Option<tilo_peer_state::AdmissionError> {
        // A sealed compaction this copy is behind in is taken as the record's base rather than
        // refused ([`HostedWorkspace::follow_kept`]).
        let followed = self
            .follow_kept_checked(workspace, author, message.clone())
            .await;
        // A device with the record's keys checks the checkpoint leading it against the writes it
        // stands in for, and keeps that it did: the writes stay in every store until every such
        // device has.
        #[cfg(feature = "device-keys")]
        if followed.changed
            && let Err(error) = self
                .check_leading_checkpoint(workspace, (app.as_str(), record.as_str()))
                .await
        {
            tracing::warn!(workspace = %workspace.workspace(), %app, %record, %error,
                "this host's check of a record's checkpoint was not kept");
        }
        // The record's keys are not here yet: the retained store keeps the compaction like any
        // sealed frame it cannot read, and a replay takes it once they are. Asking to be let
        // into the record's channel is what brings them here.
        if followed.behind == Some(follow::BehindRefusal::Keys) {
            #[cfg(feature = "device-keys")]
            self.join_soon(workspace, app.clone(), record.clone());
            return followed.refused;
        }
        // Joining the record's channel is what names its app and record, and
        // only a build with device keys joins one.
        #[cfg(not(feature = "device-keys"))]
        let _ = (&app, &record);
        if followed.changed
            && let Err(error) = self.clear_landed(workspace, &message, staged).await
        {
            tracing::warn!(workspace = %workspace.workspace(), %error, "the host did not clear a verdict on a write that landed");
        }
        if followed.changed {
            // Written through by the caller before the write is answered: what a member wrote is
            // kept in the workspace's file as the host's copy has it, not a second later, once
            // for an action however many records it wrote.
            workspace.unkept = true;
        }
        if followed.replay_wanted {
            self.replay_soon(workspace.workspace().to_owned());
        }
        if let Some(reason) = &followed.refused
            && let Err(error) = self
                .file_refusal(workspace, (author, &message), reason, staged)
                .await
        {
            tracing::warn!(workspace = %workspace.workspace(), %reason, %error, "the host did not publish a refusal of a record write");
        }
        #[cfg(feature = "device-keys")]
        if compact && let Err(error) = self.compact_sealed_histories(workspace, staged).await {
            tracing::warn!(workspace = %workspace.workspace(), %error, "hosted workspace did not compact a sealed record");
        }
        #[cfg(not(feature = "device-keys"))]
        let _ = compact;
        // Only a write that changed the copy, here or as the link landed it, is the apps': a
        // repeat of one it holds, or one it refused, would have them read again what they show.
        if followed.changed || landed {
            self.tell_followers(workspace, author, &message, false)
                .await;
        }
        if notice {
            self.wrote_frame(workspace.workspace(), &message);
        }
        followed.refused
    }

    /// File this device's verdict on the write `message` carried from `author`, which
    /// admission refused as `refusal` says, and publish it as the workspace's
    /// next governance: its author reads it live, and every member keeps it.
    /// Answers nothing about the write: that it did not land is the verdict.
    async fn file_refusal(
        &self,
        workspace: &mut HostedWorkspace,
        (author, message): ([u8; 32], &neighbour_wire::NeighbourMsg),
        refusal: &tilo_peer_state::AdmissionError,
        staged: &mut Vec<crate::workspace_documents::Carrying>,
    ) -> Result<(), String> {
        let host = &self.inner.host;
        let now = tilo_clock::wall();
        let filed = workspace.change(
            &host.key,
            now,
            |_, candidate| {
                let filed = candidate
                    .workspace_mut()
                    .refuse_write(&host.cert, message, refusal, &host.key, now)?;
                Ok((filed, filed))
            },
            |record, _| Ok(record.collaboration.clone()),
        )?;
        self.keep_rules_refused(workspace, (author, message), refusal);
        if !filed {
            return Ok(());
        }
        self.settle_staged(workspace, staged).await
    }

    /// [`Self::landed`] for a write that reached this host live: the clear is written to the
    /// workspace's file before it goes out on the link, as a filed verdict is
    /// ([`Self::file_refusal`]), so no member holds a change of the host's that the host would
    /// lose on a restart and then make again under the same sequence.
    async fn clear_landed(
        &self,
        workspace: &mut HostedWorkspace,
        message: &neighbour_wire::NeighbourMsg,
        staged: &mut Vec<crate::workspace_documents::Carrying>,
    ) -> Result<(), String> {
        let host = &self.inner.host;
        let lacking = workspace.store_lacks_refused(message, &host.cert);
        let now = tilo_clock::wall();
        let cleared = workspace.change(
            &host.key,
            now,
            |_, candidate| {
                let verdicts = candidate.workspace_mut();
                let cleared = match &lacking {
                    Some(lacking) => {
                        verdicts.narrow_landed_write(&host.cert, message, lacking, &host.key, now)
                    }
                    None => verdicts.clear_landed_write(&host.cert, message, &host.key, now),
                }?;
                Ok((cleared, cleared))
            },
            |record, _| Ok(record.collaboration.clone()),
        )?;
        if !cleared {
            return Ok(());
        }
        self.settle_staged(workspace, staged).await
    }

    /// Forget this device's verdicts on the writes of `message`'s route up to its sequence: a
    /// write of that author landed after all, so what its device refused is not missing, unless
    /// its store still lacks what it refused ([`HostedWorkspace::store_lacks_refused`]). The next
    /// settle sends the change. Answers whether the workspace changed.
    fn landed(
        &self,
        workspace: &mut HostedWorkspace,
        message: &neighbour_wire::NeighbourMsg,
    ) -> bool {
        let host = &self.inner.host;
        let lacking = workspace.store_lacks_refused(message, &host.cert);
        let cleared = workspace.change_sent(|peer| {
            let (verdicts, now) = (peer.workspace_mut(), tilo_clock::wall());
            // What the store took since of what the verdict names is no longer refused.
            match lacking {
                Some(lacking) => {
                    verdicts.narrow_landed_write(&host.cert, message, &lacking, &host.key, now)
                }
                None => verdicts.clear_landed_write(&host.cert, message, &host.key, now),
            }
        });
        match cleared {
            Ok(changed) => changed,
            Err(error) => {
                tracing::warn!(
                    workspace = %workspace.workspace(),
                    %error,
                    "the host did not clear a verdict on a write that landed"
                );
                false
            }
        }
    }

    /// [`Self::settle_staged`], its staged changes made durable here: for the callers that keep
    /// the workspace's lock past the settle and so cannot let the disk wait go.
    async fn settle(&self, workspace: &mut HostedWorkspace) -> Result<(), String> {
        let mut staged = Vec::new();
        self.settle_staged(workspace, &mut staged).await?;
        self.inner.records.finish(staged)
    }

    /// Bring the server in line with the workspace's kept state: admit exactly
    /// the members its signed list has, then stage this host's own changes of
    /// it not yet carried into `staged`. Runs after each decision, before the
    /// decision is answered.
    ///
    /// The changes are staged on the workspace's link, under the workspace's
    /// lock, in the order they were made, and made durable by
    /// [`crate::workspace_documents::WorkspaceDocuments::finish`] once the lock
    /// is let go: the store's sync waits for the disk, and no workspace's lock
    /// waits with it. A change that could not be carried is carried by the next
    /// settle; a device that links later is sent the workspace as it stands.
    async fn settle_staged(
        &self,
        workspace: &mut HostedWorkspace,
        staged: &mut Vec<crate::workspace_documents::Carrying>,
    ) -> Result<(), String> {
        // A governance change made here is a change of this device's, numbered beside the next
        // part's: a service the part that served on it ended builds none.
        if self.stopped() {
            return Err(
                "this device's workspace service has stopped; its next part holds it".to_owned(),
            );
        }
        let host = &self.inner.host;
        // This host opened the workspace: the receipts of the calls it admits there are signed
        // as its device from now on, and no other workspace's are unless it opened that one too.
        tilo_invocation_journal::opened(&workspace.workspace_id().to_string());
        let now = tilo_clock::wall();
        let access: MemberListAccess = workspace.peer().governance().member_list_access(now)?;
        let (device_access, _) = workspace
            .peer()
            .governance()
            .projection(&access.member_devices, now)?;
        // Who is in the workspace is what its member list just said: the person
        // listing of every one of them, and the people the handshake trusts, are
        // answered from that, not by reading every workspace this host serves.
        let people_left = self.inner.memberships.record(
            workspace.workspace(),
            access.member_user_roots.iter().copied(),
        );
        // A holder is no member and no trusted person, and keeps what it is
        // named to keep: the peers that dial it, and that it dials, admit the
        // one device each naming names.
        let now_ns = tilo_clock::unix_now_ns();
        let holders: Vec<[u8; 32]> = workspace
            .peer()
            .governance()
            .keeping_devices()
            .into_iter()
            .filter(|hint| tilo_user_identity::verify_device_cert_at(&hint.host, now_ns).is_ok())
            .map(|hint| hint.host.device_public_key)
            .collect();
        self.inner
            .memberships
            .record_holders(workspace.workspace(), holders);
        // What the workspace keeps as keys its person revoked: refused with how to approve another,
        // and dropped from its access, so every caller is told what to do.
        let revoked = collaboration::revoked_keys(workspace);
        // An agent whose key its person revoked leaves their MCP server's listing: its runs end
        // with the key, which every call of its is refused from now on.
        for device in &revoked {
            self.inner.mcp_server.forget(device);
        }
        host.access
            .settle(workspace.workspace_id(), device_access, people_left)
            .await
            .map_err(|error| error.to_string())?;
        // A member copy's own change reaches the device serving it over the
        // copy's link as every write of its does: the records store keeps it
        // for whichever device links next, and the serving device takes it in
        // now. A host carries to its members from that store and has no member
        // link to itself.
        let workspace_id = workspace.workspace_id();
        let member = self.member_link(workspace_id).is_some();
        let forwarded: Vec<_> = if member {
            workspace
                .unsent
                .iter()
                .filter(|message| matches!(message, neighbour_wire::NeighbourMsg::SyncResp { .. }))
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        let (own, left) = workspace.stage_unsent(&self.inner.records)?;
        staged.extend(left);
        for message in forwarded {
            self.forward_member_document(workspace_id, message);
        }
        // A host's own change of the workspace — a member it admitted, a device it listed —
        // and what its copy took in that no link brought it reach the devices on its link as
        // they are made, not only a link made after: the devices already there read the member
        // list it changed, and their groups follow it.
        let arriving = std::mem::take(&mut workspace.arriving);
        let arriving = (!arriving.is_empty()).then(|| neighbour_wire::NeighbourMsg::SyncResp {
            changes: arriving,
            workspace: workspace_id.to_string(),
        });
        if member {
            if let Some(arriving) = arriving {
                self.forward_member_document(workspace_id, arriving);
            }
        } else if let Some(link) = self.inner.direct.link(workspace_id) {
            let name = workspace.workspace().to_owned();
            for message in own.into_iter().chain(arriving) {
                if let Err(error) = link.publish(move |_| Ok(message)) {
                    tracing::warn!(
                        workspace = %name,
                        %error,
                        "this host's change was not told to the devices on its link"
                    );
                    break;
                }
            }
        }
        self.dial_holders(workspace);
        self.governance_moved(workspace);
        Ok(())
    }

    /// Note `workspace`'s member list as it now stands, then tell whoever
    /// follows the workspace that it moved: the device's channel service
    /// decides under which group a record seals from the governance it reads,
    /// so this host's own actions in `workspace` find it there as soon as the
    /// workspace has settled, and watchers (a persistent workspace's operator)
    /// are told after, nobody listening being fine.
    fn governance_moved(&self, workspace: &HostedWorkspace) {
        self.member_list_moved_as(workspace.workspace(), workspace.peer().clone());
    }

    /// [`Self::governance_moved`] for `workspace`, whose member list stands as `peer` holds it.
    fn member_list_moved_as(&self, workspace: &str, peer: StatePeer) {
        if let Some(sink) = self
            .inner
            .host
            .channels
            .as_ref()
            .and_then(|channels| channels.sink.as_ref())
        {
            sink.settled(workspace, peer);
        }
        let _ = self.inner.changes.send(workspace.to_owned());
    }

    /// The revocations this host holds from its people's roots, as they stand now.
    #[must_use]
    pub fn revocations(&self) -> RevocationList {
        self.inner.host.revocations.read_recover().clone()
    }
}

/// Where content asked for by its address is asked from: this device, or another one, which
/// reads no resource that stays on this device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    /// On this device.
    Here,
    /// By another device, over its link to this one.
    FromAnotherDevice,
}

impl Asked {
    /// Where `caller`'s call was asked from.
    #[must_use]
    pub const fn by(caller: &tilo_actions::remote::Caller) -> Self {
        if caller.is_from_another_device() {
            Self::FromAnotherDevice
        } else {
            Self::Here
        }
    }
}

/// How many writes each replay of a workspace read ([`Workspaces::replay`]), for a test to say a
/// replay reads only what arrived since the one before.
#[cfg(test)]
pub(crate) mod replays {
    use std::sync::Mutex;

    static READ: Mutex<Vec<(String, usize)>> = Mutex::new(Vec::new());

    pub(super) fn read(workspace: &str, retained: &[crate::workspace_documents::RetainedBody]) {
        let writes = retained
            .iter()
            .filter(|retained| {
                matches!(
                    neighbour_wire::NeighbourMsg::decode(&retained.body),
                    Ok(neighbour_wire::NeighbourMsg::AppDocument { .. })
                )
            })
            .count();
        READ.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((workspace.to_owned(), writes));
    }

    /// The writes each replay of `workspace` read so far, in order.
    #[cfg(any(feature = "apps", all(unix, feature = "test-support")))]
    pub(crate) fn of(workspace: &str) -> Vec<usize> {
        READ.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .filter(|(of, _)| of == workspace)
            .map(|(_, writes)| *writes)
            .collect()
    }
}

#[cfg(test)]
mod refused_history_tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        reason = "a test failing is its assertion failing"
    )]

    use automerge::transaction::{CommitOptions, Transactable as _};

    use super::stray_founding;

    /// A founding of the record's own is named whichever change the batch starts at: one made
    /// by a device that held the whole history, and one sent to a member joining a workspace
    /// that holds the record already, which carries only what stands after the held heads.
    #[test]
    fn a_stray_founding_is_named_from_the_whole_history_and_from_after_held_heads() {
        let mut doc = automerge::AutoCommit::new();
        doc.put(automerge::ROOT, "one", 1).unwrap();
        let genesis = || {
            CommitOptions::default()
                .with_message(tilo_actions::FrameworkChange::Genesis.change_message())
        };
        let founding = doc.commit_with(genesis()).expect("the founding is made");
        doc.put(automerge::ROOT, "two", 2).unwrap();
        let stray = doc.commit_with(genesis()).expect("the stray is made");
        let changes = doc.get_changes(&[]);
        assert_eq!(
            stray_founding(&changes),
            Some(stray.0),
            "the whole history names the stray"
        );
        let after_held: Vec<automerge::Change> = changes
            .into_iter()
            .filter(|change| change.hash() != founding)
            .collect();
        assert_eq!(after_held.len(), 1, "only the stray stands after the heads");
        assert_eq!(
            stray_founding(&after_held),
            Some(stray.0),
            "a member joining a workspace that holds the tree is sent only the stray"
        );
    }
}
