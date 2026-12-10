//! A branch takes its source's machine inside the branch, and a deletion
//! takes the workspace's machine before the workspace: what runs the machines
//! is asked in that order, and a machine that does not come fails the whole.

use std::sync::{Arc, Mutex};

use ed25519_dalek::SigningKey;

use super::WorkspaceMachines;
use crate::workspaces::Workspaces;
use crate::workspaces::tests::{hosting_device, test_host};
use tilo_server_protocol::WorkspaceId;

/// What a test's machines were asked, in order, and whether the workspace
/// asked about was still hosted when they were.
type Asked = Arc<Mutex<Vec<(String, bool)>>>;

/// Machines that answer as a test sets, noting each question.
struct Machines {
    workspaces: Workspaces,
    asked: Asked,
    /// What a branch answers: made, no machine at the source, or why not.
    branch: Result<bool, String>,
    /// What a deletion answers.
    delete: Result<(), String>,
}

impl Machines {
    fn note(&self, what: String, workspace: &str) {
        let workspaces = self.workspaces.clone();
        let workspace = workspace.to_owned();
        // Asked off the runtime's threads, as the host asks: whether the
        // workspace is still there is read the way any caller reads it.
        let held = tokio::runtime::Handle::current()
            .block_on(async move { workspaces.summary(&workspace).await.is_ok() });
        self.asked.lock().unwrap().push((what, held));
    }
}

impl WorkspaceMachines for Machines {
    fn branch(&self, source: &str, branch: &str) -> Result<bool, String> {
        self.note(format!("branch {source} into {branch}"), branch);
        self.branch.clone()
    }

    fn delete(&self, workspace: &str) -> Result<(), String> {
        self.note(format!("delete {workspace}"), workspace);
        self.delete.clone()
    }

    fn drain(&self) -> Result<(), String> {
        Ok(())
    }
}

fn machines(
    workspaces: &Workspaces,
    branch: Result<bool, String>,
    delete: Result<(), String>,
) -> Asked {
    let asked = Asked::default();
    workspaces.machines(Arc::new(Machines {
        workspaces: workspaces.clone(),
        asked: Arc::clone(&asked),
        branch,
        delete,
    }));
    asked
}

fn asked(asked: &Asked) -> Vec<(String, bool)> {
    asked.lock().unwrap().clone()
}

#[cfg(feature = "agents")]
mod branching {
    use super::*;
    use crate::workspaces::OwnWorkspaceOffer;

    const PERSON: [u8; 32] = [5; 32];
    const BRANCH: &str = "6f2b8a51-6d0f-4d4e-9d6c-5d3b3f1f2a10";

    /// A host that keeps workspaces of people's own, and a source of the
    /// person's to branch.
    async fn source(workspaces: &Workspaces) -> String {
        workspaces
            .offer_own_workspaces(OwnWorkspaceOffer::free("tilo.test"))
            .unwrap();
        workspaces.create("Template").await.unwrap().workspace
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_branch_takes_its_sources_machine_before_it_is_the_persons() {
        let dir = tempfile::tempdir().unwrap();
        let (key, cert) = hosting_device();
        let server = test_host(dir.path(), &key, &cert).await;
        let workspaces = server.workspaces();
        let source = source(workspaces).await;
        let noted = machines(workspaces, Ok(true), Ok(()));

        Box::pin(workspaces.branch_own(&source, BRANCH, "Task", PERSON))
            .await
            .map_err(|not| not.refusal())
            .unwrap();
        assert_eq!(
            asked(&noted),
            [(format!("branch {source} into {BRANCH}"), true)],
            "the machine was copied once, into the branch while it was there to hold"
        );
        assert!(workspaces.own().unwrap().is_of(&PERSON, BRANCH));
        server.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_source_without_a_machine_branches_without_one() {
        let dir = tempfile::tempdir().unwrap();
        let (key, cert) = hosting_device();
        let server = test_host(dir.path(), &key, &cert).await;
        let workspaces = server.workspaces();
        let source = source(workspaces).await;
        machines(workspaces, Ok(false), Ok(()));

        Box::pin(workspaces.branch_own(&source, BRANCH, "Task", PERSON))
            .await
            .map_err(|not| not.refusal())
            .expect("nothing to copy is no failure");
        assert!(workspaces.own().unwrap().is_of(&PERSON, BRANCH));
        server.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_branch_whose_machine_did_not_come_is_removed_saying_so() {
        let dir = tempfile::tempdir().unwrap();
        let (key, cert) = hosting_device();
        let server = test_host(dir.path(), &key, &cert).await;
        let workspaces = server.workspaces();
        let source = source(workspaces).await;
        let noted = machines(
            workspaces,
            Err("tilo-vm-host-0 refused it: no room".into()),
            Ok(()),
        );

        let Err(not) = Box::pin(workspaces.branch_own(&source, BRANCH, "Task", PERSON)).await
        else {
            panic!("a branch whose machine did not come is no branch");
        };
        let refused = not.refusal();
        assert_eq!(
            tilo_server_protocol::workspaces::AdminRefusal::from_reason(&refused),
            Some(
                tilo_server_protocol::workspaces::AdminRefusal::BranchNotMade {
                    part: "its Linux machine (tilo-vm-host-0 refused it: no room)".into(),
                }
            ),
            "the refusal names the machine, and why it did not come: {refused}"
        );
        assert_eq!(
            asked(&noted),
            [
                (format!("branch {source} into {BRANCH}"), true),
                (format!("delete {BRANCH}"), true),
            ],
            "the branch was undone as any workspace is deleted: its machine first, while the \
             branch was still there"
        );
        assert!(
            workspaces.summary(BRANCH).await.is_err(),
            "the branch is gone"
        );
        assert!(!workspaces.own().unwrap().is_of(&PERSON, BRANCH));
        server.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_branch_whose_machine_did_not_come_is_made_again_under_its_identity() {
        let dir = tempfile::tempdir().unwrap();
        let (key, cert) = hosting_device();
        let server = test_host(dir.path(), &key, &cert).await;
        let workspaces = server.workspaces();
        let source = source(workspaces).await;
        let refusing = machines(workspaces, Err("no room".into()), Ok(()));
        assert!(
            Box::pin(workspaces.branch_own(&source, BRANCH, "Task", PERSON))
                .await
                .is_err()
        );
        assert_eq!(
            asked(&refusing),
            [
                (format!("branch {source} into {BRANCH}"), true),
                (format!("delete {BRANCH}"), true),
            ],
            "its machine went first, while the branch was there"
        );
        let id = tilo_server_protocol::WorkspaceId::parse(BRANCH).unwrap();
        assert!(!workspaces.deleted(id), "discarded, not deleted");
        assert!(
            !workspaces.unfinished_branch(BRANCH),
            "nothing of it is left"
        );

        // Asked again under the same identity, once a machine can come, it is made.
        let noted = machines(workspaces, Ok(true), Ok(()));
        Box::pin(workspaces.branch_own(&source, BRANCH, "Task", PERSON))
            .await
            .map_err(|not| not.refusal())
            .unwrap();
        assert_eq!(
            asked(&noted),
            [(format!("branch {source} into {BRANCH}"), true)]
        );
        assert!(workspaces.own().unwrap().is_of(&PERSON, BRANCH));
        assert!(!workspaces.unfinished_branch(BRANCH));
        server.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_branch_a_stop_cut_short_opens_as_nothing_and_is_made_again() {
        let dir = tempfile::tempdir().unwrap();
        let (key, cert) = hosting_device();
        let server = test_host(dir.path(), &key, &cert).await;
        let workspaces = server.workspaces();
        let source = source(workspaces).await;
        // A fill the host stopped in: the branch made and even recorded as the
        // person's, its marker not yet gone.
        workspaces.begin_branch(BRANCH).await.unwrap();
        workspaces
            .create_workspace("Task", Some(BRANCH))
            .await
            .unwrap();
        workspaces.own().unwrap().record(&PERSON, BRANCH).unwrap();
        server.shutdown().await;

        let server = test_host(dir.path(), &key, &cert).await;
        let workspaces = server.workspaces();
        workspaces
            .offer_own_workspaces(OwnWorkspaceOffer::free("tilo.test"))
            .unwrap();
        assert!(
            workspaces.summary(BRANCH).await.is_err(),
            "the host serves none of it"
        );
        assert!(
            !workspaces
                .list()
                .await
                .iter()
                .any(|one| one.workspace == BRANCH),
            "nor lists it"
        );
        assert!(workspaces.unfinished_branch(BRANCH));
        let noted = machines(workspaces, Ok(true), Ok(()));
        Box::pin(workspaces.branch_own(&source, BRANCH, "Task", PERSON))
            .await
            .map_err(|not| not.refusal())
            .unwrap();
        assert_eq!(
            asked(&noted),
            [
                (format!("delete {BRANCH}"), false),
                (format!("branch {source} into {BRANCH}"), true),
            ],
            "what the stop left of its machine went before the branch was made again"
        );
        assert!(workspaces.own().unwrap().is_of(&PERSON, BRANCH));
        assert!(workspaces.summary(BRANCH).await.is_ok());
        server.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_host_that_runs_no_machines_branches_as_before() {
        let dir = tempfile::tempdir().unwrap();
        let (key, cert) = hosting_device();
        let server = test_host(dir.path(), &key, &cert).await;
        let workspaces = server.workspaces();
        let source = source(workspaces).await;

        Box::pin(workspaces.branch_own(&source, BRANCH, "Task", PERSON))
            .await
            .map_err(|not| not.refusal())
            .unwrap();
        assert!(workspaces.own().unwrap().is_of(&PERSON, BRANCH));
        server.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_workspace_is_deleted_after_its_machine_and_stays_when_that_fails() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let server = test_host(dir.path(), &key, &cert).await;
    let workspaces = server.workspaces();
    let kept = workspaces.create("Kept").await.unwrap().workspace;
    let gone = workspaces.create("Gone").await.unwrap().workspace;

    let noted = machines(
        workspaces,
        Ok(true),
        Err("tilo-vm-host-0 does not answer".into()),
    );
    let refused = workspaces
        .delete(&kept, workspaces.device_person(), None)
        .await
        .unwrap_err();
    assert!(
        refused.contains("Linux machine was not deleted") && refused.ends_with("does not answer"),
        "the deletion says the machine stopped it: {refused}"
    );
    assert!(
        workspaces.summary(&kept).await.is_ok(),
        "the workspace stays, to be deleted again"
    );
    assert!(!workspaces.deleted(workspaces.summary(&kept).await.unwrap().workspace_id));
    assert_eq!(asked(&noted), [(format!("delete {kept}"), true)]);

    let noted = machines(workspaces, Ok(true), Ok(()));
    workspaces
        .delete(&gone, workspaces.device_person(), None)
        .await
        .unwrap();
    assert_eq!(
        asked(&noted),
        [(format!("delete {gone}"), true)],
        "its machine went first, while the workspace was still there for its host to hold"
    );
    assert!(workspaces.summary(&gone).await.is_err());
    server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_workspace_its_owner_deleted_stays_refused_under_its_identity() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let server = test_host(dir.path(), &key, &cert).await;
    let workspaces = server.workspaces();
    let made = workspaces.create("Gone").await.unwrap();
    workspaces
        .delete(&made.workspace, workspaces.device_person(), None)
        .await
        .unwrap();
    assert!(workspaces.deleted(made.workspace_id));
    let again = workspaces
        .create_workspace("Gone", Some(&made.workspace))
        .await
        .unwrap_err();
    assert!(again.contains("deleted here"), "{again}");
    server.shutdown().await;

    // Also after the host opens again.
    let server = test_host(dir.path(), &key, &cert).await;
    let workspaces = server.workspaces();
    assert!(workspaces.deleted(made.workspace_id));
    assert!(
        workspaces
            .create_workspace("Gone", Some(&made.workspace))
            .await
            .is_err()
    );
    server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_that_runs_no_machines_deletes_as_before() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let server = test_host(dir.path(), &key, &cert).await;
    let workspaces = server.workspaces();
    let gone = workspaces.create("Gone").await.unwrap().workspace;
    workspaces
        .delete(&gone, workspaces.device_person(), None)
        .await
        .unwrap();
    assert!(workspaces.summary(&gone).await.is_err());
    server.shutdown().await;
}

/// A call that is not the workspace owner's deletes nothing and asks no machine: the owner
/// check runs before the machine is entered.
#[tokio::test]
async fn a_call_that_is_not_its_owners_deletes_nothing_and_asks_no_machine() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let server = test_host(dir.path(), &key, &cert).await;
    let workspaces = server.workspaces();
    let made = workspaces.create("Not theirs").await.unwrap();
    let noted = machines(workspaces, Ok(true), Ok(()));
    let refused = workspaces
        .delete(&made.workspace, [0x44; 32], None)
        .await
        .expect_err("a stranger's call is refused");
    assert_eq!(
        refused, "this device does not have that workspace",
        "a refusal names no workspace's existence"
    );
    assert!(asked(&noted).is_empty(), "no machine was asked");
    assert!(
        workspaces.summary(&made.workspace).await.is_ok(),
        "the workspace stays as it was"
    );
    server.shutdown().await;
}

/// The deletion a device of the owner signed is the owner's call, even where the host is not
/// that device: the retry this host hands on is never refused for the host's own person.
#[tokio::test]
async fn a_deletion_a_device_of_the_owner_signed_is_the_owners_call() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let server = test_host(dir.path(), &key, &cert).await;
    let workspaces = server.workspaces();
    let made = workspaces.create("Their call").await.unwrap();
    let (phone_key, phone) = crate::workspaces::fixtures::device_cert(
        &SigningKey::from_bytes(&[1; 32]),
        "phone",
        tilo_user_identity::DeviceCapabilities::member(),
    );
    let deletion = tilo_server_protocol::ended::WorkspaceDeletion::signed(
        made.workspace_id,
        tilo_clock::unix_now_ns(),
        phone.clone(),
        &phone_key,
    )
    .expect("the owner's device signs the deletion");
    workspaces
        .delete(
            &made.workspace,
            deletion.signer.user_public_key,
            Some(deletion),
        )
        .await
        .expect("the owner's device's deletion is the owner's call");
    assert!(workspaces.deleted(made.workspace_id));
    server.shutdown().await;
}

/// A caller who may not delete is answered as one asking about a workspace this device does not
/// have is: denied equals missing.
#[tokio::test]
async fn a_call_that_is_not_its_owners_hears_what_a_missing_workspace_hears() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let server = test_host(dir.path(), &key, &cert).await;
    let workspaces = server.workspaces();
    let made = workspaces.create("Not theirs").await.unwrap();
    let refused = workspaces
        .delete(&made.workspace, [0x44; 32], None)
        .await
        .unwrap_err();
    let missing = WorkspaceId::new().to_string();
    let absent = workspaces
        .delete(&missing, workspaces.device_person(), None)
        .await
        .unwrap_err();
    assert_eq!(refused, absent, "denied equals missing");
    assert_eq!(refused, "this device does not have that workspace");
    assert!(workspaces.summary(&made.workspace).await.is_ok());
    server.shutdown().await;
}

/// A workspace that changed hands deletes for the person its governance names now, and for
/// nobody else, on the function every path ends at.
#[tokio::test]
async fn a_workspace_changed_hands_deletes_for_its_new_owner_alone() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let server = test_host(dir.path(), &key, &cert).await;
    let workspaces = server.workspaces();
    let made = workspaces.create("Handed on").await.unwrap();
    let (owner_key, owner_device) = crate::workspaces::fixtures::device_cert(
        &SigningKey::from_bytes(&[1; 32]),
        "laptop",
        tilo_user_identity::DeviceCapabilities::member(),
    );
    workspaces
        .enter(&made.workspace, (&owner_device, &owner_key))
        .await
        .expect("a device of the owner's enters the workspace");
    crate::workspaces::fixtures::remember_admitted(&owner_device, &owner_key);
    let heir = SigningKey::from_bytes(&[2; 32]);
    let heir_person = heir.verifying_key().to_bytes();
    crate::workspaces::fixtures::made_as(
        workspaces,
        &made.workspace,
        &owner_device,
        tilo_peer_state::workspace_membership::WorkspaceMembershipCommand::Place {
            person: heir_person,
            place: tilo_peer_state::workspace_membership::MemberPlace::Owner,
            name: None,
        },
    )
    .await
    .expect("the workspace is handed on");

    let refused = workspaces
        .delete(&made.workspace, workspaces.device_person(), None)
        .await
        .expect_err("the person who gave it away deletes nothing");
    assert_eq!(refused, "this device does not have that workspace");
    assert!(
        workspaces.summary(&made.workspace).await.is_ok(),
        "a refusal deletes nothing"
    );

    workspaces
        .delete(&made.workspace, heir_person, None)
        .await
        .expect("the new owner deletes what was handed to them");
    assert!(workspaces.deleted(made.workspace_id));
    server.shutdown().await;
}

/// Machines whose deletion waits for the test, so what lands while a workspace's machine is being
/// deleted lands in the middle of its deletion.
struct Gated {
    reached: tokio::sync::mpsc::UnboundedSender<()>,
    go: Mutex<std::sync::mpsc::Receiver<()>>,
    /// How many machines it was asked to delete, and deleted.
    deleted: Arc<std::sync::atomic::AtomicUsize>,
}

impl WorkspaceMachines for Gated {
    fn branch(&self, _source: &str, _branch: &str) -> Result<bool, String> {
        Ok(false)
    }

    fn delete(&self, _workspace: &str) -> Result<(), String> {
        self.reached
            .send(())
            .expect("the test waits for its workspace's machine");
        self.go
            .lock()
            .expect("the test's channel")
            .recv()
            .expect("the test lets the deletion go");
        self.deleted
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }

    fn drain(&self) -> Result<(), String> {
        Ok(())
    }
}

/// A workspace that changes hands while its machine is being deleted is no more its former
/// owner's to delete: the owner is asked once more where the workspace is deleted, and hears that
/// it changed hands and that its machine is gone.
#[tokio::test(flavor = "multi_thread")]
async fn a_transfer_while_its_machine_is_deleted_stops_the_former_owners_delete() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let server = test_host(dir.path(), &key, &cert).await;
    let workspaces = server.workspaces();
    let made = workspaces.create("Handed on").await.unwrap();
    let owner = workspaces.device_person();
    let (owner_key, owner_device) = crate::workspaces::fixtures::device_cert(
        &SigningKey::from_bytes(&[1; 32]),
        "laptop",
        tilo_user_identity::DeviceCapabilities::member(),
    );
    workspaces
        .enter(&made.workspace, (&owner_device, &owner_key))
        .await
        .expect("a device of the owner's enters the workspace");
    crate::workspaces::fixtures::remember_admitted(&owner_device, &owner_key);

    let (reached, mut reaching) = tokio::sync::mpsc::unbounded_channel();
    let (go, letting) = std::sync::mpsc::channel();
    let machines_deleted = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    workspaces.machines(Arc::new(Gated {
        reached,
        go: Mutex::new(letting),
        deleted: Arc::clone(&machines_deleted),
    }));
    let mut deleting = {
        let workspaces = workspaces.clone();
        let workspace = made.workspace.clone();
        tokio::spawn(async move { workspaces.delete(&workspace, owner, None).await })
    };
    // A deletion that answers before its machine leaves nothing to wait for: the failure says so
    // rather than waiting for a machine that will not be asked.
    tokio::select! {
        reached = reaching.recv() => reached.expect("the deletion reaches the machine"),
        ended = &mut deleting => panic!("the deletion ended before its machine: {ended:?}"),
    }

    let heir = SigningKey::from_bytes(&[2; 32]);
    crate::workspaces::fixtures::made_as(
        workspaces,
        &made.workspace,
        &owner_device,
        tilo_peer_state::workspace_membership::WorkspaceMembershipCommand::Place {
            person: heir.verifying_key().to_bytes(),
            place: tilo_peer_state::workspace_membership::MemberPlace::Owner,
            name: None,
        },
    )
    .await
    .expect("the workspace is handed on while its machine is deleted");
    go.send(()).expect("the deletion is let go");

    let refused = deleting.await.expect("the deletion's task ends");
    assert_eq!(
        refused,
        Err(
            "The workspace changed hands while it was being deleted. What this host keeps of it \
             is its new owner's to delete. No machine of it is left on this host."
                .to_owned()
        ),
        "the former owner hears that the workspace changed hands, and that its machine is gone"
    );
    assert!(
        workspaces.summary(&made.workspace).await.is_ok(),
        "a refusal leaves the workspace here"
    );
    assert_eq!(
        machines_deleted.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "its machine was deleted before the change of hands was known"
    );
    server.shutdown().await;

    // The refusal left nothing behind: the host opening again finds the workspace, its new
    // owner's.
    let server = test_host(dir.path(), &key, &cert).await;
    let workspaces = server.workspaces();
    assert_eq!(
        workspaces
            .owner_of(&made.workspace, false)
            .await
            .expect("the host opening again finds the workspace a refusal left"),
        Some(heir.verifying_key().to_bytes()),
        "and it is its new owner's"
    );
    server.shutdown().await;
}

/// A device of `workspace`'s owner dialled to its link as a member's device is, and the pairing
/// between them, which ends with the test: the owner's changes go out over the link.
async fn linked(
    workspaces: &Workspaces,
    workspace_id: WorkspaceId,
    key: SigningKey,
) -> (
    tokio::task::JoinHandle<Result<(), String>>,
    tilo_peer_state::direct::DirectSync,
) {
    let host = workspaces
        .direct()
        .link(workspace_id)
        .expect("the host serves the workspace over a direct link");
    let device = tilo_peer_state::direct::DirectSync::new(
        host.read(Clone::clone)
            .as_member_of(key.verifying_key().to_bytes()),
        key,
    );
    let mut caught_up = device.caught_up();
    let linked = device.clone();
    let pairing =
        tokio::spawn(
            async move { tilo_peer_state::direct::DirectSync::pair(&linked, &host).await },
        );
    tilo_test_env::within("the device catches up with the host", async {
        caught_up.wait_for(|caught_up| *caught_up).await
    })
    .await
    .expect("the device catches up with the host");
    (pairing, device)
}

/// A change of hands that lands over the workspace's own link while its machine is being deleted
/// is no more its former owner's to delete: the owner is asked where the workspace is deleted,
/// under the lock that link takes its changes under.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_change_of_hands_synced_over_its_link_stops_the_former_owners_delete() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let server = test_host(dir.path(), &key, &cert).await;
    let workspaces = server.workspaces();
    let made = workspaces.create("Handed on").await.unwrap();
    let owner = workspaces.device_person();
    let (owner_key, owner_device) = crate::workspaces::fixtures::device_cert(
        &SigningKey::from_bytes(&[1; 32]),
        "laptop",
        tilo_user_identity::DeviceCapabilities::member(),
    );
    workspaces
        .enter(&made.workspace, (&owner_device, &owner_key))
        .await
        .expect("a device of the owner's enters the workspace");

    let (reached, mut reaching) = tokio::sync::mpsc::unbounded_channel();
    let (go, letting) = std::sync::mpsc::channel();
    let machines_deleted = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    workspaces.machines(Arc::new(Gated {
        reached,
        go: Mutex::new(letting),
        deleted: Arc::clone(&machines_deleted),
    }));
    let mut deleting = {
        let workspaces = workspaces.clone();
        let workspace = made.workspace.clone();
        tokio::spawn(async move { workspaces.delete(&workspace, owner, None).await })
    };
    // A deletion that answers before its machine leaves nothing to wait for: the failure says so
    // rather than waiting for a machine that will not be asked.
    tokio::select! {
        reached = reaching.recv() => reached.expect("the deletion reaches the machine"),
        ended = &mut deleting => panic!("the deletion ended before its machine: {ended:?}"),
    }

    // The owner's device hands the workspace to another person over its link, which the host takes
    // in while its machine is being deleted.
    let heir = SigningKey::from_bytes(&[2; 32]);
    let heir_person = heir.verifying_key().to_bytes();
    let (pairing, device) = linked(workspaces, made.workspace_id, owner_key.clone()).await;
    device.replica().write(|peer| {
        peer.governance_mut()
            .transfer_ownership(heir_person, &owner_key, tilo_clock::wall())
            .expect("the owner's device hands the workspace on")
    });
    device
        .send(
            device
                .replica()
                .read(tilo_peer_state::StatePeer::workspace_message),
        )
        .expect("the change of hands goes out over the link");
    let host = workspaces
        .direct()
        .link(made.workspace_id)
        .expect("the host serves the workspace");
    let mut changes = host.changes();
    tilo_test_env::within("the host takes in the change of hands", async {
        loop {
            let owner_now = host
                .replica()
                .read(|peer| peer.governance().owner_user_public_key());
            if owner_now == heir_person {
                return;
            }
            changes.changed().await.expect("the host's copy changes");
        }
    })
    .await;
    go.send(()).expect("the deletion is let go");

    let refused = deleting.await.expect("the deletion's task ends");
    assert_eq!(
        refused,
        Err(
            "The workspace changed hands while it was being deleted. What this host keeps of it \
             is its new owner's to delete. No machine of it is left on this host."
                .to_owned()
        ),
        "the former owner hears that the workspace changed hands, and that its machine is gone"
    );
    assert!(
        workspaces.summary(&made.workspace).await.is_ok(),
        "a refusal leaves the workspace here"
    );
    assert_eq!(
        machines_deleted.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "its machine was deleted before the change of hands was known"
    );
    pairing.abort();
    server.shutdown().await;
}
