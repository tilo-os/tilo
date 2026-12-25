//! Member copies: a workspace another person's device serves, held here
//! because this device joined it.
//!
//! A member copy keeps the same stored workspace a workspace this device hosts
//! and a held copy keep, in the same directory ([`super::HostedWorkspace`]), and
//! its resources travel a resource this device writes is admitted into
//! its document store and answered once it is durable
//! ([`crate::workspace_documents::WorkspaceDocuments`]), and every write the
//! serving device sends is taken into the copy and handed to the apps that follow it.
//! What differs is where its changes come from and go: a member neither
//! administers the workspace nor holds its keys for other devices, so it dials
//! the device its enrollment pinned over the workspace's direct link, as a
//! member device, and sends what it writes there.
//!
//! The device a member copy acts as is the person's own, the one whose
//! invitation that device admitted. It is handed to the service
//! ([`Workspaces::set_member_device`]); a service without one holds no member
//! copies.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use collab_types::SignedOp;
use collab_types::signer::DeviceSigner;
use neighbour_wire::NeighbourMsg;
use tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1;
use tilo_lock::MutexRecover as _;
use tilo_peer_state::MissingPrerequisite;
use tilo_peer_state::StatePeer;
use tilo_peer_state::TransportOrigin;
use tilo_peer_state::direct::{Answered, DirectSync, Kept};
use tilo_peer_state::join_transport::WorkspaceJoinClient;
use tilo_peer_state::owner::WriteRefusal;
use tilo_peer_state::owner::session::hosted_by;
use tilo_server_protocol::WorkspaceId;
use tilo_server_protocol::ended::{DeletionError, Ended, WorkspaceDeletion};
use tilo_server_protocol::refusal::Refusal;
use tilo_user_identity::DeviceCert;
use tilo_workspace_join::{
    JoinBootstrap, JoinChallengeRequest, JoinCompleteRequest, JoinError, JoinProof,
    JoinTransportRequest, JoinTransportResponse, TRANSPORT_IROH_WORKSPACE_HOST_ENDPOINT_ADDR_V1,
    TransportHint,
};

use super::actions::NAME;
use super::resources::Restored;
use super::wanted_keys::WantedKeys;
use super::{Held, HostedWorkspace, WeakWorkspaces, Workspaces, peer_parts};

/// How long naming the person in a workspace they just joined may take.
const NAMING_WITHIN: std::time::Duration = std::time::Duration::from_secs(15);
use crate::workspace_documents::HostCommit;

/// Why a device its person's root confined to one workspace (a workspace's VM) keeps no copy of
/// any: it holds no workspace's keys, that one's included, and its workspace's host keeps the
/// workspace and seals what the device proposes there.
pub const CONFINED_HOLDS_NONE: &str =
    "this device reaches its one workspace through that workspace's host and keeps no copy of it";

/// The route `join`'s invitation names to redeem it over: a device that holds the workspace's
/// keys where the invitation names one, since only such a device lets a new member in, else the
/// first it names.
fn invitation_route(
    join: &tilo_workspace_join::VerifiedJoin,
) -> Result<(TransportHint, WorkspaceDeviceHintV1), String> {
    let routes: Vec<_> = join
        .grant()
        .transport
        .iter()
        .filter(|hint| hint.kind == TRANSPORT_IROH_WORKSPACE_HOST_ENDPOINT_ADDR_V1)
        .filter_map(|hint| {
            let (address, _) = WorkspaceDeviceHintV1::authenticate_transport_hint(hint).ok()?;
            Some((hint.clone(), address))
        })
        .collect();
    Ok(routes
        .iter()
        .find(|(_, address)| address.holds_keys)
        .or_else(|| routes.first())
        .cloned()
        .ok_or("invitation has no authenticated native Iroh route")?)
}

/// [`CONFINED_HOLDS_NONE`] for a device whose certificate `cert` confines it to one workspace.
///
/// # Errors
/// `cert` confines its device to one workspace.
pub fn holds_copies(cert: &DeviceCert) -> Result<(), String> {
    if cert.capabilities.workspace_name().is_some() {
        return Err(CONFINED_HOLDS_NONE.to_owned());
    }
    Ok(())
}

/// The member copies a device holds: the links of the workspaces it joined,
/// by workspace while each is up, and the device they act as.
pub(super) struct Members {
    /// The link of each member copy, while it is up.
    links: std::sync::Mutex<std::collections::HashMap<WorkspaceId, DirectSync>>,
    /// What syncs each member copy now. A copy held again is synced by its new
    /// enrollment alone.
    syncing: std::sync::Mutex<std::collections::HashMap<WorkspaceId, MemberSyncing>>,
    /// Held while a copy is taken in: a workspace joined while the session holds what it took
    /// part in before is kept once.
    pub(super) holding: tokio::sync::Mutex<()>,
    /// Held where this device's membership state changes: the reads a join makes before it
    /// waits, the check for a workspace held already, and the hold itself. It is never held
    /// across a wait, so a host that never answers holds no other join and no take-in; the
    /// signing of one workspace's rows is serialized per workspace by its signing turn.
    entering: tokio::sync::Mutex<()>,
    /// The device the copies act as, once the embedder hands it to the
    /// service ([`Workspaces::set_member_device`]): the certificate a login
    /// made for this device replaces the one its part started with.
    device: std::sync::RwLock<Option<Arc<MemberDevice>>>,
    /// Whether each member copy's link is up, by workspace: what a write
    /// waits for before it is published, since a write published before the
    /// serving device listens is in no store of its own.
    up: std::sync::Mutex<std::collections::HashMap<WorkspaceId, tokio::sync::watch::Sender<bool>>>,
    /// This device's writes made while the serving device was away, by workspace, in the order
    /// they were made: sent the moment a link is up, before anything written after them.
    away: std::sync::Mutex<std::collections::HashMap<WorkspaceId, Vec<NeighbourMsg>>>,
    /// What runs admitted to each member copy are pinned to, by workspace: the
    /// serving device's address and how often the copy was enrolled, read
    /// without waiting by the check every admitted call passes.
    materials: std::sync::Mutex<std::collections::HashMap<WorkspaceId, (TransportHint, u64)>>,
    /// Told each time a workspace is held here as a member copy.
    held: Arc<tokio::sync::Notify>,
    /// Each write of another device a workspace kept here took in, one this
    /// device hosts or keeps as a member copy: the embedder hands it to the
    /// apps following the workspace's records ([`Workspaces::admitted_writes`]).
    pub(super) writes: tokio::sync::broadcast::Sender<AdmittedWrite>,
    /// Each write this device made to a member copy that the serving device
    /// has not answered yet, by workspace: what [`Workspaces::served`] waits
    /// on, and what a link that caught up asks again.
    served: std::sync::Mutex<std::collections::HashMap<WorkspaceId, ServedWrites>>,
    /// Told whenever a served write is noted, answered or refused: a `served`
    /// that waits subscribes before it reads, and reads again after each tick.
    served_changed: tokio::sync::watch::Sender<u64>,
    /// The member list of each workspace this device's session entered and its service has not
    /// taken in yet, as the device holds it with its own admission on it
    /// ([`Workspaces::keep_entered_list`]): its proof of membership is sent only the rest.
    entered: std::sync::Mutex<std::collections::HashMap<WorkspaceId, Vec<Vec<u8>>>>,
    /// The member copies whose host no longer admits this device, kept with what they hold, and
    /// those a verified deletion or removal ended here, by workspace: what the daemon publishes
    /// beside each link's state ([`Workspaces::member_standing`]).
    standing: tokio::sync::watch::Sender<std::collections::BTreeMap<String, super::sync::Status>>,
}

impl Default for Members {
    fn default() -> Self {
        Self {
            links: std::sync::Mutex::default(),
            syncing: std::sync::Mutex::default(),
            holding: tokio::sync::Mutex::default(),
            entering: tokio::sync::Mutex::default(),
            device: std::sync::RwLock::default(),
            up: std::sync::Mutex::default(),
            away: std::sync::Mutex::default(),
            materials: std::sync::Mutex::default(),
            held: Arc::default(),
            writes: tokio::sync::broadcast::channel(WRITES_HELD).0,
            served: std::sync::Mutex::default(),
            served_changed: tokio::sync::watch::channel(0).0,
            entered: std::sync::Mutex::default(),
            standing: tokio::sync::watch::channel(std::collections::BTreeMap::new()).0,
        }
    }
}

/// How many admitted writes an embedder that has not read them yet is told of
/// before the oldest is dropped.
const WRITES_HELD: usize = 1024;

/// Another device's write a workspace held here took in, as the workspace
/// took it: what this device's apps are shown of it.
#[derive(Clone, Debug)]
pub struct AdmittedWrite {
    /// The workspace the write is of.
    pub workspace: WorkspaceId,
    /// The device that wrote it.
    pub author: [u8; 32],
    /// The write, as the workspace decoded and admitted it.
    pub message: Arc<NeighbourMsg>,
    /// The author's access in the workspace, as its governance gave it when
    /// the write was taken in.
    pub access: tilo_action_policy::MemberAccess,
    /// Whether the write is history the workspace already held, which this
    /// device catches up on (written before it arrived, or while it was
    /// away), rather than a write made just now: history is old by nature,
    /// so only a live write is held to the clock window.
    pub history: bool,
}

/// The tasks that sync a member copy.
struct MemberSyncing {
    /// Its link's dialling.
    dialling: tokio::task::AbortHandle,
    /// The reader of what the serving device sends.
    following: tokio::task::AbortHandle,
    /// What the serving device answers of this device's writes there
    /// ([`Workspaces::answer_member_writes`]).
    answering: tokio::task::AbortHandle,
}

impl MemberSyncing {
    fn abort(&self) {
        self.dialling.abort();
        self.following.abort();
        self.answering.abort();
    }
}

impl Members {
    /// Take `device` as the device the member copies act as, in place of the one it acted as
    /// before: a login certifies this device's key again, and the member copies prove with the
    /// certificate the host that lists it knows.
    pub(super) fn set_device(&self, device: Arc<MemberDevice>) {
        *self
            .device
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(device);
    }

    /// The device the member copies act as, once one was handed to the service.
    fn device(&self) -> Option<Arc<MemberDevice>> {
        self.device
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// A receiver told whenever a served write is noted, answered or refused.
    pub(super) fn answers_changed(&self) -> tokio::sync::watch::Receiver<u64> {
        self.served_changed.subscribe()
    }

    /// Note the write `message`, named by the hash `write` of its frame, as one of this device's
    /// to `app`'s `document` of `workspace` that the device serving it has not answered yet.
    fn note_served(
        &self,
        workspace: WorkspaceId,
        write: [u8; 32],
        (app, document): (&str, &str),
        message: &NeighbourMsg,
    ) {
        let Ok(mut served) = self.served.lock() else {
            return;
        };
        served.entry(workspace).or_default().waiting.insert(
            write,
            WaitingWrite {
                app: app.to_owned(),
                document: document.to_owned(),
                message: message.clone(),
            },
        );
        drop(served);
        self.served_changed
            .send_modify(|tick| *tick = tick.wrapping_add(1));
    }

    /// What the device serving `workspace` answered of one of this device's writes there.
    fn answered_served(&self, workspace: WorkspaceId, answered: &Answered) {
        let Ok(mut served) = self.served.lock() else {
            return;
        };
        let Some(writes) = served.get_mut(&workspace) else {
            return;
        };
        let Some(answered_write) = writes.waiting.remove(&answered.write) else {
            return;
        };
        if matches!(answered.kept, Kept::Refused { .. }) {
            // A write the workspace refused for good is no write here either: the next `served`
            // over its document says so, once, and the caller decides what to do about it.
            writes.refused.insert(
                answered.write,
                (answered_write.app, answered_write.document),
            );
        }
        drop(served);
        self.served_changed
            .send_modify(|tick| *tick = tick.wrapping_add(1));
    }

    /// The writes this device made to `workspace` that no serving device has answered yet.
    fn served_waiting(&self, workspace: WorkspaceId) -> Vec<NeighbourMsg> {
        let Ok(served) = self.served.lock() else {
            return Vec::new();
        };
        served
            .get(&workspace)
            .map(|writes| {
                writes
                    .waiting
                    .values()
                    .map(|waiting| waiting.message.clone())
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// A write this device made to a member copy, before the device serving the workspace answers it.
#[derive(Clone)]
struct WaitingWrite {
    app: String,
    document: String,
    /// The frame this device sent, kept to be sent once more after a link catches up: an answer
    /// can be lost with the link it was written on.
    message: NeighbourMsg,
}

/// The writes of this device a member copy's serving device has not answered yet, and those it
/// refused.
#[derive(Default)]
struct ServedWrites {
    /// By the hash of the write's frame.
    waiting: std::collections::BTreeMap<[u8; 32], WaitingWrite>,
    /// The writes it refused for good, by their frame's hash: each is said once, to the next
    /// [`Workspaces::served`] over its document.
    refused: std::collections::BTreeMap<[u8; 32], (String, String)>,
}

impl ServedWrites {
    /// The writes of `documents` the serving device has not answered yet.
    fn waiting_of(&self, documents: &[(String, String)]) -> std::collections::BTreeSet<[u8; 32]> {
        self.waiting
            .iter()
            .filter(|(_, waiting)| {
                documents
                    .iter()
                    .any(|(app, document)| app == &waiting.app && document == &waiting.document)
            })
            .map(|(write, _)| *write)
            .collect()
    }

    /// Why the serving device refused a write of `documents`, said once: the refusal is no longer
    /// this copy's to say after.
    fn take_refusal(&mut self, documents: &[(String, String)]) -> Option<String> {
        let write = self.refused.iter().find_map(|(write, (app, document))| {
            documents
                .iter()
                .any(|(wanted_app, wanted_document)| {
                    app == wanted_app && document == wanted_document
                })
                .then_some(*write)
        })?;
        let (app, document) = self.refused.remove(&write)?;
        Some(format!(
            "the device serving the workspace refused this device's write to {app}/{document}"
        ))
    }
}

/// The extension of the file beside a member copy's workspace naming the
/// device it syncs with ([`member_of`]).
pub(super) const MEMBER: &str = "member";

/// The extension of the file that keeps a join made on this device while the person's list did
/// not read yet, before it is held: where it is kept, so this device goes on taking it in, after a
/// restart too, and lists it once it holds it ([`Workspaces::mark_joining`]).
const JOINING: &str = "joining";

/// How long one workspace's member copy is waited for as the device takes it in
/// ([`Workspaces::hold_as_members`]).
const HOLD_WITHIN: std::time::Duration = std::time::Duration::from_secs(30);

/// The longest this device waits before dialling the device serving a workspace again.
const REDIAL: std::time::Duration = std::time::Duration::from_secs(5);
/// How long after a dial that failed, or a link that ended as it was made, the next one waits:
/// doubling from here up to [`REDIAL`], so an unreachable device is not dialled in a loop.
const REDIAL_FIRST: std::time::Duration = std::time::Duration::from_millis(250);
/// How long a link serves before one that ends is dialled again at once: a link that drops
/// sooner was not a connection to keep, and the next retry backs off.
const LINK_SETTLED: std::time::Duration = std::time::Duration::from_secs(2);

/// How long to wait before dialling again, `waited` the wait before this one: none until the
/// first failure, then [`REDIAL_FIRST`], doubling up to [`REDIAL`].
fn next_redial(waited: std::time::Duration) -> std::time::Duration {
    if waited.is_zero() {
        REDIAL_FIRST
    } else {
        waited.saturating_mul(2).min(REDIAL)
    }
}

/// Set `backoff` for the dial after a link that served `since`: none, so a link that was made and
/// then ended is dialled again at once and the writes it missed are caught up now. One that ended
/// within [`LINK_SETTLED`] of being made was no connection to keep, and backs off instead, so a
/// host that keeps dropping it is not dialled in a loop.
fn back_off(backoff: &mut std::time::Duration, since: std::time::Instant) {
    *backoff = if since.elapsed() >= LINK_SETTLED {
        std::time::Duration::ZERO
    } else {
        next_redial(*backoff)
    };
}

/// Wait while the device `serving` dialled a link that carries this device's pair with it, when
/// this device's key is the greater of the two: a link this device dialled then ends as its
/// duplicate as soon as it is up ([`tilo_peer_state::direct::DirectSync::pair_carried_by`]).
/// Answers whether it waited, so the caller dials only once that link ended.
async fn wait_for_servers_link(
    link: &tilo_peer_state::direct::DirectSync,
    serving: [u8; 32],
) -> bool {
    if link.device() <= serving || !link.pair_carried(serving) {
        return false;
    }
    link.pair_carried_by(serving).await;
    true
}
/// How long a test of the member copy's link waits for it to come up.
#[cfg(test)]
const REACHED_WITHIN: std::time::Duration = std::time::Duration::from_secs(10);

/// The device a member copy acts as: the person's own, whose key the
/// workspace's serving device admitted when the invitation was redeemed.
#[derive(Clone)]
pub struct MemberDevice {
    /// The certificate the serving device admitted this device with.
    pub cert: DeviceCert,
    /// Signs with the key that certificate names.
    pub signer: Arc<dyn DeviceSigner>,
}

impl MemberDevice {
    /// The device key this device signs as.
    #[must_use]
    pub fn device(&self) -> [u8; 32] {
        self.cert.device_public_key
    }
}

/// Why a member copy's dial was refused, and what the device serving it said ended for this
/// device's person, unchecked.
type DialRefused = (Refusal, Vec<Ended>);

/// A link to the device serving a member copy, at `addr` from `endpoint`, on which this device
/// proved itself as `device` and that device as `host`, its pinned certificate: the first thing a
/// serving device's workspace link asks, before the dial names the workspace.
async fn proved_link(
    endpoint: &iroh::Endpoint,
    addr: &iroh_base::EndpointAddr,
    device: &MemberDevice,
    host: &DeviceCert,
) -> Result<Arc<dyn tilo_peer_state::transport::Transport>, DialRefused> {
    use tilo_server_client::link::{Dialer, Purpose};
    let dialer = Dialer::from_endpoint(
        tilo_server_client::host::ServerAddress::at(addr.clone()),
        endpoint.clone(),
    );
    let link = dialer
        .link(Purpose::Records)
        .await
        .map_err(|error| (Refusal::Other(error.to_string()), Vec::new()))?;
    link.prove_member_hearing(&device.cert, device.signer.as_ref(), host)
        .await
        .map_err(|refused| match refused.error {
            // The host says, under its own signature, that it admits nobody of this person: no
            // workspace it serves has them, this one among them. What it says ended them is
            // checked before anything of it is believed.
            tilo_server_client::LinkError::Refused(code)
                if code == tilo_server_protocol::auth::HelloRefusal::NotAdmitted.code() =>
            {
                (Refusal::NotAMember(code), refused.ended)
            }
            error => (Refusal::Other(error.to_string()), Vec::new()),
        })?;
    Ok(Arc::new(link))
}

/// What a member copy's dialling does with `refusal`, its dial's or its link's refusal of the copy
/// `name`, and `ended`, what the device serving it said ended for `device`'s person: whether it
/// stops dialling, the copy let go or being let go.
///
/// The copy goes only on what whoever ended the workspace signed, checked here against what the
/// copy itself holds: its owner's deletion, verified against the owner it names, or the
/// membership operation that removed this person, judged by the membership it holds. On the
/// host's word alone it stays, with everything in it readable, marked as one its host no longer
/// admits this device to ([`super::sync::Status::NotAdmitted`]), for the person to remove
/// themselves: a host that is misconfigured, compromised or confused never makes this device drop
/// what its person kept.
async fn dial_refused(
    workspaces: &WeakWorkspaces,
    name: &str,
    device: &MemberDevice,
    (refusal, ended): DialRefused,
) -> bool {
    let Some(copies) = workspaces.upgrade() else {
        return true;
    };
    if let refusal @ Refusal::Revoked(_) = refusal {
        tracing::debug!(%name, ?refusal, "a member copy's device says the key is retired");
        // The serving device says the person's root retired this device's key,
        // with the entry the root signed: kept only once the entry verifies.
        copies.take_refusal(refusal).await;
        return false;
    }
    let Some(workspace) = WorkspaceId::parse(name) else {
        return false;
    };
    let mut deletions: Vec<WorkspaceDeletion> = Vec::new();
    let mut removals: Vec<Vec<u8>> = Vec::new();
    if let Refusal::Deleted(deletion) = &refusal {
        deletions.push((**deletion).clone());
    }
    for told in ended
        .into_iter()
        .filter(|told| told.workspace() == workspace)
    {
        match told {
            Ended::Deleted(deletion) => deletions.push(*deletion),
            Ended::Removed { operation, .. } => removals.push(operation),
        }
    }
    // Said once: a host that keeps sending what does not verify is answered the same each dial.
    let said_before = copies.marked_not_admitted(name);
    for deletion in deletions {
        match copies.deletion_verifies(name, &deletion).await {
            Ok(()) => {
                copies.deleted_by_its_owner(name, deletion);
                return true;
            }
            Err(why) if !said_before => {
                tracing::warn!(%name, %why, "a deletion the workspace's host sent does not verify: this device keeps its copy");
            }
            Err(_) => {}
        }
    }
    let person = device.cert.user_public_key;
    for operation in removals {
        match copies.removal_verifies(name, &operation, &person).await {
            Ok(()) => {
                copies.removed_from(name, person);
                return true;
            }
            Err(why) if !said_before => {
                tracing::warn!(%name, %why, "a removal the workspace's host sent does not verify: this device keeps its copy");
            }
            Err(_) => {}
        }
    }
    let removed = tilo_peer_state::direct::REMOVED;
    let not_admitted = tilo_server_protocol::auth::HelloRefusal::NotAdmitted.code();
    // The link that ended said the workspace removed this person, and the copy's own governance,
    // signed as every membership change is, says so too: the device was online when the change
    // that removed them came.
    if matches!(&refusal, Refusal::NotAMember(said) if said == removed)
        && copies.removed_here(name, device.device()).await
    {
        copies.removed_from(name, person);
        return true;
    }
    match refusal {
        refusal @ (Refusal::WorkspaceDeleted | Refusal::Deleted(_)) => {
            copies.not_admitted(name, &refusal);
            false
        }
        Refusal::NotAMember(said) if said == removed || said == not_admitted => {
            copies.not_admitted(name, &Refusal::NotAMember(said));
            false
        }
        error => {
            tracing::debug!(%name, %error, "a member copy's device is unavailable");
            false
        }
    }
}

/// The device a member copy syncs with: the address its enrollment pinned,
/// signed by that device itself.
#[derive(Clone, Debug)]
pub(super) struct Member {
    /// That device's signed address, where it is reached.
    addr: iroh_base::EndpointAddr,
    /// The hint the address came from, which a run admitted here is pinned
    /// to.
    hint: TransportHint,
    /// How often this copy was enrolled: every admission this device signed
    /// for it and every new serving device, counted, so a run admitted under
    /// one enrollment ends when another replaces it.
    continuity: u64,
}

/// How a hold of a member copy came about, which decides whether it enrolls
/// the copy anew ([`Workspaces::hold_member`]).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Enrollment {
    /// This device signed a new admission to the workspace: an invitation
    /// redeemed, or an entry by the person's own row.
    Admitted,
    /// This device proved the admission it kept: the copy held again.
    Proven,
}

impl Member {
    /// The device serving this copy.
    pub(super) fn serving(&self) -> [u8; 32] {
        *self.addr.id.as_bytes()
    }
}

/// The material a run admitted to a member copy is pinned to: the device the
/// copy acts as, the device serving it, and the enrollment that admitted this
/// device there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberMaterial {
    /// The admitted device certificate.
    pub cert: DeviceCert,
    /// The serving device's signed address.
    pub hint: TransportHint,
    /// How often the copy was enrolled.
    pub continuity: u64,
}

/// What the file beside a workspace served by another device records: that device's signed
/// address, whether the person joined the workspace here while their list did not read yet, so
/// the list's follower lists it once it reads, and whether the copy caught up with that device
/// at least once ([`Workspaces::caught_up_once`]), each across a restart.
///
/// Read by [`MemberFile::decode`]: a file written before `caught_up` was kept ends after
/// `listing_due`, and reads as a copy that has not caught up.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct MemberFile {
    hint: TransportHint,
    listing_due: bool,
    caught_up: bool,
}

impl MemberFile {
    /// The file `bytes` hold: its first fields, and `caught_up` where it goes on past them.
    ///
    /// # Errors
    /// The bytes are no member copy's file.
    fn decode(bytes: &[u8]) -> Result<Self, postcard::Error> {
        let ((hint, listing_due), rest) =
            postcard::take_from_bytes::<(TransportHint, bool)>(bytes)?;
        let caught_up = if rest.is_empty() {
            false
        } else {
            postcard::from_bytes(rest)?
        };
        Ok(Self {
            hint,
            listing_due,
            caught_up,
        })
    }
}

/// The file beside `path`'s copy: none for a workspace this device serves itself.
///
/// # Errors
/// The file could not be read, or does not decode: it names the device the copy syncs with,
/// and a copy whose file does not say which is neither held as a member copy nor taken for this
/// device's own.
fn member_file(path: &Path) -> Result<Option<MemberFile>, String> {
    let file = path.with_extension(MEMBER);
    let bytes = match std::fs::read(&file) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!("{} was not read: {error}", file.display()));
        }
    };
    MemberFile::decode(&bytes).map(Some).map_err(|error| {
        format!(
            "{} does not decode as a member copy's file: {error}",
            file.display()
        )
    })
}

/// The member copy kept at `path`, by the file beside it: none for a workspace this device
/// serves itself.
///
/// # Errors
/// The file could not be read, does not decode, or names no device's address: the copy does not
/// open, rather than open as this device's own.
pub(super) fn member_of(path: &Path) -> Result<Option<Member>, String> {
    let Some(kept) = member_file(path)? else {
        return Ok(None);
    };
    let address = WorkspaceDeviceHintV1::from_transport_hint(&kept.hint).map_err(|error| {
        format!(
            "{} names no device's address: {error}",
            path.with_extension(MEMBER).display()
        )
    })?;
    Ok(Some(Member {
        addr: address.endpoint_addr,
        hint: kept.hint,
        continuity: 0,
    }))
}

/// Forget that `path`'s copy is a member copy: this device holds it itself now.
pub(super) fn forget_member(path: &Path) -> Result<(), String> {
    forget_file(&path.with_extension(MEMBER))
}

/// Whether `peer`'s governance names `own` among the devices keeping the workspace: a copy it
/// holds as itself, handed to it or made here, never a disk copied from another device.
fn keeps_itself(peer: &StatePeer, own: &[u8; 32]) -> bool {
    peer.governance()
        .keeping_devices()
        .iter()
        .any(|hint| hint.host.device_public_key == *own)
}

/// Keep `hint`, the address of the device `path`'s member copy syncs with,
/// beside its workspace, with whether it is still to go on the person's list: so it is when a join
/// made here waits for it ([`JOINING`]), in this same write, so whoever hears the copy is held reads
/// that it is to be listed.
fn keep_member(path: &Path, hint: &TransportHint) -> Result<(), String> {
    let kept = member_file(path)?;
    let joining = path.with_extension(JOINING);
    write_member(
        path,
        &MemberFile {
            hint: hint.clone(),
            listing_due: kept.as_ref().is_some_and(|kept| kept.listing_due) || joining.exists(),
            caught_up: kept.is_some_and(|kept| kept.caught_up),
        },
    )?;
    forget_file(&joining)
}

/// Remove the file at `path`, which may be gone already.
fn forget_file(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("{} was not removed: {error}", path.display())),
    }
}

/// Keep that `path`'s member copy caught up with the device serving it.
///
/// # Errors
/// The copy has no file beside it, or the file could not be read or written.
fn keep_caught_up(path: &Path) -> Result<(), String> {
    let kept = member_file(path)?
        .ok_or_else(|| format!("{} keeps no member copy's file", path.display()))?;
    if kept.caught_up {
        return Ok(());
    }
    write_member(
        path,
        &MemberFile {
            caught_up: true,
            ..kept
        },
    )
}

fn write_member(path: &Path, kept: &MemberFile) -> Result<(), String> {
    let bytes = postcard::to_stdvec(kept).map_err(|error| error.to_string())?;
    tilo_files::native::atomic::write(&path.with_extension(MEMBER), &bytes)
        .map_err(|error| error.to_string())
}

/// Whether the copy at `path` is one the person joined here that their list does not name yet.
///
/// # Errors
/// Its file could not be read, or does not decode.
pub(super) fn listing_due(path: &Path) -> Result<bool, String> {
    Ok(member_file(path)?.is_some_and(|kept| kept.listing_due))
}

/// Say whether the copy at `path`, served at `hint`, is still to go on the person's list.
///
/// # Errors
/// Its file could not be written.
pub(super) fn mark_listing(path: &Path, hint: &TransportHint, due: bool) -> Result<(), String> {
    let caught_up = member_file(path)?.is_some_and(|kept| kept.caught_up);
    write_member(
        path,
        &MemberFile {
            hint: hint.clone(),
            listing_due: due,
            caught_up,
        },
    )
}

/// The replica of a member copy: the workspace as that device answered it,
/// with
/// the governance its answer carried. A member writes as its own device,
/// never as the device serving it; the link and the store decide its writes
/// as
/// every member's are decided.
fn replica(
    bootstrap: &JoinBootstrap,
    signer: &Arc<dyn DeviceSigner>,
    now: web_time::SystemTime,
) -> Result<StatePeer, String> {
    let mut peer = StatePeer::from_join(
        &bootstrap.workspace_id.to_string(),
        bootstrap.host.clone(),
        bootstrap.certified_roster.clone(),
        &bootstrap.revocations,
        now,
    )?;
    // The copy writes as the member's device, and keeps its key: what it writes itself is that
    // device's, signed by it.
    peer.write_as_device(signer.device_public_key());
    peer.hold_device_signer(Arc::clone(signer))?;
    take_governance(&mut peer, bootstrap, now)?;
    if !peer.has_governance() {
        return Err("the workspace was answered without its governance".into());
    }
    Ok(peer)
}

/// Take `bootstrap`'s governance into `peer`, a member copy's replica.
fn take_governance(
    peer: &mut StatePeer,
    bootstrap: &JoinBootstrap,
    now: web_time::SystemTime,
) -> Result<(), String> {
    let origin =
        tilo_peer_state::TransportOrigin::RetainedServerDelta(bootstrap.host.device_public_key);
    for bytes in &bootstrap.governance_messages {
        let message: NeighbourMsg =
            NeighbourMsg::decode(bytes).map_err(|error| error.to_string())?;
        if matches!(message, NeighbourMsg::AppDocument { .. }) {
            continue;
        }
        peer.receive_from(origin, message, now)
            .map_err(|error| error.to_string())?;
    }
    // The workspace's governance came with the answer this copy is taken in from: what this
    // device decides for others reads it, and whoever follows that is woken for it as the device
    // keeping the workspace wakes them for its own writes. Whoever follows it (the key pump,
    // the apps' brokers) comes with the device's keys.
    #[cfg(feature = "device-keys")]
    tilo_identity::policy_change::announce();
    Ok(())
}

impl HostedWorkspace {
    /// Take `message`, a document write the device serving this member copy sent, into the copy:
    /// a document it holds is changed, and one it holds nothing of is founded by the whole
    /// document its serving device writes. Answers whether the copy changed.
    fn take_served(&self, author: [u8; 32], message: &NeighbourMsg) -> bool {
        if !matches!(message, NeighbourMsg::AppDocument { .. }) {
            return false;
        }
        let mut peer = self.peer();
        match peer.receive_from(
            TransportOrigin::RetainedServerDelta(author),
            message.clone(),
            tilo_clock::wall(),
        ) {
            Ok(seen) => seen.changed || seen.metadata_changed,
            Err(error) => {
                let (app, doc, seq) = match message {
                    NeighbourMsg::AppDocument {
                        app_id,
                        document_id,
                        envelope,
                        ..
                    } => (app_id.as_str(), document_id.as_str(), envelope.seq),
                    _ => ("", "", 0),
                };
                tracing::warn!(
                    workspace = %self.workspace(),
                    author = %hex::encode(&author[..4]),
                    app,
                    doc,
                    seq,
                    %error,
                    "a member copy did not take in what its serving device wrote"
                );
                false
            }
        }
    }

    /// A member copy of the workspace `bootstrap` answers, kept under `path`:
    /// the device serving it as the answer names it, nothing of its own
    /// published.
    fn adopt_member(
        path: PathBuf,
        workspace: String,
        bootstrap: &JoinBootstrap,
        device: Option<&super::DeviceKeys>,
        signer: &Arc<dyn DeviceSigner>,
        now: web_time::SystemTime,
    ) -> Result<Self, String> {
        let peer = replica(bootstrap, signer, now)?;
        let mut parts = peer_parts::PeerParts::open(&path)?;
        let entry = super::WorkspaceDocumentEntry {
            version: super::DOCUMENT_VERSION,
            workspace,
            workspace_id: bootstrap.workspace_id,
            owner: bootstrap.host.clone(),
            peer: parts.stage(&peer)?,
            collaboration: super::collaboration::CollaborationState::default(),
        };
        let mut this = Self::assemble(entry, peer, path, parts, device)?;
        this.write_whole()?;
        Ok(this)
    }
}

impl Workspaces {
    /// Take `device` as the device this service's member copies act as: the
    /// person's own, whose key the devices serving the workspaces it joined
    /// admitted.
    pub fn set_member_device(&self, device: Arc<MemberDevice>) {
        self.inner.member.set_device(device);
    }

    /// Save `change` to the shortcuts of `workspace` as this device's person: a shortcut it
    /// saves is signed by the device this service signs its own writes as
    /// ([`Self::signing_device`]), so its triggers fire for that person as one they saved.
    ///
    /// The save is this device's own settings change wherever the workspace is held: a member
    /// copy's is sent to the device serving the workspace, which arms the trigger there too.
    ///
    /// # Errors
    /// The shortcut could not be signed, or the workspace did not take the change.
    pub async fn change_own_shortcuts(
        &self,
        workspace: &str,
        mut change: tilo_automation::ShortcutChange,
    ) -> Result<(), String> {
        if let tilo_automation::ShortcutChange::Save(shortcut) = &mut change {
            let device = self.signing_device();
            tilo_peer_state::workspace::sign_saved_shortcut(
                workspace,
                shortcut,
                &device.cert,
                device.signer.as_ref(),
            )?;
        }
        self.commit_own_change(
            workspace,
            tilo_peer_state::workspace_membership::WorkspaceMembershipCommand::Settings(
                tilo_peer_state::workspace_membership::SettingsChange::Shortcuts(change),
            ),
            None,
        )
        .await
    }

    /// The device a member copy acts as, when this service serves one.
    pub(super) fn member_identity(&self) -> Result<Arc<MemberDevice>, String> {
        self.inner
            .member
            .device()
            .ok_or_else(|| "this service serves no device's member copies".to_owned())
    }

    /// The device this service signs its own roles' writes as: the device its member copies
    /// act as where its embedder keeps one, else this device itself, which hosts the
    /// workspaces it serves.
    pub fn signing_device(&self) -> Arc<MemberDevice> {
        if let Some(device) = self.inner.member.device() {
            return device;
        }
        Arc::new(MemberDevice {
            cert: self.inner.host.cert.clone(),
            signer: Arc::new(self.inner.host.key.clone()),
        })
    }

    /// The signed invitation `link` hands over: its own text, or the bytes the host a retained
    /// link names keeps for the reference it carries.
    ///
    /// # Errors
    ///
    /// The link names no invitation this device can read, the host a retained link names cannot
    /// be reached, or it answers with anything but the invitation the link names.
    async fn invitation_bytes(
        &self,
        link: &str,
        device: &MemberDevice,
    ) -> Result<Vec<u8>, JoinError> {
        let text = match invitation_source(link).map_err(JoinError::new)? {
            InvitationSource::Text => link.to_owned(),
            InvitationSource::PageSecret(text) => text.to_owned(),
            InvitationSource::Retained(locator) => {
                let client = WorkspaceJoinClient::new(self.inner.host.endpoint.clone());
                let signed = client
                    .resolve_invitation(&locator, device.cert.clone())
                    .await
                    .map_err(|error| {
                        JoinError::device(format!(
                            "the invitation's host could not be reached, so this link cannot be \
                             opened yet: {error}"
                        ))
                    })?;
                // Only the invitation the link names is redeemed: the bytes its host answered are
                // checked against the link before anything in them is used.
                if !locator.reference.matches(&signed) {
                    return Err(JoinError::new(
                        "the invitation's host answered with a different invitation than \
                                this link names"
                            .to_owned(),
                    ));
                }
                return Ok(signed);
            }
        };
        tilo_workspace_join::invitation_bytes(&text).map_err(JoinError::new)
    }

    /// Redeem `invitation` with the device it names and hold the workspace as a
    /// member copy.
    ///
    /// # Errors
    ///
    /// The invitation is not for this device, that device refuses or cannot be
    /// reached, or the copy could not be kept.
    pub async fn join_member(&self, invitation: &str) -> Result<WorkspaceId, String> {
        let joined = Box::pin(self.join_member_as(invitation, None)).await;
        joined.map_err(|failure| failure.to_string())
    }

    /// [`Self::join_member`], and then name the person `name` among the workspace's people
    /// (else the name the invitation gave them): what its member list and everyone's lists of
    /// people show for them, rather than this device's label. Asked of the device that let them
    /// in as the workspace's governance operation, over the device action service, signed as
    /// this device; a workspace that does not answer keeps the name it admitted them with.
    ///
    /// # Errors
    ///
    /// As [`Self::join_member`].
    pub async fn join_member_as(
        &self,
        invitation: &str,
        name: Option<&str>,
    ) -> Result<WorkspaceId, JoinError> {
        // The join's steps keep the invitation, its routes and every answer it waits on: the box
        // keeps them off the stack of whoever asks, as a server's start keeps its own.
        Box::pin(self.join_member_as_inner(invitation, name)).await
    }

    /// [`Self::join_member_as`]'s steps.
    async fn join_member_as_inner(
        &self,
        invitation: &str,
        name: Option<&str>,
    ) -> Result<WorkspaceId, JoinError> {
        let device = self.member_identity().map_err(JoinError::device)?;
        holds_copies(&device.cert).map_err(JoinError::new)?;
        let now_ns = tilo_clock::try_unix_now_ns()
            .ok_or_else(|| JoinError::device("the clock is before the Unix epoch"))?;
        let signed = self.invitation_bytes(invitation, &device).await?;
        // The invitation's own signature is what is redeemed here, whatever carried it: a link
        // that named the invitation at its host only fetched these bytes.
        let join = tilo_workspace_join::decode_and_verify_invitation(
            &signed,
            Some(device.cert.user_public_key),
            &tilo_user_identity::RevocationList::new(),
            now_ns,
        )?;
        let workspace = join.grant().workspace_id;
        if workspace.is_nil() {
            return Err(JoinError::new("invitation names no valid workspace"));
        }
        let (hint, address) = invitation_route(&join).map_err(JoinError::new)?;
        address
            .validate_invitation(join.grant())
            .map_err(|error| JoinError::device(error.to_string()))?;
        let _joining = self.copy_join_turn(workspace).await;
        let client = WorkspaceJoinClient::new(self.inner.host.endpoint.clone());
        let request_id: [u8; 32] = rand::random();
        let asked = client
            .request(
                address.endpoint_addr.clone(),
                JoinTransportRequest::Challenge(JoinChallengeRequest {
                    signed_invitation: join.signed_invitation().to_vec(),
                    device_cert: device.cert.clone(),
                    request_id,
                }),
            )
            .await
            .map_err(|error| {
                JoinError::device(tilo_peer_state::membership::fit(&error.to_string()))
            })?;
        let Some(answer) = self
            .challenge_of(
                (&device, &hint, workspace),
                &address.endpoint_addr,
                (&join, name),
                asked,
            )
            .await?
        else {
            return Ok(workspace);
        };
        let Some(bootstrap) = self
            .sign_and_complete(
                (&device, &hint, workspace),
                (&client, &address.endpoint_addr),
                (&join, name),
                (answer, request_id),
            )
            .await?
        else {
            return Ok(workspace);
        };
        self.land(
            &device,
            &bootstrap,
            &hint,
            &address.endpoint_addr,
            workspace,
            join.grant().invitee_name.as_deref(),
            name,
        )
        .await
    }

    /// Sign this device's admission on the host's `answer`, the invitation its authority, and
    /// have the host carry it: the bootstrap to land, or nothing when this join lands by the
    /// membership the host committed instead. The signing turn ends with this function.
    async fn sign_and_complete(
        &self,
        (device, hint, workspace): (&MemberDevice, &TransportHint, WorkspaceId),
        (client, at): (&WorkspaceJoinClient, &iroh::EndpointAddr),
        (join, name): (&tilo_workspace_join::VerifiedJoin, Option<&str>),
        (answer, request_id): (tilo_workspace_join::JoinChallengeResponse, [u8; 32]),
    ) -> Result<Option<tilo_workspace_join::JoinBootstrap>, JoinError> {
        let key = device.cert.device_public_key;
        // This device signs its own admission, the invitation its authority:
        // the device that answered carries it to the workspace unchanged. It may be in the
        // workspace already as a further device of its person, with changes of its own the
        // governance it was sent lacks: it signs on those and keeps what it signs, in its turn.
        let turn = tilo_peer_state::own_admission::signing_turn(&workspace.to_string(), key).await;
        // What this device signed into the workspace already, read under the turn: a row that
        // carries this invitation's receipt says it signed its way in on it, and the join lands
        // by that rather than signing it again.
        let own = self.own_admissions(workspace, &key);
        if own
            .iter()
            .any(|row| super::own_admissions::carries(row, join.invite_id()))
        {
            drop(turn);
            self.land_already_redeemed((device, hint, workspace), at, (join, name))
                .await?;
            return Ok(None);
        }
        let redemption = tilo_workspace_join::verify_connection_redemption(
            join.signed_invitation(),
            &device.cert,
            request_id,
            &tilo_user_identity::RevocationList::new(),
            tilo_clock::unix_now_ns(),
        )?;
        let admission = match tilo_peer_state::own_admission::sign_own_admission(
            &workspace.to_string(),
            (&answer.governance, &own),
            &redemption,
            None,
            device.signer.as_ref(),
            tilo_clock::wall(),
        )
        .await
        {
            Ok(admission) => admission,
            // This device's own governance already holds the invitation's receipt: the join
            // lands by the membership committed, as the host's own refresh says.
            Err(why) if tilo_workspace_join::is_refresh(why.code()) => {
                drop(turn);
                self.land_already_redeemed((device, hint, workspace), at, (join, name))
                    .await?;
                return Ok(None);
            }
            Err(why) => return Err(why),
        };
        let proof = tilo_workspace_join::sign_join_proof(answer.challenge, device.signer.as_ref())
            .map_err(JoinError::device)?;
        let bootstrap = match Self::complete_join(client, at, proof, admission.clone()).await {
            Ok(bootstrap) => bootstrap,
            // The host finished this invitation while this device signed: it is in, so the
            // membership it committed is proved and landed, as a spent invitation's ask is.
            Err(why) if tilo_workspace_join::is_refresh(why.code()) => {
                // The admission signed for this answer was never kept, so nothing is
                // forgotten; the turn goes before the proof that takes it again.
                drop(turn);
                self.land_already_redeemed((device, hint, workspace), at, (join, name))
                    .await?;
                return Ok(None);
            }
            Err(why) => return Err(why),
        };
        self.keep_own_admission(workspace, &key, &admission)
            .map_err(JoinError::device)?;
        // The turn ends here: keeping the workspace signs again, in a turn of its own.
        Ok(Some(bootstrap))
    }

    /// The host's answer to this device's challenge: the challenge it signs, or nothing when
    /// the host says it redeemed this invitation for this device already, which is landed here.
    async fn challenge_of(
        &self,
        (device, hint, workspace): (&MemberDevice, &TransportHint, WorkspaceId),
        at: &iroh::EndpointAddr,
        (join, name): (&tilo_workspace_join::VerifiedJoin, Option<&str>),
        answer: JoinTransportResponse,
    ) -> Result<Option<tilo_workspace_join::JoinChallengeResponse>, JoinError> {
        match answer {
            JoinTransportResponse::Challenge(challenge) => Ok(Some(challenge)),
            JoinTransportResponse::Error { code, .. }
                if crate::join_log::already_redeemed(code) =>
            {
                self.land_already_redeemed((device, hint, workspace), at, (join, name))
                    .await?;
                Ok(None)
            }
            // The host's words are the host's: they reach a person as a refusal, fit to show.
            JoinTransportResponse::Error { message, .. } => Err(JoinError::new(
                tilo_peer_state::membership::refused(&message),
            )),
            _ => Err(JoinError::device(
                "the host answered no enrollment challenge",
            )),
        }
    }

    /// A host answered that it redeemed this invitation for this device before: prove the
    /// membership the host committed and land in it, rather than tell the person their
    /// invitation is spent. A device that is not in after all hears its proof's own refusal,
    /// unless the host says where the workspace is kept now, which the join follows.
    async fn land_already_redeemed(
        &self,
        (device, hint, workspace): (&MemberDevice, &TransportHint, WorkspaceId),
        at: &iroh::EndpointAddr,
        (join, name): (&tilo_workspace_join::VerifiedJoin, Option<&str>),
    ) -> Result<WorkspaceId, JoinError> {
        let bootstrap = match self.prove_own(device, at, workspace, &[]).await {
            Ok(bootstrap) => bootstrap,
            // A kept-elsewhere refusal passes on whole: the person follows the workspace to
            // the devices keeping it now, and the rows this device signed stay for that join.
            Err(why) => {
                if why.is_device() {
                    return Err(why);
                }
                if tilo_workspace_join::kept_elsewhere(&why.to_string()).is_some() {
                    return Err(why);
                }
                // The workspace does not have this device: the row it signed for this
                // invitation is stale, so it is forgotten under the turn another signer would
                // take, and only the rows carrying this invitation. The person hears the
                // invitation's own words, fit to show, never the host's raw refusal.
                let key = device.cert.device_public_key;
                let turn =
                    tilo_peer_state::own_admission::signing_turn(&workspace.to_string(), key).await;
                // The host's own code says the invitation is spent, never its words: only the
                // rows carrying this invitation go.
                if tilo_workspace_join::is_refresh(why.code()) {
                    self.forget_own_admission_rows(workspace, &key, join.invite_id());
                }
                drop(turn);
                return Err(JoinError::new(tilo_peer_state::membership::refused(
                    crate::join_log::REDEEMED,
                )));
            }
        };
        self.land(
            device,
            &bootstrap,
            hint,
            at,
            workspace,
            join.grant().invitee_name.as_deref(),
            name,
        )
        .await
    }

    /// Land in `workspace`, which the host admitted this device to as `bootstrap`, held from
    /// `hint` and named `name` among its people: the one asked with, else the one their profile
    /// keeps, else the one the invitation gave them (`invitee_name`).
    async fn land(
        &self,
        device: &MemberDevice,
        bootstrap: &JoinBootstrap,
        hint: &TransportHint,
        at: &iroh::EndpointAddr,
        workspace: WorkspaceId,
        invitee_name: Option<&str>,
        name: Option<&str>,
    ) -> Result<WorkspaceId, JoinError> {
        if bootstrap.workspace_id != workspace {
            return Err(JoinError::new(
                "the device admitted this to another workspace".to_owned(),
            ));
        }
        let kept = self.kept_person_name(device.cert.user_public_key);
        let name = name
            .or(kept.as_deref())
            .or(invitee_name)
            .map(str::trim)
            .filter(|name| !name.is_empty());
        let joined = self
            .keep_joined(device, bootstrap, hint)
            .await
            .map_err(JoinError::device);
        if let Some(name) = name
            && let Err(why) = self.name_at(at, workspace, name).await
        {
            tracing::debug!(%why, "the person is not named in the workspace they joined");
        }
        joined
    }

    /// Hold `bootstrap`'s workspace, which this device's person just joined, here at once, and
    /// put it on their list where this device follows one ([`Self::list_joined`]).
    pub(super) async fn keep_joined(
        &self,
        device: &MemberDevice,
        bootstrap: &JoinBootstrap,
        hint: &TransportHint,
    ) -> Result<WorkspaceId, String> {
        let joined = self
            .hold_member(device, bootstrap, hint, Enrollment::Admitted)
            .await?;
        let id = joined.to_string();
        if self.takes_in_by_list(&id).await
            && let Err(why) = self.list_joined(&id).await
        {
            tracing::warn!(%why, %id, "a joined workspace is not listed yet: the list's follower lists it");
            self.mark_listing(&id, true).await?;
        }
        Ok(joined)
    }

    /// The join's second exchange: this device's proof of possession and the admission it signed,
    /// which the device that answers carries to the workspace and answers the copy to hold here.
    async fn complete_join(
        client: &WorkspaceJoinClient,
        endpoint_addr: &iroh::EndpointAddr,
        proof: JoinProof,
        admission: Vec<Vec<u8>>,
    ) -> Result<JoinBootstrap, JoinError> {
        match client
            .request(
                endpoint_addr.clone(),
                JoinTransportRequest::Complete(JoinCompleteRequest { proof, admission }),
            )
            .await
            .map_err(|error| {
                JoinError::device(tilo_peer_state::membership::fit(&error.to_string()))
            })? {
            JoinTransportResponse::Complete(bootstrap) => Ok(bootstrap),
            // The host finished this invitation while this device signed: the refresh code
            // lands it by the membership the host committed, not as a refusal.
            JoinTransportResponse::Error { code, .. }
                if crate::join_log::already_redeemed(code) =>
            {
                Err(JoinError::coded(
                    crate::join_log::REDEEMED,
                    tilo_workspace_join::JOIN_COMPLETED_REFRESH,
                ))
            }
            JoinTransportResponse::Error { message, .. } => Err(JoinError::new(
                tilo_peer_state::membership::refused(&message),
            )),
            _ => Err(JoinError::device(
                "the host did not complete the enrollment".to_owned(),
            )),
        }
    }

    /// Ask the device at `addr` to name this device's person `name` in `workspace`.
    async fn name_at(
        &self,
        addr: &iroh::EndpointAddr,
        workspace: WorkspaceId,
        name: &str,
    ) -> Result<(), String> {
        use tilo_actions::remote::{InvokeArgument, InvokeRequest, RemoteActionTarget};
        let named = workspace.to_string();
        let remote = Arc::new(self.action_service().remote(
            &self.inner.host.endpoint,
            addr,
            &named,
        ));
        let mut arguments = serde_json::Map::new();
        arguments.insert(
            "name".to_owned(),
            serde_json::Value::String(name.to_owned()),
        );
        let request = InvokeRequest {
            asks: false,
            invocation: tilo_actions::InvocationId::new(),
            target: RemoteActionTarget {
                provider: tilo_actions::remote::WORKSPACE_GOVERNANCE_PROVIDER.to_owned(),
                address: tilo_actions::remote::workspace_governance_address(&named, NAME),
            },
            argument: InvokeArgument::Json(arguments),
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        };
        // The name is a change this device signs, in each workspace there it is a member of, as
        // the device asks for each in turn.
        let mut request = request;
        let mut signed_on = None;
        loop {
            match Arc::clone(&remote)
                .invoke_until_settled(request.clone(), NAMING_WITHIN)
                .await
            {
                Some(Ok(tilo_actions::InvocationUpdate::Succeeded { .. })) => return Ok(()),
                Some(Err(tilo_actions::remote::ActionCallError::SignatureRequired(facts)))
                    if signed_on.as_ref() != Some(&facts) =>
                {
                    let device = self
                        .inner
                        .member
                        .device()
                        .ok_or("this service acts as no device")?;
                    request = tilo_peer_state::asked_signing::signed_again(
                        &request,
                        &facts,
                        (&device.cert, device.signer.as_ref()),
                        super::system_time(tilo_clock::unix_now_ns()),
                    )
                    .await?;
                    signed_on = Some(facts);
                }
                Some(Ok(tilo_actions::InvocationUpdate::Failed { error, .. })) => {
                    return Err(error.message);
                }
                Some(Ok(_)) => return Err("no answer in time".to_owned()),
                Some(Err(error)) => return Err(error.to_string()),
                None => return Err("the device is not reached".to_owned()),
            }
        }
    }

    /// Hold `workspace`, which this device is a member of, as a member copy synced with the
    /// device `hint` names: this device proves its membership there and takes the workspace as
    /// that device answers it. What a device's session asks for each workspace it takes part in
    /// that its service does not hold yet, such as one it joined before its service held the
    /// workspaces it joins.
    ///
    /// # Errors
    ///
    /// This service acts as no device, the address `hint` carries is not the workspace's, this
    /// device's own service serves the workspace, the device `hint` names refuses this device's
    /// membership or cannot be reached, or the copy could not be kept.
    pub async fn hold_as_member(
        &self,
        workspace: WorkspaceId,
        hint: &TransportHint,
    ) -> Result<WorkspaceId, String> {
        // The proof waits on the device serving the workspace; the gate is taken again where
        // the copy is held, and not across that wait.
        self.prove_and_hold(workspace, hint).await
    }

    // On a copied disk, automatic entry can start a live link while a join is
    // signing on the same history. The link and the join would then both use
    // the device's next sequence number. Keep the turn until the reply lands.
    async fn copy_join_turn(
        &self,
        workspace: WorkspaceId,
    ) -> Option<tokio::sync::OwnedMutexGuard<()>> {
        let state = self.inner.workspaces.get(&workspace.to_string())?;
        let joining = Arc::clone(&state.lock().await.joining);
        Some(joining.lock_owned().await)
    }

    /// [`Self::hold_as_member`], unless the workspace is held and synced here as this device
    /// already: what the person's list or a copied machine asks of this device. Recheck
    /// after an invitation for the same copy has landed.
    ///
    /// # Errors
    ///
    /// As [`Self::hold_as_member`].
    async fn enter_as_member(
        &self,
        workspace: WorkspaceId,
        hint: &TransportHint,
    ) -> Result<WorkspaceId, String> {
        let _joining = self.copy_join_turn(workspace).await;
        {
            let _entering = self.inner.member.entering.lock().await;
            if self.member_link_up(workspace)
                && self.holds_as_this_device(&workspace.to_string()).await
            {
                return Ok(workspace);
            }
        }
        // The proof waits on the device serving the workspace; the gate is taken again where
        // the copy is held, and a workspace a join landed first is found held there.
        self.prove_and_hold(workspace, hint).await
    }

    /// Prove this device's membership of `workspace` at the device `hint` names and hold what it
    /// answers.
    async fn prove_and_hold(
        &self,
        workspace: WorkspaceId,
        hint: &TransportHint,
    ) -> Result<WorkspaceId, String> {
        let device = self.member_identity()?;
        holds_copies(&device.cert)?;
        let (address, _) =
            WorkspaceDeviceHintV1::authenticate_transport_hint(hint).map_err(|e| e.to_string())?;
        let entered = self
            .inner
            .member
            .entered
            .lock_recover()
            .remove(&workspace)
            .unwrap_or_default();
        let refused = match self
            .prove_own(&device, &address.endpoint_addr, workspace, &entered)
            .await
        {
            Ok(bootstrap) => {
                return self
                    .hold_member(&device, &bootstrap, hint, Enrollment::Proven)
                    .await;
            }
            Err(refused) => refused.to_string(),
        };
        // A device that let the workspace go names the devices keeping it now: entered at the
        // first of them that answers, one step on and no further.
        let Some(keeping) = tilo_workspace_join::kept_elsewhere(&refused) else {
            return Err(refused);
        };
        let mut why = "none of the devices keeping it now answered".to_owned();
        for kept in &keeping {
            let Ok((address, _)) = WorkspaceDeviceHintV1::authenticate_transport_hint(kept) else {
                continue;
            };
            if address.workspace_id != workspace {
                continue;
            }
            match self
                .prove_own(&device, &address.endpoint_addr, workspace, &entered)
                .await
            {
                Ok(bootstrap) => {
                    return self
                        .hold_member(&device, &bootstrap, kept, Enrollment::Proven)
                        .await;
                }
                Err(error) => why = error.to_string(),
            }
        }
        Err(why)
    }

    /// How many rows this device signed of its own into `workspace` and keeps for its next
    /// signing: what a test checks after a refused entry leaves none.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn own_admission_rows(&self, workspace: WorkspaceId) -> usize {
        match self.member_identity() {
            Ok(device) => self
                .own_admissions(workspace, &device.cert.device_public_key)
                .len(),
            Err(_) => 0,
        }
    }

    /// Keep `list`, `workspace`'s member list as this device's session holds it once it entered
    /// it, its own admission on it, for the proof of membership that takes the workspace in here:
    /// the host sends that proof only what the list lacks, so the list reaches the device once.
    pub fn keep_entered_list(&self, workspace: WorkspaceId, list: Vec<Vec<u8>>) {
        self.inner
            .member
            .entered
            .lock_recover()
            .insert(workspace, list);
    }

    /// Prove `device`'s membership of `workspace` at the device serving it at `host`: what it
    /// answers. A row of its own the device signs there builds on what it signed into the
    /// workspace before, a redemption still on its way among it, and is kept for the next.
    /// `held` is the workspace's governance as the device holds it already, as it entered: the
    /// host sends only the rest.
    async fn prove_own(
        &self,
        device: &MemberDevice,
        host: &iroh::EndpointAddr,
        workspace: WorkspaceId,
        held: &[Vec<u8>],
    ) -> Result<tilo_workspace_join::JoinBootstrap, JoinError> {
        let key = device.cert.device_public_key;
        let _turn = tilo_peer_state::own_admission::signing_turn(&workspace.to_string(), key).await;
        let (bootstrap, signed) = tilo_peer_state::owner::enroll::prove_membership(
            &WorkspaceJoinClient::new(self.inner.host.endpoint.clone()),
            host,
            workspace,
            &device.cert,
            device.signer.as_ref(),
            (&self.own_admissions(workspace, &key), held),
        )
        .await?;
        self.keep_own_admission(workspace, &key, &signed)
            .map_err(JoinError::device)?;
        Ok(bootstrap)
    }

    /// Keep each of `entering`, a workspace and the devices keeping it, as a copy synced with the
    /// first of them that answers: the workspaces this device takes part in that its service does
    /// not keep yet. Each that is not taken in is answered with why, and left for the next call.
    pub async fn hold_as_members(
        &self,
        entering: impl IntoIterator<Item = (WorkspaceId, Vec<TransportHint>)>,
    ) -> Vec<(WorkspaceId, String)> {
        let mut missing = Vec::new();
        'workspaces: for (workspace, keeping) in entering {
            #[cfg(test)]
            super::test_holds::passed(&super::test_holds::join(
                &self.inner.host.cert.device_public_key,
                &workspace.to_string(),
            ))
            .await;
            let mut why = Vec::new();
            for hint in &keeping {
                match tokio::time::timeout(HOLD_WITHIN, self.enter_as_member(workspace, hint)).await
                {
                    Ok(Ok(_)) => continue 'workspaces,
                    Ok(Err(error)) => why.push(error),
                    Err(_) => why.push(format!(
                        "the device keeping it did not answer within {} seconds",
                        HOLD_WITHIN.as_secs()
                    )),
                }
            }
            let why = match why.as_slice() {
                [] => "none of your devices has said yet where it is kept".to_owned(),
                [one] => one.clone(),
                [.., last] => format!(
                    "none of the {} devices keeping it answered; the last said: {last}",
                    why.len()
                ),
            };
            tracing::warn!(%why, %workspace, "a workspace this device takes part in is not held on its service");
            missing.push((workspace, why));
        }
        missing
    }

    /// Hold `bootstrap` as a member copy of the workspace it answers, synced
    /// with the device `hint` names, as `device` certifies. Asked again, the
    /// copy takes in what the answer carries.
    ///
    /// # Errors
    ///
    /// The answer or the address does not hold up, or the copy could not be
    /// kept here.
    #[expect(
        clippy::too_many_lines,
        reason = "one hold: the copy a workstation's disk kept, and the one taken in here"
    )]
    pub(super) async fn hold_member(
        &self,
        device: &MemberDevice,
        bootstrap: &JoinBootstrap,
        hint: &TransportHint,
        enrollment: Enrollment,
    ) -> Result<WorkspaceId, String> {
        // Holding is the device-wide change a join, a take-in and the list's pass all make, so
        // it is taken under the gate and re-checks what is held: the waits that led here, the
        // proof and its answer, ran outside it.
        let _entering = self.inner.member.entering.lock().await;
        holds_copies(&device.cert)?;
        if self.stopped() {
            return Err(
                "this device's workspace service has stopped; its next part holds it".to_owned(),
            );
        }
        let (address, _) =
            WorkspaceDeviceHintV1::authenticate_transport_hint(hint).map_err(|e| e.to_string())?;
        if hosted_by(hint, &device.cert.device_public_key) {
            return Err("this device's own service enters it".into());
        }
        address
            .validate_bootstrap(bootstrap)
            .map_err(|e| e.to_string())?;
        if address.workspace_id != bootstrap.workspace_id {
            return Err("the address names another workspace".into());
        }
        let workspace = bootstrap.workspace_id;
        let name = workspace.to_string();
        let now = tilo_clock::wall();
        let _holding = self.inner.member.holding.lock().await;
        let held = self.inner.workspaces.get(&name);
        let mut enrolled = 1;
        // Whether this hold enrolls the copy anew, so the runs admitted to it before are over:
        // a copy held again under the admission it kept, through the same serving device, is
        // the enrollment its runs were admitted under, and they go on.
        let mut enrolled_anew = true;
        // Whether this device is taken into the workspace now, never having held it before.
        let mut taken_in = false;
        // Whether the workspace is the joining person's own, handed to them as its owner. The
        // answer names no owner's authority (its role is the strongest member role instead), so
        // the governance taken in is what says whose the workspace is.
        let mut theirs = false;
        if let Some(held) = held {
            let mut hosted = held.lock().await;
            // A copy the workspace names this device as keeping is its own: it holds the
            // workspace, and joining it through another holder takes nothing in. The runs
            // admitted to it go on, and no member copy replaces it.
            if hosted.member.is_none()
                && keeps_itself(&hosted.peer(), &self.inner.host.cert.device_public_key)
            {
                return Ok(workspace);
            }
            // A disk copied from the machine that serves this workspace kept the workspace as
            // that machine does, and served it here while no link to the machine reached this
            // one. The machine serving it answered this device, so this machine holds the
            // workspace as a member copy of it from now on: what it reads and writes reaches
            // the workspace, and the copy it kept answers until then.
            let copied = hosted.member.is_none();
            // The device serving the workspace, as the copy holds it now: a copy held again by
            // the same device keeps its link.
            let serving_changed = hosted
                .member
                .as_ref()
                .is_none_or(|member| member.addr != address.endpoint_addr);
            let mut peer = hosted.peer().clone();
            // What it writes from now on is this device's own, never the machine's it copied.
            if copied {
                peer.write_as_member(device.device());
            }
            take_governance(&mut peer, bootstrap, now)?;
            *hosted.peer.lock() = peer;
            if let Some(member) = hosted.member.as_mut() {
                enrolled_anew = enrollment == Enrollment::Admitted || member.hint != *hint;
                member.addr = address.endpoint_addr.clone();
                member.hint = hint.clone();
                if enrolled_anew {
                    member.continuity = member.continuity.saturating_add(1);
                }
                enrolled = member.continuity;
            } else {
                hosted.member = Some(Member {
                    addr: address.endpoint_addr.clone(),
                    hint: hint.clone(),
                    continuity: enrolled,
                });
            }
            if copied {
                hosted.persist()?;
                self.bind_member(&hosted).await?;
                self.inner.direct.release(workspace);
                self.inner.readings.hold(&name, &held, hosted.reading());
            }
            if let Err(error) = keep_member(&hosted.path, hint) {
                tracing::warn!(%name, %error, "a member copy's device address was not kept");
            }
            drop(hosted);
            if copied {
                tracing::info!(
                    %name,
                    "this machine was copied from the device that serves the workspace, and \
                     holds it as a member copy of it from now on"
                );
            }
            // A copy held again takes in what the new answer carries, and is synced again only
            // when the device serving it changed or its link is down: a live link to the same
            // device is kept, and the frames it is carrying are not thrown away under it.
            if serving_changed || !self.member_link_up(workspace) {
                self.serve_member(&held, device).await?;
            }
        } else {
            taken_in = true;
            let path = self.inner.dir.join(format!("{name}.workspace"));
            let keys = self.device_keys();
            let mut hosted = if path.exists() {
                let hosted = HostedWorkspace::open(path.clone(), keys.as_ref())?;
                // A copy let go of here is kept again: it opens with the service once more.
                let _ = std::fs::remove_file(path.with_extension(super::RELEASED));
                let mut peer = hosted.peer().clone();
                take_governance(&mut peer, bootstrap, now)?;
                *hosted.peer.lock() = peer;
                hosted
            } else {
                // A copy taken in afresh has caught up with nothing yet, whatever a copy of the
                // same workspace held here before said.
                forget_member(&path)?;
                HostedWorkspace::adopt_member(
                    path.clone(),
                    name.clone(),
                    bootstrap,
                    keys.as_ref(),
                    &device.signer,
                    now,
                )?
            };
            hosted.member = Some(Member {
                addr: address.endpoint_addr.clone(),
                hint: hint.clone(),
                continuity: enrolled,
            });
            theirs = hosted.peer().owner() == device.cert.user_public_key;
            hosted.persist()?;
            if let Err(error) = keep_member(&hosted.path, hint) {
                tracing::warn!(%name, %error, "a member copy's device address was not kept");
            }
            self.bind_member(&hosted).await?;
            let state = self.read_held(&name, hosted);
            self.keep_held(&name, &state).await;
            // Synced once it is held: what the serving device sends from the start is kept in it.
            self.serve_member(&state, device).await?;
        }
        if let Ok(mut materials) = self.inner.member.materials.lock() {
            materials.insert(workspace, (hint.clone(), enrolled));
        }
        // A run admitted under another enrollment of this copy is over.
        if enrolled_anew {
            self.inner.executions.fence(workspace);
        }
        self.inner.member.held.notify_waiters();
        tracing::info!(%name, workspace_id = %workspace, "holding a workspace this device joined as a member");
        // A workspace a site made for them and handed to them as its owner is theirs: listed. One
        // they joined was listed before it was taken in ([`Self::take_in_joined`]), and any other
        // — one another person's agent or API made for them — is not.
        if taken_in
            && theirs
            && let Ok(summary) = self.summary(&name).await
        {
            self.list_for(
                &device.cert.user_public_key,
                &summary.workspace,
                &summary.name,
            )
            .await;
        }
        Ok(workspace)
    }

    /// Stop syncing every member copy this device keeps: the part that served on this service
    /// has ended, and a link left running would hold the endpoint it was dialled from open.
    pub(super) fn let_go_members(&self) {
        let Ok(mut all) = self.inner.member.syncing.lock() else {
            return;
        };
        let taken = std::mem::take(&mut *all);
        for (workspace, syncing) in taken {
            syncing.abort();
            if let Ok(mut links) = self.inner.member.links.lock() {
                links.remove(&workspace);
            }
            if let Ok(mut ups) = self.inner.member.up.lock() {
                ups.remove(&workspace);
            }
        }
    }

    /// Stop syncing the member copy `workspace`, which this device let go of: its link, its wait
    /// for the group's keys and its answers end with it.
    pub(super) fn let_go_member(&self, workspace: WorkspaceId) {
        if let Ok(mut all) = self.inner.member.syncing.lock()
            && let Some(syncing) = all.remove(&workspace)
        {
            syncing.abort();
        }
        if let Ok(mut links) = self.inner.member.links.lock() {
            links.remove(&workspace);
        }
        if let Ok(mut ups) = self.inner.member.up.lock() {
            ups.remove(&workspace);
        }
        if let Ok(mut materials) = self.inner.member.materials.lock() {
            materials.remove(&workspace);
        }
    }

    /// The material a run admitted to `workspace`, a member copy, is pinned
    /// to: the device the copy acts as, the device serving it, and how often
    /// the copy was enrolled. `None` for a workspace this device does not
    /// hold as a member copy.
    #[must_use]
    pub fn member_material(&self, workspace: WorkspaceId) -> Option<MemberMaterial> {
        let device = self.inner.member.device()?;
        let (hint, continuity) = {
            let materials = self.inner.member.materials.lock().ok()?;
            materials.get(&workspace)?.clone()
        };
        Some(MemberMaterial {
            cert: device.cert.clone(),
            hint,
            continuity,
        })
    }

    /// Told each time a workspace is held here as a member copy.
    #[must_use]
    pub fn members_held(&self) -> Arc<tokio::sync::Notify> {
        Arc::clone(&self.inner.member.held)
    }

    /// Each write of another device that a workspace kept here took in, in
    /// the order it was taken: a member's write to a workspace this service
    /// hosts, and every write the device serving a member copy sends. This
    /// device's own writes are not told: its apps have them already. A slow
    /// receiver lags, and then reads again what it follows.
    #[must_use]
    pub fn admitted_writes(&self) -> tokio::sync::broadcast::Receiver<AdmittedWrite> {
        self.inner.member.writes.subscribe()
    }

    /// The device this service's member copies act as, once it is handed one:
    /// the device whose own writes [`Self::admitted_writes`] does not tell.
    pub(super) fn member_device_key(&self) -> Option<[u8; 32]> {
        self.inner.member.device().map(|device| device.device())
    }

    /// Every workspace held here as a member copy. Read without any
    /// workspace's lock ([`super::readings`]): a workspace busy taking in a
    /// flood of changes is still held here, and a read of it never waits
    /// behind them.
    pub async fn member_ids(&self) -> Vec<WorkspaceId> {
        let kept: Vec<WorkspaceId> = self
            .inner
            .workspaces
            .keys()
            .into_iter()
            .filter_map(|workspace| WorkspaceId::parse(&workspace))
            .collect();
        let mut ids = Vec::new();
        for workspace in kept {
            if self
                .reading(workspace)
                .await
                .is_some_and(|reading| reading.member)
            {
                ids.push(workspace);
            }
        }
        ids
    }

    /// Every workspace kept here, a member copy or one this device hosts,
    /// as its governance describes it ([`describe`]).
    pub async fn described(&self) -> Vec<tilo_desktop_model::Workspace> {
        let kept: Vec<WorkspaceId> = self.ids().await;
        let mut described = Vec::new();
        for workspace in kept {
            if let Some(reading) = self.reading(workspace).await {
                let (name, peer) = named_copy(&reading);
                described.extend(describe(workspace, &name, &peer));
            }
        }
        described
    }

    /// Whether the history the device serving `workspace` keeps is in hand on
    /// this copy's link and taken into its store, and a watch of it: true once
    /// the link caught up and no replay of the workspace runs, false again while
    /// a link being made catches up or a replay takes in what waited.
    ///
    /// A record that arrived before the app record installing its kind waits,
    /// and the app record's arrival replays it: only after that replay does the
    /// copy hold what its history carries. Only once this is true does this
    /// copy's [`crate::workspace_documents::DocumentRead::Absent`] mean the
    /// workspace holds nothing, rather than that what it holds has not arrived:
    /// a folder synced from this copy reads what is absent here as absent there.
    #[must_use]
    pub fn member_caught_up(
        &self,
        workspace: WorkspaceId,
    ) -> Option<tokio::sync::watch::Receiver<bool>> {
        self.member_caught_up_watched(workspace)
    }

    /// Whether `workspace`'s member copy is caught up now, as [`Self::member_caught_up`] says it.
    /// `false` for a workspace held here as no member copy.
    #[must_use]
    pub fn member_settled(&self, workspace: WorkspaceId) -> bool {
        self.member_caught_up(workspace)
            .is_some_and(|caught_up| *caught_up.borrow())
    }

    /// Whether `workspace`'s member copy caught up with the device serving it at least once, here
    /// or before a restart: until it has, what it reads as none is never the workspace's answer.
    #[must_use]
    pub fn caught_up_once(&self, workspace: WorkspaceId) -> bool {
        let path = self.inner.dir.join(format!("{workspace}.workspace"));
        match member_file(&path) {
            Ok(kept) => kept.is_some_and(|kept| kept.caught_up),
            Err(error) => {
                tracing::warn!(%workspace, %error, "whether a member copy caught up does not read, so it waits to catch up");
                false
            }
        }
    }

    /// Wait until `workspace`'s member copy took in what the device serving it told it by now:
    /// the link's history in hand, every frame the link brought by the time this was asked taken
    /// in, and the replays those frames asked for run. What is told after it was asked does not
    /// make it wait longer. `false` when no link is up, or the link ended while it waited.
    pub(crate) async fn took_in_what_was_told(&self, workspace: WorkspaceId) -> bool {
        let Ok(mut up) = self.member_up(workspace) else {
            return false;
        };
        if !*up.borrow_and_update() {
            return false;
        }
        let name = workspace.to_string();
        let taken_in = async {
            let Some(link) = self.member_link(workspace) else {
                return false;
            };
            if link.caught_up().wait_for(|in_hand| *in_hand).await.is_err() {
                return false;
            }
            let (ask, answer) = tokio::sync::oneshot::channel();
            let asked = self
                .inner
                .member_followers
                .lock_recover()
                .get(&name)
                .is_some_and(|follower| follower.send(ask).is_ok());
            if asked && answer.await.is_err() {
                return false;
            }
            // The frames taken in asked for their replay as they landed. The pass running now
            // may have started before the last of them did, so when another was asked after it,
            // that one is waited for too; passes asked later still are not.
            let mut moved = self.inner.replays_moved.subscribe();
            let target = {
                let again = self.inner.replaying.lock_recover().get(&name).copied();
                let Some(again) = again else {
                    return true;
                };
                // A pass that ends in between counts here already: the wait is at most one pass
                // longer, and a replay that stopped ends it at once.
                let passes = self
                    .inner
                    .replay_passes
                    .lock_recover()
                    .get(&name)
                    .copied()
                    .unwrap_or(0);
                passes.saturating_add(if again { 2 } else { 1 })
            };
            loop {
                let done = !self.inner.replaying.lock_recover().contains_key(&name)
                    || self
                        .inner
                        .replay_passes
                        .lock_recover()
                        .get(&name)
                        .is_some_and(|passes| *passes >= target);
                if done {
                    return true;
                }
                if moved.changed().await.is_err() {
                    return false;
                }
            }
        };
        let took_in = tokio::select! {
            took_in = taken_in => took_in,
            _ = up.wait_for(|up| !*up) => false,
        };
        if took_in && !self.caught_up_once(workspace) {
            let at = self.inner.dir.join(format!("{name}.workspace"));
            match tokio::task::spawn_blocking(move || keep_caught_up(&at)).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    tracing::warn!(%workspace, %error, "that a member copy caught up was not kept");
                }
                Err(error) => {
                    tracing::warn!(%workspace, %error, "that a member copy caught up was not kept");
                }
            }
        }
        took_in
    }

    /// [`Self::member_caught_up`]'s watch, one per member copy while its link lasts: false until
    /// the link caught up, the copy's reader took in every frame the link told it by then, and no
    /// replay of the workspace runs.
    fn member_caught_up_watched(
        &self,
        workspace: WorkspaceId,
    ) -> Option<tokio::sync::watch::Receiver<bool>> {
        let name = workspace.to_string();
        if let Some(said) = self.inner.member_caught.lock_recover().get(&name) {
            return Some(said.subscribe());
        }
        let mut link = self.member_link(workspace)?.caught_up();
        let mut moved = self.inner.replays_moved.subscribe();
        let said = {
            let mut caught = self.inner.member_caught.lock_recover();
            if let Some(said) = caught.get(&name) {
                return Some(said.subscribe());
            }
            caught
                .entry(name.clone())
                .or_insert_with(|| tokio::sync::watch::channel(false).0)
                .clone()
        };
        let caught_up = said.subscribe();
        let weak = Arc::downgrade(&self.inner);
        // Asked on a thread no runtime drives (a part's own thread), the watch runs on this
        // service's own: a watch that cannot start leaves the copy read as not caught up.
        let Some(runtime) = tokio::runtime::Handle::try_current()
            .ok()
            .or_else(|| self.record_writes_runtime())
        else {
            self.inner.member_caught.lock_recover().remove(&name);
            return None;
        };
        runtime.spawn(async move {
            // Whether this copy's file keeps that it caught up once.
            let mut kept_once = false;
            loop {
                link.mark_unchanged();
                moved.mark_unchanged();
                let linked = *link.borrow();
                let now = if linked {
                    let Some(inner) = weak.upgrade() else {
                        return;
                    };
                    let (ask, answer) = tokio::sync::oneshot::channel();
                    let asked = inner
                        .member_followers
                        .lock_recover()
                        .get(&name)
                        .is_some_and(|follower| follower.send(ask).is_ok());
                    drop(inner);
                    if asked {
                        let _ = answer.await;
                    }
                    // The frames taken in asked for their replay as they landed: none running
                    // now means what waited for them is in.
                    let Some(inner) = weak.upgrade() else {
                        return;
                    };
                    !inner.replaying.lock_recover().contains_key(&name)
                } else {
                    false
                };
                if now && !kept_once {
                    let Some(inner) = weak.upgrade() else {
                        return;
                    };
                    let at = inner.dir.join(format!("{name}.workspace"));
                    drop(inner);
                    let kept = tokio::task::spawn_blocking(move || keep_caught_up(&at)).await;
                    match kept {
                        Ok(Ok(())) => kept_once = true,
                        Ok(Err(error)) => {
                            tracing::warn!(workspace = %name, %error, "that a member copy caught up was not kept");
                        }
                        Err(error) => {
                            tracing::warn!(workspace = %name, %error, "that a member copy caught up was not kept");
                        }
                    }
                }
                said.send_if_modified(|was| std::mem::replace(was, now) != now);
                let gone = tokio::select! {
                    changed = link.changed() => changed.is_err(),
                    changed = moved.changed() => changed.is_err(),
                };
                if gone {
                    // The link is gone: the next reader watches the one made after it.
                    if let Some(inner) = weak.upgrade() {
                        let mut caught = inner.member_caught.lock_recover();
                        if caught
                            .get(&name)
                            .is_some_and(|kept| kept.same_channel(&said))
                        {
                            caught.remove(&name);
                        }
                    }
                    return;
                }
            }
        });
        Some(caught_up)
    }

    /// `workspace`'s member copy as this device holds it: the name its
    /// governance gives it, and the replica it syncs. `None` for a workspace
    /// this service does not hold as a member copy.
    pub async fn member_copy(&self, workspace: WorkspaceId) -> Option<(String, StatePeer)> {
        let reading = self.reading(workspace).await?;
        reading.member.then(|| named_copy(&reading))
    }

    /// `workspace`'s copy as this device holds it, when this device hosts
    /// it here rather than as a member: the name its governance gives it and
    /// the replica it keeps. `None` for a member copy or a workspace not held
    /// here.
    pub async fn hosted_copy(&self, workspace: WorkspaceId) -> Option<(String, StatePeer)> {
        let reading = self.reading(workspace).await?;
        (!reading.member).then(|| named_copy(&reading))
    }

    /// Whether this device hosts `workspace` here rather than holding a member copy of it:
    /// what [`Self::hosted_copy`] answers, without copying the replica it would hand back.
    pub async fn hosts_here(&self, workspace: WorkspaceId) -> bool {
        self.reading(workspace)
            .await
            .is_some_and(|reading| !reading.member)
    }

    /// Send `message` on `workspace`'s member link, while it is up: whether
    /// it was sent. A message handed to a link whose connection is not up
    /// reaches no store of its own — group governance is kept nowhere — so
    /// the caller is told it was not sent, and keeps it for a later pass.
    #[must_use]
    pub fn send_member(&self, workspace: WorkspaceId, message: NeighbourMsg) -> bool {
        if !self.member_up_now(workspace) {
            return false;
        }
        self.member_link(workspace)
            .is_some_and(|link| link.send(message).is_ok())
    }

    /// Whether `workspace`'s member copy is linked to the device serving it
    /// now.
    fn member_up_now(&self, workspace: WorkspaceId) -> bool {
        self.inner
            .member
            .up
            .lock()
            .ok()
            .and_then(|ups| ups.get(&workspace).map(|up| *up.borrow()))
            .unwrap_or(false)
    }

    /// The person the device this member copy acts as acts for in
    /// `workspace`, as its governance admits it now.
    pub async fn member_actor(&self, workspace: WorkspaceId) -> Option<String> {
        let device = self.member_identity().ok()?;
        let (_, state) = self.member_copy(workspace).await?;
        let member = state
            .permissions(device.cert.device_public_key, tilo_clock::wall())
            .ok()?;
        member.person_id().map(str::to_owned)
    }

    /// Whether `workspace` is held here and its governance names this device's certificate: a
    /// copy a machine kept as the device it was copied from names that device, not this one.
    pub(crate) async fn holds_as_this_device(&self, workspace: &str) -> bool {
        let own = self.device_cert().device_public_key;
        let state = self.inner.workspaces.get(workspace);
        let Some(state) = state else {
            return false;
        };
        let hosted = state.lock().await;
        hosted
            .peer()
            .certificates()
            .iter()
            .any(|cert| cert.device_public_key == own)
    }

    /// The workspaces held here whose governance names no certificate of this device, nor this
    /// device among those keeping them, each with
    /// where the device serving it is reached: a machine copied from another holds them as the
    /// device it was copied from, and enters each again as itself
    /// ([`Self::hold_as_members`]).
    pub(crate) async fn held_as_another_device(&self) -> Vec<(WorkspaceId, TransportHint)> {
        let own = self.device_cert().device_public_key;
        let held = self.inner.workspaces.entries();
        let mut entering = Vec::new();
        for (name, state) in held {
            let Some(workspace) = WorkspaceId::parse(&name) else {
                continue;
            };
            let hosted = state.lock().await;
            let peer = hosted.peer();
            if peer
                .certificates()
                .iter()
                .any(|cert| cert.device_public_key == own)
            {
                continue;
            }
            // A copy the workspace names this very device as keeping was handed to it: it holds
            // the workspace as itself, though its own row on the member list may not have
            // arrived yet. Only a disk copied from another device is held as that device.
            if hosted.member.is_none() && keeps_itself(&peer, &own) {
                continue;
            }
            // A member copy syncs with the device serving it; a disk copied from that device
            // holds the workspace as its holder, and enters at the holder its governance names.
            let hint = match hosted.member.as_ref() {
                Some(member) => Some(member.hint.clone()),
                None => peer
                    .governance()
                    .keeping_devices()
                    .into_iter()
                    .find(|hint| hint.host.device_public_key != own),
            };
            drop(peer);
            drop(hosted);
            if let Some(hint) = hint {
                entering.push((workspace, hint));
            }
        }
        entering
    }

    /// The copies kept here that the person joined on this device and their list does not
    /// name yet ([`listing_due`]).
    ///
    /// # Errors
    /// A copy's file could not be read.
    pub(crate) async fn listing_due(&self) -> Result<Vec<String>, String> {
        let kept = self.inner.workspaces.entries();
        let mut due = Vec::new();
        for (name, state) in kept {
            let hosted = state.lock().await;
            if hosted.member.is_some() && listing_due(&hosted.path)? {
                due.push(name);
            }
        }
        Ok(due)
    }

    /// Keep that the person joined `workspace` on this device, kept at the device `hint` names,
    /// while their list did not read yet: before it is held, so the follower of their list goes on
    /// taking it in if this attempt does not, and lists it once it holds it.
    ///
    /// # Errors
    /// The file could not be written.
    pub(crate) fn mark_joining(
        &self,
        workspace: WorkspaceId,
        hint: &TransportHint,
    ) -> Result<(), String> {
        let bytes = postcard::to_stdvec(hint).map_err(|error| error.to_string())?;
        let file = self.inner.dir.join(format!("{workspace}.{JOINING}"));
        tilo_files::native::atomic::write(&file, &bytes).map_err(|error| error.to_string())
    }

    /// The joins made here that are not held yet ([`Self::mark_joining`]), each with where it is
    /// kept. One whose file does not read names nowhere to take it in from: it goes, said once.
    ///
    /// # Errors
    /// The directory could not be read.
    pub(crate) fn joining(&self) -> Result<Vec<(WorkspaceId, TransportHint)>, String> {
        let entries = match std::fs::read_dir(&self.inner.dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.to_string()),
        };
        let mut joining = Vec::new();
        for entry in entries {
            let path = entry.map_err(|error| error.to_string())?.path();
            if path.extension().and_then(|extension| extension.to_str()) != Some(JOINING) {
                continue;
            }
            let id = path
                .file_stem()
                .and_then(|stem| WorkspaceId::parse(&stem.to_string_lossy()));
            let hint = std::fs::read(&path)
                .map_err(|error| error.to_string())
                .and_then(|bytes| {
                    postcard::from_bytes::<TransportHint>(&bytes).map_err(|error| error.to_string())
                });
            match (id, hint) {
                (Some(id), Ok(hint)) => joining.push((id, hint)),
                (id, hint) => {
                    let error = hint.err().unwrap_or_default();
                    tracing::warn!(file = %path.display(), named = id.is_some(), %error,
                        "a join kept here does not read, so it names nowhere to take it in from: it goes");
                    forget_file(&path)?;
                }
            }
        }
        Ok(joining)
    }

    /// Forget the join of `workspace` kept here ([`Self::mark_joining`]): it is held, or went.
    ///
    /// # Errors
    /// The file could not be removed.
    pub(crate) fn forget_joining(&self, workspace: &str) -> Result<(), String> {
        forget_file(&self.inner.dir.join(format!("{workspace}.{JOINING}")))
    }

    /// Say whether the copy of `workspace` kept here is still to go on the person's list.
    ///
    /// # Errors
    /// It is not kept here as a copy another device serves, or its file could not be written.
    pub(crate) async fn mark_listing(&self, workspace: &str, due: bool) -> Result<(), String> {
        let state = self
            .inner
            .workspaces
            .get(workspace)
            .ok_or_else(|| format!("{workspace} is not kept on this device"))?;
        let hosted = state.lock().await;
        let member = hosted
            .member
            .as_ref()
            .ok_or_else(|| format!("{workspace} is not served to this device by another"))?;
        mark_listing(&hosted.path, &member.hint, due)
    }

    /// Whether `workspace` is held here as a member copy of another device.
    ///
    /// # Errors
    ///
    /// The workspace could not be read now.
    pub async fn is_member(&self, workspace: &str) -> Result<bool, String> {
        // Read as the workspace is read without its lock: what it holds is kept in step with the
        // copy each time it becomes or stops being a member copy, so a write that asks first does
        // not wait behind whatever holds the workspace now.
        Ok(self
            .reading_of(workspace)
            .await
            .is_some_and(|reading| reading.member))
    }

    /// Keep `commit`, a write this device makes to `workspace`, which another
    /// device serves: admitted into this device's documents of it in this
    /// device's name, and sent to the serving device, which fans it out to the
    /// workspace's other members. A write made while that device is away is
    /// kept all the same, never refused for it: it waits among the writes the
    /// serving device has not answered, which go to it once a link is back and
    /// caught up ([`Self::answer_member_writes`]). Answers the order the write
    /// was kept at.
    ///
    /// # Errors
    ///
    /// The workspace is not held here as one another device serves, or the
    /// write could not be kept.
    pub async fn commit_member_document(
        &self,
        workspace: &str,
        commit: HostCommit,
    ) -> Result<u64, String> {
        let workspace_id = WorkspaceId::parse(workspace).ok_or("not a workspace id")?;
        if !self.is_member(workspace).await? {
            return Err("this workspace is not held here as a member copy".into());
        }
        let device = self.member_identity()?;
        let body = commit.body.clone();
        let order = self
            .inner
            .records
            .carry(workspace_id, device.device(), &commit)?;
        let message: NeighbourMsg =
            NeighbourMsg::decode(&body).map_err(|error| error.to_string())?;
        // This device's own write is this copy's from the moment it is made, as the engine's was:
        // the device serving the workspace carries it to the workspace's other members, and what
        // it sends back may reach this copy later. The copy is written through before the write
        // goes out: a device that stops once it is sent starts again holding it, so its next
        // change follows it in this device's history. One that came back without it numbered
        // its next change as this one, and the serving device refused that and every later
        // change of this device.
        {
            let state = self
                .workspace(workspace)
                .await
                .map_err(|error| error.to_string())?;
            let kept = {
                let mut hosted =
                    super::writes::said_if_long("the member copy's lock", state.lock()).await;
                hosted.take_served(device.device(), &message);
                hosted.keep_later()
            };
            Self::write_kept(&state, kept).await?;
        }
        if let NeighbourMsg::AppDocument {
            app_id,
            document_id,
            ..
        } = &message
        {
            // A member copy's own write tells whoever follows its records, as a served write does.
            self.wrote(workspace, app_id, document_id);
            // The frame's hash is what the serving device names its answer by; the write is
            // noted before it goes out, so an answer that comes back at once finds it.
            self.inner.member.note_served(
                workspace_id,
                *blake3::hash(&body).as_bytes(),
                (app_id, document_id),
                &message,
            );
        }
        self.forward_member_document(workspace_id, message);
        Ok(order)
    }

    /// Wait until the device serving `workspace`, a member copy, has answered every write this
    /// device made to `documents` — each an app and one of its documents — before this call: `Ok`
    /// once it holds each of them, `Err` with why once it refused one.
    ///
    /// `None` for a workspace this device hosts or one it does not hold as a member copy: its own
    /// store kept the write, and no other device answers for it. A write is sent to the serving
    /// device as it is made
    /// ([`Self::commit_member_document`]); an answer can be lost with the link it came on, so a
    /// write still waiting is sent again once a link catches up ([`Self::answer_member_writes`]).
    #[must_use]
    pub fn served(
        &self,
        workspace: &str,
        documents: &[(&str, &str)],
    ) -> Option<crate::workspace_documents::DocumentServing> {
        let workspace = WorkspaceId::parse(workspace)?;
        // A workspace this device hosts, or one it holds nothing of, is answered here and by no
        // other device: its own store kept the write.
        self.member_link(workspace)?;
        let documents: Vec<(String, String)> = documents
            .iter()
            .map(|(app, document)| ((*app).to_owned(), (*document).to_owned()))
            .collect();
        let workspaces = self.clone();
        Some(Box::pin(async move {
            workspaces.wait_served(workspace, &documents).await
        }))
    }

    /// Lose the next `count` answers the device serving `workspace` gives this device's writes,
    /// as a link that ended after the write was kept and before its answer came: what a test
    /// makes a write wait for the next link's catch-up.
    #[cfg(test)]
    pub(super) fn lose_member_answers(&self, workspace: WorkspaceId, count: usize) {
        if let Some(link) = self.member_link(workspace) {
            link.lose_answers(count);
        }
    }

    /// [`Self::served`], over `workspace`'s id and documents already owned.
    async fn wait_served(
        &self,
        workspace: WorkspaceId,
        documents: &[(String, String)],
    ) -> Result<(), String> {
        // Subscribed before the first read: a write answered between the two ticks a receiver
        // that subscribed after it.
        let mut changed = self.inner.member.served_changed.subscribe();
        let mut waiting = std::collections::BTreeSet::new();
        let mut first = true;
        loop {
            {
                let Ok(mut served) = self.inner.member.served.lock() else {
                    return Err("this device's member copies closed".into());
                };
                let Some(writes) = served.get_mut(&workspace) else {
                    return Ok(());
                };
                if let Some(refused) = writes.take_refusal(documents) {
                    return Err(refused);
                }
                let of_documents = writes.waiting_of(documents);
                waiting = if first {
                    first = false;
                    of_documents
                } else {
                    // A write made while this waits is not one it asked after: the caller named
                    // the writes before it.
                    waiting.intersection(&of_documents).copied().collect()
                };
                if waiting.is_empty() {
                    return Ok(());
                }
            }
            changed.changed().await.map_err(|_| {
                "this device's workspace service ended before the write was answered".to_owned()
            })?;
        }
    }

    /// Take what the device serving `workspace` answers of this device's writes there, and ask
    /// again the writes it has not answered once the link catches up: an answer lost with the
    /// link it was written on is asked for again on the next one.
    fn answer_member_writes(
        &self,
        workspace: WorkspaceId,
        link: &DirectSync,
    ) -> tokio::task::AbortHandle {
        let mut answers = link.answers();
        let mut caught_up = link.caught_up();
        let workspaces = self.downgrade();
        tokio::spawn(async move {
            loop {
                let answered = tokio::select! {
                    answered = answers.recv() => Some(answered),
                    changed = caught_up.changed() => {
                        if changed.is_err() {
                            return;
                        }
                        None
                    }
                };
                let Some(workspaces) = workspaces.upgrade() else {
                    return;
                };
                match answered {
                    Some(Ok(answered)) => {
                        workspaces.inner.member.answered_served(workspace, &answered);
                    }
                    Some(Err(tokio::sync::broadcast::error::RecvError::Lagged(missed))) => {
                        tracing::debug!(
                            %workspace,
                            missed,
                            "a member copy's answers fell behind; its waiting writes are asked again"
                        );
                        workspaces.reask_member_writes(workspace);
                    }
                    Some(Err(tokio::sync::broadcast::error::RecvError::Closed)) => return,
                    None if *caught_up.borrow() => workspaces.reask_member_writes(workspace),
                    None => {}
                }
            }
        })
        .abort_handle()
    }

    /// Send this device's writes to `workspace` the serving device has not answered yet once
    /// more: what a write whose answer was lost with its link waits for.
    fn reask_member_writes(&self, workspace: WorkspaceId) {
        let waiting = self.inner.member.served_waiting(workspace);
        if waiting.is_empty() {
            return;
        }
        let Some(link) = self.member_link(workspace) else {
            return;
        };
        for message in waiting {
            if let Err(error) = link.send(message) {
                tracing::debug!(%workspace, %error, "a member copy's waiting write did not go again");
            }
        }
    }

    /// Send what waited in this process while the link was down. The direct link itself
    /// carries the member's stored workspace changes and unacknowledged record writes
    /// before it takes live traffic.
    fn member_link_reached(&self, workspace: WorkspaceId) {
        let Some(link) = self.member_link(workspace) else {
            return;
        };
        let Ok(mut away) = self.inner.member.away.lock() else {
            return;
        };
        if let Ok(ups) = self.inner.member.up.lock()
            && let Some(up) = ups.get(&workspace)
        {
            up.send_replace(true);
        }
        // Its host admits this device again.
        let named = workspace.to_string();
        self.inner.member.standing.send_if_modified(|standing| {
            standing
                .remove(&named)
                .is_some_and(|was| was == super::sync::Status::NotAdmitted)
        });
        for message in away.remove(&workspace).unwrap_or_default() {
            if let Err(error) = link.send(message) {
                tracing::debug!(%workspace, %error, "a write made while the serving device was away did not go");
            }
        }
    }

    /// Say `workspace`'s link to the device serving it is down, as when that device cannot be
    /// reached, and up again when `up`: what a test makes a write wait out.
    #[cfg(test)]
    pub(super) fn set_member_link(&self, workspace: WorkspaceId, up: bool) {
        if up {
            self.member_link_reached(workspace);
        } else if let Ok(ups) = self.inner.member.up.lock()
            && let Some(link) = ups.get(&workspace)
        {
            link.send_replace(false);
        }
    }

    /// Take this copy's link to the device serving `workspace` out, as a copy whose link is not
    /// made yet holds none.
    #[cfg(test)]
    pub(super) fn take_member_link(&self, workspace: WorkspaceId) -> Option<DirectSync> {
        self.inner.member.links.lock().ok()?.remove(&workspace)
    }

    /// Give `workspace`'s copy the link `take_member_link` took out, as a copy makes it: what it
    /// wrote meanwhile goes first.
    #[cfg(test)]
    pub(super) fn give_member_link(&self, workspace: WorkspaceId, link: DirectSync) {
        if let Ok(mut links) = self.inner.member.links.lock() {
            links.insert(workspace, link);
        }
        self.member_link_reached(workspace);
    }

    /// Waits until the member copy's link is up, as the tests of the link itself do.
    #[cfg(test)]
    pub(super) async fn wait_member_link(&self, workspace_id: WorkspaceId) -> Result<(), String> {
        let mut up = self.member_up(workspace_id)?;
        tokio::time::timeout(REACHED_WITHIN, up.wait_for(|up| *up))
            .await
            .map_err(|_| "the device serving the workspace was not reached in time")?
            .map_err(|_| "the member copy's link closed")?;
        Ok(())
    }

    pub(super) fn follow_member_document(
        &self,
        hosted: &mut HostedWorkspace,
        author: [u8; 32],
        message: &NeighbourMsg,
    ) {
        if hosted.take_served(author, message) {
            self.keep_soon(hosted);
        }
    }

    /// Send `message`, this device's write, to the device serving `workspace_id`: now while the
    /// link is up, else the moment it is, after the writes made before it.
    pub(super) fn forward_member_document(&self, workspace_id: WorkspaceId, message: NeighbourMsg) {
        // The write is this copy's own until the device serving the workspace answers it, and the
        // store keeps it pending: a link brings it from there, so a copy that stops before its
        // link carried it sends it when it starts again rather than losing it with this run.
        self.inner.store.note_own_write(workspace_id, &message);
        self.send_to_serving(workspace_id, message);
    }

    /// Send `message` to the device serving `workspace_id`, a member copy: now when the link to it
    /// is up, else once it is, after what was waiting before it.
    pub(super) fn send_to_serving(&self, workspace_id: WorkspaceId, message: NeighbourMsg) {
        let link = self.member_link(workspace_id);
        // Under the queue's lock, as the link drains it when it comes up: no write slips between.
        let Ok(mut away) = self.inner.member.away.lock() else {
            return;
        };
        // A write made before this copy's link is made is kept as one made while the device
        // serving it is away: it goes, in the order it was written, once the link reaches it.
        if link.is_none() || !self.member_up_now(workspace_id) {
            away.entry(workspace_id).or_default().push(message);
            return;
        }
        drop(away);
        if let Some(link) = link
            && let Err(error) = link.send(message)
        {
            tracing::warn!(%workspace_id, %error, "a member write did not reach the serving device");
        }
    }

    /// Keep `request`, a terminal effect receipt this device served in
    /// `workspace`, a member copy: recorded in this device's slice of the
    /// workspace and sent to the device serving it, answered with its
    /// receipt.
    ///
    /// # Errors
    ///
    /// The workspace is not a member copy held here, the request is not an
    /// effect receipt, or the receipt could not be kept.
    pub async fn commit_member_effect_receipt(
        &self,
        workspace: &str,
        redacted: &[u8],
    ) -> Result<(), String> {
        if !self.is_member(workspace).await? {
            return Err("this workspace is not held here as a member copy".into());
        }
        let receipt: tilo_actions::receipt::WorkspaceEffectReceipt =
            serde_json::from_slice(redacted).map_err(|error| error.to_string())?;
        let device = self.member_identity()?;
        let state = self
            .workspace(workspace)
            .await
            .map_err(|error| error.to_string())?;
        let messages = {
            let hosted = state.lock().await;
            let now = tilo_clock::wall();
            let mut candidate = hosted.peer().clone();
            candidate
                .workspace_mut()
                .apply_own_effect_receipt(&device.cert, &receipt, now)?;
            let messages = vec![candidate.workspace_message()];
            *hosted.peer.lock() = candidate;
            drop(hosted);
            messages
        };
        let commit = messages
            .into_iter()
            .next()
            .map(|message| {
                neighbour_wire::retention(&message, false)
                    .ok_or_else(|| "the receipt carries no retention route".to_owned())?;
                let body = postcard::to_stdvec(&message).map_err(|error| error.to_string())?;
                Ok::<_, String>(HostCommit { body })
            })
            .transpose()?;
        // A receipt whose change produced nothing is one the workspace already
        // holds.
        if let Some(commit) = commit {
            let _ = self.commit_member_document(workspace, commit).await?;
        }
        Ok(())
    }

    /// Commit `request`, a document write this device makes to `workspace`: admitted into the
    /// workspace's own persistence when this service hosts it, else taken into the member copy
    /// and carried to the device serving the workspace.
    ///
    /// # Errors
    ///
    /// [`WriteRefusal::Waiting`] while this device is still taking the workspace in (joining it,
    /// or opening it as it starts): the same write is kept once it holds it. Otherwise the write
    /// is not this device's, or it could not be kept.
    pub async fn commit_local_document(
        &self,
        workspace: &str,
        app: &str,
        document: &str,
        readers: Option<&str>,
        mut envelope: SignedOp,
    ) -> Result<(), WriteRefusal> {
        let workspace_id = WorkspaceId::parse(workspace)
            .ok_or_else(|| WriteRefusal::Refused(format!("{workspace} is not a workspace id")))?;
        let device = self.signing_device();
        if envelope.author.as_bytes() != &device.device() {
            return Err(WriteRefusal::Refused(
                "the document's signer differs from this device".into(),
            ));
        }
        let state = self
            .workspace(workspace)
            .await
            .map_err(|_| WriteRefusal::Waiting(MissingPrerequisite::Workspace))?;
        {
            let hosted = state.lock().await;
            let mut envelopes = vec![envelope];
            self.number_envelopes(
                &hosted.peer(),
                (workspace_id, app, document, device.device()),
                &*device.signer,
                &mut envelopes,
            )
            .map_err(WriteRefusal::Refused)?;
            envelope = envelopes
                .pop()
                .ok_or_else(|| WriteRefusal::Refused("a write that carries no frame".into()))?;
        }
        // Until the write is handed on, it is dropped on the way out, and its number with it:
        // the caller makes it again once the workspace is here.
        let line = (workspace_id, app, document, device.device());
        let unnumbered = |refusal: WriteRefusal| {
            self.unnumber_envelopes(line, std::slice::from_ref(&envelope));
            refusal
        };
        let member = self
            .is_member(workspace)
            .await
            .map_err(|error| unnumbered(WriteRefusal::from(error)))?;
        if !member && !self.hosts_here(workspace_id).await {
            return Err(unnumbered(WriteRefusal::Waiting(
                MissingPrerequisite::Workspace,
            )));
        }
        let message = NeighbourMsg::AppDocument {
            peer: neighbour_wire::peer_handle(&device.device()),
            app_id: app.to_owned(),
            cluster_id: workspace_id.to_string(),
            document_id: document.to_owned(),
            envelope: Box::new(envelope.clone()),
            readers: readers.map(str::to_owned),
        };
        if !member {
            return self
                .commit_own_document(workspace, app, document, readers, &envelope)
                .await
                .map_err(WriteRefusal::from);
        }
        if neighbour_wire::retention(&message, false).is_none() {
            return Err(unnumbered(WriteRefusal::Refused(
                "the write carries no retention route".into(),
            )));
        }
        let body = postcard::to_stdvec(&message)
            .map_err(|error| unnumbered(WriteRefusal::Refused(error.to_string())))?;
        self.commit_member_document(workspace, HostCommit { body })
            .await?;
        Ok(())
    }

    /// Admit a write this device makes to `workspace`, the profile's own workspace this service
    /// hosts: into its ordered persistence, carried to the workspace's other
    /// devices.
    ///
    /// # Errors
    ///
    /// The workspace is not hosted here, the write is not this device's, or it could not be
    /// kept.
    pub async fn commit_own_document(
        &self,
        workspace: &str,
        app: &str,
        document: &str,
        readers: Option<&str>,
        envelope: &SignedOp,
    ) -> Result<(), String> {
        let workspace_id = WorkspaceId::parse(workspace).ok_or("not a workspace id")?;
        let device = self.signing_device();
        if self.is_member(workspace).await? {
            return Err("this workspace is held here as a member copy".into());
        }
        if !self.hosts_here(workspace_id).await {
            return Err("this workspace is not hosted here".into());
        }
        let message = Self::local_document_message(
            workspace_id,
            device.device(),
            app,
            document,
            readers,
            envelope,
        )?;
        let body = postcard::to_stdvec(&message).map_err(|error| error.to_string())?;
        self.absorb(workspace, device.device(), &body).await?;
        // The workspace took the write: the devices it is linked to take it in as they would
        // a member's, live, and one that links later from the store.
        self.inner
            .records
            .carry(workspace_id, device.device(), &HostCommit { body })?;
        Ok(())
    }

    /// The frame a write of `author`'s goes out as.
    pub(super) fn local_document_message(
        workspace_id: WorkspaceId,
        author: [u8; 32],
        app: &str,
        document: &str,
        readers: Option<&str>,
        envelope: &SignedOp,
    ) -> Result<NeighbourMsg, String> {
        if envelope.author.as_bytes() != &author {
            return Err("the document's signer differs from this device".into());
        }
        Ok(NeighbourMsg::AppDocument {
            peer: neighbour_wire::peer_handle(&author),
            app_id: app.to_owned(),
            cluster_id: workspace_id.to_string(),
            document_id: document.to_owned(),
            envelope: Box::new(envelope.clone()),
            readers: readers.map(str::to_owned),
        })
    }

    /// Write `command`, this device's own membership change (a lease it
    /// claims, a setting it saves), into `workspace`'s member copy and answer
    /// the write to commit and send to the device serving it.
    ///
    /// # Errors
    ///
    /// The workspace is not a member copy here, this device may not make the
    /// change, or it could not be signed.
    pub async fn member_membership_write(
        &self,
        workspace: &str,
        command: tilo_peer_state::workspace_membership::WorkspaceMembershipCommand,
    ) -> Result<HostCommit, String> {
        if !self.is_member(workspace).await? {
            return Err("this workspace is not held here as a member copy".into());
        }
        let device = self.member_identity()?;
        let state = self.workspace(workspace).await.map_err(|e| e.to_string())?;
        let hosted = state.lock().await;
        let now = tilo_clock::wall();
        let mut candidate = hosted.peer().clone();
        candidate
            .workspace_mut()
            .apply_workspace_membership_command(
                &device.cert,
                &command,
                device.signer.as_ref(),
                now,
            )?;
        let message = candidate.workspace_message();
        *hosted.peer.lock() = candidate;
        neighbour_wire::retention(&message, false).ok_or("the write carries no retention route")?;
        let body = postcard::to_stdvec(&message).map_err(|error| error.to_string())?;
        drop(hosted);
        Ok(HostCommit { body })
    }

    /// Write `command`, a change this device makes as its own person's (a grant, a setting, a
    /// member's place), into `workspace`: its member copy's, sent to the device serving it, or the
    /// workspace hosted here, with `receipt`, what its history says of it, in the same change.
    /// The workspace's admission decides it against this device's grants, as any member's.
    ///
    /// # Errors
    /// The workspace is not held here, this device may not make the change, or it could not be
    /// committed.
    pub async fn commit_own_change(
        &self,
        workspace: &str,
        command: tilo_peer_state::workspace_membership::WorkspaceMembershipCommand,
        receipt: Option<&tilo_actions::receipt::WorkspaceEffectReceipt>,
    ) -> Result<(), String> {
        if self.is_member(workspace).await? {
            let commit = self.member_membership_write(workspace, command).await?;
            self.commit_member_document(workspace, commit).await?;
        } else {
            self.commit_own_membership(workspace, command, receipt)
                .await
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    /// The member copies whose host no longer admits this device, kept here, and those a verified
    /// deletion or removal ended here, by workspace id: what the device's daemon publishes to its
    /// person's shell beside each link's state.
    #[must_use]
    pub fn member_standing(
        &self,
    ) -> tokio::sync::watch::Receiver<std::collections::BTreeMap<String, super::sync::Status>> {
        self.inner.member.standing.subscribe()
    }

    /// Say `workspace`, a member copy, stands as `status` here now.
    pub(super) fn member_ended(&self, workspace: &str, status: super::sync::Status) {
        self.inner.member.standing.send_if_modified(|standing| {
            standing.insert(workspace.to_owned(), status) != Some(status)
        });
    }

    /// `workspace`'s host refused this device for `refusal` with nothing signed to show for it:
    /// the copy stays, readable as it is, marked as one its host no longer admits this device to,
    /// and is dialled again in case the host takes it back.
    fn not_admitted(&self, workspace: &str, refusal: &Refusal) {
        if !self.marked_not_admitted(workspace) {
            tracing::info!(
                %workspace,
                %refusal,
                "the workspace's host no longer admits this device, and showed nothing signed:                  this device keeps its copy"
            );
        }
        self.member_ended(workspace, super::sync::Status::NotAdmitted);
    }

    /// Whether `workspace`'s copy is marked as one its host no longer admits this device to.
    fn marked_not_admitted(&self, workspace: &str) -> bool {
        self.inner.member.standing.borrow().get(workspace)
            == Some(&super::sync::Status::NotAdmitted)
    }

    /// Whether `deletion` ends `workspace`, as the copy held here names its owner.
    async fn deletion_verifies(
        &self,
        workspace: &str,
        deletion: &WorkspaceDeletion,
    ) -> Result<(), String> {
        let id = WorkspaceId::parse(workspace).ok_or("not a workspace id")?;
        let state = self
            .state(workspace)
            .await
            .ok_or("this device holds no copy of the workspace")?;
        let governance = state.governance();
        // A key grant the workspace took back is as revoked as a device its root revoked.
        if governance.revoked_key(&deletion.signer.device_public_key) {
            return Err(DeletionError::Revoked.to_string());
        }
        deletion
            .verify(
                id,
                &governance.owner_user_public_key(),
                &governance.revocations(),
                tilo_clock::unix_now_ns(),
            )
            .map_err(|error| error.to_string())
    }

    /// Whether `operation` removes `person` from `workspace` by whoever had the authority to, as
    /// the copy held here judges it.
    async fn removal_verifies(
        &self,
        workspace: &str,
        operation: &[u8],
        person: &[u8; 32],
    ) -> Result<(), String> {
        self.state(workspace)
            .await
            .ok_or("this device holds no copy of the workspace")?
            .governance()
            .removal_verifies(operation, person)
    }

    /// Whether the governance of `workspace` held here, signed as every membership change is,
    /// removed the person of `device`.
    async fn removed_here(&self, workspace: &str, device: [u8; 32]) -> bool {
        self.state(workspace)
            .await
            .is_some_and(|state| state.governance().removed_device(device))
    }

    /// `workspace`'s membership removed `person`, this device's, as signed membership changes
    /// show: the copy is let go, so what the Files mounts enforce for it goes with it, and it
    /// leaves the person's list, which every device of theirs follows. Off the member copy's own
    /// dialling, which letting the copy go ends.
    fn removed_from(&self, workspace: &str, person: [u8; 32]) {
        tracing::info!(%workspace, "a workspace that removed this device's person leaves this device");
        self.member_ended(workspace, super::sync::Status::Removed);
        let released = self.clone();
        let workspace = workspace.to_owned();
        tokio::spawn(async move {
            if let Err(error) = released.release(&workspace).await {
                tracing::warn!(%workspace, %error, "a workspace this device's person was removed from was not let go");
            }
            released.unlist_for(&person, &workspace).await;
        });
    }

    /// `workspace`'s member copy coming up: the signal is `true` while its link to the device
    /// serving it is up, and false when that link ends. What a session lent the device's member
    /// copies waits on instead of dialling a link of its own.
    ///
    /// # Errors
    ///
    /// The workspace is not held here as a member copy.
    pub fn member_up(
        &self,
        workspace: WorkspaceId,
    ) -> Result<tokio::sync::watch::Receiver<bool>, String> {
        self.inner
            .member
            .up
            .lock()
            .map_err(|_| "the member copies closed".to_owned())?
            .get(&workspace)
            .map(tokio::sync::watch::Sender::subscribe)
            .ok_or_else(|| "the workspace is not held here as a member copy".to_owned())
    }

    /// The link of `workspace`'s member copy, while it is up: what a session of this device
    /// reads and writes the workspace through instead of dialling a link of its own.
    #[must_use]
    pub fn member_link(&self, workspace: WorkspaceId) -> Option<DirectSync> {
        self.inner
            .member
            .links
            .lock()
            .ok()
            .and_then(|links| links.get(&workspace).cloned())
    }

    /// The links of every member copy that is up.
    pub(crate) fn member_links(&self) -> Vec<DirectSync> {
        self.inner
            .member
            .links
            .lock()
            .map(|links| links.values().cloned().collect())
            .unwrap_or_default()
    }

    /// Whether a link to the device serving `workspace` is up here: the copy's dialling task is
    /// still running, so a copy held again keeps it rather than replacing it.
    fn member_link_up(&self, workspace: WorkspaceId) -> bool {
        self.inner
            .member
            .syncing
            .lock()
            .ok()
            .and_then(|all| {
                all.get(&workspace)
                    .map(|syncing| !syncing.dialling.is_finished())
            })
            .unwrap_or(false)
    }

    /// What syncs `workspace`'s member copy, as the ids of its dialling and following tasks: a
    /// test tells a link it kept from one it dialled again by them.
    #[cfg(test)]
    pub(super) fn member_syncing(&self, workspace: WorkspaceId) -> Option<[tokio::task::Id; 2]> {
        self.inner
            .member
            .syncing
            .lock()
            .ok()?
            .get(&workspace)
            .map(|tasks| [tasks.dialling.id(), tasks.following.id()])
    }

    /// The address of the device serving `workspace`, as its member copy here holds it: what a
    /// test holding the copy again presents, and what says where a copy of the person's own
    /// workspace is served from ([`crate::workspaces::at_root::Place`]).
    pub(crate) async fn member_hint(&self, workspace: WorkspaceId) -> Option<TransportHint> {
        let state = self.inner.workspaces.get(&workspace.to_string())?;
        let hosted = state.lock().await;
        hosted.member.as_ref().map(|member| member.hint.clone())
    }

    /// Open every workspace recorded under `dir`, bind each to the service,
    /// and answer them by their names: a member copy is bound to this
    /// device's store, every other workspace served to its members.
    ///
    /// A workspace whose own record cannot be read is no reason to stop serving the rest: it is
    /// reported closed ([`Workspaces::closed`]) and its files stay exactly as they are, while
    /// every other workspace opens.
    ///
    /// # Errors
    ///
    /// A member copy's documents could not be opened, or the workspaces' directory could not be
    /// read.
    pub(super) async fn open_kept(
        &self,
        dir: &Path,
    ) -> Result<std::collections::BTreeMap<String, Arc<tokio::sync::Mutex<HostedWorkspace>>>, String>
    {
        let device = self.device_keys();
        // A workspace is opened from its own files, with no other's: a start with many
        // opens a few side by side, so it does not wait for each one's history in turn.
        let mut paths = Vec::new();
        let entries = std::fs::read_dir(dir).map_err(|error| error.to_string())?;
        for entry in entries {
            let path = entry.map_err(|error| error.to_string())?.path();
            // A workspace this service released stays on disk, unserved.
            if super::delete::passed_over(dir, &self.inner.direct, &path)
                || path.with_extension(super::RELEASED).exists()
            {
                continue;
            }
            paths.push(path);
        }
        let opened = open_side_by_side(paths, device.as_ref(), dir).await?;
        let mut workspaces = std::collections::BTreeMap::new();
        for opened in opened {
            let mut workspace = match opened {
                Ok(workspace) => workspace,
                Err(UnopenedRecord { file, reason }) => {
                    // The record is named after the workspace it holds: its id is the file's.
                    let name = file.file_stem().map_or_else(
                        || file.display().to_string(),
                        |stem| stem.to_string_lossy().into_owned(),
                    );
                    self.closed_workspace_at(&name, file, reason);
                    continue;
                }
            };
            self.start_over_unsigned(&mut workspace);
            let name = workspace.workspace().to_owned();
            let reading = workspace.reading();
            let state = if let Some(member) = workspace.member.clone() {
                if let Ok(mut materials) = self.inner.member.materials.lock() {
                    materials.insert(workspace.workspace_id(), (member.hint, member.continuity));
                }
                Box::pin(self.kept_member(workspace)).await?
            } else {
                self.serve_direct(&workspace)?;
                Arc::new(tokio::sync::Mutex::new(workspace))
            };
            self.inner.readings.hold(&name, &state, reading);
            workspaces.insert(name, state);
        }
        Ok(workspaces)
    }

    /// Start `workspace`'s history over from a base this device signs when it serves the
    /// workspace, its person administers the workspace's history, and the history past its base
    /// holds a member write no operation signed: an older build of Tilo took it in, and every
    /// device the workspace is sent whole to would refuse it. The base holds the workspace as it
    /// stands, so they take in its members as this device holds them.
    pub(super) fn start_over_unsigned(&self, workspace: &mut HostedWorkspace) {
        let host = &self.inner.host;
        if workspace.member.is_some()
            || !workspace
                .peer()
                .administers_history(&host.cert.user_public_key)
        {
            return;
        }
        let Some(refused) = workspace.peer().holds_unsigned_member_writes() else {
            return;
        };
        if let Err(error) = workspace.start_history_over(&host.key, tilo_clock::wall()) {
            tracing::warn!(%error, %refused, workspace = %workspace.workspace(), "every device refuses the workspace's history whole, and it did not start over");
        }
    }

    /// Keep `hosted`, a member copy this service opened, bound and ready to
    /// sync: it keeps this device's own resources, and is served to no one.
    ///
    /// # Errors
    ///
    /// Its document store could not be opened.
    pub(super) async fn kept_member(
        &self,
        hosted: HostedWorkspace,
    ) -> Result<Arc<tokio::sync::Mutex<HostedWorkspace>>, String> {
        self.bind_member(&hosted).await?;
        Ok(Arc::new(tokio::sync::Mutex::new(hosted)))
    }

    /// The workspaces this service serves to their members: every kept copy
    /// but the member copies, which sync with the device serving them. Each
    /// copy's lock is waited for, never tried: a copy held by a task that opened
    /// with it is served all the same, and dials the devices that keep it with
    /// this one. Passed over, it linked to none of them until its next change.
    pub(super) async fn served_kept(&self) -> Vec<Arc<tokio::sync::Mutex<HostedWorkspace>>> {
        let states = self.inner.workspaces.values();
        let mut served = Vec::with_capacity(states.len());
        for state in states {
            if state.lock().await.member.is_none() {
                served.push(state);
            }
        }
        served
    }

    /// Sync every member copy this service opened with the device serving it.
    pub(super) async fn serve_kept_members(&self) {
        let members = self.inner.workspaces.values();
        let mut kept = Vec::new();
        for state in members {
            if state.lock().await.member.is_some() {
                kept.push(state);
            }
        }
        // A service that keeps no member copy, a server's, has none to sync.
        if kept.is_empty() {
            return;
        }
        let device = match self.member_identity() {
            Ok(device) => device,
            Err(error) => {
                tracing::warn!(%error, copies = kept.len(), "member copies are kept here but not synced");
                return;
            }
        };
        for state in kept {
            if let Err(error) = self.serve_member(&state, &device).await {
                tracing::warn!(%error, "a member copy is not synced with its device");
            }
        }
    }

    /// Bind `hosted`, a member copy, to the service: its document store
    /// serves this device's apps, and its changes are this device's own, as a
    /// held copy's are.
    pub(super) async fn bind_member(&self, hosted: &HostedWorkspace) -> Result<(), String> {
        let services = &self.inner.host;
        let workspace_id = hosted.workspace_id();
        let runtime = crate::workspace_io::get_or_initialize(
            &services.workspaces,
            services.access.state_root().to_path_buf(),
            workspace_id,
            crate::registry::MAX_HELD_WORKSPACES,
        )
        .await
        .map_err(|error| error.to_string())?;
        // A member's copy keeps a write whose kind no surface here declares yet, as a host's
        // does, and takes it in as the surface arrives.
        let mut runtime = runtime.lock().await;
        if !runtime.followed {
            runtime.followed = true;
            self.follow(hosted.workspace().to_owned());
        }
        drop(runtime);
        // This device's apps call their records here, and this service admits those calls: the
        // receipts are signed as this device from now on, as a host signs for every workspace it
        // serves. Without it a member copy signed nothing, and no app on this device could open.
        tilo_invocation_journal::opened(&workspace_id.to_string());
        Ok(())
    }

    /// Sync the member copy `state` holds with the device serving it, as `device`:
    /// take in what that device sends, and answer it as a member answers. Asked
    /// again for a copy already synced, the copy's new enrollment alone syncs it.
    pub(super) async fn serve_member(
        &self,
        state: &Arc<tokio::sync::Mutex<HostedWorkspace>>,
        device: &MemberDevice,
    ) -> Result<(), String> {
        let mut hosted = state.lock().await;
        let member = hosted
            .member
            .clone()
            .ok_or("the workspace is not a member copy")?;
        // The serving device answers on its service's key, which the hint's signature binds to
        // that device: what its history names no author for is that device's.
        let (address, _) = WorkspaceDeviceHintV1::authenticate_transport_hint(&member.hint)
            .map_err(|e| e.to_string())?;
        let serving = address.device_certificate.device_public_key;
        let host = address.device_certificate.clone();
        let workspace_id = hosted.workspace_id();
        let name = hosted.workspace().to_owned();
        // The device names its certificate on its dial: a copy whose member list does not list
        // it yet has it sign its own row first, and writes as that device from then on.
        let signer = Arc::clone(&device.signer);
        hosted.peer.write(|peer| {
            peer.write_as_member(device.device());
            peer.hold_device_signer(Arc::clone(&signer))
        })?;
        let link = DirectSync::over(hosted.peer.clone(), signer)
            .with_store(Arc::clone(&self.inner.store))
            .with_certificate(device.cert.clone());
        self.recall_member_resources(&mut hosted, Some(&link))
            .await?;
        drop(hosted);
        self.inner
            .member
            .links
            .lock_recover()
            .insert(workspace_id, link.clone());
        let following = self.follow_member(&name, &link);
        self.keep_member_state(&name, &link);
        let up = tokio::sync::watch::channel(false).0;
        if let Ok(mut ups) = self.inner.member.up.lock() {
            ups.insert(workspace_id, up.clone());
        }
        let answering = self.answer_member_writes(workspace_id, &link);
        let dialing = tokio::spawn(
            MemberDial {
                link,
                serving,
                endpoint: self.inner.host.endpoint.clone(),
                addr: member.addr,
                device: device.clone(),
                host,
                workspaces: self.downgrade(),
                workspace_id,
                name,
                up,
            }
            .run(),
        );
        let syncing = MemberSyncing {
            dialling: dialing.abort_handle(),
            following,
            answering,
        };
        if let Ok(mut all) = self.inner.member.syncing.lock()
            && let Some(before) = all.insert(workspace_id, syncing)
        {
            before.abort();
        }
        Ok(())
    }

    /// Have this device take part in the group of `workspace`, as the copy is held: its key
    /// service asks the group's key holders to admit it, and keeps asking until one does. The
    /// group admits only a device that asks, and reading a sealed record never asks (it waits
    /// for keys the device is due, [`crate::documents::Sealing::Due`]): a device that joined a
    /// workspace and only reads what was written there before it arrived would otherwise hold
    /// every sealed record unopened, however long it waited.
    ///
    /// When the device comes to hold the group's keys, the member copy takes in
    /// once what it kept but could not open before
    /// ([`Self::take_in_what_keys_open`]), and a workspace this device hosts — founded here,
    /// reopened or handed over — replays what this host retains
    /// ([`Self::replay`]). A member of a workspace whose group rotates its keys takes in again
    /// each time they advance: a write kept sealed under an epoch not held yet is decided as it
    /// arrives, and the next pass takes it in once its key comes. The group of its person's own
    /// reader set is joined from the start when the person's devices hold it, or founded once the
    /// device holds the workspace's keys when this device made the workspace
    /// ([`super::own_group`]). Each time its keys change, a document it made again under keys it
    /// no longer writes with is made again ([`Self::remake_under_new_keys`]). Started once, as
    /// the workspace comes to be kept here
    /// ([`Self::keep_held`]), at the device's start and as it first comes to the workspace; it
    /// ends once the workspace is held here no more.
    pub(super) fn take_part_in_keys(&self, workspace: &str) {
        let Some(keys) = self.device_keys() else {
            return;
        };
        let tracked_name = workspace.to_owned();
        let workspace = workspace.to_owned();
        let workspaces = self.downgrade();
        let handle = tokio::spawn(async move {
            let Some(service) = workspaces.upgrade() else {
                return;
            };
            let Ok(state) = service.workspace(&workspace).await else {
                return;
            };
            // Followed from before the copy is read, so a governance change after the read is
            // never missed by a copy that waits for its certificates.
            let moved = service.governance_changes();
            let own_group = {
                let hosted = state.lock().await;
                // A store of the workspace's ciphertext is never let into its group.
                if service.holds_as_store(&hosted) {
                    return;
                }
                // The group belongs to the person whose workspace it is, never to the person of
                // the site that keeps it for them.
                let person = hosted.peer().owner();
                let decided = service.own_group_of(&hosted, person);
                drop(hosted);
                Some((person, decided))
            };
            let held = Arc::downgrade(&state);
            // A copy whose person's devices hold the workspace asks for their own reader group
            // from the start, and never founds it: the device that made the workspace founded it,
            // and its frames may still be on their way. Asked before anything here reads or
            // writes under it, so neither founds a second genesis meanwhile.
            match own_group {
                Some((person, super::own_group::OwnGroup::Joins(keeper))) => {
                    service.own_group_joined(&keys, &workspace, person, keeper);
                }
                Some((person, super::own_group::OwnGroup::Waits)) => {
                    service.own_group_certified(&keys, &workspace, person, moved);
                }
                _ => {}
            }
            drop((service, state));
            if !super::sealed_documents::wait_for_group_keys(&keys, &workspace).await {
                return;
            }
            if let Some((_, super::own_group::OwnGroup::Founds)) = own_group
                && let Some(service) = workspaces.upgrade()
                && let Err(refused) = service.found_own_group(&workspace).await
            {
                tracing::warn!(%workspace, %refused, "the person's own reader group was not founded");
            }
            // Where the keys stood at the last look, and what the last replay left waiting: a pass
            // waits for a change after it, never for one that already happened, and replays again
            // only once the keys hold the epoch the waiting write names. A key change that is not
            // that epoch is no news for it.
            let mut seen = 0;
            let mut waiting: Option<collab_types::EncryptionMetadata> = None;
            loop {
                // A write this device made again under keys it no longer writes with is made
                // again under the ones it holds now, whatever the replay below waits for.
                let Some(service) = workspaces.upgrade() else {
                    return;
                };
                service.remake_under_new_keys(&workspace).await;
                drop(service);
                let ready = match &waiting {
                    None => true,
                    Some(metadata) => match metadata.scheme {
                        // A store's records are sealed under the workspace's own group: the keys
                        // that open the epoch it names are the ones that end the wait.
                        collab_types::EncryptionScheme::ContentKey { .. } => matches!(
                            keys.group_keys(&workspace, collab_types::EVERY_MEMBER, false)
                                .await,
                            Some(Ok(group)) if group.holds_key_for(metadata)
                        ),
                        // The rest is no key of the workspace's: a change of them runs the
                        // replay as it did.
                        _ => true,
                    },
                };
                if !ready {
                    match keys.keys_changed(&workspace, seen).await {
                        Some(next) => seen = next,
                        None => return,
                    }
                    continue;
                }
                let (Some(workspaces), 1..) = (workspaces.upgrade(), held.strong_count()) else {
                    return;
                };
                // Read each pass: a copy held here may come to host the workspace, or the reverse.
                // What a kept write waits for is decided as it arrives; a pass takes the kept
                // writes in again only once the group's keys advance.
                let Some((held, ())) = workspaces.read_now(&workspace, |_| ()) else {
                    return;
                };
                let replayed = workspaces.take_in_kept(&workspace, held).await;
                drop(workspaces);
                // What the replay left waiting names the epoch the next look is due for: only the
                // keys that open it run the replay again, which the top of this loop decides.
                waiting = replayed;
                match keys.keys_changed(&workspace, seen).await {
                    Some(next) => seen = next,
                    None => return,
                }
            }
        });
        self.track_workspace_task(&tracked_name, handle.abort_handle());
    }

    /// Take in again the writes `workspace`, held here as `held`, kept and could not take in: the
    /// oldest epoch one still waits for the key of, if one does.
    async fn take_in_kept(
        &self,
        workspace: &str,
        held: Held,
    ) -> Option<collab_types::EncryptionMetadata> {
        match held {
            Held::MemberCopy => self.take_in_what_keys_open(workspace).await,
            Held::Hosts => self.replay(workspace).await,
        }
    }

    /// Take `hosted`'s kept writes in again once the key service is through the pass of its own
    /// that answered a write's lookup of `wanted` busy. The keys that open the write were here all
    /// along, so no change of them comes to take it in, and every later change of its record
    /// builds on it: without this, the record would read as it stood before that write for good,
    /// whatever else its writer typed after it. A take-in that already waits for the pass takes
    /// this write in with the rest.
    pub(super) fn take_in_after_the_pass(&self, hosted: &mut HostedWorkspace, wanted: WantedKeys) {
        if hosted.after_the_pass {
            return;
        }
        let workspace = hosted.workspace().to_owned();
        let Some(state) = self.inner.workspaces.get(&workspace) else {
            return;
        };
        hosted.after_the_pass = true;
        let workspaces = self.downgrade();
        tokio::spawn(async move {
            let arrived = wanted.arrive().await;
            // A key lookup can finish while the same replay is still visiting
            // thousands of writes. Keep them under one retry until that pass
            // releases the workspace. The retry itself can request another.
            let held = {
                let mut hosted = state.lock().await;
                hosted.after_the_pass = false;
                if hosted.member.is_some() {
                    Held::MemberCopy
                } else {
                    Held::Hosts
                }
            };
            if let Err(error) = arrived {
                tracing::debug!(%workspace, %error, "a write's keys did not answer once the key service's pass was over");
                return;
            }
            if let Some(workspaces) = workspaces.upgrade() {
                workspaces.take_in_kept(&workspace, held).await;
            }
        });
    }

    /// Take into the member copy `workspace` the writes the device serving it sent that the copy
    /// kept but could not take in: a sealed record's writes that arrived before this device held
    /// the keys that open them. The copy keeps every write it is sent
    /// ([`Self::keep_member_write`]) and nothing sends those writes again, so without this the
    /// copy would hold the record without them for good, and so would everything reading it
    /// here. What it takes in reaches whoever follows the record as the history it is.
    ///
    /// The first run after the copy starts reads the whole history the store keeps; every run
    /// after it tries only the writes the copy could not open since ([`HostedWorkspace::unopened`]).
    /// The history is read without the copy held, so nothing waits for that read.
    ///
    /// Answers the oldest epoch a write it took in still waits for the key of, if one does: the
    /// copy waits for the group's keys to hold that epoch and runs this again
    /// ([`Self::take_part_in_keys`]).
    pub(super) async fn take_in_what_keys_open(
        &self,
        workspace: &str,
    ) -> Option<collab_types::EncryptionMetadata> {
        let Ok(state) = self.workspace(workspace).await else {
            return None;
        };
        // What arrives unopened from here on is kept for the next run, whatever this one reads.
        let (workspace_id, unopened) = {
            let mut hosted = state.lock().await;
            let unopened = hosted.unopened.replace(Unopened::new());
            (hosted.workspace_id(), unopened)
        };
        let mut frames = match unopened {
            Some(unopened) => unopened.into_values().collect(),
            None => match self.inner.records.retained_after(workspace_id, &[]).await {
                Ok(retained) => retained,
                Err(error) => {
                    tracing::warn!(%workspace, %error, "a member copy did not read the writes it kept");
                    state.lock().await.unopened = None;
                    return None;
                }
            },
        };
        // Open asked-calls records first so root-device approvals and unlocks do not wait
        // minutes behind a large workspace's historical app documents.
        frames.sort_by_key(|(_, message)| {
            !matches!(
                message,
                NeighbourMsg::AppDocument { app_id, .. }
                    if app_id == tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER
            )
        });
        #[cfg(test)]
        let frame_count = frames.len();
        let mut took = false;
        let mut waiting: Option<collab_types::EncryptionMetadata> = None;
        for (author, message) in frames {
            // Taking each in again is work for this thread alone, none of it waiting: a copy of a
            // large workspace takes minutes the first time. Release the workspace lock between
            // frames so live incoming writes (such as root-device approvals) and local reads do
            // not starve behind a full history replay.
            tokio::task::yield_now().await;
            let NeighbourMsg::AppDocument {
                app_id,
                document_id,
                envelope,
                ..
            } = &message
            else {
                continue;
            };
            let mut hosted = state.lock().await;
            // A resource's document is the store's, which takes it in as it does at the copy's
            // start ([`Self::recall_member_resources`]).
            if collab_types::is_store_document(document_id) {
                self.follow_member_document(&mut hosted, author, &message);
                let restored = self
                    .replay_resource_write(&mut hosted, author, &message)
                    .await;
                self.note_restored(&mut hosted, author, &message, restored);
                match restored {
                    Restored::Taken => {
                        // A window that read the record before its keys arrived must read it
                        // again now that the store holds it, as on the serving device.
                        self.hand_on(&hosted, author, &message, true);
                        took = true;
                    }
                    Restored::Held => took = true,
                    Restored::Waiting(metadata) => {
                        // The oldest epoch kept waiting is the one to wait for.
                        waiting = Some(waiting.map_or(metadata, |oldest| {
                            if metadata.epoch < oldest.epoch {
                                metadata
                            } else {
                                oldest
                            }
                        }));
                    }
                    Restored::Lost(_) | Restored::NotOurs => {}
                }
            } else if hosted.take_served(author, &message)
                || self
                    .follow_kept_checked(&mut hosted, author, message.clone())
                    .await
                    .changed
            {
                self.tell_followers(&hosted, author, &message, true).await;
                took = true;
            } else if envelope.encryption.is_some() {
                hosted.keep_unopened(author, &message);
            }
            drop(hosted);
            // The keys may have made a kept record readable: whoever follows it is told once it
            // is taken in, as reads do not wait for this copy's lock and would find it missing.
            self.wrote(workspace, app_id, document_id);
        }
        // A pass yields before each frame. Count it only once it has tried them all,
        // so a test handing over keys between passes cannot race the first replay.
        #[cfg(test)]
        recalls::tried(workspace, frame_count);
        if took {
            let mut hosted = state.lock().await;
            self.keep_soon(&mut hosted);
        }
        waiting
    }

    /// Note what became of `author`'s write `message` this copy took in ([`Restored`]): a write it
    /// holds and cannot open yet, of a record this device's person reads, is one it still waits
    /// for from `author` ([`super::still_arriving`]); one it took in, or held already, is here.
    fn note_restored(
        &self,
        hosted: &mut HostedWorkspace,
        author: [u8; 32],
        message: &NeighbourMsg,
        restored: Restored,
    ) {
        // A write it cannot open yet is tried again as this device's keys change, and one it took
        // in is tried no more.
        match restored {
            Restored::Waiting(_) | Restored::Lost(_) => hosted.keep_unopened(author, message),
            Restored::Taken | Restored::Held => hosted.taken_in(message),
            Restored::NotOurs => {}
        }
        let NeighbourMsg::AppDocument {
            document_id,
            readers,
            ..
        } = message
        else {
            return;
        };
        let arrivals = &self.inner.arrivals;
        let records = super::still_arriving::WaitingFor::Records;
        let reads = hosted.member.is_some() && self.reads_here(document_id, readers.as_deref());
        match restored {
            Restored::Taken | Restored::Held => {
                arrivals.arrived(hosted.workspace(), records, document_id);
                self.remake_arrived(hosted, author, document_id);
            }
            Restored::Waiting(_) if reads => {
                arrivals.hold(hosted.workspace(), author, records, document_id);
            }
            // Sealed under a genesis that lost: only its author can make it again, and is asked
            // to, once. It is waited for until a write of its document by that device is in.
            Restored::Lost(metadata) if reads => {
                if self.ask_to_remake(hosted, message, metadata.epoch) {
                    arrivals.hold(hosted.workspace(), author, records, document_id);
                }
            }
            Restored::Waiting(_) | Restored::Lost(_) | Restored::NotOurs => {}
        }
    }

    /// Whether this device's person reads the store document `document`, `named` the reader set
    /// its write names in the clear: a write of it this device cannot open is one it waits for,
    /// not one sealed away from it.
    fn reads_here(&self, document: &str, named: Option<&str>) -> bool {
        self.inner.member.device().is_some_and(|device| {
            super::remake::person_reads(document, named, device.cert.user_public_key)
        })
    }

    /// Project this copy's retained resource frames into its resources: before starting its link,
    /// and when a write finds a document the copy does not hold yet.
    ///
    /// Between link starts, only what the store kept after the copy's last recall is read and
    /// taken in ([`HostedWorkspace::recalled`]): every write's recall reading the whole history
    /// again held the copy, and every read of it, for as long as that took on a device that keeps
    /// a long one. A
    /// frame that waits for keys, or for its author to make it again, holds its line where it is,
    /// so a recall once they arrived takes it in.
    pub(super) async fn recall_member_resources(
        &self,
        hosted: &mut HostedWorkspace,
        link: Option<&DirectSync>,
    ) -> Result<(), String> {
        // A link starting fills its catch-up history with every frame of this device's the store
        // keeps, so its start reads them all.
        let after = if link.is_some() {
            &[][..]
        } else {
            &hosted.recalled[..]
        };
        let retained = self
            .inner
            .records
            .retained_after(hosted.workspace_id(), after)
            .await?;
        #[cfg(test)]
        recalls::read(hosted.workspace(), retained.len());
        // Lines a frame of which waits: nothing after it on its line is counted as taken in.
        let mut waiting = Vec::new();
        for (author, message) in retained {
            let frame = tilo_peer_state::store::Frame::of(&message).ok();
            let restored = if matches!(&message, NeighbourMsg::AppDocument { document_id, .. }
                if collab_types::is_store_document(document_id))
            {
                self.follow_member_document(hosted, author, &message);
                let restored = self.replay_resource_write(hosted, author, &message).await;
                self.note_restored(hosted, author, &message, restored);
                let admitted = !matches!(restored, Restored::NotOurs);
                if admitted
                    && self.member_device_key() == Some(author)
                    && let Some(link) = link
                {
                    // Fill the link's catch-up history if this copy ended after retention.
                    link.send(message.clone())?;
                }
                Some(restored)
            } else {
                None
            };
            let Some(frame) = frame else {
                continue;
            };
            if matches!(restored, Some(Restored::Waiting(_) | Restored::Lost(_))) {
                waiting.push(frame.lineage);
            }
            if !waiting.contains(&frame.lineage) {
                tilo_peer_state::store::advance(
                    &mut hosted.recalled,
                    std::slice::from_ref(&message),
                );
            }
        }
        Ok(())
    }

    /// Read what the serving device sends a member copy: every resource write it
    /// carries is taken into the copy's documents in its author's name and
    /// handed to the apps following it; group governance goes to this device's
    /// key service; content pieces and asks are handled as the workspace's link
    /// handles them.
    /// Keep the member copy `workspace` on disk each time its link moves its governance or the
    /// revocations it holds, at once, and tell whoever follows its governance that it moved: the link takes the serving device's changes into the copy's
    /// replica, which only its record keeps. Kept only when a document write next kept the
    /// record, a governance change the copy synced was lost with a stop before then, and the copy
    /// started again read the governance before it: a member it removed, a revocation or a grant
    /// it took back, in force again on a device its host no longer reaches. Ends with the link.
    fn keep_member_state(&self, workspace: &str, link: &DirectSync) {
        let standing = |peer: &tilo_peer_state::StatePeer| {
            (peer.governance().heads(), peer.revocations().len())
        };
        // Nothing is taken as kept: the first move keeps the copy as it stands, whatever came
        // before the link did.
        let mut kept = None;
        // The verdicts of devices keeping the workspace on this device's writes, as the governance
        // last read here holds them: one that comes, changes or goes moves its record's reach.
        let mut verdicts = std::collections::BTreeSet::new();
        let mut moved = link.changes();
        let workspaces = self.downgrade();
        let name = workspace.to_owned();
        // Keeping the copy writes it to disk under its workspace's lock: on the writes thread,
        // never on the runtime that started the link, which is often the broker's loop answering
        // the shell, whose reads would wait on the disk.
        let Some(runtime) = self.record_writes_runtime() else {
            return;
        };
        runtime.spawn(async move {
            while moved.changed().await.is_ok() {
                let Some(workspaces) = workspaces.upgrade() else {
                    return;
                };
                let Ok(state) = workspaces.workspace(&name).await else {
                    return;
                };
                let mut hosted = state.lock().await;
                let now = Some(standing(&hosted.peer()));
                if now == kept {
                    continue;
                }
                match hosted.persist() {
                    Ok(()) => kept = now,
                    Err(error) => {
                        tracing::warn!(%name, %error, "a member copy did not keep the governance its link took in; it keeps it with its next change");
                    }
                }
                // Whoever reads the workspace's governance reads it again, as a host's settle
                // tells them, whether it was kept or not: the copy holds it either way, and the
                // revocations its rows carry are among it, which this device's gates keep from
                // them ([`Workspaces::refresh_blocked`]).
                let peer = hosted.peer().clone();
                drop(hosted);
                let own = workspaces.member_device_key();
                let now: std::collections::BTreeSet<_> = (peer.workspace().write_refusals())
                    .into_iter()
                    .filter(|verdict| Some(verdict.author) == own)
                    .map(|verdict| (verdict.app, verdict.record, verdict.seq, verdict.reason, verdict.changes))
                    .collect();
                let records: std::collections::BTreeSet<_> = (verdicts.symmetric_difference(&now))
                    .map(|(app, record, ..)| (app.clone(), record.clone()))
                    .collect();
                verdicts = now;
                if let Some(id) = tilo_server_protocol::WorkspaceId::parse(&name) {
                    for (app, record) in &records {
                        workspaces.inner.store.verdict_moved(id, (app, record));
                    }
                }
                workspaces.member_list_moved_as(&name, peer);
            }
        });
    }

    fn follow_member(&self, workspace: &str, link: &DirectSync) -> tokio::task::AbortHandle {
        let name = workspace.to_owned();
        let workspaces = self.downgrade();
        let intake = self.content_intake(&name);
        let asks = self.content_asks(workspace, link);
        self.keep_pushing(workspace, link);
        let governance = self.follow_member_group_frames(workspace, link);
        let mut reader = link.reader();
        let (follower, mut asked) = tokio::sync::mpsc::unbounded_channel();
        self.inner
            .member_followers
            .lock_recover()
            .insert(name.clone(), follower);
        let writes = async move {
            loop {
                // An ask is answered only while no frame waits: every frame told before it is in.
                let frame = tokio::select! {
                    biased;
                    frame = reader.recv() => frame,
                    Some(ask) = asked.recv() => {
                        let _ = ask.send(());
                        continue;
                    }
                };
                let Some(frame) = frame else {
                    return;
                };
                // Group governance went to the key service as the link brought it.
                if frame.message.governance_workspace().is_some() {
                    continue;
                }
                let Some(workspaces) = workspaces.upgrade() else {
                    return;
                };
                let answering = matches!(
                    frame.message,
                    NeighbourMsg::DocumentContentPieces { .. }
                        | NeighbourMsg::DocumentContentLacks { .. }
                        | NeighbourMsg::DocumentContentRefused { .. }
                        | NeighbourMsg::DocumentContentKept { .. }
                        | NeighbourMsg::DocumentContentKeptMany { .. }
                );
                // An ask to make a write again is this device's to answer when it wrote it.
                if matches!(frame.message, NeighbourMsg::WriteRemakeWanted { .. }) {
                    workspaces
                        .answer_remake(&name, frame.author, &frame.message)
                        .await;
                    continue;
                }
                let asking = matches!(frame.message, NeighbourMsg::DocumentContentWants { .. });
                // Answers go to the content's own intake as they came: they are
                // no write of the copy.
                if answering {
                    // The intake's thread is gone only with the host.
                    if intake.send((frame.author, frame.message)).await.is_err() {
                        return;
                    }
                    continue;
                }
                let Ok(body) = postcard::to_allocvec(&frame.message) else {
                    continue;
                };
                log_refused_asked_frame(&name, &frame);
                if frame.fresh
                    && frame.report.is_ok()
                    && let Err(error) = workspaces
                        .keep_member_write(
                            &name,
                            frame.author,
                            &frame.message,
                            &body,
                            frame.retained,
                            frame.landed,
                        )
                        .await
                {
                    tracing::warn!(%name, %error, "a member copy did not keep what the serving device sent");
                }
                // A write caught up, not one written now: the link admitted it
                // into this copy's replica before the reader heard it, so
                // neither taking it in nor landing it changes the copy, and
                // nothing above told a follower. Whoever follows the record
                // hears of it as of a write made now, from where the copy
                // keeps it.
                if frame.retained
                    && frame.report.is_ok()
                    && let NeighbourMsg::AppDocument {
                        app_id,
                        document_id,
                        ..
                    } = &frame.message
                {
                    workspaces.wrote(&name, app_id, document_id);
                }
                if !asking {
                    continue;
                }
                // The answering is gone only with the member copy's host.
                if asks.send((frame.author, body)).is_err() {
                    return;
                }
            }
        };
        tokio::spawn(async move {
            tokio::join!(writes, governance);
        })
        .abort_handle()
    }

    /// Hand the group frames `link` brings the member copy `workspace` to this device's key
    /// service as it comes, apart from the copy's writes. A group is settled between the
    /// workspace's key holders, never in its state: a group frame is no workspace write, keeps no
    /// admission report, and is taken in every time it comes, so a member copy hears the group it
    /// was let into as it is founded and after. Taken behind the copy's writes, a commit that
    /// lets this device in waited for whatever held the copy meanwhile, and what held it may
    /// itself have been waiting for those keys: the device asked for keys that sat in its own
    /// queue.
    fn follow_member_group_frames(
        &self,
        workspace: &str,
        link: &DirectSync,
    ) -> impl std::future::Future<Output = ()> + Send + 'static {
        let name = workspace.to_owned();
        let workspaces = self.downgrade();
        let mut heard = link.heard();
        async move {
            loop {
                let frame = match heard.recv().await {
                    Ok(frame) => frame,
                    // The key service asks again for what it still lacks.
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(missed)) => {
                        tracing::warn!(%name, missed, "a copy's group frames fell behind its link");
                        continue;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                };
                if frame.message.governance_workspace().is_none() {
                    continue;
                }
                let Some(workspaces) = workspaces.upgrade() else {
                    return;
                };
                workspaces.take_member_group_frame(&name, &frame.message);
            }
        }
    }

    /// Take `message`, a group frame the device serving the member copy `workspace` sent, into
    /// this device's key service, and tell whoever reads how the workspace stands that it moved.
    /// Never waits for the copy's lock ([`Self::follow_member_group_frames`]).
    fn take_member_group_frame(&self, workspace: &str, message: &NeighbourMsg) {
        if let Some(sink) = self
            .inner
            .host
            .channels
            .as_ref()
            .and_then(|channels| channels.sink.clone())
        {
            sink.take(vec![message.clone()]);
        }
        // The copy's member list moved, as a host's does when its own settles: whoever reads
        // how the workspace stands here — its member list, whose each device is, what its
        // calls allow — reads it again, and reads the device the workspace admitted. A
        // member copy has no settle of its own to tell them, so it tells them here.
        if let Some((_, peer)) = self.read_now(workspace, StatePeer::clone) {
            self.member_list_moved_as(workspace, peer);
        }
    }

    /// Take `message`, `author`'s frame the serving device sent this member
    /// copy, into
    /// it: a resource write into the copy's documents and the apps following
    /// it, group governance into this device's key service. `history` says
    /// the frame came from the serving device's retained history, and `landed`
    /// that the link took it into the copy's replica before its reader heard
    /// it.
    async fn keep_member_write(
        &self,
        workspace: &str,
        author: [u8; 32],
        message: &NeighbourMsg,
        body: &[u8],
        history: bool,
        landed: bool,
    ) -> Result<(), String> {
        if message.governance_workspace().is_some() {
            self.take_member_group_frame(workspace, message);
            return Ok(());
        }
        let NeighbourMsg::AppDocument {
            app_id,
            document_id,
            ..
        } = message
        else {
            return Ok(());
        };
        if neighbour_wire::retention(message, false).is_none() {
            return Ok(());
        }
        let state = self.workspace(workspace).await.map_err(|e| e.to_string())?;
        let mut hosted = state.lock().await;
        // A write the copy's own receive refuses may still be a compaction the
        // copy is behind; that is taken as the serving device kept it.
        let taken = hosted.take_served(author, message)
            || self
                .follow_kept_checked(&mut hosted, author, message.clone())
                .await
                .changed;
        // The link admits a frame into the copy's replica before its reader
        // hears it, so a write it landed changed the copy without `taken`
        // seeing it. Whoever follows the copy's records is told either way:
        // otherwise a folder's sync hears of the serving device's edits only
        // when it next reads every record.
        // Whether this write may be one the copy kept but could not open: its keys are asked for
        // once it is kept, never before ([`Self::take_part_in_keys`] reads the kept writes).
        let mut watch_keys = false;
        if taken || landed {
            // A resource's document is the workspace's store's: a write the
            // device serving it sent is taken into the store as this device's
            // own writes are, so the records it keeps read here as they read
            // there.
            if collab_types::is_store_document(document_id) {
                let restored = self
                    .replay_resource_write(&mut hosted, author, message)
                    .await;
                self.note_restored(&mut hosted, author, message, restored);
                // Sealed under an epoch whose key is not here yet, or not placed yet: the copy's
                // wait for keys takes it in once they advance.
                watch_keys = !matches!(restored, Restored::Taken | Restored::Held);
            } else if !taken
                && matches!(message, NeighbourMsg::AppDocument { envelope, .. }
                    if envelope.encryption.is_some())
            {
                // Landed in the replica, but sealed under keys the copy could not open: a change
                // of keys tries it again.
                hosted.keep_unopened(author, message);
            }
            self.tell_followers(&hosted, author, message, history).await;
            self.wrote(workspace, app_id, document_id);
            if taken {
                self.keep_soon(&mut hosted);
            }
            // This device's own write: what it no longer names is let go at the host.
            if self.member_device_key() == Some(author) {
                self.own_write_landed(workspace, app_id, document_id);
            }
        } else {
            // A write the copy neither took in nor landed is not the apps' to hear of: they read
            // the copy, which does not hold it. A sealed one whose keys have not reached the
            // service is kept, and told once a change of keys takes it in.
            watch_keys = collab_types::is_store_document(document_id);
            if watch_keys
                || matches!(message, NeighbourMsg::AppDocument { envelope, .. }
                    if envelope.encryption.is_some())
            {
                hosted.keep_unopened(author, message);
            }
        }
        // A write of this device's own the serving device sent is one this
        // device made before it lost what it kept, an empty disk after a move:
        // its apps never had it in this life, and take it in as anyone's.
        if self.member_device_key() == Some(author) {
            self.hand_on_any(&hosted, author, message, history);
        }
        // Kept before the copy is let go, so the copy taking in what it kept once its keys
        // arrive ([`Self::take_in_what_keys_open`]) reads this write too, if this copy could not
        // take it in.
        self.inner.records.carry(
            hosted.workspace_id(),
            author,
            &HostCommit {
                body: body.to_vec(),
            },
        )?;
        // Woken once the write is kept, so the pass that takes in what the keys open reads it.
        if watch_keys {
            hosted.keys_wanted.notify_one();
        }
        drop(hosted);
        Ok(())
    }
}

/// Log when an `asked` calls document frame arrived refused on a member copy so silent drops show up.
fn log_refused_asked_frame(name: &str, frame: &tilo_peer_state::direct::Heard) {
    if let Err(ref refusal) = frame.report
        && let NeighbourMsg::AppDocument {
            app_id,
            document_id,
            ..
        } = &frame.message
        && app_id == tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER
    {
        tracing::warn!(
            %name,
            author = %hex::encode(&frame.author[..4]),
            %document_id,
            fresh = frame.fresh,
            retained = frame.retained,
            landed = frame.landed,
            ?refusal,
            "an asked-calls document frame arrived refused on a member copy"
        );
    }
}

#[path = "member_entry.rs"]
mod entry;

/// The dials that keep a member copy's link to the device serving it: one at a time, again as
/// each link ends, until the copy goes ([`Workspaces::serve_member`]).
struct MemberDial {
    link: DirectSync,
    serving: [u8; 32],
    endpoint: iroh::Endpoint,
    addr: iroh_base::EndpointAddr,
    device: MemberDevice,
    host: DeviceCert,
    workspaces: WeakWorkspaces,
    workspace_id: WorkspaceId,
    name: String,
    up: tokio::sync::watch::Sender<bool>,
}

impl MemberDial {
    async fn run(self) {
        let Self {
            link,
            serving,
            endpoint,
            addr,
            device,
            host,
            workspaces,
            workspace_id,
            name,
            up,
        } = self;
        // How long to wait before the next dial: none after a link that served, doubling up
        // to [`REDIAL`] after a dial that failed or a link that dropped at once.
        let mut backoff = std::time::Duration::ZERO;
        let mut retry = 0_u64;
        loop {
            // The link the serving device dialled carries the pair while this device's key is
            // the greater: a link dialled here would end as its duplicate. Wait for that one.
            if wait_for_servers_link(&link, serving).await {
                continue;
            }
            let dialed = match proved_link(&endpoint, &addr, &device, &host).await {
                Ok(carrier) => link
                    .dial_over(carrier, serving)
                    .await
                    .map_err(|refusal| (refusal, Vec::new())),
                Err(refused) => Err(refused),
            };
            match dialed {
                Ok(dialed) => {
                    let Some(reached) = workspaces.upgrade() else {
                        return;
                    };
                    reached.member_link_reached(workspace_id);
                    drop(reached);
                    if retry != 0 {
                        tracing::info!(%workspace_id, retry, "the workspace host accepted a new connection");
                        retry = 0;
                    }
                    let made = tilo_clock::now();
                    let ended = dialed.run(&link).await;
                    up.send_replace(false);
                    match ended {
                        // Its own row is on the member list now: it dials
                        // again at once, as the member device it is.
                        Err(Refusal::Listed) => {
                            backoff = std::time::Duration::ZERO;
                            continue;
                        }
                        // The link ended as the workspace was deleted or this person removed:
                        // the copy goes only on what whoever did it signed.
                        Err(
                            refusal @ (Refusal::WorkspaceDeleted
                            | Refusal::Deleted(_)
                            | Refusal::NotAMember(_)),
                        ) => {
                            if dial_refused(&workspaces, &name, &device, (refusal, Vec::new()))
                                .await
                            {
                                return;
                            }
                        }
                        Err(refusal) => {
                            tracing::debug!(%name, ?refusal, "a member copy's link ended");
                        }
                        Ok(()) => {}
                    }
                    back_off(&mut backoff, made);
                }
                Err(refused) => {
                    if dial_refused(&workspaces, &name, &device, refused).await {
                        return;
                    }
                    // The dial itself failed: wait longer each time it does, up to [`REDIAL`].
                    backoff = next_redial(backoff);
                }
            }
            // Announce the first retry and the increasing waits. At the five-second
            // ceiling, a host offline for hours needs at most one reminder a minute.
            retry = retry.saturating_add(1);
            if retry == 1 || backoff < REDIAL || retry.is_multiple_of(12) {
                tracing::info!(
                    %workspace_id, retry, wait_ms = backoff.as_millis(),
                    "this device will try the workspace host again"
                );
            }
            if !backoff.is_zero() {
                tokio::time::sleep(backoff).await;
            }
        }
    }
}

/// A workspace whose own record could not be read as the service opened: the file, and what
/// reading it said.
struct UnopenedRecord {
    file: PathBuf,
    reason: String,
}

/// The workspaces at `paths`, each opened or reported unreadable: a few at a time, since each
/// reads its own files, and one at a time made a start wait for every workspace's history in
/// turn.
///
/// # Errors
///
/// Opening one of them ended without a workspace's own answer: the service cannot tell which
/// workspaces it holds.
#[cfg(not(target_arch = "wasm32"))]
async fn open_side_by_side(
    paths: Vec<PathBuf>,
    device: Option<&super::DeviceKeys>,
    dir: &Path,
) -> Result<Vec<Result<HostedWorkspace, UnopenedRecord>>, String> {
    /// Workspaces opened at once.
    const AT_ONCE: usize = 4;
    let mut opening = tokio::task::JoinSet::new();
    let mut opened = Vec::with_capacity(paths.len());
    let mut paths = paths.into_iter();
    loop {
        while opening.len() < AT_ONCE {
            let Some(path) = paths.next() else { break };
            let device = device.cloned();
            let dir = dir.to_owned();
            opening.spawn_blocking(move || {
                HostedWorkspace::open(path.clone(), device.as_ref()).map_err(|error| {
                    UnopenedRecord {
                        reason: super::document_format::unopened(&path, &dir, &error),
                        file: path,
                    }
                })
            });
        }
        let Some(joined) = opening.join_next().await else {
            break;
        };
        opened.push(joined.map_err(|error| error.to_string())?);
    }
    Ok(opened)
}

/// [`open_side_by_side`] in one thread, as a wasm build has no blocking threads to open on.
///
/// # Errors
///
/// Opening one of them ended without a workspace's own answer: the service cannot tell which
/// workspaces it holds.
#[cfg(target_arch = "wasm32")]
async fn open_side_by_side(
    paths: Vec<PathBuf>,
    device: Option<&super::DeviceKeys>,
    dir: &Path,
) -> Result<Vec<Result<HostedWorkspace, UnopenedRecord>>, String> {
    Ok(paths
        .into_iter()
        .map(|path| {
            HostedWorkspace::open(path.clone(), device).map_err(|error| UnopenedRecord {
                reason: super::document_format::unopened(&path, dir, &error),
                file: path,
            })
        })
        .collect())
}

/// The name a workspace's governance gives it, and its replica, as `reading`
/// reads them now.
/// `workspace`, named `name`, as the copy `peer` of it describes it: its
/// settings and shortcuts, its sandbox and the names it keeps for its people.
#[must_use]
pub fn describe(
    workspace: WorkspaceId,
    name: &str,
    peer: &StatePeer,
) -> Option<tilo_desktop_model::Workspace> {
    let document = peer.admitted_workspace()?;
    let mut described = tilo_desktop_model::Workspace::new(workspace, name.to_owned());
    tilo_peer_state::workspace::adopt_workspace(&mut described, document, &[]);
    // Each app the workspace runs keeps its own records, and the system's Settings the system's
    // settings, by being installed, which its apps resource says and the document need not. The
    // rights the description's checks read are those the copy decides by.
    let running = peer.governance().member_policy().ok()?;
    let installed = tilo_action_policy::roles::is_install_grant;
    described.policy.grants.retain(|grant| !installed(grant));
    described
        .policy
        .grants
        .extend(running.grants.into_iter().filter(installed));
    described.policy.grants.sort_by(|a, b| a.id.cmp(&b.id));
    described.sandbox = peer.governance().member_sandbox().ok()?;
    // When each grant was given, from the signed change that wrote it: what a view listing what
    // the workspace shares out says of when it arrived.
    described.grant_times = peer
        .governance()
        .member_grant_times(&described.policy.grants)
        .into_iter()
        .map(|(id, at)| (id.to_string(), at / 1_000_000))
        .collect();
    // The names the workspace's governance keeps for its people: what every surface showing
    // someone who is not here reads, from the same list the agent worker's members come from.
    if let Ok(people) = peer.governance().member_list(tilo_clock::wall()) {
        described.named_people(
            people
                .members
                .iter()
                .filter(|member| !member.removed)
                .filter_map(|member| Some((member.id.person_id()?, member.name.as_str()))),
        );
    }
    Some(described)
}

fn named_copy(reading: &super::readings::Reading) -> (String, StatePeer) {
    let peer = reading.replica.read(StatePeer::clone);
    let name = peer.governance().workspace_name().unwrap_or_default();
    (name, peer)
}
/// The frames a member copy kept and could not take in yet, by line and number, with their
/// authors ([`HostedWorkspace::unopened`]).
pub(super) type Unopened =
    std::collections::BTreeMap<(tilo_peer_state::store::Lineage, u64), ([u8; 32], NeighbourMsg)>;

impl HostedWorkspace {
    /// Keep `author`'s write `message`, which this copy could not take in, to try again as this
    /// device's keys change: once the first try after the copy started read the whole history.
    fn keep_unopened(&mut self, author: [u8; 32], message: &NeighbourMsg) {
        let (Some(unopened), Ok(frame)) = (
            self.unopened.as_mut(),
            tilo_peer_state::store::Frame::of(message),
        ) else {
            return;
        };
        unopened.insert((frame.lineage, frame.seq), (author, message.clone()));
    }

    /// `message` was taken in: it is tried no more.
    fn taken_in(&mut self, message: &NeighbourMsg) {
        let (Some(unopened), Ok(frame)) = (
            self.unopened.as_mut(),
            tilo_peer_state::store::Frame::of(message),
        ) else {
            return;
        };
        unopened.remove(&(frame.lineage, frame.seq));
    }
}

#[cfg(test)]
#[path = "member_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "member_ended_tests.rs"]
mod ended_tests;

#[cfg(test)]
#[path = "agent_turn_tests.rs"]
mod agent_turn_tests;

#[cfg(test)]
#[path = "person_devices_tests.rs"]
mod person_devices_tests;

/// How many frames each recall of a member copy read, and each pass as its keys changed tried,
/// for a test to say neither reads the whole history again.
#[cfg(test)]
pub(crate) mod recalls {
    use std::sync::Mutex;

    static READ: Mutex<Vec<(String, usize)>> = Mutex::new(Vec::new());

    pub(super) fn read(workspace: &str, frames: usize) {
        READ.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((workspace.to_owned(), frames));
    }

    /// The frames each recall of `workspace` read so far, in order.
    #[cfg(feature = "apps")]
    pub(crate) fn of(workspace: &str) -> Vec<usize> {
        READ.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .filter(|(of, _)| of == workspace)
            .map(|(_, frames)| *frames)
            .collect()
    }

    static TRIED: Mutex<Vec<(String, usize)>> = Mutex::new(Vec::new());

    pub(super) fn tried(workspace: &str, frames: usize) {
        TRIED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((workspace.to_owned(), frames));
    }

    /// The frames each pass of `workspace` as its keys changed tried to take in, in order.
    #[cfg(feature = "apps")]
    pub(crate) fn tried_of(workspace: &str) -> Vec<usize> {
        TRIED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .filter(|(of, _)| of == workspace)
            .map(|(_, frames)| *frames)
            .collect()
    }
}

/// What an invitation link hands over: the invitation's own text, a page link's secret (the
/// invitation's text where the entry carries it whole), or the locator of an invitation its host
/// retains.
#[derive(Debug)]
enum InvitationSource<'a> {
    /// The link is the invitation's own text.
    Text,
    /// The link is a page link, and this is the secret under its `invite=` parameter.
    PageSecret(&'a str),
    /// The link names an invitation the host that made it keeps, with the routes to ask it at.
    Retained(Box<tilo_workspace_join::native::InvitationLink>),
}

/// The words a page link that names its invitation only by the site's secret is answered with: its
/// site keeps the invitation and hands it through a page, never to a device that names it.
const SITE_ONLY_LINK: &str =
    "this link is opened on its site in a browser; ask for the link your Tilo opens";

/// What `link` hands over, read without touching the network: a retained link names its host
/// (asked for the invitation later), and a page link's secret is the invitation's text or the
/// site's alone.
fn invitation_source(link: &str) -> Result<InvitationSource<'_>, String> {
    if let Some(locator) = tilo_workspace_join::native::InvitationLink::parse(link) {
        return Ok(InvitationSource::Retained(Box::new(locator)));
    }
    if let Some(secret) = page_secret(link) {
        if tilo_workspace_join::native::parse_bearer(secret).is_some() {
            return Err(SITE_ONLY_LINK.to_owned());
        }
        return Ok(InvitationSource::PageSecret(secret));
    }
    Ok(InvitationSource::Text)
}

/// The secret under a page link's `invite=` parameter, when the link is a page's.
fn page_secret(link: &str) -> Option<&str> {
    let at = link.find("invite=")?;
    let rest = link.get(at.saturating_add("invite=".len())..)?;
    let end = rest.find(['&', '#']).unwrap_or(rest.len());
    let secret = rest.get(..end)?.trim();
    (!secret.is_empty()).then_some(secret)
}
