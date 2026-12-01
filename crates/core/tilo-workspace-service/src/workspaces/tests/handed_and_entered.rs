//! A person's new server is handed their own workspace by their computer while its login enters
//! that same workspace as one of their devices. Both arrive at the server's service: whichever comes
//! second finds the workspace held there and takes nothing in. The server then hosts it, and the
//! login's wait ends: it waits, beside its member copy's link, on the server's service hosting the
//! workspace, which a member copy handed over in place announces as a workspace newly held does.

use std::time::Duration;

use tilo_peer_state::CopyRole;
use tilo_server_protocol::WorkspaceId;
use tilo_user_identity::DeviceCapabilities;

use crate::workspaces::fixtures::{
    TestHost, device_cert, test_host_keyed, test_host_keyed_as_member,
};
use crate::workspaces::person_workspace::found_named_by_the_fixture;

/// How long a login's entry may take, once the workspace is reachable, before it fails.
const ENTERED_WITHIN: Duration = Duration::from_secs(20);

/// The person's computer, holding their own workspace, and their server, a device of theirs that
/// holds nothing yet.
struct Devices {
    desk: TestHost,
    server: TestHost,
    own: String,
    server_device: [u8; 32],
    _dirs: [tempfile::TempDir; 2],
    _keys: [crate::own_device::KeyService; 2],
}

async fn devices() -> Devices {
    let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let root = ed25519_dalek::SigningKey::from_bytes(&[1; 32]);
    let (desk_key, desk_cert) = device_cert(&root, "computer", DeviceCapabilities::member());
    let (server_key, server_cert) = device_cert(&root, "server", DeviceCapabilities::member());
    let (desk, desk_keys) = test_host_keyed(one.path(), &desk_key, &desk_cert).await;
    let own = found_named_by_the_fixture(desk.workspaces())
        .await
        .expect("the computer founds the person's own workspace");
    let (server, server_keys) =
        test_host_keyed_as_member(two.path(), &server_key, &server_cert).await;
    Devices {
        desk,
        server,
        own,
        server_device: server_cert.device_public_key,
        _dirs: [one, two],
        _keys: [desk_keys, server_keys],
    }
}

impl Devices {
    /// The computer hands the workspace to the server.
    async fn hand_over(&self) {
        self.desk
            .workspaces()
            .attach_server(
                &self.own,
                self.server_device,
                self.server.node_addr(),
                CopyRole::KeyHolder,
            )
            .await
            .expect("the server takes the person's workspace");
    }

    /// The server's login enters the workspace at the address the computer's entry answered, as
    /// the login's session has its device's service take it in.
    async fn enter(&self) {
        let hint = {
            let state = self.desk.workspaces().workspace(&self.own).await.unwrap();
            let hosted = state.lock().await;
            self.desk
                .workspaces()
                .transport_hint(&hosted)
                .expect("the computer's address")
        };
        let missing = tilo_test_env::within(
            "the server's login enters the workspace",
            self.server
                .workspaces()
                .hold_as_members([(self.id(), vec![hint])]),
        )
        .await;
        assert!(
            missing.is_empty(),
            "the login's entry takes nothing in that it fails on: {missing:?}"
        );
    }

    fn id(&self) -> WorkspaceId {
        WorkspaceId::parse(&self.own).unwrap()
    }

    /// What a login's entry waits on beside its member copy's link: the server's service
    /// hosting the workspace, read again each time what the service holds moves.
    fn hosted(&self) -> impl std::future::Future<Output = Result<(), String>> + Send + 'static {
        let (workspaces, id) = (self.server.workspaces().clone(), self.id());
        async move {
            let mut holds = workspaces.holds_changed();
            loop {
                if workspaces.copy_now(id).is_some_and(|copy| !copy.member) {
                    return Ok(());
                }
                holds
                    .changed()
                    .await
                    .map_err(|_| "the server's service stopped".to_owned())?;
            }
        }
    }

    /// The login's wait, `waiting` ([`Self::hosted`]), ends.
    async fn login_done(waiting: impl std::future::Future<Output = Result<(), String>>) {
        tokio::time::timeout(ENTERED_WITHIN, waiting)
            .await
            .expect("the login's wait ends once the server hosts the workspace it entered")
            .expect("the server's service runs");
    }

    /// The server holds the workspace as one of its hosts, handed it by the computer: no member
    /// copy of the computer's took its place.
    async fn server_hosts_it(&self) {
        let state = self.server.workspaces().workspace(&self.own).await.unwrap();
        let hosted = state.lock().await;
        assert!(
            hosted.member.is_none(),
            "the server holds the workspace it was handed as its host, not as a member copy"
        );
        assert!(
            hosted.handed_by.is_some(),
            "the server holds the workspace as the computer handed it"
        );
    }

    async fn shutdown(self) {
        self.server.shutdown().await;
        self.desk.shutdown().await;
    }
}

/// The hand-over comes first and the login's entry second: the entry finds the workspace held as
/// its host and leaves it so, and the login is done.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_login_entering_a_workspace_handed_to_its_device_finds_it_held() {
    let devices = devices().await;
    devices.hand_over().await;
    devices.enter().await;
    Devices::login_done(devices.hosted()).await;
    devices.server_hosts_it().await;
    devices.shutdown().await;
}

/// The login's entry is taken in as a member copy, and the login waits on it when the computer
/// hands the server the workspace: the copy becomes the server's to host, no member copy's link
/// is left for the login to wait on, and its wait ends as the hand-over lands.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hand_over_landing_while_a_login_waits_ends_its_wait() {
    let devices = devices().await;
    devices.enter().await;
    let waiting = tokio::spawn(devices.hosted());
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    assert!(
        !waiting.is_finished(),
        "a member copy is not the server's to host yet"
    );
    devices.hand_over().await;
    Devices::login_done(async { waiting.await.expect("the login's wait ends") }).await;
    devices.server_hosts_it().await;
    devices.shutdown().await;
}
