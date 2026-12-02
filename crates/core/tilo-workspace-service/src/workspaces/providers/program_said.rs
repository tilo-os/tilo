//! What a program serving a provider over its connection answers, heard as its own.
//!
//! A program (a shell's link, the person's seat) says only what it decided. Whether the caller's
//! device or key was revoked is this device's own check of the caller to decide, so a revocation
//! a program's answer claims reads as that program's refusal ([`ActionCallError::as_providers`]),
//! in what it refused, what it said failed ([`tilo_actions::ActionFailure::as_providers`]) and
//! every service it serves beside its actions: its reads of records, its content and its store,
//! and its feed of changes.

use std::sync::Arc;

use tilo_actions::remote::{
    ActionCallError, ActionProvider, Admitted, Caller, CataloguePage, CatalogueQuery, ChangeFeed,
    ChangePage, ContentGets, ContentPiece, ContentPut, ContentPuts, InvocationReceipt,
    InvocationState, InvokeRequest, ListedResource, Pending, ReadingAnswer, ReadsAnswer,
    RemoteActionTarget, ResourceAddress, ResourceCopy, ResourceReadRequest, ResourceReads,
    ResourceWake, StoreCommands, WatchScope,
};

/// A program's provider, or a service it serves beside it, its answers heard as its own.
pub(super) struct ProgramSaid<T: ?Sized>(pub(super) Arc<T>);

/// A synchronous `answer` as the program's own.
fn said<T>(answer: Result<T, ActionCallError>) -> Result<T, ActionCallError> {
    answer.map_err(ActionCallError::as_providers)
}

/// A read's `answer` as the program's own.
fn read<'a, T: Send + 'a>(answer: ReadsAnswer<'a, T>) -> ReadsAnswer<'a, T> {
    Box::pin(async move { said(answer.await) })
}

/// `answer` as the program's own.
fn heard<T: Send + 'static>(
    answer: Pending<Result<T, ActionCallError>>,
) -> Pending<Result<T, ActionCallError>> {
    answer.map(|answer| answer.map_err(ActionCallError::as_providers))
}

/// The receipt `answer` as the program's own: a call it refused is refused in its words.
fn received(
    answer: Pending<Result<InvocationReceipt, ActionCallError>>,
) -> Pending<Result<InvocationReceipt, ActionCallError>> {
    heard(answer).map(|answer| {
        answer.map(|mut receipt| {
            receipt.as_providers();
            receipt
        })
    })
}

/// It names no provider it wraps ([`ActionProvider::wrapped`]): a method it does not write out
/// answers as a provider that serves nothing, so a new one that answers in a typed error reaches
/// the program only once it is written out here, mapped. Every method is: those that answer in a
/// typed error map it (a running tool's stop and a live view's reads among them), and those that
/// answer in none pass the program's answer on as it is (`retire_execution`, `serves`,
/// `published`, `observed`, `next_change`, `session_state`, `session_state_changed`,
/// `introduced`, `here`, `installed_surface` and `invocation`). `watch`'s own refusal to serve a
/// live view is words, with no type to claim a revocation in, and passes on as it is.
impl ActionProvider for ProgramSaid<dyn ActionProvider + Send + Sync> {
    fn retire_execution(&self, caller: &Caller) {
        self.0.retire_execution(caller);
    }

    fn serves(&self, provider: &str) -> bool {
        self.0.serves(provider)
    }

    fn published(&self) -> Vec<tilo_actions::ResourceSpec> {
        self.0.published()
    }

    fn tool_started(
        &self,
        caller: &Caller,
        id: &tilo_actions::InvocationId,
        tool: &str,
    ) -> Option<tilo_actions::remote::RunningTool> {
        let mut running = self.0.tool_started(caller, id, tool)?;
        let stopped = std::mem::replace(&mut running.stopped, Pending::ready(Ok(())));
        running.stopped = heard(stopped);
        Some(running)
    }

    fn observed(
        &self,
        caller: &Caller,
        id: &tilo_actions::InvocationId,
        state: Option<&InvocationState>,
    ) {
        self.0.observed(caller, id, state);
    }

    fn next_change(&self, caller: &Caller, id: &tilo_actions::InvocationId) -> Option<Pending<()>> {
        self.0.next_change(caller, id)
    }

    fn session_state(&self, caller: &Caller) -> Option<tilo_actions::remote::SessionState> {
        self.0.session_state(caller)
    }

    fn session_state_changed(&self, caller: &Caller) -> Option<Pending<()>> {
        self.0.session_state_changed(caller)
    }

    fn introduced(&self, caller: &Caller, client: &str) {
        self.0.introduced(caller, client);
    }

    fn here(&self, caller: &Caller) -> Option<Vec<tilo_actions::remote::Here>> {
        self.0.here(caller)
    }

    fn installed_surface(&self, app_id: &str) -> Pending<Option<Vec<u8>>> {
        self.0.installed_surface(app_id)
    }

    fn invocation(
        &self,
        address: &tilo_actions::ActionAddress,
        argument: Option<&str>,
    ) -> Option<tilo_actions::api::ActionDescriptor> {
        self.0.invocation(address, argument)
    }

    fn watch(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Result<tilo_actions::remote::LiveView, String> {
        let mut view = self.0.watch(caller, request)?;
        let mut read = view.read;
        // Each read the program answers is its own: a failure it claims in the caller's code is
        // its refusal.
        view.read = Box::new(move || {
            read().map(|answer| {
                answer.map_err(|mut failed| {
                    failed.as_providers();
                    failed
                })
            })
        });
        Ok(view)
    }

    fn query(
        &self,
        caller: &Caller,
        query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        heard(self.0.query(caller, query))
    }

    fn invoke(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        received(self.0.invoke(caller, request))
    }

    fn observe(&self, caller: &Caller, id: &tilo_actions::InvocationId) -> Option<InvocationState> {
        self.0.observe(caller, id).map(|mut state| {
            state.as_providers();
            state
        })
    }

    fn changed(
        &self,
        caller: &Caller,
        scope: WatchScope,
    ) -> Option<Pending<Result<(), ActionCallError>>> {
        self.0.changed(caller, scope).map(heard)
    }

    fn cancel(
        &self,
        caller: &Caller,
        id: &tilo_actions::InvocationId,
    ) -> Pending<Result<(), ActionCallError>> {
        heard(self.0.cancel(caller, id))
    }

    fn shown_actions(
        &self,
        caller: &Caller,
        ask: tilo_actions::shown::ShownAsk,
    ) -> Pending<Result<Vec<tilo_actions::shown::ActionDecision>, ActionCallError>> {
        heard(self.0.shown_actions(caller, ask))
    }

    fn run(
        &self,
        caller: &Caller,
        request: InvokeRequest,
        admitted: Admitted,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        received(self.0.run(caller, request, admitted))
    }

    fn content_puts(&self) -> Option<Arc<dyn ContentPuts>> {
        Some(Arc::new(ProgramSaid(self.0.content_puts()?)))
    }

    fn content_puts_for(
        &self,
        target: Option<&RemoteActionTarget>,
    ) -> Option<Arc<dyn ContentPuts>> {
        Some(Arc::new(ProgramSaid(self.0.content_puts_for(target)?)))
    }

    fn content_gets(&self) -> Option<Arc<dyn ContentGets>> {
        Some(Arc::new(ProgramSaid(self.0.content_gets()?)))
    }

    fn resource_reads(&self) -> Option<Arc<dyn ResourceReads>> {
        Some(Arc::new(ProgramSaid(self.0.resource_reads()?)))
    }

    fn store_commands(&self) -> Option<Arc<dyn StoreCommands>> {
        Some(Arc::new(ProgramSaid(self.0.store_commands()?)))
    }

    fn change_feed(&self) -> Option<Arc<dyn ChangeFeed>> {
        Some(Arc::new(ProgramSaid(self.0.change_feed()?)))
    }

    fn asks_first(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
        admitted: &Admitted,
    ) -> Option<Pending<Result<(), ActionCallError>>> {
        self.0.asks_first(caller, request, admitted).map(heard)
    }
}

impl ContentPuts for ProgramSaid<dyn ContentPuts> {
    fn begin(&self, caller: &Caller, size: u64) -> Result<Box<dyn ContentPut>, ActionCallError> {
        let put = said(self.0.begin(caller, size))?;
        Ok(Box::new(SaidPut(put)))
    }

    fn put_many(&self, caller: &Caller, files: &[Vec<u8>]) -> Result<Vec<String>, ActionCallError> {
        said(self.0.put_many(caller, files))
    }

    fn have(&self, caller: &Caller, hashes: &[String]) -> Result<Vec<bool>, ActionCallError> {
        said(self.0.have(caller, hashes))
    }

    fn finish(&self, caller: &Caller, put: Box<dyn ContentPut>) -> Result<String, ActionCallError> {
        said(self.0.finish(caller, put))
    }
}

/// A put a program's content begun, its answers heard as its own.
struct SaidPut(Box<dyn ContentPut>);

impl ContentPut for SaidPut {
    fn size(&self) -> u64 {
        self.0.size()
    }

    fn written(&self) -> u64 {
        self.0.written()
    }

    fn append(&mut self, offset: u64, chunk: &[u8]) -> Result<u64, ActionCallError> {
        said(self.0.append(offset, chunk))
    }

    fn finish(self: Box<Self>) -> Result<String, ActionCallError> {
        said(self.0.finish())
    }

    fn finish_as(self: Box<Self>, caller: &Caller) -> Result<String, ActionCallError> {
        said(self.0.finish_as(caller))
    }
}

impl ContentGets for ProgramSaid<dyn ContentGets> {
    fn get(
        &self,
        caller: &Caller,
        content: &str,
        offset: u64,
        length: u64,
    ) -> Result<ContentPiece, ActionCallError> {
        said(self.0.get(caller, content, offset, length))
    }
}

impl StoreCommands for ProgramSaid<dyn StoreCommands> {
    fn command(
        &self,
        caller: &Caller,
        command: serde_json::Value,
        kind: Option<String>,
    ) -> Pending<Result<serde_json::Value, ActionCallError>> {
        heard(self.0.command(caller, command, kind))
    }
}

impl ChangeFeed for ProgramSaid<dyn ChangeFeed> {
    fn since(
        &self,
        caller: &Caller,
        after: Option<&str>,
    ) -> Pending<Result<ChangePage, ActionCallError>> {
        heard(self.0.since(caller, after))
    }
}

impl ResourceReads for ProgramSaid<dyn ResourceReads> {
    fn read<'a>(
        &'a self,
        caller: &'a Caller,
        address: &'a ResourceAddress,
    ) -> ReadsAnswer<'a, ResourceCopy> {
        read(self.0.read(caller, address))
    }

    fn may_read<'a>(
        &'a self,
        caller: &'a Caller,
        address: &'a ResourceAddress,
    ) -> ReadsAnswer<'a, ()> {
        read(self.0.may_read(caller, address))
    }

    fn may_write<'a>(
        &'a self,
        caller: &'a Caller,
        address: &'a ResourceAddress,
    ) -> ReadsAnswer<'a, ()> {
        read(self.0.may_write(caller, address))
    }

    fn answer_read(
        self: Arc<Self>,
        caller: &Caller,
        correlation: u64,
        request: ResourceReadRequest,
    ) -> ReadingAnswer {
        let answer = Arc::clone(&self.0).answer_read(caller, correlation, request);
        Box::pin(async move { answer.await.as_providers() })
    }

    fn watch<'a>(
        &'a self,
        caller: &'a Caller,
        address: &'a ResourceAddress,
        wake: &'a ResourceWake,
    ) -> ReadsAnswer<'a, ()> {
        read(self.0.watch(caller, address, wake))
    }

    fn list<'a>(
        &'a self,
        caller: &'a Caller,
        workspace: &'a str,
        app: &'a str,
    ) -> ReadsAnswer<'a, Vec<ListedResource>> {
        read(self.0.list(caller, workspace, app))
    }

    fn store_read<'a>(
        &'a self,
        caller: &'a Caller,
        address: &'a ResourceAddress,
        request: serde_json::Value,
    ) -> ReadsAnswer<'a, serde_json::Value> {
        read(self.0.store_read(caller, address, request))
    }
}
