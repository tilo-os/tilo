//! Every device of the person enters each workspace their list shows on it, told by the list's
//! change. An always-on server keeps every workspace of the list instead: one its entry turns
//! keeping off for it lets go of, then enters again when keeping is turned back on.
#![allow(
    clippy::significant_drop_tightening,
    reason = "each test keeps the device serving the workspace to its end"
)]

use std::sync::Arc;
use std::sync::atomic::Ordering;

use ed25519_dalek::SigningKey;
use tilo_resource::Id;
use tilo_user_identity::{DeviceCapabilities, RevocationList, WorkspaceList};

use super::super::keeping::keep_listed;
use super::super::{Servers, apply, device_id, read};
use crate::workspaces::fixtures::{
    CompletionGate, TestGroupKeys, TestHost, device_cert, hosting_device, invitation_by,
    invitation_text, list_workspace, lists, test_host, test_host_holding,
    test_host_holding_as_member, test_host_with_completion_gate,
};
use crate::workspaces::{MemberDevice, Workspaces, person_workspace};
use tilo_server_protocol::WorkspaceId;
use tilo_server_protocol::servers::person_workspace_id;
use tilo_server_protocol::workspaces::IDENTITY_LIST;

/// The person's server, with their own workspace founded on it and its entry among their
/// servers: the device whose list is followed.
async fn server(state: &std::path::Path) -> (TestHost, [u8; 32]) {
    let (key, cert) = device_cert(
        &SigningKey::from_bytes(&[1; 32]),
        "attic",
        DeviceCapabilities::member(),
    );
    let host = test_host(state, &key, &cert).await;
    host.workspaces().set_member_device(Arc::new(MemberDevice {
        cert: cert.clone(),
        signer: Arc::new(key),
    }));
    let person = person_workspace_id(&cert.user_public_key);
    let name = person_workspace::founded_name(host.workspaces(), &cert.user_public_key, "Ada");
    host.workspaces()
        .create_workspace(&name, Some(&person))
        .await
        .expect("the person's own workspace is founded");
    apply(
        host.workspaces(),
        Servers::ENROLL_SERVER.with((
            hex::encode(cert.device_public_key),
            "Attic".into(),
            serde_json::to_string(&host.node_addr()).unwrap(),
        )),
    )
    .await
    .expect("the server is entered among the person's servers");
    (host, cert.device_public_key)
}

/// Wait until `kept` says what `server` keeps of `workspace`, which only the change it
/// follows brings about: no pass runs on a timer.
async fn keeps(server: &Workspaces, workspace: &str, kept: bool, what: &str) {
    let server = server.clone();
    let workspace = workspace.to_owned();
    tilo_test_env::within(what, async move {
        while server.state(&workspace).await.is_some() != kept {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
}

/// A workspace the person's list gains is kept on their server with nobody asking it: the
/// list's change reaches the server, which enters it as a member copy of the device serving it.
/// Turning keeping off in the server's entry lets the copy go, and turning it on again keeps it
/// again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_server_keeps_each_listed_workspace_until_its_entry_says_not() {
    let desk_state = tempfile::tempdir().unwrap();
    let server_state = tempfile::tempdir().unwrap();
    let (desk_key, desk_cert) = hosting_device();
    let desk = test_host(desk_state.path(), &desk_key, &desk_cert).await;
    let made = desk
        .workspaces()
        .create("Desk")
        .await
        .expect("the desk founds a workspace");
    let hint = desk
        .workspaces()
        .hosts(&made.workspace)
        .await
        .unwrap()
        .into_iter()
        .find(|hint| hint.host.device_public_key == desk_cert.device_public_key)
        .expect("the desk signs where it is reached");
    let (server, device) = server(server_state.path()).await;
    let workspaces = server.workspaces();
    assert!(
        workspaces.state(&made.workspace).await.is_none(),
        "the server keeps nothing the list does not name"
    );

    list_workspace(workspaces, &made.workspace, "Desk", &hint).await;
    keeps(
        workspaces,
        &made.workspace,
        true,
        "the server keeps the workspace its person's list gained",
    )
    .await;
    assert!(
        workspaces.is_member(&made.workspace).await.unwrap(),
        "it entered as a device of the person, as a member copy of the desk's"
    );

    apply(
        workspaces,
        Servers::SET_KEEPING.with((device_id(&device), made.workspace.clone(), false)),
    )
    .await
    .expect("the server's entry turns keeping off");
    keeps(
        workspaces,
        &made.workspace,
        false,
        "the server lets go of the workspace its entry no longer keeps",
    )
    .await;
    let entry = read(workspaces).await.unwrap();
    assert!(!entry.active(&device).unwrap().keeps(&made.workspace));
    assert_eq!(
        Box::pin(keep_listed(workspaces)).await.unwrap(),
        super::super::keeping::Kept::default(),
        "a workspace kept off is not entered again"
    );

    apply(
        workspaces,
        Servers::SET_KEEPING.with((
            Id::from_raw(hex::encode(device)),
            made.workspace.clone(),
            true,
        )),
    )
    .await
    .expect("the server's entry turns keeping on again");
    keeps(
        workspaces,
        &made.workspace,
        true,
        "the server keeps the workspace again once its entry says so",
    )
    .await;
    drop(desk);
}

/// The desk, which founded a workspace and says where it serves it, and a laptop of the same
/// person that is no server of theirs and has their own workspace, which lists nothing yet.
struct DeskAndLaptop {
    desk: TestHost,
    made: String,
    hint: tilo_workspace_join::TransportHint,
    laptop: TestHost,
    keys: Arc<TestGroupKeys>,
    _state: [tempfile::TempDir; 2],
}

async fn desk_and_laptop() -> DeskAndLaptop {
    let desk_state = tempfile::tempdir().unwrap();
    let laptop_state = tempfile::tempdir().unwrap();
    let (desk_key, desk_cert) = hosting_device();
    let desk = test_host(desk_state.path(), &desk_key, &desk_cert).await;
    let made = desk
        .workspaces()
        .create("Desk")
        .await
        .expect("the desk founds a workspace");
    let hint = desk
        .workspaces()
        .hosts(&made.workspace)
        .await
        .unwrap()
        .into_iter()
        .find(|hint| hint.host.device_public_key == desk_cert.device_public_key)
        .expect("the desk signs where it is reached");
    // The desk's person's other device: the same root, a key of its own.
    let (key, cert) = device_cert(
        &SigningKey::from_bytes(&[1; 32]),
        "laptop",
        DeviceCapabilities::member(),
    );
    let keys = Arc::<TestGroupKeys>::default();
    let laptop = test_host_holding(laptop_state.path(), &key, &cert, Arc::clone(&keys)).await;
    let workspaces = laptop.workspaces();
    workspaces.set_member_device(Arc::new(MemberDevice {
        cert: cert.clone(),
        signer: Arc::new(key),
    }));
    let person = person_workspace_id(&cert.user_public_key);
    let name = person_workspace::founded_name(workspaces, &cert.user_public_key, "Ada");
    workspaces
        .create_workspace(&name, Some(&person))
        .await
        .expect("the person's own workspace is founded");
    assert!(
        read(workspaces)
            .await
            .unwrap()
            .active(&cert.device_public_key)
            .is_none(),
        "the laptop is no server of the person's"
    );
    DeskAndLaptop {
        desk,
        made: made.workspace,
        hint,
        laptop,
        keys,
        _state: [desk_state, laptop_state],
    }
}

/// A device of the person's that is no server of theirs enters each workspace their list shows on
/// it, told by the list's change: the daemon takes in what the person made on another device,
/// and the desktop shows what it holds. A workspace the person joins goes on the list, which
/// the joining device takes it in by too, and leaving it takes it off, and the copy goes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_that_is_no_server_enters_what_the_list_shows_on_it() {
    let devices = desk_and_laptop().await;
    let workspaces = devices.laptop.workspaces();

    list_workspace(workspaces, &devices.made, "Desk", &devices.hint).await;
    keeps(
        workspaces,
        &devices.made,
        true,
        "the laptop enters the workspace its person's list gained",
    )
    .await;
    assert!(
        workspaces.is_member(&devices.made).await.unwrap(),
        "it entered as a device of the person, as a member copy of the desk's"
    );
    // The pass that took it in says so as it ends.
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        workspaces.not_here_changed().wait_for(Vec::is_empty),
    )
    .await
    .expect("nothing is missing once the pass that took it in ends")
    .unwrap();

    // Someone else, whose device keeps a workspace and invites the person into it.
    let state = tempfile::tempdir().unwrap();
    let them = SigningKey::from_bytes(&[9; 32]);
    let (their_key, their_cert) = device_cert(&them, "home", DeviceCapabilities::member());
    let theirs = test_host(state.path(), &their_key, &their_cert).await;
    let joined = theirs
        .workspaces()
        .create("Theirs")
        .await
        .unwrap()
        .workspace;
    let person = hosting_device().1;
    let invited = invitation_by(&them, &theirs, &their_cert, &joined, 72, &person).await;
    workspaces
        .join_member(&invited)
        .await
        .expect("the laptop joins");
    assert!(
        workspaces.state(&joined).await.is_some(),
        "the join answers once it is held"
    );
    assert!(
        lists(workspaces, &joined).await,
        "the person's list names it"
    );
    workspaces
        .leave_listed(&joined)
        .await
        .expect("the person leaves it");
    keeps(
        workspaces,
        &joined,
        false,
        "the laptop lets the workspace go",
    )
    .await;
    assert!(
        !lists(workspaces, &joined).await,
        "the list no longer names it"
    );
    assert!(
        theirs.workspaces().state(&joined).await.is_some(),
        "the workspace stays"
    );

    let passes = workspaces.inner.list_passes.load(Ordering::Relaxed);
    let person = &crate::workspaces::person_workspace::workspace_id(workspaces);
    let write = |n: u64| async move {
        let record = format!("probe-{n}");
        let edit = |doc: &mut automerge::AutoCommit| {
            automerge::transaction::Transactable::put(doc, automerge::ROOT, "n", n)
                .map(drop)
                .map_err(|error| error.to_string())
        };
        let route = ("so.tilo.identity", record.as_str());
        crate::workspaces::fixtures::write_record(workspaces, person, route, edit)
            .await
            .expect("the list takes the write");
    };
    write(0).await;
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    assert!(
        workspaces.inner.list_passes.load(Ordering::Relaxed) > passes,
        "one write is read at once"
    );
    // The burst lands while the follower is reading: a pass takes in every write that arrived
    // before it, so the burst costs fewer passes than it has writes, whatever the machine's load
    // lets a pass span.
    futures::future::join_all((1..17).map(&write)).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let read = workspaces.inner.list_passes.load(Ordering::Relaxed) - passes;
    assert!(
        read < 16,
        "sixteen writes cost fewer passes than writes, not one for each: {read}"
    );
}

/// A join on a device of the person's that their keys have not reached yet, so their list arrives
/// there sealed, keeps the workspace there at once, and the list names it once the keys come, the
/// device restarted in between. One kept here that it did not join stays off the list. The
/// invitation is spent then, and one taken back admits nobody.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_join_while_the_list_is_still_arriving_keeps_it_and_the_list_names_it_later() {
    let devices = desk_and_laptop().await;
    let workspaces = devices.laptop.workspaces();
    list_workspace(workspaces, &devices.made, "Desk", &devices.hint).await;
    let state = tempfile::tempdir().unwrap();
    let them = SigningKey::from_bytes(&[9; 32]);
    let (their_key, their_cert) = device_cert(&them, "home", DeviceCapabilities::member());
    let theirs = test_host(state.path(), &their_key, &their_cert).await;
    let joined = theirs
        .workspaces()
        .create("Theirs")
        .await
        .unwrap()
        .workspace;
    let person = hosting_device().1;
    let invited = invitation_by(&them, &theirs, &their_cert, &joined, 72, &person).await;
    let SealedPhone {
        host: phone_host,
        keys,
        own,
        dir,
        key: phone_key,
        cert: phone_cert,
    } = sealed_phone(&devices).await;
    let phone = phone_host.workspaces();
    phone.join_member(&invited).await.expect("the phone joins");
    assert!(
        phone.state(&joined).await.is_some(),
        "it keeps the workspace at once"
    );
    phone_host.shutdown().await;
    let phone_host =
        test_host_holding_as_member(dir.path(), &phone_key, &phone_cert, keys.clone()).await;
    let phone = phone_host.workspaces();
    assert!(sealed(phone, &own).await, "the list is still arriving");
    // A workspace kept here that the person did not join here, as one made at a site of theirs
    // is: their list never names it. It is founded without the list, which only the device that
    // founded their own workspace writes, and this is not it.
    let site = workspaces
        .create_workspace("Elsewhere", None)
        .await
        .unwrap()
        .workspace;
    workspaces
        .enter(&site, (&phone_cert, &phone_key))
        .await
        .unwrap();
    let at = workspaces.hosts(&site).await.unwrap().remove(0);
    let site_id = tilo_server_protocol::WorkspaceId::parse(&site).unwrap();
    phone.hold_as_members([(site_id, vec![at])]).await;
    assert!(phone.state(&site).await.is_some(), "it is kept here");
    let mut writes = phone.document_writes();
    keys.hand_every_member_of(&devices.keys, &own);
    soon(
        "the person's list names it",
        names_on_write(phone, &mut writes, &own, &joined),
    )
    .await;
    assert!(
        !lists(phone, &site).await,
        "a workspace this device did not join is not on the person's list"
    );
    // The invitation was spent on the join above: asking it again lands the device the host
    // admitted then, rather than telling the person their invitation is refused.
    phone
        .join_member(&invited)
        .await
        .expect("a spent invitation lands the device it admitted");
    assert!(
        phone.state(&joined).await.is_some(),
        "it holds the workspace the host admitted it to"
    );
    let invited = invitation_by(&them, &theirs, &their_cert, &joined, 73, &person).await;
    let (revoked, now) = (RevocationList::new(), tilo_clock::unix_now_ns());
    let join =
        tilo_workspace_join::decode_and_verify_invitation_text(&invited, None, &revoked, now);
    let (request_id, invite_id) = ([74; 32], join.unwrap().invite_id());
    let cancel = crate::workspaces::CancelInvitationRequest {
        request_id,
        invite_id,
    };
    theirs
        .workspaces()
        .cancel(&joined, &their_cert, cancel)
        .await
        .unwrap();
    let refused = phone.join_member(&invited).await.expect_err("taken back");
    assert!(refused.contains("cancelled"), "{refused}");
}

/// A join the host already admitted, asked again, lands in the workspace. The device that lost
/// the host's answer, or whose person pastes the same invitation once more, is in the workspace
/// already: the ask hears that and holds what it is in, rather than a refusal saying the
/// invitation is spent.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_join_the_host_already_admitted_lands_when_it_is_asked_again() {
    let devices = desk_and_laptop().await;
    let workspaces = devices.laptop.workspaces();
    let state = tempfile::tempdir().unwrap();
    let them = SigningKey::from_bytes(&[9; 32]);
    let (their_key, their_cert) = device_cert(&them, "home", DeviceCapabilities::member());
    let theirs = test_host(state.path(), &their_key, &their_cert).await;
    let joined = theirs
        .workspaces()
        .create("Theirs")
        .await
        .unwrap()
        .workspace;
    let person = hosting_device().1;
    let invited = invitation_by(&them, &theirs, &their_cert, &joined, 75, &person).await;
    workspaces
        .join_member(&invited)
        .await
        .expect("the laptop joins");
    assert!(
        workspaces.state(&joined).await.is_some(),
        "the join answers once it is held"
    );
    // The same invitation once more, as a person whose answer never landed asks it: the host
    // holds this device in the workspace already, so the ask lands there and is no refusal.
    workspaces
        .join_member(&invited)
        .await
        .expect("a join the host already admitted lands in the workspace");
    assert!(
        workspaces.state(&joined).await.is_some(),
        "the workspace the host admitted this device to is held here"
    );
}

/// A join whose answer never landed holds the workspace the host already admitted it to when it
/// is asked again: the joining side does not hold what the answer was to bring, and the ask
/// lands by proving the membership the host committed rather than being refused as spent.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_join_whose_answer_was_lost_lands_when_it_is_asked_again() {
    let devices = desk_and_laptop().await;
    let workspaces = devices.laptop.workspaces();
    let state = tempfile::tempdir().unwrap();
    let them = SigningKey::from_bytes(&[9; 32]);
    let (their_key, their_cert) = device_cert(&them, "home", DeviceCapabilities::member());
    let theirs = test_host(state.path(), &their_key, &their_cert).await;
    let joined = theirs
        .workspaces()
        .create("Theirs")
        .await
        .unwrap()
        .workspace;
    let person = hosting_device().1;
    let invited = invitation_by(&them, &theirs, &their_cert, &joined, 76, &person).await;
    workspaces
        .join_member(&invited)
        .await
        .expect("the laptop joins");
    // The answer never reached this device: it holds none of what it joined.
    workspaces
        .release(&joined)
        .await
        .expect("the copy the answer was to bring is let go");
    // Asking again lands in the workspace the host already admitted this device to.
    workspaces
        .join_member(&invited)
        .await
        .expect("a join whose answer was lost lands when it is asked again");
    assert!(
        workspaces.state(&joined).await.is_some(),
        "the workspace the host admitted this device to is held here"
    );
}

/// A host that never answers a join holds no other join and no take-in: the device takes its
/// gate for what a join reads and writes here, and never across the wait on the link.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_silent_host_holds_no_other_join_or_take_in() {
    let devices = desk_and_laptop().await;
    let laptop = devices.laptop.workspaces();
    // The host that never answers: its join service is held before the laptop asks.
    let state = tempfile::tempdir().unwrap();
    let them = SigningKey::from_bytes(&[9; 32]);
    let (their_key, their_cert) = device_cert(&them, "home", DeviceCapabilities::member());
    let gate = Arc::new(CompletionGate::default());
    let theirs =
        test_host_with_completion_gate(state.path(), &their_key, &their_cert, Arc::clone(&gate))
            .await;
    let joined = theirs
        .workspaces()
        .create("Theirs")
        .await
        .unwrap()
        .workspace;
    let person = hosting_device().1;
    let invited = invitation_by(&them, &theirs, &their_cert, &joined, 77, &person).await;
    gate.hold();
    let waiting = {
        let laptop = laptop.clone();
        tokio::spawn(async move { laptop.join_member(&invited).await })
    };
    // The join waits on the host that does not answer.
    gate.held().await;

    // Another invitation lands while the first join waits.
    let state = tempfile::tempdir().unwrap();
    let other = SigningKey::from_bytes(&[10; 32]);
    let (other_key, other_cert) = device_cert(&other, "home", DeviceCapabilities::member());
    let answered = test_host(state.path(), &other_key, &other_cert).await;
    let second = answered
        .workspaces()
        .create("Answered")
        .await
        .unwrap()
        .workspace;
    let invited_second = invitation_by(&other, &answered, &other_cert, &second, 78, &person).await;
    tokio::time::timeout(
        std::time::Duration::from_secs(15),
        laptop.join_member(&invited_second),
    )
    .await
    .expect("a silent host's join holds no other join")
    .expect("the other join lands");
    assert!(
        laptop.state(&second).await.is_some(),
        "the workspace the other host answered is held here"
    );

    // A take-in lands too, as the person's own desk workspace is taken in from the desk.
    let made = WorkspaceId::parse(&devices.made).expect("the desk's workspace names an id");
    tokio::time::timeout(
        std::time::Duration::from_secs(15),
        laptop.hold_as_member(made, &devices.hint),
    )
    .await
    .expect("a silent host's join holds no take-in")
    .expect("the take-in lands");
    assert!(
        laptop.state(&devices.made).await.is_some(),
        "the workspace the take-in proved is held here"
    );

    // The held join lands once its host answers, and holds what it joined.
    gate.let_go();
    waiting
        .await
        .expect("the join's task did not panic")
        .expect("the held join lands once its host answers");
    assert!(
        laptop.state(&joined).await.is_some(),
        "the workspace the held join landed in is held here"
    );
}

/// One invitation joins twice at once: both asks land in the workspace, and neither person is
/// told the invitation was spent.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_joins_of_one_invitation_at_once_both_land() {
    let devices = desk_and_laptop().await;
    let laptop = devices.laptop.workspaces().clone();
    let state = tempfile::tempdir().unwrap();
    let them = SigningKey::from_bytes(&[9; 32]);
    let (their_key, their_cert) = device_cert(&them, "home", DeviceCapabilities::member());
    let theirs = test_host(state.path(), &their_key, &their_cert).await;
    let joined = theirs
        .workspaces()
        .create("Theirs")
        .await
        .unwrap()
        .workspace;
    let person = hosting_device().1;
    let invited = invitation_by(&them, &theirs, &their_cert, &joined, 79, &person).await;
    let (first, second) = tokio::join!(laptop.join_member(&invited), laptop.join_member(&invited));
    for landed in [first, second] {
        landed.expect("a join of one invitation lands, however many ask at once");
    }
    assert!(
        laptop.state(&joined).await.is_some(),
        "the workspace both joins landed in is held here"
    );
}

/// Two devices of one person join one invitation at once: both are challenged before either
/// completion is decided, and both land, the second by the membership the first committed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_devices_of_one_person_join_one_invitation_at_once() {
    let laptop_state = tempfile::tempdir().unwrap();
    let phone_state = tempfile::tempdir().unwrap();
    let (laptop_key, laptop_cert) = device_cert(
        &SigningKey::from_bytes(&[1; 32]),
        "laptop",
        DeviceCapabilities::member(),
    );
    let laptop = test_host_holding(
        laptop_state.path(),
        &laptop_key,
        &laptop_cert,
        Arc::<TestGroupKeys>::default(),
    )
    .await;
    laptop
        .workspaces()
        .set_member_device(Arc::new(MemberDevice {
            cert: laptop_cert,
            signer: Arc::new(laptop_key),
        }));
    let (phone_key, phone_cert) = device_cert(
        &SigningKey::from_bytes(&[1; 32]),
        "phone",
        DeviceCapabilities::member(),
    );
    let phone = test_host_holding(
        phone_state.path(),
        &phone_key,
        &phone_cert,
        Arc::<TestGroupKeys>::default(),
    )
    .await;
    phone.workspaces().set_member_device(Arc::new(MemberDevice {
        cert: phone_cert,
        signer: Arc::new(phone_key),
    }));
    let state = tempfile::tempdir().unwrap();
    let them = SigningKey::from_bytes(&[9; 32]);
    let (their_key, their_cert) = device_cert(&them, "home", DeviceCapabilities::member());
    let gate = Arc::new(CompletionGate::default());
    let theirs =
        test_host_with_completion_gate(state.path(), &their_key, &their_cert, Arc::clone(&gate))
            .await;
    let joined = theirs
        .workspaces()
        .create("Theirs")
        .await
        .unwrap()
        .workspace;
    let person = hosting_device().1;
    let invited = invitation_by(&them, &theirs, &their_cert, &joined, 81, &person).await;
    // Both joins are challenged first: their completions wait for the host's decision.
    gate.hold_completes();
    let laptop_task = {
        let (workspaces, invited) = (laptop.workspaces().clone(), invited.clone());
        tokio::spawn(async move { workspaces.join_member(&invited).await })
    };
    let phone_task = {
        let (workspaces, invited) = (phone.workspaces().clone(), invited.clone());
        tokio::spawn(async move { workspaces.join_member(&invited).await })
    };
    gate.held().await;
    gate.held().await;
    gate.let_go();
    laptop_task
        .await
        .expect("the task did not panic")
        .expect("the laptop lands");
    phone_task
        .await
        .expect("the task did not panic")
        .expect("the phone lands");
    assert!(
        laptop.workspaces().state(&joined).await.is_some(),
        "the laptop holds the workspace"
    );
    assert!(
        phone.workspaces().state(&joined).await.is_some(),
        "the phone holds the workspace"
    );
}

/// A proof the host says is spent with its 409 code forgets the row the join signed for that
/// invitation and the rows built on it; rows signed before it stay, host text forgets nothing,
/// and an answer that the workspace moved keeps everything.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[expect(
    clippy::too_many_lines,
    reason = "one join path, from two invitations to what the file keeps after each answer"
)]
async fn a_refused_proof_forgets_the_rows_it_signed_and_the_later_ones() {
    let laptop_state = tempfile::tempdir().unwrap();
    let (laptop_key, laptop_cert) = device_cert(
        &SigningKey::from_bytes(&[1; 32]),
        "laptop",
        DeviceCapabilities::member(),
    );
    let laptop = test_host_holding(
        laptop_state.path(),
        &laptop_key,
        &laptop_cert,
        Arc::<TestGroupKeys>::default(),
    )
    .await;
    laptop
        .workspaces()
        .set_member_device(Arc::new(MemberDevice {
            cert: laptop_cert,
            signer: Arc::new(laptop_key),
        }));
    let workspaces = laptop.workspaces().clone();
    let state = tempfile::tempdir().unwrap();
    let them = SigningKey::from_bytes(&[9; 32]);
    let (their_key, their_cert) = device_cert(&them, "home", DeviceCapabilities::member());
    let gate = Arc::new(CompletionGate::default());
    let theirs =
        test_host_with_completion_gate(state.path(), &their_key, &their_cert, Arc::clone(&gate))
            .await;
    let joined = theirs
        .workspaces()
        .create("Theirs")
        .await
        .unwrap()
        .workspace;
    let id = WorkspaceId::parse(&joined).expect("the workspace names an id");
    let person = hosting_device().1;
    let first = invitation_by(&them, &theirs, &their_cert, &joined, 82, &person).await;
    let second = invitation_by(&them, &theirs, &their_cert, &joined, 83, &person).await;
    // The laptop signs its way in on the first invitation, then a further row on the second,
    // and lets each copy go so what it signed is what the file keeps.
    workspaces
        .join_member(&first)
        .await
        .expect("the first invitation takes the laptop in");
    workspaces
        .release(&joined)
        .await
        .expect("the copy is let go");
    workspaces
        .join_member(&second)
        .await
        .expect("a second invitation signs a further row");
    workspaces
        .release(&joined)
        .await
        .expect("the copy is let go");
    assert_eq!(
        workspaces.own_admission_rows(id),
        2,
        "both rows are kept, the first signed on by the second"
    );

    // The host's words alone forget nothing: only its own 409 code says the invitation spent.
    gate.refuse_proofs(
        403,
        "invitation was already redeemed by another request or device",
    );
    let refused = workspaces
        .join_member(&first)
        .await
        .expect_err("the proof is refused");
    assert!(refused.contains("already redeemed"), "{refused}");
    assert_eq!(
        workspaces.own_admission_rows(id),
        2,
        "a refusal that only says the words forgets nothing"
    );

    // The second invitation's row is signed after the first: its 409 forgets it alone.
    gate.refuse_proofs(
        tilo_workspace_join::JOIN_COMPLETED_REFRESH,
        "invitation was already redeemed",
    );
    workspaces
        .join_member(&second)
        .await
        .expect_err("a spent invitation's proof is refused");
    assert_eq!(
        workspaces.own_admission_rows(id),
        1,
        "the row signed before it stays"
    );

    // A workspace kept elsewhere keeps its rows: the person follows it there.
    gate.refuse_proofs(
        tilo_workspace_join::JOIN_KEPT_ELSEWHERE,
        &tilo_workspace_join::kept_elsewhere_at(&[]),
    );
    let moved = workspaces
        .join_member(&first)
        .await
        .expect_err("the workspace is kept elsewhere now");
    assert!(
        moved.contains("kept on other devices now"),
        "the person follows the workspace: {moved}"
    );
    assert_eq!(
        workspaces.own_admission_rows(id),
        1,
        "a kept-elsewhere answer keeps the rows for the join that follows"
    );
}

/// An invitation one person's device redeemed admits no other person: another person's device/// An invitation one person's device redeemed admits no other person: another person's device
/// presenting the same invitation after the host spent it is refused, in the invitation's own
/// words, and holds nothing of the workspace.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_redeemed_invitation_admits_no_other_person() {
    let devices = desk_and_laptop().await;
    let laptop = devices.laptop.workspaces();
    let state = tempfile::tempdir().unwrap();
    let them = SigningKey::from_bytes(&[9; 32]);
    let (their_key, their_cert) = device_cert(&them, "home", DeviceCapabilities::member());
    let theirs = test_host(state.path(), &their_key, &their_cert).await;
    let joined = theirs
        .workspaces()
        .create("Theirs")
        .await
        .unwrap()
        .workspace;
    let issued = theirs
        .workspaces()
        .issue(
            &joined,
            &their_cert,
            tilo_server_protocol::workspaces::IssueInvitationRequest {
                request_id: [77; 32],
                role: tilo_workspace_join::Role::Editor,
                recipient_user_public_key: None,
                invitee_name: None,
                expires_at_ns: tilo_clock::unix_now_ns().saturating_add(86_400_000_000_000),
                inviter_name: None,
            },
        )
        .await
        .expect("the workspace issues an open invitation");
    let invited = invitation_text(&issued.signed_invitation);
    laptop
        .join_member(&invited)
        .await
        .expect("the person's device redeems the open invitation");
    assert!(laptop.state(&joined).await.is_some(), "it joined");
    // Another person's device, holding the same invitation the host has spent.
    let stranger_dir = tempfile::tempdir().unwrap();
    let stranger_root = SigningKey::from_bytes(&[7; 32]);
    let (stranger_key, stranger_cert) =
        device_cert(&stranger_root, "stranger", DeviceCapabilities::member());
    let stranger_host = test_host(stranger_dir.path(), &stranger_key, &stranger_cert).await;
    let stranger = stranger_host.workspaces();
    stranger.set_member_device(Arc::new(MemberDevice {
        cert: stranger_cert.clone(),
        signer: Arc::new(stranger_key),
    }));
    let refused = stranger
        .join_member(&invited)
        .await
        .expect_err("a spent invitation admits nobody else");
    assert!(refused.contains("already redeemed"), "{refused}");
    assert!(
        stranger.state(&joined).await.is_none(),
        "nothing of the workspace is held by the stranger"
    );
}

/// The person's phone, let in by their laptop's ticket a moment ago: it holds a member copy of
/// their own workspace, whose list arrived sealed under keys the laptop has not handed it yet.
struct SealedPhone {
    host: TestHost,
    keys: Arc<TestGroupKeys>,
    own: String,
    dir: tempfile::TempDir,
    key: SigningKey,
    cert: tilo_user_identity::DeviceCert,
}

async fn sealed_phone(devices: &DeskAndLaptop) -> SealedPhone {
    let phone = phone_holding(devices, Arc::new(TestGroupKeys::admitted_only())).await;
    let own_id = WorkspaceId::parse(&phone.own).unwrap();
    let mut caught_up = phone
        .host
        .workspaces()
        .member_caught_up(own_id)
        .expect("the phone links its copy");
    soon("the phone's copy catches up", caught_up.wait_for(|up| *up))
        .await
        .expect("the copy's link runs");
    assert!(
        sealed(phone.host.workspaces(), &phone.own).await,
        "the list reaches the phone sealed"
    );
    phone
}

/// The person's phone, holding a member copy of their own workspace kept on the laptop, with
/// `keys` for its groups.
async fn phone_holding(devices: &DeskAndLaptop, keys: Arc<TestGroupKeys>) -> SealedPhone {
    let workspaces = devices.laptop.workspaces();
    let person = workspaces.device_cert().user_public_key;
    let root = SigningKey::from_bytes(&[1; 32]);
    let (key, cert) = device_cert(&root, "phone", DeviceCapabilities::member());
    let dir = tempfile::tempdir().unwrap();
    let host = test_host_holding_as_member(dir.path(), &key, &cert, keys.clone()).await;
    let own = person_workspace_id(&person);
    workspaces.enter(&own, (&cert, &key)).await.unwrap();
    let at = workspaces.hosts(&own).await.unwrap().remove(0);
    let own_id = WorkspaceId::parse(&own).unwrap();
    host.workspaces()
        .hold_as_members([(own_id, vec![at])])
        .await;
    SealedPhone {
        host,
        keys,
        own,
        dir,
        key,
        cert,
    }
}

/// Whether `phone`'s copy of the person's own workspace `own` holds their list still sealed.
async fn sealed(phone: &Workspaces, own: &str) -> bool {
    person_workspace::read_on::<WorkspaceList>(phone, own, IDENTITY_LIST)
        .await
        .is_err()
}

/// The person's list names a workspace on the laptop, so there is a list to arrive on the phone,
/// and not the one the phone joins next.
async fn lists_elsewhere(devices: &DeskAndLaptop) {
    let workspaces = devices.laptop.workspaces();
    let own = person_workspace_id(&workspaces.device_cert().user_public_key);
    let elsewhere = uuid::Uuid::new_v4().to_string();
    for invoke in crate::workspaces::person_list::listing(&elsewhere, "Elsewhere", None) {
        person_workspace::apply_on(workspaces, &own, IDENTITY_LIST, invoke)
            .await
            .expect("the person's list names it");
    }
}

/// A device let in a moment ago, whose list of the person's workspaces has not opened yet, takes
/// a workspace they joined in at once, as any join on it does: the join answers holding it. The
/// list names it once it opens, and the device's part stopping before then loses nothing: the
/// part that starts next lists it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_join_by_list_while_the_list_is_still_arriving_holds_it_and_lists_it_once_it_opens() {
    let devices = desk_and_laptop().await;
    lists_elsewhere(&devices).await;
    let phone = sealed_phone(&devices).await;
    let made = WorkspaceId::parse(&devices.made).unwrap();
    let joined = soon(
        "the join answers",
        Box::pin(phone.host.workspaces().take_in_joined(made, &devices.hint)),
    )
    .await;
    assert_eq!(joined, Ok(made), "the join takes the workspace in");
    assert!(
        phone.host.workspaces().state(&devices.made).await.is_some(),
        "the phone holds it at once"
    );
    assert!(
        sealed(phone.host.workspaces(), &phone.own).await,
        "the list is still arriving"
    );
    // The phone's part stops before the list opens; the next one holds the same stores.
    phone.host.shutdown().await;
    let host = test_host_holding_as_member(
        phone.dir.path(),
        &phone.key,
        &phone.cert,
        phone.keys.clone(),
    )
    .await;
    let workspaces = host.workspaces();
    let mut writes = workspaces.document_writes();
    phone.keys.hand_every_member_of(&devices.keys, &phone.own);
    soon(
        "the person's list names it",
        names_on_write(workspaces, &mut writes, &phone.own, &devices.made),
    )
    .await;
    assert!(
        workspaces.state(&devices.made).await.is_some(),
        "the phone still holds it"
    );
}

/// How long a step of these tests waits for what a device here does next: they all run in this
/// process, so a step that takes longer is one that does not come.
const SOON: std::time::Duration = std::time::Duration::from_secs(15);

/// `step`, failing in `what`'s words when it does not end within [`SOON`].
fn soon<'a, F: std::future::Future + Send + 'a>(
    what: &'a str,
    step: F,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = F::Output> + Send + 'a>> {
    within(what, SOON, step)
}

/// `step`, failing in `what`'s words when it does not end within `bound`: boxed, as the steps
/// these tests wait on hold whole devices' calls.
fn within<'a, F: std::future::Future + Send + 'a>(
    what: &'a str,
    bound: std::time::Duration,
    step: F,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = F::Output> + Send + 'a>> {
    Box::pin(async move {
        tokio::time::timeout(bound, step)
            .await
            .unwrap_or_else(|_| panic!("{what}: not within {} s", bound.as_secs()))
    })
}

/// The person's phone, holding a member copy of their own workspace that has caught up once, whose
/// part starts again while the laptop keeping that workspace is away: its copy has not caught up,
/// and the list the laptop wrote meanwhile has not reached it, so it reads as none there.
struct Behind {
    host: TestHost,
    own: String,
    cert: tilo_user_identity::DeviceCert,
    _dir: tempfile::TempDir,
}

async fn behind(devices: &DeskAndLaptop) -> Behind {
    let SealedPhone {
        host,
        keys,
        own,
        dir,
        key,
        cert,
    } = phone_holding(devices, Arc::clone(&devices.keys)).await;
    let own_id = WorkspaceId::parse(&own).unwrap();
    let mut caught_up = host
        .workspaces()
        .member_caught_up(own_id)
        .expect("the phone links its copy");
    soon("the phone's copy catches up", caught_up.wait_for(|up| *up))
        .await
        .expect("the copy's link runs");
    host.shutdown().await;
    devices.laptop.away();
    lists_elsewhere(devices).await;
    let host = test_host_holding_as_member(dir.path(), &key, &cert, keys).await;
    let workspaces = host.workspaces();
    assert!(
        workspaces.state(&own).await.is_some()
            && !person_workspace::linked_and_caught_up(workspaces),
        "the phone holds a copy that has not caught up"
    );
    let (app, record) = IDENTITY_LIST;
    assert!(
        matches!(
            workspaces.resource_document(&own, app, record).await,
            Ok(None)
        ),
        "the list reads as none on the phone yet"
    );
    Behind {
        host,
        own,
        cert,
        _dir: dir,
    }
}

impl Behind {
    /// Bring the laptop back, and answer once the phone's copy has caught up with it.
    async fn catch_up(&self, devices: &DeskAndLaptop) {
        let own_id = WorkspaceId::parse(&self.own).unwrap();
        let mut caught_up = self
            .host
            .workspaces()
            .member_caught_up(own_id)
            .expect("the phone links its copy");
        devices.laptop.back();
        soon("the phone's copy catches up", caught_up.wait_for(|up| *up))
            .await
            .expect("the copy's link runs");
    }

    /// Answer once the person's list names `workspace` on the phone and on the laptop: each read
    /// again on each write to their own workspace, `phone_writes` and `laptop_writes` subscribed
    /// before what lists it.
    async fn listed_everywhere(
        &self,
        devices: &DeskAndLaptop,
        (mut phone_writes, mut laptop_writes): (
            tokio::sync::broadcast::Receiver<crate::workspaces::ResourceWrite>,
            tokio::sync::broadcast::Receiver<crate::workspaces::ResourceWrite>,
        ),
        workspace: &str,
    ) {
        soon(
            "the person's list names it on the phone",
            names_on_write(
                self.host.workspaces(),
                &mut phone_writes,
                &self.own,
                workspace,
            ),
        )
        .await;
        // The phone's write reaches the list the laptop keeps: one founded again from a copy
        // that had not caught up would be refused there, and named on the phone alone.
        soon(
            "the list the laptop keeps names it",
            names_on_write(
                devices.laptop.workspaces(),
                &mut laptop_writes,
                &self.own,
                workspace,
            ),
        )
        .await;
    }

    /// What tells of writes on the phone and the laptop, subscribed now.
    fn writes(
        &self,
        devices: &DeskAndLaptop,
    ) -> (
        tokio::sync::broadcast::Receiver<crate::workspaces::ResourceWrite>,
        tokio::sync::broadcast::Receiver<crate::workspaces::ResourceWrite>,
    ) {
        (
            self.host.workspaces().document_writes(),
            devices.laptop.workspaces().document_writes(),
        )
    }

    /// The join of `workspace` on the phone, at the device `hint` names, under way.
    fn join(
        &self,
        workspace: WorkspaceId,
        hint: &tilo_workspace_join::TransportHint,
    ) -> tokio::task::JoinHandle<Result<WorkspaceId, String>> {
        let (workspaces, hint) = (self.host.workspaces().clone(), hint.clone());
        tokio::spawn(async move { workspaces.take_in_joined(workspace, &hint).await })
    }
}

/// A join by list on a device whose copy of the person's own workspace has not caught up with
/// the device keeping it, so their list reads as none there yet, takes the workspace in at once
/// and writes no list of its own from what it has not seen: a list written from that would be
/// founded a second time, and refused. The list names it once the copy catches up.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_join_by_list_on_a_copy_not_caught_up_lists_it_once_the_copy_catches_up() {
    let devices = desk_and_laptop().await;
    let behind = behind(&devices).await;
    let made = WorkspaceId::parse(&devices.made).unwrap();
    let joined = soon("the join answers", behind.join(made, &devices.hint))
        .await
        .expect("the join runs to its end");
    assert_eq!(joined, Ok(made), "the join takes the workspace in");
    assert!(
        behind
            .host
            .workspaces()
            .state(&devices.made)
            .await
            .is_some(),
        "the phone holds it at once"
    );
    let writes = behind.writes(&devices);
    behind.catch_up(&devices).await;
    Box::pin(behind.listed_everywhere(&devices, writes, &devices.made)).await;
}

/// A join on a copy that has not caught up, whose list lands between a write of it being drafted
/// and kept, is held and listed, never refused as founding the list again: a write of the list on
/// the phone is held there while the copy catches up.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_join_whose_list_lands_while_a_write_of_it_is_drafted_is_held_and_listed() {
    let devices = desk_and_laptop().await;
    let behind = behind(&devices).await;
    let mut drafted = crate::workspaces::test_holds::hold(crate::workspaces::test_holds::write(
        &behind.cert.device_public_key,
        &behind.own,
        IDENTITY_LIST.1,
    ));
    let made = WorkspaceId::parse(&devices.made).unwrap();
    let joining = behind.join(made, &devices.hint);
    let writes = behind.writes(&devices);
    behind.catch_up(&devices).await;
    // Whichever writes the list on the phone, the join or the follower listing what it holds,
    // has its write drafted before the copy caught up, and kept after.
    soon(
        "a write of the list on the phone is held",
        drafted.reached(),
    )
    .await;
    drafted.release();
    let joined = soon("the join answers", joining)
        .await
        .expect("the join runs to its end");
    assert_eq!(joined, Ok(made), "the join takes the workspace in");
    assert!(
        behind
            .host
            .workspaces()
            .state(&devices.made)
            .await
            .is_some(),
        "the phone holds it"
    );
    Box::pin(behind.listed_everywhere(&devices, writes, &devices.made)).await;
    assert!(drafted.caught(), "a write of the list was held");
}

/// A join whose copy is taken in while the person's own workspace catches up, so the follower's
/// pass for the list arriving finds nothing to list yet, is listed all the same: the copy is held
/// marked as one to list, in the same step.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_join_whose_list_arrives_while_it_is_taken_in_is_listed() {
    let devices = desk_and_laptop().await;
    let behind = behind(&devices).await;
    let mut dialing = crate::workspaces::test_holds::hold(crate::workspaces::test_holds::join(
        &behind.cert.device_public_key,
        &devices.made,
    ));
    let made = WorkspaceId::parse(&devices.made).unwrap();
    let joining = behind.join(made, &devices.hint);
    soon("the join takes the workspace in", dialing.reached()).await;
    let writes = behind.writes(&devices);
    behind.catch_up(&devices).await;
    dialing.release();
    let joined = soon("the join answers", joining)
        .await
        .expect("the join runs to its end");
    assert_eq!(joined, Ok(made), "the join takes the workspace in");
    Box::pin(behind.listed_everywhere(&devices, writes, &devices.made)).await;
}

/// A join on a copy that has not caught up, while the device keeping what it joined is away, says
/// why it is not here; the device goes on taking it in, and once the device keeping it answers it
/// holds it and the list names it, with nothing asked of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_join_whose_device_is_away_is_taken_in_and_listed_once_it_answers() {
    let devices = desk_and_laptop().await;
    let behind = behind(&devices).await;
    devices.desk.away();
    let made = WorkspaceId::parse(&devices.made).unwrap();
    // A dial the desk does not answer gives up after the hold's own deadline.
    let joined = within(
        "the join answers",
        std::time::Duration::from_secs(45),
        behind.join(made, &devices.hint),
    )
    .await
    .expect("the join runs to its end");
    assert!(
        joined.is_err(),
        "the join says why it is not here: {joined:?}"
    );
    assert!(
        behind
            .host
            .workspaces()
            .state(&devices.made)
            .await
            .is_none(),
        "the phone does not hold it yet"
    );
    let writes = behind.writes(&devices);
    devices.desk.back();
    behind.catch_up(&devices).await;
    Box::pin(behind.listed_everywhere(&devices, writes, &devices.made)).await;
    assert!(
        behind
            .host
            .workspaces()
            .state(&devices.made)
            .await
            .is_some(),
        "the phone holds it"
    );
}

/// Answer once `reader`'s copy of the person's list, in their own workspace `own`, names
/// `workspace`: read again on each write to that workspace `writes` tells of.
async fn names_on_write(
    reader: &Workspaces,
    writes: &mut tokio::sync::broadcast::Receiver<crate::workspaces::ResourceWrite>,
    own: &str,
    workspace: &str,
) {
    use tokio::sync::broadcast::error::RecvError;
    while !lists(reader, workspace).await {
        loop {
            match writes.recv().await {
                Ok(write) if write.workspace == own => break,
                Ok(_) => {}
                Err(RecvError::Lagged(_)) => break,
                Err(RecvError::Closed) => panic!("the workspaces stopped"),
            }
        }
    }
}

/// A workspace the list shows on a device while the device keeping it is away is not here yet,
/// and the device says so, with why, where it lists the person's workspaces and to a join that
/// waits for it. It tries again by itself, and once the device keeping it answers again it holds
/// it, with nothing asked of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_listed_workspace_whose_device_is_away_is_not_here_with_why_until_it_answers() {
    let devices = desk_and_laptop().await;
    let workspaces = devices.laptop.workspaces();
    devices.desk.away();

    list_workspace(workspaces, &devices.made, "Desk", &devices.hint).await;
    let not_here = {
        let mut said = workspaces.not_here_changed();
        let made = devices.made.clone();
        tilo_test_env::within(
            "the laptop says the workspace is not here yet",
            said.wait_for(|missing| missing.iter().any(|missing| missing.workspace == made)),
        )
        .await
        .expect("the laptop keeps saying what it misses")
        .clone()
    };
    let [missing] = not_here.as_slice() else {
        panic!("one workspace is not here: {not_here:?}");
    };
    assert_eq!(missing.name, "Desk", "{missing:?}");
    assert!(!missing.why.trim().is_empty(), "it says why: {missing:?}");
    assert!(workspaces.state(&devices.made).await.is_none());
    // A join waiting for it, or a keep asked of this device, hears the same at once.
    let why = workspaces
        .held_within(&devices.made, super::super::keeping::JOINED_WITHIN)
        .await
        .expect_err("the laptop does not hold it");
    assert!(
        why.starts_with(super::super::keeping::NOT_HERE_YET),
        "{why}"
    );
    assert!(why.contains(&missing.why), "the answer says why: {why}");

    devices.desk.back();
    keeps(
        workspaces,
        &devices.made,
        true,
        "the laptop takes the workspace in once the desk answers again",
    )
    .await;
    tilo_test_env::within(
        "the laptop no longer says the workspace is not here",
        workspaces
            .not_here_changed()
            .wait_for(std::vec::Vec::is_empty),
    )
    .await
    .expect("the laptop keeps saying what it misses");
}

/// A follower that waits out its retry ends when the service it follows on stops: a part that
/// stops leaves nothing running, and the part that starts next keeps the list itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_follower_waiting_out_its_retry_ends_when_its_service_stops() {
    let devices = desk_and_laptop().await;
    let workspaces = devices.laptop.workspaces();
    // A row of the person's list that names no device keeping it is missed without a dial, so
    // each pass is quick and the follower reaches its longest wait.
    let person = workspaces.device_cert().user_public_key;
    let own = person_workspace_id(&person);
    for invoke in crate::workspaces::person_list::listing(&devices.made, "Desk", None) {
        crate::workspaces::person_workspace::apply_on(workspaces, &own, IDENTITY_LIST, invoke)
            .await
            .expect("the person's list names it");
    }
    let passes = workspaces.inner.list_passes.load(Ordering::Relaxed);
    tilo_test_env::within("the follower misses it again and again", async {
        while workspaces.inner.list_passes.load(Ordering::Relaxed) < passes + 5 {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    let watched = workspaces.stops_watched();
    assert!(watched > 0, "the follower waits for its service to stop");
    let stopping = std::time::Instant::now();
    workspaces.stop();
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while workspaces.stops_watched() >= watched {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the follower ends with its service");
    let took = stopping.elapsed();
    assert!(
        took < std::time::Duration::from_millis(500),
        "the follower waited {took:?} out after its service stopped"
    );
}

/// The phone's person's own workspace list, sealed for a group the phone takes part in and holds
/// no keys of: the state a reader that must not act on a half-arrived list waits in.
struct Arriving {
    phone: TestHost,
    keys: Arc<TestGroupKeys>,
    owners: Arc<TestGroupKeys>,
    own: String,
    _dir: tempfile::TempDir,
}

/// [`Arriving`], through the same route the join test takes: the laptop keeps the list, and the
/// phone holds it sealed without the keys that open it.
async fn arriving_list() -> Arriving {
    let devices = desk_and_laptop().await;
    let workspaces = devices.laptop.workspaces();
    list_workspace(workspaces, &devices.made, "Desk", &devices.hint).await;
    let keys = Arc::new(TestGroupKeys::admitted_only());
    let dir = tempfile::tempdir().unwrap();
    let (phone_key, phone_cert) = device_cert(
        &SigningKey::from_bytes(&[1; 32]),
        "phone-arriving",
        DeviceCapabilities::member(),
    );
    let person = hosting_device().1;
    let own = person_workspace_id(&person.user_public_key);
    let phone_host =
        test_host_holding_as_member(dir.path(), &phone_key, &phone_cert, Arc::clone(&keys)).await;
    workspaces
        .enter(&own, (&phone_cert, &phone_key))
        .await
        .expect("the laptop admits the phone");
    let at = workspaces.hosts(&own).await.unwrap().remove(0);
    let own_id = tilo_server_protocol::WorkspaceId::parse(&own).unwrap();
    phone_host
        .workspaces()
        .hold_as_members([(own_id, vec![at])])
        .await;
    tilo_test_env::within("the list reaches the phone sealed", async {
        while person_workspace::read_on::<WorkspaceList>(
            phone_host.workspaces(),
            &own,
            IDENTITY_LIST,
        )
        .await
        .is_ok()
        {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    })
    .await;
    Arriving {
        phone: phone_host,
        keys,
        owners: Arc::clone(&devices.keys),
        own,
        _dir: dir,
    }
}

/// A read begun before the keys that open its record arrive reads the record once they do: the
/// keys' arrival wakes it, and nothing looks again for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn arriving_a_waiting_read_returns_the_record_once_its_keys_do() {
    let arriving = arriving_list().await;
    let waiting = tokio::spawn({
        let workspaces = arriving.phone.workspaces().clone();
        let own = arriving.own.clone();
        async move {
            workspaces
                .resource_document_waiting(&own, IDENTITY_LIST.0, IDENTITY_LIST.1)
                .await
        }
    });
    tokio::task::yield_now().await;
    assert!(!waiting.is_finished(), "the read waits for the keys");
    arriving
        .keys
        .hand_every_member_of(&arriving.owners, &arriving.own);
    let bytes = waiting
        .await
        .expect("the read's task")
        .expect("the list reads")
        .expect("the phone holds the list");
    assert!(!bytes.is_empty(), "the list is read");
    arriving.phone.shutdown().await;
}

/// A key that arrives between the read's answer and its wait is not missed: the waiting read
/// answers the record by the same call, never saying it is still arriving.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn arriving_between_the_read_and_the_wait_is_not_missed() {
    let arriving = arriving_list().await;
    {
        let read = arriving.phone.workspaces().resource_document_waiting(
            &arriving.own,
            IDENTITY_LIST.0,
            IDENTITY_LIST.1,
        );
        tokio::pin!(read);
        let waker = std::task::Waker::noop();
        let mut context = std::task::Context::from_waker(waker);
        assert!(
            std::future::Future::poll(read.as_mut(), &mut context).is_pending(),
            "the list waits for the keys that open it"
        );
        // The keys land now, between the read's answer and the wait the next poll enters.
        arriving
            .keys
            .hand_every_member_of(&arriving.owners, &arriving.own);
        let bytes = read
            .await
            .expect("the list reads")
            .expect("the phone holds the list");
        assert!(!bytes.is_empty(), "the list is read");
    }
    arriving.phone.shutdown().await;
}

/// Dropping the waiting read ends its wait: its task is gone, and the phone still reads the list
/// once the keys arrive.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn arriving_dropped_read_ends_its_wait() {
    let arriving = arriving_list().await;
    let waiting = tokio::spawn({
        let workspaces = arriving.phone.workspaces().clone();
        let own = arriving.own.clone();
        async move {
            workspaces
                .resource_document_waiting(&own, IDENTITY_LIST.0, IDENTITY_LIST.1)
                .await
        }
    });
    tokio::task::yield_now().await;
    assert!(!waiting.is_finished(), "the read waits for the keys");
    waiting.abort();
    assert!(
        matches!(waiting.await, Err(error) if error.is_cancelled()),
        "the read's task ended with it"
    );
    arriving
        .keys
        .hand_every_member_of(&arriving.owners, &arriving.own);
    assert!(
        arriving
            .phone
            .workspaces()
            .resource_document_waiting(&arriving.own, IDENTITY_LIST.0, IDENTITY_LIST.1)
            .await
            .is_ok_and(|list| list.is_some()),
        "the phone reads the list once its keys are here, with no wait left behind"
    );
    arriving.phone.shutdown().await;
}
