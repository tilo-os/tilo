//! Fixtures shared by the end-to-end tests: a host serving browsers over
//! HTTPS with a certificate their person's local CA issued, and certified devices.

#![allow(
    dead_code,
    reason = "each test binary uses a different subset of these fixtures"
)]

pub mod flow;
pub mod https;

use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tilo_session_client::{Cmd, Link, Outbox, TransportPhase};

use automerge::{AutoCommit, ROOT, ReadDoc as _, transaction::Transactable as _};
use collab_types::DocumentMutation;
use collab_types::DocumentRoute;
use collab_types::WorkspaceId;
use ed25519_dalek::{Signer as _, SigningKey};
use getrandom::{SysRng, rand_core::UnwrapErr};
use sha2::{Digest as _, Sha256};
use tilo_peer_state::workspace_documents::{DocumentPort as _, DocumentRead};
use tilo_runtime::device::keep::server::{KeptServer, Server, ServerIdentity};
use tilo_runtime::device::keep::web::{TlsSource, WebConfig, WebHandle};
use tilo_server_client::Carrier;
use tilo_server_client::ServerAddress;
use tilo_server_protocol::workspaces::{JoinReply, PreAdmission, Role};
use tilo_session_client::{PeerConfig, PeerFiles};
use tilo_test_env::SpawnUnderEnvLock as _;
use tilo_user_identity::{DeviceCapabilities, DeviceCert, RevocationList, sign_device_cert};
use tilo_workspace_service::workspaces::PreAdmitRequest;

pub const WORKSPACE: &str = "6f1d3a52-1c7e-4b8e-9d2a-0f4a8c3e5b71";
/// One step's wait: the longest passing test waiting on these takes 36 s whole on a loaded node.
const STEP: Duration = Duration::from_secs(60);

/// A test's scratch directory for a host's or a member's state, removed
/// with it. It is in memory where the system has one
/// ([`tilo_paths::memory_temp_dir`], `/dev/shm` on Linux), as `tilo-app`'s
/// test profiles are. Every write still syncs as it does for a person, but a
/// sync in memory costs nothing, where on a busy build node's shared disk one
/// waited up to seconds for every other writer's data: a host's channel
/// admission is a chain of synced writes (request, admission, acknowledgement),
/// and a page's keys then took longer than the host waits for them. These
/// tests prove what a page and a host do, not that a disk keeps data; the
/// server's durability tests keep the real disk.
pub fn scratch_dir() -> tempfile::TempDir {
    if let Some(memory) = tilo_paths::memory_temp_dir()
        && let Ok(directory) = tempfile::Builder::new()
            .prefix("browser-peer-test-")
            .tempdir_in(memory)
    {
        return directory;
    }
    tempfile::tempdir().unwrap()
}

/// The directory holding the runtime module (`pkg/`) a page test's driver
/// serves beside the page's own sources.
///
/// nextest builds it once for a run and hands it over as `TILO_PAGE_BUNDLE`
/// (`.config/nextest.toml`, `tools/build-page-bundle.sh`). A run that names
/// none — a plain `cargo test` — builds it here, once, before any driver
/// starts: built inside the driver, the wasm compile happened inside the
/// time the test gives the page to create its identity, and waited on
/// cargo's build lock behind the run's own compiles, so the page looked
/// hung and the test failed on a phase the page had not reached.
#[expect(
    clippy::expect_used,
    reason = "a fixture's module that cannot be built or handed over is the failure it reports"
)]
pub fn page_bundle() -> std::path::PathBuf {
    static BUNDLE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    BUNDLE
        .get_or_init(|| {
            if let Some(named) = std::env::var_os("TILO_PAGE_BUNDLE") {
                return std::path::PathBuf::from(named);
            }
            // The one build path, which hands the directory it built to a
            // nextest run through NEXTEST_ENV: a test reads it the same way.
            let handed = tempfile::NamedTempFile::new().unwrap();
            let mut build = std::process::Command::new("bash");
            build
                .arg(
                    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../../../tools/build-page-bundle.sh"),
                )
                .env("NEXTEST_ENV", handed.path());
            let exit = build
                .status_locked()
                .expect("the page's runtime module build starts");
            assert!(
                exit.success(),
                "the page's runtime module did not build ({exit})"
            );
            let named = std::fs::read_to_string(handed.path()).unwrap();
            let named = named
                .trim()
                .strip_prefix("TILO_PAGE_BUNDLE=")
                .expect("the build hands over the module it built");
            std::path::PathBuf::from(named)
        })
        .clone()
}

/// The test hosts' devices. A workspace's host writes the first state
/// of each record a member starts; the tests read what members wrote.
static HOSTS: std::sync::Mutex<std::collections::BTreeSet<[u8; 32]>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

/// Whether `device` is a test host's.
pub fn is_host(device: &[u8; 32]) -> bool {
    HOSTS.lock().unwrap().contains(device)
}

/// Whether `event` is a document a member wrote, not one of a host's.
pub fn workspace() -> tilo_server_protocol::WorkspaceId {
    tilo_server_protocol::WorkspaceId::parse(WORKSPACE).unwrap()
}

/// Have `server` host [`WORKSPACE`], the person's workspace, unless it does,
/// and admit `device` to it as its owner: what a page asks of its host
/// before it joins ([`Outbox::join_placed`](tilo_session_client::Outbox::join_placed)), done here for a peer
/// that reaches the host without the route that administers them.
pub async fn place(server: &Server, device: (&DeviceCert, &SigningKey)) {
    let workspaces = server.workspaces().unwrap();
    if workspaces.summary(WORKSPACE).await.is_err()
        && let Err(error) = workspaces
            .create_workspace("Workspace", Some(WORKSPACE))
            .await
    {
        // Another peer of the test may have placed it meanwhile.
        assert!(workspaces.summary(WORKSPACE).await.is_ok(), "{error}");
    }
    workspaces
        .enter(WORKSPACE, (device.0, device.1))
        .await
        .unwrap();
}

pub struct Device {
    pub key: SigningKey,
    pub cert: DeviceCert,
}

pub fn enrol(root: &SigningKey, label: &str, capabilities: DeviceCapabilities) -> Device {
    let key = SigningKey::generate(&mut UnwrapErr(SysRng));
    let mut cert = DeviceCert {
        user_public_key: root.verifying_key().to_bytes(),
        device_public_key: key.verifying_key().to_bytes(),
        device_label: label.into(),
        capabilities,
        issued_at_ns: 1,
        expires_at_ns: None,
        signature: [0; 64],
        issuer: None,
    };
    sign_device_cert(&mut cert, root).unwrap();
    Device { key, cert }
}

pub struct TestHost {
    pub server: KeptServer,
    pub web: WebHandle,
    /// The root of the person whose server it is, whose devices trust its certificate.
    pub person: [u8; 32],
}

pub async fn start_host(
    root: &SigningKey,
    host: &Device,
    state: &Path,
    web_listen: SocketAddr,
) -> TestHost {
    start_host_plain(root, host, state, web_listen, None).await
}

/// [`start_host`], also serving plain HTTP at `plain_listen`.
pub async fn start_host_plain(
    root: &SigningKey,
    host: &Device,
    state: &Path,
    web_listen: SocketAddr,
    plain_listen: Option<SocketAddr>,
) -> TestHost {
    start_host_admitting(root, host, state, web_listen, plain_listen, &[]).await
}

/// [`start_host_plain`], whose operator trust policy lets the people
/// `guests` (user roots) connect. Connecting is not membership: a guest
/// enters a workspace only through its invitation ([`entry_grant`], [`redeem`]).
pub async fn start_host_admitting(
    root: &SigningKey,
    host: &Device,
    state: &Path,
    web_listen: SocketAddr,
    plain_listen: Option<SocketAddr>,
    guests: &[[u8; 32]],
) -> TestHost {
    start_host_serving(
        root,
        host,
        state,
        web_listen,
        HostSettings {
            plain_listen,
            guests,
            fetch_proxy: None,
        },
    )
    .await
}

/// A host restarted with its state reset, at the ports the kernel picks: the
/// same identity, and so the same endpoint its pages dial, which reaches its
/// server as it comes up, as a host process restarted does. Nothing of the
/// stopped host's address is waited for or taken back.
pub async fn restart_host(root: &SigningKey, host: &Device, state: &Path) -> TestHost {
    start_host(root, host, state, "127.0.0.1:0".parse().unwrap()).await
}

/// What a test host serves beyond its secure listener.
#[derive(Default)]
pub struct HostSettings<'a> {
    /// Plain HTTP too, here.
    pub plain_listen: Option<SocketAddr>,
    /// People (user roots) its operator trust policy lets connect.
    pub guests: &'a [[u8; 32]],
    /// The fetch proxy it serves its pages.
    pub fetch_proxy: Option<tilo_runtime::device::keep::web::FetchProxySetup>,
}

/// A host serving what `settings` names.
pub async fn start_host_serving(
    root: &SigningKey,
    host: &Device,
    state: &Path,
    web_listen: SocketAddr,
    settings: HostSettings<'_>,
) -> TestHost {
    let HostSettings {
        plain_listen,
        guests,
        fetch_proxy,
    } = settings;
    let user = root.verifying_key().to_bytes();
    let mut cfg = tilo_server_protocol::config::ServerConfig::default();
    if !guests.is_empty() {
        cfg.trust_policy = tilo_server_protocol::policy::TrustPolicy::AllowList {
            users: guests.iter().map(hex::encode).collect(),
        };
    }
    // The loopback relay outlives the host, as a relay a host is deployed
    // with does: a page holds no UDP socket and reaches it only through one,
    // and finds a restarted host there by its identity.
    let identity = ServerIdentity {
        user_public_key: user,
        device_signing_key: host.key.clone(),
        device_cert: host.cert.clone(),
        revocations: RevocationList::new(),
    };
    let server = KeptServer::start(
        test_server::on_loopback_relay(cfg),
        state.to_path_buf(),
        identity,
    )
    .await
    .unwrap();
    let web = server
        .serve_web(WebConfig {
            listen: web_listen,
            tls: TlsSource::Local {
                hosts: vec!["localhost".into(), "127.0.0.1".into()],
                store: Some(state.join("web-certificate")),
            },
            allowed_origins: Vec::new(),
            plain_listen,
            fetch_proxy,
            site: None,
        })
        .await
        .unwrap();
    names_its_server(&server);
    HOSTS.lock().unwrap().insert(host.cert.device_public_key);
    TestHost {
        server,
        web,
        person: root.verifying_key().to_bytes(),
    }
}

/// The person's server as a deployment runs it: the device daemon, a child process started with
/// a server configuration, reached through this machine's loopback relay. It answers its
/// workspaces' actions, their apps' included, as the person's device it is.
pub struct DaemonHost {
    pub daemon: test_server::ServerDaemon,
}

impl DaemonHost {
    /// Where the server's endpoint answers, naming the relay it is reached through.
    pub fn node_addr(&self) -> iroh::EndpointAddr {
        self.daemon.node_addr()
    }

    /// The server as a device dials it.
    pub fn iroh(&self) -> ServerAddress {
        ServerAddress::at(self.daemon.node_addr())
    }

    /// The server as a device of its person's: the key and certificate its login made.
    pub fn device(&self) -> Device {
        Device {
            key: self.daemon.key().clone(),
            cert: self.daemon.cert().clone(),
        }
    }

    /// The origin the server serves its web UI at.
    pub fn origin(&self) -> String {
        format!("https://{}", self.daemon.web())
    }

    /// The `.tapp` of `app` the server has installed: what a flow hands a workspace and installs
    /// there, as a person's own install does.
    pub fn app_tapp(&self, app: &str) -> Option<std::path::PathBuf> {
        self.daemon.app_tapp(app)
    }

    /// The end of the server's log, `lines` of it, for a failure that says why.
    #[must_use]
    pub fn log_tail(&self, lines: usize) -> String {
        let log = self.daemon.log();
        let mut tail: Vec<&str> = log.lines().rev().take(lines).collect();
        tail.reverse();
        tail.join("\n")
    }
}

impl Drop for DaemonHost {
    /// A flow that fails prints the end of its server's own log: the server is a process of its
    /// own, so nothing else of what it did reaches the test's output.
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("the server's log, its end:\n{}", self.log_tail(150));
        }
    }
}

/// The person's server, a machine started as one and signed in with a ticket their computer
/// `desk` prints, as a deployment is: the ticket enters it into their own workspace
/// `person_workspace`, which `desk_host` keeps, and lists it in the record of their devices.
/// With `sign_in`, its people sign in to `OpenAI` at that fake's addresses, as a server an
/// operator pointed at a proxy does.
pub fn start_server_daemon(
    root: &SigningKey,
    desk_host: &TestHost,
    desk: &Device,
    person_workspace: &str,
    label: &str,
    sign_in: Option<&fake_model_providers::FakeProviders>,
) -> DaemonHost {
    start_server_daemon_admitting(
        root,
        desk_host,
        desk,
        person_workspace,
        (label, &["chat"]),
        sign_in,
        &[],
    )
}

/// [`start_server_daemon`], whose server also lets the people `guests` (their roots) connect:
/// the list replaces its own-person default, so its own person's root is named in it too.
pub fn start_server_daemon_admitting(
    root: &SigningKey,
    desk_host: &TestHost,
    desk: &Device,
    person_workspace: &str,
    (label, apps): (&str, &[&str]),
    sign_in: Option<&fake_model_providers::FakeProviders>,
    guests: &[[u8; 32]],
) -> DaemonHost {
    let trusted: Vec<[u8; 32]> = if guests.is_empty() {
        Vec::new()
    } else {
        std::iter::once(root.verifying_key().to_bytes())
            .chain(guests.iter().copied())
            .collect()
    };
    let entry = tilo_device_identity::login::Entry {
        workspace: person_workspace.to_owned(),
        workspace_name: None,
        server_cert: desk.cert.clone(),
        server: tilo_api::daemon::enter::reached_of(&desk_host.server.node_addr()),
        site: desk_host.web.origin.clone(),
        host_origin: desk_host.web.origin.clone(),
    };
    let runtime = tokio::runtime::Handle::current();
    let workspaces = desk_host.server.workspaces().unwrap().clone();
    let env: Vec<(&'static str, std::ffi::OsString)> = sign_in
        .map(|fake| {
            vec![
                ("OPENAI_ISSUER", fake.issuer_url().into()),
                ("CHATGPT_BACKEND", fake.chatgpt_backend_url().into()),
                ("OPENAI_API", fake.openai_api_url().into()),
            ]
        })
        .unwrap_or_default();
    tokio::task::block_in_place(|| {
        let issuing = tilo_runtime::device::issuing::test_support::Issuing::start(
            &runtime, root, entry, workspaces,
        )
        .expect("the person's computer prints a ticket");
        let daemon =
            test_server::ServerDaemon::start(&issuing.ticket(), label, apps, &env, &trusted);
        HOSTS
            .lock()
            .unwrap()
            .insert(daemon.cert().device_public_key);
        DaemonHost { daemon }
    })
}

/// A host reached through a packet relay names it in its address from the start: what
/// `Relay::start` waits for before it answers anything.
fn names_its_server(server: &Server) {
    assert!(
        server.node_addr().relay_urls().next().is_some(),
        "the host names its packet relay"
    );
}

/// A host that serves workspaces rather than one pinned workspace, serving
/// browsers on an ephemeral port. With `keep_web_identity` its development
/// certificate is stored under `state`, so a restarted host presents the
/// same one.
pub async fn start_workspace_host(
    root: &SigningKey,
    host: &Device,
    state: &Path,
    keep_web_identity: bool,
) -> TestHost {
    start_workspace_host_relaying(root, host, state, keep_web_identity, false).await
}

/// [`start_workspace_host`], running its own packet relay when
/// `packet_relay` says so.
pub async fn start_workspace_host_relaying(
    root: &SigningKey,
    host: &Device,
    state: &Path,
    keep_web_identity: bool,
    packet_relay: bool,
) -> TestHost {
    let config = tilo_server_protocol::config::ServerConfig {
        packet_relay: packet_relay.then(|| (std::net::Ipv4Addr::LOCALHOST, 0).into()),
        ..Default::default()
    };
    let identity = ServerIdentity {
        user_public_key: root.verifying_key().to_bytes(),
        device_signing_key: host.key.clone(),
        device_cert: host.cert.clone(),
        revocations: RevocationList::new(),
    };
    // A host running its own packet relay is reached through it. One that
    // runs none is reached through this machine's loopback relay: an
    // invitation names what a stranger can dial of its host, which would
    // otherwise be a relay out on the internet.
    let server = if packet_relay {
        KeptServer::start(config.on_loopback(), state.to_path_buf(), identity).await
    } else {
        KeptServer::start(
            test_server::on_loopback_relay(config),
            state.to_path_buf(),
            identity,
        )
        .await
    }
    .unwrap();
    let web = server
        .serve_web(WebConfig {
            listen: "127.0.0.1:0".parse().unwrap(),
            tls: TlsSource::Local {
                hosts: vec!["localhost".into(), "127.0.0.1".into()],
                store: keep_web_identity.then(|| state.join("web-certificate")),
            },
            allowed_origins: Vec::new(),
            plain_listen: None,
            fetch_proxy: None,
            site: None,
        })
        .await
        .unwrap();
    if packet_relay {
        names_its_server(&server);
    }
    HOSTS.lock().unwrap().insert(host.cert.device_public_key);
    TestHost {
        server,
        web,
        person: root.verifying_key().to_bytes(),
    }
}

impl TestHost {
    pub fn https(&self) -> Arc<https::DevHttps> {
        https::DevHttps::new(self.web.addr, self.person)
    }

    /// The host as a session reaches it: its iroh endpoint, and the
    /// WebTransport listener pages reach it at.
    pub fn iroh(&self) -> ServerAddress {
        ServerAddress::at(self.server.node_addr()).with_web(Some(self.web.link.clone()))
    }

    /// The host as a device reaches it over `carrier`.
    pub fn over(&self, carrier: Carrier) -> ServerAddress {
        self.iroh().over(carrier)
    }
}

pub async fn wait_for<T, F, Fut>(what: &str, mut probe: F) -> T
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Option<T>>,
{
    let deadline = std::time::Instant::now().checked_add(STEP).unwrap();
    loop {
        if let Some(value) = probe().await {
            return value;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

pub fn start_peer(
    host: ServerAddress,
    cert: DeviceCert,
    server_cert: DeviceCert,
    key: SigningKey,
) -> Link {
    start_peer_with_store(host, cert, server_cert, key, PeerFiles::in_memory())
}

/// [`start_peer`] over `store`, as a page reloaded from its profile.
pub fn start_peer_with_store(
    host: ServerAddress,
    cert: DeviceCert,
    server_cert: DeviceCert,
    key: SigningKey,
    store: PeerFiles,
) -> Link {
    tilo_session_client::start_session(
        PeerConfig {
            host,
            cert,
            server_cert,
            revocations: RevocationList::new(),
            entering: None,
        },
        Arc::new(key),
        store,
    )
}

/// A page's device key held: the session signs with it and never reads
/// it, and each signature answers on a later poll, as a browser's `WebCrypto`
/// key does. A page's endpoint therefore speaks under a key of its own, which
/// the device signs for.
pub struct PageMembership(SigningKey);

impl tilo_server_client::DeviceSigner for PageMembership {
    fn device_public_key(&self) -> [u8; 32] {
        self.0.verifying_key().to_bytes()
    }

    fn sign(&self, message: Vec<u8>) -> tilo_server_client::SignFuture<'_> {
        let signature = ed25519_dalek::Signer::sign(&self.0, &message).to_bytes();
        let mut answered = false;
        Box::pin(std::future::poll_fn(move |context| {
            if std::mem::replace(&mut answered, true) {
                std::task::Poll::Ready(Ok(signature))
            } else {
                context.waker().wake_by_ref();
                std::task::Poll::Pending
            }
        }))
    }
}

/// [`start_peer`] for a page: over `store`, its ownership keeps the device key,
/// so its session dials from an endpoint the device delegated.
pub fn start_page(
    host: ServerAddress,
    cert: DeviceCert,
    server_cert: DeviceCert,
    key: SigningKey,
    store: PeerFiles,
) -> Link {
    tilo_session_client::start_session(
        PeerConfig {
            host,
            cert,
            server_cert,
            revocations: RevocationList::new(),
            entering: None,
        },
        Arc::new(PageMembership(key)),
        store,
    )
}

/// [`start_page`], its session entering a workspace through its entry as it
/// opens, as a new visitor's page does.
pub fn enter_page(
    host: ServerAddress,
    cert: DeviceCert,
    server_cert: DeviceCert,
    key: SigningKey,
    store: PeerFiles,
    entering: tilo_server_protocol::entering::Entering,
) -> Link {
    tilo_session_client::start_session(
        PeerConfig {
            host,
            cert,
            server_cert,
            revocations: RevocationList::new(),
            entering: Some(entering),
        },
        Arc::new(PageMembership(key)),
        store,
    )
}

/// A fresh signing key: a device's or a person's root.
pub fn new_key() -> SigningKey {
    SigningKey::generate(&mut UnwrapErr(SysRng))
}

/// A page of a fresh person named `name` entering `workspace` through its entry.
pub async fn arrive(
    host: ServerAddress,
    server_cert: &DeviceCert,
    workspace: &str,
    name: &str,
) -> Link {
    arrive_under(host, &new_key(), server_cert, workspace, name).await
}

/// A page of `name`, a person whose root key is `root`, entering `workspace` through its entry.
pub async fn arrive_under(
    host: ServerAddress,
    root: &SigningKey,
    server_cert: &DeviceCert,
    workspace: &str,
    name: &str,
) -> Link {
    let store = PeerFiles::in_memory();
    arrive_on(host, root, server_cert, workspace, "Browser", name, store).await
}

/// A device labelled `label` of `name`, whose root key is `root`, entering `workspace` through
/// its entry, its session over `store`.
pub async fn arrive_on(
    host: ServerAddress,
    root: &SigningKey,
    server_cert: &DeviceCert,
    workspace: &str,
    label: &str,
    name: &str,
    store: PeerFiles,
) -> Link {
    let key = new_key();
    let (cert, entry) = tilo_session_client::device::entry_request(
        server_cert,
        workspace,
        &key,
        tilo_session_client::device::Entering {
            held: None,
            root: Some(root),
            label,
            name,
            token: None,
        },
    )
    .await
    .unwrap();
    enter_page(host, cert, server_cert.clone(), key, store, entry)
}

pub async fn ready(peers: &[&Link]) {
    let deadline = std::time::Instant::now().checked_add(STEP).unwrap();
    loop {
        let snapshots: Vec<_> = peers.iter().map(|peer| peer.snapshot()).collect();
        if snapshots.iter().all(|snapshot| snapshot.phase == "ready") {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for sessions ready: {snapshots:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Wait until the host admitted `peer` to `workspace`: connected, subscribed
/// and replayed. A session that has joined no workspace yet is
/// [`ready`] too, so a page that is about to act in one waits on that one
/// rather than on the session: an action sent before the host subscribed the
/// page is refused by the server and never answered.
///
/// A session the host never admits fails here naming the workspace, where its link stands and
/// what the host last refused or answered.
pub async fn admitted_to(peer: &Link, workspace: tilo_server_protocol::WorkspaceId) {
    let deadline = std::time::Instant::now().checked_add(STEP).unwrap();
    loop {
        let status = peer.status();
        let ready = status.workspaces.get(&workspace);
        if status.phase == TransportPhase::Connected && ready == Some(&true) {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for the session admitted to workspace {workspace}: the session is \
             {:?} after {} connections; the workspace joined: {}, Ready: {}, unlinked: {}, \
             admitting this device: {}; the host's last answer for it: {:?}; the entry's: {:?}; \
             failures: {:?}",
            status.phase,
            status.connections,
            ready.is_some(),
            ready == Some(&true),
            status.unlinked.contains(&workspace),
            status.serving.contains(&workspace),
            status.refused.get(&workspace),
            status.entry,
            status.failures,
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Wait until a member of the workspace admitted `peer` to the note's channel.
pub async fn admitted(peer: &Link) {
    wait_keyed(peer, &route()).await;
}

/// Whether a member of the workspace admitted `peer` to `route`'s channel: it holds its keys.
pub fn keyed(peer: &Link, route: &DocumentRoute) -> bool {
    let prefix = format!("route {}/{}:", route.app_id, route.document);
    peer.status()
        .key_state
        .lines()
        .any(|line| line.starts_with(&prefix) && line.contains(": ready"))
}

/// Wait until a member of the workspace admitted `peer` to `route`'s channel.
pub async fn wait_keyed(peer: &Link, route: &DocumentRoute) {
    wait_for("a member to admit the page", || {
        let ready = keyed(peer, route);
        async move { ready.then_some(()) }
    })
    .await;
}

/// Write `mutation` to `route` from `peer`'s device, once a member admitted it to the
/// record's channel, and wait until the host has it: what the workspace holds of that record from
/// then on.
pub async fn written(peer: &Link, route: &DocumentRoute, mutation: &DocumentMutation) {
    peer.send(Cmd::OpenRoute(route.clone())).unwrap();
    wait_keyed(peer, route).await;
    peer.write(route.clone(), mutation).unwrap();
    durable(peer).await;
}

pub fn route() -> DocumentRoute {
    DocumentRoute {
        app_id: "so.tilo.notes".into(),
        cluster_id: WORKSPACE.into(),
        document: "note-1".into(),
    }
}

/// Commit what `doc` changed as the record's genesis, decided and recorded as the signing
/// device's person: a record's first content, which a receiver takes only while the record has
/// nothing anyone made. A later write names the app's action that makes it ([`commit_edit`]).
pub fn commit_change(doc: &mut AutoCommit) {
    doc.commit_with(
        automerge::transaction::CommitOptions::default()
            .with_message(tilo_actions::FrameworkChange::Genesis.change_message()),
    );
}

/// The write that publishes what `doc` changed since `before`: the whole document for a record's
/// first write, every one after it the change since.
pub fn changes_since(doc: &mut AutoCommit, before: &[automerge::ChangeHash]) -> DocumentMutation {
    if before.is_empty() {
        DocumentMutation::Snapshot(doc.save())
    } else {
        DocumentMutation::Incremental(doc.save_after(before))
    }
}

/// The person `peer`'s device acts for: the root its certificate names.
pub fn person_of(peer: &Link) -> [u8; 32] {
    peer.engine().identity().device_cert.user_public_key
}

/// Commit what `doc` changed as the field edit at `path` of a record of `kind` by the person whose
/// root key is `person`, labelled as the app's executor labels the edit its surface publishes
/// ([`tilo_actions::ActionContext`]).
pub fn commit_edit(
    doc: &mut AutoCommit,
    person: [u8; 32],
    kind: &str,
    path: Vec<tilo_actions::PathStep>,
) {
    let field = match path.first() {
        Some(tilo_actions::PathStep::Field(field)) => field.clone(),
        _ => panic!("a field edit's path starts at a field"),
    };
    let context = tilo_actions::ActionContext {
        what: Some(tilo_actions::Did::Edit(tilo_actions::FieldEdit {
            ty: kind.to_owned(),
            field,
            path,
            op: tilo_actions::EditOp::Set,
            old: None,
            new: None,
            args: std::collections::BTreeMap::new(),
        })),
        ..tilo_actions::ActionContext::for_resource(kind, kind, kind)
    }
    .with_invoker(tilo_actions::ActionInvoker::person(
        tilo_member_types::PersonId::from_root(person),
    ));
    let message = context.entry_in(&*doc).expect("a field edit names itself");
    doc.commit_with(automerge::transaction::CommitOptions::default().with_message(message));
}

/// Set `field` of `doc`, a record of `kind`, to `value` as the person whose root key is `person`,
/// and commit it as production does: a document's first change is the record's genesis
/// ([`commit_change`]), every later one the field edit of `field` the record's app publishes
/// ([`commit_edit`]). `doc` has no pending change.
pub fn set_field(
    doc: &mut AutoCommit,
    person: [u8; 32],
    kind: &str,
    field: &str,
    value: impl Into<automerge::ScalarValue>,
) {
    let first = doc.get_heads().is_empty();
    doc.put(ROOT, field, value).unwrap();
    if first {
        commit_change(doc);
    } else {
        commit_edit(
            doc,
            person,
            kind,
            vec![tilo_actions::PathStep::Field(field.to_owned())],
        );
    }
}

/// A change to `doc` noting `text` by the person whose root key is `person`, as the mutation a
/// peer publishes of it: a real Automerge change, since a replica applies what it keeps. The first
/// change of a document is the whole record, which founds it.
pub fn say(doc: &mut AutoCommit, person: [u8; 32], text: &str) -> DocumentMutation {
    let founds = doc.get_heads().is_empty();
    set_field(doc, person, "note", text, true);
    if founds {
        DocumentMutation::Snapshot(doc.save())
    } else {
        DocumentMutation::Incremental(doc.save_incremental())
    }
}

/// The page holder `peer` reads `workspace` through, as a page holds it: the workspace service's
/// document core over the replica its session admits into, read as the device that replica is
/// held as, with the device's keys as its own workspace service asks them. Kept for the peer as a
/// page keeps its holder, so a read goes on from what the last one opened; `None` while the peer
/// holds no such workspace.
pub fn holder(
    peer: &Link,
    workspace: &str,
) -> Option<Arc<tilo_workspace_service::documents::HeldDocuments>> {
    use tilo_session_client::engine::Engine;
    type Holders = Vec<(
        std::sync::Weak<Engine>,
        Arc<tilo_workspace_service::documents::HeldDocuments>,
    )>;
    static HOLDERS: std::sync::Mutex<Holders> = std::sync::Mutex::new(Vec::new());
    let engine = peer.engine();
    let id = tilo_desktop_model::WorkspaceId::parse(workspace)?;
    let replica = engine.owner().replica(id).ok()?;
    let mut holders = HOLDERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    holders.retain(|(held, _)| held.strong_count() > 0);
    if let Some((_, holder)) = holders.iter().find(|(held, holder)| {
        std::ptr::eq(held.as_ptr(), Arc::as_ptr(engine))
            && Arc::ptr_eq(&holder.replica().shared(), &replica.shared())
    }) {
        return Some(Arc::clone(holder));
    }
    let replica = engine.owner().replica(id).ok()?;
    let reader = engine
        .owner()
        .with_current(id, |view| Ok(view.device().device_public_key))
        .ok()?;
    let handed = Arc::downgrade(engine);
    let keys = tilo_workspace_service::own_device::key_groups(
        engine.keys(),
        Some(Box::new(move |workspace| {
            tilo_desktop_model::WorkspaceId::parse(workspace)
                .and_then(|id| handed.upgrade()?.handed_keys(id))
        })),
        None,
        None,
    )
    .keys;
    let holder = Arc::new(tilo_workspace_service::documents::HeldDocuments::over(
        &id.to_string(),
        replica,
        reader,
        None,
        Some(keys),
    ));
    holders.push((Arc::downgrade(engine), Arc::clone(&holder)));
    Some(holder)
}

/// What `peer`'s page holder holds of `route` now: the record whole, when it reads.
pub fn record_of(peer: &Link, route: &DocumentRoute) -> Option<Vec<u8>> {
    match reading_of(peer, route, None) {
        Ok(DocumentRead::Whole { bytes, .. }) => Some(bytes),
        _ => None,
    }
}

/// What `peer`'s page holder reads of `route` for a reader holding `heads`: the record whole, the
/// changes since, where it stands, or that it is on its way.
pub fn reading_of(
    peer: &Link,
    route: &DocumentRoute,
    heads: Option<&[[u8; 32]]>,
) -> Result<DocumentRead, String> {
    holder(peer, &route.cluster_id).map_or(Ok(DocumentRead::Absent), |holder| {
        holder.read(&route.cluster_id, &route.app_id, &route.document, heads)
    })
}

/// What `peer`'s replica of its workspace holds of `route` now, when it reads.
pub fn resource_of(peer: &Link, route: &DocumentRoute) -> Option<AutoCommit> {
    let bytes = record_of(peer, route)?;
    AutoCommit::load(&bytes).ok()
}

/// What `peer`'s replica says in `route`: every text [`say`] noted in it.
pub fn said(peer: &Link, route: &DocumentRoute) -> BTreeSet<String> {
    resource_of(peer, route)
        .map(|doc| doc.keys(ROOT).collect())
        .unwrap_or_default()
}

/// Wait until `peer`'s replica says `text` in `route`.
pub async fn hears(peer: &Link, route: &DocumentRoute, text: &str) {
    in_replica(peer, route, &format!("the replica to say {text:?}"), || {
        said(peer, route).contains(text).then_some(())
    })
    .await;
}

/// Wait until `probe` finds what it reads in `peer`'s replica; a timeout says what the
/// session's channels and failures were.
async fn in_replica<T>(
    peer: &Link,
    route: &DocumentRoute,
    what: &str,
    mut probe: impl FnMut() -> Option<T>,
) -> T {
    let deadline = std::time::Instant::now().checked_add(STEP).unwrap();
    loop {
        if let Some(found) = probe() {
            return found;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for {what}; the replica reads {:?}; channels:\n{}\nfailures: {:?}",
            record_of(peer, route).map(|bytes| bytes.len()),
            peer.status().key_state,
            peer.status().failures
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Wait until every write `peer` published is durable on its host; a timeout says what the
/// session's channels, failures and ownership were.
pub async fn durable(peer: &Link) {
    // The receipt is awaited, as a page awaits it: it completes the moment the host answers the
    // barrier, where a poll found the answer up to a whole interval later, once for every write
    // of a history written one write at a time.
    let receipt = peer.barrier().unwrap();
    let deadline = tokio::time::Instant::now().checked_add(STEP).unwrap();
    let unanswered = match tokio::time::timeout_at(deadline, receipt).await {
        Ok(Ok(answer)) => {
            answer.unwrap();
            return;
        }
        Ok(Err(_)) => "the session let go of the barrier unanswered",
        Err(_) => "no answer within the hang bound",
    };
    panic!(
        "timed out waiting for the writes to be durable ({unanswered}); pending {}; channels:\n{}\nfailures: {:?}",
        peer.status().outgoing_pending,
        peer.status().key_state,
        peer.status().failures
    );
}

/// What `peer`'s replica last refused to keep and how many writes it refused, as its status
/// says it: `None` while it refused nothing.
pub fn refused(peer: &Link) -> Option<String> {
    peer.status()
        .key_state
        .lines()
        .find(|line| line.starts_with("refused "))
        .map(str::to_owned)
}

/// Wait until `peer`'s replica of `route` holds every change `doc` holds, and answer it.
pub async fn holds(peer: &Link, route: &DocumentRoute, doc: &AutoCommit) -> AutoCommit {
    let heads = doc.clone().get_heads();
    in_replica(peer, route, "the replica to hold the record", || {
        resource_of(peer, route).filter(|held| {
            let mut held = held.clone();
            heads
                .iter()
                .all(|head| held.get_change_meta_by_hash(head).is_some())
        })
    })
    .await
}

/// The workspace's one-time pre-admission for `person`, as the workspace service's
/// entry asks the workspace for it: the owner's grant for a token's digest,
/// issued as an invitation only `person` redeems. Returns the invitation
/// and the token.
pub async fn entry_grant(
    host: &TestHost,
    owner: &SigningKey,
    owner_host: &Device,
    workspace: &str,
    person: [u8; 32],
) -> (Vec<u8>, Vec<u8>) {
    let token = random_bytes();
    let token_sha256: [u8; 32] = Sha256::digest(token).into();
    let mut grant = PreAdmission {
        workspace: workspace.to_owned(),
        role: Role::Editor,
        token_sha256,
        label: "Guest".into(),
        expires_at_ns: tilo_clock::unix_now_ns()
            .checked_add(600_000_000_000)
            .unwrap(),
        owner_user_public_key: owner.verifying_key().to_bytes(),
        signature: [0; 64],
    };
    grant.signature = owner.sign(&grant.digest().unwrap()).to_bytes();
    let issued = host
        .server
        .workspaces()
        .unwrap()
        .pre_admit(
            &owner_host.cert,
            PreAdmitRequest {
                request_id: *blake3::hash(&token_sha256).as_bytes(),
                grant,
                recipient_user_public_key: Some(person),
                inviter_name: Some("Tilo".into()),
            },
        )
        .await
        .unwrap();
    (issued.signed_invitation, token.to_vec())
}

/// Redeem `entry` for `cert`'s device in the host's process, as its session's entry has the
/// workspace admit it once the device proved its key on the connection
/// (`invitation_entry.rs` walks that entry itself): the device signs its own admission with
/// `key`, and the workspace admits it as an editor.
pub async fn redeem(
    host: &TestHost,
    (invitation, token): (Vec<u8>, Vec<u8>),
    cert: &DeviceCert,
    key: &SigningKey,
) {
    let admitted = host
        .server
        .workspaces()
        .unwrap()
        .admit_proven(
            invitation,
            (cert.clone(), key),
            random_bytes(),
            "Guest",
            Some(&token),
        )
        .await;
    assert!(
        matches!(
            &admitted,
            JoinReply::Admitted {
                role: Role::Editor,
                ..
            }
        ),
        "{admitted:?}"
    );
}

/// Let `cert`'s device in through `entry`, then start its page in the workspace.
pub async fn enter(
    host: &TestHost,
    entry: (Vec<u8>, Vec<u8>),
    cert: &DeviceCert,
    key: &SigningKey,
    server_cert: &DeviceCert,
    workspace_id: WorkspaceId,
) -> Link {
    redeem(host, entry, cert, key).await;
    let peer = start_peer(host.iroh(), cert.clone(), server_cert.clone(), key.clone());
    peer.send(Cmd::Join(workspace_id)).unwrap();
    in_workspace(&peer, workspace_id).await;
    peer
}

pub async fn in_workspace(peer: &Link, workspace_id: WorkspaceId) {
    ready(&[peer]).await;
    wait_for("the workspace to let the page in", || async {
        (peer.status().workspaces.get(&workspace_id) == Some(&true)).then_some(())
    })
    .await;
}

/// 32 bytes from the operating system's randomness.
fn random_bytes() -> [u8; 32] {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).unwrap();
    bytes
}

/// [`ready`], blocking the calling thread, for a step that runs inside a
/// fixture's synchronous setup: the caller must be on a multi-thread runtime,
/// where blocking one worker leaves the others driving the sessions.
pub fn ready_blocking(peers: &[&Link]) {
    tokio::task::block_in_place(|| tokio::runtime::Handle::current().block_on(ready(peers)));
}
