//! A record only its author reads (`readers: author`, as Terminal's remembered commands are)
//! seals under the group of its author's own reader set. That group is founded when the person's
//! device comes to hold the workspace, never on the path of their first private write: the write
//! looks its keys up and is kept, and the device's key service writes nothing while it does.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use automerge::{ROOT, transaction::Transactable as _};
use ed25519_dalek::SigningKey;
use tilo_identity::identity_store::DeviceIdentity;
use tilo_peer_state::fixture::certify;
use tilo_peer_state::join_transport::WorkspaceJoinClient;
use tilo_peer_state::owner::enroll::prepare_and_complete;
use tilo_peer_state::owner::open_file;
use tilo_user_identity::DeviceCapabilities;
use tilo_workspace_service::Reaching;
use tilo_workspace_service::own_device::{self, Opened};
use tilo_workspace_service::service::ServiceConfig;
use tilo_workspace_service::workspaces::fixtures::runs_app;
use web_time::SystemTime;

use crate::common::localhost_endpoint;

const WORKSPACE: &str = "b1b1b1b1-b1b1-4b1b-8b1b-b1b1b1b1b1b1";
const APP: &str = "test.private";
const KIND: &str = "test.test.private.remembered";

/// The compiled surface of the app: one kind, which only its author reads.
fn surface() -> Vec<u8> {
    collab_types::surface::canonical(&serde_json::json!({
        "format": 2,
        "resources": [{
            "kind": KIND,
            "label": "Remembered",
            "version": 1,
            "readers": {"author": {}},
            "fields": [{"path": "command", "type": "text"}],
            "verbs": [{"id": "type", "kind": "undoable"}],
        }],
    }))
    .into_bytes()
}

/// Every file the key service keeps under `dir`, by path: its inode, length and modification
/// time, so any write of one (an atomic replace makes a new inode) shows.
fn kept_files(dir: &Path) -> BTreeMap<PathBuf, (u64, u64, i64, i64)> {
    use std::os::unix::fs::MetadataExt as _;
    let mut files = BTreeMap::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let meta = std::fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                pending.push(path);
            } else {
                files.insert(
                    path,
                    (meta.ino(), meta.len(), meta.mtime(), meta.mtime_nsec()),
                );
            }
        }
    }
    files
}

/// A person's device makes a workspace, and their first write of a record only they read is
/// kept under keys their device already held: the group of their own reader set was founded as
/// the device came to hold the workspace, and the write neither founds it nor waits for it. Nor
/// does looking up its keys write anything the key service keeps.
#[tokio::test(flavor = "multi_thread")]
async fn a_members_first_private_write_finds_their_group_founded_and_writes_no_key_state() {
    let directory = tempfile::tempdir().unwrap();
    let root = SigningKey::from_bytes(&[0x91; 32]);
    let (key, cert) = certify(&root, 0x92, DeviceCapabilities::member());
    let place = directory.path().join("desktop");
    let endpoint = localhost_endpoint(&key).await;
    let signer: Arc<dyn collab_types::signer::DeviceSigner> = Arc::new(key.clone());
    let Opened { service, keys } = own_device::open_in(
        &place,
        own_device::Device {
            cert: &cert,
            signer: &signer,
            itself: None,
        },
        own_device::vault_key(&key),
        endpoint.clone(),
        Arc::new(tilo_app_host::workspace_keys::NoSealChecks),
        |config| ServiceConfig {
            reaching: Reaching::OnItsOwn,
            founding_registries: tilo_workspace_service::service::RegistriesFile::default(),
            ..config
        },
    )
    .await
    .expect("the desktop's workspace service opens");
    let workspaces = service.workspaces();
    workspaces.declare_package_surface(APP, &surface());

    // A device founds its person's own workspace first: that is the one whose governance names
    // the device that founds the rest of theirs.
    tilo_workspace_service::workspaces::person_workspace::found_named_by_the_fixture(workspaces)
        .await
        .expect("the desktop founds its person's own workspace");

    // The person makes the workspace on this device, as a desktop makes every one.
    let invitation = service
        .place_own_workspace(WORKSPACE, "Own", &cert)
        .await
        .expect("the desktop's service places the workspace");
    let workspace = tilo_desktop_model::WorkspaceId::parse(WORKSPACE).unwrap();
    let owner = open_file(&directory.path().join("desktop.json")).unwrap();
    let enrollment = prepare_and_complete(
        WorkspaceJoinClient::local(service.join_service(), cert.device_public_key),
        DeviceIdentity::kept(cert.clone(), key.clone()),
        workspace,
        None,
        invitation,
        owner.clone(),
    )
    .await
    .expect("the desktop's service admits it");
    owner.install(&enrollment, SystemTime::now()).unwrap();
    runs_app(workspaces, WORKSPACE, APP).await.unwrap();

    // Nothing wrote a record only the person reads yet; their group is founded all the same.
    let own = collab_types::Readers::people([cert.user_public_key])
        .unwrap()
        .text();
    let group = collab_types::reader_group(workspace, &own).unwrap();
    let provider = keys.keys();
    let held = || {
        provider.get().is_some_and(|keys| {
            matches!(keys.record_keys(group), Some(Ok(_))) && keys.settled(group)
        })
    };
    let founded = tokio::time::timeout(Duration::from_secs(20), async {
        while !held() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        founded.is_ok(),
        "the person's own reader group is founded as their device comes to hold the workspace"
    );

    // The first private write looks its keys up: the key service keeps nothing new for it.
    let groups = place.join("groups");
    let before = kept_files(&groups);
    workspaces
        .author_record(WORKSPACE, (APP, KIND, "first"), |doc| {
            doc.put(ROOT, "command", "ls")
                .map_err(|error| error.to_string())
        })
        .await
        .expect("the first private write is kept");
    assert_eq!(
        kept_files(&groups),
        before,
        "the first private write founded or kept nothing of the key service's"
    );
    let stored = workspaces
        .stored_record(WORKSPACE, APP, "first")
        .unwrap()
        .expect("the record is kept");
    assert!(!stored.is_empty());
    drop(service);
    drop(keys);
}
