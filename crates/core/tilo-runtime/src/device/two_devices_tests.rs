//! Two of one person's devices on this machine: the second logged in with a ticket the first
//! issued, both holding one workspace, each with a content store of its own that the record
//! content a workspace's records name is kept on and handed between them through.

#![allow(
    clippy::expect_used,
    reason = "test fixtures: a failed step is the assertion"
)]

use std::sync::Arc;

use ed25519_dalek::SigningKey;
use serde_json::json;
use tilo_device_identity::login::{ISSUE, LOG_IN, Place};
use tilo_peer_state::actions::{ACTIONS_ALPN, ActionService, NoActions};
use tilo_server_protocol::WorkspaceId;
use tilo_server_protocol::servers::person_workspace_id;
use tilo_user_identity::DeviceCert;
use tilo_workspace_service::content::fixtures::Shelf;
use tilo_workspace_service::content::{ContentShelf, RouteContent};
use tilo_workspace_service::workspaces::person_workspace;
use tilo_workspace_service::workspaces::person_workspace::devices::{DEVICES, Devices};

use crate::device::ticket::Tickets;
use crate::device::ticket_tests::{self, Issuing};
use crate::device::workspaces::ServiceWorkspaces;

/// Two of one person's devices on this machine, holding one workspace both are members of: the
/// second logged in with a ticket the first issued.
pub(in crate::device) struct TwoDevices {
    pub(in crate::device) person: [u8; 32],
    /// The workspace both are members of.
    pub(in crate::device) workspace: String,
    pub(in crate::device) first: Arc<ServiceWorkspaces>,
    pub(in crate::device) first_cert: DeviceCert,
    /// The first device's own actions, its root-only ones among them.
    pub(in crate::device) first_tickets: Tickets,
    pub(in crate::device) second: Arc<ServiceWorkspaces>,
    pub(in crate::device) second_cert: DeviceCert,
    /// Each device's content store, and the record content its workspaces route through it.
    pub(in crate::device) first_content: Content,
    pub(in crate::device) second_content: Content,
    /// The first device's action service, served by the daemon that issued the ticket.
    pub(in crate::device) first_router: iroh::protocol::Router,
    /// The second device's action service.
    pub(in crate::device) _second_router: iroh::protocol::Router,
    /// The key the second device's daemon holds, as it does until the device ends.
    pub(in crate::device) _second_daemon: tilo_device_identity::persist::DeviceKeyLock,
    pub(in crate::device) state: tempfile::TempDir,
}

/// One device's content store, in memory, and the record content its workspaces route: what a
/// record names is kept here, asked of the workspace's other devices when it is not, and handed
/// to them when they ask.
pub(in crate::device) struct Content {
    pub(in crate::device) shelf: Arc<Shelf>,
    pub(in crate::device) route: Arc<RouteContent>,
}

impl Content {
    fn of(workspaces: &Arc<ServiceWorkspaces>) -> Self {
        let shelf = Arc::new(Shelf::default());
        let route = crate::device::content::record_content_on(
            workspaces,
            Arc::clone(&shelf) as Arc<dyn ContentShelf>,
        );
        Self { shelf, route }
    }
}

pub(in crate::device) async fn two_devices() -> TwoDevices {
    let Issuing {
        workspace,
        issuer,
        state,
        issuer_cert: _,
        tickets,
        router,
    } = ticket_tests::issuing().await;
    let first_cert = issuer.device_cert();
    let first_content = Content::of(&issuer);
    let person = first_cert.user_public_key;
    let printed = ticket_tests::ask_device(&tickets, ISSUE, json!({}))
        .await
        .expect("the first device issues a ticket");
    let text = printed["ticket"].as_str().expect("a ticket").to_owned();

    // A second computer with no certificate of the person's logs in with it.
    let second_key = SigningKey::from_bytes(&[0x73; 32]);
    let (_, placeholder) = ticket_tests::enrol(
        &SigningKey::from_bytes(&[0x74; 32]),
        "the desk",
        tilo_user_identity::DeviceCapabilities::member(),
    );
    let second_endpoint = ticket_tests::endpoint(&second_key).await;
    let place = Place::at(
        state.path().join("desk"),
        tilo_device_identity::IdentityPaths::under(state.path().join("desk-keys")),
    );
    let second_daemon = ticket_tests::the_daemons_key(place.keys(), &second_key);
    let desk = Tickets::new(
        (second_key.clone(), placeholder),
        second_endpoint.clone(),
        None,
        ticket_tests::no_root(),
        None,
        None,
        place,
        ActionService::new(second_key.clone(), Arc::new(NoActions)),
    );
    ticket_tests::ask_device(
        &desk,
        LOG_IN,
        json!({"ticket": text, "agent": "Codex", "label": "Desk"}),
    )
    .await
    .expect("the first device certifies the second");
    let login = desk
        .logged_in()
        .borrow()
        .clone()
        .expect("the second device starts again as the device it became");
    second_endpoint.close().await;

    // Its daemon starts again as that device, and holds the workspace the login entered.
    let second = ServiceWorkspaces::open_for_test(
        &state.path().join("desk-service"),
        &second_key,
        &login.cert,
        &tilo_api::daemon::enter::server_of(&login)
            .await
            .expect("the second device's server"),
    )
    .await
    .expect("the second device's service opens");
    let second_content = Content::of(&second);
    let entered = tilo_test_env::within(
        "the second device enters",
        tilo_api::daemon::enter::connect(&second_key, &login, Some(second.lent())),
    )
    .await
    .expect("the second device enters");
    tilo_test_env::within(
        "the second device holds the workspace",
        second.hold(&entered),
    )
    .await;
    let second_cert = second.device_cert();
    let second_router = iroh::protocol::Router::builder(second.endpoint())
        .accept(ACTIONS_ALPN, second.copies().action_service())
        .spawn();
    TwoDevices {
        person,
        workspace: workspace.to_string(),
        first: issuer,
        first_cert,
        first_tickets: tickets,
        second,
        second_cert,
        first_content,
        second_content,
        first_router: router,
        _second_router: second_router,
        _second_daemon: second_daemon,
        state,
    }
}

/// Keep `cert` in the person's devices record `workspaces` holds.
pub(in crate::device) async fn keep(workspaces: &ServiceWorkspaces, cert: &DeviceCert) {
    let own = tilo_server_protocol::servers::person_workspace_id(&cert.user_public_key);
    person_workspace::apply_on(
        workspaces.copies(),
        &own,
        DEVICES,
        Devices::keeping(cert).expect("a device certificate encodes"),
    )
    .await
    .expect("the person's record takes a device");
}

/// The two devices: the first keeps the person's root, founded their own workspace and makes
/// their workspaces here, and its record lists the second, which holds the person's own workspace
/// as every other device of theirs does, as a member copy of the first's.
pub(in crate::device) async fn founding_and_desk() -> TwoDevices {
    let devices = two_devices().await;
    person_workspace::found_named_by_the_fixture(devices.first.copies())
        .await
        .expect("the person's own workspace");
    devices.first.offer_workspaces_here("Laptop");
    keep(&devices.first, &devices.second_cert).await;
    holds_person_workspace(&devices, &devices.second).await;
    devices
}

/// `device`, one of the person's that the founding device's record lists, holds the person's own
/// workspace as a member copy of the founding device's, as every other device of theirs does.
pub(in crate::device) async fn holds_person_workspace(
    devices: &TwoDevices,
    device: &ServiceWorkspaces,
) {
    let own = person_workspace_id(&devices.person);
    let hint = devices
        .first
        .copies()
        .hosts(&own)
        .await
        .expect("the founding device hosts the person's own workspace")
        .into_iter()
        .find(|hint| hint.host.device_public_key == devices.first_cert.device_public_key)
        .expect("it says where it serves it");
    tilo_test_env::within(
        "the device holds the person's own workspace",
        device
            .copies()
            .hold_as_member(WorkspaceId::parse(&own).unwrap(), &hint),
    )
    .await
    .expect("the device holds the person's own workspace");
}
