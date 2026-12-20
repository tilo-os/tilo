// Test helpers throughout this module pair `_sk`/`_pk` (secret/public
// key) and `owner`/`editor` role names — the clearest naming for this
// domain, and renaming would obscure the keypair relationship rather
// than clarify it.
#![allow(
    clippy::similar_names,
    reason = "sk/pk and owner/editor pairings are the conventional, intentional names for a keypair and a two-role fixture"
)]
// Only test builds and `test-support` fixture builds compile this module;
// clippy cannot see `cfg(any(test, ..))` as a test context by itself.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::unreachable,
    clippy::panic_in_result_fn,
    clippy::arithmetic_side_effects,
    clippy::missing_errors_doc,
    clippy::missing_panics_doc,
    clippy::wildcard_imports,
    clippy::used_underscore_binding,
    clippy::needless_pass_by_value,
    clippy::too_many_lines,
    clippy::items_after_statements,
    clippy::significant_drop_tightening,
    clippy::future_not_send,
    clippy::large_futures,
    clippy::await_holding_lock,
    clippy::await_holding_refcell_ref,
    reason = "test scenarios and fixtures: a failed unwrap is the assertion, and each scenario keeps its setup, guards and awaits in one readable body"
)]
use super::*;
include!("../certified_person_fixture.rs");
#[cfg(test)]
include!("../eager_bridge_tests.rs");
#[cfg(test)]
use crate::test_support::Grants as _;
#[cfg(test)]
use crate::test_support::WorkspaceTree;
use crate::test_support::WorkspaceTreeHandle;
#[cfg(test)]
use collab_types::Role;
#[cfg(test)]
use ed25519_dalek::Signer as _;
#[cfg(test)]
use ed25519_dalek::SigningKey;
use std::cell::RefCell;
#[cfg(test)]
use std::os::unix::fs::PermissionsExt;
use std::rc::Rc;

/// Prepare an owned test directory for the production broker's socket check.
pub fn secure_socket_parent(parent: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))
}

#[cfg(test)]
fn lifecycle_socket(directory: &tempfile::TempDir, name: &str) -> PathBuf {
    secure_socket_parent(directory.path()).expect("secure temporary broker directory");
    directory.path().join(format!("{name}.sock"))
}

#[cfg(test)]
struct LifecycleAuthority;

#[cfg(test)]
impl crate::certificate_authority::CertificateAuthority for LifecycleAuthority {
    fn authorize(&self, _: uuid::Uuid, _: &tilo_user_identity::DeviceCert) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
struct HealthyOwner;

#[cfg(test)]
impl tilo_broker_core::workspace_commits::WorkspaceCommits for HealthyOwner {
    fn projects_workspace(&self, _: tilo_desktop_model::WorkspaceId) -> bool {
        false
    }

    fn health(&self) -> Result<(), String> {
        Ok(())
    }

    fn effect(&self, _: String, _: Vec<u8>) -> tilo_broker_core::workspace_commits::EffectFuture {
        Box::pin(async { Err("unused lifecycle receipt".into()) })
    }
}

/// What tilo-launcher writes first on its collaboration connection: the
/// marker, then the framed handoff naming the app and workspace.
#[cfg(test)]
fn launcher_handoff_bytes(app_id: &str, workspace: &str) -> (Vec<u8>, Vec<u8>) {
    let handoff = serde_json::to_vec(&serde_json::json!({
        "protocol": launcher::services::COLLAB_LAUNCH_PROTOCOL_VERSION,
        "app_id": app_id,
        "workspace_id": workspace,
    }))
    .expect("handoff json");
    (
        launcher::services::COLLAB_LAUNCH_MAGIC.to_vec(),
        launcher::services::COLLAB_LAUNCH_FRAMING
            .encode(&handoff)
            .expect("framed handoff"),
    )
}

/// Static test [`crate::services::LauncherServices`] advertising a fixed application list.
#[cfg(test)]
pub(super) struct TestLauncher {
    pub(super) apps: Vec<crate::services::LaunchableApplication>,
    pub(super) allow_launch: bool,
}

#[cfg(test)]
impl TestLauncher {
    pub(super) fn app(
        package_id: &str,
        display_name: &str,
    ) -> crate::services::LaunchableApplication {
        crate::services::LaunchableApplication {
            capabilities: Vec::new(),
            package_id: package_id.into(),
            display_name: display_name.into(),
            unconfined: false,
            offers: Vec::new(),
            surface: None,
        }
    }

    pub(super) fn with_apps(apps: Vec<crate::services::LaunchableApplication>) -> Self {
        Self {
            apps,
            allow_launch: true,
        }
    }

    pub(super) fn none() -> Self {
        Self {
            apps: Vec::new(),
            allow_launch: false,
        }
    }
}

#[cfg(test)]
impl crate::services::LauncherServices for TestLauncher {
    fn applications(&self) -> Vec<crate::services::LaunchableApplication> {
        self.apps.clone()
    }
    fn launch(
        &self,
        _: &str,
        _: &tilo_desktop_model::Workspace,
        _: Option<&str>,
        _: &crate::services::LaunchPlace,
    ) -> Result<(), String> {
        if self.allow_launch {
            Ok(())
        } else {
            Err("this broker launches nothing".into())
        }
    }
    fn attest_process(&self, _: u32, _: &str, _: &str) -> bool {
        false
    }
}

/// Records launches as a host does, before it releases the launcher.
#[cfg(test)]
struct RecordedLaunches(Mutex<Vec<(u32, String, String)>>);
#[cfg(test)]
impl crate::services::LauncherServices for RecordedLaunches {
    fn applications(&self) -> Vec<crate::services::LaunchableApplication> {
        Vec::new()
    }
    fn launch(
        &self,
        _: &str,
        _: &tilo_desktop_model::Workspace,
        _: Option<&str>,
        _: &crate::services::LaunchPlace,
    ) -> Result<(), String> {
        Err("this broker launches nothing".into())
    }
    fn attest_process(&self, pid: u32, app: &str, workspace: &str) -> bool {
        self.0
            .lock()
            .expect("records")
            .iter()
            .any(|(recorded, a, r)| *recorded == pid && a == app && r == workspace)
    }
    /// Every recorded launch was started by the `open` holding ticket 31.
    fn authenticated_launch(
        &self,
        pid: u32,
        app: &str,
        workspace: &str,
        _window_instance: Option<u64>,
    ) -> Result<Option<crate::services::AuthenticatedApplicationLaunch>, String> {
        Ok(self.attest_process(pid, app, workspace).then_some(
            crate::services::AuthenticatedApplicationLaunch {
                continuation_instance: None,
                launch_ticket: Some(31),
                windowless: false,
                opened_for: None,
                opened_with: None,
            },
        ))
    }
}

#[cfg(test)]
struct DropBrokerOnHealth {
    broker: Arc<Mutex<Option<crate::collab_broker::BrokerHandle>>>,
}

#[cfg(test)]
impl tilo_broker_core::workspace_commits::WorkspaceCommits for DropBrokerOnHealth {
    fn projects_workspace(&self, _: tilo_desktop_model::WorkspaceId) -> bool {
        false
    }

    fn effect(&self, _: String, _: Vec<u8>) -> tilo_broker_core::workspace_commits::EffectFuture {
        Box::pin(async { Err("unused lifecycle receipt".into()) })
    }

    fn health(&self) -> Result<(), String> {
        drop(
            self.broker
                .lock()
                .map_err(|_| "broker holder unavailable")?
                .take(),
        );
        Ok(())
    }
}

#[cfg(test)]
struct DropOtherBrokerOnHealth {
    broker: Arc<Mutex<Option<crate::collab_broker::BrokerHandle>>>,
    socket: PathBuf,
    journal_root: PathBuf,
    proof: Arc<Mutex<Option<Result<(), String>>>>,
}

#[cfg(test)]
impl tilo_broker_core::workspace_commits::WorkspaceCommits for DropOtherBrokerOnHealth {
    fn projects_workspace(&self, _: tilo_desktop_model::WorkspaceId) -> bool {
        false
    }

    fn effect(&self, _: String, _: Vec<u8>) -> tilo_broker_core::workspace_commits::EffectFuture {
        Box::pin(async { Err("unused lifecycle receipt".into()) })
    }

    fn health(&self) -> Result<(), String> {
        drop(
            self.broker
                .lock()
                .map_err(|_| "other broker holder unavailable")?
                .take(),
        );
        let result = if self.socket.exists() {
            Err("unrelated broker drop returned before socket cleanup".into())
        } else {
            InvocationJournal::open(&self.journal_root)
                .map(drop)
                .map_err(|error| format!("unrelated broker journal remained locked: {error}"))
        };
        *self
            .proof
            .lock()
            .map_err(|_| "other broker proof unavailable")? = Some(result);
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirectoryResolveMode {
    History,
    Legacy,
    Found,
    Stale,
    NotFound,
}

/// A directory endpoint retained by the `LocalSet` tests below. It
/// answers only bounded inert rows, through the broker's real directory
/// registry rather than a mock of the shell bridge.
pub struct TestActionDirectory {
    revision: String,
    pub resolve_mode: DirectoryResolveMode,
    result: tilo_actions::ResultSpec,
    /// What the action is: opening Atlas, a view, unless a test makes it another.
    pub operation: tilo_actions::OperationKind,
    confirmation_required: bool,
    params: Vec<tilo_actions::ActionParam>,
    query_count: usize,
    resolve_count: usize,
    /// How many asks are answered as an app publishing a change does before
    /// its next directory answers them.
    pub publishing: usize,
    /// How the fake app publishes the directory it is changing, as the real
    /// app's next `Publish` does: the broker's ask waits for it, on a clock
    /// of its own no longer.
    pub republish: Option<Rc<dyn Fn()>>,
}

impl TestActionDirectory {
    fn contract(&self) -> tilo_actions::ActionContract {
        let mut contract = tilo_actions::ActionContract::for_operation(self.operation);
        // Opening Atlas changes the invoking presence's view, not the
        // publishing presence's private UI.
        if self.operation == tilo_actions::OperationKind::View {
            contract.tags.push(tilo_actions::PRESENCE_VIEW_TAG.into());
        }
        contract.result = self.result.clone();
        if self.confirmation_required {
            contract.confirmation = tilo_actions::ConfirmationPolicy::Confirm;
        }
        contract
    }

    fn row(&self) -> runtime_collab::ActionDirectoryRow {
        let contract = self.contract();
        let verb = if self.resolve_mode == DirectoryResolveMode::History {
            "undo"
        } else {
            "open"
        };
        let descriptor = runtime_collab::ActionDescriptor {
            did: None,
            state: tilo_actions::ActionState::default(),
            // What the resource is, as every app's publication says it: a step of its action
            // is held to it.
            semantic_identity: Some(tilo_actions::ResourceSemanticIdentity {
                kind: "workspace".into(),
                key: "atlas".into(),
            }),
            address: tilo_actions::ActionAddress::new("workspace:atlas", verb),
            resource_kind: "workspace".into(),
            resource_label: "Atlas".into(),
            action_label: "Open Atlas".into(),
            keywords: Vec::new(),
            icon: None,
            description: Some("Open the Atlas workspace".into()),
            locus: tilo_actions::ExecutionLocus::ClientLocal,
            kind: self.operation,
            params: self.params.clone(),
            contract: contract.clone(),
            input: runtime_collab::InputSpec::None,
            view: None,
        };
        runtime_collab::ActionDirectoryRow {
            parent_resource: String::new(),
            resource: descriptor.address.resource.clone(),
            resource_kind: descriptor.resource_kind.clone(),
            resource_label: descriptor.resource_label.clone(),
            presentation: None,
            action: Some(descriptor.address.action.clone()),
            descriptor: Some(descriptor),
            has_children: false,
            visibility: Some(runtime_collab::RowVisibility {
                governing_kind: Some(self.operation),
                action: verb.into(),
                contract,
            }),
        }
    }
}

struct TestActionDirectoryServer {
    state: Rc<RefCell<TestActionDirectory>>,
}

impl wire::DirectorySource for TestActionDirectoryServer {
    fn query(
        &self,
        query: runtime_collab::ActionDirectoryQuery,
        _max_bytes: u32,
    ) -> wire::Asked<runtime_collab::ActionDirectoryPage> {
        let mut state = self.state.borrow_mut();
        state.query_count = state.query_count.saturating_add(1);
        if state.publishing > 0 {
            state.publishing = state.publishing.saturating_sub(1);
            if let Some(republish) = state.republish.clone() {
                republish();
            }
            return Box::pin(std::future::ready(Err(runtime_collab::PUBLISHING.into())));
        }
        let history = state.resolve_mode == DirectoryResolveMode::History;
        let more = history && query.cursor.is_empty();
        let page = runtime_collab::ActionDirectoryPage {
            revision: state.revision.clone(),
            rows: if history && !more {
                Vec::new()
            } else {
                vec![state.row()]
            },
            next_cursor: if more { vec![1] } else { Vec::new() },
            exhausted: !more,
            stale_cursor: false,
            budget_exhausted: more,
        };
        Box::pin(std::future::ready(Ok(page)))
    }

    fn resolve(
        &self,
        _target: (&str, &str, &str),
        _max_bytes: u32,
    ) -> wire::Asked<runtime_collab::ActionDirectoryResolution> {
        let mut state = self.state.borrow_mut();
        state.resolve_count = state.resolve_count.saturating_add(1);
        if state.publishing > 0 {
            state.publishing = state.publishing.saturating_sub(1);
            if let Some(republish) = state.republish.clone() {
                republish();
            }
            return Box::pin(std::future::ready(Err(runtime_collab::PUBLISHING.into())));
        }
        let resolution = match state.resolve_mode {
            // As a current owner does: the revision it resolved at.
            DirectoryResolveMode::Found | DirectoryResolveMode::History => {
                runtime_collab::ActionDirectoryResolution::Found {
                    row: Box::new(state.row()),
                    revision: Some(state.revision.clone()),
                }
            }
            DirectoryResolveMode::Legacy => runtime_collab::ActionDirectoryResolution::Found {
                row: Box::new(state.row()),
                revision: None,
            },
            DirectoryResolveMode::Stale => runtime_collab::ActionDirectoryResolution::StaleRevision,
            DirectoryResolveMode::NotFound => runtime_collab::ActionDirectoryResolution::NotFound,
        };
        Box::pin(std::future::ready(Ok(resolution)))
    }
}

#[cfg(test)]
pub(crate) use signed_worker::presentation;
#[cfg(test)]
mod signed_worker {
    include!("../signed_worker_test_support.rs");
}
/// Start `action` on `resource` as `actor` on peer `peer`'s live surface,
/// through the broker's own dispatch, under `token`'s confirmation.
#[cfg(test)]
fn start_confirmed(
    state: &AppBrokerState,
    peer: u64,
    resource: &str,
    action: &str,
    argument: Option<&str>,
    actor: &str,
    token: Option<&str>,
) -> Result<InvocationJob, String> {
    state
        .start_invocation_confirmed_for_origin(
            peer,
            resource,
            action,
            InvocationInputs {
                original_request: None,
                requested: None,
                caller: None,
                execution: None,
                argument,
                actor: &BrokerActor::person(actor),
                confirmation_token: token,
                context: None,
            },
            None,
        )
        .map_err(|refused| refused.to_string())?
        .start_blocking(state)
}
#[cfg(test)]
fn start(
    state: &AppBrokerState,
    peer: u64,
    resource: &str,
    action: &str,
    argument: Option<&str>,
    actor: &str,
) -> Result<InvocationJob, String> {
    start_confirmed(state, peer, resource, action, argument, actor, None)
}
#[cfg(test)]
fn invoke(
    state: &AppBrokerState,
    peer: u64,
    resource: &str,
    action: &str,
    argument: Option<&str>,
    actor: &str,
) -> Result<std::sync::mpsc::Receiver<InvocationCompletion>, String> {
    start(state, peer, resource, action, argument, actor).map(|job| job.completion)
}
/// The one-use grant admission mints once `actor` confirmed `action`.
#[cfg(test)]
fn prepare(
    state: &AppBrokerState,
    peer: u64,
    resource: &str,
    action: &str,
    argument: Option<&str>,
    actor: &str,
) -> Result<String, String> {
    let offered = state.publishers.surfaces.lock().unwrap()[&peer]
        .actions
        .iter()
        .find(|offered| offered.address.resource == resource && offered.address.action == action)
        .cloned()
        .ok_or("the application no longer publishes that action")?;
    state.mint_confirmation_grant(peer, &offered, argument, &BrokerActor::person(actor))
}

#[cfg(test)]
#[cfg(test)]
include!("../resolved_invocation_tests.rs");
#[cfg(test)]
include!("../external_moderation_rpc_tests.rs");
#[cfg(test)]
include!("../served_invocation_tests.rs");
#[cfg(test)]
include!("../canonical_route_tests.rs");
#[cfg(all(test, target_os = "linux"))]
include!("../workspace_document_ownership_tests.rs");
#[cfg(test)]
include!("store_cost_tests.rs");
#[cfg(test)]
include!("window_members_tests.rs");
#[cfg(test)]
include!("../durable_local_invocation_matrix_tests.rs");
#[cfg(test)]
include!("../document_content_tests.rs");
#[cfg(test)]
include!("../offload_api_tests.rs");
#[cfg(test)]
include!("../hosted_workspace_tests.rs");

pub struct LocalDirectoryFixture {
    _fanout: Arc<FanoutState>,
    state: Arc<AppBrokerState>,
    directories: Rc<LocalActionDirectoryRegistry>,
    #[cfg(test)]
    directory: Rc<dyn wire::DirectorySource>,
    directory_state: Rc<RefCell<TestActionDirectory>>,
    pub broker: crate::collab_broker::AppActionBroker,
    pub membership: Option<WorkspaceTreeHandle>,
    pub cluster_id: String,
    pub route: CrdtRoute,
    pub peer_id: u64,
    invocation_rx: tokio::sync::mpsc::UnboundedReceiver<InvocationEnvelope>,
    source_identity: Option<AdmittedJoinIdentity>,
}

impl LocalDirectoryFixture {
    /// `pending`'s answer, with the broker's loop driven until it comes: a call's admission waits
    /// for its journal write without holding the loop, and the loop hands its answer on with its
    /// next turn, as the daemon's loop does. `None` where the answer was abandoned.
    #[cfg(test)]
    async fn answer_of<T>(&self, mut pending: tilo_actions::remote::Pending<T>) -> Option<T> {
        loop {
            match pending.poll_ready() {
                tilo_actions::remote::PendingPoll::Ready(value) => return Some(value),
                tilo_actions::remote::PendingPoll::Abandoned => return None,
                tilo_actions::remote::PendingPoll::Waiting => {
                    self.state.take_turn(&self.directories);
                    tokio::task::yield_now().await;
                }
            }
        }
    }

    pub fn query_count(&self) -> usize {
        self.directory_state.borrow().query_count
    }

    pub fn set_confirmation_required(&self, required: bool) {
        self.directory_state.borrow_mut().confirmation_required = required;
    }

    fn invocation_channel(&self) -> runtime_collab::RecordHandle {
        self.invocation_channel_for(self.peer_id, &self.route)
    }

    fn invocation_channel_for(
        &self,
        peer_id: u64,
        route: &CrdtRoute,
    ) -> runtime_collab::RecordHandle {
        wire_channel(JoinedChannel {
            state: Arc::clone(&self.state),
            directories: Rc::clone(&self.directories),
            channel_id: route.channel_key(),
            peer_id,
            connection_id: peer_id,
            verified_identity: self.source_identity.clone().unwrap_or_else(|| {
                AdmittedJoinIdentity {
                    worker_registration: None,
                    certificate: None,
                    verified: VerifiedJoinIdentity {
                        user_public_key: [0; 32],
                        device_public_key: [0; 32],
                        capped: false,
                    },
                    actor_key: "fixture-application".into(),
                    role: CapRole::Editor,
                    agent_id: None,
                    session_delegated: false,
                    link_verified: false,
                    agent_grant: None,
                }
            }),
            resource_type: None,
            lease: None,
            _hold: None,
        })
    }

    /// Exercise the production peer-bound update RPC, including result-contract validation.
    pub async fn complete_invocation(
        &self,
        id: u64,
        update: &tilo_actions::InvocationUpdate,
    ) -> Result<(), runtime_portal::NotAvailable> {
        self.invocation_channel()
            .update_invocation(
                id,
                &serde_json::to_string(update).expect("canonical update"),
            )
            .await
    }

    pub fn take_invocation_identity(&mut self) -> Option<(u64, tilo_actions::InvocationId)> {
        self.invocation_rx
            .try_recv()
            .ok()
            .map(|invocation| (invocation.id, invocation.invocation))
    }

    /// The invocation the broker delivered to this app's connection, whole.
    pub fn take_invocation(&mut self) -> Option<InvocationEnvelope> {
        self.invocation_rx.try_recv().ok()
    }

    /// Drive `pending` until the broker answers it, taking the broker's
    /// turn each pass: a journal write resolves on its own writer thread
    /// and hands its answer to the turn, which nothing else takes here.
    pub async fn drive<T>(&self, mut pending: tilo_actions::remote::Pending<T>) -> T {
        tilo_test_env::within("the broker answers", async {
            loop {
                drain_directory_bridge(self).await;
                if let tilo_actions::remote::PendingPoll::Ready(value) = pending.poll_ready() {
                    break value;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
    }

    pub fn resolve_count(&self) -> usize {
        self.directory_state.borrow().resolve_count
    }
}

#[cfg(test)]
fn local_directory_fixture() -> LocalDirectoryFixture {
    local_directory_fixture_on(Arc::new(FanoutState::new()))
}

/// [`local_directory_fixture`] whose broker is attached to `fanout`, so a
/// second broker can replace it there.
#[cfg(test)]
fn local_directory_fixture_on(fanout: Arc<FanoutState>) -> LocalDirectoryFixture {
    let membership = directory_workspace_membership();
    let mut fixture = local_directory_fixture_with_authority_on(
        fanout,
        membership.authority(),
        membership.services(),
        Some(71),
        None,
    );
    fixture.membership = Some(membership);
    fixture
}

/// The workspace the directory fixtures read: one this device hosts, whose
/// person owns it.
#[cfg(test)]
fn directory_workspace_membership() -> crate::test_support::WorkspaceTreeHandle {
    let mut tree = crate::test_support::WorkspaceTree::default();
    let mut workspace = crate::test_support::Workspace::new(
        crate::test_support::WorkspaceId::from_u128(71),
        "Directory test workspace",
    );
    workspace.policy.set_owner("fixture-owner".to_string());
    tree.workspaces.push(workspace);
    tree.set_active(crate::test_support::WorkspaceId::from_u128(71));
    tree.shared()
}

/// One page of `peer`'s directory as `cursor` names it, with the budgets the
/// broker tests ask at.
#[cfg(test)]
fn page_query(peer: u64, cursor: &[u8]) -> runtime_collab::ActionDirectoryQuery {
    runtime_collab::ActionDirectoryQuery {
        peer_id: peer,
        revision: String::new(),
        cursor: cursor.to_vec(),
        needle: String::new(),
        parent_resource: String::new(),
        max_results: 8,
        max_bytes: crate::collab_app_broker::AppBrokerState::DIRECTORY_MAX_BYTES,
        max_work: 8,
        max_depth: 4,
        resource_name: String::new(),
    }
}

pub fn local_directory_fixture_with_membership(
    membership: crate::test_support::WorkspaceTreeHandle,
) -> LocalDirectoryFixture {
    local_directory_fixture_with_devices(membership, Some(71), None)
}

fn local_directory_fixture_with_devices(
    membership: WorkspaceTreeHandle,
    peer_id: Option<u64>,
    trusted_devices: Option<Arc<Vec<[u8; 32]>>>,
) -> LocalDirectoryFixture {
    let mut fixture = local_directory_fixture_with_authority(
        membership.authority(),
        membership.services(),
        peer_id,
        trusted_devices,
    );
    fixture.membership = Some(membership);
    fixture
}

pub fn local_directory_fixture_with_authority(
    membership: crate::services::WorkspaceAuthorityHandle,
    services: ProcessServices,
    peer_id: Option<u64>,
    trusted_devices: Option<Arc<Vec<[u8; 32]>>>,
) -> LocalDirectoryFixture {
    local_directory_fixture_with_authority_on(
        Arc::new(FanoutState::new()),
        membership,
        services,
        peer_id,
        trusted_devices,
    )
}

fn local_directory_fixture_with_authority_on(
    fanout: Arc<FanoutState>,
    membership: crate::services::WorkspaceAuthorityHandle,
    services: ProcessServices,
    peer_id: Option<u64>,
    trusted_devices: Option<Arc<Vec<[u8; 32]>>>,
) -> LocalDirectoryFixture {
    let cluster_id = membership
        .snapshot()
        .unwrap()
        .active_workspace()
        .expect("fixture active workspace")
        .id()
        .to_string();
    let route = CrdtRoute::record("so.tilo.atlas", cluster_id.clone(), "atlas");
    let (state, bridge_rx) = AppBrokerState::new_configured(
        &fanout,
        PeerPublisher::disabled(),
        Some(membership.clone()),
        trusted_devices,
        None,
        services,
    );
    let peer_id = peer_id.unwrap_or_else(|| state.next_peer_id());
    let directories = Rc::new(LocalActionDirectoryRegistry::new(bridge_rx));
    let directory_state = Rc::new(RefCell::new(TestActionDirectory {
        revision: "directory-r1".into(),
        resolve_mode: DirectoryResolveMode::Found,
        result: tilo_actions::ResultSpec::None,
        operation: tilo_actions::OperationKind::View,
        confirmation_required: false,
        params: Vec::new(),
        query_count: 0,
        resolve_count: 0,
        publishing: 0,
        republish: None,
    }));
    directory_state.borrow_mut().republish = Some(Rc::new({
        let directories = Rc::clone(&directories);
        move || directories.note_published()
    }));
    let directory: Rc<dyn wire::DirectorySource> = Rc::new(TestActionDirectoryServer {
        state: Rc::clone(&directory_state),
    });
    directories.directories.borrow_mut().insert(
        peer_id,
        RegisteredActionDirectory {
            registration: Rc::new(uuid::Uuid::new_v4()),
            pagination: directory_pagination::DirectoryPagination::default(),
            publishing_person: None,
            app_id: route.app_id.clone(),
            route: route.clone(),
            directory: directory.clone(),
        },
    );
    state
        .action_directory_roots
        .lock()
        .expect("directory roots")
        .insert(
            peer_id,
            ActionDirectoryRoot {
                peer_id,
                app_id: route.app_id.clone(),
                cluster_id: cluster_id.clone(),
                document_id: route.document_id.clone(),
            },
        );
    state.refresh_action_directory_root_snapshot();
    let invocation_rx = state.capture_invocations_for_test(peer_id);
    fanout.attach_app_broker(Arc::clone(&state));
    LocalDirectoryFixture {
        _fanout: fanout,
        broker: crate::collab_broker::AppActionBroker::from_state_for_test(Arc::clone(&state)),
        membership: None,
        state,
        directories,
        #[cfg(test)]
        directory,
        directory_state,
        cluster_id,
        route,
        peer_id,
        invocation_rx,
        source_identity: None,
    }
}

#[allow(
    clippy::future_not_send,
    reason = "the directory bridge is deliberately driven on the LocalSet because its state contains Rc values"
)]
pub async fn drain_directory_bridge(fixture: &LocalDirectoryFixture) {
    fixture.state.take_turn(&fixture.directories);
    tokio::task::yield_now().await;
    tokio::task::yield_now().await;
}

/// A directory whose container row carries a visibility contract the
/// broker cannot read, beside a well-formed action row.
#[cfg(test)]
struct UndecodableVisibilityDirectory {
    row: runtime_collab::ActionDirectoryRow,
}

#[cfg(test)]
impl wire::DirectorySource for UndecodableVisibilityDirectory {
    fn query(
        &self,
        _query: runtime_collab::ActionDirectoryQuery,
        max_bytes: u32,
    ) -> wire::Asked<runtime_collab::ActionDirectoryPage> {
        let container = runtime_collab::ActionDirectoryRow {
            parent_resource: String::new(),
            resource: "workspace:folder".into(),
            resource_kind: "workspace".into(),
            resource_label: "Folder".into(),
            presentation: None,
            action: None,
            descriptor: None,
            has_children: true,
            visibility: Some(runtime_collab::RowVisibility {
                governing_kind: Some(tilo_actions::OperationKind::View),
                action: "open".into(),
                contract: tilo_actions::ActionContract::view(),
            }),
        };
        let page = runtime_collab::ActionDirectoryPage {
            revision: "directory-r1".into(),
            rows: vec![self.row.clone(), container],
            next_cursor: Vec::new(),
            exhausted: true,
            stale_cursor: false,
            budget_exhausted: false,
        };
        // A permission the broker does not know: the check is unreadable.
        let mut json = serde_json::to_value(&page).expect("test directory page encodes");
        json["rows"][1]["visibility"]["contract"] = serde_json::json!({"kind": "everyone"});
        Box::pin(std::future::ready(runtime_collab::read_directory_answer(
            &json.to_string(),
            u64::from(max_bytes),
            |page: &runtime_collab::ActionDirectoryPage| page.rows.iter().collect(),
        )))
    }

    fn resolve(
        &self,
        _target: (&str, &str, &str),
        _max_bytes: u32,
    ) -> wire::Asked<runtime_collab::ActionDirectoryResolution> {
        Box::pin(std::future::ready(Err("not resolved here".into())))
    }
}

/// The client of an app's connection to `state` that acts as the holder of `certificate`, and as
/// the workspace agent `member` names: what the launch of an app naming them admits. With it, the
/// tasks serving the connection's two ends.
#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    reason = "test support: a host without socket pairs cannot run the test at all"
)]
pub(super) fn certified_rpc(
    state: &Arc<AppBrokerState>,
    directories: &Rc<LocalActionDirectoryRegistry>,
    peer_id: u64,
    certificate: tilo_user_identity::DeviceCert,
    member: Option<&str>,
) -> (
    runtime_collab::CollabClient,
    tokio::task::JoinHandle<Result<(), BrokerError>>,
    tokio::task::JoinHandle<()>,
) {
    let (connection, outgoing) = wire::WireConnection::new(Some(Rc::new(AppConnection {
        worker: None,
        app_worker: None,
        identity: Some(session::ConnectionIdentity::certified(
            certificate,
            member.map(str::to_owned),
        )),
        state: Arc::clone(state),
        directories: Rc::clone(directories),
        peer_id,
        lease: Rc::new(ConnectionLease {
            local_media: None,
            state: Arc::clone(state),
            directories: Rc::clone(directories),
            peer_id,
        }),
        holds: route_holds::ConnectionHolds::default(),
    })));
    let (host, app) = tokio::net::UnixStream::pair().unwrap();
    let (reader, writer) = host.into_split();
    let server = tokio::task::spawn_local(async move {
        wire::serve(connection, outgoing, reader, writer)
            .await
            .map_err(|error| BrokerError::failed(error.to_string()))
    });
    let (reader, writer) = app.into_split();
    let (client, carry) = runtime_collab::CollabClient::over(reader, writer);
    (client, server, tokio::task::spawn_local(carry))
}

/// A host whose device is the holder of its certificate: every app it launched acts under it,
/// which it authorizes in every workspace.
/// What `client`'s connection holds on the record `key` names, once the host admitted it there.
#[cfg(test)]
pub(super) async fn opened(
    client: &runtime_collab::CollabClient,
    key: &str,
) -> Result<runtime_collab::RecordHandle, runtime_portal::NotAvailable> {
    let record = client.record(key, "");
    record.sealed().await?;
    Ok(record)
}

/// The certificate `root` signs for `device`.
#[cfg(test)]
pub(super) fn device_certificate(
    root: &SigningKey,
    device: &SigningKey,
) -> tilo_user_identity::DeviceCert {
    tilo_peer_state::fixture::primary_cert(root, device, "Test device")
}

#[cfg(test)]
pub(super) fn certified_join(
    workspace: &str,
    root: &SigningKey,
    device: &SigningKey,
) -> runtime_collab::CertifiedJoinIdentity {
    let cert = device_certificate(root, device);
    runtime_collab::CertifiedJoinIdentity {
        workspace_id: workspace.into(),
        device_certificate: serde_json::to_vec(&cert).expect("certificate JSON"),
        proof: device
            .sign(&tilo_identity_client::collaboration_join_digest(workspace).unwrap())
            .to_bytes()
            .to_vec(),
    }
}

#[cfg(test)]
mod member_join;

#[cfg(test)]
fn verified_device(root: &SigningKey) -> VerifiedJoinIdentity {
    VerifiedJoinIdentity {
        user_public_key: root.verifying_key().to_bytes(),
        device_public_key: [42; 32],
        capped: false,
    }
}

#[cfg(test)]
#[derive(Clone)]
struct ListingAuthority {
    tree: Arc<Mutex<tilo_desktop_model::Layout>>,
    failed: Arc<std::sync::atomic::AtomicBool>,
}

#[cfg(test)]
impl crate::services::WorkspaceAuthority for ListingAuthority {
    /// Every sample (`with_tree`, and `with_workspace`/`snapshot` through it) fails while
    /// `failed` is set.
    fn with_tree(&self, read: &mut dyn FnMut(&tilo_desktop_model::Layout)) -> Result<(), String> {
        if self.failed.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("catalogue authority unavailable".into());
        }
        let tree = self
            .tree
            .lock()
            .map_err(|_| "catalogue authority unavailable".to_string())?;
        read(&tree);
        Ok(())
    }
}

#[cfg(test)]
pub(super) fn catalogue_surface(peer_id: u64, cluster: &str, resource: &str) -> PublishedSurface {
    PublishedSurface {
        peer_id,
        app_id: "so.tilo.files".into(),
        route: CrdtRoute::record("so.tilo.files", cluster, format!("record-{peer_id}")),
        actions: vec![ActionDescriptor {
            did: None,
            state: tilo_actions::ActionState::default(),
            semantic_identity: None,
            address: tilo_actions::ActionAddress::new(resource, "open"),
            resource_kind: "files.entry".into(),
            resource_label: resource.into(),
            action_label: "Open".into(),
            keywords: Vec::new(),
            icon: None,
            description: None,
            locus: tilo_actions::ExecutionLocus::ClientLocal,
            kind: tilo_actions::OperationKind::View,
            params: Vec::new(),
            contract: tilo_actions::ActionContract {
                kind: tilo_actions::ActionKind::Undoable,
                ..Default::default()
            },
            view: None,
            input: InputSpec::None,
        }],
        live: true,
    }
}

#[cfg(test)]
struct ListingFixture {
    state: Arc<AppBrokerState>,
    tree: Arc<Mutex<tilo_desktop_model::Layout>>,
    failed: Arc<std::sync::atomic::AtomicBool>,
    cluster: String,
}

#[cfg(test)]
fn listing_state(owner: &str) -> ListingFixture {
    let mut workspace = crate::test_support::Workspace::new(
        crate::test_support::WorkspaceId::from_u128(29),
        "Catalogue workspace",
    );
    workspace.policy.set_owner(owner);
    let cluster = workspace.id().to_string();
    let mut tree = tilo_desktop_model::Layout::default();
    tree.workspaces.push(workspace);
    let tree = Arc::new(Mutex::new(tree));
    let failed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let fanout = Arc::new(FanoutState::new());
    let (state, _bridge_rx) = AppBrokerState::new_configured(
        &fanout,
        PeerPublisher::disabled(),
        Some(Arc::new(ListingAuthority {
            tree: tree.clone(),
            failed: failed.clone(),
        })),
        None,
        None,
        ProcessServices::default(),
    );
    ListingFixture {
        state,
        tree,
        failed,
        cluster,
    }
}

/// An app republishing the surface it already had moves no generation: every listing and open
/// palette reads it, and every directory page kept for the app is retired when it moves.
#[cfg(test)]
#[test]
fn an_unchanged_surface_republish_moves_no_generation() {
    let state = AppBrokerState::test_state_only(None, ProcessServices::default());
    let generation = || *state.publishers.changes.borrow();
    let surface = catalogue_surface(9, "workspace", "files.entry");
    state.publish_surface_for_test(surface.clone());
    let published = generation();
    state.publish_surface_for_test(surface);
    assert_eq!(
        generation(),
        published,
        "republishing what the app already published moves nothing"
    );
    let mut changed = catalogue_surface(9, "workspace", "files.entry");
    changed
        .actions
        .first_mut()
        .expect("the fixture publishes one action")
        .action_label = "Open in a window".into();
    state.publish_surface_for_test(changed);
    assert!(
        generation() > published,
        "a surface that changed moves the generation"
    );
}

/// A run of a member's device reads who is in its workspace through its dispatch: the roster a
/// page's people section draws. The run's provider answered nobody, so such a page drew a
/// People heading and no rows at all.
#[test]
fn a_run_reads_who_is_in_its_workspace_through_its_dispatch() {
    use tilo_actions::remote::{ActionProvider as _, Caller};

    let fixture = local_directory_fixture();
    let caller = Caller::local_person("fixture-owner").in_workspace(fixture.cluster_id.clone());
    let run = super::action_provider::BrokerApi::for_run(Arc::clone(&fixture.state), None);
    let here = run
        .here(&caller)
        .expect("a run of the workspace's person reads its roster");
    assert!(
        here.iter()
            .any(|row| row.who == "fixture-owner" && row.name == "fixture-owner"),
        "the person is a row of it: {here:?}"
    );
}

#[cfg(test)]
mod durable_admission_tests;

#[cfg(test)]
mod authority;
#[cfg(test)]
mod cancel_rule;
#[cfg(test)]
mod directory;
#[cfg(test)]
mod lifecycle;
#[cfg(test)]
mod made_from;
#[cfg(test)]
mod routing;

/// An ask to an app's action directory ends with the connection that answers it: one whose
/// window closed is refused then, not after the hung-owner patience.
#[tokio::test(flavor = "current_thread")]
async fn a_directory_ask_ends_when_its_connection_goes_away() {
    use std::cell::Cell;
    use tilo_actions::remote::Caller;

    /// A directory that never answers a page, saying when it was asked.
    struct NeverAnswers {
        asked: Rc<Cell<bool>>,
    }

    impl wire::DirectorySource for NeverAnswers {
        fn query(
            &self,
            _: runtime_collab::ActionDirectoryQuery,
            _: u32,
        ) -> wire::Asked<runtime_collab::ActionDirectoryPage> {
            self.asked.set(true);
            Box::pin(std::future::pending())
        }

        fn resolve(
            &self,
            _: (&str, &str, &str),
            _: u32,
        ) -> wire::Asked<runtime_collab::ActionDirectoryResolution> {
            Box::pin(std::future::pending())
        }
    }

    tokio::task::LocalSet::new()
        .run_until(async {
            let fixture = local_directory_fixture();
            let asked = Rc::new(Cell::new(false));
            {
                let mut registered = fixture.directories.directories.borrow_mut();
                registered.get_mut(&fixture.peer_id).unwrap().directory = Rc::new(NeverAnswers {
                    asked: Rc::clone(&asked),
                });
            }
            let caller =
                Caller::local_person("fixture-owner").in_workspace(fixture.cluster_id.clone());
            let query = tilo_actions::remote::CatalogueQuery {
                provider: Some(fixture.peer_id.to_string()),
                max_results: tilo_actions::remote::MAX_CATALOGUE_PAGE,
                ..tilo_actions::remote::CatalogueQuery::default()
            };
            let pending = fixture.state.action_query(&caller, &query);
            for _ in 0..64 {
                fixture.state.take_turn(&fixture.directories);
                tokio::task::yield_now().await;
                if asked.get() {
                    break;
                }
            }
            assert!(asked.get(), "the app's directory is asked");
            fixture.directories.remove(fixture.peer_id);
            let answered = tilo_test_env::within(
                "the ask ends when its owner goes away",
                fixture.answer_of(pending),
            )
            .await
            .expect("the broker answers");
            assert!(
                matches!(&answered, Err(tilo_actions::remote::ActionCallError::Unavailable { reason })
                    if reason.contains(super::directory::APP_DIRECTORY_GONE)),
                "the ask heard the window that answers it closed: {answered:?}"
            );
        })
        .await;
}
