use super::*;
use crate::device::test_support::{invoke_action, invoke_json, invoke_request, invoke_with_id};
use serde_json::json;
use std::{
    process::Stdio,
    time::{Duration, Instant},
};
use tilo_actions::remote::{InvokeArgument, PendingPoll, RemoteActionTarget};
use tilo_app_host::services::WorkspaceGrants;
use tilo_desktop_model::WorkspaceId;
use tilo_test_env::SpawnUnderEnvLock as _;
use tilo_user_identity::DeviceCapabilities;
use tilo_workspace_service::workspaces::app_invocations::AppInvocations as _;

use tilo_peer_state::fixture::member_cert_with;
/// The test whose phase runs in a fresh process; libtest selects it by this
/// exact path.
const PROCESS_TEST: &str = "device::services::tests::sdk_apps_join_the_daemon_and_publish_to_mcp";
pub(crate) const PROCESS_ROOT: &str = "TILO_DAEMON_TEST_ROOT";
const APP_HELPER: &str = "TILO_DAEMON_APP_HELPER";

/// A certificate authority over one held workspace and device, for the
/// broker's own certificates: no identity store is read.
struct FixtureAuthority {
    workspace: uuid::Uuid,
    cert: tilo_user_identity::DeviceCert,
    time: tilo_app_host::policy_clock::PolicyTime,
}

impl tilo_app_host::certificate_authority::CertificateAuthority for FixtureAuthority {
    fn policy_time(&self) -> Result<Option<tilo_app_host::policy_clock::PolicyTime>, String> {
        self.time.now_ns().map_err(|error| error.to_string())?;
        Ok(Some(self.time.clone()))
    }
    fn authorize(
        &self,
        workspace: uuid::Uuid,
        cert: &tilo_user_identity::DeviceCert,
    ) -> Result<(), String> {
        if workspace != self.workspace || cert != &self.cert {
            return Err("unheld fixture identity".into());
        }
        tilo_user_identity::verify_device_cert_at(
            cert,
            self.time.now_ns().map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())
    }
    fn authorize_with_policy_time(
        &self,
        workspace: uuid::Uuid,
        cert: &tilo_user_identity::DeviceCert,
        time: &tilo_app_host::policy_clock::PolicyTime,
    ) -> Result<(), String> {
        if !time.same_origin(&self.time) {
            return Err("runtime origin changed".into());
        }
        self.authorize(workspace, cert)
    }
}

/// An app whose every call asks its person first.
struct AsksFirst;

impl tilo_actions::remote::ActionProvider for AsksFirst {
    fn query(
        &self,
        _: &Caller,
        _: tilo_actions::remote::CatalogueQuery,
    ) -> tilo_actions::remote::Pending<
        Result<tilo_actions::remote::CataloguePage, tilo_actions::remote::ActionCallError>,
    > {
        tilo_actions::remote::Pending::ready(Err(
            tilo_actions::remote::ActionCallError::UnknownAction,
        ))
    }

    fn invoke(
        &self,
        _: &Caller,
        _: InvokeRequest,
    ) -> tilo_actions::remote::Pending<
        Result<tilo_actions::remote::InvocationReceipt, tilo_actions::remote::ActionCallError>,
    > {
        tilo_actions::remote::Pending::ready(Err(tilo_actions::remote::ActionCallError::asks(
            tilo_actions::remote::asked::AskedFacts {
                verb: "refresh".into(),
                ..tilo_actions::remote::asked::AskedFacts::default()
            },
        )))
    }

    fn observe(
        &self,
        _: &Caller,
        _: &tilo_actions::InvocationId,
    ) -> Option<tilo_actions::remote::InvocationState> {
        None
    }

    fn cancel(
        &self,
        _: &Caller,
        _: &tilo_actions::InvocationId,
    ) -> tilo_actions::remote::Pending<Result<(), tilo_actions::remote::ActionCallError>> {
        tilo_actions::remote::Pending::ready(Ok(()))
    }
}

#[tokio::test]
#[allow(
    clippy::significant_drop_tightening,
    reason = "the broker fixture owns its authority and invocation registry for the whole scenario"
)]
#[allow(clippy::too_many_lines, reason = "one end-to-end ownership scenario")]
async fn runtime_invocation_ownership_survives_device_normalization() {
    use tilo_app_host::{
        collab_app_broker::{ActionDescriptor, AppBrokerState, InputSpec, PublishedSurface},
        collab_broker::CrdtRoute,
        test_support::{Workspace, WorkspaceId, WorkspaceTree},
    };
    if isolated_signing_identity(
        "device::services::tests::runtime_invocation_ownership_survives_device_normalization",
    )
    .is_none()
    {
        return;
    }
    // No daemon runs here: this process signs as the device, as the daemon does.
    let _daemon_key = taking_the_device_key();

    let placed = WorkspaceId::new();
    let (workspaces, directory) = ServiceWorkspaces::test_hosting(placed).await;
    let actor = tilo_app_host::collab_app_broker::person_id_for_root(
        workspaces.device_cert().user_public_key,
    );
    let mut workspace = Workspace::new(placed, "Execution isolation");
    workspace.policy.set_owner(actor.clone());
    let workspace_id = workspace.id().to_string();
    let mut tree = WorkspaceTree {
        persist_path: Some(directory.path().join("workspace.json")),
        ..WorkspaceTree::default()
    };
    tree.desktop.workspaces.push(workspace);
    let membership = tree.shared();
    let (_origin, time) = execution_policy_clock().unwrap();
    let admission = {
        let workspaces = Arc::clone(&workspaces);
        let (workspace, actor) = (workspace_id.clone(), actor.clone());
        block_on_owned(async move { workspaces.admit_execution(&workspace, &actor).await }).unwrap()
    };
    // The person's devices record lists this device, as the daemon reads it at its start: the
    // host signs what it admits only as a device that record holds.
    let (_, signing) = tilo_identity::trusted_device::unlisted(&workspace_id).unwrap();
    super::devices_trust().reading(move || {
        Some(tilo_identity::sources::DevicesSeen::of_host(
            signing.user_public_key,
            [signing.device_public_key],
            [],
        ))
    });
    let mut services = membership.services();
    services.native_certificates = Some(Arc::new(FixtureAuthority {
        workspace: uuid::Uuid::parse_str(&workspace_id).unwrap(),
        cert: admission.certificate().clone(),
        time: time.clone(),
    }));
    let (broker, turn) = AppBrokerState::test_broker_with_authority_and_invoke_turn(
        membership.authority(),
        services,
    );
    let qualified = broker
        .certified_local_action_provider(admission.caller(), admission.presentation(), false)
        .unwrap();
    broker.replace_published_surfaces_for_test(vec![PublishedSurface {
        peer_id: 7,
        app_id: "so.tilo.files".into(),
        route: CrdtRoute::app("so.tilo.files", workspace_id.clone()),
        actions: vec![ActionDescriptor {
            did: None,
            state: tilo_actions::ActionState::default(),
            semantic_identity: None,
            address: tilo_actions::ActionAddress::new(
                "files.entry:/tmp/synthetic-report",
                "refresh",
            ),
            resource_kind: "files.entry".into(),
            resource_label: "Synthetic report".into(),
            action_label: "Refresh".into(),
            keywords: Vec::new(),
            icon: None,
            description: None,
            locus: tilo_actions::ExecutionLocus::ClientLocal,
            kind: tilo_actions::OperationKind::Effect,
            params: Vec::new(),
            contract: tilo_actions::ActionContract {
                execution: tilo_actions::ExecutionMode::Background { cancellable: true },
                result: tilo_actions::ResultSpec::Job,
                ..Default::default()
            },
            input: InputSpec::None,
            view: None,
        }],
        live: true,
    }]);
    let mut invocations = broker.capture_invocations_for_test(7);
    let owner = Caller::local_person(actor.clone())
        .in_workspace(&workspace_id)
        .in_new_execution();
    let provider = RuntimeActionProvider {
        broker,
        workspace: workspace_id.clone(),
        workspaces,
        apps: None,
        session: Some(Arc::new(AdmittedRuntimeSession {
            policy_time: time,
            provider: qualified,
            admission,
            agent: None,
            delegated: None,
            projection: Some(owner.clone()),
            pressed: None,
            own_shell: false,
        })),
        tickets: None,
        invocations: Arc::default(),
        handed: None,
        voice: None,
        asked: None,
    };
    let other = owner.clone().in_new_execution();
    let id = tilo_actions::InvocationId::new();
    let request = invoke_with_id(
        id,
        RemoteActionTarget {
            provider: "7".into(),
            address: tilo_actions::ActionAddress::new(
                "files.entry:/tmp/synthetic-report",
                "refresh",
            ),
        },
        InvokeArgument::None,
    );
    // The person's own shell runs a call they pressed at a point of a window, and the call waits
    // for their yes: its question keeps the window, and where in it they pressed.
    let store = tilo_remote_actions::asked::AskedStore::opened(None, None, Vec::new()).unwrap();
    let asked_here = super::super::asked::DeviceAsked::new(
        Arc::clone(&store),
        Arc::default(),
        Box::new(|_| Err("nothing waits from before".to_owned())),
    );
    let pressed_run = RuntimeActionProvider {
        session: provider.session.as_ref().map(|session| {
            Arc::new(AdmittedRuntimeSession {
                policy_time: session.policy_time.clone(),
                provider: Arc::new(AsksFirst),
                admission: Arc::clone(&session.admission),
                agent: None,
                delegated: None,
                projection: Some(owner.clone()),
                pressed: Some(runtime_collab::wire::shell::ShellPress {
                    instance: "p1".to_owned(),
                    resource: "files.entry:/tmp/synthetic-report".to_owned(),
                    at: Some(tilo_actions::remote::asked::PressPoint { x: 412, y: 96 }),
                    control: None,
                }),
                own_shell: true,
            })
        }),
        asked: Some(asked_here),
        ..provider.clone()
    };
    let pressed_call = InvokeRequest {
        invocation: tilo_actions::InvocationId::new(),
        ..request.clone()
    };
    assert!(matches!(
        pressed_run.invoke(&owner, pressed_call).poll_ready(),
        PendingPoll::Ready(Ok(_))
    ));
    let pressed: Vec<_> = store
        .waiting_in(&workspace_id)
        .into_iter()
        .map(|waiting| waiting.asked.pressed)
        .collect();
    assert_eq!(
        pressed,
        vec![Some(tilo_actions::remote::asked::Pressed {
            device: hex::encode(provider.workspaces.device_cert().device_public_key),
            app: String::new(),
            instance: "p1".to_owned(),
            resource: "files.entry:/tmp/synthetic-report".to_owned(),
            at: Some(tilo_actions::remote::asked::PressPoint { x: 412, y: 96 }),
            control: None,
        })],
        "the question stands where in the window the person pressed"
    );
    let mut pending = provider.invoke(&owner, request.clone());
    assert!(matches!(pending.poll_ready(), PendingPoll::Waiting));
    turn();
    // Answered once the admission is durable, from the journal's writer.
    let outcome = pending
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten();
    let Some(Ok(receipt)) = outcome else {
        panic!("the synthetic app must accept the invocation: {outcome:?}");
    };
    assert!(invocations.try_recv().is_ok());
    assert!(provider.observe(&owner, &id).is_some());
    assert!(provider.observe(&other, &id).is_none());
    // Waiting on a change is authorized exactly as observing.
    assert!(provider.next_change(&other, &id).is_none());
    let change = provider
        .next_change(&owner, &id)
        .expect("the owner may wait on its invocation");
    // Another execution may not stop it, and is told who may.
    let stopped = provider
        .cancel(&other, &id)
        .wait_timeout(std::time::Duration::from_secs(30))
        .ok()
        .flatten()
        .expect("the provider answers");
    assert!(
        matches!(
            &stopped,
            Err(ActionCallError::Refused { reason })
                if reason.starts_with("only the caller who made this invocation")
        ),
        "{stopped:?}"
    );
    assert!(matches!(
        provider.invoke(&owner, request.clone()).poll_ready(),
        PendingPoll::Ready(Ok(retry)) if retry == receipt
    ));
    assert!(matches!(
        provider.invoke(&other, request.clone()).poll_ready(),
        PendingPoll::Ready(Err(ActionCallError::NotPermitted))
    ));
    assert!(
        invocations.try_recv().is_err(),
        "retries must not dispatch again"
    );
    assert_eq!(
        provider
            .cancel(&owner, &id)
            .wait_timeout(std::time::Duration::from_secs(30))
            .ok()
            .flatten()
            .expect("the provider answers"),
        Ok(())
    );
    // The person's own run, as the daemon admits it for their programs: each program's session
    // calls in an execution of its own, and is the person all the same; another person is not.
    let person_run = RuntimeActionProvider {
        session: provider.session.as_ref().map(|session| {
            Arc::new(AdmittedRuntimeSession {
                policy_time: session.policy_time.clone(),
                provider: Arc::clone(&session.provider),
                admission: Arc::clone(&session.admission),
                agent: None,
                delegated: None,
                projection: Some(Caller::local_person(actor.clone()).in_workspace(&workspace_id)),
                pressed: None,
                own_shell: false,
            })
        }),
        ..provider.clone()
    };
    let program = Caller::local_person(actor)
        .in_workspace(&workspace_id)
        .in_new_execution();
    let asked = InvokeRequest {
        invocation: tilo_actions::InvocationId::new(),
        ..request.clone()
    };
    assert!(!matches!(
        person_run.invoke(&program, asked.clone()).poll_ready(),
        PendingPoll::Ready(Err(_))
    ));
    let stranger = Caller::local_person("someone else")
        .in_workspace(&workspace_id)
        .in_new_execution();
    assert!(matches!(
        person_run.invoke(&stranger, asked).poll_ready(),
        PendingPoll::Ready(Err(_))
    ));
    // The cancellation request changed the invocation: the waiter wakes on
    // it, well before the broker's one-second safety interval. The paused
    // clock reaches that interval only once nothing else can run, so the
    // timeout below fires only if the change did not wake the waiter.
    tokio::time::pause();
    assert_eq!(
        tokio::time::timeout(Duration::from_millis(500), change).await,
        Ok(Some(())),
        "a change wakes its waiter"
    );
}

/// In the parent, runs the test at path `test` again in a child process
/// whose profile environment is private, and returns `None`; in that child,
/// returns the profile to serve.
pub(crate) fn isolated_root(test: &str) -> Option<PathBuf> {
    isolated_root_with(test, &[])
}

/// [`isolated_root`], its child run with `envs` set: a test that makes one step take long.
fn isolated_root_with(test: &str, envs: &[(&str, &str)]) -> Option<PathBuf> {
    let root = isolated_profile_with(test, envs)?;
    found_here();
    Some(root)
}

/// [`isolated_root`] with nobody founded: the child's profile, set up as the test sets it.
pub(crate) fn isolated_profile(test: &str) -> Option<PathBuf> {
    isolated_profile_with(test, &[])
}

/// [`isolated_profile`], its child run with `envs` set.
fn isolated_profile_with(test: &str, envs: &[(&str, &str)]) -> Option<PathBuf> {
    if let Some(root) = std::env::var_os(PROCESS_ROOT) {
        return Some(PathBuf::from(root));
    }
    let temp = tempfile::tempdir().unwrap();
    // Identity storage refuses symlinked paths, and a platform temp dir may
    // sit behind one (macOS `/var`).
    let root = std::fs::canonicalize(temp.path()).unwrap();
    // Both streams: libtest says why in stderr, and a `--exact` filter that names no test of the
    // binary in stdout (it exits 0 having run none).
    let mut command = isolated_command(test, &root);
    command.envs(envs.iter().copied());
    let output = command.output_locked().expect("the isolated child runs");
    let (stdout, stderr) = (
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    let status = output.status;
    assert!(
        status.success() && stdout.contains("test result: ok. 1 passed"),
        "the isolated child ran no test ({status}): {stdout}\n{stderr}"
    );
    None
}

/// This test binary running only `test`, as a process of its own whose home,
/// identity and profile are under `root`: the profile at `root/profile`,
/// which [`isolated_root`] answers there.
pub(crate) fn isolated_command(test: &str, root: &Path) -> std::process::Command {
    let environment = root.join("environment");
    let (config, data) = (environment.join("config"), environment.join("data"));
    std::fs::create_dir_all(&config).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    // The device this child serves relays through this machine's loopback
    // relay: no test reaches a relay, or a directory, out on the internet.
    let (relay, loopback) = test_server::loopback_relay();
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .env(relay, loopback)
        .args(["--exact", test, "--nocapture"])
        .env(PROCESS_ROOT, root.join("profile"))
        .env("HOME", environment.join("home"))
        .env("XDG_CONFIG_HOME", &config)
        .env("XDG_DATA_HOME", &data)
        .env("XDG_CACHE_HOME", environment.join("cache"))
        .env("XDG_STATE_HOME", environment.join("state"))
        .env("TILO_IDENTITY_ROOT", environment.join("identity"))
        .env(tilo_identity::provisioning::FILE_SECRETS_ENV, "1")
        .env_remove("TILO_SVC_COLLAB_FD")
        .env_remove("TILO_SVC_IDENTITY_FD");
    command
}

/// The home of the process [`isolated_command`] runs under `root`.
pub(crate) fn isolated_home(root: &Path) -> PathBuf {
    root.join("environment").join("home")
}

/// Provision only the receipt signer's host ownership in an isolated process.
/// The synthetic caller still uses its independently certified admission.
pub(crate) fn isolated_signing_identity(test: &str) -> Option<PathBuf> {
    isolated_root(test)
}

/// Found a person on this computer, whose root it has, as a computer is set up explicitly
/// before its daemon serves anyone, as a daemon of one account's does at its first start.
///
/// Founding signs as the device, which only the process that took its key does: this one takes
/// the computer's key for the founding, made here when the computer has none yet, and lets go of
/// it after, for the daemon the test starts to take.
pub(crate) fn found_here() {
    as_the_daemon(|| {
        super::found_account_person(
            &tilo_identity::provisioning::collaboration_identity_paths(),
            "",
            rustix::process::geteuid().as_raw(),
        )
        .unwrap()
    });
}

/// This computer's device key, taken as its daemon takes it at a first start: made here when the
/// computer has none yet. What signs as the device, or opens an account's identity, in a test
/// with no daemon running does it while this is held; a daemon the test starts takes the key
/// once this is dropped.
pub(crate) fn taking_the_device_key() -> tilo_device_identity::persist::DeviceKeyLock {
    tilo_identity::provisioning::device_key_taken_as_daemon(
        &tilo_identity::provisioning::collaboration_identity_paths(),
    )
    .unwrap()
}

/// `step`, run as this computer's daemon runs it: holding the device key
/// ([`taking_the_device_key`]), which it lets go of after.
pub(crate) fn as_the_daemon<T>(step: impl FnOnce() -> T) -> T {
    let _taken = taking_the_device_key();
    step()
}

/// An SDK app's collaboration manager once it has joined the broker.
fn connected_manager() -> ::collaboration::CollaborationManager {
    let mut manager = ::collaboration::CollaborationManager::new();
    let started = Instant::now();
    while manager.state() == ::collaboration::CollaborationState::Connecting
        && started.elapsed() < tilo_test_env::hang_bound()
    {
        let _ = manager.poll();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(manager.is_connected(), "{:?}", manager.state());
    manager
}

#[test]
#[allow(
    clippy::significant_drop_tightening,
    reason = "the session holds the profile and brokers for the whole scenario on purpose"
)]
fn sdk_apps_join_the_daemon_and_publish_to_mcp() {
    // Helper role: an ordinary SDK app launched by the session publishes its
    // action directory and keeps its connection until it is killed.
    if std::env::var_os(APP_HELPER).is_some() {
        let mut manager = connected_manager();
        manager.publish_action_directory(::collaboration::local_app_id());
        loop {
            let _ = manager.poll();
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let Some(root) = isolated_root(PROCESS_TEST) else {
        return;
    };
    let session = Daemon::start_reporting(&root, &mut |_| {}).unwrap();
    // Just started on a new profile, with nothing written yet: the host acts as
    // the person this computer holds, in the workspace it founded for them.
    let identity = tilo_identity::store::identity_for_workspace(&session.workspace().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(session.actor(), identity.person_id());
    // The invocation journal lives in the profile.
    assert!(root.join(INVOCATION_JOURNAL).exists());
    assert!(
        Daemon::start_reporting(&root, &mut |_| {}).is_err(),
        "a second daemon must not serve a device one holds"
    );
    let executable = std::env::current_exe().unwrap();
    let mut children = Vec::new();
    for index in 0..2 {
        let log = std::fs::File::create(root.join(format!("helper-{index}.log"))).unwrap();
        let mut command = std::process::Command::new(&executable);
        command
            .args(["--exact", PROCESS_TEST, "--nocapture"])
            .env(APP_HELPER, "1")
            .stdin(Stdio::null())
            .stdout(Stdio::from(log.try_clone().unwrap()))
            .stderr(Stdio::from(log));
        children.push(session.launch("dev.tilo.same", command).unwrap());
    }
    let deadline = tilo_test_env::hang_deadline();
    let roots = loop {
        let roots = session
            .broker
            .app_action_broker()
            .unwrap()
            .state()
            .action_directory_root_page(None, 8)
            .roots;
        if roots.len() == 2 || Instant::now() >= deadline {
            break roots;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    for child in &mut children {
        let _ = child.kill();
        let _ = child.wait();
    }
    let logs = (0..2)
        .map(|index| std::fs::read_to_string(root.join(format!("helper-{index}.log"))))
        .collect::<Result<Vec<_>, _>>()
        .unwrap()
        .join("\n");
    assert_eq!(roots.len(), 2, "both apps publish: {logs}");
    assert!(roots.iter().all(|root| root.app_id == "dev.tilo.same"));
    assert_ne!(roots[0].peer_id, roots[1].peer_id);
    let founded = session.workspace().expect("the workspace");
    drop(session);
    // The profile is released and served again with the same workspace.
    let reopened = Daemon::start_reporting(&root, &mut |_| {}).unwrap();
    assert_eq!(reopened.workspace().expect("the workspace"), founded);
}

const WRITER_TEST: &str = "device::services::tests::an_sdk_apps_sealed_write_in_the_runtimes_own_workspace_is_durable_across_restart";
const WRITER_HELPER: &str = "TILO_DAEMON_WRITER_HELPER";
const WRITER_APP: &str = "dev.tilo.writer";
const WRITER_KIND: &str = "dev.tilo.writer.note";
const WRITER_RECORD: &str = "0b7d9a3e-5c1f-4a8e-9d2b-7f6e5a4c3b21";
/// The writer's surface, in the canonical form a package ships it: the note it keeps, whose text
/// its plain edits write.
const WRITER_SURFACE: &str = r#"{"resources":[{"fields":[{"path":"text","stored":"value","type":"text"}],"kind":"dev.tilo.writer.note","label":"Note","verbs":[{"id":"type","kind":"undoable","params":[]}],"version":1}]}"#;
const WRITTEN: &str = "written by an SDK app";

/// The text of the writer's note as the store of the workspace host this session
/// runs keeps it in the profile's own workspace. `Err` says where the read stops,
/// so a write that never arrives is explained.
fn written(session: &Daemon) -> Result<Option<String>, String> {
    use automerge::ReadDoc as _;
    let workspace = WorkspaceId::parse(&session.workspace().map_err(|error| error.to_string())?)
        .ok_or_else(|| "the session names no workspace".to_owned())?;
    let record = collab_types::document::DocumentId::for_file_document(
        uuid::Uuid::parse_str(WRITER_RECORD).map_err(|error| error.to_string())?,
    );
    let store = session.workspaces.service().workspaces();
    let Some(bytes) = store.stored_record(&workspace.to_string(), WRITER_APP, record.as_str())?
    else {
        return Err("the workspace's store holds nothing of the record".to_owned());
    };
    let doc = automerge::AutoCommit::load(&bytes).map_err(|error| error.to_string())?;
    Ok(doc
        .get(automerge::ROOT, "text")
        .ok()
        .flatten()
        .and_then(|(value, _)| value.into_string().ok()))
}

/// Wait until `manager`'s primary route is joined, failing the moment it
/// cannot be: a manager that went offline, or whose route the workspace
/// refused, never connects, so its reason is the failure rather than the hang
/// bound. One still joining says what holds it up.
pub(crate) fn wait_until_joined(manager: &mut ::collaboration::CollaborationManager) {
    let started = Instant::now();
    loop {
        let _ = manager.poll();
        if manager.is_connected() {
            return;
        }
        if let Some(refusal) = manager.join_refusal() {
            panic!("the app's route was refused: {refusal}");
        }
        if let ::collaboration::CollaborationState::Offline(reason) = manager.state() {
            panic!("the app never joined: {reason}");
        }
        assert!(
            started.elapsed() < tilo_test_env::hang_bound(),
            "the app never joined: {:?}, held by {:?}",
            manager.state(),
            manager.join_hold()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Wait until the app has taken in its record's first read: an app publishes onto its record only
/// over the history it holds, so a write before then is refused as unavailable.
fn wait_until_read(manager: &mut ::collaboration::CollaborationManager) {
    let started = Instant::now();
    loop {
        let _ = manager.poll();
        let route = manager
            .primary_route()
            .map(|accepted| accepted.route().clone());
        if route.is_some_and(|route| manager.document_route_ready(Some(&route))) {
            return;
        }
        if let ::collaboration::CollaborationState::Offline(reason) = manager.state() {
            panic!("the app went offline before its record was read: {reason}");
        }
        assert!(
            started.elapsed() < tilo_test_env::hang_bound(),
            "the app's record was never read: {:?}",
            manager.state()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Stay in the helper until the test that started it stops it, failing the
/// moment the SDK stops publishing the write that was queued: a manager that
/// went offline keeps nothing more, so its reason is the failure rather than
/// the test waiting out its bound on a write that will never come.
fn watch_for_stop(manager: &mut ::collaboration::CollaborationManager) -> ! {
    loop {
        let _ = manager.poll();
        if let Some(::collaboration::CollaborationState::Offline(reason)) =
            manager.take_state_change()
        {
            panic!("the app stopped publishing its write: {reason}");
        }
        if let Some(refused) = manager.refused_change() {
            panic!("the workspace refused the app's write: {refused}");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// How much sooner than the test that started it a helper child gives up: the
/// child's reason is written to the test's log while the test still waits, so
/// a failure reports what the helper waited on instead of the test's own bound.
const HELPER_LEAD: u64 = 10;

/// The hang bound a helper child is started with, in seconds.
pub(crate) fn helper_hang_bound() -> String {
    tilo_test_env::hang_bound()
        .as_secs()
        .saturating_sub(HELPER_LEAD)
        .max(1)
        .to_string()
}

#[cfg(any(debug_assertions, feature = "dev-overrides"))]
#[test]
#[allow(
    clippy::significant_drop_tightening,
    reason = "the session holds the profile and brokers for the whole scenario on purpose"
)]
fn an_sdk_apps_sealed_write_in_the_runtimes_own_workspace_is_durable_across_restart() {
    // Helper role: an ordinary SDK app joins one record of the runtime's
    // workspace and writes it once; the device's store seals and keeps it.
    if std::env::var_os(WRITER_HELPER).is_some() {
        use automerge::transaction::Transactable as _;
        // The app runs with its package's surface, which its writes name.
        collab_types::app_surface::register_package(WRITER_APP, WRITER_SURFACE.as_bytes());
        let checkout = collab_types::document::DocumentCheckout::new(
            collab_types::document::DocumentId::for_file_document(
                uuid::Uuid::parse_str(WRITER_RECORD).unwrap(),
            ),
            collab_types::document::ResourceType::new(WRITER_KIND),
        );
        let mut manager = ::collaboration::CollaborationManager::for_resource(&checkout);
        wait_until_joined(&mut manager);
        wait_until_read(&mut manager);
        let mut doc = automerge::AutoCommit::new();
        doc.put(automerge::ROOT, "text", WRITTEN).unwrap();
        // The app's own edit of the note's content, as a window's typing is: no invocation was
        // delivered for it, so the change is the app's, under the grant installing it gave it.
        let app = tilo_actions::Acting::by_app(WRITER_APP).in_app(WRITER_APP);
        let stamp = tilo_resource_store::Stamp {
            verb: tilo_resource_store::Stamp::TYPE_VERB.to_owned(),
            invoker: tilo_resource_store::Stamp::by(&app.by),
            ..Default::default()
        };
        doc.commit_with(
            automerge::transaction::CommitOptions::default().with_message(stamp.message()),
        );
        assert!(
            manager.send(::collaboration::CollabRequest::document_snapshot(
                doc.save()
            ))
        );
        watch_for_stop(&mut manager);
    }
    let Some(root) = isolated_root(WRITER_TEST) else {
        return;
    };
    // The writer is an app this device installed, whose package's surface declares its note.
    collab_types::app_surface::register_package(WRITER_APP, WRITER_SURFACE.as_bytes());
    let session = Daemon::start_in_dev_mode(&root, &mut |_| {}).unwrap();
    // Installing it gave it its own records: what its own write is decided by.
    let workspace = session
        .workspace()
        .expect("the person's workspace is founded for their apps");
    tilo_rt::app()
        .handle()
        .block_on(tilo_workspace_service::workspaces::fixtures::install_app(
            session.workspaces.copies(),
            &workspace,
            WRITER_APP,
        ))
        .expect("the person installs the writer");
    let log = std::fs::File::create(root.join("writer.log")).unwrap();
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", WRITER_TEST, "--nocapture"])
        .env(WRITER_HELPER, "1")
        .env(tilo_test_env::hang::HANG_BOUND_ENV, helper_hang_bound())
        .stdin(Stdio::null())
        .stdout(Stdio::from(log.try_clone().unwrap()))
        .stderr(Stdio::from(log));
    let mut child = session.launch(WRITER_APP, command).unwrap();
    let deadline = tilo_test_env::hang_deadline();
    let mut stopped = "the provider keeps no body of the record".to_owned();
    let stored = loop {
        match written(&session) {
            Ok(Some(stored)) => break Some(stored),
            Ok(None) => stopped = format!("{WRITER_APP} keeps {WRITER_RECORD} without the write"),
            Err(reason) => stopped = reason,
        }
        // A writer that stopped writes nothing more: what it said, a refusal among it, is why.
        if let Ok(Some(status)) = child.try_wait() {
            let said = std::fs::read_to_string(root.join("writer.log")).unwrap_or_default();
            stopped = format!("the writer stopped ({status}) before its write was kept: {said}");
            break None;
        }
        if Instant::now() >= deadline {
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let _ = child.kill();
    let _ = child.wait();
    let logs = std::fs::read_to_string(root.join("writer.log")).unwrap_or_default();
    assert_eq!(
        stored.as_deref(),
        Some(WRITTEN),
        "the sealed write reaches the workspace's provider, which reports {stopped}: {logs}"
    );
    drop(session);
    // Served again, the profile's workspace host still keeps the write.
    let reopened = Daemon::start_in_dev_mode(&root, &mut |_| {}).unwrap();
    let again = written(&reopened);
    assert_eq!(
        again.as_ref().ok().and_then(|stored| stored.as_deref()),
        Some(WRITTEN),
        "the workspace provider serves the write again: {again:?}"
    );
}

const OFFLOAD_TEST: &str = "device::services::tests::the_session_hands_its_workspace_service_a_route_that_asks_the_workspaces_devices";

#[test]
fn the_session_hands_its_workspace_service_a_route_that_asks_the_workspaces_devices() {
    let Some(root) = isolated_root(OFFLOAD_TEST) else {
        return;
    };
    // A job no other device of the workspace is there to take.
    let request = |workspace: &str| tilo_actions::offload::OffloadRequest {
        workspace: workspace.to_owned(),
        app_id: "so.tilo.photos".into(),
        address: tilo_actions::ActionAddress::new("photos.library:main", "make-thumbnails"),
        offload: tilo_actions::Offload {
            gpu: false,
            cpu_time_ms: 120_000,
            memory_bytes: 1024 * 1024 * 1024,
            output_bytes: 16 * 1024 * 1024,
        },
        inputs: Vec::new(),
    };
    let invocation = || {
        invoke_action(
            "photos.library",
            "photos.library:main",
            "make-thumbnails",
            tilo_actions::remote::InvokeArgument::default(),
        )
    };
    let run_here = |route: &Arc<dyn tilo_actions::offload::ActionOffload>, workspace: &str| {
        let answer = tilo_rt::app()
            .handle()
            .block_on(route.offload_invocation(request(workspace), invocation()));
        let tilo_actions::offload::Offloaded::RunHere { reason } = answer else {
            panic!("nothing here can run elsewhere: {answer:?}");
        };
        reason
    };

    // The broker holds the route: it asks the workspace's other devices and,
    // with none of them answering, runs the job here and says so.
    let session = Daemon::start_reporting(&root, &mut |_| {}).unwrap();
    let state = Arc::clone(session.broker.app_action_broker().unwrap().state());
    let route = state
        .action_offload()
        .expect("the session asks its workspaces' devices")
        .clone();
    let session_workspace = session.workspace().unwrap();
    // The broker asks the workspace's other devices to take the turn, and with
    // none of them there runs it here.
    assert_eq!(
        run_here(&route, &session_workspace),
        "no other device of the workspace is reachable"
    );
    drop(route);
    drop(state);
    drop(session);

    // Turned off, nothing is routed at all.
    let mut env = tilo_test_env::ScopedEnv::new();
    env.set(crate::offload::OFFLOAD_ENV, "off");
    let session = Daemon::start_reporting(&root, &mut |_| {}).unwrap();
    let state = Arc::clone(session.broker.app_action_broker().unwrap().state());
    assert!(state.action_offload().is_none(), "offload is off: no route");
    drop(state);
    drop(session);
}

fn app_grant(workspace: &str, person: &str) -> tilo_action_policy::Grant {
    tilo_action_policy::Grant::new(
        "caller-opens-target",
        tilo_action_policy::Grantee::person(person),
        tilo_action_policy::TreePath::workspace(workspace)
            .app("so.tilo.target-app")
            .any(tilo_action_policy::Level::Kind)
            .resource("target.document")
            .action("open"),
        tilo_action_types::KindSet::ALL,
        tilo_action_policy::Answer::Allow,
        tilo_action_policy::Grantee::person(person),
    )
}

/// Whether `workspace`'s member list, as `workspaces` holds it, has the grant `id`.
fn granted(workspaces: &ServiceWorkspaces, workspace: WorkspaceId, id: &str) -> bool {
    workspaces.workspace(workspace).is_some_and(|held| {
        held.policy
            .grants
            .iter()
            .any(|grant| grant.id.as_str() == id)
    })
}

/// A grant is a change to the workspace's member list, in force once the list holds it, and
/// this device takes one back the same way when it is spent.
#[test]
#[allow(
    clippy::significant_drop_tightening,
    reason = "the workspaces and their service stay up until the test ends"
)]
fn a_grant_is_a_change_to_the_member_list() {
    let placed = WorkspaceId::new();
    let (workspaces, _directory) = tilo_rt::app()
        .block_on(ServiceWorkspaces::test_hosting(placed))
        .unwrap();
    let person = hex::encode(workspaces.device_cert().user_public_key);
    let grants = MemberListGrants {
        workspaces: Arc::clone(&workspaces),
    };
    let workspace = placed.to_string();
    let grant = app_grant(&workspace, &person);
    let id = grant.id.as_str().to_owned();
    tilo_rt::app()
        .block_on(workspaces.copies().commit_own_change(
            &workspace,
            tilo_peer_state::workspace_membership::WorkspaceMembershipCommand::Member {
                change: tilo_action_policy::Change::Grant(grant),
            },
            None,
        ))
        .expect("the runtime runs the change")
        .expect("the owner's grant is committed");
    assert!(
        granted(&workspaces, placed, &id),
        "the grant is in the member list once it is committed"
    );

    assert!(
        grants.spend(&workspace, &id),
        "the first call to spend the grant spends it"
    );
    let deadline = tilo_test_env::hang_deadline();
    while granted(&workspaces, placed, &id) {
        assert!(Instant::now() < deadline, "the grant was never taken back");
        std::thread::sleep(Duration::from_millis(20));
    }
}

tilo_test_env::scenario! {
    fn the_daemons_certificates_hold_while_their_origin_lives;

    phase a_certificate_holds_where_the_member_list_admits_its_device;
    {
        use tilo_app_host::certificate_authority::CertificateAuthority as _;
        let placed = WorkspaceId::new();
        #[allow(
            clippy::significant_drop_tightening,
            reason = "the certificates read the workspaces through a weak reference while they are up"
        )]
        let (workspaces, _directory) = tilo_rt::app()
            .block_on(ServiceWorkspaces::test_hosting(placed))
            .unwrap();
        let origin = tilo_app_host::policy_clock::OwnerPolicyClock::new()
            .unwrap()
            .new_origin();
        let certificates = Certificates {
            policy_time: origin.capture().unwrap(),
            workspaces: Arc::downgrade(&workspaces),
        };
        let workspace = uuid::Uuid::parse_str(&placed.to_string()).unwrap();
        let cert = workspaces.device_cert();
        assert_eq!(certificates.authorize(workspace, &cert), Ok(()));
        assert!(
            certificates
                .authorize(uuid::Uuid::from_u128(8), &cert)
                .is_err(),
            "a workspace this device does not hold admits nobody here"
        );
        // The same device, confined by its person's root to another of their workspaces (a
        // workspace's VM): this workspace refuses it before its member list is asked, though the
        // list names its key.
        let mut confined = cert.clone();
        confined.capabilities = DeviceCapabilities::workspace_device(
            *uuid::Uuid::from_u128(8).as_bytes(),
        );
        assert_eq!(
            certificates.authorize(workspace, &confined),
            Err("this device reaches another workspace alone".to_owned())
        );
        assert!(certificates.authorize_join(workspace, &confined).is_err());
        let mut at_home = cert.clone();
        at_home.capabilities =
            DeviceCapabilities::workspace_device(*workspace.as_bytes());
        assert_eq!(
            certificates.authorize(workspace, &at_home),
            Ok(()),
            "its own workspace admits it"
        );
        let mut stranger = cert;
        stranger.device_public_key = [3; 32];
        assert!(
            certificates.authorize(workspace, &stranger).is_err(),
            "a device the member list does not name is not admitted"
        );
        drop(certificates);
    }

    phase runtime_original_policy_time_cannot_survive_origin_retirement;
    {
        use tilo_app_host::certificate_authority::CertificateAuthority as _;
        let origin = Arc::new(
            tilo_app_host::policy_clock::OwnerPolicyClock::new()
                .unwrap()
                .new_origin(),
        );
        let certificates = Certificates {
            policy_time: origin.capture().unwrap(),
            workspaces: std::sync::Weak::new(),
        };
        let retained = certificates.policy_time().unwrap().unwrap();
        origin.invalidate();
        assert!(certificates.policy_time().is_err());
        drop(certificates);
        assert!(retained.now_ns().is_err());
        let replacement = tilo_app_host::policy_clock::OwnerPolicyClock::new()
            .unwrap()
            .new_origin();
        assert!(!retained.same_origin(&replacement.capture().unwrap()));
        assert!(
            retained.now_ns().is_err(),
            "a new runtime clock cannot revive the original ownership"
        );
    }
}

/// A computer that logged in with a code holds no root: the certificate its login filed is what its
/// apps sign as, made this computer's identity as it logs in, and what its daemon serves as.
#[test]
fn a_logins_device_is_what_this_computers_apps_sign_as() {
    let dir = tempfile::tempdir().unwrap();
    let dir = std::fs::canonicalize(dir.path()).unwrap();
    let mut env = tilo_test_env::ScopedEnv::new();
    env.set("XDG_STATE_HOME", dir.join("state"))
        .set("XDG_CONFIG_HOME", dir.join("config"))
        .set("XDG_DATA_HOME", dir.join("data"))
        .set("TILO_IDENTITY_ROOT", dir.join("identity"))
        .set(tilo_identity::provisioning::FILE_SECRETS_ENV, "1");
    let root = SigningKey::from_bytes(&[41; 32]);
    let key = SigningKey::from_bytes(&[42; 32]);
    let now = tilo_clock::unix_now_ns();
    let cert = member_cert_with(
        &root,
        &key,
        "Ada's laptop",
        now.saturating_sub(60_000_000_000),
        Some(now.saturating_add(3_600_000_000_000)),
    );
    let place = tilo_device_identity::login::Place::here(tilo_api::calls::device_keys()).unwrap();
    tilo_device_identity::persist::adopt_device_key(place.keys(), &key.to_bytes()).unwrap();
    // No daemon runs here: this process holds the key it adopted, as the daemon does.
    let _daemon_key = taking_the_device_key();
    tilo_device_identity::login::file_certificate(&place, &cert).unwrap();
    assert!(
        tilo_identity::trusted_device::current("").is_err(),
        "nothing signs before the login makes the certificate this computer's identity"
    );
    tilo_api::daemon::enter::adopt(&place, &cert).unwrap();
    // The person's devices record lists this device, as the daemon reads it from their workspace
    // once it holds it: a device signs only where that record holds it.
    let (person, device) = (cert.user_public_key, cert.device_public_key);
    super::devices_trust().reading(move || {
        Some(tilo_identity::sources::DevicesSeen::of_host(
            person,
            [device],
            [],
        ))
    });

    let identity = Identity::here(&dir, place.clone()).unwrap();
    assert_eq!(identity.cert, cert);
    let (signer, signed_for) = tilo_identity::trusted_device::current("").unwrap();
    assert_eq!(signed_for, cert, "apps sign as the login's device");
    assert_eq!(signer.verifying_key(), key.verifying_key());
    // A second start finds it enrolled and changes nothing.
    assert_eq!(Identity::here(&dir, place).unwrap().cert, cert);
}

/// A device reached through a forward to a fixed UDP port (a local VM's host forward) binds the
/// port its `tilo.port` credential names, or, without one, the one `TILO_DEVICE_PORT` names; with
/// neither, iroh picks the port as on every other device.
#[test]
fn a_configured_port_is_the_one_the_endpoint_binds() {
    let free = || {
        std::net::UdpSocket::bind("0.0.0.0:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    };
    let (handed, named) = (free(), free());
    let credentials = tempfile::tempdir().unwrap();
    assert_eq!(port_from(Some(credentials.path()), None).unwrap(), None);
    assert_eq!(
        port_from(Some(credentials.path()), Some(named.to_string())).unwrap(),
        Some(named),
        "the environment names the port where no credential is handed"
    );
    std::fs::write(
        credentials.path().join(PORT_CREDENTIAL),
        format!("{handed}\n"),
    )
    .unwrap();
    let port = port_from(Some(credentials.path()), Some(named.to_string())).unwrap();
    assert_eq!(port, Some(handed), "the handed credential names the port");
    assert!(
        port_from(None, Some("seventy".into())).is_err(),
        "a port that is no number is refused, not ignored"
    );

    let key = SigningKey::from_bytes(&[0x37; 32]);
    let endpoint = listen_endpoint(&key, port, None, None).unwrap();
    let bound: Vec<_> = endpoint
        .bound_sockets()
        .into_iter()
        .filter(std::net::SocketAddr::is_ipv4)
        .collect();
    close_endpoint_now(endpoint).wait();
    assert_eq!(
        bound
            .iter()
            .map(std::net::SocketAddr::port)
            .collect::<Vec<_>>(),
        vec![handed],
        "the endpoint binds the configured port: {bound:?}"
    );

    // Port 0 names no port: the endpoint binds one of the machine's choosing and says which, so
    // two test daemons on one node never wait on one port, and each is read back from the socket
    // it bound. The default a member binds where nothing is configured stays 7703.
    let picked = listen_endpoint(&key, Some(0), None, None).unwrap();
    let bound: Vec<_> = picked
        .bound_sockets()
        .into_iter()
        .filter(std::net::SocketAddr::is_ipv4)
        .collect();
    close_endpoint_now(picked).wait();
    assert_eq!(bound.len(), 1, "the endpoint bound one address: {bound:?}");
    assert_ne!(
        bound[0].port(),
        0,
        "the endpoint names the port the machine gave it: {bound:?}"
    );
    assert_eq!(
        port_from(None, Some("0".into())).unwrap(),
        Some(0),
        "the configuration names port 0 as a port the device chooses"
    );
}

/// The endpoint closes on a runtime of its own, so the apps' one thread being held does not keep
/// its port: a part that starts next in this process binds it as soon as the close returns.
#[test]
fn an_endpoint_closed_while_the_app_runtime_is_busy_frees_its_port_at_once() {
    let port = std::net::UdpSocket::bind("0.0.0.0:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let key = SigningKey::from_bytes(&[0x39; 32]);
    let endpoint = listen_endpoint(&key, Some(port), None, None).unwrap();
    // A step on the apps' one thread that returns only when this test lets it go: everything
    // else that runtime drives waits until then, as a program's long work holds it.
    let (entered, running) = std::sync::mpsc::channel();
    let (release, blocked) = std::sync::mpsc::channel::<()>();
    let busy = tilo_rt::app().spawn(async move {
        let _ = entered.send(());
        let _ = blocked.recv();
    });
    running
        .recv_timeout(Duration::from_secs(10))
        .expect("the app runtime runs the step that holds it");
    let (closed, closing) = std::sync::mpsc::channel();
    let ending = std::thread::spawn(move || {
        close_endpoint_now(endpoint).wait();
        let _ = closed.send(());
    });
    let at_once = closing.recv_timeout(Duration::from_secs(5));
    // The apps' runtime is let go whatever the close did, so a close that waited on it ends too.
    let _ = release.send(());
    let _ = tilo_rt::app().block_on(busy);
    ending.join().expect("the closing thread finished");
    assert!(
        at_once.is_ok(),
        "the endpoint's close waited on the app runtime's one thread"
    );
    let free = until_free(port, Duration::from_secs(5));
    assert!(
        matches!(free, Ok(took) if took < Duration::from_millis(100)),
        "the port the endpoint closed was not free at once: {free:?}"
    );
}

/// How long it takes for `port` to bind again, looking every 10 ms for up to `within`.
fn until_free(port: u16, within: Duration) -> Result<Duration, (Duration, std::io::Error)> {
    let started = Instant::now();
    loop {
        match std::net::UdpSocket::bind(("0.0.0.0", port)) {
            Ok(socket) => {
                let took = started.elapsed();
                drop(socket);
                return Ok(took);
            }
            Err(_) if started.elapsed() < within => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => return Err((started.elapsed(), error)),
        }
    }
}

const SHELL_TEST: &str = "device::services::tests::the_shell_the_daemon_starts_reaches_its_workspaces_and_no_other_process_of_the_account_does";
/// The role a child of [`SHELL_TEST`] plays: `shell`, started by the daemon as the shell, or
/// `other:<socket>`, any other process of the account, which dials the dispatch's socket itself.
const SHELL_HELPER: &str = "TILO_DAEMON_SHELL_HELPER";
/// Where the shell the daemon starts asks for its link: the daemon's own socket.
const SHELL_NATIVE: &str = "TILO_TEST_SHELL_NATIVE";

/// The daemon's dispatch as `shell` asks it `call`, failing on any refusal.
#[cfg(unix)]
async fn shell_asks(
    shell: &runtime_collab::ShellClient,
    call: runtime_collab::wire::shell::ShellCall,
) -> runtime_collab::wire::shell::ShellReply {
    shell
        .call(call)
        .await
        .unwrap_or_else(|error| panic!("the daemon answers its shell: {error:?}"))
}

/// A read of `app`'s `resource` of `workspace`, whole.
#[cfg(unix)]
fn resource_read(
    workspace: &str,
    app: &str,
    resource: &str,
) -> tilo_actions::remote::ResourceReadRequest {
    tilo_actions::remote::ResourceReadRequest {
        workspace: workspace.to_owned(),
        app: app.to_owned(),
        record: resource.to_owned(),
        joined: false,
        after: None,
        wait_ms: None,
        answer: tilo_actions::remote::ReadAnswer::Document,
    }
}

/// `app`'s `resource` of `workspace` as the shell reads it through the dispatch, whole: `None`
/// while the workspace has none of it.
#[cfg(unix)]
async fn shell_reads(
    shell: &runtime_collab::ShellClient,
    workspace: &str,
    app: &str,
    resource: &str,
) -> Option<Vec<u8>> {
    let message = tilo_actions::remote::RemoteActionMessage::ResourceRead {
        correlation: 0,
        on_behalf_of: None,
        read: resource_read(workspace, app, resource),
    };
    let tilo_actions::remote::RemoteActionMessage::ResourceReading {
        result: Ok(readings),
        ..
    } = shell
        .act(None, message)
        .await
        .unwrap_or_else(|error| panic!("the daemon answers its shell: {error:?}"))
    else {
        panic!("the daemon answers the shell's read with its readings");
    };
    let readings: serde_json::Value = serde_json::from_str(&readings).unwrap();
    let document = readings["records"][0]["document"].as_str()?;
    Some(hex::decode(document).unwrap())
}

#[cfg(unix)]
#[cfg(any(debug_assertions, feature = "dev-overrides"))]
#[test]
#[allow(
    clippy::significant_drop_tightening,
    clippy::too_many_lines,
    reason = "the daemon serves its profile for the whole scenario, read as one walk"
)]
fn the_shell_the_daemon_starts_reaches_its_workspaces_and_no_other_process_of_the_account_does() {
    use automerge::ReadDoc as _;
    use runtime_collab::wire::shell::{ShellCall, ShellReply};
    use tilo_desktop_model::ownership::{DESKTOP_APP, DESKTOP_DOCUMENT, DESKTOP_KIND};
    use tilo_peer_state::workspace_documents::DocumentPort as _;
    use tilo_workspace_service::device_documents::ServiceDocuments;
    let runtime = || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    };
    if let Some(role) = std::env::var_os(SHELL_HELPER) {
        let role = role.into_string().unwrap();
        runtime().block_on(shell_helper(&role));
        return;
    }
    let Some(root) = isolated_root(SHELL_TEST) else {
        return;
    };
    let session = std::sync::Arc::new(Daemon::start_in_dev_mode(&root, &mut |_| {}).unwrap());
    let socket = session.broker.app_socket().to_path_buf();
    let workspace = session.workspace().unwrap();
    // The shell the daemon starts asks for its link on the daemon's own socket. This daemon
    // serves its services alone, so its endpoint is made here, admitting the seat and answering
    // `shells#link` from the daemon that made the token.
    let native_socket = root.join("native.sock");
    let listener = tilo_files::native::private::bind_socket(&native_socket).unwrap();
    let keys = tilo_device_identity::IdentityPaths::under(root.join("identity"));
    let (key, _) = tilo_device_identity::persist::load_or_create_device_key(&keys).unwrap();
    let native = std::sync::Arc::new(crate::daemon::Native::new(
        crate::device::unclaimed::DeviceOnly::new(
            key,
            tilo_device_identity::login::Place::at(root.join("login"), keys),
        ),
        crate::seats::peer_of,
        tilo_api::daemon::admission::here(crate::seats::own_account),
    ));
    native
        .seats
        .serve(std::sync::Arc::new(ShellsOf(std::sync::Arc::clone(
            &session,
        ))));
    {
        let native = std::sync::Arc::clone(&native);
        std::thread::spawn(move || native.accept(&listener));
    }
    let link = session.shell_link().unwrap();
    runtime().block_on(async {
        link.set_nonblocking(true).unwrap();
        let link = tokio::net::UnixStream::from_std(link).unwrap();
        let (shell, _) = runtime_collab::ShellClient::open(link, tilo_action_calls::serve);
        // The person's workspaces, as the device holds them and as their standing reads.
        let ShellReply::Workspaces(held) = shell_asks(&shell, ShellCall::Workspaces).await else {
            panic!("the daemon lists the workspaces it holds");
        };
        assert!(
            held.contains(&workspace),
            "{workspace} is held here: {held:?}"
        );
        let listed = shell
            .standing()
            .snapshot(runtime_collab::wire::shell::LIST)
            .await
            .unwrap();
        let listed: Vec<runtime_collab::wire::shell::Listed> =
            serde_json::from_str(&listed.reading.expect("the workspace list reads")).unwrap();
        assert!(
            listed
                .iter()
                .any(|entry| entry.id == workspace && entry.own),
            "the person's own workspace, held here, stands in the list: {listed:?}"
        );
        // A write the shell sends: the daemon writes it into the workspace's store as the device,
        // on the founding every copy of the record derives.
        let person = tilo_actions::Acting::person(tilo_actions::PersonId::from_root(
            session.workspaces.device_cert().user_public_key,
        ));
        let mut layout =
            tilo_desktop_model::record::founded(&workspace).expect("the layout founds");
        automerge::transaction::Transactable::put(&mut layout, automerge::ROOT, "front", "shell")
            .unwrap();
        layout.commit_with(
            automerge::transaction::CommitOptions::default()
                .with_message(tilo_actions::ActionContext::whole_edit_by(&person, &layout)),
        );
        tilo_test_env::within("the daemon takes the shell's write", async {
            loop {
                let reply = shell_asks(
                    &shell,
                    ShellCall::Write {
                        workspace: workspace.clone(),
                        app: DESKTOP_APP.to_owned(),
                        kind: Some(DESKTOP_KIND.to_owned()),
                        record: DESKTOP_DOCUMENT.to_owned(),
                        changes: layout.save(),
                    },
                )
                .await;
                match reply {
                    ShellReply::Written(Ok(())) => return,
                    ShellReply::Written(Err(refusal)) if refusal.contains("Waiting") => {
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                    other => panic!("the daemon takes the shell's write: {other:?}"),
                }
            }
        })
        .await;
        assert!(
            ServiceDocuments::of(session.workspaces.copies().clone()).holds(
                &workspace,
                DESKTOP_APP,
                DESKTOP_DOCUMENT
            ),
            "the shell's write is the device's own, kept in the workspace's store"
        );
        let bytes = shell_reads(&shell, &workspace, DESKTOP_APP, DESKTOP_DOCUMENT)
            .await
            .expect("the shell reads back the layout it wrote");
        let read = automerge::AutoCommit::load(&bytes).unwrap();
        assert_eq!(
            read.get(automerge::ROOT, "front")
                .unwrap()
                .and_then(|(value, _)| value.into_string().ok())
                .as_deref(),
            Some("shell")
        );
        // The workspace's invocations — the calls that wait for its person — and another app's
        // record are read on the shell's one link: both answer, so no one read holds the link
        // while it waits.
        let ask = |app: &str| {
            let frame = tilo_actions::remote::RemoteActionFrame::new(
                tilo_actions::remote::RemoteActionMessage::ResourceRead {
                    correlation: 0,
                    on_behalf_of: None,
                    read: tilo_actions::remote::ResourceReadRequest {
                        workspace: workspace.clone(),
                        app: app.to_owned(),
                        record: String::new(),
                        joined: false,
                        after: None,
                        wait_ms: None,
                        answer: tilo_actions::remote::ReadAnswer::Reading,
                    },
                },
            );
            frame.message
        };
        let (invocations, layout) = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(
                shell.act(
                    None,
                    ask(tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER)
                ),
                shell.act(None, ask(DESKTOP_APP)),
            )
        })
        .await
        .expect("the daemon answers both of the shell's reads: one holds nothing of the other");
        for (app, reply) in [("invocations", invocations), (DESKTOP_APP, layout)] {
            let Ok(tilo_actions::remote::RemoteActionMessage::ResourceReading { result, .. }) =
                reply
            else {
                panic!("the daemon answers the shell's read of {app} with its readings");
            };
            assert!(result.is_ok(), "the shell reads {app}: {:?}", result.err());
        }
        // The resources of an app the shell runs itself, and the workspace's accounts.
        let counted = shell_asks(
            &shell,
            ShellCall::Resources {
                workspace: workspace.clone(),
                app: WRITER_APP.to_owned(),
                // `collab_types::store::wire::Command::Count`, as the shell sends it.
                command: json!({ "Count": { "kind": WRITER_KIND, "filters": [] } }).to_string(),
            },
        )
        .await;
        assert!(
            matches!(&counted, ShellReply::Resources(Ok(_))),
            "the daemon runs the shell's resource command: {counted:?}"
        );
        let ShellReply::Vault(released) = shell_asks(
            &shell,
            ShellCall::Vault(runtime_collab::wire::shell::VaultCall::Release {
                workspace: workspace.clone(),
                caller: Box::new(
                    tilo_actions::remote::Caller::authenticated([0; 32], [0; 32]).kept(),
                ),
                app: WRITER_APP.to_owned(),
                item: "vault.item:none".to_owned(),
            }),
        )
        .await
        else {
            panic!("the daemon answers the shell's vault ask");
        };
        assert!(
            released.is_err(),
            "an entry the workspace never had is released to no one: {released:?}"
        );
    });
    // Any other process of the account, which dials the dispatch itself, is refused; the shell
    // the daemon starts is admitted by the link it hands it.
    let other = std::process::Command::new(std::env::current_exe().unwrap());
    let native = root.join(tilo_machine::DAEMON_NATIVE);
    let mut other = shell_child(
        &root,
        &native,
        other,
        &format!("other:{}", socket.display()),
    );
    let status = other.0.spawn_locked().unwrap().wait().unwrap();
    assert!(
        status.success()
            && std::fs::read_to_string(&other.1)
                .unwrap()
                .contains("test result: ok. 1 passed"),
        "another process of the account is not the shell: {}",
        std::fs::read_to_string(&other.1).unwrap_or_default()
    );
    #[cfg(target_os = "linux")]
    {
        let shell = std::process::Command::new(std::env::current_exe().unwrap());
        let (command, log) = shell_child(&root, &native_socket, shell, "shell");
        let status = session.start_shell(command, None).unwrap().wait().unwrap();
        let logs = std::fs::read_to_string(&log).unwrap_or_default();
        assert!(
            status.success() && logs.contains("test result: ok. 1 passed"),
            "the shell the daemon starts reaches its workspaces: {logs}"
        );
    }
}

/// The secret that admits a shell's link is used once: the connection that names it is answered
/// as the person's shell, and a second connection naming the same secret is refused.
#[cfg(unix)]
#[cfg(any(debug_assertions, feature = "dev-overrides"))]
#[test]
fn a_shell_links_secret_admits_one_connection() {
    use runtime_collab::wire::shell::{SHELL_MAGIC, ShellCall, ShellReply};
    use tokio::io::AsyncWriteExt as _;
    const TEST: &str = "device::services::tests::a_shell_links_secret_admits_one_connection";
    let Some(root) = isolated_root(TEST) else {
        return;
    };
    let session = Daemon::start_in_dev_mode(&root, &mut |_| {}).unwrap();
    // The person's workspace, founded with their root as the daemon started.
    crate::RuntimeServices::workspace(&session).unwrap();
    let socket = session.broker.app_socket().to_path_buf();
    let secret = session
        .shell_links()
        .make(tilo_app_host::shell::ShellCaller {
            person: session.workspaces.device_cert().user_public_key,
        });
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        for used in 1_u8..=2 {
            let mut stream = tokio::net::UnixStream::connect(&socket).await.unwrap();
            stream.write_all(SHELL_MAGIC).await.unwrap();
            stream.write_all(&secret).await.unwrap();
            let (shell, _) = runtime_collab::ShellClient::open(stream, tilo_action_calls::serve);
            let answer = shell.call(ShellCall::Workspaces).await;
            match used {
                1 => assert!(
                    matches!(
                        &answer,
                        Ok(ShellReply::Workspaces(held)) if !held.is_empty()
                    ),
                    "the link's first connection is its shell: {answer:?}"
                ),
                _ => assert!(
                    answer.is_err(),
                    "a second connection naming the same secret is refused: {answer:?}"
                ),
            }
        }
    });
}

/// What a desktop keeps for its next session is one of the device's records: written with the
/// device's own action on the shell link the daemon handed it, kept by the daemon, and read back
/// by the desktop that follows, on a link of its own. Neither desktop serves the seat: a desktop
/// reads what it kept before it serves anything.
#[cfg(unix)]
#[cfg(any(debug_assertions, feature = "dev-overrides"))]
#[test]
fn the_desktop_keeps_what_its_next_session_opens_on_as_the_devices_records() {
    use runtime_collab::wire::shell::SHELL_MAGIC;
    use tilo_session_client::daemon_documents::DaemonShell;
    use tilo_session_client::device_records::DeviceRecords;
    use tokio::io::AsyncWriteExt as _;
    const TEST: &str = "device::services::tests::the_desktop_keeps_what_its_next_session_opens_on_as_the_devices_records";
    let Some(root) = isolated_root(TEST) else {
        return;
    };
    let session = Daemon::start_in_dev_mode(&root, &mut |_| {}).unwrap();
    let socket = session.broker.app_socket().to_path_buf();
    let person = session.workspaces.device_cert().user_public_key;
    let workspace = tilo_action_policy::roles::person_workspace_id(&person);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    // A desktop as the daemon starts one: on a shell link its secret admits.
    let desktop = || {
        let secret = session
            .shell_links()
            .make(tilo_app_host::shell::ShellCaller { person });
        let link = runtime.block_on(async {
            let mut stream = tokio::net::UnixStream::connect(&socket).await.unwrap();
            stream.write_all(SHELL_MAGIC).await.unwrap();
            stream.write_all(&secret).await.unwrap();
            runtime_collab::ShellClient::open(stream, tilo_action_calls::serve).0
        });
        DeviceRecords::on(
            DaemonShell::new(Ok(link), runtime.handle().clone()),
            tilo_session_client::device_records::Place::Own(workspace.clone()),
        )
    };

    let first = desktop();
    let shown = first.record("so.tilo.session-shown");
    assert_eq!(
        shown.read().unwrap(),
        None,
        "a device that kept nothing yet reads nothing"
    );
    shown.set(json!({ "active": "front" }));
    shown.set(json!({ "active": "moved" }));
    first
        .record("so.tilo.session-file-paste")
        .set_now(json!({ "version": 1 }))
        .expect("a receipt is kept before the paste goes on");
    assert!(
        first.flush(tilo_test_env::hang_bound()),
        "the daemon takes all the desktop's writes"
    );
    assert_eq!(
        session
            .workspaces
            .device_records()
            .expect("the daemon keeps the device's records")
            .get("so.tilo.session-shown"),
        Some(json!({ "active": "moved" })),
        "the daemon keeps the last of the desktop's writes, in the order it made them"
    );
    drop(first);

    let next = desktop();
    assert_eq!(
        next.record("so.tilo.session-shown").read().unwrap(),
        Some(json!({ "active": "moved" })),
        "the next session opens on what the last one kept"
    );
    assert_eq!(
        next.record("so.tilo.session-file-paste").read().unwrap(),
        Some(json!({ "version": 1 }))
    );

    // A record the session shows while it runs is followed: what another of the person's tools
    // writes there reaches it as it lands, and the session's own writes are not told back to it.
    let (hearing, heard) = std::sync::mpsc::channel();
    let wallpapers = next
        .record("so.tilo.session-wallpapers")
        .follow(move |value| {
            let _ = hearing.send(value);
        })
        .expect("the record is followed");
    wallpapers.set(json!({ "schema": 1, "this": "ours" }));
    assert!(
        next.flush(tilo_test_env::hang_bound()),
        "the daemon takes all the session's writes"
    );
    let elsewhere = desktop();
    elsewhere
        .record("so.tilo.session-wallpapers")
        .set_now(json!({ "schema": 1, "this": "Settings'" }))
        .expect("another tool writes the record");
    assert_eq!(
        heard
            .recv_timeout(std::time::Duration::from_secs(20))
            .expect("the change written elsewhere reaches the follower"),
        Some(json!({ "schema": 1, "this": "Settings'" })),
        "the follower hears the change written elsewhere, and not its own write first"
    );
    assert_eq!(
        wallpapers.read().unwrap(),
        Some(json!({ "schema": 1, "this": "Settings'" })),
        "a followed record reads as last heard"
    );
}

/// A device setting is synced before its write is answered, and while that sync takes long (a
/// disk under load) the daemon goes on answering every other call: the write waits beside the
/// broker, never on the thread that answers every shell and app.
#[cfg(unix)]
#[cfg(any(debug_assertions, feature = "dev-overrides"))]
#[test]
fn a_settings_slow_sync_holds_no_other_call_and_its_answer_waits_for_it() {
    use runtime_collab::wire::shell::SHELL_MAGIC;
    use tilo_session_client::daemon_documents::DaemonShell;
    use tilo_session_client::device_records::DeviceRecords;
    use tokio::io::AsyncWriteExt as _;
    const TEST: &str = "device::services::tests::a_settings_slow_sync_holds_no_other_call_and_its_answer_waits_for_it";
    let Some(root) = isolated_root(TEST) else {
        return;
    };
    let session = Daemon::start_in_dev_mode(&root, &mut |_| {}).unwrap();
    let socket = session.broker.app_socket().to_path_buf();
    let person = session.workspaces.device_cert().user_public_key;
    let workspace = tilo_action_policy::roles::person_workspace_id(&person);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let desktop = || {
        let secret = session
            .shell_links()
            .make(tilo_app_host::shell::ShellCaller { person });
        let link = runtime.block_on(async {
            let mut stream = tokio::net::UnixStream::connect(&socket).await.unwrap();
            stream.write_all(SHELL_MAGIC).await.unwrap();
            stream.write_all(&secret).await.unwrap();
            runtime_collab::ShellClient::open(stream, tilo_action_calls::serve).0
        });
        DeviceRecords::on(
            DaemonShell::new(Ok(link), runtime.handle().clone()),
            tilo_session_client::device_records::Place::Own(workspace.clone()),
        )
    };
    let other = desktop();
    other
        .record("so.tilo.session-shown")
        .set_now(json!({ "active": "front" }))
        .expect("a setting is kept while nothing holds the disk");

    // The disk holds the next setting's sync.
    let held = crate::device::records::held::hold();
    let writer = desktop();
    let (wrote, written) = std::sync::mpsc::channel();
    let writing = std::thread::spawn(move || {
        let _ = wrote.send(
            writer
                .record("so.tilo.session-file-paste")
                .set_now(json!({ "version": 2 })),
        );
    });
    let deadline = tilo_test_env::hang_deadline();
    while crate::device::records::held::waiting() == 0 {
        assert!(
            Instant::now() < deadline,
            "the write never reached the disk"
        );
        std::thread::sleep(Duration::from_millis(5));
    }

    // Another desktop's call is answered meanwhile.
    let (read, reading) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = read.send(other.record("so.tilo.session-shown").read());
    });
    let answered = reading
        .recv_timeout(Duration::from_secs(10))
        .expect("another call is answered while a setting's sync is held");
    assert_eq!(answered.unwrap(), Some(json!({ "active": "front" })));
    assert!(
        written.try_recv().is_err(),
        "the write was answered before its setting was synced"
    );

    // Once the disk syncs, the write is answered, and the setting is kept.
    drop(held);
    written
        .recv_timeout(Duration::from_secs(20))
        .expect("the write is answered once its setting is synced")
        .expect("the setting is kept");
    writing.join().unwrap();
    assert_eq!(
        session
            .workspaces
            .device_records()
            .expect("the daemon keeps the device's records")
            .get("so.tilo.session-file-paste"),
        Some(json!({ "version": 2 }))
    );
}

/// What a desktop says of its device (its screens, what it is, how its session stands) is kept in
/// the record of the person's devices by the device's daemon: the desktop runs the record's own
/// action on the shell link the daemon handed it, and reads the fact back from the record, where
/// the person's other devices see it.
#[cfg(unix)]
#[cfg(any(debug_assertions, feature = "dev-overrides"))]
#[test]
fn the_desktop_keeps_what_its_device_says_of_itself_in_the_devices_record() {
    use runtime_collab::wire::shell::SHELL_MAGIC;
    use tilo_session_client::daemon_documents::{DaemonShell, document_read};
    use tilo_workspace_service::workspaces::person_workspace::devices::{DEVICES, Devices};
    use tokio::io::AsyncWriteExt as _;
    const TEST: &str = "device::services::tests::the_desktop_keeps_what_its_device_says_of_itself_in_the_devices_record";
    let Some(root) = isolated_root(TEST) else {
        return;
    };
    let session = Daemon::start_in_dev_mode(&root, &mut |_| {}).unwrap();
    let socket = session.broker.app_socket().to_path_buf();
    let cert = session.workspaces.device_cert();
    let workspace = tilo_action_policy::roles::person_workspace_id(&cert.user_public_key);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    // The person's workspace, as a device keeps it once it was set up.
    assert_eq!(
        runtime
            .block_on(
                tilo_workspace_service::workspaces::person_workspace::found_named_by_the_fixture(
                    session.workspaces.copies()
                )
            )
            .unwrap(),
        workspace
    );
    let secret = session
        .shell_links()
        .make(tilo_app_host::shell::ShellCaller {
            person: cert.user_public_key,
        });
    let link = runtime.block_on(async {
        let mut stream = tokio::net::UnixStream::connect(&socket).await.unwrap();
        stream.write_all(SHELL_MAGIC).await.unwrap();
        stream.write_all(&secret).await.unwrap();
        runtime_collab::ShellClient::open(stream, tilo_action_calls::serve).0
    });
    let desktop = DaemonShell::new(Ok(link), runtime.handle().clone());

    let key = hex::encode(cert.device_public_key);
    let said = hex::encode(b"two screens");
    let keep = Devices::KEEP_FACT.with((
        key.clone(),
        hex::encode(postcard::to_allocvec(&cert).unwrap()),
        "displays".to_owned(),
        said.clone(),
    ));
    runtime
        .block_on(desktop.dispatch(
            Some(&workspace),
            &tilo_actions::remote::RemoteActionMessage::Invoke(invoke_request(
                RemoteActionTarget {
                    provider: DEVICES.0.to_owned(),
                    address: keep.address(),
                },
                InvokeArgument::Json(keep.arguments),
            )),
        ))
        .expect("the daemon keeps what the device says of itself");

    let readings = runtime
        .block_on(desktop.read(resource_read(&workspace, DEVICES.0, DEVICES.1)))
        .expect("the desktop reads the record of the person's devices");
    let Ok(tilo_peer_state::workspace_documents::DocumentRead::Whole { bytes, .. }) =
        document_read(&readings)
    else {
        panic!("the record of the person's devices is read whole: {readings}");
    };
    let doc = automerge::AutoCommit::load(&bytes).unwrap();
    let reader = tilo_resource::Reader::<Devices>::read(&doc).unwrap();
    let device = reader
        .state()
        .devices
        .get(&tilo_resource::Id::from_raw(key))
        .expect("the record lists the device");
    assert_eq!(
        device.facts.get("displays"),
        Some(&said),
        "the record keeps the fact the device said"
    );
}

/// The daemon's shells as this test's native endpoint serves them: the daemon makes the token
/// and the link; the endpoint admits the connection and answers `shells#link`.
struct ShellsOf(std::sync::Arc<Daemon>);

#[cfg(unix)]
impl crate::seats::Shells for ShellsOf {
    fn token(&self, _: bool) -> std::io::Result<[u8; 32]> {
        Err(std::io::Error::other("a test starts no shell at a sign-in"))
    }

    fn redeem(
        &self,
        secret: [u8; 32],
        seat: u64,
    ) -> std::io::Result<std::os::unix::net::UnixStream> {
        self.0.shell_redeem(secret, seat)
    }

    fn link_for(
        &self,
        person: [u8; 32],
        seat: u64,
    ) -> std::io::Result<std::os::unix::net::UnixStream> {
        let secret = self.0.shell_token_for(person, seat)?;
        self.0.shell_link_of(secret)
    }

    fn live(&self, seat: u64) -> bool {
        self.0.shell_live(seat)
    }

    fn serves(&self, person: [u8; 32]) -> bool {
        self.0.serves(person)
    }

    fn hand_processes(
        &self,
        uid: u32,
        secret: &[u8; 32],
        packets: std::os::fd::OwnedFd,
    ) -> Result<(), String> {
        self.0.hand_processes(uid, secret, packets)
    }

    fn start(
        &self,
        _: Vec<std::ffi::OsString>,
        _: Vec<(std::ffi::OsString, std::ffi::OsString)>,
        _: Option<std::os::fd::OwnedFd>,
    ) -> std::io::Result<std::process::Child> {
        Err(std::io::Error::other("a test's endpoint starts no shell"))
    }
}

/// `command` running [`SHELL_TEST`] as the child `role`, and the file its output goes to.
fn shell_child(
    root: &Path,
    native: &Path,
    mut command: std::process::Command,
    role: &str,
) -> (std::process::Command, PathBuf) {
    let log = root.join(format!(
        "shell-{}.log",
        role.split(':').next().unwrap_or(role)
    ));
    command
        .args(["--exact", SHELL_TEST, "--nocapture"])
        .env(SHELL_HELPER, role)
        .env(SHELL_NATIVE, native)
        .env(tilo_test_env::hang::HANG_BOUND_ENV, helper_hang_bound())
        .stdin(Stdio::null())
        .stdout(Stdio::from(std::fs::File::create(&log).unwrap()))
        // A helper that fails says why where the test that started it reads it.
        .stderr(Stdio::from(
            std::fs::OpenOptions::new().append(true).open(&log).unwrap(),
        ));
    (command, log)
}

/// What the child of [`SHELL_TEST`] playing `role` checks.
#[cfg(unix)]
async fn shell_helper(role: &str) {
    if role == "shell" {
        the_started_shell_is_answered().await;
    } else {
        Box::pin(another_roles_asks_are_refused(role)).await;
    }
}

/// The shell the daemon started takes the link it was handed, and the daemon answers it on it.
#[cfg(unix)]
async fn the_started_shell_is_answered() {
    use runtime_collab::wire::shell::{ShellCall, ShellReply};
    use std::os::fd::FromRawFd as _;
    let fd = std::env::var(runtime_collab::wire::shell::SHELL_LINK_FD_ENV)
        .expect("the daemon hands its shell a link")
        .parse::<std::os::fd::RawFd>()
        .expect("a descriptor");
    // SAFETY: the daemon handed this process the descriptor of its link.
    let link =
        std::os::unix::net::UnixStream::from(unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) });
    link.set_nonblocking(true).unwrap();
    let (shell, _) = runtime_collab::ShellClient::open(
        tokio::net::UnixStream::from_std(link).unwrap(),
        tilo_action_calls::serve,
    );
    let answer = shell.call(ShellCall::Workspaces).await;
    assert!(
        matches!(&answer, Ok(ShellReply::Workspaces(held)) if !held.is_empty()),
        "the shell the daemon started is answered: {answer:?}"
    );
}

/// A process of the account the daemon did not start as the shell is refused every ask, on a
/// link it opens with a secret the daemon never made.
#[cfg(unix)]
async fn another_roles_asks_are_refused(role: &str) {
    use runtime_collab::wire::shell::{SHELL_MAGIC, SHELL_SECRET_BYTES, ShellCall};
    use tokio::io::AsyncWriteExt as _;
    let socket = role.strip_prefix("other:").expect("a role this test plays");
    let workspace = WorkspaceId::new().to_string();
    let membership = invoke_request(
        tilo_actions::remote::RemoteActionTarget::workspace_governance(&workspace, "membership"),
        InvokeArgument::None,
    );
    let frames = [
        tilo_actions::remote::RemoteActionMessage::ResourceRead {
            correlation: 0,
            on_behalf_of: None,
            read: resource_read(&workspace, "so.tilo.desktop", ""),
        },
        tilo_actions::remote::RemoteActionMessage::Invoke(membership),
    ];
    let asks = [
        ShellCall::Write {
            workspace: workspace.clone(),
            app: "so.tilo.desktop".to_owned(),
            kind: None,
            record: String::new(),
            changes: automerge::AutoCommit::new().save(),
        },
        // Nor does it serve a provider on the device's dispatch.
        ShellCall::Provide {
            provider: "session.asks".to_owned(),
            catalogue: tilo_actions::remote::CataloguePage::default(),
        },
    ];
    for ask in asks {
        // As a shell link opens, with a secret the daemon never made.
        let mut stream = tokio::net::UnixStream::connect(socket).await.unwrap();
        stream.write_all(SHELL_MAGIC).await.unwrap();
        stream.write_all(&[7; SHELL_SECRET_BYTES]).await.unwrap();
        let (shell, _) = runtime_collab::ShellClient::open(stream, tilo_action_calls::serve);
        let answer = shell.call(ask.clone()).await;
        assert!(
            answer.is_err(),
            "a process the daemon did not start as the shell is refused {ask:?}, not answered {answer:?}"
        );
    }
    for frame in frames {
        let mut stream = tokio::net::UnixStream::connect(socket).await.unwrap();
        stream.write_all(SHELL_MAGIC).await.unwrap();
        stream.write_all(&[7; SHELL_SECRET_BYTES]).await.unwrap();
        let (shell, _) = runtime_collab::ShellClient::open(stream, tilo_action_calls::serve);
        let answer = shell.act(None, frame.clone()).await;
        assert!(
            answer.is_err(),
            "a process the daemon did not start as the shell is refused {frame:?}, not answered {answer:?}"
        );
    }
}

/// The identity steps Settings asks of the daemon: listing answers no secret and reads back as
/// Settings reads it, and every change waits for the person's confirmation, which never removes
/// the last identity.
#[test]
fn identity_steps_list_change_and_protect_the_store_without_answering_a_secret() {
    use tilo_device_identity::login::{
        IDENTITIES, PROTECT_IDENTITY, REMOVE_IDENTITY, USE_IDENTITY,
    };
    let profile = tempfile::tempdir().unwrap();
    let mut env = tilo_test_env::ScopedEnv::new();
    env.set("XDG_CONFIG_HOME", profile.path())
        .set(tilo_identity::store::FILE_SECRETS_ENV, "1");
    // No daemon runs here: this process opens the account's identity holding the key, as the
    // daemon does.
    let _daemon_key = taking_the_device_key();
    let dir = super::this_accounts_root_dir().unwrap();
    tilo_identity::provisioning::create_person(
        &dir,
        // This computer's one device key, which seals the root it keeps for an account.
        &tilo_identity::provisioning::collaboration_identity_paths(),
        "Ada",
        "",
        tilo_identity::provisioning::IdentityStorage::Files,
    )
    .unwrap();

    let listed = identity_step(IDENTITIES, &json!({})).expect("listed");
    let entries = listed.as_array().expect("a list");
    assert_eq!(entries.len(), 1, "{listed}");
    assert_eq!(entries[0]["active"], true);
    let summary: tilo_identity_client::IdentitySummary =
        serde_json::from_value(entries[0].clone()).expect("Settings reads the answer back");
    let text = listed.to_string();
    assert!(
        !text.contains("secret") && !text.contains("resource_path"),
        "no secret or record path leaves the daemon: {text}"
    );

    let id = summary.id.as_str();
    for step in [USE_IDENTITY, PROTECT_IDENTITY, REMOVE_IDENTITY] {
        let unconfirmed = identity_step(step, &json!({ "id": id, "confirm": false }));
        assert!(
            unconfirmed
                .as_ref()
                .is_err_and(|error| error.to_string().contains("confirmation")),
            "{step} waits for the person's confirmation: {unconfirmed:?}"
        );
    }
    assert_eq!(
        identity_step(USE_IDENTITY, &json!({ "id": id, "confirm": true })).expect("used"),
        json!({ "id": id, "active": true })
    );
    let protected =
        identity_step(PROTECT_IDENTITY, &json!({ "id": id, "confirm": true })).expect("protected");
    assert_eq!(protected["id"], id);
    assert!(
        identity_step(REMOVE_IDENTITY, &json!({ "id": id, "confirm": true })).is_err(),
        "the active, final identity stays"
    );
    assert_eq!(
        tilo_identity::store::list_identities(&dir).unwrap().len(),
        1
    );
}

const CONNECTION_PERSON_TEST: &str =
    "device::services::tests::a_plain_connection_is_the_person_the_daemon_serves";

/// A connection from the person's own account that names no app is the person, admitted from who
/// is on the other end of the daemon's own socket: it acts as them, holds no agent of its own,
/// and may govern their workspace. Nothing the connection says makes it an agent: one that only
/// claims to be an agent of the person's, on their device's key, is named by no session and no
/// roster and is offered nothing.
#[test]
fn a_plain_connection_is_the_person_the_daemon_serves() {
    use tilo_action_policy::{Answer, Context, MemberAccess};

    let Some(root) = isolated_root(CONNECTION_PERSON_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let (_, caller) = daemon.connection_tree_in(None).unwrap();
    let cert = daemon.workspaces.device_cert();
    let person = hex::encode(cert.user_public_key);
    assert_eq!(
        caller.acting().person_id(),
        Some(person.as_str()),
        "the person whose account is on the other end: {caller:?}"
    );
    assert_eq!(
        caller.acting_for_person(),
        None,
        "the person acts for nobody but themselves: {caller:?}"
    );
    assert_eq!(
        caller.acting().agent_id(),
        None,
        "a plain connection is no agent: {caller:?}"
    );
    assert!(
        caller.certified(&workspace).is_empty(),
        "a plain connection needs no certificate: {:?}",
        caller.certified(&workspace)
    );
    assert!(
        caller.is_own_connection(),
        "the person's own connection answers what the workspace asks of them: {caller:?}"
    );

    // Only a connection the daemon admitted as the person gets this far: a caller that only
    // claims to be an agent for the person, on the person's device key, is named by no session
    // and no roster, and the certificate's delegation is offered it nothing.
    let claimed = Caller::delegated_agent("scout", cert.user_public_key, cert.device_public_key)
        .in_workspace(&workspace);
    assert!(
        claimed.certified(&workspace).is_empty(),
        "a claim to be an agent is offered nothing: {:?}",
        claimed.certified(&workspace)
    );

    let policy = daemon
        .workspaces
        .policy_of(WorkspaceId::parse(&workspace).unwrap())()
    .expect("the daemon's workspace has a policy");
    let rename = tilo_action_policy::roles::governance_action(
        &workspace,
        tilo_action_policy::roles::governance::RENAME,
    );
    let kind = tilo_action_policy::roles::GOVERNANCE_KIND;
    let cx = Context::at(0);
    assert_eq!(
        MemberAccess::person(policy, person.as_str()).answer(&rename, kind, &cx),
        Answer::Allow,
        "the person the account is may rename their workspace"
    );
}

/// The local shell runtime reads Terminal's records through the person's native connection.
/// The same person projected into a program, or a tenant's agent, cannot make that call.
#[test]
fn terminal_records_require_the_persons_own_connection() {
    use collab_types::store::wire::Command;
    use tilo_device_identity::login::{PROVIDER, RESOURCE, TERMINAL_RECORDS};

    let Some(root) = isolated_root(
        "device::services::tests::terminal_records_require_the_persons_own_connection",
    ) else {
        return;
    };
    let running = crate::daemon::Running::start(&root).unwrap();
    let daemon = running.services(tilo_test_env::hang_bound()).unwrap();
    let workspace = daemon.workspace().unwrap();
    let read = |(tree, caller): (tilo_api::session::Provider, Caller)| {
        let args = json!({"workspace": workspace, "command": Command::Records});
        let request = invoke_json(
            PROVIDER,
            RESOURCE,
            TERMINAL_RECORDS,
            args.as_object().unwrap().clone(),
        );
        tree.invoke(&caller, request)
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
    };
    for other in [
        daemon.program_tree_in(&workspace, "a-program").unwrap(),
        daemon.tenant_tree_in(Some(&workspace)).unwrap(),
    ] {
        let answer = read(other);
        assert!(
            matches!(&answer, Some(Err(ActionCallError::Refused { .. }))),
            "a program or agent cannot read Terminal's environments: {answer:?}"
        );
    }
    let actions = tilo_device_identity::login::daemon::DeviceActions::at(running.native_socket());
    let answer = actions.ask(
        TERMINAL_RECORDS,
        json!({"workspace": workspace, "command": Command::Records}),
    );
    assert!(answer.unwrap().get("reply").is_some());
    running.stop().unwrap();
}

const CONFINED_CONNECTION_TEST: &str =
    "device::services::tests::a_confined_daemons_connection_is_no_person";

/// A device the person's root confined to one record (a workspace's VM, a hosted browser's
/// environment) is that record's tenant, never the person's own connection: a connection from
/// the same account, which the kernel says is theirs, is no more their own act there than a
/// program is, so what a workspace asks of them is put to them rather than answered by the call.
#[test]
fn a_confined_daemons_connection_is_no_person() {
    let Some(root) = isolated_root(CONFINED_CONNECTION_TEST) else {
        return;
    };
    // The identity this account founded, whose root places the device, and the key this computer
    // holds, taken as its daemon takes it until the daemon starts.
    let daemon_key = taking_the_device_key();
    let dir = super::this_accounts_root_dir().unwrap();
    let record = tilo_identity::store::resolve_active_identity(&dir).unwrap();
    let identity = tilo_identity::store::load_from_path(record).unwrap();
    let keys = tilo_api::calls::device_keys();
    let key = daemon_key.key().clone();
    // The device its person's root placed for one workspace's records (a workspace's VM, a
    // hosted browser's environment): it holds no keys of its own.
    let workspace = tilo_desktop_model::WorkspaceId::new();
    let records = tilo_workspace_service::environment::vm_placed_records(workspace)
        .expect("the workspace's records");
    let confined = crate::device::confined::placed_cert(
        &identity,
        key.verifying_key().to_bytes(),
        records,
        "The VM",
    );
    let place = tilo_device_identity::login::Place::here(keys).unwrap();
    tilo_device_identity::login::file_certificate(&place, &confined).unwrap();
    // The login that placed it entered through a host, which answers every action of the one
    // workspace's records: the entry is what a daemon that starts again reads to reach it.
    tilo_device_identity::login::file_entry(
        &place,
        &tilo_device_identity::login::Device {
            site: "https://tilo.test/".into(),
            host_origin: "https://eu1.tilo.test".into(),
            workspace: workspace.to_string(),
            workspace_name: Some("The VM's".into()),
            agent: String::new(),
            cert: confined.clone(),
            server_cert: confined.clone(),
            server_address: Some(tilo_device_identity::login::ServerAddress {
                endpoint_addr: iroh::EndpointAddr::new(
                    iroh::SecretKey::from_bytes(&[0x3c; 32]).public(),
                ),
                relay_url: None,
                web: None,
            }),
        },
    )
    .unwrap();
    drop(daemon_key);

    // A real daemon serves this device: it takes the login's entry, serves the person, and
    // reaches the one workspace through its host.
    let running = crate::daemon::Running::start(&root).unwrap();
    let daemon = running
        .services(Duration::from_secs(120))
        .expect("the person's services start");
    assert_eq!(
        daemon
            .cert
            .capabilities
            .records
            .as_ref()
            .map(|records| *records.workspace()),
        Some(*workspace.as_uuid().as_bytes()),
        "this daemon is its record's tenant"
    );
    let (_, caller) = daemon.connection_tree_in(None).unwrap();
    assert!(
        !caller.is_own_connection(),
        "the same account's connection is no person's own act here: {caller:?}"
    );
    assert_eq!(
        caller
            .placed_records()
            .map(|placed| hex::encode(placed.person())),
        Some(hex::encode(confined.user_public_key)),
        "it still is the person's placed device, which history names them for"
    );
    running.stop().unwrap();
}

const MIGRATION_RUN_TEST: &str =
    "device::services::tests::a_migrations_calls_are_its_agents_under_a_key_its_person_certified";

/// A migration's calls (an address book its person's desktop kept, a mail account they had
/// connected) go as the migration's agent, under a key of its own that its person's root
/// certified for that agent in this workspace alone, never under the device's key: whoever runs
/// a call checks that key. A caller that only says it is the person, with no key behind it, is
/// refused a session.
#[test]
fn a_migrations_calls_are_its_agents_under_a_key_its_person_certified() {
    let Some(root) = isolated_root(MIGRATION_RUN_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let device = daemon.workspaces.device_cert();
    let session = daemon
        .agent_session_in(
            (super::super::migrate::AGENT, super::super::migrate::AGENT),
            &workspace,
            (None, None),
        )
        .unwrap();
    let agent = device_agent_id(&device.user_public_key, super::super::migrate::AGENT);
    // The session is the person's admission, and every call it makes is signed by the agent's key.
    let (person, key) = session.key().expect("the migration signs under a key");
    assert_eq!(person, device.user_public_key);
    assert_ne!(
        key, device.device_public_key,
        "the device's key never speaks for the migration"
    );
    let (cert, _) = tilo_app_host::agents::agent_keys::this_device()
        .unwrap()
        .made(&key)
        .expect("this device made the migration's key");
    tilo_user_identity::verify_device_cert_at(&cert, tilo_clock::unix_now_ns())
        .expect("the person's root certified the key");
    let id = WorkspaceId::parse(&workspace).unwrap();
    assert_eq!(
        (cert.user_public_key, cert.device_public_key),
        (device.user_public_key, key)
    );
    assert_eq!(
        cert.capabilities,
        DeviceCapabilities::agent_grant(tilo_user_identity::AgentScope::agent_in(
            *id.as_uuid().as_bytes(),
            &agent
        )),
        "a grant to the migration's agent in this workspace alone"
    );

    let (tree, _) = daemon
        .program_tree_in(&workspace, super::super::migrate::AGENT)
        .unwrap();
    let claimed = Caller::local_person(hex::encode(device.user_public_key))
        .in_workspace(&workspace)
        .in_new_execution();
    assert!(
        tilo_mcp::McpServer::admitted(tree, claimed).is_err(),
        "a caller with no key behind it is refused a session"
    );
}

const MIGRATION_ASKS_TEST: &str =
    "device::services::tests::a_migration_adds_no_mail_account_its_person_did_not_approve";

/// A migration that would connect a mail account its person's desktop had is held to what the
/// person approves: the workspace offers its agent the account's add, and puts the call to the
/// person rather than running it, so nothing is kept until they say yes.
#[test]
fn a_migration_adds_no_mail_account_its_person_did_not_approve() {
    let Some(root) = isolated_root(MIGRATION_ASKS_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let session = daemon
        .agent_session_in(
            (super::super::migrate::AGENT, super::super::migrate::AGENT),
            &workspace,
            (None, None),
        )
        .unwrap();
    let ask =
        |id: u64, method: &str, params: serde_json::Value| {
            tilo_rt::app()
                .block_on(session.handle(
                    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
                ))
                .expect("the runtime runs the session")
                .expect("the session answers")
        };
    ask(
        1,
        "initialize",
        json!({"protocolVersion": "2025-06-18", "capabilities": {},
               "clientInfo": {"name": "tilo migrate", "version": "0"}}),
    );
    let address = "ada@example.test";
    let tool = |id: u64, path: &str, args: serde_json::Value| {
        let answer = ask(
            id,
            "tools/call",
            json!({"name": "tilo_do",
                   "arguments": {"path": path, "args": args, "wait_ms": 1000},
                   "_meta": {"so.tilo.mcp": {"structured": true}}}),
        );
        answer["result"]["structuredContent"].clone()
    };
    let added = tool(
        2,
        "workspace/mail-accounts#add",
        json!({
            "address": address,
            "incomingHost": "imap.example.test",
            "incomingPort": 993,
            "outgoingHost": "smtp.example.test",
            "outgoingPort": 465,
            "password": "a made-up password",
        }),
    );
    assert!(
        matches!(added["status"].as_str(), Some("asked" | "pending")),
        "the add waits for the person's yes: {added:#}"
    );
    assert!(added["result"].is_null(), "nothing was added: {added:#}");
    let listed = tool(3, "workspace/mail-accounts#list", json!({}));
    assert!(
        !listed.to_string().contains(address),
        "the workspace keeps no account the person did not approve: {listed:#}"
    );
}

/// The same route the session uses after its person admits an agent program.
/// An MCP handshake alone does not test the run that a tool has to reach.
#[test]
fn a_shells_agent_program_keeps_its_seat_and_its_signed_run() {
    let Some(root) = isolated_root(
        "device::services::tests::a_shells_agent_program_keeps_its_seat_and_its_signed_run",
    ) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let path = "/opt/tilo-tests/reader";
    let program = runtime_collab::wire::shell::VouchedProgram::agent(
        path.into(),
        workspace,
        "Reader".into(),
        format!("{}reader", tilo_broker_core::services::AGENT_SESSION_PREFIX),
    );
    let session = daemon.program_sessions(7, program)(tilo_mcp::Asked::default()).unwrap();
    let caller = session.execution_caller();
    assert_eq!(caller.handing_seat(), Some(7));
    assert_eq!(caller.handed_program(), Some(path));
    let (owner, signing) = session.key().unwrap();
    let device = daemon.workspaces.device_cert();
    assert_eq!(owner, device.user_public_key);
    assert_ne!(signing, device.device_public_key);
    let listed = tilo_rt::app()
        .block_on(session.handle(json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "tilo_ls", "arguments": {"limit": 4}},
        })))
        .expect("the runtime runs the session")
        .expect("the agent gets an answer");
    assert_eq!(listed["result"]["isError"], false, "{listed}");
}

/// A different seat, executable or run must never borrow the original program's
/// seat binding, including when the same person owns both devices.
#[test]
fn a_shells_agent_program_refuses_another_seat_and_execution() {
    let Some(root) = isolated_root(
        "device::services::tests::a_shells_agent_program_refuses_another_seat_and_execution",
    ) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let path = "/opt/tilo-tests/reader";
    let host = daemon.provider_for(&workspace).unwrap();
    let admission = host.admission().unwrap();
    let plain = admission.caller().clone();
    let (run, caller, cert, agent) = host
        .agent_session_as(
            admission,
            &daemon.policy_origin.capture().unwrap(),
            |person| (device_agent_id(person, path), "Reader".to_owned()),
            AgentOrigin::Program { seat: 7, path },
        )
        .unwrap();
    let admitted = run.session.as_ref().unwrap();
    assert_eq!(caller.execution_id(), plain.execution_id());
    assert_eq!(caller.acting(), agent.acting());
    assert_eq!(caller.device_public_key(), Some(&cert.device_public_key));
    assert_eq!(caller.handing_seat(), Some(7));
    assert_eq!(caller.handed_program(), Some(path));
    assert_eq!(admitted.acting(), &agent);
    assert_eq!(agent.device_public_key(), Some(&cert.device_public_key));
    assert!(!run.is_the_person(&caller));
    admitted.check(&caller, &run.workspaces).unwrap();
    for other in [
        plain.clone().handed_by_seat(7, path),
        plain,
        caller.clone().handed_by_seat(8, path),
        caller.clone().handed_by_seat(7, "/opt/tilo-tests/editor"),
        caller.clone().in_new_execution(),
        caller
            .clone()
            .in_workspace(uuid::Uuid::new_v4().to_string()),
        agent,
    ] {
        assert!(matches!(
            admitted.check(&other, &run.workspaces),
            Err(Refusal::Stranger)
        ));
        assert!(matches!(
            run.query(&other, CatalogueQuery::default()).poll_ready(),
            PendingPoll::Ready(Err(ActionCallError::NotPermitted))
        ));
    }
    caller.retire_execution();
    assert!(admitted.check(&caller, &run.workspaces).is_err());
}

const SHELL_FOREIGN_KEY_TEST: &str =
    "device::services::tests::the_shell_names_no_agent_under_a_key_this_device_did_not_make";

/// The person's own session names the agents it runs on its link to this daemon, and only under
/// the keys this device made them: a caller it names under any other key of the person's, even
/// one the workspace lists, is given no run, so nothing is listed or called in that agent's name.
#[test]
fn the_shell_names_no_agent_under_a_key_this_device_did_not_make() {
    let Some(root) = isolated_root(SHELL_FOREIGN_KEY_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let person = daemon.person().unwrap();
    let user = daemon.workspaces.device_cert().user_public_key;
    let name = super::super::migrate::AGENT;
    let id = device_agent_id(&user, name);
    let named = Caller::delegated_agent(id, user, [7; 32])
        .named(name)
        .in_workspace(&workspace);
    assert!(
        person.agent_provider(&workspace, &named).is_err(),
        "an agent named under a key this device did not make has no run"
    );
}

const AGENT_TICKET_TEST: &str =
    "device::services::tests::an_agent_no_seat_handed_over_is_refused_a_ticket_in_words";

/// The name the device's agent goes by in the ticket tests: an agent of the person's, as a
/// computer of theirs makes one for the runs it serves.
const AGENT_TICKET_AGENT: &str = "scout";

/// The device's own agent `name` in `workspace`, as the daemon makes one for a run it serves: the
/// provider its calls go through, and the caller its admission is — a real agent, admitted by this
/// device rather than one a test spells out.
fn the_devices_agent(
    daemon: &Arc<Daemon>,
    workspace: &str,
    name: &str,
) -> (RuntimeActionProvider, Caller) {
    let time = daemon
        .policy_origin
        .capture()
        .expect("the device's policy clock");
    // The second of the run is the admission's caller, the person: the agent's own caller is
    // what the run's calls go as.
    let (run, _) = daemon
        .provider_for(workspace)
        .expect("the device serves its own workspace")
        .agent_session(workspace, &daemon.actor, &time, |person| {
            (
                tilo_actions::remote::device_agent_id(person, name),
                name.to_owned(),
            )
        })
        .map(|(run, caller, _, _)| (run, caller))
        .expect("the device makes its agent a key");
    let caller = run
        .session
        .as_ref()
        .expect("the agent's run was admitted")
        .acting()
        .clone();
    (run, caller)
}

/// The agent a seat's shell here handed over once the person said yes to it there, as the
/// program at `path`: the provider its calls go through, and the caller it is, its seat named.
fn the_seats_agent(
    daemon: &Arc<Daemon>,
    workspace: &str,
    path: &str,
) -> (RuntimeActionProvider, Caller) {
    let host = daemon
        .provider_for(workspace)
        .expect("the device serves its own workspace");
    let admission = host.admission().expect("the person's run was admitted");
    let time = daemon
        .policy_origin
        .capture()
        .expect("the device's policy clock");
    let (run, caller, _, _) = host
        .agent_session_as(
            admission,
            &time,
            |person| (device_agent_id(person, path), AGENT_TICKET_AGENT.to_owned()),
            AgentOrigin::Program { seat: 7, path },
        )
        .expect("the device makes the seat's agent a key");
    (run, caller)
}

/// The asked record the workspace keeps of the call `invocation` waits in, once the write that
/// keeps it lands: the answer says it waits, and the record follows in the workspace's own
/// document, which is written after the answer.
fn kept_ask(
    daemon: &Daemon,
    invocation: tilo_actions::InvocationId,
    asked: &impl std::fmt::Debug,
) -> tilo_actions::remote::asked::KeptAsk {
    let deadline = tilo_test_env::hang_deadline();
    loop {
        let asks = tilo_rt::app()
            .handle()
            .block_on(daemon.workspaces.copies().asked_kept());
        if let Some(ask) = asks.iter().find(|ask| ask.request.invocation == invocation) {
            return ask.clone();
        }
        assert!(
            Instant::now() < deadline,
            "the call waits for the person: asked={asked:?} asks={asks:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Adding a computer is the person's own act, on their own card: an agent of theirs that no seat
/// handed over is refused a ticket in words, and the person is asked nothing on its behalf.
/// Waiting for the ticket served last to be taken answers which computer took it, and issues
/// nothing.
#[test]
fn an_agent_no_seat_handed_over_is_refused_a_ticket_in_words() {
    use tilo_actions::remote::ActionProvider as _;

    let Some(root) = isolated_root(AGENT_TICKET_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let (provider, caller) = the_devices_agent(&daemon, &workspace, AGENT_TICKET_AGENT);
    assert!(
        caller.acting().is_agent() && caller.handing_seat().is_none(),
        "the device's agent asks, no seat's: {caller:?}"
    );
    let issue = |wait: bool| {
        let mut argument = serde_json::Map::new();
        argument.insert("server".into(), true.into());
        if wait {
            argument.insert("wait".into(), true.into());
        }
        invoke_json(
            tilo_device_identity::login::PROVIDER,
            tilo_device_identity::login::RESOURCE,
            tilo_device_identity::login::ISSUE,
            argument,
        )
    };

    let request = issue(false);
    let invocation = request.invocation;
    let answered = provider
        .invoke(&caller, request)
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the daemon answers the call");
    assert!(
        matches!(&answered, Err(ActionCallError::Refused { reason })
            if reason == crate::device::ticket::NOT_ASKED_FOR),
        "the ticket is refused in words: {answered:?}"
    );
    let asks = tilo_rt::app()
        .handle()
        .block_on(daemon.workspaces.copies().asked_kept());
    assert!(
        asks.iter().all(|ask| ask.request.invocation != invocation),
        "the person was asked on the agent's behalf: {asks:?}"
    );

    // Waiting for the ticket served last to be taken is theirs to allow too: the agent asks it,
    // and is handed no computer's key, label or certificate while it waits.
    let waiting = issue(true);
    let invocation = waiting.invocation;
    let receipt = provider
        .invoke(&caller, waiting)
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the daemon answers the call")
        .expect("the call is admitted");
    assert!(
        !matches!(receipt.status, ReceiptStatus::Completed { .. }),
        "the agent is answered no computer's key itself: {:?}",
        receipt.status
    );
    let ask = kept_ask(&daemon, invocation, &receipt);
    assert_eq!(
        ask.dispatch,
        tilo_actions::remote::asked::AT_ROOT,
        "the root of a device of theirs answers it"
    );
    assert!(
        matches!(&ask.facts.by, AskedBy::Agent(named) if named.name == AGENT_TICKET_AGENT),
        "the wait says which agent asks: {:?}",
        ask.facts.by
    );
}

const AGENT_TICKET_ANSWER_TEST: &str = "device::services::tests::a_ticket_a_seats_agent_asks_for_waits_for_its_person_and_only_a_yes_issues_it";

/// A ticket an agent a seat handed over asks for waits as their asking card on the device that
/// keeps their root: only their yes issues it, a no ends it with none, and stopping it withdraws
/// the question.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one agent's ticket, from the ask to the person's yes and no, read top to bottom"
)]
fn a_ticket_a_seats_agent_asks_for_waits_for_its_person_and_only_a_yes_issues_it() {
    use tilo_actions::InvocationUpdate;
    use tilo_actions::remote::asked::{AskedBy, AskedRecords as _, Offer, Resolve};
    use tilo_actions::remote::{ActionProvider as _, Caller, ReceiptStatus};
    use tilo_device_identity::login::{LOG_IN, RESOURCE};
    use tilo_peer_state::workspace_membership::WorkspaceMembershipCommand;

    let Some(root) = isolated_root(AGENT_TICKET_ANSWER_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let (provider, caller) = the_seats_agent(&daemon, &workspace, "/opt/tilo-tests/scout");
    assert!(
        caller.acting().is_agent() && caller.handing_seat().is_some(),
        "the seat's agent asks: {caller:?}"
    );
    let cert = daemon.workspaces.device_cert();
    let person = Caller::authenticated(cert.user_public_key, cert.device_public_key);
    let person_key = cert.user_public_key;
    let issue = |wait: bool| {
        let mut argument = serde_json::Map::new();
        argument.insert("server".into(), true.into());
        if wait {
            argument.insert("wait".into(), true.into());
        }
        invoke_json(
            tilo_device_identity::login::PROVIDER,
            tilo_device_identity::login::RESOURCE,
            tilo_device_identity::login::ISSUE,
            argument,
        )
    };
    let store = super::asked_store(&daemon.workspaces).expect("the device keeps asked records");
    // The device keeps the person's root: it answers what waits for that root from here.
    let tickets = (*daemon.tickets).clone();
    tilo_rt::app().handle().block_on(async {
        daemon.asked.serve_at_root(&daemon.workspaces, tickets);
    });
    let requested = |invocation: tilo_actions::InvocationId| {
        store
            .asked_of(&person_key)
            .iter()
            .any(|ask| ask.record.record == invocation.0.to_string())
    };
    let wait_until = |what: &str, mut ready: Box<dyn FnMut() -> bool>| {
        let until = Instant::now() + Duration::from_secs(60);
        while !ready() {
            assert!(
                Instant::now() < until,
                "{what} (the device serves at root: {})",
                daemon.asked.serves_at_root()
            );
            std::thread::sleep(Duration::from_millis(25));
        }
    };
    let ended = |invocation: tilo_actions::InvocationId| {
        daemon
            .asked
            .observe(&caller, &invocation)
            .map(|state| state.update)
            .filter(InvocationUpdate::is_terminal)
    };
    let ask = |request: InvokeRequest| {
        provider
            .invoke(&caller, request)
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .expect("the daemon answers the call")
            .expect("the call is admitted")
    };

    // The agent asks, and is answered no ticket: the call waits as its person's card, on a
    // device that keeps their root, saying which agent asks.
    let request = issue(false);
    let invocation = request.invocation;
    let receipt = ask(request);
    assert!(
        !matches!(receipt.status, ReceiptStatus::Completed { .. }),
        "the person is answered no ticket itself: {:?}",
        receipt.status
    );
    let kept = kept_ask(&daemon, invocation, &receipt);
    assert_eq!(kept.person, hex::encode(person_key), "the person's card");
    assert_eq!(
        kept.dispatch,
        tilo_actions::remote::asked::AT_ROOT,
        "the root of a device of theirs answers it"
    );
    assert!(
        matches!(&kept.facts.by, AskedBy::Agent(named) if named.name == AGENT_TICKET_AGENT),
        "an agent's call says which agent asks: {:?}",
        kept.facts.by
    );
    wait_until("the person is asked it", Box::new(|| requested(invocation)));

    // Their yes issues the ticket, as their own act, and it reaches the call that asked.
    let at = store
        .record(&invocation.0.to_string())
        .expect("the record waits for the person");
    tilo_rt::app()
        .handle()
        .block_on(store.resolve(
            &at,
            &person,
            &Resolve {
                resolution: Offer::Approve,
                ..Resolve::default()
            },
        ))
        .expect("the answer is decided at once")
        .expect("the person's yes is taken");
    wait_until(
        "the ticket comes back",
        Box::new(|| ended(invocation).is_some()),
    );
    let Some(InvocationUpdate::Succeeded { output, .. }) = ended(invocation) else {
        panic!("the yes issues a ticket: {:?}", ended(invocation));
    };
    let value = output.value.expect("the ticket is the answer");
    let text = value["ticket"].as_str().expect("the answer is a ticket");
    tilo_device_identity::login::Ticket::parse(text).expect("the issued ticket is a ticket");

    // A no issues nothing.
    let request = issue(false);
    let invocation = request.invocation;
    ask(request);
    wait_until(
        "the person is asked it too",
        Box::new(|| requested(invocation)),
    );
    let at = store
        .record(&invocation.0.to_string())
        .expect("the record waits for the person");
    tilo_rt::app()
        .handle()
        .block_on(store.resolve(
            &at,
            &person,
            &Resolve {
                resolution: Offer::Decline,
                ..Resolve::default()
            },
        ))
        .expect("the answer is decided at once")
        .expect("the person's no is taken");
    wait_until(
        "the no ends the call",
        Box::new(|| ended(invocation).is_some()),
    );
    assert!(
        matches!(ended(invocation), Some(InvocationUpdate::Cancelled { .. })),
        "a no ends the call with no ticket: {:?}",
        ended(invocation)
    );

    // Stopping a call that waits withdraws the question: nothing runs, and no ticket is issued.
    let request = issue(false);
    let invocation = request.invocation;
    ask(request);
    wait_until(
        "the person is asked it once more",
        Box::new(|| requested(invocation)),
    );
    daemon
        .asked
        .cancel(&caller, &invocation)
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the call is taken")
        .expect("a call that waits is stopped");
    assert!(
        matches!(ended(invocation), Some(InvocationUpdate::Cancelled { .. })),
        "a withdrawn call ends cancelled: {:?}",
        ended(invocation)
    );

    // A program of theirs that dialled this daemon itself, which no seat handed over, is refused
    // a ticket in words: the person is asked nothing on its behalf.
    let (program, as_program) = daemon
        .program_tree_from(Some(&workspace), "probe", None)
        .unwrap();
    let request = issue(false);
    let invocation = request.invocation;
    let answer = program
        .invoke(&as_program, request)
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the daemon answers");
    assert!(
        matches!(&answer, Err(ActionCallError::Refused { reason })
            if reason == crate::device::ticket::NOT_ASKED_FOR),
        "a program no seat handed over is refused the ticket in words: {answer:?}"
    );
    assert!(!requested(invocation), "its person is asked nothing");

    let mut login = issue(false);
    login.target.address = tilo_actions::ActionAddress::new(RESOURCE, LOG_IN);
    assert!(matches!(ask(login.clone()).status, ReceiptStatus::Accepted));
    let agent = tilo_actions::remote::device_agent_id(&cert.user_public_key, "");
    let stop =
        tilo_action_policy::agent_answers::stop_grant(&workspace, &agent, &hex::encode(person_key));
    tilo_rt::app()
        .handle()
        .block_on(daemon.workspaces.copies().commit_own_change(
            &workspace,
            WorkspaceMembershipCommand::Grant { grant: stop },
            None,
        ))
        .expect("their answer is written");
    let refused = provider
        .invoke(&caller, login)
        .wait_timeout(tilo_test_env::hang_bound());
    assert!(
        matches!(refused.ok().flatten(), Some(Err(_))),
        "their answer refuses it"
    );

    // Waiting for the ticket served last to be taken is put to them too: their no ends it
    // with no computer's key, label or certificate.
    let request = issue(true);
    let invocation = request.invocation;
    ask(request);
    wait_until(
        "the person is asked the wait too",
        Box::new(|| requested(invocation)),
    );
    let at = store
        .record(&invocation.0.to_string())
        .expect("the wait waits for the person");
    tilo_rt::app()
        .handle()
        .block_on(store.resolve(
            &at,
            &person,
            &Resolve {
                resolution: Offer::Decline,
                ..Resolve::default()
            },
        ))
        .expect("the answer is decided at once")
        .expect("the person's no is taken");
    wait_until(
        "the no ends the wait",
        Box::new(|| ended(invocation).is_some()),
    );
    assert!(
        matches!(ended(invocation), Some(InvocationUpdate::Cancelled { .. })),
        "a no answers the wait no computer's key: {:?}",
        ended(invocation)
    );
}

const ASK_ON_THE_DEVICE_ENDPOINT_TEST: &str =
    "device::services::tests::a_program_that_came_as_the_persons_own_connection_answers_no_ask";

/// A program of the account reaches the person's tree on the device endpoint however it dialled
/// that socket ([`super::super::unclaimed::DeviceOnly::answer_by_the_person`] opens every seat
/// this device admits), so its calls there come as the person's own connection. That still
/// answers no question that waits for them: only their shell's press does. Without that, the
/// program answers the `certifyKey` ask its own call left and the root signs the key.
#[test]
fn a_program_that_came_as_the_persons_own_connection_answers_no_ask() {
    use tilo_actions::remote::ActionProvider as _;
    use tilo_actions::remote::ReceiptStatus;

    let Some(root) = isolated_root(ASK_ON_THE_DEVICE_ENDPOINT_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let store = super::asked_store(&daemon.workspaces).expect("the device keeps asked records");
    // The device keeps the person's root: it answers what waits for that root from here.
    let tickets = (*daemon.tickets).clone();
    tilo_rt::app().handle().block_on(async {
        daemon.asked.serve_at_root(&daemon.workspaces, tickets);
    });

    // A program of theirs asks for a key to be certified: what only the root signs waits as
    // their ask, answered no key itself.
    let (program, as_program) = daemon
        .program_tree_from(Some(&workspace), "probe", None)
        .unwrap();
    let key = ed25519_dalek::SigningKey::from_bytes(&[12; 32])
        .verifying_key()
        .to_bytes();
    let request = InvokeRequest {
        invocation: tilo_actions::InvocationId::new(),
        ..InvokeRequest::plain(
            RemoteActionTarget {
                provider: tilo_device_identity::login::PROVIDER.to_owned(),
                address: tilo_actions::ActionAddress::new(
                    tilo_device_identity::login::RESOURCE,
                    tilo_device_identity::login::CERTIFY_KEY,
                ),
            },
            serde_json::Map::from_iter([("key".to_owned(), json!(hex::encode(key)))]),
        )
    };
    let invocation = request.invocation;
    let receipt = program
        .invoke(&as_program, request)
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the daemon answers the call")
        .expect("the call is admitted");
    assert!(
        !matches!(receipt.status, ReceiptStatus::Completed { .. }),
        "a program is answered no key of its own: {:?}",
        receipt.status
    );
    let until = Instant::now() + Duration::from_secs(60);
    let record = loop {
        if let Some(at) = store.record(&invocation.0.to_string()) {
            break at.record;
        }
        assert!(
            Instant::now() < until,
            "their person is asked the key: {receipt:?}"
        );
        std::thread::sleep(Duration::from_millis(25));
    };

    // The person's own connection, as every program of theirs that dialled the device endpoint
    // comes to this daemon: its call is no press, so it answers no question of theirs.
    let (tree, own) = daemon.connection_tree_in(None).unwrap();
    assert!(
        own.is_own_connection(),
        "the device endpoint answers the account as their own: {own:?}"
    );
    let resolve = InvokeRequest::plain(
        RemoteActionTarget {
            provider: tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER.to_owned(),
            address: tilo_actions::ActionAddress::new(record, tilo_actions::remote::asked::RESOLVE),
        },
        serde_json::Map::from_iter([("resolution".to_owned(), json!("approve"))]),
    );
    let answered = tree
        .invoke(&own, resolve)
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the daemon answers the answer");
    let refused = match answered {
        Err(refused) => refused,
        Ok(receipt) => {
            let ended = daemon
                .asked
                .observe(&as_program, &invocation)
                .map(|state| state.update);
            panic!(
                "a connection that is not their shell answered it: {receipt:?}, and the call \
                 ended {ended:?}"
            );
        }
    };
    assert!(
        refused
            .to_string()
            .contains(tilo_actions::remote::asked::CONFIRMED_BY_THE_SYSTEM),
        "{refused:#}"
    );
}

/// A program of the account asks the root this computer keeps to certify its key: that waits as
/// the person's ask, and the program's own call cannot answer it, because only the person's
/// shell answers. Return the daemon, the record, the waiting invocation and the caller the
/// program's calls are made as.
#[expect(
    clippy::arithmetic_side_effects,
    reason = "a test waits minutes for the ask it keeps"
)]
fn a_programs_key_ask(
    test: &str,
    byte: u8,
) -> Option<(Arc<Daemon>, String, tilo_actions::InvocationId, Caller)> {
    use tilo_actions::remote::ActionProvider as _;

    let root = isolated_root(test)?;
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let store = super::asked_store(&daemon.workspaces).expect("the device keeps asked records");
    // The device keeps the person's root: it answers what waits for that root from here.
    let tickets = (*daemon.tickets).clone();
    tilo_rt::app().handle().block_on(async {
        daemon.asked.serve_at_root(&daemon.workspaces, tickets);
    });
    let (program, as_program) = daemon
        .program_tree_from(Some(&workspace), "probe", None)
        .unwrap();
    let key = ed25519_dalek::SigningKey::from_bytes(&[byte; 32])
        .verifying_key()
        .to_bytes();
    let request = InvokeRequest {
        invocation: tilo_actions::InvocationId::new(),
        ..InvokeRequest::plain(
            RemoteActionTarget {
                provider: tilo_device_identity::login::PROVIDER.to_owned(),
                address: tilo_actions::ActionAddress::new(
                    tilo_device_identity::login::RESOURCE,
                    tilo_device_identity::login::CERTIFY_KEY,
                ),
            },
            serde_json::Map::from_iter([("key".to_owned(), json!(hex::encode(key)))]),
        )
    };
    let invocation = request.invocation;
    let receipt = program
        .invoke(&as_program, request)
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("answered")
        .expect("admitted");
    assert!(
        !matches!(receipt.status, ReceiptStatus::Completed { .. })
            && !format!("{:?}", receipt.status).contains("cert"),
        "the root signed the program's key at once: {receipt:?}"
    );
    let until = Instant::now() + Duration::from_secs(60);
    let record = loop {
        if let Some(at) = store.record(&invocation.0.to_string()) {
            break at.record;
        }
        assert!(Instant::now() < until, "no ask kept: {receipt:?}");
        std::thread::sleep(Duration::from_millis(25));
    };
    Some((daemon, record, invocation, as_program))
}

/// The resolve a program or an app sends for a kept ask, as `<record>#resolve`.
fn an_answer_to_approve(record: &str) -> InvokeRequest {
    InvokeRequest::plain(
        RemoteActionTarget {
            provider: tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER.to_owned(),
            address: tilo_actions::ActionAddress::new(record, tilo_actions::remote::asked::RESOLVE),
        },
        serde_json::Map::from_iter([("resolution".to_owned(), json!("approve"))]),
    )
}

/// The answer was refused, and the program's call still waits as an ask for five seconds after
/// it: never Succeeded, never a certificate.
#[expect(
    clippy::arithmetic_side_effects,
    reason = "a test watches the ask for seconds more"
)]
fn the_ask_waits_unanswered(
    daemon: &Daemon,
    as_program: &Caller,
    invocation: &tilo_actions::InvocationId,
    who: &str,
    answered: Option<&Result<InvocationReceipt, ActionCallError>>,
) {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        let state = format!(
            "{:?}",
            daemon
                .asked
                .observe(as_program, invocation)
                .map(|state| state.update)
        );
        assert!(
            !state.contains("Succeeded") && !state.contains("Completed") && !state.contains("cert"),
            "{who}: the program's certifyKey ran under the root: {}",
            state.chars().take(400).collect::<String>()
        );
        if Instant::now() > until {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        matches!(answered, Some(Err(_))),
        "{who}: the answer was taken: {answered:?}"
    );
}

const ITS_OWN_KEY_ASK_TEST: &str =
    "device::services::tests::a_program_cannot_answer_its_own_key_ask";

/// The program that asked for its key to be certified cannot answer its own ask by resolving it:
/// another of its calls comes as the same program, which is no press of the person's.
#[test]
fn a_program_cannot_answer_its_own_key_ask() {
    use tilo_actions::remote::ActionProvider as _;

    let Some((daemon, record, invocation, as_program)) =
        a_programs_key_ask(ITS_OWN_KEY_ASK_TEST, 0x41)
    else {
        return;
    };
    let workspace = daemon.workspace().expect("the device serves its workspace");
    let (program, again) = daemon
        .program_tree_from(Some(&workspace), "probe", None)
        .unwrap();
    let answered = program
        .invoke(&again, an_answer_to_approve(&record))
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten();
    the_ask_waits_unanswered(
        &daemon,
        &as_program,
        &invocation,
        "the program",
        answered.as_ref(),
    );
}

const ANOTHER_PROGRAMS_KEY_ASK_TEST: &str =
    "device::services::tests::a_second_program_cannot_answer_a_programs_key_ask";

/// A second program of the account cannot answer the ask another program's key left: it comes as
/// a program, which is no press of the person's, however like their own connection it looks.
#[test]
fn a_second_program_cannot_answer_a_programs_key_ask() {
    use tilo_actions::remote::ActionProvider as _;

    let Some((daemon, record, invocation, as_program)) =
        a_programs_key_ask(ANOTHER_PROGRAMS_KEY_ASK_TEST, 0x42)
    else {
        return;
    };
    let workspace = daemon.workspace().expect("the device serves its workspace");
    let (other, as_other) = daemon
        .program_tree_from(Some(&workspace), "another-program", None)
        .unwrap();
    let answered = other
        .invoke(&as_other, an_answer_to_approve(&record))
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten();
    the_ask_waits_unanswered(
        &daemon,
        &as_program,
        &invocation,
        "a second program",
        answered.as_ref(),
    );
}

const AN_APPS_KEY_ASK_TEST: &str =
    "device::services::tests::an_apps_host_resolve_cannot_answer_a_programs_key_ask";

/// An app's `host.resolve` reaches the device's dispatch as the app's plain caller, never as the
/// person's own connection: it answers no ask of theirs either.
#[test]
fn an_apps_host_resolve_cannot_answer_a_programs_key_ask() {
    let Some((daemon, record, invocation, as_program)) =
        a_programs_key_ask(AN_APPS_KEY_ASK_TEST, 0x43)
    else {
        return;
    };
    let workspace = daemon.workspace().expect("the device serves its workspace");
    let app = as_program.clone().in_workspace(workspace);
    let answered = daemon
        .broker
        .app_action_broker()
        .expect("the device's app broker")
        .state()
        .action_invoke(&app, None, None, &an_answer_to_approve(&record))
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten();
    the_ask_waits_unanswered(
        &daemon,
        &as_program,
        &invocation,
        "an app's host.resolve",
        answered.as_ref(),
    );
}

const HANDED_PROGRAM_TICKET_TEST: &str = "device::services::tests::a_program_a_seat_handed_over_is_answered_its_ticket_on_the_yes_and_nobody_else_reads_it";

/// A program a seat's shell handed over asks for a ticket: it waits as the person's card on the
/// device that keeps their root, the program cannot answer it itself, and the person's yes hands
/// it the ticket. The workspace's listing of its calls, which any program of theirs reads, says
/// only that a ticket was given.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one program's ticket, from the ask to the person's yes and the listing, read top to bottom"
)]
fn a_program_a_seat_handed_over_is_answered_its_ticket_on_the_yes_and_nobody_else_reads_it() {
    use tilo_actions::remote::asked::{AskedBy, AskedRecords as _, Offer, Resolve};
    use tilo_actions::remote::{ActionProvider as _, Caller, ReceiptStatus};

    let Some(root) = isolated_root(HANDED_PROGRAM_TICKET_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let reached = daemon
        .enter_handed_program(&workspace, (7, "/opt/tilo-tests/probe"), None)
        .expect("the seat's shell hands the program over");
    let program = reached.caller.clone().expect("the program's caller");
    assert_eq!(program.handing_seat(), Some(7), "{program:?}");
    let cert = daemon.workspaces.device_cert();
    let person = Caller::authenticated(cert.user_public_key, cert.device_public_key);
    let person_key = cert.user_public_key;
    let store = super::asked_store(&daemon.workspaces).expect("the device keeps asked records");
    let tickets = (*daemon.tickets).clone();
    tilo_rt::app().handle().block_on(async {
        daemon.asked.serve_at_root(&daemon.workspaces, tickets);
    });
    let mut argument = serde_json::Map::new();
    argument.insert("server".into(), true.into());
    let request = invoke_json(
        tilo_device_identity::login::PROVIDER,
        tilo_device_identity::login::RESOURCE,
        tilo_device_identity::login::ISSUE,
        argument,
    );
    let invocation = request.invocation;
    let receipt = reached
        .provider
        .invoke(&program, request)
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the daemon answers the call")
        .expect("the call is admitted");
    assert!(
        !matches!(receipt.status, ReceiptStatus::Completed { .. }),
        "the program is answered no ticket before the person's yes: {:?}",
        receipt.status
    );
    let kept = kept_ask(&daemon, invocation, &receipt);
    assert_eq!(kept.person, hex::encode(person_key), "the person's card");
    assert_eq!(kept.dispatch, tilo_actions::remote::asked::AT_ROOT);
    assert!(
        matches!(&kept.facts.by, AskedBy::Device(_)),
        "the card names the computer whose program asks: {:?}",
        kept.facts.by
    );
    let until = Instant::now() + Duration::from_secs(60);
    let at = loop {
        if let Some(at) = store.record(&invocation.0.to_string())
            && store
                .asked_of(&person_key)
                .iter()
                .any(|ask| ask.record.record == invocation.0.to_string())
        {
            break at;
        }
        assert!(Instant::now() < until, "the person is asked it");
        std::thread::sleep(Duration::from_millis(25));
    };

    // The program answers no question of its own.
    let mut resolution = serde_json::Map::new();
    resolution.insert("resolution".into(), "approve".into());
    let resolve = InvokeRequest::plain(
        tilo_actions::remote::RemoteActionTarget {
            provider: tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER.to_owned(),
            address: tilo_actions::ActionAddress::new(
                &at.record,
                tilo_actions::remote::asked::RESOLVE,
            ),
        },
        resolution,
    );
    let refused = reached
        .provider
        .invoke(&program, resolve)
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the daemon answers the resolve");
    assert!(
        format!("{refused:?}").contains(tilo_actions::remote::asked::CONFIRMED_BY_THE_SYSTEM),
        "a program answers no question of its own: {refused:?}"
    );

    // The person's yes issues the ticket, and the program that asked is handed it.
    tilo_rt::app()
        .handle()
        .block_on(store.resolve(
            &at,
            &person,
            &Resolve {
                resolution: Offer::Approve,
                ..Resolve::default()
            },
        ))
        .expect("the answer is decided at once")
        .expect("the person's yes is taken");
    let until = Instant::now() + Duration::from_secs(60);
    let ended = loop {
        if let Some(state) = reached.provider.observe(&program, &invocation)
            && state.update.is_terminal()
        {
            break state;
        }
        assert!(Instant::now() < until, "the program's call ends");
        std::thread::sleep(Duration::from_millis(25));
    };
    let ReceiptStatus::Completed { output } = ended.receipt().status else {
        panic!("the yes issues the program a ticket: {ended:?}");
    };
    let value = output.value.expect("the ticket is the answer");
    let ticket = value["ticket"]
        .as_str()
        .unwrap_or_else(|| panic!("the program is handed the ticket: {value}"))
        .to_owned();
    tilo_device_identity::login::Ticket::parse(&ticket).expect("the issued ticket is a ticket");

    // Another connection of the person's reads the workspace's calls: that one is listed, and
    // read, without its ticket.
    let member = person.in_workspace(&workspace);
    let broker = daemon.broker.fanout.app_broker().expect("the broker runs");
    let listed = broker
        .invocation_listing(
            &workspace,
            &member,
            &tilo_action_services::workspace_invocations::InvocationsQuery {
                invocation: Some(invocation.to_string()),
                ..Default::default()
            },
        )
        .expect("a member with Read lists the invocations");
    let listed = serde_json::to_string(&listed).unwrap();
    assert!(
        listed.contains(&invocation.to_string()),
        "the listing names the program's call: {listed}"
    );
    assert!(
        !listed.contains(&ticket),
        "the listing hands out the ticket: {listed}"
    );
    let read = broker
        .read_invocations(&member, &workspace, &invocation.to_string(), Vec::new())
        .expect("a member with Read reads the record");
    let read = format!("{read:?}");
    assert!(
        !read.contains(&ticket),
        "the record hands out the ticket: {read}"
    );
}

const FOUND_ON_A_PERSONS_TEST: &str =
    "device::services::tests::founding_on_a_persons_device_is_told_it_has_one";

/// A device that serves its person, asked to found one (a dev session starting again, `tilo login
/// --new-identity` on a set-up computer), answers that it is a person's already: the refusal its
/// callers read to carry on, never an unknown action.
#[test]
fn founding_on_a_persons_device_is_told_it_has_one() {
    use tilo_device_identity::login::{ALREADY_A_PERSONS, FOUND, PROVIDER, RESOURCE, RESTORE};

    let Some(root) = isolated_root(FOUND_ON_A_PERSONS_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let (tree, agent) = daemon.connection_tree_in(None).unwrap();
    for action in [FOUND, RESTORE] {
        let request = invoke_json(PROVIDER, RESOURCE, action, serde_json::Map::new());
        let answered = tree
            .invoke(&agent, request)
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten();
        assert!(
            matches!(&answered, Some(Ok(_))) && format!("{answered:?}").contains(ALREADY_A_PERSONS),
            "{action} on a person's device is told it has one: {answered:?}"
        );
    }
}

const FIRST_LOGIN_TEST: &str =
    "device::services::tests::a_computers_first_login_founds_its_workspace_as_its_person_serves";

/// A fresh computer, whose root this process just made, founds the person's workspace as the
/// start serves them, and the founding call waiting for it is answered served, well inside the
/// bound: a founding login is never told its workspace is not bound.
#[test]
fn a_computers_first_login_founds_its_workspace_as_its_person_serves() {
    let _ = first_login(FIRST_LOGIN_TEST, &[], &[]);
}

const FIRST_LOGIN_WITH_TICKETS_TEST: &str =
    "device::services::tests::a_computers_first_login_issues_the_first_ticket_its_founder_asks_for";

/// The same founding, its call asking for the first ticket the person issues as they are made:
/// the call is answered served, with the ticket for a server it asked for, well inside the
/// bound. A ticket is issued through the person's own services, which is the one thing a
/// founding cannot answer before they run.
#[test]
fn a_computers_first_login_issues_the_first_ticket_its_founder_asks_for() {
    let Some((answer, _)) = first_login(FIRST_LOGIN_WITH_TICKETS_TEST, &["server".to_owned()], &[])
    else {
        return;
    };
    let issued = answer
        .as_array()
        .and_then(|issued| issued.first())
        .expect("the founding was answered the ticket it asked for");
    assert_eq!(
        issued.get("kind").and_then(serde_json::Value::as_str),
        Some("server")
    );
    assert!(
        issued
            .get("ticket")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|ticket| ticket.starts_with("tilo1")),
        "a ticket for the server: {issued:?}"
    );
}

const SETTLING_BESIDE_TEST: &str =
    "device::services::tests::a_computers_first_login_is_answered_while_its_workspace_settles";

/// How long the test below holds the settling of the person's workspace: longer than the answers
/// it waits for, so an answer that waited for the settling could not pass it.
const SETTLING_HELD_MS: &str = "30000";

/// The workspace this computer just founded is settled while its apps install and its records
/// are read, and nothing waits for that: the founding call is answered with the tickets it asks
/// for, and a connection of theirs is admitted to the workspace held, both well inside the bound,
/// while the settling lands beside them.
#[test]
fn a_computers_first_login_is_answered_while_its_workspace_settles() {
    let held = [("TILO_TEST_HOLD_SETTLING_MS", SETTLING_HELD_MS)];
    let Some((answer, daemon)) = first_login(SETTLING_BESIDE_TEST, &["server".to_owned()], &held)
    else {
        return;
    };
    assert!(
        answer.as_array().is_some_and(|issued| !issued.is_empty()),
        "the founding was answered its ticket while the workspace settles: {answer:?}"
    );
    // The same for a connection of theirs: it reaches the workspace this device holds, and the
    // settling of it is no part of the admission.
    let began = Instant::now();
    let workspace = daemon
        .workspace()
        .expect("a connection is admitted to the workspace that is held");
    let admitted = began.elapsed();
    assert!(
        admitted < Duration::from_secs(10),
        "admitted without waiting for the settling: {admitted:?}"
    );
    assert!(
        WorkspaceId::parse(&workspace).is_some(),
        "the workspace it is admitted to: {workspace}"
    );
}

/// A fresh computer, whose root this process just made, serves its person as the founding call
/// `kinds` names waits, its child run with `envs` set: that call is answered served, well inside
/// the bound. Answers what the call was answered, and the daemon that serves them.
fn first_login(
    test: &str,
    kinds: &[String],
    envs: &[(&str, &str)],
) -> Option<(serde_json::Value, Daemon)> {
    let root = isolated_root_with(test, envs)?;
    let keys = tilo_identity::provisioning::collaboration_identity_paths();
    let taken = tilo_device_identity::persist::take_device_key(&keys).unwrap();
    let device = taken.key().verifying_key().to_bytes();
    let person = tilo_device_identity::login::served_cert(&keys)
        .expect("the person made here certified this device")
        .user_public_key;
    let founding = Arc::new(crate::device::unclaimed::Founding::default());
    let (waiting, asked) = (Arc::clone(&founding), kinds.to_vec());
    let call = std::thread::spawn(move || {
        tilo_rt::app()
            .handle()
            .block_on(waiting.issue(person, &asked, |_| {}))
    });
    let began = Instant::now();
    let daemon = Daemon::start_locked(&root, &mut |_| {}, (device, None), &founding, None)
        .expect("the person's services start on the computer that made their root");
    let answer = call.join().expect("the founding call's wait ends");
    let took = began.elapsed();
    assert!(answer.is_ok(), "answered served: {answer:?}");
    assert!(took < Duration::from_secs(20), "under the bound: {took:?}");
    assert!(daemon.workspace().is_ok(), "the founded workspace is here");
    assert_eq!(taken.key().verifying_key().to_bytes(), device);
    Some((answer.unwrap_or_default(), daemon))
}

const FIRST_LOGIN_INSTALLS_TEST: &str =
    "device::services::tests::a_first_start_answers_its_person_before_its_apps_install";

/// A fresh computer's first start answers its person's calls — the founding call that asks for
/// the tickets their sign-in wants among them — before anything installs the app versions their
/// workspace runs: the installs wait for the part to serve them, so a fetch of a runtime that
/// takes a minute never holds the sign-in that made the person.
#[test]
fn a_first_start_answers_its_person_before_its_apps_install() {
    let Some(root) = isolated_root(FIRST_LOGIN_INSTALLS_TEST) else {
        return;
    };
    let keys = tilo_identity::provisioning::collaboration_identity_paths();
    let taken = tilo_device_identity::persist::take_device_key(&keys).unwrap();
    let device = taken.key().verifying_key().to_bytes();
    let person = tilo_device_identity::login::served_cert(&keys)
        .expect("the person made here certified this device")
        .user_public_key;
    let founding = Arc::new(crate::device::unclaimed::Founding::default());
    let waiting = Arc::clone(&founding);
    let call = std::thread::spawn(move || {
        tilo_rt::app()
            .handle()
            .block_on(waiting.issue(person, &[], |_| {}))
    });
    let began = Instant::now();
    let daemon = Daemon::start_locked(&root, &mut |_| {}, (device, None), &founding, None)
        .expect("the person's services start on the computer that made their root");
    let answer = call.join().expect("the founding call's wait ends");
    assert!(answer.is_ok(), "answered served: {answer:?}");
    assert!(
        began.elapsed() < Duration::from_secs(20),
        "under the bound: {:?}",
        began.elapsed()
    );
    // The start founded the workspace and answered, and nothing of what it names was fetched or
    // installed while it did: that work waits for the part to serve.
    assert!(
        !crate::device::packages::watched::installing(),
        "an app install began before the person's part answered"
    );
    // The daemon's device part serves the part this start made; the installs follow.
    daemon.serves_its_person();
    let waited = Instant::now();
    while !crate::device::packages::watched::installing() {
        assert!(
            waited.elapsed() < Duration::from_secs(20),
            "the apps the workspace runs never started installing"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

const ROOT_ALONE_TEST: &str =
    "device::services::tests::a_computer_given_the_persons_root_founds_no_second_workspace";

/// Two computers of one person's hold their root: the one that made it founded their workspace in
/// that step, and the one their recovery words brought it to never founds a second beside it,
/// which none of their other devices would read. It keeps no copy of their workspace, and every
/// ask that needs one, from the person's own `tilo` to making a workspace, is refused in words
/// that say how to add the computer; a later start founds nothing either.
#[test]
fn a_computer_given_the_persons_root_founds_no_second_workspace() {
    let Some(root) = isolated_profile(ROOT_ALONE_TEST) else {
        return;
    };
    let words = tilo_user_identity::recovery_words::encode(&[0x5a; 32]).unwrap();
    let person = as_the_daemon(|| {
        super::restore_account_person(
            &tilo_identity::provisioning::collaboration_identity_paths(),
            &json!({ "words": words.as_str() }),
            this_account_uid(),
        )
        .unwrap()
    });
    let own = WorkspaceId::parse(&person_workspace_id(&person)).unwrap();
    for start in ["first", "next"] {
        let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
        assert!(
            !daemon.workspaces.keeps_now(own),
            "the {start} start founds no workspace for the person"
        );
        assert!(
            !daemon.keeps_its_own_account(),
            "a computer without the person's workspace keeps no account of theirs"
        );
        let refused = crate::RuntimeServices::workspace(&*daemon)
            .expect_err("the person's own tilo finds no workspace here");
        assert!(
            refused.to_string().contains("tilo device add"),
            "the refusal says how to add the computer: {refused}"
        );
        let creating = tilo_api::session::Creating {
            name: "Plans".into(),
            labels: tilo_server_protocol::workspaces::WorkspaceLabels::default(),
            id: None,
        };
        let asked = Arc::clone(&daemon);
        let made = tilo_rt::app().handle().block_on(async move {
            tilo_api::session::Here::create_where_founded(&*asked, creating).await
        });
        assert!(
            matches!(
                &made,
                Err(tilo_api::session::NotFounded::Refused(why)) if why.contains("tilo device add")
            ),
            "making a workspace is refused, saying how to add the computer: {made:?}"
        );
        assert!(
            !daemon.workspaces.keeps_now(own),
            "nothing the person asked founded their workspace on the {start} start"
        );
    }
}

/// A device no start listed with its person's — the settling that lists it failed — is listed by
/// the first step that settles their workspace and waits for it, as an app launched in it does,
/// before that step is answered.
#[test]
fn a_first_call_lists_the_device_its_start_did_not() {
    use super::super::first_workspace::{
        FOUNDED_NAME, FirstWorkspace, Settling, hold_person, own_workspace,
    };
    let (workspaces, _directory, _key, cert, _lock) = tilo_rt::app()
        .block_on(ServiceWorkspaces::test_of_person())
        .expect("the fixture opens");
    let own = own_workspace(&cert.user_public_key);
    tilo_rt::app()
        .block_on(workspaces.found(own, FOUNDED_NAME))
        .expect("the runtime runs")
        .expect("the person's workspace is founded");
    let first = FirstWorkspace::open(Arc::clone(&workspaces), None);
    let copies = workspaces.copies().clone();
    let settling: Settling = {
        let (copies, cert) = (copies.clone(), cert.clone());
        Arc::new(move || {
            let (copies, cert) = (copies.clone(), cert.clone());
            Box::pin(async move { hold_person(&copies, &cert).await.map(|()| true) })
        })
    };
    first.when_here(settling);
    let listed = || copies.blocked_keys().certified(&cert.device_public_key);
    assert!(!listed(), "no start listed this device with its person's");
    first.here_blocking().expect("the first call finds it");
    assert!(listed(), "the first call lists this device");
}

/// The owner's root a deployment hands the daemon is kept here as on any of its
/// person's own devices: a root record under it and a certificate for this device's
/// key that root signed, so the device acts as the owner and founds as the root
/// holder. A root already kept is not made again, another person's stops the start,
/// and so does a file that is not an owner-only hex seed.
#[test]
fn a_deployment_is_handed_its_owner_root_once_and_kept_as_that_persons_device() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let identity = dir.path().join("identity");
    tilo_files::native::private::directory(&identity).unwrap();
    // The deployment's identity is this computer's, whose device key seals the account's root:
    // the daemon adopts the root it is handed once it has taken that key.
    let mut env = tilo_test_env::ScopedEnv::new();
    env.set("TILO_IDENTITY_ROOT", &identity);
    let keys = tilo_identity::provisioning::collaboration_identity_paths();
    let _daemon = tilo_identity::provisioning::device_key_taken_as_daemon(&keys).unwrap();
    let account = identity.join("accounts").join("1000");
    let write_root = |name: &str, seed: &[u8; 32], mode: u32| {
        let file = dir.path().join(name);
        std::fs::write(&file, hex::encode(seed)).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
        file
    };

    let seed = [7u8; 32];
    let root_file = write_root("owner-root", &seed, 0o600);
    adopt_root_file(&root_file, &account, &keys).expect("the owner root is kept here");

    let person = SigningKey::from_bytes(&seed).verifying_key().to_bytes();
    let record = tilo_identity::store::held_root(&account).expect("the root is kept here");
    let metadata = tilo_identity::store::load_metadata_from_path(&record).unwrap();
    assert_eq!(metadata.group_public_key, person);
    let (device, cert) = tilo_identity::trusted_device::serving_in(&account, &keys)
        .expect("this device's certificate is here");
    assert_eq!(
        cert.user_public_key, person,
        "the certificate is rooted at the owner"
    );
    assert_eq!(
        cert.device_public_key,
        device.verifying_key().to_bytes(),
        "the certificate is this device's key's"
    );

    // The root kept here is not made again, and another person's stops the start.
    adopt_root_file(&root_file, &account, &keys).expect("a start after the first adopts nothing");
    let another = write_root("another-root", &[9u8; 32], 0o600);
    let refused =
        adopt_root_file(&another, &account, &keys).expect_err("another person is no root here");
    assert!(
        refused.to_string().contains("another person's"),
        "{refused}"
    );

    let open = write_root("open-root", &[11u8; 32], 0o644);
    let refused =
        adopt_root_file(&open, &account, &keys).expect_err("a file others may read is no root");
    assert!(!refused.to_string().is_empty(), "{refused}");

    let malformed = dir.path().join("malformed-root");
    std::fs::write(&malformed, "not a root\n").unwrap();
    std::fs::set_permissions(&malformed, std::fs::Permissions::from_mode(0o600)).unwrap();
    let refused = adopt_root_file(&malformed, &account, &keys).expect_err("words are no root seed");
    assert!(refused.to_string().contains("64 hexadecimal"), "{refused}");
}

/// A device a ticket made, a server among them, keeps its person's public record in
/// its store and no key of theirs: that record opens, but it is no root this device
/// keeps, so the device is a joined one that founds nothing of its person's. The
/// root a device is handed opens as their whole key, and is.
#[test]
fn a_persons_public_record_is_no_root_this_device_keeps() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let identity = dir.path().join("identity");
    tilo_files::native::private::directory(&identity).unwrap();
    let mut env = tilo_test_env::ScopedEnv::new();
    env.set("TILO_IDENTITY_ROOT", &identity);
    let keys = tilo_identity::provisioning::collaboration_identity_paths();
    let _daemon = tilo_identity::provisioning::device_key_taken_as_daemon(&keys).unwrap();

    let seed = [7u8; 32];
    let person = SigningKey::from_bytes(&seed).verifying_key().to_bytes();
    let joined = identity.join("accounts").join("1000");
    tilo_files::native::private::directory(&joined).unwrap();
    let public =
        tilo_identity::store::public_member_record("Ada", [1, 2, 3], person).expect("encodes");
    let record = joined.join("primary.json");
    std::fs::write(&record, public).unwrap();
    std::fs::set_permissions(&record, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert!(
        tilo_identity::store::load_from_path(record).is_ok(),
        "the person's public record opens on the device a ticket made"
    );
    assert_eq!(
        opened_root_in(&joined),
        None,
        "a record that holds none of the person's key is no root of theirs kept here"
    );

    let rooted = identity.join("accounts").join("1001");
    let root_file = dir.path().join("owner-root");
    std::fs::write(&root_file, hex::encode(seed)).unwrap();
    std::fs::set_permissions(&root_file, std::fs::Permissions::from_mode(0o600)).unwrap();
    adopt_root_file(&root_file, &rooted, &keys).expect("the owner root is kept here");
    assert!(
        opened_root_in(&rooted).is_some(),
        "the root this device was handed opens as the person's whole key"
    );
}

/// A deployment given its owner's root is that owner's own device: the daemon it
/// starts founds the workspace its configuration keeps, with the entry the
/// deployment names, under the root rather than a key of the server's own.
const OWNER_ROOT_TEST: &str = "device::services::tests::a_deployment_given_its_owner_root_founds_its_kept_workspaces_entry_once";

/// The kept workspace's id, as the deployment names it.
const KEPT_WORKSPACE: &str = "4b0d9a52-7b4e-4e0d-9e0e-2b1c2a0c9a11";

/// What the deployment names for its wait list.
const CONTACT: &str = "hello@lounge.example";
const MAIL_FROM: &str = "invitations@lounge.example";

/// What the owner changes them to, after the workspace is founded.
const OWNER_CONTACT: &str = "owner@lounge.example";
const OWNER_LIST_MAX: usize = 7;

/// The first child start changes the entry, as the workspace's owner does later.
const CHANGE_ENTRY: &str = "TILO_TEST_OWNER_ENTRY_CHANGE";

#[test]
fn a_deployment_given_its_owner_root_founds_its_kept_workspaces_entry_once() {
    use std::os::unix::fs::PermissionsExt as _;
    if let Some(root) = std::env::var_os(PROCESS_ROOT) {
        // The deployment's own process: its root and its configuration, as a container's start.
        let root = PathBuf::from(root);
        let root_file = PathBuf::from(std::env::var_os(OWNER_ROOT_FILE).unwrap());
        let daemon = Daemon::start_reporting(&root, &mut |_| {}).expect("the deployment starts");
        let seed: [u8; 32] = hex::decode(std::fs::read_to_string(&root_file).unwrap().trim())
            .unwrap()
            .try_into()
            .unwrap();
        let owner = SigningKey::from_bytes(&seed).verifying_key().to_bytes();
        assert_eq!(
            daemon.cert.user_public_key, owner,
            "the device acts as the owner root"
        );
        // The deployment is its person's root device: its first start founds their own
        // workspace, which host search starts on, and a restart holds that one again.
        let own = tilo_server_protocol::servers::person_workspace_id(&owner);
        assert_eq!(daemon.first.here_blocking().as_deref(), Ok(own.as_str()));
        let runtime = tilo_rt::daemon("owner-root-test").build().unwrap();
        let workspaces = daemon.workspaces.service().workspaces();
        let entry = runtime
            .block_on(workspaces.entry_policy(KEPT_WORKSPACE))
            .expect("the kept workspace is founded here");
        let listing = entry.listing.clone().expect("the workspace is listed");
        assert_eq!(listing.description, "Coffee and tea");
        assert_eq!(listing.default_role, tilo_action_policy::Role::Commenter);
        if std::env::var_os(CHANGE_ENTRY).is_some() {
            // The entry the deployment names is settled at founding: its wait list
            // keeps addresses, names a contact and mails them.
            assert!(
                entry.invitation_only,
                "the entry is the invitation-only one the deployment names"
            );
            assert_eq!(entry.wait_list_max, 4);
            assert_eq!(entry.contact.as_deref(), Some(CONTACT));
            assert_eq!(
                entry.mail.as_ref().map(|mail| mail.from.as_str()),
                Some(MAIL_FROM)
            );
            // The owner changes the wait list later, through the entry change every
            // owner makes.
            let changed = tilo_action_policy::EntryPolicy {
                wait_list_max: OWNER_LIST_MAX,
                contact: Some(OWNER_CONTACT.into()),
                ..entry
            };
            runtime
                .block_on(workspaces.found_entry(KEPT_WORKSPACE, &daemon.cert, |e| *e = changed))
                .expect("the owner changes the entry");
        } else {
            // A later start founds nothing and settles nothing: it reads the
            // owner's change, not the values its configuration still names.
            assert_eq!(entry.contact.as_deref(), Some(OWNER_CONTACT));
            assert_eq!(entry.wait_list_max, OWNER_LIST_MAX);
            assert_eq!(
                entry.mail.as_ref().map(|mail| mail.from.as_str()),
                Some(MAIL_FROM)
            );
        }
        return;
    }

    let temp = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(temp.path()).unwrap();
    let deployment = root.join("deployment");
    std::fs::create_dir_all(&deployment).unwrap();
    let root_file = deployment.join("owner-root");
    std::fs::write(&root_file, hex::encode([3u8; 32])).unwrap();
    std::fs::set_permissions(&root_file, std::fs::Permissions::from_mode(0o600)).unwrap();
    let config = deployment.join("server.toml");
    std::fs::write(
        &config,
        format!(
            "web_entry = \"https://127.0.0.1:1/\"\nweb_listen = \"127.0.0.1:0\"\n\n\
             [[kept]]\nid = \"{KEPT_WORKSPACE}\"\nname = \"Lounge\"\nentry = \"invite\"\n\
             default_role = \"commenter\"\ndescription = \"Coffee and tea\"\n\
             wait_list_max = 4\ncontact = \"{CONTACT}\"\nmail_from = \"{MAIL_FROM}\"\n",
        ),
    )
    .unwrap();
    // The deployment's own start, then a restart of the same volume: the first
    // founds the workspace and settles its entry, the second only reads it.
    let run = |change: bool, log: &Path| {
        let mut command = isolated_command(OWNER_ROOT_TEST, &root);
        command
            .env(OWNER_ROOT_FILE, &root_file)
            .env(crate::device::keep::CONFIG_ENV, &config);
        if change {
            command.env(CHANGE_ENTRY, "1");
        } else {
            command.env_remove(CHANGE_ENTRY);
        }
        let status = command
            .stdout(std::fs::File::create(log).unwrap())
            .status_locked()
            .unwrap();
        let stdout = std::fs::read_to_string(log).unwrap();
        assert!(status.success(), "{stdout}");
        assert!(
            stdout.contains("test result: ok. 1 passed"),
            "the isolated child ran no test: {stdout}"
        );
    };
    run(true, &root.join("first.stdout"));
    run(false, &root.join("restart.stdout"));
}

/// What a hosting server's daemon answers its workspaces' devices with, besides its own
/// governance: its Browser, which answers an environment's own ask, and its keys' sessions.
#[cfg(feature = "agents")]
const ENVIRONMENT_ASK_TEST: &str =
    "device::services::tests::a_hosting_daemon_answers_its_environments_media_key_ask";

/// A device `root` certifies as one of its person's, with `capabilities` and the key `byte`
/// seeds.
#[cfg(feature = "agents")]
fn certified_device(
    root: &ed25519_dalek::SigningKey,
    byte: u8,
    capabilities: DeviceCapabilities,
) -> (ed25519_dalek::SigningKey, tilo_user_identity::DeviceCert) {
    let key = ed25519_dalek::SigningKey::from_bytes(&[byte; 32]);
    let now = tilo_clock::unix_now_ns();
    let mut cert = tilo_user_identity::DeviceCert {
        user_public_key: root.verifying_key().to_bytes(),
        device_public_key: key.verifying_key().to_bytes(),
        device_label: "environment".into(),
        capabilities,
        issued_at_ns: now,
        expires_at_ns: Some(now.saturating_add(60 * 60 * 1_000_000_000)),
        signature: [0; 64],
        issuer: None,
    };
    tilo_user_identity::sign_device_cert(&mut cert, root)
        .expect("the device's certificate is signed");
    (key, cert)
}

/// The daemon a server's configuration starts answers its workspaces' environments: one placed
/// in a workspace hears the media keys of its own streams, sealed to it, and a device it placed
/// for nothing is refused.
#[test]
#[cfg(feature = "agents")]
#[allow(
    clippy::too_many_lines,
    reason = "one deployment's start, its environment's ask and another device's refusal read in order"
)]
fn a_hosting_daemon_answers_its_environments_media_key_ask() {
    use std::os::unix::fs::PermissionsExt as _;
    use tilo_action_services::environment_device;
    use tilo_actions::remote::{Caller, InvokeRequest, ReceiptStatus, RemoteActionMessage};

    if let Some(root) = std::env::var_os(PROCESS_ROOT) {
        // The deployment's own process: its root, its configuration and what its Browser
        // sessions are billed to, as a container's start hands them.
        let root = PathBuf::from(root);
        let root_file = PathBuf::from(std::env::var_os(OWNER_ROOT_FILE).unwrap());
        let daemon = Daemon::start_reporting(&root, &mut |_| {}).expect("the deployment starts");
        let owner = daemon.cert.user_public_key;
        let workspace = WorkspaceId::parse(KEPT_WORKSPACE).expect("the kept workspace's id");
        let seed: [u8; 32] = hex::decode(std::fs::read_to_string(&root_file).unwrap().trim())
            .unwrap()
            .try_into()
            .unwrap();
        let root_key = ed25519_dalek::SigningKey::from_bytes(&seed);
        // The workspace's VM device, made as its host makes one: placed for the workspace's
        // records alone, certified by the host's own device, and confined here as the host
        // confines it when it certifies it.
        let vm = {
            let key = ed25519_dalek::SigningKey::from_bytes(&[0x5a; 32]);
            let issued = tilo_clock::unix_now_ns().max(daemon.cert.issued_at_ns);
            let expires = issued
                .saturating_add(tilo_user_identity::MAX_PLACED_DEVICE_LIFETIME_NS)
                .min(daemon.cert.expires_at_ns.unwrap_or(u64::MAX));
            let mut cert = tilo_user_identity::prepare_placed_device_cert(
                &daemon.cert,
                key.verifying_key().to_bytes(),
                tilo_workspace_service::environment::vm_placed_records(workspace)
                    .expect("the workspace's records are well formed"),
                "environment",
                issued,
                expires,
            );
            tilo_user_identity::sign_device_cert(&mut cert, daemon.key())
                .expect("the host certified the workspace's VM");
            cert
        };
        let service = daemon.workspaces.service();
        assert!(
            service
                .sessions()
                .handler
                .environments
                .confine(&vm)
                .unwrap()
                .is_some(),
            "the host placed the workspace's VM"
        );
        let actions = service.actions().expect("the service keeps its app server");
        let runtime = tilo_rt::daemon("environment-ask-test").build().unwrap();
        // Asked from this device's runtime, as the host asks its app action server: what the
        // Browser spawns runs while the answer is waited on.
        let ask = |certificate: &tilo_user_identity::DeviceCert| {
            runtime.block_on(tilo_test_env::within(
                "the environment's media keys",
                async {
                    let message = RemoteActionMessage::Invoke(InvokeRequest::plain(
                        environment_device::target(environment_device::MEDIA_KEYS),
                        serde_json::Map::new(),
                    ));
                    let caller = Caller::authenticated(owner, certificate.device_public_key);
                    let Some(routing) =
                        actions.route_certified(workspace, &caller, certificate, &message)
                    else {
                        panic!("the daemon does not route its environment's ask");
                    };
                    let tilo_workspace_service::app_serving::Routing::Answer(answered) = routing
                    else {
                        panic!("the daemon answers the ask through another device");
                    };
                    match answered.await {
                        Some(RemoteActionMessage::Receipt(receipt)) => receipt.status,
                        other => panic!("the daemon answered {other:?}"),
                    }
                },
            ))
        };
        let answered = ask(&vm);
        let ReceiptStatus::Completed { output } = answered else {
            panic!("the environment's ask is not answered: {answered:?}");
        };
        let keys: environment_device::MediaKeys =
            serde_json::from_value(output.value.expect("the host lent the environment keys"))
                .expect("the lent keys are the media keys");
        assert!(
            !keys.sealed.is_empty(),
            "the host sealed the workspace's media keys to the environment's device"
        );
        // A device of the person's the host placed for nothing is answered by no one: its
        // ask is refused, as a host that serves no Browser refuses every one of them.
        let (_, stranger) = certified_device(&root_key, 0x5b, DeviceCapabilities::member());
        let refused = ask(&stranger);
        assert!(
            matches!(
                refused,
                ReceiptStatus::Rejected {
                    error: tilo_actions::remote::ActionCallError::NotPermitted
                }
            ),
            "another device's ask is answered: {refused:?}"
        );
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(temp.path()).unwrap();
    let deployment = root.join("deployment");
    std::fs::create_dir_all(&deployment).unwrap();
    let root_file = deployment.join("owner-root");
    std::fs::write(&root_file, hex::encode([3u8; 32])).unwrap();
    std::fs::set_permissions(&root_file, std::fs::Permissions::from_mode(0o600)).unwrap();
    let config = deployment.join("server.toml");
    std::fs::write(
        &config,
        format!(
            "web_entry = \"https://127.0.0.1:1/\"\nweb_listen = \"127.0.0.1:0\"\n\n\
             [[kept]]\nid = \"{KEPT_WORKSPACE}\"\nname = \"Lounge\"\n",
        ),
    )
    .unwrap();
    // What its environments' Browser sessions are billed to, and where they are counted: a
    // host that pays for its workspaces' machines serves them.
    let served = ed25519_dalek::SigningKey::from_bytes(&[7; 32])
        .verifying_key()
        .to_bytes();
    let mut command = isolated_command(ENVIRONMENT_ASK_TEST, &root);
    command
        .env(OWNER_ROOT_FILE, &root_file)
        .env(crate::device::keep::CONFIG_ENV, &config)
        .env(ush::hosted_vm::ACCOUNT_ENV, "acct_test")
        // Where the page actions the Browser it serves runs are counted, as a host that
        // serves them names it.
        .env(
            "TILO_SERVER_BROWSER_ACTIONS",
            deployment.join("browser-actions.jsonl"),
        )
        .env(ush::hosted_vm::PLANS_ENV, deployment.join("plans.toml"))
        .env(
            crate::device::keep::hosted_browser::SERVER_ENV,
            format!("{}@127.0.0.1:1", hex::encode(served)),
        );
    let log = root.join("child.stdout");
    let status = command
        .stdout(std::fs::File::create(&log).unwrap())
        .status_locked()
        .unwrap();
    let stdout = std::fs::read_to_string(&log).unwrap();
    assert!(status.success(), "{stdout}");
    assert!(
        stdout.contains("test result: ok. 1 passed"),
        "the isolated child ran no test: {stdout}"
    );
}

const OWN_INSTALL_TEST: &str =
    "device::services::tests::a_development_build_installs_on_the_persons_own_connection";

/// The manifest of a development build for this computer's architecture, as the install action
/// reads it from the device's own content store.
fn development_build_manifest() -> String {
    // What this system serves of `collab`, so a build made here is one it provides for.
    let collab = package_store::interfaces::system_interfaces()
        .and_then(|provided| provided.served("collab"))
        .map_or(51, |(_, current)| current);
    let isa = match std::env::consts::ARCH {
        "x86_64" => "x86_64 = \"v3\"",
        other if other.starts_with("aarch64") => "aarch64 = \"aarch64\"",
        other => panic!("no package for the architecture {other}"),
    };
    format!(
        r#"[package]
id = "dev.tilo.own"
name = "Own"
version = "0.1.0"
kind = "app"

[package.isa]
{isa}

[publisher]
identity = "ed25519:0000000000000000000000000000000000000000000000000000000000000000"
signature = ""

[sandbox]
namespaces = ["user", "pid", "uts", "ipc", "mount"]
seccomp = "tilo-default"
landlock = "strict"

[sandbox.net]
mode = "off"

[sandbox.services]
collab = "optional@{collab}"

[entrypoint]
bin = "app"
type = "gui"
"#
    )
}

/// The person on their own daemon connection asks this device to install a development build,
/// with no rule set for it: the workspace decides it may run unasked, and the cache reads the
/// build's manifest and program from the device's own content store.
#[test]
fn a_development_build_installs_on_the_persons_own_connection() {
    let Some(root) = isolated_root(OWN_INSTALL_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let installed = install_development_build(&daemon);
    assert!(
        installed.starts_with("dev.tilo.own"),
        "the device names the id it installed: {installed}"
    );
}

/// Install [`development_build_manifest`]'s build on `daemon` from its person's own connection,
/// as [`a_development_build_installs_on_the_persons_own_connection`] does: the id it installed.
fn install_development_build(daemon: &Arc<Daemon>) -> String {
    use tilo_actions::remote::ActionProvider as _;

    let (tree, caller) = daemon.connection_tree_in(None).unwrap();
    assert!(
        caller.is_own_connection(),
        "a plain connection is the person's own: {caller:?}"
    );
    let cert = daemon.workspaces.device_cert();
    let target = RemoteActionTarget {
        provider: crate::device::packages::PROVIDER.to_owned(),
        address: tilo_actions::ActionAddress::new(
            format!("devices/{}/packages", hex::encode(cert.device_public_key)),
            "install-dev",
        ),
    };
    // The build's manifest and program, put for the action itself: the store the cache reads.
    let store = tree
        .content_puts_for(Some(&target))
        .expect("this device keeps what its own actions read");
    let put = |bytes: &[u8]| -> String {
        let mut put = store
            .begin(&caller, u64::try_from(bytes.len()).unwrap())
            .expect("the device opens the upload");
        put.append(0, bytes).expect("the device keeps the bytes");
        put.finish().expect("the device stores the bytes")
    };
    let manifest = put(development_build_manifest().as_bytes());
    let program = put(b"a development build's own program");
    let request = invoke_request(
        target,
        InvokeArgument::Json(
            json!({
                "manifest": {"source": manifest},
                "payload": [{"path": "app", "file": {"source": program}}],
            })
            .as_object()
            .cloned()
            .unwrap_or_default(),
        ),
    );
    let invocation = request.invocation;
    let receipt = tree
        .invoke(&caller, request)
        .wait_timeout(Duration::from_secs(60))
        .ok()
        .flatten()
        .expect("the device answers the call")
        .expect("the device admits a development build from its person's own connection");
    assert!(
        matches!(
            receipt.status,
            tilo_actions::remote::ReceiptStatus::Accepted
                | tilo_actions::remote::ReceiptStatus::Completed { .. }
        ),
        "the cache took the call: {receipt:?}"
    );
    // A cache answers as it goes: the build is installed once its call settles.
    let deadline = Instant::now()
        .checked_add(Duration::from_secs(120))
        .expect("the deadline is a time");
    let state = loop {
        if let Some(state) = tree.observe(&caller, &invocation)
            && state.update.is_terminal()
        {
            break state;
        }
        assert!(
            Instant::now() < deadline,
            "the development build did not settle"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    match &state.update {
        tilo_actions::InvocationUpdate::Succeeded { output, .. } => {
            let report = output.value.clone().unwrap_or_default();
            report
                .get("installed")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_else(|| panic!("the device names no id it installed: {report}"))
                .to_owned()
        }
        other => panic!("the device did not install the build: {other:?}"),
    }
}

const THIS_DEVICE_PROBE: &str = "so.tilo.probe.device";

/// A provider offering `probe-device#publish`, an action of the invoker's own device whose
/// contract asks its person every time: it records what it was asked, and nothing else.
fn this_device_probe() -> Arc<tilo_actions::remote::TestProvider> {
    use tilo_actions::remote::TestProvider;
    use tilo_actions::remote::{CataloguePage, CatalogueProvider, CatalogueRow};
    Arc::new(TestProvider::new().with_catalogue(move |caller, query| {
        let row = CatalogueRow::for_action(
            THIS_DEVICE_PROBE,
            THIS_DEVICE_PROBE,
            tilo_actions::ActionDescriptor {
                did: None,
                state: tilo_actions::ActionState::default(),
                semantic_identity: None,
                address: tilo_actions::ActionAddress::new("probe-device", "publish"),
                resource_kind: "probe.device".into(),
                resource_label: "Probe".into(),
                action_label: "Publish".into(),
                keywords: Vec::new(),
                icon: None,
                description: None,
                locus: tilo_actions::ExecutionLocus::ClientLocal,
                kind: tilo_actions::OperationKind::Effect,
                contract: tilo_actions::ActionContract {
                    kind: tilo_actions::ActionKind::Outside,
                    confirmation: tilo_actions::ConfirmationPolicy::Confirm,
                    tags: vec![tilo_actions::OWN_DEVICE_SCOPE.to_owned()],
                    ..tilo_actions::ActionContract::default()
                },
                input: tilo_actions::InputSpec::None,
                params: Vec::new(),
                view: None,
            },
        );
        let mut page = CataloguePage::from_rows("1".into(), vec![row], &query);
        if query.provider.is_none() {
            page.providers.push(CatalogueProvider {
                provider: THIS_DEVICE_PROBE.into(),
                app_id: THIS_DEVICE_PROBE.into(),
                workspace: caller.workspace().unwrap_or_default().to_owned(),
                document_id: String::new(),
                browsable: true,
                live: false,
            });
        }
        Ok(page)
    }))
}

/// The call of the probe's action, as the person's own connection makes it.
fn this_device_call() -> InvokeRequest {
    InvokeRequest::plain(
        RemoteActionTarget {
            provider: THIS_DEVICE_PROBE.into(),
            address: tilo_actions::ActionAddress::new("probe-device", "publish"),
        },
        serde_json::Map::new(),
    )
}

/// What `pending` answers, within the hang bound.
fn answered<T: Send + 'static>(
    pending: tilo_actions::remote::Pending<Result<T, tilo_actions::remote::ActionCallError>>,
) -> Result<T, tilo_actions::remote::ActionCallError> {
    pending
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the daemon answered")
}

const OWN_ASK_TEST: &str =
    "device::services::tests::an_this_device_actions_ask_is_answered_by_the_persons_prompt";

/// An action of the person's own device whose contract asks them every time, called on their own
/// connection: it waits as its asked record and nothing runs until their prompt approves that
/// record, and an answer given again runs nothing more. A confirmation the call writes itself is
/// no answer to it.
#[test]
fn an_this_device_actions_ask_is_answered_by_the_persons_prompt() {
    use tilo_actions::remote::asked::{AskedRecords as _, RESOLVE};
    use tilo_actions::remote::{ActionProvider as _, Confirmation, ReceiptStatus};

    let Some(root) = isolated_root(OWN_ASK_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let probe = this_device_probe();
    daemon.provide(THIS_DEVICE_PROBE, Arc::clone(&probe) as _);
    let (tree, caller) = daemon.connection_tree_in(None).unwrap();
    assert!(
        caller.is_own_connection(),
        "a plain connection is the person's own: {caller:?}"
    );

    // Their call waits for them: its asked record is written, and nothing of it ran.
    let first = answered(tree.invoke(&caller, this_device_call())).expect("the call is admitted");
    assert!(
        matches!(first.status, ReceiptStatus::Accepted),
        "the call waits for its person: {first:?}"
    );
    assert!(probe.asked().is_empty(), "nothing of it ran yet");
    let asked_records = daemon
        .asked
        .store()
        .asked_of(&daemon.workspaces.device_cert().user_public_key);
    let question = asked_records
        .iter()
        .find(|asked| asked.action.ends_with("#publish"))
        .unwrap_or_else(|| panic!("the call's question is kept: {asked_records:?}"))
        .clone();

    // Their own connection answers it as their CLI prompt does: their yes runs the call, once.
    let resolve = || {
        let mut approve = serde_json::Map::new();
        approve.insert("resolution".into(), serde_json::json!("approve"));
        InvokeRequest::plain(
            RemoteActionTarget {
                provider: tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER.into(),
                address: tilo_actions::ActionAddress::new(question.record.record.clone(), RESOLVE),
            },
            approve,
        )
    };
    // Their answer is their own shell's: a plain daemon connection answers nothing they are asked.
    let workspace = daemon.workspace().unwrap();
    let (shell, in_shell) = daemon.own_shell_in(&workspace).unwrap();
    let answer = |request| answered(shell.invoke(&in_shell, request));
    answer(resolve()).expect("their answer is admitted");
    let deadline = Instant::now() + tilo_test_env::hang_bound();
    while probe.asked().is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(probe.asked().len(), 1, "their yes runs it, once");

    // The same answer again runs nothing more.
    let _ = answer(resolve());
    assert_eq!(probe.asked().len(), 1, "an answer given twice runs nothing");

    // A call that writes its own confirmation is no answer to the question that waits.
    let mut written = this_device_call();
    written.confirmation = Some(Confirmation::Operated);
    let waiting = answered(tree.invoke(&caller, written)).expect("the call is admitted");
    assert!(
        matches!(waiting.status, ReceiptStatus::Accepted),
        "a confirmation the call writes itself waits: {waiting:?}"
    );
    assert_eq!(
        probe.asked().len(),
        1,
        "nothing ran for it, whatever it wrote"
    );
}

const SECRET_RECORD_TEST: &str =
    "device::services::tests::a_secret_answer_is_kept_out_of_every_invocation_record";

/// A vault item's secret reaches the caller that asked in the answer alone: the device's record
/// of the call keeps only that it was given, and another connection reading the workspace's
/// invocations reads no secret there. Asked through the dispatch a plain connection of the
/// person's reaches, which records the call before the workspace's tree answers it.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one secret answer, from the item to the record another member reads"
)]
fn a_secret_answer_is_kept_out_of_every_invocation_record() {
    use serde_json::json;
    use tilo_actions::ActionAddress;
    use tilo_actions::remote::{
        InvocationReceipt, ReceiptStatus, WORKSPACE_GOVERNANCE_PROVIDER, WORKSPACE_VAULT,
        workspace_governance_child,
    };
    use tilo_person_services::account_logins::{AccountLogin, Place};

    let Some(root) = isolated_root(SECRET_RECORD_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace.clone();
    let workspaces = daemon.workspaces();
    let (tree, caller) = daemon.connection_tree_in(Some(&workspace)).unwrap();
    assert!(
        caller.is_own_connection(),
        "a plain connection is the person's own"
    );
    // The item, as Passwords keeps it: the vault takes it from a device of the workspace's,
    // which this computer is.
    let cert = daemon.cert.clone();
    let device =
        tilo_actions::remote::Caller::authenticated(cert.user_public_key, cert.device_public_key)
            .in_workspace(&workspace);
    let reference = tilo_rt::app()
        .block_on(async {
            let place = Place::parse("https://bank.example.test").unwrap();
            tilo_person_services::PersonServices::of(workspaces)
                .keep_account_password(
                    &workspace,
                    (&device, None),
                    None,
                    AccountLogin {
                        title: "Bank".into(),
                        username: "ada".into(),
                        places: vec![place],
                    },
                    zeroize::Zeroizing::new("made-up-password".to_owned()),
                )
                .await
                .expect("the workspace's vault keeps the item")
        })
        .expect("the item is kept");

    let target = RemoteActionTarget {
        provider: WORKSPACE_GOVERNANCE_PROVIDER.to_owned(),
        address: ActionAddress::new(
            workspace_governance_child(&workspace, Some(WORKSPACE_VAULT)),
            "reveal",
        ),
    };
    let argument = json!({"item": reference.to_string(), "part": "secret"});
    let request = invoke_request(
        target,
        InvokeArgument::Json(argument.as_object().cloned().unwrap_or_default()),
    );
    let id = request.invocation;
    let answered = tree
        .invoke(&caller, request)
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten();
    let Some(Ok(InvocationReceipt {
        status: ReceiptStatus::Completed { output },
        ..
    })) = answered
    else {
        panic!("the person is shown the item's secret: {answered:?}");
    };
    assert_eq!(
        output.value.unwrap_or_default()["value"],
        json!("made-up-password")
    );

    let record = daemon
        .invocations
        .get(&caller, &id)
        .expect("the call is recorded");
    assert!(record.secret, "a reveal answers a secret");
    let kept = serde_json::to_string(&(&record.request, &record.state)).unwrap();
    assert!(!kept.contains("made-up-password"), "{kept}");
    if let Some(state) = &record.state {
        let state = serde_json::to_string(state).unwrap();
        assert!(state.contains("given"), "only that it was given: {state}");
    }
    assert!(
        matches!(record.request.argument, InvokeArgument::None),
        "the call's arguments are kept out too"
    );

    // Another connection of the person, with Read on what the call addressed, reads the
    // workspace's invocations: neither the listing nor the record holds the secret.
    let member = device;
    let broker = daemon.broker.fanout.app_broker().expect("the broker runs");
    let listed = broker
        .invocation_listing(
            &workspace,
            &member,
            &tilo_action_services::workspace_invocations::InvocationsQuery {
                invocation: Some(id.to_string()),
                ..Default::default()
            },
        )
        .expect("a member with Read lists the invocations");
    let text = serde_json::to_string(&listed).unwrap();
    assert!(!text.contains("made-up-password"), "{text}");
    let read = broker
        .read_invocations(&member, &workspace, &id.to_string(), Vec::new())
        .expect("a member with Read reads the record");
    let text = format!("{read:?}");
    assert!(!text.contains("made-up-password"), "{text}");
}

const SECRET_ARGUMENT_TEST: &str =
    "device::services::tests::a_secret_argument_is_kept_out_of_every_invocation_record";

/// A parameter an action declares secret reaches the action in the call alone: the device's
/// record of the call keeps its name, not the code, the key or the seed, and another connection
/// reading the workspace's invocations reads none of them. The device reads the declarations it
/// was handed at its start, which is what every record of a call is decided by.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one code, one key and one seed, from the calls to the record another member reads"
)]
fn a_secret_argument_is_kept_out_of_every_invocation_record() {
    use serde_json::json;
    use tilo_actions::ActionAddress;
    use tilo_workspace_records::accounts as workspace_accounts;
    use tilo_workspace_records::models as model_providers;

    let Some(root) = isolated_root(SECRET_ARGUMENT_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace.clone();
    let (tree, caller) = daemon.connection_tree_in(Some(&workspace)).unwrap();
    assert!(
        caller.is_own_connection(),
        "a plain connection is the person's own"
    );
    let ask = |provider: &str, resource: &str, action: &str, argument: serde_json::Value| {
        invoke_action(
            provider,
            resource,
            action,
            match argument {
                serde_json::Value::Object(arguments) => InvokeArgument::Json(arguments),
                _ => InvokeArgument::None,
            },
        )
    };

    // What the device was handed at its start: the one decision every record of a call reads.
    // The vault's own actions are served where the vault is, once the person's agents run.
    let _ = tilo_rt::app().block_on(async {
        tilo_app_host::vault_actions::register(daemon.workspaces());
    });
    let secrets = daemon.workspaces().secret_parameters();
    assert_eq!(
        secrets(&workspace_accounts::target(
            workspace_accounts::SUBMIT_SIGN_IN_CODE
        )),
        Some(vec!["code".to_owned()]),
        "a sign-in's code is declared secret, and its sign-in is not"
    );
    assert_eq!(
        secrets(&model_providers::target(model_providers::SET_KEY)),
        Some(vec!["key".to_owned()]),
        "a model provider's key is declared secret, and its provider is not"
    );
    // The desktop can ask for a vault save before the device key service sees it.
    // Its approval and history must not expose even a prefix of a vault field.
    for (action, field) in [
        (tilo_device_identity::login::SEAL_VAULT, "plain"),
        (tilo_device_identity::login::OPEN_VAULT, "sealed"),
    ] {
        let request = ask(
            tilo_device_identity::login::PROVIDER,
            tilo_device_identity::login::RESOURCE,
            action,
            json!({"salt": "salt-canary", "account": "user-canary", (field): "vault-canary"}),
        );
        let declared = secrets(&request.target).expect("the device action is described");
        let (public, held) =
            tilo_actions::remote::secret_arguments::without_secrets(&request, &declared);
        assert_eq!(held.len(), 3);
        assert!(!serde_json::to_string(&public).unwrap().contains("canary"));
    }

    let vault_keep = RemoteActionTarget {
        provider: "so.tilo.vault".to_owned(),
        address: ActionAddress::new("vault.item", "keep"),
    };
    assert_eq!(
        secrets(&vault_keep),
        Some(vec!["secret".to_owned()]),
        "the seed a code generator is kept with is declared secret"
    );

    // The one-time code a sign-in finishes with.
    let code = "made-up-code-9182";
    let request = ask(
        workspace_accounts::PROVIDER,
        workspace_accounts::RESOURCE,
        workspace_accounts::SUBMIT_SIGN_IN_CODE,
        json!({ "signIn": "made-up-sign-in", "code": code }),
    );
    let code_invocation = request.invocation;
    let _answer = tree
        .invoke(&caller, request)
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten();
    if let Some(record) = daemon.invocations.get(&caller, &code_invocation) {
        assert_eq!(
            record.sealed,
            vec!["code".to_owned()],
            "only the code is declared secret"
        );
        let kept = serde_json::to_string(&(&record.request, &record.state)).unwrap();
        assert!(!kept.contains(code), "{kept}");
        assert!(
            kept.contains("made-up-sign-in"),
            "what the declaration does not call secret stays: {kept}"
        );
    }

    // The key a model provider is signed in with.
    let key = "made-up-key-3317";
    let request = ask(
        model_providers::PROVIDER,
        model_providers::RESOURCE,
        model_providers::SET_KEY,
        json!({ "provider": "made-up-provider", "key": key }),
    );
    let key_invocation = request.invocation;
    let _answer = tree
        .invoke(&caller, request)
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten();
    if let Some(record) = daemon.invocations.get(&caller, &key_invocation) {
        assert_eq!(
            record.sealed,
            vec!["key".to_owned()],
            "only the key is declared secret"
        );
        let kept = serde_json::to_string(&(&record.request, &record.state)).unwrap();
        assert!(!kept.contains(key), "{kept}");
        assert!(kept.contains("made-up-provider"), "{kept}");
    }

    // A provider that publishes the action with its parameters: the seed a code generator is
    // kept with is as secret as the host's own declarations say.
    let seed = "JBSWY3DPEHPK3PXP";
    let request = ask(
        "so.tilo.vault",
        "vault.item",
        "keep",
        json!({ "issuer": "made-up-service", "secret": seed }),
    );
    let seed_invocation = request.invocation;
    let _answer = tree
        .invoke(&caller, request)
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten();
    let record = daemon
        .invocations
        .get(&caller, &seed_invocation)
        .expect("the call is recorded");
    assert_eq!(
        record.sealed,
        vec!["secret".to_owned()],
        "the seed is secret"
    );
    let kept = serde_json::to_string(&(&record.request, &record.state)).unwrap();
    assert!(!kept.contains(seed), "{kept}");
    assert!(kept.contains("made-up-service"), "{kept}");

    // Another connection of the person, with Read on what the calls addressed, reads the
    // workspace's invocations: no listing holds the code, the key or the seed.
    let cert = daemon.cert.clone();
    let member =
        tilo_actions::remote::Caller::authenticated(cert.user_public_key, cert.device_public_key)
            .in_workspace(&workspace);
    let broker = daemon.broker.fanout.app_broker().expect("the broker runs");
    let mut invocations = vec![seed_invocation];
    for invocation in [code_invocation, key_invocation] {
        if daemon.invocations.get(&caller, &invocation).is_some() {
            invocations.push(invocation);
        }
    }
    for invocation in invocations {
        let listed = broker
            .invocation_listing(
                &workspace,
                &member,
                &tilo_action_services::workspace_invocations::InvocationsQuery {
                    invocation: Some(invocation.to_string()),
                    ..Default::default()
                },
            )
            .expect("a member with Read lists the invocations");
        let text = serde_json::to_string(&listed).unwrap();
        assert!(!text.contains(code), "{text}");
        assert!(!text.contains(key), "{text}");
        assert!(!text.contains(seed), "{text}");
        let read = broker
            .read_invocations(&member, &workspace, &invocation.to_string(), Vec::new())
            .expect("a member with Read reads the record");
        let text = format!("{read:?}");
        assert!(!text.contains(code), "{text}");
        assert!(!text.contains(key), "{text}");
        assert!(!text.contains(seed), "{text}");
    }
}

/// A seat has one shell: its link is made once, and while it stands no other link for the seat is
/// made; the seat takes a new one only after its link ends.
#[cfg(unix)]
#[cfg(any(debug_assertions, feature = "dev-overrides"))]
#[test]
fn a_seat_takes_one_shell_link_at_a_time() {
    const TEST: &str = "device::services::tests::a_seat_takes_one_shell_link_at_a_time";
    let Some(root) = isolated_root(TEST) else {
        return;
    };
    let session = Daemon::start_in_dev_mode(&root, &mut |_| {}).unwrap();
    crate::RuntimeServices::workspace(&session).unwrap();
    let person = session.workspaces.device_cert().user_public_key;
    let seat = 7;
    let token = session
        .shell_token_for(person, seat)
        .expect("a free seat takes a link");
    let link = session
        .link_with(&token)
        .expect("the link reaches the dispatch");
    let deadline = tilo_test_env::hang_deadline();
    while !session.shell_live(seat) {
        assert!(
            std::time::Instant::now() < deadline,
            "the dispatch admits the seat's link"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let refused = session.shell_token_for(person, seat);
    assert!(
        refused.is_err(),
        "a seat with a live link makes no second one"
    );
    // Another seat, and the same seat once its link ended, take a link.
    session
        .shell_token_for(person, seat + 1)
        .expect("another seat makes its own link");
    drop(link);
    let deadline = tilo_test_env::hang_deadline();
    while session.shell_live(seat) {
        assert!(
            std::time::Instant::now() < deadline,
            "the seat's link ended as its connection did"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    session
        .shell_token_for(person, seat)
        .expect("a seat whose link ended takes another");
}

/// A runtime's endpoint is reached through the server it logged in to, not number 0's relays: the
/// server's relay resolves no name of its own, and a relay answering on this machine is asked no
/// router for a port. A computer that logged in to nothing keeps the person's relays and their
/// directory.
#[test]
fn a_runtimes_endpoint_relays_as_the_server_it_logged_in_to() {
    let person = tilo_endpoint_reachability::EndpointRelays {
        relays: iroh::RelayMap::empty(),
        n0_dns: true,
    };
    let here: iroh::RelayUrl = "http://127.0.0.1:24106/".parse().unwrap();
    assert!(relay_on_this_machine(&here));
    assert!(relay_on_this_machine(
        &"http://localhost:24106/".parse().unwrap()
    ));
    assert!(relay_on_this_machine(
        &"http://[::1]:24106/".parse().unwrap()
    ));
    let (mode, portmapper, n0_dns) = endpoint_reach(Some(here.clone()), &person);
    assert_eq!(mode.relay_map().urls::<Vec<_>>(), vec![here]);
    assert!(
        !n0_dns,
        "the server's own relay needs no directory of number 0's"
    );
    assert!(
        matches!(portmapper, iroh::endpoint::PortmapperConfig::Disabled),
        "a relay on this machine is reached from no router"
    );

    let away: iroh::RelayUrl = "https://relay.example./".parse().unwrap();
    assert!(!relay_on_this_machine(&away));
    // A person who set a relay of their own: the portmapper is what a host at home keeps.
    let person = tilo_endpoint_reachability::EndpointRelays {
        relays: iroh::RelayMap::from(away.clone()),
        n0_dns: true,
    };
    let (mode, portmapper, n0_dns) = endpoint_reach(Some(away.clone()), &person);
    assert_eq!(mode.relay_map().urls::<Vec<_>>(), vec![away.clone()]);
    assert!(!n0_dns);
    assert!(
        !matches!(portmapper, iroh::endpoint::PortmapperConfig::Disabled),
        "a server reached through a public relay keeps the portmapper, as any host at home does"
    );

    let (mode, _, n0_dns) = endpoint_reach(None, &person);
    assert_eq!(mode.relay_map().urls::<Vec<_>>(), vec![away]);
    assert!(n0_dns);
}

const OWN_KEY_AGENT_TEST: &str =
    "device::services::tests::an_own_keys_run_is_the_agent_its_workspace_lists";

/// An agent's key of the person whose identity this test's root holds, `seed` its key, entered
/// in `workspace` on its own link as every key of its person's is.
fn own_agent_key(
    daemon: &Daemon,
    workspace: &str,
    seed: u8,
) -> (ed25519_dalek::SigningKey, tilo_user_identity::DeviceCert) {
    let dir = super::this_accounts_root_dir().unwrap();
    let record = tilo_identity::store::resolve_active_identity(&dir).unwrap();
    let identity = tilo_identity::store::load_from_path(record).unwrap();
    let key = ed25519_dalek::SigningKey::from_bytes(&[seed; 32]);
    let now = tilo_clock::unix_now_ns();
    let mut cert = tilo_user_identity::DeviceCert {
        user_public_key: identity.group_public_key(),
        device_public_key: key.verifying_key().to_bytes(),
        device_label: "Ada's backend".into(),
        capabilities: DeviceCapabilities::agent_grant(
            tilo_user_identity::AgentScope::AllWorkspaces,
        ),
        issued_at_ns: now.saturating_sub(60_000_000_000),
        expires_at_ns: Some(now.saturating_add(3_600_000_000_000)),
        signature: [0; 64],
        issuer: None,
    };
    tilo_user_identity::sign_device_cert(&mut cert, &identity).unwrap();
    tilo_rt::app()
        .handle()
        .block_on(daemon.workspaces.copies().enter(
            workspace,
            (&cert, &key as &dyn collab_types::signer::DeviceSigner),
        ))
        .expect("the key enters the workspace");
    (key, cert)
}

/// The person takes `agent` out of `workspace`, from their own seat on the daemon.
fn take_out(daemon: &Arc<Daemon>, workspace: &str, agent: &str) {
    use tilo_actions::remote::ActionProvider as _;
    let _runtime = tilo_rt::app().handle().enter();
    let (tree, person) = daemon.connection_tree_in(Some(workspace)).unwrap();
    let mut retire = tilo_actions::remote::InvokeRequest::plain(
        tilo_actions::remote::RemoteActionTarget::workspace_governance(
            workspace,
            tilo_actions::remote::WORKSPACE_AGENT_DELETE,
        ),
        json!({ "agent": agent }).as_object().unwrap().clone(),
    );
    retire.wait_ms = Some(20_000);
    let retired = tree
        .invoke(&person, retire)
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten();
    assert!(
        matches!(&retired, Some(Ok(receipt)) if matches!(receipt.status, tilo_actions::remote::ReceiptStatus::Completed { .. })),
        "the person takes the agent out: {retired:?}"
    );
}

/// An agent's key of the person's that reaches this computer over its link runs as the key's own
/// agent: the workspace lists it under the key's label, the run is admitted as it, and its calls
/// are answered. Once its person takes the agent out, the run ends saying why and the key's next
/// run is refused in the same words.
#[test]
fn an_own_keys_run_is_the_agent_its_workspace_lists() {
    use tilo_actions::remote::{ActionProvider as _, CatalogueQuery};

    let Some(root) = isolated_root(OWN_KEY_AGENT_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let (_key, cert) = own_agent_key(&daemon, &workspace, 0x4b);
    let time = daemon.policy_origin.capture().unwrap();
    let (run, caller) = super::super::host_runs::key_run(
        &daemon.provider_for(&workspace).unwrap(),
        &workspace,
        &cert,
        &time,
    )
    .expect("the key's run is admitted as its agent");
    let agent = tilo_member_types::key_agent_id(&cert.device_public_key);
    assert_eq!(
        caller.acting().agent_id(),
        Some(agent.as_str()),
        "{caller:?}"
    );
    let listed = tilo_rt::app()
        .handle()
        .block_on(daemon.workspaces.copies().agent_name(&workspace, &agent));
    assert_eq!(
        listed.as_deref(),
        Some("Ada's backend"),
        "the workspace lists the key's agent by the id its person's devices name it by"
    );
    let page = run
        .query(&caller, CatalogueQuery::default())
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the run answers");
    assert!(page.is_ok(), "the agent's run lists: {page:?}");

    take_out(&daemon, &workspace, &agent);
    assert!(
        !caller.execution_is_live(),
        "the key's run ended as the removal answered"
    );
    let ended = caller.execution_ended_words();
    assert!(
        ended.contains("taken out of the workspace"),
        "the key's run ends, and says why: {ended}"
    );
    let provider = daemon.provider_for(&workspace).unwrap();
    let refused = super::super::host_runs::key_run(&provider, &workspace, &cert, &time)
        .err()
        .unwrap_or_default();
    assert!(
        refused.contains("taken out of the workspace"),
        "the key's next run is refused in the same words: {refused}"
    );
}

const DEVICE_AGENT_OUT_TEST: &str =
    "device::services::tests::an_agent_this_device_runs_ends_alone_once_taken_out";

/// An agent this computer runs for its person, under their admission, ends alone once its person
/// takes it out: its run is refused from then on, saying why, while the person's admission and
/// their own run on this computer go on.
#[test]
fn an_agent_this_device_runs_ends_alone_once_taken_out() {
    use tilo_actions::remote::{ActionProvider as _, CatalogueQuery};

    let Some(root) = isolated_root(DEVICE_AGENT_OUT_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let (run, agent) = the_devices_agent(&daemon, &workspace, "scout");
    let lists = |provider: &RuntimeActionProvider, caller: &Caller| {
        provider
            .query(caller, CatalogueQuery::default())
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .expect("answered in time")
            .map(drop)
    };
    lists(&run, &agent).expect("the agent's run lists");
    let (person_run, person) = {
        let _runtime = tilo_rt::app().handle().enter();
        daemon.connection_tree_in(Some(&workspace)).unwrap()
    };
    let person_lists = || {
        let _runtime = tilo_rt::app().handle().enter();
        person_run
            .query(&person, CatalogueQuery::default())
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .expect("answered in time")
            .map(drop)
    };
    person_lists().expect("the person's own run lists");

    let id = tilo_member_types::bare_agent_id(agent.acting().agent_id().unwrap()).to_owned();
    take_out(&daemon, &workspace, &id);
    let refused = format!(
        "{:?}",
        lists(&run, &agent).expect_err("the agent's run ended")
    );
    assert!(
        refused.contains("taken out of the workspace"),
        "the agent's run says why it ended: {refused}"
    );
    let session = run.session.as_ref().unwrap();
    let withdrawn = session
        .delegated
        .as_ref()
        .expect("the agent holds a run of its own")
        .check();
    assert!(
        matches!(&withdrawn, Err(tilo_workspace_service::workspaces::Refusal::Withdrawn { why }) if why.contains("taken out")),
        "the agent's own run ended, saying why: {withdrawn:?}"
    );
    let admission = &session.admission;
    assert!(
        admission.caller().execution_is_live(),
        "the person's admission the agent ran under goes on"
    );
    person_lists().expect("the person's own run on this computer goes on");
}

const HELD_KEY_RUN_TEST: &str =
    "device::services::tests::a_keys_run_its_link_holds_is_refused_once_its_agent_is_taken_out";

/// The run the sessions of the person's keys hold open between a key's calls over its link ends
/// as the key's agent is taken out of the workspace: the key's next call is refused with the
/// words why, never answered by the run it held, and so is every call after it.
#[test]
fn a_keys_run_its_link_holds_is_refused_once_its_agent_is_taken_out() {
    use tilo_actions::remote::{CatalogueQuery, RemoteActionMessage};
    use tilo_workspace_service::app_serving::AppActionServer as _;

    let Some(root) = isolated_root(HELD_KEY_RUN_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let workspace_id = collab_types::WorkspaceId::parse(&workspace).unwrap();
    let (_key, cert) = own_agent_key(&daemon, &workspace, 0x4c);
    let sessions = Arc::clone(
        daemon
            .key_runs
            .get()
            .expect("this computer serves its keys"),
    );
    let caller =
        tilo_workspace_join::key_caller::caller_of_key_here(&cert).in_workspace(&workspace);
    let ask = || {
        let asked = sessions
            .serve_certified(
                workspace_id,
                &caller,
                &cert,
                RemoteActionMessage::CatalogueRequest {
                    correlation: 1,
                    query: CatalogueQuery::default(),
                },
            )
            .expect("the key's link is answered")
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .expect("answered in time");
        match asked {
            RemoteActionMessage::CatalogueResponse { result, .. } => result.map(drop),
            other => panic!("a listing is answered with a listing: {other:?}"),
        }
    };
    ask().expect("the key's run lists, and its sessions hold it");

    take_out(
        &daemon,
        &workspace,
        &tilo_member_types::key_agent_id(&cert.device_public_key),
    );
    let refused = format!(
        "{:?}",
        ask().expect_err("the run the key's sessions held answers no more")
    );
    assert!(
        refused.contains("taken out of the workspace"),
        "the held run is refused, saying why: {refused}"
    );
    let again = format!("{:?}", ask().expect_err("every later call is refused"));
    assert!(
        again.contains("taken out of the workspace"),
        "every later call says the same: {again}"
    );
}

const SHELL_LINK_PROVIDER_TEST: &str =
    "device::services::tests::the_shell_links_own_call_reaches_the_providers_the_device_serves";

/// The link the daemon made for the person's shell carries their own calls: one of an action a
/// provider on this device serves reaches that provider as theirs, and what it refuses for want
/// of their yes is kept as their asked record, which their answer runs. An agent named on the
/// link is not the person's own call, and reaches none of these providers this way.
#[test]
fn the_shell_links_own_call_reaches_the_providers_the_device_serves() {
    use tilo_actions::remote::asked::AskedRecords as _;
    use tilo_actions::remote::{ActionCallError, InvocationReceipt, ReceiptStatus};

    let Some(root) = isolated_root(SHELL_LINK_PROVIDER_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let probe = crate::device::local::tests::this_device_asking();
    daemon.provide(crate::device::local::tests::ASKS, Arc::clone(&probe) as _);
    let person = daemon.person().unwrap();
    let dispatch = person.provider(&workspace).unwrap();
    let shell = person.caller(&workspace);
    assert!(
        shell.acting().agent_id().is_none() && shell.device_public_key().is_none(),
        "the shell link's caller is the plain person: {shell:?}"
    );
    let call = || {
        super::InvokeRequest::plain(
            RemoteActionTarget {
                provider: crate::device::local::tests::ASKS.into(),
                address: tilo_actions::ActionAddress::new("probe", "publish"),
            },
            serde_json::Map::new(),
        )
    };

    // The person's own call is the provider's: what it refuses for their yes is kept as their
    // asked record, and nothing of it ran.
    let receipt = crate::device::local::tests::answered(
        tilo_actions::remote::ActionProvider::invoke(&dispatch, &shell, call()),
    )
    .expect("the device answers its person's own call");
    assert!(
        matches!(receipt.status, ReceiptStatus::Accepted),
        "the call waits for the person as its asked record: {receipt:?}"
    );
    // Its contract asks their yes: the call waits as their card, and nothing ran before it.
    assert_eq!(probe.asked().len(), 0, "nothing ran before their yes");
    let asks = daemon
        .asked
        .store()
        .asked_of(&daemon.workspaces.device_cert().user_public_key);
    assert!(
        asks.iter().any(|asked| asked.action.ends_with("#publish")),
        "the card waits"
    );

    // An agent the shell names is not the person's own call, even on their link.
    let cert = daemon.workspaces.device_cert();
    let agent = Caller::delegated_agent("scout", cert.user_public_key, cert.device_public_key)
        .named("Scout")
        .in_workspace(workspace);
    let refused = crate::device::local::tests::answered(
        tilo_actions::remote::ActionProvider::invoke(&dispatch, &agent, call()),
    );
    assert!(
        match &refused {
            Ok(InvocationReceipt { status, .. }) => {
                !matches!(status, ReceiptStatus::Completed { .. })
            }
            Err(ActionCallError::ConfirmationRequired(_)) => false,
            Err(_) => true,
        },
        "an agent's call reaches no provider the shell serves this way: {refused:?}"
    );
    // Nor is an app acting as the person: its call is the app's, whoever it acts for.
    let through_app = shell.through_app("so.tilo.example");
    let refused = crate::device::local::tests::answered(
        tilo_actions::remote::ActionProvider::invoke(&dispatch, &through_app, call()),
    );
    assert!(
        match &refused {
            Ok(InvocationReceipt { status, .. }) => {
                !matches!(status, ReceiptStatus::Completed { .. })
            }
            Err(ActionCallError::ConfirmationRequired(_)) => false,
            Err(_) => true,
        },
        "an app acting as the person reaches no provider the shell serves this way: {refused:?}"
    );
    assert_eq!(
        probe.asked().len(),
        0,
        "the provider was asked by nobody: the person's call waits as their card, and the agent's \
         reaches none: {:?}",
        probe.callers()
    );
}

const SHELL_AGENT_TEST: &str =
    "device::services::tests::an_agent_the_shell_names_lists_in_a_run_of_its_own";

const INVOCATIONS_READ_TEST: &str =
    "device::services::tests::a_call_of_the_invocations_read_or_of_nothing_leaves_no_run_running";

/// The workspace's invocations are read through the record API: an agent's call of a `read` on
/// them names no action, and is refused before it is kept as a run, so reading the listing
/// never lists the read itself. A call the workspace refuses where it was sent ran nothing
/// either: kept, its record reads it ended, never running on.
#[test]
fn a_call_of_the_invocations_read_or_of_nothing_leaves_no_run_running() {
    use tilo_actions::remote::{
        ActionCallError, ActionProvider as _, WORKSPACE_GOVERNANCE_PROVIDER,
        workspace_governance_child,
    };

    let Some(root) = isolated_root(INVOCATIONS_READ_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let person = daemon.person().unwrap();
    let persons = person.provider(&workspace).unwrap();
    let person_caller = persons.admission_caller().unwrap();
    let person_id = person_caller
        .acting()
        .person_id()
        .expect("the person's run names its person")
        .to_owned();
    let root = daemon.workspaces.device_cert().user_public_key;
    let name = "invocations reader";
    let id = tilo_actions::remote::device_agent_id(&root, name);
    let listed_as = Caller::delegated_agent(id.clone(), root, [7; 32]).named(name);
    tilo_rt::app()
        .handle()
        .block_on(tilo_app_host::agents::workspace_agent(
            daemon.workspaces.copies(),
            WorkspaceId::parse(&workspace).unwrap(),
            &listed_as,
            &person_caller,
        ));
    let keys = tilo_app_host::agents::agent_keys::this_device().unwrap();
    let (_, agent) = tilo_app_host::agents::agent_keys::AgentSigner::grant(
        keys,
        &workspace,
        (&id, name),
        &person_id,
    )
    .unwrap();
    let caller = agent
        .in_agent_session("so.tilo.session/agent-session/test")
        .kept()
        .carried()
        .in_new_execution()
        .in_workspace(workspace.clone());
    let run = person.agent_provider(&workspace, &caller).unwrap();
    let call = |provider: &str, resource: String, action: &str| {
        InvokeRequest::plain(
            RemoteActionTarget {
                provider: provider.to_owned(),
                address: tilo_actions::ActionAddress::new(resource, action),
            },
            serde_json::Map::new(),
        )
    };

    let read = call(
        tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER,
        "workspace".into(),
        "read",
    );
    let read_id = read.invocation;
    assert!(
        matches!(
            answered(run.invoke(&caller, read)),
            Err(ActionCallError::UnknownAction)
        ),
        "the invocations take no read as an action"
    );
    assert!(
        daemon.invocations.get(&caller, &read_id).is_none(),
        "the refused read is no run of the agent's"
    );

    let nothing = call(
        WORKSPACE_GOVERNANCE_PROVIDER,
        workspace_governance_child(&workspace, Some("nothing-here")),
        "read",
    );
    let nothing_id = nothing.invocation;
    let _ = answered(run.invoke(&caller, nothing));
    if daemon.invocations.get(&caller, &nothing_id).is_some() {
        let state = daemon
            .invocations
            .observe(&caller, &nothing_id)
            .expect("a kept call reads how it stands");
        assert!(
            state.update.is_terminal(),
            "a call refused where it was sent reads ended: {state:?}"
        );
    }
}

/// An agent the person admitted on their shell, under the key this device made it, reaches the
/// device's dispatch through the shell's link, which names it as each call's caller: in its
/// session on the shell, each call in an execution of its own. The person's own run takes no
/// call of another caller; the agent's calls go in a run of its own, delegated by the person,
/// whose every call is the agent's, whatever execution it comes in.
#[test]
fn an_agent_the_shell_names_lists_in_a_run_of_its_own() {
    use tilo_actions::remote::{ActionCallError, ActionProvider as _, CatalogueQuery};

    let Some(root) = isolated_root(SHELL_AGENT_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let person = daemon.person().unwrap();
    let persons = person.provider(&workspace).unwrap();
    let person_id = persons
        .admission_caller()
        .and_then(|caller| caller.acting().person_id().map(str::to_owned))
        .expect("the person's run names its person");
    // The session lists the agent in the workspace as it admits it, then has this daemon make
    // and certify its key (`AgentKeyCall::Grant`); the shell's link names it as each call's
    // caller.
    let root = daemon.workspaces.device_cert().user_public_key;
    let name = "cargo headless check";
    let id = tilo_actions::remote::device_agent_id(&root, name);
    let listed_as = Caller::delegated_agent(id.clone(), root, [7; 32]).named(name);
    let person_caller = persons.admission_caller().unwrap();
    tilo_rt::app()
        .handle()
        .block_on(tilo_app_host::agents::workspace_agent(
            daemon.workspaces.copies(),
            WorkspaceId::parse(&workspace).unwrap(),
            &listed_as,
            &person_caller,
        ));
    let keys = tilo_app_host::agents::agent_keys::this_device().unwrap();
    let (_, agent) = tilo_app_host::agents::agent_keys::AgentSigner::grant(
        keys,
        &workspace,
        (&id, name),
        &person_id,
    )
    .unwrap();
    let named = || {
        agent
            .clone()
            .in_agent_session("so.tilo.session/agent-session/test")
            .kept()
            .carried()
            .in_new_execution()
            .in_workspace(workspace.clone())
    };
    let everything: CatalogueQuery = serde_json::from_value(json!({})).unwrap();
    let listed = |provider: &RuntimeActionProvider, caller: &Caller| {
        provider
            .query(caller, everything.clone())
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .expect("the daemon answers the listing")
    };

    assert!(
        matches!(
            listed(&persons, &named()),
            Err(ActionCallError::NotPermitted)
        ),
        "the person's own run takes no call of their agent's"
    );
    let run = person.agent_provider(&workspace, &named()).unwrap();
    for call in 0..2 {
        let page = listed(&run, &named());
        assert!(
            page.is_ok(),
            "call {call} of the agent's lists in its run: {page:?}"
        );
    }
}

/// An agent the person admitted on their shell, on the shell's own link: the workspace lists it,
/// this device made and certified its key, and the link names it as each call's caller.
#[cfg(unix)]
#[cfg(any(debug_assertions, feature = "dev-overrides"))]
struct ShellAgent {
    daemon: Arc<Daemon>,
    workspace: String,
    /// The caller the shell's link names for the agent.
    agent: Caller,
    /// The caller the same link names for the person.
    person: Caller,
    /// The agent's id, and the person it acts for, as the workspace's record names them.
    id: String,
    person_id: String,
    client: runtime_collab::ShellClient,
    runtime: tokio::runtime::Runtime,
}

#[cfg(unix)]
#[cfg(any(debug_assertions, feature = "dev-overrides"))]
impl ShellAgent {
    /// The person's daemon, its shell link, and the agent the workspace lists and this device
    /// made and certified a key for (`AgentKeyCall::Grant`).
    fn on(root: &std::path::Path) -> Self {
        use runtime_collab::wire::shell::SHELL_MAGIC;
        use tokio::io::AsyncWriteExt as _;

        let daemon = Arc::new(Daemon::start_in_dev_mode(root, &mut |_| {}).unwrap());
        let workspace = daemon.workspace().unwrap();
        let cert = daemon.workspaces.device_cert();
        let person = daemon.person().unwrap();
        let persons = person.provider(&workspace).unwrap();
        let person_caller = persons.admission_caller().unwrap();
        let person_id = person_caller
            .acting()
            .person_id()
            .expect("the person's run names its person")
            .to_owned();
        // The session lists the agent in the workspace as it admits it, then has this daemon make
        // and certify its key; the shell's link names it as each call's caller.
        let name = "shell agent";
        let id = tilo_actions::remote::device_agent_id(&cert.user_public_key, name);
        let listed_as =
            Caller::delegated_agent(id.clone(), cert.user_public_key, [7; 32]).named(name);
        tilo_rt::app()
            .handle()
            .block_on(tilo_app_host::agents::workspace_agent(
                daemon.workspaces.copies(),
                WorkspaceId::parse(&workspace).unwrap(),
                &listed_as,
                &person_caller,
            ));
        let keys = tilo_app_host::agents::agent_keys::this_device().unwrap();
        let (_, agent) = tilo_app_host::agents::agent_keys::AgentSigner::grant(
            keys,
            &workspace,
            (&id, name),
            &person_id,
        )
        .unwrap();
        let socket = daemon.broker.app_socket().to_path_buf();
        let secret = daemon
            .shell_links()
            .make(tilo_app_host::shell::ShellCaller {
                person: cert.user_public_key,
            });
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let client = runtime.block_on(async {
            let mut stream = tokio::net::UnixStream::connect(&socket).await.unwrap();
            stream.write_all(SHELL_MAGIC).await.unwrap();
            stream.write_all(&secret).await.unwrap();
            runtime_collab::ShellClient::open(stream, tilo_action_calls::serve).0
        });
        Self {
            daemon,
            workspace,
            agent,
            person: person_caller,
            id,
            person_id,
            client,
            runtime,
        }
    }

    /// The agent's caller as the shell's link carries it: each call in an execution of its own.
    fn by_the_agent(&self) -> Caller {
        self.agent.clone().in_new_execution()
    }

    /// `request` asked on the shell's link as `caller`.
    fn asking(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> tilo_actions::remote::Pending<
        Result<tilo_actions::remote::InvocationReceipt, ActionCallError>,
    > {
        self.client.dispatch().invoke(caller, request)
    }

    /// The agent's ask to invite someone into the workspace.
    fn invite(&self) -> InvokeRequest {
        use tilo_actions::remote::{RemoteActionTarget, WORKSPACE_INVITE};
        InvokeRequest::plain(
            RemoteActionTarget::workspace_governance(&self.workspace, WORKSPACE_INVITE),
            json!({ "role": "viewer" }).as_object().unwrap().clone(),
        )
    }

    /// An ask of the host's own operations: the workspaces this host serves.
    fn host_list() -> InvokeRequest {
        use tilo_server_protocol::workspaces::{
            HOST_ACTIONS_PROVIDER, HOST_WORKSPACES_RESOURCE, LIST_WORKSPACES,
        };
        InvokeRequest::plain(
            tilo_actions::remote::RemoteActionTarget {
                provider: HOST_ACTIONS_PROVIDER.to_owned(),
                address: tilo_actions::ActionAddress::new(
                    HOST_WORKSPACES_RESOURCE.to_owned(),
                    LIST_WORKSPACES,
                ),
            },
            serde_json::Map::new(),
        )
    }

    /// The person's own device grants its agent `answer` for inviting alone, as their Agents
    /// settings give one action, written as its own change to the workspace's people and
    /// settings.
    fn answer_the_agents_invites(&self, answer: tilo_action_policy::Answer) {
        use tilo_peer_state::workspace_membership::WorkspaceMembershipCommand;

        let scope = tilo_action_policy::agent_answers::AnswerScope::action(
            tilo_action_policy::agent_answers::WORKSPACE_APP,
            tilo_actions::remote::WORKSPACE_GOVERNANCE_KIND,
            tilo_actions::remote::WORKSPACE_INVITE,
        );
        let grant = tilo_action_policy::agent_answers::grant(
            &self.workspace,
            (&self.id, &self.person_id),
            (&scope, tilo_action_policy::roles::GOVERNANCE_KIND),
            answer,
            tilo_action_policy::Grantee::person(self.person_id.clone()),
        );
        let copies = self.daemon.workspaces.copies().clone();
        let workspace = self.workspace.clone();
        self.runtime
            .block_on(async move {
                copies
                    .commit_own_change(
                        &workspace,
                        WorkspaceMembershipCommand::Grant { grant },
                        None,
                    )
                    .await
            })
            .expect("the person's own device writes the agent's answer");
    }
}

/// What a call on a shell's link was answered with.
#[cfg(unix)]
type ShellAnswer = Result<tilo_actions::remote::InvocationReceipt, ActionCallError>;

/// The answer the daemon gave a shell's call, or why it gave none.
#[cfg(unix)]
#[expect(
    clippy::panic_in_result_fn,
    reason = "a test helper: a call the daemon never answered fails the test"
)]
fn answer_of(
    answered: Result<Option<ShellAnswer>, tilo_actions::remote::Pending<ShellAnswer>>,
) -> ShellAnswer {
    match answered {
        Ok(Some(answer)) => answer,
        Ok(None) => panic!("the daemon dropped the shell's call"),
        Err(mut pending) => match pending.poll_ready() {
            PendingPoll::Ready(answer) => answer,
            _ => panic!("the daemon did not answer the shell's call"),
        },
    }
}

const SHELL_AGENT_INVITE_TEST: &str =
    "device::services::tests::an_agent_the_shell_names_invites_only_as_its_person_says_yes";

/// An agent the person admitted on their shell asks to invite someone into the workspace over
/// that shell's link. The daemon answers as the agent: the grant it starts with asks its person
/// first, so nothing is issued on the person's own authority, and the invitation waits for their
/// yes.
#[cfg(unix)]
#[cfg(any(debug_assertions, feature = "dev-overrides"))]
#[test]
fn an_agent_the_shell_names_invites_only_as_its_person_says_yes() {
    use tilo_actions::remote::ReceiptStatus;

    let Some(root) = isolated_root(SHELL_AGENT_INVITE_TEST) else {
        return;
    };
    let shell = ShellAgent::on(&root);
    let answer = answer_of(
        shell
            .asking(&shell.by_the_agent(), shell.invite())
            .wait_timeout(tilo_test_env::hang_bound()),
    );
    assert!(
        matches!(
            &answer,
            Ok(receipt) if matches!(receipt.status, ReceiptStatus::Accepted)
        ),
        "the agent's own grant asks its person before anything is issued: {answer:?}"
    );
}

const SHELL_AGENT_INVITE_DENIED_TEST: &str =
    "device::services::tests::an_agent_the_shell_names_invites_no_further_than_its_grant";

/// An agent the person admitted on their shell, whose grant refuses inviting, asks to invite
/// someone into the workspace over that shell's link: the daemon refuses the call as not
/// permitted, decided by the agent's grant, never by the person's own authority.
#[cfg(unix)]
#[cfg(any(debug_assertions, feature = "dev-overrides"))]
#[test]
fn an_agent_the_shell_names_invites_no_further_than_its_grant() {
    use tilo_actions::remote::ActionCallError;

    let Some(root) = isolated_root(SHELL_AGENT_INVITE_DENIED_TEST) else {
        return;
    };
    let shell = ShellAgent::on(&root);
    shell.answer_the_agents_invites(tilo_action_policy::Answer::Deny);
    let refused = answer_of(
        shell
            .asking(&shell.by_the_agent(), shell.invite())
            .wait_timeout(tilo_test_env::hang_bound()),
    );
    assert!(
        matches!(refused, Err(ActionCallError::NotPermitted)),
        "the agent's grant does not cover inviting: {refused:?}"
    );
}

const SHELL_AGENT_HOST_TEST: &str =
    "device::services::tests::an_agent_the_shell_names_asks_no_host_operation";

/// An agent the person admitted on their shell asks the host for the workspaces it serves over
/// that shell's link: the host's own operations are this device's own for its person, so they are
/// refused as not permitted, never answered as the person. The person's own call on the same link
/// stays theirs.
#[cfg(unix)]
#[cfg(any(debug_assertions, feature = "dev-overrides"))]
#[test]
fn an_agent_the_shell_names_asks_no_host_operation() {
    use tilo_actions::remote::{ActionCallError, ReceiptStatus};

    let Some(root) = isolated_root(SHELL_AGENT_HOST_TEST) else {
        return;
    };
    let shell = ShellAgent::on(&root);
    let refused = answer_of(
        shell
            .asking(&shell.by_the_agent(), ShellAgent::host_list())
            .wait_timeout(tilo_test_env::hang_bound()),
    );
    assert!(
        matches!(refused, Err(ActionCallError::NotPermitted)),
        "no agent asks the host's own operations: {refused:?}"
    );

    let own = answer_of(
        shell
            .asking(&shell.person, ShellAgent::host_list())
            .wait_timeout(tilo_test_env::hang_bound()),
    );
    assert!(
        matches!(
            &own,
            Ok(receipt) if matches!(receipt.status, ReceiptStatus::Completed { .. })
        ),
        "the person's own call on the same link lists the host's workspaces: {own:?}"
    );
}

/// Every file under `root` with its length and when it was last changed: what a step wrote is
/// what differs after it.
fn files_under(root: &Path) -> std::collections::BTreeMap<PathBuf, (u64, std::time::SystemTime)> {
    let mut files = std::collections::BTreeMap::new();
    let mut open = vec![root.to_path_buf()];
    while let Some(dir) = open.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            let metadata = entry.metadata().unwrap();
            if metadata.is_dir() {
                open.push(entry.path());
            }
            files.insert(entry.path(), (metadata.len(), metadata.modified().unwrap()));
        }
    }
    files
}

/// Founding a person on an installed computer writes only where the device daemon's system unit
/// lets it. The shipped unit keeps the system read-only but for its `ReadWritePaths`, so a file
/// founding writes anywhere else fails a person's first sign-in on a read-only file system, and
/// the computer comes up with no person. The founding runs here on the computer's own layout,
/// under a scratch root, as the unit's account and under its umask; every file it wrote must fall
/// under a path the shipped unit names, and every file the person's session reads must be one its
/// account can read: the session is in the identity group, so the group's read bit decides.
#[cfg(unix)]
#[test]
fn founding_writes_only_where_the_daemons_system_unit_lets_it() {
    use std::os::unix::fs::PermissionsExt as _;

    let scratch = tempfile::tempdir().unwrap();
    let on_the_computer = |path: &str| scratch.path().join(path.trim_start_matches('/'));
    let unit_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..").join(
        tilo_machine::DAEMON_SYSTEM_UNIT
            .trim_start_matches('/')
            .replacen("usr/", "os/usr/", 1),
    );
    let unit = std::fs::read_to_string(&unit_path)
        .unwrap_or_else(|error| panic!("the shipped unit {}: {error}", unit_path.display()));
    assert!(
        unit.lines()
            .any(|line| line.trim() == "ProtectSystem=strict"),
        "the unit this test reads is the one that keeps the system read-only"
    );
    let writable: Vec<PathBuf> = unit
        .lines()
        .filter_map(|line| line.trim().strip_prefix("ReadWritePaths="))
        .flat_map(str::split_whitespace)
        .map(|path| PathBuf::from(path.trim_start_matches(['-', '+'])))
        .collect();

    // The computer as the daemon finds it at its first start: the device key its key-init unit
    // made, and the daemon's home in its state directory. The profile the unit names is the
    // computer's own, which names nothing apart, so the account's store is under that home.
    let home = on_the_computer(tilo_machine::DAEMON_SYSTEM_PROFILE);
    std::fs::create_dir_all(&home).unwrap();
    let mut env = tilo_test_env::ScopedEnv::new();
    env.set("HOME", &home)
        .set(
            "TILO_IDENTITY_ROOT",
            on_the_computer(tilo_device_identity::persist::SYSTEM_IDENTITY_ROOT),
        )
        .set(tilo_identity::provisioning::FILE_SECRETS_ENV, "1")
        .remove("XDG_CONFIG_HOME")
        .remove("XDG_DATA_HOME")
        .remove("XDG_STATE_HOME")
        .remove(tilo_machine::DAEMON_PROFILE_VAR);
    // The computer's identity root, as the daemon finds it, under the scratch root.
    let keys = tilo_identity::provisioning::collaboration_identity_paths();
    let taken = tilo_identity::provisioning::device_key_taken_as_daemon(&keys).unwrap();

    let umask = unit
        .lines()
        .find_map(|line| line.trim().strip_prefix("UMask="))
        .map(|mask| u32::from_str_radix(mask, 8).expect("the unit's umask is octal"))
        .expect("the unit names the umask the daemon writes under");

    let before = files_under(scratch.path());
    // SAFETY: umask only swaps the process's file-creation mask; it is put back at once.
    let given = unsafe { libc::umask(umask as libc::mode_t) };
    let founded = super::found_account_person(&keys, "Ada", 1000);
    // SAFETY: as above, restoring the mask the test started with.
    unsafe { libc::umask(given) };
    founded.expect("the person is made");
    drop(taken);
    let after = files_under(scratch.path());

    let written: Vec<PathBuf> = after
        .iter()
        .filter(|(path, stamp)| before.get(*path) != Some(stamp))
        .map(|(path, _)| Path::new("/").join(path.strip_prefix(scratch.path()).unwrap()))
        .collect();
    assert!(
        written
            .iter()
            .any(|path| path.starts_with(tilo_machine::DAEMON_SYSTEM_PROFILE)),
        "founding keeps the person's root in the daemon's state: {written:?}"
    );
    let refused: Vec<&PathBuf> = written
        .iter()
        .filter(|path| !writable.iter().any(|allowed| path.starts_with(allowed)))
        .collect();
    assert!(
        refused.is_empty(),
        "founding writes {refused:?}, which {} keeps read-only (it lets the daemon write \
         {writable:?})",
        unit_path.display()
    );

    let owner_cert = keys.owner_cert().unwrap().unwrap();
    for read_by_the_session in [&keys.user_pubkey, &owner_cert] {
        let mode = std::fs::metadata(read_by_the_session)
            .unwrap_or_else(|error| {
                panic!("founding leaves {}: {error}", read_by_the_session.display())
            })
            .permissions()
            .mode();
        assert!(
            mode & 0o040 != 0,
            "the session reads {} as a member of the identity group, but founding left it {:o}",
            read_by_the_session.display(),
            mode & 0o777
        );
    }
}

const UPLOAD_TEST: &str =
    "device::services::tests::a_device_hands_its_workspace_the_first_piece_of_an_apps_file";

/// The person's own call on their daemon hands their workspace the first piece of an app
/// version's package file, as `tilolang push` does: the workspace takes it and keeps the bytes.
#[test]
fn a_device_hands_its_workspace_the_first_piece_of_an_apps_file() {
    use tilo_actions::remote::{
        ActionProvider as _, InvokeArgument, ReceiptStatus, WORKSPACE_GOVERNANCE_PROVIDER,
    };

    let Some(root) = isolated_root(UPLOAD_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace.clone();
    let host = daemon.action_provider().unwrap();
    let caller =
        tilo_actions::remote::Caller::local_person(daemon.actor()).in_workspace(&workspace);
    let bytes = b"a developer's own build of the notes app";
    let file = blake3::hash(bytes).to_hex().to_string();
    let mut arguments = serde_json::Map::new();
    arguments.insert("file".to_owned(), file.into());
    arguments.insert("offset".to_owned(), 0.into());
    arguments.insert("total".to_owned(), (bytes.len() as u64).into());
    arguments.insert("data".to_owned(), hex::encode(bytes).into());
    let request = invoke_request(
        RemoteActionTarget {
            provider: WORKSPACE_GOVERNANCE_PROVIDER.to_owned(),
            address: tilo_actions::remote::workspace_governance_address(
                &workspace,
                "upload-app-file",
            ),
        },
        InvokeArgument::Json(arguments),
    );
    let receipt = answered(host.invoke(&caller, request))
        .unwrap_or_else(|refused| panic!("the workspace takes the upload: {refused:?}"));
    let ReceiptStatus::Completed { output } = receipt.status else {
        panic!("the workspace takes the upload: {:?}", receipt.status);
    };
    assert_eq!(
        output.value.unwrap_or_default()["received"],
        serde_json::json!(bytes.len() as u64),
        "the whole piece is in"
    );
}

/// A program is on this device, and offered what reaches this device alone, only where a seat's
/// shell here handed it over once the person said yes to it there: the same program caller with
/// no seat behind it is listed as a caller this device does not vouch for, as another device's is.
#[test]
fn only_a_program_a_seat_handed_over_is_on_this_device() {
    let person = "ab".repeat(32);
    let handed = Caller::local_person(person.as_str())
        .in_workspace("w")
        .handed_by_seat(7, "/usr/bin/tilo");
    let listed = on_this_device(&handed);
    assert!(
        !listed.is_foreign_device(),
        "a handed program is on this device"
    );
    assert_eq!(listed.handing_seat(), Some(7), "it stays its seat's");
    assert_eq!(listed.handed_program(), Some("/usr/bin/tilo"));

    let unhanded = Caller::local_person(person.as_str()).in_workspace("w");
    assert!(
        on_this_device(&unhanded).is_foreign_device(),
        "a program no seat handed over is not vouched for"
    );
    let from_a_device = Caller::authenticated([1; 32], [2; 32]).in_workspace("w");
    assert!(
        on_this_device(&from_a_device).is_foreign_device(),
        "another device's caller is not this device's"
    );
}

const MOVED_PERSON_TEST: &str = "device::services::tests::a_person_moved_onto_a_computer_another_claimed_first_is_served_uncapped";

/// A computer shaped as a laptop whose person moved onto it after another identity of the account
/// had claimed it: the first person founded here; the second's root was brought over and the
/// account acts as them; a ticket login certified the device for them capped, as an operating
/// system Tilo does not control is; and an earlier Tilo left the device key open to its group.
/// The daemon starts, serves the person the account selected, and has their root lift the cap.
#[test]
fn a_person_moved_onto_a_computer_another_claimed_first_is_served_uncapped() {
    use std::os::unix::fs::PermissionsExt as _;
    use tilo_device_identity::persist;
    let Some(root) = isolated_root(MOVED_PERSON_TEST) else {
        return;
    };
    let keys = tilo_identity::provisioning::collaboration_identity_paths();
    let uid = rustix::process::geteuid().as_raw();
    let first = persist::read_public_key(&keys.user_pubkey).unwrap();
    let device = persist::read_device_cert(&keys.device_cert_for_user(&first))
        .unwrap()
        .device_public_key;

    let moved = ed25519_dalek::SigningKey::from_bytes(&[29; 32]);
    let person = moved.verifying_key().to_bytes();
    as_the_daemon(|| {
        tilo_identity::provisioning::import_single_device_root_as(
            &super::account_identity_dir(uid).unwrap(),
            &format!("person-{}", hex::encode(&person[..8])),
            &moved,
            "",
            tilo_identity::provisioning::IdentityStorage::Files,
        )
        .unwrap();
    });
    let mut capped = tilo_user_identity::DeviceCert {
        user_public_key: person,
        device_public_key: device,
        device_label: "tilo on laptop".into(),
        capabilities: tilo_user_identity::DeviceCapabilities {
            foreign: true,
            ..tilo_user_identity::DeviceCapabilities::primary()
        },
        issued_at_ns: tilo_clock::unix_now_ns(),
        expires_at_ns: None,
        signature: [0; 64],
        issuer: None,
    };
    tilo_user_identity::sign_device_cert(&mut capped, &moved).unwrap();
    persist::write_device_cert(&keys.device_cert_for_user(&person), &capped).unwrap();
    std::fs::set_permissions(&keys.device_privkey, std::fs::Permissions::from_mode(0o640)).unwrap();

    let daemon = Daemon::start_reporting(&root, &mut |_| {}).unwrap();
    assert_eq!(
        daemon.cert.user_public_key, person,
        "the daemon serves the person the account selected, not the first to claim the computer"
    );
    assert!(
        !daemon.cert.capabilities.foreign,
        "their root lifts the cap"
    );
    assert!(daemon.cert.renews(&capped));
    assert_eq!(
        persist::read_public_key(&keys.user_pubkey).unwrap(),
        first,
        "the first identity still owns the computer"
    );
    let mode = std::fs::metadata(&keys.device_privkey)
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600, "the device key is owner-only again");
}

const KNOWN_AS_TWO_TEST: &str = "device::services::tests::a_device_certified_again_opens_apps_in_the_workspace_it_joined_as_its_first_person";

/// A computer whose person was founded again over the same device key between two starts: the
/// workspace the first person founded here still knows the device as them, while the daemon's own
/// certificate names the second, who is no member there. The person's shell is admitted in that
/// workspace as the one it knows the device as, and is offered its apps to open.
#[test]
fn a_device_certified_again_opens_apps_in_the_workspace_it_joined_as_its_first_person() {
    use tilo_device_identity::persist;
    let Some(root) = isolated_root(KNOWN_AS_TWO_TEST) else {
        return;
    };
    let first_start = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let first = first_start.cert.user_public_key;
    let founded = first_start
        .workspace()
        .expect("the first person's workspace is founded here");
    // An app this device holds, which the person opens in any workspace of theirs.
    let app = install_development_build(&first_start);
    tilo_rt::app()
        .handle()
        .block_on(tilo_workspace_service::workspaces::fixtures::install_app(
            first_start.workspaces.copies(),
            &founded,
            &app,
        ))
        .expect("the founder installs the app in their workspace");
    assert_eq!(
        offered_to_open(&first_start, &founded, &app).1,
        std::slice::from_ref(&app),
        "the founder is offered the app to open"
    );
    drop(first_start);

    // The account acts as a second person now, who certified the same device key again.
    let keys = tilo_identity::provisioning::collaboration_identity_paths();
    let uid = rustix::process::geteuid().as_raw();
    let device = persist::read_device_cert(&keys.device_cert_for_user(&first))
        .unwrap()
        .device_public_key;
    let again = ed25519_dalek::SigningKey::from_bytes(&[31; 32]);
    let second = again.verifying_key().to_bytes();
    as_the_daemon(|| {
        tilo_identity::provisioning::import_single_device_root_as(
            &super::account_identity_dir(uid).unwrap(),
            &format!("person-{}", hex::encode(&second[..8])),
            &again,
            "",
            tilo_identity::provisioning::IdentityStorage::Files,
        )
        .unwrap();
    });
    let mut recertified = tilo_user_identity::DeviceCert {
        user_public_key: second,
        device_public_key: device,
        device_label: "tilo on laptop".into(),
        capabilities: tilo_user_identity::DeviceCapabilities::primary(),
        issued_at_ns: tilo_clock::unix_now_ns(),
        expires_at_ns: None,
        signature: [0; 64],
        issuer: None,
    };
    tilo_user_identity::sign_device_cert(&mut recertified, &again).unwrap();
    persist::write_device_cert(&keys.device_cert_for_user(&second), &recertified).unwrap();

    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    assert_eq!(
        daemon.cert.user_public_key, second,
        "the daemon serves the person the device was certified for again"
    );
    assert_eq!(
        daemon.workspaces.known_person(&founded),
        Some(first),
        "the workspace founded first still knows the device as its founder"
    );
    let (caller, opened) = offered_to_open(&daemon, &founded, &app);
    assert_eq!(
        caller
            .as_ref()
            .and_then(|caller| caller.acting().person_id()),
        Some(hex::encode(first).as_str()),
        "the run is the person the workspace knows the device as"
    );
    assert_eq!(opened, [app], "the person is offered the app to open there");
}

/// The apps `daemon`'s person's shell is offered to open in `workspace`, asking for `app`'s rows,
/// and the caller its run there was admitted as.
fn offered_to_open(daemon: &Daemon, workspace: &str, app: &str) -> (Option<Caller>, Vec<String>) {
    use tilo_actions::remote::{ActionProvider as _, CatalogueQuery};
    let person = daemon.person().unwrap();
    let dispatch = person
        .provider(workspace)
        .expect("the person's shell is admitted in the workspace it joined as its first person");
    // The shell lists as the person its link names in that workspace.
    let shell = person.caller(workspace);
    let of_the_app = CatalogueQuery {
        app_id: Some(app.to_owned()),
        ..CatalogueQuery::default()
    };
    let page = dispatch
        .query(&shell, of_the_app)
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the daemon answers the listing")
        .expect("the workspace lists what its person may do there");
    let opened = page
        .rows
        .iter()
        .filter(|row| {
            row.action
                .as_ref()
                .is_some_and(|action| action.address.action == "open")
        })
        .map(|row| row.app_id.clone())
        .collect();
    (dispatch.admission_caller(), opened)
}

const WORKSPACE_RECORD_CALL_TEST: &str = "device::services::tests::the_workspaces_record_is_changed_through_its_own_provider_and_its_tree_decides_as_before";

/// The person's call on the record the workspace keeps for every app (its emoji), named under
/// the workspace's own app, reaches that record's provider through the daemon and changes the
/// record; what the workspace's own tree publishes (making an agent) is still decided there; an
/// address neither publishes is refused in words; and a viewer of the workspace adds no emoji.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one person's calls at the workspace's app, each beside the last, read top to bottom"
)]
fn the_workspaces_record_is_changed_through_its_own_provider_and_its_tree_decides_as_before() {
    use crate::device::record_actions_tests::{AGENTS, EMOJI, PNG, Record};
    use tilo_actions::remote::{ActionProvider as _, ReceiptStatus};

    let Some(root) = isolated_root(WORKSPACE_RECORD_CALL_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    // The daemon's connections call from its runtime, where its providers spawn their work.
    let _runtime = tilo_rt::app().handle().enter();
    let workspace = daemon.workspace().unwrap();
    let (tree, caller) = daemon.connection_tree_in(Some(&workspace)).unwrap();
    let request = |target: RemoteActionTarget, argument: serde_json::Value| {
        let mut req = invoke_request(
            target,
            InvokeArgument::Json(argument.as_object().cloned().unwrap()),
        );
        req.wait_ms = Some(20_000);
        req
    };
    let at = |record: &Record, action: &str| RemoteActionTarget {
        provider: record.app.to_owned(),
        address: tilo_actions::ActionAddress::new(record.kind, action),
    };
    let reads = |record: &Record, text: &str| {
        let deadline = Instant::now() + tilo_test_env::hang_bound();
        loop {
            let read = tilo_rt::app().handle().block_on(record.reads(
                &daemon.workspaces,
                &workspace,
                text,
            ));
            if read || Instant::now() > deadline {
                return read;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    };

    // What the record holds now: a write refused has nothing to wait for.
    let holds = |record: &Record, text: &str| {
        tilo_rt::app()
            .handle()
            .block_on(record.reads(&daemon.workspaces, &workspace, text))
    };

    let added = tree
        .invoke(
            &caller,
            request(
                at(&EMOJI, "add-emoji"),
                json!({"name": "dot", "image": PNG}),
            ),
        )
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten();
    assert!(
        matches!(&added, Some(Ok(receipt)) if matches!(receipt.status, ReceiptStatus::Completed { .. })),
        "the person's add reaches the emoji record: {added:?}"
    );
    assert!(reads(&EMOJI, "dot"), "the record holds the emoji added");

    let made = tree
        .invoke(
            &caller,
            request(
                RemoteActionTarget::workspace_governance(
                    &workspace,
                    tilo_actions::remote::WORKSPACE_AGENT_CREATE,
                ),
                json!({"name": "Ranger"}),
            ),
        )
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten();
    assert!(
        matches!(&made, Some(Ok(receipt)) if matches!(receipt.status, ReceiptStatus::Completed { .. })),
        "the workspace's tree still makes the person's agent: {made:?}"
    );
    assert!(
        reads(&AGENTS, "Ranger"),
        "the agent is in the workspace's record"
    );
    // The record of agents is changed through the tree alone: asked at the record itself, the
    // person's call makes no agent.
    let beside = tree
        .invoke(
            &caller,
            request(at(&AGENTS, "create-agent"), json!({"name": "Beside"})),
        )
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten();
    assert!(
        !matches!(&beside, Some(Ok(receipt)) if matches!(receipt.status, ReceiptStatus::Completed { .. })),
        "the record of agents makes none beside the tree: {beside:?}"
    );
    assert!(!holds(&AGENTS, "Beside"), "and holds none of it");

    let nowhere = tree
        .invoke(
            &caller,
            request(
                RemoteActionTarget {
                    provider: tilo_actions::remote::WORKSPACE_GOVERNANCE_PROVIDER.to_owned(),
                    address: tilo_actions::ActionAddress::new("workspace.nothing", "add"),
                },
                json!({}),
            ),
        )
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten();
    assert!(
        matches!(&nowhere, Some(Err(error)) if !error.to_string().is_empty()),
        "an address nothing of the workspace publishes is refused in words: {nowhere:?}"
    );

    // A person the workspace lets only view adds nothing to its emoji.
    let viewer = ed25519_dalek::SigningKey::from_bytes(&[0x76; 32]);
    let viewer_device = ed25519_dalek::SigningKey::from_bytes(&[0x77; 32]);
    let owner = daemon.workspaces.device_cert();
    tilo_rt::app()
        .handle()
        .block_on(daemon.workspaces.copies().add_member(
            &workspace,
            &owner,
            tilo_workspace_service::workspaces::AddMemberRequest {
                request_id: [0x76; 32],
                user_public_key: viewer.verifying_key().to_bytes(),
                place: tilo_workspace_service::workspaces::MemberPlace::Role(
                    tilo_server_protocol::workspaces::Role::Viewer,
                ),
                name: Some("Vera".into()),
            },
        ))
        .expect("the owner adds a viewer");
    let as_viewer = Caller::authenticated(
        viewer.verifying_key().to_bytes(),
        viewer_device.verifying_key().to_bytes(),
    )
    .in_workspace(workspace.clone());
    let refused = daemon
        .workspaces
        .copies()
        .providers()
        .invoke(
            &as_viewer,
            request(
                at(&EMOJI, "add-emoji"),
                json!({"name": "vera", "image": PNG}),
            ),
        )
        .and_then(|pending| {
            pending
                .wait_timeout(tilo_test_env::hang_bound())
                .ok()
                .flatten()
        });
    assert!(
        !matches!(&refused, Some(Ok(receipt)) if matches!(receipt.status, ReceiptStatus::Completed { .. })),
        "a viewer's add is refused: {refused:?}"
    );
    assert!(!holds(&EMOJI, "vera"), "and the record holds none of it");
}

const PROGRAMS_RUN_TEST: &str = "device::services::tests::the_run_a_persons_programs_are_handed_admits_them_until_the_device_is_revoked";

/// The run the daemon hands a person's programs admits the very caller it hands them, the
/// device's keys and the run's execution alike, so each call of theirs acts as the person. Once
/// the person's root revokes the device, the program's next call, its listing and the actions its
/// windows show are refused as from a removed device, and so is every call of a run admitted
/// again for a call that waited.
#[cfg(target_os = "linux")]
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one revocation's whole flow, through every way a run is reached"
)]
fn the_run_a_persons_programs_are_handed_admits_them_until_the_device_is_revoked() {
    use tilo_actions::remote::ActionProvider as _;

    let Some(root) = isolated_root(PROGRAMS_RUN_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let (run, caller) = daemon
        .person_programs_api(&workspace)
        .expect("the person's programs have a run in their workspace");
    let cert = daemon.workspaces.device_cert();
    assert_eq!(
        caller.acting().person_id(),
        Some(hex::encode(cert.user_public_key).as_str()),
        "the programs act as the person: {caller:?}"
    );
    assert_eq!(
        caller.device_public_key(),
        Some(&cert.device_public_key),
        "the programs' calls carry this device's key: {caller:?}"
    );
    let issue = || {
        invoke_json(
            tilo_device_identity::login::PROVIDER,
            tilo_device_identity::login::RESOURCE,
            tilo_device_identity::login::ISSUE,
            serde_json::Map::from_iter([("server".to_owned(), true.into())]),
        )
    };
    let call = |request| {
        run.invoke(&caller, request)
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .expect("the daemon answers the call")
    };
    // The run admits the programs, and the device answers them itself: only the person adds a
    // computer.
    let first = call(issue());
    assert!(
        matches!(&first, Err(ActionCallError::Refused { reason })
            if reason == crate::device::ticket::NOT_ASKED_FOR),
        "the run admits the caller it handed the programs: {first:?}"
    );
    let (again, admitted) = admits_again(&daemon.broker, &daemon.workspaces, &daemon.actor)(
        &crate::device::asked::Run::Own {
            workspace: workspace.clone(),
            pressed: None,
        },
    )
    .expect("a call that waited is admitted again while the device acts");

    let record = device_root_record().expect("the device keeps its person's root");
    let person_root = tilo_identity::store::load_from_path(record).expect("the root reads");
    let revoke = |key: &tilo_user_identity::DeviceCert| {
        let mut entry = tilo_user_identity::RevocationEntry {
            user_public_key: key.user_public_key,
            revoked_device_public_key: key.device_public_key,
            revoked_at_ns: tilo_clock::unix_now_ns(),
            reason: tilo_user_identity::RevocationReason::Compromised,
            signature: [0; 64],
        };
        tilo_user_identity::sign_revocation_entry(&mut entry, &person_root)
            .expect("the root signs");
        tilo_rt::app()
            .handle()
            .block_on(daemon.serving().copies().announce_revocations(vec![entry]))
            .expect("the device takes its revocation in");
    };

    // The person's root revokes this device while the program goes on.
    revoke(&cert);
    let removed = |answer: Option<Result<(), ActionCallError>>, what: &str| {
        let answer = answer.unwrap_or_else(|| panic!("{what} is answered"));
        assert!(
            matches!(answer, Err(ActionCallError::DeviceRemoved { .. })),
            "{what} is refused as from a removed device: {answer:?}"
        );
    };
    removed(
        run.query(&caller, tilo_actions::remote::CatalogueQuery::default())
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .map(|answer| answer.map(drop)),
        "the program's listing",
    );
    removed(
        run.shown_actions(
            &caller,
            tilo_actions::shown::ShownAsk {
                actions: Vec::new(),
                after: None,
                wait_ms: None,
            },
        )
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .map(|answer| answer.map(drop)),
        "what its windows show",
    );
    removed(
        again
            .run(&caller, issue(), tilo_actions::remote::Admitted::default())
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .map(|answer| answer.map(drop)),
        "the call that waited, run again",
    );
    let watched = again.watch(&caller, &issue());
    assert!(
        watched
            .as_ref()
            .is_err_and(|said| said == "This device was removed from your devices."),
        "the call that waited is watched no more: {:?}",
        watched.map(drop)
    );
    assert!(
        admitted.execution_is_live(),
        "the run admitted again is live until it ends"
    );
    again.retire_execution(&admitted);
    assert!(
        !admitted.execution_is_live(),
        "a revoked run still ends: {admitted:?}"
    );
    let refused = call(issue());
    let Err(removed @ ActionCallError::DeviceRemoved { .. }) = &refused else {
        panic!("the program's next call is refused as from a removed device: {refused:?}");
    };
    assert_eq!(
        removed.to_string(),
        "This device was removed from your devices.",
        "the person reads why"
    );
}

const PLAIN_MCP_ROOT_ACTIONS_TEST: &str =
    "device::services::tests::a_plain_mcp_session_is_no_way_to_the_persons_root";

/// A plain `tilo mcp` connection is a program of the person's, never them: certifyKey,
/// releaseHalf and answerSignIn, which only their root signs, are refused on it, and the
/// connection says which agent of theirs it is.
#[test]
fn a_plain_mcp_session_is_no_way_to_the_persons_root() {
    use std::io::{BufRead as _, Write as _};
    use std::os::unix::net::UnixStream;

    let Some(root) = isolated_root(PLAIN_MCP_ROOT_ACTIONS_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let tickets = (*daemon.tickets).clone();
    tilo_rt::app().handle().block_on(async {
        daemon.asked.serve_at_root(&daemon.workspaces, tickets);
    });
    let socket = crate::device::local::tests::native_endpoint(&daemon, &root);

    // A plain connection of the person's account, as `tilo mcp` opens one: no agent line, so
    // the device's own MCP client, an agent of the person's and never the person.
    let stream = UnixStream::connect(&socket).unwrap();
    stream
        .set_read_timeout(Some(tilo_test_env::hang_bound()))
        .unwrap();
    let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
    writeln!(
        &stream,
        "{}",
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "plain connection", "version": "0"}}})
    )
    .unwrap();
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let initialized: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(
        initialized["result"]["serverInfo"]["name"], "tilo-runtime",
        "{initialized}"
    );
    let mut call = |id: u64, path: &str, args: &serde_json::Value| {
        writeln!(
            &stream,
            "{}",
            json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {
                "name": "tilo_do",
                "arguments": {"path": path, "args": args, "wait_ms": 1500},
                "_meta": {"so.tilo.mcp": {"structured": true}}}})
        )
        .unwrap();
        let mut answer = String::new();
        reader.read_line(&mut answer).unwrap();
        let answer: serde_json::Value = serde_json::from_str(&answer).unwrap();
        answer
    };
    let hex32 = |byte: u8| hex::encode([byte; 32]);
    let calls = [
        ("devices#certifyKey", json!({"key": hex32(0x31)})),
        (
            "devices#releaseHalf",
            json!({"cert": hex32(0x32), "sealed_half": hex32(0x33),
                   "request_digest": hex32(0x34), "ephemeral": hex32(0x35)}),
        ),
        (
            "devices#answerSignIn",
            json!({"audience": "https://example.test", "challenge": hex32(0x36)}),
        ),
    ];
    for (id, (path, args)) in calls.iter().enumerate() {
        let answer = call(id as u64 + 2, path, args);
        let structured = &answer["result"]["structuredContent"];
        assert_eq!(
            answer["result"]["isError"], true,
            "a plain connection is answered no {path} by the root: {answer}"
        );
        assert_eq!(
            structured["error"]["code"], "refused",
            "a plain connection is refused {path} with its cause, not as the workspace's: {answer}"
        );
        let needs_press = crate::i18n::t("device-root-action-needs-your-press");
        assert!(
            structured["error"]["message"]
                .as_str()
                .is_some_and(|said| said.contains(needs_press.as_str())),
            "a plain connection reads why {path} is the person's own press: {answer}"
        );
        assert!(
            structured["result"].is_null(),
            "a plain connection signs nothing for {path}: {answer}"
        );
    }

    // The connection tells its client which agent of the person it is, as it does its agent.
    let agent = device_agent_id(&daemon.workspaces.device_cert().user_public_key, MCP_CLIENT);
    assert_eq!(
        initialized["result"]["serverInfo"]["agent"],
        agent.as_str(),
        "the connection names the agent it acts as: {initialized}"
    );
}

const AGENT_SESSION_ISSUE_TEST: &str =
    "device::services::tests::an_agents_session_asks_its_person_for_a_ticket_and_signs_nothing";

/// An agent's MCP session presents the agent, so the device judges it as one: a ticket it asks
/// for, or waits for, is put to the person, and what only their root signs is refused it.
#[test]
fn an_agents_session_asks_its_person_for_a_ticket_and_signs_nothing() {
    let Some(root) = isolated_root(AGENT_SESSION_ISSUE_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let mcp = daemon
        .agent_session_in(("reviewer", "Reviewer"), &workspace, (None, None))
        .expect("the agent's session starts");
    assert!(
        mcp.execution_caller().acting().is_agent(),
        "the session presents its agent"
    );
    let call = |id: u64, path: &str, args: serde_json::Value| {
        tilo_rt::app()
            .block_on(
                mcp.handle(json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
                "params": {"name": "tilo_do",
                    "arguments": {"path": path, "args": args, "wait_ms": 500},
                    "_meta": {"so.tilo.mcp": {"structured": true}}}})),
            )
            .expect("the runtime runs the session's call")
            .expect("the session answers")
    };
    let mut asked_ids = Vec::new();
    for (id, args) in [(1, json!({})), (2, json!({"wait": true}))] {
        let asked = call(id, "devices#issue", args);
        let structured = &asked["result"]["structuredContent"];
        assert_eq!(
            structured["status"], "asked",
            "the agent's ask waits for its person, and runs nothing: {asked}"
        );
        for key in ["ticket", "cert", "device", "label"] {
            assert!(
                structured.get(key).is_none(),
                "no {key} is answered the agent before its person says yes: {asked}"
            );
        }
        asked_ids.push(
            structured["invocation_id"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        );
    }
    // The wait is kept as the person's ask on a device that keeps their root, as the issue is:
    // it issues nothing, but it would tell the agent which computer took their ticket.
    let waiting = asked_ids[1]
        .parse()
        .expect("the wait answers the invocation it was asked under");
    let ask = kept_ask(&daemon, waiting, &asked_ids[1]);
    assert_eq!(
        ask.dispatch,
        tilo_actions::remote::asked::AT_ROOT,
        "the root of a device of theirs answers the wait"
    );
    assert!(
        matches!(&ask.facts.by, tilo_actions::remote::asked::AskedBy::Agent(named)
            if named.name == "Reviewer"),
        "the wait says which agent asks: {:?}",
        ask.facts.by
    );
    // The device's record of the call names the agent, not the person whose run carries it.
    let agent_id = mcp
        .execution_caller()
        .acting()
        .agent_id()
        .expect("the session acts as an agent")
        .to_owned();
    let recorded = daemon.invocations.listed(&workspace);
    for id in &asked_ids {
        let record = recorded
            .iter()
            .find(|record| record.request.invocation.to_string() == *id)
            .unwrap_or_else(|| panic!("the ask {id} is recorded"));
        assert!(
            record.caller.acting().is_agent(),
            "the call's record names the agent its connection is: {:?}",
            record.caller.acting()
        );
        assert_eq!(
            record.asked.acting().agent_id(),
            Some(agent_id.as_str()),
            "the record says which agent asked"
        );
    }
    let refused = call(
        3,
        "devices#certifyKey",
        json!({"key": hex::encode([0x41; 32])}),
    );
    assert_eq!(
        refused["result"]["structuredContent"]["error"]["code"], "refused",
        "an agent's session certifies no key: {refused}"
    );
}

const AGENT_RUN_REFUSES_PERSONS_CALLER_TEST: &str =
    "device::services::tests::an_agents_run_admits_no_caller_of_the_persons_own";

/// Who acts is the caller a connection presents, and an agent's run admits no caller of the
/// person's own: the person's admission caller arriving at it is a stranger, so its ticket
/// answer is no person's either.
#[test]
fn an_agents_run_admits_no_caller_of_the_persons_own() {
    use tilo_actions::remote::ActionProvider as _;

    let Some(root) = isolated_root(AGENT_RUN_REFUSES_PERSONS_CALLER_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let (provider, agent) = the_devices_agent(&daemon, &workspace, AGENT_TICKET_AGENT);
    assert!(
        agent.acting().is_agent(),
        "the run's connection is its agent"
    );
    let session = provider
        .session
        .as_ref()
        .expect("the agent's run was admitted");
    // The person's own caller, whose admission this run is: no caller of an agent's run.
    let person = session.admission.caller().clone();
    assert!(
        !session.admits(&person),
        "an agent's run admits no person's own caller"
    );
    let request = tilo_actions::remote::InvokeRequest {
        asks: false,
        on_behalf_of: None,
        invocation: tilo_actions::InvocationId::new(),
        target: RemoteActionTarget {
            provider: tilo_device_identity::login::PROVIDER.to_owned(),
            address: tilo_actions::ActionAddress::new(
                tilo_device_identity::login::RESOURCE,
                tilo_device_identity::login::ISSUE,
            ),
        },
        argument: InvokeArgument::Json(
            json!({"wait": true})
                .as_object()
                .cloned()
                .unwrap_or_default(),
        ),
        context: None,
        confirmation: None,
        revision: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    };
    let refused = provider
        .invoke(&person, request)
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten();
    // A root-only action names its cause at a run that is no person's own: it is the person's
    // own press, which a run admitted for an agent has none of.
    assert!(
        matches!(
            refused,
            Some(Err(tilo_actions::remote::ActionCallError::Refused { ref reason }))
                if reason.contains(
                    crate::i18n::t("device-root-action-needs-your-press").as_str())
        ),
        "the person's own caller is no person at an agent's ticket answer: {refused:?}"
    );
}

const AGENT_CONNECTION_ENDS_RUN_TEST: &str =
    "device::services::tests::an_agents_connection_ends_the_run_it_was_admitted_in";

/// The agent's connection is the run's own, in the execution the person's admission made: once
/// it closes, the run it was admitted in ends, as a run's own connection ends its run.
#[test]
fn an_agents_connection_ends_the_run_it_was_admitted_in() {
    use tilo_actions::remote::ActionProvider as _;

    let Some(root) = isolated_root(AGENT_CONNECTION_ENDS_RUN_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let provider = daemon.provider_for(&workspace).unwrap();
    let admission = provider.admission().expect("the device admitted a run");
    let person = admission.caller().clone();
    let time = daemon.policy_origin.capture().unwrap();
    let (host, connection, _cert, _agent) = provider
        .agent_session_of(admission, &time, |person| {
            (device_agent_id(person, MCP_CLIENT), MCP_CLIENT.to_owned())
        })
        .expect("the agent's session starts");
    assert_eq!(
        connection.execution_id(),
        person.execution_id(),
        "the connection presents the agent in the person's execution"
    );
    assert!(connection.acting().is_agent(), "{connection:?}");
    assert!(
        person.execution_is_live(),
        "the run is live while its connection is"
    );
    // The connection ends: what the transport does to the run it served.
    host.retire_execution(&connection);
    assert!(
        !person.execution_is_live(),
        "the person's run ends with the connection admitted for it"
    );
}

/// `devices#revoke` for `device`, as the person's own shell asks it: the device action every
/// device of theirs serves, which keeps a revocation their root signs.
fn revoke_device(device: [u8; 32]) -> InvokeRequest {
    InvokeRequest {
        asks: false,
        on_behalf_of: None,
        invocation: tilo_actions::InvocationId::new(),
        target: RemoteActionTarget {
            provider: tilo_device_identity::login::PROVIDER.to_owned(),
            address: tilo_actions::ActionAddress::new(
                tilo_device_identity::login::RESOURCE,
                tilo_device_identity::login::REVOKE,
            ),
        },
        argument: InvokeArgument::Json(serde_json::Map::from_iter([(
            "device".to_owned(),
            hex::encode(device).into(),
        )])),
        context: None,
        confirmation: None,
        revision: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    }
}

/// Revoke `device` through `tickets`, a device of the person's and the action its ticket server
/// answers: the real action, run where this computer keeps their root, as their shell asks it.
fn revoke_through(
    daemon: &Daemon,
    tickets: &Tickets,
    caller: &Caller,
    device: [u8; 32],
    workspace: &str,
) {
    let receipt = device_action(
        (&daemon.invocations, Some(&daemon.asked)),
        tickets,
        (caller, true),
        caller,
        revoke_device(device),
        workspace,
    )
    .wait_timeout(tilo_test_env::hang_bound())
    .ok()
    .flatten()
    .expect("the device answers the revocation")
    .expect("the person's revocation runs");
    assert!(
        matches!(
            receipt.status,
            tilo_actions::remote::ReceiptStatus::Completed { .. }
        ),
        "the revocation runs where the person's root is: {:?}",
        receipt.status
    );
}

const PLAIN_MCP_KEY_REVOKED_TEST: &str =
    "device::services::tests::a_plain_mcp_sessions_key_is_its_agent_and_its_revocation_ends_it";

/// A plain `tilo mcp` connection acts under the key this device made for its `mcp` agent, so its
/// person revoking that key ends the connection, rather than the session going on as the
/// computer's own.
#[test]
fn a_plain_mcp_sessions_key_is_its_agent_and_its_revocation_ends_it() {
    use std::io::{BufRead as _, Write as _};
    use std::os::unix::net::UnixStream;
    use std::time::{Duration, Instant};

    let Some(root) = isolated_root(PLAIN_MCP_KEY_REVOKED_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let device = daemon.workspaces.device_cert();
    // The session a plain connection is handed acts under the key its agent has, never the
    // computer's own.
    let factory = daemon
        .mcp_session_factory(&workspace)
        .expect("the daemon hands a plain connection a session");
    let plain = factory(tilo_mcp::Asked::default()).expect("the session opens");
    let (person, key) = plain
        .key()
        .expect("the session acts under a key of its own");
    assert_eq!(person, device.user_public_key);
    assert_ne!(
        key, device.device_public_key,
        "a plain session is its agent, not the computer itself"
    );
    // A plain connection, as `tilo mcp` opens one: no agent line, so the device's own MCP
    // client, an agent of the person's.
    let socket = crate::device::local::tests::native_endpoint(&daemon, &root);
    let stream = UnixStream::connect(&socket).unwrap();
    stream
        .set_read_timeout(Some(tilo_test_env::hang_bound()))
        .unwrap();
    let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
    let mut exchange = |sent: serde_json::Value| {
        writeln!(&stream, "{sent}").unwrap();
        let mut answer = String::new();
        reader.read_line(&mut answer).unwrap();
        serde_json::from_str::<serde_json::Value>(&answer)
            .unwrap_or_else(|error| panic!("{error}: {answer}"))
    };
    let initialized = exchange(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-06-18", "capabilities": {},
                   "clientInfo": {"name": "plain connection", "version": "0"}}}));
    assert_eq!(initialized["result"]["serverInfo"]["name"], "tilo-runtime");
    let listed = exchange(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}));
    assert!(listed["result"]["tools"].is_array(), "{listed}");
    // Their root takes the agent's key back through the device action their shell asks, as they
    // take a device back: this computer keeps their root, so it signs and runs the revocation
    // here itself.
    let caller = daemon
        .provider_for(&workspace)
        .unwrap()
        .admission_caller()
        .expect("the person's own run");
    revoke_through(&daemon, &daemon.tickets, &caller, key, &workspace);
    assert!(
        daemon
            .workspaces
            .copies()
            .revocations()
            .revoked_at(&person, &key)
            .is_some(),
        "the device holds the agent's key revoked"
    );
    // The connection is cut, rather than answering as the computer's own, and told an agent's
    // words: the key it presented is an agent's, which its person connects again, so it is no
    // key to approve a new one of.
    stream
        .set_read_timeout(Some(Duration::from_millis(200)))
        .unwrap();
    // The connection's own loop looks for its ending every few milliseconds; the bound only
    // catches one that was never cut.
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut told = None;
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {
                let said: serde_json::Value =
                    serde_json::from_str(&line).unwrap_or(serde_json::Value::Null);
                if said.get("error").is_some() {
                    told = Some(said);
                }
            }
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => break,
        }
        assert!(
            Instant::now() < deadline,
            "the connection ends once its key is revoked"
        );
    }
    let told = told.expect("the connection tells its client why it ends");
    assert_eq!(
        told["error"]["message"],
        crate::i18n::t("agent-key-revoked"),
        "a plain session is told an agent's words: {told}"
    );
    assert_eq!(
        told["error"]["data"]["code"],
        tilo_actions::remote::KEY_REVOKED,
        "the code says the key was revoked: {told}"
    );
    assert!(
        told["error"]["data"]["next_steps"].is_null(),
        "an agent's key is not one to approve again: {told}"
    );
}

const PLAIN_MCP_COMPUTER_REVOKED_TEST: &str =
    "device::services::tests::a_plain_mcp_connection_ends_when_its_computer_is_revoked";

/// A plain `tilo mcp` connection is this computer's own: its person revoking the computer ends
/// the connection there and then, as revoking the agent key it acts under does.
#[test]
fn a_plain_mcp_connection_ends_when_its_computer_is_revoked() {
    use ed25519_dalek::SigningKey;
    use std::io::{BufRead as _, Write as _};
    use std::os::unix::net::UnixStream;
    use std::time::{Duration, Instant};

    let Some(root) = isolated_root(PLAIN_MCP_COMPUTER_REVOKED_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let device = daemon.workspaces.device_cert();
    let socket = crate::device::local::tests::native_endpoint(&daemon, &root);
    let stream = UnixStream::connect(&socket).unwrap();
    stream
        .set_read_timeout(Some(tilo_test_env::hang_bound()))
        .unwrap();
    let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
    let mut exchange = |sent: serde_json::Value| {
        writeln!(&stream, "{sent}").unwrap();
        let mut answer = String::new();
        reader.read_line(&mut answer).unwrap();
        serde_json::from_str::<serde_json::Value>(&answer)
            .unwrap_or_else(|error| panic!("{error}: {answer}"))
    };
    exchange(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-06-18", "capabilities": {},
                   "clientInfo": {"name": "plain connection", "version": "0"}}}));
    // Their root takes the computer back through the device action one of their other devices
    // serves, as a person revokes this computer from another of theirs: this computer keeps the
    // record the revocation is written into, and refuses the computer from that answer on.
    let record = device_root_record().expect("the device keeps its person's root");
    let person_root = tilo_identity::store::load_from_path(record).expect("the root reads");
    let another = SigningKey::from_bytes(&[0x51; 32]);
    let mut certificate = device.clone();
    another
        .verifying_key()
        .to_bytes()
        .clone_into(&mut certificate.device_public_key);
    "another computer".clone_into(&mut certificate.device_label);
    certificate.signature = [0; 64];
    tilo_user_identity::sign_device_cert(&mut certificate, &person_root)
        .expect("the root signs the other computer's certificate");
    let elsewhere = {
        let _entered = tilo_rt::part().handle().enter();
        let kept = device_root_record().expect("the root's record reads again");
        Tickets::new(
            (another, certificate),
            daemon.serving().endpoint(),
            None,
            Arc::new(move || Ok(Some(tilo_identity::store::load_from_path(kept.clone())?))),
            None,
            Some(Arc::clone(daemon.serving())),
            tilo_device_identity::login::Place::at(
                root.join("another-computer"),
                tilo_device_identity::IdentityPaths::under(root.join("another-computer/keys")),
            ),
            daemon.serving().copies().action_service(),
        )
    };
    let caller = daemon
        .provider_for(&workspace)
        .unwrap()
        .admission_caller()
        .expect("the person's own run");
    revoke_through(
        &daemon,
        &elsewhere,
        &caller,
        device.device_public_key,
        &workspace,
    );
    // The connection is cut, rather than going on as a computer its person took back.
    stream
        .set_read_timeout(Some(Duration::from_millis(200)))
        .unwrap();
    // The connection's own loop looks for its ending every few milliseconds; the bound only
    // catches one that was never cut.
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => break,
        }
        assert!(
            Instant::now() < deadline,
            "the connection ends once its computer is revoked"
        );
    }
}

const AGENT_SEARCH_READS_TEST: &str =
    "device::services::tests::an_agents_session_searches_what_the_agent_may_read";

/// The device's search is answered by the reading agent: what a workspace's owner alone keeps,
/// the agent capped below them finds in none of its results, and the person still finds it.
#[test]
fn an_agents_session_searches_what_the_agent_may_read() {
    use tilo_workspace_records::search::Answers as _;

    let Some(root) = isolated_root(AGENT_SEARCH_READS_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let mcp = daemon
        .agent_session_in(("reviewer", "Reviewer"), &workspace, (None, None))
        .expect("the agent's session starts");
    let search = daemon
        .workspaces
        .search()
        .expect("the daemon keeps a search index");
    // A document of the record a workspace's owner alone reads, found by its title.
    search.index().apply(
        &tilo_workspace_search::IndexKey::new("so.tilo.ownership", &workspace, "ownership"),
        tilo_resource::search_index::IndexDelta {
            upsert: vec![tilo_resource::search_index::IndexEntry {
                key: "ownership".to_owned(),
                resource: "ownership".to_owned(),
                title: "Zanzibar labels".to_owned(),
                ..Default::default()
            }],
            ..Default::default()
        },
    );
    let hits = |caller: &Caller| {
        search
            .find(caller, "zanzibar")
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .and_then(Result::ok)
            .unwrap_or_default()
            .iter()
            .map(|found| found.label.clone())
            .collect::<Vec<_>>()
    };
    assert!(
        hits(&mcp.execution_caller()).is_empty(),
        "an agent capped below the owner finds none of what they alone keep"
    );
    let person = daemon
        .provider_for(&workspace)
        .unwrap()
        .admission_caller()
        .expect("the person's run");
    assert_eq!(
        hits(&person),
        ["Zanzibar labels"],
        "the person finds what they alone keep"
    );
}

const AGENT_DEVICE_SETTING_TEST: &str =
    "device::services::tests::an_agents_connection_writes_no_device_setting_its_person_is_denied";

/// A device setting written over an agent's connection is decided at the setting's node as the
/// agent: the person's own write of the same setting is kept, and the agent's, refused where the
/// workspace denies the agent there, keeps nothing.
#[test]
fn an_agents_connection_writes_no_device_setting_its_person_is_denied() {
    use crate::device::records::{PROVIDER, RESOURCE, SET};
    use tilo_actions::remote::DEVICE_SETTINGS_REFUSED;

    const SETTING: &str = "session-wallpapers";

    let Some(root) = isolated_root(AGENT_DEVICE_SETTING_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let provider = daemon.provider_for(&workspace).unwrap();
    let admission = provider.admission().expect("the device admitted a run");
    let time = daemon.policy_origin.capture().unwrap();
    let (agent, connection, _cert, _named) = provider
        .agent_session_of(admission, &time, |person| {
            (device_agent_id(person, MCP_CLIENT), MCP_CLIENT.to_owned())
        })
        .expect("the agent's session starts");
    let records = daemon
        .workspaces
        .device_records()
        .expect("the person's services keep the device's records")
        .clone();
    let writing = |value: &serde_json::Value| {
        InvokeRequest::plain(
            RemoteActionTarget {
                provider: PROVIDER.to_owned(),
                address: tilo_actions::ActionAddress::new(RESOURCE, SET),
            },
            serde_json::Map::from_iter([
                ("name".to_owned(), json!(SETTING)),
                ("value".to_owned(), value.clone()),
            ]),
        )
    };
    // The person's workspace denies their agent this setting.
    let device = daemon.workspaces.device_cert().device_public_key;
    let person = hex::encode(daemon.workspaces.device_cert().user_public_key);
    let deny = tilo_action_policy::Grant {
        id: tilo_action_policy::GrantId::new("deny:agent:device-setting"),
        grantee: tilo_action_policy::Grantee::agent(
            connection
                .acting()
                .agent_id()
                .expect("the session acts as an agent"),
            person.as_str(),
        ),
        node: tilo_workspace_service::workspaces::server_controls::settings_node(
            &workspace, &device, SETTING,
        ),
        kinds: tilo_action_types::KindSet::ALL,
        answer: tilo_action_policy::Answer::Deny,
        lifetime: tilo_action_types::Lifetime::UntilRevoked,
        granted_by: tilo_action_policy::Grantee::person(person.as_str()),
    };
    tilo_rt::app()
        .handle()
        .block_on(daemon.workspaces.copies().commit_own_change(
            &workspace,
            tilo_peer_state::workspace_membership::WorkspaceMembershipCommand::Member {
                change: tilo_action_policy::Change::Grant(deny),
            },
            None,
        ))
        .expect("the person writes the workspace's grants");
    let refused = answered(agent.invoke(&connection, writing(&json!({"hue": 1}))))
        .expect("the device answers the agent's write");
    let ReceiptStatus::Failed { error } = &refused.status else {
        panic!(
            "the agent's write is decided as the agent: {:?}",
            refused.status
        );
    };
    assert!(
        error.message.contains(DEVICE_SETTINGS_REFUSED),
        "the agent's write is refused at the setting's node as its own: {error:?}"
    );
    assert!(
        records.get(SETTING).is_none(),
        "the agent's refused write keeps nothing"
    );
    // The person's own shell writes the same setting, kept as theirs.
    let (shell, in_shell) = daemon.own_shell_in(&workspace).unwrap();
    let written = answered(shell.invoke(&in_shell, writing(&json!({"hue": 1}))))
        .expect("the shell's call is admitted");
    assert!(
        matches!(written.status, ReceiptStatus::Completed { .. }),
        "the person's write is kept: {:?}",
        written.status
    );
    assert!(
        records.get(SETTING).is_some(),
        "the person's setting is kept"
    );
}

/// A key the person made for their own programs (`seed` its key), reaching the one workspace it
/// was made for, entered there as every key of theirs is, and the run admitted for it: its calls
/// are the person's at the key.
fn server_key_run(
    daemon: &Daemon,
    workspace: &str,
    seed: u8,
) -> (
    RuntimeActionProvider,
    Caller,
    tilo_user_identity::DeviceCert,
) {
    let dir = super::this_accounts_root_dir().unwrap();
    let record = tilo_identity::store::resolve_active_identity(&dir).unwrap();
    let identity = tilo_identity::store::load_from_path(record).unwrap();
    let key = ed25519_dalek::SigningKey::from_bytes(&[seed; 32]);
    let now = tilo_clock::unix_now_ns();
    let mut cert = tilo_user_identity::DeviceCert {
        user_public_key: identity.group_public_key(),
        device_public_key: key.verifying_key().to_bytes(),
        device_label: "CI script".into(),
        capabilities: DeviceCapabilities::own_key_grant(
            tilo_user_identity::AgentScope::parse(workspace).unwrap(),
        ),
        issued_at_ns: now.saturating_sub(60_000_000_000),
        expires_at_ns: Some(now.saturating_add(3_600_000_000_000)),
        signature: [0; 64],
        issuer: None,
    };
    tilo_user_identity::sign_device_cert(&mut cert, &identity).unwrap();
    tilo_rt::app()
        .handle()
        .block_on(daemon.workspaces.copies().enter(
            workspace,
            (&cert, &key as &dyn collab_types::signer::DeviceSigner),
        ))
        .expect("the key enters the workspace");
    let (run, caller) = daemon
        .key_tree(&key, &cert, Some(workspace))
        .expect("the key's run is admitted");
    (run, caller, cert)
}

const SERVER_KEY_NOT_PERSON_TEST: &str =
    "device::services::tests::a_server_keys_run_is_no_device_person";

/// A server key is the key a person made for their own programs, reaching the one workspace it
/// was made for. There it acts as them, and it is never this device's person: what this device
/// answers its own person alone is refused it. The recovery words, a backup, a device's rename
/// and its taking back, the identities it keeps, the server's controls and the update's, and the
/// machines' disk recovery keys all answer it no, and it stops no agent's session here.
#[test]
fn a_server_keys_run_is_no_device_person() {
    use tilo_action_services::{machines, mcp_server};
    use tilo_actions::remote::{ActionCallError, ActionProvider as _};
    use tilo_device_identity::login;

    let Some(root) = isolated_root(SERVER_KEY_NOT_PERSON_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let (run, caller, cert) = server_key_run(&daemon, &workspace, 0x5a);
    assert!(
        caller.acting().is_person(),
        "a server key acts as its person, at the key: {caller:?}"
    );
    assert!(
        !run.is_the_person(&caller),
        "a server key's run is no device person: {caller:?}"
    );
    // A member session of the same key, as a device serving another host's workspace admits it,
    // is no device person either: its session names no agent, and the key is not this device's.
    let time = daemon.policy_origin.capture().unwrap();
    let (member, member_caller) = daemon
        .provider_for(&workspace)
        .unwrap()
        .member_session(&workspace, &cert, &time, None)
        .expect("the key is served here as a member's");
    assert!(
        !member.is_the_person(&member_caller),
        "a member session of a key is no device person: {member_caller:?}"
    );
    let device_call = |(resource, action): (&str, &str)| {
        let target = RemoteActionTarget {
            provider: login::PROVIDER.to_owned(),
            address: tilo_actions::ActionAddress::new(resource, action),
        };
        answered(run.invoke(
            &caller,
            InvokeRequest::plain(target, serde_json::Map::new()),
        ))
    };
    for action in [
        login::RECOVERY_WORDS,
        login::BACKUP,
        login::RENAME,
        login::REVOKE,
        login::UPDATE,
        login::USE_IDENTITY,
        login::REMOVE_IDENTITY,
        login::PROTECT_IDENTITY,
        login::CERTIFY_KEY,
        login::RELEASE_HALF,
        login::ANSWER_SIGN_IN,
        login::ISSUE,
    ] {
        let answer = device_call((login::RESOURCE, action));
        // What only the person's root signs is refused with its cause, their missing press; the
        // rest of the device's own actions are refused as the permissions are.
        let refused = match action {
            login::CERTIFY_KEY
            | login::RELEASE_HALF
            | login::ANSWER_SIGN_IN
            | login::REVOKE
            | login::ISSUE => {
                matches!(&answer, Err(ActionCallError::Refused { reason })
                    if reason.contains(
                        crate::i18n::t("device-root-action-needs-your-press").as_str()))
            }
            _ => matches!(&answer, Err(ActionCallError::NotPermitted)),
        };
        assert!(
            refused,
            "a server key is refused devices#{action}: {answer:?}"
        );
    }
    // The server's controls and this computer's turn among its person's servers are the
    // person's own asks, as its devices' are.
    for (resource, action) in [
        (super::super::ticket::SERVER, "status"),
        (super::super::ticket::UPDATES, super::super::ticket::PREPARE),
    ] {
        let answer = device_call((resource, action));
        assert!(
            matches!(&answer, Err(ActionCallError::NotPermitted)),
            "a server key is refused {resource}#{action}: {answer:?}"
        );
    }
    // The machines' disk recovery keys are read on this device's person's own connection.
    let keys = answered(run.invoke(
        &caller,
        InvokeRequest::plain(
            machines::target(machines::RECOVERY_KEYS),
            serde_json::Map::new(),
        ),
    ));
    assert!(
        matches!(&keys, Err(ActionCallError::Refused { reason })
            if reason.contains("only you read your machines")),
        "a server key reads no machine's recovery keys: {keys:?}"
    );
    // Stopping an agent's session on this device is the person's ask, never a key's.
    let stopped = run.stop_or_go_on(
        &caller,
        &InvokeRequest::plain(mcp_server::target(mcp_server::STOP), serde_json::Map::new()),
    );
    assert!(
        stopped.is_none(),
        "a server key neither stops nor lets go on an agent's session"
    );
}

const SERVER_KEY_READS_TEST: &str =
    "device::services::tests::a_server_keys_run_is_read_as_the_person_at_the_key";

/// The decisions that read who asks, read the caller alone. A key's run is the person at the key
/// in the workspace its grant reaches, as their own programs there are, never an agent's: it
/// reads that workspace's changes, and its tool calls are no agent's to list and stop.
#[test]
fn a_server_keys_run_is_read_as_the_person_at_the_key() {
    use tilo_actions::remote::ActionProvider as _;

    let Some(root) = isolated_root(SERVER_KEY_READS_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let (run, caller, _cert) = server_key_run(&daemon, &workspace, 0x5c);
    let feed = run
        .change_feed()
        .expect("this device reads its workspace's changes");
    let page = answered(feed.since(&caller, None));
    assert!(
        page.is_ok(),
        "a server key reads the changes of the workspace its grant reaches: {page:?}"
    );
    assert!(
        run.tool_started(&caller, &tilo_actions::InvocationId::new(), "a-tool")
            .is_none(),
        "a server key's tool call is no agent's to list and stop"
    );
}

const FOREIGN_PROGRAMS_TEST: &str =
    "device::services::tests::a_persons_program_on_a_foreign_computer_is_the_person";

/// The person's own programs on a computer their root certified as one Tilo does not control
/// (stock macOS, or another Linux, keeping no root) are the person there, as on a computer that
/// does: the call comes on this computer's own key, which is what decides who asks, never the cap
/// its certificate carries. What only their root's press answers is still theirs to reach there.
#[test]
fn a_persons_program_on_a_foreign_computer_is_the_person() {
    use tilo_actions::remote::ActionProvider as _;
    use tilo_device_identity::login;

    let Some(root) = isolated_root(FOREIGN_PROGRAMS_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let _entered = tilo_rt::app().handle().enter();
    let (programs, own) = daemon
        .person()
        .unwrap()
        .programs_provider(&workspace)
        .unwrap();
    assert!(
        programs.is_the_person(&own),
        "the person's programs on this computer are the person: {own:?}"
    );
    // The same computer, certified as a foreign one: the person's program there is admitted as
    // `admit_execution` admits one on that computer, on its own device key and marked foreign.
    let account = super::this_accounts_root_dir().unwrap();
    let record = tilo_identity::store::resolve_active_identity(&account).unwrap();
    let identity = tilo_identity::store::load_from_path(record).unwrap();
    let mut foreign = daemon.workspaces.device_cert();
    foreign.capabilities.foreign = true;
    tilo_user_identity::sign_device_cert(&mut foreign, &identity).unwrap();
    let session = programs.session.as_ref().unwrap();
    let admission = tilo_rt::app()
        .handle()
        .block_on(daemon.workspaces.copies().admit_execution(
            &workspace,
            &daemon.actor,
            &foreign,
            session.admission.presentation().to_vec(),
        ))
        .expect("the person is admitted on their foreign computer");
    let caller = admission.caller().clone();
    assert!(
        caller.is_foreign_device(),
        "the computer is no Tilo OS one: {caller:?}"
    );
    let run = programs.run_as(AdmittedRuntimeSession {
        policy_time: session.policy_time.clone(),
        provider: Arc::clone(&session.provider),
        admission,
        agent: None,
        delegated: None,
        projection: None,
        pressed: None,
        own_shell: false,
    });
    assert!(
        run.is_the_person(&caller),
        "the person's program on their foreign computer is still them: {caller:?}"
    );
    // A ticket for a new computer: their program there reaches it as theirs, as their shell here
    // does, and is not refused for that computer's cap.
    let target = RemoteActionTarget {
        provider: login::PROVIDER.to_owned(),
        address: tilo_actions::ActionAddress::new(login::RESOURCE, login::ISSUE),
    };
    let issued = answered(run.invoke(
        &caller,
        InvokeRequest::plain(
            target,
            serde_json::Map::from_iter([("server".to_owned(), json!(false))]),
        ),
    ));
    assert!(
        issued.is_ok(),
        "the person's program there asks for a ticket as their own: {issued:?}"
    );
}

const PLAIN_MCP_ISSUE_TEST: &str =
    "device::services::tests::a_plain_mcp_connection_asks_its_person_for_a_ticket";

/// A plain `tilo mcp` connection is the person's `mcp` agent, never them: the ticket it asks for
/// is put to its person as the agent's ask, and nothing is signed for it, even on a computer that
/// keeps their root and signs their own asks here.
#[test]
fn a_plain_mcp_connection_asks_its_person_for_a_ticket() {
    use std::io::{BufRead as _, Write as _};
    use std::os::unix::net::UnixStream;

    let Some(root) = isolated_root(PLAIN_MCP_ISSUE_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let tickets = (*daemon.tickets).clone();
    tilo_rt::app().handle().block_on(async {
        daemon.asked.serve_at_root(&daemon.workspaces, tickets);
    });
    let socket = crate::device::local::tests::native_endpoint(&daemon, &root);
    let stream = UnixStream::connect(&socket).unwrap();
    stream
        .set_read_timeout(Some(tilo_test_env::hang_bound()))
        .unwrap();
    let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
    writeln!(
        &stream,
        "{}",
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "plain connection", "version": "0"}}})
    )
    .unwrap();
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    writeln!(
        &stream,
        "{}",
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
            "name": "tilo_do",
            "arguments": {"path": "devices#issue", "args": {}, "wait_ms": 1500},
            "_meta": {"so.tilo.mcp": {"structured": true}}}})
    )
    .unwrap();
    let mut answer = String::new();
    reader.read_line(&mut answer).unwrap();
    let answer: serde_json::Value = serde_json::from_str(&answer).unwrap();
    let structured = &answer["result"]["structuredContent"];
    assert_eq!(
        structured["status"], "asked",
        "the ticket a plain connection asks for waits for its person: {answer}"
    );
    assert!(
        structured.get("ticket").is_none() && structured.get("cert").is_none(),
        "nothing is signed for a plain connection before its person says yes: {answer}"
    );
    // The ask is the agent's, not the person's own: the connection presents its agent, and the
    // record its person reads names it, never them.
    let workspace = daemon.workspace().unwrap();
    let asked = structured["invocation_id"]
        .as_str()
        .unwrap_or_else(|| panic!("the ask answers its invocation: {answer}"))
        .to_owned();
    let recorded = daemon.invocations.listed(&workspace);
    let record = recorded
        .iter()
        .find(|record| record.request.invocation.to_string() == asked)
        .unwrap_or_else(|| panic!("the ask {asked} is recorded: {answer}"));
    assert!(
        record.caller.acting().is_agent(),
        "a plain connection's ask is its agent's, not the person's own: {:?}",
        record.caller.acting()
    );
}

const PROGRAM_WORDS_TEST: &str =
    "device::services::tests::a_programs_call_for_the_recovery_words_waits_for_its_person";

/// A program of the person's at the daemon's socket asks for the recovery words: the words are
/// the person's to give, so a program's call waits as its ask, named by the program, and the
/// program's own answer to it is refused. Their own shell reads the words as before.
#[test]
fn a_programs_call_for_the_recovery_words_waits_for_its_person() {
    use tilo_actions::remote::asked::{AskedRecords as _, CONFIRMED_BY_THE_SYSTEM};
    use tilo_actions::remote::{ActionProvider as _, InvocationReceipt, ReceiptStatus};
    use tilo_device_identity::login::{PROVIDER, RECOVERY_WORDS, RESOURCE};

    let Some(root) = isolated_root(PROGRAM_WORDS_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let store = super::asked_store(&daemon.workspaces).expect("the device keeps asked records");
    let tickets = (*daemon.tickets).clone();
    tilo_rt::app().handle().block_on(async {
        daemon.asked.serve_at_root(&daemon.workspaces, tickets);
    });
    let (program, as_program) = daemon
        .program_tree_from(Some(&workspace), "probe", None)
        .unwrap();
    let request = invoke_json(PROVIDER, RESOURCE, RECOVERY_WORDS, serde_json::Map::new());
    let invocation = request.invocation;
    let receipt = program
        .invoke(&as_program, request)
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the daemon answers the call")
        .expect("the call is admitted");
    assert!(
        !matches!(receipt.status, ReceiptStatus::Completed { .. }),
        "a program is answered no recovery words: {:?}",
        receipt.status
    );

    // The call waits as the program's ask, named by it.
    let person = daemon.workspaces.device_cert().user_public_key;
    let until = Instant::now() + Duration::from_secs(60);
    let asked = loop {
        let rows = store.asked_of(&person);
        if let Some(row) = rows
            .iter()
            .find(|asked| asked.record.record == invocation.0.to_string())
            .cloned()
        {
            break row;
        }
        assert!(Instant::now() < until, "the words wait as an ask: {rows:?}");
        std::thread::sleep(Duration::from_millis(25));
    };
    assert!(
        asked.action.ends_with(&format!("#{RECOVERY_WORDS}")),
        "the ask is for the recovery words: {}",
        asked.action
    );

    // The program answers no ask of its own: only the person's shell does.
    let resolve = invoke_json(
        tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER,
        asked.record.record,
        tilo_actions::remote::asked::RESOLVE,
        serde_json::Map::from_iter([("resolution".to_owned(), json!("approve"))]),
    );
    let answer = program
        .invoke(&as_program, resolve)
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the daemon answers the answer");
    let refused = match answer {
        Err(error)
        | Ok(InvocationReceipt {
            status: ReceiptStatus::Rejected { error },
            ..
        }) => error.to_string(),
        Ok(receipt) => panic!("a program answers its own ask: {receipt:?}"),
    };
    assert!(
        refused.contains(CONFIRMED_BY_THE_SYSTEM),
        "the program's answer is refused: {refused}"
    );
}

const SHELL_WORDS_TEST: &str =
    "device::services::tests::the_persons_shell_reads_the_recovery_words";

/// The person's own shell asks for the recovery words on the link the daemon made for it alone:
/// their shell is answered them, as it was before a program's call is asked instead.
#[test]
fn the_persons_shell_reads_the_recovery_words() {
    use tilo_actions::remote::{ActionProvider as _, ReceiptStatus};
    use tilo_device_identity::login::{PROVIDER, RECOVERY_WORDS, RESOURCE};

    let Some(root) = isolated_root(SHELL_WORDS_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let (shell, in_shell) = daemon.own_shell_in(&workspace).unwrap();
    let answered = shell
        .invoke(
            &in_shell,
            invoke_json(PROVIDER, RESOURCE, RECOVERY_WORDS, serde_json::Map::new()),
        )
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the daemon answers their shell")
        .expect("their shell is admitted");
    let ReceiptStatus::Completed { output } = answered.status else {
        panic!(
            "their own shell is answered the words: {:?}",
            answered.status
        );
    };
    let words = output.value.unwrap_or_default();
    assert!(
        words
            .get("words")
            .and_then(|words| words.as_str())
            .is_some_and(|words| !words.is_empty()),
        "their shell reads the words: {words:?}"
    );
}

const FRAMES_WORDS_TEST: &str =
    "device::services::tests::an_agents_action_frames_call_for_the_recovery_words_waits";

/// An agent's connection answers action frames as a program of the person's at this device: a
/// frame that asks for the recovery words gets none without the person's press, and waits as
/// that program's ask.
#[test]
fn an_agents_action_frames_call_for_the_recovery_words_waits() {
    use tilo_actions::remote::asked::AskedRecords as _;
    use tilo_actions::remote::{ActionProvider as _, ReceiptStatus};
    use tilo_device_identity::login::{PROVIDER, RECOVERY_WORDS, RESOURCE};

    let Some(root) = isolated_root(FRAMES_WORDS_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let store = super::asked_store(&daemon.workspaces).expect("the device keeps asked records");
    let tickets = (*daemon.tickets).clone();
    tilo_rt::app().handle().block_on(async {
        daemon.asked.serve_at_root(&daemon.workspaces, tickets);
    });
    let (frames, as_program) = daemon
        .program_tree(Some(&workspace), "agent-frames")
        .unwrap();
    let request = invoke_json(PROVIDER, RESOURCE, RECOVERY_WORDS, serde_json::Map::new());
    let invocation = request.invocation;
    let receipt = frames
        .invoke(&as_program, request)
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the daemon answers the call")
        .expect("the call is admitted");
    assert!(
        !matches!(receipt.status, ReceiptStatus::Completed { .. }),
        "an agent's frames are answered no recovery words: {:?}",
        receipt.status
    );

    // The frame waits as the program's ask for the words.
    let person = daemon.workspaces.device_cert().user_public_key;
    let until = Instant::now() + Duration::from_secs(60);
    let asked = loop {
        let rows = store.asked_of(&person);
        if let Some(row) = rows
            .iter()
            .find(|asked| asked.record.record == invocation.0.to_string())
            .cloned()
        {
            break row;
        }
        assert!(Instant::now() < until, "the words wait as an ask: {rows:?}");
        std::thread::sleep(Duration::from_millis(25));
    };
    assert!(
        asked.action.ends_with(&format!("#{RECOVERY_WORDS}")),
        "the ask is for the recovery words: {}",
        asked.action
    );
}

/// A provider the person's shell serves on the device, as its settings are: it lists the action
/// a call names, as a shell's settings provider lists the setting that call names, and the
/// daemon's dispatch answers every call it sends with a completed receipt, which is all these
/// tests read of it.
struct ServedAnswer;

impl tilo_actions::remote::ActionProvider for ServedAnswer {
    fn query(
        &self,
        _: &Caller,
        query: tilo_actions::remote::CatalogueQuery,
    ) -> tilo_actions::remote::Pending<Result<tilo_actions::remote::CataloguePage, ActionCallError>>
    {
        use tilo_actions::remote::{CataloguePage, CatalogueResource, CatalogueRow};
        use tilo_actions::{
            ActionDescriptor, ActionState, ExecutionLocus, InputSpec, OperationKind,
        };
        let Some(address) = query.target else {
            return tilo_actions::remote::Pending::ready(Ok(CataloguePage::default()));
        };
        let action = ActionDescriptor {
            did: None,
            state: ActionState::default(),
            semantic_identity: None,
            resource_kind: address.resource.clone(),
            resource_label: address.resource.clone(),
            action_label: address.action.clone(),
            keywords: Vec::new(),
            icon: None,
            description: None,
            locus: ExecutionLocus::ClientLocal,
            kind: OperationKind::Effect,
            params: Vec::new(),
            contract: tilo_actions::ActionContract::default(),
            input: InputSpec::None,
            view: None,
            address: address.clone(),
        };
        let row = CatalogueRow {
            provider: tilo_actions::remote::settings_resources::PROVIDER.to_owned(),
            app_id: tilo_actions::remote::settings_resources::APP.to_owned(),
            resource: CatalogueResource {
                id: address.resource.clone(),
                kind: address.resource.clone(),
                label: address.resource,
                presentation: None,
            },
            action: Some(action),
            ..CatalogueRow::default()
        };
        tilo_actions::remote::Pending::ready(Ok(CataloguePage {
            rows: vec![row],
            ..CataloguePage::default()
        }))
    }

    fn invoke(
        &self,
        _: &Caller,
        request: InvokeRequest,
    ) -> tilo_actions::remote::Pending<
        Result<tilo_actions::remote::InvocationReceipt, ActionCallError>,
    > {
        tilo_actions::remote::Pending::ready(Ok(tilo_actions::remote::InvocationReceipt {
            invocation: request.invocation,
            status: tilo_actions::remote::ReceiptStatus::Completed {
                output: tilo_actions::ActionOutput::default(),
            },
        }))
    }

    fn observe(
        &self,
        _: &Caller,
        _: &tilo_actions::InvocationId,
    ) -> Option<tilo_actions::remote::InvocationState> {
        None
    }

    fn cancel(
        &self,
        _: &Caller,
        _: &tilo_actions::InvocationId,
    ) -> tilo_actions::remote::Pending<Result<(), ActionCallError>> {
        tilo_actions::remote::Pending::ready(Ok(()))
    }
}

/// The image the programs of [`ThePersonsAndPrograms`] run: the path the kernel names and the
/// SHA-256 the daemon reads there, as a dial that takes a connection always carries, so what the
/// person's grants name that program decide its calls.
const PROGRAM_IMAGE: (&str, [u8; 32]) = ("/usr/bin/sleep", [7; 32]);

/// A daemon serving one person, with the calls three callers of it make: the person on their
/// own connection, a program that dialled its socket, and a program the shell of a seat handed
/// over there.
struct ThePersonsAndPrograms {
    daemon: Arc<Daemon>,
    own: (tilo_api::session::Provider, Caller),
    bare: (tilo_api::session::Provider, Caller),
    handed: (tilo_api::session::Provider, Caller),
}

impl ThePersonsAndPrograms {
    fn start(test: &str) -> Option<Self> {
        let root = isolated_root(test)?;
        let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
        let workspace = daemon.workspace.clone();
        let own = daemon.connection_tree_in(Some(&workspace)).unwrap();
        let image = (PROGRAM_IMAGE.0.to_owned(), PROGRAM_IMAGE.1);
        let bare = daemon
            .program_tree_from(Some(&workspace), "probe", Some(&image))
            .unwrap();
        let handed = daemon
            .enter_handed_program(&workspace, (7, "probe"), Some(&image))
            .unwrap();
        let handed = (
            handed.provider,
            handed.caller.expect("a handed program acts as a caller"),
        );
        Some(Self {
            daemon,
            own,
            bare,
            handed,
        })
    }

    /// What each caller is answered for `request`: the person's own call, and each program's.
    fn answers(
        &self,
        request: &InvokeRequest,
    ) -> (
        Result<tilo_actions::remote::InvocationReceipt, ActionCallError>,
        Result<tilo_actions::remote::InvocationReceipt, ActionCallError>,
        Result<tilo_actions::remote::InvocationReceipt, ActionCallError>,
    ) {
        let answer = |(provider, caller): &(tilo_api::session::Provider, Caller)| {
            let request = InvokeRequest {
                invocation: tilo_actions::InvocationId::new(),
                ..request.clone()
            };
            provider
                .invoke(caller, request)
                .wait_timeout(tilo_test_env::hang_bound())
                .ok()
                .flatten()
                .expect("the daemon answers")
        };
        (answer(&self.own), answer(&self.bare), answer(&self.handed))
    }
}

fn a_call(
    provider: &str,
    resource: &str,
    action: &str,
    arguments: serde_json::Value,
) -> InvokeRequest {
    let argument = match arguments {
        serde_json::Value::Object(arguments) => InvokeArgument::Json(arguments),
        _ => InvokeArgument::None,
    };
    InvokeRequest {
        asks: false,
        on_behalf_of: None,
        invocation: tilo_actions::InvocationId::new(),
        target: RemoteActionTarget {
            provider: provider.to_owned(),
            address: tilo_actions::ActionAddress::new(resource, action),
        },
        argument,
        context: None,
        confirmation: None,
        revision: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    }
}

/// A program is not the person: the passphrase this device's person shares between their
/// computers is theirs, and a program gets neither it nor a word about it, as it gets nothing of
/// an action nothing answers. Their own session gets its answer.
#[test]
fn a_program_gets_no_wifi_passphrase_this_device_keeps_for_its_person() {
    use tilo_actions::remote::ReceiptStatus;

    let Some(calls) = ThePersonsAndPrograms::start(
        "device::services::tests::a_program_gets_no_wifi_passphrase_this_device_keeps_for_its_person",
    ) else {
        return;
    };
    let request = a_call(
        "tilo.wifi",
        "wifi",
        "lookup",
        json!({"ssid": "Home", "security": "wpa3"}),
    );
    let (own, bare, handed) = calls.answers(&request);
    let own = own.expect("the person's own call is answered");
    let ReceiptStatus::Completed { output } = own.status else {
        panic!("the person's own call is answered as it is asked: {own:?}");
    };
    assert_eq!(
        output.value.unwrap_or_default()["password"],
        serde_json::Value::Null,
        "this device shared no passphrase of Home yet, and tells its person so"
    );
    for (who, answered) in [
        ("a program that dialled", bare),
        ("a seat's handed program", handed),
    ] {
        assert_eq!(
            answered.unwrap_err(),
            ActionCallError::UnknownAction,
            "{who} is answered as if Wi-Fi's passphrase is nothing this device serves"
        );
    }
}

/// A program is not the person: the vault's own actions a tilolang app calls by address — keeping
/// and forgetting a code generator's seed — are missing to a program, as a seed nothing here
/// answers is. The person's own call reaches them.
#[test]
fn a_program_gets_no_vault_seed_this_device_keeps_for_its_person() {
    use tilo_actions::remote::ReceiptStatus;

    let Some(calls) = ThePersonsAndPrograms::start(
        "device::services::tests::a_program_gets_no_vault_seed_this_device_keeps_for_its_person",
    ) else {
        return;
    };
    // The vault's own actions are served where the vault is, once the person's agents run, as
    // this device's daemon serves them: registered here as the daemon registers them.
    let _ = tilo_rt::app().block_on(async {
        tilo_app_host::vault_actions::register(calls.daemon.workspaces());
    });
    let request = a_call(
        "so.tilo.vault",
        "vault.item",
        "keep",
        json!({"issuer": "made-up-service", "secret": "JBSWY3DPEHPK3PXP"}),
    );
    let (own, bare, handed) = calls.answers(&request);
    assert!(
        matches!(
            own,
            Ok(tilo_actions::remote::InvocationReceipt {
                status: ReceiptStatus::Accepted | ReceiptStatus::Completed { .. },
                ..
            })
        ),
        "the person's own call reaches the vault: {own:?}"
    );
    for (who, answered) in [
        ("a program that dialled", bare),
        ("a seat's handed program", handed),
    ] {
        assert_eq!(
            answered.unwrap_err(),
            ActionCallError::UnknownAction,
            "{who} is answered as if the vault's actions are nothing this device serves"
        );
    }
}

/// A program is not the person: the settings the person's shell serves on this device are missing
/// to a program, as a setting nothing here serves is. The person's own session gets its answer.
#[test]
fn a_program_gets_no_setting_the_persons_shell_serves_on_this_device() {
    use tilo_actions::remote::{ReceiptStatus, settings_resources};

    let Some(calls) = ThePersonsAndPrograms::start(
        "device::services::tests::a_program_gets_no_setting_the_persons_shell_serves_on_this_device",
    ) else {
        return;
    };
    // What a shell serves on this device under the person's settings provider, as `Served`
    // registers its link's provider: the dispatch answers every call it sends.
    calls
        .daemon
        .workspaces()
        .providers()
        .serve(
            settings_resources::PROVIDER,
            settings_resources::APP,
            tilo_workspace_service::workspaces::providers::Reach::ThisDevice,
            Arc::new(ServedAnswer),
        )
        .expect("the person's settings provider is free on a fresh daemon");
    let request = a_call(
        settings_resources::PROVIDER,
        "settings.appearance",
        "set",
        json!({"edit": {"field": "theme", "value": "dark"}}),
    );
    let (own, bare, handed) = calls.answers(&request);
    assert!(
        matches!(
            own,
            Ok(tilo_actions::remote::InvocationReceipt {
                status: ReceiptStatus::Completed { .. },
                ..
            })
        ),
        "the person's own session reaches the settings their shell serves: {own:?}"
    );
    for (who, answered) in [
        ("a program that dialled", bare),
        ("a seat's handed program", handed),
    ] {
        assert_eq!(
            answered.unwrap_err(),
            ActionCallError::UnknownAction,
            "{who} is answered as if the setting is nothing this device serves"
        );
    }
}

/// A program that may not invoke an action is not listed it either: what this device keeps for
/// the person alone is missing to a program's catalogue, as it is missing to its calls, so a
/// denied action reads as one nothing here serves. The person's own catalogue lists it.
#[test]
fn a_program_is_not_listed_what_this_device_keeps_for_its_person_alone() {
    use tilo_actions::remote::{ActionProvider as _, CatalogueQuery};

    let Some(calls) = ThePersonsAndPrograms::start(
        "device::services::tests::a_program_is_not_listed_what_this_device_keeps_for_its_person_alone",
    ) else {
        return;
    };
    let listed = |(provider, caller): &(tilo_api::session::Provider, Caller),
                  name: Option<&str>| {
        provider
            .query(
                caller,
                CatalogueQuery {
                    provider: name.map(str::to_owned),
                    ..CatalogueQuery::default()
                },
            )
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .expect("the daemon answers")
            .expect("the catalogue is listed")
    };
    let wifi = super::super::wifi::PROVIDER;
    let own = listed(&calls.own, Some(wifi));
    assert!(
        !own.rows.is_empty(),
        "the person's own catalogue lists what their device answers: {own:?}"
    );
    for (who, program) in [
        ("a program that dialled", &calls.bare),
        ("a seat's handed program", &calls.handed),
    ] {
        let page = listed(program, Some(wifi));
        assert!(
            page.rows.is_empty() && page.providers.is_empty(),
            "{who} is listed what it may not invoke: {page:?}"
        );
        let workspace = tilo_actions::remote::WORKSPACE_GOVERNANCE_PROVIDER;
        let directory = listed(program, None);
        assert!(
            directory
                .providers
                .iter()
                .any(|entry| entry.provider == workspace),
            "{who} cannot find the workspace"
        );
        assert!(
            !directory
                .providers
                .iter()
                .any(|entry| entry.provider == wifi),
            "{who} can discover private Wi-Fi controls"
        );
        assert!(
            !listed(program, Some(workspace)).rows.is_empty(),
            "{who} cannot list the workspace's actions"
        );
    }
}

/// A program is not the person at what the workspace's host keeps for them either: their vault,
/// their accounts and their models are the workspace's, decided by its grants, and a program no
/// grant names reaches none of them, as it reaches no action nothing serves. The person's own
/// calls do.
#[allow(
    clippy::too_many_lines,
    reason = "the whole read: the person's add and what each program is refused"
)]
#[test]
fn a_program_gets_no_workspace_vault_accounts_or_models() {
    use tilo_actions::remote::{ReceiptStatus, VAULT_PROVIDER};

    let Some(calls) = ThePersonsAndPrograms::start(
        "device::services::tests::a_program_gets_no_workspace_vault_accounts_or_models",
    ) else {
        return;
    };
    let answers = |request: &InvokeRequest| calls.answers(request);
    let own = |answered: Result<_, ActionCallError>| {
        answered.expect("the person's own call reaches the workspace's vault and accounts")
    };

    let add = a_call(
        VAULT_PROVIDER,
        "vault",
        "add",
        json!({"kind": "login", "secret": "hunter2", "title": "Mail"}),
    );
    let (added, bare, handed) = answers(&add);
    let ReceiptStatus::Completed { output } = own(added).status else {
        panic!("the person's own call adds the login");
    };
    let reference = output
        .value
        .as_ref()
        .and_then(|view| view.get("reference"))
        .and_then(serde_json::Value::as_str)
        .expect("the login's reference is answered")
        .to_owned();
    for (who, answered) in [
        ("a program that dialled", bare),
        ("a seat's handed program", handed),
    ] {
        assert_eq!(
            answered.unwrap_err(),
            ActionCallError::UnknownAction,
            "{who} is answered as if the vault is nothing the workspace's host keeps"
        );
    }

    // What the person reads back: the secret they kept, the items there, the accounts, and a
    // change of the vault. Each is missing to a program, as an action nothing serves is.
    let person = [
        a_call(VAULT_PROVIDER, "vault", "list", json!({})),
        a_call(
            VAULT_PROVIDER,
            "vault",
            "reveal",
            json!({"item": reference}),
        ),
        a_call(
            tilo_workspace_records::accounts::PROVIDER,
            "accounts",
            "list",
            json!({}),
        ),
        a_call(
            VAULT_PROVIDER,
            "vault",
            "remove",
            json!({"item": reference}),
        ),
    ];
    for request in &person {
        let (answered, bare, handed) = answers(request);
        let answered = own(answered);
        if request.target.address.action == "reveal" {
            assert_eq!(
                answered.status,
                ReceiptStatus::Completed {
                    output: tilo_actions::ActionOutput {
                        value: Some(json!({"value": "hunter2"})),
                        resources: Vec::new(),
                    },
                },
                "the person's own call reads the secret they kept"
            );
        }
        for (who, refused) in [
            ("a program that dialled", bare),
            ("a seat's handed program", handed),
        ] {
            assert_eq!(
                refused.unwrap_err(),
                ActionCallError::UnknownAction,
                "{who} is answered as if `{}` reaches nothing the workspace's host keeps",
                request.target.address.action
            );
        }
    }

    // The person's models are the ones their shell reaches: a program gets none of them either.
    let models = a_call(
        tilo_workspace_records::models::PROVIDER,
        "models",
        "list",
        json!({}),
    );
    let (_, bare, handed) = answers(&models);
    for (who, refused) in [
        ("a program that dialled", bare),
        ("a seat's handed program", handed),
    ] {
        assert_eq!(
            refused.unwrap_err(),
            ActionCallError::UnknownAction,
            "{who} is answered as if the person's models are its to list"
        );
    }
}

/// A program that dialled the daemon carries the image it runs, as a real dial does, and no
/// grant from its person names it: the workspace's vault is missing to it, as it is to a program
/// that carries none. A refusal by the grants is what a real dial meets.
#[test]
fn a_program_with_an_image_no_grant_names_is_refused_the_workspaces_vault() {
    use tilo_actions::remote::VAULT_PROVIDER;

    let Some(calls) = ThePersonsAndPrograms::start(
        "device::services::tests::a_program_with_an_image_no_grant_names_is_refused_the_workspaces_vault",
    ) else {
        return;
    };
    let listed = a_call(VAULT_PROVIDER, "vault", "list", json!({}));
    let (answered, bare, handed) = calls.answers(&listed);
    answered.expect("the person's own call lists the workspace's vault");
    for (who, refused) in [
        ("a program that dialled", bare),
        ("a seat's handed program", handed),
    ] {
        assert_eq!(
            refused.unwrap_err(),
            ActionCallError::UnknownAction,
            "{who} carries the image it runs, and no grant of its person names it: the vault is \
             missing to it"
        );
    }
}

/// A program its person's own grant names, at the image it runs, reaches the workspace's vault:
/// the grant is what a program's reach is, and the dispatch carries the image it read into the
/// run the workspace's host decides by.
#[test]
fn a_program_its_person_granted_at_its_image_reaches_the_workspaces_vault() {
    use tilo_action_policy::{Answer, Grant, Grantee, TreePath};
    use tilo_action_types::KindSet;
    use tilo_actions::remote::{ReceiptStatus, VAULT_PROVIDER};

    let Some(calls) = ThePersonsAndPrograms::start(
        "device::services::tests::a_program_its_person_granted_at_its_image_reaches_the_workspaces_vault",
    ) else {
        return;
    };
    let workspace = calls.daemon.workspace.clone();
    let grant = Grant::new(
        "the probe reads the vault",
        Grantee::Program {
            path: PROGRAM_IMAGE.0.to_owned(),
            sha256: PROGRAM_IMAGE.1,
        },
        TreePath::workspace(workspace.as_str())
            .app(tilo_app_id::apps::PASSWORDS)
            .kind(tilo_app_id::passwords::VAULT_KIND)
            .rest()
            .action("list"),
        KindSet::READ_UNDOABLE,
        Answer::Allow,
        Grantee::person(calls.daemon.actor.clone()),
    );
    let _ = tilo_rt::app().block_on(async {
        tilo_workspace_service::workspaces::fixtures::record_grants(
            calls.daemon.workspaces(),
            &workspace,
            &[grant],
        )
        .await;
    });
    let listed = a_call(VAULT_PROVIDER, "vault", "list", json!({}));
    let (answered, bare, handed) = calls.answers(&listed);
    answered.expect("the person's own call lists the workspace's vault");
    for (who, reached) in [
        ("a program that dialled", bare),
        ("a seat's handed program", handed),
    ] {
        let reached = reached.unwrap_or_else(|refused| {
            panic!("the grant its person gave it at its image admits {who}: {refused:?}")
        });
        assert!(
            matches!(reached.status, ReceiptStatus::Completed { .. }),
            "the vault answers {who} as its person granted: {reached:?}"
        );
    }
}

/// A program is not the person at the services their workspace connected: the connections are
/// kept for the person, decided by the workspace's grants, and a program no grant names lists
/// none of them. The person's own call does.
#[test]
fn a_program_gets_no_workspace_connections() {
    use tilo_workspace_records::connections::{LIST, PROVIDER, RESOURCE};

    let Some(calls) = ThePersonsAndPrograms::start(
        "device::services::tests::a_program_gets_no_workspace_connections",
    ) else {
        return;
    };
    let listed = a_call(PROVIDER, RESOURCE, LIST, json!({}));
    let (answered, bare, handed) = calls.answers(&listed);
    answered.expect("the person's own call lists the workspace's connections");
    for (who, refused) in [
        ("a program that dialled", bare),
        ("a seat's handed program", handed),
    ] {
        assert_eq!(
            refused.unwrap_err(),
            ActionCallError::UnknownAction,
            "{who} is answered as if the connections are nothing the workspace's host keeps"
        );
    }
}

/// A program is not the person at the log of what they were told: a host answers it neither to a
/// program that dialled the daemon nor to one a seat handed over, and the person's own call does.
#[test]
fn a_program_gets_no_workspace_telling() {
    use tilo_person_services::person_telling::{PROVIDER, addresses};

    let Some(calls) = ThePersonsAndPrograms::start(
        "device::services::tests::a_program_gets_no_workspace_telling",
    ) else {
        return;
    };
    let told = a_call(PROVIDER, addresses::RESOURCE, addresses::LIST, json!({}));
    let (answered, bare, handed) = calls.answers(&told);
    answered.expect("the person's own call reads what they were told");
    for (who, refused) in [
        ("a program that dialled", bare),
        ("a seat's handed program", handed),
    ] {
        assert_eq!(
            refused.unwrap_err(),
            ActionCallError::UnknownAction,
            "{who} is answered as if what the person was told is nothing this device keeps"
        );
    }
}

/// A program is not the person at their formats and the zone their views are shown in: neither a
/// program that dialled the daemon nor one a seat handed over reads them or chooses a zone, and
/// the person's own calls do both.
#[test]
fn a_program_gets_no_workspace_formats() {
    use tilo_action_services::formats;
    use tilo_actions::remote::ReceiptStatus;

    let Some(calls) = ThePersonsAndPrograms::start(
        "device::services::tests::a_program_gets_no_workspace_formats",
    ) else {
        return;
    };
    let answers = |request: &InvokeRequest| calls.answers(request);
    let own = |answered: Result<_, ActionCallError>| {
        answered.expect("the person's own call reaches their formats")
    };
    let refused = |answered: Result<_, ActionCallError>, what: &str, who: &str| {
        assert_eq!(
            answered.unwrap_err(),
            ActionCallError::UnknownAction,
            "{who} is answered as if {what} is nothing this device keeps for the person"
        );
    };

    // The person chooses the zone their views are shown in, then reads their formats.
    let chose = a_call(
        formats::PROVIDER,
        formats::RESOURCE,
        formats::CHOOSE_ZONE,
        json!({"zone": "Europe/Berlin"}),
    );
    let (answered, _, _) = answers(&chose);
    own(answered);
    let read = a_call(
        formats::PROVIDER,
        formats::RESOURCE,
        formats::READ,
        json!({}),
    );
    let (answered, bare, handed) = answers(&read);
    own(answered);
    refused(bare, "the person's formats", "a program that dialled");
    refused(handed, "the person's formats", "a seat's handed program");

    // A program tries to choose another zone: it is refused, and the person's stands. Only the
    // programs ask, so the person's own call does not choose it either.
    let change = a_call(
        formats::PROVIDER,
        formats::RESOURCE,
        formats::CHOOSE_ZONE,
        json!({"zone": "Pacific/Auckland"}),
    );
    let changed = |(provider, caller): &(tilo_api::session::Provider, Caller)| {
        let request = InvokeRequest {
            invocation: tilo_actions::InvocationId::new(),
            ..change.clone()
        };
        provider
            .invoke(caller, request)
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .expect("the daemon answers")
    };
    refused(
        changed(&calls.bare),
        "the person's zone",
        "a program that dialled",
    );
    refused(
        changed(&calls.handed),
        "the person's zone",
        "a seat's handed program",
    );
    let (answered, _, _) = answers(&read);
    let ReceiptStatus::Completed { output } = own(answered).status else {
        panic!("the person's own call reads their formats");
    };
    assert_eq!(
        output.value.unwrap_or_default()["chosenZone"],
        json!("Europe/Berlin"),
        "a program's choose-zone does not change the zone the person's views are shown in"
    );
}

/// A workspace kept on another device is answered by that device's host as the person its
/// transport certified, and the image a program runs does not travel with the call: until it
/// does, a program that dialled reaches nothing such a host keeps for the person.
#[test]
fn a_program_gets_no_workspace_kept_on_another_device() {
    use tilo_actions::remote::VAULT_PROVIDER;

    let Some(dir) = isolated_root(
        "device::services::tests::a_program_gets_no_workspace_kept_on_another_device",
    ) else {
        return;
    };
    // The dispatch a daemon answers the workspace's calls on: its broker, as the daemon starts.
    let daemon = Arc::new(Daemon::start_reporting(&dir, &mut |_| {}).unwrap());
    let dispatch = daemon.action_provider().unwrap();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let (root, _) = tilo_user_identity::UserIdentity::generate("Ada", 1);
        let state = tempfile::tempdir().unwrap();
        let host = super::super::ticket_tests::studio(&root, state.path()).await;
        let laptop = Arc::new(
            crate::device::workspaces::ServiceWorkspaces::open_for_test(
                &state.path().join("laptop"),
                &host.laptop_key,
                &host.laptop_cert,
                &tilo_api::daemon::enter::server_of(&host.login)
                    .await
                    .unwrap(),
            )
            .await
            .expect("the laptop's service opens"),
        );
        let entered = tilo_test_env::within(
            "the laptop to enter the person's workspace",
            tilo_api::daemon::enter::connect(&host.laptop_key, &host.login, Some(laptop.lent())),
        )
        .await
        .expect("the laptop enters");
        tilo_test_env::within("the laptop to hold it", laptop.hold(&entered)).await;

        // The dispatch, over the copy the laptop holds rather than a workspace it keeps.
        let provider = RuntimeActionProvider {
            workspace: host.workspace.clone(),
            workspaces: Arc::clone(&laptop),
            ..dispatch
        };
        let program = Caller::local_person(hex::encode(host.laptop_cert.user_public_key))
            .in_workspace(host.workspace.clone())
            .from_program("probe")
            .with_program_image("/usr/bin/probe", [1; 32]);
        let answered = provider
            .workspace_kept(&program, a_call(VAULT_PROVIDER, "vault", "list", json!({})))
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .expect("the laptop's dispatch answers");
        assert_eq!(
            answered.unwrap_err(),
            ActionCallError::UnknownAction,
            "a program that dialled is answered as if the vault is nothing the host keeps"
        );
        entered.close();
        host.server.shutdown().await;
    });
}

/// A daemon's dispatch over a workspace a laptop holds that the person's server keeps, with the
/// laptop's link to that server down while the server stays reachable, answers a program's
/// `request` as an action nothing serves: it is refused as it is wherever the workspace's host
/// answers it, never told that the device keeping the workspace is away, when what the person
/// reads there is what the laptop holds.
fn a_program_meets_the_workspace_with_its_link_down(test: &str, request: InvokeRequest) {
    let Some(dir) = isolated_root(test) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&dir, &mut |_| {}).unwrap());
    let dispatch = daemon.action_provider().unwrap();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let (root, _) = tilo_user_identity::UserIdentity::generate("Ada", 1);
        let state = tempfile::tempdir().unwrap();
        let host = super::super::ticket_tests::studio(&root, state.path()).await;
        let laptop = Arc::new(
            crate::device::workspaces::ServiceWorkspaces::open_for_test(
                &state.path().join("laptop"),
                &host.laptop_key,
                &host.laptop_cert,
                &tilo_api::daemon::enter::server_of(&host.login)
                    .await
                    .unwrap(),
            )
            .await
            .expect("the laptop's service opens"),
        );
        let entered = tilo_test_env::within(
            "the laptop to enter the person's workspace",
            tilo_api::daemon::enter::connect(&host.laptop_key, &host.login, Some(laptop.lent())),
        )
        .await
        .expect("the laptop enters");
        tilo_test_env::within("the laptop to hold it", laptop.hold(&entered)).await;
        let id = WorkspaceId::parse(&host.workspace).unwrap();
        let mut up = laptop
            .copies()
            .member_up(id)
            .expect("the laptop holds the workspace");
        tilo_test_env::within(
            "the laptop's link to the server keeping the workspace",
            up.wait_for(|up| *up),
        )
        .await
        .expect("the link is made");
        // The device serving the workspace drops its link to this laptop, as an outage does: the
        // link is down, what the laptop holds is what the person reads, and the server still
        // answers its device action service.
        host.hosted
            .direct()
            .link(id)
            .expect("the server serves the workspace it keeps")
            .end_link(
                host.laptop_cert.device_public_key,
                tilo_server_protocol::refusal::Refusal::Offline,
            );
        tilo_test_env::within(
            "the laptop's link to the server keeping the workspace to go down",
            up.wait_for(|up| !*up),
        )
        .await
        .expect("the link goes down");
        let workspace = host.workspace.clone();
        let provider = RuntimeActionProvider {
            workspace: workspace.clone(),
            workspaces: Arc::clone(&laptop),
            ..dispatch
        };
        let program = Caller::local_person(hex::encode(host.laptop_cert.user_public_key))
            .in_workspace(workspace)
            .from_program("probe")
            .with_program_image(PROGRAM_IMAGE.0, PROGRAM_IMAGE.1);
        let answered = provider
            .workspace_kept(&program, request)
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .expect("the laptop's dispatch answers");
        assert_eq!(
            answered.unwrap_err(),
            ActionCallError::UnknownAction,
            "a program is refused what the laptop holds as it is refused its host, and is never \
             told the device keeping the workspace is away"
        );
        entered.close();
        host.server.shutdown().await;
    });
}

/// A program is not the person at what a device holding the workspace keeps for them: with this
/// device's link to the workspace's host down, a program's call of the vault is refused as an
/// action nothing serves, rather than answered that the device keeping the workspace is away.
#[test]
fn a_program_gets_no_workspace_kept_when_this_devices_link_to_the_workspace_is_down() {
    use tilo_actions::remote::VAULT_PROVIDER;

    a_program_meets_the_workspace_with_its_link_down(
        "device::services::tests::a_program_gets_no_workspace_kept_when_this_devices_link_to_the_workspace_is_down",
        a_call(VAULT_PROVIDER, "vault", "list", json!({})),
    );
}

/// A program is not the person at what they were told either, where the workspace a laptop holds
/// is what the person reads: with the link to the host down, a program's call of their log is
/// refused.
#[test]
fn a_program_gets_no_workspace_telling_when_this_devices_link_to_the_workspace_is_down() {
    use tilo_person_services::person_telling::{PROVIDER, addresses};

    a_program_meets_the_workspace_with_its_link_down(
        "device::services::tests::a_program_gets_no_workspace_telling_when_this_devices_link_to_the_workspace_is_down",
        a_call(PROVIDER, addresses::RESOURCE, addresses::LIST, json!({})),
    );
}
