//! What a host serves the broker, on every host: the services a role installs, the data that
//! travels with them, and what the broker answers an app's call from.
//!
//! Which process answers a service is that host's own — this desktop's broker over its app
//! sockets, the page over the apps it runs in process. Every trait here names only what a role
//! installs and reads, never how a host carries it out.

use std::sync::Arc;

use tilo_desktop_model::{Layout, Workspace, WorkspaceId};

mod agent_sessions;
mod own_device;
mod resource_requests;
mod workspace_memberships;
mod workspace_nodes;

pub use agent_sessions::{
    AGENT_SESSION_PREFIX, AgentRoster, AgentSessions, AgentStep, GoingSession, ListedAgent,
    is_agent_session,
};
pub use own_device::{OwnDeviceActions, OwnDeviceOutcome};
pub use resource_requests::{
    Decided, DeviceSelf, FilesConfirm, FilesEntry, FilesItems, FilesPutCall, KEYLESS_AGENT,
    LandedInvocations, ResourceAnswer, ResourceRequestContext, ResourceServices,
};
pub use workspace_memberships::{WorkspaceMemberships, WorkspaceStatusFuture};
pub use workspace_nodes::{WorkspaceNodeActions, WorkspaceNodeAsk, WorkspaceNodeOutcome};

/// Current native device identity, installed only by the authenticated host.
/// This Rust capability is never exposed through a wire request.
pub trait LocalPersonServices: Send + Sync {
    /// Derive the real local certificate for this person and current workspace.
    fn certificate(
        &self,
        workspace: &str,
        person: &str,
    ) -> Result<tilo_user_identity::DeviceCert, String>;

    /// [`Self::certificate`] for an action the person at this device starts, which the host answers
    /// once its identity names them: a login reads the identity directory as its files land, and an
    /// action asked in that moment waits here for it, woken by the identity store's own
    /// announcement, instead of being refused for an identity that is on its way. A host whose
    /// identity is not on its way answers as [`Self::certificate`] does.
    fn certificate_when_named(
        &self,
        workspace: &str,
        person: &str,
    ) -> Result<tilo_user_identity::DeviceCert, String> {
        self.certificate(workspace, person)
    }
}

/// Reads the host's committed authority in place; mutations go back to that host, and this owns
/// no replica or persistence.
///
/// Policy questions borrow the committed tree rather than copying it: in the compositor a copy is
/// taken under the tree lock the render loop writes through, so one admission asks once.
pub trait WorkspaceAuthority: Send + Sync {
    /// Run `read` once against the committed workspace tree, borrowed. `read` must not block,
    /// await or serialize: a host may hold its tree lock while it runs.
    ///
    /// # Errors
    ///
    /// A message when the committed authority cannot be read; `read` is then not called.
    fn with_tree(&self, read: &mut dyn FnMut(&Layout)) -> Result<(), String>;

    /// As [`Self::with_tree`], for exactly `workspace` (`None` when this host has none). A host
    /// whose workspaces are not one tree overrides it to look up only that one.
    fn with_workspace(
        &self,
        workspace: &str,
        read: &mut dyn FnMut(Option<&Workspace>),
    ) -> Result<(), String> {
        self.with_tree(&mut |tree| read(workspace_in(tree, workspace)))
    }

    /// An owned copy of the committed workspace tree, for the few callers
    /// that must keep one past the read. Never on an admission path.
    fn snapshot(&self) -> Result<Layout, String> {
        let mut copy = None;
        self.with_tree(&mut |tree| copy = Some(tree.clone()))?;
        copy.ok_or_else(|| UNANSWERED.to_owned())
    }

    /// Whether every write the broker's membership and context checks read here (this tree, the
    /// device fleet, the identity registry, the owner's task store) is announced, so the broker
    /// re-checks on the announcement instead of every second. The default keeps that re-check: a
    /// host that announces nothing must not have a revocation go unenforced.
    fn announces_policy_changes(&self) -> bool {
        false
    }

    /// What each app installed on this device is called, in every language its package names it
    /// in: what a window names another app's changes by, sent with the workspace's people's
    /// names. Presentation only; the default names none.
    fn installed_apps(&self) -> Vec<collab_types::history::NamedApp> {
        Vec::new()
    }

    /// The device revocations `workspace`'s document records, against which who saved a shortcut
    /// is proven. `None` when this host holds no document of the workspace.
    fn workspace_revocations(
        &self,
        _workspace: &str,
    ) -> Option<tilo_user_identity::RevocationList> {
        None
    }

    /// The certificate `workspace`'s identities hold for `device`, verified against its person's
    /// root and not revoked: whose device it is and what it is called, as the workspace proves
    /// it. `None` when this host holds no document of the workspace, or the workspace proves
    /// nothing of the device; a list of the devices keeping a workspace never stands in for it.
    fn verified_device(
        &self,
        _workspace: &str,
        _device: &[u8; 32],
    ) -> Option<tilo_user_identity::DeviceCert> {
        None
    }

    /// The registries `workspace`'s document says it fetches apps from, as its `registry.list`
    /// reading answers them (`{"registries": [...]}`). `None` when this host holds no document
    /// of the workspace: nothing is a registry of it here.
    fn package_registries(&self, _workspace: &str) -> Option<serde_json::Value> {
        None
    }

    /// What was kept of the work done once in `workspace` under every lease whose id starts
    /// with `prefix`, as each lease's answer. Empty when this host holds no document of the
    /// workspace.
    fn done_under(&self, _workspace: &str, _prefix: &str) -> Vec<serde_json::Value> {
        Vec::new()
    }

    /// The records of `app` that `workspace`'s documents hold here, by their ids: what a window
    /// of the app opened later is told exists. Empty when this host holds no document of the
    /// workspace.
    fn app_records(&self, _workspace: &str, _app: &str) -> Vec<String> {
        Vec::new()
    }
}

const UNANSWERED: &str = "workspace authority did not answer";

#[must_use]
pub fn workspace_in<'a>(tree: &'a Layout, workspace_id: &str) -> Option<&'a Workspace> {
    tree.workspaces
        .iter()
        .find(|workspace| workspace.id().to_string() == workspace_id)
}

impl dyn WorkspaceAuthority {
    /// One policy sample of the whole tree: `decide` runs once on the
    /// borrowed committed tree and its answer is returned.
    pub fn decide_in_tree<R>(&self, decide: impl FnOnce(&Layout) -> R) -> Result<R, String> {
        let mut decide = Some(decide);
        let mut answer = None;
        self.with_tree(&mut |tree| {
            if let Some(decide) = decide.take() {
                answer = Some(decide(tree));
            }
        })?;
        answer.ok_or_else(|| UNANSWERED.to_owned())
    }

    /// One policy sample of one workspace: `decide` runs once on the borrowed
    /// committed workspace of exactly `workspace` and its answer is returned.
    pub fn decide_in_workspace<R>(
        &self,
        workspace: &str,
        decide: impl FnOnce(Option<&Workspace>) -> R,
    ) -> Result<R, String> {
        let mut decide = Some(decide);
        let mut answer = None;
        self.with_workspace(workspace, &mut |workspace| {
            if let Some(decide) = decide.take() {
                answer = Some(decide(workspace));
            }
        })?;
        answer.ok_or_else(|| UNANSWERED.to_owned())
    }
}
pub type WorkspaceAuthorityHandle = Arc<dyn WorkspaceAuthority>;

/// Where the view of a launched app opens: next to where the actor that
/// needs it already is, so the person and every actor keep their place. It
/// is where a window the launch starts stands, never a request for another
/// one: a launch of an app the host already shows brings that window
/// forward, and the place has nothing to say about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaunchPlace {
    /// Where the person on this device is looking: their own invocation,
    /// from the palette, a chord or a click.
    Focus,
    /// Beside the view of `app_id` the actor works in, wherever it is.
    Beside { app_id: String },
    /// Beside where the person is looking, without taking their focus: a view with none of its
    /// own to open beside.
    Aside,
}

#[derive(Clone)]
pub struct LaunchableApplication {
    pub package_id: String,
    pub display_name: String,
    /// A host application Tilo did not package: it runs outside every Tilo
    /// sandbox, with the user's own files, and publishes no typed actions.
    pub unconfined: bool,
    /// What its signed manifest offers while it is not running (`[[offers]]`); invoking one
    /// launches it and its published action admits the invocation.
    pub offers: Vec<tilo_app_package::manifest::OfferedAction>,
    /// The host capabilities its signed manifest declares (`[capabilities]`) that the host
    /// decides grants on (`settings_store::workspace::SET_EVERY_SETTING`).
    pub capabilities: Vec<String>,
    /// What its signed package publishes, in the form it is kept by
    /// (`collab_types::surface::canonical`), when the host can read it: the types an
    /// agent generates for the app before it ever opens.
    pub surface: Option<String>,
}
impl LaunchableApplication {
    /// What `offer`, one of [`Self::offers`], publishes while the app is closed.
    #[must_use]
    pub fn offered(
        &self,
        offer: &tilo_app_package::manifest::OfferedAction,
    ) -> tilo_actions::ActionDescriptor {
        use tilo_app_package::manifest::{OfferKind, OfferOperation};
        let asked = offer.asked();
        let asks: Vec<tilo_actions::published::OfferParam<'_>> = asked
            .iter()
            .map(|param| tilo_actions::published::OfferParam {
                name: &param.name,
                ty: &param.ty,
                description: param.description.as_deref(),
            })
            .collect();
        let declared = tilo_actions::published::Offer {
            resource: &offer.resource,
            resource_kind: offer.resource_kind(),
            action: &offer.action,
            label: &offer.label,
            description: offer.description.as_deref(),
            kind: match offer.kind {
                OfferKind::Read => tilo_actions::ActionKind::Read,
                OfferKind::Undoable => tilo_actions::ActionKind::Undoable,
                OfferKind::Outside => tilo_actions::ActionKind::Outside,
            },
            operation: match offer.operation {
                OfferOperation::Document => tilo_actions::OperationKind::Document,
                OfferOperation::Effect => tilo_actions::OperationKind::Effect,
                OfferOperation::View => tilo_actions::OperationKind::View,
            },
            confirm: offer.confirm,
            asks,
            keywords: offer.keywords.iter().map(String::as_str).collect(),
            icon: offer.icon.as_deref(),
        };
        tilo_actions::ActionDescriptor::offered(&declared, &self.display_name)
    }
}

/// The application a launcher-authenticated connection belongs to, and its workspace: launch
/// content is read only through this scope, since holding a hash is not access.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchScope {
    pub app_id: String,
    pub workspace_id: String,
}

/// What a launch opens: the lowercase BLAKE3 `hash` of content-addressed bytes (empty for a
/// plain launch) and the application that asked, whose scope the bytes are read through.
#[derive(Clone, Copy, Debug)]
pub struct LaunchContent<'a> {
    pub hash: &'a str,
    pub caller: Option<&'a LaunchScope>,
    /// The person who opened the app, when they may change the workspace: the host records them
    /// granting it authorship. `None` launches a viewer.
    pub author: Option<&'a str>,
}

/// Original host-retained facts for one authenticated live launch.
#[derive(Clone, Debug)]
pub struct AuthenticatedApplicationLaunch {
    pub continuation_instance: Option<u64>,
    /// The ticket that launch answered ([`Launched::Started`]), from the host's own launch
    /// record. Correlation only, never authority.
    pub launch_ticket: Option<u64>,
    /// The host made this connection for an instance with no window: it takes the app's actions
    /// on its records, never an `open`, which shows something.
    pub windowless: bool,
    /// The caller the host opened this instance's view for, when the device's dispatch admitted
    /// one (a member, a member's agent, a visitor at a page) rather than a person at a window of
    /// the host's own. What the instance writes outside an invocation it serves is that
    /// caller's, limited to what they may do, and it reads only what they may read. The connection
    /// itself is the instance's, which the device runs for the workspace.
    pub opened_for: Option<tilo_actions::remote::Caller>,
    /// The certificate the link that opened the view for [`Self::opened_for`] verified, when a
    /// page of a person's browser opened it: the evidence the view's calls carry, so a host action
    /// it reaches is that person's on that key, never the host's own. `None` keeps the view's
    /// calls on the connection's own admission.
    pub opened_with: Option<tilo_user_identity::DeviceCert>,
}

/// What [`LauncherServices::launch_content`] started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Launched {
    /// A new instance whose connection presents `ticket` when authenticated, so the launch names
    /// the instance it started without guessing.
    Started { ticket: u64 },
    /// Something no connection names: an app another device opens, a host application, a launcher
    /// keeping no tickets.
    Unconfirmed,
}

/// Content-free progress of the existing executing-process ownership handshake.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecutingBindingPhase {
    Started,
    Challenge,
    Answer,
    Admitted,
    Refused,
    /// The launch exited before the app answered. The binding waits for the
    /// answer, not for a clock, so this is how an unanswered binding ends.
    Abandoned,
}

/// How a start of an app with no window ends: `Ok` once it runs, why not once it ended before it
/// took a call; a sender dropped unsent is a host that stopped starting it.
pub type WindowlessStart = tokio::sync::oneshot::Receiver<Result<(), String>>;

pub trait LauncherServices: Send + Sync {
    /// Bind an optional diagnostic observation to the host's current exact
    /// launcher task. The returned ID is correlation only, never authority.
    fn begin_executing_binding_observation(&self, _launcher_pid: u32) -> Option<u64> {
        None
    }
    /// Optional host-side observation only. It grants no authority and receives
    /// neither challenge bytes nor credentials, document or application output.
    fn observe_executing_binding(&self, _observation: u64, _phase: ExecutingBindingPhase) {}
    fn applications(&self) -> Vec<LaunchableApplication>;
    /// The same installed entries as `applications`, narrowed to an exact ID.
    /// Hosts may avoid constructing unrelated entries. This is discovery only;
    /// the broker still decides which rows the caller may see or invoke.
    fn applications_for(&self, app_id: &str) -> Vec<LaunchableApplication> {
        self.applications()
            .into_iter()
            .filter(|app| app.package_id == app_id)
            .collect()
    }
    /// Launches `app` into `workspace`, its view of `record` (else the
    /// record it opens by default) opening at `place`.
    fn launch(
        &self,
        app: &str,
        workspace: &Workspace,
        record: Option<&str>,
        place: &LaunchPlace,
    ) -> Result<(), String>;
    /// Launch `app` into `workspace` at `place`, opening the
    /// content-addressed bytes `content` names read-only, read through the
    /// calling application's own scope. An empty hash is a plain launch. A
    /// host that cannot stage content refuses one.
    ///
    /// Answers what it started: a ticket the started instance presents when
    /// it connects, where the host keeps one.
    fn launch_content(
        &self,
        app: &str,
        workspace: &Workspace,
        content: LaunchContent<'_>,
        place: &LaunchPlace,
    ) -> Result<Launched, String> {
        if content.hash.is_empty() {
            self.launch(app, workspace, None, place)
                .map(|()| Launched::Unconfirmed)
        } else {
            Err("opening launch content is unsupported on this host".into())
        }
    }
    fn attest_process(&self, pid: u32, app: &str, workspace: &str) -> bool;
    /// Have an instance of `app` with no window run in `workspace`, started now
    /// unless one runs there already, to take an invocation of the app's
    /// actions on `record`: what a closed app gets in place of a window for an
    /// action that shows nothing. `caller` is who asked, when the instance runs
    /// for one: the caller the app's view reads for, whose grants its reads are
    /// decided by. `Some` when this host runs one there: how its start ends,
    /// which the action waits on with its delivery; `None` when it runs none of
    /// `app` (its actions then launch it as before). It ends with the session.
    ///
    /// # Errors
    /// Why the instance this host runs of `app` there failed.
    fn windowless(
        &self,
        app: &str,
        workspace: &str,
        record: Option<&str>,
        caller: Option<&tilo_actions::remote::Caller>,
    ) -> Result<Option<WindowlessStart>, String> {
        let _ = (app, workspace, record, caller);
        Ok(None)
    }
    /// Snapshot the original launch facts while admitting this connection.
    /// Unsupported launchers retain no private window-instance authority.
    /// `window_instance` is the window the connection says it was made for:
    /// a host that makes connections for its own windows keys their launch
    /// records by it; a launched process's record names its own.
    fn authenticated_launch(
        &self,
        pid: u32,
        app: &str,
        workspace: &str,
        window_instance: Option<u64>,
    ) -> Result<Option<AuthenticatedApplicationLaunch>, String> {
        let _ = window_instance;
        if !self.attest_process(pid, app, workspace) {
            return Ok(None);
        }
        Ok(Some(AuthenticatedApplicationLaunch {
            continuation_instance: None,
            launch_ticket: None,
            windowless: false,
            opened_for: None,
            opened_with: None,
        }))
    }

    /// Admit kernel-attested executing ownership only beneath this exact launch; it grants no new
    /// identity or filesystem permissions.
    #[cfg(target_os = "linux")]
    fn attest_executing_process(
        &self,
        launcher_pid: u32,
        peer: &runtime_portal::process_binding::ExecutingPeer,
        app: &str,
        workspace: &str,
    ) -> bool {
        let _ = (launcher_pid, peer, app, workspace);
        false
    }
    /// An action invocation reached `app` in `workspace`. A person, an agent or
    /// another device drives an app through its actions as much as through
    /// keys and clicks, so a window the app closes after one was closed on
    /// request, not lost.
    fn note_acted_on(&self, app: &str, workspace: &str) {
        let _ = (app, workspace);
    }
    /// Whether [`Self::close`] can close applications on this host.
    fn closes_applications(&self) -> bool {
        false
    }
    /// Ask every window of `app` in `workspace` to close the way a person
    /// closing it would. The next launch starts a fresh process, which picks
    /// up permissions granted since the last one.
    fn close(&self, app: &str, workspace: &Workspace) -> Result<(), String> {
        let _ = (app, workspace);
        Err("closing applications is unsupported on this host".into())
    }
}

/// One host-owned workspace governance action, already admitted to the remote-action vocabulary:
/// the broker mints `invocation`, the service checks the caller's authority and applies it.
pub struct WorkspaceGovernanceRequest<'a> {
    /// Direct local origin, excluding a Shortcut or an on-behalf-of run.
    /// Installed by the broker, never decoded from action arguments.
    pub local_device: bool,
    /// The original run's live ownership, when the caller belongs to a run.
    pub execution_lease: Option<tilo_actions::remote::ExecutionLease>,
    pub workspace: &'a str,
    pub actor: &'a crate::actor::BrokerActor,
    pub resource: &'a str,
    pub action: &'a str,
    pub argument: Option<&'a str>,
    /// Legacy JSON confirmation evidence (`{"confirm": true}` or
    /// `{"confirmation_phrase": ...}`).
    pub confirmation: &'a serde_json::Value,
    pub invocation: tilo_actions::InvocationId,
}

/// The terminal answer of an asynchronous workspace owner action.
pub type WorkspaceGovernanceOutcome =
    Result<tilo_actions::ActionOutput, Box<tilo_actions::ActionFailure>>;

/// The workspace governance (permission profiles) of a host that holds the workspace's
/// capability authority, offered under the workspace provider.
pub trait WorkspaceGovernanceServices: Send + Sync {
    /// The application id governance actions are checked against.
    fn app_id(&self) -> &str;
    /// Whether `action` is one of this service's governance actions.
    fn handles(&self, action: &str) -> bool;
    /// Every governance action of `workspace`, before the caller's
    /// permission check.
    fn descriptors(&self, workspace: &Workspace) -> Vec<tilo_actions::ActionDescriptor>;
    /// Whether this owner action takes canonical descriptor admission and broker-checked
    /// confirmation; a service keeps its own semantics unless it opts in.
    fn requires_descriptor_admission(&self, _action: &str) -> bool {
        false
    }
    /// Validate and apply one governance action, recording its effect.
    fn invoke(&self, _request: &WorkspaceGovernanceRequest<'_>) -> Result<(), String> {
        Err("this owner action requires asynchronous execution".into())
    }

    /// Start a potentially asynchronous owner action without blocking the API.
    /// The default preserves synchronous governance implementations.
    fn start(
        &self,
        request: &WorkspaceGovernanceRequest<'_>,
    ) -> Result<tilo_actions::remote::Pending<WorkspaceGovernanceOutcome>, String> {
        self.invoke(request)?;
        Ok(tilo_actions::remote::Pending::ready(Ok(
            tilo_actions::ActionOutput::default(),
        )))
    }
}
/// The device's own keyboard shortcuts, as the host that owns their labels describes them. The
/// broker loads the keymap, offers it only on this machine, and checks each action under
/// [`Self::app_id`].
pub trait KeyboardShortcutServices: Send + Sync {
    /// The application id keyboard shortcut actions are checked against.
    fn app_id(&self) -> &str;
    /// Whether `resource` is the shortcut catalogue or one of its entries.
    fn is_resource(&self, resource: &str) -> bool;
    /// The catalogue rows under workspace provider `provider` for `keymap`.
    fn catalogue_rows(
        &self,
        provider: &str,
        keymap: &settings_store::hardware::ShortcutConfig,
    ) -> Vec<tilo_actions::remote::CatalogueRow>;
    /// The action `address` names in `keymap`, when there is one.
    fn descriptor(
        &self,
        keymap: &settings_store::hardware::ShortcutConfig,
        address: &tilo_actions::ActionAddress,
    ) -> Option<tilo_actions::ActionDescriptor>;
    /// Decode `argument` for `address` and answer it from `keymap`.
    fn apply(
        &self,
        keymap: &settings_store::hardware::ShortcutConfig,
        address: &tilo_actions::ActionAddress,
        argument: Option<&str>,
    ) -> Result<tilo_actions::ActionOutput, Box<tilo_actions::ActionFailure>>;
}

/// Encoded bytes one application's search index change may take: the bound
/// `ui::search::index_publication::MAX_DELTA_BYTES` publishers chunk to.
pub const MAX_SEARCH_INDEX_DELTA_BYTES: usize = 512 * 1024;

/// The session's persistent search index of applications' content, kept after an app closes so
/// what it holds stays findable whether or not it runs.
pub trait SearchIndexServices: Send + Sync {
    /// Apply one change to the entries `app` published in `workspace` from `record`. `delta` is an
    /// encoded `ui::search::index_publication::IndexDelta` of at most
    /// [`MAX_SEARCH_INDEX_DELTA_BYTES`], which the host decodes and bounds.
    fn publish(
        &self,
        workspace: WorkspaceId,
        app: &str,
        record: &str,
        delta: &[u8],
    ) -> Result<(), String>;
}

/// The scope component content puts are kept under in a workspace's content
/// store: neutral, no application's. The store reads by workspace, so every app
/// of the workspace reads what was put there once an action hands it the
/// reference.
pub const CONTENT_PUT_SCOPE: &str = "tilo.content";

/// The device content store, as the content put API writes to it
/// (`tilo_actions::remote::ContentPuts`). Actions carry intent and
/// references; bytes travel by session transport into the content store.
pub trait ContentStoreServices: Send + Sync {
    /// The most bytes one piece of content may have.
    fn max_bytes(&self) -> u64;
    /// Open an upload kept for `workspace` under [`CONTENT_PUT_SCOPE`].
    fn begin(&self, workspace: &str) -> Result<Box<dyn ContentSink>, String>;

    /// Whether `workspace` still holds `hash`: content it put there that no one
    /// has dropped since. A compaction of the content put attributions keeps
    /// the ones this answers `true` for and drops the rest, so the log stays
    /// as long as the content it describes is worth attributing. A store that
    /// cannot tell keeps the attribution. A content put's `have` answers it as
    /// well, so a store that is asked one answers what it keeps.
    fn holds(&self, workspace: &str, hash: &str) -> bool {
        let _ = (workspace, hash);
        true
    }

    /// Hand `workspace` the content `hash` that `app` keeps there as its own: what an action of
    /// the app answered its caller, who reads it back from the workspace's put content by its
    /// reference. Whether the workspace holds it now; `false` when the app keeps no such content
    /// and the workspace none either. A store that keeps no app's content hands nothing over.
    ///
    /// # Errors
    ///
    /// The store could not copy content the app keeps.
    fn hand_over(&self, workspace: &str, app: &str, hash: &str) -> Result<bool, String> {
        let _ = app;
        Ok(self.holds(workspace, hash))
    }
}

/// One upload into the content store. Dropped unfinished, it stores
/// nothing.
pub trait ContentSink: Send {
    /// Hand the store the next bytes.
    fn append(&mut self, bytes: &[u8]) -> Result<(), String>;
    /// Store what was appended, recording the workspace's reference to it, and
    /// answer its hash (lowercase BLAKE3 hex) and length.
    fn finish(self: Box<Self>) -> Result<(String, u64), String>;
}
