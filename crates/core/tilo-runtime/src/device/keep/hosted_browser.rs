//! A hosted workspace's Browser: a window that runs in the workspace's own
//! VM, reached through this host.
//!
//! The relay runs no apps. Browser's page actions exist only on a live
//! Browser window, so a workspace hosted here opens Browser by starting a
//! the device daemon in the workspace's VM, the one its Linux programs run in
//! (`docs/hosted-browser.md`). That daemon is a device this host places for
//! the workspace's person: the host certifies its key with its own for the
//! VM's two records alone, and it opens the Browser window on the record the
//! open made, so the window is live and published like any other.
//!
//! This module is what the server does about it:
//!
//! - **Place** ([`HostedBrowsers::place`]): the workspace's open of Browser
//!   (`app.so.tilo.browser#open`) reaches this host as a provider on its
//!   device's one dispatch ([`HostedBrowsers::provide_in`]); it serves a
//!   ticket for the VM's daemon to join with ([`placement`]), asks the
//!   hosted-VM service to start it ([`BrowserSessions::start`]) with that
//!   material, and remembers the window it answered. This host certifies the
//!   daemon's key at once, as one of the person's devices or under the
//!   placement grant they gave it, and renews the certificate while the
//!   session runs ([`HostedBrowsers::renew_placed`]). A host with neither
//!   refuses to place, in words. The daemon's device is listed by no device
//!   and takes no key of the workspace's. The open answers once the window is
//!   live; a second open attaches to the same session.
//! - **Route** ([`HostedBrowsers::route`]): an action addressed to that
//!   window reaches this host (an agent's calls go to the workspace's
//!   host device) through the same registry, which answers the window's
//!   provider, and is handed to the device holding the window, stamped
//!   with the caller, so it runs there as the caller's: History records the
//!   agent's run for the person it acts for. The server runs none of it. A
//!   listing of the window is handed over the same way, and a listing naming
//!   no provider names the window among its publishers
//!   ([`ActionProvider::query`]), so a caller finds it as it finds any app's
//!   window. What the window answers such a caller reaches it as this host's,
//!   the device it asked ([`HostedBrowsers::answers_for_host`]).
//! - **Ask**: a page action asks the person first, and nobody stands in front
//!   of a window in a VM to ask. The window refuses such an action for want
//!   of their answer, stating what leaves and where
//!   ([`tilo_action_services::browser::departure_asked`]); that refusal
//!   travels to whoever carried the call, and the dispatch there keeps it as
//!   the call's own asked invocation record. Their approve admits the same
//!   invocation again, carrying their answer, and this host hands it to the
//!   window ([`Confirmation::Asked`]); their decline ends it, and the page
//!   stays as it was. A departure the page started on its own — a script
//!   posting, a download — is the same call, invoked by the session that runs
//!   the window: nobody stands at the page, so its own session carries it
//!   and the host relays it. A key its person let operate web pages
//!   ([`tilo_user_identity::DeviceCapabilities::browser_pages`]) is not asked about the page
//!   actions that lets it take — [`OPERATING_ACTIONS`], never a submission —
//!   and this host answers for them where their answer would have: the
//!   window runs it once, as theirs, and counts it.
//! - **Meter** ([`BrowserMeter`]): every page action is admitted for the
//!   workspace's account before it is handed over, and counted once the
//!   window answers that it ran. A refused one is answered with the host's
//!   typed [`Refusal`] — the VM path's refusal, not a second one — and one
//!   the person did not allow is never counted.
//!
//! - **Stop** ([`HostedBrowsers::stopped`]): the environment's device is
//!   refused on every protocol first — its entry in the server's register says it
//!   stopped — then the session in the VM is ended and every connection it had
//!   is cut. The register says so
//!   on disk too, so a server that restarts keeps it refused until the
//!   certificate it was given expires.
//!
//! What starts and stops sessions is the hosted-VM service's
//! ([`BrowserSessions`]): this host places, routes and counts, and stops an
//! environment when its session here ends ([`RECONNECT`] after the last one
//! went, unless the device is back by then): the signal is the device's own
//! sessions to this server, so a session that dies is heard wherever it ran,
//! and the certificate's expiry bounds whatever is missed.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod environment_device;
mod placement;
mod turn_fills;

pub use placement::{NOT_ALLOWED_TO_PLACE, TAKEN_BACK};
pub use turn_fills::FILL_PAGE_SECRET;

use ed25519_dalek::SigningKey;
use iroh::EndpointAddr;
use tilo_action_services::server_account::{NextStep, NextStepKind, Reason, Refusal};
use tilo_actions::remote::asked::{AskedDispatch, AskedRecords, RecordRef};
use tilo_actions::remote::{
    APPLICATION_OPEN_ACTION, APPLICATION_RESOURCE_PREFIX, ActionCallError, ActionProvider, Caller,
    CataloguePage, CatalogueProvider, CatalogueQuery, Completer, Confirmation, InvocationReceipt,
    InvocationState, InvokeRequest, Pending, ReceiptStatus, RemoteActionMessage, pending,
    provider_workspace, workspace_provider,
};
use tilo_actions::{ActionFailure, InvocationUpdate, ResourceSpec};
use tilo_app_host::agents::windows::{
    Ends, PageWindow, Releasing, TurnFill, Windows, opened_resource,
};
use tilo_lock::MutexRecover as _;
use tilo_remote_actions::asked::AskedStore;
use tilo_server_protocol::WorkspaceId;
use tilo_user_identity::DeviceCert;
use tilo_workspace_service::app_serving::opens_browser_at;
use tilo_workspace_service::workspaces::providers::{Providers, Reach};

// A page action handed to a window for a turn this server carries out itself.
mod turn_pages;
// Shared turn-RPC waiting, settlement, and cancel-safe registration.
mod turn_rpc;

/// The app a hosted workspace opens Browser through.
pub use tilo_app_id::apps::BROWSER as APP;
/// What people read Browser's name as.
pub const TITLE: &str = "Browser";

/// The provider a workspace's Browser calls reach on this host: the app this host places, whose
/// `app.so.tilo.browser#open` starts its window here.
pub const PROVIDER: &str = APP;

/// The record reserved for placing the VM. The window reports its own page separately.
const RECORD: &str = tilo_workspace_service::environment::VM_RECORD;

/// Browser, as the app this host places, is a declared type: the thing a workspace opens here.
struct HostedBrowser;

impl tilo_resource::words::RowType for HostedBrowser {
    const KIND: &'static str = tilo_actions::remote::APPLICATION_RESOURCE_KIND;
    const LABEL: &'static str = TITLE;
}

/// What a hosted Browser offers: opening it, which places its window in the workspace's VM here
/// and answers once the window is up.
#[derive(Clone, Debug, PartialEq, tilo_resource::Effect)]
// The operation is the app's own, as [`PROVIDER`] names it: a declaration cannot name a constant.
#[effect(operation = "so.tilo.browser")]
pub enum HostedBrowserOpen {
    /// Open the workspace's Browser in its VM, answering once its window is live. Starting the
    /// session takes as long as its VM takes to wake, so the call runs as a job and its caller
    /// follows it meanwhile.
    #[effect(kind = "outside", job)]
    Open,
}

/// What this host publishes: Browser's open, the action a workspace starts Browser by
/// (`app.so.tilo.browser#open`), which places its window in the workspace's VM here. A caller
/// naming the address reaches this host whichever provider token it asks under.
fn published() -> Vec<ResourceSpec> {
    let mut resource =
        tilo_resource::offer::<HostedBrowserOpen>(tilo_resource::typed_resource::<HostedBrowser>(
            format!("{APPLICATION_RESOURCE_PREFIX}{APP}"),
            TITLE,
        ));
    resource.app_id = Some(APP.to_owned());
    vec![resource]
}

/// The page actions a key holding [`tilo_user_identity::DeviceCapabilities::browser_pages`]
/// runs without asking: navigating, filling and choosing in a page, clicking
/// and pressing what it found, scrolling and pointing. Submitting the page,
/// uploading the person's files into it, filling in a password, and whatever
/// else Browser holds for the person are none of them.
pub const OPERATING_ACTIONS: [&str; 9] = [
    "navigate",
    "fill_page",
    "select_page",
    "click_page",
    "press_page",
    "scroll_page",
    "drag_page",
    "pointer_page",
    "hover_page",
];
/// The Browser's page action that lets a request its page holds leave, by the id the page holds
/// it under. It names the page action whose run made the page hold it, where one did, as the
/// call it continues (`on_behalf_of`).
pub const LET_LEAVE: &str = "let_leave";
/// How long an environment device whose last connection here ended has to
/// come back before its environment stops. A session in a VM that dies is
/// gone; one whose connection dropped is back in a moment, and its window
/// lives on.
pub const RECONNECT: Duration = Duration::from_secs(30);
/// The waits before a host asks again for a workspace it could not name yet
/// ([`HostedBrowsers::ready_workspace_name`]).
const NOT_READY_WAITS: [Duration; 4] = [
    Duration::from_millis(250),
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
];

/// The address the sessions in the sessions reach this host at, written
/// `KEY@HOST:PORT` ([`tilo_server_protocol::hosted::endpoint`]): this host's
/// device key and its **public** address.
///
/// A browser session's network reaches the public internet and nothing
/// else — no cluster-internal, private or link-local address answers it — so
/// a host that places sessions names the address they reach it at, and
/// never its own local one.
pub const SERVER_ENV: &str = "TILO_HOSTED_BROWSER_SERVER";

/// Where the sessions in this host's browser sessions reach it: the
/// address [`SERVER_ENV`] names, which the host must set to serve them.
///
/// # Errors
///
/// Nothing is named, or what is named is not `KEY@HOST:PORT`.
pub fn server_address() -> Result<EndpointAddr, String> {
    let named = std::env::var(SERVER_ENV).map_err(|_| {
        format!(
            "a host that places Browser sets {SERVER_ENV} to the address its \
             sessions reach it at (KEY@HOST:PORT): their network reaches no private one"
        )
    })?;
    tilo_server_protocol::hosted::endpoint(&named)
}

/// What a host hands a browser session when it gives it a workspace: the
/// device it certified for it, and where to be that device. The session in
/// the session reads the same type, so the two ends of the hand-off
/// cannot disagree about what it holds.
pub use tilo_server_protocol::hosted::Material;

pub use crate::device::keep::browser_sessions::{BrowserSessions, Sessions, Started, Window};

/// What a host counts page actions against: its plans and the account's
/// member access.
pub trait BrowserMeter: Send + Sync {
    /// Whether `account` may run one more page action on a Browser this host
    /// placed.
    ///
    /// # Errors
    ///
    /// The typed refusal the action is answered with, which is the VM path's
    /// ([`Refusal`]).
    fn admit(&self, account: &str) -> Result<(), Refusal>;

    /// One page action ran for `account`, in the workspace it is booked to.
    fn record(&self, workspace: &str, account: &str);
}

/// What placing needs of the host itself, once it runs: its own device, whose key certifies a
/// VM's device and is where the VM enters, where it is reached, the workspaces it serves (the
/// person's devices record among them, which holds the placement grants they gave it), and the
/// register that confines each VM's device to its workspace.
pub struct Authority {
    /// The person the workspaces here belong to.
    pub user_public_key: [u8; 32],
    /// This host's own device certificate: what the VM enters through, and what certifies the
    /// VM's device when the person's root signed it as one of their devices.
    pub host: DeviceCert,
    /// This host's device key, which signs every VM's certificate.
    pub host_key: SigningKey,
    /// Where the VM's daemon reaches this host: the address its ticket names.
    pub server: EndpointAddr,
    /// The workspaces it serves, held without keeping them alive: this host answers a service
    /// the workspaces themselves hold, so holding them here would keep a stopped server and the
    /// address it bound.
    pub workspaces: Option<tilo_workspace_service::workspaces::WeakWorkspaces>,
    /// The workspaces' VM devices this host placed, each confined to its workspace's one record
    /// ([`tilo_workspace_service::environment`]): what every protocol of the workspace asks before it lets one
    /// in, or hands it a change.
    pub environments: tilo_workspace_service::environment::EnvironmentRegistry,
    /// This host's device action service, where a placement's ticket is served.
    pub actions: tilo_peer_state::actions::ActionService,
    /// The runtime the workspaces run on: listing a device writes membership
    /// there.
    pub runtime: tokio::runtime::Handle,
    /// Where a page action the person allowed is handed to the window that
    /// refused it, as the caller asked it: the host's own delivery.
    pub hand: tilo_workspace_service::app_serving::Hand,
}

/// One workspace's window, while its session runs.
struct Open {
    /// The workspace, by its UUID, as its VM is named.
    workspace: String,
    window: Window,
    /// The device the workspace lists for it, forgotten when it stops.
    device: DeviceCert,
    /// The devices whose frames this host handed the window: what the window
    /// answers them reaches them as this host's, the device they asked.
    callers: std::collections::HashSet<[u8; 32]>,
}

impl Open {
    /// The window as its page actions name it: its provider and the page it was opened on.
    fn page(&self) -> PageWindow {
        PageWindow::new(self.window.provider.clone(), &self.window.record)
    }

    /// `caller`'s frames are handed to the window from now on, and its
    /// answers reach `caller` as this host's. Bounded as what is handed is:
    /// a host that has handed the window more callers than that starts over.
    fn answers(&mut self, caller: [u8; 32]) {
        if self.callers.len() >= HANDED && !self.callers.contains(&caller) {
            self.callers.clear();
        }
        self.callers.insert(caller);
    }
}

/// A page action handed to a window, as the host handed it there: whose it
/// is, which window has it, and how far its answer has come.
struct Handed {
    /// The caller, as the window hears it and the person's question names it.
    caller: Caller,
    window: [u8; 32],
    /// The workspace, by its UUID: whose account it is counted on.
    workspace: String,
    /// The action as the caller asked it: what the person's question shows,
    /// and what runs once they allow it.
    request: InvokeRequest,
    stage: Stage,
    /// Callers asking how it went, waiting for it to move, by the number
    /// that finds them again once their wait is over.
    waiting: Vec<Observation>,
    /// For a held request let leave, the page action whose run made the page hold it, as the
    /// call named it when it was handed over.
    held_by: Option<tilo_actions::InvocationId>,
    /// It was counted against the workspace's account.
    counted: bool,
    /// A request its run made the page hold was let leave: its count covered that one.
    released: bool,
}

/// A local timeout token distinguishes waits from different clients, whose
/// wire correlations need only be unique within their own connection.
struct Observation {
    token: u64,
    correlation: u64,
    answer: Completer<RemoteActionMessage>,
}

impl Handed {
    fn transition(&mut self, stage: Stage) {
        self.stage = stage;
        let invocation = self.request.invocation;
        for wait in self.waiting.drain(..) {
            wait.answer.complete(state_message(
                invocation,
                self.stage.state(invocation),
                Some(wait.correlation),
            ));
        }
    }
}

/// How far a handed page action has come.
enum Stage {
    /// With the window, which answers the caller itself — as it answers a
    /// caller asking after it.
    Running,
    /// It waits for its person, as its asked record: their approve admits the
    /// same call again, and their decline ends it.
    Asked(RecordRef),
    /// It is over: the update a caller asking after it is answered with.
    Over(InvocationUpdate),
}

impl Stage {
    /// The state an invocation in this stage is answered with when a caller
    /// asks how it went.
    fn state(&self, invocation: tilo_actions::InvocationId) -> InvocationUpdate {
        match self {
            Self::Running => InvocationUpdate::Accepted { invocation },
            Self::Asked(record) => record.waiting(invocation),
            Self::Over(update) => update.clone(),
        }
    }
}

/// The name this host's dispatch keeps the asked records it writes by, across its restarts.
const ASKED_BY: &str = "browser";

/// The dispatch a window's page action comes back to, when it waits for its person: this
/// host, referred to weakly so the store keeps nothing of it alive.
struct BrowsersAsks(std::sync::Weak<HostedBrowsers>);

impl AskedDispatch for BrowsersAsks {
    fn context(&self, invocation: tilo_actions::InvocationId) -> serde_json::Value {
        self.0
            .upgrade()
            .map_or(serde_json::Value::Null, |browsers| {
                browsers.ask_context(invocation)
            })
    }

    fn readmit(
        &self,
        caller: &Caller,
        request: InvokeRequest,
        context: &serde_json::Value,
    ) -> Result<(), ActionCallError> {
        let browsers = self.0.upgrade().ok_or_else(not_waiting)?;
        let invocation = request.invocation;
        let record = request.approval().ok_or_else(not_waiting)?.record.clone();
        // The store has consumed the answer. If the window is gone, the caller
        // must not go on waiting for a question nobody can answer again.
        browsers
            .readmit(caller, request, context)
            .inspect_err(|error| {
                let _ = browsers.end_review(
                    invocation,
                    Some(&record),
                    update_of_error(invocation, error),
                );
            })
    }

    fn withdrawn(&self, _: &Caller, invocation: tilo_actions::InvocationId, message: &str) {
        if let Some(browsers) = self.0.upgrade() {
            let _ = browsers.end_review(
                invocation,
                None,
                InvocationUpdate::Cancelled {
                    invocation,
                    message: Some(message.to_owned()),
                },
            );
        }
    }

    fn declined(
        &self,
        _caller: &Caller,
        invocation: tilo_actions::InvocationId,
    ) -> Result<(), ActionCallError> {
        self.0
            .upgrade()
            .ok_or_else(not_waiting)?
            .declined_by_person(invocation)
    }
}

/// What a host that no longer holds the call answers: it waits no more.
fn not_waiting() -> ActionCallError {
    ActionCallError::Refused {
        reason: "the call no longer waits for this answer".to_owned(),
    }
}

/// How many handed page actions are remembered while their windows answer:
/// beyond it, the oldest are forgotten and only go uncounted.
const HANDED: usize = 8192;

/// The Browser this host places for its workspaces, and the page actions it
/// hands to the windows.
pub struct HostedBrowsers {
    sessions: Arc<dyn BrowserSessions>,
    meter: Box<dyn BrowserMeter>,
    /// Who pays for the workspaces' VMs, as this host knows it.
    account: String,
    /// The windows up now, by workspace.
    open: Mutex<BTreeMap<WorkspaceId, Open>>,
    /// Held while a window is placed: what makes two opens one session.
    placing: Mutex<()>,
    /// Each workspace's VM placement, under way or up, by workspace: the ticket its daemon
    /// joins with ([`placement`]).
    placements: Mutex<BTreeMap<WorkspaceId, placement::Placing>>,
    authority: Mutex<Option<Authority>>,
    /// The page actions handed to a window and not yet answered, by
    /// invocation: what a count is owed for once it ran.
    handed: Arc<Mutex<HashMap<tilo_actions::InvocationId, Handed>>>,
    /// Where a page action that waits for its person is kept, once the host named the store
    /// ([`Self::keep_asked_in`]): the call's own asked record, answered with
    /// `<record>#resolve`.
    asked: Mutex<Option<Arc<dyn AskedRecords>>>,
    /// The dispatch a person's answer to one of those records comes back to, kept while the
    /// host runs.
    asked_dispatch: Mutex<Option<Arc<dyn AskedDispatch>>>,
    /// The page actions this server handed to windows for the turns it carries out itself
    /// ([`turn_pages`]).
    turn_pages: turn_pages::TurnPages,
    /// The number naming the next caller waiting for an invocation to move.
    next_waiter: AtomicU64,
    /// How long an environment device that disconnected has to come back
    /// before its environment stops ([`RECONNECT`]).
    reconnect: Duration,
    /// The fills of a page's field this server handed to windows for the turns it carries
    /// out itself ([`turn_fills`]).
    turn_fills: turn_fills::TurnFills,
    /// What this host publishes at fixed addresses: Browser's open, which places its window here.
    resources: Vec<ResourceSpec>,
    /// Where this host answers as a provider, once its device registers it
    /// ([`Self::provide_in`]): the registry that admits its calls, what it registered, and itself,
    /// weakly, for what it follows on the runtime.
    publishing: Mutex<Option<RegisteredAs>>,
}

/// Where a host that places Browser answers as a provider: the registry its calls are admitted
/// on, what it registered there, and itself, all by weak reference, as each of them refers to
/// this host.
#[derive(Clone)]
struct RegisteredAs {
    providers: tilo_workspace_service::workspaces::providers::WeakProviders,
    answers: std::sync::Weak<dyn ActionProvider + Send + Sync>,
    this: std::sync::Weak<HostedBrowsers>,
}

#[allow(
    clippy::significant_drop_tightening,
    reason = "each method holds one guard for one answer; placing holds it so two opens make one session"
)]
impl HostedBrowsers {
    /// A host that places Browser through `sessions`, counting page
    /// actions of `account` in `meter`.
    pub fn new(
        sessions: Arc<dyn BrowserSessions>,
        meter: Box<dyn BrowserMeter>,
        account: String,
    ) -> Self {
        Self {
            sessions,
            meter,
            account,
            open: Mutex::default(),
            placing: Mutex::default(),
            placements: Mutex::default(),
            authority: Mutex::default(),
            handed: Arc::default(),
            asked: Mutex::default(),
            asked_dispatch: Mutex::default(),
            turn_pages: turn_pages::TurnPages::default(),
            next_waiter: AtomicU64::new(0),
            reconnect: RECONNECT,
            turn_fills: turn_fills::TurnFills::default(),
            resources: published(),
            publishing: Mutex::default(),
        }
    }

    /// Wait `reconnect` for a disconnected environment device to come back
    /// before its environment stops ([`RECONNECT`]).
    #[must_use]
    pub const fn with_reconnect(mut self, reconnect: Duration) -> Self {
        self.reconnect = reconnect;
        self
    }

    /// The Browser this host serves through `sessions`, when the daemon hands it any (the
    /// workspaces' devices that run Linux, on a host that pays for their machines): the log
    /// their page actions are counted in ([`crate::device::keep::browser_actions::BrowserMeter`]) and the
    /// address the sessions reach this host at come from its environment.
    ///
    /// # Errors
    ///
    /// Sessions are handed but their page actions cannot be counted, or the address they
    /// reach this host at is not named: a host that runs browsers without counting them would
    /// serve them free of charge, so the start fails rather than run half of it.
    pub fn serving(sessions: Option<Sessions>) -> Result<Option<Self>, String> {
        let Some(Sessions { sessions, account }) = sessions else {
            return Ok(None);
        };
        let meter =
            crate::device::keep::browser_actions::BrowserMeter::from_env()?.ok_or_else(|| {
                format!(
                    "{} names who pays for Browser sessions, so {} must name the log their \
                 page actions are counted in",
                    linux_vm::hosted::account::ACCOUNT_ENV,
                    linux_vm::hosted::account::browser_actions::ACTIONS_LOG_ENV
                )
            })?;
        // The address their sessions reach this host at is part of serving
        // them: a host that cannot say it fails here, not at the first open.
        server_address()?;
        Ok(Some(Self::new(sessions, Box::new(meter), account)))
    }

    /// Answer this device's workspaces' calls as the provider this host is: `app.so.tilo.browser#open`
    /// places its window here, and the page actions of a window it placed reach it as every other
    /// action reaches its handler, admitted the same way. A host that places no window registers
    /// nothing, so an open is answered by its device's own refusal.
    pub fn provide_in(self: &Arc<Self>, providers: &Providers) {
        // A window's page actions are Browser's own: a call of one is judged at what Browser
        // declares it, as its package ships it, though no Browser runs on this host.
        if let Some(surface) = fleet_catalogue::surface(APP) {
            collab_types::app_surface::register_built_in(APP, surface);
        }
        let answers: Arc<dyn ActionProvider + Send + Sync> = Arc::<Self>::clone(self);
        providers.provide(PROVIDER, APP, Reach::Devices, Arc::clone(&answers));
        *self.publishing.lock_recover() = Some(RegisteredAs {
            providers: providers.downgrade(),
            answers: Arc::downgrade(&answers),
            this: Arc::downgrade(self),
        });
    }

    /// This host as the registry holds it, for what it follows on the runtime.
    fn me(&self) -> Option<Arc<Self>> {
        self.publishing.lock_recover().as_ref()?.this.upgrade()
    }

    /// Answer the page actions of the window published under `provider`: the provider is named by
    /// the window's own device, so a caller naming it reaches this host, which hands the action to
    /// the device. `device`, the device this host placed for the window, reaches it too, as
    /// the one provider it may call beside its records.
    fn publish_window(&self, provider: &str, device: [u8; 32]) {
        let Some(RegisteredAs {
            providers, answers, ..
        }) = self.publishing.lock_recover().clone()
        else {
            return;
        };
        let (Some(providers), Some(answers)) = (providers.upgrade(), answers.upgrade()) else {
            return;
        };
        if let Err(error) = providers.serve_placed(provider, APP, device, answers) {
            tracing::warn!(%error, "a Browser window's provider is served on this device already");
        }
    }

    /// Answer no more calls under `provider`: the window it named stopped.
    fn unpublish_window(&self, provider: &str) {
        let Some(RegisteredAs {
            providers, answers, ..
        }) = self.publishing.lock_recover().clone()
        else {
            return;
        };
        let (Some(providers), Some(answers)) = (providers.upgrade(), answers.upgrade()) else {
            return;
        };
        providers.withdraw(provider, &answers);
    }

    /// Name the host's identity and workspaces, once it runs: needed to
    /// certify a session's device and to list it in its workspace. It is also
    /// where this host hears that one of its environment's sessions ended
    /// ([`Self::session_ended`]).
    pub fn serve_from(self: &Arc<Self>, authority: Authority) {
        let browsers = Arc::downgrade(self);
        authority
            .environments
            .when_ended(Arc::new(move |scope, device| {
                if let Some(browsers) = browsers.upgrade() {
                    browsers.session_ended(scope.workspace, device);
                }
            }));
        *self.authority.lock_recover() = Some(authority);
    }

    /// Ask the VM hosts that start sessions as `actions`'s device, from
    /// `endpoint`: this host's own. Until then every open is refused, as
    /// the host is not running yet.
    pub fn ask_from(
        &self,
        actions: tilo_peer_state::actions::ActionService,
        endpoint: iroh::Endpoint,
        workspaces: tilo_workspace_service::workspaces::Workspaces,
        runtime: tokio::runtime::Handle,
    ) {
        self.sessions
            .ask_from(actions, endpoint, workspaces, runtime);
    }

    /// The runtime this host serves on, when it runs: where what it follows between messages — an
    /// open that answers with the run it started — is polled.
    pub(crate) fn runtime(&self) -> Option<tokio::runtime::Handle> {
        self.authority
            .lock_recover()
            .as_ref()
            .map(|authority| authority.runtime.clone())
    }

    /// The window `workspace_id`'s Browser is in, when one is up.
    #[must_use]
    pub fn window(&self, workspace_id: WorkspaceId) -> Option<Window> {
        self.open
            .lock_recover()
            .get(&workspace_id)
            .map(|open| open.window.clone())
    }

    /// The window `workspace_id`'s Browser is in and the page its actions name, when one is up.
    fn window_and_page(&self, workspace_id: WorkspaceId) -> Option<(Window, PageWindow)> {
        self.open
            .lock_recover()
            .get(&workspace_id)
            .map(|open| (open.window.clone(), open.page()))
    }

    /// Where `workspace_id`'s page action goes: to the device holding its
    /// window, once the meter admits it for the workspace's account; answered
    /// here with the host's typed refusal otherwise. `None` for an action
    /// that is not a page action of that window, which this host serves
    /// itself.
    ///
    /// A caller asking how one of those went is answered here too
    /// ([`Self::observe`]): by the window while it runs there, and by this
    /// host while the person is being asked and once it is over.
    #[must_use]
    pub fn route(
        &self,
        workspace_id: WorkspaceId,
        caller: &Caller,
        message: &RemoteActionMessage,
    ) -> Option<tilo_workspace_service::app_serving::Routing> {
        self.route_as(workspace_id, caller, None, message)
    }

    /// [`Self::route`], with the certificate the server's handshake verified
    /// for the caller's device: a key whose person let it operate web pages
    /// ([`tilo_user_identity::DeviceCapabilities::browser_pages`]) has its page actions of
    /// [`OPERATING_ACTIONS`] answered for them here, as their own answer
    /// answers a question. The window still decides: the caller's key reaches
    /// no workspace it was not admitted to, and Browser still holds every
    /// submission for the person.
    #[must_use]
    pub fn route_certified(
        &self,
        workspace_id: WorkspaceId,
        caller: &Caller,
        certificate: &DeviceCert,
        message: &RemoteActionMessage,
    ) -> Option<tilo_workspace_service::app_serving::Routing> {
        self.route_as(workspace_id, caller, Some(certificate), message)
    }

    /// Where a message that invokes nothing goes: what a window reports of an action it holds,
    /// what a window says of a page action this server handed it for a turn of its own, which
    /// is taken here since nobody on a connection asked for it, or a caller asking after an
    /// invocation.
    fn answered_or_asked_after(
        &self,
        workspace_id: WorkspaceId,
        caller: &Caller,
        message: &RemoteActionMessage,
    ) -> Option<tilo_workspace_service::app_serving::Routing> {
        if let Some(taken) = self.page_answered(workspace_id, caller, message) {
            return Some(taken);
        }
        self.asked_after(caller, message)
    }

    /// Letting a held request leave is the person's alone: one of their own devices asks it,
    /// or their agent under its grants, or the window's own session for what its page sent
    /// by itself; another member's device is refused. It is always put to the person first,
    /// whoever asked and whatever the key may do, since nothing takes a departure back.
    /// Whether `caller` may let a request the window holds leave: one of the person's own
    /// devices or keys, or the window's own device, which reports what it holds. Nobody else's
    /// word lets the person's request leave, and nobody else is asked about it.
    fn lets_leave(&self, caller: &Caller, window_device: [u8; 32]) -> bool {
        let persons = self
            .person()
            .is_ok_and(|person| caller.user_public_key() == Some(&person));
        persons || caller.device_public_key() == Some(&window_device)
    }

    fn let_leave(
        &self,
        workspace_id: WorkspaceId,
        caller: &Caller,
        (window, window_device): ([u8; 32], [u8; 32]),
        message: &RemoteActionMessage,
        request: &InvokeRequest,
    ) -> Option<tilo_workspace_service::app_serving::Routing> {
        if !self.lets_leave(caller, window_device) {
            return answered_with(message, ActionCallError::NotPermitted);
        }
        // Answered, it is the person's approval of the record it was kept as, carried to the
        // window like any approved page action.
        if request.confirmation.is_some() {
            return None;
        }
        if let Err(refusal) = self.meter.admit(&self.account) {
            return answered_with(
                message,
                ActionCallError::Refused {
                    reason: refusal.to_reason(),
                },
            );
        }
        self.hand_over(workspace_id, caller.clone(), window, request);
        let Some(asked) = self.keep_asked(request.invocation, &leaving_asked(request)) else {
            return answered_with(
                message,
                ActionCallError::Unavailable {
                    reason: "nobody can be asked to let it leave here".to_owned(),
                },
            );
        };
        Some(tilo_workspace_service::app_serving::Routing::Answer(
            Pending::ready(asked),
        ))
    }

    fn route_as(
        &self,
        workspace_id: WorkspaceId,
        caller: &Caller,
        certificate: Option<&DeviceCert>,
        message: &RemoteActionMessage,
    ) -> Option<tilo_workspace_service::app_serving::Routing> {
        if let RemoteActionMessage::Invoke(request) = message
            && let Some(answered) = self.environment_asked(workspace_id, caller, request)
        {
            return Some(answered);
        }
        // What the window offers is read from the window: a listing of its
        // provider is handed to the device holding it, as its page actions
        // are, and answered there as the caller's.
        if let RemoteActionMessage::CatalogueRequest { query, .. } = message {
            let mut open = self.open.lock_recover();
            let up = open.get_mut(&workspace_id)?;
            if query.provider.as_deref() != Some(up.window.provider.as_str()) {
                return None;
            }
            up.answers(*caller.device_public_key()?);
            return Some(tilo_workspace_service::app_serving::Routing::Device(
                up.window.device,
            ));
        }
        let RemoteActionMessage::Invoke(request) = message else {
            return self.answered_or_asked_after(workspace_id, caller, message);
        };
        let (page, window, window_device, workspace) = {
            let open = self.open.lock_recover();
            let up = open.get(&workspace_id)?;
            (
                up.page(),
                up.window.device,
                up.device.device_public_key,
                up.workspace.clone(),
            )
        };
        if !page.names(&request.target) {
            return None;
        }
        let device = *caller.device_public_key()?;
        // With an answer, only the person's approval of the asked record this call was kept as:
        // the dispatch admitted the same call again carrying their answer, and the window runs it
        // with it. Admission drops an answer from anything a caller sent, so what reaches here is
        // the dispatch's.
        let permitted = matches!(&request.confirmation, None | Some(Confirmation::Asked(_)));
        if !permitted {
            return answered_with(message, ActionCallError::NotPermitted);
        }
        // An agent's own key that fills a field from the vault is lent the item as itself, by
        // the workspace's one decision on an agent's use of its vault; anyone else's fill is
        // lent nothing here.
        if request.target.address.action == FILL_PAGE_SECRET
            && let Some(agent) = certificate
                .and_then(|certificate| turn_fills::agent_key(certificate, caller, &workspace))
            && let Err(refused) = self.lend_to_agent((workspace_id, window), agent, request)
        {
            return answered_with(message, refused);
        }
        if request.target.address.action == LET_LEAVE
            && let Some(answered) = self.let_leave(
                workspace_id,
                caller,
                (window, window_device),
                message,
                request,
            )
        {
            return Some(answered);
        }
        // A key whose person let it operate web pages needs no question about
        // one: this host hands the key's own call to the window it placed
        // with their standing permission ([`Confirmation::Operated`]). The window takes that word from this host's link alone
        // ([`tilo_action_services::browser::host_answered`]), so it runs the call
        // once and answers the caller itself.
        let operated = (request.confirmation.is_none()
            && certificate.is_some_and(|certificate| operates(certificate, request)))
        .then(|| InvokeRequest {
            confirmation: Some(Confirmation::Operated),
            ..request.clone()
        });
        // A page action handed to the window without this host's answer is one
        // the window holds for the person: what the server says here is why it
        // could not answer for them, which a key that may operate web pages is
        // answered for.
        if operated.is_none()
            && request.confirmation.is_none()
            && OPERATING_ACTIONS.contains(&request.target.address.action.as_str())
        {
            note_unanswered_handover(workspace_id, request, certificate);
        }
        let request = operated.as_ref().unwrap_or(request);
        match self.meter.admit(&self.account) {
            Ok(()) => {
                if let Some(up) = self.open.lock_recover().get_mut(&workspace_id) {
                    up.answers(device);
                }
                self.hand_over(workspace_id, caller.clone(), window, request);
                Some(match operated {
                    // The window is handed the action with the person's
                    // answer this host made for it, not the frame the caller
                    // sent, which carries none.
                    Some(operated) => tilo_workspace_service::app_serving::Routing::Replaced {
                        to: window,
                        message: Box::new(RemoteActionMessage::Invoke(operated)),
                    },
                    None => tilo_workspace_service::app_serving::Routing::Device(window),
                })
            }
            Err(refusal) => answered_with(
                message,
                ActionCallError::Refused {
                    reason: refusal.to_reason(),
                },
            ),
        }
    }

    /// Keep every page action a window of this host holds for its person as its own asked
    /// record in `store`, answered through this host: their approve hands the same call to the
    /// window again carrying their answer, and their decline keeps the page as it was.
    pub fn keep_asked_in(self: &Arc<Self>, store: &Arc<AskedStore>) {
        let dispatch: Arc<dyn AskedDispatch> = Arc::new(BrowsersAsks(Arc::downgrade(self)));
        let records = store.for_dispatch(ASKED_BY, Arc::downgrade(&dispatch));
        *self.asked.lock_recover() = Some(records);
        *self.asked_dispatch.lock_recover() = Some(dispatch);
    }

    /// What admitting an asked call again needs, kept with its record: the workspace whose
    /// window holds it.
    fn ask_context(&self, invocation: tilo_actions::InvocationId) -> serde_json::Value {
        let handed = self.handed.lock_recover();
        handed.get(&invocation).map_or(
            serde_json::Value::Null,
            |entry| serde_json::json!({ "workspace": entry.workspace }),
        )
    }

    /// Admit the call `caller` asked for again on their approve of its record, carrying their
    /// answer: the window it was handed to runs it once, as it runs a page action the host
    /// answered for the person.
    fn readmit(
        &self,
        caller: &Caller,
        request: InvokeRequest,
        context: &serde_json::Value,
    ) -> Result<(), ActionCallError> {
        let workspace_id = context
            .get("workspace")
            .and_then(serde_json::Value::as_str)
            .and_then(WorkspaceId::parse)
            .ok_or_else(not_waiting)?;
        let device = *caller
            .device_public_key()
            .ok_or(ActionCallError::NotPermitted)?;
        let window = self
            .open
            .lock_recover()
            .get(&workspace_id)
            .map(|up| up.window.device)
            .ok_or_else(not_waiting)?;
        let hand = self.hand().ok_or_else(|| ActionCallError::Unavailable {
            reason: "this host reaches no window".to_owned(),
        })?;
        // The window it is handed to runs it once, counted as any page action is; so that its
        // answer reaches this caller, this host follows the answer and answers the invocation
        // with it (nothing on a connection asked for this run).
        let browsers = self.me().ok_or_else(not_waiting)?;
        let runtime = self.runtime().ok_or_else(not_waiting)?;
        let invocation = request.invocation;
        self.resume_review(window, &request)?;
        let answer = hand.frame(
            workspace_id,
            (device, caller.user_public_key().copied().unwrap_or([0; 32])),
            window,
            RemoteActionMessage::Invoke(request),
        );
        runtime.spawn(async move {
            browsers.review_reply(window, invocation, answer.await.flatten());
        });
        Ok(())
    }

    /// The window may disconnect while answering. Never claim the action ran or
    /// retry it automatically when the outcome is unknown.
    fn review_reply(
        &self,
        window: [u8; 32],
        invocation: tilo_actions::InvocationId,
        reply: Option<RemoteActionMessage>,
    ) {
        let receipt = match reply {
            Some(RemoteActionMessage::Receipt(receipt)) if receipt.invocation == invocation => {
                receipt
            }
            _ => InvocationReceipt {
                invocation,
                status: ReceiptStatus::Failed {
                    error: ActionFailure {
                        code: "browser_unanswered".into(),
                        message: "The browser did not answer. Check the page before trying again."
                            .into(),
                        details: None,
                        retryable: false,
                    },
                },
            },
        };
        let _ = self.window_receipt(window, &receipt);
    }

    /// An answer resumes only the call that still waits on that record in that window.
    /// The person may edit the arguments, but the action and target stay the same.
    fn resume_review(
        &self,
        window: [u8; 32],
        request: &InvokeRequest,
    ) -> Result<(), ActionCallError> {
        let approved = request.approval().ok_or_else(not_waiting)?;
        let mut handed = self.handed.lock_recover();
        let entry = handed
            .get_mut(&request.invocation)
            .ok_or_else(not_waiting)?;
        if entry.window != window
            || entry.request.target != request.target
            || !matches!(&entry.stage, Stage::Asked(record) if record == &approved.record)
        {
            return Err(not_waiting());
        }
        entry.request.clone_from(request);
        entry.transition(Stage::Running);
        Ok(())
    }

    /// End `invocation`, which waits in its asked record, as declined by the person: the page
    /// stays as it was, and a caller following it reads that.
    fn declined_by_person(
        &self,
        invocation: tilo_actions::InvocationId,
    ) -> Result<(), ActionCallError> {
        self.end_review(
            invocation,
            None,
            InvocationUpdate::Cancelled {
                invocation,
                message: Some(tilo_actions::remote::asked::DECLINED.to_owned()),
            },
        )
    }

    fn end_review(
        &self,
        invocation: tilo_actions::InvocationId,
        expected: Option<&RecordRef>,
        update: InvocationUpdate,
    ) -> Result<(), ActionCallError> {
        let mut handed = self.handed.lock_recover();
        let entry = handed.get_mut(&invocation).ok_or_else(not_waiting)?;
        let Stage::Asked(record) = &entry.stage else {
            return Err(not_waiting());
        };
        if expected.is_some_and(|expected| expected != record) {
            return Err(not_waiting());
        }
        entry.transition(Stage::Over(update));
        self.fill_ended(invocation);
        Ok(())
    }

    /// The window's answer to a page action this host handed it: it ran
    /// (`Completed`), so it is counted — once, when it ran — and its caller is
    /// answered with the page's receipt; the window asks the person first
    /// (`ConfirmationRequired`), stating what leaves and where, and that
    /// refusal travels to the caller as it is: whoever carried the call keeps
    /// it as its asked record, and the person's approve admits it again.
    /// Anything else ran nothing and is counted not at all.
    pub fn relayed(
        &self,
        workspace_id: WorkspaceId,
        from: [u8; 32],
        message: &RemoteActionMessage,
    ) -> Option<RemoteActionMessage> {
        let RemoteActionMessage::Receipt(receipt) = message else {
            return None;
        };
        if !self.open.lock_recover().contains_key(&workspace_id) {
            return None;
        }
        self.window_receipt(from, receipt)
    }

    /// Settle a receipt delivered by an open workspace's window.
    fn window_receipt(
        &self,
        from: [u8; 32],
        receipt: &InvocationReceipt,
    ) -> Option<RemoteActionMessage> {
        let mut handed = self.handed.lock_recover();
        let known = handed.get(&receipt.invocation)?;
        if known.window != from || !matches!(known.stage, Stage::Running) {
            return None;
        }
        match &receipt.status {
            ReceiptStatus::Completed { .. } => {
                // The action ran where the window says it did, and nowhere else: a count is
                // owed once. A held request let leave is counted at its release, unless the
                // action that made the page hold it was counted already: that count covers one
                // release, never two.
                let entry = handed.get(&receipt.invocation)?;
                let workspace = entry.workspace.clone();
                let held_by = entry.held_by;
                let covered = held_by.is_some_and(|held_by| {
                    held_by != receipt.invocation
                        && handed.get_mut(&held_by).is_some_and(|holder| {
                            holder.workspace == workspace
                                && holder.counted
                                && !std::mem::replace(&mut holder.released, true)
                        })
                });
                let entry = handed.get_mut(&receipt.invocation)?;
                answered(entry, &receipt.status);
                self.fill_ended(receipt.invocation);
                let count = !covered;
                entry.counted |= count;
                drop(handed);
                if count {
                    self.counted(&workspace);
                }
                None
            }
            // It waits for the person: the call is kept as its own asked record, which they
            // answer with `<record>#resolve`. Their approve admits the same call again, and the
            // window's own answer to that run is counted like any other.
            ReceiptStatus::Rejected {
                error: ActionCallError::ConfirmationRequired(facts),
            } => {
                drop(handed);
                self.keep_asked(receipt.invocation, facts)
            }
            // Running, or to be followed: the answer is still to come, and
            // what it settles is counted then.
            ReceiptStatus::Accepted => None,
            ReceiptStatus::Rejected { .. }
            | ReceiptStatus::Failed { .. }
            | ReceiptStatus::Cancelled { .. } => {
                let entry = handed.get_mut(&receipt.invocation)?;
                answered(entry, &receipt.status);
                self.fill_ended(receipt.invocation);
                None
            }
        }
    }

    /// Keep `invocation`, a handed page action, as its own asked record for its person, stating
    /// `facts`: what its caller is answered while it waits. `None`, with the action forgotten,
    /// where nothing here keeps such a record.
    fn keep_asked(
        &self,
        invocation: tilo_actions::InvocationId,
        facts: &tilo_actions::remote::asked::AskedFacts,
    ) -> Option<RemoteActionMessage> {
        // The record store calls back into this host. A second answer can
        // arrive before it returns, or after the person has already decided.
        // In either case report the existing state without reopening the call.
        let settled = |entry: &Handed| {
            (!matches!(entry.stage, Stage::Running)).then(|| {
                RemoteActionMessage::Receipt(
                    InvocationState::new(invocation, entry.stage.state(invocation)).receipt(),
                )
            })
        };
        let (workspace, caller, request) = {
            let handed = self.handed.lock_recover();
            let entry = handed.get(&invocation)?;
            if let Some(reply) = settled(entry) {
                return Some(reply);
            }
            (
                entry.workspace.clone(),
                entry.caller.clone(),
                entry.request.clone(),
            )
        };
        let records = self.asked.lock_recover().clone();
        let record = records.and_then(|records| {
            records
                .write_asked(&workspace, &caller, &request, facts)
                .ok()
        });
        let mut handed = self.handed.lock_recover();
        let entry = handed.get_mut(&invocation)?;
        if let Some(reply) = settled(entry) {
            return Some(reply);
        }
        let Some(record) = record else {
            // No store here keeps it: the caller is answered the refusal it always was.
            handed.remove(&invocation);
            return None;
        };
        let waiting = InvocationState::new(invocation, record.waiting(invocation));
        entry.transition(Stage::Asked(record));
        Some(RemoteActionMessage::Receipt(waiting.receipt()))
    }

    /// Count one page action a window of `workspace` says it carried out.
    fn counted(&self, workspace: &str) {
        self.meter.record(workspace, &self.account);
    }

    /// Answer a caller asking how one of a window's invocations went
    /// ([`RemoteActionMessage::Observe`]) or stopping one
    /// ([`RemoteActionMessage::Cancel`]).
    fn asked_after(
        &self,
        caller: &Caller,
        message: &RemoteActionMessage,
    ) -> Option<tilo_workspace_service::app_serving::Routing> {
        match message {
            RemoteActionMessage::Observe {
                correlation,
                invocation,
                wait_ms,
                ..
            } => self.observe(caller, *invocation, *wait_ms, *correlation),
            RemoteActionMessage::Cancel { invocation } => self.cancel(caller, *invocation),
            _ => None,
        }
    }

    /// How `invocation` of `caller`'s went: its state now, or — for a caller
    /// that waits — as soon as it moves or its wait is over. `None` for one
    /// this host does not hold, which is answered as it always was.
    fn observe(
        &self,
        caller: &Caller,
        invocation: tilo_actions::InvocationId,
        wait_ms: Option<u32>,
        correlation: u64,
    ) -> Option<tilo_workspace_service::app_serving::Routing> {
        let device = *caller.device_public_key()?;
        let mut handed = self.handed.lock_recover();
        let entry = handed.get_mut(&invocation)?;
        if entry.caller.device_public_key() != Some(&device) {
            return None;
        }
        match &entry.stage {
            // The window holds it, and answers whoever asks after it.
            Stage::Running => {
                return Some(tilo_workspace_service::app_serving::Routing::Device(
                    entry.window,
                ));
            }
            Stage::Over(update) => {
                return Some(state_routing(invocation, update.clone(), correlation));
            }
            // It waits for its person: the state it is answered with, and a wait for it.
            Stage::Asked(_) => {}
        }
        let wait = Duration::from_millis(u64::from(wait_ms.unwrap_or_default()));
        if wait.is_zero() {
            return Some(state_routing(
                invocation,
                entry.stage.state(invocation),
                correlation,
            ));
        }
        let token = self.next_waiter.fetch_add(1, Ordering::Relaxed);
        let (completer, answer) = pending();
        entry.waiting.push(Observation {
            token,
            correlation,
            answer: completer,
        });
        let handed = Arc::clone(&self.handed);
        tokio::runtime::Handle::current().spawn(async move {
            tokio::time::sleep(wait).await;
            let found = {
                let mut handed = handed.lock_recover();
                handed.get_mut(&invocation).and_then(|entry| {
                    let at = entry.waiting.iter().position(|wait| wait.token == token)?;
                    let waiting = entry.waiting.remove(at).answer;
                    Some((waiting, entry.stage.state(invocation)))
                })
            };
            if let Some((waiting, state)) = found {
                waiting.complete(state_message(invocation, state, Some(correlation)));
            }
        });
        Some(tilo_workspace_service::app_serving::Routing::Answer(answer))
    }

    /// Stop `invocation` of `caller`'s: while the person is asked it never
    /// runs, and while the window has it the window stops it.
    fn cancel(
        &self,
        caller: &Caller,
        invocation: tilo_actions::InvocationId,
    ) -> Option<tilo_workspace_service::app_serving::Routing> {
        let device = *caller.device_public_key()?;
        let mut handed = self.handed.lock_recover();
        let entry = handed.get_mut(&invocation)?;
        if entry.caller.device_public_key() != Some(&device) {
            return None;
        }
        let stopped = match &entry.stage {
            Stage::Running => {
                return Some(tilo_workspace_service::app_serving::Routing::Device(
                    entry.window,
                ));
            }
            Stage::Over(_) => Err(ActionCallError::NotCancellable {
                reason: "it is over".to_owned(),
            }),
            // The person answers it, in its record: the call has not reached the window.
            Stage::Asked(_) => Err(ActionCallError::NotCancellable {
                reason: "it waits for its person's answer".to_owned(),
            }),
        };
        if stopped.is_ok() {
            handed.remove(&invocation);
        }
        Some(tilo_workspace_service::app_serving::Routing::Answer(
            Pending::ready(RemoteActionMessage::CancelResponse {
                invocation,
                result: stopped,
            }),
        ))
    }

    /// Where a frame this host hands over after its own answer goes: the
    /// server's own delivery to the device holding the window.
    fn hand(&self) -> Option<tilo_workspace_service::app_serving::Hand> {
        let authority = self.authority.lock_recover();
        Some(authority.as_ref()?.hand.clone())
    }

    /// Whether what device `from` sends `to` in `workspace_id` is the
    /// Browser window answering a caller whose frames this host handed it:
    /// `to` asked this host, so it hears the answer from this host's device.
    #[must_use]
    pub fn answers_for_host(
        &self,
        workspace_id: WorkspaceId,
        from: [u8; 32],
        to: [u8; 32],
    ) -> bool {
        self.open
            .lock_recover()
            .get(&workspace_id)
            .is_some_and(|up| up.window.device == from && up.callers.contains(&to))
    }

    /// Whether `workspace_id` has a page action with a window, whose answer
    /// this host counts.
    #[must_use]
    pub fn tracks(&self, workspace_id: WorkspaceId) -> bool {
        self.open.lock_recover().contains_key(&workspace_id)
            && !self.handed.lock_recover().is_empty()
    }

    /// Remember that `invocation` of `caller`'s is with the window: what its
    /// answer is counted by, and what its caller is told about.
    fn hand_over(
        &self,
        workspace_id: WorkspaceId,
        caller: Caller,
        window: [u8; 32],
        request: &InvokeRequest,
    ) {
        let workspace = self
            .open
            .lock_recover()
            .get(&workspace_id)
            .map(|up| up.workspace.clone())
            .unwrap_or_default();
        let mut handed = self.handed.lock_recover();
        // One invocation is one run: what is already known about it — what
        // the window answers a caller that asks again, and how far the person
        // has come with it — stays.
        if handed.contains_key(&request.invocation) {
            return;
        }
        if handed.len() >= HANDED {
            handed.clear();
        }
        handed.insert(
            request.invocation,
            Handed {
                caller,
                window,
                workspace,
                request: request.clone(),
                stage: Stage::Running,
                waiting: Vec::new(),
                held_by: request
                    .on_behalf_of
                    .filter(|_| request.target.address.action == LET_LEAVE),
                counted: false,
                released: false,
            },
        );
    }

    /// The UUID of the workspace this host carries as `workspace_id`, when it
    /// serves one: what a page action and a session's device name it by.
    #[must_use]
    pub async fn workspace_name(&self, workspace_id: WorkspaceId) -> Option<String> {
        self.workspaces()?.workspace_identity(workspace_id).await
    }

    /// The workspaces this server serves, once it serves them.
    fn workspaces(&self) -> Option<tilo_workspace_service::workspaces::Workspaces> {
        self.authority
            .lock_recover()
            .as_ref()?
            .workspaces
            .as_ref()?
            .upgrade()
    }

    /// [`Self::workspace_name`], asked again a few times with a growing
    /// wait while this host is not ready to name it yet (it is still starting,
    /// or the workspace is still being bound here): an open that comes a moment
    /// early is placed, not refused. Waits on the runtime, never on a thread,
    /// so only a caller that can wait its own answer asks it.
    #[must_use]
    pub async fn ready_workspace_name(&self, workspace_id: WorkspaceId) -> Option<String> {
        for wait in NOT_READY_WAITS {
            if let Some(name) = self.workspace_name(workspace_id).await {
                return Some(name);
            }
            tokio::time::sleep(wait).await;
        }
        self.workspace_name(workspace_id).await
    }

    /// Place `workspace_id`'s Browser — the workspace whose UUID is
    /// `workspace` — on the record `record`, and answer the window once it is
    /// live. A Browser already up is the same window: a second open attaches
    /// to it.
    ///
    /// The workspace's VM joins with the ticket its placement serves: this
    /// host certifies its daemon's key at once for the VM's records alone, as
    /// one of the person's devices or under their placement grant, and renews
    /// that certificate while the placement is up.
    ///
    /// # Errors
    ///
    /// The words to refuse the open with: this host is not running, may not
    /// place the workspace's computer, the session would not start, or its
    /// daemon did not join.
    pub fn place(
        &self,
        workspace: &str,
        workspace_id: WorkspaceId,
        record: &str,
    ) -> Result<Window, String> {
        // One placement at a time, so two opens make one session; the windows
        // already up stay readable meanwhile, since a session's start takes
        // as long as its VM's wake and every frame of the workspace asks
        // about them.
        let _placing = self.placing.lock_recover();
        if let Some(up) = self.open.lock_recover().get(&workspace_id) {
            return Ok(up.window.clone());
        }
        tracing::info!(%workspace, record, "placing the workspace's Browser in its VM");
        let (material, served) = self.placement(workspace, workspace_id, record)?;
        let joined = self.sessions.start(&material).and_then(|started| {
            let device = self.certified_device(workspace_id, &served)?;
            let window = Window {
                device: device.device_public_key,
                provider: started.provider,
                record: started.record,
            };
            Ok((window, device))
        });
        let (window, device) = match joined {
            Ok(joined) => joined,
            Err(error) => {
                // A VM that never joined holds nothing: its ticket goes with it, and the VM is
                // stopped.
                self.sessions.stop(workspace);
                self.unjoined(workspace_id, &served);
                return Err(error);
            }
        };
        tracing::info!(
            %workspace,
            provider = %window.provider,
            device = %hex::encode(window.device),
            "the workspace's Browser window is up in its VM"
        );
        let placed_device = device.device_public_key;
        self.keep_renewing(workspace_id, device.clone());
        self.open.lock_recover().insert(
            workspace_id,
            Open {
                workspace: workspace.to_owned(),
                window: window.clone(),
                device,
                callers: std::collections::HashSet::new(),
            },
        );
        // A page action names the window's own provider: from now on this host answers it, and
        // hands the action to the device holding the window.
        self.publish_window(&window.provider, placed_device);
        Ok(window)
    }

    /// A placement whose VM did not join: its ticket goes, and a device its daemon was certified
    /// as anyway is refused here from now on.
    fn unjoined(
        &self,
        workspace_id: WorkspaceId,
        served: &tilo_device_identity::new_device::ServedTicket,
    ) {
        let certified = served.certified().borrow().clone();
        self.unplace(workspace_id);
        if let Some(device) = certified {
            self.refuse(std::iter::once((
                device.device_public_key,
                device.expires_at_ns.unwrap_or(u64::MAX),
            )));
        }
    }

    /// The workspace's browser session stopped: refuse its device on every
    /// protocol, end the session in the VM, forget the device and its window, and
    /// cut every connection the device has here.
    ///
    /// The refusal comes first and is written down, so a stop leaves the
    /// device refused even when what follows fails, and keeps it refused until
    /// the certificate it was given expires.
    pub fn stopped(&self, workspace_id: WorkspaceId) {
        let stopped = self.open.lock_recover().remove(&workspace_id);
        self.unplace(workspace_id);
        if let Some(stopped) = &stopped {
            // The window's provider is gone with it: a call naming it reaches no page action now.
            self.unpublish_window(&stopped.window.provider);
        }
        let devices = {
            let authority = self.authority.lock_recover();
            authority.as_ref().map_or_else(Vec::new, |authority| {
                authority.environments.placed_in(workspace_id)
            })
        };
        self.refuse(
            devices
                .iter()
                .map(|(device, _, until_ns)| (*device, *until_ns)),
        );
        if let Some(stopped) = &stopped {
            self.sessions.stop(&stopped.workspace);
        }
        // Every connection the devices had here audits on this: the protocols
        // that carried them refuse them, and their sessions end.
        tilo_workspace_service::authority_epoch::bump();
    }

    /// One environment's device stopped — its session ended and did not come
    /// back: refuse it on every protocol, forget its window and end what is left
    /// of the session in the VM. A device placed for the same
    /// workspace since is another environment, and is not this stop's.
    ///
    /// The refusal comes first and is written down, so what follows may fail:
    /// the device stays refused until its certificate expires.
    fn stopped_device(&self, workspace_id: WorkspaceId, device: [u8; 32], until_ns: u64) {
        let stopped = {
            let mut open = self.open.lock_recover();
            match open.get(&workspace_id) {
                Some(up) if up.window.device == device => open.remove(&workspace_id),
                Some(_) | None => None,
            }
        };
        if let Some(stopped) = &stopped {
            self.unpublish_window(&stopped.window.provider);
        }
        // The VM is one device: once it holds no window here, its placement is over.
        if !self.open.lock_recover().contains_key(&workspace_id) {
            self.unplace(workspace_id);
        }
        if let Some(stopped) = &stopped {
            tracing::info!(
                workspace = %stopped.workspace,
                device = %hex::encode(device),
                "a session in the workspace's VM stopped: its device's last connection here ended {}s ago",
                self.reconnect.as_secs()
            );
        }
        self.refuse(std::iter::once((device, until_ns)));
        if let Some(stopped) = &stopped {
            self.sessions.stop(&stopped.workspace);
        }
        tilo_workspace_service::authority_epoch::bump();
    }

    /// Refuse `devices`, on every protocol, until the certificate each was given
    /// expires. A refusal that cannot be written down is still refused here,
    /// and a restart confines it no wider than its scope.
    fn refuse(&self, devices: impl Iterator<Item = ([u8; 32], u64)>) {
        let authority = self.authority.lock_recover();
        let Some(authority) = authority.as_ref() else {
            return;
        };
        for (device, until_ns) in devices {
            if let Err(error) = authority.environments.stop(device, until_ns) {
                tracing::error!(
                    %error,
                    device = %hex::encode(device),
                    "a stopped browser environment's device is refused here but was not kept"
                );
            }
        }
    }

    /// One of the workspace's environment devices ended its last connection
    /// here and has not come back: its environment stops, and with it the
    /// window that session held.
    ///
    /// A session whose connection dropped is back in a moment and its window
    /// lives on, so the device is given [`RECONNECT`] first, and what decides
    /// is whether a connection of it is here then.
    fn session_ended(self: &Arc<Self>, workspace_id: WorkspaceId, device: [u8; 32]) {
        let (runtime, environments) = {
            let authority = self.authority.lock_recover();
            let Some(authority) = authority.as_ref() else {
                return;
            };
            (authority.runtime.clone(), authority.environments.clone())
        };
        let browsers = Arc::clone(self);
        runtime.spawn(async move {
            tokio::time::sleep(browsers.reconnect).await;
            if environments.connected(&device)
                || tilo_workspace_service::environment::environment_of(&environments, &device)
                    .is_none()
            {
                return;
            }
            // A VM's device lasts until the person removes it: refused here for as long.
            let until_ns = browsers
                .open
                .lock_recover()
                .get(&workspace_id)
                .filter(|up| up.window.device == device)
                .map_or(u64::MAX, |up| up.device.expires_at_ns.unwrap_or(u64::MAX));
            // Stopping asks VM hosts and writes workspace membership: never on
            // a runtime thread.
            let _ = tokio::task::spawn_blocking(move || {
                browsers.stopped_device(workspace_id, device, until_ns);
            })
            .await;
        });
    }
}

/// What this host answers before it runs: a window can be neither placed nor reached yet.
fn still_starting() -> ActionCallError {
    ActionCallError::Unavailable {
        reason: "Browser is still starting. Try again in a minute.".to_owned(),
    }
}

/// `message`, a window's answer to a call, as the call's receipt.
fn receipt_answer(
    message: Option<RemoteActionMessage>,
) -> Result<InvocationReceipt, ActionCallError> {
    match message {
        Some(RemoteActionMessage::Receipt(receipt)) => Ok(receipt),
        Some(_) | None => Err(ActionCallError::Unavailable {
            reason: "the Browser window did not answer the call".to_owned(),
        }),
    }
}

/// Whether `request` opens Browser here: `app.so.tilo.browser#open` addressed to the workspace it
/// opens in, or to the app in that workspace.
fn opens_browser_here(request: &InvokeRequest) -> bool {
    opens_browser_at(&request.target)
        || (request.target.address.resource == format!("{APPLICATION_RESOURCE_PREFIX}{APP}")
            && request.target.address.action == APPLICATION_OPEN_ACTION
            && tilo_actions::remote::application_provider(&request.target.provider).is_some())
}

/// The workspace an open of Browser names: the one its provider token names, whichever token it
/// is addressed under.
fn opened_workspace(target: &tilo_actions::remote::RemoteActionTarget) -> Option<&str> {
    provider_workspace(&target.provider).or_else(|| {
        tilo_actions::remote::application_provider(&target.provider).map(|(workspace, _)| workspace)
    })
}

impl HostedBrowsers {
    /// `request`, which this host's device admitted for `caller`: an open of Browser places the
    /// workspace's window here, and a page action of a window it placed is handed to the device
    /// holding that window and answered with what it said.
    async fn carry_out(
        self: &Arc<Self>,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Result<InvocationReceipt, ActionCallError> {
        if opens_browser_here(&request) {
            return self.open_browser(caller, request).await;
        }
        let Some(workspace_id) = caller.workspace().and_then(WorkspaceId::parse) else {
            return Err(ActionCallError::UnknownAction);
        };
        let Some((_, page)) = self.window_and_page(workspace_id) else {
            return Err(ActionCallError::UnknownAction);
        };
        if !page.names(&request.target) {
            return Err(ActionCallError::UnknownAction);
        }
        self.carry_page_action(workspace_id, caller, request).await
    }

    /// `request`, an open of Browser in the workspace its provider token names: place the
    /// workspace's window on its record here, and answer the record it was opened on.
    async fn open_browser(
        self: &Arc<Self>,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Result<InvocationReceipt, ActionCallError> {
        let Some(workspace) = opened_workspace(&request.target) else {
            return Err(ActionCallError::UnknownAction);
        };
        let Some(workspace_id) = WorkspaceId::parse(workspace) else {
            return Err(ActionCallError::UnknownAction);
        };
        // A window is placed in the workspace the open names, and nowhere else: an open naming
        // one this caller is not in is answered as one naming nothing.
        if caller.workspace() != Some(workspace) {
            return Err(ActionCallError::UnknownAction);
        }
        let Some(name) = self.ready_workspace_name(workspace_id).await else {
            return Err(ActionCallError::Refused {
                reason: "The workspace isn't ready yet. Open it again in a minute.".to_owned(),
            });
        };
        let placed = Arc::clone(self);
        let placement =
            tokio::task::spawn_blocking(move || placed.place(&name, workspace_id, RECORD))
                .await
                .unwrap_or_else(|error| Err(format!("the placement ended: {error}")));
        match placement {
            Ok(window) => Ok(InvocationReceipt {
                invocation: request.invocation,
                status: ReceiptStatus::Completed {
                    output: tilo_actions::ActionOutput {
                        value: Some(serde_json::json!({ "record": window.record })),
                        ..tilo_actions::ActionOutput::default()
                    },
                },
            }),
            Err(reason) => {
                tracing::warn!(%workspace_id, %reason, "the workspace's Browser did not open");
                Err(ActionCallError::Refused { reason })
            }
        }
    }

    /// A page action of the window up in `workspace_id`, as `caller` asked it: routed as the host
    /// routes one — counted, answered for the person where their key may operate the page, or
    /// kept as the call's asked record — and handed to the device holding the window.
    async fn carry_page_action(
        self: &Arc<Self>,
        workspace_id: WorkspaceId,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Result<InvocationReceipt, ActionCallError> {
        let device = *caller
            .device_public_key()
            .ok_or(ActionCallError::NotPermitted)?;
        let certificate = self.certificate(workspace_id, device).await;
        let message = RemoteActionMessage::Invoke(request.clone());
        let routed = match &certificate {
            Some(certificate) => self.route_certified(workspace_id, caller, certificate, &message),
            None => self.route(workspace_id, caller, &message),
        };
        let Some(routed) = routed else {
            return Err(ActionCallError::UnknownAction);
        };
        let (window, message) = match routed {
            // The host answers this one itself: its typed refusal, or how an invocation it holds
            // went.
            tilo_workspace_service::app_serving::Routing::Answer(answer) => {
                return receipt_answer(answer.await);
            }
            tilo_workspace_service::app_serving::Routing::Device(window) => (window, message),
            tilo_workspace_service::app_serving::Routing::Replaced { to, message } => {
                (to, *message)
            }
        };
        let Some(hand) = self.hand() else {
            return Err(still_starting());
        };
        let from = (device, caller.user_public_key().copied().unwrap_or([0; 32]));
        let Some(Some(answer)) = hand.frame(workspace_id, from, window, message).await else {
            return Err(ActionCallError::Unavailable {
                reason: "this host reaches no Browser window".to_owned(),
            });
        };
        // What the window answered is read as the host reads it — counted once it ran, and kept
        // as the call's asked record where it waits for the person — and answered to the caller.
        let answered = self
            .relayed(workspace_id, window, &answer)
            .unwrap_or(answer);
        receipt_answer(Some(answered))
    }

    /// The certificate this host holds for `device` in `workspace_id`, when it holds one: what a
    /// caller's page actions are decided by beyond who it is.
    async fn certificate(&self, workspace_id: WorkspaceId, device: [u8; 32]) -> Option<DeviceCert> {
        self.workspaces()?
            .state(&workspace_id.to_string())
            .await?
            .certificates()
            .into_iter()
            .find(|certificate| certificate.device_public_key == device)
    }
}

/// The Browser a host serves is what answers the app frames its workspaces' devices ask it: where
/// a page action of a window it placed goes, and how what the window answered is read. A host's
/// embedder supplies it as the service's app action server beside its own apps
/// ([`app_serving`]), before the service opens.
impl tilo_workspace_service::app_serving::AppActionServer for HostedBrowsers {
    /// What the workspaces publish: a listing this host answers is the one its [`ActionProvider`]
    /// query answers, the workspace's own providers and the window it placed. Every other call
    /// reaches the Browser as a provider on its device's registry, and what it places elsewhere
    /// it routes ([`Self::route`]).
    fn serve(
        &self,
        _workspace_id: WorkspaceId,
        caller: &Caller,
        message: RemoteActionMessage,
    ) -> Option<Pending<RemoteActionMessage>> {
        let RemoteActionMessage::CatalogueRequest {
            correlation, query, ..
        } = message
        else {
            return None;
        };
        let runtime = self.runtime()?;
        let answered = ActionProvider::query(self, caller, query);
        let (completer, answer) = pending();
        runtime.spawn(async move {
            if let Some(result) = answered.await {
                completer.complete(RemoteActionMessage::CatalogueResponse {
                    correlation,
                    result,
                });
            }
        });
        Some(answer)
    }

    fn route(
        &self,
        workspace_id: WorkspaceId,
        caller: &Caller,
        message: &RemoteActionMessage,
    ) -> Option<tilo_workspace_service::app_serving::Routing> {
        HostedBrowsers::route(self, workspace_id, caller, message)
    }

    fn route_certified(
        &self,
        workspace_id: WorkspaceId,
        caller: &Caller,
        certificate: &DeviceCert,
        message: &RemoteActionMessage,
    ) -> Option<tilo_workspace_service::app_serving::Routing> {
        HostedBrowsers::route_certified(self, workspace_id, caller, certificate, message)
    }

    fn relayed(
        &self,
        workspace_id: WorkspaceId,
        from: [u8; 32],
        message: &RemoteActionMessage,
    ) -> Option<RemoteActionMessage> {
        HostedBrowsers::relayed(self, workspace_id, from, message)
    }

    fn answers_for_host(&self, workspace_id: WorkspaceId, from: [u8; 32], to: [u8; 32]) -> bool {
        HostedBrowsers::answers_for_host(self, workspace_id, from, to)
    }
}

/// The app action server a host that places Browser answers its workspaces' devices with: its
/// Browser, which routes the frames of the windows it placed and answers its environments' own
/// asks, beside `apps`, what else the host serves (a device's own keys' sessions). A host that
/// places no Browser answers with `apps` alone. A host composes the two here, before its
/// service opens, since what a service answers its devices' app frames is fixed then.
#[must_use]
pub fn app_serving(
    browsers: Option<Arc<HostedBrowsers>>,
    apps: Option<Arc<dyn tilo_workspace_service::app_serving::AppActionServer>>,
) -> Option<Arc<dyn tilo_workspace_service::app_serving::AppActionServer>> {
    match browsers {
        Some(browsers) => Some(Arc::new(Beside { browsers, apps })),
        None => apps,
    }
}

/// A host's Browser beside what else it serves: the Browser answers first what is its own — a
/// window it placed, its environment's ask, a listing its window publishes — and everything else
/// reaches the host's other app action server.
struct Beside {
    browsers: Arc<HostedBrowsers>,
    apps: Option<Arc<dyn tilo_workspace_service::app_serving::AppActionServer>>,
}

impl Beside {
    /// What else this host serves, when it serves any.
    fn rest(&self) -> Option<&dyn tilo_workspace_service::app_serving::AppActionServer> {
        self.apps.as_deref()
    }
}

impl tilo_workspace_service::app_serving::AppActionServer for Beside {
    fn serve(
        &self,
        workspace_id: WorkspaceId,
        caller: &Caller,
        message: RemoteActionMessage,
    ) -> Option<Pending<RemoteActionMessage>> {
        tilo_workspace_service::app_serving::AppActionServer::serve(
            &*self.browsers,
            workspace_id,
            caller,
            message.clone(),
        )
        .or_else(|| self.rest()?.serve(workspace_id, caller, message))
    }

    fn serve_certified(
        &self,
        workspace_id: WorkspaceId,
        caller: &Caller,
        certificate: &DeviceCert,
        message: RemoteActionMessage,
    ) -> Option<Pending<RemoteActionMessage>> {
        tilo_workspace_service::app_serving::AppActionServer::serve_certified(
            &*self.browsers,
            workspace_id,
            caller,
            certificate,
            message.clone(),
        )
        .or_else(|| {
            self.rest()?
                .serve_certified(workspace_id, caller, certificate, message)
        })
    }

    fn serve_host(
        &self,
        caller: &Caller,
        certificate: &DeviceCert,
        message: RemoteActionMessage,
    ) -> Option<Pending<RemoteActionMessage>> {
        self.rest()?.serve_host(caller, certificate, message)
    }

    fn host_change(
        &self,
        caller: &Caller,
        certificate: &DeviceCert,
        id: &tilo_actions::InvocationId,
    ) -> Option<Pending<()>> {
        self.rest()?.host_change(caller, certificate, id)
    }

    /// Whether the host answers at all: the Browser answers the listings of what it serves, so
    /// it does wherever it is up.
    fn answers(&self, caller: &Caller, message: &RemoteActionMessage) -> bool {
        tilo_workspace_service::app_serving::AppActionServer::answers(
            &*self.browsers,
            caller,
            message,
        ) || self
            .rest()
            .is_some_and(|apps| apps.answers(caller, message))
    }

    fn content(&self) -> Option<Arc<tilo_content::WorkspaceStores>> {
        tilo_workspace_service::app_serving::AppActionServer::content(&*self.browsers)
            .or_else(|| self.rest()?.content())
    }

    fn session_arrived(&self, workspace_id: WorkspaceId, caller: &Caller) {
        if let Some(apps) = self.rest() {
            apps.session_arrived(workspace_id, caller);
        }
    }

    fn forget_workspace(&self, workspace_id: WorkspaceId) {
        tilo_workspace_service::app_serving::AppActionServer::forget_workspace(
            &*self.browsers,
            workspace_id,
        );
        if let Some(apps) = self.rest() {
            apps.forget_workspace(workspace_id);
        }
    }

    fn shutdown(&self) {
        tilo_workspace_service::app_serving::AppActionServer::shutdown(&*self.browsers);
        if let Some(apps) = self.rest() {
            apps.shutdown();
        }
    }

    fn route(
        &self,
        workspace_id: WorkspaceId,
        caller: &Caller,
        message: &RemoteActionMessage,
    ) -> Option<tilo_workspace_service::app_serving::Routing> {
        HostedBrowsers::route(&self.browsers, workspace_id, caller, message)
            .or_else(|| self.rest()?.route(workspace_id, caller, message))
    }

    fn route_certified(
        &self,
        workspace_id: WorkspaceId,
        caller: &Caller,
        certificate: &DeviceCert,
        message: &RemoteActionMessage,
    ) -> Option<tilo_workspace_service::app_serving::Routing> {
        HostedBrowsers::route_certified(&self.browsers, workspace_id, caller, certificate, message)
            .or_else(|| {
                self.rest()?
                    .route_certified(workspace_id, caller, certificate, message)
            })
    }

    fn relayed(
        &self,
        workspace_id: WorkspaceId,
        from: [u8; 32],
        message: &RemoteActionMessage,
    ) -> Option<RemoteActionMessage> {
        HostedBrowsers::relayed(&self.browsers, workspace_id, from, message)
            .or_else(|| self.rest()?.relayed(workspace_id, from, message))
    }

    fn answers_for_host(&self, workspace_id: WorkspaceId, from: [u8; 32], to: [u8; 32]) -> bool {
        HostedBrowsers::answers_for_host(&self.browsers, workspace_id, from, to)
            || self
                .rest()
                .is_some_and(|apps| apps.answers_for_host(workspace_id, from, to))
    }

    fn tracks(&self, workspace_id: WorkspaceId) -> bool {
        tilo_workspace_service::app_serving::AppActionServer::tracks(&*self.browsers, workspace_id)
            || self.rest().is_some_and(|apps| apps.tracks(workspace_id))
    }

    fn pages(&self) -> Option<&dyn tilo_workspace_service::app_serving::AppPages> {
        tilo_workspace_service::app_serving::AppActionServer::pages(&*self.browsers)
            .or_else(|| self.rest()?.pages())
    }
}

/// The provider this host is on its device's dispatch: the open of Browser it places, and the page
/// actions of the windows it placed.
impl ActionProvider for HostedBrowsers {
    /// A `let_leave` of a window's held request from anyone but the person or the window is
    /// refused before the workspace's grants ask anyone about it: nobody's yes would let it leave.
    fn asks_first(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
        _: &tilo_actions::remote::Admitted,
    ) -> Option<Pending<Result<(), ActionCallError>>> {
        if request.target.address.action != LET_LEAVE {
            return None;
        }
        let workspace_id = caller.workspace().and_then(WorkspaceId::parse)?;
        let window_device = self
            .open
            .lock_recover()
            .get(&workspace_id)
            .filter(|up| up.page().names(&request.target))?
            .device
            .device_public_key;
        (!self.lets_leave(caller, window_device))
            .then(|| Pending::ready(Err(ActionCallError::NotPermitted)))
    }

    /// The app this host places, and the provider each window it placed publishes under.
    fn serves(&self, provider: &str) -> bool {
        provider == PROVIDER
            || self
                .open
                .lock_recover()
                .values()
                .any(|up| up.window.provider == provider)
    }

    fn published(&self) -> Vec<ResourceSpec> {
        self.resources.clone()
    }

    fn query(
        &self,
        caller: &Caller,
        query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        let Some(workspace_id) = caller.workspace().and_then(WorkspaceId::parse) else {
            return Pending::ready(Ok(CataloguePage::default()));
        };
        if query.provider.as_deref() == Some(PROVIDER) {
            return Pending::ready(Ok(CataloguePage::published(
                PROVIDER,
                &self.resources,
                &query,
            )));
        }
        if let Some(provider) = query.provider.as_deref() {
            // What a window offers is read from the window: handed to the device holding it, and
            // answered there as the caller's.
            let Some(window) = self.window(workspace_id) else {
                return Pending::ready(Err(ActionCallError::UnknownAction));
            };
            if window.provider != provider {
                return Pending::ready(Err(ActionCallError::UnknownAction));
            }
            let Some(device) = caller.device_public_key().copied() else {
                return Pending::ready(Err(ActionCallError::NotPermitted));
            };
            let (Some(hand), Some(runtime)) = (self.hand(), self.runtime()) else {
                return Pending::ready(Err(still_starting()));
            };
            if let Some(up) = self.open.lock_recover().get_mut(&workspace_id) {
                up.answers(device);
            }
            let from = (device, caller.user_public_key().copied().unwrap_or([0; 32]));
            let message = RemoteActionMessage::CatalogueRequest {
                correlation: 0,
                query: query.clone(),
            };
            let (completer, answer) = pending();
            runtime.spawn(async move {
                completer.complete(
                    match hand.frame(workspace_id, from, window.device, message).await {
                        Some(Some(RemoteActionMessage::CatalogueResponse { result, .. })) => result,
                        _ => Err(ActionCallError::Unavailable {
                            reason: "the Browser window did not answer its listing".to_owned(),
                        }),
                    },
                );
            });
            return answer;
        }
        // A listing naming no provider: the workspace's own open of Browser, which this host
        // answers, and the window it placed while one is up, beside it.
        let mut page = CataloguePage::default();
        page.providers.push(CatalogueProvider {
            provider: workspace_provider(&workspace_id.to_string()),
            app_id: String::new(),
            workspace: String::new(),
            document_id: String::new(),
            browsable: false,
            live: false,
        });
        if let Some(up) = self.open.lock_recover().get(&workspace_id) {
            page.providers.push(CatalogueProvider {
                provider: up.window.provider.clone(),
                app_id: APP.to_owned(),
                workspace: up.workspace.clone(),
                document_id: up.window.record.clone(),
                browsable: true,
                live: false,
            });
        }
        Pending::ready(Ok(page))
    }

    fn invoke(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let (Some(browsers), Some(runtime)) = (self.me(), self.runtime()) else {
            return Pending::ready(Err(still_starting()));
        };
        let caller = caller.clone();
        let (completer, answer) = pending();
        runtime.spawn(async move {
            completer.complete(browsers.carry_out(&caller, request).await);
        });
        answer
    }

    fn observe(&self, caller: &Caller, id: &tilo_actions::InvocationId) -> Option<InvocationState> {
        let device = *caller.device_public_key()?;
        let handed = self.handed.lock_recover();
        let entry = handed.get(id)?;
        let state = (entry.caller.device_public_key() == Some(&device))
            .then(|| InvocationState::new(*id, entry.stage.state(*id)));
        drop(handed);
        state
    }

    fn cancel(
        &self,
        _caller: &Caller,
        _id: &tilo_actions::InvocationId,
    ) -> Pending<Result<(), ActionCallError>> {
        // A page action: the window runs it where it is, and there is nothing here to stop.
        Pending::ready(Err(ActionCallError::NotCancellable {
            reason: "the Browser window holds it".to_owned(),
        }))
    }
}

/// `work`, run to its end on `runtime` from a thread of the runtime's own: a
/// session's device is listed from the blocking thread that placed it, which
/// carries the runtime's context, where waiting on the runtime is refused.
/// `None` when that thread panicked.
fn waited_on_its_own_thread<T: Send>(
    runtime: &tokio::runtime::Handle,
    work: impl std::future::Future<Output = T> + Send,
) -> Option<T> {
    std::thread::scope(|scope| scope.spawn(|| runtime.block_on(work)).join().ok())
}

/// What the server says of a page action handed to the window with nobody's
/// answer: whether the caller's certificate came with it, and whether that
/// certificate is an agent's that may operate web pages, which is what would
/// have had this host answer for the person instead of asking them.
fn note_unanswered_handover(
    workspace_id: WorkspaceId,
    request: &InvokeRequest,
    certificate: Option<&DeviceCert>,
) {
    let (agent, browser_pages) = certificate.map_or((false, false), |certificate| {
        (
            certificate.capabilities.agent.is_some(),
            certificate.capabilities.browser_pages,
        )
    });
    tracing::info!(
        workspace = %workspace_id,
        action = %request.target.address.action,
        certificate = certificate.is_some(),
        agent,
        browser_pages,
        "a page action is handed to the window with nobody's answer, so its person is asked"
    );
}

/// Whether `certificate` is a key its person let operate web pages in
/// Browser, asking `request`, which is one of the actions that lets it take
/// without asking them ([`OPERATING_ACTIONS`]). The key reaches only the
/// workspaces it was admitted to, so what it may operate is what it is
/// already in.
#[must_use]
pub fn operates(certificate: &DeviceCert, request: &InvokeRequest) -> bool {
    certificate.capabilities.agent.is_some()
        && certificate.capabilities.browser_pages
        && OPERATING_ACTIONS.contains(&request.target.address.action.as_str())
}

/// `update` as the answer a caller asking after `invocation` receives.
fn state_message(
    invocation: tilo_actions::InvocationId,
    update: InvocationUpdate,
    correlation: Option<u64>,
) -> RemoteActionMessage {
    RemoteActionMessage::Update {
        invocation,
        state: Some(InvocationState::new(invocation, update)),
        correlation,
    }
}

/// [`state_message`], as where a caller's frame goes.
fn state_routing(
    invocation: tilo_actions::InvocationId,
    update: InvocationUpdate,
    correlation: u64,
) -> tilo_workspace_service::app_serving::Routing {
    tilo_workspace_service::app_serving::Routing::Answer(Pending::ready(state_message(
        invocation,
        update,
        Some(correlation),
    )))
}

/// `message` — a request of a window's — answered at once with `error`.
fn answered_with(
    message: &RemoteActionMessage,
    error: ActionCallError,
) -> Option<tilo_workspace_service::app_serving::Routing> {
    Some(tilo_workspace_service::app_serving::Routing::Answer(
        Pending::ready(tilo_actions::remote::refuse(message, error)?),
    ))
}

/// What the person is asked about `request`, a [`LET_LEAVE`]: the departure its context states,
/// as the window states one, or else what the Browser's own action shows of it (what leaves, to
/// which site and how).
fn leaving_asked(request: &InvokeRequest) -> tilo_actions::remote::asked::AskedFacts {
    let stated = tilo_action_services::browser::departure_facts(request.context.as_ref());
    let stated = if stated.is_empty() {
        let tilo_actions::remote::InvokeArgument::Json(arguments) = &request.argument else {
            return tilo_actions::remote::asked::AskedFacts::default();
        };
        [
            ("leaving", "kind"),
            ("origin", "destination"),
            ("method", "method"),
        ]
        .into_iter()
        .filter_map(|(param, fact)| {
            let value = arguments.get(param)?.as_str()?;
            Some((fact.to_owned(), value.to_owned()))
        })
        .collect()
    } else {
        stated
    };
    let mut facts = tilo_action_services::browser::departure_asked(stated);
    if facts.on.is_none() {
        facts.on = Some(request.target.address.resource.clone());
    }
    if facts.words.is_empty()
        && let Some(purpose) = request
            .context
            .as_ref()
            .and_then(|context| context.purpose.clone())
    {
        facts.words = purpose;
    }
    facts
}

/// Note that a handed page action is over, as `status` says: what a caller
/// asking after it is answered with, and what the callers waiting on it are
/// answered with now.
fn answered(entry: &mut Handed, status: &ReceiptStatus) {
    entry.transition(Stage::Over(update_of(entry.request.invocation, status)));
}

/// How an invocation ends, as `status` says: the update its callers read.
fn update_of(invocation: tilo_actions::InvocationId, status: &ReceiptStatus) -> InvocationUpdate {
    match status {
        ReceiptStatus::Accepted => InvocationUpdate::Accepted { invocation },
        ReceiptStatus::Completed { output } => InvocationUpdate::Succeeded {
            invocation,
            output: output.clone(),
        },
        ReceiptStatus::Failed { error } => InvocationUpdate::Failed {
            invocation,
            error: error.clone(),
        },
        ReceiptStatus::Rejected { error } => update_of_error(invocation, error),
        ReceiptStatus::Cancelled { message } => InvocationUpdate::Cancelled {
            invocation,
            message: message.clone(),
        },
    }
}

/// `error` as the failure a caller reads: its typed code and what it says.
fn update_of_error(
    invocation: tilo_actions::InvocationId,
    error: &ActionCallError,
) -> InvocationUpdate {
    InvocationUpdate::Failed {
        invocation,
        error: ActionFailure {
            code: error.code().to_owned(),
            message: error.to_string(),
            details: None,
            retryable: false,
        },
    }
}

/// [`Reason::NoPaymentMethod`] for an account whose period's free actions are
/// used up, with the one step that would let the next action through.
#[must_use]
pub fn no_payment_method(free: u64) -> Refusal {
    Refusal {
        reason: Reason::NoPaymentMethod,
        message: format!(
            "This period's {free} free Browser actions are used up. A card continues them."
        ),
        next: vec![NextStep {
            kind: NextStepKind::AddPaymentMethod,
            url: None,
        }],
    }
}

/// What a host that places no Browser refuses an open of it with: words that
/// say why, since a Browser window cannot run here.
#[must_use]
pub fn unplaced() -> String {
    tilo_workspace_service::app_serving::UNPLACED.to_owned()
}

/// What a host knows of one of a caller's invocations: how it follows an open that answers with
/// the run it started rather than with the record the run made.
pub type ObserveInvocation = dyn Fn(&Caller, &tilo_actions::InvocationId) -> Option<tilo_actions::remote::InvocationState>
    + Send
    + Sync;

/// The answer to an open of Browser that ran in `workspace_id`: `message`
/// with the window placed, or the refusal in its place.
///
/// The open answered once its record was made; this places the session on
/// that record, and the open answers once the window is live. An open answered
/// at admission — a run the caller follows — places the window once the run
/// says what record it made, so an agent's open still runs where its record
/// is.
#[must_use]
pub async fn placed(
    browsers: &Arc<HostedBrowsers>,
    workspace_id: WorkspaceId,
    invocation: tilo_actions::InvocationId,
    message: RemoteActionMessage,
    observe: Option<Arc<ObserveInvocation>>,
    caller: &Caller,
) -> RemoteActionMessage {
    let Some(record) = opened_resource(&message) else {
        if accepted(&message) {
            when_record(
                browsers,
                workspace_id,
                invocation,
                observe,
                caller.clone(),
                move |browsers, workspace, record| {
                    let placed = browsers.place(&workspace, workspace_id, &record);
                    match placed {
                        Ok(_) => tracing::info!(
                            %workspace_id,
                            "the workspace's Browser window is up in its VM"
                        ),
                        Err(reason) => tracing::warn!(
                            %workspace_id,
                            %reason,
                            "the workspace's Browser did not open"
                        ),
                    }
                },
            );
            return message;
        }
        // An open answered without naming the record it made asks for no
        // window: nothing would run in the workspace's VM, and the caller
        // would read a record nothing publishes.
        tracing::warn!(
            %workspace_id,
            answer = ?message,
            "an open of Browser answered without the record it made"
        );
        return message;
    };
    place_record(browsers, workspace_id, invocation, &record, message).await
}

/// Whether `message` is the receipt of an invocation that runs on: its record is on its way with
/// the run's result.
fn accepted(message: &RemoteActionMessage) -> bool {
    matches!(
        message,
        RemoteActionMessage::Receipt(tilo_actions::remote::InvocationReceipt {
            status: tilo_actions::remote::ReceiptStatus::Accepted,
            ..
        })
    )
}

/// Follow `invocation`, the open `caller` started, until the run says what record it made, and
/// hand that record to `place` then. The caller's own answer is unchanged: it follows its run as
/// it does any other.
fn when_record(
    browsers: &Arc<HostedBrowsers>,
    workspace_id: WorkspaceId,
    invocation: tilo_actions::InvocationId,
    observe: Option<Arc<ObserveInvocation>>,
    caller: Caller,
    place: impl FnOnce(&Arc<HostedBrowsers>, String, String) + Send + 'static,
) {
    let (Some(observe), Some(runtime)) = (observe, browsers.runtime()) else {
        tracing::warn!(
            %workspace_id,
            "an open answered at admission cannot be followed, so its window was not placed"
        );
        return;
    };
    let browsers = Arc::clone(browsers);
    runtime.spawn(async move {
        let Some(until) = Instant::now().checked_add(FOLLOW_OPEN) else {
            return;
        };
        loop {
            if let Some(state) = observe(&caller, &invocation) {
                match state.update {
                    tilo_actions::outcome::InvocationUpdate::Succeeded { output, .. } => {
                        let record = output
                            .value
                            .as_ref()
                            .and_then(|value| value.get("record"))
                            .and_then(|record| record.as_str())
                            .map(str::to_owned);
                        let Some(record) = record else {
                            tracing::warn!(
                                %workspace_id,
                                "an open finished without the record it made, so its window was \
                                 not placed"
                            );
                            return;
                        };
                        // The host names the workspace once it is bound here, and placing
                        // asks its VM host and waits for the session: the first waits on
                        // the runtime, the second never on one of its threads.
                        let Some(workspace) = browsers.ready_workspace_name(workspace_id).await
                        else {
                            tracing::warn!(
                                %workspace_id,
                                "this host serves no such workspace, so its window was not placed"
                            );
                            return;
                        };
                        let placed = tokio::task::spawn_blocking(move || {
                            place(&browsers, workspace, record);
                        });
                        if let Err(error) = placed.await {
                            tracing::warn!(%error, "placing a window that opened ended");
                        }
                        return;
                    }
                    tilo_actions::outcome::InvocationUpdate::Failed { .. }
                    | tilo_actions::outcome::InvocationUpdate::Cancelled { .. } => return,
                    _ => {}
                }
            }
            if Instant::now() >= until {
                tracing::warn!(
                    %workspace_id,
                    "an open did not settle in time, so its window was not placed"
                );
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    });
}

/// Place the workspace's Browser on `record`, the record `invocation`'s open made, or answer with
/// the refusal in its place.
async fn place_record(
    browsers: &Arc<HostedBrowsers>,
    workspace_id: WorkspaceId,
    invocation: tilo_actions::InvocationId,
    record: &str,
    message: RemoteActionMessage,
) -> RemoteActionMessage {
    let Some(workspace) = browsers.ready_workspace_name(workspace_id).await else {
        return refused(
            invocation,
            "The workspace isn't ready yet. Open it again in a minute.".to_owned(),
        );
    };
    let placed = Arc::clone(browsers);
    let record = record.to_owned();
    let placement =
        tokio::task::spawn_blocking(move || placed.place(&workspace, workspace_id, &record))
            .await
            .unwrap_or_else(|error| Err(format!("the placement ended: {error}")));
    match placement {
        Ok(_) => message,
        Err(reason) => {
            tracing::warn!(%workspace_id, %reason, "the workspace's Browser did not open");
            refused(invocation, reason)
        }
    }
}

/// How long an open that answers at admission is followed for the record it made: a record an app
/// makes takes a moment, and a run that has not made one in this long is not waited on.
const FOLLOW_OPEN: Duration = Duration::from_secs(5 * 60);

/// The answer to `invocation` refused with `reason`.
#[must_use]
pub fn refused(invocation: tilo_actions::InvocationId, reason: String) -> RemoteActionMessage {
    RemoteActionMessage::Receipt(tilo_actions::remote::InvocationReceipt {
        invocation,
        status: tilo_actions::remote::ReceiptStatus::Rejected {
            error: ActionCallError::Refused { reason },
        },
    })
}

/// The windows this server places, as a turn it carries out itself reaches them.
impl Windows for HostedBrowsers {
    fn page_window(&self, workspace_id: WorkspaceId) -> Option<PageWindow> {
        self.window_and_page(workspace_id).map(|(_, page)| page)
    }

    fn page_for_turn(
        &self,
        workspace_id: WorkspaceId,
        person: [u8; 32],
        request: InvokeRequest,
    ) -> Ends<'_, Result<InvocationUpdate, ActionCallError>> {
        Box::pin(Self::page_for_turn(self, workspace_id, person, request))
    }

    fn fill_for_turn(
        &self,
        workspace_id: WorkspaceId,
        fill: TurnFill,
        releasing: Releasing,
    ) -> Ends<'_, Result<InvocationUpdate, ActionCallError>> {
        Box::pin(Self::fill_for_turn(self, workspace_id, fill, releasing))
    }

    fn placed(
        self: Arc<Self>,
        workspace_id: WorkspaceId,
        invocation: tilo_actions::InvocationId,
        made: RemoteActionMessage,
        caller: &Caller,
    ) -> Ends<'_, RemoteActionMessage> {
        Box::pin(async move { placed(&self, workspace_id, invocation, made, None, caller).await })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_actions::ActionAddress;
    use tilo_actions::ActionOutput;
    use tilo_actions::remote::RemoteActionTarget;

    fn page(provider: &str, resource: &str) -> RemoteActionTarget {
        RemoteActionTarget {
            provider: provider.to_owned(),
            address: ActionAddress::new(resource, "read_page"),
        }
    }

    tilo_test_env::scenario! {
        fn the_host_recognises_the_page_actions_and_opens_addressed_to_it;

        phase a_windows_page_action_is_the_one_addressed_to_that_windows_page;
        {
            let window = PageWindow::new("42", "browser");
            assert!(window.names(&page("42", "tl:so.tilo.browser:browser")));
            assert!(
                !window.names(&page("7", "tl:so.tilo.browser:browser")),
                "another window's page is another device's action"
            );
            assert!(
                !window.names(&page("42", "tl:so.tilo.browser:another")),
                "a page the open did not answer is not the window's"
            );
            assert!(
                !window.names(&page("42", "tl:so.tilo.browser")),
                "the app's own actions are the host's, not the window's"
            );
        }

        phase an_open_of_browser_is_the_one_that_places_a_session;
        {
            use tilo_actions::remote::{APPLICATION_OPEN_ACTION, workspace_provider};
            let open = |resource: &str, action: &str| InvokeRequest {
                asks: false,
                invocation: tilo_actions::InvocationId::new(),
                on_behalf_of: None,
                target: RemoteActionTarget {
                    provider: workspace_provider("ws"),
                    address: ActionAddress::new(resource, action),
                },
                argument: tilo_actions::remote::InvokeArgument::None,
                context: None,
                confirmation: None,
                revision: None,
                wait_ms: None,
                appearance: None,
                signed: None,
            };
            assert!(opens_browser_at(&open(
                "app.so.tilo.browser",
                APPLICATION_OPEN_ACTION
            ).target));
            assert!(!opens_browser_at(&open(
                "app.so.tilo.notes",
                APPLICATION_OPEN_ACTION
            ).target));
        }

        phase an_open_that_made_a_record_answers_it_by_its_id;
        {
            let made = RemoteActionMessage::Receipt(tilo_actions::remote::InvocationReceipt {
                invocation: tilo_actions::InvocationId::new(),
                status: tilo_actions::remote::ReceiptStatus::Completed {
                    output: ActionOutput {
                        value: Some(
                            serde_json::json!({"provider": "so.tilo.browser", "record": "abc"}),
                        ),
                        resources: Vec::new(),
                    },
                },
            });
            assert_eq!(opened_resource(&made).as_deref(), Some("abc"));
            let refused = refused(tilo_actions::InvocationId::new(), unplaced());
            assert_eq!(opened_resource(&refused), None);
        }

        phase a_host_that_places_nothing_says_why_instead_of_naming_an_unknown_app;
        {
            let words = unplaced();
            assert!(words.contains("Browser doesn't open here"), "{words}");
            assert!(words.contains("your own device"), "{words}");
            assert!(!words.contains("no app"), "{words}");
        }
    }

    struct NoMachines;
    impl BrowserSessions for NoMachines {
        fn start(&self, _: &Material) -> Result<Started, String> {
            Err("no machines".into())
        }
        fn stop(&self, _: &str) {}
    }

    #[test]
    fn an_answered_browser_review_cannot_wait_for_a_closed_window() {
        use tilo_actions::remote::asked::{Offer, Resolve};
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("actions.jsonl");
        let host = Arc::new(HostedBrowsers::new(
            Arc::new(NoMachines),
            Box::new(crate::device::keep::browser_actions::BrowserMeter::new(
                dir.path().join("plans.json"),
                log.clone(),
            )),
            "garden".into(),
        ));
        let store = AskedStore::opened(None, None, Vec::new()).unwrap();
        host.keep_asked_in(&store);
        let workspace = WorkspaceId::from_u128(1);
        let name = workspace.to_string();
        let owner = Caller::authenticated([1; 32], [2; 32]).in_workspace(name.clone());
        let ask = |resource| {
            let request = InvokeRequest::plain(page("42", resource), serde_json::Map::new());
            let id = request.invocation;
            host.hand_over(workspace, owner.clone(), [3; 32], &request);
            // Keep the original workspace after its window has gone away.
            host.handed
                .lock_recover()
                .get_mut(&id)
                .unwrap()
                .workspace
                .clone_from(&name);
            let facts = tilo_actions::remote::asked::AskedFacts::default();
            assert!(host.keep_asked(id, &facts).is_some());
            let at = store.record(&id.0.to_string()).unwrap();
            assert_eq!(at.workspace, name);
            (id, at)
        };
        let resolve = |at: &RecordRef, resolution| {
            store
                .resolve(
                    at,
                    &owner,
                    &Resolve {
                        resolution,
                        ..Resolve::default()
                    },
                )
                .wait_timeout(Duration::from_secs(2))
                .ok()
                .flatten()
                .unwrap()
        };
        let (closed, first) = ask("herbs");
        let (withdrawn, second) = ask("berries");
        let (declined, third) = ask("flowers");
        assert_eq!(store.waiting_in(&name).len(), 3);
        assert!(resolve(&first, Offer::Approve).is_err());
        assert!(!store.withdraw_call(&owner, closed, "Stopped"));
        assert!(store.withdraw_call(&owner, withdrawn, "Stopped"));
        assert!(resolve(&second, Offer::Approve).is_err());
        resolve(&third, Offer::Decline).unwrap();
        assert!(store.waiting_in(&name).is_empty());
        assert!(store.asked_by(ASKED_BY).is_empty());
        let state = |id| ActionProvider::observe(&*host, &owner, &id).unwrap().update;
        assert!(matches!(state(closed), InvocationUpdate::Failed { .. }));
        assert!(
            matches!(state(withdrawn), InvocationUpdate::Cancelled { message: Some(reason), .. } if reason == "Stopped")
        );
        assert!(matches!(
            state(declined),
            InvocationUpdate::Cancelled { .. }
        ));
        host.review_reply([3; 32], withdrawn, None);
        assert!(matches!(
            state(withdrawn),
            InvocationUpdate::Cancelled { .. }
        ));
        assert!(resolve(&first, Offer::Approve).is_err());
        assert!(!log.exists());
    }

    #[test]
    fn a_review_resumes_only_its_pending_item_in_its_own_window() {
        use tilo_actions::remote::asked::Approval;
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("actions.jsonl");
        let host = HostedBrowsers::new(
            Arc::new(NoMachines),
            Box::new(crate::device::keep::browser_actions::BrowserMeter::new(
                dir.path().join("plans.json"),
                log.clone(),
            )),
            "garden".into(),
        );
        let pending_review = |window, target| {
            let mut request = InvokeRequest::plain(target, serde_json::Map::new());
            let record = RecordRef {
                workspace: "garden".into(),
                record: request.invocation.0.to_string(),
                device: None,
            };
            host.hand_over(
                WorkspaceId::from_u128(1),
                Caller::local_person("Ada"),
                window,
                &request,
            );
            host.handed
                .lock_recover()
                .get_mut(&request.invocation)
                .unwrap()
                .transition(Stage::Asked(record.clone()));
            request.confirmation = Some(Confirmation::Asked(Approval::new(record, None)));
            request
        };
        let first = pending_review([0; 32], page("42", "herbs"));
        let second = pending_review([1; 32], page("43", "berries"));
        for (window, here, other) in [([0; 32], &first, &second), ([1; 32], &second, &first)] {
            let mut wrong_record = here.clone();
            wrong_record.confirmation.clone_from(&other.confirmation);
            let mut wrong_target = here.clone();
            wrong_target.target.clone_from(&other.target);
            for mismatched in [other, &wrong_record, &wrong_target] {
                assert!(matches!(
                    host.resume_review(window, mismatched),
                    Err(ActionCallError::Refused { .. })
                ));
            }
        }
        {
            let handed = host.handed.lock_recover();
            for request in [&first, &second] {
                let entry = handed.get(&request.invocation).unwrap();
                assert!(
                    matches!(&entry.stage, Stage::Asked(record) if record == &request.approval().unwrap().record)
                );
                assert_eq!(entry.request.target, request.target);
                assert!(entry.request.confirmation.is_none());
            }
            drop(handed);
        }
        host.declined_by_person(first.invocation).unwrap();
        assert!(host.resume_review([0; 32], &first).is_err());
        host.resume_review([1; 32], &second).unwrap();
        assert!(host.resume_review([1; 32], &second).is_err());
        let handed = host.handed.lock_recover();
        assert!(matches!(
            handed.get(&first.invocation).unwrap().stage,
            Stage::Over(InvocationUpdate::Cancelled { .. })
        ));
        assert!(matches!(
            handed.get(&second.invocation).unwrap().stage,
            Stage::Running
        ));
        drop(handed);
        host.review_reply([1; 32], second.invocation, None);
        let handed = host.handed.lock_recover();
        assert!(
            matches!(&handed.get(&second.invocation).unwrap().stage, Stage::Over(InvocationUpdate::Failed { error, .. }) if error.code == "browser_unanswered" && !error.retryable)
        );
        drop(handed);
        assert!(!log.exists());
    }

    fn assert_late_completion_stays_cancelled(
        host: &HostedBrowsers,
        invocation: tilo_actions::InvocationId,
    ) {
        use tilo_actions::remote::asked::AskedFacts;
        // Completion already in flight cannot revive a declined action, or
        // decide a second review still on the other window.
        let finished = InvocationReceipt {
            invocation,
            status: ReceiptStatus::Completed {
                output: ActionOutput::default(),
            },
        };
        assert!(host.window_receipt([0; 32], &finished).is_none());
        let late = host.keep_asked(invocation, &AskedFacts::default());
        assert!(matches!(
            late,
            Some(RemoteActionMessage::Receipt(
                tilo_actions::remote::InvocationReceipt {
                    status: ReceiptStatus::Cancelled { .. },
                    ..
                }
            ))
        ));
    }

    #[test]
    fn declining_a_review_answers_each_observer_and_leaves_the_meter_untouched() {
        use crate::device::keep::browser_actions::BrowserMeter;
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("actions.jsonl");
        let host = Arc::new(HostedBrowsers::new(
            Arc::new(NoMachines),
            Box::new(BrowserMeter::new(
                dir.path().join("plans.json"),
                log.clone(),
            )),
            "garden".into(),
        ));
        let reviews = BrowsersAsks(Arc::downgrade(&host));
        let reviewer = Caller::local_person("Ada");
        let request = InvokeRequest::plain(page("42", "garden"), serde_json::Map::new());
        let invocation = request.invocation;
        host.hand_over(
            WorkspaceId::from_u128(1),
            reviewer.clone(),
            [0; 32],
            &request,
        );
        let other = tilo_actions::InvocationId::new();
        let second = InvokeRequest {
            invocation: other,
            target: page("43", "orchard"),
            ..request
        };
        host.hand_over(
            WorkspaceId::from_u128(2),
            reviewer.clone(),
            [1; 32],
            &second,
        );
        let observers = {
            let mut handed = host.handed.lock_recover();
            handed
                .get_mut(&other)
                .unwrap()
                .transition(Stage::Asked(RecordRef {
                    workspace: "orchard".into(),
                    record: "other draft".into(),
                    device: None,
                }));
            let entry = handed.get_mut(&invocation).unwrap();
            entry.transition(Stage::Asked(RecordRef {
                workspace: "garden".into(),
                record: "draft".into(),
                device: None,
            }));
            let waiting = [41, 73].map(|correlation| {
                let (answer, received) = pending();
                entry.waiting.push(Observation {
                    token: correlation + 1,
                    correlation,
                    answer,
                });
                (correlation, received)
            });
            drop(handed);
            waiting
        };
        reviews.declined(&reviewer, invocation).unwrap();
        for (expected, received) in observers {
            let reply = received.wait_timeout(Duration::from_secs(1)).ok().flatten();
            assert!(matches!(reply, Some(RemoteActionMessage::Update {
                correlation: Some(id),
                state: Some(InvocationState { update: InvocationUpdate::Cancelled { .. }, .. }),
                ..
            }) if id == expected));
        }
        assert!(reviews.declined(&reviewer, invocation).is_err());
        assert_late_completion_stays_cancelled(&host, invocation);
        let handed = host.handed.lock_recover();
        let entry = handed.get(&invocation).unwrap();
        assert!(entry.waiting.is_empty());
        assert!(matches!(
            entry.stage,
            Stage::Over(InvocationUpdate::Cancelled { .. })
        ));
        assert!(!entry.counted);
        let untouched = handed.get(&other).unwrap();
        assert!(matches!(&untouched.stage, Stage::Asked(record) if record.record == "other draft"));
        assert_eq!(untouched.request.target, second.target);
        assert!(!untouched.counted);
        drop(handed);
        reviews.declined(&reviewer, other).unwrap();
        assert!(!log.exists());
    }

    #[test]
    fn a_host_serves_browsers_only_when_it_is_handed_sessions_is_reached_and_counts_them() {
        use crate::device::keep::browser_actions::BrowserMeter;
        use linux_vm::hosted::account::{ACTIONS_LOG_ENV, PLANS_ENV};

        let sessions = || {
            Some(Sessions {
                sessions: Arc::new(NoMachines),
                account: "acct-1".into(),
            })
        };

        let mut env = tilo_test_env::ScopedEnv::new();
        env.remove(ACTIONS_LOG_ENV)
            .remove(PLANS_ENV)
            .remove(SERVER_ENV);
        assert!(
            HostedBrowsers::serving(None).unwrap().is_none(),
            "a host the daemon hands no sessions starts no Browser"
        );

        // Sessions without a log would be served free of charge.
        let dir = tempfile::tempdir().unwrap();
        let error = HostedBrowsers::serving(sessions()).err().unwrap();
        assert!(error.contains(ACTIONS_LOG_ENV), "{error}");
        assert!(BrowserMeter::from_env().unwrap().is_none());

        // With the log but no address, its sessions would be told to reach
        // it where they cannot.
        env.set(ACTIONS_LOG_ENV, dir.path().join("actions.jsonl"))
            .set(PLANS_ENV, dir.path().join("plans.json"));
        let error = HostedBrowsers::serving(sessions()).err().unwrap();
        assert!(error.contains(SERVER_ENV), "{error}");

        // All of them: this host places its workspaces' Browser.
        let key = hex::encode(
            ed25519_dalek::SigningKey::from_bytes(&[7; 32])
                .verifying_key()
                .to_bytes(),
        );
        env.set(SERVER_ENV, format!("{key}@127.0.0.1:7704"));
        assert!(HostedBrowsers::serving(sessions()).unwrap().is_some());
    }
}
