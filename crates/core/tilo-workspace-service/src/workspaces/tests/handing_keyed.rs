//! A person's computer hands their own workspace to their new server, each device with its own
//! key service, and goes off before the server's link back to it is up. What either device seals
//! opens on the other once the computer is back, and neither asks for a write to be made again:
//! the workspace keeps one group across the hand-over.

use std::time::Duration;

use automerge::{ReadDoc as _, transaction::Transactable as _};

use tilo_lock::MutexRecover as _;
use tilo_peer_state::CopyRole;
use tilo_resource::Id;
use tilo_user_identity::{DeviceCapabilities, DeviceCert};

use crate::workspaces::Workspaces;
use crate::workspaces::fixtures::{TestHost, device_cert, test_host_keyed};
use crate::workspaces::person_workspace::devices::{DEVICES, Devices};
use crate::workspaces::person_workspace::{apply_on, found_named_by_the_fixture, read_on};

/// How long the server's write may wait for the computer to come back and let it in.
const LET_IN_WITHIN: Duration = Duration::from_secs(60);

/// How long a device takes to start or to stop.
const STARTS_WITHIN: Duration = Duration::from_secs(60);

/// How long a hand-over may take: past the two minutes its server has to answer it.
const HANDED_WITHIN: Duration = Duration::from_secs(150);

/// `step`, which fails naming `what` when it takes longer than `within`: a hang says where it is.
fn bounded<'a, T: 'a>(
    what: &'a str,
    within: Duration,
    step: impl std::future::Future<Output = T> + Send + 'a,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>> {
    Box::pin(async move {
        tokio::time::timeout(within, step)
            .await
            .unwrap_or_else(|_| panic!("{what} took longer than {within:?}"))
    })
}

/// The computer hands the person's own workspace to their server and goes off before the server's
/// link back to it is up. The server writes the record of the person's devices, sealed to their
/// devices alone, while the computer is off. Once the computer is on again, each opens what the
/// other sealed: the server joined the computer's group rather than founding one beside it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_server_handed_the_workspace_while_its_link_is_late_seals_under_the_one_group() {
    let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let root = ed25519_dalek::SigningKey::from_bytes(&[1; 32]);
    let (desk_key, desk_cert) = device_cert(&root, "computer", DeviceCapabilities::member());
    let (server_key, server_cert) = device_cert(&root, "server", DeviceCapabilities::member());

    let (desk, desk_keys) = bounded(
        "the computer starting",
        STARTS_WITHIN,
        test_host_keyed(one.path(), &desk_key, &desk_cert),
    )
    .await;
    let own = found_named_by_the_fixture(desk.workspaces())
        .await
        .expect("the computer founds the person's own workspace");
    apply_on(
        desk.workspaces(),
        &own,
        DEVICES,
        Devices::keeping(&desk_cert).unwrap(),
    )
    .await
    .expect("the computer keeps itself among the person's devices");

    let (server, _server_keys) = bounded(
        "the server starting",
        STARTS_WITHIN,
        test_host_keyed(two.path(), &server_key, &server_cert),
    )
    .await;
    // Off the network for whoever dials it: the server's link back to the computer cannot come
    // up, and the computer goes off altogether once the hand-over answers.
    desk.away();
    bounded(
        "the computer handing the workspace to the server (attach_server)",
        HANDED_WITHIN,
        desk.workspaces().attach_server(
            &own,
            server_cert.device_public_key,
            server.node_addr(),
            CopyRole::KeyHolder,
        ),
    )
    .await
    .expect("the server takes the person's workspace");
    bounded("the computer stopping", STARTS_WITHIN, desk.shutdown()).await;
    drop(desk_keys);

    // The server writes while the computer is off: the write waits for the group's keys, or is
    // refused for now saying it waits for the person's other device, and is made again.
    let writing = tokio::spawn(keep_until_made(
        server.workspaces().clone(),
        own.clone(),
        server_cert.clone(),
    ));
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (desk, _desk_keys) = bounded(
        "the computer starting again",
        STARTS_WITHIN,
        test_host_keyed(one.path(), &desk_key, &desk_cert),
    )
    .await;
    tokio::time::timeout(LET_IN_WITHIN, writing)
        .await
        .expect("the server's write is made once the computer is back")
        .expect("the server's write ends");

    for (device, what) in [
        (
            server.workspaces(),
            "the server opens what the computer sealed before it came",
        ),
        (
            desk.workspaces(),
            "the computer opens what the server sealed while it was off",
        ),
    ] {
        holds_devices(device, &own, what, &[&desk_cert, &server_cert]).await;
    }
    // Nothing either sealed was under a group the other's lost to: no write was asked to be made
    // again, as one sealed under a second genesis is.
    for (device, which) in [
        (server.workspaces(), "server"),
        (desk.workspaces(), "computer"),
    ] {
        assert_eq!(
            device.remakes(),
            (0, 0),
            "the {which} asked for no write again and made none again"
        );
    }
    bounded("the server stopping", STARTS_WITHIN, server.shutdown()).await;
    bounded(
        "the computer stopping at the end",
        STARTS_WITHIN,
        desk.shutdown(),
    )
    .await;
}

/// Write `cert` into the record of the person's devices in `workspace` on `workspaces`, again
/// while it is refused for keys the device waits for.
async fn keep_until_made(workspaces: Workspaces, workspace: String, cert: DeviceCert) {
    loop {
        match apply_on(
            &workspaces,
            &workspace,
            DEVICES,
            Devices::keeping(&cert).unwrap(),
        )
        .await
        {
            Ok(()) => return,
            Err(error) => {
                tracing::info!(%error, "the server's write waits for the group's keys");
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    }
}

/// Wait until `reader`'s record of the person's devices in `workspace` keeps every one of `kept`.
async fn holds_devices(reader: &Workspaces, workspace: &str, what: &str, kept: &[&DeviceCert]) {
    let ids: Vec<Id> = kept
        .iter()
        .map(|cert| Id::from_raw(hex::encode(cert.device_public_key)))
        .collect();
    tilo_test_env::within(what, async {
        loop {
            if read_on::<Devices>(reader, workspace, DEVICES)
                .await
                .is_ok_and(|devices| ids.iter().all(|id| devices.devices.get(id).is_some()))
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
}

/// Wait until `device`'s link to `other` holds everything `other` holds: failing, naming `what`,
/// past `within`.
async fn current_with(
    device: &Workspaces,
    workspace: &str,
    other: [u8; 32],
    what: &str,
    within: Duration,
) {
    bounded(what, within, async {
        loop {
            let current = {
                let held = device.workspace(workspace).await.unwrap();
                let held = held.lock().await;
                matches!(
                    held.holders.links.now().get(&other),
                    Some(crate::workspaces::links::Link::Current)
                )
            };
            if current {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
}

/// Wait until `device`'s session to `other` dials it at `addr`: failing past a minute.
async fn dialled_at(
    device: &Workspaces,
    workspace: &str,
    other: [u8; 32],
    addr: &iroh_base::EndpointAddr,
) {
    bounded(
        "a holder dialling the other where the other is named now",
        LET_IN_WITHIN,
        async {
            loop {
                let dialled = {
                    let held = device.workspace(workspace).await.unwrap();
                    let held = held.lock().await;
                    held.holders
                        .sessions
                        .get(&other)
                        .map(|session| session.addr.borrow().clone())
                };
                if dialled.as_ref() == Some(addr) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        },
    )
    .await;
}

/// The computer hands the person's own workspace to two servers, goes off, and comes back on
/// another address while one server answers no dial at all. The other server takes in the
/// computer's new address, the first hears it from that one, and dials the computer there itself:
/// a holder that came back elsewhere is reached without waiting for it to dial.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_holder_that_comes_back_elsewhere_is_dialled_where_it_now_is() {
    let dirs = [
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    ];
    let root = ed25519_dalek::SigningKey::from_bytes(&[1; 32]);
    let (desk_key, desk_cert) = device_cert(&root, "computer", DeviceCapabilities::member());
    let (first_key, first_cert) = device_cert(&root, "first server", DeviceCapabilities::member());
    let (second_key, second_cert) =
        device_cert(&root, "second server", DeviceCapabilities::member());

    let (desk, desk_keys) = bounded(
        "the computer starting",
        STARTS_WITHIN,
        test_host_keyed(dirs[0].path(), &desk_key, &desk_cert),
    )
    .await;
    let own = found_named_by_the_fixture(desk.workspaces())
        .await
        .expect("the computer founds the person's own workspace");
    let (first, _first_keys) = bounded(
        "the first server starting",
        STARTS_WITHIN,
        test_host_keyed(dirs[1].path(), &first_key, &first_cert),
    )
    .await;
    let (second, _second_keys) = bounded(
        "the second server starting",
        STARTS_WITHIN,
        test_host_keyed(dirs[2].path(), &second_key, &second_cert),
    )
    .await;
    for (server, cert) in [(&first, &first_cert), (&second, &second_cert)] {
        bounded(
            "the computer handing the workspace to a server",
            HANDED_WITHIN,
            desk.workspaces().attach_server(
                &own,
                cert.device_public_key,
                server.node_addr(),
                CopyRole::KeyHolder,
            ),
        )
        .await
        .expect("the server takes the person's workspace");
    }
    current_with(
        first.workspaces(),
        &own,
        second_cert.device_public_key,
        "the servers linking to each other",
        LET_IN_WITHIN,
    )
    .await;
    let before = desk.node_addr();
    bounded("the computer stopping", STARTS_WITHIN, desk.shutdown()).await;
    drop(desk_keys);

    // The first server answers no dial from here on: only its own dial reaches the computer.
    first.away();
    let (desk, _desk_keys) = bounded(
        "the computer starting again",
        STARTS_WITHIN,
        test_host_keyed(dirs[0].path(), &desk_key, &desk_cert),
    )
    .await;
    assert_ne!(desk.node_addr(), before, "the computer came back elsewhere");
    // The first server dials the computer where the governance names it now, which the second
    // server carried to it, not at the address the hand-over gave it. (A dial that reaches it
    // also teaches its endpoint the way back, so a link alone would not show which.)
    dialled_at(
        first.workspaces(),
        &own,
        desk_cert.device_public_key,
        &tilo_delivery_protocol::workspace_join::reachable(&desk.node_addr()),
    )
    .await;
    // A link the first server dialled is up on the computer: the computer's own dial to it is
    // refused, so the first server reached it where it now is.
    let id = tilo_server_protocol::WorkspaceId::parse(&own).unwrap();
    let link = desk
        .workspaces()
        .inner
        .direct
        .link(id)
        .expect("the computer keeps the workspace's link");
    bounded(
        "the first server dialling the computer where it now is",
        LET_IN_WITHIN,
        async {
            while !link.pair_carried(first_cert.device_public_key) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        },
    )
    .await;

    for (host, what) in [
        (first, "the first server stopping"),
        (second, "the second server stopping"),
        (desk, "the computer stopping at the end"),
    ] {
        bounded(what, STARTS_WITHIN, host.shutdown()).await;
    }
}

/// Have `host` name itself in `workspace` at a relay alone, as a holder does when its relay
/// changes: the address the workspace names it at now, as its own copy reads at once.
async fn name_elsewhere(host: &TestHost, workspace: &str) -> iroh_base::EndpointAddr {
    let relay = "https://moved.relay.invalid".parse().unwrap();
    let id = host.node_addr().id;
    let elsewhere =
        iroh_base::EndpointAddr::from_parts(id, [iroh_base::TransportAddr::Relay(relay)]);
    let held = host.workspaces().workspace(workspace).await.unwrap();
    let mut held = held.lock().await;
    host.workspaces()
        .name_own_host_at(&mut held, &elsewhere)
        .await
        .expect("the holder names its new address");
    let read = tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1::from_transport_hint;
    let named = held.peer().governance().keeping_devices();
    let named: Vec<_> = named
        .iter()
        .filter_map(|hint| Some(read(hint).ok()?.endpoint_addr))
        .collect();
    assert!(named.contains(&elsewhere), "named at {named:?}");
    elsewhere
}

/// The person's computer and their server hold the person's own workspace, linked. The holder
/// with the greater key names itself at another address, as it does when its relay changes, and
/// the other's link to it stays up: no dial is made again, and the link carries the next write.
/// Once that link ends, the next dial goes to the address it was named at last.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_holder_that_moves_keeps_its_live_link() {
    let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    let root = ed25519_dalek::SigningKey::from_bytes(&[1; 32]);
    let (desk_key, desk_cert) = device_cert(&root, "computer", DeviceCapabilities::member());
    let (server_key, server_cert) = device_cert(&root, "server", DeviceCapabilities::member());
    let (_, phone_cert) = device_cert(&root, "phone", DeviceCapabilities::member());

    let (desk, _desk_keys) = bounded(
        "the computer starting",
        STARTS_WITHIN,
        test_host_keyed(dirs[0].path(), &desk_key, &desk_cert),
    )
    .await;
    let own = found_named_by_the_fixture(desk.workspaces())
        .await
        .expect("the computer founds the person's own workspace");
    let (server, _server_keys) = bounded(
        "the server starting",
        STARTS_WITHIN,
        test_host_keyed(dirs[1].path(), &server_key, &server_cert),
    )
    .await;
    bounded(
        "the computer handing the workspace to the server",
        HANDED_WITHIN,
        desk.workspaces().attach_server(
            &own,
            server_cert.device_public_key,
            server.node_addr(),
            CopyRole::KeyHolder,
        ),
    )
    .await
    .expect("the server takes the person's workspace");

    // The lesser key's dial carries the pair, so that holder's link is the one a move must
    // leave up.
    let (stays, travels, mover) = if desk_cert.device_public_key < server_cert.device_public_key {
        (desk, server, server_cert.device_public_key)
    } else {
        (server, desk, desk_cert.device_public_key)
    };
    current_with(
        stays.workspaces(),
        &own,
        mover,
        "the holders linking",
        LET_IN_WITHIN,
    )
    .await;
    let held = stays.workspaces().workspace(&own).await.unwrap();
    let links = held.lock().await.holders.links.clone();
    let dialled = links.dials(&mover).len();

    let named = name_elsewhere(&travels, &own).await;
    dialled_at(stays.workspaces(), &own, mover, &named).await;

    bounded(
        "the moved holder's write reaching the other over the same link",
        LET_IN_WITHIN,
        keep_until_made(
            travels.workspaces().clone(),
            own.clone(),
            phone_cert.clone(),
        ),
    )
    .await;
    holds_devices(
        stays.workspaces(),
        &own,
        "the other holder taking in the moved holder's write",
        &[&phone_cert],
    )
    .await;
    assert_eq!(
        links.dials(&mover).len(),
        dialled,
        "a move left the link that is up as it was, dialling nothing again"
    );
    assert_eq!(
        links.now().get(&mover),
        Some(&crate::workspaces::links::Link::Current)
    );

    // The link ends: the next dial goes where the holder was named last.
    bounded(
        "the moved holder stopping",
        STARTS_WITHIN,
        travels.shutdown(),
    )
    .await;
    bounded("the other holder dialling again", LET_IN_WITHIN, async {
        while links.dials(&mover).len() == dialled {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert_eq!(
        links.dials(&mover).last(),
        Some(&named),
        "the dial after the link ended went to the address the holder was named at last"
    );
    bounded("the other holder stopping", STARTS_WITHIN, stays.shutdown()).await;
}

/// A server keeping another person's workspace, whose own person edits it but neither owns nor
/// administers it, names itself elsewhere: the owner's computer takes the address in.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_server_keeping_another_persons_workspace_is_reached_where_it_moved() {
    let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    let root = |seed| ed25519_dalek::SigningKey::from_bytes(&[seed; 32]);
    let (desk_key, desk_cert) = device_cert(&root(1), "computer", DeviceCapabilities::member());
    let (key, cert) = device_cert(&root(2), "keeping server", DeviceCapabilities::member());
    let (desk, _desk_keys) = bounded(
        "the computer starting",
        STARTS_WITHIN,
        test_host_keyed(dirs[0].path(), &desk_key, &desk_cert),
    )
    .await;
    let shared = desk.workspaces().create("Shared").await.unwrap().workspace;
    let (server, _server_keys) = bounded(
        "the server starting",
        STARTS_WITHIN,
        test_host_keyed(dirs[1].path(), &key, &cert),
    )
    .await;
    let workspaces = desk.workspaces();
    let pair = (key.clone(), cert.clone());
    crate::workspaces::fixtures::admit_device_as(workspaces, &shared, &desk_cert, 7, pair).await;
    let handed = workspaces.attach_server(
        &shared,
        cert.device_public_key,
        server.node_addr(),
        CopyRole::KeyHolder,
    );
    bounded("the computer handing it over", HANDED_WITHIN, handed)
        .await
        .expect("the server takes the workspace");
    let named = name_elsewhere(&server, &shared).await;
    dialled_at(workspaces, &shared, cert.device_public_key, &named).await;
    bounded("the server stopping", STARTS_WITHIN, server.shutdown()).await;
    bounded("the computer stopping", STARTS_WITHIN, desk.shutdown()).await;
}

/// A person's own workspace is kept by their own devices alone: their computer handing it to
/// another person's server is refused, and the server keeps nothing of it. Kept there, it would
/// hold a copy the person's devices refuse to reach.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_person_workspace_is_not_handed_to_another_persons_server() {
    const SAID: &str =
        "This is your own workspace. To work with someone, start a shared workspace.";
    let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    let root = ed25519_dalek::SigningKey::from_bytes(&[1; 32]);
    let keeper = ed25519_dalek::SigningKey::from_bytes(&[2; 32]);
    let (desk_key, desk_cert) = device_cert(&root, "computer", DeviceCapabilities::member());
    let (server_key, server_cert) =
        device_cert(&keeper, "keeping server", DeviceCapabilities::member());
    let (desk, _desk_keys) = bounded(
        "the computer starting",
        STARTS_WITHIN,
        test_host_keyed(dirs[0].path(), &desk_key, &desk_cert),
    )
    .await;
    let own = found_named_by_the_fixture(desk.workspaces())
        .await
        .expect("the computer founds the person's own workspace");
    let (server, _server_keys) = bounded(
        "the server starting",
        STARTS_WITHIN,
        test_host_keyed(dirs[1].path(), &server_key, &server_cert),
    )
    .await;
    let (workspaces, key) = (desk.workspaces(), server_cert.device_public_key);
    let handed = workspaces.attach_server(&own, key, server.node_addr(), CopyRole::KeyHolder);
    let handed = bounded("the computer handing it over", HANDED_WITHIN, handed).await;
    let refused = handed.expect_err("the other person's server keeps none of it");
    let why = "Your own workspace can only be kept on your devices.";
    assert!(refused.ends_with(why), "the person reads why: {refused}");
    assert!(server.workspaces().workspace(&own).await.is_err());
    // A hand-over the computer never wrote, its workspace naming the server, is refused there.
    let (workspace_id, holder_hint, mut bootstrap, mut doc) = {
        let hosted = workspaces.workspace(&own).await.unwrap();
        let hosted = hosted.lock().await;
        let (role, server) = (tilo_workspace_join::Role::Editor, server_cert.clone());
        let bootstrap = hosted.hosted(&desk_cert).bootstrap([0; 32], server, role);
        let doc = hosted.peer().admitted_workspace().unwrap().clone();
        let hint = workspaces.transport_hint(&hosted).unwrap();
        (hosted.workspace_id(), hint, bootstrap.unwrap(), doc)
    };
    let sign = tilo_workspace_join::sign_transport_hint;
    let hint = sign("iroh", "", server_cert.clone(), [3; 32], &server_key);
    let hosts_key = tilo_peer_state::WORKSPACE_KEEPING_DEVICES_KEY;
    let hosts = doc.get(automerge::ROOT, hosts_key).unwrap().unwrap().1;
    let entry = serde_json::to_string(&hint.unwrap()).unwrap();
    doc.put(&hosts, hex::encode(key), entry).unwrap();
    let (changes, workspace) = (doc.get_changes(&[]), own.clone());
    let changes = changes.iter().map(|c| c.raw_bytes().to_vec()).collect();
    let forged = neighbour_wire::NeighbourMsg::SyncResp { changes, workspace };
    bootstrap.governance_messages = vec![forged.encode().unwrap()];
    let request = crate::workspaces::HostWorkspaceRequest {
        workspace: own.clone(),
        workspace_id,
        holder_hint,
        bootstrap,
        role: CopyRole::KeyHolder,
        keys: Vec::new(),
    };
    let held = server.workspaces().hold(&desk_cert, &request).await;
    let (refused, kept) = (held.err(), server.workspaces().state(&own).await);
    let named = Some(crate::workspaces::holding::NOT_NAMED);
    assert!(refused.as_deref() == named && kept.is_none(), "{refused:?}");
    // Nor is its person let in as a member, by an invitation or by a place given their key; the
    // person's own devices are.
    let invitation = |recipient: [u8; 32], id: u8| crate::workspaces::IssueInvitationRequest {
        request_id: [id; 32],
        role: tilo_action_policy::Role::Editor,
        recipient_user_public_key: Some(recipient),
        invitee_name: None,
        expires_at_ns: tilo_clock::unix_now_ns() + 3_600_000_000_000,
        inviter_name: None,
    };
    let other = server_cert.user_public_key;
    let invited = workspaces
        .issue(&own, &desk_cert, invitation(other, 7))
        .await;
    let place = crate::workspaces::AddMemberRequest {
        request_id: [8; 32],
        user_public_key: other,
        place: crate::workspaces::MemberPlace::Role(tilo_action_policy::Role::Editor),
        name: None,
    };
    let placed = workspaces.add_member(&own, &desk_cert, place).await;
    let listing = tilo_action_policy::ListingPolicy {
        description: "Everyone".into(),
        default_role: tilo_action_policy::Role::Editor,
    };
    let opened = workspaces.found_entry(&own, &desk_cert, |entry| entry.listing = Some(listing));
    let refused = [invited.err(), placed.err(), opened.await.err()];
    let said = refused.map(|refused| refused.map(|refused| refused.to_string()));
    assert!(
        said.iter()
            .all(|said| said.as_ref().is_some_and(|said| said.ends_with(SAID))),
        "{said:?}"
    );
    workspaces
        .issue(&own, &desk_cert, invitation(desk_cert.user_public_key, 9))
        .await
        .expect("an invitation for the person's own device is issued");
    bounded("the server stopping", STARTS_WITHIN, server.shutdown()).await;
    bounded("the computer stopping", STARTS_WITHIN, desk.shutdown()).await;
}

/// A site of another person that the computer lists among its servers, away or answering, takes
/// nothing of the person's own workspace, and the pass carries on: the person's own server after
/// it is handed the workspace. It stays pending, dialled again only once something says it may
/// answer now: listed anew, or seen again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_listed_site_of_another_person_is_passed_over_for_the_persons_workspace() {
    use crate::workspaces::fixtures::{
        group_keys, hosting_device, persons_root, test_host, test_host_holding,
    };
    use crate::workspaces::servers;

    let dirs = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let (desk_key, desk_cert) = hosting_device();
    let (server_key, server_cert) =
        device_cert(&persons_root(), "own server", DeviceCapabilities::primary());
    // The other person's site comes first in the pass, which goes by device key.
    let (site_key, site_cert) = std::iter::repeat_with(|| {
        device_cert(
            &ed25519_dalek::SigningKey::from_bytes(&[2; 32]),
            "keeping site",
            DeviceCapabilities::member(),
        )
    })
    .find(|(_, site)| site.device_public_key < server_cert.device_public_key)
    .unwrap();
    let desk = test_host_holding(dirs[0].path(), &desk_key, &desk_cert, group_keys()).await;
    let server = test_host_holding(dirs[1].path(), &server_key, &server_cert, group_keys()).await;
    let site = test_host(dirs[2].path(), &site_key, &site_cert).await;
    let workspaces = desk.workspaces();
    let own = found_named_by_the_fixture(workspaces)
        .await
        .expect("the computer founds the person's own workspace");
    servers::admit(workspaces, &server_cert, &server.node_addr())
        .await
        .expect("the computer names the person's own server");
    // Away or answering as theirs, it is dialled once, and again only once listed anew.
    let listed_at = async |at: &str| {
        let (mut listed, at) = (site.node_addr(), at.parse().unwrap());
        listed.addrs.insert(iroh_base::TransportAddr::Ip(at));
        servers::list(workspaces, &site_cert, &listed)
            .await
            .unwrap();
    };
    let (away, mut dials) = (TestHost::away as fn(&TestHost), site.dials());
    for (go, at) in [(away, "192.0.2.1:1"), (TestHost::back, "192.0.2.1:2")] {
        let before = (go(&site), *dials.borrow_and_update()).1;
        listed_at(at).await;
        // The pass the listing starts on each device of the person's that reads it, the computer
        // and their own server, dials it once; no pass after does until something changes.
        let dialled = dials.wait_for(|&dialled| dialled >= before + 2);
        let dialled = *bounded("the pass the listing starts", HANDED_WITHIN, dialled)
            .await
            .unwrap();
        let pass = servers::attach::attach_named(workspaces);
        bounded("the next pass", HANDED_WITHIN, pass).await.unwrap();
        assert_eq!(
            site.dialled(),
            dialled,
            "{at}: dialled again with nothing changed"
        );
    }
    let taken = server.workspaces().workspace_kept(&own);
    bounded("the person's own server taking it", HANDED_WITHIN, taken)
        .await
        .unwrap();
    // Two passes at once pass it over alike: neither reads it as having taken the workspace.
    listed_at("192.0.2.1:3").await;
    let pass = || servers::attach::attach_named(workspaces);
    let (one, two) = tokio::join!(pass(), pass());
    assert!(one.unwrap().held.is_empty() && two.unwrap().held.is_empty());
    assert!(
        site.workspaces().workspace(&own).await.is_err(),
        "the site keeps none of it"
    );
    for host in [site, server, desk] {
        bounded("a device stopping", STARTS_WITHIN, host.shutdown()).await;
    }
}

/// A device that starts before its keys are open fails its passes and says why, and passes the
/// person's own server over for nothing: the pass after its keys open hands the server the
/// workspace. Only a site that did not answer, or answered as another person's device, is passed
/// over until it changes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pass_failing_on_this_device_hands_the_workspace_over_on_the_next() {
    use crate::workspaces::fixtures::{
        group_keys, hosting_device, persons_root, test_host_holding,
    };
    use crate::workspaces::servers;

    let dirs = [(); 2].map(|()| tempfile::tempdir().unwrap());
    let ((desk_key, desk_cert), keys) = (hosting_device(), group_keys());
    let (server_key, server_cert) =
        device_cert(&persons_root(), "own server", DeviceCapabilities::primary());
    let desk = test_host_holding(dirs[0].path(), &desk_key, &desk_cert, keys.clone()).await;
    let server = test_host_holding(dirs[1].path(), &server_key, &server_cert, keys.clone()).await;
    let own = found_named_by_the_fixture(desk.workspaces())
        .await
        .expect("the computer founds the person's own workspace");
    // Named while it is away, the server takes nothing before the computer starts again.
    server.away();
    let admitted = servers::admit(desk.workspaces(), &server_cert, &server.node_addr()).await;
    admitted.expect("the computer names the person's own server");
    bounded("a device stopping", STARTS_WITHIN, desk.shutdown()).await;
    keys.pause(true);
    server.back();
    let desk = test_host_holding(dirs[0].path(), &desk_key, &desk_cert, keys.clone()).await;
    let workspaces = desk.workspaces();
    // A pass made while its keys are closed fails and says why; one made beside the pass the
    // computer starts with, while that one hands the server over, leaves it to that one.
    let failed = async {
        loop {
            match servers::attach::attach_named(workspaces).await {
                Err(why) => return why,
                Ok(_) => tokio::task::yield_now().await,
            }
        }
    };
    let failed = bounded("a pass with no keys open", HANDED_WITHIN, failed).await;
    assert!(
        failed.contains("keys"),
        "the pass says why it failed: {failed}"
    );
    keys.pause(false);
    let pass = servers::attach::attach_named(workspaces);
    bounded("the next pass", HANDED_WITHIN, pass).await.unwrap();
    let taken = server.workspaces().workspace_kept(&own);
    bounded("the person's own server taking it", HANDED_WITHIN, taken)
        .await
        .unwrap();
    for host in [server, desk] {
        bounded("a device stopping", STARTS_WITHIN, host.shutdown()).await;
    }
}

/// The person's own server, away as the computer names it, stays pending and is never given up
/// on: seen again, it is handed the workspace, with no clock to wait for.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_away_own_server_is_handed_the_workspace_once_it_is_seen_again() {
    use crate::workspaces::fixtures::{
        group_keys, hosting_device, persons_root, test_host_holding,
    };
    use crate::workspaces::servers;

    let dirs = [(); 2].map(|()| tempfile::tempdir().unwrap());
    let ((desk_key, desk_cert), keys) = (hosting_device(), group_keys());
    let (server_key, server_cert) =
        device_cert(&persons_root(), "own server", DeviceCapabilities::primary());
    let desk = test_host_holding(dirs[0].path(), &desk_key, &desk_cert, keys.clone()).await;
    let server = test_host_holding(dirs[1].path(), &server_key, &server_cert, keys).await;
    let own = found_named_by_the_fixture(desk.workspaces())
        .await
        .expect("the computer founds the person's own workspace");
    // Issued to the person, it is in their devices record, which says when it was last seen.
    desk.workspaces().keep_issued_device(&server_cert, "").await;
    let mut dials = (server.away(), server.dials()).1;
    let admitted = servers::admit(desk.workspaces(), &server_cert, &server.node_addr()).await;
    admitted.expect("the computer names the person's own server");
    let dialled = dials.wait_for(|&dialled| dialled > 0);
    bounded("the server dialled while away", HANDED_WITHIN, dialled)
        .await
        .unwrap();
    server.back();
    desk.workspaces().session_opened(&server_cert).await;
    let taken = server.workspaces().workspace_kept(&own);
    bounded("the server, seen again, taking it", HANDED_WITHIN, taken)
        .await
        .unwrap();
    for host in [server, desk] {
        bounded("a device stopping", STARTS_WITHIN, host.shutdown()).await;
    }
}

/// A computer of a person whose root it keeps, and a site of another person's keeping the
/// person's own workspace on that root's word of generation 1.
struct SiteOnWord {
    desk: TestHost,
    site: TestHost,
    own: String,
    /// The site's device key.
    device: [u8; 32],
    root: ed25519_dalek::SigningKey,
    /// The computer's device key and certificate, which it starts again with.
    desk_device: (ed25519_dalek::SigningKey, DeviceCert),
    _keys: [crate::own_device::KeyService; 2],
    _dirs: [tempfile::TempDir; 2],
}

impl SiteOnWord {
    async fn start() -> Self {
        let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
        let root = ed25519_dalek::SigningKey::from_bytes(&[1; 32]);
        let keeper = ed25519_dalek::SigningKey::from_bytes(&[2; 32]);
        let (desk_key, desk_cert) = device_cert(&root, "computer", DeviceCapabilities::member());
        let (site_key, site_cert) =
            device_cert(&keeper, "keeping site", DeviceCapabilities::primary());
        let start = |dir, key, cert| test_host_keyed(dir, key, cert);
        let (desk, desk_keys) = bounded(
            "the computer starting",
            STARTS_WITHIN,
            start(dirs[0].path(), &desk_key, &desk_cert),
        )
        .await;
        let (site, site_keys) = bounded(
            "the site starting",
            STARTS_WITHIN,
            start(dirs[1].path(), &site_key, &site_cert),
        )
        .await;
        let own = found_named_by_the_fixture(desk.workspaces())
            .await
            .expect("the computer founds the person's own workspace");
        let device = site_cert.device_public_key;
        let this = Self {
            desk,
            site,
            own,
            device,
            root,
            desk_device: (desk_key, desk_cert),
            _keys: [desk_keys, site_keys],
            _dirs: dirs,
        };
        this.give(1)
            .await
            .expect("the person's root has the site keep it for them");
        let workspaces = this.desk.workspaces();
        let handed = workspaces.attach_server(
            &this.own,
            device,
            this.site.node_addr(),
            CopyRole::KeyHolder,
        );
        bounded("the computer handing it over", HANDED_WITHIN, handed)
            .await
            .expect("a site on the person's word keeps it");
        let kept = this.site.workspaces().workspace_kept(&this.own);
        bounded("the site keeping it", HANDED_WITHIN, kept)
            .await
            .unwrap();
        this
    }

    fn host(&self) -> String {
        hex::encode(self.device)
    }

    /// The person's root's word of `generation` that the site keeps their own workspace.
    fn word(&self, generation: u64) -> String {
        use ed25519_dalek::Signer as _;
        let person = hex::encode(self.root.verifying_key().to_bytes());
        let said =
            tilo_action_policy::kept_for_statement(&person, &self.host(), &self.own, generation);
        hex::encode(self.root.sign(&said).to_bytes())
    }

    /// The computer writing [`Self::word`] of `generation`.
    async fn give(&self, generation: u64) -> Result<(), String> {
        let change = tilo_action_policy::Change::SetKeptFor {
            host: self.host(),
            generation,
            word: Some(self.word(generation)),
        };
        let workspaces = self.desk.workspaces();
        workspaces
            .name_host(&self.own, move |governance, key, now| {
                governance.change_member_list(change, key, now)
            })
            .await
    }

    /// Whether `workspaces`' copy holds a word standing for the site.
    async fn word_stands(&self, workspaces: &Workspaces) -> bool {
        let hosted = workspaces.workspace(&self.own).await.unwrap();
        let hosted = hosted.lock().await;
        let policy = hosted.peer().governance().member_policy().unwrap();
        policy.kept_for_owner(&self.device)
    }

    /// Until the site's copy holds a word for it standing, or not.
    async fn site_reads_word(&self, stands: bool) {
        let mut changed = self.site.workspaces().governance_changes();
        while self.word_stands(self.site.workspaces()).await != stands {
            let _ = changed.recv().await;
        }
    }

    /// Until the site holds the workspace no more.
    async fn site_let_go(&self) {
        let site = self.site.workspaces();
        let mut holds = site.holds_changed();
        while site.workspace(&self.own).await.is_ok() {
            holds.changed().await.unwrap();
        }
    }

    /// The computer stopped and started again on what it stored.
    async fn desk_restarted(self) -> Self {
        let Self {
            desk,
            site,
            own,
            device,
            root,
            desk_device,
            _keys: [desk_keys, site_keys],
            _dirs: dirs,
        } = self;
        bounded("the computer stopping", STARTS_WITHIN, desk.shutdown()).await;
        drop(desk_keys);
        let (key, cert) = &desk_device;
        let started = test_host_keyed(dirs[0].path(), key, cert);
        let (desk, desk_keys) =
            bounded("the computer starting again", STARTS_WITHIN, started).await;
        Self {
            desk,
            site,
            own,
            device,
            root,
            desk_device,
            _keys: [desk_keys, site_keys],
            _dirs: dirs,
        }
    }

    /// Whether `workspaces` lists the site as being taken out.
    async fn listed_removing(&self, workspaces: &Workspaces) -> bool {
        let listed = workspaces.keeping_devices(&self.own).await.unwrap();
        let site = listed.iter().find(|server| server.device == self.host());
        site.is_some_and(|site| site.removing)
    }

    async fn stop(self) {
        for host in [self.site, self.desk] {
            bounded("a device stopping", STARTS_WITHIN, host.shutdown()).await;
        }
    }
}

/// A site of another person that the person's root vouched for keeps their own workspace while
/// that word stands. Taking the site out takes the word back: the person reads so, the running
/// site lets the workspace go, and its device acts in it no more. Signing in on it again never
/// undoes that, and the person reads that adding it again does. A later word stands again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_running_site_lets_go_once_its_word_is_taken_back() {
    let kept = SiteOnWord::start().await;
    let (workspaces, own, device, host) =
        (kept.desk.workspaces(), &kept.own, kept.device, kept.host());
    // Taken out, its word goes with it, and the person reads so.
    let label = workspaces.kept_on_word(own, &host).await;
    assert_eq!(
        label.as_deref(),
        Some("keeping site"),
        "it keeps it on their word"
    );
    let said = Workspaces::word_taken_back(label.unwrap());
    assert!(
        said.starts_with("keeping site no longer keeps your own workspace. Add it again"),
        "{said}"
    );
    let removed = workspaces.remove_server(own, &host);
    bounded("the computer taking the site out", HANDED_WITHIN, removed)
        .await
        .expect("the site is taken out");
    let policy = workspaces.policy_of(own).await.unwrap();
    assert!(!policy.kept_for_owner(&device), "the word is taken back");
    bounded(
        "the running site letting it go",
        HANDED_WITHIN,
        kept.site_let_go(),
    )
    .await;
    let role = {
        let hosted = workspaces.workspace(own).await.unwrap();
        let hosted = hosted.lock().await;
        hosted.peer().role(&device, std::time::SystemTime::now())
    };
    assert!(role.is_err(), "the site acts in it no more: {role:?}");
    // Signing in on the site again, with a later word, keeps nothing there: they read that the
    // site was taken out, in their language, and that adding it again has it keep it.
    let again = kept
        .site
        .workspaces()
        .keeps_own_again(own, (2, kept.word(2)), Some("de-DE"));
    let refused = again
        .await
        .expect_err("signing in again never undoes a removal");
    assert!(
        refused.starts_with("Du hast diesen Server aus deinem eigenen Arbeitsbereich entfernt."),
        "{refused}"
    );
    assert!(
        kept.site.workspaces().workspace(own).await.is_err(),
        "the site keeps it no more"
    );
    // The same word stands no more; a later one does.
    assert!(
        kept.give(1).await.is_err(),
        "the word taken back is refused again"
    );
    kept.give(2).await.expect("a later word stands");
    assert!(
        workspaces
            .policy_of(own)
            .await
            .unwrap()
            .kept_for_owner(&device)
    );
    kept.stop().await;
}

/// A site whose word is taken back lets the workspace go, and the person signs in on it again as
/// it does: the let-go and the later word are decided one after the other, never with the release
/// following the word. A sign-in answered keeps the workspace there; one the let-go came before
/// finds it let go.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_site_signed_in_on_again_as_it_lets_go_never_drops_the_word() {
    let kept = SiteOnWord::start().await;
    let (workspaces, own, device) = (kept.desk.workspaces(), &kept.own, kept.device);
    let site = kept.site.workspaces();
    // No release runs on the site while the test holds this.
    let releasing = site.inner.releasing.lock().await;
    // Their word alone is taken back, as by a removal that wrote no more.
    let taken = workspaces.name_host(own, |governance, key, now| {
        governance.take_back_word(&device, key, now)
    });
    taken.await.expect("the word is taken back");
    let read = kept.site_reads_word(false);
    bounded("the site reading the word taken back", HANDED_WITHIN, read).await;
    // Its let-go has looked by now, and waits on the release.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let again = {
        let (site, own, word) = (site.clone(), own.clone(), kept.word(2));
        tokio::spawn(async move { site.keeps_own_again(&own, (2, word), None).await })
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    drop(releasing);
    let again = bounded("signing in again", HANDED_WITHIN, again).await;
    // The let-go decided before this does.
    drop(site.inner.releasing.lock().await);
    let holds = site.workspace(own).await.is_ok();
    assert_eq!(
        again.unwrap().is_ok(),
        holds,
        "a sign-in answered keeps the workspace there, and one refused finds it let go"
    );
    kept.stop().await;
}

/// A server taken out of the workspace that has not handed what it keeps on yet stays named
/// while the removal waits for it, however long that takes: the person reads so. Remove now
/// takes it out without waiting, and the removal that waited ends with it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_server_not_handing_on_is_waited_for_until_it_is_removed_now() {
    let kept = SiteOnWord::start().await;
    let (workspaces, own, device, host) =
        (kept.desk.workspaces(), &kept.own, kept.device, kept.host());
    kept.site.workspaces().hold_hand_on();
    let waiting = workspaces.remove_server_reporting(own, &host, false, Duration::from_secs(2));
    let waiting = bounded("the removal answering", HANDED_WITHIN, waiting).await;
    assert_eq!(waiting, Ok(None), "it waits for the server to hand on");
    assert!(
        workspaces.names_server(own, device).await,
        "the server is named still"
    );
    assert!(kept.word_stands(workspaces).await, "the word stands still");
    // The person's own remove waits too, on no timer of its own.
    let first = workspaces.remove_server(own, &host);
    let now = async {
        tokio::task::yield_now().await;
        workspaces
            .remove_server_reporting(own, &host, true, HANDED_WITHIN)
            .await
    };
    let both = bounded("removing it now", HANDED_WITHIN, async {
        tokio::join!(first, now)
    });
    let (first, now) = both.await;
    assert!(matches!(now, Ok(Some(_))), "removed now: {now:?}");
    assert!(first.is_ok(), "the waiting removal ends with it: {first:?}");
    assert!(
        !workspaces.names_server(own, device).await,
        "the server is out"
    );
    assert!(
        !kept.word_stands(workspaces).await,
        "the word is taken back"
    );
    bounded("the site letting it go", HANDED_WITHIN, kept.site_let_go()).await;
    kept.stop().await;
}

/// A removal waiting for its server to hand on outlives a restart of the device running it: the
/// person's own workspace records it, so the server is listed as being taken out before and
/// after, and the device takes the removal up again as it starts, which "Remove now" then ends.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_waiting_removal_goes_on_after_its_device_restarts() {
    let kept = SiteOnWord::start().await;
    let host = kept.host();
    kept.site.workspaces().hold_hand_on();
    let workspaces = kept.desk.workspaces();
    let waiting =
        workspaces.remove_server_reporting(&kept.own, &host, false, Duration::from_secs(2));
    let waiting = bounded("the removal answering", HANDED_WITHIN, waiting).await;
    assert_eq!(waiting, Ok(None), "it waits for the server to hand on");
    assert!(
        kept.listed_removing(workspaces).await,
        "listed as being taken out"
    );
    let kept = kept.desk_restarted().await;
    let (workspaces, own, device) = (kept.desk.workspaces(), &kept.own, kept.device);
    assert!(
        kept.listed_removing(workspaces).await,
        "still listed after the restart"
    );
    let resumed = async {
        let key = (own.clone(), device);
        while !workspaces.inner.removing.lock_recover().contains_key(&key) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    bounded(
        "the restarted computer taking the removal up",
        HANDED_WITHIN,
        resumed,
    )
    .await;
    assert!(
        workspaces.names_server(own, device).await,
        "the server is named still"
    );
    let now = workspaces.remove_server_reporting(own, &host, true, HANDED_WITHIN);
    let now = bounded("removing it now", HANDED_WITHIN, now).await;
    assert!(matches!(now, Ok(Some(_))), "removed now: {now:?}");
    assert!(
        !workspaces.names_server(own, device).await,
        "the server is out"
    );
    assert!(
        !kept.listed_removing(workspaces).await,
        "its removal is over"
    );
    bounded("the site letting it go", HANDED_WITHIN, kept.site_let_go()).await;
    kept.stop().await;
}

/// A removal recorded as running whose end was never recorded, as a device that stopped between
/// the two leaves it, takes back no server the person added again: adding it ends the record,
/// and the device starting again keeps it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_removal_left_over_never_takes_out_a_server_added_again() {
    use crate::workspaces::person_workspace;
    use crate::workspaces::servers::removals::{REMOVALS, Removals};
    let kept = SiteOnWord::start().await;
    let (workspaces, own, device) = (kept.desk.workspaces(), kept.own.clone(), kept.device);
    let by = hex::encode(workspaces.device_cert().device_public_key);
    let left = Removals::BEGIN_REMOVAL.with((own.clone(), kept.host(), by));
    person_workspace::apply::<Removals>(workspaces, REMOVALS, left)
        .await
        .unwrap();
    assert!(
        kept.listed_removing(workspaces).await,
        "recorded as running"
    );
    let added = workspaces.attach_server(&own, device, kept.site.node_addr(), CopyRole::KeyHolder);
    bounded("adding it again", HANDED_WITHIN, added)
        .await
        .expect("added again");
    assert!(
        !kept.listed_removing(workspaces).await,
        "adding it ends the removal"
    );
    let kept = kept.desk_restarted().await;
    let workspaces = kept.desk.workspaces();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        workspaces.names_server(&own, device).await,
        "the device starting again keeps it"
    );
    assert!(!kept.listed_removing(workspaces).await);
    kept.stop().await;
}
