#![allow(
    dead_code,
    reason = "each integration module uses a different subset of these fixtures"
)]
#![allow(
    clippy::significant_drop_tightening,
    reason = "relays, fixtures and guards deliberately stay alive until each test ends"
)]

use std::path::PathBuf;
use std::sync::Arc;
use tilo_peer_state::fixture::labelled_with;

use automerge::{AutoCommit, ObjType, ROOT, ReadDoc as _, transaction::Transactable as _};
use ed25519_dalek::SigningKey;
use iroh::endpoint::Endpoint;
use iroh::protocol::Router;
use tempfile::TempDir;
use tilo_peer_state::StatePeer;
use tilo_peer_state::actions::RemoteDevice;
use tilo_peer_state::direct::{DirectSync, Heard, Reader};
use tilo_server_client::LinkError;
use tilo_server_client::link::{Dialer, Purpose};
use tilo_server_protocol::refusal::Refusal;

use tilo_user_identity::{
    DeviceCapabilities, DeviceCert, DeviceIdentity, RevocationList, UserIdentity,
};

use tilo_peer_state::join_transport::WorkspaceJoinClient;
use tilo_runtime::device::keep::server::{KeptServer, Server, ServerIdentity};
use tilo_server_protocol::WorkSetting;
use tilo_server_protocol::WorkspaceId;
use tilo_server_protocol::config::ServerConfig;
use tilo_workspace_join::{Role, decode_and_verify_invitation};
use tilo_workspace_service::app_serving::AppActionServer;
use tilo_workspace_service::service::{ServiceConfig, ServiceIdentity, WorkspaceService};
use tilo_workspace_service::workspaces::fixtures::TestHost;
use tilo_workspace_service::workspaces::{IssueInvitationRequest, IssuedInvitation, Workspaces};

#[allow(
    unused_imports,
    reason = "shared by parallel test binaries; each binary uses a subset of re-exports"
)]
pub use tilo_peer_state::sealed_records::{
    opened, sealed_changes, sealed_checkpoint, sealed_write,
};

/// The keys the members of a test's workspace seal its records under. A record's artifact names
/// its workspace, so one set of keys serves every workspace the tests make.
pub static KEYS: std::sync::LazyLock<key_group::ContentKeys> = std::sync::LazyLock::new(|| {
    tilo_peer_state::sealed_records::members_keys("00000000-0000-4000-8000-000000000001")
});

/// `mutation` of `record` of `app` in `workspace`, sealed under [`KEYS`] and signed by `key` as
/// its `seq`th write, naming `surface` and the `claims` its changes carry: the write a device
/// signs without its own copy checking it, as a forger or a misbehaving device sends one, and as
/// one that seals names what it did for the readers that hold no key.
pub fn signed_by_hand(
    key: &SigningKey,
    route: (&str, &str, &str),
    mutation: &collab_types::DocumentMutation,
    seq: u64,
    surface: Option<[u8; 32]>,
    claims: Vec<collab_types::claim::ChangeClaim>,
) -> neighbour_wire::NeighbourMsg {
    let mut frame = tilo_peer_state::fixture::sealed(
        &KEYS,
        route,
        key,
        &mutation.encode().unwrap(),
        seq,
        std::time::SystemTime::now(),
    );
    // What the write claims, and the surface its changes are decided against, are the caller's to
    // name: the frame is signed again over them.
    if let neighbour_wire::NeighbourMsg::AppDocument { envelope, .. } = &mut frame {
        envelope.claims = claims;
        envelope.surface = surface;
        collab_types::sign_op(envelope, key).unwrap();
    }
    frame
}

/// A "user" (root keypair) + on-disk identity root usable by the
/// tests.
pub struct TestUser {
    pub user_sk: SigningKey,
    pub user_pk: [u8; 32],
    /// The keys of the groups of this person's workspaces, which every device of theirs holds:
    /// each reads what the others seal, as the person's devices do once their groups let them
    /// in. Another person's devices hold their own.
    pub keys: Arc<tilo_workspace_service::workspaces::fixtures::TestGroupKeys>,
}

impl TestUser {
    pub fn fresh(label: &str) -> Self {
        let (sk, u) = UserIdentity::generate(label, 1);
        Self {
            user_sk: sk,
            user_pk: u.public_key,
            keys: Arc::default(),
        }
    }

    /// Enrol a device (mints a keypair + signed cert).
    pub fn enrol(&self, label: &str, caps: DeviceCapabilities) -> TestDevice {
        let (dev_sk, dev) = DeviceIdentity::generate(label, 100);
        let cert = labelled_with(&self.user_sk, &dev_sk, &dev.label, caps, 200, None);
        TestDevice { sk: dev_sk, cert }
    }

    /// Certify a key for an agent's grant `caps`: issued now and expiring within the day, as
    /// every grant that is no server key must.
    pub fn agent_key(&self, label: &str, caps: DeviceCapabilities) -> TestDevice {
        let (dev_sk, dev) = DeviceIdentity::generate(label, 100);
        let now = tilo_clock::unix_now_ns();
        let cert = labelled_with(
            &self.user_sk,
            &dev_sk,
            &dev.label,
            caps,
            now,
            Some(now.saturating_add(24 * 60 * 60 * 1_000_000_000)),
        );
        TestDevice { sk: dev_sk, cert }
    }
}

/// A "device" — signing key + signed cert.
#[derive(Clone)]
pub struct TestDevice {
    pub sk: SigningKey,
    pub cert: DeviceCert,
}

impl TestDevice {
    pub fn device_pubkey(&self) -> [u8; 32] {
        self.cert.device_public_key
    }

    /// `change` made in `workspace` as this device makes it: signed by the device itself, as
    /// its session signs the change its host asks it to.
    pub async fn makes(
        &self,
        workspaces: &Workspaces,
        workspace: &str,
        change: impl Into<tilo_peer_state::workspace_membership::WorkspaceMembershipCommand>,
    ) -> Result<
        tilo_workspace_service::workspaces::GovernanceCompletion,
        tilo_workspace_service::workspaces::CollaborationError,
    > {
        let change = change.into();
        tilo_workspace_service::workspaces::signed_through(
            (&self.cert, &self.sk),
            rand::random(),
            |ask| workspaces.govern(workspace, ask, &change),
        )
        .await
    }
}

/// Spin up a server bound to `workspace_ids`. Every listed
/// workspace is created pinned + with `members` as the membership
/// set.
pub struct TestServer {
    pub server: KeptServer,
    pub state_root: PathBuf,
    #[allow(
        dead_code,
        reason = "keeps the temporary state root alive for the server's lifetime"
    )]
    tmp: TempDir,
}

/// A host a keep test starts: whose it is, the device it starts as, the workspaces it keeps and
/// their members, and the app server it serves apps through when a test hosts apps.
pub struct ServerOptions<'a> {
    pub user: &'a TestUser,
    pub device: &'a TestDevice,
    pub workspaces: &'a [WorkspaceId],
    pub members: &'a [&'a TestDevice],
    pub app_server: Option<Arc<dyn AppActionServer>>,
}

pub async fn spawn_server(
    user: &TestUser,
    server_dev: TestDevice,
    workspaces: &[WorkspaceId],
    members: &[&TestDevice],
) -> TestServer {
    let options = ServerOptions {
        user,
        device: &server_dev,
        workspaces,
        members,
        app_server: None,
    };
    Box::pin(spawn_host(options)).await
}

/// [`spawn_server`] for a host that serves apps through `server` and asks to
/// advertise `app_serving`.
pub async fn spawn_server_serving_apps(
    user: &TestUser,
    server_dev: TestDevice,
    workspaces: &[WorkspaceId],
    members: &[&TestDevice],
    server: Arc<dyn AppActionServer>,
) -> TestServer {
    let options = ServerOptions {
        user,
        device: &server_dev,
        workspaces,
        members,
        app_server: Some(server),
    };
    Box::pin(spawn_host(options)).await
}

/// Start a server bound to `options`'s workspaces (all pinned) with their members, persisting to
/// a caller-owned `state_root`. Unlike [`spawn_server`] the caller keeps the directory alive, so
/// it can stop the server and call this again on the same root to model a host that restarts:
/// the changes on disk and the iroh secret survive the restart. The server device cert is minted
/// fresh on each call (only its *user* identity must be stable), mirroring a host that re-enrols
/// a device key on reinstall.
pub async fn spawn_server_on(
    state_root: &std::path::Path,
    user: &TestUser,
    server_dev: TestDevice,
    workspaces: &[WorkspaceId],
    members: &[&TestDevice],
) -> KeptServer {
    let options = ServerOptions {
        user,
        device: &server_dev,
        workspaces,
        members,
        app_server: None,
    };
    Box::pin(start_host(state_root.to_path_buf(), options)).await
}

/// [`spawn_server`], over a state root of its own that lives as long as its [`TestServer`].
async fn spawn_host(options: ServerOptions<'_>) -> TestServer {
    let tmp = tempfile::tempdir().unwrap();
    let state_root = tmp.path().to_path_buf();
    let server = start_host(state_root.clone(), options).await;
    TestServer {
        server,
        state_root,
        tmp,
    }
}

/// Start the host `options` describes over `state_root`, keeping its workspaces.
async fn start_host(state_root: PathBuf, options: ServerOptions<'_>) -> KeptServer {
    if std::env::var_os("TILO_SERVER_CORRELATED_DIAGNOSTICS").is_some() {
        let _ = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_env_filter(
                "tilo_workspace_service::peer=info,tilo_workspace_service::client=info,tilo_workspace_service::workspace_io=info",
            )
            .try_init();
    }
    let mut cfg = ServerConfig::loopback();
    cfg.app_serving = options.app_server.is_some();
    let identity = server_identity(options.user, options.device);
    let server = start_server_serving(cfg, state_root, identity, options.app_server)
        .await
        .unwrap();
    for id in options.workspaces {
        hold_workspace(&server, *id, options.members).await;
    }
    server
}

/// A host under test on this machine's loopback packet relay: the one way these tests start a
/// host, so none of them relays through number 0's relays or publishes to its directory. A host
/// whose config names a packet relay of its own keeps it.
///
/// Boxed: a test's setup future carries its host's config and identity, and a whole scenario's
/// would grow past what the lint allows without this on the heap.
///
/// # Errors
///
/// As [`KeptServer::start`].
pub fn start_server(
    cfg: ServerConfig,
    state_root: std::path::PathBuf,
    identity: ServerIdentity,
) -> std::pin::Pin<
    Box<
        dyn std::future::Future<
                Output = Result<KeptServer, tilo_runtime::device::keep::server::ServerError>,
            > + Send,
    >,
> {
    start_server_serving(cfg, state_root, identity, None)
}

/// [`start_server`], with the app action server `server` when a test hosts apps.
///
/// # Errors
///
/// As [`KeptServer::start`].
fn start_server_serving(
    cfg: ServerConfig,
    state_root: std::path::PathBuf,
    identity: ServerIdentity,
    server: Option<Arc<dyn AppActionServer>>,
) -> std::pin::Pin<
    Box<
        dyn std::future::Future<
                Output = Result<KeptServer, tilo_runtime::device::keep::server::ServerError>,
            > + Send,
    >,
> {
    Box::pin(async move {
        // A config that names its own packet relay keeps it; every other host is lent the
        // harness's, on this machine's loopback, so no test reaches number 0's relays.
        let cfg = if cfg.packet_relay.is_some() || cfg.packet_relay_url.is_some() {
            cfg.on_loopback()
        } else {
            test_server::on_loopback_relay(cfg)
        };
        KeptServer::serving_apps(cfg, state_root, identity, server).await
    })
}

/// `device`'s identity as a host of `user`'s: the key it signs what it serves with and the
/// certificate it shows, with no revocations (a test that starts from a revocation log passes
/// its own).
pub fn server_identity(user: &TestUser, device: &TestDevice) -> ServerIdentity {
    ServerIdentity {
        user_public_key: user.user_pk,
        device_signing_key: device.sk.clone(),
        device_cert: device.cert.clone(),
        revocations: RevocationList::new(),
    }
}

/// The devices `workspace`'s signed member list has, as `server` holds it now: none when it
/// holds no such workspace.
pub async fn member_devices(server: &Server, workspace: WorkspaceId) -> Vec<[u8; 32]> {
    let Some(state) = server
        .workspaces()
        .expect("the server holds workspaces")
        .state(&workspace.to_string())
        .await
    else {
        return Vec::new();
    };
    state
        .governance()
        .member_list_access(std::time::SystemTime::now())
        .expect("the workspace's member list")
        .member_devices
}

/// The server's person makes `workspace` on their server, and it holds it;
/// `members`, devices of theirs, enter it. These tests enter a workspace the
/// way production does — a server holds what is made on it, and a member
/// joins — never by handing the server a member list from outside.
pub async fn hold_workspace(server: &Server, workspace: WorkspaceId, members: &[&TestDevice]) {
    let workspaces = server.workspaces().expect("the server holds workspaces");
    let workspace = workspace.to_string();
    if workspaces.summary(&workspace).await.is_ok() {
        // Held already, as a server restart finds it: its governance names the
        // members it admitted, and they enter it no more.
        return;
    }
    workspaces
        .create_workspace("Workspace", Some(&workspace))
        .await
        .expect("the person's server makes the workspace");
    for member in members {
        workspaces
            .enter(&workspace, (&member.cert, &member.sk))
            .await
            .expect("a device of the person lists itself in the workspace");
    }
}

/// An invitation to `workspace` for `recipient`'s person, issued by `issuer`.
pub async fn invitation(
    workspaces: &Workspaces,
    issuer: &TestDevice,
    workspace: &str,
    role: Role,
    recipient: &TestDevice,
) -> IssuedInvitation {
    let mut request_id = [0; 32];
    getrandom::fill(&mut request_id).unwrap();
    workspaces
        .issue(
            workspace,
            &issuer.cert,
            IssueInvitationRequest {
                request_id,
                role,
                recipient_user_public_key: Some(recipient.cert.user_public_key),
                invitee_name: None,
                inviter_name: None,
                expires_at_ns: tilo_clock::unix_now_ns()
                    .checked_add(600_000_000_000)
                    .unwrap(),
            },
        )
        .await
        .unwrap()
}

/// `device` redeems `issued` through the address the invitation carries.
pub async fn redeem(device: &TestDevice, issued: &IssuedInvitation) -> Result<(), String> {
    let verified = decode_and_verify_invitation(
        &issued.signed_invitation,
        None,
        &RevocationList::new(),
        tilo_clock::unix_now_ns(),
    )?;
    let mut request_id = [0; 32];
    getrandom::fill(&mut request_id).unwrap();
    WorkspaceJoinClient::new(device_endpoint(device).await)
        .redeem_hint(
            &verified.grant().transport[0],
            issued.signed_invitation.clone(),
            device.cert.clone(),
            &device.sk,
            request_id,
        )
        .await
        .map(|_| ())
        .map_err(|error| error.to_string())
}

/// An endpoint whose key is the device's own, as a device dials with: relays on, as a page and a
/// shell dial a host they were handed a link to (`tilo-server-client`'s `Host::bind` reaches the
/// host through the relay it names). Its relay is this machine's loopback one
/// ([`test_server::loopback`]), so a link's relay URL is one this machine answers on.
pub async fn device_endpoint(device: &TestDevice) -> Endpoint {
    test_server::endpoint(iroh::SecretKey::from_bytes(&device.sk.to_bytes())).await
}

/// A host in `mode` on `device`'s own endpoint, routed as its embedder
/// routes it.
pub struct Hosted {
    pub host: WorkspaceService,
    pub router: Router,
    state: TempDir,
}

impl Hosted {
    pub async fn stop(self) {
        drop(self.stop_keeping().await);
    }

    /// Stop the host, keeping its state for [`serve_in`] to open again.
    pub async fn stop_keeping(self) -> TempDir {
        self.router.shutdown().await.unwrap();
        self.host.shutdown().await;
        self.state
    }
}

pub async fn serve_on(user: &TestUser, device: &TestDevice, work: WorkSetting) -> Hosted {
    serve_in(user, device, work, tempfile::tempdir().unwrap()).await
}

/// `device` joins the person's own workspace as a device joining from a ticket
/// does: the device the ticket is answered on enters it among the person's
/// servers, and the copy's holders hand it the workspace once its entry names
/// where it is reached. Waits until `at` keeps the workspace.
pub async fn join_person_workspace(hosting_device: &Hosted, device: &TestDevice, at: &Hosted) {
    // Boxed: the hand-over's own future is large, and every fixture that joins
    // a device would otherwise carry it in its own.
    Box::pin(async move {
        tilo_workspace_service::workspaces::servers::admit(
            hosting_device.host.workspaces(),
            &device.cert,
            &at.host.node_addr(),
        )
        .await
        .unwrap();
        tilo_workspace_service::workspaces::servers::attach::attach_named(
            hosting_device.host.workspaces(),
        )
        .await
        .unwrap();
        tilo_test_env::within(
            "the joining device to keep the person's own workspace",
            async {
                while !tilo_workspace_service::workspaces::person_workspace::holds_person_workspace(
                    at.host.workspaces(),
                )
                .await
                {
                    tokio::task::yield_now().await;
                }
            },
        )
        .await;
        // The device enters the workspace as itself, which only it can sign: a device of the
        // person's signs its own entry as it signs in, so the copy it keeps names it and a
        // write it makes there has an identity that copy can check. A copy the hand-over
        // already names it in needs nothing.
        let own = tilo_server_protocol::servers::person_workspace_id(&device.cert.user_public_key);
        let listed = at
            .host
            .workspaces()
            .state(&own)
            .await
            .and_then(|state| {
                state
                    .governance()
                    .member_list_access(std::time::SystemTime::now())
                    .ok()
            })
            .is_some_and(|members| members.member_devices.contains(&device.device_pubkey()));
        if !listed {
            at.host
                .workspaces()
                .enter(&own, (&device.cert, &device.sk))
                .await
                .expect("the joining device enters the person's own workspace");
        }
    })
    .await;
}

/// A host as [`serve_on`] makes one, over the state `state` holds. Its device takes part in
/// its workspaces' channels with its person's keys ([`TestUser::keys`]), as every device that
/// founds a workspace or seals its records does, and opens with them again after a restart.
pub async fn serve_in(
    user: &TestUser,
    device: &TestDevice,
    work: WorkSetting,
    state: TempDir,
) -> Hosted {
    let channels = tilo_workspace_service::workspaces::DeviceKeyGroups {
        keys: Arc::clone(&user.keys) as _,
        sink: None,
    };
    serve_with_keys(user, device, work, state, Some(channels)).await
}

/// [`serve_in`], whose device takes part in its workspaces' channels through `channels`, as a
/// person's own device does: what opens a workspace's vault there.
pub async fn serve_with_keys(
    user: &TestUser,
    device: &TestDevice,
    work: WorkSetting,
    state: TempDir,
    channels: Option<tilo_workspace_service::workspaces::DeviceKeyGroups>,
) -> Hosted {
    let config = ServiceConfig {
        founding_registries: tilo_workspace_service::service::RegistriesFile::default(),
        ..ServiceConfig::new(state.path().to_path_buf(), work)
    };
    serve_configured(user, device, (config, state), channels).await
}

/// A host as [`serve_on`] makes one, opened with `config` over the state `state` holds: what an
/// operator's own settings (whom it trusts) make of it.
pub async fn serve_configured(
    user: &TestUser,
    device: &TestDevice,
    (config, state): (ServiceConfig, TempDir),
    channels: Option<tilo_workspace_service::workspaces::DeviceKeyGroups>,
) -> Hosted {
    let endpoint = device_endpoint(device).await;
    let host = WorkspaceService::open(
        config,
        ServiceIdentity {
            user_public_key: user.user_pk,
            device_signing_key: device.sk.clone(),
            device_cert: device.cert.clone(),
            revocations: RevocationList::new(),
        },
        endpoint.clone(),
        channels,
    )
    .await
    .unwrap();
    routed(host, endpoint, state)
}

/// `host` answering on `endpoint`, over the protocols it serves, with the state it keeps.
fn routed(host: WorkspaceService, endpoint: Endpoint, state: TempDir) -> Hosted {
    let mut router = Router::builder(endpoint);
    for (alpn, handler) in host.protocols() {
        router = router.accept(alpn, handler);
    }
    Hosted {
        host,
        router: router.spawn(),
        state,
    }
}

/// A person's own computer's service over `state`, as its daemon opens it on `device`, routed and
/// keeping what its workspaces' members push: the store, the keeping, and its key service.
pub async fn hosting_computer(
    device: &TestDevice,
    state: TempDir,
) -> (
    Hosted,
    Arc<tilo_content::WorkspaceStores>,
    tokio::task::JoinHandle<()>,
    tilo_workspace_service::own_device::KeyService,
) {
    let endpoint = device_endpoint(device).await;
    let (host, keys) = laptop_service_at(state.path(), device, endpoint.clone()).await;
    let content = tilo_runtime::device::keep::content::stores(state.path());
    let (_, keeping) =
        tilo_runtime::device::keep::content::keep_for_members(host.workspaces(), &content, None);
    (
        routed(host, endpoint, state),
        content,
        tokio::spawn(keeping),
        keys,
    )
}

/// A member device's link to one workspace on a host: its own copy of the workspace, seeded
/// from what the host holds, the link it dialled and runs, and the host's actions asked from the
/// same endpoint.
///
/// It is the same set-up a device's session makes: a dialer to the
/// host, the member handshake on the link's first stream, and the workspace's records dialled
/// over it. Nothing here speaks a protocol of its own.
pub struct Linked {
    /// This device's copy of the workspace, as its links sync it.
    pub sync: DirectSync,
    /// The host's actions in this workspace, asked as this device.
    pub actions: RemoteDevice,
    /// The host's device key: who the link is pinned to and requests are addressed to.
    pub host: [u8; 32],
    /// This device's signing key, for the requests it asks beside the link's.
    sk: SigningKey,
    /// The device this link belongs to, for the links it opens beside this one.
    device: TestDevice,
    /// The endpoint every link of this device runs from: a server keeps one connection per
    /// endpoint id, so a device binds one and lends it. `None` over WebTransport, which has no
    /// endpoint.
    endpoint: Option<Endpoint>,
    reader: Reader,
    /// The endpoints the links run from: they live as long as this does.
    dialer: Arc<Dialer>,
    running: Option<tokio::task::JoinHandle<Result<(), Refusal>>>,
}

impl Linked {
    /// This device's key: who it asks and writes as.
    #[must_use]
    pub fn device(&self) -> [u8; 32] {
        self.sync.device()
    }

    /// The person whose device this link belongs to: whose every write it names.
    #[must_use]
    pub fn person(&self) -> String {
        hex::encode(self.device.cert.user_public_key)
    }

    /// Read this device's copy of the workspace.
    pub fn read<R>(&self, read: impl FnOnce(&tilo_peer_state::StatePeer) -> R) -> R {
        self.sync.read(read)
    }

    /// Send `message` on the link, as this device.
    ///
    /// # Errors
    ///
    /// The link ended, or the message could not be signed or kept.
    pub fn send(&self, message: neighbour_wire::NeighbourMsg) -> Result<(), String> {
        self.sync.send(message)
    }

    /// Make and send `write`, keeping the message it returns as this device's write.
    ///
    /// # Errors
    ///
    /// The write was refused, or its frame could not be kept.
    pub fn publish(
        &self,
        write: impl FnOnce(
            &mut tilo_peer_state::StatePeer,
        ) -> Result<neighbour_wire::NeighbourMsg, String>,
    ) -> Result<neighbour_wire::NeighbourMsg, String> {
        self.sync.publish(write)
    }

    /// Write `record` of `app` as `key`'s device, sealed under the members' [`KEYS`]: the whole
    /// record `edit` makes when this device holds none of it, the change it makes otherwise.
    ///
    /// # Errors
    ///
    /// The write was refused, or its frame could not be kept.
    pub fn write(
        &self,
        key: &SigningKey,
        route: (&str, &str),
        edit: impl FnOnce(&mut automerge::AutoCommit),
    ) -> Result<neighbour_wire::NeighbourMsg, String> {
        self.sync
            .publish(|peer| sealed_write(peer, &KEYS, key, route, edit))
    }

    /// `record` of `app` as this device reads it with the members' [`KEYS`].
    #[must_use]
    pub fn opened(&self, route: (&str, &str)) -> Option<Vec<u8>> {
        self.read(|peer| opened(peer, &KEYS, route))
    }

    /// The caller a request made on this device carries: its person, and this device.
    #[must_use]
    pub fn caller(&self, user: [u8; 32]) -> tilo_actions::remote::Caller {
        tilo_actions::remote::Caller::authenticated(user, self.device())
    }

    /// The host's actions in `workspace`, asked over the actions link this device holds open to
    /// it, as its session asks them ([`tilo_session_client::session`]): the same link a device
    /// asks every action it makes on a host over.
    ///
    /// # Errors
    ///
    /// The host did not answer its actions link.
    pub async fn asking_in(&self, workspace: &str) -> Result<RemoteDevice, Refusal> {
        self.asking_device_in(workspace, self.host).await
    }

    /// [`Self::asking_in`], a request addressed to `target` rather than the host: a device of
    /// the workspace, which the host passes the request on to.
    ///
    /// # Errors
    ///
    /// The host did not answer its actions link.
    pub async fn asking_device_in(
        &self,
        workspace: &str,
        target: [u8; 32],
    ) -> Result<RemoteDevice, Refusal> {
        let link = self.dialer.link(Purpose::Actions).await.map_err(refused)?;
        let service = tilo_peer_state::actions::ActionService::new(
            self.sk.clone(),
            Arc::new(tilo_peer_state::actions::NoActions),
        );
        Ok(service.remote_over(Arc::new(link), target, workspace))
    }

    /// This device's link to `workspace` on `server`, from the endpoint its other links run
    /// from: a device opens a link for each workspace it holds, and one endpoint under its key.
    ///
    /// # Errors
    ///
    /// The host refused the device, or the link did not open.
    pub async fn reopen(&self, server: &Server, workspace: WorkspaceId) -> Result<Self, Refusal> {
        let Some(endpoint) = &self.endpoint else {
            return Self::open_web(server, &self.device, workspace).await;
        };
        let workspaces = server.workspaces().expect("the server holds workspaces");
        self.reopen_on(endpoint, workspaces, server.node_addr(), workspace)
            .await
    }

    /// [`Self::reopen`] for a host a test runs itself ([`Hosted`]).
    ///
    /// # Errors
    ///
    /// The host refused the device, or the link did not open.
    pub async fn reopen_hosted(
        &self,
        hosted: &Hosted,
        workspace: WorkspaceId,
    ) -> Result<Self, Refusal> {
        let Some(endpoint) = &self.endpoint else {
            return Self::open_hosted(hosted, &self.device, workspace).await;
        };
        self.reopen_on(
            endpoint,
            hosted.host.workspaces(),
            hosted.host.node_addr(),
            workspace,
        )
        .await
    }

    /// This device's link to `workspace` on the host whose `workspaces` are reached at `host`,
    /// dialled from `endpoint`, the one its other links run from.
    async fn reopen_on(
        &self,
        endpoint: &Endpoint,
        workspaces: &Workspaces,
        host: iroh::EndpointAddr,
        workspace: WorkspaceId,
    ) -> Result<Self, Refusal> {
        let dialer = Arc::new(Dialer::from_endpoint(
            tilo_server_client::ServerAddress::at(host.clone()),
            endpoint.clone(),
        ));
        let asking = tilo_peer_state::actions::ActionService::new(
            self.sk.clone(),
            Arc::new(tilo_peer_state::actions::NoActions),
        )
        .remote(endpoint, &host, &workspace.to_string());
        Self::joined(
            workspaces,
            &self.device,
            workspace,
            dialer,
            asking,
            Some(endpoint.clone()),
            None,
        )
        .await
    }

    /// The next frame a link brought this device's copy, or `None` once the link ended.
    pub async fn next(&mut self) -> Option<Heard> {
        self.reader.recv().await
    }

    /// Ticks whenever this device's copy changed, by its own write or a link's.
    #[must_use]
    pub fn changes(&self) -> tokio::sync::watch::Receiver<u64> {
        self.sync.changes()
    }

    /// What the host made of this device's own writes, on this link.
    #[must_use]
    pub fn answers(&self) -> tokio::sync::broadcast::Receiver<tilo_peer_state::direct::Answered> {
        self.sync.answers()
    }

    /// Wait until the link ends, from either end: the host refused the device, or closed the
    /// link, or this device let it go.
    ///
    /// # Errors
    ///
    /// The host's refusal, when it ended the link with one.
    pub async fn closed(&mut self) -> Result<(), Refusal> {
        let Some(running) = self.running.take() else {
            return Ok(());
        };
        match running.await {
            Ok(answer) => answer,
            Err(_) => Ok(()),
        }
    }

    /// A device of `workspace` on the server `server`, dialling its records link as it holds the
    /// workspace in the host's roster.
    ///
    /// # Errors
    ///
    /// The host refused the device, or the link did not open.
    pub async fn open(
        server: &Server,
        device: &TestDevice,
        workspace: WorkspaceId,
    ) -> Result<Self, Refusal> {
        let workspaces = server.workspaces().expect("the server holds workspaces");
        Self::open_on(workspaces, server.node_addr(), device, workspace, None).await
    }

    /// [`Self::open`], starting this device's copy from `seed`: what a device holds of the
    /// workspace before its link opens, so what it lacks reaches it over the link.
    ///
    /// # Errors
    ///
    /// The host refused the device, or the link did not open.
    pub async fn open_seeded(
        server: &Server,
        device: &TestDevice,
        workspace: WorkspaceId,
        seed: tilo_peer_state::StatePeer,
    ) -> Result<Self, Refusal> {
        let workspaces = server.workspaces().expect("the server holds workspaces");
        Self::open_on(
            workspaces,
            server.node_addr(),
            device,
            workspace,
            Some(seed),
        )
        .await
    }

    /// A device of `workspace` hosted by the device whose `workspaces` are reached at `host`,
    /// a server or a person's own computer alike.
    ///
    /// # Errors
    ///
    /// The host refused the device, or the link did not open.
    pub async fn open_on(
        workspaces: &Workspaces,
        host: iroh::EndpointAddr,
        device: &TestDevice,
        workspace: WorkspaceId,
        seed: Option<tilo_peer_state::StatePeer>,
    ) -> Result<Self, Refusal> {
        let endpoint = device_endpoint(device).await;
        let dialer = Arc::new(Dialer::from_endpoint(
            tilo_server_client::ServerAddress::at(host.clone()),
            endpoint.clone(),
        ));
        let asking = tilo_peer_state::actions::ActionService::new(
            device.sk.clone(),
            Arc::new(tilo_peer_state::actions::NoActions),
        )
        .remote(&endpoint, &host, &workspace.to_string());
        Self::joined(
            workspaces,
            device,
            workspace,
            dialer,
            asking,
            Some(endpoint),
            seed,
        )
        .await
    }

    /// [`Self::open`] over the packet relay the host names, and nothing else: the shape a page's
    /// transport has, which no socket address shortcuts.
    ///
    /// # Errors
    ///
    /// The host refused the device, or the link did not open.
    pub async fn open_relayed(
        server: &Server,
        device: &TestDevice,
        workspace: WorkspaceId,
    ) -> Result<Self, Refusal> {
        let relay = server
            .node_addr()
            .relay_urls()
            .next()
            .cloned()
            .expect("the host names its packet relay");
        let addr = iroh_base::EndpointAddr::new(server.node_addr().id).with_relay_url(relay);
        let address = tilo_server_client::ServerAddress::at(addr.clone())
            .over(tilo_server_client::Carrier::Relay);
        let dialer = Arc::new(Dialer::new(
            address,
            Some(device.sk.verifying_key().to_bytes()),
        ));
        let endpoint = dialer.endpoint().await.map_err(refused)?;
        let workspaces = server.workspaces().expect("the server holds workspaces");
        let asking = tilo_peer_state::actions::ActionService::new(
            device.sk.clone(),
            Arc::new(tilo_peer_state::actions::NoActions),
        )
        .remote(&endpoint, &addr, &workspace.to_string());
        Self::joined(
            workspaces,
            device,
            workspace,
            dialer,
            asking,
            Some(endpoint),
            None,
        )
        .await
    }

    /// [`Self::open`] over the browser's WebTransport: the page's way, which a native device
    /// can dial too. The device proves itself on each link's first stream.
    ///
    /// # Errors
    ///
    /// The host refused the device, or the link did not open.
    pub async fn open_web(
        server: &Server,
        device: &TestDevice,
        workspace: WorkspaceId,
    ) -> Result<Self, Refusal> {
        let workspaces = server.workspaces().expect("the server holds workspaces");
        let address = tilo_server_client::ServerAddress::at(server.node_addr())
            .with_web(server.web_link())
            .over(tilo_server_client::Carrier::WebTransport);
        let dialer = Arc::new(Dialer::new(
            address,
            Some(device.sk.verifying_key().to_bytes()),
        ));
        let asking = tilo_peer_state::actions::ActionService::new(
            device.sk.clone(),
            Arc::new(tilo_peer_state::actions::NoActions),
        )
        .remote_over(
            Arc::new(dialer.link(Purpose::Actions).await.map_err(refused)?),
            workspaces.host_device(),
            &workspace.to_string(),
        );
        Self::joined(workspaces, device, workspace, dialer, asking, None, None).await
    }

    /// [`Self::open`] for a host a test runs itself ([`Hosted`]).
    ///
    /// # Errors
    ///
    /// The host refused the device, or the link did not open.
    pub async fn open_hosted(
        hosted: &Hosted,
        device: &TestDevice,
        workspace: WorkspaceId,
    ) -> Result<Self, Refusal> {
        Self::open_on(
            hosted.host.workspaces(),
            hosted.host.node_addr(),
            device,
            workspace,
            None,
        )
        .await
    }

    async fn joined(
        workspaces: &Workspaces,
        device: &TestDevice,
        workspace: WorkspaceId,
        dialer: Arc<Dialer>,
        actions: RemoteDevice,
        endpoint: Option<Endpoint>,
        seed: Option<tilo_peer_state::StatePeer>,
    ) -> Result<Self, Refusal> {
        let host = workspaces.host_device();
        let host_cert = workspaces.device_cert().clone();
        let state = match seed {
            Some(seed) => seed,
            None => match Box::pin(workspaces.state(&workspace.to_string())).await {
                Some(state) => state,
                // The host holds no such workspace, and would refuse the dial the same way once
                // it named it.
                None => {
                    return Err(Refusal::Other("the host holds no such workspace".into()));
                }
            },
        };
        // A device holds its own certificate, whether or not the workspace's roster names it: a
        // link dialled from that copy proves the device by it, and the host decides its
        // admission.
        let listed = state
            .certificates()
            .iter()
            .any(|certificate| certificate.device_public_key == device.cert.device_public_key);
        let sync = DirectSync::new(state, device.sk.clone());
        // A device the workspace does not list yet signs its own row on the link it dials; one
        // placed for some records alone is admitted by the certificate it was placed with.
        let sync = if listed {
            sync
        } else if device.cert.capabilities.records.is_some() {
            sync.placed(device.cert.clone()).map_err(Refusal::Other)?
        } else {
            sync.with_certificate(device.cert.clone())
        };
        let link = dialer.link(Purpose::Records).await.map_err(refused)?;
        link.prove_member(&device.cert, &device.sk, &host_cert)
            .await
            .map_err(refused)?;
        let running_session = sync.dial_over(Arc::new(link), host).await?;
        let reader = sync.reader();
        let running = sync.clone();
        let running = tokio::spawn(async move { running_session.run(&running).await });
        if !listed {
            // A device of a person the workspace lists signed its own row on the member list,
            // and the link carries it: it is in once the host has taken that row in, as a
            // session waits for before it counts itself a member. A device placed for records
            // alone is in no member list and signs no row there: it is in once the host has
            // taken in the certificate it was placed with.
            let device_key = device.cert.device_public_key;
            let placed = device.cert.capabilities.records.is_some();
            let name = workspace.to_string();
            let what = if placed {
                "the host takes in the certificate the device was placed with"
            } else {
                "the host takes in the row the device signed"
            };
            tilo_test_env::within(what, async {
                loop {
                    let admitted = Box::pin(workspaces.state(&name))
                        .await
                        .is_some_and(|state| {
                            if placed {
                                state
                                    .placed_device(&device_key, std::time::SystemTime::now())
                                    .is_some_and(|decided| decided.is_ok())
                            } else {
                                state
                                    .governance()
                                    .member_list_access(std::time::SystemTime::now())
                                    .is_ok_and(|access| access.member_devices.contains(&device_key))
                            }
                        });
                    if admitted || running.is_finished() {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
            })
            .await;
        }
        Ok(Self {
            sync,
            actions,
            host,
            sk: device.sk.clone(),
            device: device.clone(),
            endpoint,
            reader,
            dialer,
            running: Some(running),
        })
    }
}

impl std::fmt::Debug for Linked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Linked")
            .field("device", &hex::encode(self.device()))
            .finish_non_exhaustive()
    }
}

impl Drop for Linked {
    fn drop(&mut self) {
        if let Some(running) = self.running.take() {
            running.abort();
        }
    }
}

/// Why a link did not open, as the typed refusal the host gave or one of this side's own.
fn refused(error: LinkError) -> Refusal {
    match error {
        LinkError::Refused(reason) => Refusal::NotAMember(reason),
        LinkError::DeviceRevoked => Refusal::NotAMember("the device is revoked".into()),
        LinkError::CertificateRejected => Refusal::NotAdmitted,
        LinkError::ServerChanged => Refusal::Other("the host proved another device".into()),
        other => Refusal::Other(other.to_string()),
    }
}

/// A device of `workspace` that the host admits, or the typed refusal it gave.
pub async fn try_connect(
    server: &Server,
    device: &TestDevice,
    workspace: WorkspaceId,
) -> Result<Linked, Refusal> {
    Linked::open(server, device, workspace).await
}

/// A device of `workspace` that the host admits.
pub async fn connect(server: &Server, device: &TestDevice, workspace: WorkspaceId) -> Linked {
    try_connect(server, device, workspace)
        .await
        .expect("the workspace admits its own member")
}

/// The next frame `linked`'s copy takes that `want` accepts: the wait ends as soon as one
/// arrives, and only a hang reaches the bound.
pub async fn next(linked: &mut Linked, mut want: impl FnMut(&Heard) -> bool) -> Heard {
    tilo_test_env::within("the next frame", async {
        loop {
            let heard = linked.next().await.expect("the link stays open");
            if want(&heard) {
                return heard;
            }
        }
    })
    .await
}

/// Wait until `linked`'s copy holds what `holds` asks of it. The workspace's own changes
/// before it are passed over.
pub async fn receives(linked: &Linked, mut holds: impl FnMut(&tilo_peer_state::StatePeer) -> bool) {
    let mut changes = linked.changes();
    tilo_test_env::within("the change arrives", async move {
        loop {
            if linked.read(&mut holds) {
                return;
            }
            let _ = changes.changed().await;
        }
    })
    .await;
}

/// Whether `linked` hears nothing for `wait`.
pub async fn quiet(linked: &mut Linked, wait: std::time::Duration) -> bool {
    tokio::time::timeout(wait, linked.next()).await.is_err()
}

/// Wait until `server` has accepted `peer`'s subscription to `workspace`.
///
/// From then on a delta published on `server` reaches `peer`; a test waits for
/// it instead of sleeping and hoping the handshake finished in time.
pub async fn wait_until_subscribed(server: &Server, workspace: WorkspaceId, peer: &[u8; 32]) {
    tilo_test_env::within("the peer subscribed to the workspace", async {
        while !server.is_subscribed(workspace, peer).await {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;
}

/// Poll `cond` until it holds, failing the test naming `what` if it never
/// does.
pub async fn wait_until(what: &str, mut cond: impl FnMut() -> bool) {
    tilo_test_env::within(what, async {
        while !cond() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
}

/// The app surfaces a process decides received changes against
/// (`tilo_peer_state::decide_with_surfaces`) are one per process, and a
/// server or replica reads them when it starts. A test that installs some
/// runs in a process of its own
/// (`tilo_test_env::in_own_process_here`), so no other test of this binary
/// ever runs under them.
pub fn install_process_surfaces(
    surfaces: collab_types::Surfaces,
    of: impl Fn(&str) -> Option<[u8; 32]> + Send + Sync + 'static,
) {
    tilo_peer_state::decide_with_surfaces(surfaces, of);
}

/// The laptop's own service under `state`, opened as a device opens its own, with its key
/// service beside it.
pub async fn own_service(
    state: &std::path::Path,
    laptop: &TestDevice,
) -> (
    tilo_workspace_service::service::WorkspaceService,
    tilo_workspace_service::own_device::KeyService,
) {
    laptop_service_at(state, laptop, device_endpoint(laptop).await).await
}

/// The laptop's own service, as `own_service` opens it, on `endpoint`, the endpoint a router built before the service answers on.
pub async fn laptop_service_at(
    state: &std::path::Path,
    laptop: &TestDevice,
    endpoint: iroh::Endpoint,
) -> (
    tilo_workspace_service::service::WorkspaceService,
    tilo_workspace_service::own_device::KeyService,
) {
    let signer: std::sync::Arc<dyn collab_types::signer::DeviceSigner> =
        std::sync::Arc::new(laptop.sk.clone());
    let tilo_workspace_service::own_device::Opened { service, keys } =
        tilo_workspace_service::own_device::open_in(
            state,
            tilo_workspace_service::own_device::Device {
                cert: &laptop.cert,
                signer: &signer,
                itself: None,
            },
            key_group::VaultKey::new([3; 32]),
            endpoint,
            |config| config,
        )
        .await
        .expect("the laptop's own service opens");
    (service, keys)
}

/// The app a test's messages and their files are kept in.
pub const CHAT: &str = "so.tilo.chat";

/// Write into `doc`, Chat's record, a message whose one attachment is the file `hash`, as a
/// member posts one: a file posted before stays posted, and the record names every one.
pub fn post_file(doc: &mut AutoCommit, hash: &str) {
    let attachments = match doc.get(ROOT, "attachments") {
        Ok(Some((automerge::Value::Object(ObjType::Map), map))) => map,
        _ => doc.put_object(ROOT, "attachments", ObjType::Map).unwrap(),
    };
    let attached = doc.put_object(&attachments, hash, ObjType::Map).unwrap();
    doc.put(&attached, "name", "notes.txt").unwrap();
    doc.put(&attached, "blob", format!("tilo-blob://{hash}"))
        .unwrap();
}

/// `host` beside a new workspace of its named "Lounge", its Chat record's channel founded here,
/// and what it keeps for the workspace's members running
/// ([`tilo_runtime::device::keep::content::keep_for_members`]): the workspace, the store, the
/// keeper and the keeper running.
pub async fn lounge(
    state: &std::path::Path,
    host: TestHost,
) -> (
    TestHost,
    Workspaces,
    String,
    Arc<tilo_content::WorkspaceStores>,
    Arc<tilo_runtime::device::keep::kept_content::KeptContent>,
    tokio::task::JoinHandle<()>,
) {
    let workspaces = host.workspaces().clone();
    let workspace = workspaces.create("Lounge").await.unwrap().workspace;
    // Chat's record is sealed for its members' channels; the host founds the one it keeps
    // here, as for a record no device wrote yet.
    if let Some(Err(error)) = workspaces
        .own_route_keys(
            &collab_types::DocumentRoute {
                app_id: CHAT.into(),
                cluster_id: workspace.clone(),
                document: String::new(),
            },
            true,
        )
        .await
    {
        panic!("the record's channel is not founded here: {error}");
    }
    let content = tilo_runtime::device::keep::content::stores(state);
    let (kept, keeping) =
        tilo_runtime::device::keep::content::keep_for_members(&workspaces, &content, None);
    (
        host,
        workspaces,
        workspace,
        content,
        kept,
        tokio::spawn(keeping),
    )
}

/// Post `files`, the addresses of posted content, in one message of `workspace`'s Chat record.
pub async fn post(
    workspaces: &Workspaces,
    workspace: &str,
    files: impl IntoIterator<Item = String>,
) {
    write_record(workspaces, workspace, (CHAT, "c_general"), |doc| {
        for hash in files {
            post_file(doc, &hash);
        }
        Ok(())
    })
    .await
    .expect("the messages reach the workspace");
}

/// The keys of `workspace`'s group that reads `record` of `app`, as `at`'s device holds them.
/// Keys are shared only among one person's own devices: a member device of that person seals
/// with these, and a holder of anyone else carries what it seals without them.
pub async fn keys_of(
    at: &Hosted,
    workspace: WorkspaceId,
    (app, record): (&str, &str),
) -> key_group::ContentKeys {
    let route = collab_types::DocumentRoute {
        app_id: app.into(),
        cluster_id: workspace.to_string(),
        document: record.into(),
    };
    tilo_test_env::within("the person's device holds the record's keys", async {
        loop {
            match at.host.workspaces().own_route_keys(&route, true).await {
                Some(Ok(keys)) => return keys,
                Some(Err(error)) => panic!("the record's keys do not open: {error}"),
                None => tokio::time::sleep(std::time::Duration::from_millis(20)).await,
            }
        }
    })
    .await
}

/// Write `document` as the whole of `record` of `app`, sealed with `keys`, as `linked`'s device
/// writes it: a member device's first sealed write of a record is the record itself. Answers the
/// sealed write, the bytes every holder carries whether or not it reads them.
pub fn write_sealed(
    linked: &Linked,
    keys: &key_group::ContentKeys,
    (app, record): (&str, &str),
    document: Vec<u8>,
) -> collab_types::SignedOp {
    let written = linked
        .publish(|peer| sealed_checkpoint(peer, keys, &linked.sk, (app, record), document))
        .expect("the member's sealed write is kept");
    let neighbour_wire::NeighbourMsg::AppDocument { envelope, .. } = written else {
        panic!("a record write is a document frame: {written:?}")
    };
    *envelope
}

/// Whether `peer` holds every one of `writes` to `record` of `app` as itself: what a holder
/// carries of a sealed record, read or not.
#[must_use]
pub fn holds_writes(
    peer: &tilo_peer_state::StatePeer,
    (app, record): (&str, &str),
    writes: &[collab_types::SignedOp],
) -> bool {
    writes
        .iter()
        .all(|write| peer.publication().holds_sealed(app, record, write))
}

/// Wait until `at`'s own copy of `workspace` holds every one of `writes` to `record` of `app`.
pub async fn host_holds(
    at: &Hosted,
    workspace: WorkspaceId,
    route: (&str, &str),
    writes: &[collab_types::SignedOp],
) {
    let what = format!("the host holds the carried writes of {}", route.1);
    tilo_test_env::within(&what, async {
        loop {
            if at
                .host
                .workspaces()
                .state(&workspace.to_string())
                .await
                .is_some_and(|state| holds_writes(&state, route, writes))
            {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;
}

/// The app the record helpers below write and read in.
pub const RECORDS_APP: &str = "test.app";

/// Write `body` into `record` as `device`, through `linked`.
pub fn write(linked: &Linked, device: &TestDevice, record: &str, body: &str) -> Result<(), String> {
    linked
        .write(&device.sk, (RECORDS_APP, record), |doc| {
            doc.put(ROOT, "body", body).unwrap();
        })
        .map(|_| ())
}

/// Write `body` into `record` as `hosted`'s own device: the change the device serving the
/// workspace makes in process.
pub async fn host_writes(hosted: &Hosted, workspace: WorkspaceId, record: &str, body: &str) {
    let workspaces = hosted.host.workspaces();
    let mut state = workspaces
        .state(&workspace.to_string())
        .await
        .expect("the host serves the workspace");
    let documents = hosted.host.workspace_documents();
    let change = sealed_write(
        &mut state,
        &KEYS,
        documents.signing_key(),
        (RECORDS_APP, record),
        |doc| {
            doc.put(ROOT, "body", body).unwrap();
        },
    )
    .expect("the host signs its own change");
    let signed = postcard::to_allocvec(&change).expect("the change encodes");
    documents
        .commit(
            workspace,
            &tilo_workspace_service::workspace_documents::HostCommit { body: signed },
        )
        .expect("the host keeps its own change");
}

/// Whether the record `bytes` carries `body`.
pub fn says(bytes: &[u8], body: &str) -> bool {
    AutoCommit::load(bytes).is_ok_and(|doc| {
        doc.get(ROOT, "body")
            .ok()
            .flatten()
            .is_some_and(|(said, _)| said.as_str() == Some(body))
    })
}

/// Whether `peer`'s copy of `record` carries `body`.
pub fn copy_says(peer: &StatePeer, record: &str, body: &str) -> bool {
    opened(peer, &KEYS, (RECORDS_APP, record)).is_some_and(|bytes| says(&bytes, body))
}

/// Wait until `hosted`'s own copy of `record` carries `body`.
pub async fn reaches_host(hosted: &Hosted, workspace: WorkspaceId, record: &str, body: &str) {
    let workspace = workspace.to_string();
    tilo_test_env::within("the change reaches the host's own copy", async {
        while !hosted
            .host
            .workspaces()
            .state(&workspace)
            .await
            .is_some_and(|state| copy_says(&state, record, body))
        {
            tokio::task::yield_now().await;
        }
    })
    .await;
}
pub use tilo_workspace_service::workspaces::fixtures::write_record;

/// What the workspace's governance answers on `service` for `action` on its servers
/// (`workspace/servers#<action>`), asked as `computer`: on the computer's own service, as
/// `tilo -w W do workspace/servers#<action>` asks its daemon.
pub async fn servers_action(
    service: &tilo_workspace_service::workspaces::Workspaces,
    computer: &TestDevice,
    workspace: &str,
    action: &str,
    argument: serde_json::Value,
) -> Result<serde_json::Value, tilo_actions::remote::ActionCallError> {
    use tilo_actions::remote::ActionProvider as _;
    use tilo_actions::remote::{
        ActionCallError, Caller, InvokeArgument, InvokeRequest, ReceiptStatus, RemoteActionTarget,
        WORKSPACE_GOVERNANCE_PROVIDER, workspace_governance_child,
    };
    use tilo_actions::{ActionAddress, InvocationId, InvocationUpdate};
    let serde_json::Value::Object(argument) = argument else {
        panic!("arguments are an object");
    };
    let pending = service
        .providers()
        .invoke(
            &Caller::authenticated(computer.cert.user_public_key, computer.device_pubkey())
                .in_workspace(workspace.to_owned()),
            InvokeRequest {
                asks: false,
                invocation: InvocationId::new(),
                target: RemoteActionTarget {
                    provider: WORKSPACE_GOVERNANCE_PROVIDER.into(),
                    address: ActionAddress::new(
                        workspace_governance_child(workspace, Some("servers")),
                        action,
                    ),
                },
                argument: InvokeArgument::Json(argument),
                context: None,
                confirmation: None,
                revision: None,
                on_behalf_of: None,
                wait_ms: Some(120_000),
                appearance: None,
                signed: None,
            },
        )
        .expect("the computer's own service answers the workspace's governance");
    // A refusal is the call's answer, whether the dispatch or the action gives it.
    let receipt = tilo_test_env::within(format!("the service answers servers#{action}"), pending)
        .await
        .expect("the call is answered")?;
    match receipt.status {
        ReceiptStatus::Completed { output } => Ok(output.value.unwrap_or_default()),
        ReceiptStatus::Rejected { error } => Err(error),
        // Still running past what a caller waits for: followed under its id, as the CLI
        // follows it.
        ReceiptStatus::Accepted => {
            let caller =
                Caller::authenticated(computer.cert.user_public_key, computer.device_pubkey())
                    .in_workspace(workspace.to_owned());
            let provider = service
                .providers()
                .get(WORKSPACE_GOVERNANCE_PROVIDER)
                .expect("the service serves the workspace's governance");
            tilo_test_env::within(format!("servers#{action} finishes"), async {
                loop {
                    match provider
                        .answers
                        .observe(&caller, &receipt.invocation)
                        .map(|state| state.update)
                    {
                        Some(InvocationUpdate::Succeeded { output, .. }) => {
                            return Ok(output.value.unwrap_or_default());
                        }
                        Some(InvocationUpdate::Failed { error, .. }) => {
                            return Err(ActionCallError::Refused {
                                reason: format!("{error:?}"),
                            });
                        }
                        Some(InvocationUpdate::Cancelled { .. }) => {
                            panic!("servers#{action} was cancelled")
                        }
                        _ => tokio::time::sleep(std::time::Duration::from_millis(50)).await,
                    }
                }
            })
            .await
        }
        other => panic!("servers#{action} finished with {other:?}"),
    }
}

/// Build an [`tilo_actions::remote::InvokeRequest`] with default optional fields.
pub fn invoke_request(
    target: tilo_actions::remote::RemoteActionTarget,
    argument: tilo_actions::remote::InvokeArgument,
) -> tilo_actions::remote::InvokeRequest {
    invoke_with_id(tilo_actions::InvocationId::new(), target, argument)
}

/// Build an [`tilo_actions::remote::InvokeRequest`] with an explicit invocation id and default
/// optional fields.
pub fn invoke_with_id(
    invocation: tilo_actions::InvocationId,
    target: tilo_actions::remote::RemoteActionTarget,
    argument: tilo_actions::remote::InvokeArgument,
) -> tilo_actions::remote::InvokeRequest {
    tilo_actions::remote::InvokeRequest {
        asks: false,
        on_behalf_of: None,
        invocation,
        target,
        argument,
        context: None,
        confirmation: None,
        revision: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    }
}

/// Build an [`tilo_actions::remote::InvokeRequest`] targeting `(provider, resource, action)` with
/// `argument`.
pub fn invoke_action(
    provider: impl Into<String>,
    resource: impl Into<String>,
    action: impl Into<String>,
    argument: tilo_actions::remote::InvokeArgument,
) -> tilo_actions::remote::InvokeRequest {
    invoke_request(
        tilo_actions::remote::RemoteActionTarget {
            provider: provider.into(),
            address: tilo_actions::ActionAddress::new(resource, action),
        },
        argument,
    )
}

/// Build an [`tilo_actions::remote::InvokeRequest`] targeting `(provider, resource, action)` with a
/// JSON object argument.
pub fn invoke_json(
    provider: impl Into<String>,
    resource: impl Into<String>,
    action: impl Into<String>,
    argument: serde_json::Map<String, serde_json::Value>,
) -> tilo_actions::remote::InvokeRequest {
    invoke_action(
        provider,
        resource,
        action,
        tilo_actions::remote::InvokeArgument::Json(argument),
    )
}
