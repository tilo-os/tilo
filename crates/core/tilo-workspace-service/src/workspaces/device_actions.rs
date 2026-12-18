//! The device action service: what another device of a workspace asks this
//! device directly, with no member session in between.
//!
//! Every workspace this device holds answers the devices' action service
//! (`tilo-actions/1`) as any member device does, checked against the
//! workspace's members as they stand. Two things are answered here. A device
//! asks this one to take a turn of work (`tilo.work#take`,
//! [`crate::work`]): it does when [`takes_turn`](crate::work::takes_turn) says
//! it is this device's turn, dispatches the action through this device's own
//! dispatch — the same one that answers its apps and engines — and answers with
//! what it produced. And a workspace's governance
//! actions (inviting someone, listing and cancelling invitations) and the
//! models its work runs on ([`tilo_workspace_records::models`]) are
//! decided as the workspace's governance decides them for the asking device's
//! certificate, and so are the host's own operations (`account/…`: the person's
//! workspace list, making and deleting workspaces) for a device that asks them
//! as itself. A run on a workspace's Linux machine is taken the same way
//! ([`Turn::Linux`]) and runs on the [`HostLinux`] its embedder installed, what
//! it prints passed on to the device that asked as it prints it. A provider the
//! device's embedder registered ([`Workspaces::provide`](super::Workspaces::provide))
//! answers the requests that name it, once the workspace's grants admit the
//! asking device to the action. Every other app action reaches this device
//! through the session its members run, where the caller's certificate and the
//! workspace's policy
//! decide them ([`AppActionServer`](crate::app_serving::AppActionServer)).

use std::ops::ControlFlow;
use std::sync::Arc;
use std::time::Duration;

use tilo_action_calls::{InvocationLog, Reservation};
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, CataloguePage, CatalogueQuery, InvocationReceipt,
    InvocationState, InvokeRequest, Pending, RemoteActionTarget,
};
use tilo_actions::{ActionOutput, InvocationId, InvocationUpdate};
use tilo_lock::{MutexRecover as _, RwLockRecover as _};
use tilo_peer_state::StatePeer;
use tilo_peer_state::actions::{ActionService, ReadFuture, Workspaces};
use tilo_server_protocol::WorkspaceId;

use crate::work::{HostLinux, Job, KeepsContent, LINUX_RESOURCE, Turn, WORK_PROVIDER};
use tilo_server_protocol::workspaces::HOST_ACTIONS_PROVIDER;
use tokio::sync::Mutex as AsyncMutex;

use super::HostedWorkspace;

#[cfg(test)]
mod acting_tests;
#[cfg(test)]
mod own_record_tests;

/// The name this device's work keeps the calls other devices bring its providers under, while
/// they wait in their asked records for their person's yes.
pub(crate) const DEVICE_CALLS_DISPATCH: &str = "device-calls";

/// Number of lock shards in [`WorkspacesMap`], chosen so thousands of concurrent
/// agents querying and invoking across workspaces do not contend on a single outer lock.
const WORKSPACE_SHARDS: usize = 64;

/// One resident workspace entry in [`WorkspacesMap`], paired with a relaxed
/// last-activity timestamp (unix ms) for zero-contention idle hibernation tracking.
pub(crate) struct ResidentEntry {
    pub(crate) workspace: Arc<AsyncMutex<HostedWorkspace>>,
    last_active_ms: std::sync::atomic::AtomicU64,
}

impl ResidentEntry {
    fn new(workspace: Arc<AsyncMutex<HostedWorkspace>>) -> Self {
        Self {
            workspace,
            last_active_ms: std::sync::atomic::AtomicU64::new(tilo_clock::unix_now_ms()),
        }
    }

    fn touch(&self) {
        self.last_active_ms.store(
            tilo_clock::unix_now_ms(),
            std::sync::atomic::Ordering::Relaxed,
        );
    }

    fn last_active_ms(&self) -> u64 {
        self.last_active_ms
            .load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// The workspaces a host serves, by workspace: what [`Workspaces`](super::Workspaces)
/// keeps and this action service reads.
///
/// Sharded across [`WORKSPACE_SHARDS`] `RwLock` buckets so concurrent lookups scale
/// linearly without an outer async mutex bottleneck.
pub(crate) struct WorkspacesMap {
    shards: [std::sync::RwLock<std::collections::HashMap<String, ResidentEntry>>; WORKSPACE_SHARDS],
}

impl Default for WorkspacesMap {
    fn default() -> Self {
        Self {
            shards: std::array::from_fn(|_| {
                std::sync::RwLock::new(std::collections::HashMap::new())
            }),
        }
    }
}

impl WorkspacesMap {
    fn shard(
        &self,
        key: &str,
    ) -> &std::sync::RwLock<std::collections::HashMap<String, ResidentEntry>> {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for &byte in key.as_bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        let idx =
            usize::try_from(hash & ((WORKSPACE_SHARDS as u64).saturating_sub(1))).unwrap_or(0);
        // `idx` is masked to `0..WORKSPACE_SHARDS`; `get` avoids slice-indexing lints.
        #[expect(
            clippy::indexing_slicing,
            reason = "idx is bit-masked to 0..WORKSPACE_SHARDS"
        )]
        &self.shards[idx]
    }

    pub(crate) fn get(&self, key: &str) -> Option<Arc<AsyncMutex<HostedWorkspace>>> {
        let shard = self.shard(key).read_recover();
        let ws = shard.get(key).map(|entry| {
            entry.touch();
            Arc::clone(&entry.workspace)
        });
        drop(shard);
        ws
    }

    /// Look up a resident workspace without updating its last-activity timestamp
    /// (used by idle-hibernation sweeps and administrative inspection).
    pub(crate) fn get_passive(&self, key: &str) -> Option<Arc<AsyncMutex<HostedWorkspace>>> {
        self.shard(key)
            .read_recover()
            .get(key)
            .map(|entry| Arc::clone(&entry.workspace))
    }

    pub(crate) fn touch(&self, key: &str) {
        if let Some(entry) = self.shard(key).read_recover().get(key) {
            entry.touch();
        }
    }

    pub(crate) fn idle_keys(&self, cutoff_ms: u64) -> Vec<String> {
        let mut out = Vec::new();
        for shard in &self.shards {
            let guard = shard.read_recover();
            for (key, entry) in guard.iter() {
                if entry.last_active_ms() <= cutoff_ms {
                    out.push(key.clone());
                }
            }
        }
        out
    }

    pub(crate) fn contains_key(&self, key: &str) -> bool {
        self.shard(key).read_recover().contains_key(key)
    }

    pub(crate) fn insert(
        &self,
        key: String,
        value: Arc<AsyncMutex<HostedWorkspace>>,
    ) -> Option<Arc<AsyncMutex<HostedWorkspace>>> {
        let shard = self.shard(&key);
        shard
            .write_recover()
            .insert(key, ResidentEntry::new(value))
            .map(|old| old.workspace)
    }

    pub(crate) fn remove(&self, key: &str) -> Option<Arc<AsyncMutex<HostedWorkspace>>> {
        self.shard(key)
            .write_recover()
            .remove(key)
            .map(|old| old.workspace)
    }

    pub(crate) fn values(&self) -> Vec<Arc<AsyncMutex<HostedWorkspace>>> {
        let mut out = Vec::new();
        for shard in &self.shards {
            out.extend(
                shard
                    .read_recover()
                    .values()
                    .map(|entry| Arc::clone(&entry.workspace)),
            );
        }
        out
    }

    pub(crate) fn keys(&self) -> Vec<String> {
        let mut out = Vec::new();
        for shard in &self.shards {
            out.extend(shard.read_recover().keys().cloned());
        }
        out
    }

    pub(crate) fn entries(&self) -> Vec<(String, Arc<AsyncMutex<HostedWorkspace>>)> {
        let mut out = Vec::new();
        for shard in &self.shards {
            out.extend(
                shard
                    .read_recover()
                    .iter()
                    .map(|(k, entry)| (k.clone(), Arc::clone(&entry.workspace))),
            );
        }
        out
    }

    pub(crate) fn len(&self) -> usize {
        self.shards.iter().map(|s| s.read_recover().len()).sum()
    }

    #[cfg(test)]
    pub(crate) fn write_lock_shard(
        &self,
        key: &str,
    ) -> std::sync::RwLockWriteGuard<'_, std::collections::HashMap<String, ResidentEntry>> {
        self.shard(key).write_recover()
    }
}

/// The work this device takes for the devices of its workspaces, shared by the
/// action service that answers them.
///
/// The action service is built before any embedder hands the workspaces the
/// content keeper, so [`Self::serve`] fills it in; a device without one takes
/// no turn.
pub(crate) struct DeviceWork {
    /// What this device keeps of its workspaces' content, as a turn it may
    /// take is asked about its inputs.
    content: std::sync::RwLock<Option<Arc<dyn KeepsContent>>>,
    /// Content uploads and reads answered for certified workspace peers over this device's action service.
    content_puts: std::sync::RwLock<Option<Arc<dyn tilo_actions::remote::ContentPuts>>>,
    content_gets: std::sync::RwLock<Option<Arc<dyn tilo_actions::remote::ContentGets>>>,
    /// How this device dispatches a call: its apps and the providers registered
    /// on it, which it hands the turns it takes.
    answers: std::sync::OnceLock<std::sync::Weak<Answers>>,
    /// The invocations this device took a turn for, each by the invocation of
    /// the app's action it dispatches here, so its cancellation stops the run.
    dispatched: std::sync::Mutex<std::collections::HashMap<InvocationId, InvocationId>>,
    /// The Linux machines this device runs, when an embedder installed them.
    linux: std::sync::RwLock<Option<Arc<dyn HostLinux>>>,
    /// The Linux runs taken here that have not ended: a cancel of one reaches
    /// the machine.
    linux_running: std::sync::Mutex<std::collections::HashSet<InvocationId>>,
    /// Moves on every change of a turn taken here, so a device following one
    /// looks again then.
    moved: tokio::sync::watch::Sender<u64>,
    /// The agent engine this device runs, once it runs one.
    agents: std::sync::RwLock<Option<Arc<dyn crate::work::AgentEngine>>>,
    /// The apps whose connection this device runs, once an embedder installed them.
    connections: std::sync::RwLock<Option<Arc<dyn crate::work::HostConnections>>>,
    /// The workspaces this device holds, as the action service decides them:
    /// who may ask is what each workspace's members say.
    workspaces: Arc<WorkspacesMap>,
    /// The app surfaces this device knows: what a call of an app's action is judged by the kind
    /// its declaration names.
    surfaces: Arc<collab_types::app_surface::Surfaces>,
    /// The workspaces a turn is claimed in, once they are open.
    turns: std::sync::OnceLock<super::WeakWorkspaces>,
    log: std::sync::Mutex<InvocationLog<InvocationState>>,
    /// Who asked each call that waits here for its person's yes, as the transport admitted them:
    /// what their approve runs it as, with every part a kept caller leaves out (the device that
    /// brought it among them).
    asking: std::sync::Mutex<std::collections::HashMap<InvocationId, Caller>>,
    /// The workspaces' governance, once they open: what a member device asks of it here.
    governance: std::sync::OnceLock<std::sync::Weak<super::actions::Shared>>,
    /// The providers registered on this device: what another device's call naming one reaches.
    pub(super) providers: super::providers::Providers,
    /// The person this device belongs to: whose services the providers registered on it keep, so
    /// that their own devices, and the agents their keys certified, reach them here.
    person: [u8; 32],
    /// This device's key: the node a grant letting an app drive it names.
    device: [u8; 32],
    runtime: tokio::runtime::Handle,
    /// This work itself, which a call its person approved runs on again.
    this: std::sync::Weak<Self>,
}

impl DeviceWork {
    /// Let go of the work the part that ends filled in: the content it kept, the machines and
    /// agents it ran, and the connections it served. They reach the device's broker back, which
    /// serves these workspaces, so keeping them keeps the part.
    pub(crate) fn let_go(&self) {
        *self.content.write_recover() = None;
        *self.linux.write_recover() = None;
        *self.agents.write_recover() = None;
        *self.connections.write_recover() = None;
    }
    /// Answer the workspaces' governance actions through `governance` from now on.
    ///
    /// # Panics
    /// The workspaces answer through another dispatch already.
    pub(crate) fn govern_with(&self, governance: std::sync::Weak<super::actions::Shared>) {
        assert!(
            self.governance.set(governance).is_ok(),
            "a host's workspaces answer through one dispatch"
        );
    }

    /// The workspaces' governance, while it serves: held weakly, as it holds the workspaces.
    pub(crate) fn governance(&self) -> Option<super::ServiceWorkspaceActions> {
        let shared = self.governance.get()?.upgrade()?;
        Some(super::ServiceWorkspaceActions { shared })
    }

    /// `request`, an invocation of a workspace's governance or of a provider this device keeps
    /// for its person (their vault, accounts, models), decided as the workspace's governance
    /// decides it for that device's certificate.
    fn govern(
        self: &Arc<Self>,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        self.as_certified(caller, move |work, workspace, certificate, caller| {
            Box::pin(async move {
                let governance = work.governance().ok_or(ActionCallError::UnknownAction)?;
                governance
                    .in_workspace_as(workspace, &certificate)
                    .invoke(&caller, request)
                    .await
                    .unwrap_or(Err(ActionCallError::Unanswered))
            })
        })
    }

    /// Read one pending agent admission over the person's own certified session.
    /// Only the computer keeping it can attest the wording and the record to resolve.
    fn pending_agent(
        self: &Arc<Self>,
        caller: &Caller,
        read: InvocationId,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        use tilo_server_protocol::agent_requests::{DISPATCH, Question, let_in};
        self.as_certified(caller, move |work, workspace, cert, caller| {
            Box::pin(async move {
                if super::requests::asking_person(&caller, Some(&cert), Some(workspace)).as_ref()
                    != Ok(work.person())
                    || !super::asking::answers_on_a_device_of_theirs(&caller, Some(&cert))
                    || caller.forwarder().is_some()
                    || caller.is_foreign_device()
                {
                    return Err(ActionCallError::NotPermitted);
                }
                let workspaces = work
                    .turns
                    .get()
                    .and_then(super::WeakWorkspaces::upgrade)
                    .ok_or(ActionCallError::UnknownAction)?;
                let store = workspaces
                    .asked_store()
                    .ok_or(ActionCallError::UnknownAction)?;
                let pending =
                    store.pending_on_device(DISPATCH, &let_in(), work.person(), work.device());
                let value = pending
                    .map(|(record, words)| {
                        let question = Question {
                            record,
                            words,
                            computer: workspaces.device_cert().device_label.clone(),
                        };
                        question
                            .sign(read, workspaces.host_key())
                            .map(|signed| serde_json::json!(signed))
                            .map_err(|error| ActionCallError::InvalidRequest {
                                reason: error.to_string(),
                            })
                    })
                    .transpose()?;
                Ok(InvocationReceipt {
                    invocation: read,
                    status: tilo_actions::remote::ReceiptStatus::Completed {
                        output: ActionOutput {
                            value,
                            resources: Vec::new(),
                        },
                    },
                })
            })
        })
    }

    /// `request`, a person's answer to an asked record, brought by a device of theirs that the
    /// workspace's roster holds: answered here, where the record is kept, by the store's one
    /// rule ([`super::Workspaces::resolve_kept_here`]). The device that keeps a record is the
    /// one any of the person's devices brings their answer to, and it needs no governance of
    /// its own to take it; one it does not keep is not asked here.
    fn resolve(
        self: &Arc<Self>,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        self.as_certified(caller, move |work, _, certificate, caller| {
            Box::pin(async move {
                let workspaces = work
                    .turns
                    .get()
                    .and_then(super::WeakWorkspaces::upgrade)
                    .ok_or(ActionCallError::UnknownAction)?;
                workspaces
                    .resolve_kept_here(&caller, Some(&certificate), &request)
                    .await
                    .unwrap_or(Err(ActionCallError::Unanswered))
            })
        })
    }

    /// `request`, one of the host's own operations (`account/…`) asked by a device of a
    /// workspace's roster as itself, decided as the host decides it for that device's
    /// certificate.
    fn account(
        self: &Arc<Self>,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        self.as_certified(caller, move |work, _, certificate, caller| {
            Box::pin(async move {
                let governance = work.governance().ok_or(ActionCallError::UnknownAction)?;
                governance
                    .as_host(&certificate)
                    .invoke(&caller, request)
                    .await
                    .unwrap_or(Err(ActionCallError::Unanswered))
            })
        })
    }

    /// What `decide` answers for `caller`, a device asking in a workspace whose roster holds its
    /// certificate, acting as the workspace says that device acts, handed this work, the
    /// workspace, that certificate and the caller; a device off the roster, or a caller acting
    /// as anyone else on it, is not permitted.
    fn as_certified(
        self: &Arc<Self>,
        caller: &Caller,
        decide: impl FnOnce(
            Arc<Self>,
            WorkspaceId,
            tilo_user_identity::DeviceCert,
            Caller,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<Output = Result<InvocationReceipt, ActionCallError>> + Send,
            >,
        > + Send
        + 'static,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let work = Arc::clone(self);
        let (Some(device), Some(workspace)) = (
            caller.device_public_key().copied(),
            caller.workspace().and_then(WorkspaceId::parse),
        ) else {
            return Pending::ready(Err(ActionCallError::UnknownAction));
        };
        let caller = caller.clone();
        let (completer, answer) = tilo_actions::remote::pending();
        self.runtime.spawn(async move {
            // The device's certificate, and who the workspace says acts on it, read off the
            // workspace's replica: the roster is what its signed member list says now, and a
            // write holding the workspace's lock does not hold up every call asked meanwhile.
            let reading = match work.turns.get().and_then(super::WeakWorkspaces::upgrade) {
                Some(workspaces) => workspaces.reading(workspace).await,
                None => None,
            };
            let listed = reading.and_then(|reading| {
                reading.replica.read(|peer| {
                    peer.certificates()
                        .into_iter()
                        .find(|certificate| certificate.device_public_key == device)
                        .map(|certificate| {
                            let by = peer
                                .permissions(device, tilo_clock::wall())
                                .map(|access| access.acting.by);
                            (certificate, by.ok())
                        })
                })
            });
            // What the host answers here it answers for whoever the device's certificate acts
            // as: a caller acting as anyone else on it (a bot, an app, an agent the device
            // handed its requests to) is not answered as that device's own.
            let acting = caller.acting();
            let certificate = match listed {
                Some((certificate, Some(by)))
                    if !acting.handed && acting.app().is_none() && acting.by == by =>
                {
                    certificate
                }
                _ => {
                    completer.complete(Err(ActionCallError::NotPermitted));
                    return;
                }
            };
            completer.complete(decide(work, workspace, certificate, caller).await);
        });
        answer
    }

    /// Take the turns this device may for the content `content` keeps.
    pub(super) fn serve(&self, content: Arc<dyn KeepsContent>) {
        *self.content.write_recover() = Some(content);
    }

    /// Answer workspace content uploads and reads for certified peers on this device's action service.
    pub(super) fn serve_content(
        &self,
        puts: Option<Arc<dyn tilo_actions::remote::ContentPuts>>,
        gets: Option<Arc<dyn tilo_actions::remote::ContentGets>>,
    ) {
        *self.content_puts.write_recover() = puts;
        *self.content_gets.write_recover() = gets;
    }

    /// Dispatch the calls this device takes through `answers` from now on.
    pub(crate) fn dispatch_with(&self, answers: &Arc<Answers>) {
        let _ = self.answers.set(Arc::downgrade(answers));
    }

    /// How this device dispatches a call, while it serves one.
    fn answers(&self) -> Option<Arc<Answers>> {
        self.answers.get()?.upgrade()
    }

    /// Whether this device's dispatch answers `action` of `app` on `resource`
    /// in `workspace`: an app or engine registered here performs it.
    pub(crate) fn serves(&self, workspace: &str, job: &Job) -> bool {
        let Some(answers) = self.answers() else {
            return false;
        };
        let target = tilo_actions::remote::application_action_target(
            workspace,
            &job.app,
            &job.resource,
            &job.action,
        );
        answers.answers_action(&target)
    }

    /// Run the Linux turns this device takes on `linux`.
    pub(super) fn serve_linux(&self, linux: Arc<dyn HostLinux>) {
        *self.linux.write_recover() = Some(linux);
    }

    /// The Linux machines, when an embedder installed them.
    pub(crate) fn linux(&self) -> Option<Arc<dyn HostLinux>> {
        self.linux.read_recover().clone()
    }

    /// Note `state` of a turn `caller` asked for, and wake whoever follows it.
    fn note(&self, caller: &Caller, state: InvocationState) {
        let invocation = state.invocation();
        if let Some(logged) = self.log.lock_recover().get_mut(caller, &invocation) {
            *logged = state;
        }
        self.moved
            .send_modify(|moves| *moves = moves.wrapping_add(1));
    }

    /// How invocation `id` stands for `caller`: one `caller` admitted here, or one another
    /// device brought that waits, or waited, in its asked record. Following that call is
    /// reading its record, found by its full address (the caller's workspace and the call's
    /// id), and is decided as that record is read ([`Caller::follows_by_identity`]): by whoever
    /// asked it, or the device that brought it, on whatever link they ask. To anyone else it is
    /// as unknown as an id nothing here admitted.
    pub(super) fn logged(&self, caller: &Caller, id: &InvocationId) -> Option<InvocationState> {
        let log = self.log.lock_recover();
        if let Some(state) = log.get(caller, id) {
            return Some(state.clone());
        }
        let (asked, state) = log.admitted_by(id)?;
        if !caller.follows_by_identity(asked) {
            return None;
        }
        let state = state.clone();
        drop(log);
        let workspace = caller.workspace().and_then(WorkspaceId::parse)?.to_string();
        let record = self
            .turns
            .get()
            .and_then(super::WeakWorkspaces::upgrade)
            .and_then(|workspaces| workspaces.asked_store())?
            .record(&id.0.to_string())?;
        (record.workspace == workspace).then_some(state)
    }

    /// Claim turns in `workspaces` from now on: the workspaces this work belongs to,
    /// held without keeping them alive.
    pub(super) fn claim_in(&self, workspaces: super::WeakWorkspaces) {
        let _ = self.turns.set(workspaces);
    }

    /// The content keeper, when an embedder installed one.
    pub(crate) fn content(&self) -> Option<Arc<dyn KeepsContent>> {
        self.content.read_recover().clone()
    }

    /// The device action service's work for the workspaces in `workspaces`, on the device of
    /// `person`.
    ///
    /// # Panics
    ///
    /// Outside a runtime context, where there is nothing to answer on.
    fn new(
        workspaces: Arc<WorkspacesMap>,
        surfaces: Arc<collab_types::app_surface::Surfaces>,
        (person, device): ([u8; 32], [u8; 32]),
    ) -> Arc<Self> {
        Arc::new_cyclic(|this| Self {
            content: std::sync::RwLock::default(),
            content_puts: std::sync::RwLock::default(),
            content_gets: std::sync::RwLock::default(),
            answers: std::sync::OnceLock::default(),
            dispatched: std::sync::Mutex::default(),
            linux: std::sync::RwLock::default(),
            linux_running: std::sync::Mutex::default(),
            moved: tokio::sync::watch::Sender::new(0),
            agents: std::sync::RwLock::new(None),
            connections: std::sync::RwLock::new(None),
            workspaces,
            surfaces,
            turns: std::sync::OnceLock::new(),
            log: std::sync::Mutex::default(),
            asking: std::sync::Mutex::default(),
            governance: std::sync::OnceLock::new(),
            providers: super::providers::Providers::default(),
            person,
            device,
            runtime: tokio::runtime::Handle::current(),
            this: this.clone(),
        })
    }

    /// The workspaces this device holds, as its calls are decided by.
    /// Look up `workspace` in the resident map, transparently waking it if hibernated.
    pub(super) async fn workspace_or_wake(
        &self,
        workspace: &str,
    ) -> Option<Arc<AsyncMutex<HostedWorkspace>>> {
        if let Some(kept) = self.workspaces.get(workspace) {
            return Some(kept);
        }
        let workspaces = self.turns.get()?.upgrade()?;
        workspaces.wake(workspace).await.ok().flatten()
    }

    /// The app surfaces this device knows.
    pub(super) fn surfaces(&self) -> &collab_types::app_surface::Surfaces {
        &self.surfaces
    }

    /// The runtime this work answers on.
    pub(super) fn runtime(&self) -> &tokio::runtime::Handle {
        &self.runtime
    }

    /// Wake whoever follows a call this work keeps: it changed.
    fn moved(&self) {
        self.moved
            .send_modify(|moves| *moves = moves.wrapping_add(1));
    }

    /// Keep `request`, a call another device brought `caller` here that the workspace's grants
    /// leave to its person, as its asked record showing them `facts`: the caller follows it
    /// there under its id, and their approve runs it here ([`Self::readmit`]). Where no store
    /// here keeps asked records, the caller is told the call needs its person's yes.
    pub(super) async fn keep_asked(
        &self,
        caller: &Caller,
        request: InvokeRequest,
        facts: tilo_actions::remote::asked::AskedFacts,
    ) -> Result<InvocationReceipt, ActionCallError> {
        let workspaces = self.turns.get().and_then(super::WeakWorkspaces::upgrade);
        let Some((workspaces, records)) = workspaces.and_then(|workspaces| {
            let records = workspaces.device_call_records()?;
            Some((workspaces, records))
        }) else {
            return Err(ActionCallError::asks(facts));
        };
        let workspace_id = caller.workspace().and_then(WorkspaceId::parse);
        let Some(workspace) = workspaces.asked_workspace(workspace_id, caller).await else {
            return Err(waits_unkept(super::asking::NO_WORKSPACE_KEEPS_IT));
        };
        self.keep_question(caller, &request, || {
            records.write_asked(&workspace, caller, &request, &facts)
        })
    }

    /// Publishing the record can wake an answer before this call receives
    /// its receipt. Reserve the call first and retain that early answer.
    fn keep_question(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
        publish: impl FnOnce() -> Result<tilo_actions::remote::asked::RecordRef, String>,
    ) -> Result<InvocationReceipt, ActionCallError> {
        let invocation = request.invocation;
        let reserved = self
            .log
            .lock_recover()
            .reserve_keeping(caller, request, |state| !state.is_terminal())?;
        if reserved == Reservation::Admitted {
            // Asked again: it answers how it stands.
            return self
                .log
                .lock_recover()
                .get(caller, &invocation)
                .map(InvocationState::receipt)
                .ok_or(ActionCallError::UnknownInvocation);
        }
        self.asking
            .lock_recover()
            .insert(invocation, caller.clone());
        let kept = publish();
        let mut log = self.log.lock_recover();
        let record = match kept {
            Ok(record) => record,
            Err(why) => {
                log.abandon(&invocation);
                self.asking.lock_recover().remove(&invocation);
                return Err(waits_unkept(&why));
            }
        };
        // The person can approve or decline as soon as the record is visible.
        // Neither answer can be replaced by the initial waiting state.
        if log.admitted(caller, &invocation) == Some(None) {
            log.complete(
                &invocation,
                InvocationState::new(invocation, record.waiting(invocation)),
            );
        }
        let receipt = log.get(caller, &invocation).map_or(
            InvocationReceipt {
                invocation,
                status: tilo_actions::remote::ReceiptStatus::Accepted,
            },
            InvocationState::receipt,
        );
        drop(log);
        self.moved();
        Ok(receipt)
    }

    /// The person this device belongs to: whose providers registered here answer.
    pub(super) fn person(&self) -> &[u8; 32] {
        &self.person
    }

    /// This device's key.
    pub(super) const fn device(&self) -> &[u8; 32] {
        &self.device
    }

    /// Answer `request`, what an agent's turn asks of `answers`, a provider registered to answer
    /// in the workspaces this device holds ([`super::providers::Providers::answer_in_workspaces`]),
    /// as that provider decides it for the turn: the turn names its workspace, and its runtime
    /// carries no certificate of a device.
    #[cfg(not(target_arch = "wasm32"))]
    fn answer_on_turn(
        &self,
        answers: Arc<dyn super::providers::WorkspaceAnswers>,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let caller = caller.clone();
        let (completer, answer) = tilo_actions::remote::pending();
        self.runtime.spawn(async move {
            let call = super::providers::WorkspaceCall {
                workspace: None,
                caller: &caller,
                certificate: None,
            };
            completer.complete(match answers.answer_turn(call, &request).await {
                Ok(super::providers::Answered::Value(value)) => Ok(InvocationReceipt {
                    invocation: request.invocation,
                    status: tilo_actions::remote::ReceiptStatus::Completed {
                        output: tilo_actions::ActionOutput {
                            value: Some(value),
                            resources: Vec::new(),
                        },
                    },
                }),
                Ok(super::providers::Answered::Live(_)) => Err(ActionCallError::invalid_request(
                    "a turn asks for one answer, not a result that moves",
                )),
                Err(refused) => Err(refused),
            });
        });
        answer
    }

    /// `request`, a placed device's `settings#set` (`placed`), kept in its workspace's environment
    /// record by this host ([`crate::environment::keep_setting`]): answered once it is written.
    #[cfg(not(target_arch = "wasm32"))]
    fn keep_setting(
        &self,
        placed: &tilo_actions::remote::PlacedCaller,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let Some(workspaces) = self.turns.get().and_then(super::WeakWorkspaces::upgrade) else {
            return Pending::ready(Err(not_served()));
        };
        let Some(workspace) = caller.workspace().map(str::to_owned) else {
            return Pending::ready(Err(ActionCallError::NotPermitted));
        };
        let tilo_actions::remote::InvokeArgument::Json(arguments) = request.argument else {
            return Pending::ready(Err(ActionCallError::InvalidRequest {
                reason: "a setting action asks with its arguments".into(),
            }));
        };
        let (placed, invocation) = (placed.clone(), request.invocation);
        let (completer, answer) = tilo_actions::remote::pending();
        self.runtime.spawn(async move {
            let kept =
                crate::environment::keep_setting(&workspaces, &placed, &workspace, &arguments)
                    .await;
            completer.complete(kept.map(|value| InvocationReceipt {
                invocation,
                status: tilo_actions::remote::ReceiptStatus::Completed {
                    output: ActionOutput {
                        value: Some(value),
                        ..ActionOutput::default()
                    },
                },
            }));
        });
        answer
    }

    /// Take `request`, a device's ask that this one take a turn of work
    /// (`tilo.work#take`): claim it when it is this device's turn and answer at
    /// once that it runs, then run it, renewing the claim while it does. A turn
    /// that is not this device's is refused with why, and nothing runs.
    fn take(
        self: &Arc<Self>,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let (Some(requester), Some(workspace)) = (
            caller.device_public_key().copied(),
            caller.workspace().map(str::to_owned),
        ) else {
            return Pending::ready(Err(ActionCallError::UnknownAction));
        };
        let invocation = request.invocation;
        let turn = match turn_of(request, requester) {
            Ok(turn) => turn,
            Err(error) => return Pending::ready(Err(error)),
        };
        // A turn this device already took is answered with where it got to, and
        // is never run a second time.
        {
            let mut log = self.log.lock_recover();
            match log.reserve_keeping(caller, request, |state| !state.is_terminal()) {
                Err(error) => return Pending::ready(Err(error)),
                Ok(Reservation::Admitted) => {
                    return Pending::ready(
                        log.get(caller, &invocation)
                            .map(InvocationState::receipt)
                            .ok_or(ActionCallError::UnknownInvocation),
                    );
                }
                Ok(Reservation::Reserved) => {}
            }
        }
        let caller = caller.clone();
        let work = Arc::clone(self);
        let (completer, answer) = tilo_actions::remote::pending();
        self.runtime.spawn(async move {
            let Some(workspaces) = work.turns.get().and_then(super::WeakWorkspaces::upgrade) else {
                work.log.lock_recover().abandon(&invocation);
                completer.complete(Err(not_served()));
                return;
            };
            let claim = match crate::work::takes_turn(&workspaces, &workspace, &turn).await {
                Ok(claim) => claim,
                Err(not_taken) => {
                    work.log.lock_recover().abandon(&invocation);
                    completer.complete(Err(ActionCallError::Refused {
                        reason: not_taken.to_string(),
                    }));
                    return;
                }
            };
            let job = match turn {
                Turn::Invocation { job, .. } => job,
                Turn::Linux { run, .. } => {
                    work.run_linux(claim, &caller, *run, completer).await;
                    return;
                }
                // The take action asks for no action that runs once and no
                // connection: the agent engine, the trigger runner and the app's own
                // process take those.
                Turn::Once { .. } | Turn::Connection { .. } => {
                    work.log.lock_recover().abandon(&invocation);
                    completer.complete(Err(ActionCallError::UnknownAction));
                    return;
                }
            };
            let accepted =
                InvocationState::new(invocation, InvocationUpdate::Accepted { invocation });
            let receipt = accepted.receipt();
            work.log.lock_recover().complete(&invocation, accepted);
            completer.complete(Ok(receipt));
            let output = match work.answers() {
                Some(answers) => {
                    answers
                        .dispatch_claimed(&claim, &caller, &workspace, &job, invocation)
                        .await
                }
                None => Err(not_served()),
            };
            work.dispatched.lock_recover().remove(&invocation);
            claim.release().await;
            let update = match output {
                Ok(output) => InvocationUpdate::Succeeded { invocation, output },
                Err(error) => InvocationUpdate::Failed {
                    invocation,
                    error: tilo_actions::ActionFailure {
                        code: error.code().into(),
                        message: error.to_string(),
                        details: None,
                        retryable: false,
                    },
                },
            };
            work.note(&caller, InvocationState::new(invocation, update));
        });
        answer
    }

    /// Run `run`, the Linux turn `claim` is for, on this device's machines: the
    /// device that asked is answered with what admitting it there answered,
    /// and follows it to its end, each update passed on as the machine makes
    /// it; the claim is renewed while it runs, and a claim another device
    /// turned out to win stops the run there.
    async fn run_linux(
        self: &Arc<Self>,
        claim: crate::work::Claim,
        caller: &Caller,
        mut run: InvokeRequest,
        completer: tilo_actions::remote::Completer<Result<InvocationReceipt, ActionCallError>>,
    ) {
        let invocation = run.invocation;
        let Some(linux) = self.linux() else {
            claim.release().await;
            self.log.lock_recover().abandon(&invocation);
            completer.complete(Err(not_served()));
            return;
        };
        let runs = linux.runs();
        run.invocation = invocation;
        let admitted = runs
            .invoke(caller, run)
            .await
            .unwrap_or(Err(ActionCallError::Unanswered));
        let receipt = match admitted {
            Ok(receipt) if !receipt.status.is_terminal() => receipt,
            Ok(receipt) => {
                claim.release().await;
                let state =
                    InvocationState::new(invocation, settled_update(invocation, receipt.status));
                self.log.lock_recover().complete(&invocation, state.clone());
                completer.complete(Ok(state.receipt()));
                return;
            }
            Err(error) => {
                claim.release().await;
                self.log.lock_recover().abandon(&invocation);
                completer.complete(Err(error));
                return;
            }
        };
        self.log.lock_recover().complete(
            &invocation,
            InvocationState::new(invocation, InvocationUpdate::Accepted { invocation }),
        );
        self.linux_running.lock_recover().insert(invocation);
        completer.complete(Ok(receipt));
        let mut renewal = tokio::time::interval(RENEWAL);
        renewal.tick().await;
        let mut seen = None;
        loop {
            if let Some(state) = runs.observe(caller, &invocation)
                && seen.as_ref() != Some(&state.update)
            {
                seen = Some(state.update.clone());
                let ended = state.update.is_terminal();
                self.note(caller, state);
                if ended {
                    break;
                }
            }
            let change = runs.next_change(caller, &invocation);
            tokio::select! {
                () = async {
                    match change {
                        Some(change) => drop(change.await),
                        None => tokio::time::sleep(LINUX_LOOK).await,
                    }
                } => {}
                _ = renewal.tick() => {
                    if !claim.renew().await {
                        drop(runs.cancel(caller, &invocation));
                        self.note(caller, InvocationState::new(invocation, InvocationUpdate::Failed {
                            invocation,
                            error: tilo_actions::ActionFailure {
                                code: "unavailable".into(),
                                message: "another device took this turn".into(),
                                details: None,
                                retryable: true,
                            },
                        }));
                        break;
                    }
                }
            }
        }
        self.linux_running.lock_recover().remove(&invocation);
        claim.release().await;
    }
}

/// A call that waits for its person's yes and could not be kept for them to answer.
fn waits_unkept(why: &str) -> ActionCallError {
    ActionCallError::Refused {
        reason: format!(
            "it waits for its person's yes, and could not be kept for them to answer: {why}"
        ),
    }
}

/// A call its person answered that no longer waits here.
fn not_waiting() -> ActionCallError {
    ActionCallError::Refused {
        reason: tilo_remote_actions::asked::NOTHING_ASKED.into(),
    }
}

/// Whether `state` is a call that waits in its asked record for its person's yes.
fn waits_asked(state: &InvocationState) -> bool {
    tilo_actions::remote::asked::RecordRef::waited_in(&state.update).is_some()
}

/// The calls other devices brought this device's providers that wait for their person's yes,
/// as the store of asked records hands their answers back.
impl tilo_actions::remote::asked::AskedDispatch for DeviceWork {
    fn context(&self, _: InvocationId) -> serde_json::Value {
        serde_json::Value::Null
    }

    fn readmit(
        &self,
        caller: &Caller,
        request: InvokeRequest,
        _: &serde_json::Value,
    ) -> Result<(), ActionCallError> {
        let this = self.this.upgrade().ok_or_else(not_waiting)?;
        let invocation = request.invocation;
        // It runs as whoever asked it, as they asked it; one kept from before this device started
        // again, as its record keeps them.
        let asked = self.asking.lock_recover().get(&invocation).cloned();
        let caller = &asked.unwrap_or_else(|| caller.clone());
        {
            let mut log = self.log.lock_recover();
            // One kept from before this device started again is admitted as a call of its own
            // under its id, which the record's approve admits once.
            if !log.readmit(caller, &request, |state| state.is_none_or(waits_asked))
                && !matches!(
                    log.reserve_keeping(caller, &request, |state| !state.is_terminal()),
                    Ok(Reservation::Reserved)
                )
            {
                return Err(not_waiting());
            }
            log.complete(
                &invocation,
                InvocationState::new(invocation, InvocationUpdate::Accepted { invocation }),
            );
        }
        self.moved();
        self.asking.lock_recover().remove(&invocation);
        let caller = caller.clone();
        let ran = self.providers.device_call(&caller, request, &this);
        let runtime = self.runtime.clone();
        runtime.spawn(async move {
            let ended = match ran {
                Some(ran) => ran.await.unwrap_or(Err(ActionCallError::Unanswered)),
                None => Err(ActionCallError::Unavailable {
                    reason: "nothing here answers it any more".into(),
                }),
            };
            let update = match ended {
                Ok(receipt) => match receipt.status {
                    tilo_actions::remote::ReceiptStatus::Rejected { error } => {
                        failed_update(invocation, &error)
                    }
                    status => settled_update(invocation, status),
                },
                Err(error) => failed_update(invocation, &error),
            };
            this.note(&caller, InvocationState::new(invocation, update));
        });
        Ok(())
    }

    fn declined(&self, caller: &Caller, invocation: InvocationId) -> Result<(), ActionCallError> {
        self.withdrawn(caller, invocation, tilo_actions::remote::asked::DECLINED);
        Ok(())
    }

    fn withdrawn(&self, caller: &Caller, invocation: InvocationId, message: &str) {
        let mut log = self.log.lock_recover();
        let mut asking = self.asking.lock_recover();
        let original = asking.get(&invocation);
        // A published question can be declined before its starting reservation
        // has a state. Only the exact caller of this pending ask owns that slot.
        // A restored question can already have the waiting state in the log.
        let owner = original.unwrap_or(caller);
        let waits = match log.admitted(owner, &invocation) {
            Some(None) => original == Some(caller),
            Some(Some(state)) => {
                waits_asked(state) && (owner == caller || owner.kept().restored() == *caller)
            }
            None => false,
        };
        if !waits {
            return;
        }
        log.complete(
            &invocation,
            InvocationState::new(
                invocation,
                InvocationUpdate::Cancelled {
                    invocation,
                    message: Some(message.to_owned()),
                },
            ),
        );
        asking.remove(&invocation);
        drop(asking);
        drop(log);
        self.moved();
    }
}

/// The update of a call that `error` ended before it ran.
fn failed_update(invocation: InvocationId, error: &ActionCallError) -> InvocationUpdate {
    InvocationUpdate::Failed {
        invocation,
        error: tilo_actions::ActionFailure {
            code: "refused".into(),
            message: error.to_string(),
            details: None,
            retryable: false,
        },
    }
}

/// The update a run that ended as it was admitted ended with.
fn settled_update(
    invocation: InvocationId,
    status: tilo_actions::remote::ReceiptStatus,
) -> InvocationUpdate {
    use tilo_actions::remote::ReceiptStatus;
    match status {
        ReceiptStatus::Completed { output } => InvocationUpdate::Succeeded { invocation, output },
        ReceiptStatus::Failed { error } => InvocationUpdate::Failed { invocation, error },
        ReceiptStatus::Cancelled { message } => InvocationUpdate::Cancelled {
            invocation,
            message,
        },
        ReceiptStatus::Accepted | ReceiptStatus::Rejected { .. } => {
            InvocationUpdate::Accepted { invocation }
        }
    }
}

/// The turn `request`, asked by `requester`, asks this device to take.
fn turn_of(request: &InvokeRequest, requester: [u8; 32]) -> Result<Turn, ActionCallError> {
    tilo_actions::appearance::refuse_here(request)?;
    let tilo_actions::remote::InvokeArgument::Json(asked) = &request.argument else {
        return Err(ActionCallError::InvalidRequest {
            reason: "the work asked names nothing to run".into(),
        });
    };
    let asked = serde_json::Value::Object(asked.clone());
    let invalid = |error: serde_json::Error| ActionCallError::InvalidRequest {
        reason: format!("the work asked does not read: {error}"),
    };
    let id = request.invocation;
    if request.target.address.resource == LINUX_RESOURCE {
        return Ok(Turn::Linux {
            id,
            requester,
            run: Box::new(serde_json::from_value(asked).map_err(invalid)?),
        });
    }
    Ok(Turn::Invocation {
        id,
        requester,
        job: serde_json::from_value(asked).map_err(invalid)?,
    })
}

/// How long a Linux run is left before it is looked at again, when its
/// machine cannot say it changed.
const LINUX_LOOK: Duration = Duration::from_millis(100);

/// How often a running turn renews its claim: well inside the minute after
/// which a silent claim may be taken over.
const RENEWAL: Duration = Duration::from_secs(20);

/// Run `job` as the action it is, through this device's dispatch, while
/// `claim` holds: admitted for the device that asked under the workspace's
/// grants, exactly as a call of any app's action reaches this device. The claim
/// is renewed while it runs; a claim another device turned out to win stops the
/// run here.
impl Answers {
    async fn dispatch_claimed(
        &self,
        claim: &crate::work::Claim,
        caller: &Caller,
        workspace: &str,
        job: &Job,
        invocation: InvocationId,
    ) -> Result<ActionOutput, ActionCallError> {
        let request = InvokeRequest {
            asks: false,
            invocation: InvocationId::new(),
            target: tilo_actions::remote::application_action_target(
                workspace,
                &job.app,
                &job.resource,
                &job.action,
            ),
            argument: job.argument.clone(),
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        };
        let dispatched = request.invocation;
        // The turn's cancellation stops the action this device dispatches for it.
        self.work
            .dispatched
            .lock_recover()
            .insert(invocation, dispatched);
        let admitted = self
            .admitted(caller, request)
            .await
            .unwrap_or(Err(ActionCallError::Unanswered));
        match admitted {
            Ok(receipt) if !receipt.status.is_terminal() => {}
            Ok(receipt) => return settled_output(receipt.status),
            Err(error) => return Err(error),
        }
        let mut renewal = tokio::time::interval(RENEWAL);
        renewal.tick().await;
        let mut seen = None;
        loop {
            if let Some(state) = self.observe(caller, &dispatched)
                && seen.as_ref() != Some(&state.update)
            {
                seen = Some(state.update.clone());
                match &state.update {
                    InvocationUpdate::Succeeded { output, .. } => return Ok(output.clone()),
                    update if update.is_terminal() => {
                        return Err(ActionCallError::Refused {
                            reason: format!("the action did not answer: {update:?}"),
                        });
                    }
                    _ => {}
                }
            }
            let change = self.next_change(caller, &dispatched);
            tokio::select! {
                () = async {
                    match change {
                        Some(change) => drop(change.await),
                        None => tokio::time::sleep(LINUX_LOOK).await,
                    }
                } => {}
                _ = renewal.tick() => {
                    if !claim.renew().await {
                        drop(self.cancel(caller, &dispatched));
                        return Err(ActionCallError::Unavailable {
                            reason: "another device took this turn".into(),
                        });
                    }
                }
            }
        }
    }
}

/// The output a dispatched action that answered at once produced, or why it
/// did not.
fn settled_output(
    status: tilo_actions::remote::ReceiptStatus,
) -> Result<ActionOutput, ActionCallError> {
    use tilo_actions::remote::ReceiptStatus;
    match status {
        ReceiptStatus::Completed { output } => Ok(output),
        ReceiptStatus::Failed { error } => Err(ActionCallError::Refused {
            reason: error.message,
        }),
        ReceiptStatus::Cancelled { message } => Err(ActionCallError::Refused {
            reason: message.unwrap_or_else(|| "the action was cancelled there".into()),
        }),
        ReceiptStatus::Rejected { error } => Err(error),
        ReceiptStatus::Accepted => Err(ActionCallError::Unavailable {
            reason: "the action did not answer".into(),
        }),
    }
}

/// The device action service of the workspaces in `workspaces`, as the device
/// whose signing key is `device` and that knows the app surfaces `surfaces`.
///
/// # Panics
///
/// Outside a runtime context, where there is nothing to answer on.
pub(crate) fn action_service(
    workspaces: Arc<WorkspacesMap>,
    surfaces: Arc<collab_types::app_surface::Surfaces>,
    device: Arc<dyn collab_types::signer::DeviceSigner>,
    person: [u8; 32],
) -> (ActionService, Arc<DeviceWork>, Arc<Answers>) {
    let work = DeviceWork::new(
        Arc::clone(&workspaces),
        surfaces,
        (person, device.device_public_key()),
    );
    let answers = Answers::over(Arc::clone(&work));
    let action_service = ActionService::over(
        device,
        Arc::clone(&answers) as Arc<dyn ActionProvider + Send + Sync>,
        Arc::new(HeldWorkspaces {
            held: workspaces,
            work: Arc::clone(&work),
        }),
    );
    (action_service, work, answers)
}

/// The certificate this host holds for `device` in `workspace`, when it holds
/// one: what an app action server holds a caller to beyond who it is.
pub(crate) async fn certificate_of(
    workspaces: &WorkspacesMap,
    workspace: &str,
    device: [u8; 32],
) -> Option<tilo_user_identity::DeviceCert> {
    let kept = workspaces.get(workspace)?;
    let kept = kept.lock().await;
    let peer = kept.peer();
    // A device placed for records is listed in no roster: the certificate it proved itself with
    // is the one this copy decides it by.
    let found = peer
        .certificates()
        .into_iter()
        .find(|certificate| certificate.device_public_key == device)
        .or_else(|| peer.placed_device_certificate(&device));
    drop(peer);
    drop(kept);
    found
}

/// The workspaces this device holds, as the action service reads them: each is
/// locked for the read, so a change of its members reaches the action service
/// as it happens.
struct HeldWorkspaces {
    held: Arc<WorkspacesMap>,
    /// What reaches the host's workspaces, whose admission a placed device's certificate is taken
    /// in by.
    work: Arc<DeviceWork>,
}

impl Workspaces for HeldWorkspaces {
    fn read<'a>(
        &'a self,
        workspace: &'a str,
        read: &'a mut (dyn FnMut(&StatePeer) + Send),
    ) -> ReadFuture<'a> {
        Box::pin(async move {
            let held = match self.held.get(workspace) {
                Some(held) => Some(held),
                None => match self
                    .work
                    .turns
                    .get()
                    .and_then(super::WeakWorkspaces::upgrade)
                {
                    Some(workspaces) => workspaces.wake(workspace).await.ok().flatten(),
                    None => None,
                },
            };
            // A workspace this device does not hold is one it is no member of:
            // there is no state here to answer from.
            let Some(held) = held else {
                return false;
            };
            let held = held.lock().await;
            read(&held.peer());
            true
        })
    }

    fn admit_placed<'a>(
        &'a self,
        workspace: &'a str,
        certificate: &'a tilo_user_identity::DeviceCert,
    ) -> ReadFuture<'a> {
        Box::pin(async move {
            let Some(workspaces) = self
                .work
                .turns
                .get()
                .and_then(super::WeakWorkspaces::upgrade)
            else {
                return false;
            };
            workspaces
                .admit_placed_device(workspace, certificate.clone())
                .await
        })
    }
}

/// This device's answers on the device action service: the turns of work it
/// takes, its workspaces' governance actions, and the apps this host serves.
///
/// The apps this host serves join once its embedder hands them over
/// ([`Self::serve_apps`]): a request for one of them is answered by the app
/// action server, and a page action only a window on some device runs is
/// handed to that device. Until then, a request for one is refused as one this
/// device does not serve, so its caller learns at once instead of waiting.
pub(crate) struct Answers {
    pub(crate) work: Arc<DeviceWork>,
    /// The apps this host serves, once its embedder installed them.
    pub(crate) apps: std::sync::OnceLock<crate::app_serving::Served>,
}

impl Answers {
    /// The answers of `work`, which this device dispatches its turns through
    /// from then on.
    pub(crate) fn over(work: Arc<DeviceWork>) -> Arc<Self> {
        let answers = Arc::new(Self {
            work,
            apps: std::sync::OnceLock::new(),
        });
        answers.work.dispatch_with(&answers);
        answers
    }

    /// Answer `workspace`s' apps through `served` from now on.
    pub(crate) fn serve_apps(&self, served: crate::app_serving::Served) {
        let _ = self.apps.set(served);
    }

    /// The apps this host serves, when it serves any.
    fn apps(&self) -> Option<&crate::app_serving::Served> {
        self.apps.get()
    }

    /// The first observation from a provider, the work log or governance. A provider
    /// that took the invocation can itself answer `None` for this caller. Only when
    /// none of them took it is there an app to ask.
    fn observed_here(
        &self,
        caller: &Caller,
        id: &InvocationId,
    ) -> ControlFlow<Option<InvocationState>> {
        let logged = self.work.logged(caller, id);
        if let Some(answers) = self.work.providers.observe(caller, id) {
            return ControlFlow::Break(answers.or(logged));
        }
        if logged.is_some() {
            return ControlFlow::Break(logged);
        }
        if let Some(workspace) = caller.workspace().and_then(WorkspaceId::parse)
            && let Some(governance) = self.work.governance()
            && let Some(state) = governance.in_workspace(workspace).observe(caller, id)
        {
            return ControlFlow::Break(Some(state));
        }
        ControlFlow::Continue(())
    }

    /// Whether this device's dispatch answers `target`: a provider registered
    /// here that reaches devices answers the token it names — an app process's
    /// token included — or published the address it calls.
    fn answers_action(&self, target: &RemoteActionTarget) -> bool {
        self.work
            .providers
            .answering(target, super::providers::Reach::Devices)
            .is_some()
            || self
                .work
                .providers
                .published(target, super::providers::Reach::Devices)
                .is_some()
    }
}

fn not_served() -> ActionCallError {
    ActionCallError::Unavailable {
        reason: "this device answers only turns of work and its workspaces' governance on the device action service".into(),
    }
}

/// Whether `provider` is answered by a workspace's governance here.
fn hosted(provider: &str) -> bool {
    provider == tilo_actions::remote::WORKSPACE_GOVERNANCE_PROVIDER
}

impl Answers {
    /// Answer `request`, a call `call` on the caller's own shell record (its address's resource),
    /// in the workspace the caller was admitted to. A read answers what the shell keeps for its
    /// person there: every document of the workspace's store that holds the shell's resources,
    /// each whole, read through the device's one record reader and decided there as every read
    /// of it is (`{"records": [{"record", "document"}, ...]}`, the documents in hex).
    fn own_shell_record(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
        call: collab_types::ShellRecordCall,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let (Some(reads), Some(workspace)) = (self.resource_reads(), caller.workspace()) else {
            return Pending::ready(Err(ActionCallError::Unavailable {
                reason: tilo_actions::remote::RESOURCE_READS_UNAVAILABLE.into(),
            }));
        };
        let collab_types::ShellRecordCall::Read = call;
        let documents = match self
            .work
            .turns
            .get()
            .and_then(super::WeakWorkspaces::upgrade)
        {
            Some(workspaces) => workspaces.app_store_documents(workspace, tilo_app_id::apps::SHELL),
            None => Err("this device holds no workspaces yet".to_owned()),
        };
        let documents = match documents {
            Ok(documents) => documents,
            Err(reason) => {
                return Pending::ready(Err(ActionCallError::Unavailable { reason }));
            }
        };
        let (caller, invocation, workspace) =
            (caller.clone(), request.invocation, workspace.to_owned());
        let (completer, answer) = tilo_actions::remote::pending();
        self.work.runtime.spawn(async move {
            let mut records = Vec::with_capacity(documents.len());
            for document in documents {
                let read = tilo_actions::remote::ResourceReadRequest {
                    workspace: workspace.clone(),
                    app: tilo_app_id::apps::SHELL.to_owned(),
                    record: document,
                    joined: false,
                    after: None,
                    wait_ms: None,
                    answer: tilo_actions::remote::ReadAnswer::Document,
                };
                let readings = match Arc::clone(&reads).answer_read(&caller, 0, read).await {
                    tilo_actions::remote::RemoteActionMessage::ResourceReading {
                        result: Ok(readings),
                        ..
                    } => readings,
                    tilo_actions::remote::RemoteActionMessage::ResourceReading {
                        result: Err(refused),
                        ..
                    } => {
                        completer.complete(Err(refused));
                        return;
                    }
                    _ => {
                        completer.complete(Err(ActionCallError::Unavailable {
                            reason: "the record's read answered something else".into(),
                        }));
                        return;
                    }
                };
                let read: serde_json::Value = match serde_json::from_str(&readings) {
                    Ok(read) => read,
                    Err(error) => {
                        completer.complete(Err(ActionCallError::Unavailable {
                            reason: format!("the record's read is no readings: {error}"),
                        }));
                        return;
                    }
                };
                records.extend(
                    read.get("records")
                        .and_then(serde_json::Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter(|record| {
                            record
                                .get("document")
                                .is_some_and(serde_json::Value::is_string)
                        })
                        .cloned(),
                );
            }
            completer.complete(Ok(InvocationReceipt {
                invocation,
                status: tilo_actions::remote::ReceiptStatus::Completed {
                    output: ActionOutput {
                        value: Some(serde_json::Value::String(
                            serde_json::json!({ "records": records }).to_string(),
                        )),
                        resources: Vec::new(),
                    },
                },
            }));
        });
        answer
    }
}

impl ActionProvider for Answers {
    /// Records are read by the device's one reader ([`super::RecordReads`]): the workspaces it
    /// holds for another device's certificate there, every other caller by the apps it serves.
    fn resource_reads(&self) -> Option<Arc<dyn tilo_actions::remote::ResourceReads>> {
        let reads = super::RecordReads::of_device(
            self.work.turns.get().cloned(),
            self.apps().and_then(ActionProvider::resource_reads),
        );
        #[cfg(all(feature = "apps", not(target_arch = "wasm32")))]
        let reads = reads.with_invocations(self.work.providers.invocations());
        Some(Arc::new(reads))
    }

    fn content_puts(&self) -> Option<Arc<dyn tilo_actions::remote::ContentPuts>> {
        self.work.content_puts.read_recover().clone()
    }

    fn content_gets(&self) -> Option<Arc<dyn tilo_actions::remote::ContentGets>> {
        self.work.content_gets.read_recover().clone()
    }

    fn serves(&self, provider: &str) -> bool {
        hosted(provider)
            || provider == HOST_ACTIONS_PROVIDER
            || provider == WORK_PROVIDER
            // The calls that wait for a person's yes, read and answered from their records.
            || provider == tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER
            || self.work.providers.serves(provider)
            || self.apps().is_some()
    }

    fn query(
        &self,
        caller: &Caller,
        query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        // A device placed for records reads what it may call here: the providers registered for
        // it. The workspace's apps and this device's own actions are none of its to call.
        if caller.placed_records().is_some()
            && let Some(device) = caller.device_public_key()
        {
            return Pending::ready(Ok(self
                .work
                .providers
                .placed_catalogue(caller, *device, &query)));
        }
        if query
            .provider
            .as_deref()
            .is_some_and(|name| self.work.providers.serves(name))
        {
            // A provider that serves the call answers its query: one that answers nothing offers
            // no such action.
            return self
                .work
                .providers
                .device_query(caller, query, &self.work)
                .unwrap_or_else(|| Pending::ready(Err(ActionCallError::UnknownAction)));
        }
        if let Some(served) = self.apps() {
            let answered = served.query(caller, query.clone());
            // A listing naming no provider names what runs in the workspace beside what the apps
            // do: the publishers this device's registered providers list, where they answer at
            // once, join the answer. A provider asked here for its own rows answers those alone.
            let publishers = if query.provider.is_none() {
                self.work.providers.publishers(caller, &query)
            } else {
                Vec::new()
            };
            if publishers.is_empty() {
                return answered;
            }
            let (completer, merged) = tilo_actions::remote::pending();
            self.work.runtime.spawn(async move {
                let result = match answered.await {
                    Some(Ok(mut page)) => {
                        for listed in publishers {
                            if !page.providers.iter().any(|listed_in| {
                                listed_in.provider == listed.provider
                                    && listed_in.workspace == listed.workspace
                            }) {
                                page.providers.push(listed);
                            }
                        }
                        Ok(page)
                    }
                    Some(Err(error)) => Err(error),
                    None => Err(ActionCallError::Unavailable {
                        reason: "the listing was not answered".to_owned(),
                    }),
                };
                completer.complete(result);
            });
            merged
        } else {
            Pending::ready(Err(not_served()))
        }
    }

    /// The host's own operations as their rows describe them, so a read of them spends nothing.
    fn invocation(
        &self,
        address: &tilo_actions::ActionAddress,
        _argument: Option<&str>,
    ) -> Option<tilo_actions::ActionDescriptor> {
        super::actions::host::described(address)
    }

    fn invoke(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        // An agent's key acts as the agent the workspace's record lists, on every path its call
        // takes here: a call its client signed and another device brought is decided on its own,
        // with no run of the key's to end, so each is admitted on the list this device follows,
        // and refused while it follows none.
        #[cfg(feature = "apps")]
        if super::actions::agents::key_agent(caller).is_some() {
            let refused = match self
                .work
                .turns
                .get()
                .and_then(super::WeakWorkspaces::upgrade)
            {
                Some(workspaces) => workspaces.key_agent_refusal(caller),
                None => Some(
                    "this device isn't serving its workspaces yet; try again in a moment".into(),
                ),
            };
            if let Some(reason) = refused {
                return Pending::ready(Err(ActionCallError::Refused { reason }));
            }
        }
        // A person's call on their own shell record, which their page on another member's
        // computer signed: answered from this device's copy of their own workspace.
        if let Some((_, call)) = collab_types::shell_own_record_call(&request.target) {
            return self.own_shell_record(caller, &request, call);
        }
        // An agent another of the person's devices handed its session to acts here under the
        // workspace's grants naming it, as one of this device's own does: its answer decides a
        // step its grants ask first, and nobody else had to let it in.
        if caller.forwarder().is_some()
            && request
                .signed
                .as_ref()
                .is_some_and(|signed| signed.serves(&request))
        {
            return self.served(caller, request);
        }
        self.admitted(caller, request)
    }

    fn observe(&self, caller: &Caller, id: &InvocationId) -> Option<InvocationState> {
        self.observed_here(caller, id).break_value().flatten()
    }

    fn observe_pending(
        &self,
        caller: &Caller,
        id: &InvocationId,
    ) -> Pending<Option<InvocationState>> {
        if let ControlFlow::Break(answer) = self.observed_here(caller, id) {
            return Pending::ready(answer);
        }
        self.apps().map_or_else(
            || Pending::ready(None),
            |apps| apps.observe_pending(caller, id),
        )
    }

    fn next_change(&self, caller: &Caller, id: &InvocationId) -> Option<Pending<()>> {
        if let Some(change) = self.work.providers.next_change(caller, id) {
            return change;
        }
        if self.work.logged(caller, id).is_some() {
            let mut moved = self.work.moved.subscribe();
            let (changed, change) = tilo_actions::remote::pending();
            self.work.runtime.spawn(async move {
                // Bounded, as the action service's contract asks: a change missed costs a look.
                let _ = tokio::time::timeout(Duration::from_secs(1), moved.changed()).await;
                changed.complete(());
            });
            return Some(change);
        }
        // What the workspace's governance keeps for its members' devices changes as it writes:
        // a model's answer while it streams, a signing-in while it waits.
        let workspace = caller.workspace().and_then(WorkspaceId::parse)?;
        if let Some(change) = self
            .work
            .governance()
            .and_then(|governance| governance.in_workspace(workspace).next_change(caller, id))
        {
            return Some(change);
        }
        self.apps()?.next_change(caller, id)
    }

    fn cancel(&self, caller: &Caller, id: &InvocationId) -> Pending<Result<(), ActionCallError>> {
        if let Some(cancelled) = self.work.providers.cancel(caller, id) {
            return cancelled;
        }
        // The same connection that invoked a private workspace operation
        // may cancel it. Observing first would consume its single reply.
        if let Some(result) = self
            .work
            .governance()
            .and_then(|governance| governance.cancel_private(caller, id))
        {
            return Pending::ready(result);
        }
        if self.work.linux_running.lock_recover().contains(id) {
            return match self.work.linux() {
                Some(linux) => linux.runs().cancel(caller, id),
                None => Pending::ready(Err(not_served())),
            };
        }
        if caller.is_engine_turn_here()
            && let Some(workspace) = caller.workspace().and_then(WorkspaceId::parse)
            && let Some(governance) = self.work.governance()
        {
            let served = governance.in_workspace(workspace);
            if served.observe(caller, id).is_some() {
                return served.cancel(caller, id);
            }
        }
        match self.work.logged(caller, id) {
            Some(state) if state.is_terminal() => {
                Pending::ready(Err(ActionCallError::NotCancellable {
                    reason: "the turn already finished here".into(),
                }))
            }
            Some(state) if waits_asked(&state) => {
                // Withdrawn from its person: its record asks them no more, and it ends so.
                let at = tilo_actions::remote::asked::RecordRef::waited_in(&state.update);
                let store = self
                    .work
                    .turns
                    .get()
                    .and_then(super::WeakWorkspaces::upgrade)
                    .and_then(|workspaces| workspaces.asked_store());
                if let (Some(at), Some(store)) = (at, store) {
                    store.withdraw(&at, "Stopped by whoever asked");
                }
                Pending::ready(Ok(()))
            }
            Some(_) => {
                // Stop the action this device dispatched for the turn.
                let dispatched = self.work.dispatched.lock_recover().get(id).copied();
                match dispatched {
                    Some(dispatched) => self.cancel(caller, &dispatched),
                    None => Pending::ready(Ok(())),
                }
            }
            None => {
                if let Some(served) = self.apps() {
                    served.cancel(caller, id)
                } else {
                    Pending::ready(Err(ActionCallError::UnknownInvocation))
                }
            }
        }
    }
}

/// What a turn of work reads of the workspaces it is claimed in ([`crate::work`]).
impl super::Workspaces {
    /// The content keeper an embedder installed ([`Self::run_jobs`]).
    pub(crate) fn keeps_content(&self) -> Option<Arc<dyn KeepsContent>> {
        self.inner.jobs.content()
    }

    /// Whether this device's dispatch answers `job`'s action in `workspace`:
    /// an app or engine registered here performs it, so the turn runs here as
    /// the action itself.
    pub(crate) fn serves_turn(&self, workspace: &str, job: &Job) -> bool {
        self.inner.jobs.serves(workspace, job)
    }

    /// Whether this device keeps every content input `job` reads.
    pub(crate) fn holds_turn(&self, workspace: &str, job: &Job) -> bool {
        self.keeps_content()
            .is_some_and(|content| content.holds(workspace, job))
    }

    /// The Linux machines an embedder installed ([`Self::run_linux`]).
    pub(crate) fn host_linux(&self) -> Option<Arc<dyn HostLinux>> {
        self.inner.jobs.linux()
    }

    /// Whether `device` may run `job`'s action in `workspace` now, as the
    /// workspace's per-action permission says, whatever kind of member it is.
    pub(crate) async fn permits_job(&self, device: [u8; 32], workspace: &str, job: &Job) -> bool {
        self.permits_action(device, workspace, (&job.app, &job.resource, &job.action))
            .await
    }

    /// Whether `device` may run `action` (app, resource, action) in `workspace` now, judged at
    /// the kind it is declared as and the field it is declared under: by the provider registered
    /// here that answers it and by its app's surface, the greater where both declare it, as a
    /// call of it from another device is judged. An action declared nowhere is not run.
    pub(crate) async fn permits_action(
        &self,
        device: [u8; 32],
        workspace: &str,
        (app, resource, action): (&str, &str, &str),
    ) -> bool {
        let declared = self
            .inner
            .jobs
            .providers
            .declared_need(app, &tilo_actions::ActionAddress::new(resource, action));
        let kept = self.inner.workspaces.get(workspace);
        let Some(kept) = kept else {
            return false;
        };
        let mut kept = kept.lock().await;
        let Some(need) = super::providers::the_greater(
            declared,
            kept.call_need(&self.inner.host.surfaces, app, action),
        ) else {
            return false;
        };
        let permitted = kept.peer().permits_app_action(
            device,
            (app, resource, action),
            &need,
            None,
            tilo_clock::wall(),
        );
        drop(kept);
        permitted.unwrap_or(false)
    }

    /// Whether `device` may open `app`'s record `resource` in `workspace` now.
    pub(crate) async fn opens_record(
        &self,
        device: [u8; 32],
        workspace: &str,
        app: &str,
        resource: &str,
    ) -> bool {
        self.reads_peer(workspace, |peer| {
            peer.opens_app_record(device, app, resource, tilo_clock::wall())
        })
        .await
    }

    /// Whether `device` may read `app`'s document `document` in `workspace` now, which the app
    /// keeps sealed: the workspace's role records decide it, as they decide whether the app opens
    /// there.
    pub(crate) async fn reads_app_document(
        &self,
        device: [u8; 32],
        workspace: &str,
        app: &str,
        document: &str,
    ) -> bool {
        let now = tilo_clock::wall();
        self.reads_peer(workspace, |peer| {
            let access = peer.permissions(device, now)?;
            Ok::<bool, tilo_peer_state::MembershipError>(
                collab_types::validator::reads_protected_document(
                    workspace,
                    app,
                    document,
                    Some(&access),
                    now,
                ),
            )
        })
        .await
    }

    /// The apps whose connection this device runs ([`Self::run_connections`]).
    pub fn host_connections(&self) -> Option<Arc<dyn crate::work::HostConnections>> {
        self.inner.jobs.connections.read_recover().clone()
    }

    /// Take the connection turns of the apps `connections` runs here from now
    /// on ([`crate::work::Turn::Connection`]): the device's trigger runner
    /// claims each where this device has what the app needs.
    pub fn run_connections(&self, connections: Arc<dyn crate::work::HostConnections>) {
        *self.inner.jobs.connections.write_recover() = Some(connections);
    }

    /// The agent engine this device runs, which takes the turns of agents'
    /// turns; `None` where it runs none.
    pub fn agent_keys(&self) -> Option<Arc<dyn crate::work::AgentEngine>> {
        self.inner.jobs.agents.read_recover().clone()
    }

    /// A key of this device's own for `statement`: its device key signs a digest of the
    /// statement, and the key is made from that signature, so the device makes the same key every
    /// time and nothing secret is written down. The key never leaves the device; what it offers
    /// of it is its public key, in the ticket that asks for it to be approved.
    #[cfg(feature = "agents")]
    pub fn derived_device_key(&self, statement: &[u8]) -> ed25519_dalek::SigningKey {
        let digest = blake3::hash(statement);
        let signature = ed25519_dalek::Signer::sign(&self.inner.host.key, digest.as_bytes());
        ed25519_dalek::SigningKey::from_bytes(blake3::hash(&signature.to_bytes()).as_bytes())
    }

    /// This device runs `engine` from now on.
    #[cfg(any(test, all(feature = "agents", not(target_arch = "wasm32"))))]
    pub fn run_agents(&self, engine: Arc<dyn crate::work::AgentEngine>) {
        *self.inner.jobs.agents.write_recover() = Some(engine);
    }

    /// What `read` answers of `workspace` as this device holds it; `false`
    /// where it holds none, or the device is no member.
    async fn reads_peer<E>(
        &self,
        workspace: &str,
        read: impl FnOnce(&tilo_peer_state::StatePeer) -> Result<bool, E>,
    ) -> bool {
        // The workspace's copy answers without its lock, as every read does: a write holds the
        // workspace across what takes long, and a turn's own admission reads this while its
        // workspace's write may still be going.
        let Ok(reading) = self.reading_now(workspace).await else {
            return false;
        };
        reading.replica.read(read).unwrap_or(false)
    }

    /// The device whose claims [`Self::write_lease`] writes in `workspace`: the
    /// device its member copy acts as where another device serves it, else this
    /// one.
    pub async fn lease_device(&self, workspace: &str) -> [u8; 32] {
        if self.is_member(workspace).await.unwrap_or(false)
            && let Ok(member) = self.member_identity()
        {
            return member.cert.device_public_key;
        }
        self.device_cert().device_public_key
    }

    /// Claim the lease `id` of `workspace` as this device for `ttl_ms`, or let go
    /// of it with `0`: a change of this device's own, written where this device
    /// keeps the workspace and carried to its other holders.
    pub(crate) async fn write_lease(
        &self,
        workspace: &str,
        id: &str,
        ttl_ms: u64,
    ) -> Result<(), String> {
        self.write_own_row(
            workspace,
            tilo_peer_state::workspace_membership::WorkspaceMembershipCommand::Lease {
                id: id.to_owned(),
                ttl_ms,
                rank: tilo_peer_state::unranked(),
            },
        )
        .await
    }

    /// Keep that this device answered the schedule at `trigger` of the
    /// automation `automation`, marked `mark`, through `answered_ms`: the
    /// progress whichever device fires it next carries on from. The trigger
    /// runner is an apps build's with agents, and it is the runner's to ask.
    #[cfg(all(feature = "apps", feature = "agents"))]
    pub async fn answer_schedule(
        &self,
        workspace: &str,
        automation: &str,
        trigger: usize,
        mark: &str,
        answered_ms: i64,
    ) -> Result<(), String> {
        self.write_own_row(
            workspace,
            tilo_peer_state::workspace_membership::WorkspaceMembershipCommand::AnswerSchedule {
                automation: automation.to_owned(),
                trigger: u32::try_from(trigger).map_err(|error| error.to_string())?,
                mark: mark.to_owned(),
                answered_ms,
            },
        )
        .await
    }

    /// Keep `progress` as what this device made of `trigger` of the automation
    /// `automation`, marked `mark`, at its last look: what whichever device
    /// looks next carries on from.
    #[cfg(feature = "apps")]
    pub async fn keep_trigger_progress(
        &self,
        workspace: &str,
        automation: &str,
        trigger: usize,
        mark: &str,
        progress: serde_json::Value,
    ) -> Result<(), String> {
        self.write_own_row(
            workspace,
            tilo_peer_state::workspace_membership::WorkspaceMembershipCommand::KeepTriggerProgress {
                automation: automation.to_owned(),
                trigger: u32::try_from(trigger).map_err(|error| error.to_string())?,
                mark: mark.to_owned(),
                kept_ms: tilo_clock::unix_now_ms_i64(),
                progress,
            },
        )
        .await
    }

    /// Keep that this device did the work of the lease `id`, and what it
    /// answered: no device of the workspace takes it again.
    pub(crate) async fn write_done(
        &self,
        workspace: &str,
        id: &str,
        answer: serde_json::Value,
    ) -> Result<(), String> {
        self.write_own_row(
            workspace,
            tilo_peer_state::workspace_membership::WorkspaceMembershipCommand::KeepDone {
                id: id.to_owned(),
                answer,
            },
        )
        .await
    }

    /// Write `command`, a row of this device's own in the workspace's state:
    /// a member copy's write sent to the device serving it, or a change of
    /// the workspace this device hosts.
    async fn write_own_row(
        &self,
        workspace: &str,
        command: tilo_peer_state::workspace_membership::WorkspaceMembershipCommand,
    ) -> Result<(), String> {
        if self.is_member(workspace).await? {
            let commit = self.member_membership_write(workspace, command).await?;
            self.commit_member_document(workspace, commit).await?;
        } else {
            self.commit_own_membership(workspace, command, None)
                .await
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }
}

impl Answers {
    /// `request`, a call an app makes while it runs the invocation the request carries as its
    /// proof, brought by the device that runs the app: decided as the invocation's caller, once
    /// [`serves_live`] finds the proof still stands.
    #[cfg(all(feature = "apps", not(target_arch = "wasm32")))]
    fn served(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let Some(answers) = self.work.answers.get().and_then(std::sync::Weak::upgrade) else {
            return Pending::ready(Err(ActionCallError::Unavailable {
                reason: "this device is shutting down".into(),
            }));
        };
        let (work, caller) = (Arc::clone(&self.work), caller.clone());
        let (done, answer) = tilo_actions::remote::pending();
        self.work.runtime.spawn(async move {
            done.complete(match serves_live(&work, &caller, &request).await {
                Err(refused) => Err(refused),
                Ok(()) => answers
                    .admitted(&caller, request)
                    .await
                    .unwrap_or(Err(ActionCallError::Unanswered)),
            });
        });
        answer
    }

    /// `request`, of a caller this device admitted, reaching what answers it.
    #[expect(
        clippy::expect_used,
        reason = "a provider answers exactly the calls it serves or publishes"
    )]
    fn admitted(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        // A device a host placed keeps its session's settings with the same `settings#set` as
        // any device: this host writes them into the workspace's environment record, when the
        // device's certificate names that record ([`crate::environment::keep_setting`]).
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(placed) = caller.placed_records()
            && crate::environment::is_setting(&request.target)
        {
            return self.work.keep_setting(placed, caller, request);
        }
        // A device a host placed reaches a provider registered on this device, which decides it as
        // that device ([`super::providers::Providers::serve_placed`]), and the records its
        // certificate names. Nothing else this device answers is its to call.
        // What the host that placed it answers is the host's, not a provider's: its own
        // environment's asks reach the app serving that certified it
        // ([`crate::app_serving::AppActionServer::route`]), which decides who may.
        if let Some(placed) = caller.placed_records()
            && tilo_action_services::environment_device::action_of(&request.target).is_none()
            && self
                .work
                .providers
                .answering(&request.target, super::providers::Reach::Devices)
                .is_none()
            && self
                .work
                .providers
                .published(&request.target, super::providers::Reach::Devices)
                .is_none()
            && !placed.reaches(&record_channel(&request.target))
        {
            return Pending::ready(Err(ActionCallError::NotPermitted));
        }
        // What a provider registered to answer in the workspaces this device holds answers
        // (a person's accounts, vault, models): an agent's turn asks what it takes of turns as
        // that provider decides for the turn, and an app this device launched asks it as the app
        // through the apps it serves. A device of this person's, or an agent their key certified,
        // reaches them as any of their devices does, decided by the workspace's governance; a
        // member's device of somebody else's is refused them.
        if let Some(answers) = self.work.providers.in_workspace(&request.target) {
            #[cfg(not(target_arch = "wasm32"))]
            if caller.acting().is_agent()
                && caller.turn().is_some()
                && answers.turn_takes(&request.target)
            {
                // A local engine turn can be followed and approved from the person's shell.
                // Keep its signed request in the workspace log through approval and replay.
                if caller.is_engine_turn_here() {
                    let Some(workspace) = caller.workspace().and_then(WorkspaceId::parse) else {
                        return Pending::ready(Err(ActionCallError::NotPermitted));
                    };
                    let Some(governance) = self.work.governance() else {
                        return Pending::ready(Err(not_served()));
                    };
                    return governance.in_workspace(workspace).invoke(caller, request);
                }
                return self.work.answer_on_turn(answers, caller, request);
            }
            if caller.launched_app().is_some()
                && let Some(served) = self.apps()
            {
                return served.invoke(caller, request);
            }
            if hosted(&request.target.provider)
                || caller.user_public_key() == Some(self.work.person())
            {
                return self.work.govern(caller, request);
            }
            return Pending::ready(Err(ActionCallError::NotPermitted));
        }
        if tilo_server_protocol::agent_requests::is_pending(&request.target) {
            return self.work.pending_agent(caller, request.invocation);
        }
        if tilo_actions::remote::asked::is_resolve(&request.target) {
            return self.work.resolve(caller, request);
        }
        if hosted(&request.target.provider) {
            return self.work.govern(caller, request);
        }
        if request.target.provider == HOST_ACTIONS_PROVIDER {
            return self.work.account(caller, request);
        }
        if request.target.provider == WORK_PROVIDER {
            return self.work.take(caller, &request);
        }
        if self
            .work
            .providers
            .answering(&request.target, super::providers::Reach::Devices)
            .is_some()
        {
            return self
                .work
                .providers
                .device_call(caller, request, &self.work)
                .expect("a provider that serves the call takes it");
        }
        // An address a provider registered on this device publishes is that provider's, whichever
        // provider token the call names: a workspace's own `app.<app>#open` is the open of an app
        // this device places, and page actions of what it placed are its own.
        if self
            .work
            .providers
            .published(&request.target, super::providers::Reach::Devices)
            .is_some()
        {
            return self
                .work
                .providers
                .device_call(caller, request, &self.work)
                .expect("a provider that publishes the call takes it");
        }
        if let Some(served) = self.apps() {
            served.invoke(caller, request)
        } else {
            Pending::ready(Err(ActionCallError::UnknownAction))
        }
    }
}

/// The channel of the app record `target` calls an action of.
fn record_channel(target: &tilo_actions::remote::RemoteActionTarget) -> [u8; 32] {
    let app = tilo_actions::remote::application_provider(&target.provider)
        .map_or(target.provider.as_str(), |(_, app)| app);
    crate::environment::document_channel(app, &target.address.resource)
}

/// A device that runs no apps serves none of their calls.
#[cfg(not(all(feature = "apps", not(target_arch = "wasm32"))))]
fn served_by_no_app(
    _caller: &Caller,
    _request: InvokeRequest,
) -> Pending<Result<InvocationReceipt, ActionCallError>> {
    Pending::ready(Err(ActionCallError::Refused {
        reason: "this device runs no apps".into(),
    }))
}

/// Whether `request`, brought by `caller`'s forwarder for an app serving the invocation the
/// request carries, may run as that invocation's caller: the forwarder runs the connection of the
/// app the invocation called, the app's own grants reach what the request asks where it asks
/// another app's action, and the invocation still runs, as the forwarder's record of it says
/// through the record API. Each is read now, so a lease that moved, a grant taken back or an
/// invocation that ended refuses the call.
#[cfg(all(feature = "apps", not(target_arch = "wasm32")))]
async fn serves_live(
    work: &Arc<DeviceWork>,
    caller: &Caller,
    request: &InvokeRequest,
) -> Result<(), ActionCallError> {
    let refused = |reason: &str| ActionCallError::Refused {
        reason: reason.into(),
    };
    let unavailable = |reason: String| ActionCallError::Unavailable { reason };
    let (Some(signed), Some(&forwarder), Some(workspace)) = (
        request.signed.as_deref(),
        caller.forwarder(),
        caller.workspace(),
    ) else {
        return Err(refused("the call carries no invocation it serves"));
    };
    let Some((called_in, app)) = signed.called_app() else {
        return Err(refused("the invocation this call serves called no app"));
    };
    if called_in != workspace {
        return Err(refused(
            "the invocation this call serves is another workspace's",
        ));
    }
    let workspaces = work
        .turns
        .get()
        .and_then(super::WeakWorkspaces::upgrade)
        .ok_or_else(|| unavailable("this device is shutting down".into()))?;
    match crate::work::connection_holder(&workspaces, workspace, &app).await {
        Ok(Some(device)) if device == forwarder => {}
        Ok(_) => {
            return Err(refused(
                "the device that sent this call does not run the connection of the app it serves",
            ));
        }
        Err(error) => return Err(unavailable(error.to_string())),
    }
    let target_app = tilo_actions::remote::application_provider(&request.target.provider)
        .map(|(_, app)| app.to_owned())
        .or_else(|| {
            work.providers
                .get(&request.target.provider)
                .or_else(|| {
                    work.providers
                        .published(&request.target, super::providers::Reach::Devices)
                })
                .map(|registered| registered.app.to_string())
        })
        .ok_or_else(|| refused("an app's call for someone names no app's action"))?;
    if target_app != app {
        app_may(work, forwarder, workspace, (&app, &target_app), request).await?;
    }
    served_invocation_running(work, (workspace, forwarder), signed).await
}

/// Whether the invocation `signed` names still runs, as the device that runs the app answers for
/// it: an answer that holds no status, an ended invocation, or a device this one cannot reach
/// refuses the call.
#[cfg(all(feature = "apps", not(target_arch = "wasm32")))]
async fn served_invocation_running(
    work: &Arc<DeviceWork>,
    (workspace, forwarder): (&str, [u8; 32]),
    signed: &tilo_actions::remote::SignedInvocation,
) -> Result<(), ActionCallError> {
    use tilo_action_services::workspace_invocations::InvocationStatus;
    let refused = |reason: &str| ActionCallError::Refused {
        reason: reason.into(),
    };
    let unavailable = |reason: String| ActionCallError::Unavailable { reason };
    // The record is read where the call came from, the way a call to the app's connection
    // reaches that device.
    // Without the apps this device runs no app connection, so it reaches no device for one.
    #[cfg(all(feature = "apps", not(target_arch = "wasm32")))]
    let link = work
        .providers
        .invocations()
        .and_then(|apps| apps.upgrade())
        .and_then(|apps| apps.reach(workspace, forwarder));
    #[cfg(not(all(feature = "apps", not(target_arch = "wasm32"))))]
    let link: Option<tilo_peer_state::actions::RemoteDevice> = None;
    let link = link.ok_or_else(|| {
        unavailable("this device cannot reach the device that runs the app".into())
    })?;
    let read = tilo_actions::remote::ResourceReadRequest {
        workspace: workspace.to_owned(),
        app: tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER.to_owned(),
        record: signed.statement().invocation.0.to_string(),
        joined: false,
        after: None,
        wait_ms: None,
        answer: tilo_actions::remote::ReadAnswer::Reading,
    };
    let reading = link
        .ask_message(tilo_actions::remote::RemoteActionMessage::ResourceRead {
            correlation: 0,
            on_behalf_of: None,
            read,
        })
        .await;
    let status = match reading {
        Some(Ok(tilo_actions::remote::RemoteActionMessage::ResourceReading {
            result: Ok(text),
            ..
        })) => tilo_failure::ignored!(
            "a reading that holds no status proves nothing, and is refused below",
            serde_json::from_str::<serde_json::Value>(&text).ok()
        )
        .and_then(|read| read.pointer("/records/0/value/status").cloned())
        .and_then(|status| {
            tilo_failure::ignored!(
                "a status this device does not know proves nothing, and is refused below",
                serde_json::from_value::<
                    tilo_action_services::workspace_invocations::InvocationStatus,
                >(status)
                .ok()
            )
        }),
        Some(
            Ok(tilo_actions::remote::RemoteActionMessage::ResourceReading {
                result: Err(error),
                ..
            })
            | Err(error),
        ) => return Err(error),
        _ => {
            return Err(unavailable(
                "the device that runs the app did not answer for the invocation".into(),
            ));
        }
    };
    match status {
        Some(InvocationStatus::Running | InvocationStatus::Waiting) => Ok(()),
        _ => Err(refused(
            "the invocation this call serves has ended, so it proves nothing",
        )),
    }
}

/// Whether `apps.0`'s own grants in `workspace` let it run `request`, an action of `apps.1`:
/// what an app's call for someone is bounded by beside that person's access.
#[cfg(all(feature = "apps", not(target_arch = "wasm32")))]
async fn app_may(
    work: &Arc<DeviceWork>,
    forwarder: [u8; 32],
    workspace: &str,
    (app, target_app): (&str, &str),
    request: &InvokeRequest,
) -> Result<(), ActionCallError> {
    let kept = match work.workspaces.get(workspace) {
        Some(kept) => Some(kept),
        None => match work.turns.get().and_then(super::WeakWorkspaces::upgrade) {
            Some(workspaces) => workspaces.wake(workspace).await.ok().flatten(),
            None => None,
        },
    };
    let kept = kept.ok_or_else(|| ActionCallError::Refused {
        reason: "this device does not keep that workspace".into(),
    })?;
    let now = tilo_clock::wall();
    let member = kept
        .lock()
        .await
        .peer()
        .permissions(forwarder, now)
        .map_err(|error| ActionCallError::Refused {
            reason: format!("the device that runs the app is not admitted here: {error}"),
        })?;
    let address = &request.target.address;
    let node = tilo_action_policy::TreePath::workspace(workspace)
        .app(target_app)
        .rest()
        .resource(&address.resource)
        .rest()
        .action(&address.action);
    let decision = member
        .policy
        .party_of(tilo_action_policy::Grantee::app(app))
        .decide(
            &node,
            tilo_action_types::ActionKind::Undoable,
            &tilo_action_policy::Context::at_secs(tilo_clock::unix_now()),
        );
    if decision.answer == tilo_action_policy::Answer::Allow {
        return Ok(());
    }
    Err(ActionCallError::Refused {
        reason: format!(
            "{app} may not run {}#{} of {target_app} for anyone",
            address.resource, address.action
        ),
    })
}

/// [`Answers::served`] where no app runs: the call is refused, as no device here could have sent
/// it.
#[cfg(not(all(feature = "apps", not(target_arch = "wasm32"))))]
impl Answers {
    #[expect(
        clippy::unused_self,
        reason = "the stand-in refuses every call without reading what the answers hold"
    )]
    fn served(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        served_by_no_app(caller, request)
    }
}
