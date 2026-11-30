use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use collab_types::Ed25519PublicKey;
use key_group::VaultKey;
use tilo_desktop_model::WorkspaceId;

use crate::encryption::{
    GovernanceTransport, InboundGovernance, KeyAccess, KeyDir, KeyDirectory, KeyRole, KeysConfig,
    WorkspaceKeys,
};
use crate::seal_checks::{SealCheckRegistry, SealChecks};
use crate::testing::{Directory, Endpoint, Policy, Workspace, key, public};

/// A device that holds nothing of the workspace's governance yet.
struct Unknown;

impl KeyDirectory for Unknown {
    fn allowed_devices(&self, _: WorkspaceId, _: u64) -> Option<BTreeSet<Ed25519PublicKey>> {
        None
    }
    fn founds(&self, _: WorkspaceId) -> bool {
        false
    }
}

fn service(
    directory: Box<dyn KeyDirectory>,
    seed: u8,
    role: KeyRole,
    dir: &std::path::Path,
) -> WorkspaceKeys {
    WorkspaceKeys::open(
        KeysConfig {
            state: Arc::new(KeyDir::new(dir.join("groups"))),
            vault: VaultKey::new([seed; 32]),
            signer: Arc::new(key(seed)),
            role,
        },
        directory,
        Arc::new(SealChecks::default()) as Arc<dyn SealCheckRegistry>,
    )
    .unwrap()
}

#[test]
fn a_device_entering_opens_the_desktop_before_the_workspace_governance_arrives() {
    let workspace = Arc::new(Workspace::default());
    let workspace_id = WorkspaceId::new();
    let policy = Policy::readers([1, 2]);
    let (host_dir, page_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut host = service(
        Box::new(Directory::new(policy)),
        1,
        KeyRole::Committer,
        host_dir.path(),
    );
    let host_link = Endpoint::join(&workspace, workspace_id, 0);
    let mut page = service(Box::new(Unknown), 2, KeyRole::Follower, page_dir.path());
    let page_link = Endpoint::join(&workspace, workspace_id, 1);

    // The workspace's group exists, its host in it.
    let mut now = tilo_clock::now();
    host.access(workspace_id, now);
    host.found(workspace_id, now, 1_000);
    assert!(matches!(
        host.access(workspace_id, now),
        KeyAccess::Ready(_)
    ));
    let _ = page_link.take_inbound();

    // The page asks for the workspace's keys before it knows anything of the
    // workspace: the request is its own, for the workspace's group.
    let request = pollster::block_on(page.ask_on_entry(workspace_id, now, 1_000))
        .expect("an entering device asks for the workspace's keys");
    assert_eq!(request.workspace, workspace_id);
    assert_eq!(request.device, public(2));
    request.verify().unwrap();
    // It is asked: the pump does not ask again at once.
    page.pump(&page_link, now, 1_000);
    assert!(host_link.take_inbound().is_empty());

    // The host hands it to the group's key holders, which admit the page.
    workspace
        .queues
        .lock()
        .unwrap()
        .entry(0)
        .or_default()
        .push(InboundGovernance::AccessRequest {
            workspace: workspace_id,
            request: Box::new(request),
        });
    for _ in 0..8 {
        now = now.checked_add(Duration::from_millis(250)).unwrap();
        host.pump(&host_link, now, 1_000);
    }

    // The page follows the Welcome with no governance at all, and its desktop
    // opens with the workspace's keys.
    page.pump(&page_link, now, 1_000);
    assert!(matches!(
        page.access(workspace_id, now),
        KeyAccess::Ready(_)
    ));
}

/// A device that takes part in the workspace's group but holds none of its keys yet admits no
/// one into it: there is nothing it could commit another device in with. Once it founds the
/// group, the same request admits the device at once, and the frames it joins from are ready.
#[test]
fn a_device_with_no_keys_of_the_group_admits_no_one() {
    let workspace_id = WorkspaceId::new();
    let policy = Policy::readers([1, 2]);
    let (host_dir, server_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut host = service(
        Box::new(Directory::new(policy)),
        1,
        KeyRole::Committer,
        host_dir.path(),
    );
    let mut server = service(Box::new(Unknown), 2, KeyRole::Committer, server_dir.path());
    let now = tilo_clock::now();
    let request = pollster::block_on(server.ask_on_entry(workspace_id, now, 1_000))
        .expect("the server asks for the workspace's keys");

    // The host takes part in the group, which no one founded yet.
    assert!(matches!(host.access(workspace_id, now), KeyAccess::Waiting));
    assert_eq!(
        host.admit_now(workspace_id, request.clone(), now, 1_000),
        Err("this device holds no keys of the workspace to admit another with".to_owned()),
    );

    host.found(workspace_id, now, 1_000);
    assert!(matches!(
        host.access(workspace_id, now),
        KeyAccess::Ready(_)
    ));
    host.admit_now(workspace_id, request, now, 1_000)
        .expect("a device that holds the group's keys admits the server");
    let frames = host
        .admitted_frames(workspace_id, &public(2))
        .expect("the server is in the group, its commit signed");
    assert!(
        !frames.is_empty(),
        "the server joins from the frames handed it"
    );
}

/// A server handed a workspace whose group holds a device the server's policy does not name
/// waits for that policy rather than taking the keys, and its wait says which device it lacks:
/// a hand-over that ends unanswered names the cause, not only the deadline.
#[test]
fn a_server_waiting_on_its_policy_names_the_device_it_lacks() {
    let workspace = Arc::new(Workspace::default());
    let workspace_id = WorkspaceId::new();
    let dirs = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let mut host = service(
        Box::new(Directory::new(Policy::readers([1, 2, 3]))),
        1,
        KeyRole::Committer,
        dirs[0].path(),
    );
    let joiner = |policy: Policy, seed: u8, dir: &std::path::Path| {
        let directory = Directory {
            policy,
            founds: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        };
        service(Box::new(directory), seed, KeyRole::Committer, dir)
    };
    // The server's policy has not come round to the third device the host's names.
    let mut server = joiner(Policy::readers([1, 2]), 2, dirs[1].path());
    let mut third = joiner(Policy::readers([1, 2, 3]), 3, dirs[2].path());
    let server_link = Endpoint::join(&workspace, workspace_id, 1);
    let now = tilo_clock::now();

    host.access(workspace_id, now);
    host.found(workspace_id, now, 1_000);
    for device in [&mut third, &mut server] {
        let request = pollster::block_on(device.ask_on_entry(workspace_id, now, 1_000))
            .expect("the device asks for the workspace's keys");
        host.admit_now(workspace_id, request, now, 1_000)
            .expect("the host admits the device");
    }
    let frames = host.admitted_frames(workspace_id, &public(2)).unwrap();
    workspace
        .queues
        .lock()
        .unwrap()
        .entry(1)
        .or_default()
        .extend(
            frames
                .into_iter()
                .filter_map(InboundGovernance::from_message),
        );
    server.pump(&server_link, now, 1_000);

    let Some(Err(why)) = server.record_keys(workspace_id) else {
        panic!("the server holds no keys while its policy lacks a member of the group");
    };
    assert!(
        why.contains(&format!("{:?}", public(3))),
        "the wait names the device the server's policy lacks: {why}"
    );
}
