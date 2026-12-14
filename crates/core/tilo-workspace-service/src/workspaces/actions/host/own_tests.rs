//! Workspaces of people's own on a host that keeps them: anyone's device
//! asks, the ones they have answer every time, another is made for each name
//! with no bound on how many, the person administers each from their first
//! device on, and their workspaces share what the host gives them and keep no
//! more of their writes when it is full.

use ed25519_dalek::SigningKey;
use serde_json::{Value, json};
use std::sync::Arc;
use tilo_action_services::server_account::{self, NextStepKind, Reason, ServerAccount};
use tilo_actions::ActionAddress;

use tilo_actions::remote::asked::RecordRef;
use tilo_actions::remote::{
    ActionCallError, ActionProvider as _, Caller, CatalogueQuery, InvokeArgument, InvokeRequest,
    ReceiptStatus, RemoteActionTarget,
};
use tilo_server_protocol::workspaces::JoinReply;
use tilo_server_protocol::workspaces::{
    AdminRefusal, BRANCH_OWN_WORKSPACE, CREATE_OWN_WORKSPACE, CreatedWorkspace, DELETE_WORKSPACE,
    HOST_ACTIONS_PROVIDER, HOST_WORKSPACES_RESOURCE, WorkspacesRequest, administer_invoke,
};
use tilo_user_identity::{
    AgentScope, DeviceCapabilities, DeviceCert, RevocationList, prepare_minted_grant,
    sign_device_cert,
};
use tilo_workspace_join::Role;

use super::super::ServiceWorkspaceActions;
use super::super::tests::{Answering, answered, caller, settled};
use crate::workspaces::fixtures::list_itself_on_link;
use crate::workspaces::fixtures::{
    create_own, home_of, host_operation as invoke, host_operation_on as on_host, let_in, made_as,
    open_home as open, own_request,
};
use crate::workspaces::tests::{guest_device, hosting_device, test_host};
use crate::workspaces::{
    IssueInvitationRequest, MemberPlace, OwnWorkspaceOffer, WaitListSecrets, Workspaces,
};

use tilo_peer_state::fixture::{labelled_with, member_cert_with};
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

/// `device` enters `created` as the host answered it: by the invitation the host answered a key
/// that is no device of the person's (an agent's), within its certificate's scope, else by a row
/// it signs itself, as a page entering its person's workspace does.
async fn join(
    workspaces: &Workspaces,
    created: &CreatedWorkspace,
    (key, device): (&SigningKey, &DeviceCert),
) {
    match &created.invitation {
        Some(invitation) => {
            let issued = invitation.decode().unwrap();
            join_with(workspaces, issued.signed_invitation, (key, device)).await;
        }
        None => {
            workspaces
                .enter(&created.workspace.workspace, (device, key))
                .await
                .expect("the person's device enters what is theirs by its own row");
        }
    }
}

/// `device` redeems `invitation`, the signed bytes of one.
async fn join_with(
    workspaces: &Workspaces,
    invitation: Vec<u8>,
    (key, device): (&SigningKey, &DeviceCert),
) {
    let admitted = workspaces
        .admit_proven(
            invitation,
            (device.clone(), key),
            rand::random(),
            // As the page or shell joining says what its person is called.
            device.device_label.as_str(),
            None,
        )
        .await;
    assert!(
        matches!(admitted, JoinReply::Admitted { .. }),
        "{admitted:?}"
    );
}

/// How `person` stands in `workspace`: their role and whether they
/// administer it.
async fn access(
    workspaces: &Workspaces,
    workspace: &str,
    person: [u8; 32],
) -> Option<(Role, bool)> {
    workspaces
        .list()
        .await
        .into_iter()
        .find(|summary| summary.workspace == workspace)?
        .members
        .into_iter()
        .find(|member| member.root() == Some(person))
        .and_then(|member| Some((member.role?, member.administrator)))
}

#[tokio::test]
async fn a_plain_ask_on_the_computer_that_founds_the_persons_workspace_answers_that_one() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces();
    let host = super::super::tests::host_dispatch(workspaces);
    assert!(
        workspaces
            .offer_own_workspaces(OwnWorkspaceOffer::free("tilo.test"))
            .unwrap()
    );
    // The one own workspace of this device's person: the id their key names, which their daemon
    // founds and their session reads as their own.
    let own = tilo_server_protocol::servers::person_workspace_id(&owner.user_public_key);

    // A computer that holds their identity but not their workspace makes none: it says how to
    // add the computer from the device that founds it.
    let refused = create_own(&host, &owner, json!({})).await;
    assert!(
        matches!(
            &refused,
            Err(ActionCallError::Refused { reason })
                if reason == &crate::workspaces::person_workspace::not_held()
        ),
        "{refused:?}"
    );
    assert_eq!(
        workspaces.list().await.len(),
        0,
        "no workspace was made beside it"
    );

    // The device that made their identity founds it; a plain ask then answers that one.
    assert_eq!(
        crate::workspaces::person_workspace::found_named_by_the_fixture(workspaces).await,
        Ok(own.clone())
    );
    let asked = create_own(&host, &owner, json!({"language": "en-US"}))
        .await
        .unwrap();
    assert_eq!(asked.workspace.workspace, own);
    // Asking again answers it, and the computer made no second one beside it.
    let again = create_own(&host, &owner, json!({})).await.unwrap();
    assert_eq!(again.workspace.workspace, own);
    let made = workspaces.list().await;
    assert_eq!(made.len(), 1, "one own workspace, founded here: {made:?}");
    assert_eq!(made[0].workspace, own);
    server.shutdown().await;
}

/// A make this host's own code asks in process, before the host holds its person's own
/// workspace, founds nothing while that workspace has not said which device founds theirs. Once
/// it arrives and names this host, the make founds here.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_in_process_make_founds_nothing_before_the_persons_workspace_names_its_founder() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces();
    let host = super::super::tests::host_dispatch(workspaces);
    assert!(
        workspaces
            .offer_own_workspaces(OwnWorkspaceOffer::free("tilo.test"))
            .unwrap()
    );
    let in_process = crate::service::local_caller(&owner);
    let making = on_host(
        &host,
        &owner,
        &in_process,
        own_request(json!({"name": "Work"})),
    );
    let founding = async {
        // The make waits on the person's own workspace arriving, which nothing here brings
        // about but the founding below: until then it has made nothing.
        for _ in 0..20 {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            let made = workspaces.list().await;
            assert!(made.is_empty(), "nothing is founded before then: {made:?}");
        }
        crate::workspaces::person_workspace::found_named_by_the_fixture(workspaces).await
    };
    let (made, founded) = tokio::join!(making, founding);
    let own = founded.unwrap();
    let ReceiptStatus::Completed { output } = made.unwrap().status else {
        panic!("the make completes once the founder is known");
    };
    let created: CreatedWorkspace = serde_json::from_value(output.value.unwrap()).unwrap();
    assert_ne!(created.workspace.workspace, own);
    let state = workspaces
        .state(&created.workspace.workspace)
        .await
        .unwrap();
    assert_eq!(
        (state.governance().founder(), state.owner()),
        (Some(owner.device_public_key), owner.user_public_key),
        "the host founds it as the device the person's own workspace names"
    );
    server.shutdown().await;
}

#[tokio::test]
async fn a_person_let_in_gets_a_workspace_of_their_own_and_administers_it() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces();
    let host = super::super::tests::host_dispatch(workspaces);
    let (guest_key, guest) = guest_device();

    // A host that keeps none offers a stranger nothing.
    assert!(offered(&host, &guest, &caller(&guest)).await.is_empty());
    assert!(matches!(
        create_own(&host, &guest, json!({})).await,
        Err(ActionCallError::Refused { .. })
    ));

    assert!(
        workspaces
            .offer_own_workspaces(OwnWorkspaceOffer::free("tilo.test"))
            .unwrap()
    );
    let home = home_of(workspaces).await;
    let_in(workspaces, &home, guest.user_public_key).await;
    let mut offers = offered(&host, &guest, &caller(&guest)).await;
    offers.sort();
    assert_eq!(
        offers,
        [
            tilo_server_protocol::workspaces::BRANCH_OWN_WORKSPACE,
            CREATE_OWN_WORKSPACE,
            DELETE_WORKSPACE,
            tilo_server_protocol::workspaces::LIST_WORKSPACES,
        ],
        "a stranger makes, branches, deletes and lists the workspaces of their own, and nothing \
         else"
    );
    let created = create_own(&host, &guest, json!({"name": "Ada's workspace"}))
        .await
        .unwrap();
    assert_eq!(created.workspace.name, "Ada's workspace");
    assert_eq!(
        workspaces.own_workspace_of(&guest.user_public_key),
        Some(created.workspace.workspace.clone())
    );
    // It is theirs: its governance names them its owner, and their device comes in by a row of
    // its own as the owner's, never as the Editor an invitation would make it.
    join(workspaces, &created, (&guest_key, &guest)).await;
    assert_eq!(
        access(
            workspaces,
            &created.workspace.workspace,
            guest.user_public_key
        )
        .await,
        Some((Role::Owner, true))
    );

    // Entering it by its id answers the same one, with no invitation.
    let entered = create_own(
        &host,
        &guest,
        json!({"workspace": created.workspace.workspace.clone()}),
    )
    .await
    .unwrap();
    assert_eq!(entered.workspace.workspace, created.workspace.workspace);
    assert_eq!(entered.workspace.name, "Ada's workspace");
    assert_eq!(entered.invitation, None);
    assert_eq!(
        workspaces
            .list()
            .await
            .iter()
            .filter(|summary| summary.workspace == created.workspace.workspace)
            .count(),
        1
    );

    // A workspace that is no one of theirs is refused, not made one of
    // theirs.
    let other = workspaces.create("Not yours").await.unwrap();
    let refused = create_own(&host, &guest, json!({"workspace": other.workspace.clone()}))
        .await
        .unwrap_err();
    assert!(
        matches!(refused, ActionCallError::Refused { .. }),
        "{refused:?}"
    );

    // Someone else gets their own; the server's own workspaces are no one's.
    let (_, stranger) = guest_device();
    let_in(workspaces, &home, stranger.user_public_key).await;
    let theirs = create_own(&host, &stranger, json!({"name": "Theirs"}))
        .await
        .unwrap();
    assert_eq!(theirs.workspace.name, "Theirs");
    assert_ne!(theirs.workspace.workspace, created.workspace.workspace);
    server.shutdown().await;
}

/// How many workspaces of their own one person is given in one test: enough
/// that a create or a listing that walked the ones they keep would show.
const MANY: usize = 24;

#[tokio::test]
async fn a_person_may_keep_many_workspaces_of_their_own_and_they_stay_quick() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces().clone();
    let home = open(&workspaces).await;
    let host = super::super::tests::host_dispatch(&workspaces);
    let (_, guest) = guest_device();
    let_in(&workspaces, &home, guest.user_public_key).await;
    let mut made = Vec::new();
    let listed_before = workspaces.own_directory_listings();
    for number in 0..MANY {
        let created = create_own(
            &host,
            &guest,
            json!({"name": format!("Workspace {number}")}),
        )
        .await
        .unwrap();
        made.push(created.workspace.workspace);
    }
    assert_eq!(
        workspaces.own_workspaces_of(&guest.user_public_key),
        made,
        "there is no bound on how many workspaces of their own a person keeps"
    );
    // What a create costs does not grow with the workspaces on the host: it
    // reads none of them, so their last costs what their first did.
    assert_eq!(
        workspaces.own_directory_listings(),
        listed_before,
        "making one of a person's workspaces reads none of the server's"
    );
    // Their listing names every one, and is looked up by their own workspaces
    // rather than by reading the ones the host keeps.
    let mut ask = own_request(json!({}));
    ask.target.address.action = tilo_server_protocol::workspaces::LIST_WORKSPACES.into();
    let listed: Vec<tilo_server_protocol::workspaces::WorkspaceListing> =
        serde_json::from_value(invoke(&host, &guest, ask).await.unwrap()).unwrap();
    assert_eq!(listed.len(), MANY, "{listed:?}");
    assert!(
        listed.iter().all(|one| made.contains(&one.workspace)),
        "a listing names the workspaces of their own"
    );
    assert_eq!(
        workspaces.own_directory_listings(),
        listed_before,
        "listing their own reads none of the workspaces the host keeps"
    );
    // Their account read measures every one in a single pass over the
    // records directory, not one pass per workspace.
    let measured_before = workspaces.own_directory_listings();
    let account = workspaces.own_account(&guest.user_public_key).unwrap();
    assert_eq!(
        workspaces.own_directory_listings() - measured_before,
        1,
        "their account read lists the workspaces directory once for all {MANY}"
    );
    let subscription = account.subscription.unwrap();
    assert_eq!(subscription.usage.workspaces.len(), MANY);
    assert_eq!(
        subscription.limits.unwrap().max_workspaces,
        None,
        "how many of their own a person may keep is unbounded"
    );
    // The file that says whose each of them is holds every one, one rewrite
    // per workspace made.
    let index = dir.path().join("workspaces/own-workspaces.json");
    let kept: serde_json::Value = serde_json::from_slice(&std::fs::read(&index).unwrap()).unwrap();
    assert_eq!(
        kept[&hex::encode(guest.user_public_key)]
            .as_array()
            .map(Vec::len),
        Some(MANY)
    );
    eprintln!(
        "{MANY} workspaces of their own: made, listed and read with no pass over the server's resources; whose-names file {} bytes",
        std::fs::metadata(&index).unwrap().len()
    );
    server.shutdown().await;
}

/// A plain ask for the person's own workspace, from two of their devices in the same moment,
/// answers both the one at the id their key names, kept here: nothing is made for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plain_ask_answers_the_person_workspace_kept_here() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces().clone();
    let home = open(&workspaces).await;
    let actions = super::super::tests::host_dispatch(&workspaces);
    let root = SigningKey::from_bytes(&rand::random());
    let person = root.verifying_key().to_bytes();
    let_in(&workspaces, &home, person).await;
    let own = tilo_action_policy::roles::person_workspace_id(&person);
    let phone = certified(
        &root,
        &SigningKey::from_bytes(&rand::random()),
        DeviceCapabilities::member(),
    );
    let site = workspaces.device_cert().device_public_key;
    let word = ed25519_dalek::Signer::sign(
        &root,
        &tilo_server_protocol::workspaces::root_here_statement(&person, &site, 0),
    );
    let kept = create_own(
        &actions,
        &phone,
        json!({"root_here": hex::encode(word.to_bytes())}),
    );
    kept.await
        .expect("their own workspace is kept here on their root's word");
    let laptop = certified(
        &root,
        &SigningKey::from_bytes(&rand::random()),
        DeviceCapabilities::member(),
    );
    let (one, two) = tokio::join!(
        create_own(&actions, &phone, json!({})),
        create_own(&actions, &laptop, json!({})),
    );
    let (one, two) = (one.unwrap(), two.unwrap());
    assert_eq!(one.workspace.workspace, own, "their own workspace answers");
    assert_eq!(two.workspace.workspace, own, "to both of their devices");
    assert!(
        workspaces.own_workspaces_of(&person).is_empty(),
        "nothing was made for the ask"
    );
    server.shutdown().await;
}

#[tokio::test]
async fn the_account_read_lists_every_workspace_of_their_own_with_no_bound_on_how_many() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces().clone();
    let home = open(&workspaces).await;
    let host = super::super::tests::host_dispatch(&workspaces);
    let (_, guest) = guest_device();
    let_in(&workspaces, &home, guest.user_public_key).await;
    let first = create_own(&host, &guest, json!({"name": "Work"}))
        .await
        .unwrap();
    let second = create_own(&host, &guest, json!({"name": "Side project"}))
        .await
        .unwrap();
    let mut read = super::super::tests::request("", server_account::ACCOUNT, json!({}));
    read.target = server_account::target(server_account::ACCOUNT);
    let account: ServerAccount =
        serde_json::from_value(invoke(&host, &guest, read).await.unwrap()).unwrap();
    let subscription = account.subscription.unwrap();
    assert_eq!(account.server, "tilo.test");
    assert_eq!(subscription.account, hex::encode(guest.user_public_key));
    assert_eq!(
        subscription.limits.unwrap().max_workspaces,
        None,
        "no bound on how many workspaces of their own a person keeps"
    );
    assert_eq!(account.plans[0].limits.max_workspaces, None);
    let listed: Vec<&str> = subscription
        .usage
        .workspaces
        .iter()
        .map(|usage| usage.workspace.as_str())
        .collect();
    assert_eq!(
        listed,
        [
            first.workspace.workspace.as_str(),
            second.workspace.workspace.as_str()
        ]
    );
    assert_eq!(
        subscription.usage.stored_bytes(),
        subscription
            .usage
            .workspaces
            .iter()
            .map(|usage| usage.stored_bytes)
            .sum::<u64>()
    );
    assert!(subscription.usage.stored_bytes() > 0);
    server.shutdown().await;
}

#[tokio::test]
async fn a_plan_sets_the_storage_a_persons_own_workspaces_keep() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces().clone();
    let home = open(&workspaces).await;
    let (_, guest) = guest_device();
    let_in(&workspaces, &home, guest.user_public_key).await;
    let plan = tilo_action_services::server_account::PlanOffer {
        id: "pro".into(),
        name: "Pro".into(),
        price: None,
        limits: tilo_action_services::server_account::Limits {
            storage_bytes: Some(2_000_000_000),
            ..tilo_action_services::server_account::Limits::default()
        },
    };
    assert!(workspaces.set_own_plan(&guest.user_public_key, plan));
    let account = workspaces.own_account(&guest.user_public_key).unwrap();
    assert_eq!(account.plans[0].id, "pro");
    assert_eq!(
        account.plans[0].limits.storage_bytes,
        Some(2_000_000_000),
        "their plan's storage, not the host's ten gigabytes"
    );
    let limits = account.subscription.unwrap().limits.unwrap();
    assert_eq!(limits.storage_bytes, Some(2_000_000_000));
    assert_eq!(limits.max_workspaces, None);
    // A stranger is on the host's own storage.
    let (_, stranger) = guest_device();
    assert_eq!(
        workspaces
            .own_account(&stranger.user_public_key)
            .unwrap()
            .plans[0]
            .limits
            .storage_bytes,
        Some(OwnWorkspaceOffer::DEFAULT_STORAGE_BYTES)
    );
    server.shutdown().await;
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one shared budget, followed from what each keeps to what neither may keep"
)]
async fn their_workspaces_of_their_own_share_the_storage_the_server_gives_them() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces().clone();
    let home = open(&workspaces).await;
    let host = super::super::tests::host_dispatch(&workspaces);
    let (_, guest) = guest_device();
    let_in(&workspaces, &home, guest.user_public_key).await;
    let first = create_own(&host, &guest, json!({"name": "Work"}))
        .await
        .unwrap();
    let second = create_own(&host, &guest, json!({"name": "Side project"}))
        .await
        .unwrap();
    // What each of them is measured to keep: the file a workspace is made of
    // is written as the server settles it, so one still on its way is measured
    // 0 until it lands.
    let kept = |workspace: &str| {
        workspaces
            .own_account(&guest.user_public_key)
            .and_then(|account| account.subscription)
            .and_then(|subscription| {
                subscription
                    .usage
                    .workspaces
                    .into_iter()
                    .find(|usage| usage.workspace == workspace)
            })
            .map_or(0, |usage| usage.stored_bytes)
    };
    let [one, two] = tilo_test_env::within("both workspaces to be measured", async {
        loop {
            let (one, two) = (
                kept(&first.workspace.workspace),
                kept(&second.workspace.workspace),
            );
            if one > 0 && two > 0 {
                break [one, two];
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    // What the two keep is measured on the disk, and the file a workspace is
    // made of is written as the server settles it: a write still on its way
    // when the account was read lands after it. The budget is set against the
    // size they come to once no write is on its way, which is the size every
    // read of the account finds from then on.
    let settled = |limit: Option<u64>| {
        let workspaces = workspaces.clone();
        let person = guest.user_public_key;
        let workspace = first.workspace.workspace.clone();
        async move {
            let plan = tilo_action_services::server_account::PlanOffer {
                limits: tilo_action_services::server_account::Limits {
                    storage_bytes: limit,
                    ..tilo_action_services::server_account::Limits::default()
                },
                ..tilo_action_services::server_account::PlanOffer::default()
            };
            assert!(workspaces.set_own_plan(&person, plan));
            // Measured afresh while they are over what the plan allows: the
            // latest write is in the number before it is taken, and the number
            // counts only once no further write changes it.
            let mut last = None;
            let mut steady = 0;
            for _ in 0..200 {
                let refused = workspaces
                    .storage_refusal(&workspace)
                    .expect("they are over the plan they were given");
                let Reason::StorageFull { used_bytes, .. } = refused.reason else {
                    panic!("{refused:?}");
                };
                steady = if last == Some(used_bytes) {
                    steady + 1
                } else {
                    0
                };
                if steady == 3 {
                    return used_bytes;
                }
                last = Some(used_bytes);
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            panic!("the workspaces' size never stood still: {last:?}");
        }
    };
    // A byte is under both: measuring afresh twice over, what the two keep is
    // what no further write changes.
    let total = settled(Some(1)).await;
    assert!(one < total && two < total, "{one} {two} {total}");
    // Room for all but the last byte of what the two take between them: what
    // they share is full while neither alone would be.
    let plan = tilo_action_services::server_account::PlanOffer {
        limits: tilo_action_services::server_account::Limits {
            storage_bytes: Some(total - 1),
            ..tilo_action_services::server_account::Limits::default()
        },
        ..tilo_action_services::server_account::PlanOffer::default()
    };
    assert!(workspaces.set_own_plan(&guest.user_public_key, plan));
    let full = workspaces
        .storage_refusal(&first.workspace.workspace)
        .expect("the two together have no room left");
    let Reason::StorageFull {
        limit_bytes,
        used_bytes,
    } = full.reason
    else {
        panic!("{full:?}");
    };
    assert_eq!(limit_bytes, total - 1);
    // Either of them alone is under the plan: only what the two keep between
    // them fills it. (A write that lands after the plan is set may take them
    // further over, so this is no exact number.)
    assert!(
        used_bytes >= limit_bytes,
        "{used_bytes} B kept of {limit_bytes} B shared"
    );
    let theirs = workspaces
        .storage_refusal(&second.workspace.workspace)
        .expect("either of them is refused while they share a full budget");
    assert!(matches!(theirs.reason, Reason::StorageFull { .. }));
    // Another person's own workspace keeps its own budget whole.
    let (_, stranger) = guest_device();
    let_in(&workspaces, &home, stranger.user_public_key).await;
    let other = create_own(&host, &stranger, json!({"name": "Home"}))
        .await
        .unwrap();
    assert_eq!(workspaces.storage_refusal(&other.workspace.workspace), None);
    server.shutdown().await;
}

/// A site keeping workspaces of people's own, one person it let in, and the dispatch of its own
/// operations, which an agent of that person asks.
struct Site {
    dir: tempfile::TempDir,
    server: crate::workspaces::fixtures::TestHost,
    owner: DeviceCert,
    host: ServiceWorkspaceActions,
    root: SigningKey,
    /// The site's device keys.
    keys: Arc<crate::workspaces::fixtures::TestGroupKeys>,
}

impl Site {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = hosting_device();
        let keys = Arc::new(crate::workspaces::fixtures::TestGroupKeys::default());
        let server = crate::workspaces::fixtures::test_host_holding(
            dir.path(),
            &key,
            &owner,
            Arc::clone(&keys),
        )
        .await;
        let home = open(server.workspaces()).await;
        let host = super::super::tests::host_dispatch(server.workspaces());
        let root = SigningKey::from_bytes(&rand::random());
        let_in(server.workspaces(), &home, root.verifying_key().to_bytes()).await;
        Self {
            dir,
            server,
            owner,
            host,
            root,
            keys,
        }
    }

    fn parts(&self) -> (&Workspaces, &ServiceWorkspaceActions, &SigningKey, [u8; 32]) {
        let person = self.root.verifying_key().to_bytes();
        (self.server.workspaces(), &self.host, &self.root, person)
    }

    /// The person's own workspace, which a key they made for their programs made and entered.
    async fn own_workspace(&self) -> (String, SigningKey, DeviceCert) {
        let signing = SigningKey::from_bytes(&rand::random());
        let key = certified(&self.root, &signing, DeviceCapabilities::server_key_grant());
        let created = create_own(&self.host, &key, json!({"name": "Home"}))
            .await
            .unwrap();
        join(self.server.workspaces(), &created, (&signing, &key)).await;
        (created.workspace.workspace, signing, key)
    }

    /// The site's own operations, as a device's session asks them.
    fn operations(&self) -> crate::app_serving::HostOperations {
        crate::app_serving::HostOperations::new(
            std::sync::Arc::new(super::super::HostActionServer {
                governance: self.host.clone(),
                apps: None,
            }),
            std::sync::Arc::new(std::sync::RwLock::new(RevocationList::new())),
            self.server.workspaces().downgrade(),
        )
    }
}

/// `request`, signed by the key `signing` that `cert` certifies, as a device signs its call.
fn signed(mut request: InvokeRequest, cert: &DeviceCert, signing: &SigningKey) -> InvokeRequest {
    let now = tilo_clock::unix_now_ns();
    let signature =
        tilo_server_protocol::invocation::sign_invocation_now("", &request, cert, signing, now);
    request.signed = Some(Box::new(signature.expect("the key signs its call")));
    request
}

/// A grant `root`'s person signed for `key`, with `capabilities`, good for an hour from `now`.
fn grant_of(
    root: &SigningKey,
    key: &SigningKey,
    capabilities: DeviceCapabilities,
    now: u64,
) -> DeviceCert {
    let mut cert = DeviceCert {
        user_public_key: root.verifying_key().to_bytes(),
        device_public_key: key.verifying_key().to_bytes(),
        device_label: "agent".into(),
        capabilities,
        issued_at_ns: now,
        expires_at_ns: now.checked_add(3_600_000_000_000),
        signature: [0; 64],
        issuer: None,
    };
    sign_device_cert(&mut cert, root).unwrap();
    cert
}

/// A key its person made for their own programs founds their own workspace at a server, as they
/// do themselves from a page.
#[tokio::test]
async fn a_persons_own_key_founds_their_persons_workspace_at_a_server() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces();
    // Nobody answers: the grant's own scope, which its person signed, is their yes to making a
    // workspace.
    let home = open(workspaces).await;
    let host = super::super::tests::host_dispatch(workspaces);
    let root = SigningKey::from_bytes(&rand::random());
    let_in(workspaces, &home, root.verifying_key().to_bytes()).await;
    let now = tilo_clock::unix_now_ns();
    let grant_key = SigningKey::from_bytes(&rand::random());
    let grant = |capabilities| grant_of(&root, &grant_key, capabilities, now);
    // A grant for one workspace asks for no other than its own.
    let narrow = grant(DeviceCapabilities::agent_grant(AgentScope::Workspace(
        [7; 16],
    )));
    assert!(matches!(
        create_own(
            &host,
            &narrow,
            json!({"workspace": "08080808-0808-4808-8808-080808080808"})
        )
        .await,
        Err(ActionCallError::Refused { .. })
    ));
    let all = grant(DeviceCapabilities::server_key_grant());
    // The key asks as its session makes it: its person's program.
    let agent = as_key(&all);
    let receipt = on_host(&host, &all, &agent, own_request(json!({"name": "Home"})))
        .await
        .unwrap();
    let ReceiptStatus::Completed { output } = receipt.status else {
        panic!("the key's person's own workspace is made: {receipt:?}");
    };
    let created: CreatedWorkspace = serde_json::from_value(output.value.unwrap()).unwrap();
    // The grant enters it by a row of its own, as any new device of the person's does.
    join(workspaces, &created, (&grant_key, &all)).await;
    assert_eq!(
        access(
            workspaces,
            &created.workspace.workspace,
            root.verifying_key().to_bytes()
        )
        .await,
        Some((Role::Owner, true)),
        "its person owns their own workspace"
    );
    // A key the grant mints for that workspace alone redeems the person's
    // invitation the grant asks for, as the grant did.
    let again = on_host(
        &host,
        &all,
        &agent,
        own_request(json!({"workspace": created.workspace.workspace.clone()})),
    )
    .await
    .unwrap();
    let ReceiptStatus::Completed { output } = again.status else {
        panic!("the grant asks again: {again:?}");
    };
    let again: CreatedWorkspace = serde_json::from_value(output.value.unwrap()).unwrap();
    let minted_key = SigningKey::from_bytes(&rand::random());
    let mut minted = prepare_minted_grant(
        &all,
        minted_key.verifying_key().to_bytes(),
        hex::decode(created.workspace.workspace.replace('-', ""))
            .unwrap()
            .try_into()
            .unwrap(),
        "minted",
        now,
        now + 60_000_000_000,
    );
    sign_device_cert(&mut minted, &grant_key).unwrap();
    join(workspaces, &again, (&minted_key, &minted)).await;
    // Listing answers the grant's person only their own workspace, not the
    // host's others.
    workspaces.create("Someone else's").await.unwrap();
    let mut list = own_request(json!({}));
    list.target.address.action = tilo_server_protocol::workspaces::LIST_WORKSPACES.into();
    let listed = on_host(&host, &all, &agent, list).await.unwrap();
    let ReceiptStatus::Completed { output } = listed.status else {
        panic!("the grant lists: {listed:?}");
    };
    let listed: Vec<Value> = serde_json::from_value(output.value.unwrap()).unwrap();
    assert_eq!(listed.len(), 1, "{listed:?}");
    server.shutdown().await;
}

/// What `request`, asked by `cert`'s key on `host`, answers at once: refused, or how it stands
/// once it is asked.
async fn asked_by(
    host: &ServiceWorkspaceActions,
    cert: &DeviceCert,
    request: InvokeRequest,
) -> Result<tilo_actions::InvocationUpdate, ActionCallError> {
    let invocation = request.invocation;
    let request = signed_by_its_agent(request, cert);
    settled(host.as_host(cert).invoke(&as_key(cert), request)).await?;
    Ok(host
        .as_host(cert)
        .observe(&as_key(cert), &invocation)
        .expect("the host follows the call")
        .update)
}

/// The record `update` says its call waits in for a device that keeps its person's root, as
/// `workspaces` keeps it there.
async fn kept_at_root(
    workspaces: &Workspaces,
    update: &tilo_actions::InvocationUpdate,
) -> tilo_actions::remote::asked::KeptAsk {
    let at = RecordRef::waited_in(update).unwrap_or_else(|| panic!("it waits: {update:?}"));
    // Written into the workspace's record a moment after the call answered that it waits.
    let kept = tilo_test_env::within(
        "the record is kept in the workspace the key reaches",
        async {
            loop {
                if let Some(kept) = workspaces
                    .asked_record(&at.workspace, update.invocation())
                    .await
                {
                    return kept;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        },
    )
    .await;
    assert_eq!(kept.dispatch, tilo_actions::remote::asked::AT_ROOT);
    kept
}

/// How `invocation`, asked by `cert`'s key on `host`, ends.
async fn ended(
    host: &ServiceWorkspaceActions,
    cert: &DeviceCert,
    invocation: tilo_actions::InvocationId,
) -> tilo_actions::InvocationUpdate {
    tilo_test_env::within("the call ends", async {
        loop {
            let state = host
                .as_host(cert)
                .observe(&as_key(cert), &invocation)
                .expect("the host follows the call");
            if state.is_terminal() {
                return state.update;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
}

/// The question the device that keeps the person's root took in for `at`, once it has.
async fn taken_in(workspaces: &Workspaces, at: &RecordRef) -> tilo_actions::remote::asked::KeptAsk {
    let store = workspaces.asked_store().unwrap();
    tilo_test_env::within(
        "the device that keeps the root takes the question in",
        async {
            loop {
                if let Some(kept) = store.kept_ask(at) {
                    return kept;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        },
    )
    .await
}

/// The person `person` answers the question at `at` on `device` with `resolution`, picking
/// `chosen`.
async fn answer_at_root(
    workspaces: &Workspaces,
    (person, device): ([u8; 32], [u8; 32]),
    at: &RecordRef,
    (resolution, chosen): (tilo_actions::remote::asked::Offer, Vec<usize>),
) -> Result<(), ActionCallError> {
    let store = workspaces.asked_store().unwrap();
    settled(store.resolve(
        at,
        &Caller::authenticated(person, device),
        &tilo_actions::remote::asked::Resolve {
            resolution,
            chosen,
            ..tilo_actions::remote::asked::Resolve::default()
        },
    ))
    .await
}

/// The keys of the grants [`held_to`] made, by their certificate's key: what an agent signs its
/// calls with.
static HELD_KEYS: std::sync::Mutex<std::collections::BTreeMap<[u8; 32], SigningKey>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// A grant of `root`'s person for one workspace, `workspace`.
fn held_to(root: &SigningKey, workspace: &str) -> DeviceCert {
    let key = SigningKey::from_bytes(&rand::random());
    let cert = certified(
        root,
        &key,
        DeviceCapabilities::agent_grant(AgentScope::parse(workspace).unwrap()),
    );
    HELD_KEYS
        .lock()
        .unwrap()
        .insert(cert.device_public_key, key);
    cert
}

/// `request`, signed by the key of `cert` where [`held_to`] made it, as an agent signs its call.
fn signed_by_its_agent(request: InvokeRequest, cert: &DeviceCert) -> InvokeRequest {
    let key = HELD_KEYS
        .lock()
        .unwrap()
        .get(&cert.device_public_key)
        .cloned();
    match key {
        Some(key) => signed(request, cert, &key),
        None => request,
    }
}

/// What a site shows the person of where a workspace it keeps for their root will live.
fn site_facts(asked: &tilo_actions::remote::asked::AskedFacts) -> Vec<String> {
    asked
        .facts
        .iter()
        .filter(|fact| fact.label == "Kept at" || fact.label == "Address")
        .map(|fact| format!("{}: {}", fact.label, fact.value))
        .collect()
}

/// A key whose grant reaches one workspace asks a site for more than that: a new workspace,
/// named and labelled, or another workspace of its person's to enter. The site founds nothing:
/// it keeps each for a device that keeps the person's root, in the workspace the key reaches,
/// asking what the key asked, labels and entry among it, and naming itself, as its device was
/// certified, and its signed address as where a new workspace will live.
#[tokio::test]
async fn an_agents_make_beyond_its_grant_waits_at_a_site_for_its_persons_root() {
    let site = Site::new().await;
    let (workspaces, host, root, person) = site.parts();
    let (kept, own_key, own) = site.own_workspace().await;
    let narrow = held_to(root, &kept);

    let more = json!({"name": "More", "labels": {"customer": "c-1"}});
    let waits = asked_by(host, &narrow, own_request(more)).await.unwrap();
    let asked = kept_at_root(workspaces, &waits).await;
    assert_eq!(
        asked.at.workspace, kept,
        "kept in the workspace the key reaches"
    );
    for (label, value) in [("name", "More"), ("labels: customer", "c-1")] {
        let fact = tilo_actions::remote::asked::Fact::new(label, value);
        assert!(asked.facts.facts.contains(&fact), "{:?}", asked.facts);
    }
    let shown = site_facts(&asked.facts);
    assert_eq!(shown.len(), 2, "{shown:?}");
    assert_eq!(shown[0], "Kept at: home");
    assert!(
        shown[1].starts_with(&format!(
            "Address: {}",
            hex::encode(site.owner.device_public_key)
        )),
        "{shown:?}"
    );
    assert_eq!(
        asked.facts.choices,
        vec![crate::workspaces::at_root::let_work("key")],
        "the person may let the key work in it"
    );
    assert_eq!(
        workspaces.own_workspaces_of(&person),
        vec![kept.clone()],
        "nothing is founded at the site"
    );

    // Another workspace of the person's, which the key does not reach: entering it is the yes
    // itself, with no choice beside it.
    let second = create_own(host, &own, json!({"name": "Second"}))
        .await
        .unwrap()
        .workspace
        .workspace;
    let _ = own_key;
    let enters = asked_by(host, &narrow, own_request(json!({"workspace": second})))
        .await
        .unwrap();
    let entry = kept_at_root(workspaces, &enters).await;
    assert!(
        entry
            .facts
            .facts
            .iter()
            .any(|fact| fact.label == "workspace" && fact.value.contains(&second)),
        "the entry is shown: {:?}",
        entry.facts
    );
    assert!(entry.facts.choices.is_empty(), "{:?}", entry.facts);
    site.server.shutdown().await;
}

/// On the device that founds its person's workspaces, a key whose grant reaches one asks the
/// same way, and waits there for the person's root this device keeps. Their yes founds it
/// there once, owned by them and labelled as asked, and lets the key in only where they picked
/// that; a second yes finds it answered, a no makes nothing, and the next ask asks again.
#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one ask read top to bottom: the question, the yes that makes it, a second yes, a no"
)]
async fn an_agents_make_on_its_persons_device_is_made_once_on_their_yes() {
    let site = Site::new().await;
    let (workspaces, host, _, _) = site.parts();
    workspaces
        .serve_at_root(Arc::new(crate::workspaces::fixtures::RootIn(
            SigningKey::from_bytes(&[1; 32]),
        )))
        .unwrap();
    // It founded its person's own workspace, so it founds the ones they make here too.
    crate::workspaces::person_workspace::found_named_by_the_fixture(workspaces)
        .await
        .expect("the site founds its person's own workspace");
    let (owner, here) = (&site.owner, site.owner.user_public_key);
    let reached = create_own(host, owner, json!({"name": "Home"}))
        .await
        .unwrap();
    let narrow = held_to(
        &SigningKey::from_bytes(&[1; 32]),
        &reached.workspace.workspace,
    );
    let at_root = (here, owner.device_public_key);

    let more = json!({"name": "More", "labels": {"customer": "c-1"}});
    let waits = asked_by(host, &narrow, own_request(more.clone()))
        .await
        .unwrap();
    let invocation = waits.invocation();
    let asked = kept_at_root(workspaces, &waits).await;
    let question = taken_in(workspaces, &asked.at).await;
    assert_eq!(site_facts(&question.facts)[0], "Kept at: home");
    answer_at_root(
        workspaces,
        at_root,
        &asked.at,
        (
            tilo_actions::remote::asked::Offer::Approve,
            vec![crate::workspaces::at_root::LET_WORK],
        ),
    )
    .await
    .unwrap();
    let made = ended(host, &narrow, invocation).await;
    let tilo_actions::InvocationUpdate::Succeeded { output, .. } = made else {
        panic!("their yes makes it: {made:?}");
    };
    let answered = output.value.unwrap();
    let created: CreatedWorkspace = serde_json::from_value(answered.clone()).unwrap();
    let workspace = created.workspace.workspace;
    assert_eq!(created.workspace.name, "More");
    assert_eq!(
        workspaces
            .state(&workspace)
            .await
            .unwrap()
            .governance()
            .founder(),
        Some(owner.device_public_key),
        "founded on the person's device"
    );
    assert!(workspaces.owns(&here, &workspace));
    assert_eq!(
        workspaces
            .labels_of(&workspace)
            .get("customer")
            .map(String::as_str),
        Some("c-1")
    );
    assert!(created.invitation.is_some(), "the key is let in, as picked");
    let grant: DeviceCert = serde_json::from_value(answered["grant"].clone()).unwrap();
    assert_eq!(grant.device_public_key, narrow.device_public_key);
    assert!(
        grant
            .capabilities
            .agent
            .as_ref()
            .is_some_and(|scope| scope.reaches(&workspace))
    );
    assert!(
        answer_at_root(
            workspaces,
            at_root,
            &asked.at,
            (tilo_actions::remote::asked::Offer::Approve, Vec::new())
        )
        .await
        .is_err(),
        "a second yes finds it answered"
    );
    assert_eq!(
        narrow.capabilities.agent,
        AgentScope::parse(&reached.workspace.workspace),
        "the key's own grant is as it was"
    );

    // The next asks again; a yes that picks nothing makes it and lets the key in nowhere.
    let again = asked_by(host, &narrow, own_request(json!({"name": "Plain"})))
        .await
        .unwrap();
    let asked = kept_at_root(workspaces, &again).await;
    taken_in(workspaces, &asked.at).await;
    answer_at_root(
        workspaces,
        at_root,
        &asked.at,
        (tilo_actions::remote::asked::Offer::Approve, Vec::new()),
    )
    .await
    .unwrap();
    let made = ended(host, &narrow, again.invocation()).await;
    let tilo_actions::InvocationUpdate::Succeeded { output, .. } = made else {
        panic!("their yes makes it: {made:?}");
    };
    let answered = output.value.unwrap();
    let created: CreatedWorkspace = serde_json::from_value(answered.clone()).unwrap();
    assert!(created.invitation.is_none() && answered.get("grant").is_none());

    // A no makes nothing.
    let before = workspaces.own_workspaces_of(&here).len();
    let declined = asked_by(host, &narrow, own_request(json!({"name": "Not this one"})))
        .await
        .unwrap();
    let asked = kept_at_root(workspaces, &declined).await;
    taken_in(workspaces, &asked.at).await;
    answer_at_root(
        workspaces,
        at_root,
        &asked.at,
        (tilo_actions::remote::asked::Offer::Decline, Vec::new()),
    )
    .await
    .unwrap();
    let no = ended(host, &narrow, declined.invocation()).await;
    assert!(
        matches!(&no, tilo_actions::InvocationUpdate::Cancelled { message, .. }
            if message.as_deref() == Some(tilo_actions::remote::asked::DECLINED)),
        "{no:?}"
    );
    assert_eq!(workspaces.own_workspaces_of(&here).len(), before);
    site.server.shutdown().await;
}

/// A make the person said yes to, whose write of their list needs keys the workspace's rule
/// keeps this device from, ends in those words: it neither waits on keys that never come nor
/// stays in the asked record it waited in for an answer the person already gave.
#[tokio::test]
async fn a_make_after_the_yes_whose_keys_never_come_here_ends_in_words() {
    let site = Site::new().await;
    let (workspaces, host, _, _) = site.parts();
    workspaces
        .serve_at_root(Arc::new(crate::workspaces::fixtures::RootIn(
            SigningKey::from_bytes(&[1; 32]),
        )))
        .unwrap();
    crate::workspaces::person_workspace::found_named_by_the_fixture(workspaces)
        .await
        .expect("the site founds its person's own workspace");
    let (owner, here) = (&site.owner, site.owner.user_public_key);
    let reached = create_own(host, owner, json!({"name": "Home"}))
        .await
        .unwrap();
    let narrow = held_to(
        &SigningKey::from_bytes(&[1; 32]),
        &reached.workspace.workspace,
    );
    let waits = asked_by(host, &narrow, own_request(json!({"name": "More"})))
        .await
        .unwrap();
    let asked = kept_at_root(workspaces, &waits).await;
    taken_in(workspaces, &asked.at).await;
    // The person's own workspace, which holds their list, certifies this device under another
    // root from now on.
    site.keys.rule(
        &tilo_server_protocol::servers::person_workspace_id(&here),
        key_group::OwnGroupRule::Outside,
    );
    answer_at_root(
        workspaces,
        (here, owner.device_public_key),
        &asked.at,
        (tilo_actions::remote::asked::Offer::Approve, Vec::new()),
    )
    .await
    .unwrap();
    let made = ended(host, &narrow, waits.invocation()).await;
    let tilo_actions::InvocationUpdate::Failed { error, .. } = &made else {
        panic!("the make fails in words: {made:?}");
    };
    assert!(
        error
            .message
            .contains("This device can't read this workspace's private records."),
        "{made:?}"
    );
    assert!(RecordRef::waited_in(&made).is_none());
    site.server.shutdown().await;
}

/// What the device that keeps the person's root makes is only what the agent signed itself: a
/// question whose call carries no signature of the agent's, as a site that made one up would
/// keep it, or one whose signature is of another call, makes nothing on a yes.
#[tokio::test]
async fn an_ask_the_agent_did_not_sign_makes_nothing() {
    let site = Site::new().await;
    let (workspaces, host, _, _) = site.parts();
    workspaces
        .serve_at_root(Arc::new(crate::workspaces::fixtures::RootIn(
            SigningKey::from_bytes(&[1; 32]),
        )))
        .unwrap();
    // It founded its person's own workspace, so it founds the ones they make here too.
    crate::workspaces::person_workspace::found_named_by_the_fixture(workspaces)
        .await
        .expect("the site founds its person's own workspace");
    let (owner, here) = (&site.owner, site.owner.user_public_key);
    let reached = create_own(host, owner, json!({"name": "Home"}))
        .await
        .unwrap();
    let narrow = held_to(
        &SigningKey::from_bytes(&[1; 32]),
        &reached.workspace.workspace,
    );
    let waits = asked_by(host, &narrow, own_request(json!({"name": "Signed"})))
        .await
        .unwrap();
    let asked = kept_at_root(workspaces, &waits).await;
    let taken = taken_in(workspaces, &asked.at).await;
    let store = workspaces.asked_store().unwrap();
    let before = workspaces.own_workspaces_of(&here).len();
    for (forge, why) in [
        (
            (|request: &mut InvokeRequest| request.signed = None) as fn(&mut InvokeRequest),
            "no signature of the agent",
        ),
        (
            |request: &mut InvokeRequest| {
                request.argument = InvokeArgument::Json(
                    json!({"name": "Not what it asked"})
                        .as_object()
                        .unwrap()
                        .clone(),
                );
            },
            "not the call the agent signed",
        ),
    ] {
        let mut forged = taken.clone();
        forged.request.invocation = tilo_actions::InvocationId::new();
        forged.request = signed_by_its_agent(forged.request, &narrow);
        forge(&mut forged.request);
        forged.at.record = forged.request.invocation.0.to_string();
        store.take_in(vec![forged.clone()]);
        let refused = answer_at_root(
            workspaces,
            (here, owner.device_public_key),
            &forged.at,
            (tilo_actions::remote::asked::Offer::Approve, Vec::new()),
        )
        .await;
        assert!(
            matches!(&refused, Err(ActionCallError::Refused { reason }) if reason.contains(why)),
            "{refused:?}"
        );
    }
    assert_eq!(
        workspaces.own_workspaces_of(&here).len(),
        before,
        "nothing is made"
    );
    site.server.shutdown().await;
}

/// The device that keeps the person's root places a new workspace only at the host the
/// question they answered named: a record naming one place to them and keeping another for
/// the placing makes nothing.
#[tokio::test]
async fn a_make_is_placed_only_where_the_question_named() {
    let site = Site::new().await;
    let (workspaces, host, _, _) = site.parts();
    workspaces
        .serve_at_root(Arc::new(crate::workspaces::fixtures::RootIn(
            SigningKey::from_bytes(&[1; 32]),
        )))
        .unwrap();
    // It founded its person's own workspace, so it founds the ones they make here too.
    crate::workspaces::person_workspace::found_named_by_the_fixture(workspaces)
        .await
        .expect("the site founds its person's own workspace");
    let (owner, here) = (&site.owner, site.owner.user_public_key);
    let reached = create_own(host, owner, json!({"name": "Home"}))
        .await
        .unwrap();
    let narrow = held_to(
        &SigningKey::from_bytes(&[1; 32]),
        &reached.workspace.workspace,
    );
    let waits = asked_by(host, &narrow, own_request(json!({"name": "Elsewhere"})))
        .await
        .unwrap();
    let asked = kept_at_root(workspaces, &waits).await;
    let mut forged = taken_in(workspaces, &asked.at).await;
    // The same question, as the agent asked it once more, its place kept for another device
    // than the one it names: an address that device signed for the workspace the make makes.
    forged.request.invocation = tilo_actions::InvocationId::new();
    forged.request = signed_by_its_agent(forged.request, &narrow);
    forged.at.record = forged.request.invocation.0.to_string();
    let elsewhere = Site::new().await;
    let other_place = elsewhere
        .parts()
        .0
        .make_place(&crate::workspaces::at_root::made_id(
            forged.request.invocation,
        ))
        .unwrap();
    forged.context["place"] = serde_json::to_value(other_place).unwrap();
    let store = workspaces.asked_store().unwrap();
    store.take_in(vec![forged.clone()]);
    let before = workspaces.own_workspaces_of(&here).len();
    let refused = answer_at_root(
        workspaces,
        (here, owner.device_public_key),
        &forged.at,
        (tilo_actions::remote::asked::Offer::Approve, Vec::new()),
    )
    .await;
    assert!(
        matches!(&refused, Err(ActionCallError::Refused { reason })
            if reason.contains("placed only where the question named")),
        "{refused:?}"
    );
    assert_eq!(
        workspaces.own_workspaces_of(&here).len(),
        before,
        "nothing is made"
    );
    elsewhere.server.shutdown().await;
    site.server.shutdown().await;
}

/// `refusal`, a typed refusal saying the workspace is made on the person's own device, with
/// what works instead.
fn found_on_their_device(refusal: &Result<tilo_actions::InvocationUpdate, ActionCallError>) {
    let Err(ActionCallError::Refused { reason }) = refusal else {
        panic!("{refusal:?}");
    };
    let typed = server_account::Refusal::from_reason(reason)
        .unwrap_or_else(|| panic!("a typed refusal: {reason}"));
    assert!(
        matches!(typed.reason, Reason::FoundOnYourDevice { .. }),
        "{typed:?}"
    );
    for remedy in [
        NextStepKind::MakeOnYourDevice,
        NextStepKind::AskThroughYourDevice,
    ] {
        assert!(typed.step(remedy).is_some(), "{remedy:?} in {typed:?}");
    }
}

/// A grant their consent gave for all their workspaces needs no yes to make one, and a server
/// founds none for an agent: it is refused there with what works instead, and nothing waits.
#[tokio::test]
async fn a_consent_grant_for_all_workspaces_makes_none_at_a_server() {
    let site = Site::new().await;
    let (workspaces, host, root, person) = site.parts();
    let all = certified(
        root,
        &SigningKey::from_bytes(&rand::random()),
        DeviceCapabilities::agent_grant(AgentScope::AllWorkspaces),
    );
    found_on_their_device(&asked_by(host, &all, own_request(json!({"name": "Home"}))).await);
    assert!(workspaces.own_workspaces_of(&person).is_empty());
    site.server.shutdown().await;
}

/// A host that keeps no workspaces of people's own, and is not the person's device, could keep
/// nothing their yes made: it refuses before anyone is asked, as it refuses every such ask.
#[tokio::test]
async fn a_host_keeping_no_ones_workspaces_asks_no_one_to_make_one() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces();
    let host = super::super::tests::host_dispatch(workspaces);
    let theirs = workspaces.create("Theirs").await.unwrap().workspace;
    let narrow = held_to(&SigningKey::from_bytes(&rand::random()), &theirs);
    let refused = asked_by(&host, &narrow, own_request(json!({"name": "More"}))).await;
    assert!(
        matches!(&refused, Err(ActionCallError::Refused { reason })
            if reason.starts_with("hosts_none_for_people")),
        "{refused:?}"
    );
    server.shutdown().await;
}

/// A site keeps a person's workspaces only once its entry let them in: a key of someone it has
/// not is told the entry's own refusal, and nothing waits.
#[tokio::test]
async fn a_site_asks_nothing_for_a_person_it_has_not_let_in() {
    let site = Site::new().await;
    let (workspaces, host, _, _) = site.parts();
    let (kept, ..) = site.own_workspace().await;
    let stranger = SigningKey::from_bytes(&rand::random());
    let narrow = held_to(&stranger, &kept);
    let refused = asked_by(host, &narrow, own_request(json!({"name": "More"}))).await;
    let expected = workspaces.not_let_in().await.to_reason();
    assert!(
        matches!(&refused, Err(ActionCallError::Refused { reason }) if *reason == expected),
        "{refused:?}"
    );
    site.server.shutdown().await;
}

/// Entering a workspace by an id that is neither the person's nor one they are in could not be
/// carried out by any yes: it is refused before anyone is asked.
#[tokio::test]
async fn an_agent_asks_no_one_to_enter_a_workspace_its_person_is_not_in() {
    let site = Site::new().await;
    let (workspaces, host, root, _) = site.parts();
    let (kept, ..) = site.own_workspace().await;
    let narrow = held_to(root, &kept);
    let elsewhere = workspaces.create("Someone else's").await.unwrap().workspace;
    for workspace in [elsewhere, uuid::Uuid::new_v4().to_string()] {
        let refused = asked_by(host, &narrow, own_request(json!({"workspace": workspace}))).await;
        assert!(
            matches!(&refused, Err(ActionCallError::Refused { reason })
                if *reason == AdminRefusal::NotYourOwn.to_reason()),
            "{refused:?}"
        );
    }
    site.server.shutdown().await;
}

/// A key the workspace it names keeps as revoked is told so, and asks no one for anything there.
#[tokio::test]
async fn a_revoked_key_asks_no_one_for_more() {
    let site = Site::new().await;
    let (workspaces, host, root, person) = site.parts();
    let (kept, ..) = site.own_workspace().await;
    let key = SigningKey::from_bytes(&rand::random());
    let narrow = certified(
        root,
        &key,
        DeviceCapabilities::agent_grant(AgentScope::parse(&kept).unwrap()),
    );
    let entered = create_own(host, &narrow, json!({"workspace": kept}))
        .await
        .unwrap();
    join(workspaces, &entered, (&key, &narrow)).await;
    let grant = workspaces
        .grants_of(&kept, &person)
        .await
        .unwrap()
        .into_iter()
        .find(|grant| grant.device == hex::encode(narrow.device_public_key))
        .expect("the workspace records the key");
    let revoked_at = tilo_clock::unix_now_ns() / 1_000_000;
    assert!(
        workspaces
            .revoke_grant(&kept, &grant.id, revoked_at)
            .await
            .unwrap()
    );
    let refused = asked_by(
        host,
        &narrow,
        own_request(json!({"name": "More", "workspace": kept})),
    )
    .await;
    assert!(
        matches!(&refused, Err(ActionCallError::KeyRevoked { revoked_ms }) if *revoked_ms == revoked_at),
        "{refused:?}"
    );
    site.server.shutdown().await;
}

/// A key's run carries the grant the workspace held for the key when the run was admitted: once
/// its person revokes that grant, the open run's next call ends it, as a run admitted after
/// would be refused.
#[tokio::test]
async fn a_keys_open_run_ends_once_its_grant_is_revoked() {
    let site = Site::new().await;
    let (workspaces, host, root, person) = site.parts();
    let (kept, ..) = site.own_workspace().await;
    let key = SigningKey::from_bytes(&rand::random());
    let narrow = certified(
        root,
        &key,
        DeviceCapabilities::agent_grant(AgentScope::parse(&kept).unwrap()),
    );
    let entered = create_own(host, &narrow, json!({"workspace": kept}))
        .await
        .unwrap();
    join(workspaces, &entered, (&key, &narrow)).await;
    let run = workspaces
        .admit_key(&kept, &narrow, Vec::new())
        .await
        .expect("the key's run is admitted");
    assert_eq!(
        run.check(workspaces),
        Ok(()),
        "the run acts under its grant"
    );
    let grant = workspaces
        .grants_of(&kept, &person)
        .await
        .unwrap()
        .into_iter()
        .find(|grant| grant.device == hex::encode(narrow.device_public_key))
        .expect("the workspace records the key");
    assert!(
        workspaces
            .revoke_grant(&kept, &grant.id, tilo_clock::unix_now_ns() / 1_000_000)
            .await
            .unwrap()
    );
    assert_eq!(
        run.check(workspaces),
        Err(crate::workspaces::Refusal::Ended),
        "the open run ends with the grant it was admitted under"
    );
    site.server.shutdown().await;
}

/// An agent's certificate is its person's yes only to what it grants. A grant that makes
/// workspaces makes one without asking, and still asks before deleting it: its certificate grants
/// no deleting, and the question waits in the workspace it made.
#[tokio::test]
async fn an_agent_asks_before_a_host_operation_its_certificate_does_not_grant() {
    let site = Site::new().await;
    let (workspaces, host, root, person) = site.parts();

    // A key the person made for their own programs founds their workspace; an agent's grant
    // for all of them then asks before deleting it.
    let own_key = certified(
        root,
        &SigningKey::from_bytes(&rand::random()),
        DeviceCapabilities::server_key_grant(),
    );
    let made = on_host(
        host,
        &own_key,
        &as_key(&own_key),
        own_request(json!({"name": "Home"})),
    )
    .await
    .unwrap();
    let ReceiptStatus::Completed { output } = made.status else {
        panic!("their key makes their own workspace at once: {made:?}");
    };
    let all = certified(
        root,
        &SigningKey::from_bytes(&rand::random()),
        DeviceCapabilities::agent_grant(AgentScope::AllWorkspaces),
    );
    let created: CreatedWorkspace = serde_json::from_value(output.value.unwrap()).unwrap();
    let workspace = created.workspace.workspace.clone();
    assert!(workspaces.owns(&person, &workspace));

    // The dispatch's own receipt, as its caller reads it: [`on_host`] would answer a call that
    // waits with what its person is shown.
    let deleting = delete_request(&workspace);
    let waits = settled(host.as_host(&all).invoke(&as_key(&all), deleting))
        .await
        .unwrap();
    assert!(
        !matches!(waits.status, ReceiptStatus::Completed { .. }),
        "deleting waits for its person: {waits:?}"
    );
    let asked = tilo_actions::remote::asked::AskedRecords::asked_of(
        &*workspaces.asked_records().unwrap(),
        &person,
    );
    assert!(
        asked.iter().any(|asked| asked.workspace == workspace),
        "the question waits in the workspace it made: {asked:?}"
    );
    assert!(
        workspaces.owns(&person, &workspace),
        "nothing is deleted before a yes"
    );
    site.server.shutdown().await;
}

/// An agent's key deleting a workspace of its person's, as the host builds its caller from the
/// key's certificate: it waits for the person's yes, a no deletes nothing, and a yes, said on a
/// device of theirs that signs the deletion, deletes.
#[tokio::test]
async fn an_agents_key_asks_before_deleting_a_workspace_and_deletes_only_on_yes() {
    let site = Site::new().await;
    let (workspaces, host, root, person) = site.parts();
    let (workspace, _, _) = site.own_workspace().await;
    let agent = certified(
        root,
        &SigningKey::from_bytes(&rand::random()),
        DeviceCapabilities::agent_grant(AgentScope::AllWorkspaces),
    );
    // The caller the host builds for the key's certificate in process, as `ask_own` asks.
    let as_agent = crate::service::local_caller(&agent);

    let deleting = delete_request(&workspace);
    let waits = settled(host.as_host(&agent).invoke(&as_agent, deleting.clone()))
        .await
        .unwrap();
    assert!(
        !matches!(waits.status, ReceiptStatus::Completed { .. }),
        "deleting waits for its person: {waits:?}"
    );
    assert!(
        workspaces.owns(&person, &workspace),
        "nothing is deleted before a yes"
    );

    let declining = Answering::declining();
    let refused = answered(
        workspaces,
        (None, Some(&agent)),
        &as_agent,
        &deleting,
        Ok(waits),
    )
    .await;
    assert!(
        matches!(refused, Err(ActionCallError::ConfirmationRequired(_))),
        "the person was asked: {refused:?}"
    );
    assert_eq!(declining.asked().len(), 1, "one question, one answer");
    assert!(workspaces.owns(&person, &workspace), "a no deletes nothing");

    let approving = Answering::approving_on(&their_laptop(root));
    let again = delete_request(&workspace);
    let waits = settled(host.as_host(&agent).invoke(&as_agent, again.clone()))
        .await
        .unwrap();
    let done = answered(
        workspaces,
        (None, Some(&agent)),
        &as_agent,
        &again,
        Ok(waits),
    )
    .await
    .unwrap();
    assert!(
        matches!(done.status, ReceiptStatus::Completed { .. }),
        "the yes deletes the workspace: {done:?}"
    );
    assert_eq!(approving.asked().len(), 1, "one question, one answer");
    assert!(
        !workspaces.owns(&person, &workspace),
        "the yes deletes the workspace"
    );
    site.server.shutdown().await;
}

/// Deleting a workspace is declared destructive: an agent whose grants allow it outright still
/// waits for its person's confirmation. A no deletes nothing, and only the yes, said on a device
/// of theirs that signs the deletion, deletes.
#[tokio::test]
async fn an_agent_allowed_to_delete_still_waits_for_its_persons_confirmation() {
    use tilo_action_policy::agent_answers::{self, AnswerScope};
    use tilo_action_policy::{Answer, Grantee};
    use tilo_action_types::ActionKind;
    let site = Site::new().await;
    let (workspaces, host, root, person) = site.parts();
    let (workspace, _, _) = site.own_workspace().await;
    let agent = certified(
        root,
        &SigningKey::from_bytes(&rand::random()),
        DeviceCapabilities::agent_grant(AgentScope::AllWorkspaces),
    );
    let as_agent = crate::service::local_caller(&agent);
    let (agent_id, its_person) = as_agent
        .acting()
        .member_id()
        .and_then(tilo_member_types::MemberId::as_agent)
        .map(|(id, person)| (id.to_owned(), person.as_str().to_owned()))
        .expect("an agent's key acts as its agent");
    // Its person allowed it to delete their workspaces without asking.
    let allowed = agent_answers::grant(
        "",
        (&agent_id, &its_person),
        (
            &AnswerScope::action(
                HOST_ACTIONS_PROVIDER,
                HOST_WORKSPACES_RESOURCE,
                DELETE_WORKSPACE,
            ),
            ActionKind::Outside,
        ),
        Answer::Allow,
        Grantee::person(its_person.clone()),
    );
    let as_agent = as_agent.granting(vec![allowed]);

    let deleting = delete_request(&workspace);
    let waits = settled(host.as_host(&agent).invoke(&as_agent, deleting.clone()))
        .await
        .unwrap();
    assert!(
        !matches!(waits.status, ReceiptStatus::Completed { .. }),
        "deleting waits for its person whatever the agent's grants allow: {waits:?}"
    );
    assert!(
        workspaces.owns(&person, &workspace),
        "nothing is deleted before a yes"
    );

    let declining = Answering::declining();
    let refused = answered(
        workspaces,
        (None, Some(&agent)),
        &as_agent,
        &deleting,
        Ok(waits),
    )
    .await;
    assert!(
        matches!(refused, Err(ActionCallError::ConfirmationRequired(_))),
        "the person was asked: {refused:?}"
    );
    let asked = declining.asked();
    assert_eq!(asked.len(), 1, "one question, one answer");
    assert!(asked[0].destructive, "asked as a deletion: {asked:?}");
    assert!(workspaces.owns(&person, &workspace), "a no deletes nothing");

    let approving = Answering::approving_on(&their_laptop(root));
    let again = delete_request(&workspace);
    let waits = settled(host.as_host(&agent).invoke(&as_agent, again.clone()))
        .await
        .unwrap();
    let done = answered(
        workspaces,
        (None, Some(&agent)),
        &as_agent,
        &again,
        Ok(waits),
    )
    .await
    .unwrap();
    assert!(
        matches!(done.status, ReceiptStatus::Completed { .. }),
        "the yes deletes the workspace: {done:?}"
    );
    assert_eq!(approving.asked().len(), 1, "one question, one answer");
    assert!(
        !workspaces.owns(&person, &workspace),
        "the yes deletes the workspace"
    );
    site.server.shutdown().await;
}

/// The same call signed straight to the host's action service, as an agent's own device asks it:
/// the host reads the certificate the signature carries, and the delete waits for the person's
/// yes instead of going through.
#[tokio::test]
async fn a_signed_agents_invocation_asks_before_deleting_a_workspace() {
    let site = Site::new().await;
    let (workspaces, _, root, person) = site.parts();
    let (workspace, _, own_key) = site.own_workspace().await;
    let agent_signing = SigningKey::from_bytes(&rand::random());
    let agent = certified(
        root,
        &agent_signing,
        DeviceCapabilities::agent_grant(AgentScope::AllWorkspaces),
    );
    let operations = site.operations();
    let deleting = signed(delete_request(&workspace), &agent, &agent_signing);
    let waits = settled(operations.invoke(&caller(&agent), deleting))
        .await
        .unwrap();
    assert_eq!(
        waits.status,
        ReceiptStatus::Accepted,
        "deleting is accepted and waits for its person: {waits:?}"
    );
    let asked = tilo_actions::remote::asked::AskedRecords::asked_of(
        &*workspaces.asked_records().unwrap(),
        &person,
    );
    assert!(
        asked.iter().any(|asked| asked.workspace == workspace),
        "the question waits for the person: {asked:?}"
    );
    // The device that asked follows it, and reads the record it waits in; no other device reads
    // anything of it.
    let state = operations
        .observe(&caller(&agent), &waits.invocation)
        .expect("the device that asked follows it");
    assert!(
        tilo_actions::remote::asked::RecordRef::waited_in(&state.update)
            .is_some_and(|ask| asked.iter().any(|asked| asked.record == ask)),
        "it waits in the record its person is asked in: {state:?}"
    );
    assert!(
        operations
            .observe(&caller(&own_key), &waits.invocation)
            .is_none(),
        "another device follows none of it"
    );
    assert!(
        workspaces.owns(&person, &workspace),
        "nothing is deleted before a yes"
    );
    site.server.shutdown().await;
}

/// A key the person made for their programs is no device that holds their identity: signed to the
/// host itself, its approve of what an agent of theirs asked is refused, and the call waits on.
/// One reaching a single workspace, asked of the host for none, is refused the same.
#[tokio::test]
async fn a_server_key_answers_no_question_its_persons_agent_asked() {
    let site = Site::new().await;
    let (workspaces, _, root, person) = site.parts();
    let (workspace, own_signing, own_key) = site.own_workspace().await;
    let agent_signing = SigningKey::from_bytes(&rand::random());
    let agent = certified(
        root,
        &agent_signing,
        DeviceCapabilities::agent_grant(AgentScope::AllWorkspaces),
    );
    let operations = site.operations();
    let waits = settled(operations.invoke(
        &caller(&agent),
        signed(delete_request(&workspace), &agent, &agent_signing),
    ))
    .await
    .unwrap();
    assert!(
        !matches!(waits.status, ReceiptStatus::Completed { .. }),
        "deleting waits for its person: {waits:?}"
    );
    let records = workspaces.asked_records().unwrap();
    let asked = tilo_actions::remote::asked::AskedRecords::asked_of(&*records, &person)
        .into_iter()
        .find(|asked| asked.workspace == workspace)
        .expect("the question waits for the person");
    let approve = |invocation| {
        let mut request = super::super::tests::request(
            "",
            tilo_actions::remote::asked::RESOLVE,
            serde_json::to_value(tilo_actions::remote::asked::Resolve {
                resolution: tilo_actions::remote::asked::Offer::Approve,
                ..tilo_actions::remote::asked::Resolve::default()
            })
            .unwrap(),
        );
        request.invocation = invocation;
        request.target = tilo_actions::remote::RemoteActionTarget {
            provider: tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER.to_owned(),
            address: tilo_actions::ActionAddress::new(
                &asked.record.record,
                tilo_actions::remote::asked::RESOLVE,
            ),
        };
        request
    };
    let one_signing = SigningKey::from_bytes(&rand::random());
    let one_workspace = certified(
        root,
        &one_signing,
        DeviceCapabilities::own_key_grant(AgentScope::Workspace([7; 16])),
    );
    for (cert, signing) in [(&one_workspace, &one_signing), (&own_key, &own_signing)] {
        let answer = settled(operations.invoke(
            &caller(cert),
            signed(approve(tilo_actions::InvocationId::new()), cert, signing),
        ))
        .await;
        assert!(
            !matches!(
                answer,
                Ok(tilo_actions::remote::InvocationReceipt {
                    status: ReceiptStatus::Completed { .. },
                    ..
                })
            ),
            "a server key approves nothing: {answer:?}"
        );
        assert!(
            workspaces.owns(&person, &workspace),
            "nothing is deleted on a server key's yes"
        );
    }
    assert!(
        tilo_actions::remote::asked::AskedRecords::asked_of(&*records, &person)
            .iter()
            .any(|still| still.record == asked.record),
        "the question still waits for the person"
    );
    site.server.shutdown().await;
}

/// A workspace's own VM is a device of its person's that reaches its one workspace alone: signed
/// to the host itself, it deletes no other workspace of theirs, reads not their account, and
/// answers none of their questions.
#[tokio::test]
async fn a_workspaces_vm_asks_its_host_for_nothing_of_its_persons() {
    let site = Site::new().await;
    let (workspaces, _, root, person) = site.parts();
    let (workspace, _, _) = site.own_workspace().await;
    let agent_signing = SigningKey::from_bytes(&rand::random());
    let agent = certified(
        root,
        &agent_signing,
        DeviceCapabilities::agent_grant(AgentScope::AllWorkspaces),
    );
    let vm_signing = SigningKey::from_bytes(&rand::random());
    let vm = certified(
        root,
        &vm_signing,
        DeviceCapabilities::workspace_device([7; 16]),
    );
    let operations = site.operations();
    let waits = settled(operations.invoke(
        &caller(&agent),
        signed(delete_request(&workspace), &agent, &agent_signing),
    ))
    .await
    .unwrap();
    assert!(
        !matches!(waits.status, ReceiptStatus::Completed { .. }),
        "deleting waits for its person: {waits:?}"
    );
    let records = workspaces.asked_records().unwrap();
    let asked = tilo_actions::remote::asked::AskedRecords::asked_of(&*records, &person)
        .into_iter()
        .find(|asked| asked.workspace == workspace)
        .expect("the question waits for the person");
    let mut approve = super::super::tests::request(
        "",
        tilo_actions::remote::asked::RESOLVE,
        serde_json::to_value(tilo_actions::remote::asked::Resolve {
            resolution: tilo_actions::remote::asked::Offer::Approve,
            ..tilo_actions::remote::asked::Resolve::default()
        })
        .unwrap(),
    );
    approve.target = tilo_actions::remote::RemoteActionTarget {
        provider: tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER.to_owned(),
        address: tilo_actions::ActionAddress::new(
            &asked.record.record,
            tilo_actions::remote::asked::RESOLVE,
        ),
    };
    let mut account = super::super::tests::request("", server_account::ACCOUNT, json!({}));
    account.target = server_account::target(server_account::ACCOUNT);
    let deleting = administer_invoke(
        &WorkspacesRequest::Delete {
            workspace: workspace.clone(),
        },
        tilo_actions::InvocationId::new(),
    )
    .unwrap();
    for (what, request) in [
        ("deletes", deleting),
        ("approves", approve),
        ("reads the account", account),
    ] {
        let answer =
            settled(operations.invoke(&caller(&vm), signed(request, &vm, &vm_signing))).await;
        assert!(
            !matches!(
                answer,
                Ok(tilo_actions::remote::InvocationReceipt {
                    status: ReceiptStatus::Completed { .. },
                    ..
                })
            ),
            "a workspace's VM {what} nothing of its person's: {answer:?}"
        );
        assert!(
            workspaces.owns(&person, &workspace),
            "nothing is deleted at the VM's ask"
        );
    }
    assert!(
        tilo_actions::remote::asked::AskedRecords::asked_of(&*records, &person)
            .iter()
            .any(|still| still.record == asked.record),
        "the question still waits for the person"
    );
    site.server.shutdown().await;
}

/// An agent changing a member's role through the host's administration asks its person first,
/// as every change of theirs does: the role stands until they answer, a no leaves it, and a yes
/// changes it. In a workspace the person does not administer, their own check refuses the
/// request before anyone is asked.
#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one person's workspace, their agent's ask, its no and its yes"
)]
async fn an_agent_asks_before_changing_a_members_role_and_changes_it_only_on_yes() {
    let site = Site::new().await;
    let (workspaces, host, root, _) = site.parts();
    let own_signing = SigningKey::from_bytes(&rand::random());
    let own_key = certified(root, &own_signing, DeviceCapabilities::server_key_grant());
    let created = create_own(host, &own_key, json!({"name": "Home"}))
        .await
        .unwrap();
    let workspace = created.workspace.workspace.clone();
    // One of their own devices redeems the invitation the workspace gives them: an agent acts
    // through a device of its person's, and the workspace holds that one.
    let device_signing = SigningKey::from_bytes(&rand::random());
    let device = certified(root, &device_signing, DeviceCapabilities::member());
    join(workspaces, &created, (&device_signing, &device)).await;
    // Someone else in it, at Viewer.
    let (_, member) = guest_device();
    made_as(
        workspaces,
        &workspace,
        &device,
        (member.user_public_key, MemberPlace::Role(Role::Viewer)),
    )
    .await
    .unwrap();
    // The agent the person's own device hands its session to.
    let as_agent = Caller::authenticated(device.user_public_key, device.device_public_key)
        .delegated_to("keeper of the members");
    let raising = || {
        administer_invoke(
            &WorkspacesRequest::EditRoles {
                workspace: workspace.clone(),
                request_id: rand::random(),
                change: tilo_action_policy::Change::SetRole {
                    person: hex::encode(member.user_public_key),
                    role: Role::Editor,
                },
            },
            tilo_actions::InvocationId::new(),
        )
        .unwrap()
    };

    let asking = raising();
    let waits = settled(host.as_host(&device).invoke(&as_agent, asking.clone()))
        .await
        .unwrap();
    assert!(
        !matches!(waits.status, ReceiptStatus::Completed { .. }),
        "changing the role waits for its person: {waits:?}"
    );
    assert_eq!(
        access(workspaces, &workspace, member.user_public_key).await,
        Some((Role::Viewer, false)),
        "nothing changes before a yes"
    );

    let declining = Answering::declining();
    let refused = answered(
        workspaces,
        (None, Some(&device)),
        &as_agent,
        &asking,
        Ok(waits),
    )
    .await;
    assert!(
        matches!(refused, Err(ActionCallError::ConfirmationRequired(_))),
        "the person was asked: {refused:?}"
    );
    assert_eq!(declining.asked().len(), 1, "one question, one answer");
    assert_eq!(
        access(workspaces, &workspace, member.user_public_key).await,
        Some((Role::Viewer, false)),
        "a no leaves the role"
    );

    let approving = Answering::approving();
    let again = raising();
    let waits = settled(host.as_host(&device).invoke(&as_agent, again.clone()))
        .await
        .unwrap();
    let done = answered(
        workspaces,
        (None, Some(&device)),
        &as_agent,
        &again,
        Ok(waits),
    )
    .await
    .unwrap();
    assert!(
        matches!(done.status, ReceiptStatus::Completed { .. }),
        "the yes changes the role: {done:?}"
    );
    assert_eq!(approving.asked().len(), 1, "one question, one answer");
    assert_eq!(
        access(workspaces, &workspace, member.user_public_key).await,
        Some((Role::Editor, false)),
        "the yes changes the role"
    );

    // A workspace the person does not administer: their own check refuses it, and nobody is
    // asked what they may not do.
    let elsewhere = workspaces.create("Not theirs").await.unwrap().workspace;
    let unasked = Answering::approving();
    let stray = WorkspacesRequest::EditRoles {
        workspace: elsewhere,
        request_id: rand::random(),
        change: tilo_action_policy::Change::SetRole {
            person: hex::encode(member.user_public_key),
            role: Role::Editor,
        },
    };
    let refused = workspaces
        .admit_page(&device, &as_agent, &stray, false)
        .await;
    assert!(
        matches!(refused, Err(ActionCallError::Refused { .. })),
        "their person cannot change roles there: {refused:?}"
    );
    assert!(unasked.asked().is_empty(), "nobody is asked");
    site.server.shutdown().await;
}

/// A key is no device of its person's own: an agent's key asking the host to change a member's
/// role is refused by the person's own set-role check, in their own workspace even, and nobody
/// is asked. What an agent changes, it changes through a device of its person's, which is what
/// their answer admits.
#[tokio::test]
async fn an_agents_key_changes_no_members_role_through_the_hosts_administration() {
    let site = Site::new().await;
    let (workspaces, host, root, _) = site.parts();
    let own_signing = SigningKey::from_bytes(&rand::random());
    let own_key = certified(root, &own_signing, DeviceCapabilities::server_key_grant());
    let created = create_own(host, &own_key, json!({"name": "Home"}))
        .await
        .unwrap();
    let workspace = created.workspace.workspace.clone();
    let (_, member) = guest_device();
    let agent = certified(
        root,
        &SigningKey::from_bytes(&rand::random()),
        DeviceCapabilities::agent_grant(AgentScope::AllWorkspaces),
    );
    let unasked = Answering::approving();
    let refused = workspaces
        .admit_page(
            &agent,
            &crate::service::local_caller(&agent),
            &WorkspacesRequest::EditRoles {
                workspace,
                request_id: rand::random(),
                change: tilo_action_policy::Change::SetRole {
                    person: hex::encode(member.user_public_key),
                    role: Role::Editor,
                },
            },
            false,
        )
        .await;
    assert!(
        matches!(&refused, Err(ActionCallError::Refused { reason }) if reason.contains("set-role")),
        "their person's own set-role check refuses it: {refused:?}"
    );
    assert!(unasked.asked().is_empty(), "nobody is asked");
    site.server.shutdown().await;
}

#[tokio::test]
async fn a_full_workspace_of_ones_own_is_refused_and_the_account_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces();
    workspaces
        .offer_own_workspaces(OwnWorkspaceOffer {
            host: "tilo.test".into(),
            storage_bytes: 1,
        })
        .unwrap();
    let host = super::super::tests::host_dispatch(workspaces);
    let other = workspaces.create("Lounge").await.unwrap();
    assert!(workspaces.admit_own_through(&other.workspace));
    let (_, guest) = guest_device();
    let_in(workspaces, &other.workspace, guest.user_public_key).await;
    let created = create_own(&host, &guest, json!({"name": "Home"}))
        .await
        .unwrap();
    let own = &created.workspace;

    let refusal = workspaces
        .storage_refusal(&own.workspace)
        .expect("a byte is full");
    let Reason::StorageFull {
        limit_bytes,
        used_bytes,
    } = refusal.reason
    else {
        panic!("{refusal:?}");
    };
    assert_eq!(limit_bytes, 1);
    assert!(used_bytes > 1, "its record alone takes more");
    // A workspace that is no one's own is never refused for its size.
    assert_eq!(workspaces.storage_refusal(&other.workspace), None);

    // The person's account read says what they keep and may keep.
    let mut read = super::super::tests::request("", server_account::ACCOUNT, json!({}));
    read.target = server_account::target(server_account::ACCOUNT);
    let account: ServerAccount =
        serde_json::from_value(invoke(&host, &guest, read).await.unwrap()).unwrap();
    let subscription = account.subscription.unwrap();
    assert_eq!(account.server, "tilo.test");
    assert_eq!(subscription.account, hex::encode(guest.user_public_key));
    assert_eq!(subscription.limits.unwrap().storage_bytes, Some(1));
    assert_eq!(subscription.usage.stored_bytes(), used_bytes);
    assert_eq!(subscription.usage.workspaces[0].workspace, own.workspace);
    server.shutdown().await;
}

#[tokio::test]
async fn a_server_key_reads_its_persons_account_and_an_agent_or_a_narrower_key_none() {
    let site = Site::new().await;
    let (_, host, root, _) = site.parts();
    let now = tilo_clock::unix_now_ns();
    let grant_key = SigningKey::from_bytes(&rand::random());
    let all = labelled_with(
        root,
        &grant_key,
        "backend",
        DeviceCapabilities::server_key_grant(),
        now,
        Some(now + 3_600_000_000_000),
    );
    let read = || {
        let mut read = super::super::tests::request("", server_account::ACCOUNT, json!({}));
        read.target = server_account::target(server_account::ACCOUNT);
        read
    };
    // A backend's key reads what its person's workspaces keep and ran.
    let agent = as_key(&all);
    let receipt = on_host(host, &all, &agent, read()).await.unwrap();
    let ReceiptStatus::Completed { output } = receipt.status else {
        panic!("the grant reads its person's account: {receipt:?}");
    };
    let account: ServerAccount = serde_json::from_value(output.value.unwrap()).unwrap();
    assert_eq!(
        account.subscription.unwrap().account,
        hex::encode(root.verifying_key().to_bytes())
    );
    // An agent the person connected through consent, reaching every
    // workspace too, reads no account.
    let consented_key = SigningKey::from_bytes(&rand::random());
    let mut consented = DeviceCert {
        device_public_key: consented_key.verifying_key().to_bytes(),
        device_label: "assistant".into(),
        capabilities: DeviceCapabilities::agent_grant(AgentScope::AllWorkspaces),
        ..all.clone()
    };
    sign_device_cert(&mut consented, root).unwrap();
    let assistant = Caller::authenticated(consented.user_public_key, consented.device_public_key)
        .delegated_to("assistant");
    let refused = on_host(host, &consented, &assistant, read()).await;
    assert!(
        matches!(refused, Err(ActionCallError::UnknownAction)),
        "{refused:?}"
    );
    // The key it mints for one workspace reads no account.
    let minted_key = SigningKey::from_bytes(&rand::random());
    let mut minted = prepare_minted_grant(
        &all,
        minted_key.verifying_key().to_bytes(),
        [7; 16],
        "minted",
        now,
        now + 60_000_000_000,
    );
    sign_device_cert(&mut minted, &grant_key).unwrap();
    let narrow = Caller::authenticated(minted.user_public_key, minted.device_public_key)
        .delegated_to("minted");
    let refused = on_host(host, &minted, &narrow, read()).await;
    assert!(
        matches!(refused, Err(ActionCallError::UnknownAction)),
        "{refused:?}"
    );
    site.server.shutdown().await;
}

/// Signing in again on a site whose word they took back has it keep their own workspace again on
/// a later word. A word dated no later, as a device whose clock is behind dates it, keeps nothing
/// and is refused in words they read, saying how to put it right.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn signing_in_again_keeps_the_persons_workspace_on_a_later_word_only() {
    use ed25519_dalek::Signer as _;
    let site = Site::new().await;
    let (workspaces, host, root, person) = site.parts();
    let own = tilo_server_protocol::servers::person_workspace_id(&person);
    let site_key = workspaces.device_cert().device_public_key;
    let page = certified(
        root,
        &SigningKey::from_bytes(&rand::random()),
        DeviceCapabilities::member(),
    );
    let sign_in = |generation: u64, language: &str| {
        let statement =
            tilo_server_protocol::workspaces::root_here_statement(&person, &site_key, generation);
        let proof = hex::encode(root.sign(&statement).to_bytes());
        let asked =
            json!({"root_here": proof, "root_here_generation": generation, "language": language});
        create_own(host, &page, asked)
    };
    let kept_here = sign_in(5, "en-US").await;
    let kept_here = kept_here.expect("the site keeps it on their word");
    let acts = || async {
        let hosted = workspaces.workspace(&own).await.unwrap();
        let role = hosted
            .lock()
            .await
            .peer()
            .role(&site_key, tilo_clock::wall());
        role.is_ok()
    };
    assert!(acts().await, "the site acts in it on their word");
    // One of their devices in it takes the word back.
    let device_key = SigningKey::from_bytes(&rand::random());
    let device = certified(root, &device_key, DeviceCapabilities::member());
    join(workspaces, &kept_here, (&device_key, &device)).await;
    let back = tilo_action_policy::Change::SetKeptFor {
        host: hex::encode(site_key),
        generation: 5,
        word: None,
    };
    let command =
        tilo_peer_state::workspace_membership::WorkspaceMembershipCommand::Member { change: back };
    let hosted = workspaces.workspace(&own).await.unwrap();
    (made_as(workspaces, &own, &device, command).await).expect("they take their word back");
    // Its place, which it founded the workspace with, acts no more without the word.
    let role = hosted
        .lock()
        .await
        .peer()
        .role(&site_key, tilo_clock::wall());
    assert!(role.is_err(), "the site acts in it no more: {role:?}");
    drop(hosted);
    // Named among its holders no more, the site lets the copy go in the background: whether it
    // still holds it or took it up again from its files, signing in again reads alike.
    let standing = || async {
        let Ok(hosted) = workspaces.workspace(&own).await else {
            return false;
        };
        let policy = hosted.lock().await.peer().governance().member_policy();
        policy.unwrap().kept_for_owner(&site_key)
    };
    assert!(!standing().await, "the word is taken back");
    let behind = sign_in(5, "de-DE").await;
    let said = format!("{:?}", behind.as_ref().map(|_| ()));
    assert!(
        said.contains("Stell die Uhr richtig"),
        "a word no later is refused in their words: {said}"
    );
    assert!(!standing().await, "and keeps nothing");
    let again = sign_in(6, "en-US").await.expect("a later word stands");
    assert_eq!(
        again.workspace.workspace, own,
        "the copy it let go of, taken up again"
    );
    assert!(standing().await, "the site keeps it for them again");
    assert!(acts().await, "and acts in it again");
}

/// A person whose root is kept in a page, and so on no device that holds a workspace, has their
/// own workspace kept by the site once their root signs that it does, while every tab of theirs
/// is closed: a plain ask answers it at the id their key names, each workspace the site makes for
/// them is in their list there, a device their root certifies is in their devices record there,
/// and a key they made for their programs enters it. Without their root's word it keeps none.
#[tokio::test]
async fn a_site_keeps_the_persons_workspace_on_their_roots_word() {
    use ed25519_dalek::Signer as _;
    use tilo_server_protocol::workspaces::IDENTITY_LIST;
    use tilo_user_identity::WorkspaceList;
    let site = Site::new().await;
    let (workspaces, host, root, person) = site.parts();
    let own = tilo_server_protocol::servers::person_workspace_id(&person);
    let site_key = workspaces.device_cert().device_public_key;
    let page = certified(
        root,
        &SigningKey::from_bytes(&rand::random()),
        DeviceCapabilities::member(),
    );
    // A plain ask from a device of theirs founds nothing at the id their key names: their root
    // may be on a computer that keeps their own workspace.
    let elsewhere = create_own(host, &page, json!({})).await.unwrap();
    assert_ne!(elsewhere.workspace.workspace, own);
    assert!(workspaces.state(&own).await.is_none());
    // A forged proof keeps nothing either.
    let forged = SigningKey::from_bytes(&rand::random()).sign(
        &tilo_server_protocol::workspaces::root_here_statement(&person, &site_key, 0),
    );
    assert!(
        create_own(
            host,
            &page,
            json!({"root_here": hex::encode(forged.to_bytes())})
        )
        .await
        .is_err()
    );
    // The page that keeps their root signs that the site keeps it, as it makes their identity.
    let proof = root.sign(&tilo_server_protocol::workspaces::root_here_statement(
        &person, &site_key, 0,
    ));
    let first = create_own(
        host,
        &page,
        json!({"root_here": hex::encode(proof.to_bytes())}),
    )
    .await
    .unwrap();
    assert_eq!(
        first.workspace.workspace, own,
        "the site keeps their own workspace, at the id their key names"
    );
    let plain = create_own(host, &page, json!({})).await.unwrap();
    assert_eq!(plain.workspace.workspace, own, "and a plain ask answers it");
    assert_eq!(
        workspaces.own_workspace_of(&person),
        Some(elsewhere.workspace.workspace.clone()),
        "it is none of the workspaces they keep here"
    );
    let signing = SigningKey::from_bytes(&rand::random());
    let key = certified(root, &signing, DeviceCapabilities::server_key_grant());
    let named = create_own(host, &key, json!({"name": "Applicant: Jane"}))
        .await
        .unwrap();
    assert_ne!(named.workspace.workspace, own);
    let list = crate::workspaces::person_workspace::read_on::<WorkspaceList>(
        workspaces,
        &own,
        IDENTITY_LIST,
    )
    .await
    .unwrap();
    let listed: Vec<String> = list.listed().map(|(id, _)| id.to_string()).collect();
    assert_eq!(
        listed,
        std::slice::from_ref(&named.workspace.workspace),
        "the site lists what it made for them once it keeps their own workspace, and never that"
    );
    let computer = certified_as(
        root,
        &SigningKey::from_bytes(&rand::random()),
        DeviceCapabilities::member(),
        "build-box",
    );
    workspaces.keep_issued_device(&computer, "build-box").await;
    assert!(
        workspaces
            .devices_of(&person)
            .await
            .devices
            .get(&tilo_resource::Id::from_raw(hex::encode(
                computer.device_public_key
            )))
            .is_some(),
        "a device their root certified here is in their record"
    );
    let entered = own_as_key(host, &key, json!({"workspace": own.clone()})).await;
    assert_eq!(entered.workspace.workspace, own);
    join(workspaces, &entered, (&signing, &key)).await;
    site.server.shutdown().await;
}

/// A certificate `root` signs for `key` with `capabilities`, lasting an hour.
fn certified(root: &SigningKey, key: &SigningKey, capabilities: DeviceCapabilities) -> DeviceCert {
    certified_as(root, key, capabilities, "key")
}

/// The same, going by `label`: the name a person's row shows once one of their
/// own devices is in the workspace.
fn certified_as(
    root: &SigningKey,
    key: &SigningKey,
    capabilities: DeviceCapabilities,
    label: &str,
) -> DeviceCert {
    let now = tilo_clock::unix_now_ns();
    let mut cert = DeviceCert {
        user_public_key: root.verifying_key().to_bytes(),
        device_public_key: key.verifying_key().to_bytes(),
        device_label: label.into(),
        capabilities,
        // Certified a moment before it is used, as any device is: what it signs in the same
        // instant is never dated before the certificate.
        issued_at_ns: now.saturating_sub(1_000_000_000),
        expires_at_ns: Some(now.saturating_add(3_600_000_000_000)),
        signature: [0; 64],
        issuer: None,
    };
    sign_device_cert(&mut cert, root).unwrap();
    // What it asks of a workspace's member list it signs with its own key.
    crate::workspaces::fixtures::remember_admitted(&cert, key);
    cert
}

/// A device of the person whose root is `root`, as their laptop is: one of their own, which
/// signs what their yes on it lets go on.
fn their_laptop(root: &SigningKey) -> DeviceCert {
    certified_as(
        root,
        &SigningKey::from_bytes(&rand::random()),
        DeviceCapabilities::primary(),
        "laptop",
    )
}

/// The caller a key's session with the server makes it: its person's agent.
fn as_key(cert: &DeviceCert) -> Caller {
    Caller::authenticated(cert.user_public_key, cert.device_public_key).delegated_to("key")
}

/// The person's own workspace `argument` asks for, as `cert`'s key asks.
async fn own_as_key(
    host: &ServiceWorkspaceActions,
    cert: &DeviceCert,
    argument: Value,
) -> CreatedWorkspace {
    let receipt = on_host(host, cert, &as_key(cert), own_request(argument))
        .await
        .unwrap();
    let ReceiptStatus::Completed { output } = receipt.status else {
        panic!("the key's person's workspace is answered: {receipt:?}");
    };
    serde_json::from_value(output.value.unwrap()).unwrap()
}

/// `verb` of `workspace`'s governance with `argument`, asked by `cert`'s key.
async fn govern(
    host: &ServiceWorkspaceActions,
    workspace: &tilo_server_protocol::workspaces::WorkspaceListing,
    cert: &DeviceCert,
    verb: &str,
    argument: Value,
) -> Result<Value, ActionCallError> {
    let request = super::super::tests::request(&workspace.workspace, verb, argument);
    let key = as_key(cert);
    // The key signs what it changes in the member list, as every device does.
    let first = settled(
        host.device_page(workspace.workspace_id, cert)
            .invoke(&key, request.clone()),
    )
    .await;
    let receipt = answered(
        &host
            .shared
            .workspaces
            .get()
            .and_then(crate::workspaces::WeakWorkspaces::upgrade)
            .unwrap(),
        (Some(workspace.workspace_id), None),
        &key,
        &request,
        first,
    )
    .await?;
    match receipt.status {
        ReceiptStatus::Completed { output } => Ok(output.value.unwrap_or(Value::Null)),
        other => panic!("governance completes at once: {other:?}"),
    }
}

#[tokio::test]
async fn a_server_key_invites_another_person_who_enters_with_a_key_of_their_own() {
    use tilo_actions::remote::WORKSPACE_INVITE;
    let site = Site::new().await;
    let (workspaces, host, ada, _) = site.parts();

    // Ada's backend makes her workspace with her server key and enters it.
    let backend_key = SigningKey::from_bytes(&rand::random());
    let backend = certified(ada, &backend_key, DeviceCapabilities::server_key_grant());
    let created = own_as_key(host, &backend, json!({"name": "Applicant"})).await;
    join(workspaces, &created, (&backend_key, &backend)).await;
    let workspace = &created.workspace;

    // It administers as Ada does: she owns the workspace, so it invites at
    // whatever role she may give.
    let invite = |role: &str| json!({ "role": role });
    govern(
        host,
        workspace,
        &backend,
        WORKSPACE_INVITE,
        invite("moderator"),
    )
    .await
    .unwrap();
    let issued = govern(
        host,
        workspace,
        &backend,
        WORKSPACE_INVITE,
        invite("editor"),
    )
    .await
    .unwrap();
    let invitation = hex::decode(issued["invitation"].as_str().unwrap()).unwrap();

    // An agent Ada connected through consent enters, and asks her first
    // before it invites anyone.
    let consented_key = SigningKey::from_bytes(&rand::random());
    let all = DeviceCapabilities::agent_grant(AgentScope::AllWorkspaces);
    let consented = certified(ada, &consented_key, all);
    let ada_asked = Answering::approving();
    let entering = own_as_key(host, &consented, json!({"workspace": workspace.workspace})).await;
    join(workspaces, &entering, (&consented_key, &consented)).await;
    govern(
        host,
        workspace,
        &consented,
        WORKSPACE_INVITE,
        invite("viewer"),
    )
    .await
    .unwrap();
    assert_eq!(
        ada_asked.asked().len(),
        1,
        "inviting; entering asks nothing"
    );

    // Rosa, another person, follows the link on a page of hers: an Editor.
    let rosa = SigningKey::from_bytes(&rand::random());
    let page_key = SigningKey::from_bytes(&rand::random());
    let page = certified(&rosa, &page_key, DeviceCapabilities::member());
    join_with(workspaces, invitation, (&page_key, &page)).await;
    let rosa_person = rosa.verifying_key().to_bytes();
    assert_eq!(
        access(workspaces, &workspace.workspace, rosa_person).await,
        Some((Role::Editor, false))
    );

    // Her own server key enters the workspace as her, at the role she holds.
    let reviewer_key = SigningKey::from_bytes(&rand::random());
    let reviewer = certified(&rosa, &reviewer_key, DeviceCapabilities::server_key_grant());
    let entering = own_as_key(host, &reviewer, json!({"workspace": workspace.workspace})).await;
    assert_eq!(entering.workspace.workspace, workspace.workspace);
    join(workspaces, &entering, (&reviewer_key, &reviewer)).await;
    assert_eq!(
        access(workspaces, &workspace.workspace, rosa_person).await,
        Some((Role::Editor, false))
    );
    // She administers nothing there, so her key invites nobody into it.
    let by_rosa = govern(
        host,
        workspace,
        &reviewer,
        WORKSPACE_INVITE,
        invite("viewer"),
    )
    .await;
    assert!(by_rosa.is_err(), "{by_rosa:?}");

    // Ada's backend lists who is in it now.
    let members = Value::Array(workspaces.members(&workspace.workspace).await.unwrap());
    let rosa_row = members
        .as_array()
        .unwrap()
        .iter()
        .find(|member| member["actor"]["member"]["person"] == hex::encode(rosa_person))
        .cloned();
    assert_eq!(rosa_row.unwrap()["role"], "editor", "{members}");
    site.server.shutdown().await;
}

/// `request`, a host operation, signed by `cert`'s device `key` for no workspace.
async fn signed_host_request(
    request: InvokeRequest,
    cert: &DeviceCert,
    key: &SigningKey,
) -> InvokeRequest {
    let mut signed = request.clone();
    signed.signed = Some(Box::new(
        tilo_server_protocol::invocation::sign_invocation(
            "",
            &request,
            cert,
            key,
            tilo_clock::unix_now_ns(),
        )
        .await
        .unwrap(),
    ));
    signed
}

/// A host's own operation is proved against the workspace it acts on: a key reaching one
/// workspace deletes or branches that one (the workspace's own authority decides whether it
/// may), and the same request for another is refused as not its key's reach. A make names the
/// workspace it makes, never one it acts on.
#[tokio::test]
async fn a_host_operation_is_proved_against_the_workspace_it_acts_on() {
    let root = SigningKey::from_bytes(&rand::random());
    let key = SigningKey::from_bytes(&rand::random());
    let here = "6f1d2c3b-4a59-4e7f-8a1b-2c3d4e5f6a7b";
    let scoped = certified(
        &root,
        &key,
        DeviceCapabilities::agent_grant(AgentScope::parse(here).unwrap()),
    );
    let other = "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d";
    let ask = |action: &str, workspace: Option<&str>| {
        let mut request = super::super::tests::request("", action, json!({}));
        request.target = RemoteActionTarget {
            provider: HOST_ACTIONS_PROVIDER.into(),
            address: ActionAddress::new(HOST_WORKSPACES_RESOURCE, action),
        };
        let arguments = match workspace {
            Some(workspace) => json!({"workspace": workspace}),
            None => json!({}),
        };
        request.argument = InvokeArgument::Json(arguments.as_object().cloned().unwrap());
        request
    };
    for action in [DELETE_WORKSPACE, BRANCH_OWN_WORKSPACE] {
        let signed = signed_host_request(ask(action, Some(here)), &scoped, &key).await;
        assert!(
            tilo_server_protocol::invocation::verify_host_invocation(
                &signed,
                &RevocationList::new(),
                tilo_clock::unix_now_ns(),
            )
            .is_ok(),
            "{action} acts on its own workspace"
        );
        let signed = signed_host_request(ask(action, Some(other)), &scoped, &key).await;
        assert_eq!(
            tilo_server_protocol::invocation::verify_host_invocation(
                &signed,
                &RevocationList::new(),
                tilo_clock::unix_now_ns(),
            ),
            Err(tilo_server_protocol::invocation::InvocationError::OutOfScope),
            "{action} reaches no other workspace"
        );
    }
    // Making one names no workspace: its own check is the grant that makes workspaces.
    let signed = signed_host_request(ask(CREATE_OWN_WORKSPACE, None), &scoped, &key).await;
    assert!(
        tilo_server_protocol::invocation::verify_host_invocation(
            &signed,
            &RevocationList::new(),
            tilo_clock::unix_now_ns(),
        )
        .is_ok(),
        "making a workspace names none to reach"
    );
    // A make that names the id of the workspace it makes takes a `workspace` argument and acts
    // on no workspace that exists: it is not proved against that id's reach.
    let mut made_under = ask(CREATE_OWN_WORKSPACE, Some(other));
    made_under.argument = InvokeArgument::Json(
        json!({"workspace": other, "name": "Another"})
            .as_object()
            .cloned()
            .unwrap(),
    );
    let signed = signed_host_request(made_under, &scoped, &key).await;
    assert!(
        tilo_server_protocol::invocation::verify_host_invocation(
            &signed,
            &RevocationList::new(),
            tilo_clock::unix_now_ns(),
        )
        .is_ok(),
        "a make names the workspace it makes, not one it acts on"
    );
}

/// A workspace this host handed to a person, as a deployment hands its
/// Lounge to its owner, is entered by a key of theirs at once: the invitation
/// the host answers it with admits the key on its person's certificate, as no
/// invitation gives the owner's place, and the workspace stays theirs.
#[tokio::test]
async fn a_key_of_the_person_a_workspace_was_handed_to_enters_it() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces();
    let home = open(workspaces).await;
    let host = super::super::tests::host_dispatch(workspaces);

    let ada = SigningKey::from_bytes(&rand::random());
    let person = ada.verifying_key().to_bytes();
    workspaces
        .declare_owner(&home, person, Some("Ada"))
        .await
        .unwrap();
    let backend_signer = SigningKey::from_bytes(&rand::random());
    let backend = certified(
        &ada,
        &backend_signer,
        DeviceCapabilities::server_key_grant(),
    );
    let entering = own_as_key(&host, &backend, json!({"workspace": home})).await;
    assert_eq!(entering.workspace.workspace, home);
    join(workspaces, &entering, (&backend_signer, &backend)).await;
    assert_eq!(
        access(workspaces, &home, person)
            .await
            .map(|(role, _)| role),
        Some(Role::Owner),
        "the key's person owns the workspace it entered"
    );
    server.shutdown().await;
}

/// An owner's key makes the workspace and holds it, but a key is no device of
/// the person's own: it hands the workspace on to nobody and makes no
/// administrator, and the workspace's refusal names the rule for each. A
/// device of the owner's makes an administrator, whose own key then brings
/// people in at a role; a key makes no owner, and an editor's key adds nobody.
#[tokio::test]
async fn an_owners_key_administers_nothing_and_a_device_of_theirs_makes_an_administrator() {
    let site = Site::new().await;
    let (workspaces, host, ada, _) = site.parts();

    let ada_signer = SigningKey::from_bytes(&rand::random());
    let ada_key = certified(ada, &ada_signer, DeviceCapabilities::server_key_grant());
    let created = own_as_key(host, &ada_key, json!({"name": "Lounge"})).await;
    join(workspaces, &created, (&ada_signer, &ada_key)).await;
    let workspace = &created.workspace;
    assert!(
        workspaces
            .is_owner(&workspace.workspace, ada.verifying_key().to_bytes())
            .await,
        "the workspace Ada made here is hers"
    );

    // Grace has never been here. Ada's key hands the workspace to nobody: that
    // is the owner's own, signed on a device of hers.
    let grace = SigningKey::from_bytes(&rand::random());
    let grace_person = grace.verifying_key().to_bytes();
    let handed = add_member(host, workspace, &ada_key, &grace, "owner").await;
    assert!(
        matches!(&handed, Err(ActionCallError::Refused { reason, .. })
            if reason.contains("only the workspace's owner hands the workspace to someone else")),
        "{handed:?}"
    );
    assert!(
        !workspaces
            .is_owner(&workspace.workspace, grace_person)
            .await
    );

    // Nor does Ada's key make Grace an administrator: the administration is a
    // device of the person's own, and the refusal says so.
    let made = add_member(host, workspace, &ada_key, &grace, "administrator").await;
    assert!(
        matches!(&made, Err(ActionCallError::Refused { reason, .. })
            if reason.contains("may not make administrators")),
        "{made:?}"
    );
    assert_eq!(
        access(workspaces, &workspace.workspace, grace_person).await,
        None,
        "a key making nobody an administrator left Grace out"
    );

    // A device of Ada's, in by a row it signs itself, makes Grace an administrator by her key.
    let laptop = SigningKey::from_bytes(&rand::random());
    let ada_device = certified_as(ada, &laptop, DeviceCapabilities::member(), "Ada's laptop");
    workspaces
        .enter(&workspace.workspace, (&ada_device, &laptop))
        .await
        .unwrap();
    made_as(
        workspaces,
        &workspace.workspace,
        &ada_device,
        tilo_peer_state::workspace_membership::WorkspaceMembershipCommand::Place {
            person: grace_person,
            place: tilo_peer_state::workspace_membership::MemberPlace::Administrator,
            name: Some("Someone".to_owned()),
        },
    )
    .await
    .unwrap();
    let listed = Value::Array(workspaces.members(&workspace.workspace).await.unwrap());
    let row = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|member| member["actor"]["member"]["person"] == hex::encode(grace_person))
        .cloned()
        .unwrap_or_else(|| panic!("Grace is listed: {listed}"));
    assert_eq!(
        (row["owner"].clone(), row["administrator"].clone()),
        (json!(false), json!(true))
    );

    // Her own key enters, before any device of hers joined, and brings Hal in
    // at a role: letting people in is the one governance a key keeps.
    let grace_key = entered(host, workspaces, workspace, &grace).await;
    let hal = SigningKey::from_bytes(&rand::random());
    add_member(host, workspace, &grace_key, &hal, "editor")
        .await
        .unwrap();
    let hal_person = hal.verifying_key().to_bytes();
    assert_eq!(
        access(workspaces, &workspace.workspace, hal_person).await,
        Some((Role::Editor, false))
    );

    // The administration is no key's, hers included: she makes no
    // administrator and no owner.
    let made_administrator = add_member(host, workspace, &grace_key, &hal, "administrator").await;
    assert!(
        matches!(&made_administrator, Err(ActionCallError::Refused { reason, .. })
            if reason.contains("may not make administrators")),
        "{made_administrator:?}"
    );
    assert_eq!(
        access(workspaces, &workspace.workspace, hal_person).await,
        Some((Role::Editor, false)),
        "the refusal changed nothing"
    );
    let refused = add_member(host, workspace, &grace_key, &hal, "owner").await;
    assert!(
        matches!(&refused, Err(ActionCallError::Refused { reason, .. })
            if reason.contains("only the workspace's owner hands the workspace to someone else")),
        "{refused:?}"
    );
    assert!(!workspaces.is_owner(&workspace.workspace, hal_person).await);

    // Hal, an editor, adds nobody: the action is not his.
    let hal_key = entered(host, workspaces, workspace, &hal).await;
    let stranger = SigningKey::from_bytes(&rand::random());
    let by_editor = add_member(host, workspace, &hal_key, &stranger, "viewer").await;
    assert!(by_editor.is_err(), "{by_editor:?}");
    site.server.shutdown().await;
}

/// `person`'s server key, certified and entered into `workspace` as the person's own.
async fn entered(
    host: &ServiceWorkspaceActions,
    workspaces: &Workspaces,
    workspace: &tilo_server_protocol::workspaces::WorkspaceListing,
    person: &SigningKey,
) -> DeviceCert {
    let key_signer = SigningKey::from_bytes(&rand::random());
    let key = certified(person, &key_signer, DeviceCapabilities::server_key_grant());
    let entering = own_as_key(host, &key, json!({"workspace": workspace.workspace})).await;
    join(workspaces, &entering, (&key_signer, &key)).await;
    key
}

/// `cert` asks the host to add `person` to `workspace` as `role`, named "Someone".
async fn add_member(
    host: &ServiceWorkspaceActions,
    workspace: &tilo_server_protocol::workspaces::WorkspaceListing,
    cert: &DeviceCert,
    person: &SigningKey,
    role: &str,
) -> Result<Value, ActionCallError> {
    govern(
        host,
        workspace,
        cert,
        super::super::ADD_MEMBER,
        json!({
            "person": hex::encode(person.verifying_key().to_bytes()),
            "role": role,
            "name": "Someone",
        }),
    )
    .await
}

/// `device`'s person asks this host to list its workspaces, as the entry's
/// account path does.
async fn listed_for(
    host: &ServiceWorkspaceActions,
    device: &DeviceCert,
) -> Vec<tilo_server_protocol::workspaces::WorkspaceListing> {
    let mut ask = own_request(json!({}));
    ask.target.address.action = tilo_server_protocol::workspaces::LIST_WORKSPACES.into();
    serde_json::from_value(invoke(host, device, ask).await.unwrap()).unwrap()
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one workspace's people and its listing read top to bottom"
)]
async fn people_are_named_as_people_and_their_listing_names_what_they_were_invited_into() {
    use tilo_actions::remote::WORKSPACE_INVITE;
    let site = Site::new().await;
    let (workspaces, host, ada, ada_person) = site.parts();

    // Ada's backend makes her workspace, enters it as her, and invites a
    // reviewer into it.
    let backend_key = SigningKey::from_bytes(&rand::random());
    let backend = certified_as(
        ada,
        &backend_key,
        DeviceCapabilities::server_key_grant(),
        "Ada's backend",
    );
    let created = own_as_key(host, &backend, json!({"name": "Applicant: Jane Doe"})).await;
    join(workspaces, &created, (&backend_key, &backend)).await;
    let workspace = &created.workspace;
    let invited = govern(
        host,
        workspace,
        &backend,
        WORKSPACE_INVITE,
        json!({"role": "editor"}),
    )
    .await
    .unwrap();
    let rosa = SigningKey::from_bytes(&rand::random());
    let rosa_person = rosa.verifying_key().to_bytes();
    let page_key = SigningKey::from_bytes(&rand::random());
    let page = certified_as(&rosa, &page_key, DeviceCapabilities::member(), "Rosa Ortiz");
    join_with(
        workspaces,
        hex::decode(invited["invitation"].as_str().unwrap()).unwrap(),
        (&page_key, &page),
    )
    .await;

    // Ada follows another invitation on a device of her own, and her agent's
    // key enters the workspace as her too: a key of hers never names her.
    let theirs = govern(
        host,
        workspace,
        &backend,
        WORKSPACE_INVITE,
        json!({"role": "editor"}),
    )
    .await
    .unwrap();
    let ada_key = SigningKey::from_bytes(&rand::random());
    let ada_page = certified_as(ada, &ada_key, DeviceCapabilities::member(), "Ada");
    join_with(
        workspaces,
        hex::decode(theirs["invitation"].as_str().unwrap()).unwrap(),
        (&ada_key, &ada_page),
    )
    .await;
    let agent_key = SigningKey::from_bytes(&rand::random());
    let now = tilo_clock::unix_now_ns();
    let mut agent = prepare_minted_grant(
        &backend,
        agent_key.verifying_key().to_bytes(),
        hex::decode(workspace.workspace.replace('-', ""))
            .unwrap()
            .try_into()
            .unwrap(),
        "Jane Doe's agent",
        now,
        now + 60_000_000_000,
    );
    sign_device_cert(&mut agent, &backend_key).unwrap();
    // A key minted for one workspace enters it with the invitation the key
    // that minted it asks for, as the entry hands it over.
    let entering = own_as_key(host, &backend, json!({"workspace": workspace.workspace})).await;
    join(workspaces, &entering, (&agent_key, &agent)).await;

    // The people in it: Ada under her own name, its owner and administrator,
    // Rosa under hers, and no row for the host's device that runs it or for
    // any key of theirs.
    let members = Value::Array(workspaces.members(&workspace.workspace).await.unwrap());
    let rows = members.as_array().unwrap();
    let row = |person: &[u8; 32]| {
        rows.iter()
            .find(|row| row["actor"]["member"]["person"] == hex::encode(*person))
            .cloned()
            .unwrap_or_else(|| panic!("{person:02x?} has a row in {members}"))
    };
    let ada_row = row(&ada_person);
    assert_eq!(ada_row["name"], "Ada", "{members}");
    assert_eq!(ada_row["owner"], true, "{members}");
    assert_eq!(ada_row["administrator"], true, "{members}");
    let rosa_row = row(&rosa_person);
    assert_eq!(rosa_row["name"], "Rosa Ortiz", "{members}");
    assert_eq!(rosa_row["role"], "editor", "{members}");
    assert_eq!(rosa_row["owner"], false, "{members}");
    assert_eq!(rows.len(), 2, "the two people, and no one else: {members}");
    assert!(
        !rows
            .iter()
            .any(|row| row["actor"]["member"]["person"] == hex::encode(site.owner.user_public_key)),
        "the host's device runs the workspace without being one of its people: {members}"
    );
    assert!(
        !rows
            .iter()
            .any(|row| row["name"] == "Jane Doe's agent" || row["name"] == "Ada's backend"),
        "a key of theirs names its key, never its person: {members}"
    );

    // Each person's listing names the workspaces they are in with the part
    // they take: Ada's own is hers as its owner, and the workspace she was
    // invited into is Rosa's as an editor.
    let ada_listing = Box::pin(listed_for(host, &backend)).await;
    assert_eq!(
        ada_listing
            .iter()
            .map(|one| (one.workspace.as_str(), one.role.as_deref()))
            .collect::<Vec<_>>(),
        [(workspace.workspace.as_str(), Some("owner"),)],
        "the workspace of her own"
    );
    let rosa_listing = Box::pin(listed_for(host, &page)).await;
    assert_eq!(
        rosa_listing
            .iter()
            .map(|one| (
                one.workspace.as_str(),
                one.name.as_str(),
                one.role.as_deref()
            ))
            .collect::<Vec<_>>(),
        [(
            workspace.workspace.as_str(),
            "Applicant: Jane Doe",
            Some("editor"),
        )],
        "the workspace she was invited into"
    );
    site.server.shutdown().await;
}

fn delete_request(workspace: &str) -> InvokeRequest {
    let mut request =
        super::super::tests::request("", DELETE_WORKSPACE, json!({ "workspace": workspace }));
    request.target = tilo_actions::remote::RemoteActionTarget {
        provider: HOST_ACTIONS_PROVIDER.into(),
        address: tilo_actions::ActionAddress::new(HOST_WORKSPACES_RESOURCE, DELETE_WORKSPACE),
    };
    request
}

#[tokio::test]
async fn only_its_owner_deletes_a_workspace_and_everything_it_kept_goes_with_it() {
    let site = Site::new().await;
    let (workspaces, host, root, _) = site.parts();
    // A person's server key makes a workspace for a customer, and keeps it: the key acts as its
    // person, so nobody is asked.
    let key = SigningKey::from_bytes(&rand::random());
    let server = certified(root, &key, DeviceCapabilities::server_key_grant());
    let created = own_as_key(host, &server, json!({"name": "Applicant: Jane Doe"})).await;
    let workspace = created.workspace.workspace.clone();
    let workspace_id = created.workspace.workspace_id;
    join(workspaces, &created, (&key, &server)).await;
    let stored = site.dir.path().join("workspaces");
    let record = stored.join(format!("{workspace}.workspace"));
    assert!(record.exists());
    let person = root.verifying_key().to_bytes();
    assert!(workspaces.owns(&person, &workspace));

    // A key for that one workspace deletes nothing: it is not offered.
    let narrow = certified(
        root,
        &SigningKey::from_bytes(&rand::random()),
        DeviceCapabilities::agent_grant(AgentScope::Workspace([7; 16])),
    );
    assert!(matches!(
        on_host(host, &narrow, &as_key(&narrow), delete_request(&workspace)).await,
        Err(ActionCallError::Refused { .. })
    ));
    // Nor does anyone else, who learns only that it is not theirs.
    let (_, stranger) = guest_device();
    let refused = invoke(host, &stranger, delete_request(&workspace)).await;
    assert!(
        matches!(&refused, Err(ActionCallError::Refused { reason }) if AdminRefusal::from_reason(reason) == Some(AdminRefusal::NotYourOwn)),
        "{refused:?}"
    );
    assert!(record.exists(), "a refusal deletes nothing");

    // Its owner's key deletes it once they say yes, on a device of theirs that signs the
    // deletion: a key for their programs ends nothing by itself.
    let approving = Answering::approving_on(&their_laptop(root));
    let receipt = on_host(host, &server, &as_key(&server), delete_request(&workspace))
        .await
        .unwrap();
    let asked = approving.asked();
    assert_eq!(asked.len(), 1, "its person is asked once: {asked:?}");
    assert!(asked[0].destructive, "asked as a deletion: {asked:?}");
    let ReceiptStatus::Completed { output } = receipt.status else {
        panic!("the owner deletes their workspace: {receipt:?}");
    };
    assert_eq!(output.value, Some(json!({ "deleted": workspace })));

    // It is gone from every listing and from what its person keeps.
    assert!(!workspaces.owns(&person, &workspace));
    assert!(workspaces.own_workspaces_of(&person).is_empty());
    assert!(
        !workspaces
            .list()
            .await
            .iter()
            .any(|summary| summary.workspace == workspace)
    );
    let account = workspaces.own_account(&person).unwrap();
    assert!(
        account.subscription.unwrap().usage.workspaces.is_empty(),
        "what it kept no longer counts against its person"
    );
    // Nothing of it stays on disk but the mark that it was deleted.
    assert!(!record.exists());
    assert!(stored.join(format!("{workspace}.deleted")).exists());
    let left: Vec<String> = std::fs::read_dir(&stored)
        .unwrap()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.starts_with(workspace.as_str()))
        .collect();
    assert_eq!(left, [format!("{workspace}.deleted")]);
    assert!(
        !site
            .dir
            .path()
            .join("workspaces")
            .join(workspace_id.to_string())
            .exists()
    );

    // Deleting it again, or making it again under its identity, is refused.
    let again = on_host(host, &server, &as_key(&server), delete_request(&workspace)).await;
    assert!(
        matches!(&again, Err(ActionCallError::Refused { reason }) if AdminRefusal::from_reason(reason) == Some(AdminRefusal::NotYourOwn)),
        "{again:?}"
    );
    assert!(
        workspaces
            .create_workspace("Again", Some(&workspace))
            .await
            .is_err()
    );
}

/// Only the owner its governance names deletes a workspace the site keeps for a person: the
/// site's own person deletes nothing of another person's.
#[tokio::test]
async fn the_sites_person_deletes_no_workspace_of_another_person() {
    let site = Site::new().await;
    let (workspaces, host, root, _) = site.parts();
    let signing = SigningKey::from_bytes(&rand::random());
    let key = certified(root, &signing, DeviceCapabilities::server_key_grant());
    let created = own_as_key(host, &key, json!({"name": "Applicant"})).await;
    let workspace = created.workspace.workspace.clone();

    let (_, site_device) = hosting_device();
    let refused = invoke(host, &site_device, delete_request(&workspace)).await;
    assert!(
        matches!(&refused, Err(ActionCallError::Refused { reason }) if AdminRefusal::from_reason(reason) == Some(AdminRefusal::NotYourOwn)),
        "the site's person deleted another person's workspace: {refused:?}"
    );
    assert!(
        workspaces.summary(&workspace).await.is_ok(),
        "a refusal deletes nothing"
    );
    site.server.shutdown().await;
}

/// A workspace that sleeps here is still not the site's person's to delete: its governance names
/// whose it is, asked of it as it sleeps too.
#[tokio::test]
async fn a_sleeping_workspace_is_no_more_the_sites_persons_to_delete() {
    let site = Site::new().await;
    let (workspaces, host, root, _) = site.parts();
    let signing = SigningKey::from_bytes(&rand::random());
    let key = certified(root, &signing, DeviceCapabilities::server_key_grant());
    let created = own_as_key(host, &key, json!({"name": "Applicant"})).await;
    let workspace = created.workspace.workspace.clone();
    assert!(workspaces.hibernate(&workspace).await.unwrap());
    assert!(workspaces.is_hibernated(&workspace));

    let (_, site_device) = hosting_device();
    let refused = invoke(host, &site_device, delete_request(&workspace)).await;
    assert!(
        matches!(&refused, Err(ActionCallError::Refused { reason }) if AdminRefusal::from_reason(reason) == Some(AdminRefusal::NotYourOwn)),
        "the site's person deleted a sleeping workspace of another person's: {refused:?}"
    );
    assert!(
        workspaces.summary(&workspace).await.is_ok(),
        "a refusal deletes nothing"
    );
    site.server.shutdown().await;
}

/// A stranger asking to delete a sleeping workspace wakes nothing: what a device may be shown is
/// answered from memory first, so a refused call leaves the workspace asleep, as a call about one
/// this device does not have does.
#[tokio::test]
async fn a_strangers_refused_delete_leaves_a_sleeping_workspace_asleep() {
    let site = Site::new().await;
    let (workspaces, host, root, _) = site.parts();
    let signing = SigningKey::from_bytes(&rand::random());
    let key = certified(root, &signing, DeviceCapabilities::server_key_grant());
    let created = own_as_key(host, &key, json!({"name": "Applicant"})).await;
    let workspace = created.workspace.workspace.clone();
    assert!(workspaces.hibernate(&workspace).await.unwrap());
    assert!(workspaces.is_hibernated(&workspace));

    let (_, stranger) = guest_device();
    let refused = invoke(host, &stranger, delete_request(&workspace)).await;
    assert!(
        matches!(&refused, Err(ActionCallError::Refused { reason }) if AdminRefusal::from_reason(reason) == Some(AdminRefusal::NotYourOwn)),
        "a stranger was refused: {refused:?}"
    );
    assert!(
        workspaces.is_hibernated(&workspace),
        "a stranger's refused delete woke the workspace"
    );
    site.server.shutdown().await;
}

/// A workspace of a person's own here, given away from a device of theirs to `heir` through its
/// governance: the workspace, and the device it was given away from.
async fn given_away(site: &Site, heir: &SigningKey) -> (String, DeviceCert) {
    let (workspaces, host, root, _) = site.parts();
    let signing = SigningKey::from_bytes(&rand::random());
    let key = certified(root, &signing, DeviceCapabilities::server_key_grant());
    let created = own_as_key(host, &key, json!({"name": "Applicant"})).await;
    let workspace = created.workspace.workspace.clone();
    let signer = SigningKey::from_bytes(&rand::random());
    let giver = certified(root, &signer, DeviceCapabilities::member());
    workspaces
        .enter(&workspace, (&giver, &signer))
        .await
        .expect("a device of the owner's enters the workspace");
    made_as(
        workspaces,
        &workspace,
        &giver,
        tilo_peer_state::workspace_membership::WorkspaceMembershipCommand::Place {
            person: heir.verifying_key().to_bytes(),
            place: tilo_peer_state::workspace_membership::MemberPlace::Owner,
            name: None,
        },
    )
    .await
    .expect("the workspace is given away");
    (workspace, giver)
}

/// A person who gave a workspace of their own away deletes it no more: only the owner its
/// governance names now may delete it, and it is no longer listed as theirs.
#[tokio::test]
async fn a_former_owner_who_is_not_the_sites_person_deletes_no_more() {
    let site = Site::new().await;
    let (workspaces, host, _, _) = site.parts();
    let heir = SigningKey::from_bytes(&rand::random());
    let (workspace, giver) = given_away(&site, &heir).await;
    assert!(
        !workspaces.owns(&giver.user_public_key, &workspace),
        "the workspace is still listed as the giver's own"
    );

    let refused = invoke(host, &giver, delete_request(&workspace)).await;
    assert!(
        matches!(&refused, Err(ActionCallError::Refused { reason }) if AdminRefusal::from_reason(reason) == Some(AdminRefusal::NotYourOwn)),
        "the person who gave the workspace away deleted it: {refused:?}"
    );
    assert!(
        workspaces.summary(&workspace).await.is_ok(),
        "a refusal deletes nothing"
    );
    site.server.shutdown().await;
}

/// The person a workspace was handed to deletes it: what was given away is the new owner's.
#[tokio::test]
async fn the_new_owner_deletes_a_workspace_handed_on_to_them() {
    let site = Site::new().await;
    let (workspaces, host, _, _) = site.parts();
    let heir = SigningKey::from_bytes(&rand::random());
    let (workspace, _) = given_away(&site, &heir).await;

    let heir_device = their_laptop(&heir);
    let deleted = invoke(host, &heir_device, delete_request(&workspace)).await;
    assert_eq!(
        deleted,
        Ok(json!({ "deleted": workspace })),
        "the new owner deletes what was handed to them"
    );
    assert!(
        workspaces.summary(&workspace).await.is_err(),
        "the workspace is deleted"
    );
    site.server.shutdown().await;
}

/// A workspace handed to the site's own person through its governance is theirs after it goes to
/// sleep too: the list a sleeping workspace refuses with is its governance's, which names them as
/// the owner a change of hands made.
#[tokio::test]
async fn the_sites_person_deletes_a_sleeping_workspace_handed_to_them() {
    let site = Site::new().await;
    let (workspaces, _, _, _) = site.parts();
    let theirs = SigningKey::from_bytes(&[1; 32]);
    assert_eq!(
        theirs.verifying_key().to_bytes(),
        site.owner.user_public_key,
        "the site's own person"
    );
    let (workspace, _) = given_away(&site, &theirs).await;
    assert!(workspaces.hibernate(&workspace).await.unwrap());
    assert!(workspaces.is_hibernated(&workspace));

    workspaces
        .delete(&workspace, site.owner.user_public_key, None)
        .await
        .expect("the owner deletes the sleeping workspace handed to them");
    assert!(
        workspaces.summary(&workspace).await.is_err(),
        "the workspace is deleted"
    );
    site.server.shutdown().await;
}

/// A workspace the site keeps for another person is listed without the site's own person, asleep
/// as it is awake: the stub keeps the list a sleeping workspace refuses with, which names them.
#[tokio::test]
async fn a_sleeping_workspace_is_listed_as_an_awake_one_is() {
    let site = Site::new().await;
    let (workspaces, host, root, _) = site.parts();
    let signing = SigningKey::from_bytes(&rand::random());
    let key = certified(root, &signing, DeviceCapabilities::server_key_grant());
    let created = own_as_key(host, &key, json!({"name": "Applicant"})).await;
    let workspace = created.workspace.workspace.clone();
    let host_person = hex::encode(site.owner.user_public_key);

    let awake = workspaces
        .list()
        .await
        .into_iter()
        .find(|summary| summary.workspace == workspace)
        .expect("the workspace is listed")
        .members;
    assert!(!awake.is_empty(), "its people are listed");
    assert!(
        awake
            .iter()
            .all(|member| member.id.person_id() != Some(host_person.as_str())),
        "the site's own person is no member of what it lists awake"
    );

    assert!(workspaces.hibernate(&workspace).await.unwrap());
    let asleep = workspaces
        .list()
        .await
        .into_iter()
        .find(|summary| summary.workspace == workspace)
        .expect("the sleeping workspace is listed")
        .members;
    assert_eq!(
        asleep.len(),
        awake.len(),
        "a sleeping workspace is listed with the people it was awake"
    );
    assert!(
        asleep
            .iter()
            .all(|member| member.id.person_id() != Some(host_person.as_str())),
        "a sleeping workspace leaves the site's own person out as an awake one does"
    );
    site.server.shutdown().await;
}

/// A sleeping workspace that cannot be opened is not answered as one this device does not have:
/// its owner hears what went wrong. A stranger still hears what a workspace this device does not
/// have is answered with.
#[tokio::test]
async fn an_owner_hears_why_a_sleeping_workspace_does_not_open() {
    let site = Site::new().await;
    let (workspaces, host, root, person) = site.parts();
    let signing = SigningKey::from_bytes(&rand::random());
    let key = certified(root, &signing, DeviceCapabilities::server_key_grant());
    let created = own_as_key(host, &key, json!({"name": "Applicant"})).await;
    let workspace = created.workspace.workspace.clone();
    assert!(workspaces.hibernate(&workspace).await.unwrap());
    // Its record no longer reads, so waking it fails.
    let record = site
        .dir
        .path()
        .join("workspaces")
        .join(format!("{workspace}.workspace"));
    std::fs::write(&record, b"not a workspace record").unwrap();

    let refused = workspaces.delete(&workspace, person, None).await;
    let words = refused
        .as_ref()
        .expect_err("the owner hears why their sleeping workspace does not open");
    assert_eq!(
        words, "The workspace did not open: its data on this device can't be read.",
        "it says it did not open, in words a person can act on: {words}"
    );
    assert!(
        !words.contains("does not have that workspace"),
        "never the words a workspace this device does not have is answered with: {words}"
    );
    let (_, stranger) = guest_device();
    assert_eq!(
        workspaces
            .delete(&workspace, stranger.user_public_key, None)
            .await,
        Err("this device does not have that workspace".to_owned()),
        "a stranger hears what a workspace this device does not have is answered with"
    );
    assert!(
        workspaces.is_hibernated(&workspace),
        "a failed opening keeps the workspace as it was"
    );
    site.server.shutdown().await;
}

/// A workspace that does not open says so to its owner, in words, on the host's own deletion
/// operation too: never that it is someone else's, nor that it is not here.
#[tokio::test]
async fn the_owner_hears_a_workspace_that_does_not_open_in_words() {
    let site = Site::new().await;
    let (workspaces, host, _, _) = site.parts();
    let made = workspaces.create("Sleeping").await.unwrap();
    assert!(workspaces.hibernate(&made.workspace).await.unwrap());
    // Its record no longer reads, so waking it fails.
    let record = site
        .dir
        .path()
        .join("workspaces")
        .join(format!("{}.workspace", made.workspace));
    std::fs::write(&record, b"not a workspace record").unwrap();

    let refused = invoke(host, &site.owner, delete_request(&made.workspace))
        .await
        .expect_err("the owner's sleeping workspace does not open");
    let ActionCallError::Refused { reason } = &refused else {
        panic!("the owner hears why it did not open: {refused:?}");
    };
    assert_eq!(
        reason, "The workspace did not open: its data on this device can't be read.",
        "the owner hears it did not open, in words a person can act on: {reason}"
    );
    assert_ne!(
        reason,
        &AdminRefusal::NotYourOwn.to_reason(),
        "and not that it is someone else's"
    );
    assert!(
        workspaces.is_hibernated(&made.workspace),
        "a failed opening keeps the workspace as it was"
    );
    site.server.shutdown().await;
}

/// A workspace whose record did not read as the host opened is closed after a restart, and its
/// owner hears that it is here but does not open: on the direct deletion and on the host's own
/// operation, never that it is missing or someone else's.
#[tokio::test]
async fn an_owner_hears_a_closed_workspace_after_a_restart() {
    let site = Site::new().await;
    let (_, host, root, person) = site.parts();
    let signing = SigningKey::from_bytes(&rand::random());
    let key = certified(root, &signing, DeviceCapabilities::server_key_grant());
    let created = own_as_key(host, &key, json!({"name": "Applicant"})).await;
    let workspace = created.workspace.workspace.clone();
    {
        let (workspaces, _, _, _) = site.parts();
        assert!(workspaces.hibernate(&workspace).await.unwrap());
    }
    // Its record no longer reads, so opening again leaves it closed.
    let record = site
        .dir
        .path()
        .join("workspaces")
        .join(format!("{workspace}.workspace"));
    std::fs::write(&record, b"not a workspace record").unwrap();
    let Site {
        dir, server, keys, ..
    } = site;
    server.shutdown().await;
    let (hkey, hcert) = hosting_device();
    let again =
        crate::workspaces::fixtures::test_host_holding(dir.path(), &hkey, &hcert, keys).await;
    let workspaces = again.workspaces();
    // The host opens with what it serves of people's own again, as its embedder asks every
    // start: the index of whose each workspace is says who its owner is.
    workspaces
        .offer_own_workspaces(OwnWorkspaceOffer::free("tilo.test"))
        .expect("the host offers workspaces of people's own");
    assert!(
        workspaces.closed_workspace(&workspace).is_some(),
        "a record that does not read leaves the workspace closed"
    );

    let direct = workspaces
        .delete(&workspace, person, None)
        .await
        .expect_err("the owner hears that it is here but does not open");
    assert_eq!(
        direct, "The workspace did not open: its data on this device can't be read.",
        "the owner reads that its data can't be read, and no file or version"
    );
    let (_, stranger) = guest_device();
    assert_eq!(
        workspaces
            .delete(&workspace, stranger.user_public_key, None)
            .await,
        Err("this device does not have that workspace".to_owned()),
        "a stranger hears what a workspace this device does not have is answered with"
    );

    let host = crate::workspaces::fixtures::host_dispatch(workspaces);
    let refused = invoke(&host, &key, delete_request(&workspace))
        .await
        .expect_err("the owner hears the same on the host's operation");
    assert!(
        matches!(&refused, ActionCallError::Refused { reason } if reason == &direct),
        "the host's operation says what the workspace is, not that it is someone else's: {refused:?}"
    );
    let refused = invoke(&host, &stranger, delete_request(&workspace)).await;
    assert!(
        matches!(&refused, Err(ActionCallError::Refused { reason }) if AdminRefusal::from_reason(reason) == Some(AdminRefusal::NotYourOwn)),
        "a stranger hears what a workspace that is not theirs is answered with: {refused:?}"
    );
    assert!(
        workspaces.closed_workspace(&workspace).is_some(),
        "a refusal deletes nothing"
    );
    again.shutdown().await;
}

/// A host keeping workspaces of people's own, with one listed workspace its
/// entry takes people into by invitation only and keeps a wait list for: the
/// setup the two checks below share. Returns the host's actions, its
/// workspaces, the listed workspace, a stranger who left an address there,
/// and the state directory they live in.
async fn held_host() -> (
    ServiceWorkspaceActions,
    Workspaces,
    String,
    (SigningKey, tilo_user_identity::DeviceCert),
    tempfile::TempDir,
) {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces().clone();
    workspaces
        .offer_own_workspaces(OwnWorkspaceOffer::free("tilo.test"))
        .unwrap();
    let host = super::super::tests::host_dispatch(&workspaces);
    // The site's home workspace: its entry, or an invitation into it, is the
    // one way to workspaces of one's own here. It takes people by invitation
    // and keeps their addresses.
    let lounge = home_of(&workspaces).await;
    workspaces
        .found_entry(&lounge, &owner, |entry| {
            *entry = tilo_action_policy::EntryPolicy {
                listing: Some(tilo_action_policy::ListingPolicy {
                    description: "Coffee and tea".into(),
                    default_role: tilo_action_policy::Role::Editor,
                }),
                invitation_only: true,
                wait_list_max: 1,
                contact: Some("hello@tilo.example".into()),
                mail: Some(tilo_action_policy::EntryMail {
                    from: "lounge@example.com".into(),
                    templates: None,
                }),
            }
        })
        .await
        .unwrap();
    let (stranger_key, stranger) = guest_device();
    assert!(
        workspaces
            .wait(
                &lounge,
                "stranger@example.org",
                WaitListSecrets {
                    removal: [1; 32],
                    confirm: Some([2; 32]),
                },
                "en",
                1,
            )
            .await
            .is_ok()
    );
    (host, workspaces, lounge, (stranger_key, stranger), dir)
}

/// The owner of a workspace whose entry takes people by invitation is let in
/// through that entry: nobody here may invite them, so an entry that turned its
/// own owner away would leave the workspace with nobody in it to invite
/// anyone.
#[tokio::test]
async fn the_owners_own_device_is_let_in_past_an_invitation_only_entry() {
    use tilo_server_protocol::directory::EntryJoin;

    let (key, owner) = hosting_device();
    let dir = tempfile::tempdir().unwrap();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces().clone();
    workspaces
        .offer_own_workspaces(OwnWorkspaceOffer::free("tilo.test"))
        .unwrap();
    let lounge = home_of(&workspaces).await;
    workspaces
        .found_entry(&lounge, &owner, |entry| {
            entry.listing = Some(tilo_action_policy::ListingPolicy {
                description: "Coffee and tea".into(),
                default_role: tilo_server_protocol::workspaces::Role::Editor,
            });
        })
        .await
        .unwrap();
    workspaces
        .found_entry(&lounge, &owner, |entry| entry.invitation_only = true)
        .await
        .unwrap();
    let refused = workspaces
        .admit_listed(
            &lounge,
            &EntryJoin {
                user_public_key: hex::encode(owner.user_public_key),
                display_name: "The operator".into(),
            },
        )
        .await
        .expect_err("a member's device joins as theirs, never as a stranger through the entry");
    assert!(
        matches!(
            refused,
            crate::workspaces::EntryRefusal::Refused(ref text)
                if text.contains("as one of yours")
        ),
        "{refused:?}"
    );
}

/// The wait list holds the entry: the invitation-only entry lets nobody in on
/// the strength of an address, and says it keeps one.
#[tokio::test]
async fn the_wait_list_holds_the_entry_and_lets_nobody_in_on_an_address() {
    use tilo_server_protocol::directory::EntryJoin;

    let (_, workspaces, lounge, (_, stranger), _state) = held_host().await;
    let refused = workspaces
        .admit_listed(
            &lounge,
            &EntryJoin {
                user_public_key: hex::encode(stranger.user_public_key),
                display_name: "Stranger".into(),
            },
        )
        .await
        .expect_err("an invitation-only entry admits nobody who left an address");
    assert!(
        matches!(refused, crate::workspaces::EntryRefusal::InvitationOnly),
        "{refused:?}"
    );
    let offered = workspaces.waiting_offer(&lounge).await;
    let said = refused.answer_with(offered.as_ref());
    assert!(
        said.wait_list && said.mail && said.contact.as_deref() == Some("hello@tilo.example"),
        "the refusal offers the wait list: {said:?}"
    );
    assert!(
        workspaces
            .own()
            .expect("this host keeps workspaces of people's own")
            .of(&stranger.user_public_key)
            .is_empty(),
        "a stranger at the wait list keeps nothing here"
    );
}

/// The wait list's refusal `result` carries: the entry's own, offering the
/// wait list it keeps, as the host refuses a person it never let in.
fn waits(result: &Result<impl std::fmt::Debug, ActionCallError>) {
    use tilo_server_protocol::directory::{EntryRefusalCode, EntryRefused};
    let Err(ActionCallError::Refused { reason }) = result else {
        panic!("a person never let in is refused: {result:?}");
    };
    let entry = EntryRefused::from_reason(reason)
        .unwrap_or_else(|| panic!("the refusal is the entry's: {reason}"));
    assert_eq!(entry.code, EntryRefusalCode::InvitationOnly, "{entry:?}");
    assert!(
        entry.wait_list && entry.mail && entry.contact.as_deref() == Some("hello@tilo.example"),
        "the refusal offers the wait list: {entry:?}"
    );
    assert!(entry.error.contains("wait list"), "{}", entry.error);
}

/// Anyone can make a root: a certificate it signed is no way past the entry.
/// A fresh root, a key of it and an agent's grant of it are each refused a
/// workspace of their own with the entry's refusal and its wait list, and the
/// host keeps nothing for them: no workspace, no workspace list.
#[tokio::test]
async fn a_fresh_root_and_its_keys_are_refused_with_the_wait_list() {
    let (host, workspaces, _, (_, stranger), _state) = held_host().await;
    // Its person allows what their agents ask of them.
    Answering::approving();
    waits(&create_own(&host, &stranger, json!({})).await);
    waits(&create_own(&host, &stranger, json!({"name": "Mine"})).await);
    let root = SigningKey::from_bytes(&rand::random());
    let grant = certified(
        &root,
        &SigningKey::from_bytes(&rand::random()),
        DeviceCapabilities::agent_grant(AgentScope::AllWorkspaces),
    );
    waits(
        &on_host(
            &host,
            &grant,
            &as_key(&grant),
            own_request(json!({"name": "Agent's"})),
        )
        .await,
    );
    let server = certified(
        &root,
        &SigningKey::from_bytes(&rand::random()),
        DeviceCapabilities::server_key_grant(),
    );
    waits(&on_host(&host, &server, &as_key(&server), own_request(json!({}))).await);
    for person in [stranger.user_public_key, root.verifying_key().to_bytes()] {
        assert!(
            workspaces.own_workspaces_of(&person).is_empty(),
            "nothing is kept for a person never let in"
        );
    }
}

/// A person the site let in (the home workspace's invitation redeemed, as
/// its entry hands one) makes a second and a third workspace of their own:
/// the wait list is at the entry, never in the way of someone already in.
/// A key they made for their own programs makes one too; a key for one
/// workspace makes none but enters its own. The stranger who only left an
/// address keeps nothing.
#[tokio::test]
async fn a_person_let_in_makes_as_many_workspaces_as_they_like() {
    let (host, workspaces, lounge, (_, stranger), _state) = held_host().await;
    // Its person allows what their agents ask of them.
    Answering::approving();
    let root = SigningKey::from_bytes(&rand::random());
    let person = root.verifying_key().to_bytes();
    let page_signer = SigningKey::from_bytes(&rand::random());
    let page = certified(&root, &page_signer, DeviceCapabilities::member());
    let invitation = let_in(&workspaces, &lounge, person).await;
    join_with(&workspaces, invitation, (&page_signer, &page)).await;
    let first = create_own(&host, &page, json!({"name": "Work"}))
        .await
        .unwrap();
    join(&workspaces, &first, (&page_signer, &page)).await;
    for name in ["Side project", "Third"] {
        create_own(&host, &page, json!({"name": name}))
            .await
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
    }
    assert_eq!(workspaces.own_workspaces_of(&person).len(), 3);

    // A key they made for their own programs, reaching all their workspaces, makes another.
    let own_key = certified(
        &root,
        &SigningKey::from_bytes(&rand::random()),
        DeviceCapabilities::server_key_grant(),
    );
    let keys = own_as_key(&host, &own_key, json!({"name": "Key's"})).await;
    assert_eq!(keys.workspace.name, "Key's");
    let mine = workspaces.own_workspaces_of(&person);
    assert_eq!(mine.len(), 4, "the key's is the person's own: {mine:?}");

    // A key for one of them enters that one.
    let work: [u8; 16] = hex::decode(first.workspace.workspace.replace('-', ""))
        .unwrap()
        .try_into()
        .unwrap();
    let narrow = certified(
        &root,
        &SigningKey::from_bytes(&rand::random()),
        DeviceCapabilities::agent_grant(AgentScope::Workspace(work)),
    );
    let entered = own_as_key(
        &host,
        &narrow,
        json!({"workspace": first.workspace.workspace.clone()}),
    )
    .await;
    assert_eq!(entered.workspace.workspace, first.workspace.workspace);
    assert_eq!(workspaces.own_workspaces_of(&person).len(), 4);

    assert!(
        workspaces
            .own_workspaces_of(&stranger.user_public_key)
            .is_empty(),
        "the stranger who only left an address keeps nothing here"
    );
}

/// Someone a person let in invited into their workspace enters it with any
/// key of theirs, and the invitation lets them past the site's invite-only
/// sign-up: whoever invited them let them in, so they make workspaces of
/// their own as well.
#[tokio::test]
async fn an_invited_member_enters_what_they_were_invited_into() {
    let (host, workspaces, lounge, (stranger_key, stranger), _state) = held_host().await;
    let (ada_signer, ada) = guest_device();
    let invitation = let_in(&workspaces, &lounge, ada.user_public_key).await;
    join_with(&workspaces, invitation, (&ada_signer, &ada)).await;
    let created = create_own(&host, &ada, json!({"name": "Shared"}))
        .await
        .unwrap();
    join(&workspaces, &created, (&ada_signer, &ada)).await;
    let invitation = workspaces
        .issue(
            &created.workspace.workspace,
            &ada,
            IssueInvitationRequest {
                request_id: rand::random(),
                role: Role::Editor,
                recipient_user_public_key: Some(stranger.user_public_key),
                invitee_name: None,
                expires_at_ns: tilo_clock::unix_now_ns().saturating_add(3_600_000_000_000),
                inviter_name: None,
            },
        )
        .await
        .unwrap()
        .signed_invitation;
    join_with(&workspaces, invitation, (&stranger_key, &stranger)).await;
    let entered = create_own(
        &host,
        &stranger,
        json!({"workspace": created.workspace.workspace.clone()}),
    )
    .await
    .unwrap();
    assert_eq!(entered.workspace.workspace, created.workspace.workspace);
    // Invited into a workspace here, they are past the site's invite-only
    // sign-up: a workspace of their own is theirs to make too.
    let mine = create_own(&host, &stranger, json!({"name": "Mine"}))
        .await
        .expect("someone invited anywhere here makes workspaces of their own");
    assert_ne!(mine.workspace.workspace, created.workspace.workspace);
}

/// A device of the person whose root is `root`, certified now for an hour, as
/// a page's root certifies a tab.
fn tab_of(root: &SigningKey, label: &str) -> (SigningKey, DeviceCert) {
    let key = SigningKey::from_bytes(&rand::random());
    let now = tilo_clock::unix_now_ns();
    let cert = member_cert_with(
        root,
        &key,
        label,
        now.saturating_sub(1_000_000_000),
        Some(now.saturating_add(3_600_000_000_000)),
    );
    (key, cert)
}

/// How `workspace` on `workspaces`' server answers `device` subscribing, as a
/// page's join does: admitted, or refused and why.
async fn subscribe(
    workspaces: &Workspaces,
    workspace: &str,
    device: &DeviceCert,
) -> Result<(), crate::workspace_access::DenyReason> {
    let hosted = workspaces.state(workspace).await.unwrap();
    let revocations = std::sync::RwLock::new(RevocationList::new());
    let policy = std::sync::RwLock::new(crate::policy::TrustPolicy::AllowAny);
    let environments = crate::environment::EnvironmentRegistry::default();
    let blocked = std::sync::RwLock::new(crate::workspaces::blocked::BlockedKeys::default());
    let own_user = workspaces.device_cert().user_public_key;
    let trust = crate::workspace_access::ServerTrust {
        revocations: &revocations,
        policy: &policy,
        blocked: &blocked,
        own_user: &own_user,
        environments: &environments,
    };
    let peer = crate::auth::AuthenticatedPeer {
        cert: device.clone(),
        user_public_key: device.user_public_key,
        device_public_key: device.device_public_key,
    };
    match crate::workspace_access::decide_now(
        &hosted,
        &trust,
        &peer,
        crate::workspace_access::WorkspaceOperation::Subscribe,
    ) {
        Some(crate::workspace_access::Decision::Admit) => Ok(()),
        Some(crate::workspace_access::Decision::Deny(reason)) => Err(reason),
        None => Err(crate::workspace_access::DenyReason::NotAMember),
    }
}

/// A person's key makes a workspace of their own, and a device of theirs joins it before any
/// of theirs has entered it: the workspace is theirs from the moment it is made, so their
/// first device comes in as its owner's, which the stranger's device below is still not.
#[tokio::test]
async fn a_persons_first_device_joins_their_own_workspace_before_any_entry() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces();
    let host = super::super::tests::host_dispatch(workspaces);
    let home = open(workspaces).await;
    let root = SigningKey::from_bytes(&rand::random());
    let_in(workspaces, &home, root.verifying_key().to_bytes()).await;

    // The person's key makes the workspace: no device of theirs has entered it.
    let (_, first) = tab_of(&root, "Firefox on Linux");
    let created = create_own(&host, &first, json!({"name": "Home"}))
        .await
        .unwrap();
    let workspace = created.workspace.workspace.clone();
    let (computer_key, computer) = tab_of(&root, "Ada's laptop");
    assert_eq!(
        subscribe(workspaces, &workspace, &computer).await,
        Err(crate::workspace_access::DenyReason::Unlisted),
        "the member list does not list the device before it lists itself"
    );
    let linked = list_itself_on_link(&server, &workspace, (&computer_key, &computer)).await;
    assert_eq!(
        subscribe(workspaces, &workspace, &computer).await,
        Ok(()),
        "a device of the person joins a workspace of their own before any of theirs entered"
    );
    linked.abort();
    assert_eq!(
        access(workspaces, &workspace, root.verifying_key().to_bytes()).await,
        Some((Role::Owner, true)),
        "the person owns the workspace made for them"
    );
    let (_, stranger) = guest_device();
    assert_eq!(
        subscribe(workspaces, &workspace, &stranger).await,
        Err(crate::workspace_access::DenyReason::NotAMember),
        "a stranger's device is still no member"
    );
    server.shutdown().await;
}

/// A person's browser keeps one device key per tab: the tab that set them up
/// redeemed the invitation into their own workspace, and a tab that comes
/// later on another key (a second tab, the same tab after its key slot was
/// taken) is a further device of theirs. It joins their workspace as theirs,
/// the way the entry lets a member's further device in, and the first tab
/// stays in; a stranger's device is still no member.
#[tokio::test]
async fn a_further_tab_of_the_person_joins_their_own_workspace_and_the_first_stays_in() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces();
    let host = super::super::tests::host_dispatch(workspaces);
    let home = open(workspaces).await;
    let root = SigningKey::from_bytes(&rand::random());
    let_in(workspaces, &home, root.verifying_key().to_bytes()).await;

    let (first_key, first) = tab_of(&root, "Firefox on Linux");
    let created = create_own(&host, &first, json!({"name": "Home"}))
        .await
        .unwrap();
    join(workspaces, &created, (&first_key, &first)).await;
    let workspace = created.workspace.workspace.clone();
    assert_eq!(subscribe(workspaces, &workspace, &first).await, Ok(()));

    let (later_key, later) = tab_of(&root, "Firefox on Linux");
    let linked = list_itself_on_link(&server, &workspace, (&later_key, &later)).await;
    linked.abort();
    assert_eq!(
        subscribe(workspaces, &workspace, &later).await,
        Ok(()),
        "a further tab of the person joins their own workspace"
    );
    let members = workspaces.summary(&workspace).await.unwrap().members;
    assert_eq!(
        members
            .iter()
            .filter(|member| member.root() == Some(later.user_public_key))
            .count(),
        1,
        "one person, on both tabs"
    );
    assert_eq!(
        subscribe(workspaces, &workspace, &first).await,
        Ok(()),
        "the first tab stays in"
    );

    let (_, stranger) = guest_device();
    assert_eq!(
        subscribe(workspaces, &workspace, &stranger).await,
        Err(crate::workspace_access::DenyReason::NotAMember),
        "a stranger's device is no member"
    );
    server.shutdown().await;
}

/// A browser asks for the person's own workspace by no id where none is kept: one is made, named
/// in the language they read, and it is theirs from then on, so the next press answers that one.
/// An id the host never made is refused, never read as the workspace the person has: with a
/// workspace per customer, a wrong id must fail, not land in another one.
#[tokio::test]
async fn a_person_workspace_asked_for_by_no_id_is_made_and_an_unknown_id_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces();
    let host = super::super::tests::host_dispatch(workspaces);
    let home = open(workspaces).await;
    let root = SigningKey::from_bytes(&rand::random());
    let person = root.verifying_key().to_bytes();
    let_in(workspaces, &home, person).await;

    let (first_key, first) = tab_of(&root, "Firefox on Linux");
    let made = create_own(&host, &first, json!({})).await.unwrap();
    assert_eq!(
        made.workspace.name,
        crate::i18n::workspace_name(None),
        "one they did not name is named in the language they read"
    );
    join(workspaces, &made, (&first_key, &first)).await;
    let own = made.workspace.workspace;
    assert_eq!(
        workspaces.own_workspaces_of(&person),
        std::slice::from_ref(&own),
        "the workspace is theirs"
    );

    // Another of their tabs asks by no id: it answers the one they made, not a second one.
    let (_, later) = tab_of(&root, "Firefox on Linux");
    let again = create_own(&host, &later, json!({})).await.unwrap();
    assert_eq!(
        again.workspace.workspace, own,
        "the first they made is the one their workspace is"
    );
    assert_eq!(
        workspaces.own_workspaces_of(&person),
        std::slice::from_ref(&own),
        "and no second one"
    );
    let unknown = uuid::Uuid::new_v4().to_string();
    let refused = create_own(&host, &later, json!({"workspace": unknown})).await;
    assert!(
        matches!(&refused, Err(ActionCallError::Refused { reason }) if AdminRefusal::from_reason(reason) == Some(AdminRefusal::NotYourOwn)),
        "{refused:?}"
    );

    // A person with no workspace yet is refused an id the host never made too.
    let newcomer = SigningKey::from_bytes(&rand::random());
    let_in(workspaces, &home, newcomer.verifying_key().to_bytes()).await;
    let refused = create_own(
        &host,
        &tab_of(&newcomer, "Chrome").1,
        json!({"workspace": uuid::Uuid::new_v4().to_string()}),
    )
    .await;
    assert!(
        matches!(&refused, Err(ActionCallError::Refused { reason }) if AdminRefusal::from_reason(reason) == Some(AdminRefusal::NotYourOwn)),
        "{refused:?}"
    );
    assert!(
        workspaces
            .own_workspaces_of(&newcomer.verifying_key().to_bytes())
            .is_empty()
    );

    // Another person's workspace is not theirs either.
    let theirs = Box::pin(create_own(
        &host,
        &tab_of(&newcomer, "Chrome").1,
        json!({"name": "Theirs"}),
    ))
    .await
    .unwrap()
    .workspace
    .workspace;
    let refused = create_own(&host, &later, json!({"workspace": theirs})).await;
    assert!(
        matches!(&refused, Err(ActionCallError::Refused { reason }) if AdminRefusal::from_reason(reason) == Some(AdminRefusal::NotYourOwn)),
        "{refused:?}"
    );
    server.shutdown().await;
}

/// Someone the operator declares an owner of the home workspace holds it by
/// their root from that moment: a server key of theirs lists the workspace,
/// enters it, and invites the next person in, with no device of theirs ever
/// having joined it.
#[tokio::test]
async fn a_declared_owners_key_lists_the_workspace_and_invites_before_any_device_joined() {
    use tilo_actions::remote::WORKSPACE_INVITE;
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces();
    let home = open(workspaces).await;
    let host = super::super::tests::host_dispatch(workspaces);

    let ada = SigningKey::from_bytes(&rand::random());
    let ada_person = ada.verifying_key().to_bytes();
    workspaces
        .change(
            &home,
            (workspaces.device_cert(), rand::random()),
            (
                ada_person,
                tilo_peer_state::workspace_membership::MemberPlace::Administrator,
            ),
        )
        .await
        .unwrap();

    let backend_key = SigningKey::from_bytes(&rand::random());
    let backend = certified(&ada, &backend_key, DeviceCapabilities::server_key_grant());
    let listed = Box::pin(listed_for(&host, &backend)).await;
    let lounge = listed
        .iter()
        .find(|listed| listed.workspace == home)
        .unwrap_or_else(|| panic!("the declared owner's key lists the home: {listed:?}"))
        .clone();

    let entering = own_as_key(&host, &backend, json!({"workspace": home})).await;
    assert_eq!(entering.workspace.workspace, home);
    join(workspaces, &entering, (&backend_key, &backend)).await;
    let issued = govern(
        &host,
        &lounge,
        &backend,
        WORKSPACE_INVITE,
        json!({"role": "editor"}),
    )
    .await
    .unwrap();
    assert!(issued["invitation"].is_string(), "{issued}");
    server.shutdown().await;
}

/// The operator a deployment's owner adds by key — as `tilo workspace people
/// add` does — is let in by the workspace's entry, and the workspace's page
/// offers their browser the host's own actions: their search lists them.
#[tokio::test]
async fn a_member_let_in_at_the_entry_is_offered_the_hosts_own_actions_on_a_page() {
    use tilo_server_protocol::entering::{Entered, Entering, Entry, Through};

    let (host, workspaces, lounge, _stranger, _dir) = held_host().await;
    let id = tilo_server_protocol::WorkspaceId::parse(&lounge).unwrap();
    let owner = workspaces.device_cert().clone();

    // The operator is made an administrator by their key, before any device of
    // theirs has been here.
    let operator = SigningKey::from_bytes(&rand::random());
    let added = settled(host.in_workspace(id).invoke(
        &caller(&owner),
        super::super::tests::request(
            &lounge,
            super::super::ADD_MEMBER,
            json!({
                "person": hex::encode(operator.verifying_key().to_bytes()),
                "role": "administrator",
                "name": "Maya",
            }),
        ),
    ))
    .await
    .unwrap();
    assert!(
        matches!(added.status, ReceiptStatus::Completed { .. }),
        "the owner adds the operator by their key: {added:?}"
    );

    // Their browser's tab enters through the entry, as the page's session does.
    let (tab_key, tab) = tab_of(&operator, "Chrome");
    let entered = workspaces
        .enter_signed(
            (&tab_key, &tab),
            Entry {
                entering: Entering {
                    workspace: lounge.clone(),
                    name: "Maya".into(),
                    request_id: rand::random(),
                    through: Through::Entry,
                    admission: Vec::new(),
                },
                access: None,
                proof: [0; 64],
            },
        )
        .await;
    assert!(
        matches!(entered, Entered::Admitted { .. }),
        "the operator's tab enters through the workspace's entry: {entered:?}"
    );

    // What the page's search asks: the host's own actions, by the words the
    // person typed. A workspace's own actions stand under paths in its tree
    // (`member.name` under its members), and the search finds them anyway.
    let page = workspaces
        .page_actions(id, &caller(&tab), "set your name")
        .await;
    let labels: Vec<String> = page
        .rows
        .into_iter()
        .filter_map(|row| row.action.map(|action| action.action_label))
        .collect();
    assert!(
        labels.iter().any(|label| label == "Set your name"),
        "the page offers the host's own actions: {labels:?}"
    );
}

/// A workspace handed to another person through its governance is that person's own here, not
/// the giver's: what it keeps counts against the person who owns it, and what its machine runs
/// unattended is theirs to set.
#[tokio::test]
async fn a_workspace_handed_on_is_no_more_the_givers_own() {
    let site = Site::new().await;
    let (workspaces, _, _, _) = site.parts();
    let heir = SigningKey::from_bytes(&rand::random());
    let heir_person = heir.verifying_key().to_bytes();
    let (workspace, giver) = given_away(&site, &heir).await;

    assert!(
        !workspaces.owns(&giver.user_public_key, &workspace),
        "the person who gave the workspace away still has it as one of their own"
    );
    assert!(
        workspaces.owns(&heir_person, &workspace),
        "the person it was handed to does not have it as one of their own"
    );
    let givers = workspaces
        .own_account(&giver.user_public_key)
        .expect("the giver still has an account here");
    let charged = givers
        .subscription
        .expect("the giver's account has a subscription")
        .usage
        .workspaces
        .into_iter()
        .find(|usage| usage.workspace == workspace);
    assert!(
        charged.is_none(),
        "the workspace still counts against the person who gave it away: {charged:?}"
    );
    let theirs = workspaces
        .own_account(&heir_person)
        .expect("the person it was handed to has an account here");
    assert!(
        theirs
            .subscription
            .expect("the heir's account has a subscription")
            .usage
            .workspaces
            .into_iter()
            .any(|usage| usage.workspace == workspace),
        "the workspace does not count against the person it was handed to"
    );
    site.server.shutdown().await;
}
