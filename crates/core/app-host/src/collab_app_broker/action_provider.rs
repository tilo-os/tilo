//! The broker's answers to the remote-action vocabulary.
//!
//! Every caller that is not the application itself — a peer on the shell
//! network, an app or agent on this machine, the MCP bridge, the palette —
//! reaches published actions through these methods, wrapped as an
//! [`ActionProvider`](tilo_actions::remote::ActionProvider) by `BrokerApi`.
//! Authority is decided from the transport-supplied [`Caller`] alone.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use tilo_desktop_model::Workspace;

use tilo_action_calls::Reservation;
use tilo_actions::remote::{
    ACTIONS_PROVIDER, APPLICATION_CLOSE_ACTION, APPLICATION_OPEN_ACTION, APPLICATION_RESOURCE_KIND,
    APPLICATION_RESOURCE_PREFIX, ActionCallError, Caller, CataloguePage, CatalogueProvider,
    CatalogueQuery, CatalogueRow, Completer, Confirmation, InvocationReceipt, InvocationState,
    InvokeRequest, OWN_PROVIDER, Pending, ReceiptStatus, application_provider,
    application_provider_resource, application_provider_token, pending, provider_workspace,
    workspace_provider,
};
use tilo_actions::{ActionAddress, ActionDescriptor, ExecutionLocus, InputSpec};

use super::launchable::{is_launchable_provider, launchable_provider};
use super::{
    ActionDirectoryRoot, AppBrokerState, BrokerActor, DIRECTORY_MAX_PARAMS_BYTES, InvocationInputs,
    LaunchScope, PublishedSurface, app_node, confirmation_satisfied,
};
use crate::automation;

use crate::services::LaunchPlace;
use tilo_automation::SHORTCUTS_APP_ID;

const SURFACE_REVISION: &str = "surfaces:";

/// A starting app can publish its directory between two pages of the broker's
/// surface listing. Restart that listing before sending its offset to a live
/// directory that accepts only its own continuation tokens.
fn continues_surface_listing(query: &CatalogueQuery) -> bool {
    query.offset() > 0
        && query
            .revision
            .as_deref()
            .is_some_and(|revision| revision.starts_with(SURFACE_REVISION))
}

#[cfg(test)]
#[path = "agent_app_list_tests.rs"]
mod agent_app_list_tests;
#[cfg(test)]
#[path = "owner_approval_tests.rs"]
mod owner_approval_tests;

mod app_admission;
mod connection;
pub(super) mod delivering;
mod directory;
mod hosted;
pub(super) use hosted::follow_admission;
mod install_on_open;
pub use install_on_open::{install_request, release_to_install};
mod launch_child;
mod own_device;
mod publishers;
mod readiness;
mod shortcut_run;
mod workspace_nodes;
use app_admission::{
    availability_lookup, connect_request, invitation_request, own_history_request, own_view_lookup,
    programs_request, reference_request,
};
use directory::bridge_error;

/// The longest a waiter on a running invocation sleeps without a signalled
/// change, so a change nothing signals (an idle expiry) costs latency, never
/// a stalled shortcut run.
pub(super) const CHANGE_SAFETY_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);

/// Whether `message` is a response to what an app asked, or a change to what it read: what its
/// api answers as the person using it.
fn answered_as_person(message: &tilo_actions::remote::RemoteActionMessage) -> bool {
    use tilo_actions::remote::RemoteActionMessage;
    matches!(
        message,
        RemoteActionMessage::CatalogueResponse { .. }
            | RemoteActionMessage::Receipt(_)
            | RemoteActionMessage::Update { .. }
            | RemoteActionMessage::CancelResponse { .. }
            | RemoteActionMessage::ResourceReading { .. }
            | RemoteActionMessage::ConfirmationResponse { .. }
            | RemoteActionMessage::ContentPutResponse { .. }
            | RemoteActionMessage::ContentGetResponse { .. }
            | RemoteActionMessage::ContentLinkResponse { .. }
            | RemoteActionMessage::ChangesResponse { .. }
            | RemoteActionMessage::ChangedResponse { .. }
            | RemoteActionMessage::SurfaceResponse { .. }
            | RemoteActionMessage::CatalogueChanged { .. }
    )
}

/// Why an action's arguments are too large to pass, in words a caller can
/// act on: how large they are, the most one action takes, and to split.
fn oversized_argument(argument: &str) -> Option<String> {
    (argument.len() > DIRECTORY_MAX_PARAMS_BYTES).then(|| {
        format!(
            "the arguments are {} bytes, over the {} one action takes: split them over several calls of the action",
            argument.len(),
            DIRECTORY_MAX_PARAMS_BYTES
        )
    })
}

/// A retired transport run cannot use a retained caller clone. Legacy callers
/// without an execution retain their existing behavior.
pub(super) fn check_execution(caller: &Caller) -> Result<(), ActionCallError> {
    if caller.execution_id().is_some() && !caller.execution_is_live() {
        return Err(ActionCallError::Unavailable {
            reason: "execution session ended".into(),
        });
    }
    Ok(())
}

/// The workspace and application a call asks of that workspace: an app's record named by the
/// app and its path (`so.tilo.word-processor` `word-processor.document#append_paragraph`) in the
/// caller's workspace, or `workspace:<ws>` with an app's own address (`app.<app>#<verb>`) or one
/// of its published records (`tl:<app>:<id>`, and `tl:<app>` for its package) when the caller
/// works in that workspace. `None` for any other call: a call is never carried into a workspace
/// its caller is not in.
fn workspace_app_call(caller: &Caller, request: &InvokeRequest) -> Option<(String, String)> {
    let provider = request.target.provider.as_str();
    if tilo_actions::remote::names_app(provider) {
        return Some((caller.workspace()?.to_owned(), provider.to_owned()));
    }
    let workspace = provider_workspace(provider)?;
    if caller.workspace() != Some(workspace) {
        return None;
    }
    app_of_address(workspace, request.target.address.resource.as_str())
}

/// The app an address names in `workspace`: one of its published records (`tl:<app>:<id>`, or
/// `tl:<app>` for its package) or its own address (`app.<app>`). `None` for an address no app
/// publishes.
fn app_of_address(workspace: &str, resource: &str) -> Option<(String, String)> {
    if let Some(app_id) = app_of_record(resource) {
        return Some((workspace.to_owned(), app_id.to_owned()));
    }
    let app_id = resource.strip_prefix(APPLICATION_RESOURCE_PREFIX)?;
    (!app_id.is_empty() && !app_id.contains(':')).then(|| (workspace.to_owned(), app_id.to_owned()))
}

/// The app that publishes the record `resource` (`tl:<app>:<id>`, or `tl:<app>` for the app's
/// package), when it is one a tilolang app publishes. `None` for any other resource, the host's
/// own (`tl:host`) included.
fn app_of_record(resource: &str) -> Option<&str> {
    if resource == "tl:host" {
        return None;
    }
    let rest = resource.strip_prefix("tl:")?;
    let app = rest.split_once(':').map_or(rest, |(app, _)| app);
    (!app.is_empty()).then_some(app)
}

pub(super) struct LaunchDestination {
    pub(super) workspace: Workspace,
    pub(super) app_id: String,
    pub(super) record: Option<String>,
}

/// The broker as the [`ActionProvider`](tilo_actions::remote::ActionProvider) an
/// admitted application or agent connection reaches over its channel's
/// `remoteAction` api. [`OWN_PROVIDER`] names that connection itself.
#[derive(Clone)]
pub(super) struct ConnectionActionProvider {
    pub(super) state: Arc<AppBrokerState>,
    pub(super) own_peer: u64,
    /// The connection's revalidated admission: an application's own effect,
    /// directed back to it, runs under this original caller's ownership.
    pub(super) origin: super::published_invocation::InvocationCaller,
    /// The invocation delivered to this connection that the request is the work of, as it was
    /// delivered: what a provider registered on this device is told the call serves.
    pub(super) serving: Option<Arc<dyn tilo_actions::remote::Serving>>,
}

/// How long building a listing's rows may take before the device's log says so.
const SLOW_LISTING: std::time::Duration = std::time::Duration::from_millis(50);

impl tilo_actions::remote::ActionProvider for ConnectionActionProvider {
    fn resource_reads(&self) -> Option<std::sync::Arc<dyn tilo_actions::remote::ResourceReads>> {
        self.state.records()
    }

    fn query(
        &self,
        caller: &Caller,
        query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        self.state.action_query(caller, &query)
    }

    fn invoke(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        // A channel connection carries no launcher-authenticated scope, so a
        // content launch by hash is refused rather than widened.
        self.state.action_invoke_serving(
            caller,
            Some(self.own_peer),
            (Some(&self.origin), self.serving.clone()),
            &request,
        )
    }

    fn observe(&self, caller: &Caller, id: &tilo_actions::InvocationId) -> Option<InvocationState> {
        // What this connection admitted outlives the log that answered it
        // while it ran: the journal still holds it, and says so after the
        // application, the connection or this process is gone.
        self.state.action_observe(caller, id).or_else(|| {
            self.state
                .retained_observation(caller, &self.origin, *id)
                .ok()
                .flatten()
        })
    }

    fn next_change(&self, caller: &Caller, id: &tilo_actions::InvocationId) -> Option<Pending<()>> {
        // A connection interleaves many invocations, so only a change after
        // this call counts; the safety interval bounds a missed one.
        self.state
            .action_next_change(caller, id, self.state.invocation_changes())
    }

    fn cancel(
        &self,
        caller: &Caller,
        id: &tilo_actions::InvocationId,
    ) -> tilo_actions::remote::Pending<Result<(), ActionCallError>> {
        // What the connection's own person or agent invoked is owned under
        // its certificate, not its actor name: cancel it as that owner.
        if let super::published_invocation::InvocationCaller::Local { admitted, .. } = &self.origin
            && let Some(certificate) = admitted.certificate.as_ref()
            && let Some(job) = self.state.remote_job(caller, id)
        {
            let owner = super::InvocationOwner::AuthenticatedLocal {
                root: certificate.user_public_key,
                device: certificate.device_public_key,
                agent: admitted.agent_id.clone(),
            };
            if self.state.can_cancel_for_owner(job, &owner) {
                return answered_when_durable(
                    self.state
                        .request_cancellation_for_owner(job, &owner)
                        .map_err(|reason| ActionCallError::NotCancellable { reason }),
                );
            }
        }
        self.state.action_cancel(caller, id)
    }

    /// What this device says of the actions the connection's window shows: the device's decider
    /// for them, which decides each as the person at the window.
    fn shown_actions(
        &self,
        caller: &Caller,
        ask: tilo_actions::shown::ShownAsk,
    ) -> Pending<Result<Vec<tilo_actions::shown::ActionDecision>, ActionCallError>> {
        match self.state.providers() {
            Some(providers) => providers.shown_actions(caller, ask),
            None => Pending::ready(Err(ActionCallError::Unavailable {
                reason: tilo_actions::shown::UNAVAILABLE.into(),
            })),
        }
    }
}

/// The broker's own api, as the [`ActionProvider`](tilo_actions::remote::ActionProvider)
/// a shortcut run invokes its steps through. It stands for no connection:
/// every step is admitted for the run's caller under its retained original
/// ownership, with the run's grants and confirmations still checked per step.
pub(super) struct BrokerApi {
    state: Arc<AppBrokerState>,
    /// Present only for a person's device authenticated by the transport.
    /// Each read still checks the original caller against the record's grants.
    person_reads: Option<Arc<dyn tilo_actions::remote::ResourceReads>>,
    /// Protected dispatch ownership, scoped to this run rather than a connection.
    origin: Option<super::InvocationCaller>,
    /// The invocation changes the run had seen when it last observed, so
    /// a change between that observation and its next wait is not missed.
    seen: std::sync::Mutex<tokio::sync::watch::Receiver<u64>>,
    /// Whether this is a shortcut's run: its steps are looked up among the
    /// actions this device offers, whichever way the run was started.
    running_shortcut: bool,
}

impl BrokerApi {
    pub(super) fn new(state: Arc<AppBrokerState>) -> Self {
        let seen = std::sync::Mutex::new(state.invocation_changes());
        Self {
            state,
            person_reads: None,
            origin: None,
            seen,
            running_shortcut: false,
        }
    }

    pub(super) fn for_run(
        state: Arc<AppBrokerState>,
        origin: Option<super::InvocationCaller>,
    ) -> Self {
        Self {
            origin,
            ..Self::new(state)
        }
    }

    pub(super) fn for_certified_person(
        state: Arc<AppBrokerState>,
        origin: super::InvocationCaller,
    ) -> Self {
        Self {
            person_reads: state.records(),
            ..Self::for_run(state, Some(origin))
        }
    }

    /// The api a shortcut's run calls its steps through, however the run was started: one
    /// started by a press carries this device's own person rather than a saved approval, and
    /// its steps are still the actions this device offers.
    pub(super) fn for_shortcut_run(
        state: Arc<AppBrokerState>,
        origin: Option<super::InvocationCaller>,
    ) -> Self {
        Self {
            running_shortcut: true,
            ..Self::for_run(state, origin)
        }
    }

    fn step_origin(
        &self,
        invocation: tilo_actions::InvocationId,
    ) -> Option<super::InvocationCaller> {
        self.origin.clone().map(|mut origin| {
            // Only the protected native variant binds a gesture to a UUID.
            // Rebind that evidence for this step; never manufacture ownership
            // from the Caller or change a signed caller certificate.
            if let super::InvocationCaller::NativePerson { invocation: id, .. } = &mut origin {
                *id = invocation;
            }
            origin
        })
    }
}

impl tilo_actions::remote::ActionProvider for BrokerApi {
    fn resource_reads(&self) -> Option<Arc<dyn tilo_actions::remote::ResourceReads>> {
        self.person_reads.clone()
    }

    fn query(
        &self,
        caller: &Caller,
        query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        // A shortcut's run takes the steps this device offers: its saved steps were held to that
        // catalogue, and a step that reaches this device alone is still one this device runs.
        if self.running_shortcut {
            return self.state.action_query_on_device(caller, &query);
        }
        // Any other run is listed as it dispatches: under the ownership it keeps, so what reaches
        // this device alone is offered to a run its steps would reach it from.
        self.state
            .action_query_with_origin(caller, self.origin.as_ref(), &query)
    }

    fn invoke(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        // Shortcut steps (`agents.agent:<id>#answer`) and agent tool runs go through `BrokerApi`
        // directly rather than an external session: record them in this device's invocation log so
        // views (`invoked(m.turn)`) and `note_steps_under` can follow turns, tool steps, models,
        // costs, and completion.
        if let Some(records) = self.state.invocations.get() {
            let route: Arc<dyn tilo_actions::remote::ActionProvider + Send + Sync> =
                Arc::new(AppCalls::new(Arc::downgrade(&self.state)));
            records.record(
                caller,
                caller,
                &request,
                caller.workspace(),
                (route, caller.clone()),
            );
        }
        let origin = self.step_origin(request.invocation);
        self.state
            .action_invoke_with_origin(caller, None, None, origin.as_ref(), &request)
    }

    fn observe(&self, caller: &Caller, id: &tilo_actions::InvocationId) -> Option<InvocationState> {
        // Marked before the snapshot: a change racing it wakes the next
        // wait (spuriously at worst) instead of slipping past it.
        if let Ok(mut seen) = self.seen.lock() {
            seen.mark_unchanged();
        }
        self.state.action_observe(caller, id)
    }

    fn next_change(&self, caller: &Caller, id: &tilo_actions::InvocationId) -> Option<Pending<()>> {
        let seen = self.seen.lock().ok()?.clone();
        self.state.action_next_change(caller, id, seen)
    }

    fn cancel(
        &self,
        caller: &Caller,
        id: &tilo_actions::InvocationId,
    ) -> tilo_actions::remote::Pending<Result<(), ActionCallError>> {
        self.state.action_cancel(caller, id)
    }

    /// Who is in the workspace, as its membership names them: the roster a
    /// page drawing its people reads through this run.
    fn here(&self, caller: &Caller) -> Option<Vec<tilo_actions::remote::Here>> {
        self.state.here(caller)
    }
}

/// An application's calls, as the device's registry answers them ([`AppCalls`]): the admission
/// the dispatch gives a caller, so a call naming an application's record reaches the process
/// that holds it, and starts one with no window when none does. The broker, not a connection,
/// answers: the registration outlives every process it starts.
pub(super) struct AppCalls {
    state: std::sync::Weak<AppBrokerState>,
    /// The invocation changes this registration last saw, so a change between an observation
    /// and the next wait is not missed.
    seen: std::sync::Mutex<Option<tokio::sync::watch::Receiver<u64>>>,
}

impl AppCalls {
    pub(super) fn new(state: std::sync::Weak<AppBrokerState>) -> Self {
        let seen = state.upgrade().map(|state| state.invocation_changes());
        Self {
            state,
            seen: std::sync::Mutex::new(seen),
        }
    }

    fn unavailable() -> ActionCallError {
        ActionCallError::Unavailable {
            reason: "the broker that answers this app's calls stopped".into(),
        }
    }
}

impl tilo_actions::remote::ActionProvider for AppCalls {
    fn query(
        &self,
        caller: &Caller,
        query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        let Some(state) = self.state.upgrade() else {
            return Pending::ready(Err(Self::unavailable()));
        };
        state.query_here(caller, None, &query, false, false)
    }

    fn invoke(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let Some(state) = self.state.upgrade() else {
            return Pending::ready(Err(Self::unavailable()));
        };
        state.action_invoke_with_origin(caller, None, None, None, &request)
    }

    fn observe(&self, caller: &Caller, id: &tilo_actions::InvocationId) -> Option<InvocationState> {
        if let Ok(mut seen) = self.seen.lock()
            && let Some(seen) = seen.as_mut()
        {
            seen.mark_unchanged();
        }
        self.state.upgrade()?.observe_here(caller, id)
    }

    fn next_change(&self, caller: &Caller, id: &tilo_actions::InvocationId) -> Option<Pending<()>> {
        let state = self.state.upgrade()?;
        let seen = self.seen.lock().ok()?.clone()?;
        state.next_change_here(caller, id, seen)
    }

    fn cancel(
        &self,
        caller: &Caller,
        id: &tilo_actions::InvocationId,
    ) -> Pending<Result<(), ActionCallError>> {
        let Some(state) = self.state.upgrade() else {
            return Pending::ready(Err(Self::unavailable()));
        };
        state.cancel_here(caller, id)
    }
}

/// The action `offer` of the installed app `app` declares, as the catalogue
/// lists it while the app is closed. Its contract is what the signed
/// manifest says; once the app runs, its own published action admits the
/// invocation.
pub(super) fn app_open_descriptor(
    app: &crate::services::LaunchableApplication,
) -> ActionDescriptor {
    let display_name = &app.display_name;
    let (resource_kind, description) = if app.unconfined {
        (
            "applications.host-app",
            "Launch this unconfined host application into the current workspace. It runs \
             outside every Tilo sandbox with the user's own files and publishes no typed \
             actions: drive its window with the computer tool",
        )
    } else {
        (
            APPLICATION_RESOURCE_KIND,
            "Launch this application into the current workspace",
        )
    };
    ActionDescriptor {
        did: None,
        state: tilo_actions::ActionState::default(),
        semantic_identity: None,
        address: ActionAddress::new(
            format!("{APPLICATION_RESOURCE_PREFIX}{}", app.package_id),
            APPLICATION_OPEN_ACTION,
        ),
        resource_kind: resource_kind.into(),
        resource_label: display_name.clone(),
        action_label: format!("Open {display_name}"),
        keywords: Vec::new(),
        icon: None,
        description: Some(description.into()),
        locus: ExecutionLocus::default(),
        kind: tilo_actions::OperationKind::Effect,
        // It answers once the instance it started is up, naming it by
        // `peer_id` (see `workspace_open`).
        contract: tilo_actions::ActionContract {
            execution: tilo_actions::ExecutionMode::Background { cancellable: false },
            result: tilo_actions::ResultSpec::Job,
            ..tilo_actions::ActionContract::default()
        },
        // An invocation may carry the content hash of bytes to open
        // read-only as its text argument; without one the app opens empty.
        input: InputSpec::None,
        params: Vec::new(),
        view: None,
    }
}

/// A workspace's `start` of `app`: its instance with no window, where the host runs one,
/// answered with that instance as [`app_open_descriptor`]'s `open` is.
pub(super) fn app_start_descriptor(package_id: &str, display_name: &str) -> ActionDescriptor {
    let mut descriptor = app_open_descriptor(&crate::services::LaunchableApplication {
        package_id: package_id.to_owned(),
        display_name: display_name.to_owned(),
        unconfined: false,
        offers: Vec::new(),
        capabilities: Vec::new(),
        surface: None,
    });
    descriptor.address.action = tilo_actions::remote::APPLICATION_START_ACTION.into();
    descriptor.action_label = format!("Start {display_name}");
    descriptor.description =
        Some("Start this application in the current workspace without showing it".into());
    descriptor
}

/// What launching an app for `request` needs of its person on the app:
/// leave to read it when the request shows something that exists in it (a
/// record, an item of one, such as a note shared with a Viewer), whose
/// window is then read-only to a person who may only read; leave to change
/// it for anything else, an app opened on nothing in particular included.
fn launch_kind(request: &InvokeRequest) -> tilo_action_types::ActionKind {
    if request.target.address.action == APPLICATION_OPEN_ACTION
        && application_provider(&request.target.provider).is_some()
    {
        tilo_action_types::ActionKind::Read
    } else {
        tilo_action_types::ActionKind::Undoable
    }
}

/// Installed application `app` named to a caller that may not open it: its
/// resource with no action, so the caller learns the app is there and that
/// opening it is not theirs to do.
fn app_named_row(provider: &str, app: &crate::services::LaunchableApplication) -> CatalogueRow {
    let mut row = CatalogueRow::for_action(provider, &app.package_id, app_open_descriptor(app));
    row.action = None;
    row
}

fn app_close_descriptor(package_id: &str, display_name: &str) -> ActionDescriptor {
    ActionDescriptor {
        did: None,
        state: tilo_actions::ActionState::default(),
        semantic_identity: None,
        address: ActionAddress::new(
            format!("{APPLICATION_RESOURCE_PREFIX}{package_id}"),
            APPLICATION_CLOSE_ACTION,
        ),
        resource_kind: APPLICATION_RESOURCE_KIND.into(),
        resource_label: display_name.to_string(),
        action_label: format!("Close {display_name}"),
        keywords: Vec::new(),
        icon: None,
        description: Some(
            "Close this application's windows in the current workspace; opening it again \
             starts it with the permissions it holds now"
                .into(),
        ),
        locus: ExecutionLocus::default(),
        kind: tilo_actions::OperationKind::Effect,
        contract: tilo_actions::ActionContract {
            kind: tilo_actions::ActionKind::Undoable,
            risk: tilo_actions::RiskLevel::Low,
            retry: tilo_actions::RetryPolicy::Idempotent,
            ..tilo_actions::ActionContract::default()
        },
        input: InputSpec::None,
        params: Vec::new(),
        view: None,
    }
}

/// `(app, resource, action)` of every action retained for closed apps in
/// one workspace.
type RetainedAddresses = std::collections::HashSet<(String, String, String)>;

/// Which of a surface's actions a listing builds rows of.
pub(super) type Keeps<'a> = &'a dyn Fn(&ActionDescriptor) -> bool;

/// Which rows a [`AppBrokerState::eager_catalogue`] pass builds. Every
/// scope lists the same providers and puts each row it builds through the
/// same checks; a narrower one only skips rows nobody asked about — another
/// provider's, or another application's.
#[derive(Clone, Copy, Debug)]
pub(super) enum RowScope<'a> {
    /// Who publishes, and no rows.
    None,
    /// Every row the caller is offered.
    All,
    /// Every row of one provider.
    Provider(&'a str),
    /// Every row of one application, within `provider` when one is named.
    App {
        app_id: &'a str,
        provider: Option<&'a str>,
    },
}

impl RowScope<'_> {
    /// The rows `query` asks for. `max_results: 0` asks only who publishes, and a named provider
    /// or application only its own rows: build no row nobody asked for. An app named as the
    /// provider its calls address (`application:<workspace>:<app>`) is asked for its own rows,
    /// as whichever peer offers them now.
    fn asked(query: &CatalogueQuery) -> RowScope<'_> {
        let named = query.provider.as_deref().and_then(application_provider);
        let provider = query.provider.as_deref().filter(|_| named.is_none());
        let app_id = query
            .app_id
            .as_deref()
            .or_else(|| named.map(|(_, app)| app));
        match (provider, app_id) {
            (Some(provider), None) => RowScope::Provider(provider),
            (None, _) if query.max_results == 0 => RowScope::None,
            (provider, Some(app_id)) => RowScope::App { app_id, provider },
            (None, None) => RowScope::All,
        }
    }

    fn applications(
        self,
        launcher: &dyn crate::services::LauncherServices,
    ) -> Vec<crate::services::LaunchableApplication> {
        match self {
            Self::App { app_id, .. } => launcher.applications_for(app_id),
            Self::None => Vec::new(),
            Self::All | Self::Provider(_) => launcher.applications(),
        }
    }

    fn wants(self, provider: &str) -> bool {
        match self {
            Self::None => false,
            Self::All | Self::App { provider: None, .. } => true,
            Self::Provider(wanted)
            | Self::App {
                provider: Some(wanted),
                ..
            } => wanted == provider,
        }
    }

    /// Whether rows published by application `app_id` may be built. A
    /// provider publishing several applications (a workspace's) narrows to
    /// the one asked for; one application's own provider publishes its own
    /// rows either way.
    fn wants_app(self, app_id: &str) -> bool {
        match self {
            Self::None => false,
            Self::All | Self::Provider(_) => true,
            Self::App { app_id: wanted, .. } => wanted == app_id,
        }
    }

    /// Whether rows of an application provider (an installed app's actions
    /// offered while it is closed) may be built, so the installed
    /// applications need reading.
    fn wants_application_providers(self) -> bool {
        match self {
            Self::None => false,
            Self::All | Self::App { provider: None, .. } => true,
            Self::Provider(wanted)
            | Self::App {
                provider: Some(wanted),
                ..
            } => application_provider(wanted).is_some(),
        }
    }

    /// Whether rows of the live instance `peer_id` are built.
    fn wants_peer(self, peer_id: u64) -> bool {
        match self {
            Self::None => false,
            Self::All | Self::App { provider: None, .. } => true,
            Self::Provider(wanted)
            | Self::App {
                provider: Some(wanted),
                ..
            } => wanted == peer_id.to_string(),
        }
    }
}

/// The content an application's open action is asked to show. Its text
/// argument is a content hash; a typed caller (MCP, a window handing over a
/// file by its name) sends its argument map in the canonical envelope, whose
/// `content_hash` is the content, and an empty map is a plain open.
fn launch_content_hash(argument: Option<&str>) -> std::borrow::Cow<'_, str> {
    let Some(argument) = argument else {
        return "".into();
    };
    let Some(json) = argument.strip_prefix(tilo_actions::ARGUMENTS_JSON_PREFIX) else {
        return argument.into();
    };
    match serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(json) {
        Ok(map) if map.is_empty() => "".into(),
        Ok(map) => {
            match collab_types::app_actions::opened_content(
                &tilo_actions::remote::InvokeArgument::Json(map),
            ) {
                Some((hash, _)) => hash.to_owned().into(),
                None => argument.into(),
            }
        }
        Err(error) => {
            tracing::warn!(%error, "an app's open was given an argument map that does not parse");
            argument.into()
        }
    }
}

/// Map a broker refusal onto the remote vocabulary. The broker words its
/// refusals for people; only the distinctions a caller can act on are
/// recovered, everything else stays a plain refusal.
/// What a start admitted: a host action already durable, or an app's
/// invocation nobody hears of before its admission is.
pub(super) enum Started {
    Now(u64),
    Staged(super::StagedJob),
}

impl Started {
    /// The job, once delivered: never before its admission is durable.
    async fn job(self, state: &AppBrokerState) -> Result<u64, ActionCallError> {
        match self {
            Self::Now(job) => Ok(job),
            Self::Staged(staged) => staged.start(state).await.map(|job| job.id).map_err(refusal),
        }
    }
}

/// Complete `reply` with `answer` once it is known.
pub(super) fn answer_with<T: Send + 'static>(
    answer: Pending<Result<T, ActionCallError>>,
    reply: Completer<Result<T, ActionCallError>>,
) {
    answer.then(move |answer| {
        reply.complete(answer.unwrap_or_else(|| {
            Err(ActionCallError::Unavailable {
                reason: "the admission was dropped".into(),
            })
        }));
    });
}

pub(super) fn refusal(reason: String) -> ActionCallError {
    if reason.contains("not allowed") {
        ActionCallError::NotPermitted
    } else if reason.contains("no longer publishes")
        || reason.contains("unknown application action")
    {
        ActionCallError::UnknownAction
    } else {
        ActionCallError::Refused { reason }
    }
}

impl AppBrokerState {
    /// The caller an application connection's request is decided as.
    ///
    /// An application acts under its own identity: `person` is who admitted
    /// the connection, `app_id` the application it is. The app reaches what
    /// it owns — its own published surface, the launches the toolkit makes on
    /// its behalf, and actions published under its own id (the shortcut
    /// library is the shortcuts app's) — as that person, because those are
    /// the person's own clicks in it. Reading the catalogue needs the app to
    /// declare `[actions] query`; invoking another app's action needs
    /// `[actions] invoke` and is then decided for the app, which holds no
    /// role and has only what the workspace grants it. Sharing what an app
    /// shows is the workspace's invitation, which only its person makes: the
    /// app asks the shell for it as that person
    /// ([`app_admission::invitation_request`]), under their part in the workspace; so is showing
    /// them how an agent or a computer connects as them ([`app_admission::connect_request`]).
    pub(crate) fn app_api(
        &self,
        person: &Caller,
        app_id: &str,
        message: &tilo_actions::remote::RemoteActionMessage,
    ) -> Result<Caller, Box<tilo_actions::remote::RemoteActionMessage>> {
        use tilo_actions::remote::{RemoteActionMessage, refuse};
        let access = self.app_action_access(app_id);
        // With no person behind it, the process this device's daemon launched acts as the app.
        let mut as_app = match person.launched_app() {
            Some(launched) if launched.as_str() == app_id => Caller::launched(app_id),
            _ => Caller::local_app(app_id),
        };
        if let Some(owner) = person
            .acting_for_person()
            .or_else(|| person.acting().person_id())
        {
            as_app = as_app.acting_for(owner.to_owned());
        }
        if let Some(workspace) = person.workspace() {
            as_app = as_app.in_workspace(workspace);
        }
        let permitted = self.permitted(person, app_id, message, access, as_app);
        permitted.ok_or_else(|| {
            Box::new(refuse(message, ActionCallError::NotPermitted).unwrap_or(
                RemoteActionMessage::CatalogueResponse {
                    correlation: 0,
                    result: Err(ActionCallError::NotPermitted),
                },
            ))
        })
    }

    /// Who `message` from the app `app_id` runs as, when it may: the person using it, or `as_app`
    /// acting for them. `None` where the app's api does not carry it.
    fn permitted(
        &self,
        person: &Caller,
        app_id: &str,
        message: &tilo_actions::remote::RemoteActionMessage,
        access: crate::app_actions::AppActionAccess,
        as_app: Caller,
    ) -> Option<Caller> {
        use tilo_actions::remote::RemoteActionMessage;
        match message {
            RemoteActionMessage::CatalogueRequest { query, .. } => {
                (access.query || own_view_lookup(app_id, query) || availability_lookup(query))
                    .then(|| person.clone())
            }
            // Another of the person's devices is reached as the person using
            // this app: its own actions there as before, and another app's
            // where the workspace grants this app on that device, which the
            // own-device provider decides and refuses in words when missing.
            RemoteActionMessage::Invoke(request)
                if request.target.provider == tilo_action_services::own_device::PROVIDER =>
            {
                tilo_action_services::own_device::Invocation::from_argument(&request.argument)
                    .ok()
                    .map(|_| person.clone().through_app(app_id))
            }
            // The same reach asked by address (`tilo.actions`'s `call` naming a device), as
            // tilolang code asks it: the person through this app, decided as above.
            RemoteActionMessage::Invoke(request)
                if super::actions_registry::names_a_device(request) =>
            {
                Some(person.clone().through_app(app_id))
            }
            // A node of the person's own workspace asked about, shared or
            // unshared: what the person did in the app (a window shared to a
            // channel), which the workspace bounds by what the person holds there.
            // Never under the app's own identity, which the workspace knows not.
            RemoteActionMessage::Invoke(request)
                if workspace_nodes::node_ask(request)
                    .is_some_and(|(workspace, _)| person.workspace() == Some(workspace)) =>
            {
                Some(person.clone())
            }
            // An answer to an asked record is no app's reach to declare: it reaches the broker as
            // the person using the app, where every answer from a connection is refused.
            RemoteActionMessage::Invoke(request)
                if tilo_actions::remote::asked::is_resolve(&request.target) =>
            {
                Some(person.clone())
            }
            // Nor does it search another device's workspace: that is an agent's.
            RemoteActionMessage::Invoke(request)
                if tilo_workspace_records::search::is_search(&request.target) =>
            {
                None
            }
            RemoteActionMessage::Invoke(request) => {
                if self.app_owns(person, app_id, request)
                    || own_history_request(app_id, request)
                    || reference_request(request)
                    || invitation_request(request)
                    || connect_request(request)
                    || programs_request(request)
                {
                    Some(person.clone())
                } else {
                    access.invoke.then_some(as_app)
                }
            }
            RemoteActionMessage::Observe { invocation, .. }
            | RemoteActionMessage::Cancel { invocation } => {
                Some(if self.remote_job(&as_app, invocation).is_some() {
                    as_app
                } else {
                    person.clone()
                })
            }
            // The app's own records it reads as the person using it; another
            // app's as itself, acting for them, by what the workspace grants it.
            RemoteActionMessage::ResourceRead { read, .. } => Some(if read.app == app_id {
                person.clone()
            } else {
                match person.acting().person_id() {
                    Some(id) => as_app.acting_for(id),
                    None => as_app,
                }
            }),
            // What its window shows of the actions on it: the device decides each as the person
            // at the window, whose presses those are, never as the app reaching out.
            RemoteActionMessage::ShownActionsRequest { .. } => Some(person.clone()),
            // A response to what the app asked, or a change to what it read, as the person using
            // it. Every other message is one the app's api does not carry.
            other if answered_as_person(other) => Some(person.clone()),
            _ => None,
        }
    }

    /// What application `app_id` declared it may do on the API.
    pub(crate) fn app_action_access(&self, app_id: &str) -> crate::app_actions::AppActionAccess {
        self.app_action_access
            .read()
            .map(|resolver| resolver(app_id))
            .unwrap_or_default()
    }

    /// Read declared access from `resolver` from now on.
    #[cfg(test)]
    pub(crate) fn set_app_action_access(
        &self,
        resolver: crate::app_actions::AppActionAccessResolver,
    ) {
        if let Ok(mut current) = self.app_action_access.write() {
            *current = resolver;
        }
    }

    /// Whether `request` names something application `app_id` owns, as
    /// seen by the `person` using it.
    pub(super) fn app_owns(&self, person: &Caller, app_id: &str, request: &InvokeRequest) -> bool {
        let target = &request.target;
        if target
            .provider
            .starts_with(super::canonical_route::PROVIDER_PREFIX)
        {
            return self
                .canonical_token_directory(&target.provider)
                .is_ok_and(|root| {
                    root.app_id == app_id
                        && self.directory_root_for(person, root.peer_id).as_ref() == Some(&root)
                });
        }
        if target.provider == OWN_PROVIDER
            || (provider_workspace(&target.provider).is_some()
                && target
                    .address
                    .resource
                    .starts_with(APPLICATION_RESOURCE_PREFIX)
                && target.address.action == APPLICATION_OPEN_ACTION)
        {
            return true;
        }
        // The app's own action in the person's workspace, named by the app rather than by the
        // peer offering it now: the Browser raises its page's prompts this way.
        if let Some((workspace, owner)) = application_provider(&target.provider) {
            return owner == app_id && person.workspace() == Some(workspace);
        }
        if let Some(row) = self
            .eager_catalogue(person, RowScope::Provider(&target.provider))
            .0
            .into_iter()
            .find(|row| {
                row.provider == target.provider
                    && row
                        .action
                        .as_ref()
                        .is_some_and(|descriptor| descriptor.address == target.address)
            })
        {
            return row.app_id == app_id;
        }
        let Ok(peer_id) = target.provider.parse::<u64>() else {
            return false;
        };
        self.published_surfaces()
            .iter()
            .any(|surface| surface.peer_id == peer_id && surface.app_id == app_id)
            || self
                .action_directory_roots()
                .iter()
                .any(|root| root.peer_id == peer_id && root.app_id == app_id)
    }

    /// Why an agent confined to a workspace is served nothing there when the
    /// reason is not that the workspace holds nothing: this session's workspaces
    /// are not attached, the policy clock cannot be read, the workspace is
    /// gone, or the agent may no longer read in it. `None` for any other
    /// caller, and for an agent that may act in its workspace.
    fn agent_workspace_unreachable(&self, caller: &Caller) -> Option<String> {
        let workspace_id = caller.workspace()?;
        let agent = caller.acting().agent_id()?;
        let Some(membership) = self.membership.as_ref() else {
            return Some("this session's workspaces are not attached to its actions".into());
        };
        let now = match self.policy_now_ns() {
            Ok(now) => now / 1_000_000_000,
            Err(error) => return Some(format!("the policy clock cannot be read: {error}")),
        };
        let found = membership.decide_in_tree(|tree| {
            tree.workspaces
                .iter()
                .find(|workspace| workspace.id().to_string() == workspace_id)
                .map(|workspace| {
                    (
                        workspace.name.clone(),
                        tilo_workspace_service::workspaces::app_invocations::may_act_in(
                            caller, workspace, now,
                        ),
                    )
                })
        });
        match found {
            Err(error) => Some(format!("this session's workspaces cannot be read: {error}")),
            Ok(None) => Some(format!(
                "the workspace agent {agent} was admitted to is no longer on this device"
            )),
            Ok(Some((name, false))) => Some(format!(
                "agent {agent} is no longer a member of workspace {name} who may read it"
            )),
            Ok(Some((_, true))) => None,
        }
    }

    /// One policy sample of `workspace` for `caller`: `decide` runs once on the
    /// borrowed committed workspace with the caller's policy actor there, or
    /// not at all (`None`) when `caller` may not act in `workspace`. Nothing is
    /// copied; `decide` must not block or call host services.
    pub(super) fn decide_for<R>(
        &self,
        caller: &Caller,
        workspace: &str,
        decide: impl FnOnce(&Workspace, &BrokerActor, u64) -> R,
    ) -> Option<R> {
        let membership = self.membership.as_ref()?;
        // An unavailable clock offers nothing rather than deciding at an
        // unknown time.
        let now = self.policy_now_ns().ok()? / 1_000_000_000;
        // The actor consults the certificate authority: asked before the
        // workspace is borrowed, never under it.
        let actor = self.caller_actor(caller);
        membership
            .decide_in_workspace(workspace, |workspace| {
                let workspace = workspace.filter(|workspace| {
                    tilo_workspace_service::workspaces::app_invocations::may_act_in(
                        caller, workspace, now,
                    )
                })?;
                Some(decide(workspace, &actor, now))
            })
            .ok()
            .flatten()
    }

    /// The workspaces `caller` may act in, decided on one borrowed sample.
    fn workspace_ids_for(&self, caller: &Caller) -> Vec<String> {
        let (Some(membership), Ok(now)) = (
            self.membership.as_ref(),
            self.policy_now_ns().map(|now| now / 1_000_000_000),
        ) else {
            return Vec::new();
        };
        membership
            .decide_in_tree(|tree| {
                tree.workspaces
                    .iter()
                    .filter(|workspace| {
                        tilo_workspace_service::workspaces::app_invocations::may_act_in(
                            caller, workspace, now,
                        )
                    })
                    .map(|workspace| workspace.id().to_string())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    }

    /// Owned copies of the workspaces `caller` may act in, with the actor
    /// it is in each, all from one sample. Only for a pass that hands each
    /// workspace to host services (which read the host's authority
    /// themselves) and so cannot run under the borrow; only the caller's
    /// own workspaces are copied.
    pub(super) fn workspaces_for(&self, caller: &Caller) -> Vec<(Workspace, BrokerActor, u64)> {
        let Some(membership) = self.membership.as_ref() else {
            return Vec::new();
        };
        // One policy clock sample for the whole pass; an unavailable clock
        // offers nothing rather than deciding at an unknown time.
        let Ok(now) = self.policy_now_ns().map(|now| now / 1_000_000_000) else {
            return Vec::new();
        };
        let Ok(workspaces) = membership.decide_in_tree(|tree| {
            tree.workspaces
                .iter()
                .filter(|workspace| {
                    tilo_workspace_service::workspaces::app_invocations::may_act_in(
                        caller, workspace, now,
                    )
                })
                .cloned()
                .collect::<Vec<_>>()
        }) else {
            return Vec::new();
        };
        workspaces
            .into_iter()
            .map(|workspace| {
                let actor = self.caller_actor(caller);
                (workspace, actor, now)
            })
            .collect()
    }

    /// Listing a record discloses its id, title and presentation, even on the
    /// row of a write or a refused action. Decide its read independently at
    /// the record's own address. Its read row may be on a different page.
    pub(super) fn lists_record(
        workspace: &Workspace,
        actor: &BrokerActor,
        now: u64,
        app: &str,
        kind: &str,
        resource: &str,
    ) -> bool {
        let read =
            tilo_actions::action_node(&workspace.policy.node(), app, kind, resource, None, "read");
        actor.may_in(workspace, &read, tilo_action_types::ActionKind::Read, now)
    }

    /// Whether `actor` is offered the action `target` (resource kind,
    /// resource, action) the app `app` publishes under `contract`: it may
    /// take it, or would be asked first.
    pub(super) fn offered(
        workspace: &Workspace,
        actor: &BrokerActor,
        now: u64,
        app: &str,
        target: (&str, &str, &str),
        contract: &tilo_actions::ActionContract,
    ) -> bool {
        Self::member_own_offered(workspace, actor, contract)
            || actor.action_answer_in(workspace, app, target, &actor.need(contract), now)
                != tilo_action_policy::Answer::Deny
    }

    /// Whether `contract` is one the workspace's host runs for a member themselves
    /// ([`tilo_actions::MEMBER_OWN_TAG`]), `actor` being a member of `workspace`: every member is
    /// offered it, whatever its app may do with the record, and each call is admitted on its own.
    /// A caller who is no member of the workspace is offered nothing by this.
    fn member_own_offered(
        workspace: &Workspace,
        actor: &BrokerActor,
        contract: &tilo_actions::ActionContract,
    ) -> bool {
        contract.is_member_own()
            && actor
                .acting()
                .people()
                .first()
                .copied()
                .is_some_and(|person| workspace.policy.is_member(person))
    }

    /// `action` of `app` as `actor` is offered it; one it is denied is left out, or for an agent
    /// marked not allowed ([`tilo_actions::Availability::not_allowed`]): it hears it is refused.
    /// An agent is never offered a control the window draws, nor an effect which only changes
    /// what the publisher's screen shows: neither is anything it can do.
    pub(super) fn offered_to(
        workspace: &Workspace,
        actor: &BrokerActor,
        now: u64,
        app: &str,
        action: ActionDescriptor,
    ) -> Option<ActionDescriptor> {
        Self::catalogue_action(workspace, actor, now, app, action, false)
    }

    /// A lookup by name can explain a refusal on a readable record. Its
    /// diagnostic carries the same record metadata as the ordinary listing.
    fn catalogue_action(
        workspace: &Workspace,
        actor: &BrokerActor,
        now: u64,
        app: &str,
        mut action: ActionDescriptor,
        named: bool,
    ) -> Option<ActionDescriptor> {
        if !Self::lists_record(
            workspace,
            actor,
            now,
            app,
            &action.resource_kind,
            &action.address.resource,
        ) {
            return None;
        }
        if actor.is_agent() {
            if tilo_actions::kind_is_a_drawn_control(&action.resource_kind) {
                return None;
            }
            if action.kind == tilo_actions::OperationKind::Effect && action.contract.only_shows() {
                action.contract.availability = tilo_actions::Availability::shown_here();
                return named.then_some(action);
            }
        }
        let (address, need) = (&action.address, actor.need(&action.contract));
        let target = (&*action.resource_kind, &*address.resource, &*address.action);
        if !Self::member_own_offered(workspace, actor, &action.contract)
            && actor.action_answer_in(workspace, app, target, &need, now)
                == tilo_action_policy::Answer::Deny
        {
            action.contract.availability = tilo_actions::Availability::not_allowed(None);
            return (named || actor.is_agent()).then_some(action);
        }
        Some(action)
    }

    /// The action with the id `action` wherever the live app `provider` publishes it, as
    /// `caller` is offered it: the lookup of an action named by its app alone, answered from
    /// the app's whole published surface, whatever order its resources stand in. An agent
    /// hears here of an effect that only changes the publisher's screen
    /// ([`tilo_actions::Availability::shown_here`]), which no listing offers it; a control the
    /// window draws is never named to it. One the caller's role keeps from them is answered
    /// not allowed, to anyone.
    fn named_action_page(
        &self,
        caller: &Caller,
        provider: &str,
        action: &str,
    ) -> Result<CataloguePage, ActionCallError> {
        let peer_id = if provider.starts_with(super::canonical_route::PROVIDER_PREFIX) {
            self.canonical_token_directory(provider)?.peer_id
        } else {
            provider
                .parse::<u64>()
                .map_err(|_| ActionCallError::UnknownAction)?
        };
        let surface = self
            .publishers
            .surfaces
            .lock()
            .ok()
            .and_then(|surfaces| {
                surfaces
                    .get(&peer_id)
                    .filter(|surface| surface.live)
                    .cloned()
            })
            .ok_or(ActionCallError::UnknownAction)?;
        let Some((workspace, actor, now)) = self
            .workspaces_for(caller)
            .into_iter()
            .find(|(workspace, ..)| workspace.id().to_string() == surface.route.cluster_id)
        else {
            return Err(ActionCallError::NotPermitted);
        };
        let rows = surface
            .actions
            .iter()
            .filter(|published| published.address.action == action)
            .filter_map(|published| {
                Self::catalogue_action(
                    &workspace,
                    &actor,
                    now,
                    &surface.app_id,
                    published.clone(),
                    true,
                )
            })
            .map(|found| CatalogueRow::for_action(provider, &surface.app_id, found))
            .collect();
        Ok(CataloguePage {
            rows,
            exhausted: true,
            ..CataloguePage::default()
        })
    }

    /// Whether `actor` may take the action `target` now
    /// ([`tilo_action_policy::Answer::admits`]).
    pub(super) fn allowed(
        workspace: &Workspace,
        actor: &BrokerActor,
        now: u64,
        app: &str,
        target: (&str, &str, &str),
        contract: &tilo_actions::ActionContract,
    ) -> bool {
        actor
            .action_answer_in(workspace, app, target, &actor.need(contract), now)
            .admits(actor.reaches_asks())
    }

    /// Every live published surface that takes invocations, carrying its actions only where
    /// `scope` builds that surface's rows: who publishes is copied, not every app's whole
    /// surface, when that is all a caller asked.
    ///
    /// A connection that ended its stream takes nothing: an app ends its stream as it closes,
    /// before the connection it published on goes. What it published last is then the
    /// catalogue's to list as a closed app's, under its launcher, so a caller launching the
    /// app takes the place of calling a connection that answers no more.
    ///
    /// Each carries only the actions `keep` keeps: a listing of what cannot run now copies those
    /// alone, never every app's whole surface.
    pub(super) fn live_surfaces(
        &self,
        scope: RowScope<'_>,
        keep: Keeps<'_>,
    ) -> Vec<PublishedSurface> {
        // Streams before surfaces, as every routing read of both takes them.
        let Ok(streams) = self.publishers.streams.lock() else {
            return Vec::new();
        };
        self.publishers
            .surfaces
            .lock()
            .map(|surfaces| {
                surfaces
                    .values()
                    .filter(|surface| {
                        surface.live
                            && tilo_broker_core::delivery::open_stream(&streams, surface.peer_id)
                                .is_some()
                    })
                    .map(|surface| PublishedSurface {
                        peer_id: surface.peer_id,
                        app_id: surface.app_id.clone(),
                        route: surface.route.clone(),
                        actions: if scope.wants_peer(surface.peer_id)
                            && scope.wants_app(&surface.app_id)
                        {
                            surface
                                .actions
                                .iter()
                                .filter(|action| keep(action))
                                .cloned()
                                .collect()
                        } else {
                            Vec::new()
                        },
                        live: true,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    #[allow(
        clippy::too_many_lines,
        reason = "one authorization pass projects live surfaces, directories, governance and launchers so no source can skip the caller's checks"
    )]
    /// Every eager row `caller` is offered within `scope`: live application
    /// actions its role may invoke, the workspace's own governance actions,
    /// and — for a caller on this machine — launching an application it may
    /// open. An action the caller may not use is absent. Alongside them, the
    /// publishers the caller may browse or invoke, whatever the scope.
    ///
    /// A narrower scope only leaves other providers' rows, or other
    /// applications' rows, out: each row it builds passes the same checks,
    /// and comes out the same, as in [`RowScope::All`]. The installed
    /// applications and the keyboard shortcut settings are read at most once,
    /// and only when a workspace provider's rows of an application the scope
    /// asks for are built.
    pub(super) fn eager_catalogue(
        &self,
        caller: &Caller,
        scope: RowScope<'_>,
    ) -> (Vec<CatalogueRow>, Vec<CatalogueProvider>) {
        self.eager_catalogue_with_origin(caller, None, (scope, false), false, None)
    }

    /// [`Self::eager_catalogue`] for a caller that acts on this device whatever path brought the
    /// call: the shortcut library, whose saves are shortcuts this device runs. A call from the
    /// person's own shell carries this device's key, which alone does not say the call is local
    /// ([`Self::reaches_this_device`]); a shortcut save is, because the daemon that
    /// saves it is the one that will run it, so its steps are held to what this device offers.
    pub(super) fn device_catalogue(
        &self,
        caller: &Caller,
        scope: RowScope<'_>,
    ) -> (Vec<CatalogueRow>, Vec<CatalogueProvider>) {
        self.eager_catalogue_with_origin(caller, None, (scope, false), true, None)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "the catalogue is built in one pass over every provider so installed apps and shortcut settings are read at most once and each row passes the same checks"
    )]
    /// `unavailable_only` is the query's ([`CatalogueQuery::unavailable_only`]): a registered
    /// provider is asked for those rows alone, as every tilolang window asks for them every few
    /// seconds, and the rest of what it keeps is neither built nor checked.
    fn eager_catalogue_with_origin(
        &self,
        caller: &Caller,
        origin: Option<&super::InvocationCaller>,
        (scope, unavailable_only): (RowScope<'_>, bool),
        on_this_device: bool,
        filters: Option<&CatalogueQuery>,
    ) -> (Vec<CatalogueRow>, Vec<CatalogueProvider>) {
        // What cannot run now is what an app published as such: the checks below leave a
        // person's row's availability as it is (only an agent's is made not allowed), so a
        // person's listing of it builds no row of any other action, and lists no app to open.
        let only_unavailable = unavailable_only && !caller.acting().is_agent();
        let keep = |action: &ActionDescriptor| {
            !only_unavailable
                || matches!(
                    action.contract.availability,
                    tilo_actions::Availability::Unavailable { .. }
                )
        };
        // Retained surfaces of closed apps are the launchable catalogue's,
        // and only the providers whose rows are built need their actions.
        let surfaces = self.live_surfaces(scope, &keep);
        let roots = self.action_directory_roots();
        // Listed at most once, for every workspace's open and close rows.
        let mut applications = None;
        let mut rows = Vec::new();
        let mut providers = Vec::new();
        // Keyboard shortcuts are this device's own settings: offered to
        // callers on this machine, never to a remote device.
        let keyboard = self
            .services
            .keyboard_shortcuts
            .as_ref()
            .filter(|_| caller.device_public_key().is_none());
        let mut keymap = None;
        // Listing must retain the same local ownership as dispatch. A device key
        // alone does not establish that this is a local rather than remote api.
        // A provider reaching this device alone is offered only to its own processes, and one
        // only they ask for is taken, never offered.
        let local = on_this_device || self.reaches_this_device(caller, origin, None);
        let registered: Vec<_> = self
            .services
            .providers
            .as_ref()
            .map(tilo_workspace_service::workspaces::providers::Providers::all)
            .unwrap_or_default()
            .into_iter()
            .filter(|registered| registered.reach.listed())
            // What this device offers its person's other devices reaches them, through an app
            // the workspace lets drive this one: here, the device's own actions are the
            // session's services' to list, so one address stands once.
            .filter(|registered| {
                if registered.provider.as_ref() == tilo_actions::remote::DEVICE_OFFERS_PROVIDER {
                    !local
                } else {
                    registered.reach.devices() || local
                }
            })
            // An app's calls are registered as this broker itself ([`AppCalls`]): what they offer
            // is the app's surface, listed here already, and asking that registration for its rows
            // would ask this listing again.
            .filter(|registered| application_provider(&registered.provider).is_none())
            .collect();
        for (workspace, policy, now) in self.workspaces_for(caller) {
            let first = rows.len();
            let workspace_id = workspace.id().to_string();
            let mut live_apps = std::collections::HashSet::new();
            for surface in surfaces
                .iter()
                .filter(|surface| surface.live && surface.route.cluster_id == workspace_id)
            {
                live_apps.insert(surface.app_id.clone());
                providers.push(CatalogueProvider {
                    provider: surface.peer_id.to_string(),
                    app_id: surface.app_id.clone(),
                    workspace: workspace_id.clone(),
                    document_id: surface.route.document_id.clone(),
                    browsable: roots.iter().any(|root| root.peer_id == surface.peer_id),
                    live: true,
                });
                if !scope.wants_peer(surface.peer_id) || !scope.wants_app(&surface.app_id) {
                    continue;
                }
                rows.extend(
                    surface
                        .actions
                        .iter()
                        .filter_map(|action| {
                            Self::offered_to(
                                &workspace,
                                &policy,
                                now,
                                &surface.app_id,
                                action.clone(),
                            )
                        })
                        .map(|action| {
                            CatalogueRow::for_action(
                                surface.peer_id.to_string(),
                                &surface.app_id,
                                action,
                            )
                        }),
                );
            }
            if caller.workspace().is_some() {
                let retained = self.launchable_catalogue(
                    (&workspace, &policy, now),
                    (&live_apps, &keep),
                    (scope, &mut rows),
                    &mut providers,
                );
                if let Some(launcher) = self
                    .services
                    .launcher
                    .as_ref()
                    .filter(|_| scope.wants_application_providers() && !only_unavailable)
                {
                    let applications = applications.get_or_insert_with(|| {
                        (
                            scope.applications(launcher.as_ref()),
                            launcher.closes_applications(),
                        )
                    });
                    self.offered_catalogue(
                        (&workspace, &policy, now),
                        (&live_apps, &retained),
                        &applications.0,
                        (scope, &mut rows),
                    );
                }
            }
            let unlisted = roots
                .iter()
                .filter(|root| {
                    root.cluster_id == workspace_id
                        && !providers
                            .iter()
                            .any(|provider| provider.provider == root.peer_id.to_string())
                })
                .cloned()
                .collect::<Vec<_>>();
            for root in unlisted {
                providers.push(CatalogueProvider {
                    provider: root.peer_id.to_string(),
                    app_id: root.app_id.clone(),
                    workspace: workspace_id.clone(),
                    document_id: root.document_id.clone(),
                    browsable: true,
                    live: false,
                });
            }
            if caller.workspace() == Some(workspace_id.as_str()) {
                for registered in &registered {
                    // A registered provider publishes like an app's window: listed whatever rows
                    // were asked for (a query asking only who publishes builds none), so a caller
                    // finds it by its app.
                    providers.push(CatalogueProvider {
                        provider: registered.provider.to_string(),
                        app_id: registered.app.to_string(),
                        workspace: workspace_id.clone(),
                        document_id: String::new(),
                        browsable: true,
                        live: false,
                    });
                    if scope.wants(&registered.provider) && scope.wants_app(&registered.app) {
                        self.registered_rows(
                            (&workspace, &policy, now),
                            (registered, unavailable_only),
                            caller,
                            filters,
                            &mut rows,
                        );
                    }
                }
            }
            let provider = workspace_provider(&workspace_id);
            if !scope.wants(&provider) {
                continue;
            }
            // The workspace's own folder, holding its files.
            #[cfg(feature = "files")]
            if scope.wants_app(fs_protocol::tree::FILES_APP) {
                rows.extend(super::files_listing::top_rows(
                    self.services.files_open.as_ref(),
                    (&workspace, &policy, now),
                    &provider,
                ));
            }
            if let Some(governance) = self
                .services
                .workspace_governance
                .as_ref()
                .filter(|governance| scope.wants_app(governance.app_id()))
            {
                rows.extend(
                    governance
                        .descriptors(&workspace)
                        .into_iter()
                        .filter(|descriptor| {
                            Self::offered(
                                &workspace,
                                &policy,
                                now,
                                governance.app_id(),
                                (
                                    &descriptor.resource_kind,
                                    &descriptor.address.resource,
                                    &descriptor.address.action,
                                ),
                                &descriptor.contract,
                            )
                        })
                        .map(|descriptor| {
                            CatalogueRow::for_action(
                                provider.clone(),
                                governance.app_id(),
                                descriptor,
                            )
                        }),
                );
            }
            if self.services.shortcut_library.is_some() && scope.wants_app(SHORTCUTS_APP_ID) {
                rows.extend(
                    automation::descriptors(&workspace)
                        .into_iter()
                        .filter(|descriptor| {
                            Self::offered(
                                &workspace,
                                &policy,
                                now,
                                SHORTCUTS_APP_ID,
                                (
                                    &descriptor.resource_kind,
                                    &descriptor.address.resource,
                                    &descriptor.address.action,
                                ),
                                &descriptor.contract,
                            )
                        })
                        .map(|descriptor| {
                            CatalogueRow::for_action(provider.clone(), SHORTCUTS_APP_ID, descriptor)
                        }),
                );
            }
            if let Some(service) = keyboard.filter(|service| scope.wants_app(service.app_id())) {
                let keymap =
                    keymap.get_or_insert_with(settings_store::hardware::ShortcutConfig::load);
                rows.extend(
                    service
                        .catalogue_rows(&provider, keymap)
                        .into_iter()
                        .filter(|row| {
                            row.action.as_ref().is_some_and(|descriptor| {
                                Self::offered(
                                    &workspace,
                                    &policy,
                                    now,
                                    service.app_id(),
                                    (
                                        &descriptor.resource_kind,
                                        &descriptor.address.resource,
                                        &descriptor.address.action,
                                    ),
                                    &descriptor.contract,
                                )
                            })
                        }),
                );
            }
            if caller.workspace().is_some()
                && !only_unavailable
                && let Some(launcher) = self.services.launcher.as_ref()
            {
                let applications = applications.get_or_insert_with(|| {
                    (
                        scope.applications(launcher.as_ref()),
                        launcher.closes_applications(),
                    )
                });
                let (applications, closes_applications) = (&applications.0, applications.1);
                // An agent of this machine is told every installed app, one
                // it may not open by name alone: an empty list would tell it
                // there are none, and it could only guess why. Its own
                // process reads the same list from disk; a remote caller is
                // told only what it may open. So is a launched app told its
                // own application, which is how it names its own records;
                // the row offers no open the workspace did not grant. A
                // scope asking for one application is told only that one's.
                let names_unopened =
                    caller.acting().is_agent() && caller.device_public_key().is_none();
                // A caller on another device (a page in a person's browser, a member's device)
                // is offered the apps the workspace runs, never the rest of what this device's
                // package store holds: those are this device's people's to add to the workspace
                // by opening one ([`install_on_open`]).
                let offered_here =
                    |app: &str| local || install_on_open::runs(&workspace.policy, app);
                // A running app is offered to open as well: opening it brings its window
                // forward, or gives an instance running without one its window.
                for app in applications
                    .iter()
                    .filter(|app| scope.wants_app(&app.package_id) && offered_here(&app.package_id))
                {
                    if policy.may_in(
                        &workspace,
                        &app_node(&workspace, &app.package_id),
                        tilo_action_types::ActionKind::Undoable,
                        now,
                    ) {
                        rows.push(CatalogueRow::for_action(
                            provider.clone(),
                            &app.package_id,
                            app_open_descriptor(app),
                        ));
                    } else if names_unopened
                        || caller
                            .launched_app()
                            .is_some_and(|launched| launched.as_str() == app.package_id.as_str())
                    {
                        rows.push(app_named_row(&provider, app));
                    }
                }
                // A running app is offered to close where the host closes
                // apps; where it does not, an agent of this machine is still
                // told its name, which is how it addresses the app.
                rows.extend(
                    applications
                        .iter()
                        .filter(|app| scope.wants_app(&app.package_id))
                        .filter(|app| live_apps.contains(&app.package_id))
                        .filter(|app| {
                            policy.may_in(
                                &workspace,
                                &app_node(&workspace, &app.package_id),
                                tilo_action_types::ActionKind::Undoable,
                                now,
                            )
                        })
                        .filter_map(|app| {
                            if closes_applications {
                                Some(CatalogueRow::for_action(
                                    provider.clone(),
                                    &app.package_id,
                                    app_close_descriptor(&app.package_id, &app.display_name),
                                ))
                            } else {
                                names_unopened.then(|| app_named_row(&provider, app))
                            }
                        }),
                );
            }
            if let Some(added) = rows.get_mut(first..) {
                Self::mark_asks(&workspace, &policy, now, added);
                for row in added.iter_mut() {
                    let Some(app) = row.resource.id.strip_prefix(APPLICATION_RESOURCE_PREFIX)
                    else {
                        continue;
                    };
                    row.surface = applications
                        .as_ref()
                        .and_then(|(installed, _)| {
                            installed
                                .iter()
                                .find(|candidate| candidate.package_id == app)
                                .and_then(|candidate| candidate.surface.clone())
                        })
                        .or_else(|| {
                            collab_types::app_surface::bytes_of(app)
                                .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
                        });
                }
            }
        }

        (rows, providers)
    }

    /// Mark each of `rows` whose action the workspace's grants let `actor` take
    /// only after asking: it asks for confirmation, which the person gives
    /// on their own device.
    /// The rows of the registered provider `registered` that `actor` is offered, appended to
    /// `rows`, each marked where it asks first. One of the person's device settings is decided
    /// in their own workspace, where it is kept; every other row where the caller stands.
    /// With `unavailable_only`, only the rows whose action cannot run now: the checks leave a
    /// row's availability as it is, so no other row could be one the query admits. `filters` is
    /// the caller's query, narrowed the way the provider is asked, so a row the caller asks for
    /// under a parent is among those built.
    fn registered_rows(
        &self,
        decided: (&Workspace, &BrokerActor, u64),
        (registered, unavailable_only): (
            &tilo_workspace_service::workspaces::providers::Registered,
            bool,
        ),
        caller: &Caller,
        filters: Option<&CatalogueQuery>,
        rows: &mut Vec<CatalogueRow>,
    ) {
        let listed = tilo_workspace_service::workspaces::providers::Providers::rows(
            registered,
            caller,
            unavailable_only,
            filters,
        );
        #[cfg(feature = "agents")]
        if let Some(row) = Self::answer_step(decided, registered, caller, filters, &listed) {
            rows.push(row);
            return;
        }
        self.offer_registered(
            decided,
            (registered, unavailable_only),
            caller,
            listed,
            rows,
        );
    }

    /// A saved trigger can start its agent without permission to browse the
    /// roster. Resolve its already known command against the live answers.
    /// The descriptor used for invocation names only the id the step supplied.
    /// A listing, search or read still needs the record's own read grant.
    #[cfg(feature = "agents")]
    fn answer_step(
        (workspace, actor, now): (&Workspace, &BrokerActor, u64),
        registered: &tilo_workspace_service::workspaces::providers::Registered,
        caller: &Caller,
        filters: Option<&CatalogueQuery>,
        listed: &[CatalogueRow],
    ) -> Option<CatalogueRow> {
        use tilo_workspace_service::agent_shortcuts::{AGENT_KIND, ANSWER, PROVIDER, agent_of};
        use tilo_workspace_service::workspaces::providers::Reach;

        caller.shortcut_grant()?;
        if registered.provider.as_ref() != PROVIDER
            || registered.app.as_ref() != tilo_workspace_agent::OWNER
            || registered.served.is_some()
            || registered.reach != Reach::ThisDevice
        {
            return None;
        }
        let query = filters?;
        let target = query.target.as_ref()?;
        let id = agent_of(&target.resource)?;
        if target.action != ANSWER
            || query
                != &(CatalogueQuery {
                    app_id: Some(tilo_workspace_agent::OWNER.into()),
                    target: Some(target.clone()),
                    max_results: tilo_actions::remote::MAX_CATALOGUE_PAGE,
                    ..CatalogueQuery::default()
                })
            || !listed.iter().any(|row| {
                row.resource.id == target.resource
                    && row.resource.kind == AGENT_KIND
                    && row
                        .action
                        .as_ref()
                        .is_some_and(|action| action.address == *target)
            })
        {
            return None;
        }
        let action = registered.answers.invocation(target, None)?;
        if action.address != *target
            || action.resource_kind != AGENT_KIND
            || action.resource_label != id
            || !Self::offered(
                workspace,
                actor,
                now,
                tilo_workspace_agent::OWNER,
                (AGENT_KIND, &target.resource, ANSWER),
                &action.contract,
            )
        {
            return None;
        }
        let mut row = CatalogueRow::for_action(PROVIDER, tilo_workspace_agent::OWNER, action);
        Self::mark_asks(workspace, actor, now, std::slice::from_mut(&mut row));
        Some(row)
    }

    /// A provider reaching devices answers directly. Other providers answer
    /// individual levels below the records listed in the eager catalogue.
    fn registered_page(
        self: &Arc<Self>,
        caller: &Caller,
        origin: Option<&super::InvocationCaller>,
        query: &CatalogueQuery,
        (registered, on_this_device): (bool, bool),
    ) -> Option<Pending<Result<CataloguePage, ActionCallError>>> {
        let service = self.provided()?.get(query.provider.as_deref()?)?;
        let direct = registered && service.reach.devices();
        let application = application_provider(&service.provider).is_some();
        if !direct {
            query
                .parent_resource
                .as_deref()
                .filter(|parent| !parent.is_empty())?;
            let local = on_this_device || self.reaches_this_device(caller, origin, None);
            if !service.reach.listed() || !(service.reach.devices() || local) || application {
                return None;
            }
            self.decide_for(caller, caller.workspace()?, |_, _, _| ())?;
        }
        let asked = tilo_resource::label::reading_in(query.language.as_deref(), || {
            service.answers.query(caller, query.clone())
        });
        // An application's own provider is this broker again. It already ran
        // the checks against the application that owns each record.
        if direct && (application || !caller.acting().is_agent()) {
            return Some(asked);
        }
        let (state, caller) = (Arc::clone(self), caller.clone());
        let unavailable_only = query.unavailable_only;
        let by_resource = query.by_resource;
        Some(asked.map(move |page| {
            let mut page = page?;
            // The answer can arrive after access changed. A grant held when
            // the provider was asked does not authorize the records it returns.
            let workspace = caller.workspace().ok_or(ActionCallError::NotPermitted)?;
            let (here, actor, now) = state
                .decide_for(&caller, workspace, |here, actor, now| {
                    (here.clone(), actor.clone(), now)
                })
                .ok_or(ActionCallError::NotPermitted)?;
            if direct {
                page.rows.retain(|row| {
                    Self::lists_record(
                        &here,
                        &actor,
                        now,
                        &service.app,
                        &row.resource.kind,
                        &row.resource.id,
                    )
                });
                return Ok(page);
            }
            // A page asked a resource at a time comes compact, its actions named by id: each is
            // checked as a row of its own, and the page goes on as compact as it came.
            let listed = tilo_actions::remote::expand(std::mem::take(&mut page.rows));
            state.offer_registered(
                (&here, &actor, now),
                (&service, unavailable_only),
                &caller,
                listed,
                &mut page.rows,
            );
            if by_resource {
                page.rows = tilo_actions::remote::compact(std::mem::take(&mut page.rows));
            }
            Ok(page)
        }))
    }

    /// The rows of `listed`, what the registered provider `registered` answered, that `caller`
    /// is offered, appended to `rows`, each marked where it asks first; with `unavailable_only`,
    /// only those whose action cannot run now.
    fn offer_registered(
        &self,
        (workspace, actor, now): (&Workspace, &BrokerActor, u64),
        (registered, unavailable_only): (
            &tilo_workspace_service::workspaces::providers::Registered,
            bool,
        ),
        caller: &Caller,
        listed: Vec<CatalogueRow>,
        rows: &mut Vec<CatalogueRow>,
    ) {
        let decided = (workspace, actor, now);
        let offered = |action: &ActionDescriptor| {
            self.registered_decided(decided, registered, caller, action, |here, actor, now| {
                Self::lists_record(
                    here,
                    actor,
                    now,
                    &registered.app,
                    &action.resource_kind,
                    &action.address.resource,
                ) && Self::offered(
                    here,
                    actor,
                    now,
                    &registered.app,
                    (
                        &action.resource_kind,
                        &action.address.resource,
                        &action.address.action,
                    ),
                    &action.contract,
                )
            })
        };
        // A resource is listed only where it is read: the action a read of it runs
        // (`reads_action`), decided as a call of it is. One whose read the caller is refused
        // lists none of its rows, so neither its title nor its place among the titles it shares
        // says it is there.
        let mut actions: HashMap<&str, Vec<ActionDescriptor>> = HashMap::new();
        for row in &listed {
            if let Some(action) = &row.action {
                actions
                    .entry(row.resource.id.as_str())
                    .or_default()
                    .push(action.clone());
            }
        }
        let unread: HashSet<String> = actions
            .into_iter()
            .filter(|(_, actions)| {
                tilo_actions::tree::reads_action(actions).is_some_and(|read| !offered(&read))
            })
            .map(|(resource, _)| resource.to_owned())
            .collect();
        for row in listed {
            let Some(action) = row.action.as_ref() else {
                continue;
            };
            if unread.contains(&row.resource.id)
                || (unavailable_only
                    && !matches!(
                        action.contract.availability,
                        tilo_actions::Availability::Unavailable { .. }
                    ))
                || !offered(action)
            {
                continue;
            }
            let mut row = CatalogueRow {
                provider: registered.provider.to_string(),
                app_id: registered.app.to_string(),
                ..row
            };
            if let Some(action) = row.action.clone() {
                self.registered_decided(
                    decided,
                    registered,
                    caller,
                    &action,
                    |here, actor, now| {
                        Self::mark_asks(here, actor, now, std::slice::from_mut(&mut row));
                    },
                );
            }
            rows.push(row);
        }
    }

    /// `decide` run in the workspace, as the actor and at the moment `caller`'s call of `action`
    /// of `registered` is decided in: `decided`'s, or for a device's own settings, the workspace
    /// they are kept in.
    fn registered_decided<R>(
        &self,
        (workspace, actor, now): (&Workspace, &BrokerActor, u64),
        registered: &tilo_workspace_service::workspaces::providers::Registered,
        caller: &Caller,
        action: &ActionDescriptor,
        decide: impl FnOnce(&Workspace, &BrokerActor, u64) -> R,
    ) -> R {
        let kept = super::provided::device_settings_workspace(caller, registered, action).and_then(
            |own| {
                let confined = caller.clone().in_workspace(own.clone());
                self.decide_for(&confined, &own, |workspace, actor, now| {
                    (workspace.clone(), actor.clone(), now)
                })
            },
        );
        match &kept {
            Some((here, actor, now)) => decide(here, actor, *now),
            None => decide(workspace, actor, now),
        }
    }

    fn mark_asks(workspace: &Workspace, actor: &BrokerActor, now: u64, rows: &mut [CatalogueRow]) {
        for row in rows {
            let app = row.app_id.clone();
            let Some(descriptor) = row.action.as_mut() else {
                continue;
            };
            if descriptor.contract.confirmation != tilo_actions::ConfirmationPolicy::None {
                continue;
            }
            if actor.action_answer_in(
                workspace,
                &app,
                (
                    &descriptor.resource_kind,
                    &descriptor.address.resource,
                    &descriptor.address.action,
                ),
                &actor.need(&descriptor.contract),
                now,
            ) == tilo_action_policy::Answer::Ask
            {
                descriptor.contract.confirmation = tilo_actions::ConfirmationPolicy::Confirm;
            }
        }
    }

    /// Actions retained from applications that are closed in `workspace`,
    /// offered to a caller on this machine that may launch the application
    /// and use the action. Invoking one launches the app first. Returns
    /// every `(app, resource, action)` retained in the workspace, offered or
    /// not: what an app published supersedes what its manifest declares.
    /// `keep` keeps the actions whose rows are built, as [`Self::live_surfaces`]'s does.
    fn launchable_catalogue(
        &self,
        (workspace, policy, now): (&Workspace, &BrokerActor, u64),
        (live_apps, keep): (&std::collections::HashSet<String>, Keeps<'_>),
        (scope, rows): (RowScope<'_>, &mut Vec<CatalogueRow>),
        providers: &mut Vec<CatalogueProvider>,
    ) -> RetainedAddresses {
        let workspace_id = workspace.id().to_string();
        let in_workspace = self.launchable.surfaces_in(&workspace_id, keep);
        let retained = in_workspace
            .iter()
            .flat_map(|surface| {
                surface.actions.iter().map(|action| {
                    (
                        surface.app_id.clone(),
                        action.address.resource.clone(),
                        action.address.action.clone(),
                    )
                })
            })
            .collect::<RetainedAddresses>();
        for surface in in_workspace.into_iter().filter(|surface| {
            !live_apps.contains(&surface.app_id)
                && policy.may_in(
                    workspace,
                    &app_node(workspace, &surface.app_id),
                    tilo_action_types::ActionKind::Undoable,
                    now,
                )
        }) {
            let provider = launchable_provider(&surface);
            if scope.wants(&provider) && scope.wants_app(&surface.app_id) {
                rows.extend(
                    surface
                        .actions
                        .iter()
                        .filter_map(|action| {
                            Self::offered_to(
                                workspace,
                                policy,
                                now,
                                &surface.app_id,
                                action.clone(),
                            )
                        })
                        .map(|action| {
                            CatalogueRow::for_action(provider.clone(), &surface.app_id, action)
                        }),
                );
            }
            providers.push(CatalogueProvider {
                provider,
                app_id: surface.app_id.clone(),
                workspace: workspace_id.clone(),
                document_id: surface.route.document_id.clone(),
                browsable: false,
                live: false,
            });
        }
        retained
    }

    /// The actions installed applications offer while they are closed, for the apps not running
    /// in `workspace`, offered on the same terms as an action they published: the caller may
    /// launch the app and use the action. A manifest's `[[offers]]` are listed as they are
    /// declared; a signed package's compiled surface adds the verbs its package kind declares,
    /// which take no record, so an app's own actions are known from the moment it is installed
    /// rather than from its first published surface. An action the app already published there,
    /// retained in the launchable catalogue, is listed from that instead. Invoking one launches
    /// the app, and the action it publishes admits the invocation.
    fn offered_catalogue(
        &self,
        (workspace, policy, now): (&Workspace, &BrokerActor, u64),
        (live_apps, retained): (&std::collections::HashSet<String>, &RetainedAddresses),
        applications: &[crate::services::LaunchableApplication],
        (scope, rows): (RowScope<'_>, &mut Vec<CatalogueRow>),
    ) {
        let workspace_id = workspace.id().to_string();
        for app in applications.iter().filter(|app| {
            scope.wants_app(&app.package_id)
                && !app.unconfined
                && (!app.offers.is_empty() || app.surface.is_some())
                && !live_apps.contains(&app.package_id)
                && policy.may_in(
                    workspace,
                    &app_node(workspace, &app.package_id),
                    tilo_action_types::ActionKind::Undoable,
                    now,
                )
        }) {
            let provider = tilo_actions::remote::application_action_target(
                &workspace_id,
                &app.package_id,
                "",
                "",
            )
            .provider;
            if !scope.wants(&provider) {
                continue;
            }
            let mut offered: Vec<(String, String)> = Vec::new();
            for action in app
                .offers
                .iter()
                .filter(|offer| {
                    !retained.contains(&(
                        app.package_id.clone(),
                        offer.resource.clone(),
                        offer.action.clone(),
                    ))
                })
                .map(|offer| app.offered(offer))
            {
                offered.push((
                    action.address.resource.clone(),
                    action.address.action.clone(),
                ));
                if let Some(action) =
                    Self::offered_to(workspace, policy, now, &app.package_id, action)
                {
                    rows.push(CatalogueRow::for_action(
                        provider.clone(),
                        &app.package_id,
                        action,
                    ));
                }
            }
            let Some(surface) = app.surface.as_deref() else {
                continue;
            };
            let package =
                self.launchable
                    .installed_actions(&app.package_id, &app.display_name, surface);
            for action in package.into_iter().filter(|action| {
                !retained.contains(&(
                    app.package_id.clone(),
                    action.address.resource.clone(),
                    action.address.action.clone(),
                )) && !offered.iter().any(|(resource, named)| {
                    *resource == action.address.resource && *named == action.address.action
                })
            }) {
                if let Some(action) =
                    Self::offered_to(workspace, policy, now, &app.package_id, action)
                {
                    rows.push(CatalogueRow::for_action(
                        provider.clone(),
                        &app.package_id,
                        action,
                    ));
                }
            }
        }
    }

    /// One page of what `caller` is offered. A provider publishing a live
    /// directory is browsed there, on the broker's local set; everything
    /// else is answered at once from the eager surfaces.
    pub fn action_query(
        self: &Arc<Self>,
        caller: &Caller,
        query: &CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        self.action_query_with_origin(caller, None, query)
    }

    pub(super) fn action_query_with_origin(
        self: &Arc<Self>,
        caller: &Caller,
        origin: Option<&super::InvocationCaller>,
        query: &CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        self.query_here(caller, origin, query, true, false)
    }

    /// [`Self::action_query`] for a caller acting on this device whatever path brought the call:
    /// a shortcut's run, whose steps are the actions this device offers, the ones that reach this
    /// device alone among them.
    fn action_query_on_device(
        self: &Arc<Self>,
        caller: &Caller,
        query: &CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        self.query_here(caller, None, query, true, true)
    }

    /// The rows and providers of `query`'s listing at `revision`: those its first page built,
    /// for a page that continues it, and built here otherwise. `built_for` is
    /// [`Self::query_here`]'s `registered` and `on_this_device`.
    fn listed_rows(
        &self,
        caller: &Caller,
        origin: Option<&super::InvocationCaller>,
        query: &CatalogueQuery,
        built_for: (bool, bool),
        revision: &str,
    ) -> (Vec<CatalogueRow>, Vec<CatalogueProvider>) {
        let (_, on_this_device) = built_for;
        // A page that continues a listing reads the rows its first page built, at the same
        // revision: building every row again for each page of a thousand would cost the whole
        // catalogue once per page.
        let cacheable = origin.is_none()
            && (!caller.acting().is_agent()
                || self
                    .membership
                    .as_ref()
                    .is_some_and(|membership| membership.announces_policy_changes()));
        let continued = cacheable
            .then(|| {
                self.kept_listings
                    .continued(caller, query, built_for, revision)
            })
            .flatten();
        continued.unwrap_or_else(|| {
            let scope = RowScope::asked(query);
            let began = tilo_clock::now();
            // Every row is named in the language the query asks in, whichever provider builds it.
            let (rows, providers) =
                tilo_resource::label::reading_in(query.language.as_deref(), || {
                    self.eager_catalogue_with_origin(
                        caller,
                        origin,
                        (scope, query.unavailable_only),
                        on_this_device,
                        Some(query),
                    )
                });
            let took = tilo_clock::now().saturating_duration_since(began);
            if took >= SLOW_LISTING {
                tracing::info!(
                    rows = rows.len(),
                    took_ms = took.as_millis(),
                    continues = !query.cursor.is_empty(),
                    unavailable_only = query.unavailable_only,
                    "a listing built its rows slowly"
                );
            }
            if cacheable
                && query.cursor.is_empty()
                && query.page_size() > 0
                && rows.len() > query.page_size()
            {
                self.kept_listings.keep(
                    caller,
                    query,
                    built_for,
                    revision.to_owned(),
                    (&rows, &providers),
                );
            }
            (rows, providers)
        })
    }

    /// [`Self::action_query_with_origin`]; a provider the device's registry names is asked
    /// there only when `registered` says so. What answers an app's calls in the registry
    /// ([`AppCalls`]) is this broker, so it never asks the registry back.
    fn query_here(
        self: &Arc<Self>,
        caller: &Caller,
        origin: Option<&super::InvocationCaller>,
        query: &CatalogueQuery,
        registered: bool,
        on_this_device: bool,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        if let Err(error) = check_execution(caller) {
            return Pending::ready(Err(error));
        }
        if query.canonical_route.is_some() {
            return Pending::ready(self.canonical_provider_page(caller, query));
        }
        // What a folder of the workspace's tree holds is read from the tree, not the catalogue.
        #[cfg(feature = "files")]
        if let Some(page) = self.files_page(caller, query) {
            return page;
        }
        if let Some(page) =
            self.registered_page(caller, origin, query, (registered, on_this_device))
        {
            return page;
        }
        if let (Some(action), Some(provider)) = (&query.action, &query.provider) {
            return Pending::ready(self.named_action_page(caller, provider, action));
        }
        if let Some(token) = query
            .provider
            .as_deref()
            .filter(|provider| provider.starts_with(super::canonical_route::PROVIDER_PREFIX))
        {
            let root = match self.canonical_token_directory(token) {
                Ok(root)
                    if self.directory_root_for(caller, root.peer_id).as_ref() == Some(&root) =>
                {
                    root
                }
                Ok(_) => return Pending::ready(Err(ActionCallError::NotPermitted)),
                Err(error) => return Pending::ready(Err(error)),
            };
            let state = self.clone();
            let token = token.to_owned();
            return self
                .query_directory(caller, &root, query)
                .map(move |result| {
                    let mut page = result?;
                    if state.canonical_token_directory(&token)? != root {
                        return Err(ActionCallError::UnknownAction);
                    }
                    for row in &mut page.rows {
                        row.provider.clone_from(&token);
                    }
                    Ok(page)
                });
        }
        if let Some(root) = query
            .provider
            .as_deref()
            .and_then(|provider| {
                tilo_failure::ignored!(
                    "a provider that is not a peer number names a canonical, launchable or host one",
                    provider.parse::<u64>().ok()
                )
            })
            .and_then(|peer_id| self.directory_root_for(caller, peer_id))
        {
            if continues_surface_listing(query) {
                return Pending::ready(Ok(CataloguePage::stale(String::new())));
            }
            return self.query_directory(caller, &root, query);
        }
        // The revision is read before the rows: a listing may be built beside the broker's thread
        // while what it lists changes, and rows newer than their revision are listed again, where
        // rows older than it would be taken as current.
        let revision = format!(
            "{SURFACE_REVISION}{}.{}.{}",
            self.published_surfaces_generation(),
            self.action_directory_root_page(None, 0).generation,
            tilo_identity::policy_change::epoch(),
        );
        let (rows, providers) = self.listed_rows(
            caller,
            origin,
            query,
            (registered, on_this_device),
            &revision,
        );
        // Nothing at all may mean the workspace holds nothing, or that this
        // agent cannot reach it: only the first is an empty page.
        if rows.is_empty()
            && providers.is_empty()
            && let Some(reason) = self.agent_workspace_unreachable(caller)
        {
            return Pending::ready(Err(ActionCallError::Unavailable { reason }));
        }
        let mut page = CataloguePage::from_rows(revision, rows, query);
        if query.provider.is_none() {
            page.providers = providers;
        }
        // What the registered providers publish at fixed addresses, as the packages an app's code
        // compiles its calls of them against: once, on a listing's first page, and not again on
        // every page after it.
        if query.cursor.is_empty()
            && let Some(provided) = self.provided()
        {
            page.packages = provided.packages();
        }
        Pending::ready(Ok(page))
    }

    /// Admit `request` for `caller`, or report the invocation already
    /// admitted under its id. `own_peer` resolves [`OWN_PROVIDER`] for a
    /// caller that is itself an application connection, and `launch` is the
    /// application the launcher authenticated for it. Never blocks: an
    /// action published through a live directory is re-resolved by its owner
    /// on the broker's local set, and the admission arrives when it has.
    pub fn action_invoke(
        self: &Arc<Self>,
        caller: &Caller,
        own_peer: Option<u64>,
        launch: Option<&LaunchScope>,
        request: &InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        self.action_invoke_with_origin(caller, own_peer, launch, None, request)
    }

    /// [`Self::action_invoke`] for a caller whose original invocation ownership
    /// the broker holds (an admitted local connection): an application
    /// action it starts carries that ownership to the application, so a scoped
    /// effect runs under its original caller rather than without one.
    ///
    /// A call that waits for its person's yes is refused with what they are shown
    /// ([`AppBrokerState::with_asked_facts`]).
    pub(super) fn action_invoke_with_origin(
        self: &Arc<Self>,
        caller: &Caller,
        own_peer: Option<u64>,
        launch: Option<&LaunchScope>,
        origin: Option<&super::published_invocation::InvocationCaller>,
        request: &InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        self.action_invoke_admitted(caller, own_peer, launch, (origin, None), request)
    }

    /// [`Self::action_invoke_with_origin`] for an app connection's request that is the work of
    /// `serving`, an invocation delivered to that connection.
    pub(super) fn action_invoke_serving(
        self: &Arc<Self>,
        caller: &Caller,
        own_peer: Option<u64>,
        (origin, serving): (
            Option<&super::published_invocation::InvocationCaller>,
            Option<Arc<dyn tilo_actions::remote::Serving>>,
        ),
        request: &InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        self.action_invoke_admitted(caller, own_peer, None, (origin, serving), request)
    }

    fn action_invoke_admitted(
        self: &Arc<Self>,
        caller: &Caller,
        own_peer: Option<u64>,
        launch: Option<&LaunchScope>,
        (origin, serving): (
            Option<&super::published_invocation::InvocationCaller>,
            Option<Arc<dyn tilo_actions::remote::Serving>>,
        ),
        request: &InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        // A call an app makes for an invocation it runs carries that invocation as its proof
        // wherever it goes from here.
        let request = &self.with_served_proof(caller, serving.is_some(), request.clone());
        let (state, asking, asked) = (Arc::clone(self), caller.clone(), request.clone());
        self.invoke_admitted(caller, own_peer, launch, (origin, serving), request)
            .map(move |answer| match answer {
                Err(error) => Err(state.with_asked_facts(&asking, &asked, error)),
                Ok(mut receipt) => {
                    if let ReceiptStatus::Rejected { error } = &mut receipt.status {
                        let refused = std::mem::replace(error, ActionCallError::NotPermitted);
                        *error = state.with_asked_facts(&asking, &asked, refused);
                    }
                    Ok(receipt)
                }
            })
    }

    fn invoke_admitted(
        self: &Arc<Self>,
        caller: &Caller,
        own_peer: Option<u64>,
        launch: Option<&LaunchScope>,
        (origin, serving): (
            Option<&super::published_invocation::InvocationCaller>,
            Option<Arc<dyn tilo_actions::remote::Serving>>,
        ),
        request: &InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        if let Err(refused) = tilo_actions::appearance::refuse_here(request) {
            return Pending::ready(Err(refused));
        }
        // An answer to an asked record is the person's press on the system's card, where Tilo
        // asks them on their screen: nothing that reaches the broker (an app's line or window, its
        // own record included, a page, an agent) answers one. It is refused at once, in the same
        // words whether the record exists or not, never kept as a question the person never asked.
        if tilo_actions::remote::asked::is_resolve(&request.target) {
            return Pending::ready(Err(ActionCallError::Refused {
                reason: tilo_actions::remote::asked::CONFIRMED_BY_THE_SYSTEM.to_owned(),
            }));
        }
        // A call made from a resource is its caller's only where they may read that resource.
        if let Err(error) = check_execution(caller)
            .and_then(|()| self.signed_by_agent(caller, request))
            .and_then(|()| self.may_make_from(caller, request))
        {
            return Pending::ready(Err(error));
        }
        // The language's own view of the registry: the catalogue it reads and an action it calls
        // by address. Both are answered here, at the dispatch, and the call inside a `call` is
        // the caller's own child invocation, decided by the target's policy.
        if request.target.provider == ACTIONS_PROVIDER {
            return self.invoke_actions(caller, (origin, serving), request);
        }
        // An agent asks the person it works for something in its own words:
        // the question goes on this device's sheet, and their answer is the
        // invocation's outcome.
        if tilo_actions::remote::is_ask(&request.target) {
            return self.invoke_person_ask(caller, origin, request);
        }
        // Host-service replay is an observation under the original ownership,
        // not another dispatch through a possibly changed live catalogue.
        if let Some(origin) = origin {
            match self.host_action_replay(caller, origin, request) {
                Ok(Some(receipt)) => return Pending::ready(Ok(receipt)),
                Ok(None) => {}
                Err(error) => return Pending::ready(Err(error)),
            }
        }
        if request
            .target
            .provider
            .starts_with(super::canonical_route::PROVIDER_PREFIX)
        {
            // Exact UUID/request replay precedes live selection checks. A retired
            // owner must not turn an admitted request into another dispatch.
            if let Some(job) = self.remote_job(caller, &request.invocation) {
                let replay = self.reserve_invocation(caller, request);
                return Pending::ready(replay.map(|_| self.receipt_for(request.invocation, job)));
            }
            let root = match self.canonical_token_directory(&request.target.provider) {
                Ok(root)
                    if self.directory_root_for(caller, root.peer_id).as_ref() == Some(&root) =>
                {
                    root
                }
                Ok(_) => return Pending::ready(Err(ActionCallError::NotPermitted)),
                Err(error) => return Pending::ready(Err(error)),
            };
            return self.invoke_directory(caller, root, origin, request);
        }
        // A call to an app runs where its connection runs. A question about a local
        // document step the caller itself publishes already has its destination.
        if let Some((workspace, app)) = application_provider(&request.target.provider) {
            if let Err(refused) = self.refuse_undriven(caller, request) {
                return Pending::ready(Err(refused));
            }
            if let Some(peer) = own_peer
                && caller.workspace() == Some(workspace)
                && self.asks_on_own_document(peer, workspace, app, request)
            {
                self.record_kept(caller, request);
                let mut local = request.clone();
                local.target.provider = OWN_PROVIDER.into();
                return self.invoke_published(caller, own_peer, launch, origin, &local);
            }
            return self.invoke_application(caller, (origin, serving), request);
        }
        if is_launchable_provider(&request.target.provider)
            || super::windowless_instances::started_app(request).is_some()
        {
            return self.invoke_launchable(caller, origin, request);
        }
        // A call naming a running app's connection that answers nothing of it any more names
        // an app that closed while its rows were still listed: the call reaches the app the
        // way a call by address does, launching it as opening the app does, rather than being
        // refused against a connection that is gone.
        if let Some((workspace, app_id)) = self.closed_connection_call(caller, request) {
            let mut to_app = request.clone();
            to_app.target.provider = application_provider_token(&workspace, &app_id);
            return self.invoke_application(caller, (origin, serving), &to_app);
        }
        if workspace_nodes::node_ask(request).is_some() {
            return self.invoke_workspace_node(caller, origin, request);
        }
        if let Some(root) = self.directory_target(caller, request) {
            return self.invoke_directory(caller, root, origin, request);
        }
        if self.services.shortcut_library.is_some()
            && let Some(workspace) = provider_workspace(&request.target.provider)
            && let Some(shortcut) = automation::run_target(&request.target.address)
        {
            return Pending::ready(
                self.invoke_shortcut_run(caller, origin, workspace, shortcut, request),
            );
        }
        // A provider registered on this device: the host's own steps, and what its embedder
        // registered, which another device's call reaches through the same registry. A
        // workspace's governance is the service registered here, which answers the workspaces
        // it holds.
        if let Some(registered) = self.answering(&request.target) {
            return self.invoke_registered(caller, origin, serving, &registered, request);
        }
        if request.target.provider == tilo_action_services::own_device::PROVIDER {
            return Pending::ready(self.invoke_own_device(caller, origin, request));
        }
        self.invoke_published(caller, own_peer, launch, origin, request)
    }

    fn invoke_published(
        self: &Arc<Self>,
        caller: &Caller,
        own_peer: Option<u64>,
        launch: Option<&LaunchScope>,
        origin: Option<&super::published_invocation::InvocationCaller>,
        request: &InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let answered = if let Some(origin) = origin {
            self.bridge_to_application(caller, (own_peer, launch, origin, request))
        } else if provider_workspace(&request.target.provider).is_none() {
            // An app's action is found in what the app publishes as the call is made, before
            // anything later withdraws it, and its admission answers once durable without
            // waiting here.
            self.invoke_eager(caller, own_peer, launch, None, request)
        } else {
            // A workspace's action waits for its admission's journal write, so it is started on
            // a thread that may: the broker's loop answered its turn only after a disk that took
            // seconds over one fsync, and every call of the daemon stood behind it.
            let (state, caller, request) = (Arc::clone(self), caller.clone(), request.clone());
            let launch = launch.cloned();
            crate::off_loop::off_loop(move || {
                state.invoke_eager(&caller, own_peer, launch.as_ref(), None, &request)
            })
        };
        self.or_the_apps_own(caller, origin, request, answered)
    }

    /// Hand `request` to the app's live directory on this device, the answer arriving once the
    /// directory's worker took it or refused it. Admission can sign and durably record an
    /// invocation, so the turn keeps only inert ownership here; the broker revalidates it at
    /// dispatch.
    fn bridge_to_application(
        self: &Arc<Self>,
        caller: &Caller,
        (own_peer, launch, origin, request): (
            Option<u64>,
            Option<&LaunchScope>,
            &super::published_invocation::InvocationCaller,
            &InvokeRequest,
        ),
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        if let Some(job) = self.remote_job(caller, &request.invocation) {
            let replay = self.reserve_invocation(caller, request);
            return Pending::ready(replay.map(|_| self.receipt_for(request.invocation, job)));
        }
        let (reply, response) = pending();
        let delivered = self.action_directory_request_queue().deliver(
            super::ActionDirectoryBridgeRequest::InvokeEager(Box::new(
                super::EagerActionInvokeRequest {
                    caller: caller.clone(),
                    own_peer,
                    launch: launch.cloned(),
                    origin: origin.clone(),
                    request: request.clone(),
                    reply,
                },
            )),
        );
        match delivered {
            Ok(()) => response,
            Err(error) => Pending::ready(Err(bridge_error("the application", error))),
        }
    }

    /// `answered`, unless the workspace answered nothing at all to a call naming one of its
    /// apps' own actions (an app's record by the app and its path, `workspace:<ws>` and
    /// `app.<app>#<verb>`, or `workspace:<ws>` and one of the app's published records,
    /// `tl:<app>:<id>`; [`workspace_app_call`]): then the app that publishes
    /// the verb answers it, by the same application dispatch any call to that app takes, with
    /// its own grant checks. Every action is callable from anywhere — a person, an agent or a
    /// script names the workspace it works in and the app's action, without having to know the
    /// provider token the app's connection publishes it under.
    ///
    /// The workspace's own actions on an app are answered before this, never here: its open and
    /// close, and the reads of its folder the workspace's listing offers.
    fn or_the_apps_own(
        self: &Arc<Self>,
        caller: &Caller,
        origin: Option<&super::published_invocation::InvocationCaller>,
        request: &InvokeRequest,
        answered: Pending<Result<InvocationReceipt, ActionCallError>>,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let Some((workspace, app_id)) = workspace_app_call(caller, request) else {
            return answered;
        };
        let mut to_app = request.clone();
        to_app.target.provider = application_provider_token(&workspace, &app_id);
        let state = Arc::clone(self);
        let caller = caller.clone();
        let origin = origin.cloned();
        let (completer, answer) = pending();
        answered.then(move |outcome| {
            let unanswered = match &outcome {
                Some(Err(error)) => *error == ActionCallError::UnknownAction,
                Some(Ok(receipt)) => matches!(
                    &receipt.status,
                    ReceiptStatus::Rejected { error } if *error == ActionCallError::UnknownAction
                ),
                None => false,
            };
            if !unanswered || completer.is_abandoned() {
                completer.complete(outcome.unwrap_or_else(|| {
                    Err(ActionCallError::Unavailable {
                        reason: "the workspace's dispatch dropped the call".into(),
                    })
                }));
                return;
            }
            state
                .invoke_application(&caller, (origin.as_ref(), None), &to_app)
                .then(move |answered| {
                    completer.complete(answered.unwrap_or_else(|| {
                        Err(ActionCallError::Unavailable {
                            reason: "the app's dispatch dropped the call".into(),
                        })
                    }));
                });
        });
        answer
    }

    /// Run `request`, a call to an app, on this device: by the provider an app registered for
    /// its address here, or by the app, launched unless it runs.
    pub(super) fn invoke_application_here(
        self: &Arc<Self>,
        caller: &Caller,
        (origin, serving): (
            Option<&super::published_invocation::InvocationCaller>,
            Option<Arc<dyn tilo_actions::remote::Serving>>,
        ),
        request: &InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        // An app's code calls by address, naming its own app or the one it uses: an address a
        // provider registered on this device publishes is that provider's, and its call is the
        // provider's like any other, admitted under the application its registration names.
        if let Some(registered) = self.services.providers.as_ref().and_then(|providers| {
            providers.published(
                &request.target,
                tilo_workspace_service::workspaces::providers::Reach::ThisDevice,
            )
        }) {
            let mut request = request.clone();
            request.target.provider = registered.provider.to_string();
            return self.invoke_registered(caller, origin, serving, &registered, &request);
        }
        // The app runs and publishes no live action at the address — one on a record no window
        // shows, as the report a call just filed: its running instance resolves it in its
        // directory and answers it, as a call by that directory's route is. Launching would
        // start the app a second time, and that instance would publish no more of it.
        if let Some(root) = self.running_directory_for(caller, request) {
            return self.invoke_directory(caller, root, origin, request);
        }
        self.invoke_launchable(caller, origin, request)
    }

    /// The directory of the running instance of the app an application target of `request`
    /// names, on its record when the target names one, where that instance publishes no live
    /// action at the target's address and the address shows nothing (an `open`, a view): the
    /// instance that resolves an action on any of the app's resources. `None` while no instance
    /// of it keeps a directory `caller` may reach, or when a live action is there to deliver to.
    fn running_directory_for(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Option<ActionDirectoryRoot> {
        let (workspace, app_id) = application_provider(&request.target.provider)?;
        let record = application_provider_resource(&request.target.provider);
        let address = &request.target.address;
        if self.action_shows(app_id, workspace, address)
            || self
                .ready_delivery(app_id, workspace, record, address)
                .is_some()
        {
            return None;
        }
        let workspaces = self.workspace_ids_for(caller);
        self.action_directory_roots()
            .into_iter()
            .filter(|root| {
                root.app_id == app_id
                    && root.cluster_id == workspace
                    && workspaces.contains(&root.cluster_id)
                    && record.is_none_or(|record| root.document_id == record)
            })
            .min_by_key(|root| root.peer_id)
    }

    /// Invoke an action retained from a closed application: launch the app,
    /// wait for it to publish the action and its invocation stream, and
    /// admit the invocation against what it publishes then — its current
    /// contract, availability and confirmation. The wait is bounded, and a
    /// caller that stops waiting cancels the delivery.
    fn invoke_launchable(
        self: &Arc<Self>,
        caller: &Caller,
        origin: Option<&super::published_invocation::InvocationCaller>,
        request: &InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let reservation = self.reserve_invocation(caller, request);
        match reservation {
            Err(error) => return Pending::ready(Err(error)),
            Ok(Reservation::Admitted) => {
                return self.admitted_receipt(caller, request.invocation);
            }
            Ok(Reservation::Reserved) => {}
        }
        let runtime = match super::launchable::delivery_runtime() {
            Ok(runtime) => runtime,
            Err(error) => {
                if let Ok(mut log) = self.remote_invocations.lock() {
                    log.abandon(&request.invocation);
                }
                return Pending::ready(Err(ActionCallError::Unavailable {
                    reason: format!("the launch could not start: {error}"),
                }));
            }
        };
        let origin = origin.cloned();
        let (completer, answer) = pending();
        let state = Arc::clone(self);
        let caller = caller.clone();
        let request = request.clone();
        // Launching blocks and waiting for the app is an event: the launch
        // runs on the delivery runtime's blocking pool, the wait is a task
        // there, and neither runs on the broker's local set.
        runtime.spawn(async move {
            // A press waits for the workspace the shell is still joining, as an app's open does.
            // A workspace's own `start` of one of its apps waits the same way: until its
            // membership is published here, no app of it is admitted.
            let mut destination = state.admit_launchable(&caller, &request);
            let launched_in = application_provider(&request.target.provider)
                .map(|(workspace, _)| workspace)
                .or_else(|| provider_workspace(&request.target.provider));
            if matches!(destination, Err(ActionCallError::UnknownAction))
                && let Some(workspace) = launched_in
                && caller.workspace() == Some(workspace)
            {
                destination = match state
                    .workspace_once_joined(&caller, workspace, |_, _, _| ())
                    .await
                {
                    Some(()) => state.admit_launchable(&caller, &request),
                    None => Err(ActionCallError::Unavailable {
                        reason: format!("still joining {workspace}; try again"),
                    }),
                };
            }
            // A person's start of an app the workspace runs no version of installs it first, as
            // their open of it does: the app it starts keeps its records there.
            let destination = match destination {
                Ok(destination) if super::windowless_instances::started_app(&request).is_some() => {
                    state
                        .install_before_start(&caller, origin.as_ref(), &destination)
                        .await
                        .map(|()| destination)
                }
                other => other,
            };
            let started = match destination {
                Ok(destination) => {
                    state
                        .relaunch_and_deliver(
                            &completer,
                            &caller,
                            &destination,
                            origin.as_ref(),
                            &request,
                        )
                        .await
                }
                Err(error) => Err(error),
            };
            let result = match state.remote_invocations.lock() {
                Ok(mut log) => match started {
                    Ok(job) => {
                        log.complete(&request.invocation, job);
                        drop(log);
                        Ok(state.receipt_for(request.invocation, job))
                    }
                    Err(error) => {
                        log.abandon(&request.invocation);
                        Err(error)
                    }
                },
                Err(_) => Err(ActionCallError::Unavailable {
                    reason: "the invocation log is unavailable".into(),
                }),
            };
            completer.complete(result);
        });
        answer
    }

    /// Check a launchable invocation before anything starts: the caller may
    /// launch the app and use the action, and carries the confirmation its
    /// contract asks for, so a refusal never costs a launch. An application
    /// target names an app that may never have run in the workspace; what it
    /// offers is then only known once it publishes, and the delivery admits
    /// the invocation against that. Returns the workspace to launch into and
    /// the application.
    pub(super) fn admit_launchable(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Result<LaunchDestination, ActionCallError> {
        // A target names the app and the resource as it publishes them; the request stays as
        // written.
        let address = &request.target.address;
        let (workspace, app_id, record, offered) =
            if let Some((workspace, app_id)) = super::windowless_instances::started_app(request) {
                // A workspace's `start` of its app offers nothing of the app: it
                // runs the app, so the caller may launch it.
                (workspace.to_owned(), app_id.to_owned(), None, None)
            } else if let Some((workspace, app_id, offered)) = self.application_offer(request) {
                // A person's record of a kind is no record of the app's windows: any instance of
                // the app in the person's workspace serves it, started there with no record when
                // none runs, as the workspace's `start` of the app starts one.
                let record = application_provider_resource(&request.target.provider)
                    .filter(|record| collab_types::person_resource_type(record).is_none());
                (workspace, app_id, record.map(str::to_owned), offered)
            } else {
                let retained = self
                    .launchable
                    .surface_for(&request.target.provider)
                    .ok_or(ActionCallError::UnknownAction)?;
                let offered = retained
                    .actions
                    .into_iter()
                    .find(|action| {
                        action.address.resource == address.resource
                            && action.address.action == address.action
                    })
                    .ok_or(ActionCallError::UnknownAction)?;
                (
                    retained.route.cluster_id,
                    retained.app_id,
                    Some(retained.route.document_id),
                    Some(offered),
                )
            };
        // Only a caller on this machine launches apps on this desktop.
        if caller.workspace().is_none() {
            return Err(ActionCallError::UnknownAction);
        }
        // The launcher keeps the workspace past the read: only this
        // workspace's authority is copied, once every check on the same sample passed.
        let workspace_id = workspace;
        // What the offered action writes beside its record, read before the workspace is
        // borrowed: wording it asks the catalogue, which reads the same authority.
        let effects = offered.as_ref().map_or_else(Vec::new, |action| {
            let target = tilo_actions::remote::RemoteActionTarget {
                provider: request.target.provider.clone(),
                address: tilo_actions::ActionAddress::new(
                    &action.address.resource,
                    &action.address.action,
                ),
            };
            self.worded_effects(
                caller,
                &tilo_workspace_records::effects::declared_effects(&target),
            )
        });
        let workspace = self
            .decide_for(caller, &workspace_id, |workspace, policy, now| {
                // A live application target is a route to an existing action,
                // not a request to launch another instance. Reads retain their
                // read-only authority while actual launches still require
                // write, unless they only show what exists (`launch_kind`).
                if self
                    .ready_delivery(&app_id, &workspace_id, record.as_deref(), address)
                    .is_none()
                    && !policy.may_in(
                        workspace,
                        &app_node(workspace, &app_id),
                        launch_kind(request),
                        now,
                    )
                {
                    return Err(refusal(
                        "the caller is not allowed to launch that application".into(),
                    ));
                }
                if let Some(action) = &offered {
                    if !Self::allowed(
                        workspace,
                        policy,
                        now,
                        &app_id,
                        (
                            &action.resource_kind,
                            &action.address.resource,
                            &action.address.action,
                        ),
                        &action.contract,
                    ) {
                        return Err(ActionCallError::UnknownAction);
                    }
                    let argument = request.argument.to_slot();
                    let policy = action
                        .contract
                        .confirmation_for_argument(argument.as_deref());
                    if !confirmation_satisfied(&policy, request.confirmation.as_ref()) {
                        // Refused with what the person reads, so the dispatch that keeps the
                        // call as its asked record shows them the call.
                        return Err(ActionCallError::asks(super::invocation::asked_facts(
                            Some(caller),
                            action,
                            &policy,
                            argument.as_deref(),
                            &effects,
                        )));
                    }
                }
                Ok(workspace.clone())
            })
            .ok_or(ActionCallError::UnknownAction)??;
        Ok(LaunchDestination {
            workspace,
            app_id,
            record,
        })
    }

    /// The action the installed app `app_id`'s signed manifest offers at
    /// `address` while it is closed: what a launch is admitted against until
    /// the app publishes its own.
    /// The workspace, app and offered action an application target of
    /// `request` names (`application:<workspace>:<app>`): the app under the id
    /// it has now, and the action as one of its instances publishes it, as it
    /// is kept for launching, or as its manifest declares it. `None` for a
    /// target that names no application; no action when the app offers none
    /// at that address.
    pub(super) fn application_offer(
        &self,
        request: &InvokeRequest,
    ) -> Option<(String, String, Option<ActionDescriptor>)> {
        let (workspace, app_id) = application_provider(&request.target.provider)?;
        let app_id = app_id.to_owned();
        let address = &request.target.address;
        let offered = self
            .published_surfaces()
            .into_iter()
            .chain(self.launchable.surfaces())
            .filter(|surface| surface.app_id == app_id && surface.route.cluster_id == workspace)
            .find_map(|surface| {
                surface.actions.into_iter().find(|action| {
                    action.address.resource == address.resource
                        && action.address.action == address.action
                })
            })
            .or_else(|| self.installed_offer(&app_id, address));
        Some((workspace.to_owned(), app_id, offered))
    }

    /// The action the installed app `app_id` offers at `address` while no instance of it runs:
    /// one its manifest declares, or a verb its signed package's surface declares on its package
    /// kind. What a launch is admitted against until the app publishes its own.
    fn installed_offer(&self, app_id: &str, address: &ActionAddress) -> Option<ActionDescriptor> {
        let launcher = self.services.launcher.as_ref()?;
        let app = launcher
            .applications_for(app_id)
            .into_iter()
            .find(|app| app.package_id == app_id && !app.unconfined)?;
        if let Some(offer) = app
            .offers
            .iter()
            .find(|offer| offer.resource == address.resource && offer.action == address.action)
        {
            return Some(app.offered(offer));
        }
        self.launchable
            .installed_actions(app_id, &app.display_name, app.surface.as_deref()?)
            .into_iter()
            .find(|action| action.address == *address)
    }

    /// Recheck the original signed ownership while an asynchronous launch waits.
    /// The numeric dispatcher checks it again when capturing the actual offer.
    #[expect(
        clippy::too_many_lines,
        reason = "each origin's ownership is rechecked in one ordered match"
    )]
    pub(super) fn check_launch_origin(
        &self,
        caller: &Caller,
        origin: Option<&super::published_invocation::InvocationCaller>,
        workspace: &str,
    ) -> Result<(), ActionCallError> {
        check_execution(caller)?;
        if !self.is_accepting() {
            return Err(ActionCallError::NotPermitted);
        }
        let admitted = match origin {
            Some(super::published_invocation::InvocationCaller::Certified {
                caller: original,
                ..
            }) => {
                if original.workspace != workspace {
                    return Err(ActionCallError::NotPermitted);
                }
                // A durable barrier can outlive the synchronous admission
                // memo too. Verify original ownership without borrowing that
                // earlier admission, even on the same dispatch thread.
                self.checked_policy_time(original.policy_time.as_ref())
                    .map_err(refusal)?;
                let current = self
                    .verify_action_caller(&original.workspace, &original.presentation)
                    .map_err(refusal)?;
                // The barrier re-verifies the original person and device, and
                // refuses a delegated caller whose admission can no longer
                // name its owner instead of dropping the delegation.
                original
                    .reverified(&current)
                    .map_err(|_| ActionCallError::NotPermitted)?;
                original
                    .owner()
                    .map_err(|_| ActionCallError::NotPermitted)?;
                if caller.device_public_key().is_none() {
                    self.current_native_person(
                        workspace,
                        current
                            .admitted
                            .certificate
                            .as_ref()
                            .ok_or(ActionCallError::NotPermitted)?,
                    )
                    .map_err(refusal)?;
                }
                Some(current.admitted)
            }
            Some(super::published_invocation::InvocationCaller::Local {
                route,
                admitted,
                time,
                ..
            }) => {
                self.checked_policy_time(time.as_ref()).map_err(refusal)?;
                if route.cluster_id != workspace {
                    return Err(ActionCallError::NotPermitted);
                }
                // Revalidation checks current certificate and workspace policy, but
                // carries the registration forward without checking its liveness.
                // Local ownership must still name the exact private connection.
                if let Some(registration) = &admitted.worker_registration {
                    let workers = self
                        .host_workers
                        .lock()
                        .map_err(|_| refusal("worker registry unavailable".into()))?;
                    if !workers
                        .values()
                        .any(|worker| worker.worker_registration.as_ref() == Some(registration))
                    {
                        return Err(ActionCallError::NotPermitted);
                    }
                }
                let current = self
                    .revalidate_admission(route, admitted)
                    .map_err(|error| refusal(error.to_string()))?;
                self.checked_policy_time(time.as_ref()).map_err(refusal)?;
                Some(current)
            }
            Some(super::published_invocation::InvocationCaller::NativePerson {
                workspace: original_workspace,
                certificate,
                time,
                ..
            }) => {
                self.checked_policy_time(Some(time)).map_err(refusal)?;
                if original_workspace != workspace
                    || caller.acting().person_id()
                        != Some(super::person_id_for_root(certificate.user_public_key).as_str())
                {
                    return Err(ActionCallError::NotPermitted);
                }
                self.current_native_person(workspace, certificate)
                    .map_err(refusal)?;
                None
            }
            Some(super::published_invocation::InvocationCaller::Shortcut(approval)) => {
                self.current_shortcut_approval(
                    approval,
                    workspace,
                    BrokerActor::for_caller(caller).actor(),
                )
                .map_err(|reason| ActionCallError::Refused { reason })?;
                None
            }
            None => None,
        };
        if let Some(admitted) = admitted {
            let expected = admitted.broker_actor();
            let actual = BrokerActor::for_caller(caller);
            // The connection's app may act under its own identity, by what
            // the workspace grants it.
            let own_app = match origin {
                Some(super::published_invocation::InvocationCaller::Local { route, .. }) => actual
                    .app
                    .as_ref()
                    .is_some_and(|app| app.as_str() == route.app_id),
                _ => false,
            };
            if !own_app && expected.actor() != actual.actor() {
                return Err(ActionCallError::NotPermitted);
            }
        }
        Ok(())
    }

    /// Durable admission can block: recheck original ownership and sample the
    /// committed workspace and clock again immediately before the host effect.
    fn reauthorize_launch_effect(
        &self,
        ownership: (&Caller, Option<&super::InvocationCaller>, &str),
        admitted: &super::host_action_admission::AdmittedHostAction,
        app_id: &str,
    ) -> Result<Workspace, ActionCallError> {
        self.reauthorize_launch_effect_as(
            ownership,
            admitted,
            (app_id, tilo_action_types::ActionKind::Undoable),
        )
    }

    /// [`Self::reauthorize_launch_effect`] for a launch that needs `kind`
    /// on the app ([`launch_kind`]).
    fn reauthorize_launch_effect_as(
        &self,
        ownership: (&Caller, Option<&super::InvocationCaller>, &str),
        admitted: &super::host_action_admission::AdmittedHostAction,
        (app_id, kind): (&str, tilo_action_types::ActionKind),
    ) -> Result<Workspace, ActionCallError> {
        let (caller, origin, workspace) = ownership;
        let result = self
            .current_framework_authority(caller, origin, workspace)
            .and_then(|(workspace, policy, now)| {
                if policy.may_in(&workspace, &app_node(&workspace, app_id), kind, now) {
                    return Ok(workspace);
                }
                tracing::warn!(
                    %app_id,
                    caller = %policy.actor(),
                    owner = workspace.policy.owner().unwrap_or("none"),
                    "an app's launch was refused: the workspace does not let the caller open it"
                );
                Err(ActionCallError::NotPermitted)
            });
        if result.is_err() {
            self.complete_host_action(
                admitted,
                tilo_actions::InvocationUpdate::Failed {
                    invocation: admitted.invocation,
                    error: tilo_actions::ActionFailure {
                        code: "launch_authority_changed".into(),
                        message: "application authority is no longer available".into(),
                        details: None,
                        retryable: false,
                    },
                },
            )?;
        }
        result
    }

    /// Start `app_id` in `workspace` on `record` at `place` through the
    /// host's launcher, or the one a test installed in its place.
    pub(super) fn launch_retained(
        &self,
        app_id: &str,
        workspace: &Workspace,
        record: Option<&str>,
        place: &LaunchPlace,
    ) -> Result<(), String> {
        if let Some(launcher) = self.launchable.launcher() {
            return launcher(app_id, workspace, record, place);
        }
        self.services
            .launcher
            .as_ref()
            .ok_or_else(|| "application launch unsupported".to_string())?
            .launch(app_id, workspace, record, place)
    }

    /// Where a view `caller`'s action needs opens in `workspace`: where a person
    /// is looking, for the person's own invocation (a pressed call admitted as
    /// them runs as them, so it opens there too); beside the asking app's own
    /// view for a call made by an app; else beside the view the actor last
    /// worked in, so an agent or a Shortcut keeps working next to where it
    /// already is, and beside the person's view without taking their focus
    /// when it has none yet: nobody but the person moves the person's view.
    pub(super) fn launch_place(
        &self,
        caller: &Caller,
        workspace: &str,
        launch: Option<&LaunchScope>,
    ) -> LaunchPlace {
        if let Some(scope) = launch {
            return LaunchPlace::Beside {
                app_id: scope.app_id.clone(),
            };
        }
        if let Some(app_id) = caller.acting().app() {
            return LaunchPlace::Beside {
                app_id: app_id.to_string(),
            };
        }
        if caller.acting().is_person() {
            return LaunchPlace::Focus;
        }
        self.launchable
            .view_of(workspace, BrokerActor::for_caller(caller).actor())
            .map_or(LaunchPlace::Aside, |app_id| LaunchPlace::Beside { app_id })
    }

    /// The workspace and app a call names when its provider is a connection an app ended, and
    /// the call names that app's own records: the app closed, or ended the stream it takes
    /// invocations on, while the call's row was still listed. `None` for any other call — a
    /// connection of one app is no way into another app — and while it still takes the action.
    fn closed_connection_call(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Option<(String, String)> {
        let peer_id = request.target.provider.parse::<u64>().ok()?;
        let (closed_in, app) = self
            .launchable
            .closed_connection(peer_id, &request.target.address)?;
        let workspace = caller.workspace()?;
        if closed_in != workspace {
            return None;
        }
        let (workspace, app_id) = app_of_address(workspace, &request.target.address.resource)?;
        if app_id != app {
            return None;
        }
        let takes_it = self
            .publishers
            .publisher_of(
                (&app_id, &workspace, None),
                &request.target.address,
                true,
                false,
            )
            .is_some_and(|(picked, _)| picked == peer_id);
        (!takes_it).then_some((workspace, app_id))
    }

    /// The live connection of `app_id` in `workspace` that publishes `address`
    /// and can receive invocations.
    #[cfg(test)]
    pub(super) fn ready_peer(
        &self,
        app_id: &str,
        workspace: &str,
        record: Option<&str>,
        address: &tilo_actions::ActionAddress,
    ) -> Option<u64> {
        let shows = self.action_shows(app_id, workspace, address);
        let ready =
            (self.publishers).publisher_of((app_id, workspace, record), address, false, shows);
        ready.map(|(peer_id, _)| peer_id)
    }

    /// [`Self::ready_peer`] and the address that connection publishes
    /// `address` under, which is what it is delivered as.
    ///
    /// An app names its resources by its own ids (`tasks.tracker`); a
    /// component surface publishes each under its instance's alias
    /// ([`tilo_actions::BOUND_RESOURCE_PREFIX`]), which only that instance
    /// resolves. A target written with the app's id (an application target,
    /// a run's report) reaches the instance publishing it under either name,
    /// and is handed over under the one that instance published.
    pub(super) fn ready_delivery(
        &self,
        app_id: &str,
        workspace: &str,
        record: Option<&str>,
        address: &tilo_actions::ActionAddress,
    ) -> Option<(u64, tilo_actions::ActionAddress)> {
        // Asked before the tables are held: it reads them itself.
        let shows = self.action_shows(app_id, workspace, address);
        (self.publishers).publisher_of((app_id, workspace, record), address, true, shows)
    }

    pub(super) fn invoke_eager(
        self: &Arc<Self>,
        caller: &Caller,
        own_peer: Option<u64>,
        launch: Option<&LaunchScope>,
        origin: Option<&super::published_invocation::InvocationCaller>,
        request: &InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        if let Some(forward) = self.eager_forward(caller, origin, request) {
            return self.send_to_host(caller, forward);
        }
        let reservation = self.reserve_invocation(caller, request);
        match reservation {
            Err(error) => return Pending::ready(Err(error)),
            Ok(Reservation::Admitted) => {
                return self.admitted_receipt(caller, request.invocation);
            }
            Ok(Reservation::Reserved) => {}
        }
        // Signing and durable admission can block. Keep the UUID reserved, but
        // never hold the UI's lookup/enqueue mutex across those operations.
        let started = match self.start_for(caller, own_peer, launch, origin, request, request) {
            // The row a listing named may have left the app's surface between the listing and
            // this call: the app itself says what it offers now, rather than the host guessing
            // no app could still offer it. A row that is on the surface but not this caller's to
            // take is refused as it was, never asked of the app.
            Err(ActionCallError::UnknownAction)
                if !self.peer_surface_offers(
                    own_peer,
                    &request.target.provider,
                    &request.target.address,
                ) =>
            {
                return self.start_described(caller, own_peer, origin, request);
            }
            started => started,
        };
        self.finish_started(request.invocation, started)
    }

    /// Start `delivered` for `caller`: the job, once its admission is
    /// durable and delivered.
    async fn start_job(
        self: &Arc<Self>,
        caller: &Caller,
        origin: Option<&super::published_invocation::InvocationCaller>,
        delivered: &InvokeRequest,
        request: &InvokeRequest,
    ) -> Result<u64, ActionCallError> {
        self.start_for(caller, None, None, origin, delivered, request)?
            .job(self)
            .await
    }

    /// The receipt for `invocation`, given once what `started` admitted is
    /// durable and delivered.
    fn finish_started(
        self: &Arc<Self>,
        invocation: tilo_actions::InvocationId,
        started: Result<Started, ActionCallError>,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        match started {
            Err(error) => Pending::ready(self.finish_directory_admission(invocation, Err(error))),
            Ok(Started::Now(job)) => {
                Pending::ready(self.finish_directory_admission(invocation, Ok(job)))
            }
            Ok(Started::Staged(staged)) => {
                // A retry finds the job at once, and its answer waits for
                // the same write (`admitted_receipt`).
                if let Ok(mut log) = self.remote_invocations.lock() {
                    log.complete(&invocation, staged.id());
                }
                let (receipt, answered) = pending();
                let state = Arc::clone(self);
                staged.start_then(self, move |started| {
                    let started = started.map(|job| job.id).map_err(refusal);
                    receipt.complete(state.finish_directory_admission(invocation, started));
                });
                answered
            }
        }
    }

    /// The receipt for `invocation`, admitted for `caller` already, once its
    /// admission is durable and delivered: a retry is told no sooner than
    /// the first asker.
    fn admitted_receipt(
        self: &Arc<Self>,
        caller: &Caller,
        invocation: tilo_actions::InvocationId,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let Some(job) = self.remote_job(caller, &invocation) else {
            return Pending::ready(Err(ActionCallError::UnknownInvocation));
        };
        let (receipt, answered) = pending();
        self.when_durable(
            self.journal_in_flight(&invocation),
            move |state, outcome| {
                receipt.complete(
                    outcome
                        .map(|()| state.receipt_for(invocation, job))
                        .map_err(|reason| ActionCallError::Unavailable { reason }),
                );
            },
        );
        answered
    }

    pub(super) fn receipt_for(
        &self,
        invocation: tilo_actions::InvocationId,
        job: u64,
    ) -> InvocationReceipt {
        self.invocation_status(job).map_or(
            InvocationReceipt {
                invocation,
                status: ReceiptStatus::Accepted,
            },
            |update| InvocationState::new(invocation, update).receipt(),
        )
    }

    fn finish_directory_admission(
        &self,
        invocation: tilo_actions::InvocationId,
        started: Result<u64, ActionCallError>,
    ) -> Result<InvocationReceipt, ActionCallError> {
        let mut log = self
            .remote_invocations
            .lock()
            .map_err(|_| ActionCallError::Unavailable {
                reason: "the invocation log is unavailable".into(),
            })?;
        match started {
            Ok(job) => {
                log.complete(&invocation, job);
                drop(log);
                Ok(self.receipt_for(invocation, job))
            }
            Err(error) => {
                log.abandon(&invocation);
                drop(log);
                Err(error)
            }
        }
    }

    /// The action `address` names as `peer` publishes it on its latest surface, with the app and
    /// the workspace it belongs to.
    fn peer_action(
        &self,
        peer: u64,
        address: &tilo_actions::ActionAddress,
    ) -> Option<(String, String, String, ActionDescriptor)> {
        self.publishers
            .surfaces
            .lock()
            .ok()?
            .get(&peer)
            .filter(|surface| surface.live)
            .and_then(|surface| {
                let resource = surface
                    .current_resource(&address.resource, &address.action)?
                    .to_owned();
                let action = surface.actions.iter().find(|action| {
                    action.address.resource == resource && action.address.action == address.action
                })?;
                Some((
                    surface.app_id.clone(),
                    surface.route.cluster_id.clone(),
                    resource,
                    action.clone(),
                ))
            })
    }

    /// Whether the app connection `provider` names has `address` on its latest surface, with
    /// `own_peer` resolving [`OWN_PROVIDER`]: a row there the host may still refuse the caller,
    /// which is not the app's to answer.
    fn peer_surface_offers(
        &self,
        own_peer: Option<u64>,
        provider: &str,
        address: &tilo_actions::ActionAddress,
    ) -> bool {
        if provider_workspace(provider).is_some() {
            return false;
        }
        let peer = if provider == OWN_PROVIDER {
            own_peer
        } else {
            tilo_failure::ignored!(
                "a provider token that is no app connection has no surface of its own",
                provider.parse::<u64>().ok()
            )
        };
        peer.is_some_and(|peer| self.peer_action(peer, address).is_some())
    }

    /// What the app at `peer` offers now at `address`, asked of its own directory: a row a
    /// listing read before the app's surface moved on, looked up again rather than refused as
    /// unknown. Ends as `None` once the app offers no such row or its connection goes.
    fn describe_peer_action(
        &self,
        peer: u64,
        address: &tilo_actions::ActionAddress,
    ) -> Pending<Option<super::directory::Described>> {
        let (completer, answer) = pending();
        let reply = Arc::new(std::sync::Mutex::new(Some(completer)));
        self.begin_describe(peer, &reply);
        if self
            .action_directory_bridge
            .try_describe_pending(peer, &address.resource, &address.action, Arc::clone(&reply))
            .is_err()
        {
            self.finish_describe(peer, &reply, None);
        }
        answer
    }

    fn start_for(
        self: &Arc<Self>,
        caller: &Caller,
        own_peer: Option<u64>,
        launch: Option<&LaunchScope>,
        origin: Option<&super::published_invocation::InvocationCaller>,
        request: &InvokeRequest,
        original_request: &InvokeRequest,
    ) -> Result<Started, ActionCallError> {
        let address = &request.target.address;
        let argument = request.argument.to_slot();
        let provider = request.target.provider.as_str();
        if let Some(workspace) = provider_workspace(provider) {
            return self
                .start_workspace_action(
                    caller,
                    workspace,
                    launch,
                    origin,
                    request,
                    argument.as_deref(),
                )
                .map(Started::Now);
        }
        let peer_id = if provider == OWN_PROVIDER {
            own_peer.ok_or(ActionCallError::UnknownAction)?
        } else {
            provider
                .parse::<u64>()
                .map_err(|_| ActionCallError::UnknownAction)?
        };
        // Only the one action this peer offers is copied out, not every
        // app's published surface. A caller may name the app's own id for a
        // resource its window published under a transport alias, as a job
        // effect's follow-up does; the action is then delivered under the
        // alias carrying it now ([`PublishedSurface::current_resource`]).
        let (app_id, workspace, resource, action) = self
            .peer_action(peer_id, address)
            .ok_or(ActionCallError::UnknownAction)?;
        self.start_offered(
            caller,
            peer_id,
            None,
            (app_id, workspace, resource, action),
            origin,
            request,
            original_request,
        )
    }

    /// Admit the one action `offered` names, as the peer's surface published it now or as the
    /// app's own directory answered it once its page moved on: offered when the caller may take
    /// it or would be asked first, and confirmed as far as the ask it needs.
    fn start_offered(
        self: &Arc<Self>,
        caller: &Caller,
        peer_id: u64,
        described: Option<PublishedSurface>,
        (app_id, workspace, resource, action): (String, String, String, ActionDescriptor),
        origin: Option<&super::published_invocation::InvocationCaller>,
        request: &InvokeRequest,
        original_request: &InvokeRequest,
    ) -> Result<Started, ActionCallError> {
        let argument = request.argument.to_slot();
        // Offered when the caller may take it or would be asked first;
        // admission requires the confirmation an ask needs.
        let (offered, workspace) = self
            .decide_for(caller, &workspace, |workspace, policy, now| {
                Self::offered(
                    workspace,
                    policy,
                    now,
                    &app_id,
                    (
                        &action.resource_kind,
                        &action.address.resource,
                        &action.address.action,
                    ),
                    &action.contract,
                )
            })
            .and_then(|allowed| allowed.then_some((action, workspace)))
            .ok_or(ActionCallError::UnknownAction)?;
        let actor = self.caller_actor(caller);
        let token = self.confirmation_token(
            peer_id,
            &app_id,
            &offered,
            argument.as_deref(),
            &actor,
            (
                request.confirmation.as_ref(),
                self.answered_for_person(caller, request.confirmation.as_ref())?,
            ),
        )?;
        let inputs = InvocationInputs {
            original_request: Some(original_request),
            caller: Some(caller),
            requested: Some(request.invocation),
            execution: super::ExecutionScope::for_call(caller, request.invocation),
            argument: argument.as_deref(),
            actor: &actor,
            confirmation_token: token.as_deref(),
            context: request.context.clone(),
        };
        match described {
            // The app answered for the row itself: it is admitted against the surface it
            // answered on, as a row read there would be, without the page that moved on. The
            // admission boundary is the one a surface row's is.
            Some(surface) => {
                let _admission =
                    self.admission_lock
                        .lock()
                        .map_err(|_| ActionCallError::Unavailable {
                            reason: "invocation admission unavailable".into(),
                        })?;
                self.dispatch_invocation_from_offered_owned(
                    peer_id,
                    (surface, offered),
                    inputs,
                    super::AdmissionProvenance {
                        revision: None,
                        origin: origin.cloned(),
                        retained_time: None,
                    },
                )
            }
            None => self.start_invocation_confirmed_for_origin(
                peer_id,
                &resource,
                &request.target.address.action,
                inputs,
                origin.cloned(),
            ),
        }
        .map(|staged| {
            self.launchable
                .note_view(&workspace, actor.actor(), &app_id);
            Started::Staged(staged)
        })
        .map_err(super::Refusal::into_call_error)
    }

    /// Start `request` for `caller` on a row the app published when a listing named it but has
    /// moved off its surface since: the app's own directory says what it offers now, and what it
    /// answers is admitted as a row on the page would be. No row, or the app gone, is the
    /// unknown action it was.
    fn start_described(
        self: &Arc<Self>,
        caller: &Caller,
        own_peer: Option<u64>,
        origin: Option<&super::published_invocation::InvocationCaller>,
        request: &InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let provider = request.target.provider.as_str();
        let peer = if provider == OWN_PROVIDER {
            own_peer
        } else {
            tilo_failure::ignored!(
                "a provider token that is no app connection names no live directory",
                provider.parse::<u64>().ok()
            )
        };
        // A provider that is no app's connection (a workspace naming one of its apps' actions)
        // has no directory to ask: the call is unknown here, and its id is given back, so the
        // app that publishes the action takes it under the same id.
        let Some(peer) = peer else {
            return self.finish_started(request.invocation, Err(ActionCallError::UnknownAction));
        };
        let described = self.describe_peer_action(peer, &request.target.address);
        let (receipt, answered) = pending();
        let state = Arc::clone(self);
        let caller = caller.clone();
        let origin = origin.cloned();
        let request = request.clone();
        described.then(move |described| {
            // An abandoned ask answers no row, as a miss does.
            let started = match described.flatten() {
                Some((surface, action)) => {
                    let named = (
                        surface.app_id.clone(),
                        surface.route.cluster_id.clone(),
                        action.address.resource.clone(),
                        action,
                    );
                    state.start_offered(
                        &caller,
                        peer,
                        Some(surface),
                        named,
                        origin.as_ref(),
                        &request,
                        &request,
                    )
                }
                None => Err(ActionCallError::UnknownAction),
            };
            answer_with(state.finish_started(request.invocation, started), receipt);
        });
        answered
    }

    fn start_workspace_action(
        self: &Arc<Self>,
        caller: &Caller,
        workspace_id: &str,
        launch: Option<&LaunchScope>,
        origin: Option<&super::InvocationCaller>,
        request: &InvokeRequest,
        argument: Option<&str>,
    ) -> Result<u64, ActionCallError> {
        let address = &request.target.address;
        // Workspace actions hand the workspace to host services (launcher,
        // shortcut library), which cannot run under the borrow: copy only
        // this one workspace's authority.
        let Some((workspace, policy, now)) =
            self.decide_for(caller, workspace_id, |workspace, policy, now| {
                (workspace.clone(), policy.clone(), now)
            })
        else {
            return Err(ActionCallError::UnknownAction);
        };
        if let Some(result) = self.start_remaining_workspace_action(
            caller,
            origin,
            (&workspace, &policy, now),
            request,
            argument,
        ) {
            return result;
        }
        // Files' `list` and `read-text` of the workspace's folder, as its listing offers them,
        // read the tree this device holds.
        #[cfg(feature = "files")]
        if let Some(result) =
            self.start_files_read(caller, origin, request, (&workspace, &policy, now))?
        {
            return Ok(result);
        }
        if let Some(result) = self.start_app_open(
            caller,
            workspace_id,
            launch,
            origin,
            request,
            argument,
            (workspace.clone(), policy.clone(), now),
        )? {
            return Ok(result);
        }
        if let Some(app_id) = address.resource.strip_prefix(APPLICATION_RESOURCE_PREFIX)
            && address.action == APPLICATION_CLOSE_ACTION
        {
            if caller.workspace().is_none() {
                return Err(ActionCallError::UnknownAction);
            }
            if !policy.may_in(
                &workspace,
                &app_node(&workspace, app_id),
                tilo_action_types::ActionKind::Undoable,
                now,
            ) {
                return Err(ActionCallError::NotPermitted);
            }
            if !self
                .services
                .launcher
                .as_ref()
                .is_some_and(|launcher| launcher.closes_applications())
            {
                return Err(refusal(
                    "closing applications is unsupported on this host".into(),
                ));
            }
            let admitted = self.admit_host_action(
                caller,
                origin,
                super::host_action_admission::HostActionAdmission {
                    workspace: workspace_id,
                    app_id,
                    descriptor: &app_close_descriptor(app_id, app_id),
                    request,
                },
            )?;
            return self.close_application((caller, origin, workspace_id), admitted, app_id);
        }
        Err(ActionCallError::UnknownAction)
    }

    /// Admit `descriptor`, published by `app`, for `policy` in `workspace`
    /// at `now`: allowed; or, where the workspace's grants ask first, with the
    /// confirmation of the person — their own word when they act
    /// themselves, else the answer they gave on their device. Admitted, it
    /// spends the `Once` grants it relied on.
    pub(super) fn admit_answer(
        &self,
        (workspace, policy, now): (&Workspace, &BrokerActor, u64),
        app: &str,
        descriptor: &ActionDescriptor,
        (_argument, confirmation): (Option<&str>, Option<&Confirmation>),
    ) -> Result<(), ActionCallError> {
        let (answer, spent) = policy.action_verdict_in(
            workspace,
            app,
            (
                &descriptor.resource_kind,
                &descriptor.address.resource,
                &descriptor.address.action,
            ),
            &policy.need(&descriptor.contract),
            now,
        );
        let confirmed = match answer {
            tilo_action_policy::Answer::Allow => true,
            tilo_action_policy::Answer::Deny => {
                tracing::warn!(
                    app,
                    caller = %policy.actor(),
                    owner = workspace.policy.owner().unwrap_or("none"),
                    action = %descriptor.address.action,
                    "an action was refused: the workspace does not grant it to the caller"
                );
                return Err(ActionCallError::NotPermitted);
            }
            // An ask is answered only by the person's approve of the asked record this call was
            // kept as, which the dispatch admitted it again with: the system's confirm view
            // gives it. Making the call is not the answer, on any
            // connection, and a confirmation the caller wrote itself is none.
            tilo_action_policy::Answer::Ask => matches!(confirmation, Some(Confirmation::Asked(_))),
        };
        if !confirmed {
            return Err(ActionCallError::confirmation_required());
        }
        if !self.spend_once_grants(&workspace.id().to_string(), &spent) {
            return Err(ActionCallError::NotPermitted);
        }
        Ok(())
    }

    /// Whether `confirmation` answers `descriptor`'s own confirmation
    /// policy for `actor` with `argument`: the person's own word when they
    /// act themselves, else the answer they gave on their device.
    pub(super) fn confirmed_as_asked(
        actor: &BrokerActor,
        descriptor: &ActionDescriptor,
        argument: Option<&str>,
        confirmation: Option<&Confirmation>,
        approved: bool,
    ) -> bool {
        let policy = descriptor.contract.confirmation_for_argument(argument);
        if policy == tilo_actions::ConfirmationPolicy::None {
            return true;
        }
        // The person's approve of the asked record this call was kept as is their answer
        // whoever called: only the dispatch hands it back, and every frame entry refuses one it
        // did not hand back.
        if matches!(confirmation, Some(Confirmation::Asked(_))) {
            return true;
        }
        let own = actor.direct().then_some(confirmation).flatten();
        approved || confirmation_satisfied(&policy, own)
    }

    /// Launch `app_id` into `workspace`, optionally opening content-addressed
    /// bytes read-only, and record the terminal outcome as an invocation.
    pub(super) fn launch_application(
        &self,
        ownership: (&Caller, Option<&super::InvocationCaller>, &str),
        admitted: super::host_action_admission::AdmittedHostAction,
        app_id: &str,
        content: crate::services::LaunchContent<'_>,
        place: &LaunchPlace,
    ) -> Result<u64, ActionCallError> {
        // Content is only ever read through the asking application's own
        // scope; a caller without one cannot open it by hash.
        if !content.hash.is_empty() && content.caller.is_none() {
            return Err(refusal(
                "launch content requires an application the launcher authenticated".into(),
            ));
        }
        let launcher = self
            .services
            .launcher
            .as_ref()
            .ok_or_else(|| refusal("application launch unsupported".into()))?;
        let id = admitted.id;
        let invocation = admitted.invocation;
        let workspace = self.reauthorize_launch_effect(ownership, &admitted, app_id)?;
        match launcher.launch_content(app_id, &workspace, content, place) {
            // Answered with the instance it started, once that instance
            // connects with the launch's ticket and publishes.
            Ok(started) => {
                self.record_launch(admitted, (app_id, &workspace.id().to_string()), started)?;
            }
            Err(error) => self.complete_host_action(
                &admitted,
                tilo_actions::InvocationUpdate::Failed {
                    invocation,
                    error: tilo_actions::ActionFailure {
                        code: "launch_failed".into(),
                        message: error,
                        details: None,
                        retryable: false,
                    },
                },
            )?,
        }
        Ok(id)
    }

    /// Close `app_id`'s windows in `workspace` and record the terminal
    /// outcome as an invocation.
    #[allow(
        clippy::needless_pass_by_value,
        reason = "the dispatch permit is spent here: taken by value, a caller cannot complete it twice"
    )]
    pub(super) fn close_application(
        &self,
        ownership: (&Caller, Option<&super::InvocationCaller>, &str),
        admitted: super::host_action_admission::AdmittedHostAction,
        app_id: &str,
    ) -> Result<u64, ActionCallError> {
        let launcher = self
            .services
            .launcher
            .as_ref()
            .filter(|launcher| launcher.closes_applications())
            .ok_or_else(|| refusal("closing applications is unsupported on this host".into()))?;
        let id = admitted.id;
        let invocation = admitted.invocation;
        let workspace = self.reauthorize_launch_effect(ownership, &admitted, app_id)?;
        let update = match launcher.close(app_id, &workspace) {
            Ok(()) => tilo_actions::InvocationUpdate::Succeeded {
                invocation,
                output: tilo_actions::ActionOutput::default(),
            },
            Err(error) => tilo_actions::InvocationUpdate::Failed {
                invocation,
                error: tilo_actions::ActionFailure {
                    code: "close_failed".into(),
                    message: error,
                    details: None,
                    retryable: false,
                },
            },
        };
        self.complete_host_action(&admitted, update)?;
        Ok(id)
    }

    /// The request as the idempotency log identifies it. The confirmation
    /// it carries is evidence an admission already used, not part of the
    /// invocation: a retry carrying another grant — or none, as a caller
    /// that already saw the answer sends — is the same invocation and gets
    /// its receipt, never a conflict.
    pub(crate) fn invocation_identity(request: &InvokeRequest) -> InvokeRequest {
        InvokeRequest {
            confirmation: None,
            ..request.clone()
        }
    }

    /// Reserves `request`'s invocation in the idempotency log, keyed by
    /// [`Self::invocation_identity`].
    pub(crate) fn reserve_invocation(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Result<Reservation, ActionCallError> {
        self.remote_invocations
            .lock()
            .map_err(|_| ActionCallError::Unavailable {
                reason: "the invocation log is unavailable".into(),
            })?
            .reserve(caller, &Self::invocation_identity(request))
    }

    #[must_use]
    pub fn remote_job(&self, caller: &Caller, id: &tilo_actions::InvocationId) -> Option<u64> {
        check_execution(caller).ok()?;
        self.remote_invocations
            .lock()
            .ok()
            .and_then(|log| log.get(caller, id).copied())
    }

    /// The providers this device's embedder registered, when it hands the broker any.
    fn provided(&self) -> Option<&tilo_workspace_service::workspaces::providers::Providers> {
        self.services.providers.as_ref()
    }

    /// The latest state of an invocation `caller` admitted.
    pub fn action_observe(
        &self,
        caller: &Caller,
        id: &tilo_actions::InvocationId,
    ) -> Option<InvocationState> {
        if let Some(state) = self
            .provided()
            .and_then(|providers| providers.observe(caller, id))
        {
            return state;
        }
        self.observe_here(caller, id)
            .or_else(|| self.observe_sent_on(caller, id))
    }

    /// [`Self::action_observe`] of an invocation this broker took itself, not the registry.
    fn observe_here(
        &self,
        caller: &Caller,
        id: &tilo_actions::InvocationId,
    ) -> Option<InvocationState> {
        let job = self.remote_job(caller, id)?;
        let state = InvocationState::new(*id, self.invocation_status(job)?)
            .with_untrusted(self.untrusted_job(job));
        // A live view is a followed read: each item is its whole answer.
        Some(if self.live_views.serves(job) {
            state.of_read()
        } else {
            state
        })
    }

    /// Resolves once an invocation changes after what `seen` has seen, or
    /// after [`CHANGE_SAFETY_INTERVAL`] without one — the
    /// [`ActionProvider::next_change`](tilo_actions::remote::ActionProvider::next_change)
    /// of the broker's providers. `None` for an invocation `caller` did not
    /// admit.
    pub(super) fn action_next_change(
        &self,
        caller: &Caller,
        id: &tilo_actions::InvocationId,
        seen: tokio::sync::watch::Receiver<u64>,
    ) -> Option<Pending<()>> {
        if let Some(change) = self
            .provided()
            .and_then(|providers| providers.next_change(caller, id))
        {
            return change;
        }
        if let Some(change) = self.next_change_sent_on(caller, id) {
            return Some(change);
        }
        self.next_change_here(caller, id, seen)
    }

    /// [`Self::action_next_change`] of an invocation this broker took itself.
    fn next_change_here(
        &self,
        caller: &Caller,
        id: &tilo_actions::InvocationId,
        mut seen: tokio::sync::watch::Receiver<u64>,
    ) -> Option<Pending<()>> {
        self.remote_job(caller, id)?;
        let (changed, change) = pending();
        let wait = async move {
            tokio::select! {
                _ = seen.changed() => {}
                () = tilo_rt::sleep(CHANGE_SAFETY_INTERVAL) => {}
                // A waiter that found its answer some other way (it observed
                // the invocation finished) holds no task for the interval.
                () = changed.abandoned() => return,
            }
            changed.complete(());
        };
        // A waiter on a thread of its own (the control API's connections) waits on the app
        // runtime: without one it would hear no change and ask again at once.
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            drop(runtime.spawn(wait));
        } else {
            drop(tilo_rt::try_part().ok()?.spawn(wait));
        }
        Some(change)
    }

    /// `Self::action_next_change` counting only changes after this call:
    /// the `next_change` of a provider whose waiter asks before it observes, so a
    /// change between the two still wakes it. Authorized exactly
    /// as [`Self::action_observe`]: `None` for an invocation `caller` did not
    /// admit.
    pub fn action_next_change_after_now(
        &self,
        caller: &Caller,
        id: &tilo_actions::InvocationId,
    ) -> Option<Pending<()>> {
        self.action_next_change(caller, id, self.invocation_changes())
    }

    /// Resolves on the next announcement of what an authorization decision reads, or after
    /// [`CHANGE_SAFETY_INTERVAL`] without one: what a waiter re-reads the workspace's roster on
    /// ([`tilo_actions::remote::ActionProvider::changed`]). The announcement is process-wide, so a
    /// change another device's session made, or a tool that rewrote the identity store, wakes it
    /// as well; a wake that finds the roster as it was costs one read.
    pub fn policy_changed(&self) -> Pending<()> {
        let (woken, mut wakes) = tokio::sync::mpsc::channel::<()>(1);
        let watch = tilo_identity::policy_change::Watch::new(move || {
            let _ = woken.try_send(());
        });
        // Armed before it is handed out, so a change made between the caller's read and this
        // answer is reported instead of waited past.
        let seen = watch.arm();
        let (changed, change) = pending();
        let wait = async move {
            if tilo_identity::policy_change::epoch() == seen {
                tokio::select! {
                    _ = wakes.recv() => {}
                    () = tilo_rt::sleep(CHANGE_SAFETY_INTERVAL) => {}
                    // A waiter that found its answer some other way holds no task meanwhile.
                    () = changed.abandoned() => return,
                }
            }
            drop(watch);
            changed.complete(());
        };
        // A waiter on a thread of its own (the control API's connections) waits on the app
        // runtime: without one it would hear no change.
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            drop(runtime.spawn(wait));
        } else if let Ok(runtime) = tilo_rt::try_part() {
            drop(runtime.spawn(wait));
        }
        change
    }

    /// Ask an invocation `caller` admitted to stop, answered once the
    /// request is durable.
    ///
    /// The answer is an error when `caller` admitted no such invocation or it
    /// cannot be cancelled.
    pub fn action_cancel(
        &self,
        caller: &Caller,
        id: &tilo_actions::InvocationId,
    ) -> Pending<Result<(), ActionCallError>> {
        if let Some(cancelled) = self
            .provided()
            .and_then(|providers| providers.cancel(caller, id))
        {
            return cancelled;
        }
        if let Some(cancelled) = self.cancel_sent_on(caller, id) {
            return cancelled;
        }
        // A call kept as the person's asked record waits for their answer, not as a job: its
        // caller taking it back withdraws the record, as what asked going away does.
        if self
            .services
            .shell
            .as_ref()
            .and_then(|shell| shell.workspaces.asked_store())
            .is_some_and(|store| store.withdraw_call(caller, *id, TAKEN_BACK))
        {
            return Pending::ready(Ok(()));
        }
        self.cancel_here(caller, id)
    }

    /// [`Self::action_cancel`] of an invocation this broker took itself.
    fn cancel_here(
        &self,
        caller: &Caller,
        id: &tilo_actions::InvocationId,
    ) -> Pending<Result<(), ActionCallError>> {
        let Some(job) = self.remote_job(caller, id) else {
            return Pending::ready(Err(ActionCallError::UnknownInvocation));
        };
        // An invocation holding an engine job is cancelled through the daemon that runs it:
        // its jobs read cancelled, their `done` handlers run once, and the invocation answers
        // cancelled.
        if self.cancel_held_jobs(id) {
            return Pending::ready(Ok(()));
        }
        if let Some(cancelled) = self.live_views.cancel(job, None) {
            return Pending::ready(
                cancelled.map_err(|reason| ActionCallError::NotCancellable { reason }),
            );
        }
        // A host step that declared itself cancellable stops on its own flag, and answers as
        // cancelled when it does.
        if self.stop_host_step(job) {
            return Pending::ready(Ok(()));
        }
        // The caller's own record names the invocation, so it is the caller that started it.
        answered_when_durable(
            self.request_cancellation_by_starter(job)
                .map_err(|reason| ActionCallError::NotCancellable { reason }),
        )
    }
}

/// What every card of an asked call reads once its caller took the call back.
const TAKEN_BACK: &str = "Whoever asked took the question back";

/// The answer to a request `staged` in the journal: given once its write
/// resolves, and never sooner.
pub(super) fn answered_when_durable(
    staged: Result<tilo_invocation_journal::Durable, ActionCallError>,
) -> Pending<Result<(), ActionCallError>> {
    let durable = match staged {
        Ok(durable) => durable,
        Err(error) => return Pending::ready(Err(error)),
    };
    let (answer, answered) = tilo_actions::remote::pending();
    durable.then(move |outcome| {
        answer.complete(outcome.map_err(|reason| ActionCallError::Unavailable { reason }));
    });
    answered
}
#[cfg(test)]
#[path = "action_provider/launch_content_tests.rs"]
mod launch_content_tests;

#[cfg(test)]
mod foreign_caller_tests {
    use super::super::{AppBrokerState, FanoutState, PeerPublisher};
    use crate::test_support::{Workspace, WorkspaceId, WorkspaceTree};
    use std::sync::Arc;
    use tilo_action_policy::roles;
    use tilo_actions::remote::Caller;

    tilo_test_env::scenario! {
        fn a_foreign_caller_is_confined_to_what_its_device_administers;

        phase an_admitted_bot_sees_only_its_confined_workspace;
        {
            let user = [27; 32];
            let mut tree = WorkspaceTree::default();
            for id in [7, 8] {
                let mut workspace = Workspace::new(WorkspaceId::from_u128(id), "Bot workspace");
                workspace.policy.set_owner(hex::encode(user));
                tree.workspaces.push(workspace);
            }
            let workspace_id = tree.workspaces[0].id().to_string();
            let (state, _bridge_rx) = AppBrokerState::new(
                &Arc::new(FanoutState::new()),
                PeerPublisher::disabled(),
                Some(tree.shared()),
                None,
            );
            let bot = Caller::bot("bridge", user, [9; 32]);
            assert!(state.workspace_ids_for(&bot).is_empty());
            assert_eq!(
                state.workspace_ids_for(&bot.clone().in_workspace(&workspace_id)),
                vec![workspace_id]
            );
            assert!(
                state
                    .workspace_ids_for(&bot.in_workspace("unknown-workspace"))
                    .is_empty()
            );
        }

        phase a_foreign_caller_is_capped_whoever_its_device_is;
        {
            let user = [26; 32];
            let mut workspace = Workspace::new(WorkspaceId::from_u128(6), "Callers");
            workspace.policy.set_owner(hex::encode(user));
            let mut tree = WorkspaceTree::default();
            tree.workspaces.push(workspace);
            let (state, _bridge_rx) = AppBrokerState::new(
                &Arc::new(FanoutState::new()),
                PeerPublisher::disabled(),
                Some(tree.shared()),
                None,
            );
            let may_administer = |caller: &Caller| {
                let (workspace, policy, now) = state.workspaces_for(caller).pop().unwrap();
                policy.may_in(
                    &workspace,
                    &roles::governance_action(&workspace.policy.workspace, roles::governance::SETTINGS),
                    roles::GOVERNANCE_KIND,
                    now,
                )
            };
            let caller =
                |device, foreign| Caller::authenticated(user, device).from_foreign_device(foreign);

            assert!(!may_administer(&caller([7; 32], true)));
            assert!(!may_administer(&caller([8; 32], true)));
            assert!(may_administer(&caller([8; 32], false)));
        }
    }
}

#[cfg(test)]
mod app_close_tests {
    use super::super::{AppBrokerState, PublishedSurface};
    use super::RowScope;
    use crate::route::CrdtRoute;
    use crate::test_support::{Workspace, WorkspaceId, WorkspaceTree};
    use std::sync::{Arc, Mutex};
    use tilo_actions::remote::Caller;

    #[derive(Default)]
    struct Launcher {
        closes: bool,
        closed: Mutex<Vec<(String, String)>>,
        /// How often the installed-application list was read.
        listed: std::sync::atomic::AtomicUsize,
    }

    impl crate::services::LauncherServices for Launcher {
        fn applications(&self) -> Vec<crate::services::LaunchableApplication> {
            self.listed
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            vec![crate::services::LaunchableApplication {
                capabilities: Vec::new(),
                package_id: "so.tilo.word-processor".into(),
                display_name: "Writer".into(),
                unconfined: false,
                offers: Vec::new(),
                surface: None,
            }]
        }
        fn launch(
            &self,
            _: &str,
            _: &tilo_desktop_model::Workspace,
            _: Option<&str>,
            _: &crate::services::LaunchPlace,
        ) -> Result<(), String> {
            Ok(())
        }
        fn attest_process(&self, _: u32, _: &str, _: &str) -> bool {
            false
        }
        fn closes_applications(&self) -> bool {
            self.closes
        }
        fn close(
            &self,
            app: &str,
            workspace: &tilo_desktop_model::Workspace,
        ) -> Result<(), String> {
            self.closed
                .lock()
                .unwrap()
                .push((app.to_string(), workspace.id().to_string()));
            Ok(())
        }
    }

    fn broker(launcher: Arc<Launcher>, live: bool) -> (Arc<AppBrokerState>, Caller, String) {
        let user = [31; 32];
        let mut workspace = Workspace::new(WorkspaceId::from_u128(8), "Close");
        workspace.policy.set_owner(hex::encode(user));
        let workspace_id = workspace.id().to_string();
        let mut tree = WorkspaceTree::default();
        tree.workspaces.push(workspace);
        let (state, _bridge_rx) = AppBrokerState::test_state(
            Some(tree.shared().authority()),
            crate::services::ProcessServices {
                launcher: Some(launcher),
                ..Default::default()
            },
        );
        if live {
            state.replace_published_surfaces_for_test(vec![PublishedSurface {
                peer_id: 4,
                app_id: "so.tilo.word-processor".into(),
                route: CrdtRoute::record("so.tilo.word-processor", &workspace_id, "doc"),
                actions: Vec::new(),
                live: true,
            }]);
            // A running window takes invocations: what a catalogue lists as live.
            std::mem::forget(state.capture_invocations_for_test(4));
        }
        let caller = Caller::local_person(hex::encode(user)).in_workspace(workspace_id.clone());
        (state, caller, workspace_id)
    }

    fn app_actions(state: &AppBrokerState, caller: &Caller) -> Vec<String> {
        state
            .eager_catalogue(caller, RowScope::All)
            .0
            .into_iter()
            .filter_map(|row| row.action)
            .filter(|action| action.address.resource == "app.so.tilo.word-processor")
            .map(|action| action.address.action)
            .collect()
    }

    fn close_request(workspace: &str) -> tilo_actions::remote::InvokeRequest {
        tilo_actions::remote::InvokeRequest {
            asks: false,
            invocation: tilo_actions::InvocationId::new(),
            target: tilo_actions::remote::RemoteActionTarget {
                provider: tilo_actions::remote::workspace_provider(workspace),
                address: tilo_actions::ActionAddress::new("app.so.tilo.word-processor", "close"),
            },
            argument: tilo_actions::remote::InvokeArgument::None,
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        }
    }

    fn invoke_close(
        state: &Arc<AppBrokerState>,
        caller: &Caller,
        request: &tilo_actions::remote::InvokeRequest,
    ) -> Result<u64, tilo_actions::remote::ActionCallError> {
        state
            .action_invoke(caller, None, None, request)
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .expect("close admission answers immediately")?;
        Ok(state.remote_job(caller, &request.invocation).unwrap())
    }

    tilo_test_env::scenario! {
        #[allow(
            clippy::significant_drop_tightening,
            reason = "the test keeps its fixture and guards alive through its assertions"
        )]
        fn closing_a_running_app;

        phase a_running_app_offers_close_where_the_host_can_close_it;
        {
            let launcher = Arc::new(Launcher {
                closes: true,
                ..Default::default()
            });
            let (state, caller, _) = broker(Arc::clone(&launcher), false);
            assert_eq!(app_actions(&state, &caller), ["open"]);
            // A running app is opened again (its window comes forward) and closed.
            let (state, caller, workspace) = broker(Arc::clone(&launcher), true);
            assert_eq!(app_actions(&state, &caller), ["open", "close"]);

            let request = close_request(&workspace);
            let job = invoke_close(&state, &caller, &request).unwrap();
            assert!(matches!(
                state.invocation_status(job),
                Some(tilo_actions::InvocationUpdate::Succeeded { .. })
            ));
            assert_eq!(
                *launcher.closed.lock().unwrap(),
                [("so.tilo.word-processor".to_string(), workspace)]
            );

            let unsupported = Arc::new(Launcher::default());
            let (state, caller, workspace) = broker(unsupported, true);
            assert_eq!(app_actions(&state, &caller), ["open"]);
            assert!(invoke_close(&state, &caller, &close_request(&workspace)).is_err());
        }

        phase close_preserves_the_requested_uuid_in_its_terminal_journal_record;
        {
            let launcher = Arc::new(Launcher {
                closes: true,
                ..Default::default()
            });
            let (state, caller, workspace) = broker(Arc::clone(&launcher), true);
            let scratch = tempfile::tempdir().unwrap();
            *state.journal.lock().unwrap() = Ok(Some(
                tilo_invocation_journal::InvocationJournal::open(
                    &scratch.path().join("journal"),
                )
                .unwrap(),
            ));
            let request = close_request(&workspace);
            let job = invoke_close(&state, &caller, &request).unwrap();
            let terminal = state.invocation_status(job).unwrap();
            assert_eq!(terminal.invocation(), request.invocation);
            assert!(matches!(
                terminal,
                tilo_actions::InvocationUpdate::Succeeded { .. }
            ));
            let journal = state.journal.lock().unwrap();
            let journal = journal.as_ref().unwrap().as_ref().unwrap();
            let key = super::super::InvocationKey {
                workspace,
                host: journal.host(),
                owner: super::super::InvocationOwner::Local {
                    actor: tilo_actions::Actor::from(tilo_actions::MemberId::person(hex::encode([31; 32]))),
                },
                invocation: request.invocation,
            };
            assert_eq!(journal.lookup(&key).unwrap().unwrap().update, terminal);
            assert_eq!(launcher.closed.lock().unwrap().len(), 1);
        }

        phase close_requires_original_ownership_before_calling_the_launcher;
        {
            let launcher = Arc::new(Launcher {
                closes: true,
                ..Default::default()
            });
            let (state, _, workspace) = broker(Arc::clone(&launcher), true);
            let caller = Caller::authenticated([31; 32], [32; 32]).in_workspace(&workspace);
            assert!(invoke_close(&state, &caller, &close_request(&workspace)).is_err());
            assert!(launcher.closed.lock().unwrap().is_empty());
            assert!(state.completed_invocations.lock().unwrap().is_empty());
        }

        phase close_does_not_run_when_the_admission_barrier_fails;
        {
            let launcher = Arc::new(Launcher {
                closes: true,
                ..Default::default()
            });
            let (state, caller, workspace) = broker(Arc::clone(&launcher), true);
            let scratch = tempfile::tempdir().unwrap();
            let mut journal = tilo_invocation_journal::InvocationJournal::open(
                &scratch.path().join("journal"),
            )
            .unwrap();
            journal.fail_at = Some(tilo_invocation_journal::BarrierFailure::File);
            *state.journal.lock().unwrap() = Ok(Some(journal));
            assert!(invoke_close(&state, &caller, &close_request(&workspace)).is_err());
            assert!(launcher.closed.lock().unwrap().is_empty());
            assert!(state.completed_invocations.lock().unwrap().is_empty());
        }

        phase a_caller_who_may_not_change_the_app_cannot_close_it;
        {
            let launcher = Arc::new(Launcher {
                closes: true,
                ..Default::default()
            });
            let (state, _, workspace) = broker(Arc::clone(&launcher), true);
            let stranger = Caller::authenticated([99; 32], [98; 32]).in_workspace(workspace);
            assert!(app_actions(&state, &stranger).is_empty());
            assert!(launcher.closed.lock().unwrap().is_empty());
        }
    }

    /// The page `query` answers `caller`, and how often it read the
    /// installed-application list.
    fn answered(
        state: &Arc<AppBrokerState>,
        launcher: &Launcher,
        caller: &Caller,
        query: &tilo_actions::remote::CatalogueQuery,
    ) -> (tilo_actions::remote::CataloguePage, usize) {
        let before = launcher.listed.load(std::sync::atomic::Ordering::SeqCst);
        let page = state
            .action_query(caller, query)
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .expect("an eager query answers at once")
            .expect("the caller may query");
        let after = launcher.listed.load(std::sync::atomic::Ordering::SeqCst);
        (page, after.saturating_sub(before))
    }

    #[test]
    fn a_provider_scoped_query_builds_only_that_provider() {
        let launcher = Arc::new(Launcher {
            closes: true,
            ..Default::default()
        });
        let (state, caller, workspace) = broker(Arc::clone(&launcher), true);
        let provider = tilo_actions::remote::workspace_provider(&workspace);
        let query = |provider: Option<&str>, max_results| tilo_actions::remote::CatalogueQuery {
            provider: provider.map(str::to_owned),
            max_results,
            ..Default::default()
        };

        // An application instance's own rows never read the installed list.
        let (page, listed) = answered(&state, &launcher, &caller, &query(Some("4"), 1));
        assert_eq!(listed, 0);
        assert!(page.rows.iter().all(|row| row.provider == "4"));
        // Nor does asking only who publishes; the instance is still listed.
        let (page, listed) = answered(&state, &launcher, &caller, &query(None, 0));
        assert_eq!(listed, 0);
        assert!(page.rows.is_empty());
        assert!(
            page.providers
                .iter()
                .any(|provider| provider.provider == "4")
        );
        let (page, listed) = answered(&state, &launcher, &caller, &query(Some(&provider), 64));
        assert_eq!(listed, 1);
        assert!(page.rows.iter().all(|row| row.provider == provider));
        assert!(page.rows.iter().any(|row| {
            row.action
                .as_ref()
                .is_some_and(|action| action.address.action == "close")
        }));
        let (_, listed) = answered(&state, &launcher, &caller, &query(None, 64));
        assert_eq!(listed, 1);

        // A scope only leaves other providers' rows out: what it builds is
        // what the whole catalogue offers that provider, and nothing else.
        let (all, providers) = state.eager_catalogue(&caller, RowScope::All);
        for provider in ["4", provider.as_str()] {
            let (scoped, scoped_providers) =
                state.eager_catalogue(&caller, RowScope::Provider(provider));
            let expected = all
                .iter()
                .filter(|row| row.provider == provider)
                .cloned()
                .collect::<Vec<_>>();
            assert_eq!(scoped, expected, "{provider}");
            assert_eq!(scoped_providers, providers);
        }
        let (none, none_providers) = state.eager_catalogue(&caller, RowScope::None);
        assert!(none.is_empty());
        assert_eq!(none_providers, providers);

        // Authority is still decided per row: a caller without a role is
        // offered nothing, scoped or not.
        let stranger = Caller::authenticated([99; 32], [98; 32]).in_workspace(workspace);
        let (rows, _) = state.eager_catalogue(&stranger, RowScope::Provider(&provider));
        assert!(rows.is_empty());
    }
}

#[cfg(test)]
#[path = "action_provider/app_scope_tests.rs"]
mod app_scope_tests;

#[cfg(test)]
mod argument_size_tests {
    use super::*;

    #[test]
    fn an_oversized_argument_says_its_size_and_the_limit() {
        assert_eq!(oversized_argument("{}"), None);
        let big = "x".repeat(DIRECTORY_MAX_PARAMS_BYTES + 1);
        let reason = oversized_argument(&big).unwrap_or_default();
        assert!(reason.contains(&big.len().to_string()), "{reason}");
        assert!(
            reason.contains(&DIRECTORY_MAX_PARAMS_BYTES.to_string()),
            "{reason}"
        );
        assert!(reason.contains("split"), "{reason}");
    }
}

#[cfg(test)]
mod record_call_tests {
    use super::{app_of_record, workspace_app_call};
    use tilo_actions::ActionAddress;
    use tilo_actions::remote::{
        Caller, InvokeArgument, InvokeRequest, RemoteActionTarget, workspace_provider,
    };

    fn call(provider: &str, resource: &str, action: &str) -> InvokeRequest {
        InvokeRequest {
            asks: false,
            invocation: tilo_actions::InvocationId::new(),
            target: RemoteActionTarget {
                provider: provider.to_owned(),
                address: ActionAddress::new(resource, action),
            },
            argument: InvokeArgument::None,
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        }
    }

    /// A call in the person's workspace on one of an app's published records reaches that app:
    /// the shape a job's `done:` action is dispatched at (`tl:<app>:<id>`, or `tl:<app>` for the
    /// app's package), which the workspace itself answers nothing of.
    #[test]
    fn a_workspace_call_on_an_apps_record_reaches_the_app() {
        let caller = Caller::local_person("fixture-owner").in_workspace("w1");
        for resource in ["tl:so.tilo.db-client:database", "tl:so.tilo.db-client"] {
            assert_eq!(
                workspace_app_call(
                    &caller,
                    &call(&workspace_provider("w1"), resource, "job_done")
                ),
                Some(("w1".to_owned(), "so.tilo.db-client".to_owned())),
                "{resource} names the app that publishes it"
            );
        }
        // A call in another workspace is carried nowhere, and one on a resource no app publishes
        // is the workspace's own to answer.
        assert_eq!(
            workspace_app_call(
                &caller,
                &call(
                    &workspace_provider("w2"),
                    "tl:so.tilo.db-client:database",
                    "job_done"
                )
            ),
            None
        );
        assert_eq!(
            workspace_app_call(
                &caller,
                &call(
                    &workspace_provider("w1"),
                    "workspace.permissions:w1",
                    "member.add"
                )
            ),
            None
        );
    }

    #[test]
    fn a_record_names_the_app_that_publishes_it() {
        assert_eq!(
            app_of_record("tl:so.tilo.db-client:database/rows/1"),
            Some("so.tilo.db-client")
        );
        assert_eq!(
            app_of_record("tl:so.tilo.db-client"),
            Some("so.tilo.db-client")
        );
        assert_eq!(app_of_record("app.so.tilo.db-client"), None);
        assert_eq!(app_of_record("tl:"), None);
        assert_eq!(app_of_record("tl:host"), None, "the host's own resource");
    }
}
