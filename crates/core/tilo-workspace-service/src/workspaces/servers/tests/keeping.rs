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
    TestGroupKeys, TestHost, device_cert, hosting_device, invitation_by, list_workspace, lists,
    test_host, test_host_holding, test_host_holding_as_member,
};
use crate::workspaces::{MemberDevice, Workspaces, person_workspace};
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
    let root = SigningKey::from_bytes(&[1; 32]);
    let (phone_key, phone_cert) = device_cert(&root, "phone", DeviceCapabilities::member());
    let (dir, keys) = (
        tempfile::tempdir().unwrap(),
        Arc::new(TestGroupKeys::admitted_only()),
    );
    let phone_host =
        test_host_holding_as_member(dir.path(), &phone_key, &phone_cert, keys.clone()).await;
    let own = person_workspace_id(&person.user_public_key);
    workspaces
        .enter(&own, (&phone_cert, &phone_key))
        .await
        .unwrap();
    let at = workspaces.hosts(&own).await.unwrap().remove(0);
    let own_id = tilo_server_protocol::WorkspaceId::parse(&own).unwrap();
    phone_host
        .workspaces()
        .hold_as_members([(own_id, vec![at])])
        .await;
    let sealed = |phone: Workspaces| {
        let own = own.clone();
        async move {
            let list = person_workspace::read_on::<WorkspaceList>(&phone, &own, IDENTITY_LIST);
            list.await.is_err()
        }
    };
    tilo_test_env::within("the list reaches the phone sealed", async {
        while !sealed(phone_host.workspaces().clone()).await {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    })
    .await;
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
    assert!(sealed(phone.clone()).await, "the list is still arriving");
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
    keys.hand_every_member_of(&devices.keys, &own);
    tilo_test_env::within("the person's list names it", async {
        while !lists(phone, &joined).await {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(
        !lists(phone, &site).await,
        "a workspace this device did not join is not on the person's list"
    );
    let again = phone.join_member(&invited).await.expect_err("spent");
    assert!(again.contains("already redeemed"), "{again}");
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
