//! Private native construction ownership. It borrows the existing SDK worker;
//! neither an environment value nor a data capture is a positive authority.
#[cfg(feature = "broker-transport")]
use super::{
    Backend, BridgeState, BrokerTransport, QueuedSdkCommand, SdkCommand, enqueue_sdk_command,
    tokio_mpsc,
};
use super::{CollaborationManager, RouteSpec};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
thread_local! {static CONSTRUCTION:RefCell<Option<Weak<Construction>>> = const {RefCell::new(None)};}
struct Construction {
    manager: RefCell<Option<CollaborationManager>>,
    bridge: Option<InitialReadBridge>,
    failure: RefCell<Option<String>>,
    transferring: Cell<bool>,
    component_scope: RefCell<Option<crate::wake::WakeScope>>,
}
/// The record a component is bound to, as construction ownership reads it: the
/// toolkit's callback binding (`ui::bound_dispatch::CallbackBinding`).
pub trait ComponentBinding {
    /// What [`Self::enter`] holds while a record's changes are applied.
    type Entry;
    /// Why [`Self::enter`] refused.
    type EnterError: std::fmt::Debug;
    /// The route the record's admission names, when it names a valid one.
    fn admission_route(&self) -> Option<RouteSpec>;
    /// The app the component belongs to.
    fn app_id(&self) -> &str;
    /// The record the component is bound to.
    fn checkout(&self) -> &collab_types::document::DocumentCheckout;
    /// Enter the component's owner.
    fn enter(&self) -> Result<Self::Entry, Self::EnterError>;
    /// Merge a record's changes into the bound record.
    fn merge_committed(&self, mutation: collab_types::DocumentMutation) -> Result<(), String>;
}

/// Why construction ownership could not give a record's changes.
/// The record store reports each as its own open error
/// (`ui::resource::ResourceOpenError`), in the same words.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ResourceReadError {
    /// The record the workspace sends this device only once it asks is not here
    /// yet: it was asked for.
    #[error("the record is on its way from the workspace")]
    Arriving,
    /// The read or its scope failed.
    #[error("record initialization failed: {0}")]
    Initialization(String),
}

pub struct NativeConstruction {
    state: Rc<Construction>,
    previous: Option<Weak<Construction>>,
}
#[cfg(any(test, feature = "test-support"))]
#[cfg(feature = "broker-transport")]
pub fn component_history_phase_for_test(
    binding: &impl ComponentBinding,
) -> Option<(bool, bool, bool)> {
    current()
        .and_then(|construction| {
            let bridge = construction.bridge.as_ref()?;
            let route = binding.admission_route()?;
            bridge
                .state
                .document_reads
                .readiness_diagnostic(&route.channel_id())
        })
        .map(|phase| (phase.required, phase.staged, phase.applied))
}
#[cfg(any(test, feature = "test-support"))]
#[cfg(feature = "broker-transport")]
pub fn component_history_read_for_test(
    binding: &impl ComponentBinding,
) -> Result<collab_types::DocumentMutation, String> {
    let construction = current().ok_or("original construction unavailable")?;
    let bridge = construction
        .bridge
        .as_ref()
        .ok_or("original read bridge unavailable")?;
    let route = binding
        .admission_route()
        .ok_or("component record route is not valid")?;
    bridge.join(&route, binding.checkout().kind.as_str())?;
    // Wait for the route's first read, as the app's own open of a record does.
    loop {
        let seen = bridge.progress();
        bridge.check()?;
        if let Ok(read) = bridge.staged(&route.channel_id()) {
            return Ok(read);
        }
        if let Some(error) = bridge.failed(&route.channel_id()) {
            return Err(error);
        }
        bridge.wait_progress(seen, crate::time::Duration::from_millis(10));
    }
}

impl NativeConstruction {
    #[cfg(feature = "native")]
    pub fn enter(manager: CollaborationManager) -> Result<Self, String> {
        Self::enter_inner(manager, None)
    }
    pub fn enter_component(
        manager: CollaborationManager,
        scope: crate::wake::WakeScope,
    ) -> Result<Self, String> {
        Self::enter_inner(manager, Some(scope))
    }
    fn enter_inner(
        manager: CollaborationManager,
        scope: Option<crate::wake::WakeScope>,
    ) -> Result<Self, String> {
        if current().is_some() {
            return Err("nested native construction would replace its worker".into());
        }
        let bridge = InitialReadBridge::from_manager(&manager)?;
        let state = Rc::new(Construction {
            manager: RefCell::new(Some(manager)),
            bridge,
            failure: RefCell::new(None),
            transferring: Cell::new(false),
            component_scope: RefCell::new(scope),
        });
        let previous = CONSTRUCTION.with(|slot| slot.replace(Some(Rc::downgrade(&state))));
        Ok(Self { state, previous })
    }
    pub fn bind_component(&self, binding: &impl ComponentBinding) -> Result<(), String> {
        self.check()?;
        let mut manager = self.state.manager.borrow_mut();
        let manager = manager
            .as_mut()
            .ok_or("prepared component worker already transferred")?;
        // A manager still joining its workspace builds on the local replica: the
        // route answers later, as an event the app takes. Join the bound
        // record's route rather than the launch's, without waiting.
        if manager.is_joining() {
            let requested = binding
                .admission_route()
                .ok_or("component record route is not valid")?;
            let pending = manager
                .requested_primary_route()
                .ok_or("native component route unavailable")?;
            if requested.app_id != pending.app_id || requested.cluster_id != pending.cluster_id {
                return Err("component record does not belong to the prepared native route".into());
            }
            return manager.retarget_join(binding.checkout());
        }
        let Some(current) = manager.primary_route() else {
            return if self.state.bridge.is_none() {
                Ok(())
            } else {
                Err("native component route unavailable".into())
            };
        };
        let requested = binding
            .admission_route()
            .ok_or("component record route is not valid")?;
        if requested.app_id != current.route.app_id
            || requested.cluster_id != current.route.cluster_id
        {
            return Err("component record does not belong to the prepared native route".into());
        }
        if let Some(bridge) = &self.state.bridge {
            bridge.join(&requested, binding.checkout().kind.as_str())?;
            // Applying the read releases it before the window's own pass confirms the route.
            // Wait for that confirmation; a fast component factory must not race the real
            // owner recheck. No clock ends the wait: the first read is the store's answer,
            // which under load takes what it takes. The worker's end, the route's failure and
            // the answer each end it.
            loop {
                let seen = bridge.progress();
                bridge.check()?;
                if binding.admission_route().as_ref() != Some(&requested) {
                    return Err("component record route changed before history application".into());
                }
                bridge.apply_prepared_capture(binding, &requested)?;
                if bridge.publishable(&requested.channel_id()) {
                    break;
                }
                if let Some(error) = bridge.failed(&requested.channel_id()) {
                    #[cfg(feature = "broker-transport")]
                    {
                        let phase = bridge
                            .state
                            .document_reads
                            .readiness_diagnostic(&requested.channel_id());
                        tracing::warn!(
                            %error,
                            primary_route_matches = requested == current.route,
                            phase_available = phase.is_some(),
                            required = ?phase.as_ref().map(|phase| phase.required),
                            staged = ?phase.as_ref().map(|phase| phase.staged),
                            applied = ?phase.as_ref().map(|phase| phase.applied),
                            "native component history confirmation unavailable before factory"
                        );
                    }
                    return Err(format!(
                        "native component history was not confirmed before its factory: {error}"
                    ));
                }
                // The first read wakes this; the bound only re-checks that the worker still
                // runs.
                bridge.wait_progress(seen, crate::time::Duration::from_millis(10));
            }
        }
        manager.switch_native_resource(binding.checkout())?;
        let connected = manager.is_connected();
        let current = manager
            .primary_route()
            .map(|observation| observation.route.clone());
        let observed = current.as_ref().and_then(|_| binding.admission_route());
        if current
            .as_ref()
            .is_none_or(|route| observed.as_ref() != Some(route))
        {
            return Err(format!(
                "component route changed during native admission (connected={}, current_route={}, accepted_matches={}, binding_matches={})",
                connected,
                current.is_some(),
                manager
                    .primary_route
                    .accepted
                    .as_ref()
                    .is_some_and(|observation| observation.route == requested),
                observed.as_ref() == Some(&requested),
            ));
        }
        Ok(())
    }
    pub fn check(&self) -> Result<(), String> {
        if let Some(error) = self.state.failure.borrow().clone() {
            return Err(error);
        }
        if let Some(bridge) = &self.state.bridge {
            bridge.check()?;
        }
        Ok(())
    }
}
impl NativeConstruction {
    /// Leave construction, handing back the manager and the component's
    /// wake scope when nothing took them: a launch whose record is not on
    /// this device builds again once its join is over, on the same manager
    /// in the same scope.
    pub fn into_parts(self) -> (Option<CollaborationManager>, Option<crate::wake::WakeScope>) {
        let manager = self.state.manager.borrow_mut().take();
        let scope = self.state.component_scope.borrow_mut().take();
        (manager, scope)
    }
}
/// Whether the construction under way is on a manager still joining its
/// workspace. A record that is not on this device is then not created: the workspace
/// may hold it, and a second copy made here would diverge from it. It
/// arrives with the join.
pub fn joining() -> bool {
    current().is_some_and(|state| {
        state
            .manager
            .borrow()
            .as_ref()
            .is_some_and(CollaborationManager::is_joining)
    })
}
impl Drop for NativeConstruction {
    fn drop(&mut self) {
        CONSTRUCTION.with(|slot| {
            slot.replace(self.previous.take());
        });
    }
}
fn current() -> Option<Rc<Construction>> {
    CONSTRUCTION.with(|slot| slot.borrow().as_ref().and_then(Weak::upgrade))
}
pub fn check_current() -> Result<(), String> {
    let Some(state) = current() else {
        return Ok(());
    };
    if let Some(error) = state.failure.borrow().clone() {
        return Err(error);
    }
    if let Some(bridge) = &state.bridge {
        bridge.check()?;
    }
    Ok(())
}
#[cfg(feature = "native")]
pub fn ensure_unoccupied() -> Result<(), String> {
    if current().is_some() {
        let error = "nested native launch cannot replace the prepared worker";
        fail(error);
        return Err(error.into());
    }
    Ok(())
}
pub fn transfer_to_app<T>(construct: impl FnOnce() -> T) -> Result<T, String> {
    let Some(state) = current() else {
        return Ok(construct());
    };
    check_current()?;
    if state.manager.borrow().is_none() {
        return Err("native construction worker was already transferred".into());
    }
    struct Transfer(Rc<Construction>);
    impl Drop for Transfer {
        fn drop(&mut self) {
            self.0.transferring.set(false);
        }
    }
    state.transferring.set(true);
    let _transfer = Transfer(state);
    Ok(construct())
}
pub fn take_component_scope() -> Option<crate::wake::WakeScope> {
    let state = current()?;
    if state.transferring.get() {
        return state.component_scope.borrow_mut().take();
    }
    if state.component_scope.borrow().is_some() {
        fail("nested component cannot take native wake ownership");
    }
    None
}
pub fn take_manager() -> Option<CollaborationManager> {
    let state = current()?;
    if state.transferring.replace(false) {
        if let Some(manager) = state.manager.borrow_mut().take() {
            return Some(manager);
        }
    }
    fail("App construction attempted to take the prepared worker outside final launch");
    // A nested App must never fall through to ambient FD discovery.
    Some(CollaborationManager::disabled())
}
/// Capture the component's connection to the session's services, while
/// retaining the original worker.
///
/// A window is built while its route is still joining (the live launch
/// builds local-first). Whether the session serves a service to this app is the
/// session's own decision on the app's certified route, not a property of
/// when the app asked or of how its record is read. So the connection is
/// captured from the manager's route whether it is acknowledged yet or not,
/// and a request sent before the route joined waits for it in the worker.
/// Why [`service_capture_bridge`] found no route on a thread building no window: a view the
/// session draws in its own process, or one an app builds again after its window was made.
pub const NOT_BUILDING: &str = "no window is being built on this thread";
const NO_BROKER: &str = "the window's connection is not to a broker";
const OTHER_TRANSPORT: &str = "the window's connection is not the session's broker";
const NO_SESSION_BUILD: &str = "this build reaches no session";
/// Whether `why` [`service_capture_bridge`] found no route says the window is the session's own
/// (drawn in its process, on a connection that is no broker's) rather than an app's in a session
/// whose route went missing.
#[must_use]
pub fn session_own(why: &str) -> bool {
    [NO_BROKER, OTHER_TRANSPORT, NO_SESSION_BUILD].contains(&why)
}
#[cfg(feature = "broker-transport")]
pub fn service_capture_bridge() -> Result<InitialReadBridge, &'static str> {
    let construction = current().ok_or(NOT_BUILDING)?;
    if construction.failure.borrow().is_some() {
        return Err("the window's construction failed");
    }
    let manager = construction.manager.borrow();
    let manager = manager
        .as_ref()
        .ok_or("the window's connection was already handed to its runner")?;
    // Any app's own route: the owner authorizes each request for the
    // app that sends it (Browser's sessions, Settings' sealing, the secret
    // of an account of the type an app keeps).
    InitialReadBridge::service_connection(manager, construction.bridge.as_ref())
}
#[cfg(not(feature = "broker-transport"))]
pub fn service_capture_bridge() -> Result<InitialReadBridge, &'static str> {
    Err(NO_SESSION_BUILD)
}
pub fn fail(error: &str) {
    if let Some(state) = current() {
        state
            .failure
            .borrow_mut()
            .get_or_insert_with(|| error.into());
    }
}
#[cfg(feature = "broker-transport")]
#[derive(Clone)]
pub struct InitialReadBridge {
    route: RouteSpec,
    commands: tokio_mpsc::WeakSender<QueuedSdkCommand>,
    state: BridgeState,
}
#[cfg(feature = "broker-transport")]
impl InitialReadBridge {
    pub fn service_request(
        &self,
        command: runtime_collab::BrowserServiceSessionCommand,
        wake: Option<crate::WakeHandle>,
    ) -> Result<
        std::sync::mpsc::Receiver<Result<runtime_collab::BrowserServiceSessionReply, String>>,
        String,
    > {
        if command.browser_only() {
            // Browser's sessions are Browser's alone; the owner checks
            // that again, as the certified app of the route sending them.
            self.check_scope("so.tilo.browser", None)?;
        } else {
            self.check()?;
        }
        if !command.valid() {
            return Err("This account could not be opened".into());
        }
        let tx = self
            .commands
            .upgrade()
            .ok_or("This account could not be opened")?;
        let (reply, received) = std::sync::mpsc::sync_channel(1);
        if !enqueue_sdk_command(
            &tx,
            SdkCommand::BrowserServiceSession {
                route: self.route.clone(),
                command,
                wake,
                reply,
            },
            &self.state,
        ) {
            return Err("This account could not be opened".into());
        }
        Ok(received)
    }
    /// The manager's connection to the session, whether its primary route
    /// is acknowledged yet or not: the route it announced is the one the
    /// session answers, and a request sent before the join waits for it in
    /// the worker. Whether the session serves a service to this app is the
    /// session's decision on that route, taken per request.
    ///
    /// The record route the construction holds, when it is this app's
    /// (`bridge`), keeps the request on the app it belongs to: a nested
    /// component cannot name its host's connection for another app.
    fn service_connection(
        manager: &CollaborationManager,
        bridge: Option<&Self>,
    ) -> Result<Self, &'static str> {
        let Backend::Transport(transport) = &manager.backend else {
            return Err(NO_BROKER);
        };
        let channel = transport
            .as_any()
            .and_then(|any| any.downcast_ref::<BrokerTransport>())
            .ok_or(OTHER_TRANSPORT)?;
        let route = manager
            .primary_route
            .accepted
            .as_ref()
            .map(|observation| &observation.route)
            .or_else(|| manager.requested_primary_route())
            .ok_or("the window's connection has asked for no route yet")?;
        if let Some(bridge) = bridge
            && (bridge.route.app_id != route.app_id || bridge.route.cluster_id != route.cluster_id)
        {
            return Err("the window's route is another app's or workspace's than its first read");
        }
        Ok(Self {
            route: route.clone(),
            commands: channel.outbound_tx.downgrade(),
            state: channel.state.clone(),
        })
    }
    fn from_manager(manager: &CollaborationManager) -> Result<Option<Self>, String> {
        let Backend::Transport(transport) = &manager.backend else {
            return Ok(None);
        };
        // A manager still joining its workspace builds on what this device holds: its route's
        // first read arrives later, as an event the app merges.
        if manager.awaiting_primary {
            return Ok(None);
        }
        let Some(channel) = transport
            .as_any()
            .and_then(|any| any.downcast_ref::<BrokerTransport>())
        else {
            return Ok(None);
        };
        let Some(accepted) = manager.primary_route.accepted.as_ref() else {
            return Ok(None);
        };
        let route = accepted.route.clone();
        if !channel.state.document_reads.required(&route.channel_id()) {
            return Ok(None);
        }
        Ok(Some(Self {
            route,
            commands: channel.outbound_tx.downgrade(),
            state: channel.state.clone(),
        }))
    }
    fn check(&self) -> Result<(), String> {
        if !self.state.is_healthy() || self.commands.upgrade().is_none() {
            return Err("native construction worker ended".into());
        }
        Ok(())
    }
    fn publishable(&self, channel: &str) -> bool {
        self.state.document_reads.publishable(channel)
    }
    /// Why the join of `channel` failed, once it did: while it is on its way, nothing.
    fn failed(&self, channel: &str) -> Option<String> {
        self.state.document_reads.failure(channel)
    }
    /// Ask the worker to join `route`, whose record kind is `kind`, unless it is joined
    /// already: a component whose record no owner here joined yet is read before its factory.
    fn join(&self, route: &RouteSpec, kind: &str) -> Result<(), String> {
        if self.state.document_reads.required(&route.channel_id()) {
            return Ok(());
        }
        let tx = self
            .commands
            .upgrade()
            .ok_or("native construction worker ended")?;
        if enqueue_sdk_command(
            &tx,
            SdkCommand::Join(route.clone(), Some(kind.to_owned())),
            &self.state,
        ) {
            Ok(())
        } else {
            Err("native record read queue unavailable".into())
        }
    }
    fn progress(&self) -> u64 {
        self.state.document_reads.progress()
    }
    fn wait_progress(&self, seen: u64, bound: crate::time::Duration) {
        self.state.document_reads.wait_progress(seen, bound);
    }
    /// The first read of `channel`'s record, until its owner takes it in.
    #[cfg(any(test, feature = "test-support"))]
    fn staged(&self, channel: &str) -> Result<collab_types::DocumentMutation, String> {
        self.state
            .document_reads
            .unapplied(channel)
            .map(|read| read.mutation().clone())
            .ok_or_else(|| "the record's first read is not staged here".into())
    }
    fn apply_prepared_capture(
        &self,
        binding: &impl ComponentBinding,
        requested: &RouteSpec,
    ) -> Result<(), String> {
        let Some(read) = self.state.document_reads.unapplied(&requested.channel_id()) else {
            return Ok(());
        };
        self.check_scope(&requested.app_id, Some(&requested.cluster_id.to_string()))?;
        if binding.admission_route().as_ref() != Some(requested) {
            return Err("component record route changed before history application".into());
        }
        let _entry = binding
            .enter()
            .map_err(|error| format!("component owner history admission refused: {error:?}"))?;
        binding.merge_committed(read.mutation().clone())?;
        self.check()?;
        if !self.state.document_reads.required(&requested.channel_id())
            || binding.admission_route().as_ref() != Some(requested)
        {
            return Err("component record route changed during history application".into());
        }
        read.applied();
        Ok(())
    }
    fn check_scope(&self, app: &str, workspace: Option<&str>) -> Result<(), String> {
        self.check()?;
        if app != self.route.app_id
            || workspace.is_some_and(|workspace| workspace != self.route.cluster_id.to_string())
        {
            return Err("native initial read scope mismatch".into());
        }
        Ok(())
    }
}

/// Without the broker transport there is no SDK worker to read a record from, so no bridge can
/// exist: the portable host always takes the non-Required path.
#[cfg(not(feature = "broker-transport"))]
#[derive(Clone)]
pub struct InitialReadBridge {
    never: std::convert::Infallible,
    route: RouteSpec,
}
impl InitialReadBridge {
    /// The workspace the bridge's route is in.
    pub(crate) fn workspace(&self) -> String {
        self.route.cluster_id.to_string()
    }
}
#[cfg(not(feature = "broker-transport"))]
impl InitialReadBridge {
    pub fn service_request(
        &self,
        _command: runtime_collab::BrowserServiceSessionCommand,
        _wake: Option<crate::WakeHandle>,
    ) -> Result<
        std::sync::mpsc::Receiver<Result<runtime_collab::BrowserServiceSessionReply, String>>,
        String,
    > {
        match self.never {}
    }
    fn from_manager(_manager: &CollaborationManager) -> Result<Option<Self>, String> {
        Ok(None)
    }
    fn check(&self) -> Result<(), String> {
        match self.never {}
    }
    fn publishable(&self, _channel: &str) -> bool {
        match self.never {}
    }
    fn progress(&self) -> u64 {
        match self.never {}
    }
    fn wait_progress(&self, _seen: u64, _bound: crate::time::Duration) {
        match self.never {}
    }
    fn join(&self, _route: &RouteSpec, _kind: &str) -> Result<(), String> {
        match self.never {}
    }
    fn failed(&self, _channel: &str) -> Option<String> {
        match self.never {}
    }
    fn apply_prepared_capture(
        &self,
        _binding: &impl ComponentBinding,
        _requested: &RouteSpec,
    ) -> Result<(), String> {
        match self.never {}
    }
}
