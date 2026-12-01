//! The host's own operations as `tilo.host` actions: offered to and run for
//! the devices of the server's own person only, decided as every entry
//! decides a host operation, and asked with the certificate the transport
//! verified.

use ed25519_dalek::SigningKey;
use serde_json::{Value, json};
use tilo_actions::ActionAddress;
use tilo_actions::remote::{
    ActionCallError, ActionProvider as _, Caller, CatalogueQuery, InvokeRequest, ReceiptStatus,
    RemoteActionMessage, RemoteActionTarget,
};
use tilo_server_protocol::workspaces::{
    CREATE_WORKSPACE, CreatedWorkspace, DELETE_WORKSPACE, ENTER_WORKSPACE, EnteredWorkspace,
    HOST_ACTIONS_PROVIDER, HOST_WORKSPACE, HOST_WORKSPACES_RESOURCE, LIST_REVOCATIONS,
    LIST_WORKSPACES, UNHOST_WORKSPACE, WorkspaceListing,
};
use tilo_user_identity::{DeviceCert, RevocationList, sign_device_cert};
use tilo_workspace_join::{Role, decode_and_verify_invitation};

use super::super::tests::{caller, settled};
use super::super::{HostActionServer, ServiceWorkspaceActions};
use crate::app_serving::AppActionServer as _;
use crate::workspaces::tests::{guest_device, hosting_device, test_host};
use tilo_server_protocol::WorkspaceId;

use tilo_peer_state::fixture::primary_cert;
/// Another device of the server's own person: one the person's root key
/// certifies, as it certifies the server.
fn owners_laptop() -> DeviceCert {
    let root = SigningKey::from_bytes(&[1; 32]);
    let key = SigningKey::from_bytes(&[5; 32]);
    primary_cert(&root, &key, "laptop")
}

fn host_request(action: &str, argument: Value) -> InvokeRequest {
    let mut request = super::super::tests::request("", action, argument);
    request.target = RemoteActionTarget {
        provider: HOST_ACTIONS_PROVIDER.into(),
        address: ActionAddress::new(HOST_WORKSPACES_RESOURCE, action),
    };
    request
}

/// What `device` is offered of the host's operations, asked of the host.
async fn offered(
    host: &ServiceWorkspaceActions,
    device: &DeviceCert,
    caller: &Caller,
) -> Vec<String> {
    let query = CatalogueQuery {
        provider: Some(HOST_ACTIONS_PROVIDER.into()),
        max_results: 100,
        ..CatalogueQuery::default()
    };
    settled(host.as_host(device).query(caller, query))
        .await
        .unwrap()
        .rows
        .into_iter()
        .filter_map(|row| row.action.map(|action| action.address.action))
        .collect()
}

/// `request` by `device`, its certificate as the transport verified it.
async fn invoke(
    host: &ServiceWorkspaceActions,
    device: &DeviceCert,
    request: InvokeRequest,
) -> Result<Value, ActionCallError> {
    let receipt = settled(host.as_host(device).invoke(&caller(device), request)).await?;
    match receipt.status {
        ReceiptStatus::Completed { output } => Ok(output.value.unwrap_or(Value::Null)),
        other => panic!("a host operation completes at once: {other:?}"),
    }
}

/// What the host offers its person's devices, in the order it lists them.
const HOST_OPERATIONS: [&str; 21] = [
    CREATE_WORKSPACE,
    tilo_server_protocol::workspaces::CREATE_OWN_WORKSPACE,
    DELETE_WORKSPACE,
    tilo_server_protocol::workspaces::BRANCH_OWN_WORKSPACE,
    LIST_WORKSPACES,
    LIST_REVOCATIONS,
    super::BLOCK,
    super::UNBLOCK,
    ENTER_WORKSPACE,
    HOST_WORKSPACE,
    UNHOST_WORKSPACE,
    tilo_server_protocol::workspaces::HOST_FRAMES,
    super::PLAN_MACHINE,
    super::LIST_MACHINES,
    super::SHOW_MACHINE,
    super::LIST_SERVERS,
    super::ADMIT_MACHINE,
    super::ADMIT_SERVER,
    super::KEEP_RECOVERY_KEY,
    super::RECOVERY_KEYS,
    super::WEB_SERVE,
];

#[tokio::test]
async fn the_servers_person_creates_and_lists_workspaces_as_actions() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    // The server founded its person's own workspace, so it founds the ones they make.
    crate::workspaces::person_workspace::found_named_by_the_fixture(server.workspaces())
        .await
        .expect("the server founds its person's own workspace");
    let workspaces = server.workspaces();
    let host = super::super::tests::host_dispatch(workspaces);
    let laptop = owners_laptop();
    assert_eq!(
        offered(&host, &laptop, &caller(&laptop)).await,
        HOST_OPERATIONS.map(str::to_owned)
    );

    // Creating the workspace issues the invitation the share is for, with
    // exactly the terms asked.
    let (_, guest) = guest_device();
    let before = tilo_clock::unix_now_ns();
    let created: CreatedWorkspace = serde_json::from_value(
        invoke(
            &host,
            &laptop,
            host_request(
                CREATE_WORKSPACE,
                json!({
                    "name": "Plans",
                    "invite_role": "commenter",
                    "invite_recipient": hex::encode(guest.user_public_key),
                    "invitee_name": "Grace",
                    "invite_expires_in_seconds": 120,
                }),
            ),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    let after = tilo_clock::unix_now_ns();
    assert_eq!(created.workspace.name, "Plans");
    let first = created.invitation.expect("asked for").decode().unwrap();
    let pending = workspaces
        .pending(&created.workspace.workspace, &owner)
        .await
        .unwrap()
        .into_iter()
        .find(|pending| pending.invite_id == first.invite_id)
        .expect("the first invitation is pending");
    assert_eq!(pending.role, Role::Commenter);
    assert_eq!(
        pending.recipient_user_public_key,
        Some(guest.user_public_key)
    );
    assert_eq!(pending.invitee_name.as_deref(), Some("Grace"));
    let lifetime: u64 = 120_000_000_000;
    assert!(
        (before.saturating_add(lifetime)..=after.saturating_add(lifetime))
            .contains(&pending.expires_at_ns)
    );

    // Without terms, a workspace is created with no invitation.
    let bare: CreatedWorkspace = serde_json::from_value(
        invoke(
            &host,
            &laptop,
            host_request(CREATE_WORKSPACE, json!({ "name": "Bare" })),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert!(bare.invitation.is_none());

    let listed: Vec<WorkspaceListing> = serde_json::from_value(
        invoke(&host, &laptop, host_request(LIST_WORKSPACES, json!({})))
            .await
            .unwrap(),
    )
    .unwrap();
    for workspace in [&created.workspace, &bare.workspace] {
        assert!(
            listed
                .iter()
                .any(|listed| listed.workspace == workspace.workspace
                    && listed.name == workspace.name),
            "{listed:?}"
        );
    }
    server.shutdown().await;
}

/// A workspace a device of the host's own person makes here is theirs from the step that makes
/// it: recorded as one of their own at once, so their listings, their branches of it and the
/// host's member lists name it before any restart claims what this device keeps.
#[tokio::test]
async fn a_workspace_a_device_makes_is_recorded_as_its_persons_own_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    // The server founded its person's own workspace, so it founds the ones they make.
    crate::workspaces::person_workspace::found_named_by_the_fixture(server.workspaces())
        .await
        .expect("the server founds its person's own workspace");
    let workspaces = server.workspaces();
    assert!(
        workspaces
            .offer_own_workspaces(crate::workspaces::OwnWorkspaceOffer::free("tilo.test"))
            .unwrap(),
        "this host keeps workspaces of people's own"
    );
    let host = super::super::tests::host_dispatch(workspaces);
    let laptop = owners_laptop();
    let created: CreatedWorkspace = serde_json::from_value(
        invoke(
            &host,
            &laptop,
            host_request(CREATE_WORKSPACE, json!({ "name": "Plans" })),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        workspaces.own_workspace_of(&laptop.user_public_key),
        Some(created.workspace.workspace.clone()),
        "the workspace is its maker's own from its making"
    );
    server.shutdown().await;
}

#[tokio::test]
async fn the_servers_person_creates_a_workspace_with_an_administrators_invitation() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    // The server founded its person's own workspace, so it founds the ones they make.
    crate::workspaces::person_workspace::found_named_by_the_fixture(server.workspaces())
        .await
        .expect("the server founds its person's own workspace");
    let host = super::super::tests::host_dispatch(server.workspaces());
    let laptop = owners_laptop();

    // The first invitation can make the person it brings in an
    // administrator: they join as an Editor and the invitation says so.
    let created: CreatedWorkspace = serde_json::from_value(
        invoke(
            &host,
            &laptop,
            host_request(
                CREATE_WORKSPACE,
                json!({ "name": "Plans", "invite_role": "administrator" }),
            ),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    let first = created.invitation.expect("asked for").decode().unwrap();
    assert!(
        tilo_workspace_join::makes_administrator(&first.signed_invitation),
        "the first invitation makes its holder an administrator"
    );
    let verified = decode_and_verify_invitation(
        &first.signed_invitation,
        None,
        &RevocationList::new(),
        tilo_clock::unix_now_ns(),
    )
    .unwrap();
    assert_eq!(verified.grant().role, Role::Editor);
    server.shutdown().await;
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one flow: the person enters, lists their phone and lets the app author"
)]
async fn the_servers_person_enters_a_workspace_and_lets_an_app_author_it_as_actions() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces();
    let host = super::super::tests::host_dispatch(workspaces);
    let laptop = owners_laptop();
    let created = workspaces.create("Plans").await.unwrap();

    // Entering answers the invitation the laptop redeems, restricted to its
    // own person, and lists nothing: the laptop signs its own admission with it.
    let enter = || host_request(ENTER_WORKSPACE, json!({ "workspace": created.workspace }));
    let entered: EnteredWorkspace =
        serde_json::from_value(invoke(&host, &laptop, enter()).await.unwrap()).unwrap();
    assert!(
        !workspaces
            .decides_for(created.workspace_id, laptop.device_public_key)
            .await,
        "this host lists no device in the workspace for it"
    );
    let own = entered.invitation.decode().unwrap();
    let verified = decode_and_verify_invitation(
        &own.signed_invitation,
        Some(laptop.user_public_key),
        &RevocationList::new(),
        tilo_clock::unix_now_ns(),
    )
    .unwrap();
    assert_eq!(
        verified.grant().recipient_user_public_key,
        Some(laptop.user_public_key)
    );
    let again: EnteredWorkspace =
        serde_json::from_value(invoke(&host, &laptop, enter()).await.unwrap()).unwrap();
    assert_ne!(
        again.invitation, entered.invitation,
        "each entry answers an invitation of its own"
    );

    // A Viewer, who may invite no one, lists a device of theirs by signing its own row.
    let root = SigningKey::from_bytes(&[9; 32]);
    let laptop_key = SigningKey::from_bytes(&[5; 32]);
    workspaces
        .enter(&created.workspace, (&laptop, &laptop_key))
        .await
        .unwrap();
    let command = tilo_peer_state::workspace_membership::WorkspaceMembershipCommand::Place {
        person: root.verifying_key().to_bytes(),
        place: crate::workspaces::MemberPlace::Role(Role::Viewer),
        name: Some("Cy".into()),
    };
    crate::workspaces::fixtures::signed_by(&laptop, &laptop_key, |ask| {
        workspaces.govern(&created.workspace, ask, &command)
    })
    .await
    .unwrap();
    let mut phone = DeviceCert {
        user_public_key: root.verifying_key().to_bytes(),
        device_public_key: SigningKey::from_bytes(&[10; 32]).verifying_key().to_bytes(),
        device_label: "phone".into(),
        ..laptop.clone()
    };
    sign_device_cert(&mut phone, &root).unwrap();
    let phone_key = phone.device_public_key;
    assert!(
        !workspaces
            .enter(
                &created.workspace,
                (&phone, &SigningKey::from_bytes(&[10; 32]))
            )
            .await
            .unwrap()
            .is_empty(),
        "the phone lists itself under its person"
    );
    let entered: EnteredWorkspace =
        serde_json::from_value(invoke(&host, &phone, enter()).await.unwrap()).unwrap();
    let own = entered.invitation.decode().unwrap();
    let verified = decode_and_verify_invitation(
        &own.signed_invitation,
        Some(phone.user_public_key),
        &RevocationList::new(),
        tilo_clock::unix_now_ns(),
    )
    .unwrap();
    assert_eq!(verified.grant().role, Role::Viewer);
    let redeemed = workspaces
        .admit_proven(
            own.signed_invitation,
            (phone, &SigningKey::from_bytes(&[10; 32])),
            [11; 32],
            "Cy",
            None,
        )
        .await;
    assert!(
        matches!(
            redeemed,
            tilo_server_protocol::workspaces::JoinReply::Admitted { .. }
        ),
        "{redeemed:?}"
    );
    assert!(
        workspaces
            .decides_for(created.workspace_id, phone_key)
            .await,
        "the phone is listed"
    );
    server.shutdown().await;
}

#[tokio::test]
async fn no_one_else_and_nothing_uncertified_runs_the_hosts_operations() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces();
    let host = super::super::tests::host_dispatch(workspaces);
    let workspace = workspaces.create("Mine").await.unwrap();
    let laptop = owners_laptop();

    // Another person's device is offered nothing, invoking is unknown, and a workspace that
    // does not have them lets them in by no entry.
    let (_, stranger) = guest_device();
    assert!(
        offered(&host, &stranger, &caller(&stranger))
            .await
            .is_empty()
    );
    let entered = invoke(
        &host,
        &stranger,
        host_request(ENTER_WORKSPACE, json!({ "workspace": workspace.workspace })),
    )
    .await;
    assert!(
        matches!(entered, Err(ActionCallError::Refused { .. })),
        "{entered:?}"
    );
    for (action, argument) in [
        (CREATE_WORKSPACE, json!({ "name": "Theirs" })),
        (LIST_WORKSPACES, json!({})),
    ] {
        let refused = invoke(&host, &stranger, host_request(action, argument)).await;
        assert!(
            matches!(refused, Err(ActionCallError::Refused { .. })),
            "{action}: {refused:?}"
        );
    }
    assert_eq!(workspaces.list().await.len(), 1, "nothing was created");

    // An agent no grant names, on the person's own key, is offered nothing
    // and refused; one the laptop handed its session reads, and asks its
    // person before it makes anything.
    let agent = Caller::delegated_agent("writer", laptop.user_public_key, laptop.device_public_key);
    assert!(offered(&host, &laptop, &agent).await.is_empty());
    let refused = settled(
        host.as_host(&laptop)
            .invoke(&agent, host_request(LIST_WORKSPACES, json!({}))),
    )
    .await;
    assert!(
        matches!(refused, Err(ActionCallError::Refused { .. })),
        "{refused:?}"
    );
    let handed = caller(&laptop).delegated_to("writer");
    let offered_handed = offered(&host, &laptop, &handed).await;
    assert!(
        offered_handed
            .iter()
            .any(|action| action == LIST_WORKSPACES)
            && offered_handed
                .iter()
                .any(|action| action == CREATE_WORKSPACE),
        "{offered_handed:?}"
    );
    let unasked = settled(host.as_host(&laptop).invoke(
        &handed,
        host_request(CREATE_WORKSPACE, json!({ "name": "Its own" })),
    ))
    .await;
    assert!(
        matches!(&unasked, Err(ActionCallError::Refused { reason })
            if reason.contains("could not be kept for them to answer")),
        "with nothing of the person's here to keep the question in, it is refused for that: \
         {unasked:?}"
    );

    // A certificate that is not the caller's speaks for nobody.
    let refused = settled(
        host.as_host(&laptop)
            .invoke(&caller(&stranger), host_request(LIST_WORKSPACES, json!({}))),
    )
    .await;
    assert_eq!(refused.unwrap_err(), ActionCallError::UnknownAction);

    // Without the certificate the transport verified, the host's operations
    // are not there at all.
    let unverified = settled(
        host.in_workspace(WorkspaceId::from_u128(7))
            .invoke(&caller(&laptop), host_request(LIST_WORKSPACES, json!({}))),
    )
    .await;
    assert_eq!(unverified.unwrap_err(), ActionCallError::UnknownAction);

    // The app action server hands the certificate on: through it, the laptop lists.
    let hosted = HostActionServer {
        governance: host.clone(),
        apps: None,
    };
    let list = RemoteActionMessage::Invoke(host_request(LIST_WORKSPACES, json!({})));
    assert!(hosted.answers(&caller(&laptop), &list));
    let answer = hosted
        .serve_host(&caller(&laptop), &laptop, list)
        .expect("an invocation is answered");
    let RemoteActionMessage::Receipt(receipt) = settled(answer).await else {
        panic!("a receipt");
    };
    assert!(
        matches!(receipt.status, ReceiptStatus::Completed { .. }),
        "{:?}",
        receipt.status
    );
    server.shutdown().await;
}

/// A disk's recovery keys and the operator's blocks are the person's own, at a screen: a
/// Shortcut's unattended run, saved by them or by their agent, reaches none of them, while the
/// person themselves does.
#[tokio::test]
async fn a_shortcuts_run_reaches_no_recovery_key_and_no_block() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let host = super::super::tests::host_dispatch(server.workspaces());
    let laptop = owners_laptop();
    let theirs = settled(host.as_host(&laptop).invoke(
        &caller(&laptop),
        host_request(super::RECOVERY_KEYS, json!({})),
    ))
    .await;
    assert!(
        !matches!(theirs, Err(ActionCallError::UnknownAction)),
        "the person reads their recovery keys: {theirs:?}"
    );
    for (saved_by, run) in [
        ("them", caller(&laptop).running_shortcut("nightly")),
        (
            "their agent",
            caller(&laptop)
                .delegated_to("writer")
                .running_shortcut("nightly"),
        ),
    ] {
        for (action, argument) in [
            (super::RECOVERY_KEYS, json!({})),
            (super::KEEP_RECOVERY_KEY, json!({ "key": "0000-0000" })),
            (super::BLOCK, json!({ "device": "00".repeat(32) })),
            (super::UNBLOCK, json!({ "device": "00".repeat(32) })),
        ] {
            let refused = settled(
                host.as_host(&laptop)
                    .invoke(&run, host_request(action, argument)),
            )
            .await;
            assert_eq!(
                refused.err(),
                Some(ActionCallError::UnknownAction),
                "a shortcut {saved_by} saved, {action}"
            );
        }
    }
    server.shutdown().await;
}

/// A block is the operator's own `tilo.host` action: it names one key, a device
/// or a person's root, writes it to the record of their own workspace, and the
/// host refuses the key from then on. Lifting it writes the record again.
#[tokio::test]
async fn the_operator_blocks_and_unblocks_a_device_and_a_person_as_actions() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces();
    let host = super::super::tests::host_dispatch(workspaces);
    let laptop = owners_laptop();
    // The record the blocks are written to lives in the operator's own
    // workspace, which their server holds.
    crate::workspaces::person_workspace::found_named_by_the_fixture(workspaces)
        .await
        .expect("the operator's own workspace is founded here");

    let (_, guest) = guest_device();
    let device = hex::encode(guest.device_public_key);
    let user = hex::encode(guest.user_public_key);
    let someone_else = [0x77; 32];

    // One key is named: a device's or a person's, never both and never neither.
    for argument in [
        json!({}),
        json!({ "device": device, "user": user }),
        json!({ "device": "not a key" }),
    ] {
        assert!(
            invoke(&host, &laptop, host_request(super::BLOCK, argument))
                .await
                .is_err(),
            "a block names one key of 32 bytes in lowercase hex"
        );
    }

    let blocked = invoke(
        &host,
        &laptop,
        host_request(super::BLOCK, json!({ "device": device })),
    )
    .await
    .unwrap();
    assert_eq!(blocked["blocked"], json!(true));
    assert_eq!(blocked["key"], json!(device));
    assert!(
        workspaces
            .blocked_keys()
            .blocks(&guest.device_public_key, &someone_else),
        "the host refuses the blocked device"
    );
    assert!(
        !workspaces
            .blocked_keys()
            .blocks(&someone_else, &someone_else),
        "another device is not blocked"
    );

    // A person's root key refuses every device of theirs.
    let blocked = invoke(
        &host,
        &laptop,
        host_request(super::BLOCK, json!({ "user": user })),
    )
    .await
    .unwrap();
    assert_eq!(blocked["blocked"], json!(true));
    assert!(
        workspaces
            .blocked_keys()
            .blocks(&someone_else, &guest.user_public_key),
        "every device of the blocked person is refused"
    );

    // Lifting either refuses nothing of the key any more.
    let lifted = invoke(
        &host,
        &laptop,
        host_request(super::UNBLOCK, json!({ "user": user })),
    )
    .await
    .unwrap();
    assert_eq!(lifted["blocked"], json!(false));
    assert!(
        !workspaces
            .blocked_keys()
            .blocks(&someone_else, &guest.user_public_key),
        "the person is admitted again"
    );
    invoke(
        &host,
        &laptop,
        host_request(super::UNBLOCK, json!({ "device": device })),
    )
    .await
    .unwrap();
    assert!(
        !workspaces
            .blocked_keys()
            .blocks(&guest.device_public_key, &someone_else),
        "the device is admitted again"
    );
}

/// Only the host's person, on a device of their own, blocks a key: another
/// person is offered no such operation and invoking it is no operation.
#[tokio::test]
async fn a_stranger_cannot_block_a_key_on_the_host() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces();
    let host = super::super::tests::host_dispatch(workspaces);
    let (_, guest) = guest_device();
    assert!(
        !offered(&host, &guest, &caller(&guest))
            .await
            .iter()
            .any(|action| action == super::BLOCK || action == super::UNBLOCK),
        "a stranger is offered no block"
    );
    assert!(
        invoke(
            &host,
            &guest,
            host_request(
                super::BLOCK,
                json!({ "device": hex::encode(guest.device_public_key) }),
            ),
        )
        .await
        .is_err(),
        "and invoking one is no operation"
    );
}

/// A page the server's own person signed in from one of their computers asks
/// the server for their workspace by no id, as every page asks "my workspace":
/// the server, which keeps no one else's, answers their own workspace it holds
/// for them, never that the ask is not theirs. A stranger asking the same is
/// still refused.
#[tokio::test]
async fn the_servers_person_asks_for_their_workspace_by_no_id_and_is_answered_their_own() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = crate::workspaces::fixtures::test_host_holding(
        dir.path(),
        &key,
        &owner,
        crate::workspaces::fixtures::group_keys(),
    )
    .await;
    let workspaces = server.workspaces();
    let own = crate::workspaces::person_workspace::found_named_by_the_fixture(workspaces)
        .await
        .expect("the server founds its person's own workspace");
    let host = super::super::tests::host_dispatch(workspaces);
    let laptop = owners_laptop();
    let ask = || {
        host_request(
            tilo_server_protocol::workspaces::CREATE_OWN_WORKSPACE,
            json!({"language": "en"}),
        )
    };

    let answered: CreatedWorkspace = serde_json::from_value(
        invoke(&host, &laptop, ask())
            .await
            .expect("the person's own workspace is answered"),
    )
    .unwrap();
    assert_eq!(answered.workspace.workspace, own);

    let (_, stranger) = guest_device();
    assert!(
        invoke(&host, &stranger, ask()).await.is_err(),
        "a stranger is answered no workspace of the server's person"
    );
    server.shutdown().await;
}

/// The owner's laptop deletes a workspace through the host's delete, with the deletion it signed,
/// as the owner's daemon and their API key ask it: a member's device that was away comes back,
/// checks the deletion against the owner its copy names, and lets its copy go as deleted by its
/// owner.
#[tokio::test]
async fn an_owners_delete_lets_an_away_members_copy_go_as_deleted() {
    use crate::workspaces::fixtures::{member_service, shared};
    use crate::workspaces::sync::Status;
    let (serving_state, member_state) =
        (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (serving, device, created, invitation) = shared(serving_state.path(), "Plans", 48).await;
    let member = member_service(member_state.path(), device.clone()).await;
    member
        .workspaces()
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    let id = WorkspaceId::parse(&created.workspace).expect("a workspace id");
    member
        .workspaces()
        .wait_member_link(id)
        .await
        .expect("the member copy's link is up");
    member.shutdown().await;

    let laptop = owners_laptop();
    let deletion = tilo_server_protocol::ended::WorkspaceDeletion::signed(
        id,
        tilo_clock::unix_now_ns(),
        laptop.clone(),
        &SigningKey::from_bytes(&[5; 32]),
    )
    .expect("the owner's laptop signs the deletion");
    let host = super::super::tests::host_dispatch(serving.workspaces());
    invoke(
        &host,
        &laptop,
        host_request(
            DELETE_WORKSPACE,
            json!({ "workspace": created.workspace, "deletion": deletion.to_hex().unwrap() }),
        ),
    )
    .await
    .expect("the owner deletes their workspace");

    let member = member_service(member_state.path(), device).await;
    let mut standing = member.workspaces().member_standing();
    let workspace = created.workspace.clone();
    let stood = *tilo_test_env::within(
        "the member's copy stands as the host's answer makes it",
        standing.wait_for(|standing| {
            standing.get(&workspace).is_some_and(|stood| {
                matches!(
                    stood,
                    Status::NotAdmitted | Status::Deleted | Status::Removed
                )
            })
        }),
    )
    .await
    .expect("the copies' standing is followed")
    .get(&workspace)
    .expect("the copy stands");
    assert_eq!(
        stood,
        Status::Deleted,
        "the copy goes as deleted by its owner"
    );
    let copies = member.workspaces().clone();
    tilo_test_env::within("the copy is let go", async move {
        while copies.state(&workspace).await.is_some() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    member.shutdown().await;
    serving.shutdown().await;
}

/// An agent's delete of its person's workspace, even with a grant reaching all their workspaces,
/// waits for their yes and signs nothing: declined, nothing is deleted. Allowed on the host
/// itself, a device of the owner's own, the host deletes it and signs the deletion the members'
/// devices act on; the grant's own certificate signs nothing.
#[tokio::test]
async fn an_agents_delete_waits_for_its_persons_yes_and_their_device_signs_it() {
    use crate::workspaces::fixtures::{Answering, device_cert, host_operation_on, shared};
    use tilo_server_protocol::ended::{Ended, Endings};
    let serving_state = tempfile::tempdir().unwrap();
    let (serving, _, created, _) = shared(serving_state.path(), "Plans", 50).await;
    let workspaces = serving.workspaces();
    // Where the person's questions wait: their own workspace, which this device of theirs keeps.
    crate::workspaces::person_workspace::found_named_by_the_fixture(workspaces)
        .await
        .expect("the person's own workspace is founded here");
    let id = WorkspaceId::parse(&created.workspace).expect("a workspace id");
    let (_, agent) = device_cert(
        &SigningKey::from_bytes(&[1; 32]),
        "agent",
        tilo_user_identity::DeviceCapabilities::agent_grant(
            tilo_user_identity::AgentScope::AllWorkspaces,
        ),
    );
    let agents_caller = tilo_workspace_join::key_caller::caller_of_key_here(&agent);
    let host = super::super::tests::host_dispatch(workspaces);
    let delete = || host_request(DELETE_WORKSPACE, json!({ "workspace": created.workspace }));

    let declining = Answering::declining();
    let refused = host_operation_on(&host, &agent, &agents_caller, delete()).await;
    assert!(
        matches!(refused, Err(ActionCallError::ConfirmationRequired(_))),
        "the agent's delete waits for its person: {refused:?}"
    );
    let asked = declining.asked();
    assert_eq!(asked.len(), 1, "the person is asked once");
    assert!(asked[0].destructive, "they read that it cannot be undone");
    assert_eq!(
        asked[0].on.as_deref(),
        Some("Plans"),
        "they read which workspace goes"
    );
    assert_eq!(
        workspaces.workspace_name(id).await.as_deref(),
        Some("Plans"),
        "declined, the workspace stays"
    );
    let owner = SigningKey::from_bytes(&[1; 32]).verifying_key().to_bytes();
    assert!(
        workspaces.endings_for(owner).await.is_none(),
        "and nothing ended it"
    );

    let approve =
        agents_delete_approve(workspaces, &host, (&agent, &agents_caller), delete()).await;
    // Said yes on the host itself, a device of theirs: it signs the deletion.
    let on_the_host = Caller::authenticated(owner, workspaces.device_cert().device_public_key);
    crate::workspaces::fixtures::settled(workspaces.resolve_asked(&on_the_host, &approve))
        .await
        .expect("allowed, the delete goes on");
    tilo_test_env::within("the host deletes it", async {
        while workspaces.workspace_name(id).await.is_some() {
            tokio::task::yield_now().await;
        }
    })
    .await;
    let endings: Endings = postcard::from_bytes(
        &workspaces
            .endings_for(owner)
            .await
            .expect("the host keeps what ended the workspace for the people it had"),
    )
    .expect("what ended it reads");
    let Some(Ended::Deleted(deletion)) = endings.ended.into_iter().next() else {
        panic!("the workspace ended as deleted by its owner");
    };
    assert_eq!(
        &deletion.signer,
        workspaces.device_cert(),
        "the owner's device the person said yes on signed it, not the agent's grant"
    );
    deletion
        .verify(
            id,
            &owner,
            &RevocationList::new(),
            tilo_clock::unix_now_ns(),
        )
        .expect("it verifies against the owner's root");
    serving.shutdown().await;
}

/// A follow of a host operation that waits for its person waits until it moves: it is not
/// answered at once with what its follower already saw, so a caller following it on one thread
/// leaves that thread to the work that answers it. The person's yes wakes it.
#[tokio::test(flavor = "current_thread")]
async fn a_follow_of_a_call_that_waits_for_its_person_waits_for_it_to_move() {
    use crate::workspaces::fixtures::{device_cert, shared};
    use tilo_actions::remote::UpdateMark;
    let serving_state = tempfile::tempdir().unwrap();
    let (serving, _, created, _) = shared(serving_state.path(), "Plans", 50).await;
    let workspaces = serving.workspaces();
    crate::workspaces::person_workspace::found_named_by_the_fixture(workspaces)
        .await
        .expect("the person's own workspace is founded here");
    let (_, agent) = device_cert(
        &SigningKey::from_bytes(&[1; 32]),
        "agent",
        tilo_user_identity::DeviceCapabilities::agent_grant(
            tilo_user_identity::AgentScope::AllWorkspaces,
        ),
    );
    let agents_caller = tilo_workspace_join::key_caller::caller_of_key_here(&agent);
    let host = super::super::tests::host_dispatch(workspaces);
    let delete = host_request(DELETE_WORKSPACE, json!({ "workspace": created.workspace }));
    let invocation = delete.invocation;
    let approve = agents_delete_approve(workspaces, &host, (&agent, &agents_caller), delete).await;
    let provider = host.as_host(&agent);
    let waiting = provider
        .observe(&agents_caller, &invocation)
        .expect("the agent's delete is known to it");
    assert!(
        !waiting.is_terminal(),
        "it waits for its person: {waiting:?}"
    );
    let follow = tilo_action_calls::serve(
        &provider,
        &agents_caller,
        RemoteActionMessage::Observe {
            correlation: 1,
            invocation,
            wait_ms: Some(30_000),
            seen: Some(UpdateMark::of(&waiting.update)),
        },
    )
    .expect("the follow is served");
    let (sender, mut answered) = tokio::sync::oneshot::channel();
    follow.then(move |answer| {
        let _ = sender.send(answer);
    });
    // The host's own work runs on this one thread too: a follow answered at once would be
    // answered before the host had a turn.
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    assert!(
        matches!(
            answered.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Empty)
        ),
        "nothing moved, so the follow still waits"
    );
    let owner = SigningKey::from_bytes(&[1; 32]).verifying_key().to_bytes();
    let on_the_host = Caller::authenticated(owner, workspaces.device_cert().device_public_key);
    crate::workspaces::fixtures::settled(workspaces.resolve_asked(&on_the_host, &approve))
        .await
        .expect("allowed, the delete goes on");
    let moved = tilo_test_env::within("the yes wakes the follow", answered)
        .await
        .expect("the follow is answered")
        .expect("the follow answers");
    let RemoteActionMessage::Update {
        state: Some(state), ..
    } = moved
    else {
        panic!("the follow answers the call's state: {moved:?}");
    };
    assert_ne!(
        UpdateMark::of(&state.update),
        UpdateMark::of(&waiting.update),
        "it answers once the call moved"
    );
    serving.shutdown().await;
}

/// An agent's delete of its person's workspace, said yes to on a device other than its host's:
/// as a host that is none of the person's devices (a hosting provider's server), the host signs
/// nothing itself. The device they answer on signs the deletion with their yes, the host carries
/// it, and a member's copy goes as deleted by its owner. A key that is no device of theirs signs
/// none.
#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one yes answered on another device, carried, and its copy let go, in order"
)]
async fn a_yes_on_the_persons_device_signs_the_deletion_a_member_lets_go_on() {
    use crate::workspaces::fixtures::{device_cert, member_service, settled, shared};
    use crate::workspaces::sync::Status;
    use tilo_server_protocol::ended::{Ended, Endings};
    let (serving_state, member_state) =
        (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (serving, device, created, invitation) = shared(serving_state.path(), "Plans", 51).await;
    let workspaces = serving.workspaces();
    crate::workspaces::person_workspace::found_named_by_the_fixture(workspaces)
        .await
        .expect("the person's own workspace is founded here");
    let member = member_service(member_state.path(), device.clone()).await;
    member
        .workspaces()
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    let id = WorkspaceId::parse(&created.workspace).expect("a workspace id");
    member
        .workspaces()
        .wait_member_link(id)
        .await
        .expect("the member copy's link is up");
    member.shutdown().await;

    let (agent_key, agent) = device_cert(
        &SigningKey::from_bytes(&[1; 32]),
        "agent",
        tilo_user_identity::DeviceCapabilities::agent_grant(
            tilo_user_identity::AgentScope::AllWorkspaces,
        ),
    );
    let agents_caller = tilo_workspace_join::key_caller::caller_of_key_here(&agent);
    let host = super::super::tests::host_dispatch(workspaces);
    let delete = host_request(DELETE_WORKSPACE, json!({ "workspace": created.workspace }));
    let resolve = agents_delete_approve(workspaces, &host, (&agent, &agents_caller), delete).await;

    let owner = SigningKey::from_bytes(&[1; 32]).verifying_key().to_bytes();
    let laptop = owners_laptop();
    let answering = Caller::authenticated(owner, laptop.device_public_key);
    let asked = settled(workspaces.resolve_asked(&answering, &resolve)).await;
    let Err(ActionCallError::SignatureRequired(facts)) = asked else {
        panic!("the yes waits for the device it was said on to sign the deletion: {asked:?}");
    };
    let now = web_time::SystemTime::now();
    assert_eq!(
        tilo_peer_state::asked_signing::signed_again(&resolve, &facts, (&agent, &agent_key), now)
            .await
            .err()
            .as_deref(),
        Some(tilo_peer_state::asked_signing::NOT_A_DEVICE_OF_YOURS),
        "an agent's grant signs no deletion"
    );
    let signed = tilo_peer_state::asked_signing::signed_again(
        &resolve,
        &facts,
        (&laptop, &SigningKey::from_bytes(&[5; 32])),
        now,
    )
    .await
    .expect("the person's laptop signs the deletion with their yes");
    settled(workspaces.resolve_asked(&answering, &signed))
        .await
        .expect("signed, the yes lets the delete go on");
    tilo_test_env::within("the host deletes it", async {
        while workspaces.workspace_name(id).await.is_some() {
            tokio::task::yield_now().await;
        }
    })
    .await;
    let endings: Endings = postcard::from_bytes(
        &workspaces
            .endings_for(owner)
            .await
            .expect("the host keeps what ended the workspace for the people it had"),
    )
    .expect("what ended it reads");
    let Some(Ended::Deleted(deletion)) = endings.ended.into_iter().next() else {
        panic!("the workspace ended as deleted by its owner");
    };
    assert_eq!(
        deletion.signer, laptop,
        "the device the person said yes on signed it, not the host"
    );

    let member = member_service(member_state.path(), device).await;
    let mut standing = member.workspaces().member_standing();
    let workspace = created.workspace.clone();
    let stood = *tilo_test_env::within(
        "the member's copy stands as the host's answer makes it",
        standing.wait_for(|standing| {
            standing.get(&workspace).is_some_and(|stood| {
                matches!(
                    stood,
                    Status::NotAdmitted | Status::Deleted | Status::Removed
                )
            })
        }),
    )
    .await
    .expect("the copies' standing is followed")
    .get(&workspace)
    .expect("the copy stands");
    assert_eq!(
        stood,
        Status::Deleted,
        "the copy goes as deleted by its owner"
    );
    member.shutdown().await;
    serving.shutdown().await;
}

/// A host that asks the device a person said yes on to sign the deletion of a workspace other
/// than the one their card showed gets nothing signed.
#[tokio::test]
async fn a_yes_signs_no_deletion_of_a_workspace_its_card_did_not_show() {
    use crate::workspaces::fixtures::{device_cert, settled, shared};
    let serving_state = tempfile::tempdir().unwrap();
    let (serving, _, created, _) = shared(serving_state.path(), "Plans", 52).await;
    let workspaces = serving.workspaces();
    crate::workspaces::person_workspace::found_named_by_the_fixture(workspaces)
        .await
        .expect("the person's own workspace is founded here");
    let other = workspaces
        .create("Archive")
        .await
        .expect("the person has another workspace");
    let (_, agent) = device_cert(
        &SigningKey::from_bytes(&[1; 32]),
        "agent",
        tilo_user_identity::DeviceCapabilities::agent_grant(
            tilo_user_identity::AgentScope::AllWorkspaces,
        ),
    );
    let agents_caller = tilo_workspace_join::key_caller::caller_of_key_here(&agent);
    let host = super::super::tests::host_dispatch(workspaces);
    let delete = host_request(DELETE_WORKSPACE, json!({ "workspace": created.workspace }));
    let resolve = agents_delete_approve(workspaces, &host, (&agent, &agents_caller), delete).await;
    let owner = SigningKey::from_bytes(&[1; 32]).verifying_key().to_bytes();
    let laptop = owners_laptop();
    let answering = Caller::authenticated(owner, laptop.device_public_key);
    let asked = settled(workspaces.resolve_asked(&answering, &resolve)).await;
    let Err(ActionCallError::SignatureRequired(_)) = asked else {
        panic!("the yes waits for the device it was said on to sign the deletion: {asked:?}");
    };
    // The card showed "Plans"; the host names "Archive".
    let elsewhere = WorkspaceId::parse(&other.workspace).expect("a workspace id");
    let forged = tilo_actions::remote::SignFacts {
        workspace: other.workspace.clone(),
        governance: Vec::new(),
        change: tilo_server_protocol::ended::DeletionAsked {
            delete_workspace: elsewhere,
        }
        .change(),
    };
    assert_eq!(
        tilo_peer_state::asked_signing::signed_again(
            &resolve,
            &forged,
            (&laptop, &SigningKey::from_bytes(&[5; 32])),
            web_time::SystemTime::now(),
        )
        .await
        .err()
        .as_deref(),
        Some(tilo_peer_state::asked_signing::NOT_SHOWN),
        "nothing is signed for a workspace the card did not show"
    );
    assert!(
        workspaces.workspace_name(elsewhere).await.is_some()
            && workspaces.endings_for(owner).await.is_none(),
        "and nothing ended"
    );
    serving.shutdown().await;
}

/// An approved delete carries a deletion only as its own signature verifies: one an agent's
/// grant signed, one the owner's laptop is said to have signed with another key, and one of
/// another workspace, each slipped into the approve's arguments, are refused. Nothing is deleted,
/// nothing ends, and the member keeps its copy.
#[tokio::test]
async fn an_approve_carries_no_deletion_its_signature_does_not_make() {
    use crate::workspaces::fixtures::{approved, device_cert, member_service, shared};
    use tilo_server_protocol::ended::WorkspaceDeletion;
    let (serving_state, member_state) =
        (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (serving, device, created, invitation) = shared(serving_state.path(), "Plans", 53).await;
    let workspaces = serving.workspaces();
    let member = member_service(member_state.path(), device.clone()).await;
    member
        .workspaces()
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    let id = WorkspaceId::parse(&created.workspace).expect("a workspace id");
    member
        .workspaces()
        .wait_member_link(id)
        .await
        .expect("the member copy's link is up");
    let other = workspaces
        .create("Archive")
        .await
        .expect("another workspace");
    let elsewhere = WorkspaceId::parse(&other.workspace).expect("a workspace id");
    let (agent_key, agent) = device_cert(
        &SigningKey::from_bytes(&[1; 32]),
        "agent",
        tilo_user_identity::DeviceCapabilities::agent_grant(
            tilo_user_identity::AgentScope::AllWorkspaces,
        ),
    );
    let agents_caller = tilo_workspace_join::key_caller::caller_of_key_here(&agent);
    let (laptop, now) = (owners_laptop(), tilo_clock::unix_now_ns());
    let forged = [
        (
            "an agent's grant",
            WorkspaceDeletion::signed(id, now, agent.clone(), &agent_key),
        ),
        (
            "another key than the laptop's",
            WorkspaceDeletion::signed(id, now, laptop.clone(), &SigningKey::from_bytes(&[6; 32])),
        ),
        (
            "another workspace",
            WorkspaceDeletion::signed(elsewhere, now, laptop, &SigningKey::from_bytes(&[5; 32])),
        ),
    ];
    for (what, deletion) in forged {
        let deletion = deletion.unwrap().to_hex().unwrap();
        let arguments = json!({ "workspace": created.workspace, "deletion": deletion });
        let mut call = approved(&host_request(DELETE_WORKSPACE, arguments.clone()), "");
        if let Some(tilo_actions::remote::Confirmation::Asked(approval)) = &mut call.confirmation {
            approval.arguments = arguments.as_object().cloned().map(Box::new);
        }
        let answered = Box::pin(workspaces.invoke(None, &agents_caller, Some(&agent), &call)).await;
        assert!(
            matches!(answered, Err(ActionCallError::Refused { .. })),
            "a deletion signed by {what} is refused: {answered:?}"
        );
    }
    assert_eq!(
        workspaces.workspace_name(id).await.as_deref(),
        Some("Plans"),
        "nothing is deleted"
    );
    let owner = SigningKey::from_bytes(&[1; 32]).verifying_key().to_bytes();
    assert!(
        workspaces.endings_for(owner).await.is_none(),
        "nothing ended it"
    );
    assert!(
        member
            .workspaces()
            .state(&created.workspace)
            .await
            .is_some(),
        "the member keeps its copy"
    );
    member.shutdown().await;
    serving.shutdown().await;
}

/// `delete`, an agent's delete asked of `host` as `agent` on `caller`'s connection, waiting in
/// its asked record for its person: their approve of it, as `<record>#resolve` asks it.
async fn agents_delete_approve(
    workspaces: &crate::workspaces::Workspaces,
    host: &super::super::ServiceWorkspaceActions,
    (agent, caller): (&DeviceCert, &Caller),
    delete: InvokeRequest,
) -> InvokeRequest {
    use tilo_actions::remote::asked::{Offer, RESOLVE, Resolve};
    let first =
        crate::workspaces::fixtures::settled(host.as_host(agent).invoke(caller, delete.clone()))
            .await;
    assert!(
        matches!(&first, Ok(receipt) if !receipt.status.is_terminal()),
        "the agent's delete waits for its person: {first:?}"
    );
    let store = workspaces
        .asked_store()
        .expect("this host keeps what it asks");
    let record = delete.invocation.0.to_string();
    let at = tilo_test_env::within("the delete waits in its asked record", async {
        loop {
            if let Some(at) = store.record(&record) {
                return at;
            }
            tokio::task::yield_now().await;
        }
    })
    .await;
    // The person's device reads it to show them its card.
    assert!(
        store
            .waiting_in(&at.workspace)
            .iter()
            .any(|waiting| waiting.asked.record == at),
        "the person is shown the delete"
    );
    let Ok(Value::Object(approve)) = serde_json::to_value(Resolve {
        resolution: Offer::Approve,
        ..Resolve::default()
    }) else {
        panic!("an approve reads as arguments");
    };
    let mut resolve = super::super::tests::request("", RESOLVE, json!({}));
    resolve.target = RemoteActionTarget {
        provider: tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER.to_owned(),
        address: ActionAddress::new(&at.record, RESOLVE),
    };
    resolve.argument = tilo_actions::remote::InvokeArgument::Json(approve);
    resolve
}
