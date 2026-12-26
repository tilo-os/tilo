//! The certified session of one device, over the link to its host.
//!
//! One task owns the links to the user's host and everything that must be
//! serialized with them: drafting and signing this device's writes, the
//! workspaces it takes part in, reconnects. Callers talk to it through the
//! client's cheap [`Link`].
//!
//! - **One link per workspace.** A workspace's records, its governance and its
//!   channels travel on a link of their own
//!   ([`tilo_peer_state::direct::DirectSync`] owning the device's replica of
//!   the workspace), opened over [`Purpose::Records`] and naming the workspace
//!   first. A page takes a workspace's records only as it opens them
//!   ([`DirectSync::when_opened`] and [`DirectSync::open_record`]).
//! - **Optimistic local edits.** A write a page publishes is drafted, sealed
//!   and signed by this device's ownership, kept there, and sent on its
//!   workspace's link. Its host's answer comes back on that link
//!   ([`Answered`]): durable, or refused. A barrier completes once everything
//!   said before it is answered.
//! - **Reconnect replays.** After any disconnect each workspace's link is
//!   dialled again, the records the page opened are opened again, and this
//!   device's ownership is sent again in order. Re-applying a write is
//!   idempotent.
//! - **Fail closed.** An expired certificate, or a host that keeps refusing the
//!   link (a revoked device), ends in [`TransportPhase::Failed`] instead of
//!   retrying forever; only [`Cmd::Reconnect`] retries.
//!
//! What this session no longer carries itself: the host's word on presence and
//! calls (the live session, [`crate::session::live_session`]), and workspace
//! administration and entries, which are the host's own actions.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Duration;

use crate::network::Kept;
use crate::{
    CallPicture, CallShown, Closed, Cmd, Event, Failure, FailureKind, Link, Outbox, PageShown,
    PeerStatus, Reports, TransportPhase,
};
use tilo_session_actions::Heard;
use tilo_user_identity::{DeviceCert, RevocationList};

use tokio::sync::mpsc;

use crate::link::Held;
use crate::membership_check::PeerFiles;
use crate::workspace_keys::OwnerDirectory;
use collab_types::DocumentRoute;
use tilo_lock::MutexRecover as _;
use tilo_peer_state::direct::{self, Answered, DirectSync, Kept as Answer};
use tilo_peer_state::owner::{DeviceWorkspaces, NativeCommittedView};
use tilo_peer_state::transport::Transport;
use tilo_server_client::LinkError;
use tilo_server_client::link::Purpose;

mod agent_session;
mod connect;
mod entry_list;
mod host_voice;
mod live_session;

use agent_session::AgentSessionCompletion;
use connect::Dial;
use tilo_server_protocol::WorkspaceId;

/// Longest wait between attempts at a link a host refused or lost: a host that
/// comes back is reached again within this (and its jitter) of being back.
const MAX_BACKOFF: Duration = Duration::from_secs(8);
/// How often overdue channel access requests are sent again, and a link that is
/// down is tried again.
const CHANNEL_TICK: Duration = Duration::from_secs(1);
/// How many of this device's writes a link carries unanswered: well within what it queues.
const IN_FLIGHT: usize = 256;
/// The most commands the session takes in one pass before it settles its links.
const MAX_TAKEN_AT_ONCE: usize = 256;
/// Consecutive refusals with no reason after which the host is taken to no
/// longer admit this device rather than to be unreachable. A refusal that says
/// why decides at once.
const REFUSALS_BEFORE_FAILING: u32 = 3;
/// The host does not admit this device's person (`not-admitted`): it never
/// knew them, forgot them (its state was reset, or it pruned them) or a
/// workspace took them out. The page joins again where the workspace's entry
/// lets it.
const NOT_ADMITTED: (&str, &str) = (
    "not-admitted",
    "This workspace’s host no longer has you as a member.",
);

/// The host deleted a workspace this session held (`workspace-deleted`): its
/// owner deleted it, so it never comes back and the device forgets it.
pub(crate) const WORKSPACE_DELETED: (&str, &str) = (
    "workspace-deleted",
    "This workspace was deleted by its owner.",
);

/// The person's root retired this device's key (`device-revoked`): the host
/// told the session so, with the entry that retires it, at a hello or on a link
/// it ended. The session stops there, and only a person asking for a connection
/// again tries. A person reads [`tilo_actions::remote::device_removed`].
pub(crate) const DEVICE_REVOKED: &str = "device-revoked";

/// How long a connected session waits for the host to admit its workspaces
/// before it reports `admission-timeout`. Checked on the channel tick.
const ADMISSION_TIMEOUT_MS: u64 = 30_000;
/// How long after this device's replica refused a compaction it is behind its
/// workspace is asked for the document again, the first time; each time after,
/// it waits twice as long, at most [`BEHIND_ASKED_AT_MOST_EVERY_MS`]. Checked
/// on the channel tick.
const BEHIND_ASKED_AFTER_MS: u64 = 15_000;
/// The longest a document this device is behind in waits before it is asked for
/// again.
const BEHIND_ASKED_AT_MOST_EVERY_MS: u64 = 300_000;

/// Where to reach the user's host: the iroh endpoint it serves its peers'
/// sessions on ([`tilo_server_client::ServerAddress`]).
pub use tilo_server_client::ServerAddress;

/// Where to connect and as whom.
#[derive(Clone)]
pub struct PeerConfig {
    /// The user's host (the daemon).
    pub host: ServerAddress,
    /// This device's certificate.
    pub cert: DeviceCert,
    /// The host certificate pinned at certification.
    pub server_cert: DeviceCert,
    /// Root-signed revocations this device knows about.
    pub revocations: RevocationList,
    /// The workspace this device enters through its entry on its first
    /// session, when the host has not admitted it yet
    /// ([`tilo_server_protocol::entering`]); which the host's `enter` action
    /// redeems, so a session carries it no further.
    pub entering: Option<tilo_server_protocol::entering::Entering>,
}

impl PeerConfig {
    /// A member device's session with `host`, whose certificate is
    /// `server_cert`: no revocations of its own to announce, no entry to ask for.
    #[must_use]
    pub fn member(host: ServerAddress, cert: DeviceCert, server_cert: DeviceCert) -> Self {
        Self {
            host,
            cert,
            server_cert,
            revocations: RevocationList::new(),
            entering: None,
        }
    }
}

/// The workspace id a session asks the host's own operations under: none of its
/// workspaces, the host itself (creating, listing and entering the person's
/// workspaces). Its answers come back from the host's device under the same id.
pub const HOST_ITSELF: WorkspaceId = WorkspaceId::nil();

/// What a session's task is told: the client's own commands, and what its links
/// heard.
enum Command {
    /// One of the client's commands.
    Client(Cmd),
    /// What asking the host for `workspace_id`'s live session, and joining it,
    /// came to: the live session itself, except on wasm, where the page's carrier
    /// cannot travel in a command and waits in [`live_session::arrived`].
    #[cfg(not(target_arch = "wasm32"))]
    LiveSessionJoined(
        WorkspaceId,
        Result<Arc<tilo_live::live_session::LiveSession>, live_session::Failed>,
    ),
    #[cfg(target_arch = "wasm32")]
    LiveSessionJoined(WorkspaceId),
    /// The live session of `workspace_id` heard something: drain it.
    LiveSessionHeard(WorkspaceId),
    /// The live session of `workspace_id` ended: the relay closed it, or the live session
    /// no longer admits what it reads.
    LiveSessionEnded(WorkspaceId),
    /// The first consumer that reads the members' presence came, or the last one went.
    PresenceReaders,
    /// The host closed the actions link of this epoch: the next ask dials its own.
    ActionsLinkEnded(u64),
    /// Dial the actions link again, answering the one dialled: an ask that found the link it
    /// held closed asks again over this.
    ActionsRedial(crate::Answer<Option<tilo_server_client::link::Link>>),
    /// `workspace_id`'s link brought a frame this device's replica took in.
    Heard(WorkspaceId, Box<direct::Heard>),
    /// `workspace_id`'s link carried the host's answer to one of this device's writes.
    Answered(WorkspaceId, Answered),
    /// `workspace_id`'s link ended, with why the host gave.
    LinkEnded(WorkspaceId, Option<tilo_server_protocol::refusal::Refusal>),
    /// The host answered the placement of `workspace_id` ([`Cmd::JoinPlaced`]): joined now,
    /// whatever the host answered, and why it refused, if it did.
    Placed(WorkspaceId, Option<String>),
    /// A record this page asked its workspace for was answered: all the host
    /// keeps of it is here, or it had none.
    RecordOpened(WorkspaceId, [u8; 32], bool),
}

/// What sealing or opening a live frame came to.
enum Opening {
    Opened(Vec<u8>),
    /// This device holds no keys for the record yet: the digest it carries.
    NoKeys([u8; 32]),
    /// This device holds no keys for the record a frame is to be sealed for.
    NoKeysOf(tilo_server_protocol::live::LiveResource),
    /// Malformed, or does not open.
    Dropped,
}
/// Where a barrier's outcome goes ([`Cmd::Barrier`]).
pub(crate) type Completion = crate::Answer<Result<(), String>>;
/// Where a live frame sealed with its record's channel keys goes, or `None` when this device holds
/// none ([`Cmd::SealLive`]).
pub(crate) type LiveCompletion = crate::Answer<Option<Vec<u8>>>;

#[derive(Debug, PartialEq, Eq)]
enum Admission {
    Admitted,
    Waiting,
    Overdue,
}

/// Where the joined workspaces' admission stands `now_ms`, for a link dialled at
/// `since_ms`.
fn admission_state(status: &PeerStatus, since_ms: Option<u64>, now_ms: u64) -> Admission {
    if status.workspaces.values().all(|ready| *ready) {
        return Admission::Admitted;
    }
    match since_ms {
        Some(since) if now_ms.saturating_sub(since) >= ADMISSION_TIMEOUT_MS => Admission::Overdue,
        _ => Admission::Waiting,
    }
}

/// Say that a session without its server `since` then reached it again, after `attempts`.
fn reached_again(since: Option<tilo_clock::time::Instant>, attempts: u32) {
    if let Some(since) = since {
        tracing::info!(
            attempts,
            away_ms = tilo_clock::now()
                .saturating_duration_since(since)
                .as_millis(),
            "the session reached its server again"
        );
    }
}

/// Start a certified server session with `config`'s host. It connects in the background; observe it
/// with [`Link::status`] and [`Link::on_change`]. It ends with its last link.
pub fn start_session(
    config: PeerConfig,
    signer: Arc<dyn tilo_server_client::DeviceSigner>,
    store: PeerFiles,
) -> Link {
    let (task, link, receiver) = session_task(config, signer, store, None);
    n0_future::task::spawn(task.run(receiver));
    link
}

/// What a device's own session lends a session it opens to another host, so the device stays one
/// device there.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone)]
pub struct Lent {
    /// The device's own key service: the session reads and asks with it, and settles no keys of
    /// its own. A device holds one place in a workspace's key group, and a second service under
    /// the same device key would take that place from the first each time it asked to be admitted.
    /// Lent none, the session holds no keys and asks for none: the device's member key in each
    /// group is its own session's.
    pub keys: Option<key_group::SharedKeys>,
    /// The device service's member copies, by workspace: the links this session reads and writes
    /// through, which the device's own service dials and settles its groups' keys on. The session
    /// dials none of its own.
    pub links: Arc<dyn MemberLinks>,
    /// Where the endpoint the device runs under its key lands once bound: the session dials its
    /// live sessions from it. A server keeps one connection per endpoint id, so a second endpoint
    /// under the same key cut the first off; a session opened before the endpoint is bound waits
    /// for it and binds none in its place.
    pub endpoint: Option<Arc<std::sync::OnceLock<iroh::Endpoint>>>,
    /// The session is the device's own, not one beside it: it joins the workspaces' live
    /// sessions on the lent endpoint. A device that runs a session of its own beside this one
    /// lends none, as a second live session under its key would shadow that one's.
    pub own: bool,
    /// The device's own action service, answering what the host passes on to this device over
    /// the session's actions link ([`crate::Link::answer_with`]).
    pub answers: tilo_peer_state::actions::ActionService,
}

/// What a session lent by its device's own session reads and writes through, on every target: the
/// device's key service and member copies, and the endpoint its live sessions dial from.
#[derive(Clone)]
pub(crate) struct LentParts {
    keys: Option<key_group::SharedKeys>,
    links: Arc<dyn MemberLinks>,
    #[cfg(not(target_arch = "wasm32"))]
    endpoint: Option<Arc<std::sync::OnceLock<iroh::Endpoint>>>,
    #[cfg(not(target_arch = "wasm32"))]
    own: bool,
}

/// Where a session lent the device's member copies reads and writes a workspace: the link the
/// device's own service keeps for it, once it is up.
pub trait MemberLinks: collab_types::signer::MaybeSendSync {
    /// The member copy's link of `workspace`, while it is up.
    fn link(&self, workspace: WorkspaceId) -> Option<DirectSync>;
    /// Take `workspace` in as a member copy, synced with the device `host` signed it is served
    /// at: what a host answered as it let this device in. The session's join waits for that
    /// copy's link, so the service takes it in now rather than once the join returned: an enter
    /// that answered has the copy on the device's own task, and a copy still on its way is never
    /// what the enter leaves behind.
    ///
    /// # Errors
    /// The host did not answer, or refused the copy: why, in words its caller can read.
    fn take_in(
        &self,
        workspace: WorkspaceId,
        host: tilo_workspace_join::TransportHint,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + '_>>;

    /// `workspace`'s member copy coming up, for a session that waits on the device service
    /// rather than dialling a link of its own: the signal is `true` while the copy's link is up.
    /// `None` where the device service keeps no copy of the workspace.
    fn up(&self, workspace: WorkspaceId) -> Option<tokio::sync::watch::Receiver<bool>> {
        let _ = workspace;
        None
    }

    /// What `device` signed into `workspace` as its own admission, as the device's store keeps
    /// it ([`tilo_peer_state::own_admission::sign_entry`]): what its next admission there builds
    /// on.
    fn own_admissions(&self, workspace: WorkspaceId, device: &[u8; 32]) -> Vec<Vec<u8>> {
        let _ = (workspace, device);
        Vec::new()
    }

    /// Keep `changes`, what `device` signed into `workspace` as its own admission and is about
    /// to send its host, in the device's store, before they leave it.
    ///
    /// # Errors
    /// The store does not keep them.
    fn keep_own_admission(
        &self,
        workspace: WorkspaceId,
        device: &[u8; 32],
        changes: &[Vec<u8>],
    ) -> Result<(), String> {
        let _ = (workspace, device, changes);
        Ok(())
    }

    /// Forget what `device` signed into `workspace`: the workspace refused it.
    fn forget_own_admission(&self, workspace: WorkspaceId, device: &[u8; 32]) {
        let _ = (workspace, device);
    }

    /// Keep `list`, `workspace`'s member list as this device holds it once it entered, its own
    /// admission on it, for the proof of membership with which the device service takes the
    /// workspace in ([`Self::take_in`]): the host sends that proof only what the list lacks.
    fn keep_entered_list(&self, workspace: WorkspaceId, list: Vec<Vec<u8>>);
}

/// [`start_session`] for a session of a device that lends it what its own session runs
/// ([`Lent`]).
#[cfg(not(target_arch = "wasm32"))]
pub fn start_session_lent(
    config: PeerConfig,
    signer: Arc<dyn tilo_server_client::DeviceSigner>,
    store: PeerFiles,
    lent: Lent,
) -> Link {
    let parts = LentParts {
        keys: lent.keys,
        links: lent.links,
        endpoint: lent.endpoint,
        own: lent.own,
    };
    let (mut task, link, receiver) = session_task(config, signer, store, Some(parts.clone()));
    link.answer_with(lent.answers);
    if let Some(endpoint) = parts.endpoint.clone() {
        task.dial.lend(endpoint, parts.own);
    }
    n0_future::task::spawn(task.run(receiver));
    link
}

/// The session [`start_session`] runs, the link to it and its command queue,
/// before it runs: over `keys` when the device's own key service settles them.
fn session_task(
    config: PeerConfig,
    signer: Arc<dyn tilo_server_client::DeviceSigner>,
    store: PeerFiles,
    lent: Option<LentParts>,
) -> (Task, Link, mpsc::UnboundedReceiver<Command>) {
    let (commands, receiver) = mpsc::unbounded_channel();
    let reports = Reports::connecting(config.cert.device_public_key);
    let readers = commands.downgrade();
    reports.on_presence_readers(Arc::new(move || {
        if let Some(commands) = readers.upgrade() {
            let _ = commands.send(Command::PresenceReaders);
        }
    }));
    let record = store.record().unwrap_or_default();
    let vault = store.channel_vault().unwrap_or_else(rand::random);
    let owner = store.workspaces(&config.cert);
    let workspaces = crate::membership_check::held_workspaces(&owner);
    let key_state = crate::membership_check::StoredKeys::load(&store);
    // The transport this session hands the groups' governance it hears over: a session that
    // settles its own keys judges them itself, and one lent the device's key service hands
    // them to that service, which judges them as it judges the frames its links bring. A
    // session lent no keys holds none and asks for none.
    let lent_keys = lent.as_ref().and_then(|lent| lent.keys.clone());
    let holds_no_keys = lent.is_some() && lent_keys.is_none();
    let governance = (!holds_no_keys).then(ChannelLinks::default);
    let workspace_keys = lent_keys.unwrap_or_else(|| {
        key_group::SharedKeys::new(if lent.is_some() {
            keyless_keys(&owner)
        } else {
            open_keys(&owner, &key_state, vault, &signer)
        })
    });
    let engine = session_engine(&config, &signer, &owner);
    engine.keys().set(Some(workspace_keys.clone()));
    let held = held_from_store(&key_state);
    #[cfg(feature = "toolkit")]
    crate::surfaces::decide_with_kept_surfaces();
    let task = Task {
        engine: Arc::clone(&engine),
        held: held.clone(),
        owner,
        commands: commands.downgrade(),
        config,
        signer,
        store,
        dial: Dial::for_page(&vault),
        entered_lists: entry_list::EnteredLists::default(),
        reports: Arc::clone(&reports),
        workspaces,
        placing: BTreeMap::new(),
        emptied: false,
        live_sessions_due: BTreeSet::new(),
        verdicts_due: BTreeSet::new(),
        kept: BTreeMap::new(),
        wants_held: BTreeMap::new(),
        live_sessions: live_session::LiveSessions::default(),
        record,
        workspace_keys,
        governance,
        key_state,
        route_keys: BTreeMap::new(),
        new_keys: Vec::new(),
        opens_as_before: std::collections::HashSet::new(),
        keys_generation: 0,
        refused: (0, String::new()),
        surface_wants: neighbour_wire::content::ContentWants::default(),
        held_live: crate::held_live::HeldLive::new(),
        outbound_due: false,
        held_since: BTreeMap::new(),
        kept_why: BTreeMap::new(),
        owed_since: BTreeMap::new(),
        answered: Vec::new(),
        let_go: BTreeSet::new(),
        held_inbound: BTreeMap::new(),
        behind: BTreeMap::new(),
        links: BTreeMap::new(),
        dialing: BTreeSet::new(),
        waiting: BTreeSet::new(),
        woke: Arc::default(),
        sent: BTreeMap::new(),
        actions: None,
        actions_epoch: 0,
        latched: Latched::default(),
        lent,
        barriers: Vec::new(),
        awaiting_surface: BTreeMap::new(),
        replays: BTreeSet::new(),
        held_barriers: Vec::new(),
        unheard_refusals: BTreeMap::new(),
        admission_since: None,
        workspaces_pending: BTreeMap::new(),
        agent_sessions_pending: BTreeMap::new(),
        agent_session: None,
        opened_records: BTreeMap::new(),
        opened_routes: BTreeSet::new(),
        begun: BTreeSet::new(),
        unadmitted: BTreeMap::new(),
        admitted_here: BTreeSet::new(),
        refused_workspaces: BTreeSet::new(),
    };
    // The link's own queue is there before the session says anything.
    let link = Link::new(
        Arc::new(Commands::holding(commands, held.clone())),
        engine,
        held,
        reports,
    );
    (task, link, receiver)
}

/// The writes a session keeps for their record's keys, as the store held them for this device:
/// the same ones the session drafts and admits, waiting for the keys that let them go.
fn held_from_store(key_state: &crate::membership_check::StoredKeys) -> Held {
    let held = Held::default();
    let mut waiting = held.lock();
    for (route, mutation) in key_state.held() {
        waiting.entry(route).or_default().push(mutation);
    }
    drop(waiting);
    held
}

/// The engine a session writes its workspaces through: this device's identity, kept beside
/// the signer, with the founders a workspace's session runs.
fn session_engine(
    config: &PeerConfig,
    signer: &Arc<dyn tilo_server_client::DeviceSigner>,
    owner: &DeviceWorkspaces,
) -> Arc<crate::engine::Engine> {
    Arc::new(crate::engine::Engine::holding(
        owner.clone(),
        tilo_identity::identity_store::DeviceIdentity::kept(
            config.cert.clone(),
            Arc::clone(signer),
        ),
    ))
}

/// The session's own sender: what its links say the client's commands through.
struct Commands {
    commands: mpsc::UnboundedSender<Command>,
    /// The writes it holds for their record's keys, shared with the link: the same ones the
    /// session drafts and admits.
    held: Held,
}

impl std::fmt::Debug for Commands {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("server session")
    }
}

impl Commands {
    /// The transport of a session whose queue is `commands`, holding the writes `held` keeps for
    /// their record's keys.
    fn holding(commands: mpsc::UnboundedSender<Command>, held: Held) -> Self {
        Self { commands, held }
    }
}

/// The session carries the client's commands: what a member says to its workspaces goes
/// through the links it keeps with its host, and a write it holds for its record's
/// keys is drafted and admitted by the session whichever handle of it made the write.
impl Outbox for Commands {
    fn send(&self, command: Cmd) -> Result<(), Closed> {
        self.commands
            .send(Command::Client(command))
            .map_err(|_| Closed)
    }

    fn write(
        &self,
        route: DocumentRoute,
        mutation: &collab_types::DocumentMutation,
    ) -> Result<(), String> {
        self.held.hold(route, mutation, self)
    }
}

enum Exit {
    Closed,
    Reconnect,
    Lost(String),
}

/// The host's answer to a write held, waiting to retire from it.
struct AnsweredWrite {
    workspace: WorkspaceId,
    /// The hash of the write's frame, as the host named it.
    id: [u8; 32],
    /// The frame, which leaves this device's record once it is answered.
    frame: Vec<u8>,
    /// Durable at this order, or refused, and why.
    outcome: Result<u64, tilo_server_protocol::refusal::Refusal>,
    /// What a refusal withdraws from the replica.
    withdrawn: Option<Event>,
}

/// One workspace's link to its host, while it runs.
struct WorkspaceLink {
    /// The device's replica of the workspace, which the link admits into and sends from.
    sync: DirectSync,
    /// The link under it, to close it when the session ends.
    transport: Option<Arc<dyn Transport>>,
}

/// What this session latches when it happens and clears as it acts on it: a fact it acts on once,
/// not a state it holds.
#[derive(Default)]
struct Latched {
    /// Whether this session asked its host for its fetch proxy token: asked once, in a workspace
    /// it is in, and the answer kept for [`Link::fetch_proxy_session`].
    fetch_grant: bool,
    /// Whether an app surface arrived since the session last asked for what waited for one.
    surface_arrived: bool,
    /// The entry's refusal, when the host's entry turned this session's device away: asking
    /// again changes nothing, so the session stops with it until the page asks again.
    entry_refused: Option<(&'static str, String)>,
    /// Whether the host's entry let this session's device in: the entry is the way in, and a
    /// host that forgot the device later says so on its links (`not-admitted`), not here.
    entered: bool,
}

struct Task {
    /// This session's own command queue, for answers it waits on in the
    /// background; weak, so the session still ends with its last handle.
    commands: mpsc::WeakUnboundedSender<Command>,
    config: PeerConfig,
    signer: Arc<dyn tilo_server_client::DeviceSigner>,
    store: PeerFiles,
    /// Where this session dials its host from, kept across reconnects.
    dial: Dial,
    /// The member list of each workspace this session entered and has not taken in yet
    /// ([`entry_list`]).
    entered_lists: entry_list::EnteredLists,
    /// What this session reports to its links.
    reports: Arc<Reports>,
    workspaces: BTreeSet<WorkspaceId>,
    /// The workspaces this session was asked to join whose host has not placed them yet, each
    /// with the name it is placed under ([`Cmd::JoinPlaced`]): asked again on every new
    /// connection until the host answers.
    placing: BTreeMap<WorkspaceId, (String, String)>,
    /// Whether the host deleted the last workspace this session held: it has
    /// nothing left to be admitted to, so it stays done instead of dialling a
    /// host that only ends the link again.
    emptied: bool,
    /// The joined workspaces whose live session may have to be joined, followed
    /// or left ([`Self::settle_live_sessions`]).
    live_sessions_due: BTreeSet<WorkspaceId>,
    /// The workspaces whose sealed writes this device may now open for the first time (keys
    /// that arrived, an app version that let set-aside writes through): it keeps its verdict on
    /// each its rules refuse ([`DeviceWorkspaces::keep_opened_verdicts`]).
    verdicts_due: BTreeSet<WorkspaceId>,
    /// What this device keeps of each workspace's content ([`Cmd::KeepContent`]).
    kept: BTreeMap<WorkspaceId, Arc<dyn crate::content::Kept>>,
    /// The asks for content a workspace's link was not up to carry yet
    /// ([`Cmd::WantContent`]): sent when it opens.
    wants_held: BTreeMap<WorkspaceId, Vec<Vec<u8>>>,
    /// This page's own live session per joined workspace
    /// ([`crate::session::live_session`]).
    live_sessions: live_session::LiveSessions,
    record: crate::membership_check::PeerEntry,
    /// The device's replica of every workspace it holds, which the links own.
    owner: DeviceWorkspaces,
    /// This device's side of the workspaces' encrypted channels: the engine every member runs,
    /// here as a reader that asks for access and follows the members' commits.
    workspace_keys: key_group::SharedKeys,
    /// What the channels say to and hear from the workspaces' links: the frames a link to this
    /// device would bring, taken into [`Self::workspace_keys`] exactly as a link frame is.
    /// `None` for a session lent no keys, which holds none and asks for none.
    governance: Option<ChannelLinks>,
    /// The channels' state and the writes held for their keys, in the store.
    key_state: crate::membership_check::StoredKeys,
    /// Every route this session opened, and the keys it holds for it.
    route_keys: BTreeMap<DocumentRoute, RouteKeys>,
    /// Routes whose keys arrived since the session last acted on them.
    new_keys: Vec<DocumentRoute>,
    /// Those of [`Self::new_keys`] whose sealed history the keys held before already opened
    /// whole: their records did not land.
    opens_as_before: std::collections::HashSet<DocumentRoute>,
    /// The channels' generation the keys were last read at.
    keys_generation: u64,
    /// Documents refused, with the last reason, for the diagnostics.
    refused: (u64, String),
    /// App surfaces this page asked its workspaces for, by the route whose
    /// writes named them: they arrive as pieces of record content.
    surface_wants: neighbour_wire::content::ContentWants<()>,
    /// Live frames waiting for their record's keys.
    held_live: crate::held_live::HeldLive,
    /// This device's writes its session has not drafted and admitted yet, shared with its links:
    /// each waits here for its record's keys, or for the record it changes, and readers count it.
    held: Held,
    /// Writes were published, or the host answered writes held, since held writes were
    /// last committed: what waits may commit ([`Self::commit_held`]).
    outbound_due: bool,
    /// Since when each document holds writes of this device that are not committed to its
    /// replica: how long they have waited, for whoever asks ([`Self::keeps`]).
    held_since: BTreeMap<DocumentRoute, tilo_clock::time::Instant>,
    /// What the replica last said a document's held writes wait for, where it named something.
    kept_why: BTreeMap<DocumentRoute, crate::Waits>,
    /// Since when each document has committed writes of this device its holder has not answered.
    owed_since: BTreeMap<DocumentRoute, tilo_clock::time::Instant>,
    /// Records of writes the replica let go undecided, its queue of undecided writes full: the
    /// host replays them once what they waited for landed.
    let_go: BTreeSet<DocumentRoute>,
    /// What the host answered of the writes this session sent, retired from ownership together.
    answered: Vec<AnsweredWrite>,
    /// The records whose last write the replica did not take in, and why.
    held_inbound: BTreeMap<DocumentRoute, String>,
    /// The documents a compaction of which this device's replica refused: each is asked of its
    /// workspace again ([`Self::ask_behind_again`]) until a compaction of it is taken.
    behind: BTreeMap<DocumentRoute, Behind>,
    /// Each joined workspace's link, while it is up.
    links: BTreeMap<WorkspaceId, WorkspaceLink>,
    /// The workspaces whose link is being dialled now.
    dialing: BTreeSet<WorkspaceId>,
    /// The workspaces this lent session waits on the device service for: its member copy is not
    /// linked yet, and the session dials nothing until the service's own link is up.
    waiting: BTreeSet<WorkspaceId>,
    /// A workspace's member copy came up: the session dials the links it waits on now, rather
    /// than asking again and again before the copy is there.
    woke: Arc<tokio::sync::Notify>,
    /// The ownership entries sent on the current link of each workspace, each with its frame,
    /// until its answer retires it: a new link sends everything again.
    sent: BTreeMap<(WorkspaceId, [u8; 32]), Vec<u8>>,
    /// The link this session asks its host's action service on, once it is up.
    actions: Option<tilo_server_client::link::Link>,
    /// Which dial the actions link above came from: the link a host closed is forgotten by the
    /// epoch it ended at, never one dialled since.
    actions_epoch: u64,
    /// The one-off facts this session latches and clears as it acts on them.
    latched: Latched,
    /// The device service's member copies, for a session lent them: it dials no link of its own.
    lent: Option<LentParts>,
    /// Each waits for the writes that were in this device's ownership when it was called, and
    /// completes with the host's refusal of any of them ([`crate::session::outbound::Scope`]).
    barriers: Vec<Owed>,
    /// Writes the owner holds for an app surface this page does not have, by that surface.
    awaiting_surface: BTreeMap<[u8; 32], (WorkspaceId, DocumentRoute)>,
    /// Records whose writes the replica asked to hear again, replayed by the host.
    replays: BTreeSet<DocumentRoute>,
    /// This device's replicas, as the page's and agents' readers read them.
    engine: Arc<crate::engine::Engine>,
    /// Barriers called while frames were held, with the routes those frames
    /// are held on.
    held_barriers: Vec<HeldBarrier>,
    /// Why the workspace refused writes of each route that no barrier hearing that route waited
    /// for when they were let go.
    unheard_refusals: BTreeMap<DocumentRoute, String>,
    /// When the workspaces not yet admitted were first dialled (ms since the epoch).
    admission_since: Option<u64>,
    /// The workspace administration this session asked its host.
    workspaces_pending: BTreeMap<u64, WorkspacesCompletion>,
    /// The agent runs this session declared, by the id they asked with.
    agent_sessions_pending: BTreeMap<u64, AgentSessionCompletion>,
    /// The agent whose run this session said it is.
    agent_session: Option<String>,
    /// The on-demand records this page opened, by workspace and channel: opened again on every
    /// new link.
    opened_records: BTreeMap<(WorkspaceId, [u8; 32]), DocumentRoute>,
    /// The routes this session was asked to open ([`Cmd::OpenRoute`]).
    opened_routes: BTreeSet<DocumentRoute>,
    /// The workspaces whose link began replaying to this session on this connection.
    begun: BTreeSet<WorkspaceId>,
    /// The records that landed in a workspace whose governance, as this device's replica holds it,
    /// did not admit this device yet.
    unadmitted: BTreeMap<DocumentRoute, Option<[u8; 32]>>,
    /// The workspaces whose governance, as this device's replica holds it, admitted this device
    /// on this session.
    admitted_here: BTreeSet<WorkspaceId>,
    /// The workspaces whose host refused this device as not admitted: asked again when this
    /// device's copy of the workspace changes, and cleared once it is admitted.
    refused_workspaces: BTreeSet<WorkspaceId>,
}

/// A barrier waiting on what this device owes: the writes still unanswered of those it was
/// asked about, the refusal one of them met, where its outcome goes, what it answers for, and
/// whose refusals it hears.
type Owed = (BTreeSet<[u8; 32]>, Option<String>, Completion, Scope, Hears);

/// A barrier called while writes were held: the routes they are held on, where its outcome goes,
/// what it answers for, and whose refusals it hears.
type HeldBarrier = (BTreeSet<DocumentRoute>, Completion, Scope, Hears);

/// What a barrier answers for: every write of this session, the writes to some workspaces alone
/// ([`crate::Outbox::barrier_of`]), or the writes to some documents alone
/// ([`crate::Outbox::barrier_for`]).
#[derive(Debug)]
pub(super) enum Scope {
    /// Every workspace this session joined.
    Session,
    /// These workspaces alone.
    Workspaces(BTreeSet<WorkspaceId>),
    /// These documents alone, whatever else their workspaces hold back.
    Documents(BTreeSet<DocumentRoute>),
}

/// The writes whose refusal a barrier answers with ([`crate::Outbox::barrier_for`]).
pub(super) type Hears = Option<BTreeSet<DocumentRoute>>;

/// One entry of this device's ownership of a workspace: its frame's hash, its bytes, the channel
/// it was written to and how long the workspace retains it.
type HeldEntry = ([u8; 32], Vec<u8>, [u8; 32], neighbour_wire::Retention);

/// One write this device's record still keeps, as [`Task::outgoing_named`] answers it: the hash
/// of its frame, the frame, and where it was written with the changes it carries, when it names a
/// route.
type NamedOutgoing = Option<([u8; 32], Vec<u8>, Option<(DocumentRoute, Vec<[u8; 32]>)>)>;

/// A document this device is behind in: its replica refused a compaction of it.
struct Behind {
    /// Why, as the replica said it.
    why: String,
    /// How often its workspace was asked for the document again.
    asked: u32,
    /// When it is asked next (ms since the epoch).
    next_ms: u64,
    /// Whether a compaction of it was refused since it was last asked for.
    refused_since: bool,
}

/// Where the host's answer to a workspace administration request goes ([`Cmd::Administer`]).
pub(crate) type WorkspacesCompletion =
    crate::Answer<Result<tilo_server_protocol::workspaces::WorkspacesReply, String>>;
/// Where the host's answer to an entry goes ([`Cmd::Enter`]).
pub(crate) type EnterCompletion =
    crate::Answer<Result<tilo_server_protocol::entering::Entered, LinkError>>;

impl Task {
    fn fail(&self, code: &'static str, message: impl Into<String>) {
        self.fail_on(FailureKind::Session, code, message);
    }

    fn fail_on(&self, kind: FailureKind, code: &'static str, message: impl Into<String>) {
        let message = message.into();
        self.reports.change(|status| {
            status.upsert(Failure {
                code,
                message,
                at_ms: tilo_clock::unix_now_ms(),
                kind,
            });
        });
    }

    fn persist(&self) {
        if let Err(error) = self.store.save_record(&self.record) {
            self.fail_on(FailureKind::Storage, "storage-transaction-failed", error);
        }
    }

    fn bind_record_identity(&mut self) -> Result<(), &'static str> {
        let same_identity = |saved: &DeviceCert, configured: &DeviceCert| {
            saved.user_public_key == configured.user_public_key
                && saved.device_public_key == configured.device_public_key
        };
        if self
            .record
            .cert
            .as_ref()
            .is_some_and(|saved| !same_identity(saved, &self.config.cert))
            || self
                .record
                .server_cert
                .as_ref()
                .is_some_and(|saved| !same_identity(saved, &self.config.server_cert))
        {
            return Err("The saved peer identity or host does not match this session.");
        }
        self.record.cert = Some(self.config.cert.clone());
        self.record.server_cert = Some(self.config.server_cert.clone());
        self.persist();
        Ok(())
    }

    async fn run(mut self, mut commands: mpsc::UnboundedReceiver<Command>) {
        if let Err(message) = self.bind_record_identity() {
            self.fail("certificate-rejected", message);
            self.reports
                .change(|status| status.phase = TransportPhase::Failed);
            return;
        }
        let mut attempt: u32 = 0;
        // Since when the session has been without its server, for the log line that says it is
        // back: a person reading why their device was away sees how long it was.
        let mut lost_at: Option<tilo_clock::time::Instant> = None;
        loop {
            if self.config.cert.is_expired_at(tilo_clock::unix_now_ns()) {
                self.fail("certificate-expired", "This browser's certificate expired.");
                self.reports
                    .change(|status| status.phase = TransportPhase::Failed);
                if !self.wait_for_reconnect(&mut commands).await {
                    return self.closed().await;
                }
                continue;
            }
            self.reports.change(|status| {
                status.phase = if attempt == 0 {
                    TransportPhase::Connecting
                } else {
                    TransportPhase::Reconnecting
                };
                status.next_attempt_at_ms = None;
            });
            // A session closed while it dials stops dialing then: its device may enter again
            // under the same key, and a server keeps one connection per key.
            let closing = self.reports.closed();
            let connected = tokio::select! {
                connected = self.dial_all() => connected,
                () = closing => return self.closed().await,
            };
            match connected {
                Ok(()) => {
                    match self.stopped_at_entry(&mut commands).await {
                        Some(false) => return self.closed().await,
                        Some(true) => continue,
                        None => {}
                    }
                    reached_again(lost_at.take(), attempt);
                    attempt = 0;
                    self.admission_since = Some(tilo_clock::unix_now_ms());
                    self.connected();
                    let woke = Arc::clone(&self.woke);
                    let served = tokio::select! {
                        exit = self.serve(&mut commands) => Some(exit),
                        () = woke.notified() => None,
                    };
                    let Some(exit) = served else {
                        // A member copy the session waits on came up: its link is dialled now,
                        // beside the workspaces already linked, rather than by dialling them all
                        // again.
                        tracing::info!("a workspace's member copy is linked; the session dials it");
                        self.requests_lost();
                        continue;
                    };
                    self.requests_lost();
                    match exit {
                        Exit::Closed => return self.closed().await,
                        Exit::Reconnect => {
                            self.drop_links("the session reconnects");
                            continue;
                        }
                        Exit::Lost(reason) => {
                            tracing::warn!(%reason, "the session lost its server; it dials again");
                            lost_at = Some(tilo_clock::now());
                            self.fail("transport-ended", reason);
                        }
                    }
                }
                Err(error) => {
                    let stop = Self::stop_reason(&error, &mut attempt);
                    if let Some((code, message)) = stop
                        && !self.stop_until_asked(code, message, &mut commands).await
                    {
                        return self.closed().await;
                    }
                    tracing::info!(attempt, %error, "the session did not reach its server");
                    lost_at.get_or_insert_with(tilo_clock::now);
                    self.fail("transport-unavailable", error.to_string());
                }
            }
            if self.emptied && !self.asked_again(&mut commands).await {
                return self.closed().await;
            }
            // The next attempt dials each workspace's link again: a link of a connection that
            // ended or failed dialling is no longer this session's, and its workspace's
            // readiness goes with it.
            self.drop_links("the session dials its workspaces again");
            attempt = attempt.saturating_add(1);
            if !self.wait_offline(attempt, &mut commands).await {
                return self.closed().await;
            }
        }
    }

    /// Dial every joined workspace's link: the host answered, so the session serves.
    ///
    /// # Errors
    ///
    /// The first link the host refused or did not answer.
    async fn dial_all(&mut self) -> Result<(), LinkError> {
        // A live session's grant is its session's token: the last session's live sessions ended
        // with it, and every workspace's is joined again on this connection.
        self.live_sessions.end_session();
        // The entry first, on the actions link: a device the host has not admitted yet reaches no
        // workspace's link until the entry lets it in.
        self.dial_actions().await;
        if self.enter_if_entering().await {
            return Ok(());
        }
        // A workspace this session was asked to join before its host placed it is asked for
        // again on every new connection ([`Cmd::JoinPlaced`]).
        for workspace_id in self.placing.clone().into_keys() {
            self.place(workspace_id).await;
        }
        for workspace_id in self.workspaces.clone() {
            self.dial_link(workspace_id).await?;
        }
        // The person's own workspace, whose record holds their list of their workspaces: read
        // from its record as it changes. A host that holds none answers nothing, which is no
        // failure of this session.
        let own = WorkspaceId::from(collab_types::person_workspace(
            &self.config.cert.user_public_key,
        ));
        if !self.workspaces.contains(&own) {
            let _ = self.dial_link(own).await;
        }
        Ok(())
    }

    /// Dial the host's action service, which every device's requests travel through: a host
    /// that does not answer it leaves them undeliverable, never the session down.
    async fn dial_actions(&mut self) {
        if self.actions.is_some() {
            return;
        }
        match self.reach(Purpose::Actions).await {
            Ok(link) => {
                self.actions_epoch = self.actions_epoch.wrapping_add(1);
                let epoch = self.actions_epoch;
                let commands = self.commands.clone();
                let watched = link.clone();
                n0_future::task::spawn(async move {
                    watched.closed().await;
                    if let Some(commands) = commands.upgrade() {
                        let _ = commands.send(Command::ActionsLinkEnded(epoch));
                    }
                });
                n0_future::task::spawn(answer_passed(
                    link.clone(),
                    Arc::clone(&self.reports),
                    self.config.cert.device_public_key,
                ));
                self.actions = Some(link);
            }
            Err(error) => {
                tracing::info!(%error, "the host did not answer its action service");
            }
        }
    }

    /// Ask the host for this session's fetch proxy token, in one of the workspaces this page is
    /// in: the page sends it with each request it makes through the host's proxy
    /// ([`crate::Link::fetch_proxy_session`]). The workspace's roster is what decides the ask, so
    /// a page in no workspace here has none, and a host that serves no proxy mints none.
    fn request_fetch_grant(&mut self) {
        if self.latched.fetch_grant {
            return;
        }
        let Some(link) = self.actions.clone() else {
            return;
        };
        let Some(&workspace_id) = self.links.keys().next() else {
            return;
        };
        self.latched.fetch_grant = true;
        let signer = Arc::clone(&self.signer);
        let cert = self.config.cert.clone();
        let host = self.config.server_cert.device_public_key;
        let reports = Arc::clone(&self.reports);
        n0_future::task::spawn(async move {
            let Some(token) = ask_fetch_grant(&link, signer, &cert, host, workspace_id).await
            else {
                return;
            };
            if reports.status().phase != TransportPhase::Closed {
                reports.set_fetch_proxy(Some(hex::encode(token)));
            }
        });
    }

    /// Dial the host on `purpose`: a link of its own for each conversation.
    ///
    /// An actions link proves nothing: each request it carries is signed by the device that
    /// made it, and the host reads the link's first frame as the request it is. A records link
    /// is served only to a device the host knows: the device proves itself with the server's
    /// handshake on the link's first stream ([`tilo_server_client::link::Link::prove_member`]),
    /// over iroh as over a page's WebTransport session, whose carrier names no endpoint key.
    async fn reach(
        &mut self,
        purpose: Purpose,
    ) -> Result<tilo_server_client::link::Link, LinkError> {
        let dialer = self.dial.dialer(&self.config, self.signer.as_ref()).await?;
        let link = dialer.link(purpose).await;
        self.server_reachable(
            !matches!(&link, Err(error) if matches!(refusal(error), Refusal::Reachability)),
        );
        let link = link?;
        // A workspace's link proves its device on its first stream over every carrier: the host
        // reads the proof before the dial names the workspace.
        if purpose == Purpose::Records {
            link.prove_member(
                &self.config.cert,
                self.signer.as_ref(),
                &self.config.server_cert,
            )
            .await?;
        }
        Ok(link)
    }

    /// Whether the session stopped because the host's entry turned its device away
    /// ([`Latched::entry_refused`]): `None` when it did not, else whether the page asked for a
    /// connection again (`true`) or closed it (`false`). Asking again by itself changes nothing.
    async fn stopped_at_entry(
        &mut self,
        commands: &mut mpsc::UnboundedReceiver<Command>,
    ) -> Option<bool> {
        let (code, message) = self.latched.entry_refused.take()?;
        Some(self.stop_until_asked(code, message, commands).await)
    }

    /// Ask the host's entry for the workspace this session was told to enter
    /// ([`PeerConfig::entering`]), on the actions link, and report what it answered: the host
    /// admits the device before it is a member, and the session then joins the workspace's link.
    /// `true` when the entry refused the device: the session reports it failed in the same breath
    /// as the refusal, and stops with it ([`Latched::entry_refused`]).
    async fn enter_if_entering(&mut self) -> bool {
        let Some(entering) = self
            .config
            .entering
            .clone()
            .filter(|_| !self.latched.entered)
        else {
            return false;
        };
        let store = self.own_store();
        let answer = Box::pin(ask_entry(
            (self.actions.as_ref(), store.clone()),
            &self.list_from(),
            Arc::clone(&self.signer),
            self.config.cert.clone(),
            self.config.server_cert.device_public_key,
            &entering,
        ))
        .await;
        match answer {
            Ok((entered, list)) => {
                entry_list::keep_entered(
                    (store.as_ref(), &self.entered_lists),
                    &entering.workspace,
                    list,
                );
                let state = entry_state(&entered);
                let refused = match &state {
                    crate::Entry::Refused { code, message, .. } => Some((*code, message.clone())),
                    crate::Entry::Admitted { .. } => None,
                };
                let stops = refused.is_some();
                self.reports.change(|status| {
                    status.entry = Some(state);
                    if stops {
                        status.phase = TransportPhase::Failed;
                    }
                });
                self.latched.entered = !stops;
                self.latched.entry_refused = refused;
                stops
            }
            Err(failure) => {
                self.reports.change(|status| {
                    status.entry = Some(crate::Entry::Refused {
                        code: failure.code,
                        message: failure.message,
                        retry_after_secs: None,
                        entry: None,
                    });
                });
                false
            }
        }
    }

    /// Ask the host to admit this device through `entering`, answering `done`: what
    /// [`Cmd::Enter`] asks for a device entering a workspace it is not in yet.
    fn enter(&self, entering: tilo_server_protocol::entering::Entering, done: EnterCompletion) {
        let signer = Arc::clone(&self.signer);
        let cert = self.config.cert.clone();
        let host = self.config.server_cert.device_public_key;
        let actions = self.actions.clone();
        let store = self.own_store();
        let (list_from, lists) = (self.list_from(), Arc::clone(&self.entered_lists));
        let commands = self.commands.clone();
        n0_future::task::spawn(async move {
            let held = actions.is_some();
            let mut answer = ask_entry(
                (actions.as_ref(), store.clone()),
                &list_from,
                Arc::clone(&signer),
                cert.clone(),
                host,
                &entering,
            )
            .await;
            // The link the host closed under the ask, or none this session holds: ask again on
            // a fresh one, as a session's other asks do. An entry refused for any other reason
            // keeps its answer.
            let unasked = !held
                || answer
                    .as_ref()
                    .err()
                    .is_some_and(|failure| failure.message.starts_with(LINK_FAILED));
            if unasked && let Some(fresh) = dialed_again(&commands).await {
                answer = ask_entry(
                    (Some(&fresh), store.clone()),
                    &list_from,
                    signer,
                    cert,
                    host,
                    &entering,
                )
                .await;
            }
            let answer = answer
                .map(|(entered, list)| {
                    entry_list::keep_entered((store.as_ref(), &lists), &entering.workspace, list);
                    entered
                })
                .map_err(|failure| LinkError::Unavailable(failure.message));
            let _ = done.send(answer);
        });
    }

    /// Where an entry of this session takes the member list it signs on: the host's join
    /// service, over the dialer this session made.
    fn list_from(&self) -> entry_list::ListFrom {
        entry_list::ListFrom {
            dialer: self.dial.made(),
            server_cert: self.config.server_cert.clone(),
        }
    }

    /// Dial `workspace_id`'s link and start what reads it, unless it runs already.
    async fn dial_link(&mut self, workspace_id: WorkspaceId) -> Result<(), LinkError> {
        // A link that came up before this session joined its workspace (the person's own one,
        // read beside the joined ones before a page joins it) is the joined workspace's link
        // now: it begins as a link dialled for the join does.
        if self.links.contains_key(&workspace_id) {
            if self.joined(workspace_id) && !self.begun.contains(&workspace_id) {
                self.link_up(workspace_id);
            }
            return Ok(());
        }
        if !self.dialing.insert(workspace_id) {
            return Ok(());
        }
        // A lent session dials no link of its own: it reads the member copy the device service
        // keeps, so it has nothing to dial until that copy is there. Waiting for the copy rather
        // than failing the dial keeps a session that is up for its other workspaces: failing it
        // here took the session's every link down and dialled them all again, twice a second,
        // however long the device service took to make the copy.
        if self.lent.is_some() && self.lent_link(workspace_id).is_none() {
            self.dialing.remove(&workspace_id);
            self.wait_for_member_link(workspace_id);
            self.reports.change(|status| {
                status.workspaces.entry(workspace_id).or_insert(false);
            });
            return Ok(());
        }
        let dialed = self.open_link(workspace_id).await;
        self.dialing.remove(&workspace_id);
        self.waiting.remove(&workspace_id);
        match dialed {
            Ok(()) => {
                self.reports.change(|status| {
                    status.refused.remove(&workspace_id);
                });
                self.link_up(workspace_id);
                self.request_fetch_grant();
                Ok(())
            }
            Err(error) => {
                // The person's own workspace is read where the host holds it, beside the ones
                // this session joined: it is no prerequisite this session waits to be admitted
                // to, so a host that holds none leaves it out rather than waiting on it.
                if self.joined(workspace_id) {
                    self.reports.change(|status| {
                        status.workspaces.entry(workspace_id).or_insert(false);
                        status.refused.insert(workspace_id, error.to_string());
                    });
                }
                Err(error)
            }
        }
    }

    /// The device service's store, for a session lent it: where what the device signed into a
    /// workspace is kept ([`MemberLinks::own_admissions`]).
    fn own_store(&self) -> Option<Arc<dyn MemberLinks>> {
        self.lent.as_ref().map(|lent| Arc::clone(&lent.links))
    }

    /// `workspace_id`'s member copy's link, as the device service keeps it.
    fn lent_link(&self, workspace_id: WorkspaceId) -> Option<DirectSync> {
        self.lent.as_ref()?.links.link(workspace_id)
    }

    /// Wait for the device service to link `workspace_id`'s member copy, once: the session dials
    /// the link when it comes up. A workspace the service holds no copy of is waited on by
    /// nothing, and stays this session's to read when it is placed.
    fn wait_for_member_link(&mut self, workspace_id: WorkspaceId) {
        if self.waiting.contains(&workspace_id) {
            return;
        }
        let Some(mut up) = self
            .lent
            .as_ref()
            .and_then(|lent| lent.links.up(workspace_id))
        else {
            return;
        };
        self.waiting.insert(workspace_id);
        let woke = Arc::clone(&self.woke);
        n0_future::task::spawn(async move {
            while up.changed().await.is_ok() {
                if *up.borrow() {
                    woke.notify_one();
                    return;
                }
            }
        });
    }

    /// Open `workspace_id`'s link, ready to run: the device's replica of it, the link the host
    /// listens on, and the tasks that read what it brings.
    async fn open_link(&mut self, workspace_id: WorkspaceId) -> Result<(), LinkError> {
        // A lent session reads and writes through the device service's member copy, which its
        // own service dials and keeps: the session dials nothing.
        if let Some(lent) = &self.lent {
            let Some(link) = lent.links.link(workspace_id) else {
                return Err(LinkError::Unavailable(
                    "the device service holds no link for the workspace yet".into(),
                ));
            };
            let reading = link.reader();
            let answers = link.answers();
            self.watch_link(workspace_id, reading, answers);
            self.links.insert(
                workspace_id,
                WorkspaceLink {
                    sync: link,
                    transport: None,
                },
            );
            return Ok(());
        }
        // A workspace this session is told to join but does not hold here yet — a page's or a
        // program's, whose records travel over this device's own copy of it: the device takes it
        // in as a member of it first, and its link carries what the copy then holds.
        //
        // The host proves this device before the entry is asked to let it in: the proof is
        // where a host says why it serves this device no link at all — a device its person
        // removed, a certificate it refused — and that answer stands whatever the entry would
        // say. A device the proof lets through only because the workspace has not admitted it
        // yet is taken in and proved again.
        let mut reached: Option<Arc<dyn Transport>> = None;
        let sync = match self.owner_link(workspace_id) {
            Ok(sync) => sync,
            Err(_) if !self.owner.contains_workspace(workspace_id) => {
                match self.reach(Purpose::Records).await {
                    Ok(link) => reached = Some(Arc::new(link) as Arc<dyn Transport>),
                    Err(error) if stops_session(&error) => return Err(error),
                    Err(_) => {}
                }
                self.take_in(workspace_id).await?;
                self.owner_link(workspace_id)
                    .map_err(LinkError::Unavailable)?
            }
            Err(error) => return Err(LinkError::Unavailable(error)),
        };
        let transport = match reached {
            Some(transport) => transport,
            None => Arc::new(self.reach(Purpose::Records).await?) as Arc<dyn Transport>,
        };
        let dialed = sync
            .dial_over(
                Arc::clone(&transport),
                self.config.server_cert.device_public_key,
            )
            .await
            .map_err(dialed_refusal)?;
        let reading = sync.reader();
        let answers = sync.answers();
        let running = sync.clone();
        let ended = self.commands.clone();
        n0_future::task::spawn(async move {
            let why = dialed.run(&running).await.err();
            if let Some(commands) = ended.upgrade() {
                let _ = commands.send(Command::LinkEnded(workspace_id, why));
            }
        });
        self.watch_link(workspace_id, reading, answers);
        self.links.insert(
            workspace_id,
            WorkspaceLink {
                sync,
                transport: Some(transport),
            },
        );
        Ok(())
    }

    /// Hold `workspace_id` here, as a member of it, before its link opens: a session told to
    /// join a workspace it does not hold yet asks its host's entry to let this device in, as the
    /// entry answers every device of a person the workspace has in it, and takes in the
    /// membership the host that answered its address admits it with. The membership is proved
    /// over the host's carrier: its join service on iroh, or the join path of its WebTransport
    /// listener for a page, which has no iroh endpoint of its own.
    ///
    /// # Errors
    ///
    /// The host refused the device or answered nothing, its answer does not read, or the
    /// membership it answered does not hold here.
    async fn take_in(&mut self, workspace_id: WorkspaceId) -> Result<(), LinkError> {
        let (served, hint) = self.entry_hint(workspace_id).await?;
        // The member list this device holds since it entered: the host sends the proof only what
        // it lacks.
        let held = self
            .entered_lists
            .lock_recover()
            .remove(&workspace_id)
            .unwrap_or_default();
        let dialer = self.dial.dialer(&self.config, self.signer.as_ref()).await?;
        let bootstrap = match dialer.server().carrier() {
            tilo_server_client::Carrier::WebTransport => {
                let link = dialer.link(Purpose::Join).await?;
                link.prove_member(
                    &self.config.cert,
                    self.signer.as_ref(),
                    &self.config.server_cert,
                )
                .await?;
                let request_id: [u8; 32] = rand::random();
                tilo_peer_state::membership::prove(
                    self.config.cert.device_public_key,
                    |request| async { ask_join(&link, request).await.map_err(Into::into) },
                    request_id,
                    workspace_id,
                    &self.config.cert,
                    self.signer.as_ref(),
                    (&[], &held),
                )
                .await
                .map(|(bootstrap, _)| bootstrap)
            }
            #[cfg(not(target_arch = "wasm32"))]
            tilo_server_client::Carrier::Direct | tilo_server_client::Carrier::Relay => {
                tilo_peer_state::owner::enroll::prove_membership(
                    &tilo_peer_state::join_transport::WorkspaceJoinClient::new(
                        dialer.endpoint().await?,
                    ),
                    &served.endpoint_addr,
                    workspace_id,
                    &self.config.cert,
                    self.signer.as_ref(),
                    (&[], &held),
                )
                .await
                .map(|(bootstrap, _)| bootstrap)
            }
            #[cfg(target_arch = "wasm32")]
            tilo_server_client::Carrier::Direct | tilo_server_client::Carrier::Relay => {
                let _ = served;
                Err(tilo_workspace_join::JoinError::device(
                    "a page proves its membership only on its host's WebTransport listener",
                ))
            }
        }
        .map_err(|error| LinkError::Unavailable(error.to_string()))?;
        self.owner
            .install_member(
                workspace_id,
                &bootstrap,
                hint,
                &self.config.cert,
                tilo_clock::wall(),
            )
            .map_err(LinkError::Unavailable)?;
        Ok(())
    }

    /// What the entry answers for `workspace_id`: the workspace's host address, and the hint the
    /// entry admits this device with.
    ///
    /// # Errors
    ///
    /// The host refused the device or answered nothing, or its answer does not read.
    async fn entry_hint(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<
        (
            tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1,
            tilo_workspace_join::TransportHint,
        ),
        LinkError,
    > {
        let entering = tilo_server_protocol::entering::Entering {
            workspace: workspace_id.to_string(),
            name: self.config.cert.device_label.clone(),
            request_id: rand::random(),
            through: tilo_server_protocol::entering::Through::Entry,
            admission: Vec::new(),
        };
        let store = self.own_store();
        let (answered, list) = Box::pin(ask_entry(
            (self.actions.as_ref(), store.clone()),
            &self.list_from(),
            Arc::clone(&self.signer),
            self.config.cert.clone(),
            self.config.server_cert.device_public_key,
            &entering,
        ))
        .await
        .map_err(|failure| LinkError::Unavailable(failure.message))?;
        entry_list::keep_entered(
            (store.as_ref(), &self.entered_lists),
            &entering.workspace,
            list,
        );
        let host = match answered {
            tilo_server_protocol::entering::Entered::Admitted {
                host: Some(host), ..
            } => host,
            // The entry said why the workspace does not have this device: asking again with the
            // same certificate answers the same. Both are kept in the host's own words, which are
            // what a person reads and what the session last answered for the workspace; a
            // workspace that refused the device the entry let in keeps its code too, which the
            // session stops on.
            tilo_server_protocol::entering::Entered::Refused(refusal) => {
                use tilo_server_protocol::entering::EnterRefusal;
                return Err(match &refusal {
                    EnterRefusal::Entry { .. } => LinkError::Refused(refusal.reason().to_owned()),
                    EnterRefusal::Workspace(reason) => {
                        LinkError::RefusedTyped(NOT_ADMITTED.0, reason.clone())
                    }
                });
            }
            // An admission with no address is a host that keeps no signed address for the
            // workspace: there is nowhere to take it in from.
            tilo_server_protocol::entering::Entered::Admitted { host: None, .. } => {
                return Err(LinkError::Unavailable(
                    "the host keeps no address for the workspace".into(),
                ));
            }
            // The entry asks again with the admission this device signed: a host that asks for
            // one once more did not take it.
            tilo_server_protocol::entering::Entered::Sign { .. } => {
                return Err(LinkError::Refused(
                    "the host did not take the admission this device signed".into(),
                ));
            }
        };
        let hint: tilo_workspace_join::TransportHint =
            postcard::from_bytes(&host).map_err(|error| {
                LinkError::Malformed(format!(
                    "the host's address for the workspace does not read: {error}"
                ))
            })?;
        if hint.host.device_public_key != self.config.server_cert.device_public_key {
            return Err(LinkError::ServerChanged);
        }
        let served =
            tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1::from_transport_hint(
                &hint,
            )
            .map_err(|error| LinkError::Malformed(error.to_string()))?;
        Ok((served, hint))
    }

    /// The device's replica of `workspace_id`, as the link that owns it syncs it, taking its
    /// records only as this page opens them.
    fn owner_link(&self, workspace_id: WorkspaceId) -> Result<DirectSync, String> {
        let replica = self.owner.replica(workspace_id)?;
        DirectSync::over(replica, Arc::clone(&self.signer))
            .owning(self.owner.clone(), workspace_id)
            .map(|sync| sync.when_opened())
    }

    /// Have this session's queue take every frame and answer `workspace_id`'s link brings.
    fn watch_link(
        &self,
        workspace_id: WorkspaceId,
        mut reading: direct::Reader,
        mut answers: tokio::sync::broadcast::Receiver<Answered>,
    ) {
        self.reports.change(|status| {
            status.unlinked.remove(&workspace_id);
        });
        let commands = self.commands.clone();
        n0_future::task::spawn(async move {
            while let Some(heard) = reading.recv().await {
                let Some(sender) = commands.upgrade() else {
                    return;
                };
                if sender
                    .send(Command::Heard(workspace_id, Box::new(heard)))
                    .is_err()
                {
                    return;
                }
            }
        });
        let commands = self.commands.clone();
        n0_future::task::spawn(async move {
            loop {
                match answers.recv().await {
                    Ok(answered) => {
                        let Some(sender) = commands.upgrade() else {
                            return;
                        };
                        if sender
                            .send(Command::Answered(workspace_id, answered))
                            .is_err()
                        {
                            return;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                }
            }
        });
    }

    /// `workspace_id`'s link listens: whatever this device writes reaches it from now on.
    fn link_up(&mut self, workspace_id: WorkspaceId) {
        self.emptied = false;
        if self.refused_workspaces.remove(&workspace_id) {
            // Admitted at last: the refusal this device read is no longer true of it.
            self.reports.change(|status| {
                status
                    .failures
                    .retain(|failure| failure.code != NOT_ADMITTED.0);
            });
        }
        // An ask for content the workspace's link was not yet up to carry goes on it now: a
        // page that asks as it joins loses nothing to the order its link opens in.
        if let Some(held) = self.wants_held.remove(&workspace_id)
            && let Some(link) = self.links.get(&workspace_id)
        {
            for request in held {
                if let Ok(message) = neighbour_wire::NeighbourMsg::decode(&request) {
                    let _ = link.sync.send(message);
                }
            }
        }
        // A removal this device's person made is said again on each link as it opens: one issued
        // before the workspace's link was up is not lost to the order its links dial in.
        if !self.config.revocations.is_empty()
            && let Some(link) = self.links.get(&workspace_id)
        {
            let _ = link
                .sync
                .send(identity_hello(&self.config.cert, &self.config.revocations));
        }
        if self.joined(workspace_id) {
            self.reports.change(|status| {
                status.workspaces.insert(workspace_id, true);
            });
        }
        self.sent
            .retain(|(workspace, _), _| *workspace != workspace_id);
        if let Ok(peer) =
            iroh_base::EndpointId::from_bytes(&self.config.server_cert.device_public_key)
        {
            self.reports.emit(&crate::Event::HostReady {
                ws: workspace_id,
                peer,
                documents_when_opened: true,
            });
        }
        self.begun.insert(workspace_id);
        self.live_sessions_due.insert(workspace_id);
        self.reopen_records(workspace_id);
        self.outbound_due = true;
        self.follow_governance(workspace_id);
        self.check_admission();
    }

    /// Whether `workspace_id` is one this session joined, and so waits to be admitted to: the
    /// person's own workspace is read where its host holds it, beside them.
    fn joined(&self, workspace_id: WorkspaceId) -> bool {
        self.workspaces.contains(&workspace_id)
    }

    /// Let go of every link, the actions link too: the next connection dials them again. An
    /// actions link kept across it could be one a host that never answers holds open for good.
    fn drop_links(&mut self, reason: &str) {
        if let Some(link) = self.actions.take() {
            link.close(reason);
        }
        for (_, link) in std::mem::take(&mut self.links) {
            if let Some(transport) = link.transport {
                transport.close(0, reason.as_bytes());
            }
        }
        self.sent.clear();
        self.dialing.clear();
        self.begun.clear();
        self.reports.change(|status| {
            for ready in status.workspaces.values_mut() {
                *ready = false;
            }
        });
    }

    async fn closed(mut self) {
        self.drop_links("the session ended");
        self.dial.shutdown().await;
        self.reports.set_fetch_proxy(None);
        self.reports.change(|status| {
            status.phase = TransportPhase::Closed;
            status.authenticated = false;
        });
    }

    /// Serve commands offline until a reconnect (`true`) or close (`false`).
    async fn wait_for_reconnect(
        &mut self,
        commands: &mut mpsc::UnboundedReceiver<Command>,
    ) -> bool {
        loop {
            match commands.recv().await {
                None | Some(Command::Client(Cmd::Stop)) => return false,
                Some(Command::Client(Cmd::Reconnect | Cmd::Refresh)) => return true,
                Some(command) => self.apply_offline(command).await,
            }
        }
    }

    /// Relay through the person's relays too while the server is unreachable: rested by any dial
    /// that reaches it.
    fn server_reachable(&self, reachable: bool) {
        let fallback = self.dial.server_reachable(reachable);
        if self
            .reports
            .read(|status| status.fallback_relays != fallback)
        {
            self.reports
                .change(|status| status.fallback_relays = fallback);
        }
    }

    /// The session is up: connected, its link failures cleared. Each workspace's readiness is its
    /// link's to say, and is set as the link comes up ([`Self::link_up`]): the dialled links of
    /// this connection are up already when this runs, so none is reported waiting here. A link
    /// that is dropped or ends clears its workspace's readiness ([`Self::drop_links`],
    /// [`Self::link_ended`]).
    fn connected(&self) {
        self.reports.change(|status| {
            status.phase = TransportPhase::Connected;
            status.connections = status.connections.wrapping_add(1);
            status.authenticated = true;
            status.attempt = 0;
            status.last_contact_at_ms = Some(tilo_clock::unix_now_ms());
            status.failures.retain(|failure| {
                !failure.code.starts_with("transport") && !failure.code.starts_with("certificate")
            });
        });
    }

    fn note_contact(&self) {
        self.reports.note_contact(tilo_clock::unix_now_ms());
    }

    /// Report `admission-timeout` once the workspaces dialled at
    /// `admission_since` are still not admitted, and clear it once they are.
    fn check_admission(&mut self) {
        let status = self.reports.status();
        match admission_state(&status, self.admission_since, tilo_clock::unix_now_ms()) {
            Admission::Admitted => {
                self.admission_since = None;
                if status
                    .failures
                    .iter()
                    .any(|failure| failure.kind == FailureKind::Admission)
                {
                    self.clear_admission_failure();
                }
            }
            Admission::Waiting => {}
            Admission::Overdue => {
                self.admission_since = None;
                self.fail_on(
                    FailureKind::Admission,
                    "admission-timeout",
                    "Shared state is still catching up. Refresh it to ask the host again.",
                );
            }
        }
    }

    fn clear_admission_failure(&self) {
        self.reports.change(|status| {
            status
                .failures
                .retain(|failure| failure.kind != FailureKind::Admission);
        });
    }

    /// Wait out this attempt's backoff, serving what the person asks offline.
    /// `false` when they closed the session instead.
    async fn wait_offline(
        &mut self,
        attempt: u32,
        commands: &mut mpsc::UnboundedReceiver<Command>,
    ) -> bool {
        let due = tilo_clock::now()
            .checked_add(self.offline(attempt))
            .unwrap_or_else(tilo_clock::now);
        #[allow(
            clippy::useless_conversion,
            reason = "on the page the clock and the timer are one type; on the host the timer's \
                      instant wraps the clock's"
        )]
        let sleep = n0_future::time::sleep_until(due.into());
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                biased;
                command = commands.recv() => match command {
                    None | Some(Command::Client(Cmd::Stop)) => return false,
                    Some(Command::Client(Cmd::Reconnect | Cmd::Retry | Cmd::Refresh)) => {
                        return true;
                    }
                    Some(command) => self.apply_offline(command).await,
                },
                () = &mut sleep => return true,
            }
        }
    }

    /// The session is offline after its `attempt`th failed one in a row: how long it waits
    /// before the next, which its status says.
    fn offline(&self, attempt: u32) -> Duration {
        let base = MAX_BACKOFF.min(Duration::from_millis(
            250u64.saturating_mul(1u64 << attempt.min(7)),
        ));
        let delay = MAX_BACKOFF.min(base.mul_f64(0.75 + 0.5 * rand::random::<f64>()));
        let delay_ms = u64::try_from(delay.as_millis()).unwrap_or(u64::MAX);
        tracing::info!(
            attempt,
            wait_ms = delay_ms,
            "the session dials its server again after a wait"
        );
        self.reports.change(|status| {
            status.phase = TransportPhase::Offline;
            status.authenticated = false;
            status.attempt = attempt;
            status.next_attempt_at_ms = Some(tilo_clock::unix_now_ms().saturating_add(delay_ms));
        });
        delay
    }

    /// The session stops, failed with `code` and `message`, until the page
    /// asks it to connect again (`true`) or closes it (`false`).
    async fn stop_until_asked(
        &mut self,
        code: &'static str,
        message: String,
        commands: &mut mpsc::UnboundedReceiver<Command>,
    ) -> bool {
        self.stop(code, message);
        self.wait_for_reconnect(commands).await
    }

    /// Stop the session with `code`, in the words its page shows: its links end and its phase
    /// says failed, until the person asks for a connection again.
    fn stop(&mut self, code: &'static str, message: String) {
        self.fail(code, message);
        self.reports.change(|status| {
            status.phase = TransportPhase::Failed;
            status.authenticated = false;
        });
        self.drop_links("the session stopped");
    }

    /// Whether a session the host left holding nothing goes on: it stays
    /// failed until the person asks for a connection again.
    async fn asked_again(&mut self, commands: &mut mpsc::UnboundedReceiver<Command>) -> bool {
        self.stop_until_asked(
            WORKSPACE_DELETED.0,
            WORKSPACE_DELETED.1.to_owned(),
            commands,
        )
        .await
    }

    /// What a failed dial of the session's workspaces comes to: a refusal the session stops
    /// with, or none, and the attempt count it leaves. A workspace whose host has not admitted
    /// this device fails that workspace's link alone; a host that turned the device away without
    /// a code of its own is said as no answer, never as one that did not admit the device.
    fn stop_reason(error: &LinkError, attempt: &mut u32) -> Option<(&'static str, String)> {
        match refusal(error) {
            Refusal::Final(code, message) => Some((code, message)),
            Refusal::Unexplained => {
                *attempt = attempt.saturating_add(1);
                (*attempt >= REFUSALS_BEFORE_FAILING).then(|| {
                    (
                        "host-unanswered",
                        "The device keeping this workspace did not answer.".to_owned(),
                    )
                })
            }
            Refusal::Reachability | Refusal::NotAdmitted => {
                *attempt = 0;
                None
            }
        }
    }

    /// Serve what the session owes, take commands and what the links bring, until it ends.
    async fn serve(&mut self, commands: &mut mpsc::UnboundedReceiver<Command>) -> Exit {
        let mut tick = n0_future::time::interval(CHANNEL_TICK);
        loop {
            if !self.settle_channels().await {
                return Exit::Lost("the workspace's channels stopped".into());
            }
            if !self.settle_owed().await {
                return Exit::Lost("this device's ownership cannot be read".into());
            }
            tokio::select! {
                biased;
                command = commands.recv() => {
                    let mut next = command;
                    let mut taken = 0_usize;
                    loop {
                        if let Some(exit) = self.take_command(next).await {
                            return exit;
                        }
                        taken = taken.saturating_add(1);
                        match (taken < MAX_TAKEN_AT_ONCE)
                            .then(|| n0_future::future::now_or_never(commands.recv()))
                            .flatten()
                        {
                            Some(command) => next = command,
                            None => break,
                        }
                    }
                }
                _ = tick.tick() => {
                    if let Some(exit) = self.retry_links().await {
                        return exit;
                    }
                    // The host reaches this device over its actions link: one it let go is
                    // dialled again on the tick, so the device stays reachable.
                    if self.actions.is_none() {
                        self.dial_actions().await;
                    }
                    self.check_admission();
                    self.ask_behind_again(tilo_clock::unix_now_ms());
                    self.live_sessions_due.extend(self.workspaces.iter().copied());
                }
            }
        }
    }

    /// Try again each workspace's link that is not up, and take up a member copy that came up
    /// after the session asked for it. Answers how the session ends, when a link's dial is
    /// refused for a reason asking again cannot change: the session stops with it, as it does
    /// when its server refuses the first dial.
    async fn retry_links(&mut self) -> Option<Exit> {
        for workspace_id in self.workspaces.clone() {
            if self.links.contains_key(&workspace_id) || self.dialing.contains(&workspace_id) {
                continue;
            }
            // The device service's copy is not linked yet, and the session is told when it is:
            // asking again before then reaches nothing.
            if self.waiting.contains(&workspace_id) {
                continue;
            }
            if let Err(error) = self.dial_link(workspace_id).await {
                if stops_session(&error) {
                    tracing::info!(
                        %workspace_id,
                        %error,
                        "a workspace's link is refused for good; the session stops"
                    );
                    return Some(Exit::Reconnect);
                }
                if matches!(refusal(&error), Refusal::NotAdmitted) {
                    self.refused_here(workspace_id);
                    continue;
                }
                // With no link up, a server that does not answer is lost: the session says it
                // is offline and dials it again as it waits.
                if self.links.is_empty() && matches!(refusal(&error), Refusal::Reachability) {
                    return Some(Exit::Lost(error.to_string()));
                }
                tracing::info!(%workspace_id, %error, "a workspace's link is not up yet");
            }
        }
        // A lent link the device service closed is no longer the session's to read.
        if self.lent.is_some() {
            let gone: Vec<WorkspaceId> = self
                .links
                .iter()
                .filter(|(workspace_id, link)| {
                    link.transport.is_none()
                        && self
                            .lent
                            .as_ref()
                            .is_some_and(|lent| lent.links.link(**workspace_id).is_none())
                })
                .map(|(workspace_id, _)| *workspace_id)
                .collect();
            for workspace_id in gone {
                self.links.remove(&workspace_id);
                self.reports.change(|status| {
                    status.workspaces.insert(workspace_id, false);
                    status.unlinked.insert(workspace_id);
                });
            }
        }
        None
    }

    /// Take one command while connected. Returns how the session ends, if it does.
    async fn take_command(&mut self, command: Option<Command>) -> Option<Exit> {
        match command {
            None | Some(Command::Client(Cmd::Stop)) => Some(Exit::Closed),
            Some(Command::Client(Cmd::Reconnect)) => Some(Exit::Reconnect),
            Some(Command::Client(Cmd::Refresh)) => {
                self.clear_admission_failure();
                for workspace_id in self.workspaces.clone() {
                    self.reopen_records(workspace_id);
                    if let Some(link) = self.links.get(&workspace_id) {
                        link.sync.ask_replay();
                    }
                }
                None
            }
            Some(Command::Client(Cmd::Retry)) => None,
            Some(command) => {
                self.apply(command).await;
                None
            }
        }
    }

    /// Apply one command while disconnected; what it publishes commits at once.
    async fn apply_offline(&mut self, command: Command) {
        self.apply(command).await;
        self.commit_held().await;
    }

    /// Apply one command. Returns `false` when the session can no longer serve.
    #[allow(
        clippy::too_many_lines,
        reason = "one arm per command, each handing off to its own method"
    )]
    async fn apply(&mut self, command: Command) -> bool {
        match command {
            Command::Client(Cmd::Join(workspace_id)) => {
                if self.join(workspace_id) {
                    self.dial_joined(workspace_id).await;
                }
                true
            }
            Command::Client(Cmd::JoinPlaced(workspace, name)) => {
                let Some(workspace_id) = WorkspaceId::parse(&workspace) else {
                    return true;
                };
                if self.workspaces.contains(&workspace_id) {
                    return true;
                }
                if places_workspaces(&self.config.cert, &self.config.server_cert) {
                    // A workspace of this device's person is the host's to place: its
                    // `workspace.administer` action creates it under `name` unless the host
                    // already has it, and admits this device as its owner. The session
                    // joins it once the host answers, whatever it answers; the workspace's
                    // admission decides.
                    if !self.placing.contains_key(&workspace_id) {
                        self.reports.change(|status| {
                            status.workspaces.entry(workspace_id).or_insert(false);
                        });
                        self.placing.insert(workspace_id, (workspace, name));
                    }
                    self.place(workspace_id).await;
                } else if self.join(workspace_id) {
                    self.dial_joined(workspace_id).await;
                }
                true
            }
            Command::Placed(workspace_id, refused) => {
                // An answer for a workspace no longer being placed is no one's to read.
                if self.placing.remove(&workspace_id).is_none() {
                    return true;
                }
                if let Some(refused) = refused {
                    self.reports.change(|status| {
                        status.refused.insert(
                            workspace_id,
                            format!("the host did not place the workspace: {refused}"),
                        );
                    });
                }
                if self.join(workspace_id) {
                    self.dial_joined(workspace_id).await;
                }
                true
            }
            Command::Client(Cmd::OpenDocumentAt(workspace_id, route)) => {
                self.open_resource(workspace_id, &route)
            }
            #[cfg(not(target_arch = "wasm32"))]
            Command::LiveSessionJoined(workspace_id, joined) => {
                self.live_session_joined(workspace_id, joined);
                true
            }
            #[cfg(target_arch = "wasm32")]
            Command::LiveSessionJoined(workspace_id) => {
                self.live_session_joined(workspace_id, live_session::arrived(workspace_id));
                true
            }
            Command::LiveSessionHeard(workspace_id) => {
                self.live_session_heard(workspace_id);
                true
            }
            Command::LiveSessionEnded(workspace_id) => {
                self.live_session_ended(workspace_id);
                true
            }
            Command::PresenceReaders => {
                self.hear_presence();
                true
            }
            Command::ActionsLinkEnded(epoch) => {
                if self.actions_epoch == epoch {
                    self.actions = None;
                }
                true
            }
            Command::ActionsRedial(answer) => {
                self.actions = None;
                self.dial_actions().await;
                let _ = answer.send(self.actions.clone());
                true
            }
            Command::Heard(workspace_id, heard) => {
                self.brought(workspace_id, *heard);
                true
            }
            Command::Answered(workspace_id, answered) => {
                self.acknowledge(workspace_id, answered);
                true
            }
            Command::LinkEnded(workspace_id, refusal) => {
                self.link_ended(workspace_id, refusal);
                true
            }
            Command::RecordOpened(workspace_id, channel, sent) => {
                self.record_opened(workspace_id, channel, sent);
                true
            }
            Command::Client(command @ (Cmd::Live(..) | Cmd::SealLive(..))) => {
                self.apply_live(command);
                true
            }
            Command::Client(Cmd::RemoteAction(workspace_id, to, frame)) => {
                self.remote_action(workspace_id, to, &frame).await;
                true
            }
            Command::Client(Cmd::WantContent(workspace_id, request)) => {
                self.want_content(workspace_id, &request);
                true
            }
            Command::Client(Cmd::KeepContent(workspace_id, kept)) => {
                self.kept.insert(workspace_id, kept);
                true
            }
            Command::Client(Cmd::InstallGroupKeys(route, _)) => {
                self.route_keys.insert(route.clone(), RouteKeys::Handed);
                self.new_keys.push(route);
                self.report_new_keys();
                true
            }
            Command::Client(Cmd::OpenRoute(route)) => {
                self.open_channel(&route);
                if let Ok(workspace_id) = route.workspace_id() {
                    self.open_record_once(workspace_id, &route);
                }
                self.opened_routes.insert(route);
                true
            }
            Command::Client(Cmd::Write(route)) => {
                if let Ok(workspace_id) = route.workspace_id() {
                    self.open_record_once(workspace_id, &route);
                }
                self.publish(&route);
                true
            }
            Command::Client(Cmd::Barrier(done)) => {
                self.barrier(done, Scope::Session, None);
                true
            }
            Command::Client(Cmd::BarrierOf(workspaces, done)) => {
                self.barrier(
                    done,
                    Scope::Workspaces(workspaces.into_iter().collect()),
                    None,
                );
                true
            }
            Command::Client(Cmd::BarrierFor(routes, done)) => {
                let routes: BTreeSet<DocumentRoute> = routes.into_iter().collect();
                self.barrier(done, Scope::Documents(routes.clone()), Some(routes));
                true
            }
            Command::Client(Cmd::KeptOf(workspaces, said)) => {
                let _ = said.send(self.keeps(&workspaces.into_iter().collect()));
                true
            }
            Command::Client(Cmd::Presence(workspace_id, frames)) => {
                self.publish_presence(workspace_id, frames);
                true
            }
            Command::Client(Cmd::CallAudio(workspace_id, frames)) => {
                self.publish_call_audio(workspace_id, frames);
                true
            }
            Command::Client(Cmd::AgentSession(label, done)) => {
                self.session_as_agent(label, done);
                true
            }
            Command::Client(Cmd::Enter(entering, done)) => {
                self.enter(entering, done);
                true
            }
            Command::Client(Cmd::CallPictures(workspace_id, pictures)) => {
                self.publish_call_pictures(workspace_id, pictures);
                true
            }
            Command::Client(Cmd::CallShowing(workspace_id, shown)) => {
                self.show_call_pictures(workspace_id, &shown);
                true
            }
            Command::Client(Cmd::ShowPages(workspace_id, shown)) => {
                self.show_pages(workspace_id, &shown);
                true
            }
            Command::Client(Cmd::CallPictureRestart(workspace_id, device, source)) => {
                self.restart_call_picture(workspace_id, device, source);
                true
            }
            Command::Client(Cmd::Administer(request, done)) => {
                self.administer(&request, done).await;
                true
            }
            Command::Client(Cmd::Revoke(entry)) => self.revoke(entry),
            Command::Client(Cmd::Share(workspace_id, said)) => {
                self.say_share(workspace_id, &said);
                true
            }
            // Handled by the caller's loop.
            Command::Client(Cmd::Reconnect | Cmd::Retry | Cmd::Refresh | Cmd::Stop) => true,
            // What only a desktop's own live session carries: nothing a server session says.
            Command::Client(_) => true,
        }
    }

    /// Say `said` on `workspace_id`'s live session's share track: what a viewer says to the device
    /// hosting a window, each object to the device it names alone. Input lands within its frame or
    /// not at all, so what is said while the live session is not open is dropped.
    fn say_share(&mut self, workspace_id: WorkspaceId, said: &[tilo_live::share::Said]) {
        let Some(joined) = self.live_sessions.joined_mut(workspace_id) else {
            return;
        };
        if let Err(error) = joined.live_session.say(said) {
            tracing::debug!(%error, "a shared window's word was not said");
        }
    }

    /// Take part in `workspace_id`'s link, now or as soon as it is dialled.
    /// Dial `workspace_id`'s link now, as the command that just joined it does: a host that
    /// refuses this device outright ends the session there with that reason, and a dial that
    /// only did not answer is the next connection's to try again.
    async fn dial_joined(&mut self, workspace_id: WorkspaceId) {
        let Err(error) = self.dial_link(workspace_id).await else {
            return;
        };
        match refusal(&error) {
            Refusal::Final(code, message) => self.stop(code, message),
            Refusal::NotAdmitted => self.refused_here(workspace_id),
            Refusal::Reachability | Refusal::Unexplained => {}
        }
    }

    /// `workspace_id`'s host refused this device as not admitted, though its entry let it in:
    /// the person reads why, and the workspace is remembered as refused until it is admitted.
    /// One workspace's refusal fails nothing beside its own link.
    fn refused_here(&mut self, workspace_id: WorkspaceId) {
        tracing::info!(
            %workspace_id,
            "a workspace's link refused this device; its governance is what is waited for"
        );
        self.refused_workspaces.insert(workspace_id);
        self.fail(NOT_ADMITTED.0, NOT_ADMITTED.1);
    }

    fn join(&mut self, workspace_id: WorkspaceId) -> bool {
        if self.workspaces.contains(&workspace_id) {
            return true;
        }
        self.workspaces.insert(workspace_id);
        self.live_sessions_due.insert(workspace_id);
        self.reports.change(|status| {
            status.workspaces.entry(workspace_id).or_insert(false);
        });
        self.begun.remove(&workspace_id);
        true
    }

    /// The session stops following `workspace_id`, for `why` (its owner deleted it, or took this
    /// person out), and says so for the page or layout to act on.
    fn left(&mut self, workspace_id: WorkspaceId, (code, message): (&'static str, &str)) {
        if let Some(link) = self.links.remove(&workspace_id)
            && let Some(transport) = link.transport
        {
            transport.close(0, message.as_bytes());
        }
        self.workspaces.remove(&workspace_id);
        self.wants_held.remove(&workspace_id);
        self.live_sessions_due.remove(&workspace_id);
        self.opened_records
            .retain(|(workspace, _), _| *workspace != workspace_id);
        self.fail(code, message);
        let nothing_left = self.workspaces.is_empty();
        self.emptied = nothing_left;
        self.reports.change(|status| {
            status.workspaces.remove(&workspace_id);
            status.serving.remove(&workspace_id);
            status.unlinked.remove(&workspace_id);
            status.refused.remove(&workspace_id);
            if nothing_left {
                status.phase = TransportPhase::Failed;
            }
        });
    }

    /// `workspace_id`'s link ended: a deleted workspace or a removed device stops the session
    /// there, anything else is dialled again on the tick.
    fn link_ended(
        &mut self,
        workspace_id: WorkspaceId,
        refusal: Option<tilo_server_protocol::refusal::Refusal>,
    ) {
        self.links.remove(&workspace_id);
        self.sent
            .retain(|(workspace, _), _| *workspace != workspace_id);
        if self.joined(workspace_id) {
            self.reports.change(|status| {
                status.workspaces.insert(workspace_id, false);
                status.unlinked.insert(workspace_id);
            });
        }
        match refusal {
            // A session keeps no copy of the workspace: whatever says it is deleted ends its link.
            Some(
                tilo_server_protocol::refusal::Refusal::WorkspaceDeleted
                | tilo_server_protocol::refusal::Refusal::Deleted(_),
            ) => {
                self.left(workspace_id, WORKSPACE_DELETED);
            }
            // The host ended the link with the root's entry that retires this device's key, or
            // with the removal alone: the device was removed, and asking the workspace again
            // changes nothing.
            Some(
                tilo_server_protocol::refusal::Refusal::Revoked(_)
                | tilo_server_protocol::refusal::Refusal::DeviceRevoked,
            ) => {
                self.stop(DEVICE_REVOKED, tilo_actions::remote::device_removed());
            }
            Some(tilo_server_protocol::refusal::Refusal::NotAMember(_)) => {
                self.left(workspace_id, NOT_ADMITTED);
            }
            Some(other) => {
                tracing::info!(%workspace_id, %other, "a workspace's link ended");
            }
            None => {}
        }
    }

    /// Ask the host to place the workspace this session was told to join ([`Cmd::JoinPlaced`]):
    /// it creates the workspace under the name given unless it has it already, and admits
    /// this device as its owner. The workspace joins when the host answers, whatever it
    /// answers, so a session with no actions link asks again on its next connection
    /// ([`Self::dial_all`]).
    async fn place(&mut self, workspace_id: WorkspaceId) {
        if self.actions.is_none() {
            self.dial_actions().await;
        }
        if self.actions.is_none() {
            return;
        }
        let Some((workspace, name)) = self.placing.get(&workspace_id).cloned() else {
            return;
        };
        let commands = self.commands.clone();
        let (placed, answer) = crate::answer();
        n0_future::task::spawn(async move {
            let refused = match answer.await {
                Ok(Ok(_)) => None,
                Ok(Err(refused)) => Some(refused),
                Err(_) => Some("the session ended before the host answered".to_owned()),
            };
            if let Some(commands) = commands.upgrade() {
                let _ = commands.send(Command::Placed(workspace_id, refused));
            }
        });
        self.administer(
            &tilo_server_protocol::workspaces::WorkspacesRequest::Place { workspace, name },
            placed,
        )
        .await;
    }

    /// Administration requests are the host's actions now, asked over the actions link.
    async fn administer(
        &mut self,
        request: &tilo_server_protocol::workspaces::WorkspacesRequest,
        done: WorkspacesCompletion,
    ) {
        use tilo_actions::remote::{ReceiptStatus, RemoteActionFrame, RemoteActionMessage};
        if self.actions.is_none() {
            self.dial_actions().await;
        }
        let Some(link) = self.actions.clone() else {
            let _ = done.send(Err(tilo_session_actions::NOT_CONNECTED.into()));
            return;
        };
        let signer = Arc::clone(&self.signer);
        let cert = self.config.cert.clone();
        let host = self.config.server_cert.device_public_key;
        let commands = self.commands.clone();
        let request = request.clone();
        n0_future::task::spawn(async move {
            let answer = async {
                let mut invoke = tilo_server_protocol::workspaces::administer_invoke(
                    &request,
                    tilo_actions::InvocationId::new(),
                )
                .map_err(|error| format!("the request does not encode: {error}"))?;
                // No workspace's roster names the device here, so the host reads who asks from
                // the invocation this device signs.
                invoke.signed = Some(Box::new(
                    tilo_server_protocol::invocation::sign_invocation(
                        "",
                        &invoke,
                        &cert,
                        signer.as_ref(),
                        tilo_clock::unix_now_ns(),
                    )
                    .await
                    .map_err(|error| format!("this device could not sign the request: {error}"))?,
                ));
                let mut asked = ask_signing(
                    &link,
                    (&cert, Arc::clone(&signer)),
                    "",
                    host,
                    RemoteActionMessage::Invoke(invoke.clone()),
                )
                .await;
                // The link the host closed under the ask: dial another and ask it there.
                if asked.as_ref().err().is_some_and(link_failed)
                    && let Some(fresh) = dialed_again(&commands).await
                {
                    asked = ask_signing(
                        &fresh,
                        (&cert, signer),
                        "",
                        host,
                        RemoteActionMessage::Invoke(invoke),
                    )
                    .await;
                }
                let frame = asked.map_err(|refusal| refusal.to_string())?;
                let message = RemoteActionFrame::decode(&frame)
                    .map_err(|error| format!("the host's answer does not decode: {error}"))?
                    .message;
                let RemoteActionMessage::Receipt(receipt) = message else {
                    return Err("the host answered no receipt".to_owned());
                };
                match receipt.status {
                    ReceiptStatus::Completed { output } => {
                        tilo_server_protocol::workspaces::administered_reply(
                            &output.value.unwrap_or_default(),
                        )
                    }
                    ReceiptStatus::Rejected { error } => Err(error.own_words()),
                    ReceiptStatus::Failed { error } => Err(error.message),
                    ReceiptStatus::Cancelled { message } => {
                        Err(message.unwrap_or_else(|| "the host gave the request up".into()))
                    }
                    ReceiptStatus::Accepted => Err("the host did not answer the request".into()),
                }
            }
            .await;
            let _ = done.send(answer);
        });
    }

    /// The session ended with requests the host never answered: each is answered here.
    fn requests_lost(&mut self) {
        for (_, done) in std::mem::take(&mut self.workspaces_pending) {
            let _ = done.send(Err("the session ended before the host answered".into()));
        }
        for (_, done) in std::mem::take(&mut self.agent_sessions_pending) {
            let _ = done.send(Err("the session ended before the host answered".into()));
        }
    }

    /// Announce a revocation this device's person's root signed to every workspace this session
    /// holds, by saying this device's identity again on each link.
    fn revoke(&mut self, entry: tilo_user_identity::RevocationEntry) -> bool {
        if entry.user_public_key != self.config.cert.user_public_key {
            return true;
        }
        let Ok(changed) = self.config.revocations.insert(entry) else {
            return true;
        };
        if !changed {
            return true;
        }
        for link in self.links.values() {
            let _ = link
                .sync
                .send(identity_hello(&self.config.cert, &self.config.revocations));
        }
        true
    }

    /// The session took in what `heard` brought: a record's write, a channel's governance, or
    /// what its workspace made of either.
    fn brought(&mut self, workspace_id: WorkspaceId, heard: direct::Heard) {
        self.note_contact();
        let direct::Heard {
            author,
            message,
            landed,
            fresh,
            report,
            ..
        } = heard;
        // Channel governance and access requests are the key service's to settle, as a link
        // hands them to a device's own.
        if matches!(
            message,
            neighbour_wire::NeighbourMsg::MlsGovernance { .. }
                | neighbour_wire::NeighbourMsg::MlsAccessRequest { .. }
        ) {
            if let Some(inbound) = key_group::InboundGovernance::from_message(message)
                && let Some(governance) = &self.governance
            {
                governance.inbound.lock_recover().push(inbound);
                self.pump_channels(false);
            }
            return;
        }
        // Content a workspace's records reference: an ask this device answers from what it
        // keeps, an app surface this page asked for, or a piece for its readers.
        if matches!(
            message,
            neighbour_wire::NeighbourMsg::DocumentContentWants { .. }
                | neighbour_wire::NeighbourMsg::DocumentContentPieces { .. }
                | neighbour_wire::NeighbourMsg::DocumentContentLacks { .. }
                | neighbour_wire::NeighbourMsg::DocumentContentRefused { .. }
                | neighbour_wire::NeighbourMsg::DocumentContentKept { .. }
                | neighbour_wire::NeighbourMsg::DocumentContentKeptMany { .. }
        ) {
            self.content_arrived(workspace_id, author, &message);
            return;
        }
        let changed = matches!(&report, Ok(report) if report.changed);
        // What a record's write named, for its readers and its outcome.
        if let Some(route) = tilo_peer_state::document_frame::route_of_message(&message) {
            // A record only some members read is sealed to that set's group, which the write
            // names: this is where a device that did not make it learns that group.
            self.note_readers(&route, &message);
            let surface = match &message {
                neighbour_wire::NeighbourMsg::AppDocument { envelope, .. }
                    if envelope.kind == collab_types::OpKind::Change =>
                {
                    envelope.surface
                }
                _ => None,
            };
            let compaction = matches!(
                &message,
                neighbour_wire::NeighbourMsg::AppDocument { envelope, .. }
                    if envelope.kind == collab_types::OpKind::Compaction
            );
            match report {
                Ok(report) => {
                    let took = landed && tilo_peer_state::owner::took_in(&report, true);
                    if compaction && took {
                        self.caught_up(&route);
                    }
                    if took {
                        self.held_inbound.remove(&route);
                        self.landed(&route, Some(author));
                    }
                    if let tilo_peer_state::InputDisposition::RetryLater(waiting) = report.primary()
                    {
                        self.held(&route, waiting, surface, report.lacks_history);
                    }
                    if report.replay_wanted {
                        self.replays.insert(route.clone());
                        self.ask_replay(&route);
                    }
                    self.follow_report(&route.cluster_id, &report);
                }
                Err(error) => {
                    if error.is_device_failure() {
                        tracing::warn!(%error, "this computer could not decide a workspace write");
                        return;
                    }
                    let why = error.to_string();
                    if compaction {
                        self.fell_behind(&route, &why, tilo_clock::unix_now_ms(), true);
                    }
                    self.refused = (self.refused.0.saturating_add(1), why);
                }
            }
            if fresh && !landed {
                // A frame this device already held: nothing changed for its readers.
                tracing::debug!(app = %route.app_id, record = %route.document, "a write this device held");
            }
            return;
        }
        // Anything else a link brings that names no record (a workspace document's frames, an
        // identity) is the replica's, already decided. A governance frame can decide a write it
        // held for it all the same: that write's readers hear it here, as they hear one a
        // document frame released.
        if let Some(workspace_id) = self.workspace_of(&message) {
            if let Ok(report) = &report
                && !report.released().is_empty()
            {
                self.follow_report(&workspace_id.to_string(), report);
            }
            if changed {
                self.follow_governance(workspace_id);
            }
        }
    }

    /// `message`, a write of `route`, names the reader set its record is sealed to: register
    /// that set's group here, so this device can ask it for the keys the record needs. A
    /// document's id carries the set's digest alone, so a device that did not write the record
    /// could not name the group at all, and the record waited on its keys for good.
    fn note_readers(&self, route: &DocumentRoute, message: &neighbour_wire::NeighbourMsg) {
        let neighbour_wire::NeighbourMsg::AppDocument {
            readers: Some(readers),
            ..
        } = message
        else {
            return;
        };
        if let Ok(workspace) = route.workspace_id() {
            self.workspace_keys.reader_group(workspace, readers);
        }
    }

    /// The workspace a governance frame names, where it names one.
    fn workspace_of(&self, message: &neighbour_wire::NeighbourMsg) -> Option<WorkspaceId> {
        // The workspace document's own changes name their workspace: a member admitting itself,
        // a call's rule, any governance change the host passes on.
        if let neighbour_wire::NeighbourMsg::SyncResp { workspace, .. } = message {
            return WorkspaceId::parse(workspace);
        }
        message
            .governance_workspace()
            .and_then(WorkspaceId::parse)
            .or_else(|| {
                // A workspace document's frame names its workspace in the channel it writes.
                let (channel, _) = neighbour_wire::retention(message, false)?;
                self.opened_records
                    .iter()
                    .find(|(_, route)| {
                        neighbour_wire::app_document_group(&route.app_id, &route.document)
                            == channel
                    })
                    .map(|((workspace, _), _)| *workspace)
            })
    }

    /// The host answered one of this device's writes on `workspace_id`'s link: retire it.
    fn acknowledge(&mut self, workspace_id: WorkspaceId, answered: Answered) {
        self.note_contact();
        let Some((id, frame, written)) = self.outgoing_named(workspace_id, answered.write) else {
            return;
        };
        let outcome = match answered.kept {
            Answer::Durable => Ok(answered.seq),
            // The workspace's own words for a write it refuses: what its author
            // waits with, so a refused write is never answered saved.
            Answer::Refused { reason } => {
                Err(tilo_server_protocol::refusal::Refusal::Other(reason))
            }
        };
        let withdrawn = match (&outcome, written) {
            (Err(reason), Some((route, changes))) => Some(crate::Event::Refused {
                route,
                changes,
                refusal: reason.clone(),
            }),
            _ => None,
        };
        self.answered.push(AnsweredWrite {
            workspace: workspace_id,
            id,
            frame,
            outcome,
            withdrawn,
        });
    }

    /// This device's own frame of `workspace_id` that hashes to `write`, with what it was
    /// written to and the changes it carries.
    ///
    /// A write in flight is found by its name; only an answer to one sent on an earlier link
    /// reads the whole record.
    fn outgoing_named(&self, workspace_id: WorkspaceId, write: [u8; 32]) -> NamedOutgoing {
        if let Some(bytes) = self.sent.get(&(workspace_id, write)) {
            return Some((write, bytes.clone(), written_to(bytes)));
        }
        self.ownership(workspace_id)
            .into_iter()
            .find(|(id, ..)| *id == write)
            .map(|(id, bytes, ..)| {
                let written = written_to(&bytes);
                (id, bytes, written)
            })
    }

    /// A record this page opened was answered by its workspace: its frames are in the replica
    /// already, so its readers hear it opened.
    fn record_opened(&mut self, workspace_id: WorkspaceId, channel: [u8; 32], sent: bool) {
        self.answered_behind(workspace_id, channel);
        let Some(route) = self.opened_records.get(&(workspace_id, channel)).cloned() else {
            return;
        };
        let holds = self
            .engine
            .owner()
            .with_current(workspace_id, |view| {
                Ok(view.peer().holds_document(&route.app_id, &route.document))
            })
            .unwrap_or(false);
        self.reports.emit(&crate::Event::DocumentOpened {
            ws: workspace_id,
            channel,
            route: Some(route),
            answer: tilo_server_protocol::DocumentAnswer::Sent {
                frames: u32::from(sent && holds),
            },
        });
    }

    /// Open the on-demand record `route` of `workspace_id`, and ask for its keys at the same
    /// time.
    fn open_resource(&mut self, workspace_id: WorkspaceId, route: &DocumentRoute) -> bool {
        let channel = neighbour_wire::app_document_group(&route.app_id, &route.document);
        if !matches!(
            neighbour_wire::document_sync(&route.document),
            neighbour_wire::DocumentSync::ChainHead { .. }
        ) {
            self.open_channel(route);
        }
        self.opened_records
            .insert((workspace_id, channel), route.clone());
        self.open_record(workspace_id, channel);
        true
    }

    /// Open `route` as a record unless this session opened it already; the shared desktop is
    /// replayed to every device and is never asked for.
    fn open_record_once(&mut self, workspace_id: WorkspaceId, route: &DocumentRoute) {
        let channel = neighbour_wire::app_document_group(&route.app_id, &route.document);
        if self.opened_records.contains_key(&(workspace_id, channel))
            || (route.app_id == tilo_desktop_model::ownership::DESKTOP_APP
                && route.document == tilo_desktop_model::ownership::DESKTOP_DOCUMENT)
        {
            return;
        }
        self.open_resource(workspace_id, route);
    }

    /// Ask `workspace_id`'s link for the record on `channel`, off the session's loop: what its
    /// host keeps of it reaches this device, and its answer says so.
    fn open_record(&self, workspace_id: WorkspaceId, channel: [u8; 32]) {
        let Some(link) = self.links.get(&workspace_id) else {
            return;
        };
        let sync = link.sync.clone();
        let commands = self.commands.clone();
        n0_future::task::spawn(async move {
            let sent = sync.open_record(channel).await.is_ok();
            if let Some(commands) = commands.upgrade() {
                let _ = commands.send(Command::RecordOpened(workspace_id, channel, sent));
            }
        });
    }

    /// Open every record this session opened again on a new link.
    fn reopen_records(&self, workspace_id: WorkspaceId) {
        let channels: Vec<[u8; 32]> = self
            .opened_records
            .keys()
            .filter(|(workspace, _)| *workspace == workspace_id)
            .map(|(_, channel)| *channel)
            .collect();
        for channel in channels {
            self.open_record(workspace_id, channel);
        }
    }

    /// Ask the link of `route`'s workspace to read its history again.
    fn ask_replay(&self, route: &DocumentRoute) {
        if let Ok(workspace_id) = route.workspace_id()
            && let Some(link) = self.links.get(&workspace_id)
        {
            link.sync.ask_replay();
        }
    }

    /// Take the channel changes' work: await what the device's ownership signs, install new
    /// keys, open what waited for them, and seal and commit what was held.
    async fn settle_channels(&mut self) -> bool {
        self.retire_answered();
        if self.workspace_keys.signing() {
            self.workspace_keys.signatures().await;
            self.pump_channels(false);
        }
        loop {
            for route in std::mem::take(&mut self.new_keys) {
                if let Ok(workspace_id) = route.workspace_id() {
                    self.live_sessions_due.insert(workspace_id);
                    self.verdicts_due.insert(workspace_id);
                }
                self.release_live(&route);
                if !self.opens_as_before.remove(&route) {
                    self.landed(&route, None);
                }
                if self.behind.contains_key(&route) {
                    self.replays.insert(route.clone());
                    self.ask_replay(&route);
                }
                self.outbound_due |= self.held.lock().contains_key(&route);
            }
            self.commit_held().await;
            if self.new_keys.is_empty() {
                break;
            }
        }
        self.persist_keys(false);
        self.report_keys();
        true
    }

    /// What this session owes its host before waiting for the next event: its live sessions,
    /// the app surfaces it asks for, and its ownership.
    async fn settle_owed(&mut self) -> bool {
        self.settle_live_sessions();
        self.ask_surfaces();
        if std::mem::take(&mut self.latched.surface_arrived) || !self.replays.is_empty() {
            self.replay_surfaced();
        }
        // What the host brought into a sealed record's history is this device's to fold, as its
        // own writes are before each of them.
        let now = crate::clock::system_time(tilo_clock::unix_now_ns());
        for workspace_id in std::mem::take(&mut self.verdicts_due) {
            if !self.engine.holds(workspace_id) {
                continue;
            }
            // Through the workspace's own open link, which sends the verdicts as they are kept;
            // without one, the link that opens next carries them. A lent session's link is the
            // device service's copy, which keeps no verdicts of this replica.
            let link = self
                .links
                .get(&workspace_id)
                .filter(|_| self.lent.is_none());
            let kept = match link {
                Some(link) => link.sync.keep_opened_verdicts(now).await,
                None => self
                    .engine
                    .owner()
                    .keep_opened_verdicts(workspace_id, self.signer.as_ref(), now)
                    .await
                    .map(drop),
            };
            if let Err(error) = kept {
                tracing::warn!(%error, "verdicts on sealed writes opened here stay unsaid");
            }
        }
        for workspace_id in self.workspaces.clone() {
            if !self.engine.holds(workspace_id) {
                continue;
            }
            match self
                .engine
                .owner()
                .compact_outgoing(workspace_id, self.signer.as_ref(), now)
                .await
            {
                Ok(0) => {}
                // A compacted history has room for the writes that waited for it.
                Ok(_) => {
                    self.outbound_due |= self
                        .kept_why
                        .values()
                        .any(|why| *why == crate::Waits::History);
                }
                Err(error) => tracing::warn!(%error, "sealed histories stay uncompacted"),
            }
        }
        for workspace_id in self.workspaces.clone() {
            self.send_ownership(workspace_id);
        }
        true
    }
}

/// Opens `owner`'s channels as a reader: their state sealed under `vault`, signed by its
/// ownership, and their readers its workspaces'.
fn open_keys(
    owner: &DeviceWorkspaces,
    state: &crate::membership_check::StoredKeys,
    vault: [u8; 32],
    signer: &Arc<dyn tilo_server_client::DeviceSigner>,
) -> key_group::WorkspaceKeys {
    let directory = || Box::new(OwnerDirectory::new(owner.to_owned(), true));
    key_group::WorkspaceKeys::open(
        key_group::KeysConfig {
            state: Arc::new(state.clone()),
            vault: key_group::VaultKey::new(vault),
            signer: Arc::clone(signer),
            role: key_group::KeyRole::Follower,
        },
        directory(),
    )
    .unwrap_or_else(|error| {
        // Holding no keys fails closed: nothing opens and nothing is sealed.
        // Said, so a session that reads no channel says why.
        tracing::error!(%error, "the channels' key state did not open; this session holds no keys");
        key_group::WorkspaceKeys::without_store(directory())
    })
}

/// The key service of a session beside its device's own that was handed none of the device's
/// ([`start_session_lent`]): it holds no keys and asks for none.
fn keyless_keys(owner: &DeviceWorkspaces) -> key_group::WorkspaceKeys {
    key_group::WorkspaceKeys::without_store(Box::new(OwnerDirectory::new(owner.to_owned(), true)))
}

/// Where the keys of a route this session opened stand: the engine holds them
/// ([`Task::keys_of`]).
enum RouteKeys {
    /// No keys yet.
    Waiting,
    /// The channels hold keys, as of the channel's change, at the epoch they seal with.
    Engine(u64, u64),
    /// A host device handed over the keys of a record whose group this device
    /// is not admitted to itself: the workspace's own keys for the record.
    Handed,
}

impl Task {
    /// The routes this session holds keys of.
    fn keyed_routes(&self) -> impl Iterator<Item = &DocumentRoute> {
        self.route_keys
            .iter()
            .filter(|(_, keys)| !matches!(keys, RouteKeys::Waiting))
            .map(|(route, _)| route)
    }

    /// The keys this device seals and opens `route`'s content with, as its engine holds them.
    fn keys_of(&self, route: &DocumentRoute) -> Option<key_group::ContentKeys> {
        here(self.engine.document_seal_keys(route))
    }

    fn keys_for_ciphertext(
        &self,
        route: &DocumentRoute,
        metadata: collab_types::EncryptionMetadata,
    ) -> Option<key_group::ContentKeys> {
        let workspace = route.workspace_id().ok()?;
        let readers = self
            .engine
            .named_document_readers(workspace, &route.document)
            .ok()?;
        let readers = readers.as_deref().unwrap_or(collab_types::EVERY_MEMBER);
        let original = collab_types::reader_group(workspace, readers)?;
        let group = metadata.key_group(original);
        let keys = self.engine.document_content_keys(route, group).ok()?;
        match keys {
            crate::engine::SealKeys::Here(keys) => Some(keys),
            _ => None,
        }
    }

    fn with_workspace<T>(
        &self,
        workspace_id: WorkspaceId,
        read: impl FnOnce(&NativeCommittedView) -> Result<T, String>,
    ) -> Option<Result<T, String>> {
        self.engine
            .holds(workspace_id)
            .then(|| self.engine.owner().with_current(workspace_id, read))
    }
}

/// The keys `sealing` names, when they are here.
fn here(sealing: Result<crate::engine::SealKeys, String>) -> Option<key_group::ContentKeys> {
    match sealing {
        Ok(crate::engine::SealKeys::Here(keys)) => Some(keys),
        _ => None,
    }
}

/// This device's certificate for a workspace's other members, and the revocations its person's
/// root signed, as a message its links carry.
fn identity_hello(cert: &DeviceCert, revocations: &RevocationList) -> neighbour_wire::NeighbourMsg {
    let mut entries: Vec<tilo_user_identity::RevocationEntry> =
        revocations.iter().cloned().collect();
    tilo_user_identity::sort_revocations(&mut entries);
    neighbour_wire::NeighbourMsg::IdentityHello {
        protocol: neighbour_wire::PEER_PROTOCOL_VERSION,
        cert: Box::new(cert.clone()),
        revocations: entries,
    }
}

/// What a failed dial says about this device.
enum Refusal {
    /// The host was not reached, or something in front of it answered: retried with backoff.
    Reachability,
    /// The host turned the device away without saying why: counted, and taken as
    /// [`NOT_ADMITTED`] after [`REFUSALS_BEFORE_FAILING`] in a row.
    Unexplained,
    /// The workspace's host did not admit this device as its entry let it in: a judgement made
    /// against the copy its host held then, asked again when this device's copy of the
    /// workspace changes. It fails nothing beside the workspace's own link.
    NotAdmitted,
    /// The host said why: the session stops with this failure code and copy.
    Final(&'static str, String),
}

fn refusal(error: &LinkError) -> Refusal {
    match error {
        LinkError::ServerChanged => Refusal::Final(
            "host-changed",
            "This workspace’s server was set up again.".to_owned(),
        ),
        LinkError::Unavailable(_) | LinkError::Malformed(_) | LinkError::Sign(_) => {
            Refusal::Reachability
        }
        LinkError::DeviceRevoked => {
            Refusal::Final(DEVICE_REVOKED, tilo_actions::remote::device_removed())
        }
        LinkError::CertificateRejected => Refusal::Final(
            "certificate-rejected",
            "This workspace’s server refused this browser’s certificate.".to_owned(),
        ),
        // A host that refuses the member proof a link's first stream carries says why in its
        // refusal's typed code (`HelloRefusal`): none of the reasons it gives changes by asking
        // again. A refusal with anything else to say is the link's, and is tried again.
        LinkError::Refused(code) if code.as_str() == "device-revoked" => {
            Refusal::Final(DEVICE_REVOKED, tilo_actions::remote::device_removed())
        }
        LinkError::Refused(code) if code.as_str() == NOT_ADMITTED.0 => Refusal::NotAdmitted,
        LinkError::Refused(code) if code.as_str() == "certificate-rejected" => Refusal::Final(
            "certificate-rejected",
            "This workspace’s server refused this browser’s certificate.".to_owned(),
        ),
        LinkError::RefusedTyped(code, _) if *code == NOT_ADMITTED.0 => Refusal::NotAdmitted,
        // A typed refusal keeps its code, for the session to stop on, and its words, to read.
        LinkError::RefusedTyped(code, message) => Refusal::Final(code, message.clone()),
        LinkError::Refused(_) => Refusal::Unexplained,
        LinkError::PeerVersion { theirs }
            if tilo_server_protocol::auth::this_device_is_behind(*theirs) =>
        {
            Refusal::Final(
                "update-required",
                "This page is out of date. Reload it to keep working together.".to_owned(),
            )
        }
        LinkError::PeerVersion { .. } => Refusal::Final(
            "host-update-required",
            "This workspace’s host needs to update to keep working together.".to_owned(),
        ),
    }
}

/// Whether `error`, a failed dial, is the host's own answer that asking again cannot change
/// ([`Refusal::Final`]): a device it removed, a certificate it refused, or a host set up again.
fn stops_session(error: &LinkError) -> bool {
    matches!(refusal(error), Refusal::Final(..))
}

/// Why a host turned this device away as the dial ended, as the session reads it: a key its
/// person's root retired is the one refusal the host says typed and the session stops on
/// ([`LinkError::DeviceRevoked`]), and every other reason is the host's words.
fn dialed_refusal(refusal: tilo_server_protocol::refusal::Refusal) -> LinkError {
    match refusal {
        tilo_server_protocol::refusal::Refusal::Revoked(_)
        | tilo_server_protocol::refusal::Refusal::DeviceRevoked => LinkError::DeviceRevoked,
        // The workspace did not admit the device its entry let in: a judgement made against
        // the copy its host held then, which asks again on the governance.
        tilo_server_protocol::refusal::Refusal::NotAMember(message) => {
            LinkError::RefusedTyped(NOT_ADMITTED.0, message)
        }
        other => LinkError::Refused(other.to_string()),
    }
}

/// The channel transport of a session that settles its own keys: what the channels say goes out
/// on its workspaces' links, and what those links bring is handed to the key service.
///
/// A page is admitted to a workspace, never to a group, so everything it says to a group's
/// members travels the workspace's link: its ask to be let into a group, and the call's media
/// group it founds and commits where no other device of the call does. The host keeps a carried
/// frame of a group only from a device the workspace admits for its keys, so a page's frame is
/// read there as any member's is.
#[derive(Default)]
pub(super) struct ChannelLinks {
    inbound: std::sync::Mutex<Vec<key_group::InboundGovernance>>,
    /// The workspaces' links, by workspace, as the session keeps them.
    links: Arc<std::sync::RwLock<BTreeMap<WorkspaceId, DirectSync>>>,
}

impl ChannelLinks {
    fn set_links(&self, links: &BTreeMap<WorkspaceId, WorkspaceLink>) {
        if let Ok(mut held) = self.links.write() {
            held.clear();
            held.extend(
                links
                    .iter()
                    .map(|(workspace_id, link)| (*workspace_id, link.sync.clone())),
            );
        }
    }
}

impl key_group::GovernanceTransport for ChannelLinks {
    fn publish(&self, message: neighbour_wire::NeighbourMsg) -> bool {
        use neighbour_wire::NeighbourMsg;
        // The group a message is for is not always the workspace that carries it: a document's
        // or a reader set's group asks on its workspace's transport. A page is admitted to the
        // workspace, never to the group, so the message goes on the workspace's link.
        let Some(workspace) = message.governance_workspace().and_then(WorkspaceId::parse) else {
            return false;
        };
        let says = match &message {
            // A follower of a group asks to be let into it.
            NeighbourMsg::MlsAccessRequest { .. } => true,
            // A page founds and commits a call's media group, and no other group
            // ([`key_group::KeyRole::Follower`]).
            NeighbourMsg::MlsGovernance {
                workspace: scope, ..
            } => neighbour_wire::KeyScope::parse(scope)
                .is_some_and(|scope| key_group::is_call_media(&scope)),
            _ => false,
        };
        if !says {
            return false;
        }
        let link = self
            .links
            .read()
            .ok()
            .and_then(|links| links.get(&workspace).cloned());
        link.is_some_and(|link| link.send(message).is_ok())
    }

    fn take_inbound(&self) -> Vec<key_group::InboundGovernance> {
        std::mem::take(&mut *self.inbound.lock_recover())
    }
}

impl Scope {
    /// Whether it answers for the writes to `route`.
    fn covers(&self, route: &DocumentRoute) -> bool {
        match self {
            Self::Session => true,
            Self::Workspaces(workspaces) => within(Some(workspaces), route),
            Self::Documents(documents) => documents.contains(route),
        }
    }

    /// Whether it answers for writes to `workspace`.
    fn reaches(&self, workspace: WorkspaceId) -> bool {
        match self {
            Self::Session => true,
            Self::Workspaces(workspaces) => workspaces.contains(&workspace),
            Self::Documents(documents) => documents
                .iter()
                .any(|route| route.workspace_id().is_ok_and(|named| named == workspace)),
        }
    }
}

/// Whether a barrier that hears `hears` answers with the refusal of a write to `route`.
fn hears(hears: Option<&BTreeSet<DocumentRoute>>, route: &DocumentRoute) -> bool {
    hears.is_none_or(|routes| routes.contains(route))
}

/// Whether `route` is of a workspace `scope` answers for.
fn within(scope: Option<&BTreeSet<WorkspaceId>>, route: &DocumentRoute) -> bool {
    scope.is_none_or(|workspaces| {
        route
            .workspace_id()
            .is_ok_and(|workspace| workspaces.contains(&workspace))
    })
}

/// The document a write in this device's ownership was written to, where its bytes say.
fn written_to(bytes: &[u8]) -> Option<(DocumentRoute, Vec<[u8; 32]>)> {
    let message = neighbour_wire::NeighbourMsg::decode(bytes).ok()?;
    let route = tilo_peer_state::document_frame::route_of_message(&message)?;
    Some((
        route,
        tilo_peer_state::document_frame::claimed_changes(bytes),
    ))
}

/// The most bytes one action answer may carry.
const MAX_ACTION_FRAME: usize = 8 * 1024 * 1024;

/// A record's history is full and this device could not compact it: its writes wait.
const RECORD_FULL: &str = "record-history-full";
/// This device's signer did not sign its writes: they wait.
const SIGNING_FAILED: &str = "signing-failed";
/// The failures of writes that wait, held: gone once nothing is held.
const HELD_CODES: &[&str] = &[RECORD_FULL, SIGNING_FAILED];

impl Task {
    // ---- what a link brought, and what its workspace says ----

    /// Tell this device's readers that `route` changed in its replica, once the replica's
    /// governance admits this device.
    fn landed(&mut self, route: &DocumentRoute, author: Option<[u8; 32]>) {
        self.outbound_due |= self.held.lock().contains_key(route);
        if !self.reads_as_member(route) {
            self.unadmitted.insert(route.clone(), author);
            return;
        }
        let held = route.workspace_id().is_ok_and(|workspace| {
            self.engine.owner().with_current(workspace, |view| {
                Ok(view.peer().holds_document(&route.app_id, &route.document))
            }) == Ok(true)
        });
        if !held {
            return;
        }
        self.engine.arrivals().landed();
        self.reports.emit(&crate::Event::Landed {
            author,
            route: route.clone(),
        });
    }

    /// Whether this device reads `route`'s workspace as a member: its replica's governance
    /// admitted it on this session.
    fn reads_as_member(&mut self, route: &DocumentRoute) -> bool {
        let Ok(workspace_id) = route.workspace_id() else {
            return true;
        };
        if self.admitted_here.contains(&workspace_id) {
            return true;
        }
        if !self.admits_this_device(workspace_id) {
            return false;
        }
        self.admitted_here.insert(workspace_id);
        self.reports.change(|status| {
            status.serving.insert(workspace_id);
        });
        true
    }

    /// Whether `workspace_id`'s governance, as this device's replica holds it, admits this
    /// device now.
    fn admits_this_device(&self, workspace_id: WorkspaceId) -> bool {
        let device = self.config.cert.device_public_key;
        self.with_workspace(workspace_id, |view| {
            view.peer()
                .permissions(device, tilo_clock::wall())
                .map(drop)
                .map_err(|error| error.to_string())
        })
        .is_some_and(|admitted| admitted.is_ok())
    }

    /// The records of `workspace_id` that landed before its governance admitted this device,
    /// landed now that it does.
    fn land_admitted(&mut self, workspace_id: WorkspaceId) {
        if self.admitted_here.contains(&workspace_id) || !self.admits_this_device(workspace_id) {
            return;
        }
        self.admitted_here.insert(workspace_id);
        self.reports.change(|status| {
            status.serving.insert(workspace_id);
        });
        let waiting: Vec<(DocumentRoute, Option<[u8; 32]>)> = self
            .unadmitted
            .extract_if(.., |route, _| {
                route.workspace_id().ok() == Some(workspace_id)
            })
            .collect();
        for (route, author) in waiting {
            self.landed(&route, author);
        }
    }

    /// Follow what `workspace_id`'s governance says now: who its members are, and the key
    /// group's commits that waited for a member it now admits.
    fn follow_governance(&mut self, workspace_id: WorkspaceId) {
        self.live_sessions_due.insert(workspace_id);
        self.land_admitted(workspace_id);
        if let Some((workspace, members)) = self.members(workspace_id) {
            if self.reports.status().workspace_members.get(&workspace) != members.as_ref() {
                self.reports.change(|status| match members {
                    Some(members) => {
                        _ = status.workspace_members.insert(workspace.clone(), members);
                    }
                    None => _ = status.workspace_members.remove(&workspace),
                });
            }
            let devices = self.member_devices(workspace_id);
            if self.reports.status().workspace_devices.get(&workspace) != devices.as_ref() {
                self.reports.change(|status| match devices {
                    Some(devices) => {
                        _ = status.workspace_devices.insert(workspace.clone(), devices);
                    }
                    None => _ = status.workspace_devices.remove(&workspace),
                });
            }
            let calls = self.call_rules(workspace_id);
            if self.reports.status().workspace_calls.get(&workspace) != calls.as_ref() {
                self.reports.change(|status| match calls {
                    Some(calls) => _ = status.workspace_calls.insert(workspace.clone(), calls),
                    None => _ = status.workspace_calls.remove(&workspace),
                });
            }
            let names = self.member_names(workspace_id);
            if self.reports.status().workspace_names.get(&workspace) != names.as_ref() {
                self.reports.change(|status| match names {
                    Some(names) => _ = status.workspace_names.insert(workspace.clone(), names),
                    None => _ = status.workspace_names.remove(&workspace),
                });
            }
        }
        // Its governance names the readers of its records: what a record's group kept for them is
        // judged in the pass this wakes, and a frame whose readers still cannot be named here
        // waits for the next change that may name them. It travels as the inbound work the pump
        // takes, as a host's settle does, never as a call that holds the service's lock here.
        if let Some(governance) = &self.governance {
            governance
                .inbound
                .lock_recover()
                .push(key_group::InboundGovernance::Settled(workspace_id));
        }
        self.pump_channels(true);
        // A record opened before the governance admitted it waits with its key group unopened.
        let unopened: Vec<DocumentRoute> = self.held.lock().keys().cloned().collect();
        for route in unopened {
            self.open_channel(&route);
        }
    }

    /// Follow what else the replica did with `report`'s input to the workspace `cluster`.
    fn follow_report(&mut self, cluster: &str, report: &tilo_peer_state::AdmissionReport) {
        for still in report.still_held() {
            if let neighbour_wire::NeighbourMsg::AppDocument { envelope, .. } = &still.message
                && let Some(route) =
                    tilo_peer_state::document_frame::route_of_message(&still.message)
            {
                let surface = (envelope.kind == collab_types::OpKind::Change)
                    .then_some(envelope.surface)
                    .flatten();
                // A write that still waits was asked for the history it lacks when it first
                // came: only a write arriving asks for it.
                self.held(&route, &still.waiting_for, surface, false);
            }
        }
        for dropped in &report.summary().dropped {
            if dropped.waiting_for.is_some() && !dropped.app.is_empty() {
                self.let_go.insert(DocumentRoute {
                    app_id: dropped.app.clone(),
                    cluster_id: cluster.to_owned(),
                    document: dropped.record.clone(),
                });
            }
        }
        if report.replay_wanted {
            let let_go = std::mem::take(&mut self.let_go);
            self.replays.extend(let_go);
        }
        let landed: BTreeMap<DocumentRoute, [u8; 32]> = report
            .released()
            .iter()
            .filter_map(|released| match &released.message {
                neighbour_wire::NeighbourMsg::AppDocument { envelope, .. } => {
                    tilo_peer_state::document_frame::route_of_message(&released.message)
                        .map(|route| (route, *envelope.author.as_bytes()))
                }
                _ => None,
            })
            .collect();
        for (route, author) in landed {
            tracing::debug!(app = %route.app_id, record = %route.document, "a write that waited landed here");
            self.held_inbound.remove(&route);
            self.landed(&route, Some(author));
        }
    }

    /// `route` is behind history its workspace holds, `why`: a compaction of it this device's copy
    /// refused, or a write that copy has undecided for the changes that write builds on, `refused`
    /// saying which. Its sender keeps what is missing, and is asked for it: the document is asked
    /// of its workspace again at `now_ms`, and on the backoff after, until something of it lands.
    /// A compaction refused is asked for after [`BEHIND_ASKED_AFTER_MS`]; a write undecided, at
    /// once.
    fn fell_behind(&mut self, route: &DocumentRoute, why: &str, now_ms: u64, refused: bool) {
        if !self.behind.contains_key(route) {
            tracing::warn!(
                app = %route.app_id,
                document = %route.document,
                %why,
                "this device holds less of a document than its workspace has; it asks for the document again"
            );
        }
        let behind = self.behind.entry(route.clone()).or_insert_with(|| Behind {
            why: String::new(),
            asked: 0,
            next_ms: now_ms.saturating_add(if refused { BEHIND_ASKED_AFTER_MS } else { 0 }),
            refused_since: false,
        });
        why.clone_into(&mut behind.why);
        behind.refused_since |= refused;
        self.held_inbound
            .entry(route.clone())
            .or_insert_with(|| format!("behind history its workspace holds: {why}"));
    }

    /// `route` is behind its workspace no more: a compaction of it was taken, or the history a
    /// write waited for landed. It is asked for no more.
    fn caught_up(&mut self, route: &DocumentRoute) {
        if self.behind.remove(route).is_some() {
            self.held_inbound.remove(route);
            tracing::info!(
                app = %route.app_id,
                document = %route.document,
                "the history this device was behind in is here"
            );
        }
    }

    /// Ask the workspaces again, at `now_ms`, for each document this device is behind in whose
    /// time has come.
    fn ask_behind_again(&mut self, now_ms: u64) {
        for (route, behind) in &mut self.behind {
            if now_ms < behind.next_ms {
                continue;
            }
            behind.asked = behind.asked.saturating_add(1);
            behind.refused_since = false;
            let wait = BEHIND_ASKED_AFTER_MS
                .saturating_mul(2_u64.saturating_pow(behind.asked.min(32)))
                .min(BEHIND_ASKED_AT_MOST_EVERY_MS);
            behind.next_ms = now_ms.saturating_add(wait);
            tracing::warn!(
                app = %route.app_id,
                document = %route.document,
                asked = behind.asked,
                why = %behind.why,
                "a document this device is behind in is asked of its workspace again"
            );
            self.replays.insert(route.clone());
        }
        let asking: Vec<DocumentRoute> = self.replays.iter().cloned().collect();
        for route in asking {
            self.ask_replay(&route);
        }
    }

    /// The workspace answered that it sent all it holds of the document `digest` names in
    /// `workspace_id`: one this device was behind in is behind no more.
    fn answered_behind(&mut self, workspace_id: WorkspaceId, digest: [u8; 32]) {
        let settled: Vec<DocumentRoute> = self
            .behind
            .iter()
            .filter(|(route, behind)| {
                behind.asked > 0
                    && !behind.refused_since
                    && route.workspace_id().ok() == Some(workspace_id)
                    && neighbour_wire::app_document_group(&route.app_id, &route.document) == digest
            })
            .map(|(route, _)| route.clone())
            .collect();
        for route in settled {
            self.caught_up(&route);
        }
    }

    /// Say that this device's copy has a write of `route` undecided until `waiting` arrives: an app
    /// version the write names (`surface`) is asked of its workspace, and the record is one this
    /// page takes part in all the same. A record's keys are its channel's to hand out, never one
    /// write's: a page that joined no channel of it never decides what it receives, so the page
    /// joins the channel here as it does on a first read. A write that just arrived and is left
    /// waiting for history this device lacks (`lacks_history`) is asked for again
    /// ([`Self::fell_behind`]).
    fn held(
        &mut self,
        route: &DocumentRoute,
        waiting: &tilo_peer_state::MissingPrerequisite,
        surface: Option<[u8; 32]>,
        lacks_history: bool,
    ) {
        let reason = match (waiting, surface, route.workspace_id()) {
            (tilo_peer_state::MissingPrerequisite::AppSurface, Some(surface), Ok(workspace_id)) => {
                self.awaiting_surface
                    .insert(surface, (workspace_id, route.clone()));
                format!("for its app surface {}", hex::encode(surface))
            }
            (waiting, ..) => format!("for {waiting}"),
        };
        tracing::debug!(app = %route.app_id, record = %route.document, %reason, "a write waits here");
        if let Ok(workspace_id) = route.workspace_id() {
            self.open_record_once(workspace_id, route);
        }
        if lacks_history {
            self.fell_behind(route, &reason, tilo_clock::unix_now_ms(), false);
        }
        self.held_inbound.insert(route.clone(), reason);
    }

    /// Ask the workspaces for the app surfaces their writes here wait for and this page does
    /// not have.
    fn ask_surfaces(&mut self) {
        let device = self.config.cert.device_public_key;
        let now = tilo_clock::unix_now_ms();
        let wants: Vec<_> = self
            .awaiting_surface
            .iter()
            .map(|(surface, (workspace_id, route))| (*surface, *workspace_id, route.clone()))
            .collect();
        for (surface, workspace_id, route) in wants {
            if crate::surfaces::holds(&route.app_id, &surface) {
                continue;
            }
            let Some(wanted) = self.surface_wants.ask(
                (),
                (&route.app_id, &route.cluster_id),
                &hex::encode(surface),
                now,
            ) else {
                continue;
            };
            for frame in neighbour_wire::content::asks(&device, &route.cluster_id, [wanted]) {
                self.want_content(workspace_id, &frame);
            }
        }
    }

    /// Let each record whose writes waited for an app version that is here now, and each one the
    /// workspace's state asked to hear again, ask its workspace for the record. A record whose
    /// writes waited for a version is decided again against the version the page now has
    /// ([`Self::decide_again_set_aside`]) rather than waiting for it: the version that decides
    /// them is kept here, so the write no longer waits and reads.
    fn replay_surfaced(&mut self) {
        let mut surfaced = Vec::new();
        let mut workspaces = std::collections::BTreeSet::new();
        self.awaiting_surface.retain(|surface, (_, route)| {
            if crate::surfaces::holds(&route.app_id, surface) {
                if let Ok(workspace_id) = route.workspace_id() {
                    workspaces.insert(workspace_id);
                }
                surfaced.push(route.clone());
                false
            } else {
                true
            }
        });
        let replays = std::mem::take(&mut self.replays);
        for route in replays {
            if let Ok(workspace_id) = route.workspace_id() {
                let channel = neighbour_wire::app_document_group(&route.app_id, &route.document);
                self.open_record(workspace_id, channel);
            }
        }
        for route in &surfaced {
            if let Ok(workspace_id) = route.workspace_id() {
                let channel = neighbour_wire::app_document_group(&route.app_id, &route.document);
                self.open_record(workspace_id, channel);
            }
        }
        for workspace_id in workspaces {
            self.decide_again_set_aside(workspace_id);
        }
    }

    /// Decide again the writes this device set aside for an app version, now that it has
    /// the version they named, and land what each became: a write whose version arrived is
    /// taken in and reads, rather than waiting on.
    fn decide_again_set_aside(&mut self, workspace_id: WorkspaceId) {
        let Ok(replica) = self.owner.replica(workspace_id) else {
            return;
        };
        let report = replica.write(|peer| peer.redecide_set_aside(tilo_clock::wall()));
        self.follow_report(&workspace_id.to_string(), &report);
        self.verdicts_due.insert(workspace_id);
    }

    /// What a workspace's content frame becomes here: an ask this device answers from what it
    /// keeps, the app surfaces among the pieces a frame carries, or a piece for whoever reads
    /// records.
    fn content_arrived(
        &mut self,
        workspace_id: WorkspaceId,
        author: [u8; 32],
        message: &neighbour_wire::NeighbourMsg,
    ) {
        if matches!(
            message,
            neighbour_wire::NeighbourMsg::DocumentContentWants { .. }
        ) {
            let Some(frame) = postcard::to_allocvec(message).ok() else {
                return;
            };
            self.answer_content(workspace_id, author, &frame);
            return;
        }
        let device = self.config.cert.device_public_key;
        let now = tilo_clock::unix_now_ms();
        // A frame carries the pieces of many contents, so one may hold a surface this page
        // asked for beside pieces for whoever reads records: each goes where it belongs.
        if self.surface_wants.expects_in(&device, message) {
            for assembled in self.surface_wants.assemble(&device, message.clone(), now) {
                if let Some(arrived) = assembled.verified() {
                    let kept = crate::surfaces::keep(&arrived.hash, arrived.bytes);
                    self.latched.surface_arrived |= kept;
                }
            }
        }
        let Some(frame) = postcard::to_allocvec(message).ok() else {
            return;
        };
        self.reports.emit(&crate::Event::DocumentContent {
            ws: workspace_id,
            from: author,
            frame,
        });
    }

    /// Answer a workspace's ask for content from what this device keeps, on the workspace's
    /// link: the host hands each piece to the device that asked alone.
    fn answer_content(&self, workspace_id: WorkspaceId, from: [u8; 32], frame: &[u8]) {
        let device = self.config.cert.device_public_key;
        let Some(kept) = self.kept.get(&workspace_id) else {
            return;
        };
        let Some(link) = self.links.get(&workspace_id) else {
            return;
        };
        // A device keeps nothing of what it asks for itself.
        if from == device {
            return;
        }
        for piece in
            neighbour_wire::content::answer(&device, &from, frame, |app, workspace, hash| {
                kept.read(app, workspace, hash)
            })
        {
            if let Ok(message) = neighbour_wire::NeighbourMsg::decode(&piece) {
                let _ = link.sync.send(message);
            }
        }
    }

    // ---- channels ----

    /// Take this device into `route`'s channel, with the members its workspace's governance
    /// admits.
    fn open_channel(&mut self, route: &DocumentRoute) {
        if !self.route_keys.contains_key(route) {
            self.route_keys.insert(route.clone(), RouteKeys::Waiting);
        }
        if matches!(self.route_keys.get(route), Some(RouteKeys::Waiting)) && !self.read_keys(route)
        {
            self.pump_channels(false);
        } else {
            self.report_new_keys();
        }
    }

    /// Run the channels' protocol once, then take up the keys it changed.
    fn pump_channels(&mut self, all: bool) {
        let now = tilo_clock::now();
        if all {
            self.read_all_keys();
        }
        if let Some(governance) = &self.governance {
            governance.set_links(&self.links);
            self.workspace_keys.pump_at(governance, now);
        }
        if self.workspace_keys.generation() != self.keys_generation {
            self.read_all_keys();
        }
        self.report_new_keys();
    }

    fn read_all_keys(&mut self) {
        self.keys_generation = self.workspace_keys.generation();
        let routes: Vec<DocumentRoute> = self
            .route_keys
            .iter()
            .filter(|(_, keys)| !matches!(keys, RouteKeys::Handed))
            .map(|(route, _)| route.clone())
            .collect();
        let keys = self.engine.documents_seal_keys(&routes);
        for (route, keys) in routes.iter().zip(keys) {
            self.take_keys(route, here(keys));
        }
    }

    fn read_keys(&mut self, route: &DocumentRoute) -> bool {
        let keys = self.keys_of(route);
        self.take_keys(route, keys)
    }

    fn take_keys(&mut self, route: &DocumentRoute, keys: Option<key_group::ContentKeys>) -> bool {
        let Some(keys) = keys else {
            return false;
        };
        let change = self.workspace_keys.workspace_change(keys.workspace());
        let installed = match self.route_keys.get(route) {
            Some(RouteKeys::Engine(held, _)) => *held == change,
            Some(RouteKeys::Handed) => true,
            Some(RouteKeys::Waiting) | None => false,
        };
        if !installed {
            let before = match self.route_keys.get(route) {
                Some(RouteKeys::Engine(_, epoch)) => Some(*epoch),
                _ => None,
            };
            if before.is_some_and(|before| self.opened_before(route, &keys, before)) {
                self.opens_as_before.insert(route.clone());
            } else {
                self.opens_as_before.remove(route);
            }
            self.route_keys
                .insert(route.clone(), RouteKeys::Engine(change, keys.epoch()));
            self.new_keys.push(route.clone());
        }
        true
    }

    /// Whether every write the replica holds sealed of `route` opened with the keys it held at
    /// epoch `before`, which `keys` still hold.
    fn opened_before(
        &self,
        route: &DocumentRoute,
        keys: &key_group::ContentKeys,
        before: u64,
    ) -> bool {
        let Ok(workspace) = route.workspace_id() else {
            return false;
        };
        keys.holds_epoch(before)
            && self
                .engine
                .owner()
                .with_current(workspace, |view| {
                    Ok(view.peer().publication().sealed_keys_available(
                        &route.app_id,
                        &route.document,
                        |sealed| {
                            matches!(
                                sealed.scheme,
                                collab_types::EncryptionScheme::ContentKey { .. }
                            ) && sealed.epoch <= before
                                && keys.holds_epoch(sealed.epoch)
                        },
                    ))
                })
                .unwrap_or(false)
    }

    fn report_new_keys(&self) {
        if !self.new_keys.is_empty() {
            self.report_keys();
        }
    }

    /// Say the key state when it changed.
    fn report_keys(&self) {
        let key_state = self.describe_keys();
        if self.reports.read(|status| status.key_state != key_state) {
            self.reports.change(|status| status.key_state = key_state);
        }
    }

    /// Store channel state and held edits when either changed.
    fn persist_keys(&self, held_changed: bool) {
        if held_changed {
            self.key_state.hold(
                self.held
                    .lock()
                    .iter()
                    .flat_map(|(route, writes)| {
                        writes.iter().map(|write| (route.clone(), write.clone()))
                    })
                    .collect(),
            );
        }
        if let Err(error) = self.key_state.save(&self.store) {
            self.fail_on(FailureKind::Storage, "storage-transaction-failed", error);
        }
    }

    /// The key state's diagnostics: each workspace, route, live session and held write.
    fn describe_keys(&self) -> String {
        let mut channels = self
            .workspaces
            .iter()
            .filter_map(|workspace_id| {
                self.with_workspace(*workspace_id, |view| {
                    Ok(format!(
                        "workspace {}: joined through {}",
                        view.peer().workspace_id(),
                        hex::encode(&view.workspace_host().device_public_key[..4])
                    ))
                })?
                .ok()
            })
            .collect::<Vec<_>>()
            .join("\n");
        for (route, keys) in &self.route_keys {
            let state = match keys {
                RouteKeys::Waiting => "waiting".to_owned(),
                RouteKeys::Engine(_, epoch) => format!("ready at epoch {epoch}"),
                RouteKeys::Handed => "handed".to_owned(),
            };
            let _ = write!(
                channels,
                "\nroute {}/{}: {state};",
                route.app_id, route.document
            );
        }
        for (route, reason) in &self.held_inbound {
            let _ = write!(
                channels,
                "\nheld {}/{}: {reason}",
                route.app_id, route.document
            );
        }
        let live_sessions = self.live_sessions.describe();
        if !live_sessions.is_empty() {
            channels.push('\n');
            channels.push_str(&live_sessions);
        }
        if self.refused.0 > 0 {
            let _ = write!(channels, "\nrefused {}: {}", self.refused.0, self.refused.1);
        }
        channels
    }

    // ---- live frames ----

    /// Send, seal or open one live frame.
    fn apply_live(&mut self, command: Cmd) {
        use crate::held_live::Waiting;
        let waiting = match command {
            Cmd::Live(workspace_id, frame) => Waiting::Send {
                workspace_id,
                frame,
            },
            Cmd::SealLive(workspace_id, frame, done) => Waiting::Seal {
                workspace_id,
                frame,
                done,
            },
            _ => return,
        };
        self.live_frame(waiting, true);
    }

    /// Seal or open one live frame and deliver it; with `hold`, keep a
    /// frame whose keys are missing until they arrive.
    fn live_frame(&mut self, waiting: crate::held_live::Waiting, hold: bool) {
        use crate::held_live::Waiting;
        match waiting {
            Waiting::Send {
                workspace_id,
                frame,
            } => match self.seal_live(workspace_id, &frame) {
                Opening::Opened(sealed) => {
                    if let Some(joined) = self.live_sessions.joined_mut(workspace_id) {
                        let sequence = joined.activity_seq.wrapping_add(1);
                        joined.activity_seq = sequence;
                        let _ = joined.live_session.publish(
                            tilo_live::live::Track::Activity,
                            sequence,
                            &sealed,
                        );
                    }
                }
                Opening::NoKeysOf(record) if hold => self.held_live.hold_outbound(
                    workspace_id,
                    record,
                    Waiting::Send {
                        workspace_id,
                        frame,
                    },
                ),
                Opening::NoKeys(_) | Opening::NoKeysOf(_) | Opening::Dropped => {}
            },
            Waiting::Seal {
                workspace_id,
                frame,
                done,
            } => match self.seal_live(workspace_id, &frame) {
                Opening::Opened(sealed) => {
                    let _ = done.send(Some(sealed));
                }
                Opening::NoKeysOf(record) if hold => self.held_live.hold_outbound(
                    workspace_id,
                    record,
                    Waiting::Seal {
                        workspace_id,
                        frame,
                        done,
                    },
                ),
                Opening::NoKeys(_) | Opening::NoKeysOf(_) | Opening::Dropped => {
                    let _ = done.send(None);
                }
            },
            Waiting::Receive {
                workspace_id,
                from,
                frame,
            } => match self.open_live(workspace_id, &frame) {
                Opening::Opened(opened) if host_voice::live_session_narrates_a_run(&opened) => {}
                Opening::Opened(opened) => self.reports.emit(&Event::Live {
                    ws: workspace_id,
                    from,
                    frame: opened,
                }),
                Opening::NoKeys(record) if hold => self.held_live.hold_inbound(
                    workspace_id,
                    record,
                    Waiting::Receive {
                        workspace_id,
                        from,
                        frame,
                    },
                ),
                Opening::NoKeys(_) | Opening::NoKeysOf(_) | Opening::Dropped => {}
            },
        }
    }

    /// `route`'s keys arrived: seal, send and open the live frames that waited for them.
    fn release_live(&mut self, route: &DocumentRoute) {
        let Ok(workspace_id) = route.workspace_id() else {
            return;
        };
        let record = tilo_server_protocol::live::LiveResource {
            app: route.app_id.clone(),
            record: route.document.clone(),
        };
        let released: Vec<_> = self.held_live.release(workspace_id, record).collect();
        for waiting in released {
            self.live_frame(waiting, false);
        }
    }

    /// Seal canonical live `frame` of `workspace_id` with the content cipher of the record it
    /// names.
    fn seal_live(&self, workspace_id: WorkspaceId, frame: &[u8]) -> Opening {
        let Some(frame) = tilo_server_protocol::live::LiveFrame::decode(frame).ok() else {
            return Opening::Dropped;
        };
        let (_, _, record) = frame.seal_tags();
        let keys = self.keyed_routes().find_map(|route| {
            let names = tilo_server_protocol::live::LiveResource {
                app: route.app_id.clone(),
                record: route.document.clone(),
            };
            (names == *record && route.workspace_id().ok() == Some(workspace_id))
                .then(|| self.keys_of(route))
                .flatten()
        });
        let Some(keys) = keys else {
            return Opening::NoKeysOf(record.clone());
        };
        tilo_server_protocol::live::SealedLiveFrame::seal(
            &frame,
            &workspace_id.to_string(),
            |artifact, retention, cleartext| {
                keys.seal_content(artifact, retention, cleartext)
                    .map_err(|error| error.to_string())
            },
        )
        .map_or(Opening::Dropped, Opening::Opened)
    }

    /// Open sealed live `frame` of `workspace_id` with the content cipher of the record it names
    /// into the canonical frame.
    fn open_live(&self, workspace_id: WorkspaceId, frame: &[u8]) -> Opening {
        let Ok(sealed) = tilo_server_protocol::live::SealedLiveFrame::decode(frame) else {
            return Opening::Dropped;
        };
        let bound = self.keyed_routes().find_map(|route| {
            let resource = tilo_server_protocol::live::LiveResource {
                app: route.app_id.clone(),
                record: route.document.clone(),
            };
            (resource.digest() == sealed.record && route.workspace_id().ok() == Some(workspace_id))
                .then_some((resource, route))
        });
        let Some((resource, route)) = bound else {
            return Opening::NoKeys(sealed.record);
        };
        sealed
            .open(
                &workspace_id.to_string(),
                &resource,
                |artifact, metadata, payload| {
                    let keys = self
                        .keys_for_ciphertext(route, *metadata)
                        .ok_or_else(|| "the document's keys have not arrived".to_owned())?;
                    keys.open_content(artifact, metadata, payload)
                        .map(|plaintext| plaintext.to_vec())
                        .map_err(|error| error.to_string())
                },
            )
            .ok()
            .and_then(|frame| frame.encode().ok())
            .map_or(Opening::Dropped, Opening::Opened)
    }

    /// Say `frames`, one burst, as one group of `workspace_id`'s presence track.
    fn publish_presence(
        &mut self,
        workspace_id: WorkspaceId,
        frames: Vec<collab_types::presence::Presence>,
    ) {
        let Some(joined) = self.live_sessions.joined_mut(workspace_id) else {
            return;
        };
        let numbered: Vec<(u32, collab_types::presence::Presence)> = frames
            .into_iter()
            .map(|frame| {
                joined.presence_seq = joined.presence_seq.wrapping_add(1);
                (joined.presence_seq, frame)
            })
            .collect();
        let wanted = joined.live_session.call_keys_wanted();
        let _ = tilo_live::presence::say(&joined.live_session, &numbered);
        // A page that joined another call needs that call's keys: its live session is settled
        // again, which asks for them.
        if joined.live_session.call_keys_wanted() != wanted {
            self.live_sessions_due.insert(workspace_id);
        }
    }

    // ---- this device's writes ----

    /// `route` holds new writes of this device, held as the session was told of them.
    fn publish(&mut self, route: &DocumentRoute) {
        if route.workspace_id().is_err() {
            self.held.lock().remove(route);
            self.fail(
                "protocol-rejected",
                "A document names an invalid workspace.",
            );
            return;
        }
        self.held_since
            .entry(route.clone())
            .or_insert_with(tilo_clock::now);
        self.open_channel(route);
        if self.keys_of(route).is_some() {
            self.outbound_due = true;
        } else {
            self.persist_keys(true);
        }
    }

    /// Draft and publish the writes held for their route's keys, once they may.
    async fn commit_held(&mut self) {
        if !std::mem::take(&mut self.outbound_due) {
            return;
        }
        let ready: Vec<DocumentRoute> = self
            .held
            .lock()
            .keys()
            .filter(|route| self.keys_of(route).is_some())
            .cloned()
            .collect();
        let mut refused = BTreeMap::new();
        let mut drained = false;
        for route in ready {
            loop {
                let Some(mutation) = self
                    .held
                    .lock()
                    .get(&route)
                    .and_then(|writes| writes.first())
                    .cloned()
                else {
                    break;
                };
                match self.commit_held_write(&route, &mutation).await {
                    None => break,
                    Some(Ok(())) => {
                        if let Some(writes) = self.held.lock().get_mut(&route) {
                            writes.remove(0);
                        }
                        drained = true;
                    }
                    Some(Err(reason)) => {
                        refused.insert(route.clone(), reason);
                        let held = self.held.lock().remove(&route);
                        if held.is_some_and(|held| !held.is_empty()) {
                            drained = true;
                        }
                        break;
                    }
                }
            }
        }
        self.held.lock().retain(|_, writes| !writes.is_empty());
        if drained && self.held.lock().is_empty() {
            self.reports.change(|status| {
                status.failures.retain(|failure| {
                    failure.kind != FailureKind::Session || !HELD_CODES.contains(&failure.code)
                });
            });
        }
        {
            let held = self.held.lock();
            self.held_since.retain(|route, _| held.contains_key(route));
            self.kept_why.retain(|route, _| held.contains_key(route));
        }
        self.persist_keys(drained);
        self.release_barriers(&refused);
    }

    /// Draft, seal, sign and admit `mutation` of `route` through this device's holder, which
    /// keeps it as a frame its links carry.
    async fn commit_held_write(
        &mut self,
        route: &DocumentRoute,
        mutation: &collab_types::DocumentMutation,
    ) -> Option<Result<(), String>> {
        // The write waits until this device holds the record's keys: it seals as this device.
        self.keys_of(route)?;
        if tilo_desktop_model::WorkspaceId::parse(&route.cluster_id).is_none() {
            const INVALID: &str = "A document names an invalid workspace.";
            self.fail("protocol-rejected", INVALID);
            return Some(Err(INVALID.to_owned()));
        }
        let changes = match mutation {
            collab_types::DocumentMutation::Snapshot(bytes)
            | collab_types::DocumentMutation::Incremental(bytes) => bytes,
        };
        let written = self
            .engine
            .document_writes()
            .write(
                &route.cluster_id,
                changes,
                tilo_peer_state::workspace_documents::DocumentWriting {
                    app: &route.app_id,
                    kind: None,
                    record: &route.document,
                },
            )
            .await;
        match written {
            Ok(()) => {
                self.owes(route);
                self.landed(route, Some(self.config.cert.device_public_key));
                self.count_ownership();
                Some(Ok(()))
            }
            Err(tilo_peer_state::owner::WriteRefusal::HistoryFull { .. }) => {
                tracing::warn!(app = %route.app_id, record = %route.document,
                    "writes wait for their record's history to be compacted");
                self.kept_why.insert(route.clone(), crate::Waits::History);
                self.fail(
                    RECORD_FULL,
                    "This record is too large to share your latest changes. They are kept on this device.",
                );
                None
            }
            Err(tilo_peer_state::owner::WriteRefusal::Unsigned(error)) => {
                tracing::warn!(%error, "writes wait for this device to sign them");
                self.kept_why.insert(route.clone(), crate::Waits::Signature);
                self.fail(
                    SIGNING_FAILED,
                    "This device could not sign your latest changes. They are kept on this device.",
                );
                None
            }
            Err(tilo_peer_state::owner::WriteRefusal::Waiting(prerequisite)) => {
                let waits = crate::Waits::Prerequisite(prerequisite.to_string());
                self.kept_why.insert(route.clone(), waits);
                tracing::debug!(app = %route.app_id, record = %route.document, %prerequisite,
                    "writes wait for what the workspace has not admitted here yet");
                None
            }
            Err(
                refusal @ (tilo_peer_state::owner::WriteRefusal::Refused(_)
                | tilo_peer_state::owner::WriteRefusal::Declined { .. }
                | tilo_peer_state::owner::WriteRefusal::Restoring
                | tilo_peer_state::owner::WriteRefusal::ChangeRefused(_)),
            ) => {
                self.note_refused(route, &refusal);
                Some(Err(refusal.to_string()))
            }
        }
    }

    fn note_refused(&self, route: &DocumentRoute, refusal: &tilo_peer_state::owner::WriteRefusal) {
        if let tilo_peer_state::owner::WriteRefusal::ChangeRefused(refused) = refusal {
            tracing::debug!(app = %route.app_id, document = %route.document, %refused,
                "the workspace refused a write of this device before it went");
            self.reports.emit(&crate::Event::Refused {
                route: route.clone(),
                changes: refused.changes.clone(),
                refusal: refused.refusal.clone(),
            });
        } else {
            tracing::warn!(app = %route.app_id, record = %route.document, %refusal,
                "the workspace refused a write of this device for good");
        }
        self.fail("write-refused", refusal.to_string());
    }

    /// Send `workspace_id`'s frames of this device's own that its link has not sent. A document
    /// write stays in the record until the host answers it, so one unanswered when the link or
    /// the device goes is sent again on the next link; any other frame leaves the record once a
    /// link carried it, as nothing answers it.
    fn send_ownership(&mut self, workspace_id: WorkspaceId) {
        let Some(link) = self.links.get(&workspace_id) else {
            return;
        };
        let owner = self.engine.owner();
        let kept = self.ownership(workspace_id);
        // A link a queue behind ends, and the next sends it all again: each answer makes room.
        let mut room = IN_FLIGHT.saturating_sub(
            kept.iter()
                .filter(|(id, ..)| self.sent.contains_key(&(workspace_id, *id)))
                .count(),
        );
        for (id, bytes, ..) in kept {
            let Some(left) = room.checked_sub(1) else {
                break;
            };
            if self.sent.contains_key(&(workspace_id, id)) {
                continue;
            }
            self.sent.insert((workspace_id, id), bytes.clone());
            room = left;
            let message = match neighbour_wire::NeighbourMsg::decode(&bytes) {
                Ok(message) => message,
                Err(error) => {
                    tracing::warn!(%error, "a frame of this device's own did not decode");
                    continue;
                }
            };
            let answered = matches!(message, neighbour_wire::NeighbourMsg::AppDocument { .. });
            if link.sync.send(message).is_err() {
                self.sent.remove(&(workspace_id, id));
            } else if !answered && let Err(error) = owner.sent(workspace_id, &bytes) {
                self.fail_on(FailureKind::Storage, "storage-transaction-failed", error);
            }
        }
        self.count_ownership();
    }

    /// Count what this device's ownership still owes its hosts, and follow the writes that left
    /// it unanswered.
    fn count_ownership(&mut self) {
        let pending = self
            .workspaces
            .iter()
            .map(|workspace_id| self.engine.owner().frames(*workspace_id).len())
            .sum();
        self.reports
            .change(|status| status.outgoing_pending = pending);
        self.follow_ownership();
    }

    fn follow_ownership(&mut self) {
        if self.barriers.is_empty() {
            return;
        }
        let every = self
            .barriers
            .iter()
            .any(|(_, _, _, scope, _)| matches!(scope, Scope::Session))
            .then(|| self.owed(&Scope::Session));
        let (waiting, done): (Vec<_>, Vec<_>) = std::mem::take(&mut self.barriers)
            .into_iter()
            .map(|(mut left, refused, complete, scope, heard)| {
                let own = (!matches!(scope, Scope::Session)).then(|| self.owed(&scope));
                if let Some(owed) = own.as_ref().or(every.as_ref())
                    && !left.is_subset(owed)
                {
                    left.clone_from(owed);
                }
                (left, refused, complete, scope, heard)
            })
            .partition(|(left, ..)| !left.is_empty());
        self.barriers = waiting;
        for (_, refused, complete, ..) in done {
            let _ = complete.send(refused.map_or(Ok(()), Err));
        }
    }

    /// Complete `done` once every write said so far that `scope` answers for is durable at this
    /// device's holder.
    fn barrier(&mut self, done: Completion, scope: Scope, heard: Hears) {
        let held: BTreeSet<DocumentRoute> = self
            .waiting_routes()
            .into_iter()
            .filter(|route| scope.covers(route))
            .collect();
        let unheard: Vec<DocumentRoute> = self
            .unheard_refusals
            .keys()
            .filter(|route| scope.covers(route) && hears(heard.as_ref(), route))
            .cloned()
            .collect();
        let refused = unheard
            .iter()
            .filter_map(|route| self.unheard_refusals.remove(route))
            .next_back();
        if let Some(refused) = refused {
            let _ = done.send(Err(refused));
        } else if held.is_empty() {
            self.await_ownership(done, None, scope, heard);
        } else {
            self.held_barriers.push((held, done, scope, heard));
        }
    }

    /// The routes this session still holds a write on.
    fn waiting_routes(&self) -> BTreeSet<DocumentRoute> {
        self.held.lock().keys().cloned().collect()
    }

    /// Complete `done` once every write in this device's ownership is answered.
    fn await_ownership(
        &mut self,
        done: Completion,
        refused: Option<String>,
        scope: Scope,
        heard: Hears,
    ) {
        let owed = self.owed(&scope);
        if owed.is_empty() {
            let _ = done.send(refused.map_or(Ok(()), Err));
        } else {
            self.barriers.push((owed, refused, done, scope, heard));
        }
    }

    /// Every write in this device's ownership, sendable now or not, that `scope` answers for.
    fn owed(&self, scope: &Scope) -> BTreeSet<[u8; 32]> {
        self.workspaces
            .iter()
            .filter(|workspace_id| scope.reaches(**workspace_id))
            .flat_map(|workspace_id| {
                let owed: Vec<[u8; 32]> = self
                    .ownership(*workspace_id)
                    .into_iter()
                    .map(|(id, ..)| id)
                    .collect();
                match scope {
                    Scope::Session | Scope::Workspaces(_) => owed,
                    Scope::Documents(documents) => self.owed_to(*workspace_id, documents, owed),
                }
            })
            .collect()
    }

    /// Those of `owed` that a barrier of `documents` waits for.
    fn owed_to(
        &self,
        workspace: WorkspaceId,
        documents: &BTreeSet<DocumentRoute>,
        mut owed: Vec<[u8; 32]>,
    ) -> Vec<[u8; 32]> {
        if owed.is_empty() {
            return owed;
        }
        let elsewhere: BTreeSet<[u8; 32]> = self
            .ownership(workspace)
            .into_iter()
            .filter(|(_, bytes, ..)| {
                written_to(bytes).is_some_and(|(route, _)| !documents.contains(&route))
            })
            .map(|(id, ..)| id)
            .collect();
        owed.retain(|id| !elsewhere.contains(id));
        owed
    }

    /// Whether this device's replica holds nothing of `route`'s document.
    fn holds_none_of(&self, route: &DocumentRoute) -> bool {
        tilo_desktop_model::WorkspaceId::parse(&route.cluster_id).is_some_and(|workspace| {
            self.engine.owner().with_current(workspace, |view| {
                Ok(view.peer().holds_document(&route.app_id, &route.document))
            }) == Ok(false)
        })
    }

    fn owes(&mut self, route: &DocumentRoute) {
        self.kept_why.remove(route);
        self.owed_since
            .entry(route.clone())
            .or_insert_with(tilo_clock::now);
    }

    /// The frames of this device's own that `workspace`'s record keeps, oldest first: the hash
    /// its host answers it by, its bytes, the channel it was written to and how long the
    /// workspace retains it.
    fn ownership(&self, workspace: WorkspaceId) -> Vec<HeldEntry> {
        self.engine
            .owner()
            .frames(workspace)
            .into_iter()
            .filter_map(|bytes| {
                let message = neighbour_wire::NeighbourMsg::decode(&bytes).ok()?;
                let (channel, retention) = neighbour_wire::retention(&message, false)?;
                let id = *blake3::hash(&postcard::to_allocvec(&message).ok()?).as_bytes();
                Some((id, bytes, channel, retention))
            })
            .collect()
    }

    /// The documents of `scope`'s workspaces that hold writes of this device not committed to
    /// its replica yet, each with whether the first of them is a change.
    fn held_in(&self, scope: Option<&BTreeSet<WorkspaceId>>) -> Vec<(DocumentRoute, bool)> {
        self.held
            .lock()
            .iter()
            .filter(|(route, _)| within(scope, route))
            .map(|(route, writes)| {
                let changes = writes.first().is_some_and(|write| {
                    matches!(write, collab_types::DocumentMutation::Incremental(_))
                });
                (route.clone(), changes)
            })
            .collect()
    }

    /// What this session still keeps of what this device wrote to `workspaces`.
    fn keeps(&mut self, workspaces: &BTreeSet<WorkspaceId>) -> Vec<Kept> {
        let now = tilo_clock::now();
        let scope = Some(workspaces);
        let mut kept: Vec<Kept> = self
            .held_in(scope)
            .into_iter()
            .map(|(route, changes)| {
                let waits = if self.keys_of(&route).is_none() {
                    crate::Waits::Keys
                } else if changes && self.holds_none_of(&route) {
                    crate::Waits::Document
                } else {
                    self.kept_why
                        .get(&route)
                        .cloned()
                        .unwrap_or(crate::Waits::Commit)
                };
                let age = self
                    .held_since
                    .get(&route)
                    .map_or(std::time::Duration::ZERO, |since| {
                        now.saturating_duration_since(*since)
                    });
                Kept { route, waits, age }
            })
            .collect();
        let owed: BTreeSet<DocumentRoute> = self
            .workspaces
            .iter()
            .filter(|workspace_id| workspaces.contains(*workspace_id))
            .flat_map(|workspace_id| self.ownership(*workspace_id))
            .filter_map(|entry| written_to(&entry.1).map(|(route, _)| route))
            .collect();
        self.owed_since
            .retain(|route, _| !within(scope, route) || owed.contains(route));
        kept.extend(owed.into_iter().map(|route| {
            let age = self
                .owed_since
                .get(&route)
                .map_or(std::time::Duration::ZERO, |since| {
                    now.saturating_duration_since(*since)
                });
            Kept {
                route,
                waits: crate::Waits::Holder,
                age,
            }
        }));
        kept
    }

    /// Move each held barrier whose routes hold nothing any more on to the ownership.
    fn release_barriers(&mut self, refused: &BTreeMap<DocumentRoute, String>) {
        let heard_by = |(routes, _, _, heard): &HeldBarrier| {
            routes
                .iter()
                .find(|route| refused.contains_key(*route) && hears(heard.as_ref(), route))
                .and_then(|route| refused.get(route))
                .cloned()
        };
        for (route, why) in refused {
            if !self
                .held_barriers
                .iter()
                .any(|(routes, _, _, heard)| routes.contains(route) && hears(heard.as_ref(), route))
            {
                self.unheard_refusals.insert(route.clone(), why.clone());
            }
        }
        let (heard, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.held_barriers)
            .into_iter()
            .partition(|barrier| heard_by(barrier).is_some());
        self.held_barriers = waiting;
        for barrier in heard {
            if let Some(why) = heard_by(&barrier) {
                let _ = barrier.1.send(Err(why));
            }
        }
        let held = self.waiting_routes();
        let (waiting, released): (Vec<_>, Vec<_>) = std::mem::take(&mut self.held_barriers)
            .into_iter()
            .partition(|(routes, ..)| routes.iter().any(|route| held.contains(route)));
        self.held_barriers = waiting;
        for (_, done, scope, heard) in released {
            self.await_ownership(done, None, scope, heard);
        }
    }

    /// Retire every write the host answered from ownership, in one owner turn per workspace,
    /// then tell whoever waited for them.
    fn retire_answered(&mut self) {
        if self.answered.is_empty() {
            return;
        }
        let answered = std::mem::take(&mut self.answered);
        let owner = self.engine.owner();
        for answer in &answered {
            if let Err(error) = owner.sent(answer.workspace, &answer.frame) {
                self.fail_on(FailureKind::Storage, "storage-transaction-failed", error);
            }
            self.sent.remove(&(answer.workspace, answer.id));
        }
        self.reports.change(|status| {
            for answer in &answered {
                let Some((route, _)) = written_to(&answer.frame) else {
                    continue;
                };
                let writes = status.answered.entry(route).or_default();
                match answer.outcome {
                    Ok(order) => {
                        writes.durable = writes.durable.saturating_add(1);
                        writes.last_order = Some(order);
                    }
                    Err(_) => writes.refused = writes.refused.saturating_add(1),
                }
            }
        });
        self.outbound_due = true;
        for AnsweredWrite {
            id,
            outcome,
            withdrawn,
            ..
        } in answered
        {
            let route = match &withdrawn {
                Some(crate::Event::Refused { route, .. }) => Some(route.clone()),
                _ => None,
            };
            if let Some(refused) = withdrawn {
                self.engine.arrivals().landed();
                self.reports.emit(&refused);
            }
            let refusal = outcome
                .err()
                .map(|refusal| format!("the workspace refused the change: {refusal}"));
            let mut heard = false;
            let (waiting, done): (Vec<_>, Vec<_>) = std::mem::take(&mut self.barriers)
                .into_iter()
                .map(|(mut owed, mut refused, complete, scope, hearing)| {
                    if owed.remove(&id)
                        && route
                            .as_ref()
                            .is_none_or(|route| hears(hearing.as_ref(), route))
                    {
                        heard = true;
                        if refused.is_none() {
                            refused.clone_from(&refusal);
                        }
                    }
                    (owed, refused, complete, scope, hearing)
                })
                .partition(|(owed, refused, ..)| !owed.is_empty() && refused.is_none());
            self.barriers = waiting;
            for (_, refused, complete, ..) in done {
                let _ = complete.send(refused.map_or(Ok(()), Err));
            }
            if !heard && let (Some(route), Some(refusal)) = (route, refusal) {
                self.unheard_refusals.insert(route, refusal);
            }
        }
        self.count_ownership();
    }

    /// Send a remote-action frame to device `to`: the host's action service carries it, and its
    /// answer comes back as what the session heard.
    async fn remote_action(&mut self, workspace_id: WorkspaceId, to: [u8; 32], frame: &[u8]) {
        if self.actions.is_none() {
            self.dial_actions().await;
        }
        let Some(link) = self.actions.clone() else {
            self.reports.emit(&Event::Remote(Heard::Undeliverable {
                workspace_id,
                to,
                refusal: tilo_server_protocol::refusal::Refusal::NotReady,
            }));
            return;
        };
        let Some(message) = tilo_actions::remote::RemoteActionFrame::decode(frame)
            .ok()
            .map(|decoded| decoded.message)
        else {
            self.reports.emit(&Event::Remote(Heard::Undeliverable {
                workspace_id,
                to,
                refusal: tilo_server_protocol::refusal::Refusal::Invalid(
                    "the action frame does not decode".into(),
                ),
            }));
            return;
        };
        let signer = Arc::clone(&self.signer);
        let user = self.config.cert.user_public_key;
        let reports = Arc::clone(&self.reports);
        let cert = self.config.cert.clone();
        let commands = self.commands.clone();
        // A request naming no workspace asks the host itself: it proves its device by the
        // invocation it carries, which this device signs, and the link names the host scope.
        let host_scope = workspace_id == HOST_ITSELF;
        n0_future::task::spawn(async move {
            let (scope, message) = if host_scope {
                (
                    String::new(),
                    signed_host_message(message, &cert, signer.as_ref()).await,
                )
            } else {
                let scope = workspace_id.to_string();
                let message =
                    signed_workspace_message(message, &scope, &cert, signer.as_ref()).await;
                (scope, message)
            };
            let asked = Box::pin(ask_with_redial(
                link,
                message,
                dialed_again(&commands),
                |link, message| {
                    let (cert, signer, scope) = (&cert, Arc::clone(&signer), scope.as_str());
                    async move { ask_signing(&link, (cert, signer), scope, to, message).await }
                },
            ))
            .await;
            match asked {
                Ok(frame) => reports.emit(&Event::Remote(Heard::Action {
                    workspace_id,
                    user,
                    from: to,
                    frame,
                })),
                Err(refusal) => reports.emit(&Event::Remote(Heard::Undeliverable {
                    workspace_id,
                    to,
                    refusal,
                })),
            }
        });
    }

    /// Ask the workspace on `workspace_id` for content its records reference.
    fn want_content(&mut self, workspace_id: WorkspaceId, request: &[u8]) {
        // A workspace whose link is not up yet has its ask held for the link's opening: a
        // page asks as it joins, and the link dials behind the join.
        let Some(link) = self.links.get(&workspace_id) else {
            let held = self.wants_held.entry(workspace_id).or_default();
            if !held.iter().any(|waiting| waiting == request) {
                held.push(request.to_vec());
            }
            return;
        };
        if let Ok(message) = neighbour_wire::NeighbourMsg::decode(request) {
            let _ = link.sync.send(message);
        }
    }
}

/// `message`'s invocation signed by this device for the host scope, when it carries none: a
/// request that names no workspace proves its device by the invocation, where no workspace's
/// roster names it. The invitation into a workspace is signed for that workspace
/// ([`tilo_server_protocol::workspaces::invitation_scope`]), so a grant reaching it alone proves
/// its key there. Anything else, and one that cannot be signed, goes as it is.
async fn signed_workspace_message(
    message: tilo_actions::remote::RemoteActionMessage,
    workspace: &str,
    cert: &DeviceCert,
    signer: &dyn tilo_server_client::DeviceSigner,
) -> tilo_actions::remote::RemoteActionMessage {
    use tilo_actions::remote::RemoteActionMessage;
    let RemoteActionMessage::Invoke(mut request) = message else {
        return message;
    };
    if request.signed.is_none()
        && let Ok(signed) = tilo_server_protocol::invocation::sign_invocation(
            workspace,
            &request,
            cert,
            signer,
            tilo_clock::unix_now_ns(),
        )
        .await
    {
        request.signed = Some(Box::new(signed));
    }
    RemoteActionMessage::Invoke(request)
}

async fn signed_host_message(
    message: tilo_actions::remote::RemoteActionMessage,
    cert: &DeviceCert,
    signer: &dyn tilo_server_client::DeviceSigner,
) -> tilo_actions::remote::RemoteActionMessage {
    use tilo_actions::remote::RemoteActionMessage;
    let RemoteActionMessage::Invoke(mut request) = message else {
        return message;
    };
    if request.signed.is_none()
        && let Ok(signed) = tilo_server_protocol::invocation::sign_invocation(
            tilo_server_protocol::workspaces::invitation_scope(&request).unwrap_or_default(),
            &request,
            cert,
            signer,
            tilo_clock::unix_now_ns(),
        )
        .await
    {
        request.signed = Some(Box::new(signed));
    }
    RemoteActionMessage::Invoke(request)
}

/// Answer each request the host passes on over `link`, the actions link this session dialled it
/// on, until the link ends: another device's request addressed to this one, `device`, reached
/// through the host because this device dialled out. Each is answered on its own stream, by the
/// device's own action service ([`crate::Reports::answers`]), which decides it on its own
/// signature as it decides one asked of the device directly; a session with no such service (a
/// page's, an agent's) refuses it at once, so its caller learns and asks the device elsewhere. The
/// link's requests are one run, ended with the link.
async fn answer_passed(
    link: tilo_server_client::link::Link,
    reports: Arc<Reports>,
    device: [u8; 32],
) {
    use tilo_peer_state::transport::{StreamRecv, StreamSend};
    let execution = tilo_actions::remote::ExecutionLease::mint();
    while let Ok((send, recv)) = link.accept_bi().await {
        let (send, recv) = (Box::new(send) as StreamSend, Box::new(recv) as StreamRecv);
        // A page holds no action service of its own: what reaches it through its host is refused.
        #[cfg(target_arch = "wasm32")]
        let _ = (&reports, &execution);
        #[cfg(not(target_arch = "wasm32"))]
        let (answers, execution) = (reports.answers(), execution.clone());
        n0_future::task::spawn(async move {
            #[cfg(not(target_arch = "wasm32"))]
            let answered = match answers {
                Some(answers) => answers.answer_passed(&execution, send, recv).await,
                None => refuse_passed(device, send, recv).await,
            };
            #[cfg(target_arch = "wasm32")]
            let answered = refuse_passed(device, send, recv).await;
            if let Err(error) = answered {
                tracing::warn!(%error, "a request passed on through the host was not answered");
            }
        });
    }
    execution.close();
}

/// Refuse the request `recv` carries on `send`: this device answers nothing passed on to it
/// through its host ([`neighbour_wire::actions::ANSWERS_NONE_PASSED`]).
async fn refuse_passed(
    device: [u8; 32],
    mut send: tilo_peer_state::transport::StreamSend,
    mut recv: tilo_peer_state::transport::StreamRecv,
) -> Result<(), String> {
    use neighbour_wire::actions::{ANSWERS_NONE_PASSED, ActionServiceFrame, unpassed};
    use tilo_actions::remote::{ActionCallError, RemoteActionFrame};
    let bytes = tilo_server_client::frame::read_frame(&mut recv, MAX_ACTION_FRAME)
        .await
        .map_err(|error| error.to_string())?;
    let ActionServiceFrame::Action(signed) =
        postcard::from_bytes(&bytes).map_err(|error| error.to_string())?
    else {
        // Asked which certificate it answers under: a device that answers nothing names none.
        return tokio::io::AsyncWriteExt::shutdown(&mut send)
            .await
            .map_err(|error| error.to_string());
    };
    let refused = ActionCallError::Refused {
        reason: unpassed(device, ANSWERS_NONE_PASSED),
    };
    if let Some(answer) = tilo_actions::remote::refuse(&signed.action().message, refused) {
        let answer = RemoteActionFrame::new(answer)
            .encode()
            .map_err(|error| error.to_string())?;
        tilo_server_client::frame::write_frame(&mut send, &answer)
            .await
            .map_err(|error| error.to_string())?;
    }
    tokio::io::AsyncWriteExt::shutdown(&mut send)
        .await
        .map_err(|error| error.to_string())
}

/// Ask the session for another actions link, for an ask that found the one it held closed.
async fn dialed_again(
    commands: &mpsc::WeakUnboundedSender<Command>,
) -> Option<tilo_server_client::link::Link> {
    let (answer, receipt) = crate::answer();
    commands
        .upgrade()?
        .send(Command::ActionsRedial(answer))
        .ok()?;
    receipt.await.ok().flatten()
}

fn single_send(message: &tilo_actions::remote::RemoteActionMessage) -> bool {
    matches!(message, tilo_actions::remote::RemoteActionMessage::Invoke(request)
        if tilo_session_actions::requires_single_send(request))
}

/// A closed actions link gets one fresh dial. Private reviews and full Mac
/// scans belong to the connection that took them. Keep no retry copy.
async fn ask_with_redial<L, Reply>(
    link: L,
    message: tilo_actions::remote::RemoteActionMessage,
    redial: impl Future<Output = Option<L>>,
    ask: impl Fn(L, tilo_actions::remote::RemoteActionMessage) -> Reply,
) -> Result<Vec<u8>, tilo_server_protocol::refusal::Refusal>
where
    Reply: Future<Output = Result<Vec<u8>, tilo_server_protocol::refusal::Refusal>>,
{
    if single_send(&message) {
        // A device link alone cannot stand in for the signed owner invocation.
        if let tilo_actions::remote::RemoteActionMessage::Invoke(request) = &message
            && request.target.provider == tilo_actions::remote::person_device_context::PROVIDER
            && request.signed.is_none()
        {
            return Err(tilo_server_protocol::refusal::Refusal::Invalid(
                "a signed invocation is required".into(),
            ));
        }
        return ask(link, message).await;
    }
    let answer = ask(link, message.clone()).await;
    if answer.as_ref().err().is_some_and(link_failed)
        && let Some(fresh) = redial.await
    {
        return ask(fresh, message).await;
    }
    answer
}

/// [`ask_action`] as this device, `cert`'s: a governance change the host answers is this
/// device's to sign it signs, when it is the change it asked for, and asks again with it
/// ([`tilo_peer_state::asked_signing::signed_again`]). The answer is then the one to the first
/// ask. A change that waits for its person's yes first is followed here until they answer, and
/// signed then the same way ([`follow_to_signing`]). A signer that does not answer within
/// [`SIGN_WAIT`](tilo_peer_state::asked_signing::SIGN_WAIT) (a passkey nobody touches) signs
/// nothing, and its person reads
/// [`NOT_SIGNED_IN_TIME`](tilo_peer_state::asked_signing::NOT_SIGNED_IN_TIME).
///
/// # Errors
/// As [`ask_action`].
async fn ask_signing(
    link: &tilo_server_client::link::Link,
    (cert, signer): (&DeviceCert, Arc<dyn tilo_server_client::DeviceSigner>),
    workspace: &str,
    to: [u8; 32],
    message: tilo_actions::remote::RemoteActionMessage,
) -> Result<Vec<u8>, tilo_server_protocol::refusal::Refusal> {
    let device = cert.device_public_key;
    // The workspace invocation is already signed. A single-send request cannot be a
    // governance change to sign again, even if the answering host asks it to be.
    if single_send(&message) {
        return ask_action(link, signer, device, workspace, to, message).await;
    }
    let frame = ask_action(
        link,
        Arc::clone(&signer),
        device,
        workspace,
        to,
        message.clone(),
    )
    .await?;
    let tilo_actions::remote::RemoteActionMessage::Invoke(request) = message else {
        return Ok(frame);
    };
    let Some((invocation, mut facts)) = tilo_peer_state::asked_signing::sign_asked_in(&frame)
    else {
        if tilo_peer_state::asked_signing::accepted_change(&request, &frame) {
            let (link, cert, workspace) = (link.clone(), cert.clone(), workspace.to_owned());
            n0_future::task::spawn(async move {
                follow_to_signing(&link, (&cert, signer), &workspace, to, &request).await;
            });
        }
        return Ok(frame);
    };
    // A request that makes several changes (taking back several grants) is asked to sign each in
    // turn.
    loop {
        let asked_again = signed_and_asked(
            link,
            (cert, Arc::clone(&signer)),
            (workspace, to),
            &request,
            &facts,
        )
        .await;
        let answer = match asked_again {
            Ok(answer) => answer?,
            Err(reason) => {
                return Ok(
                    tilo_peer_state::asked_signing::refused_frame(invocation, reason)
                        .unwrap_or(frame),
                );
            }
        };
        match tilo_peer_state::asked_signing::sign_asked_in(&answer) {
            Some((_, next)) if next != facts => facts = next,
            _ => {
                return Ok(tilo_peer_state::asked_signing::answered_as(
                    answer, invocation,
                ));
            }
        }
    }
}

/// `request` signed on `facts` by this device and asked of `to` again: the host's answer, or why
/// this device did not sign.
async fn signed_and_asked(
    link: &tilo_server_client::link::Link,
    (cert, signer): (&DeviceCert, Arc<dyn tilo_server_client::DeviceSigner>),
    (workspace, to): (&str, [u8; 32]),
    request: &tilo_actions::remote::InvokeRequest,
    facts: &tilo_actions::remote::SignFacts,
) -> Result<Result<Vec<u8>, tilo_server_protocol::refusal::Refusal>, String> {
    use tilo_peer_state::asked_signing::{NOT_SIGNED_IN_TIME, SIGN_WAIT};
    let again = n0_future::time::timeout(
        SIGN_WAIT,
        tilo_peer_state::asked_signing::signed_again(
            request,
            facts,
            (cert, signer.as_ref()),
            crate::clock::system_time(tilo_clock::unix_now_ns()),
        ),
    )
    .await
    .unwrap_or_else(|_| Err(NOT_SIGNED_IN_TIME.to_owned()))?;
    let again = tilo_actions::remote::RemoteActionMessage::Invoke(again);
    Ok(ask_action(link, signer, cert.device_public_key, workspace, to, again).await)
}

/// Follow `request`, a change the host accepted to wait for its person's yes, until it ends, or
/// until their yes has the host wait for this device to sign it: signed then, and asked again,
/// and the call ends with what that came to. A link that closes ends the following, and the
/// host ends the call unsigned.
async fn follow_to_signing(
    link: &tilo_server_client::link::Link,
    (cert, signer): (&DeviceCert, Arc<dyn tilo_server_client::DeviceSigner>),
    workspace: &str,
    to: [u8; 32],
    request: &tilo_actions::remote::InvokeRequest,
) {
    use tilo_actions::remote::{
        MAX_REMOTE_WAIT_MS, RemoteActionFrame, RemoteActionMessage, SignFacts, UpdateMark,
    };
    let mut seen = Some(UpdateMark::Accepted);
    loop {
        let observe = RemoteActionMessage::Observe {
            correlation: 0,
            invocation: request.invocation,
            wait_ms: Some(MAX_REMOTE_WAIT_MS),
            seen,
        };
        let device = cert.device_public_key;
        let asked = ask_action(link, Arc::clone(&signer), device, workspace, to, observe).await;
        let Ok(frame) = asked else {
            return;
        };
        let Ok(RemoteActionMessage::Update {
            state: Some(state), ..
        }) = RemoteActionFrame::decode(&frame).map(|frame| frame.message)
        else {
            return;
        };
        if state.is_terminal() {
            return;
        }
        if let Some(facts) = SignFacts::awaited_in(&state.update) {
            if let Err(reason) =
                signed_and_asked(link, (cert, signer), (workspace, to), request, &facts).await
            {
                tracing::warn!(%reason, "this device did not sign the change its person allowed");
            }
            return;
        }
        seen = Some(UpdateMark::of(&state.update));
    }
}

/// Ask `to`, a device of `workspace`, `message` through the host's action service, and answer the
/// frame it replies with. An empty `workspace` asks the host itself: its own operations, which
/// the host admits for a device of its person by the signed invocation the request carries. A
/// scope a host admits a device with no certificate to (`tilo.device`'s tickets) is asked the same
/// way, before the device holds any session there.
///
/// # Errors
///
/// The device could not sign or encode the request, or the link carried no answer.
pub async fn ask_action(
    link: &tilo_server_client::link::Link,
    signer: Arc<dyn tilo_server_client::DeviceSigner>,
    device: [u8; 32],
    workspace: &str,
    to: [u8; 32],
    message: tilo_actions::remote::RemoteActionMessage,
) -> Result<Vec<u8>, tilo_server_protocol::refusal::Refusal> {
    use neighbour_wire::actions::{ActionServiceFrame, DeviceAction, SignedDeviceAction};
    let signed_action = SignedDeviceAction::signed(
        &DeviceAction {
            workspace: workspace.to_owned(),
            request_id: uuid::Uuid::new_v4(),
            source: device,
            target: to,
            message,
            placement: None,
        },
        tilo_clock::unix_now_ns(),
        signer.as_ref(),
    )
    .await
    .map_err(|error| {
        tilo_server_protocol::refusal::Refusal::Other(format!(
            "this device could not sign the action: {error}"
        ))
    })?;
    let bytes = postcard::to_allocvec(&ActionServiceFrame::Action(Box::new(signed_action)))
        .map_err(|error| {
            tilo_server_protocol::refusal::Refusal::Invalid(format!(
                "the action does not encode: {error}"
            ))
        })?;
    let (mut send, mut recv) = link.open_bi().await.map_err(|error| {
        tilo_server_protocol::refusal::Refusal::Other(format!(
            "{LINK_FAILED} opened no stream: {error}"
        ))
    })?;
    tilo_server_client::frame::write_frame(&mut send, &bytes)
        .await
        .map_err(|error| {
            tilo_server_protocol::refusal::Refusal::Other(format!(
                "{LINK_FAILED} did not carry the request: {error}"
            ))
        })?;
    drop(bytes);
    send.finish();
    let answer = tilo_server_client::frame::read_frame(&mut recv, MAX_ACTION_FRAME)
        .await
        .map_err(|error| {
            tilo_server_protocol::refusal::Refusal::Other(format!(
                "{LINK_FAILED} carried no answer: {error}"
            ))
        })?;
    Ok(answer)
}

/// How an ask that carried no answer begins: its link, then the step of it that failed. A host
/// that answered nothing did not say the workspace is unready; the link did not carry the ask.
const LINK_FAILED: &str = "the link to the workspace's host";

/// Whether `refusal` is an ask whose link failed rather than a host's answer about it: what a
/// caller asks again on another link.
fn link_failed(refusal: &tilo_server_protocol::refusal::Refusal) -> bool {
    matches!(
        refusal,
        tilo_server_protocol::refusal::Refusal::Other(why) if why.starts_with(LINK_FAILED)
    )
}

/// How long the host holds one ask about a ticket call before it answers with how it stands.
const TICKET_WAIT_MS: u32 = 20_000;

/// Call one of `tilo.device`'s ticket actions, `action` with `argument`, on the host `link`
/// reaches (`host`, its device key), in the scope a device with no certificate is admitted to
/// ([`tilo_device_identity::login::SCOPE`]), as the key `signer` holds (`device`): a tab that is
/// signing in, or logging in with a ticket, holds no certificate there yet. Answers the action's
/// value once it settled, or the host's refusal in its own words. A call the host takes time over,
/// a certify the person still decides, is followed until `follow_for` passes.
///
/// # Errors
///
/// The device could not sign the call, the link carried no answer, or the call did not settle in
/// time.
pub async fn ask_ticket(
    link: &tilo_server_client::link::Link,
    signer: Arc<dyn tilo_server_client::DeviceSigner>,
    device: [u8; 32],
    host: [u8; 32],
    action: &str,
    argument: serde_json::Map<String, serde_json::Value>,
    follow_for: std::time::Duration,
) -> Result<Result<serde_json::Value, String>, tilo_server_protocol::refusal::Refusal> {
    use tilo_actions::remote::{
        InvokeArgument, InvokeRequest, ReceiptStatus, RemoteActionFrame, RemoteActionMessage,
        RemoteActionTarget,
    };
    use tilo_device_identity::login::{PROVIDER, RESOURCE, SCOPE};
    use tilo_server_protocol::refusal::Refusal;
    let invocation = tilo_actions::InvocationId::new();
    let mut message = RemoteActionMessage::Invoke(InvokeRequest {
        asks: false,
        on_behalf_of: None,
        invocation,
        target: RemoteActionTarget {
            provider: PROVIDER.to_owned(),
            address: tilo_actions::ActionAddress::new(RESOURCE, action),
        },
        argument: InvokeArgument::Json(argument),
        context: None,
        confirmation: None,
        revision: None,
        wait_ms: Some(TICKET_WAIT_MS),
        appearance: None,
        signed: None,
    });
    let until = tilo_clock::now()
        .checked_add(follow_for)
        .unwrap_or_else(tilo_clock::now);
    loop {
        let frame = ask_action(link, Arc::clone(&signer), device, SCOPE, host, message).await?;
        let answer = RemoteActionFrame::decode(&frame)
            .map_err(|error| Refusal::Invalid(format!("the host's answer: {error}")))?
            .message;
        let status = match answer {
            RemoteActionMessage::Receipt(receipt) => receipt.status,
            RemoteActionMessage::Update {
                state: Some(state), ..
            } => state.receipt().status,
            RemoteActionMessage::Update { state: None, .. } => {
                return Err(Refusal::Other("the host forgot the ticket call".to_owned()));
            }
            _ => return Err(Refusal::Invalid("the host answered no receipt".to_owned())),
        };
        match status {
            ReceiptStatus::Completed { output } => {
                return Ok(Ok(output.value.unwrap_or(serde_json::Value::Null)));
            }
            ReceiptStatus::Failed { error } => return Ok(Err(error.message)),
            ReceiptStatus::Rejected { error } => return Ok(Err(error.own_words())),
            ReceiptStatus::Cancelled { message } => {
                return Ok(Err(
                    message.unwrap_or_else(|| "the call was stopped".to_owned())
                ));
            }
            ReceiptStatus::Accepted if tilo_clock::now() < until => {
                message = RemoteActionMessage::Observe {
                    correlation: 0,
                    invocation,
                    wait_ms: Some(TICKET_WAIT_MS),
                    seen: None,
                };
            }
            ReceiptStatus::Accepted => {
                return Err(Refusal::Other(
                    "the ticket call did not settle in time".to_owned(),
                ));
            }
        }
    }
}

/// The one link a device that holds no session with a host keeps to call its ticket actions on
/// ([`ask_ticket`]): every call goes over it, so a page that asks every few seconds (who waits to
/// be signed in) makes one link, not one each. A browser holds a socket for every WebTransport
/// session a page makes, and `WebKit` holds it after the session closed for as long as its
/// network process lives. A link that dropped is dialled again on the next call.
pub struct TicketLink {
    dialer: tilo_server_client::link::Dialer,
    link: tokio::sync::Mutex<Option<tilo_server_client::link::Link>>,
}

impl TicketLink {
    /// Keep a link to the host `host` names, dialled on the first call.
    #[must_use]
    pub fn new(host: tilo_server_client::ServerAddress) -> Self {
        Self {
            dialer: tilo_server_client::link::Dialer::new(host, None),
            link: tokio::sync::Mutex::new(None),
        }
    }

    /// Dial the link without asking an action, so a page's next ask only waits
    /// for its answer. A dial that fails is the caller's to keep quiet: [`Self::ask`]
    /// dials again.
    ///
    /// # Errors
    ///
    /// As [`tilo_server_client::link::Dialer::link`].
    pub async fn warm(&self) -> Result<(), tilo_server_client::LinkError> {
        let mut kept = self.link.lock().await;
        if kept.is_none() {
            *kept = Some(
                self.dialer
                    .link(tilo_server_client::link::Purpose::Actions)
                    .await?,
            );
        }
        drop(kept);
        Ok(())
    }

    /// [`ask_ticket`] over the link kept here, dialling it first when there is none.
    ///
    /// # Errors
    ///
    /// As [`ask_ticket`], and the host not reached.
    pub async fn ask(
        &self,
        signer: Arc<dyn tilo_server_client::DeviceSigner>,
        device: [u8; 32],
        host: [u8; 32],
        action: &str,
        argument: serde_json::Map<String, serde_json::Value>,
        follow_for: std::time::Duration,
    ) -> Result<Result<serde_json::Value, String>, tilo_server_protocol::refusal::Refusal> {
        let mut again = true;
        loop {
            let link = {
                let mut kept = self.link.lock().await;
                if let Some(link) = kept.as_ref() {
                    link.clone()
                } else {
                    let link = self
                        .dialer
                        .link(tilo_server_client::link::Purpose::Actions)
                        .await
                        .map_err(|error| {
                            tilo_server_protocol::refusal::Refusal::Other(error.to_string())
                        })?;
                    *kept = Some(link.clone());
                    link
                }
            };
            let answer = ask_ticket(
                &link,
                Arc::clone(&signer),
                device,
                host,
                action,
                argument.clone(),
                follow_for,
            )
            .await;
            match answer {
                // The kept link dropped: dial it again, once.
                Err(refusal) if again && link_failed(&refusal) => {
                    again = false;
                    link.close("");
                    *self.link.lock().await = None;
                }
                answer => return answer,
            }
        }
    }

    /// Close the kept link.
    pub async fn close(&self) {
        let held = self.link.lock().await.take();
        if let Some(link) = held {
            link.close("");
        }
        self.dialer.close().await;
    }
}

/// Whether `cert`'s device may ask the host certified as `host` to place a
/// workspace: only a device of the host's own person may.
fn places_workspaces(cert: &DeviceCert, host: &DeviceCert) -> bool {
    cert.user_public_key == host.user_public_key
}

/// The state this session's readers read, as the engine's owner holds it.
impl Task {
    /// The members of `workspace_id`'s workspace by person id, with the workspace's name.
    #[allow(
        dead_code,
        reason = "the live session and the diagnostics read it through the members' helpers"
    )]
    fn members(&self, workspace_id: WorkspaceId) -> Option<(String, Option<BTreeSet<String>>)> {
        self.with_workspace(workspace_id, |view| {
            let peer = view.peer();
            let doc = peer.admitted_workspace();
            Ok((
                peer.workspace_id().to_owned(),
                doc.and_then(tilo_peer_state::members::people),
            ))
        })?
        .ok()
    }

    /// What `workspace_id`'s governance calls each of its people, by person (root key, hex).
    fn member_names(&self, workspace_id: WorkspaceId) -> Option<BTreeMap<String, String>> {
        self.with_workspace(workspace_id, |view| {
            let list = view.peer().governance().member_list(tilo_clock::wall())?;
            Ok(list
                .members
                .iter()
                .filter_map(|member| {
                    let person = member.id.person_id()?.to_owned();
                    let name = member.name.trim();
                    (!name.is_empty()).then(|| (person, name.to_owned()))
                })
                .collect())
        })?
        .ok()
    }

    /// Whose each of `workspace_id`'s member devices is, as its governance admitted them: device
    /// (hex) to person (root key, hex).
    fn member_devices(&self, workspace_id: WorkspaceId) -> Option<BTreeMap<String, String>> {
        self.with_workspace(workspace_id, |view| {
            let list = view.peer().governance().member_list(tilo_clock::wall())?;
            Ok(list
                .members
                .iter()
                .filter(|member| !member.removed)
                .filter_map(|member| {
                    let person = member.id.person_id()?.to_owned();
                    let devices = list.devices.get(&member.id)?;
                    Some(
                        devices
                            .iter()
                            .map(move |device| (hex::encode(device), person.clone())),
                    )
                })
                .flatten()
                .collect())
        })?
        .ok()
    }

    /// What each call of `workspace_id` allows, by channel, as the workspace keeps it.
    fn call_rules(
        &self,
        workspace_id: WorkspaceId,
    ) -> Option<BTreeMap<String, collab_types::calls::CallRule>> {
        self.with_workspace(workspace_id, |view| Ok(view.peer().governance().calls()))
            .and_then(Result::ok)
    }

    /// The devices that hold the keys of `route`'s workspace, as the channels' directory names
    /// them.
    fn key_holders(
        &self,
        route: &DocumentRoute,
    ) -> Option<BTreeSet<collab_types::Ed25519PublicKey>> {
        use key_group::KeyDirectory as _;
        let workspace = WorkspaceId::parse(&route.cluster_id)?;
        OwnerDirectory::new(self.engine.owner().to_owned(), true)
            .allowed_devices(workspace, tilo_clock::unix_now())
    }

    /// Where `workspace_id`'s host listens, read off the signed hint the workspace's own
    /// governance keeps for it.
    fn host(&self, workspace_id: WorkspaceId) -> Option<tilo_server_client::ServerAddress> {
        let hint = self
            .with_workspace(workspace_id, |view| {
                let host = view.workspace_host().device_public_key;
                Ok(view
                    .peer()
                    .governance()
                    .keeping_devices()
                    .into_iter()
                    .find(|hint| hint.host.device_public_key == host))
            })?
            .ok()??;
        let payload =
            tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1::from_transport_hint(
                &hint,
            )
            .ok()?;
        let relay = match payload.packet_relay_url.as_str() {
            "iroh:direct" => None,
            url => Some(url.parse().ok()?),
        };
        Some(tilo_server_client::ServerAddress::through(
            payload.endpoint_addr,
            relay,
        ))
    }
}

/// The failure code of an entry the host's action service could not be asked through.
const ENTRY_UNREACHABLE: &str = "not-connected";

/// Why an entry was not answered: the failure code the page reads and what to say.
struct EntryFailure {
    code: &'static str,
    message: String,
}

impl EntryFailure {
    /// The host's action service could not be asked.
    const fn unreachable(message: String) -> Self {
        Self {
            code: ENTRY_UNREACHABLE,
            message,
        }
    }
}

/// The entry's own failure code, as its page reads it: the entry's code, or `not-admitted` when
/// the workspace refused the device the entry let in.
fn refusal_code(refusal: &tilo_server_protocol::entering::EnterRefusal) -> &'static str {
    use tilo_server_protocol::directory::EntryRefusalCode;
    use tilo_server_protocol::entering::EnterRefusal;
    match refusal {
        EnterRefusal::Workspace(_) => "not-admitted",
        EnterRefusal::Entry { refused, .. } => match refused.code {
            EntryRefusalCode::Banned => "banned",
            EntryRefusalCode::Removed => "removed",
            EntryRefusalCode::InvitationOnly => "invitation-only",
            EntryRefusalCode::Full => "full",
            EntryRefusalCode::Refused => "refused",
        },
    }
}

/// The entry's refusal, as the session reports it.
fn refused_entry(refusal: &tilo_server_protocol::entering::EnterRefusal) -> crate::Entry {
    use tilo_server_protocol::entering::EnterRefusal;
    crate::Entry::Refused {
        code: refusal_code(refusal),
        message: refusal.reason().to_owned(),
        retry_after_secs: match refusal {
            EnterRefusal::Entry {
                retry_after_secs, ..
            } => *retry_after_secs,
            EnterRefusal::Workspace(_) => None,
        },
        entry: match refusal {
            EnterRefusal::Entry { refused, .. } => Some(refused.clone()),
            EnterRefusal::Workspace(_) => None,
        },
    }
}

/// The host's `entered` answer as the session's entry state.
fn entry_state(entered: &tilo_server_protocol::entering::Entered) -> crate::Entry {
    use tilo_server_protocol::entering::Entered;
    match entered {
        Entered::Admitted {
            workspace,
            workspace_id,
            name,
            role,
            host,
        } => crate::Entry::Admitted {
            workspace: workspace.clone(),
            workspace_id: *workspace_id,
            name: name.clone(),
            role: *role,
            host: host.clone(),
        },
        Entered::Refused(refusal) => refused_entry(refusal),
        // The entry asks the host again with the admission it signed: no
        // answer it settles on asks for one.
        Entered::Sign { .. } => {
            refused_entry(&tilo_server_protocol::entering::EnterRefusal::Workspace(
                "the host asked for an admission it was sent".into(),
            ))
        }
    }
}

/// Ask the host for this device's fetch proxy token, in `workspace_id`: the
/// token the page sends with each request it makes through the proxy
/// ([`tilo_server_protocol::workspaces::FETCH_GRANT`]), or none when the host
/// serves no proxy or its roster refuses this device.
async fn ask_fetch_grant(
    link: &tilo_server_client::link::Link,
    signer: Arc<dyn tilo_server_client::DeviceSigner>,
    cert: &DeviceCert,
    host: [u8; 32],
    workspace_id: WorkspaceId,
) -> Option<[u8; 32]> {
    use tilo_actions::remote::{ReceiptStatus, RemoteActionFrame, RemoteActionMessage};
    let workspace = workspace_id.to_string();
    let invoke = tilo_server_protocol::workspaces::fetch_grant_invoke(
        &workspace,
        tilo_actions::InvocationId::new(),
    );
    let frame = ask_action(
        link,
        signer,
        cert.device_public_key,
        &workspace,
        host,
        RemoteActionMessage::Invoke(invoke),
    )
    .await
    .ok()?;
    let message = RemoteActionFrame::decode(&frame).ok()?.message;
    let RemoteActionMessage::Receipt(receipt) = message else {
        return None;
    };
    match receipt.status {
        ReceiptStatus::Completed { output } => {
            tilo_server_protocol::workspaces::fetch_grant_token(&output.value.unwrap_or_default())
        }
        _ => None,
    }
}

/// Ask the host to admit this device through `entering`, on the actions link and in the entry
/// scope: an uncertified device reaches nothing else there. Where the host answers that the
/// workspace lets the device in once it signs its own admission
/// ([`Entered::Sign`](tilo_server_protocol::entering::Entered::Sign)), the device takes the
/// workspace's member list from the host's join service (`list_from`), signs its admission on it
/// with its own key ([`tilo_peer_state::own_admission::sign_entry`]) and asks again with it: no
/// host signs anyone in. A host whose member list moved to a newer base while the device signed
/// answers so again, and the device takes what it lacks of the list and signs on it, up to
/// [`SIGN_TRIES`](tilo_server_protocol::entering::SIGN_TRIES) times. The host's last answer, and
/// the member list as the device holds it once admitted, its own admission on it: empty where it
/// signed none.
async fn ask_entry(
    (actions, store): (
        Option<&tilo_server_client::link::Link>,
        Option<Arc<dyn MemberLinks>>,
    ),
    list_from: &entry_list::ListFrom,
    signer: Arc<dyn tilo_server_client::DeviceSigner>,
    cert: DeviceCert,
    host: [u8; 32],
    entering: &tilo_server_protocol::entering::Entering,
) -> Result<(tilo_server_protocol::entering::Entered, Vec<Vec<u8>>), EntryFailure> {
    use tilo_server_protocol::entering::{Entered, SIGN_TRIES, Through};
    let mut answered =
        ask_entry_once(actions, Arc::clone(&signer), cert.clone(), host, entering).await?;
    // What the device signed into the workspace before, as its store keeps it, comes first: it
    // never signs a second change under a number it gave one already, after a restart either.
    let workspace_id = WorkspaceId::parse(&entering.workspace);
    let stored = store.as_ref().zip(workspace_id);
    // A row the workspace refuses or did not take leaves nothing of it there, so the device's
    // next try signs its first change again: one signed for a refused request cannot come
    // first, since every copy holding it would refuse the retry's redemption of the same
    // invitation.
    let forget_refused = || {
        if let Some((store, workspace)) = stored {
            store.forget_own_admission(workspace, &cert.device_public_key);
        }
    };
    let mut list = entry_list::SignedOn::default();
    for _ in 0..SIGN_TRIES {
        let Entered::Sign {
            governance,
            through,
            host: list_at,
        } = answered
        else {
            return Ok((answered, Vec::new()));
        };
        list.take(
            list_from,
            (governance, list_at),
            (&cert, signer.as_ref()),
            entering,
        )
        .await?;
        let invitation = match &through {
            Through::Invitation { invitation, .. } => Some(invitation.as_slice()),
            Through::Entry => None,
        };
        let turn = tilo_peer_state::own_admission::signing_turn(
            &entering.workspace,
            cert.device_public_key,
        )
        .await;
        let own = stored
            .map(|(store, workspace)| store.own_admissions(workspace, &cert.device_public_key))
            .unwrap_or_default();
        let admission = tilo_peer_state::own_admission::sign_entry(
            &entering.workspace,
            (&list.list, &own),
            (invitation, entering.request_id),
            Some(entering.name.as_str()),
            (&cert, signer.as_ref()),
            tilo_clock::wall(),
        )
        .await
        .map_err(|reason| EntryFailure {
            code: "refused",
            message: format!("this device could not sign its own admission: {reason}"),
        })?;
        // Kept before it leaves: a hand-over of the workspace that reaches this device before
        // the host's answer signs on top of it.
        if let Some((store, workspace)) = stored {
            store
                .keep_own_admission(workspace, &cert.device_public_key, &admission)
                .map_err(|reason| EntryFailure {
                    code: "unavailable",
                    message: format!("this device could not keep its own admission: {reason}"),
                })?;
        }
        // Let go before the host is asked: the next signing needs only what is kept.
        drop(turn);
        let with_admission = tilo_server_protocol::entering::Entering {
            through,
            admission: admission.clone(),
            ..entering.clone()
        };
        answered = match ask_entry_once(
            actions,
            Arc::clone(&signer),
            cert.clone(),
            host,
            &with_admission,
        )
        .await
        {
            Ok(answered) => answered,
            Err(failure) => {
                if failure.code == "refused" {
                    forget_refused();
                }
                return Err(failure);
            }
        };
        match &answered {
            // The device is in: its row is the workspace's, and its next admission builds on it.
            Entered::Admitted { .. } => return Ok((answered, list.held(&admission)?)),
            // The entry refused the device under the row it signed: the row is not the
            // workspace's.
            Entered::Refused(_) => {
                forget_refused();
                return Ok((answered, Vec::new()));
            }
            // The member list moved on while the device signed: the row built on what it
            // replaced is not the workspace's, and the device signs again on the list answered.
            Entered::Sign { .. } => forget_refused(),
        }
    }
    Err(EntryFailure {
        code: "refused",
        message: tilo_server_protocol::entering::KEPT_CHANGING.into(),
    })
}

/// One ask of [`ask_entry`]: the host's answer to `entering` as it stands.
async fn ask_entry_once(
    actions: Option<&tilo_server_client::link::Link>,
    signer: Arc<dyn tilo_server_client::DeviceSigner>,
    cert: DeviceCert,
    host: [u8; 32],
    entering: &tilo_server_protocol::entering::Entering,
) -> Result<tilo_server_protocol::entering::Entered, EntryFailure> {
    use tilo_actions::remote::{ReceiptStatus, RemoteActionFrame, RemoteActionMessage};
    let Some(link) = actions else {
        return Err(EntryFailure::unreachable(
            "the host's action service is not reachable".into(),
        ));
    };
    let invoke = tilo_server_protocol::workspaces::entry_invoke(
        entering,
        &cert,
        tilo_actions::InvocationId::new(),
    )
    .map_err(|reason| EntryFailure::unreachable(format!("the entry does not encode: {reason}")))?;
    let frame = ask_action(
        link,
        signer,
        cert.device_public_key,
        tilo_server_protocol::workspaces::ENTRY_SCOPE,
        host,
        RemoteActionMessage::Invoke(invoke),
    )
    .await
    .map_err(|refusal| EntryFailure::unreachable(refusal.to_string()))?;
    let message = RemoteActionFrame::decode(&frame)
        .map_err(|error| {
            EntryFailure::unreachable(format!("the host's answer does not decode: {error}"))
        })?
        .message;
    let RemoteActionMessage::Receipt(receipt) = message else {
        return Err(EntryFailure::unreachable(
            "the host answered no receipt".into(),
        ));
    };
    match receipt.status {
        ReceiptStatus::Completed { output } => {
            tilo_server_protocol::workspaces::entered_reply(&output.value.unwrap_or_default())
                .map_err(EntryFailure::unreachable)
        }
        ReceiptStatus::Rejected { error } => Err(EntryFailure {
            code: "refused",
            message: error.own_words(),
        }),
        ReceiptStatus::Failed { error } => Err(EntryFailure {
            code: "failed",
            message: error.message,
        }),
        ReceiptStatus::Cancelled { message } => Err(EntryFailure {
            code: "cancelled",
            message: message.unwrap_or_else(|| "the host gave the entry up".into()),
        }),
        ReceiptStatus::Accepted => Err(EntryFailure::unreachable(
            "the host did not answer the entry".into(),
        )),
    }
}

/// One request of the workspace join exchange on `link`, the host's join path, which this
/// device proved itself on: a stream of its own, and the host's answer on it.
async fn ask_join(
    link: &tilo_server_client::link::Link,
    request: tilo_workspace_join::JoinTransportRequest,
) -> Result<tilo_workspace_join::JoinTransportResponse, String> {
    use tilo_delivery_protocol::workspace_join::MAX_WORKSPACE_JOIN_RESPONSE_BYTES;
    let unreached = |error: &dyn std::fmt::Display| format!("the host's join service: {error}");
    let bytes = postcard::to_allocvec(&request).map_err(|error| unreached(&error))?;
    let (mut send, mut recv) = link.open_bi().await.map_err(|error| unreached(&error))?;
    tilo_server_client::frame::write_frame(&mut send, &bytes)
        .await
        .map_err(|error| unreached(&error))?;
    send.finish();
    let answer =
        tilo_server_client::frame::read_frame(&mut recv, MAX_WORKSPACE_JOIN_RESPONSE_BYTES)
            .await
            .map_err(|error| unreached(&error))?;
    postcard::from_bytes(&answer).map_err(|error| unreached(&error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_lost_actions_link_never_redials_with_private_review_evidence() {
        use std::sync::Mutex;
        use tilo_actions::remote::person_device_context as context;
        use tilo_actions::remote::{InvokeRequest, RemoteActionMessage, person_initiative as pi};
        use tilo_server_protocol::refusal::Refusal;
        for (target, retry) in [
            (pi::target(pi::PROPOSALS, pi::SNAPSHOT_OPTIONS), false),
            (pi::target(pi::PROPOSALS, pi::SNAPSHOT_CONTEXT), false),
            (pi::target(pi::PROPOSALS, pi::ASSESS), false),
            (pi::target(pi::PROPOSALS, pi::LIST), true),
            (context::target(context::STATUS), true),
        ] {
            let action = target.address.action.as_str();
            let fields = match action {
                pi::ASSESS => [("snapshot".into(), "private-fixture".into())]
                    .into_iter()
                    .collect(),
                pi::SNAPSHOT_CONTEXT => [("lookup".into(), "private-query".into())]
                    .into_iter()
                    .collect(),
                _ => serde_json::Map::new(),
            };
            let request = InvokeRequest::plain(target, fields);
            let id = request.invocation;
            let attempts = Mutex::new(Vec::new());
            let result = ask_with_redial(
                1,
                RemoteActionMessage::Invoke(request),
                async {
                    assert!(retry, "a private review must never dial again");
                    Some(2)
                },
                |link, message| {
                    if let RemoteActionMessage::Invoke(asked) = message {
                        attempts.lock_recover().push((link, asked.invocation));
                    }
                    std::future::ready(if link == 1 {
                        Err(Refusal::Other(format!("{LINK_FAILED} carried no answer")))
                    } else {
                        Ok(vec![])
                    })
                },
            )
            .await;
            if retry {
                assert!(result.is_ok());
                assert_eq!(*attempts.lock_recover(), [(1, id), (2, id)]);
            } else {
                assert!(result.is_err());
                assert_eq!(*attempts.lock_recover(), [(1, id)]);
            }
        }
    }

    #[tokio::test]
    async fn a_lost_actions_link_still_redials_phone_updates_deltas_and_unrelated_syncs() {
        use tilo_actions::remote::{
            InvokeRequest, RemoteActionMessage, person_device_context as context,
        };
        use tilo_server_protocol::refusal::Refusal;
        let body = serde_json::json!({
            "deviceId":"proofs", "platform":"macos", "deviceName":"Studio", "clearDisabled":false,
            "enabledSources":["reminders"], "contentHash":"ab".repeat(32),
            "sections":{"reminders":[{"title":"Send proofs"}]}
        });
        for kind in [
            "phone",
            "delta",
            "ordinary",
            "other-resource",
            "other-provider",
        ] {
            let mut target = context::target(context::SYNC);
            let mut fields = body.clone();
            if kind != "ordinary" {
                fields["transfer"] = serde_json::json!({"id":"daily","count":2,"index":1});
            }
            match kind {
                "phone" => fields["platform"] = serde_json::json!("ios"),
                "delta" => fields["baseHash"] = serde_json::json!("prior"),
                "other-resource" => target.address.resource = "another".into(),
                "other-provider" => target.provider = "other".into(),
                _ => {}
            }
            let request = InvokeRequest::plain(target, fields.as_object().unwrap().clone());
            let id = request.invocation;
            let result = ask_with_redial(1, RemoteActionMessage::Invoke(request), async { Some(2) }, |link, message| {
                assert!(matches!(message, RemoteActionMessage::Invoke(call) if call.invocation == id));
                std::future::ready(if link == 1 {
                    Err(Refusal::Other(format!("{LINK_FAILED} carried no answer")))
                } else {
                    Ok(vec![link])
                })
            }).await;
            assert_eq!(result.unwrap(), [2], "{kind}");
        }
    }

    fn analysis_actions() -> [(&'static str, serde_json::Value); 5] {
        use tilo_actions::remote::person_device_context as context;
        let version = context::ANALYSIS_FULL_VERSION;
        let offer = context::AnalysisOfferRequest::Status { version };
        let submit = context::AnalyzeOnceRequest {
            version,
            approval: context::AnalysisApproval::LearnFromSavedContextOnce,
            offer_id: "ab".repeat(32),
            expires_at_ms: 1_800_000_000_000,
        };
        [
            (
                context::ANALYSIS_OFFER,
                serde_json::to_value(offer).unwrap(),
            ),
            (
                context::ANALYSIS_OFFER,
                serde_json::to_value(context::AnalysisOfferRequest::CheckOrigin {
                    version,
                    check_note_origin: context::NoteOrigin::AppleNotes,
                })
                .unwrap(),
            ),
            (context::ANALYZE_ONCE, serde_json::to_value(submit).unwrap()),
            (
                context::SYNC,
                serde_json::json!({
                    "deviceId":"studio", "deviceName":"Studio", "platform":"macos",
                    "clearDisabled":true, "enabledSources":["reminders"], "contentHash":"ab".repeat(32),
                    "sections":{"reminders":[{"title":"Print proofs"}]}
                }),
            ),
            (
                context::SYNC,
                serde_json::json!({
                    "deviceId":"studio", "deviceName":"Studio", "platform":"macos",
                    "clearDisabled":false, "enabledSources":["reminders","notes"], "contentHash":"ab".repeat(32),
                    "scanRevision":"ef".repeat(32), "transfer":{"id":"proofs","index":1,"count":2},
                    "sections":{"notes":[{"title":"Workshop","excerpt":"Matte paper"}]}
                }),
            ),
        ]
    }

    #[tokio::test]
    async fn analysis_only_sends_the_signed_workspace_call_once() {
        use ed25519_dalek::SigningKey;
        use std::sync::Mutex;
        use tilo_actions::remote::{
            InvokeRequest, RemoteActionMessage, person_device_context as context,
        };
        use tilo_server_protocol::{invocation::verify_invocation, refusal::Refusal};
        use tilo_user_identity::{DeviceCapabilities, sign_device_cert};

        let root = SigningKey::from_bytes(&[3; 32]);
        let key = SigningKey::from_bytes(&[7; 32]);
        let mut cert = DeviceCert {
            user_public_key: root.verifying_key().to_bytes(),
            device_public_key: key.verifying_key().to_bytes(),
            device_label: "Test".into(),
            capabilities: DeviceCapabilities::primary(),
            issued_at_ns: 1,
            expires_at_ns: None,
            signature: [0; 64],
            issuer: None,
        };
        sign_device_cert(&mut cert, &root).unwrap();
        let scope = WorkspaceId::from_u128(1).to_string();
        let other = WorkspaceId::from_u128(2).to_string();
        for (verb, fields) in analysis_actions() {
            let request =
                InvokeRequest::plain(context::target(verb), fields.as_object().unwrap().clone());
            let id = request.invocation;
            let message = RemoteActionMessage::Invoke(request);
            let unsigned = signed_workspace_message(message.clone(), &scope, &cert, &root).await;
            let signed = signed_workspace_message(message, &scope, &cert, &key).await;
            let attempts = Mutex::new(Vec::new());
            let result = ask_with_redial(
                1,
                signed,
                async { panic!("unexpected redial") },
                |link, message| {
                    let RemoteActionMessage::Invoke(mut call) = message else {
                        panic!("expected invocation")
                    };
                    let now = tilo_clock::unix_now_ns();
                    let revoked = RevocationList::new();
                    let verified = verify_invocation(&scope, &call, &revoked, now).unwrap();
                    assert_eq!(verified.device_public_key, cert.device_public_key);
                    assert_eq!(verified.user_public_key, cert.user_public_key);
                    assert_eq!(call.target.address.action, verb);
                    attempts.lock_recover().push((link, call.invocation));
                    assert!(verify_invocation(&other, &call, &revoked, now).is_err());
                    call.target = context::target(context::DISTILL);
                    assert!(verify_invocation(&scope, &call, &revoked, now).is_err());
                    std::future::ready(Err(Refusal::Other(format!(
                        "{LINK_FAILED} carried no answer"
                    ))))
                },
            )
            .await;
            assert!(result.is_err());
            assert_eq!(*attempts.lock_recover(), [(1, id)]);

            let result = ask_with_redial(
                1,
                unsigned,
                async { panic!("unexpected redial") },
                |_, _| async { panic!("unexpected unsigned dispatch") },
            )
            .await;
            assert!(matches!(result, Err(Refusal::Invalid(_))));

            // A status read may reconnect, but it must stay an observation.
            let status = RemoteActionMessage::Observe {
                correlation: 1,
                invocation: id,
                wait_ms: None,
                seen: None,
            };
            let read = signed_workspace_message(status, &scope, &cert, &key).await;
            let observed = ask_with_redial(1, read, async { Some(2) }, |link, message| {
                assert!(matches!(message, RemoteActionMessage::Observe { invocation, .. } if invocation == id));
                std::future::ready(if link == 1 {
                    Err(Refusal::Other(format!("{LINK_FAILED} carried no answer")))
                } else {
                    Ok(vec![2])
                })
            }).await;
            assert_eq!(observed.unwrap(), vec![2]);
        }
    }

    /// A visitor's page joins a workspace of another person's host without asking that host to
    /// place it, which the host refuses to anyone but its own person.
    #[test]
    fn only_the_hosts_person_asks_it_to_place_a_workspace() {
        let cert = |user: u8, device: u8| DeviceCert {
            user_public_key: [user; 32],
            device_public_key: [device; 32],
            device_label: String::new(),
            capabilities: tilo_user_identity::DeviceCapabilities::member(),
            issued_at_ns: 1,
            expires_at_ns: None,
            signature: [0; 64],
            issuer: None,
        };
        let host = cert(1, 2);
        assert!(places_workspaces(&cert(1, 3), &host));
        assert!(!places_workspaces(&cert(4, 5), &host));
    }

    fn status(workspaces: &[(WorkspaceId, bool)]) -> PeerStatus {
        PeerStatus {
            phase: TransportPhase::Connected,
            authenticated: true,
            workspaces: workspaces.iter().copied().collect(),
            ..PeerStatus::connecting([0; 32])
        }
    }

    #[test]
    fn workspaces_not_admitted_within_the_timeout_are_overdue_once_dialled() {
        let since = 1_000;
        let waiting = status(&[
            (WorkspaceId::from_u128(1), true),
            (WorkspaceId::from_u128(2), false),
        ]);
        assert_eq!(
            admission_state(&waiting, None, since + ADMISSION_TIMEOUT_MS),
            Admission::Waiting
        );
        assert_eq!(
            admission_state(&waiting, Some(since), since + ADMISSION_TIMEOUT_MS - 1),
            Admission::Waiting
        );
        assert_eq!(
            admission_state(&waiting, Some(since), since + ADMISSION_TIMEOUT_MS),
            Admission::Overdue
        );
        let admitted = status(&[
            (WorkspaceId::from_u128(1), true),
            (WorkspaceId::from_u128(2), true),
        ]);
        assert_eq!(
            admission_state(&admitted, Some(since), since + ADMISSION_TIMEOUT_MS),
            Admission::Admitted
        );
        assert_eq!(
            admission_state(&status(&[]), Some(since), u64::MAX),
            Admission::Admitted
        );
    }

    #[test]
    fn a_changed_server_stops_the_page_and_a_proxys_page_never_counts() {
        let code = |error| match refusal(&error) {
            Refusal::Final(code, _) => code,
            Refusal::Unexplained => "unexplained",
            Refusal::Reachability => "reachability",
            Refusal::NotAdmitted => "not-admitted",
        };
        assert_eq!(code(LinkError::ServerChanged), "host-changed");
        assert_eq!(
            code(LinkError::Malformed("unexpected end of input".into())),
            "reachability"
        );
        assert_eq!(
            code(LinkError::Unavailable("status 502".into())),
            "reachability"
        );
        assert_eq!(code(LinkError::Sign("locked".into())), "reachability");
        assert_eq!(code(LinkError::Refused("io: closed".into())), "unexplained");
        // A workspace's refusal of the entry's device asks again on its governance: the session
        // keeps its other workspaces and reads why beside them.
        assert_eq!(
            code(LinkError::Refused(NOT_ADMITTED.0.into())),
            "not-admitted"
        );
        assert!(matches!(
            refusal(&LinkError::Refused(NOT_ADMITTED.0.into())),
            Refusal::NotAdmitted
        ));
        // A workspace that has not admitted the device its entry let in is asked again on its
        // governance, so the session keeps its other workspaces; another typed refusal keeps its
        // code for the session to stop on.
        let said = LinkError::RefusedTyped(NOT_ADMITTED.0, "gone".into());
        assert!(matches!(refusal(&said), Refusal::NotAdmitted));
        assert_eq!(said.to_string(), "the server refused: gone");
        let deleted = LinkError::RefusedTyped("workspace-deleted", "gone".into());
        assert!(matches!(
            refusal(&deleted),
            Refusal::Final("workspace-deleted", _)
        ));
    }

    /// A dial the host ends with a key its person's root retired is the one refusal it says
    /// typed: the session stops with `device-revoked` rather than trying the host again.
    #[test]
    fn a_dial_the_host_ends_with_a_retired_key_is_the_removal_it_says() {
        let entry = tilo_user_identity::RevocationEntry {
            user_public_key: [1; 32],
            revoked_device_public_key: [2; 32],
            revoked_at_ns: 7,
            reason: tilo_user_identity::RevocationReason::Retired,
            signature: [3; 64],
        };
        let refused = dialed_refusal(tilo_server_protocol::refusal::Refusal::Revoked(Box::new(
            entry,
        )));
        assert!(matches!(refused, LinkError::DeviceRevoked), "{refused:?}");
        assert!(stops_session(&refused));
        let removed = dialed_refusal(tilo_server_protocol::refusal::Refusal::DeviceRevoked);
        assert!(
            matches!(removed, LinkError::DeviceRevoked),
            "a removal told without its entry is the same removal: {removed:?}"
        );
        assert!(stops_session(&removed));
        let other = dialed_refusal(tilo_server_protocol::refusal::Refusal::Offline);
        assert!(!stops_session(&other));
        assert!(
            matches!(refusal(&other), Refusal::Unexplained),
            "another refusal is the host's words, tried again"
        );
    }

    /// A page that lists nobody says why: each workspace's live session names what it
    /// waits for.
    #[test]
    fn a_live_session_that_was_not_reached_is_named_in_the_channel_diagnostics() {
        let mut live_sessions = live_session::LiveSessions::default();
        live_sessions.later(WorkspaceId::from_u128(7), 12_000);
        assert!(live_sessions.describe().contains("not joined"));
        assert_eq!(live_sessions.missed(WorkspaceId::from_u128(7)), 1);
        assert_eq!(
            live_sessions.missed(WorkspaceId::from_u128(7)),
            live_session::MISSES_BEFORE_NOTE
        );
        live_sessions.refused(WorkspaceId::from_u128(7), 60_000);
        assert!(live_sessions.describe().contains("does not admit"));
        let mut unasked = live_session::LiveSessions::default();
        unasked.note_unasked(
            WorkspaceId::from_u128(8),
            "This page holds no channel keys for its workspace yet.",
        );
        assert!(unasked.describe().contains("not asked"));
        unasked.began(WorkspaceId::from_u128(8), 1_000, 1, &BTreeSet::new());
        assert!(!unasked.describe().contains("not asked"));
    }
}
