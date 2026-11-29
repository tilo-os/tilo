//! A provider that records each method reached on it, and a check that drives every
//! [`ActionProvider`] method through a wrapper: what proves a decorator, filter or router loses
//! nothing behind it ([`ActionProvider::wrapped`]).

use std::sync::{Arc, Mutex};

use tilo_lock::MutexRecover as _;

use super::{
    ActionCallError, ActionProvider, Admitted, Caller, CataloguePage, CatalogueQuery, Here,
    InvocationReceipt, InvocationState, InvokeRequest, LiveView, Pending, RemoteActionTarget,
    RunningTool, SessionState, WatchScope,
};
use crate::api::ActionDescriptor;
use crate::outcome::InvocationId;
use crate::shown::{ActionDecision, ShownAsk};

/// A provider that keeps the name of every method reached on it, and answers nothing.
#[derive(Clone, Default)]
pub struct Probe {
    calls: Arc<Mutex<Vec<&'static str>>>,
}

impl Probe {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The methods reached on this provider, in the order they were.
    #[must_use]
    pub fn calls(&self) -> Vec<&'static str> {
        self.calls.lock_recover().clone()
    }

    fn record(&self, method: &'static str) {
        self.calls.lock_recover().push(method);
    }
}

impl ActionProvider for Probe {
    fn retire_execution(&self, caller: &Caller) {
        self.record("retire_execution");
        caller.retire_execution();
    }

    fn serves(&self, _provider: &str) -> bool {
        self.record("serves");
        false
    }

    fn published(&self) -> Vec<crate::ResourceSpec> {
        self.record("published");
        Vec::new()
    }

    fn query(
        &self,
        _caller: &Caller,
        _query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        self.record("query");
        Pending::ready(Ok(CataloguePage::default()))
    }

    fn invoke(
        &self,
        _caller: &Caller,
        _request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        self.record("invoke");
        Pending::ready(Err(ActionCallError::UnknownAction))
    }

    fn tool_started(
        &self,
        _caller: &Caller,
        _id: &InvocationId,
        _tool: &str,
    ) -> Option<RunningTool> {
        self.record("tool_started");
        None
    }

    fn observe(&self, _caller: &Caller, _id: &InvocationId) -> Option<InvocationState> {
        self.record("observe");
        None
    }

    fn observed(&self, _caller: &Caller, _id: &InvocationId, _state: Option<&InvocationState>) {
        self.record("observed");
    }

    fn next_change(&self, _caller: &Caller, _id: &InvocationId) -> Option<Pending<()>> {
        self.record("next_change");
        None
    }

    fn session_state(&self, _caller: &Caller) -> Option<SessionState> {
        self.record("session_state");
        None
    }

    fn session_state_changed(&self, _caller: &Caller) -> Option<Pending<()>> {
        self.record("session_state_changed");
        None
    }

    fn changed(
        &self,
        _caller: &Caller,
        _scope: WatchScope,
    ) -> Option<Pending<Result<(), ActionCallError>>> {
        self.record("changed");
        None
    }

    fn cancel(&self, _caller: &Caller, _id: &InvocationId) -> Pending<Result<(), ActionCallError>> {
        self.record("cancel");
        Pending::ready(Err(ActionCallError::UnknownInvocation))
    }

    fn content_puts(&self) -> Option<Arc<dyn super::ContentPuts>> {
        self.record("content_puts");
        None
    }

    fn content_puts_for(
        &self,
        _target: Option<&RemoteActionTarget>,
    ) -> Option<Arc<dyn super::ContentPuts>> {
        self.record("content_puts_for");
        None
    }

    fn content_gets(&self) -> Option<Arc<dyn super::ContentGets>> {
        self.record("content_gets");
        None
    }

    fn introduced(&self, _caller: &Caller, _client: &str) {
        self.record("introduced");
    }

    fn here(&self, _caller: &Caller) -> Option<Vec<Here>> {
        self.record("here");
        None
    }

    fn resource_reads(&self) -> Option<Arc<dyn super::ResourceReads>> {
        self.record("resource_reads");
        None
    }

    fn store_commands(&self) -> Option<Arc<dyn super::StoreCommands>> {
        self.record("store_commands");
        None
    }

    fn shown_actions(
        &self,
        _caller: &Caller,
        _ask: ShownAsk,
    ) -> Pending<Result<Vec<ActionDecision>, ActionCallError>> {
        self.record("shown_actions");
        Pending::ready(Ok(Vec::new()))
    }

    fn change_feed(&self) -> Option<Arc<dyn super::ChangeFeed>> {
        self.record("change_feed");
        None
    }

    fn installed_surface(&self, _app_id: &str) -> Pending<Option<Vec<u8>>> {
        self.record("installed_surface");
        Pending::ready(None)
    }

    fn invocation(
        &self,
        _address: &crate::ActionAddress,
        _argument: Option<&str>,
    ) -> Option<ActionDescriptor> {
        self.record("invocation");
        None
    }

    fn run(
        &self,
        caller: &Caller,
        request: InvokeRequest,
        _admitted: Admitted,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        self.record("run");
        self.invoke(caller, request)
    }

    fn asks_first(
        &self,
        _caller: &Caller,
        _request: &InvokeRequest,
        _admitted: &Admitted,
    ) -> Option<Pending<Result<(), ActionCallError>>> {
        self.record("asks_first");
        None
    }

    fn watch(&self, _caller: &Caller, _request: &InvokeRequest) -> Result<LiveView, String> {
        self.record("watch");
        Err("the probe has no live result".into())
    }
}

/// A request every method here can be called with.
fn request() -> InvokeRequest {
    InvokeRequest {
        asks: false,
        on_behalf_of: None,
        invocation: InvocationId::new(),
        target: RemoteActionTarget {
            provider: "probe".into(),
            address: crate::ActionAddress::new("note:1", "read"),
        },
        argument: super::InvokeArgument::None,
        context: None,
        confirmation: None,
        revision: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    }
}

/// Drive every [`ActionProvider`] method through `wrapper` and assert it reaches `probe`, except
/// the methods `changes` names: those the wrapper decides itself. `wrapper` must answer every one
/// of them as `probe` does — the behaviour a wrapper keeps by naming its provider in
/// [`ActionProvider::wrapped`].
///
/// # Panics
///
/// A method that should reach `probe` did not: the wrapper answers it itself instead of asking
/// the provider it wraps, which a person reads as a capability that vanished.
pub fn assert_every_method_reaches(wrapper: &dyn ActionProvider, probe: &Probe, changes: &[&str]) {
    let caller = Caller::local_system();
    let id = InvocationId::new();
    let request = request();
    let catalogue = CatalogueQuery::default();
    let ask = ShownAsk {
        actions: Vec::new(),
        after: None,
        wait_ms: None,
    };
    wrapper.retire_execution(&caller);
    wrapper.serves("probe");
    wrapper.published();
    drop(wrapper.query(&caller, catalogue));
    drop(wrapper.invoke(&caller, request.clone()));
    let _ = wrapper.tool_started(&caller, &id, "read");
    let _ = wrapper.observe(&caller, &id);
    wrapper.observed(&caller, &id, None);
    let _ = wrapper.next_change(&caller, &id);
    let _ = wrapper.session_state(&caller);
    let _ = wrapper.session_state_changed(&caller);
    let _ = wrapper.changed(&caller, WatchScope::Records);
    drop(wrapper.cancel(&caller, &id));
    let _ = wrapper.content_puts();
    let _ = wrapper.content_puts_for(None);
    let _ = wrapper.content_gets();
    wrapper.introduced(&caller, "a probe");
    let _ = wrapper.here(&caller);
    let _ = wrapper.resource_reads();
    let _ = wrapper.store_commands();
    drop(wrapper.shown_actions(&caller, ask));
    let _ = wrapper.change_feed();
    drop(wrapper.installed_surface("so.tilo.notes"));
    let _ = wrapper.invocation(&request.target.address, None);
    drop(wrapper.run(&caller, request.clone(), Admitted::default()));
    let _ = wrapper.asks_first(&caller, &request, &Admitted::default());
    let _ = wrapper.watch(&caller, &request);

    let reached = probe.calls();
    for method in EVERY_METHOD {
        if changes.contains(method) {
            continue;
        }
        assert!(
            reached.contains(method),
            "`{method}` did not reach the provider the wrapper names: nothing this wrapper does \
             not decide may vanish behind it"
        );
    }
}

/// Every method of [`ActionProvider`], as [`assert_every_method_reaches`] drives them.
pub const EVERY_METHOD: &[&str] = &[
    "retire_execution",
    "serves",
    "published",
    "query",
    "invoke",
    "tool_started",
    "observe",
    "observed",
    "next_change",
    "session_state",
    "session_state_changed",
    "changed",
    "cancel",
    "content_puts",
    "content_puts_for",
    "content_gets",
    "introduced",
    "here",
    "resource_reads",
    "store_commands",
    "shown_actions",
    "change_feed",
    "installed_surface",
    "invocation",
    "run",
    "asks_first",
    "watch",
];

#[cfg(test)]
mod tests {
    use super::*;

    /// A wrapper that names the provider it stands in front of and decides nothing itself.
    struct Around<'a>(&'a Probe);

    impl ActionProvider for Around<'_> {
        fn wrapped(&self) -> Option<&dyn ActionProvider> {
            Some(self.0)
        }

        fn query(
            &self,
            caller: &Caller,
            query: CatalogueQuery,
        ) -> Pending<Result<CataloguePage, ActionCallError>> {
            self.0.query(caller, query)
        }

        fn invoke(
            &self,
            caller: &Caller,
            request: InvokeRequest,
        ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
            self.0.invoke(caller, request)
        }

        fn observe(&self, caller: &Caller, id: &InvocationId) -> Option<InvocationState> {
            self.0.observe(caller, id)
        }

        fn cancel(
            &self,
            caller: &Caller,
            id: &InvocationId,
        ) -> Pending<Result<(), ActionCallError>> {
            self.0.cancel(caller, id)
        }
    }

    /// A wrapper that only says which provider it stands in front of inherits every answer the
    /// provider gives, so nothing it does not decide is lost behind it.
    #[test]
    fn a_wrapper_that_names_its_provider_forwards_every_method() {
        let probe = Probe::new();
        assert_every_method_reaches(&Around(&probe), &probe, &[]);
    }

    /// A wrapper that decides one method itself still forwards all the others.
    #[test]
    fn a_wrapper_forwards_every_method_it_does_not_decide() {
        let probe = Probe::new();
        assert_every_method_reaches(&OwnQuery(&probe), &probe, &["query"]);
    }

    /// A wrapper whose own answer replaces the catalogue it would otherwise ask for.
    struct OwnQuery<'a>(&'a Probe);

    impl ActionProvider for OwnQuery<'_> {
        fn wrapped(&self) -> Option<&dyn ActionProvider> {
            Some(self.0)
        }

        fn query(
            &self,
            _caller: &Caller,
            _query: CatalogueQuery,
        ) -> Pending<Result<CataloguePage, ActionCallError>> {
            Pending::ready(Ok(CataloguePage::default()))
        }

        fn invoke(
            &self,
            caller: &Caller,
            request: InvokeRequest,
        ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
            self.0.invoke(caller, request)
        }

        fn observe(&self, caller: &Caller, id: &InvocationId) -> Option<InvocationState> {
            self.0.observe(caller, id)
        }

        fn cancel(
            &self,
            caller: &Caller,
            id: &InvocationId,
        ) -> Pending<Result<(), ActionCallError>> {
            self.0.cancel(caller, id)
        }
    }
}
