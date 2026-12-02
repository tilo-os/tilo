#![allow(
    clippy::significant_drop_tightening,
    reason = "a test keeps what it serves until it ends, as the daemon does"
)]

//! A ticket: `tilo device add` on one computer serves one, and `tilo login` on another becomes
//! one of the person's devices with it. Served on the issuer's one endpoint, and called as the
//! daemon's `devices#logIn` action by the computer that logs in.

use std::sync::Arc;
use std::time::{Duration, Instant};
use tilo_actions::remote::asked::AskedRecords as _;

use ed25519_dalek::SigningKey;
use serde_json::{Value, json};
use tilo_actions::remote::{ActionCallError, InvokeArgument, InvokeRequest, RemoteActionTarget};
use tilo_actions::{InvocationId, InvocationUpdate};
use tilo_device_identity::login::{
    ANSWER_SIGN_IN, APPROVE, CERTIFY, CERTIFY_KEY, CertifyInput, ISSUE, LOG_IN, PROVIDER,
    RELEASE_HALF, RESOURCE, SCOPE, Ticket,
};
use tilo_peer_state::actions::{ACTIONS_ALPN, ActionService, NoActions};
use tilo_test_env::SpawnUnderEnvLock as _;
use tilo_user_identity::{DeviceCapabilities, DeviceCert, RevocationList, sign_device_cert};

use super::account::Account;
use super::first_workspace::FirstWorkspace;
use super::ticket::{INFO, RootSource, Tickets};

/// A device `root` certified, and its key.
pub(super) fn enrol(
    root: &SigningKey,
    label: &str,
    capabilities: DeviceCapabilities,
) -> (SigningKey, DeviceCert) {
    let key = SigningKey::generate(&mut getrandom::rand_core::UnwrapErr(getrandom::SysRng));
    let cert = tilo_peer_state::fixture::labelled(root, &key, label, capabilities);
    (key, cert)
}

/// An endpoint keyed by `key`, reached on this machine alone: the daemon's endpoint, in a test.
pub(super) async fn endpoint(key: &SigningKey) -> iroh::Endpoint {
    iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
        .secret_key(iroh::SecretKey::from_bytes(&key.to_bytes()))
        .relay_mode(iroh::RelayMode::Disabled)
        .bind_addr((std::net::Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .bind()
        .await
        .unwrap()
}

/// The computer's login, naming `server`'s address: the device whose certificate is `laptop`, in
/// `workspace`.
pub(super) fn login_to(
    server: &crate::device::keep::server::Server,
    workspace: &str,
    (laptop_cert, server_cert): (&DeviceCert, &DeviceCert),
) -> tilo_device_identity::login::Device {
    tilo_device_identity::login::Device {
        site: "https://tilo.test/".into(),
        host_origin: "https://eu1.tilo.test".into(),
        workspace: workspace.to_owned(),
        workspace_name: Some("Studio".into()),
        agent: "Claude Code".into(),
        cert: laptop_cert.clone(),
        server_cert: server_cert.clone(),
        server_address: Some(tilo_server_protocol::web::ServerAddress {
            endpoint_addr: server.node_addr(),
            relay_url: None,
            web: None,
        }),
    }
}

/// Call `action` of the ticket's provider on the device that issued `ticket`, as the computer
/// with `key` and no certificate, in `scope`: how it ended.
async fn ask_issuer(
    ticket: &Ticket,
    key: &SigningKey,
    scope: &str,
    action: &str,
) -> Option<Result<InvocationUpdate, ActionCallError>> {
    ask_issuer_saying(ticket, key, scope, action, json!({})).await
}

/// [`ask_issuer`], the computer adding the fields of `more` to what it says.
async fn ask_issuer_saying(
    ticket: &Ticket,
    key: &SigningKey,
    scope: &str,
    action: &str,
    more: serde_json::Value,
) -> Option<Result<InvocationUpdate, ActionCallError>> {
    let dialed = tilo_server_client::ServerAddress::at(
        tilo_api::daemon::enter::address_of(&ticket.issuer).unwrap(),
    );
    let dialed_endpoint = dialed.bind(Some(key.to_bytes())).await.unwrap();
    let service = ActionService::new(key.clone(), Arc::new(NoActions));
    let device = Arc::new(service.remote(&dialed_endpoint, &dialed.addr(), scope));
    let input = CertifyInput {
        secret: ticket.secret_hex(),
        device_public_key: hex::encode(key.verifying_key().to_bytes()),
        agent: "Codex".into(),
        label: None,
        tilo_os: false,
        agent_key: None,
    };
    let serde_json::Value::Object(mut argument) = serde_json::to_value(&input).unwrap() else {
        panic!("the input is an object");
    };
    let serde_json::Value::Object(more) = more else {
        panic!("what the computer adds is an object");
    };
    argument.extend(more);
    let request = InvokeRequest {
        asks: false,
        on_behalf_of: None,
        invocation: InvocationId::new(),
        target: RemoteActionTarget {
            provider: PROVIDER.to_owned(),
            address: tilo_actions::ActionAddress::new(RESOURCE, action),
        },
        argument: InvokeArgument::Json(argument),
        context: None,
        confirmation: None,
        revision: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    };
    let settled = device
        .invoke_until_settled(request, tilo_test_env::hang_bound())
        .await;
    dialed_endpoint.close().await;
    settled
}

/// The daemon's device action `action` with `args`, as its provider answers it: its output, or
/// why it failed.
pub(super) async fn ask_device(
    tickets: &Tickets,
    action: &str,
    args: Value,
) -> Result<Value, String> {
    ask_on(tickets, (RESOURCE, action), args).await
}

/// The receipt of `action` asked of `tickets` by `caller`, with no arguments.
async fn asked_as(
    tickets: &Tickets,
    caller: &tilo_actions::remote::Caller,
    action: &str,
) -> Result<tilo_actions::remote::InvocationReceipt, ActionCallError> {
    let request = InvokeRequest {
        asks: false,
        on_behalf_of: None,
        invocation: InvocationId::new(),
        target: RemoteActionTarget {
            provider: PROVIDER.to_owned(),
            address: tilo_actions::ActionAddress::new(RESOURCE, action),
        },
        argument: InvokeArgument::Json(serde_json::Map::new()),
        context: None,
        confirmation: None,
        revision: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    };
    tickets
        .invoke(&request, caller)
        .await
        .expect("the action is answered")
}

/// [`ask_device`], of `action` on `resource`.
pub(super) async fn ask_on(
    tickets: &Tickets,
    (resource, action): (&str, &str),
    args: Value,
) -> Result<Value, String> {
    let Value::Object(argument) = args else {
        panic!("the arguments are an object");
    };
    let invocation = InvocationId::new();
    let request = InvokeRequest {
        asks: false,
        on_behalf_of: None,
        invocation,
        target: RemoteActionTarget {
            provider: PROVIDER.to_owned(),
            address: tilo_actions::ActionAddress::new(resource, action),
        },
        argument: InvokeArgument::Json(argument),
        context: None,
        confirmation: None,
        revision: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    };
    tickets
        .invoke(&request, &tilo_actions::remote::Caller::local_system())
        .await
        .expect("the action is answered")
        .map_err(|error| format!("{error:?}"))?;
    // A device action that takes its time is waited on as long as the suite's bound allows: a
    // fixed deadline turns a busy runner into a failure.
    let deadline = tilo_test_env::hang_deadline();
    loop {
        match tickets.observe(&invocation) {
            Some(state) => match state.update {
                InvocationUpdate::Succeeded { output, .. } => {
                    return Ok(output.value.unwrap_or_default());
                }
                InvocationUpdate::Failed { error, .. } => return Err(error.message),
                _ => {}
            },
            None => return Err("the daemon kept no such action".into()),
        }
        if Instant::now() >= deadline {
            return Err("the device action did not end".into());
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// The person's own server on this machine's loopback, keeping their workspace "Studio" that
/// their laptop entered, and the laptop's key, certificate and login to it.
pub(super) struct Studio {
    pub(super) server: crate::device::keep::server::KeptServer,
    pub(super) hosted: tilo_workspace_service::workspaces::Workspaces,
    pub(super) workspace: String,
    pub(super) laptop_key: SigningKey,
    pub(super) laptop_cert: DeviceCert,
    pub(super) login: tilo_device_identity::login::Device,
    /// The server's own key and certificate, to start it again in its place.
    pub(super) server_key: SigningKey,
    pub(super) server_cert: DeviceCert,
}

/// [`Studio`], for the person whose root is `root`, the server keeping its state in `state`.
pub(super) async fn studio(root: &SigningKey, state: &std::path::Path) -> Studio {
    let (server_key, server_cert) = enrol(root, "home-server", DeviceCapabilities::member());
    let (laptop_key, laptop_cert) = enrol(root, "laptop", DeviceCapabilities::primary());
    let server = crate::device::keep::server::KeptServer::start(
        test_server::on_loopback_relay(tilo_server_protocol::config::ServerConfig::loopback()),
        state.join("server"),
        crate::device::keep::server::ServerIdentity {
            user_public_key: root.verifying_key().to_bytes(),
            device_signing_key: server_key.clone(),
            device_cert: server_cert.clone(),
            revocations: RevocationList::new(),
        },
    )
    .await
    .unwrap();
    let hosted = server
        .workspaces()
        .expect("the server holds workspaces")
        .clone();
    let workspace = hosted.create("Studio").await.unwrap().workspace;
    hosted
        .enter(&workspace, (&laptop_cert, &laptop_key))
        .await
        .expect("a device of the person enters the workspace");
    let login = login_to(&server, &workspace, (&laptop_cert, &server_cert));
    Studio {
        server,
        hosted,
        workspace,
        laptop_key,
        laptop_cert,
        login,
        server_key,
        server_cert,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[expect(
    clippy::too_many_lines,
    reason = "one person adding a computer, from the ticket to its entry, read top to bottom"
)]
async fn a_computer_logged_in_with_a_ticket_enters_as_the_persons_device() {
    let (root, _) = tilo_user_identity::UserIdentity::generate("Ada", 1);
    let state = tempfile::tempdir().unwrap();
    let Studio {
        server,
        hosted,
        workspace,
        laptop_key,
        laptop_cert,
        login: laptop_login,
        ..
    } = studio(&root, state.path()).await;
    // The server keeps the person's own workspace too, where their list of workspaces is.
    let own =
        tilo_workspace_service::workspaces::person_workspace::found_named_by_the_fixture(&hosted)
            .await
            .expect("the person's own workspace is founded on their server");

    // `tilo device add` on the laptop: its daemon serves a ticket on its endpoint, its root
    // approving the computer that comes with it.
    let laptop_endpoint = endpoint(&laptop_key).await;
    let identity = tempfile::tempdir().unwrap();
    tilo_identity::provisioning::import_single_device_root(
        identity.path(),
        &root,
        "",
        tilo_identity::provisioning::IdentityStorage::Files,
    )
    .unwrap();
    let service = ActionService::new(laptop_key.clone(), Arc::new(NoActions));
    // The laptop's person's part runs as the device its own ticket made, entering through the
    // server that ticket named.
    let laptop_copies = super::workspaces::ServiceWorkspaces::open_for_test(
        &state.path().join("laptop-service"),
        &laptop_key,
        &laptop_cert,
        &tilo_api::daemon::enter::server_of(&laptop_login)
            .await
            .unwrap(),
    )
    .await
    .expect("the laptop's service opens");
    let laptop = Tickets::new(
        (laptop_key.clone(), laptop_cert.clone()),
        laptop_endpoint.clone(),
        Some(Arc::new(crate::device::home::Home::new(
            laptop_copies,
            laptop_cert.clone(),
            Some(laptop_login.clone()),
        ))),
        root_in(identity.path().to_path_buf()),
        None,
        None,
        tilo_device_identity::login::Place::at(
            state.path().join("laptop"),
            tilo_device_identity::IdentityPaths::under(state.path().join("laptop-keys")),
        ),
        service.clone(),
    );
    let router = iroh::protocol::Router::builder(laptop_endpoint.clone())
        .accept(ACTIONS_ALPN, service)
        .spawn();
    let printed = ask_device(&laptop, ISSUE, json!({}))
        .await
        .expect("the laptop holding the person's root issues a ticket");
    let text = printed["ticket"].as_str().unwrap().to_owned();
    let ticket = Ticket::parse(&text).unwrap();
    let (desk_key, desk_cert) = enrol(&root, "the desk", DeviceCapabilities::member());

    // A computer with no certificate gets nothing but the certify action.
    let other = ask_issuer(&ticket, &desk_key, SCOPE, "list").await;
    assert!(
        matches!(other, Some(Err(ActionCallError::UnknownAction))),
        "another action of the ticket's provider is refused: {other:?}"
    );
    let in_workspace = ask_issuer(&ticket, &desk_key, &workspace, CERTIFY).await;
    assert!(
        matches!(
            in_workspace,
            Some(Err(
                ActionCallError::NotPermitted | ActionCallError::Refused { .. }
            ))
        ),
        "a call in the person's workspace is refused to a device it does not know: {in_workspace:?}"
    );
    // What the computer becomes is what the person issued the ticket for: one that says it is a
    // server, on a ticket for a computer at hand, is refused, and the ticket is still unspent.
    let claimed =
        ask_issuer_saying(&ticket, &desk_key, SCOPE, CERTIFY, json!({"server": true})).await;
    assert!(
        matches!(claimed, Some(Err(ActionCallError::Refused { .. }))),
        "a computer does not choose to be the person's server: {claimed:?}"
    );

    // `tilo login <ticket>` on the desk: its daemon's `devices#logIn` asks the laptop.
    let desk_endpoint = endpoint(&desk_key).await;
    let keys = tilo_device_identity::IdentityPaths::under(state.path().join("desk-keys"));
    let _desk_daemon = the_daemons_key(&keys, &desk_key);
    let place = tilo_device_identity::login::Place::at(state.path().join("desk"), keys);
    let desk = Tickets::new(
        (desk_key.clone(), desk_cert),
        desk_endpoint.clone(),
        None,
        no_root(),
        None,
        None,
        place.clone(),
        ActionService::new(desk_key.clone(), Arc::new(NoActions)),
    );

    // A wrong secret is refused.
    let mut wrong = ticket.clone();
    wrong.secret = [7; 32];
    let refused = ask_device(
        &desk,
        LOG_IN,
        json!({"ticket": wrong.encode(), "agent": "Codex", "label": "Codex on desk"}),
    )
    .await
    .unwrap_err();
    assert!(refused.contains("didn't take this ticket"), "{refused}");

    let answer = ask_device(
        &desk,
        LOG_IN,
        json!({"ticket": text, "agent": "Codex", "label": "Codex on desk"}),
    )
    .await
    .unwrap_or_else(|why| panic!("the laptop certifies the desk: {why}"));
    assert_eq!(answer["workspace"], workspace);
    // The desk's certificate is filed, with the entry that says where it enters, so a daemon
    // that starts again enters before it holds a copy; nothing of the ticket is written down.
    let desk_login = desk
        .logged_in()
        .borrow()
        .clone()
        .expect("the desk's daemon starts again as the device it became");
    assert_eq!(
        desk_login.cert.device_public_key,
        desk_key.verifying_key().to_bytes()
    );
    assert_eq!(
        tilo_device_identity::login::served_cert(place.keys()),
        Some(desk_login.cert.clone()),
        "the certificate is filed"
    );
    assert!(
        tilo_device_identity::login::filed_entry(&place).is_some(),
        "the entry the login wrote is read back"
    );
    assert!(!place.dir().join("login.json").exists());
    let (spent_key, _) = enrol(&root, "another", DeviceCapabilities::member());
    let spent = ask_issuer(&ticket, &spent_key, SCOPE, CERTIFY).await;
    assert!(
        matches!(spent, Some(Err(ActionCallError::Refused { .. }))),
        "the ticket is spent: {spent:?}"
    );

    // The desk's daemon starts again as that device: its workspace service, on the desk's
    // endpoint, holds what the login enters, and its session reads through it.
    desk_endpoint.close().await;
    let desk_service = super::workspaces::ServiceWorkspaces::open_for_test(
        &state.path().join("desk-service"),
        &desk_key,
        &desk_login.cert,
        &tilo_api::daemon::enter::server_of(&desk_login)
            .await
            .unwrap(),
    )
    .await
    .expect("the desk's service opens");
    let desk_session = tilo_test_env::within(
        "the desk enters",
        tilo_api::daemon::enter::connect(&desk_key, &desk_login, Some(desk_service.lent())),
    )
    .await
    .expect("the desk enters as the person's device");
    tilo_test_env::within(
        "the desk holds what it entered",
        desk_service.hold(&desk_session),
    )
    .await;
    // The desk takes the person's own workspace in by its id at the device its ticket names,
    // without anything listing it there.
    let own = tilo_server_protocol::WorkspaceId::parse(&own).unwrap();
    assert!(
        desk_session.admitted(own).await,
        "the desk enters the person's own workspace at the server its ticket names"
    );
    let listed = tilo_test_env::within("the person's list reaches their server", async {
        loop {
            let listed = desk_session
                .person_workspaces(
                    &tilo_server_protocol::workspaces::WorkspaceLabels::new(),
                    None,
                )
                .await
                .expect("the desk reads the person's workspaces");
            if listed
                .workspaces
                .iter()
                .any(|known| known.workspace == workspace)
            {
                return listed;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await;
    assert!(
        listed
            .workspaces
            .iter()
            .any(|known| known.workspace == workspace),
        "the desk lists the person's workspace: {:?}",
        listed.workspaces
    );

    desk_session.close();
    let _ = router.shutdown().await;
    server.shutdown().await;
}

/// A computer a ticket logged in lists the person's workspaces while it holds none of them yet,
/// and enters them from the login entry alone: neither needs their list of where each is kept.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[expect(
    clippy::too_many_lines,
    reason = "one computer logging in by ticket, listing and entering, read top to bottom"
)]
async fn a_ticket_logged_in_device_lists_the_persons_workspaces_before_it_holds_one() {
    let (root, _) = tilo_user_identity::UserIdentity::generate("Ada", 1);
    let state = tempfile::tempdir().unwrap();
    let Studio {
        server,
        hosted,
        workspace,
        laptop_key,
        laptop_cert,
        login: laptop_login,
        ..
    } = studio(&root, state.path()).await;
    // The server keeps the person's own workspace too, where their list of workspaces is.
    let own =
        tilo_workspace_service::workspaces::person_workspace::found_named_by_the_fixture(&hosted)
            .await
            .expect("the person's own workspace is founded on their server");

    // `tilo device add` on the laptop serves a ticket; the desk logs in with it.
    let laptop_endpoint = endpoint(&laptop_key).await;
    let identity = tempfile::tempdir().unwrap();
    tilo_identity::provisioning::import_single_device_root(
        identity.path(),
        &root,
        "",
        tilo_identity::provisioning::IdentityStorage::Files,
    )
    .unwrap();
    let service = ActionService::new(laptop_key.clone(), Arc::new(NoActions));
    let laptop_copies = super::workspaces::ServiceWorkspaces::open_for_test(
        &state.path().join("laptop-service"),
        &laptop_key,
        &laptop_cert,
        &tilo_api::daemon::enter::server_of(&laptop_login)
            .await
            .unwrap(),
    )
    .await
    .expect("the laptop's service opens");
    let laptop = Tickets::new(
        (laptop_key.clone(), laptop_cert.clone()),
        laptop_endpoint.clone(),
        Some(Arc::new(crate::device::home::Home::new(
            laptop_copies,
            laptop_cert.clone(),
            Some(laptop_login.clone()),
        ))),
        root_in(identity.path().to_path_buf()),
        None,
        None,
        tilo_device_identity::login::Place::at(
            state.path().join("laptop"),
            tilo_device_identity::IdentityPaths::under(state.path().join("laptop-keys")),
        ),
        service.clone(),
    );
    let router = iroh::protocol::Router::builder(laptop_endpoint.clone())
        .accept(ACTIONS_ALPN, service)
        .spawn();
    let printed = ask_device(&laptop, ISSUE, json!({}))
        .await
        .expect("the laptop issues a ticket");
    let text = printed["ticket"].as_str().unwrap().to_owned();
    let (desk_key, _) = enrol(&root, "the desk", DeviceCapabilities::member());
    // The desk's own list, asked as the account alone while it holds no workspace of the
    // person's: what a plain connection reaches before it entered one, never admitted into one.
    let (desk_login, listing, _desk_daemon) =
        logged_in_computer(&text, &state.path().join("desk"), &desk_key).await;
    // The desk takes the person's own workspace in from their server as it enters. That step is
    // held here, so what the desk answers before the copy arrives is read while it has not.
    let own_id = tilo_server_protocol::WorkspaceId::parse(&own).expect("an id");
    let held_back = super::workspaces::take_in_hold::hold(own_id);
    // The desk enters at its server, which lists it as a device of the person's, and holds the
    // workspace its login names.
    let entering = {
        let (desk_key, desk_login, listing) =
            (desk_key.clone(), desk_login.clone(), listing.clone());
        tokio::spawn(async move {
            tilo_api::daemon::enter::connect(&desk_key, &desk_login, Some(listing.lent())).await
        })
    };
    // The person's list is read through their server while the copy is held back.
    let lists = || async {
        tilo_test_env::within("the person's list reaches their server", async {
            loop {
                if listed_by(&listing, &desk_key, &desk_login)
                    .await
                    .contains(&workspace)
                {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await;
    };
    lists().await;
    assert!(
        !listing
            .copies()
            .is_member(&own)
            .await
            .expect("the desk's copies answer"),
        "the list was read through the server, with no copy of the person's own workspace here"
    );
    // Let go, the desk's entry ends, the copy arrives, and the list still reads.
    drop(held_back);
    let session = tilo_test_env::within("the desk enters", entering)
        .await
        .expect("the entry runs")
        .expect("the desk enters as the person's device");
    tilo_test_env::within("the desk holds what it entered", listing.hold(&session)).await;
    assert!(
        listing
            .copies()
            .is_member(&workspace)
            .await
            .expect("the desk's copies answer"),
        "the workspace its login names is held"
    );
    let mut holds = listing.copies().holds_changed();
    tilo_test_env::within("the person's own workspace arrives", async {
        while !listing
            .copies()
            .is_member(&own)
            .await
            .expect("the desk's copies answer")
        {
            holds.changed().await.expect("the desk's copies stay open");
        }
    })
    .await;
    lists().await;
    session.close();
    listing.shutdown().await;

    // A daemon that starts again before it holds a copy of the person's own workspace enters
    // from the entry the login wrote down: nothing of the login lives in the process that
    // redeemed the ticket.
    let entered =
        tilo_device_identity::login::filed_entry(&tilo_device_identity::login::Place::at(
            state.path().join("desk/login"),
            tilo_device_identity::IdentityPaths::under(state.path().join("desk/login-keys")),
        ))
        .expect("a daemon that starts again enters from the entry the login wrote down");
    assert_eq!(entered.workspace, desk_login.workspace);
    assert_eq!(
        entered.server_address, desk_login.server_address,
        "the entry names the server the ticket did"
    );
    let entering = super::workspaces::ServiceWorkspaces::open_for_test(
        &state.path().join("desk-entering"),
        &desk_key,
        &entered.cert,
        &tilo_api::daemon::enter::server_of(&entered).await.unwrap(),
    )
    .await
    .expect("the desk's service opens");
    assert!(
        entering.copies().copies_now().is_empty(),
        "a daemon that starts again holds no copy yet"
    );
    assert!(
        listed_by(&entering, &desk_key, &entered)
            .await
            .contains(&workspace),
        "the restarted desk lists the person's workspaces before it holds one"
    );
    tilo_test_env::within(
        "the desk enters from its login",
        super::take_work::enter_from_login(&entering, &desk_key, &entered),
    )
    .await
    .expect("the desk enters from the login entry alone");
    assert!(
        entering
            .copies()
            .is_member(&workspace)
            .await
            .expect("the desk's copies answer"),
        "the desk holds the person's workspace, entered from the login entry"
    );
    entering.shutdown().await;
    let _ = router.shutdown().await;
    server.shutdown().await;
}

/// A computer a ticket joined enters its person's own workspace at the server its login names
/// before it reads their list, rather than asking for the list to learn where that workspace is:
/// the server admits a device of the person's by the certificate their root signed for it, and
/// refuses one it holds no certificate of, whichever certificate that is.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[expect(
    clippy::too_many_lines,
    reason = "one computer joined and entered, from the ticket to the list it reads, read top to bottom"
)]
async fn a_joined_computer_enters_the_persons_workspace_before_it_reads_the_list() {
    let (root, _) = tilo_user_identity::UserIdentity::generate("Ada", 1);
    let person = root.verifying_key().to_bytes();
    let state = tempfile::tempdir().unwrap();
    let Studio {
        server,
        hosted,
        workspace,
        laptop_key,
        laptop_cert,
        login: laptop_login,
        ..
    } = studio(&root, state.path()).await;
    // The person's own workspace, holding their list of workspaces, is kept at their server.
    let own =
        tilo_workspace_service::workspaces::person_workspace::found_named_by_the_fixture(&hosted)
            .await
            .expect("the person's own workspace is founded on their server");

    // The laptop keeps a copy of it there, and serves a ticket with the person's root.
    let laptop_service = super::workspaces::ServiceWorkspaces::open_for_test(
        &state.path().join("laptop-service"),
        &laptop_key,
        &laptop_cert,
        &tilo_api::daemon::enter::server_of(&laptop_login)
            .await
            .unwrap(),
    )
    .await
    .expect("the laptop's service opens");
    let laptop_home = Arc::new(crate::device::home::Home::new(
        Arc::clone(&laptop_service),
        laptop_cert.clone(),
        Some(laptop_login.clone()),
    ));
    assert!(
        laptop_home.get().await.is_some(),
        "the laptop's home names the server of its login"
    );
    assert!(
        laptop_service.copies().state(&own).await.is_some(),
        "the laptop takes the person's own workspace in"
    );
    let identity = tempfile::tempdir().unwrap();
    tilo_identity::provisioning::import_single_device_root(
        identity.path(),
        &root,
        "",
        tilo_identity::provisioning::IdentityStorage::Files,
    )
    .unwrap();
    let actions = laptop_service.copies().action_service();
    let laptop = Tickets::new(
        (laptop_key.clone(), laptop_cert.clone()),
        laptop_service.endpoint(),
        Some(Arc::clone(&laptop_home)),
        root_in(identity.path().to_path_buf()),
        None,
        Some(Arc::clone(&laptop_service)),
        tilo_device_identity::login::Place::at(
            state.path().join("laptop"),
            tilo_device_identity::IdentityPaths::under(state.path().join("laptop-keys")),
        ),
        actions.clone(),
    );
    let router = serve(&laptop_service, actions);
    let printed = ask_device(&laptop, ISSUE, json!({}))
        .await
        .expect("the laptop holding the person's root issues a ticket");
    let text = printed["ticket"].as_str().unwrap().to_owned();

    // The phone logs in with it: one of the person's devices, by the certificate their root
    // signs for its key.
    let (phone_key, phone_cert) = enrol(&root, "the phone", DeviceCapabilities::member());
    let phone_endpoint = endpoint(&phone_key).await;
    let keys = tilo_device_identity::IdentityPaths::under(state.path().join("phone-keys"));
    let _phone_daemon = the_daemons_key(&keys, &phone_key);
    let phone = Tickets::new(
        (phone_key.clone(), phone_cert),
        phone_endpoint.clone(),
        None,
        no_root(),
        None,
        None,
        tilo_device_identity::login::Place::at(state.path().join("phone"), keys),
        ActionService::new(phone_key.clone(), Arc::new(NoActions)),
    );
    ask_device(
        &phone,
        LOG_IN,
        json!({"ticket": text, "agent": "tilo", "label": "phone"}),
    )
    .await
    .expect("the laptop certifies the phone");
    let phone_login = *phone
        .logged_in()
        .borrow()
        .clone()
        .expect("the phone starts again as the device it became");
    phone_endpoint.close().await;
    let address = tilo_api::daemon::enter::server_of(&phone_login)
        .await
        .unwrap();
    let served_at = phone_login
        .server_address
        .as_ref()
        .expect("the login names its server")
        .endpoint_addr
        .clone();

    // The phone's daemon, opened from the entry its login wrote down.
    let service = super::workspaces::ServiceWorkspaces::open_for_test(
        &state.path().join("phone-service"),
        &phone_key,
        &phone_login.cert,
        &address,
    )
    .await
    .expect("the phone's service opens");
    let account = Account::at(&service, &served_at, &phone_login.workspace);
    let labels = tilo_server_protocol::workspaces::WorkspaceLabels::new();
    // Before anything entered it there, the server holds no certificate for the phone's key: it
    // asks as a stranger, and reads none of the person's list.
    let refused = account
        .listed(&person, &labels, None)
        .await
        .expect_err("a device the workspace holds no certificate of reads none of its records");
    assert_eq!(
        refused, "the caller may not invoke this action",
        "the person's own workspace refuses the phone until it is entered there"
    );
    // Neither is a computer the person's root never certified let into it: the workspace's own
    // entry refuses it, whatever key it shows.
    let other = SigningKey::from_bytes(&[0x7a; 32]);
    let (stranger_key, stranger_cert) = enrol(&other, "a stranger", DeviceCapabilities::member());
    assert!(
        hosted
            .enter(&own, (&stranger_cert, &stranger_key))
            .await
            .is_err(),
        "the person's own workspace admits no device their root did not sign for"
    );

    // The phone's home enters it into the person's own workspace at the server its login names,
    // by the certificate their root signed: their list is read from the copy that brings.
    let home = crate::device::home::Home::new(
        Arc::clone(&service),
        phone_login.cert.clone(),
        Some(phone_login.clone()),
    );
    assert_eq!(
        home.get().await.map(|device| device.workspace),
        Some(phone_login.workspace.clone()),
        "the phone's home is the server its login named"
    );
    assert!(
        service.copies().state(&own).await.is_some(),
        "the phone keeps the person's own workspace, entered from the login entry alone"
    );
    let listed = account
        .listed(&person, &labels, None)
        .await
        .expect("the person's list reads at their server once the phone is entered there");
    assert!(
        listed
            .workspaces
            .iter()
            .any(|known| known.workspace == workspace),
        "the phone lists the person's workspace: {:?}",
        listed.workspaces
    );
    // The copy the phone holds names it too: what its follower of the list keeps its workspaces
    // by, and no app of the daemon's own store is asked for it. It arrives with the copy, as
    // every record of a workspace the phone entered does.
    let held = tilo_test_env::within("the list reaches the phone's copy", async {
        loop {
            let read = tilo_workspace_service::workspaces::person_workspace::read_on::<
                tilo_user_identity::workspace_list::WorkspaceList,
            >(
                service.copies(),
                &own,
                tilo_server_protocol::workspaces::IDENTITY_LIST,
            )
            .await;
            if let Ok(held) = read
                && held
                    .listed()
                    .any(|(known, _)| known.to_string() == workspace)
            {
                return held;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await;
    assert!(
        held.listed()
            .any(|(known, _)| known.to_string() == workspace),
        "the person's list names their workspace in the phone's copy"
    );
    service.shutdown().await;
    laptop_service.shutdown().await;
    let _ = router.shutdown().await;
    server.shutdown().await;
}

/// A computer a ticket joined takes its person's own workspace in from the device that added it,
/// which keeps that workspace: the device's entry admits it there and its keys reach it, so it
/// reads what the workspace holds and takes part in its calls and shared windows.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[expect(
    clippy::too_many_lines,
    reason = "one computer joined to the device that added it, from the ticket to the keys it holds"
)]
async fn a_ticket_joined_computer_holds_the_keys_of_the_workspace_it_entered() {
    // A device hosting the person's own workspace, and their root, which adds the computer.
    let (issuer, state, issuer_key, issuer_cert, _daemon) =
        super::workspaces::ServiceWorkspaces::test_of_person().await;
    let person = issuer_cert.user_public_key;
    let own = tilo_server_protocol::servers::person_workspace_id(&person);
    let home = tilo_desktop_model::WorkspaceId::parse(&own).expect("the person's workspace id");
    issuer
        .found(home, "Home")
        .await
        .expect("Home is founded here");
    let place = tilo_device_identity::login::Place::at(
        state.path().join("issuer"),
        tilo_device_identity::IdentityPaths::under(state.path().join("issuer-keys")),
    );
    let actions = issuer.copies().action_service();
    let tickets = Tickets::new(
        (issuer_key.clone(), issuer_cert.clone()),
        issuer.endpoint(),
        None,
        root_in(state.path().to_path_buf()),
        Some(FirstWorkspace::founded(Arc::clone(&issuer), home)),
        Some(Arc::clone(&issuer)),
        place,
        actions.clone(),
    );
    let router = serve(&issuer, actions);
    let printed = ask_device(&tickets, ISSUE, json!({}))
        .await
        .expect("the device keeping the person's own workspace issues a ticket");
    let text = printed["ticket"].as_str().unwrap().to_owned();

    // A computer with no certificate of the person's logs in with it: one of their devices, in
    // their own workspace.
    let phone_key = SigningKey::from_bytes(&[0x76; 32]);
    let (_, placeholder) = enrol(
        &SigningKey::from_bytes(&[0x77; 32]),
        "the phone",
        DeviceCapabilities::member(),
    );
    let phone_endpoint = endpoint(&phone_key).await;
    let place = tilo_device_identity::login::Place::at(
        state.path().join("phone"),
        tilo_device_identity::IdentityPaths::under(state.path().join("phone-keys")),
    );
    let _phone_daemon = the_daemons_key(place.keys(), &phone_key);
    let phone = Tickets::new(
        (phone_key.clone(), placeholder),
        phone_endpoint.clone(),
        None,
        no_root(),
        None,
        None,
        place,
        ActionService::new(phone_key.clone(), Arc::new(NoActions)),
    );
    ask_device(
        &phone,
        LOG_IN,
        json!({"ticket": text, "agent": "tilo", "label": "phone"}),
    )
    .await
    .expect("the device keeping the person's own workspace certifies the phone");
    let phone_login = *phone
        .logged_in()
        .borrow()
        .clone()
        .expect("the phone starts again as the device it became");
    phone_endpoint.close().await;

    let service = super::workspaces::ServiceWorkspaces::open_for_test(
        &state.path().join("phone-service"),
        &phone_key,
        &phone_login.cert,
        &tilo_api::daemon::enter::server_of(&phone_login)
            .await
            .expect("the login names its server"),
    )
    .await
    .expect("the phone's service opens");
    // The phone's daemon takes the workspace its login named in before it answers anyone, as
    // every daemon that starts as a login's device does. A command's
    // `account/workspaces#enter` that arrives as that entry is under way waits for it, rather
    // than being told the workspace is not here for the moment before it is.
    assert!(
        !service.keeps_now(home),
        "the phone holds nothing of the person's own workspace before it enters it"
    );
    let entering = {
        let home = crate::device::home::Home::new(
            Arc::clone(&service),
            phone_login.cert.clone(),
            Some(phone_login.clone()),
        );
        let login = phone_login.clone();
        tokio::spawn(async move { crate::device::home::entered_while_running(&home, &login).await })
    };
    assert!(
        service.kept_within(home, Duration::from_secs(30)).await,
        "a call that arrives as the phone enters its person's own workspace waits for it"
    );
    tilo_test_env::within("the phone takes the workspace its login named in", entering)
        .await
        .expect("the phone's entry ends")
        .expect("the phone takes the workspace its login named in");
    let home_of_phone = crate::device::home::Home::new(
        Arc::clone(&service),
        phone_login.cert.clone(),
        Some(phone_login.clone()),
    );
    assert!(
        home_of_phone.get().await.is_some(),
        "the phone's home is the device its login names"
    );
    assert!(
        service.copies().state(&own).await.is_some(),
        "the phone holds the person's own workspace, entered from the login entry alone"
    );

    // The workspace's keys reached the phone: it reads what the workspace holds with them, its
    // device record among it, and its calls and shared windows carry on them. They are the same
    // keys the device keeping the workspace holds, at its newest epoch: a device behind them is
    // refused the workspace's calls and shared windows.
    let epoch = |service: &super::workspaces::ServiceWorkspaces| {
        service
            .keys()
            .get()
            .and_then(|keys| match keys.access(home).0 {
                key_group::KeyAccess::Ready(keys) => Some(keys.epoch()),
                _ => None,
            })
    };
    let phone_keys = tilo_test_env::within(
        "the phone holds the person's own workspace's keys at the epoch keeping it does",
        async {
            loop {
                if let (Some(held), Some(newest)) = (epoch(&service), epoch(&issuer))
                    && held == newest
                {
                    return held;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        },
    )
    .await;
    assert_eq!(
        phone_keys,
        epoch(&issuer).expect("the device keeping the workspace holds its keys"),
        "the phone holds the workspace's keys at the epoch the device keeping it does"
    );
    // And the space's member list names it, as the workspace admits a device of its person's: the
    // devices that list names are the ones its calls and shared windows carry.
    let admitted = issuer
        .copies()
        .read_now(&own, tilo_session_client::workspace_keys::admitted_devices)
        .expect("the device keeping the workspace reads it")
        .1;
    let admitted = admitted.expect("the workspace's member list reads");
    assert!(
        admitted
            .iter()
            .any(|device| device.device == phone_login.cert.device_public_key),
        "the workspace lists the phone among its devices: {admitted:?}"
    );
    service.shutdown().await;
    issuer.shutdown().await;
    let _ = router.shutdown().await;
}

/// The person's workspaces as the account's own tree lists them for `device` over `service`:
/// the tree a plain connection walks before any workspace is admitted (never into one).
async fn listed_by(
    service: &Arc<super::workspaces::ServiceWorkspaces>,
    key: &SigningKey,
    device: &tilo_device_identity::login::Device,
) -> Vec<String> {
    struct DeskHere(Arc<Account>);
    impl tilo_api::session::Here for DeskHere {
        fn workspaces(&self, _: &DeviceCert) -> Vec<tilo_api::session::Workspace> {
            Vec::new()
        }
        fn enter(
            &self,
            workspace: &str,
            _: &tilo_api::grant_key::GrantKey,
        ) -> tilo_api::session::Asked<'_, tilo_api::session::Reached> {
            let refused = format!("the desk keeps no {workspace}");
            Box::pin(async move { Err(refused) })
        }
        fn account(&self) -> tilo_api::session::FoundAccount<'_> {
            let account: Arc<dyn tilo_api::session::AccountServer> = self.0.clone();
            Box::pin(async move { Some(account) })
        }
    }
    let account = Arc::new(Account::at(
        service,
        &device.server_address.as_ref().unwrap().endpoint_addr,
        &device.workspace,
    ));
    let direct = tilo_api::direct::Direct::here(
        Arc::new(DeskHere(account)) as Arc<dyn tilo_api::session::Here>,
        key.clone(),
        device.cert.clone(),
        device.label(),
    )
    .expect("the desk's API starts");
    let tree = tilo_test_env::within("the desk asks its account alone", direct.account_tree())
        .await
        .expect("the account's own tree answers");
    let caller = tilo_actions::remote::Caller::authenticated(
        device.cert.user_public_key,
        device.cert.device_public_key,
    );
    let receipt = tilo_test_env::within(
        "the desk lists the person's workspaces",
        tree.invoke(
            &caller,
            tilo_actions::remote::InvokeRequest::plain(
                RemoteActionTarget {
                    provider: tilo_api::account::PROVIDER.to_owned(),
                    address: tilo_actions::ActionAddress::new(
                        tilo_api::account::WORKSPACES,
                        "list",
                    ),
                },
                serde_json::Map::new(),
            ),
        ),
    )
    .await
    .expect("the account's own tree answers the list")
    .expect("the account lists the person's workspaces");
    let tilo_actions::remote::ReceiptStatus::Completed { output } = receipt.status else {
        panic!("the list is answered: {:?}", receipt.status);
    };
    output
        .value
        .unwrap_or_default()
        .pointer("/workspaces")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|known| known.get("id").and_then(serde_json::Value::as_str))
        .map(str::to_owned)
        .collect()
}

/// The computer's device key `key`, kept at `keys` and taken there as its daemon takes it when
/// it starts: the device's actions this test serves are that daemon's, which alone signs and
/// files as the device, while the returned lock lives.
pub(super) fn the_daemons_key(
    keys: &tilo_device_identity::IdentityPaths,
    key: &SigningKey,
) -> tilo_device_identity::persist::DeviceKeyLock {
    tilo_device_identity::persist::adopt_device_key(keys, &key.to_bytes()).unwrap();
    tilo_device_identity::persist::take_device_key(keys).unwrap()
}

/// No root on this computer: a test whose daemon holds none.
pub(super) fn no_root() -> RootSource {
    Arc::new(|| Ok(None))
}

/// The root kept in `dir`, as a daemon reads it when a ticket is asked for.
pub(super) fn root_in(dir: std::path::PathBuf) -> RootSource {
    Arc::new(move || {
        let active = tilo_identity::store::resolve_active_identity(&dir)
            .ok_or_else(|| anyhow::anyhow!("the test's identity is gone"))?;
        Ok(Some(tilo_identity::store::load_from_path(active)?))
    })
}

/// The device actions `Tickets` answers on `workspaces`' endpoint, with the workspace service's
/// own protocols: what a daemon serves a computer that enters with a ticket.
pub(super) fn serve(
    workspaces: &super::workspaces::ServiceWorkspaces,
    actions: ActionService,
) -> iroh::protocol::Router {
    // As a daemon does: the workspaces' protocols, and the device actions once, on `actions`.
    let mut router = iroh::protocol::Router::builder(workspaces.endpoint());
    for (alpn, handler) in workspaces
        .service()
        .protocols()
        .into_iter()
        .filter(|(alpn, _)| alpn != ACTIONS_ALPN)
    {
        router = router.accept(alpn, handler);
    }
    router.accept(ACTIONS_ALPN, actions).spawn()
}

/// A daemon of the person's device with no login, hosting the workspace it founded, issues a
/// ticket; a second computer logs in with it and enters that workspace. The second computer runs on
/// an operating system Tilo does not control, as it reports logging in, so the root adds it as
/// foreign, whatever the issuer's own certificate says.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_with_the_persons_root_and_no_login_adds_a_computer_into_the_workspace_it_founded()
{
    let Issuing {
        workspace,
        issuer,
        state,
        issuer_cert,
        tickets,
        router,
    } = issuing().await;

    // A device a host placed for a record of the workspace, certified by that host,
    // asks for a ticket as nobody: it is refused, and no ticket is served.
    a_placed_device_is_refused(&tickets, &issuer_cert, &workspace).await;

    let printed = ask_device(&tickets, ISSUE, json!({}))
        .await
        .expect("a device with the person's root issues a ticket without a login");
    let text = printed["ticket"].as_str().unwrap();

    // A second computer, holding no identity of the person's, logs in with it.
    let (desk_key, desk_cert) = enrol(
        &SigningKey::from_bytes(&[0x73; 32]),
        "the desk",
        DeviceCapabilities::member(),
    );
    let desk_endpoint = endpoint(&desk_key).await;
    let desk_place = tilo_device_identity::login::Place::at(
        state.path().join("desk"),
        tilo_device_identity::IdentityPaths::under(state.path().join("desk-keys")),
    );
    let _desk_daemon = the_daemons_key(desk_place.keys(), &desk_key);
    let desk = Tickets::new(
        (desk_key.clone(), desk_cert),
        desk_endpoint.clone(),
        None,
        no_root(),
        None,
        None,
        desk_place.clone(),
        ActionService::new(desk_key.clone(), Arc::new(NoActions)),
    );
    let answer = ask_device(
        &desk,
        LOG_IN,
        json!({"ticket": text, "agent": "Codex", "label": "Codex on desk"}),
    )
    .await
    .unwrap_or_else(|why| panic!("the issuer certifies the desk: {why}"));
    assert_eq!(answer["workspace"], workspace.to_string());

    let login = desk
        .logged_in()
        .borrow()
        .clone()
        .expect("the desk's daemon starts again as the device it became");
    assert!(
        login.cert.capabilities.foreign,
        "a computer that reports no Tilo OS is added foreign"
    );
    assert_eq!(
        login.server_cert.device_public_key,
        issuer
            .service()
            .workspaces()
            .device_cert()
            .device_public_key,
        "the ticket names the certificate the issuer's session proves as the one it enters"
    );

    // The desk enters the workspace the issuer founded: a device its person's root certified is
    // that person's device, and needs no invitation.
    desk_endpoint.close().await;
    let desk_service = super::workspaces::ServiceWorkspaces::open_for_test(
        &state.path().join("desk-service"),
        &desk_key,
        &login.cert,
        &tilo_api::daemon::enter::server_of(&login).await.unwrap(),
    )
    .await
    .expect("the desk's service opens");
    let entered = tilo_test_env::within(
        "the desk enters the founded workspace",
        tilo_api::daemon::enter::connect(&desk_key, &login, Some(desk_service.lent())),
    )
    .await
    .expect("the desk enters the founded workspace");
    // The issuer let the desk in and signed where it holds the workspace: the desk's own
    // workspace service holds it by that.
    assert!(
        desk_service
            .copies()
            .state(&workspace.to_string())
            .await
            .is_some(),
        "the issuer admitted the desk to the workspace it founded"
    );
    entered.close();
    let _ = router.shutdown().await;
}

/// A device a host placed for a record of `workspace`, certified by that host's root as the
/// person's: it asks for a ticket as nobody, and is refused.
async fn a_placed_device_is_refused(
    tickets: &Tickets,
    issuer_cert: &DeviceCert,
    workspace: &tilo_desktop_model::WorkspaceId,
) {
    let placed = tilo_actions::remote::Caller::placed(
        [0x77; 32],
        issuer_cert.user_public_key,
        workspace.to_string(),
        [[0x33; 32]],
    );
    for action in [
        ISSUE,
        tilo_server_protocol::device_tickets::RENAME,
        tilo_server_protocol::device_tickets::REVOKE,
    ] {
        assert_eq!(
            asked_as(tickets, &placed, action).await,
            Err(ActionCallError::NotPermitted),
            "a placed device asks for no {action}"
        );
    }
}

/// A daemon of the person's device with no login, governing the workspace it founded, whose
/// certificate is the foreign device its person's root placed for it: its tickets, and the endpoint
/// they are asked on.
pub(super) struct Issuing {
    pub(super) workspace: tilo_desktop_model::WorkspaceId,
    pub(super) issuer: Arc<super::workspaces::ServiceWorkspaces>,
    pub(super) state: tempfile::TempDir,
    pub(super) issuer_cert: DeviceCert,
    pub(super) tickets: Tickets,
    pub(super) router: iroh::protocol::Router,
}

/// [`Issuing`], serving its tickets on its own endpoint.
pub(super) async fn issuing() -> Issuing {
    let workspace = tilo_desktop_model::WorkspaceId::new();
    let (issuer, state, issuer_key, issuer_cert, _paths) =
        super::workspaces::ServiceWorkspaces::test_hosting_person(workspace).await;
    let place = tilo_device_identity::login::Place::at(
        state.path().join("issuer"),
        tilo_device_identity::IdentityPaths::under(state.path().join("issuer-keys")),
    );
    let root = root_in(state.path().to_path_buf());
    let mut foreign = issuer_cert.clone();
    foreign.capabilities.foreign = true;
    sign_device_cert(&mut foreign, &root().unwrap().unwrap()).unwrap();
    let actions = issuer.copies().action_service();
    let tickets = Tickets::new(
        (issuer_key, foreign),
        issuer.endpoint(),
        None,
        root,
        Some(FirstWorkspace::founded(Arc::clone(&issuer), workspace)),
        Some(Arc::clone(&issuer)),
        place,
        actions.clone(),
    );
    let router = serve(&issuer, actions);
    Issuing {
        workspace,
        issuer,
        state,
        issuer_cert,
        tickets,
        router,
    }
}

/// A person's founding answers the tickets their first device asked for, issued as their own
/// act: each ticket lets a computer in, the first as well as the last, with nothing else needed
/// to approve it, which is the one way a fresh installation adds its first computers.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_founding_issues_the_first_tickets_its_person_asked_for_as_their_own_act() {
    // The person is the one this account founded here: their root is kept for this account
    // alone, where a ticket issued as their own act is signed with it. The root is sealed with
    // the computer's device key, which this process takes as the device's daemon does.
    let mut home = tilo_test_env::TestHome::new().unwrap();
    home.env()
        .set(tilo_identity::provisioning::FILE_SECRETS_ENV, "1");
    let account = rustix::process::geteuid().as_raw();
    let workspace = tilo_desktop_model::WorkspaceId::new();
    let (issuer, state, issuer_key, issuer_cert, _daemon) =
        super::workspaces::ServiceWorkspaces::test_of_account_person(account).await;
    issuer.found_with_own(workspace, "Home").await;
    let root = super::services::account_identity_dir(account).unwrap();
    let place = tilo_device_identity::login::Place::at(
        state.path().join("issuer"),
        tilo_device_identity::IdentityPaths::under(state.path().join("issuer-keys")),
    );
    let actions = issuer.copies().action_service();
    let tickets = Tickets::new(
        (issuer_key.clone(), issuer_cert.clone()),
        issuer.endpoint(),
        None,
        root_in(root),
        Some(FirstWorkspace::founded(Arc::clone(&issuer), workspace)),
        Some(Arc::clone(&issuer)),
        place,
        actions.clone(),
    );
    let router = serve(&issuer, actions);

    // The person's own services run, as they do once a founding makes them: what a founding
    // call's tickets are issued through.
    let founding = super::unclaimed::Founding::default();
    founding.serving(issuer_cert.user_public_key, Arc::new(tickets));
    // Asked for two, as a stack's first computers are: the first is spent after the second was
    // granted, so it must still be served.
    let granted = founding
        .issue(
            issuer_cert.user_public_key,
            &["device".to_owned(), "device".to_owned()],
            |_stage| {},
        )
        .await
        .expect("the founding issues the tickets its person asked for");
    assert_eq!(granted[0]["kind"], "device", "{granted}");
    assert_eq!(granted[1]["kind"], "device", "{granted}");
    assert_ne!(granted[0]["ticket"], granted[1]["ticket"], "{granted}");
    let text = granted[0]["ticket"]
        .as_str()
        .expect("the founding answers a ticket")
        .to_owned();
    let ticket = Ticket::parse(&text).expect("the founding answers a ticket");
    assert_eq!(
        ticket.issuer.endpoint,
        issuer_key.verifying_key().to_bytes(),
        "the ticket names the device that founded the person"
    );

    // A computer with no certificate logs in with it: it is one of the person's devices, in the
    // workspace this device founded.
    let (desk_key, desk_cert) = enrol(
        &SigningKey::from_bytes(&[0x74; 32]),
        "the desk",
        DeviceCapabilities::member(),
    );
    let desk_endpoint = endpoint(&desk_key).await;
    let desk_place = tilo_device_identity::login::Place::at(
        state.path().join("desk"),
        tilo_device_identity::IdentityPaths::under(state.path().join("desk-keys")),
    );
    // Its certificate is kept here, as its daemon keeps it: the one process that took the key.
    let _desk_daemon = the_daemons_key(desk_place.keys(), &desk_key);
    let desk = Tickets::new(
        (desk_key.clone(), desk_cert),
        desk_endpoint.clone(),
        None,
        no_root(),
        None,
        None,
        desk_place,
        ActionService::new(desk_key.clone(), Arc::new(NoActions)),
    );
    let answer = ask_device(
        &desk,
        LOG_IN,
        json!({"ticket": text, "agent": "Codex", "label": "Codex on desk"}),
    )
    .await
    .unwrap_or_else(|why| panic!("the ticket lets a computer in: {why}"));
    assert_eq!(answer["workspace"], workspace.to_string());
    assert!(
        desk.logged_in().borrow().is_some(),
        "the computer is one of the person's devices now"
    );

    desk_endpoint.close().await;
    let _ = router.shutdown().await;
}

/// The person's own server, holding their Servers workspace: where a role's entry is written.
struct ServersHost {
    server: crate::device::keep::server::KeptServer,
    hosted: tilo_workspace_service::workspaces::Workspaces,
    issuer_key: SigningKey,
    issuer_cert: DeviceCert,
    server_cert: DeviceCert,
    _state: tempfile::TempDir,
}

/// The person's own server, holding their Servers workspace, and one of their devices entered
/// into it: where a role's entry is written.
async fn servers_host(root: &SigningKey) -> ServersHost {
    let (server_key, server_cert) = enrol(root, "home-server", DeviceCapabilities::member());
    let (issuer_key, issuer_cert) = enrol(root, "laptop", DeviceCapabilities::primary());
    let state = tempfile::tempdir().unwrap();
    let server = crate::device::keep::server::KeptServer::start(
        test_server::on_loopback_relay(tilo_server_protocol::config::ServerConfig::default()),
        state.path().join("server"),
        crate::device::keep::server::ServerIdentity {
            user_public_key: root.verifying_key().to_bytes(),
            device_signing_key: server_key,
            device_cert: server_cert.clone(),
            revocations: RevocationList::new(),
        },
    )
    .await
    .unwrap();
    let hosted = server
        .workspaces()
        .expect("the server holds workspaces")
        .clone();
    let admin =
        tilo_workspace_service::workspaces::person_workspace::found_named_by_the_fixture(&hosted)
            .await
            .expect("the person's Servers workspace is founded");
    hosted
        .enter(&admin, (&issuer_cert, &issuer_key))
        .await
        .expect("a device of the person enters the Servers workspace");
    ServersHost {
        server,
        hosted,
        issuer_key,
        issuer_cert,
        server_cert,
        _state: state,
    }
}

/// A ticket that names a plan fills that plan's entry with the certified machine's key, as the
/// approval that took a token-enrolled machine in did: the entry becomes the machine's.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_ticket_that_names_a_plan_fills_its_plan() {
    let (root, _) = tilo_user_identity::UserIdentity::generate("Ada", 1);
    let host = servers_host(&root).await;
    let hosted = &host.hosted;
    let plan_id = "0123456789abcdef0123456789abcdef";
    let plan = json!({
        "schema": 1,
        "plan": plan_id,
        "revision": 1,
        "destination": "tilo-server",
        "name": "cupboard",
        "network": { "addressing": "dhcp", "addresses": "", "gateway": "", "dns": "" },
        "disk": { "kind": "empty", "identity": "" },
        "unlock": "tpm",
        "updates": "stable",
        "hosting": [],
        "open": [],
        "token": { "nonce": "00112233445566778899aabbccddeeff", "expires_at_ns": u64::MAX / 2 },
    })
    .to_string();
    tilo_workspace_service::workspaces::servers::apply(
        hosted,
        tilo_workspace_service::workspaces::servers::Servers::PLAN_MACHINE
            .with((plan, "cupboard".into())),
    )
    .await
    .expect("the person plans a machine in their Servers workspace");

    let (desk_key, desk_cert) = enrol(&root, "the cupboard", DeviceCapabilities::member());
    super::ticket::plan_entry(hosted, None, plan_id, &desk_cert)
        .await
        .expect("the certified machine's key is taken into its plan");
    let device = tilo_workspace_service::workspaces::servers::device_id(
        &desk_key.verifying_key().to_bytes(),
    );
    let entry = tilo_workspace_service::workspaces::servers::read(hosted)
        .await
        .expect("the person's servers read")
        .servers
        .get(&device)
        .cloned();
    let entry = entry.expect("the plan's entry is the certified machine's");
    assert_eq!(
        entry.plan.plan, plan_id,
        "the entry keeps the plan it fills"
    );
    host.server.shutdown().await;
}

/// A ticket that names a server leaves that server's entry in the person's Servers document, as
/// the server's own start would have made it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_ticket_that_names_a_server_leaves_its_entry() {
    let (root, _) = tilo_user_identity::UserIdentity::generate("Ada", 1);
    let host = servers_host(&root).await;
    let hosted = &host.hosted;

    let (desk_key, desk_cert) = enrol(&root, "home", DeviceCapabilities::primary());
    super::ticket::server_entry(hosted, (None, &desk_cert), None)
        .await
        .expect("the certified server is taken in among the person's servers");
    let device = tilo_workspace_service::workspaces::servers::device_id(
        &desk_key.verifying_key().to_bytes(),
    );
    let entry = tilo_workspace_service::workspaces::servers::read(hosted)
        .await
        .expect("the person's servers read")
        .servers
        .get(&device)
        .cloned();
    assert_eq!(
        entry.expect("the server's entry is written").label,
        "home",
        "the entry is named as its certificate names it"
    );
    host.server.shutdown().await;
}

/// A device of the person's that keeps a member copy of their own workspace is not the device
/// that holds it: the server that does lists it among their devices as its entry admits it, and
/// admits the writes it makes through the copy. What a device whose founding handed their
/// workspace to a server does, and what the server decides its later writes against.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_keeping_a_copy_lists_itself_through_the_server_that_holds_it() {
    let (root, _) = tilo_user_identity::UserIdentity::generate("Ada", 1);
    let host = servers_host(&root).await;
    let admin =
        tilo_server_protocol::servers::person_workspace_id(&root.verifying_key().to_bytes());
    let login = login_to(&host.server, &admin, (&host.issuer_cert, &host.server_cert));
    let state = tempfile::tempdir().unwrap();
    let address = tilo_api::daemon::enter::server_of(&login).await.unwrap();
    let service = super::workspaces::ServiceWorkspaces::open_for_test(
        &state.path().join("laptop"),
        &host.issuer_key,
        &host.issuer_cert,
        &address,
    )
    .await
    .expect("the device's service opens");
    let entered = tilo_test_env::within(
        "the device to enter its person's workspace",
        tilo_api::daemon::enter::connect(&host.issuer_key, &login, Some(service.lent())),
    )
    .await
    .expect("the device enters");
    tilo_test_env::within("the device to hold it", service.hold(&entered)).await;
    let person = host.issuer_cert.user_public_key;
    let listed =
        |record: tilo_workspace_service::workspaces::person_workspace::devices::Devices| {
            record
                .listed(&person)
                .iter()
                .any(|entry| entry.cert.device_public_key == host.issuer_cert.device_public_key)
        };
    assert!(
        listed(
            tilo_workspace_service::workspaces::person_workspace::devices::of(
                &host.hosted,
                &person
            )
            .await
        ),
        "the server lists the device its entry admitted"
    );

    // The device lists itself as its daemon does on each start: a member copy writes through
    // the server that holds the workspace.
    tilo_workspace_service::workspaces::person_workspace::devices::keep(
        service.copies(),
        &host.issuer_cert,
    )
    .await
    .expect("the server takes the device's own entry");
    tilo_test_env::within("the server's record to list the device", async {
        loop {
            let record = tilo_workspace_service::workspaces::person_workspace::devices::of(
                &host.hosted,
                &person,
            )
            .await;
            if listed(record) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await;
    entered.close();
    host.server.shutdown().await;
}

/// A device that starts before its copy of the person's own workspace is here lists itself once
/// the copy arrives, as a device that had one when it started lists itself then: the device is
/// settled whenever a workspace it did not hold comes to be held, not only as its daemon starts.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_that_holds_its_persons_workspace_after_it_starts_lists_itself() {
    let (root, _) = tilo_user_identity::UserIdentity::generate("Ada", 1);
    let host = servers_host(&root).await;
    let admin =
        tilo_server_protocol::servers::person_workspace_id(&root.verifying_key().to_bytes());
    let login = login_to(&host.server, &admin, (&host.issuer_cert, &host.server_cert));
    let state = tempfile::tempdir().unwrap();
    let address = tilo_api::daemon::enter::server_of(&login).await.unwrap();
    let service = Arc::new(
        super::workspaces::ServiceWorkspaces::open_for_test(
            &state.path().join("laptop"),
            &host.issuer_key,
            &host.issuer_cert,
            &address,
        )
        .await
        .expect("the device's service opens"),
    );
    // The login names their workspace, whose copy is not held here yet: what settles the device,
    // and lists it with their others, is the copy's arrival.
    let first = FirstWorkspace::open(Arc::clone(&service), Some(&admin));
    let cert = host.issuer_cert.clone();
    first.when_here(Arc::new({
        let copies = service.copies().clone();
        move || {
            let (copies, cert) = (copies.clone(), cert.clone());
            Box::pin(async move {
                tilo_workspace_service::workspaces::person_workspace::devices::keep(&copies, &cert)
                    .await?;
                Ok(true)
            })
        }
    }));
    tilo_rt::app()
        .handle()
        .spawn(super::first_workspace::settle_as_workspaces_arrive(
            Arc::clone(&first),
            service.copies().clone(),
        ));
    let entered = tilo_test_env::within(
        "the device to enter its person's workspace",
        tilo_api::daemon::enter::connect(&host.issuer_key, &login, Some(service.lent())),
    )
    .await
    .expect("the device enters");
    tilo_test_env::within("the device to hold it", service.hold(&entered)).await;
    let person = host.issuer_cert.user_public_key;
    let listed =
        |record: tilo_workspace_service::workspaces::person_workspace::devices::Devices| {
            record
                .listed(&person)
                .iter()
                .any(|entry| entry.cert.device_public_key == host.issuer_cert.device_public_key)
        };
    tilo_test_env::within("the server's record to list the device", async {
        loop {
            let record = tilo_workspace_service::workspaces::person_workspace::devices::of(
                &host.hosted,
                &person,
            )
            .await;
            if listed(record) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await;
    entered.close();
    host.server.shutdown().await;
}

/// A logged-in issuer asks its host to write the entry: `tilo device add --server` on one of the
/// person's laptops leaves the server's entry in the Servers document their server holds.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[expect(
    clippy::too_many_lines,
    reason = "a laptop issuing a server ticket, from its own entry to the server's, read top to bottom"
)]
async fn a_logged_in_issuers_server_ticket_leaves_the_entry_on_the_host() {
    use tilo_workspace_service::workspaces::servers;

    let (root, _) = tilo_user_identity::UserIdentity::generate("Ada", 1);
    let host = servers_host(&root).await;
    let admin =
        tilo_server_protocol::servers::person_workspace_id(&root.verifying_key().to_bytes());
    let login = login_to(&host.server, &admin, (&host.issuer_cert, &host.server_cert));
    let state = tempfile::tempdir().unwrap();
    let address = tilo_api::daemon::enter::server_of(&login).await.unwrap();
    let service = super::workspaces::ServiceWorkspaces::open_for_test(
        &state.path().join("laptop"),
        &host.issuer_key,
        &host.issuer_cert,
        &address,
    )
    .await
    .expect("the issuer's service opens");
    let entered = tilo_test_env::within(
        "the issuer enters its Servers workspace",
        tilo_api::daemon::enter::connect(&host.issuer_key, &login, Some(service.lent())),
    )
    .await
    .expect("the issuer enters");
    tilo_test_env::within("the issuer holds it", service.hold(&entered)).await;
    assert!(
        service.session().is_some(),
        "the issuer's session is there to ask its host through"
    );

    let identity = tempfile::tempdir().unwrap();
    tilo_identity::provisioning::import_single_device_root(
        identity.path(),
        &root,
        "",
        tilo_identity::provisioning::IdentityStorage::Files,
    )
    .unwrap();
    let place = tilo_device_identity::login::Place::at(
        state.path().join("issuer"),
        tilo_device_identity::IdentityPaths::under(state.path().join("issuer-keys")),
    );
    let actions = service.copies().action_service();
    let tickets = Tickets::new(
        (host.issuer_key.clone(), host.issuer_cert.clone()),
        service.endpoint(),
        Some(Arc::new(crate::device::home::Home::new(
            Arc::clone(&service),
            login.cert.clone(),
            Some(login.clone()),
        ))),
        root_in(identity.path().to_path_buf()),
        None,
        Some(Arc::clone(&service)),
        place,
        actions.clone(),
    );
    let router = serve(&service, actions);
    let issued = ask_device(&tickets, ISSUE, json!({"server": true}))
        .await
        .expect("a server ticket is issued from the logged-in device");
    let text = issued["ticket"].as_str().unwrap();

    let (desk_key, desk_cert) = enrol(
        &SigningKey::from_bytes(&[0x95; 32]),
        "home",
        DeviceCapabilities::primary(),
    );
    let desk_endpoint = endpoint(&desk_key).await;
    let desk_place = tilo_device_identity::login::Place::at(
        state.path().join("desk"),
        tilo_device_identity::IdentityPaths::under(state.path().join("desk-keys")),
    );
    let _desk_daemon = the_daemons_key(desk_place.keys(), &desk_key);
    let desk = Tickets::new(
        (desk_key.clone(), desk_cert),
        desk_endpoint,
        None,
        no_root(),
        None,
        None,
        desk_place,
        ActionService::new(desk_key.clone(), Arc::new(NoActions)),
    );
    ask_device(
        &desk,
        LOG_IN,
        json!({"ticket": text, "agent": "Codex", "label": "home"}),
    )
    .await
    .expect("the issuer certifies the server");

    let device = servers::device_id(&desk_key.verifying_key().to_bytes());
    let entry = tilo_test_env::within("the entry reaches the host", async {
        loop {
            let listed = servers::read(&host.hosted)
                .await
                .expect("the person's servers read");
            if let Some(entry) = listed.servers.get(&device) {
                return entry.clone();
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await;
    // Where the login reached it: the device that admits a server knows where it answers from
    // the connection the ticket came over, so the entry names that address beside its key.
    let dialled: iroh::EndpointAddr =
        serde_json::from_str(&entry.endpoint).expect("the entry names the server");
    assert_eq!(
        hex::encode(dialled.id.as_bytes()),
        hex::encode(desk_key.verifying_key().to_bytes()),
        "the entry names the server's own key: {dialled:?}"
    );
    assert!(
        dialled.ip_addrs().next().is_some(),
        "entered where the login reached it: {dialled:?}"
    );
    entered.close();
    let _ = router.shutdown().await;
    host.server.shutdown().await;
}

/// A server redeeming the person's ticket is certified by the device that served it: the answer
/// reaches the redeeming computer before anything else, and the certificate their root signed is
/// filed there. A device that keeps none of the person's root answers the ask the same way,
/// saying at once that it cannot, so no computer is left waiting for an answer that never comes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[expect(
    clippy::too_many_lines,
    reason = "one device's answer, from the root it does not hold to the server it certifies, read top to bottom"
)]
async fn a_server_redeeming_the_persons_ticket_is_certified() {
    let (root, _) = tilo_user_identity::UserIdentity::generate("Ada", 1);
    let person = root.verifying_key().to_bytes();
    let host = servers_host(&root).await;
    let admin = tilo_server_protocol::servers::person_workspace_id(&person);
    let laptop = login_to(&host.server, &admin, (&host.issuer_cert, &host.server_cert));
    let state = tempfile::tempdir().unwrap();
    let address = tilo_api::daemon::enter::server_of(&laptop).await.unwrap();
    let service = super::workspaces::ServiceWorkspaces::open_for_test(
        &state.path().join("laptop"),
        &host.issuer_key,
        &host.issuer_cert,
        &address,
    )
    .await
    .expect("the issuer's service opens");
    let entered = tilo_test_env::within(
        "the issuer enters its person's own workspace",
        tilo_api::daemon::enter::connect(&host.issuer_key, &laptop, Some(service.lent())),
    )
    .await
    .expect("the issuer enters");
    tilo_test_env::within("the issuer holds it", service.hold(&entered)).await;

    let identity = tempfile::tempdir().unwrap();
    tilo_identity::provisioning::import_single_device_root(
        identity.path(),
        &root,
        "",
        tilo_identity::provisioning::IdentityStorage::Files,
    )
    .unwrap();
    let actions = service.copies().action_service();
    // This device keeps no root: it answers that it cannot add one, rather than serving a ticket
    // the person's root would have to sign.
    let rootless = Tickets::new(
        (host.issuer_key.clone(), host.issuer_cert.clone()),
        service.endpoint(),
        None,
        no_root(),
        None,
        Some(Arc::clone(&service)),
        tilo_device_identity::login::Place::at(
            state.path().join("rootless"),
            tilo_device_identity::IdentityPaths::under(state.path().join("rootless-keys")),
        ),
        actions.clone(),
    );
    let refused = ask_device(&rootless, ISSUE, json!({"server": true}))
        .await
        .expect_err("a device that keeps no root serves no ticket");
    assert!(
        refused.contains("does not hold your identity"),
        "it says at once why it cannot, and nothing waits: {refused}"
    );

    // The same device, keeping the person's root: the ticket is served, and the server that
    // redeems it is certified by it.
    let place = tilo_device_identity::login::Place::at(
        state.path().join("issuer"),
        tilo_device_identity::IdentityPaths::under(state.path().join("issuer-keys")),
    );
    let tickets = Tickets::new(
        (host.issuer_key.clone(), host.issuer_cert.clone()),
        service.endpoint(),
        Some(Arc::new(crate::device::home::Home::new(
            Arc::clone(&service),
            host.issuer_cert.clone(),
            Some(laptop.clone()),
        ))),
        root_in(identity.path().to_path_buf()),
        None,
        Some(Arc::clone(&service)),
        place,
        actions.clone(),
    );
    let router = serve(&service, actions);
    let printed = ask_device(&tickets, ISSUE, json!({"server": true}))
        .await
        .expect("a device with the person's root issues a server ticket");
    let text = printed["ticket"].as_str().unwrap();

    let (server_key, server_cert) = enrol(
        &SigningKey::from_bytes(&[0x96; 32]),
        "home",
        DeviceCapabilities::primary(),
    );
    let server_endpoint = endpoint(&server_key).await;
    let server_place = tilo_device_identity::login::Place::at(
        state.path().join("server"),
        tilo_device_identity::IdentityPaths::under(state.path().join("server-keys")),
    );
    let _server_daemon = the_daemons_key(server_place.keys(), &server_key);
    let server = Tickets::new(
        (server_key.clone(), server_cert),
        server_endpoint,
        None,
        no_root(),
        None,
        None,
        server_place.clone(),
        ActionService::new(server_key.clone(), Arc::new(NoActions)),
    );
    ask_device(
        &server,
        LOG_IN,
        json!({"ticket": text, "agent": "tilo", "label": "home"}),
    )
    .await
    .expect("the issuing device certifies the server");
    let filed = tilo_device_identity::login::served_cert(server_place.keys())
        .expect("the certificate the person's root signed is filed");
    assert_eq!(
        filed.device_public_key,
        server_key.verifying_key().to_bytes(),
        "the certificate is the server's own key"
    );
    assert_eq!(
        filed.user_public_key, person,
        "it joins the person whose device served the ticket"
    );
    assert!(
        tilo_user_identity::verify_device_cert(&filed).is_ok(),
        "the certificate is the person's root's own"
    );
    assert!(
        !filed.capabilities.foreign,
        "a server the person issued its ticket for is theirs, whatever system it runs"
    );
    entered.close();
    let _ = router.shutdown().await;
    host.server.shutdown().await;
}

/// A computer that serves a person already takes a ticket another person's laptop issued: the
/// certificate their root signs is filed, its daemon starts again as their device, entering
/// through the server the ticket named, and takes their own workspace in. Started once more, with
/// nothing of the login written anywhere, it finds their server in that copy and serves them
/// through it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[expect(
    clippy::too_many_lines,
    reason = "one computer claimed and started again, from the ticket to the server it finds, read top to bottom"
)]
async fn a_claimed_computer_serves_its_new_person_through_their_server_after_a_restart() {
    let (root, _) = tilo_user_identity::UserIdentity::generate("Ada", 1);
    let person = root.verifying_key().to_bytes();
    let host = servers_host(&root).await;
    let admin = tilo_server_protocol::servers::person_workspace_id(&person);
    let laptop = login_to(&host.server, &admin, (&host.issuer_cert, &host.server_cert));
    let state = tempfile::tempdir().unwrap();
    let address = tilo_api::daemon::enter::server_of(&laptop).await.unwrap();
    let service = super::workspaces::ServiceWorkspaces::open_for_test(
        &state.path().join("laptop"),
        &host.issuer_key,
        &host.issuer_cert,
        &address,
    )
    .await
    .expect("the laptop's service opens");
    let entered = tilo_test_env::within(
        "the laptop enters its person's workspace",
        tilo_api::daemon::enter::connect(&host.issuer_key, &laptop, Some(service.lent())),
    )
    .await
    .expect("the laptop enters");
    tilo_test_env::within("the laptop keeps it", service.hold(&entered)).await;
    let identity = tempfile::tempdir().unwrap();
    tilo_identity::provisioning::import_single_device_root(
        identity.path(),
        &root,
        "",
        tilo_identity::provisioning::IdentityStorage::Files,
    )
    .unwrap();
    let actions = service.copies().action_service();
    let tickets = Tickets::new(
        (host.issuer_key.clone(), host.issuer_cert.clone()),
        service.endpoint(),
        Some(Arc::new(crate::device::home::Home::new(
            Arc::clone(&service),
            laptop.cert.clone(),
            Some(laptop.clone()),
        ))),
        root_in(identity.path().to_path_buf()),
        None,
        Some(Arc::clone(&service)),
        tilo_device_identity::login::Place::at(
            state.path().join("laptop-login"),
            tilo_device_identity::IdentityPaths::under(state.path().join("laptop-keys")),
        ),
        actions.clone(),
    );
    let router = serve(&service, actions);
    let issued = ask_device(&tickets, ISSUE, json!({}))
        .await
        .expect("the laptop issues a ticket");
    let text = issued["ticket"].as_str().unwrap();

    // The desk serves another person already: their certificate is filed for its key.
    let (desk_key, before) = enrol(
        &SigningKey::from_bytes(&[0x95; 32]),
        "desk",
        DeviceCapabilities::primary(),
    );
    let desk_place = tilo_device_identity::login::Place::at(
        state.path().join("desk"),
        tilo_device_identity::IdentityPaths::under(state.path().join("desk-keys")),
    );
    let _desk_daemon = the_daemons_key(desk_place.keys(), &desk_key);
    tilo_device_identity::login::file_certificate(&desk_place, &before).unwrap();
    let desk = Tickets::new(
        (desk_key.clone(), before),
        endpoint(&desk_key).await,
        None,
        no_root(),
        None,
        None,
        desk_place.clone(),
        ActionService::new(desk_key.clone(), Arc::new(NoActions)),
    );
    ask_device(
        &desk,
        LOG_IN,
        json!({"ticket": text, "agent": "Codex", "label": "Codex on desk"}),
    )
    .await
    .expect("the laptop certifies the desk");
    let became = *desk
        .logged_in()
        .borrow()
        .clone()
        .expect("the desk's daemon starts again as the device it became");
    assert_eq!(became.cert.user_public_key, person);
    assert_eq!(
        became.server_address.as_ref().map(|at| at.endpoint_addr.id),
        Some(host.server.node_addr().id),
        "the ticket names the person's server"
    );

    // Its person's part starts again as Ada's device, entering through the server the ticket
    // named, and takes her own workspace in.
    let desk_dir = state.path().join("desk-service");
    let first = super::workspaces::ServiceWorkspaces::open_for_test(
        &desk_dir,
        &desk_key,
        &became.cert,
        &tilo_api::daemon::enter::server_of(&became).await.unwrap(),
    )
    .await
    .expect("the desk's service opens");
    let home = crate::device::home::Home::new(
        Arc::clone(&first),
        became.cert.clone(),
        Some(became.clone()),
    );
    assert_eq!(
        home.get().await.as_ref(),
        Some(&became),
        "the ticket's server, at first"
    );
    let desk_entered = tilo_test_env::within(
        "the desk enters its person's workspace",
        tilo_api::daemon::enter::connect(&desk_key, &became, Some(first.lent())),
    )
    .await
    .expect("the desk enters");
    tilo_test_env::within("the desk keeps it", first.hold(&desk_entered)).await;
    tilo_test_env::within("the desk's copy names the server", async {
        loop {
            let hosts = first.copies().hosts(&admin).await.unwrap_or_default();
            if crate::device::home::server_among(&hosts, &desk_key.verifying_key().to_bytes())
                .is_some()
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    desk_entered.close();
    drop(home);
    drop(first);

    // Started again: nothing of the login is written anywhere, only the certificate.
    let written: Vec<_> = walk(state.path())
        .into_iter()
        .filter(|path| path.file_name().is_some_and(|name| name == "login.json"))
        .collect();
    assert!(written.is_empty(), "no login is kept: {written:?}");
    let cert = tilo_device_identity::login::served_cert(desk_place.keys())
        .expect("the desk's certificate");
    assert_eq!(cert, became.cert, "the desk serves as Ada's device");
    let again = super::workspaces::ServiceWorkspaces::open_for_test(
        &desk_dir,
        &desk_key,
        &cert,
        &tilo_api::daemon::enter::server_of(&became).await.unwrap(),
    )
    .await
    .expect("the desk's service opens again");
    let home = crate::device::home::Home::new(Arc::clone(&again), cert, None);
    let found = home.get().await.expect("its copy names Ada's server");
    assert_eq!(found.workspace, admin);
    assert_eq!(found.agent, "Codex", "the agent is the certificate's");
    assert_eq!(
        found.server_cert.device_public_key,
        host.server_cert.device_public_key
    );
    assert_eq!(
        found.server_address.map(|at| at.endpoint_addr.id),
        Some(host.server.node_addr().id),
        "the server the copy names is the person's"
    );
    entered.close();
    let _ = router.shutdown().await;
    host.server.shutdown().await;
}

/// Every file below `dir`.
fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(walk(&path));
        } else {
            found.push(path);
        }
    }
    found
}

/// A computer that holds its person's root logs in at a server by the server's line alone, through
/// its daemon's `devices#logIn`: the server is named among the hosts of the person's own
/// workspace, so the copy names it from then on, and what follows that copy hears it at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[expect(
    clippy::too_many_lines,
    reason = "one login at a server, from the line to the copy naming it, read top to bottom"
)]
async fn a_root_holders_login_at_a_server_names_it_among_the_persons_hosts() {
    let (root, _) = tilo_user_identity::UserIdentity::generate("Ada", 1);
    let (server_key, server_cert) = enrol(&root, "home-server", DeviceCapabilities::member());
    let (laptop_key, laptop_cert) = enrol(&root, "laptop", DeviceCapabilities::primary());
    let state = tempfile::tempdir().unwrap();
    let server = crate::device::keep::server::KeptServer::start(
        test_server::on_loopback_relay(tilo_server_protocol::config::ServerConfig::loopback()),
        state.path().join("server"),
        crate::device::keep::server::ServerIdentity {
            user_public_key: root.verifying_key().to_bytes(),
            device_signing_key: server_key,
            device_cert: server_cert.clone(),
            revocations: RevocationList::new(),
        },
    )
    .await
    .unwrap();
    let hosted = server
        .workspaces()
        .expect("the server holds workspaces")
        .clone();
    let workspace = hosted.create("Studio").await.unwrap().workspace;
    hosted
        .enter(&workspace, (&laptop_cert, &laptop_key))
        .await
        .expect("a device of the person enters the workspace");

    // The laptop keeps the person's own workspace, as a computer holding their root does.
    let shape = login_to(&server, &workspace, (&laptop_cert, &server_cert));
    let service = super::workspaces::ServiceWorkspaces::open_for_test(
        &state.path().join("laptop"),
        &laptop_key,
        &laptop_cert,
        &tilo_api::daemon::enter::server_of(&shape).await.unwrap(),
    )
    .await
    .expect("the laptop's service opens");
    let person = tilo_workspace_service::workspaces::person_workspace::found_named_by_the_fixture(
        service.copies(),
    )
    .await
    .expect("the laptop's own workspace");
    let identity = tempfile::tempdir().unwrap();
    tilo_identity::provisioning::import_single_device_root(
        identity.path(),
        &root,
        "",
        tilo_identity::provisioning::IdentityStorage::Files,
    )
    .unwrap();
    let actions = service.copies().action_service();
    let tickets = Tickets::new(
        (laptop_key.clone(), laptop_cert.clone()),
        service.endpoint(),
        None,
        root_in(identity.path().to_path_buf()),
        None,
        Some(Arc::clone(&service)),
        tilo_device_identity::login::Place::at(
            state.path().join("laptop-login"),
            tilo_device_identity::IdentityPaths::under(state.path().join("laptop-keys")),
        ),
        actions.clone(),
    );
    let router = serve(&service, actions);
    // What follows the copy: nothing names a server yet.
    let home = Arc::new(crate::device::home::Home::new(
        Arc::clone(&service),
        laptop_cert.clone(),
        None,
    ));
    assert!(home.get().await.is_none(), "no server is named yet");
    let heard = tokio::spawn({
        let home = Arc::clone(&home);
        async move { home.moved().await }
    });

    let line = serde_json::to_string(&tilo_server_protocol::web::PageHost {
        server_cert: server_cert.clone(),
        address: Some(tilo_server_protocol::web::PageHostAddress {
            endpoint_addr: server.node_addr(),
            relay_url: None,
            web: None,
        }),
        origin: None,
    })
    .unwrap();
    let answer = ask_device(&tickets, LOG_IN, json!({ "server": line }))
        .await
        .unwrap_or_else(|why| panic!("the root's own device logs in at the server: {why}"));
    assert_eq!(answer["workspace"], workspace);
    let became = tickets
        .logged_in()
        .borrow()
        .clone()
        .expect("the person's part starts again through the server");
    assert_eq!(
        became.server_cert.device_public_key,
        server_cert.device_public_key
    );

    // The copy names the server at once, and whoever follows it hears so.
    let moved = tilo_test_env::within("the copy's change is heard", heard)
        .await
        .unwrap();
    assert_eq!(
        moved.server_cert.device_public_key, server_cert.device_public_key,
        "the server the copy names now is the one logged in at"
    );
    assert_eq!(moved.workspace, person);
    let started_again = crate::device::home::Home::new(Arc::clone(&service), laptop_cert, None);
    assert_eq!(
        started_again
            .get()
            .await
            .and_then(|device| device.server_address)
            .map(|address| address.endpoint_addr.id),
        Some(server.node_addr().id),
        "a later start enters through it, with nothing but the copy"
    );
    let _ = router.shutdown().await;
    server.shutdown().await;
}

/// The device's `action`, asked as its caller with `argument`.
fn a_device_request(
    action: &str,
    argument: &serde_json::Map<String, Value>,
    invocation: InvocationId,
) -> InvokeRequest {
    InvokeRequest {
        asks: false,
        on_behalf_of: None,
        invocation,
        target: RemoteActionTarget {
            provider: PROVIDER.to_owned(),
            address: tilo_actions::ActionAddress::new(RESOURCE, action),
        },
        argument: InvokeArgument::Json(argument.clone()),
        context: None,
        confirmation: None,
        revision: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    }
}

/// One of the device's actions that answers a secret: handed to the person once, in the answer to
/// their call, and kept nowhere — neither in the provider's own cache nor in the dispatch's record
/// of the invocation, which keeps nothing of what it was asked with either.
async fn a_secret_handed_once(
    action: &str,
    args: &Value,
    field: &str,
    tickets: &Tickets,
    invocations: &Arc<tilo_invocations::Invocations>,
    person: &tilo_actions::remote::Caller,
    someone_else: &tilo_actions::remote::Caller,
) {
    use tilo_actions::remote::ReceiptStatus;

    let page = super::ticket::catalogue(&tilo_actions::remote::CatalogueQuery::default());
    let listed = page
        .rows
        .iter()
        .filter_map(|row| row.action.as_ref())
        .find(|listed| listed.address.action == action)
        .expect("the action is listed");
    assert!(
        listed.contract.answers_a_secret(),
        "{action} says its answer is a secret"
    );

    let Value::Object(argument) = args else {
        panic!("the arguments are an object");
    };
    let request = |invocation| a_device_request(action, argument, invocation);
    let refused = super::services::device_action(
        (invocations, None),
        tickets,
        someone_else,
        someone_else,
        request(InvocationId::new()),
        "workspace",
    )
    .await
    .expect("the action is answered");
    assert!(
        refused.is_err(),
        "another person is handed {action}: {refused:?}"
    );
    let invocation = InvocationId::new();
    let receipt = super::services::device_action(
        (invocations, None),
        tickets,
        person,
        person,
        request(invocation),
        "workspace",
    )
    .await
    .expect("the action is answered")
    .expect("the action runs");
    let ReceiptStatus::Completed { output } = receipt.status else {
        panic!("{action} was not answered at once: {:?}", receipt.status);
    };
    let secret = output.value.unwrap()[field]
        .as_str()
        .expect("the answer carries the secret")
        .to_owned();
    assert!(secret.len() > 32, "{action} answered {secret}");

    let cached = tickets.observe(&invocation).expect("the call is known");
    let cached = format!("{:?}", cached.update);
    assert!(cached.contains("given"), "{cached}");
    assert!(!cached.contains(&secret), "{action} cached its answer");
    // The answer is cached as it completes; the dispatch's own record of the call follows.
    let answered =
        tilo_test_env::wait_for("the call's answer reaches the device's invocations", || {
            invocations
                .observe(person, &invocation)
                .map(|state| state.update)
        });
    assert_eq!(
        answered,
        InvocationUpdate::Succeeded {
            invocation,
            output: tilo_actions::ActionOutput {
                value: Some(json!({ "given": true })),
                resources: Vec::new(),
            },
        },
        "{action}'s record says it was given"
    );
    let recorded = invocations
        .get(person, &invocation)
        .expect("the dispatch recorded the call");
    let recorded = format!("{:?} {:?}", recorded.request, recorded.state);
    assert!(!recorded.contains(&secret), "{action} recorded its answer");
    assert!(
        !recorded.contains("a passphrase of some length"),
        "{action} recorded what sealed it"
    );
}

/// The person's recovery words and a backup of their root are handed to them once, in the answer
/// to their call: what the daemon keeps of each call says only that it was given, so following
/// the call afterwards finds no secret, and both actions say so on their surface.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recovery_words_and_a_backup_are_handed_over_and_kept_nowhere() {
    let profile = tempfile::tempdir().unwrap();
    let mut env = tilo_test_env::ScopedEnv::new();
    env.set("XDG_CONFIG_HOME", profile.path())
        .set(tilo_identity::store::FILE_SECRETS_ENV, "1");
    // The person whose root this daemon keeps, as founding left it: the root is sealed with this
    // computer's own device key, where the daemon keeps it.
    let identity_dir = crate::device::services::this_accounts_root_dir().unwrap();
    let _daemon = tilo_identity::provisioning::device_key_taken_as_daemon(
        &tilo_identity::provisioning::collaboration_identity_paths(),
    )
    .unwrap();
    let ada = tilo_identity::provisioning::create_person(
        &identity_dir,
        &tilo_identity::provisioning::collaboration_identity_paths(),
        "Ada",
        "",
        tilo_identity::provisioning::IdentityStorage::Files,
    )
    .unwrap();

    let workspace = tilo_desktop_model::WorkspaceId::new();
    let (issuer, state, key, cert, _paths) =
        super::workspaces::ServiceWorkspaces::test_hosting_person(workspace).await;
    let place = tilo_device_identity::login::Place::at(
        state.path().join("issuer"),
        tilo_device_identity::IdentityPaths::under(state.path().join("issuer-keys")),
    );
    let tickets = Tickets::new(
        (key, cert),
        issuer.endpoint(),
        None,
        root_in(state.path().to_path_buf()),
        None,
        Some(Arc::clone(&issuer)),
        place,
        issuer.copies().action_service(),
    );

    // The device's one dispatch: its record of each invocation, and the person who asks: Ada,
    // whose root this computer keeps and whose call runs with it. Anyone else is answered no
    // secret of hers.
    let invocations = Arc::new(tilo_invocations::Invocations::default());
    let person = tilo_actions::remote::Caller::authenticated(ada, [8; 32]);
    let someone_else = tilo_actions::remote::Caller::authenticated([7; 32], [8; 32]);
    for (action, args, field) in [
        (
            tilo_device_identity::login::RECOVERY_WORDS,
            json!({}),
            "words",
        ),
        (
            tilo_device_identity::login::BACKUP,
            json!({"passphrase": "a passphrase of some length"}),
            "backup",
        ),
    ] {
        a_secret_handed_once(
            action,
            &args,
            field,
            &tickets,
            &invocations,
            &person,
            &someone_else,
        )
        .await;
    }
    drop(env);
}

/// The person's root as this account keeps it, and the two devices the revoke test runs with:
/// one computer that does not keep it and asks, and one that does and runs the call.
struct RevokeAtRoot {
    issuer: Arc<super::workspaces::ServiceWorkspaces>,
    /// The service's directory, which the devices' places are kept in.
    _state: tempfile::TempDir,
    cert: DeviceCert,
    workspace: tilo_desktop_model::WorkspaceId,
    /// The device that does not keep the root, its one dispatch, and the call it asked.
    rootless_key: [u8; 32],
    rootless: Tickets,
    rootless_store: Arc<tilo_remote_actions::asked::AskedStore>,
    rootless_invocations: Arc<tilo_invocations::Invocations>,
    rootless_asked: Arc<super::asked::DeviceAsked>,
    person: tilo_actions::remote::Caller,
    invocation: InvocationId,
    revoke: InvokeRequest,
    /// The device that keeps the root, and its one dispatch.
    holder: Tickets,
    holder_store: Arc<tilo_remote_actions::asked::AskedStore>,
    holder_asked: Arc<super::asked::DeviceAsked>,
    /// The call's record as the workspace keeps it, and as the device that keeps the root
    /// reads it.
    kept: Option<tilo_actions::remote::asked::KeptAsk>,
    holder_at: Option<tilo_actions::remote::asked::RecordRef>,
}

impl RevokeAtRoot {
    /// The revoke of a key that is no device, as the person makes it from the device without
    /// their root.
    fn a_revoke_request(invocation: InvocationId) -> InvokeRequest {
        let revoked = hex::encode([9; 32]);
        InvokeRequest {
            asks: false,
            on_behalf_of: None,
            invocation,
            target: RemoteActionTarget {
                provider: PROVIDER.to_owned(),
                address: tilo_actions::ActionAddress::new(
                    RESOURCE,
                    tilo_device_identity::login::REVOKE,
                ),
            },
            argument: InvokeArgument::Json(json!({"device": revoked}).as_object().unwrap().clone()),
            context: None,
            confirmation: None,
            revision: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        }
    }

    /// Each device's one dispatch, keeping what waits in the person's workspace.
    fn device(
        copies: &tilo_workspace_service::workspaces::Workspaces,
        key: [u8; 32],
    ) -> (
        Arc<tilo_remote_actions::asked::AskedStore>,
        Arc<tilo_invocations::Invocations>,
        Arc<super::asked::DeviceAsked>,
    ) {
        use tilo_actions::remote::asked::AskedKeeping;
        use tilo_remote_actions::asked::AskedStore;

        let keeping: Arc<dyn AskedKeeping> = copies.asked_keeping();
        let store = AskedStore::opened(None, Some(keeping), Vec::new()).unwrap();
        store.asks_on(&key);
        let invocations: Arc<tilo_invocations::Invocations> = Arc::default();
        let asked = super::asked::DeviceAsked::new(
            Arc::clone(&store),
            Arc::clone(&invocations),
            Box::new(|_| Err("nothing waits here to be sent again".to_owned())),
        );
        (store, invocations, asked)
    }

    /// The person this account founded here, whose root is kept for this account alone, and both
    /// devices, each with the one dispatch that keeps what waits in the person's workspace.
    async fn new(
        issuer: Arc<super::workspaces::ServiceWorkspaces>,
        state: tempfile::TempDir,
        key: &SigningKey,
        cert: DeviceCert,
        account_dir: std::path::PathBuf,
        workspace: tilo_desktop_model::WorkspaceId,
    ) -> Self {
        let copies = issuer.copies();
        // The person's own workspace, where a call that only their root signs waits for a device
        // that keeps it.
        tilo_workspace_service::workspaces::person_workspace::found_named_by_the_fixture(copies)
            .await
            .expect("the person's own workspace is founded here");
        let tickets = |root: RootSource, at: &str, cert: &DeviceCert| {
            Tickets::new(
                (key.clone(), cert.clone()),
                issuer.endpoint(),
                None,
                root,
                None,
                Some(Arc::clone(&issuer)),
                tilo_device_identity::login::Place::at(
                    state.path().join(at),
                    tilo_device_identity::IdentityPaths::under(
                        state.path().join(format!("{at}-keys")),
                    ),
                ),
                copies.action_service(),
            )
        };
        let rootless_key = [8; 32];
        // Another device of the person's, which their devices record does not mark.
        let rootless_cert = DeviceCert {
            device_public_key: rootless_key,
            ..cert.clone()
        };
        let rootless = tickets(no_root(), "rootless", &rootless_cert);
        let (rootless_store, rootless_invocations, rootless_asked) =
            Self::device(copies, rootless_key);
        let follows = Arc::downgrade(&rootless_asked);
        copies.follow_asked_at_root(move |asks| {
            if let Some(asked) = follows.upgrade() {
                asked.kept_changed(asks);
            }
        });
        let holder = tickets(root_in(account_dir.clone()), "holder", &cert);
        let (holder_store, _, holder_asked) = Self::device(copies, cert.device_public_key);
        // The person, on the device without their root, revokes a key.
        let person =
            tilo_actions::remote::Caller::authenticated(cert.user_public_key, rootless_key);
        let invocation = InvocationId::new();
        let revoke = Self::a_revoke_request(invocation);
        Self {
            issuer,
            _state: state,
            cert,
            workspace,
            rootless_key,
            rootless,
            rootless_store,
            rootless_invocations,
            rootless_asked,
            person,
            invocation,
            revoke,
            holder,
            holder_store,
            holder_asked,
            kept: None,
            holder_at: None,
        }
    }

    /// The call is kept as its asked record in the person's own workspace, under way there, and
    /// nothing asks the root for it: a device without it does not run what only it signs.
    async fn the_call_waits_for_the_root(&mut self) {
        use tilo_actions::remote::ActionProvider as _;
        use tilo_actions::remote::asked::{Offer, Resolve};

        let receipt = super::services::device_action(
            (&self.rootless_invocations, Some(&self.rootless_asked)),
            &self.rootless,
            &self.person,
            &self.person,
            self.revoke.clone(),
            &self.workspace.to_string(),
        )
        .await
        .expect("the call is taken")
        .expect("the call is admitted");
        assert!(
            !matches!(
                receipt.status,
                tilo_actions::remote::ReceiptStatus::Completed { .. }
            ),
            "nothing runs on a device without the root: {:?}",
            receipt.status
        );
        let at = self
            .rootless_store
            .record(&self.invocation.0.to_string())
            .expect("the call is kept as its asked record");
        // The record is written to the workspace by a task of its own, after the call is
        // answered.
        let copies = self.issuer.copies();
        let deadline = tilo_test_env::hang_deadline();
        let mut kept = copies.asked_kept().await;
        while !kept.iter().any(|ask| ask.at == at) && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
            kept = copies.asked_kept().await;
        }
        let ask = kept
            .iter()
            .find(|ask| ask.at == at)
            .expect("the record is in the person's workspace");
        assert!(
            ask.dispatch == tilo_actions::remote::asked::AT_ROOT
                && ask.taken.is_none()
                && ask.outcome.is_none()
        );
        assert!(
            self.rootless_asked
                .store()
                .asked_of(&self.cert.user_public_key)
                .is_empty(),
            "a device without the root asks nothing of it"
        );
        let refused = self
            .rootless_store
            .resolve(
                &at,
                &self.person,
                &Resolve {
                    resolution: Offer::Approve,
                    ..Resolve::default()
                },
            )
            .await
            .expect("the answer is decided at once");
        assert!(
            refused.is_err(),
            "a device without the root does not run what only it signs"
        );
        assert!(
            self.rootless_asked
                .observe(&self.person, &self.invocation)
                .is_some_and(|state| !state.update.is_terminal()),
            "the call waits under way"
        );
        self.kept = Some(ask.clone());
    }

    /// A device that keeps the root comes online and takes the record up: the person's own
    /// workspace is founded, and it asks the person there once.
    async fn the_root_holder_comes_online(&mut self) {
        // The person's own workspace keeps their devices record, founded at the id their key
        // names by the computer that made their root, as it does now.
        self.issuer
            .found(
                super::first_workspace::own_workspace(&self.cert.user_public_key),
                super::first_workspace::FOUNDED_NAME,
            )
            .await
            .expect("the person's workspace is founded");
        self.holder_asked
            .serve_at_root(&self.issuer, self.holder.clone());
        let (taken, took) = tokio::sync::oneshot::channel();
        let taken = std::sync::Mutex::new(Some(taken));
        let follows = Arc::downgrade(&self.holder_asked);
        let invocation = self.invocation;
        self.issuer.copies().follow_asked_at_root(move |asks| {
            let here = asks.iter().any(|ask| ask.request.invocation == invocation);
            if let Some(asked) = follows.upgrade() {
                asked.kept_changed(asks);
            }
            if here && let Some(taken) = taken.lock().unwrap().take() {
                let _ = taken.send(());
            }
        });
        tokio::time::timeout(Duration::from_secs(30), took)
            .await
            .expect("the device that keeps the root reads the record")
            .unwrap();
        let at = self
            .holder_store
            .record(&self.invocation.0.to_string())
            .expect("the record waits for the person there");
        assert_eq!(
            self.holder_asked
                .store()
                .asked_of(&self.cert.user_public_key)
                .len(),
            1,
            "the person is asked there"
        );
        // The record says it reached the device that keeps the root, so the device that asked
        // tells a waiting call from one nobody took up: that is the record as it then stands.
        let copies = self.issuer.copies();
        assert!(
            copies
                .reached_at_root(
                    &self.workspace.to_string(),
                    self.invocation,
                    Duration::from_secs(30)
                )
                .await,
            "the record says the device that keeps the root took it up"
        );
        self.kept = copies
            .asked_kept()
            .await
            .into_iter()
            .find(|kept| Some(&kept.at) == self.kept.as_ref().map(|kept| &kept.at));
        self.holder_at = Some(at);
    }

    /// The device that asked starts again and sends the call again under its id: it follows the
    /// record the workspace keeps, which stays as it was, and the person is still asked once.
    /// They answer once, there, and the device that asked shows how the call ended where it ran.
    async fn the_answer_runs_under_the_root(&self) {
        use tilo_actions::remote::ActionProvider as _;
        use tilo_actions::remote::asked::{Offer, Resolve};

        let copies = self.issuer.copies();
        let at = self
            .holder_at
            .clone()
            .expect("the device that keeps the root took the record up");
        let (_, invocations, restarted) = Self::device(copies, self.rootless_key);
        let again = super::services::device_action(
            (&invocations, Some(&restarted)),
            &self.rootless,
            &self.person,
            &self.person,
            self.revoke.clone(),
            &self.workspace.to_string(),
        )
        .await
        .expect("the call is followed")
        .expect("the call is admitted again");
        assert!(!matches!(
            again.status,
            tilo_actions::remote::ReceiptStatus::Completed { .. }
        ));
        let kept_again = copies.asked_kept().await;
        assert_eq!(
            kept_again.iter().find(|again| again.at == at),
            self.kept.as_ref(),
            "the record is not written again"
        );
        assert_eq!(
            self.holder_asked
                .store()
                .asked_of(&self.cert.user_public_key)
                .len(),
            1
        );

        // The person answers once, there.
        let answering = tilo_actions::remote::Caller::authenticated(
            self.cert.user_public_key,
            self.cert.device_public_key,
        );
        self.holder_store
            .resolve(
                &at,
                &answering,
                &Resolve {
                    resolution: Offer::Approve,
                    ..Resolve::default()
                },
            )
            .await
            .expect("the answer is decided at once")
            .expect("the person's answer is taken at a device that keeps the root");

        // The device that asked shows how the call ended where it ran.
        let started = Instant::now();
        let ended = loop {
            let state = self
                .rootless_asked
                .observe(&self.person, &self.invocation)
                .expect("the device that asked follows its call");
            if state.update.is_terminal() {
                break state.update;
            }
            let change = self
                .rootless_asked
                .next_change(&self.person, &self.invocation)
                .expect("the call is followed while it waits");
            assert!(
                tokio::time::timeout(
                    Duration::from_secs(30).saturating_sub(started.elapsed()),
                    change,
                )
                .await
                .is_ok(),
                "the call ends on the device that asked"
            );
        };
        let InvocationUpdate::Failed { error, .. } = &ended else {
            panic!("the revoke of a key that is no device ends failed: {ended:?}");
        };
        assert!(
            error.message.contains("no device of yours"),
            "it ran under the root, which found no such device: {}",
            error.message
        );
        assert!(
            self.rootless_store
                .record(&self.invocation.0.to_string())
                .is_none(),
            "the device that asked forgets the record once it shows how it ended"
        );
    }
}

/// A device the person's devices record does not mark as keeping their root is asked to revoke a
/// device: its cap keeps the call as its asked record in the workspace, under way there, and asks
/// nothing. A device the record marks comes online, takes the record up, the person answers it
/// there once, and it runs under that root; the device that asked shows how it ended, and the
/// record is gone from the workspace.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_revoke_on_a_device_without_the_root_is_answered_and_run_at_one_that_keeps_it() {
    // The person is the one this account founded here: their root is kept for this account
    // alone, where only a call arriving as it signs with it.
    let mut home = tilo_test_env::TestHome::new().unwrap();
    home.env()
        .set(tilo_identity::provisioning::FILE_SECRETS_ENV, "1");
    let account = rustix::process::geteuid().as_raw();
    let workspace = tilo_desktop_model::WorkspaceId::new();
    let (issuer, state, key, cert, _paths) =
        super::workspaces::ServiceWorkspaces::test_of_account_person(account).await;
    issuer.found_with_own(workspace, "Home").await;
    let account_dir = super::services::account_identity_dir(account).unwrap();
    // The device without the root is another computer, whose identity store keeps no root of
    // theirs: this one's store, until the device that keeps it comes online.
    let keeping_store = home.config().to_owned();
    let rootless_store_dir = home.root().join("rootless-config");
    std::fs::create_dir_all(&rootless_store_dir).unwrap();
    home.env().set("XDG_CONFIG_HOME", &rootless_store_dir);
    let mut revoke = RevokeAtRoot::new(issuer, state, &key, cert, account_dir, workspace).await;
    revoke.the_call_waits_for_the_root().await;
    // A device that keeps the root comes online, in the identity store this computer keeps.
    home.env().set("XDG_CONFIG_HOME", &keeping_store);
    revoke.the_root_holder_comes_online().await;
    revoke.the_answer_runs_under_the_root().await;
}

const FIRST_APP_TEST: &str = "device::ticket_tests::the_first_app_launched_in_the_persons_workspace_lists_the_device_and_founds_nothing";
/// The socket the helper process of [`FIRST_APP_TEST`] connects to as an app.
const FIRST_APP_SOCKET: &str = "TILO_FIRST_APP_SOCKET";

/// In the helper process [`the_first_app_launched_in_the_persons_workspace_lists_the_device_and_founds_nothing`]
/// starts: connect to the daemon as an app, and stay until told to go. Answers whether this
/// process is that helper.
fn connect_as_the_launched_app() -> bool {
    use std::io::Read as _;

    let Some(socket) = std::env::var_os(FIRST_APP_SOCKET) else {
        return false;
    };
    let _connection = std::os::unix::net::UnixStream::connect(socket).unwrap();
    let _ = std::io::stdin().read(&mut [0]);
    true
}

/// The app's service connection, from a process of its own that runs the test as the app: the
/// connection it makes, and the process to stop at the end.
fn the_launched_app(
    socket: &std::path::Path,
) -> (std::os::unix::net::UnixStream, std::process::Child) {
    let listener = std::os::unix::net::UnixListener::bind(socket).unwrap();
    let app = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", FIRST_APP_TEST, "--nocapture"])
        .env(FIRST_APP_SOCKET, socket)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn_locked()
        .unwrap();
    let (daemon, _) = listener.accept().unwrap();
    (daemon, app)
}

/// Whether the person's devices record, as the daemon reads it, has this device certified: the
/// record itself, not the trust that reads it, since the daemon answers for its own device by
/// its certificate whether or not the record has reached it.
fn the_device_is_listed(
    workspaces: &Arc<super::workspaces::ServiceWorkspaces>,
    device: [u8; 32],
) -> bool {
    let workspaces = Arc::clone(workspaces);
    std::thread::spawn(move || workspaces.copies().blocked_keys().certified(&device))
        .join()
        .unwrap()
}

/// On a computer with no login, the first app this daemon launched in the person's own workspace
/// lists the device in their devices when its service connection names it, before the app signs
/// anything. A process the daemon did not launch, and an app it launched in another workspace,
/// list nothing; and on a computer holding the person's root without their workspace, the app
/// founds none: only the device that made the root founds it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[expect(
    clippy::too_many_lines,
    reason = "one launch read top to bottom: the workspace not here, the launches that list nothing, the one that lists the device"
)]
async fn the_first_app_launched_in_the_persons_workspace_lists_the_device_and_founds_nothing() {
    use tilo_actions::remote::asked::AskedKeeping;
    use tilo_identity::sources::PersonResourceTypes as _;
    use tilo_remote_actions::asked::AskedStore;

    const APP: &str = "dev.tilo.first";
    // Helper role: a process of its own that connects as an app, and stays until told to go.
    if connect_as_the_launched_app() {
        return;
    }
    let (workspaces, state, key, cert, _paths) =
        super::workspaces::ServiceWorkspaces::test_of_person().await;
    let copies = workspaces.copies().clone();
    let apps = Arc::new(crate::apps::Apps::new(
        None,
        state.path(),
        crate::daemon::Sockets::in_dir(state.path()),
        std::path::PathBuf::new(),
        Vec::new(),
    ));
    let own = super::first_workspace::own_workspace(&cert.user_public_key);
    let elsewhere = tilo_desktop_model::WorkspaceId::new();
    // The app's service connection, from a process of its own.
    let socket = state.path().join("identity.sock");
    let (daemon, mut app) = the_launched_app(&socket);
    let listed = || the_device_is_listed(&workspaces, cert.device_public_key);

    // The person's root is here and their workspace is not: the app the daemon launched in it
    // founds nothing.
    let unheld = super::services::AttachedSurfaces {
        apps: Arc::clone(&apps),
        first: FirstWorkspace::open(Arc::clone(&workspaces), None),
        dev: false,
    };
    apps.record_started(app.id(), APP, &own.to_string());
    let launched = daemon.try_clone().unwrap();
    tokio::task::spawn_blocking(move || unheld.connected(APP, &own, &launched))
        .await
        .unwrap();
    assert!(
        !workspaces.keeps_now(own),
        "an app launched in the person's workspace founds none"
    );
    apps.forget_started(app.id());

    // The workspace as the computer that made the root founded it, held at the daemon's start.
    workspaces
        .found(own, super::first_workspace::FOUNDED_NAME)
        .await
        .unwrap();
    let first = FirstWorkspace::open(Arc::clone(&workspaces), None);
    assert_eq!(first.get(), Some(own.to_string().as_str()));
    // What the daemon's start has its person's workspace held with, once it is here.
    let tickets = Arc::new(Tickets::new(
        (key.clone(), cert.clone()),
        workspaces.endpoint(),
        None,
        no_root(),
        None,
        Some(Arc::clone(&workspaces)),
        tilo_device_identity::login::Place::at(
            state.path().join("login"),
            tilo_device_identity::IdentityPaths::under(state.path().join("login-keys")),
        ),
        copies.action_service(),
    ));
    let keeping: Arc<dyn AskedKeeping> = copies.asked_keeping();
    let invocations: Arc<tilo_invocations::Invocations> = Arc::default();
    let asked = super::asked::DeviceAsked::new(
        AskedStore::opened(None, Some(keeping), Vec::new()).unwrap(),
        invocations,
        Box::new(|_| Err("nothing waits here to be sent again".to_owned())),
    );
    first.when_here(super::host_runs::settling(
        &first,
        &workspaces,
        &asked,
        &tickets,
        &cert,
    ));
    let surfaces = super::services::AttachedSurfaces {
        apps: Arc::clone(&apps),
        first: Arc::clone(&first),
        dev: false,
    };

    // A process no launch here started names the person's workspace: nothing is listed.
    surfaces.connected(APP, &own, &daemon);
    assert!(
        !listed(),
        "a process the daemon did not launch lists nothing"
    );

    // A connection the daemon made itself for no launch (an agent run, an internal client) names
    // the person's workspace: nothing is listed.
    let (_internal, made_here) = std::os::unix::net::UnixStream::pair().unwrap();
    surfaces.connected(APP, &own, &made_here);
    assert!(
        !listed(),
        "a connection the daemon made for no launch lists nothing"
    );

    // An app the daemon launched in another workspace names it: nothing is listed either.
    apps.record_started(app.id(), APP, &elsewhere.to_string());
    surfaces.connected(APP, &elsewhere, &daemon);
    assert!(!listed(), "an app launched elsewhere lists nothing");
    apps.forget_started(app.id());

    // The app the daemon launched in the person's own workspace has this device listed in their
    // devices before the app signs anything.
    apps.record_started(app.id(), APP, &own.to_string());
    let settling = tokio::task::spawn_blocking(move || surfaces.connected(APP, &own, &daemon));
    settling.await.unwrap();
    let record = tilo_workspace_service::workspaces::person_workspace::devices::of(
        &copies,
        &cert.user_public_key,
    )
    .await;
    let kept: Vec<String> = record
        .listed(&cert.user_public_key)
        .iter()
        .map(|listed| hex::encode(listed.cert.device_public_key))
        .collect();
    let certified: Vec<String> = copies
        .blocked_keys()
        .certified_keys()
        .map(hex::encode)
        .collect();
    assert!(
        listed(),
        "the device is listed in the person's devices: record {kept:?}, certified {certified:?}"
    );
    drop(app.stdin.take());
    assert!(app.wait().unwrap().success());
}

/// A browser's sign-in approved by a device that keeps the person's root: the certificate that
/// root signs for the tab is kept in the person's devices record at the moment it is signed, so
/// the tab is one of theirs before anyone is told it was let in.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_tab_the_root_signs_in_is_listed_with_the_persons_devices() {
    let (root, _) = tilo_user_identity::UserIdentity::generate("Ada", 1);
    // The person's root, kept here: what signs the tab.
    let identity = tempfile::tempdir().unwrap();
    tilo_identity::provisioning::import_single_device_root(
        identity.path(),
        &root,
        "",
        tilo_identity::provisioning::IdentityStorage::Files,
    )
    .unwrap();
    let record = tilo_identity::store::resolve_active_identity(identity.path())
        .expect("the imported root is the active identity");
    let _root_kept_here = super::services::root_record_for_test(record);
    // The device that keeps it: its service hosts the person's own workspace here, where the
    // record of their devices is.
    let state = tempfile::tempdir().unwrap();
    let (key, cert) = enrol(&root, "laptop", DeviceCapabilities::primary());
    let address = tilo_server_client::ServerAddress::at(iroh::EndpointAddr::new(
        iroh::EndpointId::from_bytes(&key.verifying_key().to_bytes())
            .expect("a device key is an endpoint id"),
    ));
    let own = super::workspaces::ServiceWorkspaces::open_for_test(
        &state.path().join("laptop"),
        &key,
        &cert,
        &address,
    )
    .await
    .expect("the laptop's service opens");
    tilo_workspace_service::workspaces::person_workspace::found_named_by_the_fixture(own.copies())
        .await
        .expect("the laptop keeps the person's own workspace");
    let service = own.copies().action_service();
    let tickets = Tickets::new(
        (key.clone(), cert.clone()),
        own.endpoint(),
        None,
        no_root(),
        None,
        Some(Arc::clone(&own)),
        tilo_device_identity::login::Place::at(
            state.path().join("laptop-login"),
            tilo_device_identity::IdentityPaths::under(state.path().join("laptop-keys")),
        ),
        service,
    );

    // `tilo device add <ticket>` for a browser: the tab it names, signed by the root kept here.
    let tab_key = SigningKey::generate(&mut getrandom::rand_core::UnwrapErr(getrandom::SysRng));
    let tab = tilo_device_identity::login::Tab {
        device_public_key: hex::encode(tab_key.verifying_key().to_bytes()),
        label: "Firefox on Linux".into(),
        key_for: None,
    };
    let ticket = tilo_device_identity::login::Ticket {
        issuer: tilo_api::daemon::enter::reached_of(&iroh::EndpointAddr::new(
            iroh::EndpointId::from_bytes(&tab_key.verifying_key().to_bytes())
                .expect("a key is an endpoint id"),
        )),
        direction: tilo_device_identity::login::Direction::SignIn,
        secret: [9; 32],
    };
    // The approve is refused after it signs, because this computer reaches no server of its
    // person's to tell the browser how it went; what it signed is listed all the same.
    let refused = ask_device(
        &tickets,
        APPROVE,
        json!({"ticket": ticket.encode(), "tab": tab}),
    )
    .await
    .expect_err("a computer that reaches no server tells no browser it signed it in");
    assert_eq!(
        refused,
        tilo_api::daemon::enter::NO_SERVER_YET,
        "it is told what it waits for before it answers the browser"
    );
    let person = cert.user_public_key;
    let listed =
        tilo_workspace_service::workspaces::person_workspace::devices::of(own.copies(), &person)
            .await
            .listed(&person);
    let signed = listed
        .iter()
        .find(|listed| listed.cert.device_public_key == tab_key.verifying_key().to_bytes())
        .expect("the tab the root signed is listed with the person's devices");
    assert_eq!(signed.cert.device_label, "Firefox on Linux");
    assert!(
        tilo_user_identity::verify_device_cert(&signed.cert).is_ok(),
        "the listed certificate is the root's own"
    );
}

/// A device its person's root confined to one workspace issues no ticket: adding a computer is
/// the person's own act on a device that keeps their root, and a confined device keeps none.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_confined_to_one_workspace_issues_no_tickets() {
    let workspace = tilo_desktop_model::WorkspaceId::new();
    let (issuer, state, key, cert, _paths) =
        super::workspaces::ServiceWorkspaces::test_hosting_person(workspace).await;
    let mut confined = cert.clone();
    confined.capabilities = DeviceCapabilities::workspace_device(workspace.as_uuid().into_bytes());
    sign_device_cert(
        &mut confined,
        &root_in(state.path().to_path_buf())().unwrap().unwrap(),
    )
    .unwrap();
    let tickets = Tickets::new(
        (key, confined),
        issuer.endpoint(),
        None,
        root_in(state.path().to_path_buf()),
        None,
        Some(Arc::clone(&issuer)),
        tilo_device_identity::login::Place::at(
            state.path().join("vm"),
            tilo_device_identity::IdentityPaths::under(state.path().join("vm-keys")),
        ),
        issuer.copies().action_service(),
    );
    let refused = ask_device(&tickets, ISSUE, json!({}))
        .await
        .expect_err("a confined device issues no ticket");
    assert!(
        refused.contains("confined to one workspace"),
        "it is told why it issues none: {refused}"
    );
}

/// The device actions only the person's root signs: their own programs on this computer ask
/// them of their daemon, which signs them with the root it keeps or hands the ask to a device of
/// theirs that keeps it. Every other device action is not one of those.
#[test]
fn only_the_persons_root_signs_these_device_actions() {
    let none = serde_json::Map::new();
    for action in [ISSUE, CERTIFY_KEY, RELEASE_HALF, ANSWER_SIGN_IN] {
        assert!(
            Tickets::root_only(&a_device_request(action, &none, InvocationId::new())),
            "{action} is signed by the person's root alone"
        );
    }
    for action in [INFO, LOG_IN] {
        assert!(
            !Tickets::root_only(&a_device_request(action, &none, InvocationId::new())),
            "{action} is not signed by the person's root"
        );
    }
}

/// Log the computer `key` in with `ticket`, on the profile below `dir`, and answer the device it
/// became, the workspace service its daemon starts again running as it, and the key it files as
/// the device with, which its device actions sign as while the lock lives.
async fn logged_in_computer(
    ticket: &str,
    dir: &std::path::Path,
    key: &SigningKey,
) -> (
    tilo_device_identity::login::Device,
    Arc<super::workspaces::ServiceWorkspaces>,
    tilo_device_identity::persist::DeviceKeyLock,
) {
    let (_, placeholder) = enrol(
        &SigningKey::from_bytes(&[0x90; 32]),
        "a computer",
        DeviceCapabilities::member(),
    );
    let endpoint = endpoint(key).await;
    let place = tilo_device_identity::login::Place::at(
        dir.join("login"),
        tilo_device_identity::IdentityPaths::under(dir.join("login-keys")),
    );
    let daemon = the_daemons_key(place.keys(), key);
    let tickets = Tickets::new(
        (key.clone(), placeholder),
        endpoint.clone(),
        None,
        no_root(),
        None,
        None,
        place,
        ActionService::new(key.clone(), Arc::new(NoActions)),
    );
    ask_device(
        &tickets,
        LOG_IN,
        json!({"ticket": ticket, "agent": "Codex", "label": "A computer"}),
    )
    .await
    .unwrap_or_else(|why| panic!("the issuing device certifies the computer: {why}"));
    let login = tickets
        .logged_in()
        .borrow()
        .clone()
        .expect("the computer starts again as the device it became");
    endpoint.close().await;
    let service = super::workspaces::ServiceWorkspaces::open_for_test(
        &dir.join("service"),
        key,
        &login.cert,
        &tilo_api::daemon::enter::server_of(&login)
            .await
            .expect("the computer's server"),
    )
    .await
    .expect("the computer's service opens");
    (*login, service, daemon)
}

/// Two computers log in with two tickets one device issued, and both join the person's own
/// workspace the first of them issued for, and write their row in it: each device writes as
/// itself, so the second login's device adds its row beside the first's and neither refuses the
/// other's changes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[expect(
    clippy::too_many_lines,
    reason = "two computers logging in, joining and reading the record back, top to bottom"
)]
async fn two_computers_logged_in_from_one_device_each_join_and_write() {
    use tilo_server_protocol::WorkspaceId;
    use tilo_workspace_service::workspaces::person_workspace;
    use tilo_workspace_service::workspaces::person_workspace::devices::DEVICES;

    let (issuer, state, issuer_key, issuer_cert, _paths) =
        super::workspaces::ServiceWorkspaces::test_of_person().await;
    // The person's own workspace, founded here as their first device founds it.
    let own = person_workspace::found_named_by_the_fixture(issuer.copies())
        .await
        .expect("the person's own workspace is founded");
    let place = tilo_device_identity::login::Place::at(
        state.path().join("issuer"),
        tilo_device_identity::IdentityPaths::under(state.path().join("issuer-keys")),
    );
    let root = root_in(state.path().to_path_buf());
    let mut foreign = issuer_cert.clone();
    foreign.capabilities.foreign = true;
    sign_device_cert(&mut foreign, &root().unwrap().unwrap()).unwrap();
    let actions = issuer.copies().action_service();
    let tickets = Tickets::new(
        (issuer_key, foreign),
        issuer.endpoint(),
        None,
        root,
        Some(FirstWorkspace::founded(
            Arc::clone(&issuer),
            WorkspaceId::parse(&own).unwrap(),
        )),
        Some(Arc::clone(&issuer)),
        place,
        actions.clone(),
    );
    let router = serve(&issuer, actions);

    let mut logins = Vec::new();
    for (n, bytes) in [[0x73_u8; 32], [0x75; 32]].into_iter().enumerate() {
        let printed = ask_device(&tickets, ISSUE, json!({}))
            .await
            .expect("the first device issues a ticket");
        let text = printed["ticket"].as_str().unwrap().to_owned();
        let key = SigningKey::from_bytes(&bytes);
        let dir = state.path().join(format!("computer-{n}"));
        let (login, service, _daemon) = logged_in_computer(&text, &dir, &key).await;
        // The computer enters the person's own workspace the login names, and takes it in.
        let entered = tilo_test_env::within(
            "the computer enters the person's own workspace",
            tilo_api::daemon::enter::connect(&key, &login, Some(service.lent())),
        )
        .await
        .expect("the computer enters");
        // Joining is the session's own entry, which signs this device's admission there.
        entered
            .join(&own)
            .await
            .unwrap_or_else(|why| panic!("the computer joins the person's own workspace: {why}"));
        tilo_test_env::within(
            "the computer holds the person's own workspace",
            service.hold(&entered),
        )
        .await;
        // Settling lists this device with its person's: its row in the record of their devices.
        super::first_workspace::hold_person(service.copies(), &login.cert)
            .await
            .expect("the computer is listed with its person's devices");
        // And it writes a change of its own to the record, as any device of theirs does.
        tilo_workspace_service::workspaces::person_workspace::devices::keep(
            service.copies(),
            &login.cert,
        )
        .await
        .expect("the computer writes its row");
        entered.close();
        logins.push((Arc::clone(&service), login));
    }

    let person = issuer.device_cert().user_public_key;
    // Each computer reads back the record of the person's devices it wrote its row in, and no two
    // changes of it were signed under one number of one writer: a second change under a number
    // another took is what a copy refuses as a duplicate.
    for (service, login) in &logins {
        let listed = tilo_workspace_service::workspaces::person_workspace::devices::of(
            service.copies(),
            &person,
        )
        .await
        .listed(&person);
        assert!(
            listed.iter().any(|device| device.cert == login.cert),
            "the record reads back on {} as the device that wrote there",
            hex::encode(login.cert.device_public_key)
        );
        let bytes = service
            .copies()
            .resource_document(&own, DEVICES.0, DEVICES.1)
            .await
            .expect("the record is read")
            .expect("the device holds the record it wrote in");
        let mut doc = automerge::AutoCommit::load(&bytes).expect("the record opens");
        let mut numbers = std::collections::BTreeSet::new();
        for change in doc.get_changes(&[]) {
            assert!(
                numbers.insert((change.actor_id().to_bytes().to_vec(), change.seq())),
                "one number is given to two changes of the record on {}",
                hex::encode(login.cert.device_public_key)
            );
        }
    }
    // The device that issued the tickets reads the record with both computers in it: what every
    // view of the person's devices lists — a shell's Displays page, Nearby Send's list.
    let listing =
        tilo_workspace_service::workspaces::person_workspace::devices::of(issuer.copies(), &person)
            .await
            .listed(&person);
    for (_, login) in &logins {
        assert!(
            listing.iter().any(|device| device.cert == login.cert),
            "the issuing device lists {} among the person's devices",
            hex::encode(login.cert.device_public_key)
        );
    }
    let _ = router.shutdown().await;
}

/// A run of the person's in the workspace the login named is admitted once that workspace is
/// here, and one for a workspace the login names nowhere is refused at once: a call that arrives
/// as the login enters a workspace is owed the copy it brings, never a refusal for the moment
/// before it lands.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_run_asked_for_as_the_login_enters_waits_for_its_workspace() {
    let (root, _) = tilo_user_identity::UserIdentity::generate("Ada", 1);
    let state = tempfile::tempdir().unwrap();
    let Studio {
        server,
        hosted,
        laptop_key,
        laptop_cert,
        server_cert,
        ..
    } = studio(&root, state.path()).await;
    // The person's own workspace, which the laptop's login names: its copy comes from the server
    // as the laptop enters.
    let workspace =
        tilo_workspace_service::workspaces::person_workspace::found_named_by_the_fixture(&hosted)
            .await
            .expect("the person's own workspace is on their server");
    let login = login_to(&server, &workspace, (&laptop_cert, &server_cert));
    let copies = super::workspaces::ServiceWorkspaces::open_for_test(
        &state.path().join("laptop-service"),
        &laptop_key,
        &laptop_cert,
        &tilo_api::daemon::enter::server_of(&login)
            .await
            .expect("the login names its server"),
    )
    .await
    .expect("the laptop's service opens");
    let actor = hex::encode(laptop_cert.user_public_key);

    // A run asked for as the login enters the workspace waits for its copy.
    let asked = {
        let (copies, workspace, actor) = (Arc::clone(&copies), workspace.clone(), actor.clone());
        tokio::spawn(async move {
            let entering = (workspace.as_str(), Some(workspace.as_str()));
            super::services::admit_while_joining(&copies, entering, &workspace, &actor).await
        })
    };
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert!(
        !asked.is_finished(),
        "the run waits for the workspace its login is entering"
    );
    // The laptop enters its person's workspace at the server, and the copy it brings lands here.
    let home =
        crate::device::home::Home::new(Arc::clone(&copies), laptop_cert.clone(), Some(login));
    tilo_test_env::within("the laptop enters its person's workspace", home.get())
        .await
        .expect("the laptop enters");
    tilo_test_env::within("the run is admitted once it lands", asked)
        .await
        .expect("the run's task")
        .expect("the run is admitted once its workspace lands");

    // A workspace the login names nowhere has no copy on its way: it is refused at once.
    let begun = Instant::now();
    let refused = super::services::admit_while_joining(
        &copies,
        (workspace.as_str(), Some(workspace.as_str())),
        &tilo_desktop_model::WorkspaceId::new().to_string(),
        &actor,
    )
    .await;
    assert!(
        refused.is_err() && begun.elapsed() < Duration::from_secs(5),
        "a workspace the login is not entering is refused without waiting"
    );
}

/// The id a development build runs under is read by a program of the person's own account — a
/// build asks it before it compiles, from a terminal, a script or a package's own hook — and by
/// no key's call; reading it opens no install of one.
#[test]
fn a_builds_id_is_read_by_the_persons_own_program() {
    let key = SigningKey::from_bytes(&[9; 32]);
    let args = json!({ "app": "org.example.notes" });
    let program = tilo_actions::remote::Caller::local_person("person")
        .from_program("app")
        .with_program_image("/usr/local/bin/app".to_owned(), [1; 32]);
    let answer = super::ticket::dev_id_answer(&program, true, &args, &key)
        .expect("the person's own program reads the id");
    assert_eq!(
        answer["app"],
        tilo_app_package::dev_app_id("org.example.notes", &key.verifying_key().to_bytes()),
        "the id is the one this device's mark derives"
    );
    let keyed = tilo_actions::remote::Caller::authenticated([7; 32], [8; 32]);
    assert!(
        super::ticket::dev_id_answer(&keyed, true, &args, &key).is_err(),
        "a key's call reads no id"
    );
    assert!(
        super::ticket::dev_id_answer(&program, false, &args, &key).is_err(),
        "the computer's daemon answers an account program nothing"
    );
}

/// A connection that names the workspace the login is entering is opened once its copy lands,
/// never refused as not held for the moment before: what a login's step reports reach.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_connection_named_as_the_login_enters_waits_for_its_workspace() {
    let (root, _) = tilo_user_identity::UserIdentity::generate("Ada", 1);
    let state = tempfile::tempdir().unwrap();
    let Studio {
        server,
        hosted,
        laptop_key,
        laptop_cert,
        server_cert,
        ..
    } = studio(&root, state.path()).await;
    // The workspace the login names is the person's own, as the setup ticket names it.
    let workspace =
        tilo_workspace_service::workspaces::person_workspace::found_named_by_the_fixture(&hosted)
            .await
            .expect("the person's own workspace is on their server");
    let login = login_to(&server, &workspace, (&laptop_cert, &server_cert));
    let copies = super::workspaces::ServiceWorkspaces::open_for_test(
        &state.path().join("laptop-service"),
        &laptop_key,
        &laptop_cert,
        &tilo_api::daemon::enter::server_of(&login)
            .await
            .expect("the login names its server"),
    )
    .await
    .expect("the laptop's service opens");
    let first = FirstWorkspace::open(Arc::clone(&copies), Some(&workspace));

    // Before the copy is here, opening it as the person's own is the refusal the report heard.
    let refused = first
        .here_blocking()
        .expect_err("the workspace is not held yet");
    assert!(
        refused.contains("does not hold your own workspace yet"),
        "{refused}"
    );
    // A connection that names it waits for the copy the login's entry brings.
    let waiting = {
        let (copies, workspace) = (Arc::clone(&copies), workspace.clone());
        tokio::task::spawn_blocking(move || {
            super::services::wait_while_joining(
                &copies,
                (&workspace, Some(&workspace)),
                &workspace,
            );
        })
    };
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert!(
        !waiting.is_finished(),
        "the connection waits for the workspace its login is entering"
    );
    // The laptop enters its person's workspace at the server, and the copy it brings lands here.
    let home =
        crate::device::home::Home::new(Arc::clone(&copies), laptop_cert.clone(), Some(login));
    tilo_test_env::within("the laptop enters its person's workspace", home.get())
        .await
        .expect("the laptop enters");
    tilo_test_env::within("the connection opens once it lands", waiting)
        .await
        .expect("the wait's task");
    assert_eq!(
        first.here_blocking().as_deref(),
        Ok(workspace.as_str()),
        "the workspace opens as the person's own once it lands"
    );
}
