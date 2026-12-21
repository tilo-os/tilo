//! The daemon is the one server of the workspace trees' socket. A mount that connects to it is
//! told the file access list of the workspaces it holds before anything of the tree, and puts it
//! in force as the files daemon does (its capability file, read by every open of the mount); a
//! role changed, a folder granted or taken back, and a member removed while the mount runs are in
//! force at its next open. Two devices' mounts of one
//! workspace sync through their daemons. Where a mount's folder stands is the daemon's resource
//! `tilo.folders`, which this device's own person reads in their own workspace and nobody else
//! reads.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::significant_drop_tightening,
    clippy::too_many_lines,
    reason = "in a test these are the assertion, not a hazard; the server and the devices stay up \
              until it ends"
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use ed25519_dalek::SigningKey;
use tilo_actions::remote::{
    ActionCallError, Caller, ResourceAddress, ResourceCopy, ResourceReads as _,
};
use tilo_fs::Access;
use tilo_server_protocol::workspaces::Role;
use tilo_user_identity::{DeviceCapabilities, DeviceCert};
use tilo_workspace_service::files::{FOLDERS_APP, FolderList};

use super::test_support::{enrol, login_to_as, start_kept_server};
use super::workspaces::ServiceWorkspaces;

/// A fresh idempotency key for a governance request.
fn fresh_id() -> [u8; 32] {
    SigningKey::generate(&mut getrandom::rand_core::UnwrapErr(getrandom::SysRng))
        .verifying_key()
        .to_bytes()
}

/// The server keeping the workspace, and the certificate it serves under.
struct Site {
    server: crate::device::keep::server::KeptServer,
    cert: DeviceCert,
    workspace: String,
}

impl Site {
    /// Start a loopback server for `ada` under `dir`, create `"Studio"`, and enter `ada_device`.
    async fn start(
        dir: &Path,
        ada: &SigningKey,
        (ada_key, ada_cert): (&SigningKey, &DeviceCert),
    ) -> (Self, tilo_workspace_service::workspaces::Workspaces) {
        let (server_key, server_cert) = enrol(ada, "home-server", DeviceCapabilities::member());
        let server =
            start_kept_server(dir.join("server"), ada, server_key, server_cert.clone()).await;
        let hosted = server
            .workspaces()
            .expect("the server has workspaces")
            .clone();
        let workspace = hosted.create("Studio").await.unwrap().workspace;
        hosted
            .enter(&workspace, (ada_cert, ada_key))
            .await
            .expect("Ada's laptop lists itself in the workspace");
        (
            Self {
                server,
                cert: server_cert,
                workspace,
            },
            hosted,
        )
    }
}

/// A computer of a member as its daemon runs it: its workspace service, holding the workspace,
/// and the trees' socket it serves.
struct Laptop {
    own: Arc<ServiceWorkspaces>,
    _served: super::files_tree::FilesTree,
    /// The connected files daemons, as the device's record content reads through them.
    daemons: Arc<tilo_workspace_service::files::socket::Daemons>,
    socket: PathBuf,
    person: [u8; 32],
    device: [u8; 32],
}

/// The daemon of the device `key`, `cert`, logged in to `site`'s workspace, keeping what it keeps
/// under `dir`, serving the trees once its record content runs.
async fn laptop(dir: &Path, (key, cert): (&SigningKey, &DeviceCert), site: &Site) -> Laptop {
    daemon(dir, (key, cert), site, true).await
}

/// The daemon of the device `key`, `cert` as it starts again from what it keeps under `dir`,
/// logging in to `site`'s workspace first only when `enters`: a device back after time away
/// syncs the copies it kept with no login.
async fn daemon(
    dir: &Path,
    (key, cert): (&SigningKey, &DeviceCert),
    site: &Site,
    enters: bool,
) -> Laptop {
    let login = login_to_as(&site.server, &site.workspace, "tilo", (cert, &site.cert));
    let own = ServiceWorkspaces::open_for_test(
        &dir.join("own"),
        key,
        cert,
        &tilo_api::daemon::enter::server_of(&login).await.unwrap(),
    )
    .await
    .expect("the laptop's own service opens");
    if enters {
        let entered = tilo_test_env::within(
            "the login enters its workspace",
            tilo_api::daemon::enter::connect(key, &login, Some(own.lent())),
        )
        .await
        .expect("the login enters");
        tilo_test_env::within(
            "the device's service keeps the workspace",
            own.hold(&entered),
        )
        .await;
    }
    let daemons = Arc::new(tilo_workspace_service::files::socket::Daemons::default());
    super::content::document_content(&own, &dir.join("blob.sock"), Arc::clone(&daemons));
    let lending = Arc::clone(&daemons);
    let socket = dir.join("run").join("files-tree.sock");
    std::fs::create_dir_all(socket.parent().unwrap()).unwrap();
    let (person, device) = (cert.user_public_key, cert.device_public_key);
    let served = super::files_tree::serve(
        &socket,
        &own,
        daemons,
        {
            let workspace = site.workspace.clone();
            Arc::new(move |pid| match pid {
                601 => Some(("so.tilo.contacts".to_owned(), workspace.clone())),
                602 => Some((
                    "so.tilo.contacts".to_owned(),
                    "another workspace".to_owned(),
                )),
                _ => None,
            })
        },
        dir.join("identity.sock"),
        (hex::encode(person), device),
    )
    .expect("the daemon serves the trees once its record content runs");
    Laptop {
        own,
        _served: served,
        daemons: lending,
        socket,
        person,
        device,
    }
}

/// A workspace's tree mounted on a laptop as its files daemon mounts it: synced over the
/// daemon's socket, the access list it is told put in force through its capability file, and
/// every open decided by the mount's own check.
struct Mount {
    tree: tilo_fs::tree_sync::TreeSync,
    /// Where the device shows the tree, relative to the mount's root.
    shown: String,
    service: tilo_fs::tree_sync::remote::Service,
    fs: Arc<tilo_fs::QuickFS>,
    /// The list in force, as the files daemon keeps it.
    caps: Arc<tilo_fs::CapabilityFile>,
    _follow: tokio::task::JoinHandle<()>,
}

/// `workspace`'s tree mounted on `laptop`, shown at `.workspaces/<workspace>` as a device's files
/// mount shows it: the namespace holds the workspace's files at its root, and each is granted at
/// the device path it is shown at.
async fn mount(laptop: &Laptop, dir: &Path, workspace: &str) -> Mount {
    std::fs::create_dir_all(dir).unwrap();
    let content = Arc::new(
        tilo_fs::ContentStore::open(dir.join("content"))
            .await
            .unwrap(),
    );
    let (tree, service) = tilo_fs::tree_sync::remote::start(
        laptop.socket.clone(),
        workspace.to_owned(),
        (laptop.device, laptop.person),
        dir.join("namespace"),
        Arc::clone(&content),
        dir.join("mount"),
    )
    .await
    .expect("the mount's tree opens");
    // Nothing is granted until the daemon says what is.
    let caps_path = dir.join("caps.json");
    std::fs::write(&caps_path, br#"{"capabilities":[]}"#).unwrap();
    let caps = Arc::new(
        tilo_fs::CapabilityFile::load(&caps_path, laptop.person, Vec::new())
            .expect("an empty capability list binds"),
    );
    let follow = {
        let (caps, mut told) = (Arc::clone(&caps), service.access());
        tokio::spawn(async move {
            loop {
                let said = told.borrow_and_update().clone();
                if let Some(json) = said {
                    caps.keep(&json).expect("the daemon's access list is one");
                }
                if told.changed().await.is_err() {
                    return;
                }
            }
        })
    };
    let hydrator = Arc::new(tilo_fs::Hydrator::new(Arc::clone(&content)));
    let heuristics = Arc::new(tilo_fs::Heuristics::new(Arc::clone(&hydrator)));
    let layout = tilo_fs::fs::layout::Layout::default();
    layout.serve(workspace).unwrap();
    let fs = tilo_fs::QuickFS::new(Arc::clone(&tree.namespace), hydrator, heuristics)
        .with_layout(layout)
        .with_acl(caps.handle(), laptop.person)
        .with_written_content(service.written());
    Mount {
        tree,
        shown: tree_of(workspace),
        service,
        fs: Arc::new(fs),
        caps,
        _follow: follow,
    }
}

impl Mount {
    /// Say goodbye to the device daemon, as a mount that is unmounted does: the folder it showed
    /// goes from what the daemon shows, rather than waiting for a link that will not come.
    async fn goodbye(&self) {
        self.service.goodbye().await;
    }

    /// Write `bytes` as the whole file at the tree's `path`, as a program writing into the folder
    /// where the device shows it does: the mount keeps them, and its tree names them. The address
    /// the tree names them by.
    async fn write(&self, path: &str, bytes: &[u8], scratch: &Path) -> iroh_blobs::Hash {
        let snapshot = scratch.join("written");
        std::fs::write(&snapshot, bytes).unwrap();
        // The mount writes on a thread that is no runtime's, as a FUSE worker does.
        let (fs, rel) = (
            Arc::clone(&self.fs),
            PathBuf::from(format!("{}/{path}", self.shown)),
        );
        let (done, written) = tokio::sync::oneshot::channel();
        std::thread::spawn(move || {
            let _ = done.send(fs.write_path(&rel, &snapshot, 1_000));
        });
        written.await.unwrap().expect("the mount writes the file");
        let mut namespace = self.tree.namespace.lock().unwrap();
        let ino = namespace
            .resolve_path_ino(path)
            .expect("the file is in the tree");
        namespace
            .hash_for(ino)
            .expect("a file with bytes has content")
    }

    /// The error the mount refuses a program's write at the device's `path` with.
    async fn write_refused(&self, path: &str, scratch: &Path) -> i32 {
        let snapshot = scratch.join("refused");
        std::fs::write(&snapshot, b"refused").unwrap();
        let (fs, rel) = (Arc::clone(&self.fs), PathBuf::from(path));
        let (done, written) = tokio::sync::oneshot::channel();
        std::thread::spawn(move || {
            let _ = done.send(fs.write_path(&rel, &snapshot, 1_000));
        });
        written
            .await
            .unwrap()
            .expect_err("the mount refuses the write")
            .raw_os_error()
            .expect("the mount refuses with an errno")
    }

    /// The empty file at the tree's `path` (folders by `/`), made with the folders it is in.
    fn file(&self, path: &str) -> u64 {
        let mut namespace = self.tree.namespace.lock().unwrap();
        let (folders, name) = path.rsplit_once('/').unwrap_or(("", path));
        let mut parent = tilo_fs::ROOT_INO;
        let mut walked = String::new();
        for folder in folders.split('/').filter(|folder| !folder.is_empty()) {
            if !walked.is_empty() {
                walked.push('/');
            }
            walked.push_str(folder);
            parent = match namespace.resolve_path_ino(&walked) {
                Some(ino) => ino,
                None => namespace
                    .create_dir(parent, folder, 1_000)
                    .expect("a folder"),
            };
        }
        namespace
            .create_file(parent, name, None, 0, 1_000)
            .expect("a file")
    }

    /// Whether the mount's tree holds its `path`.
    fn holds(&self, path: &str) -> bool {
        self.tree
            .namespace
            .lock()
            .unwrap()
            .resolve_path_ino(path)
            .is_some()
    }

    /// What the mount answers an open of `ino` for `access`: `Ok`, or the errno it refuses with.
    fn open(&self, ino: u64, access: Access) -> Result<(), i32> {
        self.fs.check_access(ino, access)
    }

    /// Wait until an open of `ino` for `access` is answered `answer`.
    async fn until(&self, what: &str, ino: u64, access: Access, answer: Result<(), i32>) {
        tilo_test_env::within(what, async {
            while self.open(ino, access) != answer {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
    }
}

impl Mount {
    /// Wait until the mount's tree holds its `path`, as another device's write reaches it, and
    /// answer the node it is.
    async fn until_held(&self, what: &str, path: &str) -> u64 {
        tilo_test_env::within(what, async {
            loop {
                // Subscribed under the lock the tree is looked at under: a write that lands after
                // the look is announced to this receiver, never between the two.
                let mut changed = {
                    let mut namespace = self.tree.namespace.lock().unwrap();
                    if let Some(ino) = namespace.resolve_path_ino(path) {
                        return ino;
                    }
                    namespace.subscribe_changes()
                };
                changed
                    .changed()
                    .await
                    .expect("the tree announces its changes while the mount holds it");
            }
        })
        .await
    }
}

/// Where a device shows `workspace`'s own files: the tree under its id.
fn tree_of(workspace: &str) -> String {
    format!("{}/{workspace}", tilo_paths::WORKSPACE_TREES_DIR)
}

/// The daemon's folders, as `caller` reads them in `workspace` on this device.
async fn folders(
    own: &ServiceWorkspaces,
    caller: &Caller,
    workspace: &str,
) -> Result<FolderList, ActionCallError> {
    let reads = own.copies().resource_reads();
    let read = reads
        .read(
            caller,
            &ResourceAddress {
                workspace: workspace.to_owned(),
                app: FOLDERS_APP.into(),
                record: String::new(),
            },
        )
        .await?;
    let ResourceCopy::Reading { value, .. } = read else {
        return Err(ActionCallError::Unavailable {
            reason: format!("the folders read as a reading, not {read:?}"),
        });
    };
    Ok(serde_json::from_value(value).expect("the folders' reading is a list of them"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mounts_on_the_daemons_sync_and_enforce_what_the_workspace_grants_now() {
    let (ada, _) = tilo_user_identity::UserIdentity::generate("Ada", 1);
    let (bob, _) = tilo_user_identity::UserIdentity::generate("Bob", 1);
    let (server_key, server_cert) = enrol(&ada, "home-server", DeviceCapabilities::member());
    let (ada_key, ada_cert) = enrol(&ada, "Ada's laptop", DeviceCapabilities::primary());
    let (bob_key, bob_cert) = enrol(&bob, "Bob's laptop", DeviceCapabilities::primary());
    let state = tempfile::tempdir().unwrap();
    let server = start_kept_server(
        state.path().join("server"),
        &ada,
        server_key,
        server_cert.clone(),
    )
    .await;
    let hosted = server
        .workspaces()
        .expect("the server has workspaces")
        .clone();
    let workspace = hosted.create("Studio").await.unwrap().workspace;
    hosted
        .add_member(
            &workspace,
            &server_cert,
            tilo_workspace_service::workspaces::AddMemberRequest {
                request_id: fresh_id(),
                user_public_key: bob_cert.user_public_key,
                place: tilo_workspace_service::workspaces::MemberPlace::Role(Role::Editor),
                name: Some("Bob".into()),
            },
        )
        .await
        .expect("the owner adds Bob as an editor");
    for (cert, key) in [(&ada_cert, &ada_key), (&bob_cert, &bob_key)] {
        hosted
            .enter(&workspace, (cert, key))
            .await
            .expect("a member's device enters the workspace");
    }
    let site = Site {
        server,
        cert: server_cert.clone(),
        workspace: workspace.clone(),
    };
    let ada_laptop = laptop(&state.path().join("ada"), (&ada_key, &ada_cert), &site).await;
    let bob_laptop = laptop(&state.path().join("bob"), (&bob_key, &bob_cert), &site).await;
    let ada_mount = mount(&ada_laptop, &state.path().join("ada-mount"), &workspace).await;
    let bob_mount = mount(&bob_laptop, &state.path().join("bob-mount"), &workspace).await;

    // Each mount's tree syncs through its own daemon to the other's.
    let tree = tree_of(&workspace);
    let plan = "brief/plan.md";
    ada_mount.file(plan);
    tilo_test_env::within("Bob's mount holds the file Ada's made", async {
        while !bob_mount.holds(plan) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    let answer = "brief/answer.md";
    bob_mount.file(answer);
    tilo_test_env::within("Ada's mount holds the file Bob's made", async {
        while !ada_mount.holds(answer) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;

    // An editor writes the workspace's files.
    let note = bob_mount
        .tree
        .namespace
        .lock()
        .unwrap()
        .resolve_path_ino(plan)
        .unwrap();
    bob_mount
        .until(
            "Bob's mount lets the editor write",
            note,
            Access::Write,
            Ok(()),
        )
        .await;

    // A path outside what is granted is refused: another workspace's tree, and the device's
    // own files beside the trees. The mount writes neither, and the list grants neither.
    let acl = bob_mount.caps.handle();
    let elsewhere = tilo_desktop_model::WorkspaceId::new().to_string();
    for outside in [
        format!("{}/plan.md", tree_of(&elsewhere)),
        "vault.txt".to_owned(),
    ] {
        assert_eq!(
            bob_mount.write_refused(&outside, state.path()).await,
            libc::ENOENT,
            "the mount writes no {outside}"
        );
        let shown = format!("/{outside}");
        assert!(!acl.permits(&bob_laptop.person, &shown, Access::Read));
        assert!(!acl.permits(&bob_laptop.person, &shown, Access::Write));
    }

    // A symbolic link is a file of the tree like any other: the mount presents it as one, so
    // nothing follows it out of the granted folder, and opening it is decided by where the link
    // itself is.
    let link = bob_mount.file("escape");
    {
        let mut namespace = bob_mount.tree.namespace.lock().unwrap();
        let record = namespace.document_id_for(link).unwrap();
        assert!(namespace.put_posix_attrs(
            record,
            &tilo_fs::namespace::PosixAttrs {
                mode: 0o777,
                symlink: true,
            }
        ));
        assert_eq!(
            namespace.getattr(link).unwrap().kind,
            tilo_fs::node::FileType::RegularFile,
            "the mount never hands the kernel a link to follow"
        );
    }
    assert_eq!(bob_mount.open(link, Access::Write), Ok(()));

    // `..` never leaves the granted folder: no name in the tree is one, and a path that has one
    // is refused by the mount's check, whoever asks.
    {
        let mut namespace = bob_mount.tree.namespace.lock().unwrap();
        let folder = tilo_fs::ROOT_INO;
        assert!(
            namespace
                .create_file(folder, "..", None, 0, 1_000)
                .is_none()
        );
        assert!(namespace.create_dir(folder, "..", 1_000).is_none());
    }
    assert!(acl.permits(&bob_laptop.person, &format!("/{tree}/{plan}"), Access::Read));
    for climbing in [
        format!("/{tree}/../{elsewhere}/plan.md"),
        format!("/{tree}/brief/../../../vault.txt"),
        format!("/{tree}/./brief/plan.md"),
    ] {
        assert!(
            !acl.permits(&bob_laptop.person, &climbing, Access::Read),
            "{climbing} is refused"
        );
        assert!(!acl.permits(&bob_laptop.person, &climbing, Access::Write));
        assert!(!acl.visible(&bob_laptop.person, &climbing));
    }

    // Bob's role is lowered while his mount runs: his next write is refused, his reads go on,
    // and nothing is mounted again.
    hosted
        .change(
            &workspace,
            (&server_cert, fresh_id()),
            tilo_action_policy::Change::SetRole {
                person: hex::encode(bob_cert.user_public_key),
                role: Role::Viewer,
            },
        )
        .await
        .expect("the owner lowers Bob to a viewer");
    bob_mount
        .until(
            "Bob's mount refuses the viewer's write",
            note,
            Access::Write,
            Err(libc::EROFS),
        )
        .await;
    assert_eq!(bob_mount.open(note, Access::Read), Ok(()));

    // Raised again, he writes again on the same mount.
    hosted
        .change(
            &workspace,
            (&server_cert, fresh_id()),
            tilo_action_policy::Change::SetRole {
                person: hex::encode(bob_cert.user_public_key),
                role: Role::Editor,
            },
        )
        .await
        .expect("the owner makes Bob an editor again");
    bob_mount
        .until(
            "Bob's mount lets the editor write again",
            note,
            Access::Write,
            Ok(()),
        )
        .await;

    // Where Ada's folder stands is her daemon's own resource, read in her own workspace.
    let (person, device) = (ada_laptop.person, ada_laptop.device);
    let own_workspace = tilo_server_protocol::servers::person_workspace_id(&person);
    let me = Caller::authenticated(person, device);
    let shown = tilo_test_env::within("the folder's status is the daemon's resource", async {
        loop {
            let list = folders(&ada_laptop.own, &me, &own_workspace)
                .await
                .expect("the person reads their device's folders");
            if let Some(folder) = list
                .folders
                .into_iter()
                .find(|folder| folder.workspace == workspace)
            {
                return folder;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert_eq!(shown.workspace, workspace);
    assert!(
        matches!(
            folders(&ada_laptop.own, &me, &workspace).await,
            Err(ActionCallError::Refused { .. })
        ),
        "the folders are read in the person's own workspace, not in another"
    );
    let (_, phone) = enrol(&ada, "Ada's phone", DeviceCapabilities::member());
    assert!(
        matches!(
            folders(
                &ada_laptop.own,
                &Caller::authenticated(person, phone.device_public_key),
                &own_workspace
            )
            .await,
            Err(ActionCallError::Refused { .. })
        ),
        "another device, even the person's own, does not read this device's folders"
    );
    assert!(
        matches!(
            folders(
                &ada_laptop.own,
                &Caller::local_agent("helper", "ada"),
                &own_workspace
            )
            .await,
            Err(ActionCallError::Refused { .. })
        ),
        "an agent does not read them"
    );
    assert!(
        matches!(
            folders(
                &bob_laptop.own,
                &Caller::authenticated(person, device),
                &own_workspace
            )
            .await,
            Err(ActionCallError::Refused { .. })
        ),
        "another person's daemon does not answer for Ada"
    );

    // Bob is removed from the workspace while his mount runs: every access he holds to its
    // files is gone at once, and Ada's mount goes on.
    let adas = ada_mount
        .tree
        .namespace
        .lock()
        .unwrap()
        .resolve_path_ino(plan)
        .unwrap();
    hosted
        .change(
            &workspace,
            (&server_cert, fresh_id()),
            tilo_action_policy::Change::RemoveMember {
                person: hex::encode(bob_cert.user_public_key),
            },
        )
        .await
        .expect("the owner removes Bob");
    bob_mount
        .until(
            "Bob's mount refuses the workspace he was removed from",
            note,
            Access::Read,
            Err(libc::ENOENT),
        )
        .await;
    assert_eq!(bob_mount.open(note, Access::Write), Err(libc::ENOENT));
    assert_eq!(
        ada_mount.open(adas, Access::Read),
        Ok(()),
        "the workspace's other member keeps what he holds"
    );
    assert_eq!(ada_mount.open(adas, Access::Write), Ok(()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_member_removed_while_their_link_is_down_finds_no_workspace_when_it_returns() {
    let (ada, _) = tilo_user_identity::UserIdentity::generate("Ada", 1);
    let (bob, _) = tilo_user_identity::UserIdentity::generate("Bob", 1);
    let (server_key, server_cert) = enrol(&ada, "home-server", DeviceCapabilities::member());
    let (ada_key, ada_cert) = enrol(&ada, "Ada's laptop", DeviceCapabilities::primary());
    let (bob_key, bob_cert) = enrol(&bob, "Bob's laptop", DeviceCapabilities::primary());
    let state = tempfile::tempdir().unwrap();
    let server = start_kept_server(
        state.path().join("server"),
        &ada,
        server_key,
        server_cert.clone(),
    )
    .await;
    let hosted = server
        .workspaces()
        .expect("the server has workspaces")
        .clone();
    let workspace = hosted.create("Studio").await.unwrap().workspace;
    hosted
        .add_member(
            &workspace,
            &server_cert,
            tilo_workspace_service::workspaces::AddMemberRequest {
                request_id: fresh_id(),
                user_public_key: bob_cert.user_public_key,
                place: tilo_workspace_service::workspaces::MemberPlace::Role(Role::Editor),
                name: Some("Bob".into()),
            },
        )
        .await
        .expect("the owner adds Bob as an editor");
    for (cert, key) in [(&ada_cert, &ada_key), (&bob_cert, &bob_key)] {
        hosted
            .enter(&workspace, (cert, key))
            .await
            .expect("a member's device lists itself in the workspace");
    }
    let site = Site {
        server,
        cert: server_cert.clone(),
        workspace: workspace.clone(),
    };
    let ada_laptop = laptop(&state.path().join("ada"), (&ada_key, &ada_cert), &site).await;
    let _ada_mount = mount(&ada_laptop, &state.path().join("ada-mount"), &workspace).await;
    let bob_laptop = laptop(&state.path().join("bob"), (&bob_key, &bob_cert), &site).await;
    let bob_mount = mount(&bob_laptop, &state.path().join("bob-mount"), &workspace).await;

    // Bob holds the workspace and writes in it while he is here.
    let own = tilo_desktop_model::WorkspaceId::parse(&workspace).unwrap();
    let plan = "brief/plan.md";
    let note = bob_mount.file(plan);
    bob_mount
        .until(
            "Bob's mount lets the editor write while he is here",
            note,
            Access::Write,
            Ok(()),
        )
        .await;

    // He goes away: his daemon and its mount end while the workspace still has him.
    bob_laptop.own.shutdown().await;
    drop(bob_mount);
    drop(bob_laptop);

    // Removed while he is away: nothing of it reaches the copy his device kept.
    hosted
        .change(
            &workspace,
            (&server_cert, fresh_id()),
            tilo_action_policy::Change::RemoveMember {
                person: hex::encode(bob_cert.user_public_key),
            },
        )
        .await
        .expect("the owner removes Bob while he is away");

    // He comes back with the copy his device kept, which still has him as its editor, and the
    // device serving the workspace answers that he is no member of it: the copy is let go, and
    // with it the access a mount here would enforce.
    let bob_laptop = daemon(
        &state.path().join("bob"),
        (&bob_key, &bob_cert),
        &site,
        false,
    )
    .await;
    let kept = bob_laptop.own.copies();
    tilo_test_env::within("the copy Bob's device kept is let go", async {
        while kept.copy_now(own).is_some() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(
        released_under(&state.path().join("bob")),
        "the copy was held again and let go, not missing from the start"
    );
    let listed = kept
        .files_access(&hex::encode(bob_laptop.person), Some(bob_laptop.device))
        .await;
    assert!(
        listed.authority.capabilities.is_empty(),
        "nothing of the workspace reaches Bob's mounts: {:?}",
        listed.authority.capabilities
    );
    let back = mount(&bob_laptop, &state.path().join("bob-returned"), &workspace).await;
    let theirs = back.file(plan);
    assert_eq!(back.open(theirs, Access::Read), Err(libc::ENOENT));
    assert_eq!(back.open(theirs, Access::Write), Err(libc::ENOENT));
}

/// Whether a workspace kept under `dir` was let go: its service marks a released copy beside it.
fn released_under(dir: &Path) -> bool {
    std::fs::read_dir(dir).unwrap().any(|entry| {
        let path = entry.unwrap().path();
        if path.is_dir() {
            return released_under(&path);
        }
        path.extension()
            .is_some_and(|extension| extension == "released")
    })
}

/// A file whose bytes only a mount keeps reaches the workspace's server: the mount tells the
/// device's daemon it wrote them, and the daemon pushes them to the server, reading them from the
/// mount, whose files daemon answers over the trees' socket. The test runs on one thread, as a device's daemon does, so a read that
/// waited on that thread for the mount's answer would never hear it. The device's own read of
/// those bytes is answered too when it waits on the app runtime's one thread, which serves the
/// device's workspaces.
#[tokio::test(flavor = "current_thread")]
async fn a_file_only_a_mount_keeps_reaches_the_workspaces_server() {
    let (ada, _) = tilo_user_identity::UserIdentity::generate("Ada", 1);
    let (ada_key, ada_cert) = enrol(&ada, "Ada's laptop", DeviceCapabilities::primary());
    let state = tempfile::tempdir().unwrap();
    let (site, _hosted) = Site::start(state.path(), &ada, (&ada_key, &ada_cert)).await;
    let workspace = site.workspace.clone();
    let laptop = laptop(&state.path().join("ada"), (&ada_key, &ada_cert), &site).await;
    let mount = mount(&laptop, &state.path().join("ada-mount"), &workspace).await;

    let bytes: Vec<u8> = b"the plan, kept on Ada's laptop alone. "
        .iter()
        .copied()
        .cycle()
        .take(300_000)
        .collect();
    let hash = mount.write("plan.md", &bytes, state.path()).await;
    let address = hash.to_hex().clone();

    let kept = site
        .server
        .content()
        .get(&workspace)
        .expect("the server keeps the workspace's content");
    tilo_test_env::within("the server keeps the file's bytes", async {
        while !kept.has(&address) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;

    // What the mount keeps under the file's address, as large files are kept: the list of the
    // file's pieces.
    let (daemons, named, asked) = (
        Arc::clone(&laptop.daemons),
        workspace.clone(),
        address.clone(),
    );
    let read = tilo_rt::app().spawn(async move { daemons.read(&named, &asked) });
    let lent = tilo_test_env::within("the device reads the file on its app runtime", read)
        .await
        .expect("the read ran to its end")
        .expect("the mount's daemon lends what it keeps");
    assert_eq!(blake3::hash(&lent).to_hex().as_str(), address);
}

/// The daemon's folder for `workspace`, as `caller` reads it in their own workspace.
async fn shown_folder(
    own: &ServiceWorkspaces,
    caller: &Caller,
    own_workspace: &str,
    workspace: &str,
) -> Option<tilo_workspace_service::files::Folder> {
    folders(own, caller, own_workspace)
        .await
        .expect("the person reads their device's folders")
        .folders
        .into_iter()
        .find(|folder| folder.workspace == workspace)
}

/// A folder whose mount lost its connection without saying goodbye stays in what this device
/// shows, marked as waiting for the files service, and the mark clears when a mount links
/// again; a mount that says goodbye leaves nothing of the folder.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_folder_waits_for_the_files_service_until_a_mount_links_or_says_goodbye() {
    let (ada, _) = tilo_user_identity::UserIdentity::generate("Ada", 1);
    let (ada_key, ada_cert) = enrol(&ada, "Ada's laptop", DeviceCapabilities::primary());
    let state = tempfile::tempdir().unwrap();
    let (site, _hosted) = Site::start(state.path(), &ada, (&ada_key, &ada_cert)).await;
    let workspace = site.workspace.clone();
    let laptop = laptop(&state.path().join("ada"), (&ada_key, &ada_cert), &site).await;
    let first = mount(&laptop, &state.path().join("first"), &workspace).await;
    let (person, device) = (laptop.person, laptop.device);
    let own_workspace = tilo_server_protocol::servers::person_workspace_id(&person);
    let me = Caller::authenticated(person, device);

    // The folder is shown while a mount holds it.
    tilo_test_env::within("the mount's folder is shown", async {
        while shown_folder(&laptop.own, &me, &own_workspace, &workspace)
            .await
            .is_none_or(|folder| folder.waiting)
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;

    // The connection ends without a goodbye, as a mount or daemon that went away does: the
    // folder stays, waiting for the files service to reach it again.
    drop(first);
    tilo_test_env::within("the folder waits for the files service", async {
        while !shown_folder(&laptop.own, &me, &own_workspace, &workspace)
            .await
            .is_some_and(|folder| folder.waiting)
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;

    // A mount links again: the wait is over.
    let mount = mount(&laptop, &state.path().join("second"), &workspace).await;
    tilo_test_env::within("the folder links again", async {
        while shown_folder(&laptop.own, &me, &own_workspace, &workspace)
            .await
            .is_none_or(|folder| folder.waiting)
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;

    // A mount that says goodbye is done with the workspace: nothing of the folder stays shown.
    mount.goodbye().await;
    drop(mount);
    tilo_test_env::within("a folder whose mount said goodbye is gone", async {
        while shown_folder(&laptop.own, &me, &own_workspace, &workspace)
            .await
            .is_some()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
}

/// The guest's ordinary files daemon has a cache and no capability file. Its tree socket
/// supplies the authority as well as the tree. Drive the same requests as a mounted save.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_session_without_a_capability_file_enforces_the_guests_access() {
    use std::os::unix::fs::MetadataExt as _;

    use tilo_fs::fs::layout::{Layout, SERVED_INO};
    use tilo_fs::tree_sync::remote;
    use tilo_workspace_service::workspaces::{AddMemberRequest, MemberPlace};

    let (owner, _) = tilo_user_identity::UserIdentity::generate("Owner", 1);
    let (key, cert) = enrol(&owner, "First", DeviceCapabilities::primary());
    let state = tempfile::tempdir().unwrap();
    let (site, hosted) = Site::start(state.path(), &owner, (&key, &cert)).await;
    let workspace = &site.workspace;
    let plan = PathBuf::from(tree_of(workspace)).join("plan.md");
    let bytes = b"Launch on Friday.\n";
    let account = state.path().metadata().unwrap();
    let caller = || tilo_fs::fs::Asker::new(std::process::id(), account.uid(), account.gid());
    let mut guests = Vec::new();
    for (name, role) in [("Writer", Role::Editor), ("Reader", Role::Viewer)] {
        let (guest, _) = tilo_user_identity::UserIdentity::generate(name, 1);
        let (key, cert) = enrol(&guest, name, DeviceCapabilities::primary());
        hosted
            .add_member(
                workspace,
                &site.cert,
                AddMemberRequest {
                    request_id: fresh_id(),
                    user_public_key: cert.user_public_key,
                    place: MemberPlace::Role(role),
                    name: Some(name.into()),
                },
            )
            .await
            .unwrap();
        hosted.enter(workspace, (&cert, &key)).await.unwrap();
        let summary = hosted.summary(workspace).await.unwrap();
        let signed = summary
            .members
            .iter()
            .find(|member| !member.removed && member.root() == Some(cert.user_public_key));
        assert_eq!(signed.and_then(|member| member.role), Some(role));
        let dir = state.path().join(name);
        let device = laptop(&dir, (&key, &cert), &site).await;
        let records = Arc::new(crate::device::records::DeviceRecords::at(
            &dir.join("own"),
            device.device,
        ));
        records
            .set(
                tilo_session_client::device_records::SHOWN,
                serde_json::json!({ "active": workspace }),
            )
            .unwrap();
        device.own.hold_device_records(records);
        let store = Arc::new(tilo_fs::ContentStore::memory());
        let service = remote::link(
            device.socket.clone(),
            (device.device, device.person),
            Arc::clone(&store),
        );
        let (handle, who) =
            remote::mount_acl(Some(&service), None).expect("a session always binds an ACL");
        assert_eq!(who, device.person);
        assert!(!handle.permits(&who, &format!("/{}", plan.display()), Access::Write));
        let mut shown = service.shown();
        let told = tilo_test_env::within("the guest's session names the workspace", async {
            shown
                .wait_for(Option::is_some)
                .await
                .unwrap()
                .clone()
                .unwrap()
        })
        .await;
        assert_eq!(&told, workspace);
        let layout = Layout::default();
        layout.serve(&told).unwrap();
        let tree = service
            .attach(told, dir.join("tree"), None, None, dir.join("folder"))
            .await
            .unwrap();
        let hydrator = tilo_fs::Hydrator::new(store).with_source(service.source());
        let fs = tilo_fs::QuickFS::over(Arc::clone(&tree.namespace), Arc::new(hydrator))
            .with_layout(layout)
            .with_acl(handle, who)
            .with_actor(fs_protocol::FileActor {
                person: collab_types::Ed25519PublicKey(device.person),
                device: collab_types::Ed25519PublicKey(device.device),
            })
            .with_writers(Arc::new(tilo_fs::writer::WriterResolver::default()))
            .with_owner(Some((account.uid(), account.gid())))
            .with_hosted_apps(None, &service.policy())
            .with_written_content(service.written());
        let mut access = service.access();
        tilo_test_env::within("the session grants this guest a view of the tree", async {
            access
                .wait_for(|list| {
                    list.is_some() && fs.check_access(tilo_fs::ROOT_INO, Access::Read).is_ok()
                })
                .await
                .unwrap();
        })
        .await;
        tilo_test_env::within("the mount receives its own workspace's app policy", async {
            while service.policy().of(Some(workspace)).is_none() {
                tokio::task::yield_now().await;
            }
        })
        .await;
        let trees = tilo_fs::fs::layout::TREES_INO;
        let (root, _) = fs
            .lookup_request(caller(), trees, workspace.as_bytes())
            .unwrap();
        assert_eq!(root.ino.0, SERVED_INO);
        if role == Role::Editor {
            std::thread::scope(|scope| {
                scope
                    .spawn(|| {
                        let (file, handle) = fs
                            .create_request(caller(), SERVED_INO, b"plan.md", 0o644, libc::O_WRONLY)
                            .unwrap();
                        assert_eq!(
                            fs.write_request(file.ino.0, handle, 0, bytes).unwrap() as usize,
                            bytes.len()
                        );
                        fs.flush_request(caller(), file.ino.0).unwrap();
                        fs.release_request(file.ino.0, handle).unwrap();
                        assert_eq!(fs.read_path(&plan).unwrap(), bytes);
                    })
                    .join()
                    .unwrap();
            });
        } else {
            let ino =
                tilo_test_env::within("the viewer receives the editor's committed file", async {
                    loop {
                        let mut changed = {
                            let mut ns = tree.namespace.lock().unwrap();
                            if let Some(ino) = ns.resolve_path_ino("plan.md")
                                && ns.hash_for(ino).is_some()
                            {
                                break ino;
                            }
                            ns.subscribe_changes()
                        };
                        changed.changed().await.unwrap();
                    }
                })
                .await;
            let read = || {
                std::thread::scope(|scope| {
                    scope.spawn(|| fs.read_path(&plan)).join().unwrap().unwrap()
                })
            };
            let (found, _) = fs.lookup_request(caller(), SERVED_INO, b"plan.md").unwrap();
            assert_eq!(found.ino.0, ino);
            let opened = fs.open_request(caller(), ino, libc::O_RDONLY).unwrap();
            assert_eq!(read(), bytes);
            fs.release_request(ino, opened).unwrap();
            assert_eq!(
                fs.create_request(caller(), SERVED_INO, b"new.md", 0o644, libc::O_WRONLY)
                    .unwrap_err(),
                libc::EROFS
            );
            assert_eq!(
                fs.open_request(caller(), ino, libc::O_WRONLY),
                Err(libc::EROFS)
            );
            assert_eq!(fs.check_access(ino, Access::Write), Err(libc::EROFS));
            assert_eq!(fs.write_request(ino, 0, 0, b"changed"), Err(libc::EROFS));
            assert_eq!(
                fs.mkdir_request(caller(), SERVED_INO, b"drafts", 0o755)
                    .unwrap_err(),
                libc::EROFS
            );
            assert_eq!(
                fs.rename_request(
                    caller(),
                    (SERVED_INO, b"plan.md"),
                    (SERVED_INO, b"old.md"),
                    false
                ),
                Err(libc::EROFS)
            );
            assert!(
                tree.namespace
                    .lock()
                    .unwrap()
                    .resolve_path_ino("new.md")
                    .is_none()
            );
            assert_eq!(read(), bytes);
        }
        guests.push((device, service, tree, fs));
    }
    for (_device, service, _tree, fs) in guests {
        service.goodbye().await;
        assert_eq!(
            fs.check_access(tilo_fs::ROOT_INO, Access::Read),
            Err(libc::ENOENT)
        );
        assert_eq!(
            fs.mkdir_request(caller(), SERVED_INO, b"lost", 0o755)
                .unwrap_err(),
            libc::ENOENT
        );
    }
}

/// A mount reaching the daemon is told the workspace this device's session shows, once the
/// device holds it: the folder a mount serves is the session's, and it opens that tree.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_linked_mount_is_told_the_workspace_the_session_shows() {
    let (ada, _) = tilo_user_identity::UserIdentity::generate("Ada", 1);
    let (ada_key, ada_cert) = enrol(&ada, "Ada's laptop", DeviceCapabilities::primary());
    let state = tempfile::tempdir().unwrap();
    let (site, _hosted) = Site::start(state.path(), &ada, (&ada_key, &ada_cert)).await;
    let workspace = site.workspace.clone();
    let laptop = laptop(&state.path().join("ada"), (&ada_key, &ada_cert), &site).await;
    // The device's records, where its session keeps what it shows: what the daemon reads to name
    // the workspace a mount serves.
    let place = state.path().join("ada").join("own");
    let records = Arc::new(crate::device::records::DeviceRecords::at(
        &place,
        laptop.device,
    ));
    records
        .set(
            tilo_session_client::device_records::SHOWN,
            serde_json::json!({ "active": workspace.clone() }),
        )
        .expect("the session's shown workspace is kept");
    laptop.own.hold_device_records(records);
    // The mount dials as the files daemon does, with no workspace of its own yet.
    let content = Arc::new(
        tilo_fs::ContentStore::open(state.path().join("mount-content"))
            .await
            .unwrap(),
    );
    let service = tilo_fs::tree_sync::remote::link(
        laptop.socket.clone(),
        (laptop.device, laptop.person),
        content,
    );
    let mut shown = service.shown();
    let told = tilo_test_env::within("the mount is told the workspace the session shows", async {
        loop {
            let now = shown.borrow_and_update().clone();
            if let Some(shown) = now {
                return shown;
            }
            shown.changed().await.expect("the daemon keeps the link");
        }
    })
    .await;
    assert_eq!(told, workspace);
    // The mount opens that tree: the folder it serves is the session's.
    let tree = service
        .attach(
            told,
            state.path().join("tree"),
            None,
            None,
            state.path().join("mount"),
        )
        .await
        .expect("the mount's tree opens");
    drop(tree);
}

/// A file written through a device's mount at `.workspaces/<id>/walk.md` is the tree's
/// `walk.md`, at the root of the workspace's files: the folder reading Files follows for the
/// workspace's own folder lists it, as a person opening Files sees it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_a_mount_writes_is_in_the_workspace_folder_reading() {
    let (ada, _) = tilo_user_identity::UserIdentity::generate("Ada", 1);
    let (ada_key, ada_cert) = enrol(&ada, "Ada's laptop", DeviceCapabilities::primary());
    let state = tempfile::tempdir().unwrap();
    let (site, _hosted) = Site::start(state.path(), &ada, (&ada_key, &ada_cert)).await;
    let workspace = site.workspace.clone();
    let laptop = laptop(&state.path().join("ada"), (&ada_key, &ada_cert), &site).await;
    let mount = mount(&laptop, &state.path().join("ada-mount"), &workspace).await;
    // Ada's role reaches the mount: the workspace's folder is hers to write.
    let shown_at = format!("{}/walk.md", tree_of(&workspace));
    tilo_test_env::within("the mount takes Ada's write", async {
        loop {
            let snapshot = state.path().join("walk.md");
            std::fs::write(&snapshot, b"# walk").unwrap();
            let (fs, rel) = (Arc::clone(&mount.fs), PathBuf::from(&shown_at));
            let written =
                tokio::task::spawn_blocking(move || fs.write_path(&rel, &snapshot, 1_000))
                    .await
                    .unwrap();
            if written.is_ok() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    // Only live assignments in the workspace that opened this connection
    // can identify a writer, even for the same app on the same device.
    assert_eq!(
        mount.service.hosted_app(601).await.as_deref(),
        Some("so.tilo.contacts")
    );
    assert_eq!(mount.service.hosted_app(602).await, None);
    assert_eq!(mount.service.hosted_app(603).await, None);
    assert!(
        mount.holds("walk.md"),
        "the tree holds the file at its root"
    );
    assert!(
        !mount.holds(tilo_paths::WORKSPACE_TREES_DIR),
        "the tree holds no device folder"
    );
    // The reading Files follows for the workspace's own folder, as a person at their window
    // reads it.
    let folders: Arc<dyn super::local_files::Folders> = laptop.own.clone();
    let readings = super::files_readings::published(&folders);
    let caller = tilo_app_host::services::Caller {
        app_id: "so.tilo.file-explorer".to_owned(),
        workspace: workspace.clone(),
        opened_for: Some(
            tilo_actions::remote::Caller::local_person(hex::encode(laptop.person))
                .in_workspace(&workspace),
        ),
    };
    let listed =
        tilo_test_env::within("the folder reading shows the file the mount wrote", async {
            loop {
                let reading = readings
                    .snapshot(&caller, "files/folder~")
                    .await
                    .expect("the reading answers");
                if let Ok((_, Some(bytes))) = reading {
                    let value: serde_json::Value =
                        serde_json::from_slice(&bytes).expect("the reading is JSON");
                    let names: Vec<String> = value
                        .get("entries")
                        .and_then(serde_json::Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|entry| entry.get("path").and_then(|path| path.as_str()))
                        .map(str::to_owned)
                        .collect();
                    if names.iter().any(|path| path.ends_with("walk.md")) {
                        return names;
                    }
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
    assert!(
        listed
            .iter()
            .all(|path| !path.contains(tilo_paths::WORKSPACE_TREES_DIR)),
        "the workspace's own folder lists its files, not the device's: {listed:?}"
    );
    drop(mount);
}

/// A member whose role is over the whole workspace, kept out of one folder by a Deny on that
/// folder's item, reads neither the folder in the Files reading nor its files through the mount,
/// while the rest of the workspace still reads.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_item_deny_keeps_a_role_member_out_of_that_folder() {
    let (ada, _) = tilo_user_identity::UserIdentity::generate("Ada", 1);
    let (bob, _) = tilo_user_identity::UserIdentity::generate("Bob", 1);
    let (server_key, server_cert) = enrol(&ada, "home-server", DeviceCapabilities::member());
    let (ada_key, ada_cert) = enrol(&ada, "Ada's laptop", DeviceCapabilities::primary());
    let (bob_key, bob_cert) = enrol(&bob, "Bob's laptop", DeviceCapabilities::primary());
    let state = tempfile::tempdir().unwrap();
    let server = start_kept_server(
        state.path().join("server"),
        &ada,
        server_key,
        server_cert.clone(),
    )
    .await;
    let hosted = server
        .workspaces()
        .expect("the server has workspaces")
        .clone();
    let workspace = hosted.create("Studio").await.unwrap().workspace;
    hosted
        .add_member(
            &workspace,
            &server_cert,
            tilo_workspace_service::workspaces::AddMemberRequest {
                request_id: fresh_id(),
                user_public_key: bob_cert.user_public_key,
                place: tilo_workspace_service::workspaces::MemberPlace::Role(Role::Viewer),
                name: Some("Bob".into()),
            },
        )
        .await
        .expect("the owner adds Bob as a viewer");
    for (cert, key) in [(&ada_cert, &ada_key), (&bob_cert, &bob_key)] {
        hosted
            .enter(&workspace, (cert, key))
            .await
            .expect("a member's device enters the workspace");
    }
    let site = Site {
        server,
        cert: server_cert.clone(),
        workspace: workspace.clone(),
    };
    let ada_laptop = laptop(&state.path().join("ada"), (&ada_key, &ada_cert), &site).await;
    let bob_laptop = laptop(&state.path().join("bob"), (&bob_key, &bob_cert), &site).await;
    let ada_mount = mount(&ada_laptop, &state.path().join("ada-mount"), &workspace).await;
    let bob_mount = mount(&bob_laptop, &state.path().join("bob-mount"), &workspace).await;

    let (secret, open) = ("secret/plan.md", "open/notes.md");
    ada_mount.file(secret);
    ada_mount.file(open);
    let secret_ino = bob_mount
        .until_held("Bob's mount holds Ada's secret file", secret)
        .await;
    let open_ino = bob_mount
        .until_held("Bob's mount holds Ada's open file", open)
        .await;
    let folder_node = {
        let mut namespace = bob_mount.tree.namespace.lock().unwrap();
        let folder = namespace.resolve_path_ino("secret").unwrap();
        namespace.id_for_ino(folder).unwrap().to_owned()
    };
    bob_mount
        .until(
            "the viewer reads the file before the Deny",
            secret_ino,
            Access::Read,
            Ok(()),
        )
        .await;

    // The owner keeps Bob out of the one folder: a Deny of everything on its item, as the
    // workspace's own grant.
    let bob_hex = hex::encode(bob_cert.user_public_key);
    let deny = tilo_action_policy::Grant::new(
        "deny-secret",
        tilo_action_policy::Grantee::person(bob_hex.clone()),
        fs_protocol::file_action::node_scope(&workspace, &folder_node),
        tilo_action_types::KindSet::ALL,
        tilo_action_policy::Answer::Deny,
        tilo_action_policy::Grantee::person(hex::encode(ada_cert.user_public_key)),
    );
    hosted
        .change(
            &workspace,
            (&server_cert, fresh_id()),
            tilo_action_policy::Change::Grant(deny),
        )
        .await
        .expect("the owner keeps Bob out of the folder");
    bob_mount
        .until(
            "Bob's mount finds no file in the denied folder",
            secret_ino,
            Access::Read,
            Err(libc::ENOENT),
        )
        .await;
    assert_eq!(
        bob_mount.open(open_ino, Access::Read),
        Ok(()),
        "the rest of the workspace still reads"
    );

    // The reading Files follows, as Bob reads it at his window.
    let folders: Arc<dyn super::local_files::Folders> = bob_laptop.own.clone();
    let readings = super::files_readings::published(&folders);
    let caller = tilo_app_host::services::Caller {
        app_id: "so.tilo.file-explorer".to_owned(),
        workspace: workspace.clone(),
        opened_for: Some(Caller::local_person(bob_hex.clone()).in_workspace(&workspace)),
    };
    let read = |resource: &'static str| {
        let (readings, caller) = (Arc::clone(&readings), caller.clone());
        async move {
            match readings.snapshot(&caller, resource).await {
                Ok(Ok((_, Some(bytes)))) => {
                    Some(serde_json::from_slice::<serde_json::Value>(&bytes).unwrap())
                }
                _ => None,
            }
        }
    };
    let names = |value: &serde_json::Value| -> Vec<String> {
        value["entries"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|entry| entry["path"].as_str())
            .map(str::to_owned)
            .collect()
    };
    let root = read("files/folder~")
        .await
        .expect("Bob reads the workspace's folder");
    assert_eq!(
        names(&root),
        ["open"],
        "the denied folder is not listed: {root}"
    );
    let mut nowhere = read("files/folder~nowhere")
        .await
        .expect("a missing folder answers");
    nowhere["folder"] = "secret".into();
    nowhere["error"] = serde_json::Value::String(
        nowhere["error"]
            .as_str()
            .unwrap()
            .replace("nowhere", "secret"),
    );
    assert_eq!(
        read("files/folder~secret").await,
        Some(nowhere),
        "the denied folder reads as one that is not there"
    );
    // However its path is spelled, the denied folder reads as a missing one spelled alike.
    for (denied, missing) in [
        ("files/folder~/secret", "files/folder~/nowhere"),
        ("files/folder~secret/", "files/folder~nowhere/"),
        ("files/folder~secret//", "files/folder~nowhere//"),
        ("files/folder~secret/inner", "files/folder~nowhere/inner"),
    ] {
        let absent = read(missing).await.expect("a missing folder answers");
        let absent = serde_json::to_string(&absent)
            .unwrap()
            .replace("nowhere", "secret");
        let refused = read(denied).await.expect("a denied folder answers");
        assert_eq!(
            serde_json::to_string(&refused).unwrap(),
            absent,
            "{denied} reads unlike {missing}"
        );
    }
}

/// A folder a Deny keeps from a member stays kept from them by the mount under its new name when
/// the owner renames it, and again when the owner moves it into a folder the member reads: the
/// Deny is on the folder's item, and the mount's list places it by the path the tree gives it now.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_denied_folder_renamed_or_moved_stays_kept_from_the_member() {
    let (ada, _) = tilo_user_identity::UserIdentity::generate("Ada", 1);
    let (bob, _) = tilo_user_identity::UserIdentity::generate("Bob", 1);
    let (server_key, server_cert) = enrol(&ada, "home-server", DeviceCapabilities::member());
    let (ada_key, ada_cert) = enrol(&ada, "Ada's laptop", DeviceCapabilities::primary());
    let (bob_key, bob_cert) = enrol(&bob, "Bob's laptop", DeviceCapabilities::primary());
    let state = tempfile::tempdir().unwrap();
    let server = start_kept_server(
        state.path().join("server"),
        &ada,
        server_key,
        server_cert.clone(),
    )
    .await;
    let hosted = server
        .workspaces()
        .expect("the server has workspaces")
        .clone();
    let workspace = hosted.create("Studio").await.unwrap().workspace;
    hosted
        .add_member(
            &workspace,
            &server_cert,
            tilo_workspace_service::workspaces::AddMemberRequest {
                request_id: fresh_id(),
                user_public_key: bob_cert.user_public_key,
                place: tilo_workspace_service::workspaces::MemberPlace::Role(Role::Editor),
                name: Some("Bob".into()),
            },
        )
        .await
        .expect("the owner adds Bob as an editor");
    for (cert, key) in [(&ada_cert, &ada_key), (&bob_cert, &bob_key)] {
        hosted
            .enter(&workspace, (cert, key))
            .await
            .expect("a member's device enters the workspace");
    }
    let site = Site {
        server,
        cert: server_cert.clone(),
        workspace: workspace.clone(),
    };
    let ada_laptop = laptop(&state.path().join("ada"), (&ada_key, &ada_cert), &site).await;
    let bob_laptop = laptop(&state.path().join("bob"), (&bob_key, &bob_cert), &site).await;
    let ada_mount = mount(&ada_laptop, &state.path().join("ada-mount"), &workspace).await;
    let bob_mount = mount(&bob_laptop, &state.path().join("bob-mount"), &workspace).await;

    let (secret, open) = ("secret/plan.md", "open/notes.md");
    ada_mount.file(secret);
    ada_mount.file(open);
    bob_mount
        .until_held("Bob's mount holds Ada's secret file", secret)
        .await;
    bob_mount
        .until_held("Bob's mount holds Ada's open file", open)
        .await;
    let folder_node = {
        let mut namespace = bob_mount.tree.namespace.lock().unwrap();
        let folder = namespace.resolve_path_ino("secret").unwrap();
        namespace.id_for_ino(folder).unwrap().to_owned()
    };

    // What the list Bob's daemon tells his mount lets him do at the tree's `path`, as every open
    // of the mount decides it.
    let root = tilo_paths::workspace_tree(
        Path::new(tilo_workspace_service::files::access::WORKSPACE_FILES),
        &workspace,
    )
    .expect("the workspace's place in the mount");
    let bob_hex = hex::encode(bob_cert.user_public_key);
    let bob_may = |list: &str, path: &str, access| {
        let list: tilo_capabilities::FsAuthority = serde_json::from_str(list).unwrap();
        tilo_capabilities::decide_capability(
            &tilo_member_types::Acting::person(bob_hex.clone()),
            &tilo_capabilities::ResourceRef::FsPath(root.join(path).to_string_lossy().into()),
            access,
            &list.capabilities,
            None,
        ) == tilo_capabilities::CapDecision::Allow
    };
    let kept = |list: &str, path: &str| {
        !bob_may(list, path, tilo_capabilities::Access::Read)
            && !bob_may(list, path, tilo_capabilities::Access::Write)
    };
    let mut told = bob_mount.service.access();
    let mut told_until = async |what: &str, holds: &dyn Fn(&str) -> bool| {
        tilo_test_env::within(what, async {
            loop {
                if let Some(list) = told.borrow_and_update().clone()
                    && holds(&list)
                {
                    return list;
                }
                told.changed()
                    .await
                    .expect("the daemon keeps telling the mount");
            }
        })
        .await
    };
    told_until("Bob's mount is told he writes the secret folder", &|list| {
        bob_may(list, secret, tilo_capabilities::Access::Write)
    })
    .await;

    let deny = tilo_action_policy::Grant::new(
        "deny-secret",
        tilo_action_policy::Grantee::person(bob_hex.clone()),
        fs_protocol::file_action::node_scope(&workspace, &folder_node),
        tilo_action_types::KindSet::ALL,
        tilo_action_policy::Answer::Deny,
        tilo_action_policy::Grantee::person(hex::encode(ada_cert.user_public_key)),
    );
    hosted
        .change(
            &workspace,
            (&server_cert, fresh_id()),
            tilo_action_policy::Change::Grant(deny),
        )
        .await
        .expect("the owner keeps Bob out of the folder");
    told_until(
        "Bob's mount is told the secret folder is kept from him",
        &|list| kept(list, secret),
    )
    .await;

    // Ada renames the folder: Bob's list keeps it from him under its new name.
    {
        let mut namespace = ada_mount.tree.namespace.lock().unwrap();
        assert!(namespace.rename(
            tilo_fs::ROOT_INO,
            "secret",
            tilo_fs::ROOT_INO,
            "hidden",
            2_000
        ));
    }
    let renamed = "hidden/plan.md";
    bob_mount
        .until_held("Bob's mount holds the renamed folder", renamed)
        .await;
    told_until(
        "Bob's mount is told the renamed folder is kept from him",
        &|list| kept(list, renamed),
    )
    .await;

    // Ada moves it into the folder Bob reads and writes: it stays kept from him there.
    {
        let mut namespace = ada_mount.tree.namespace.lock().unwrap();
        let open_folder = namespace.resolve_path_ino("open").unwrap();
        assert!(namespace.rename(tilo_fs::ROOT_INO, "hidden", open_folder, "hidden", 3_000));
    }
    let moved = "open/hidden/plan.md";
    bob_mount
        .until_held("Bob's mount holds the moved folder", moved)
        .await;
    let list = told_until(
        "Bob's mount is told the moved folder is kept from him",
        &|list| kept(list, moved),
    )
    .await;
    assert!(
        bob_may(&list, open, tilo_capabilities::Access::Write),
        "the rest of the workspace is still Bob's to write"
    );
}

/// What the workspace's folder answers `caller`'s `action` with `arguments`, as the dispatch
/// calls it on this device: its value, or the refusal in the words the caller reads.
async fn folder_call(
    files: &super::local_files::LocalFiles,
    caller: &Caller,
    (action, arguments): (&str, serde_json::Value),
) -> Result<serde_json::Value, String> {
    use tilo_actions::remote::{ActionProvider as _, ReceiptStatus};
    let (files, caller) = (files.clone(), caller.clone());
    let request = tilo_action_services::device_files::request(
        action,
        arguments.as_object().cloned().unwrap_or_default(),
        None,
    );
    tokio::task::spawn_blocking(move || {
        let receipt = files
            .invoke(&caller, request)
            .wait_timeout(Duration::from_secs(30))
            .ok()
            .flatten()
            .expect("the device answers the call");
        match receipt {
            Err(ActionCallError::Refused { reason }) => Err(reason),
            Err(other) => Err(other.to_string()),
            Ok(receipt) => match receipt.status {
                ReceiptStatus::Completed { output } => Ok(output.value.unwrap_or_default()),
                ReceiptStatus::Failed { error } => Err(error.message),
                ReceiptStatus::Rejected { error } => Err(error.to_string()),
                other => panic!("the call answered {other:?}"),
            },
        }
    })
    .await
    .unwrap()
}

/// Bob, an editor of Ada's workspace, and his laptop, which keeps the workspace's tree and its
/// content with no mount: what an agent of his calls the workspace folder's actions on.
struct EditorLaptop {
    ada: SigningKey,
    server: crate::device::keep::server::KeptServer,
    server_cert: DeviceCert,
    workspace: String,
    bob_hex: String,
    own: Arc<ServiceWorkspaces>,
    _entered: tilo_session_client::device::Device,
    folders: Arc<dyn super::local_files::Folders>,
    files: super::local_files::LocalFiles,
    as_bob: Caller,
}

impl EditorLaptop {
    /// Ada's server under `dir`, keeping `"Studio"` with Bob as an editor, and Bob's laptop
    /// keeping it.
    async fn start(dir: &Path) -> Self {
        let (ada, _) = tilo_user_identity::UserIdentity::generate("Ada", 1);
        let (bob, _) = tilo_user_identity::UserIdentity::generate("Bob", 1);
        let (server_key, server_cert) = enrol(&ada, "home-server", DeviceCapabilities::member());
        let (bob_key, bob_cert) = enrol(&bob, "Bob's laptop", DeviceCapabilities::primary());
        let server =
            start_kept_server(dir.join("server"), &ada, server_key, server_cert.clone()).await;
        let hosted = server
            .workspaces()
            .expect("the server has workspaces")
            .clone();
        let workspace = hosted.create("Studio").await.unwrap().workspace;
        hosted
            .add_member(
                &workspace,
                &server_cert,
                tilo_workspace_service::workspaces::AddMemberRequest {
                    request_id: fresh_id(),
                    user_public_key: bob_cert.user_public_key,
                    place: tilo_workspace_service::workspaces::MemberPlace::Role(Role::Editor),
                    name: Some("Bob".into()),
                },
            )
            .await
            .expect("the owner adds Bob as an editor");
        hosted
            .enter(&workspace, (&bob_cert, &bob_key))
            .await
            .expect("Bob's laptop enters the workspace");
        let login = login_to_as(&server, &workspace, "tilo", (&bob_cert, &server_cert));
        let own = ServiceWorkspaces::open_for_test(
            &dir.join("bob"),
            &bob_key,
            &bob_cert,
            &tilo_api::daemon::enter::server_of(&login).await.unwrap(),
        )
        .await
        .expect("Bob's laptop opens");
        let entered = tilo_test_env::within(
            "the login enters its workspace",
            tilo_api::daemon::enter::connect(&bob_key, &login, Some(own.lent())),
        )
        .await
        .expect("the login enters");
        tilo_test_env::within("Bob's laptop keeps the workspace", own.hold(&entered)).await;
        super::content::record_content_on(
            &own,
            Arc::new(tilo_workspace_service::content::fixtures::Shelf::default()),
        );
        let folders: Arc<dyn super::local_files::Folders> = own.clone();
        let files = super::local_files::LocalFiles::new(Arc::clone(&folders));
        let bob_hex = hex::encode(bob_cert.user_public_key);
        let as_bob = Caller::local_person(bob_hex.clone()).in_workspace(&workspace);
        Self {
            ada,
            server,
            server_cert,
            workspace,
            bob_hex,
            own,
            _entered: entered,
            folders,
            files,
            as_bob,
        }
    }

    /// What the folder's `action` with `arguments` answers Bob.
    async fn bob_calls(
        &self,
        call: (&str, serde_json::Value),
    ) -> Result<serde_json::Value, String> {
        folder_call(&self.files, &self.as_bob, call).await
    }

    /// The tree Bob's laptop keeps, written as itself rather than for a caller.
    fn puts(
        &self,
    ) -> (
        Arc<dyn tilo_app_host::services::FilesTreePuts>,
        tilo_server_protocol::WorkspaceId,
    ) {
        let puts = self.folders.puts().expect("the laptop keeps the tree");
        (
            puts,
            tilo_server_protocol::WorkspaceId::parse(&self.workspace).unwrap(),
        )
    }

    /// Every path the tree holds below `folder`.
    fn paths_below(&self, folder: &str) -> Vec<String> {
        let (puts, id) = self.puts();
        let mut paths: Vec<String> = (puts.entries(id, folder, true).unwrap().into_iter())
            .map(|entry| entry.path)
            .collect();
        paths.sort();
        paths
    }

    /// The owner's Deny named `name` on Bob of `kinds` on the item at `path`, once Bob's laptop
    /// holds it.
    async fn deny(&self, name: &str, path: &str, kinds: tilo_action_types::KindSet) {
        let (folder, entry) = path.rsplit_once('/').unwrap_or(("", path));
        let (puts, id) = self.puts();
        let node = (puts.entries(id, folder, false).unwrap().into_iter())
            .find(|held| held.path == path)
            .unwrap_or_else(|| panic!("{entry} is in the tree"))
            .id;
        let deny = tilo_action_policy::Grant::new(
            name,
            tilo_action_policy::Grantee::person(self.bob_hex.clone()),
            fs_protocol::file_action::node_scope(&self.workspace, &node),
            kinds,
            tilo_action_policy::Answer::Deny,
            tilo_action_policy::Grantee::person(hex::encode(self.ada.verifying_key().to_bytes())),
        );
        let mut told = self.own.copies().governance_changes();
        let hosted = self.server.workspaces().expect("the server has workspaces");
        hosted
            .change(
                &self.workspace,
                (&self.server_cert, fresh_id()),
                tilo_action_policy::Change::Grant(deny),
            )
            .await
            .expect("the owner denies Bob the item");
        tilo_test_env::within("Bob's laptop holds the Deny", async {
            while !self.folders.workspace(&self.workspace).is_some_and(|held| {
                (held.policy.grants.iter()).any(|grant| grant.id.as_str() == name)
            }) {
                told.recv().await.unwrap();
            }
        })
        .await;
    }
}

/// Files' `write-file` of `text` as `name` in `folder`.
fn write_call(folder: &str, name: &str, text: &str) -> (&'static str, serde_json::Value) {
    (
        fs_protocol::tree::WRITE_FILE,
        serde_json::json!({"folder": folder, "name": name, "text": text}),
    )
}

/// An editor kept from writing one folder by a Deny on its item changes nothing in it through
/// the workspace's folder actions, as an agent of theirs would call them: no file written or
/// put into it, no folder made in it, nothing moved into it or renamed in it. They are told so
/// in words, and beside the folder they still write.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_folder_a_deny_keeps_from_writing_takes_nothing_from_the_folder_actions() {
    let state = tempfile::tempdir().unwrap();
    let laptop = Box::pin(EditorLaptop::start(state.path())).await;
    let write = write_call;
    for (folder, name) in [("secret", "plan.md"), ("open", "notes.md")] {
        laptop
            .bob_calls(write(folder, name, "# kept"))
            .await
            .expect("Bob writes the file before the Deny");
    }
    // The owner keeps Bob from writing the one folder, as the workspace's own grant.
    laptop
        .deny(
            "no-writes-in-secret",
            "secret",
            tilo_action_types::KindSet::UNDOABLE,
        )
        .await;

    let kept = format!(
        "tilo.content:{}",
        tilo_content::hash_bytes("# kept".as_bytes())
    );
    for refused in [
        write("secret", "more.md", "more"),
        (
            "new-folder",
            serde_json::json!({"parent": "secret", "name": "inner"}),
        ),
        (
            "move",
            serde_json::json!({"from": "open", "entries": ["notes.md"], "to": "secret"}),
        ),
        (
            "rename",
            serde_json::json!({"folder": "secret", "entry": "plan.md", "name": "renamed.md"}),
        ),
        (
            tilo_action_services::device_files::OPEN,
            serde_json::json!({"content": kept, "name": "put.md", "dir": "secret"}),
        ),
    ] {
        let action = refused.0;
        let said = laptop
            .bob_calls(refused)
            .await
            .expect_err("the Deny refuses it");
        assert!(said.starts_with("A rule keeps you"), "{action}: {said}");
    }
    assert_eq!(
        laptop.paths_below("secret"),
        ["secret/plan.md"],
        "nothing went into the folder"
    );

    laptop
        .bob_calls(write("open", "more.md", "more"))
        .await
        .expect("beside the folder Bob still writes");
}

/// A folder a Deny keeps an editor from reading and writing is one that is not there to every
/// verb that reads it: packing it, copying out of it or unpacking an archive in it is answered
/// word for word as once it is gone, and nothing of it lands where they read. Packing or
/// copying the folder above it leaves it out.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_a_deny_keeps_from_an_editor_no_verb_copies_out() {
    let state = tempfile::tempdir().unwrap();
    let laptop = Box::pin(EditorLaptop::start(state.path())).await;
    for (folder, name, text) in [
        ("Trip/private", "secret.md", "# secret"),
        ("Trip", "open.md", "# open"),
    ] {
        laptop
            .bob_calls(write_call(folder, name, text))
            .await
            .expect("Bob writes the file before the Deny");
    }
    laptop
        .bob_calls((
            "compress",
            serde_json::json!({"folder": "Trip/private", "entries": ["secret.md"], "name": "s.zip"}),
        ))
        .await
        .expect("Bob packs the folder's file before the Deny");
    laptop
        .deny(
            "nothing-of-private",
            "Trip/private",
            tilo_action_types::KindSet::ALL,
        )
        .await;

    let reading = [
        (
            "compress",
            serde_json::json!({"folder": "Trip", "entries": ["private"], "name": "p.zip"}),
        ),
        (
            "compress",
            serde_json::json!({"folder": "Trip/private", "entries": ["secret.md"], "name": "q.zip"}),
        ),
        (
            "copy-into",
            serde_json::json!({"from": "Trip/private", "entries": ["secret.md"], "to": "Trip"}),
        ),
        (
            "copy-into",
            serde_json::json!({"from": "Trip", "entries": ["private"], "to": "Elsewhere"}),
        ),
        (
            "extract",
            serde_json::json!({"folder": "Trip/private", "entry": "s.zip", "to": "Trip/out"}),
        ),
        (
            "move",
            serde_json::json!({"from": "Trip/private", "entries": ["secret.md"], "to": "Trip"}),
        ),
        (
            "rename",
            serde_json::json!({"folder": "Trip", "entry": "private", "name": "shown"}),
        ),
        (
            "trash",
            serde_json::json!({"folder": "Trip", "entries": ["private"]}),
        ),
    ];
    let mut denied = Vec::new();
    for call in reading.clone() {
        let action = call.0;
        let said = laptop
            .bob_calls(call)
            .await
            .map(|value| format!("{action} went ahead: {value}"));
        denied.push(said.expect_err("the denied folder is not there to read"));
    }
    let before = laptop.paths_below("");
    for (path, kept) in [
        ("Trip/private/secret.md", true),
        ("Trip/p.zip", false),
        ("Trip/private/q.zip", false),
        ("Trip/secret.md", false),
        ("Elsewhere", false),
        ("Trip/out", false),
        ("Trip/shown", false),
    ] {
        assert_eq!(
            before.iter().any(|held| held == path),
            kept,
            "{path}: {before:?}"
        );
    }

    // The folder above packed and copied whole: the denied folder is left out of both.
    laptop
        .bob_calls((
            "compress",
            serde_json::json!({"folder": "", "entries": ["Trip"], "name": "trip.zip"}),
        ))
        .await
        .expect("Bob packs the folder he reads");
    laptop
        .bob_calls((
            "extract",
            serde_json::json!({"folder": "", "entry": "trip.zip", "to": "Unpacked"}),
        ))
        .await
        .expect("Bob unpacks what he packed");
    assert_eq!(
        laptop.paths_below("Unpacked"),
        ["Unpacked/Trip", "Unpacked/Trip/open.md"],
        "the archive holds nothing of the denied folder"
    );
    laptop
        .bob_calls((
            "copy-into",
            serde_json::json!({"from": "", "entries": ["Trip"], "to": "Copy"}),
        ))
        .await
        .expect("Bob copies the folder he reads");
    assert_eq!(
        laptop.paths_below("Copy"),
        ["Copy/Trip", "Copy/Trip/open.md"],
        "the copy holds nothing of the denied folder"
    );

    // Once the folder is gone, each call is answered as it was while it was denied.
    let (puts, id) = laptop.puts();
    let as_itself = |_: tilo_broker_core::services::FilesItems<'_>| -> Result<Vec<String>, String> {
        Ok(Vec::new())
    };
    puts.change(
        id,
        "trash",
        serde_json::json!({"folder": "Trip", "entries": ["private"]})
            .as_object()
            .unwrap(),
        None,
        &as_itself,
    )
    .expect("the folder goes to the trash");
    for (call, denied) in reading.into_iter().zip(denied) {
        let action = call.0;
        let missing = laptop
            .bob_calls(call)
            .await
            .expect_err("the folder is not there");
        assert_eq!(denied, missing, "{action}");
    }
}

/// A Deny on reading a folder alone keeps an editor from taking anything out of it: a move, a
/// rename or the trash of what it holds, and a way back out of the trash into it, are each
/// answered as once the folder is gone, and nothing leaves it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_deny_on_reading_a_folder_keeps_what_it_holds_in_it() {
    let state = tempfile::tempdir().unwrap();
    let laptop = Box::pin(EditorLaptop::start(state.path())).await;
    for (folder, name) in [("F", "x.md"), ("F", "old.md"), ("G", "g.md")] {
        laptop
            .bob_calls(write_call(folder, name, "# kept"))
            .await
            .expect("Bob writes the file before the Deny");
    }
    laptop
        .bob_calls((
            "trash",
            serde_json::json!({"folder": "F", "entries": ["old.md"]}),
        ))
        .await
        .expect("Bob puts a file of the folder in the trash before the Deny");
    laptop
        .deny("no-reading-f", "F", tilo_action_types::KindSet::READ)
        .await;

    let taking = [
        (
            "move",
            serde_json::json!({"from": "F", "entries": ["x.md"], "to": "G"}),
        ),
        (
            "rename",
            serde_json::json!({"folder": "F", "entry": "x.md", "name": "y.md"}),
        ),
        (
            "rename",
            serde_json::json!({"folder": "", "entry": "F", "name": "Shown"}),
        ),
        (
            "trash",
            serde_json::json!({"folder": "F", "entries": ["x.md"]}),
        ),
        ("restore", serde_json::json!({"entries": ["old.md"]})),
    ];
    let mut denied = Vec::new();
    for call in taking.clone() {
        let action = call.0;
        let said = laptop
            .bob_calls(call)
            .await
            .map(|value| format!("{action} went ahead: {value}"));
        denied.push(said.expect_err("the denied folder is not there"));
    }
    assert_eq!(
        laptop.paths_below("F"),
        ["F/x.md"],
        "nothing left the folder"
    );
    assert_eq!(laptop.paths_below("G"), ["G/g.md"], "nothing reached G");

    // Once the folder and what came out of it are gone, each is answered as it was.
    let (puts, id) = laptop.puts();
    let as_itself = |_: tilo_broker_core::services::FilesItems<'_>| -> Result<Vec<String>, String> {
        Ok(Vec::new())
    };
    for (verb, arguments) in [
        ("trash", serde_json::json!({"folder": "", "entries": ["F"]})),
        ("purge", serde_json::json!({"entries": ["old.md"]})),
    ] {
        puts.change(id, verb, arguments.as_object().unwrap(), None, &as_itself)
            .expect("the tree takes it");
    }
    for (call, denied) in taking.into_iter().zip(denied) {
        let action = call.0;
        let missing = laptop
            .bob_calls(call)
            .await
            .expect_err("the folder is not there");
        assert_eq!(denied, missing, "{action}");
    }
}

/// Putting a folder in the trash, or deleting it from there for good, takes along everything it
/// holds. A file a Deny keeps an editor from writing, or a folder one keeps them from reading,
/// stays where it is: the editor is told so in words that name nothing they are kept from, and
/// nothing of the folder moves or is destroyed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_folder_holding_what_a_deny_keeps_neither_goes_to_the_trash_nor_is_deleted() {
    let state = tempfile::tempdir().unwrap();
    let laptop = Box::pin(EditorLaptop::start(state.path())).await;
    for (folder, name) in [
        ("P", "keep.md"),
        ("P", "mine.md"),
        ("S/R", "hidden.md"),
        ("S", "mine.md"),
        ("Q", "keep.md"),
        ("Q", "mine.md"),
    ] {
        laptop
            .bob_calls(write_call(folder, name, "# kept"))
            .await
            .expect("Bob writes the file before the Deny");
    }
    let taken_out = crate::i18n::t("files-taken-kept-out");
    laptop
        .deny(
            "no-writing-p-keep",
            "P/keep.md",
            tilo_action_types::KindSet::UNDOABLE,
        )
        .await;
    laptop
        .deny("no-reading-s-r", "S/R", tilo_action_types::KindSet::READ)
        .await;
    for (folder, held) in [
        ("P", vec!["P/keep.md", "P/mine.md"]),
        ("S", vec!["S/R", "S/R/hidden.md", "S/mine.md"]),
    ] {
        let said = laptop
            .bob_calls((
                "trash",
                serde_json::json!({"folder": "", "entries": [folder]}),
            ))
            .await
            .expect_err("a folder holding what Bob is kept from does not go to the trash");
        assert!(said.contains(&taken_out), "{folder}: {said}");
        assert!(
            !said.contains("keep.md") && !said.contains("hidden"),
            "{said}"
        );
        assert_eq!(laptop.paths_below(folder), held, "{folder} stays whole");
    }

    // The owner puts `Q` in the trash; Bob deletes it from there for good, by name or all at once.
    laptop
        .deny(
            "no-writing-q-keep",
            "Q/keep.md",
            tilo_action_types::KindSet::UNDOABLE,
        )
        .await;
    let (puts, id) = laptop.puts();
    let as_itself = |_: tilo_broker_core::services::FilesItems<'_>| -> Result<Vec<String>, String> {
        Ok(Vec::new())
    };
    let change = |verb: &str, arguments: serde_json::Value| {
        puts.change(id, verb, arguments.as_object().unwrap(), None, &as_itself)
            .expect("the tree takes it");
    };
    change("trash", serde_json::json!({"folder": "", "entries": ["Q"]}));
    for purge in [
        serde_json::json!({"entries": ["Q"]}),
        serde_json::json!({"all": true}),
    ] {
        let said = laptop
            .bob_calls(("purge", purge))
            .await
            .expect_err("a folder holding what Bob is kept from is not deleted");
        assert!(said.contains(&taken_out), "{said}");
    }
    change("restore", serde_json::json!({"entries": ["Q"]}));
    assert_eq!(
        laptop.paths_below("Q"),
        ["Q/keep.md", "Q/mine.md"],
        "nothing of the folder was destroyed"
    );
}

/// The tree record a device of an older build left behind: the founding every copy derives, and
/// the making of its root named as a founding of its own, which no workspace admits. What this
/// build reads as the record is its content, written again on the founding alone.
fn a_tree_whose_root_was_named_as_a_founding_of_its_own(workspace: &str) -> Vec<u8> {
    use automerge::transaction::{CommitOptions, Transactable as _};
    use tilo_automerge::ApplyIncoming as _;
    let founding = fs_protocol::tree::founding(workspace, &fs_protocol::tree::document_id())
        .expect("the tree's founding derives");
    let mut doc = automerge::AutoCommit::new();
    doc.apply_incoming([founding])
        .expect("the founding applies");
    doc.set_actor(automerge::ActorId::random());
    doc.put(
        automerge::ROOT,
        fs_protocol::tree::ROOT_DOCUMENT_ID_KEY,
        uuid::Uuid::new_v4().to_string(),
    )
    .expect("the root's identity is written");
    doc.commit_with(
        CommitOptions::default()
            .with_message(tilo_actions::FrameworkChange::Genesis.change_message()),
    );
    doc.save()
}

/// A member's folder opened before its workspace arrived holds no founding of its own: the root
/// waits for the workspace, and the first folder made there is taken as a change of the tree
/// every copy derives.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_folder_opened_before_its_workspace_arrives_founds_no_founding_of_its_own() {
    let (ada, _) = tilo_user_identity::UserIdentity::generate("Ada", 1);
    let (bob, _) = tilo_user_identity::UserIdentity::generate("Bob", 1);
    let (server_key, server_cert) = enrol(&ada, "home-server", DeviceCapabilities::member());
    let (bob_key, bob_cert) = enrol(&bob, "Bob's laptop", DeviceCapabilities::primary());
    let state = tempfile::tempdir().unwrap();
    let server = start_kept_server(
        state.path().join("server"),
        &ada,
        server_key,
        server_cert.clone(),
    )
    .await;
    let hosted = server
        .workspaces()
        .expect("the server has workspaces")
        .clone();
    let workspace = hosted.create("Studio").await.unwrap().workspace;
    hosted
        .add_member(
            &workspace,
            &server_cert,
            tilo_workspace_service::workspaces::AddMemberRequest {
                request_id: fresh_id(),
                user_public_key: bob_cert.user_public_key,
                place: tilo_workspace_service::workspaces::MemberPlace::Role(Role::Editor),
                name: Some("Bob".into()),
            },
        )
        .await
        .expect("the owner adds Bob as an editor");
    hosted
        .enter(&workspace, (&bob_cert, &bob_key))
        .await
        .expect("Bob's laptop is listed in the workspace");
    let site = Site {
        server,
        cert: server_cert.clone(),
        workspace: workspace.clone(),
    };
    let workspace_id =
        tilo_server_protocol::WorkspaceId::parse(&workspace).expect("the workspace's id");
    // Bob's daemon keeps its workspace's files before it holds the workspace: the folder is
    // opened for the workspace the session names, and the copy arrives after it.
    let bob_dir = state.path().join("bob");
    let bob_laptop = daemon(&bob_dir, (&bob_key, &bob_cert), &site, false).await;
    let store = Arc::new(
        tilo_fs::ContentStore::open(bob_dir.join("content"))
            .await
            .expect("a content store for the folder"),
    );
    let folder = tilo_workspace_service::files::start(
        bob_laptop.own.copies(),
        workspace_id,
        &bob_dir.join("tree"),
        bob_cert.device_public_key,
        Some(store),
        Some(tilo_workspace_service::content::fixtures::hosts(false, false).a),
    )
    .await
    .expect("the folder opens");
    tilo_test_env::within("the folder waits for the workspace", async {
        while !folder.status().waiting_for_workspace {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    let login = login_to_as(
        &site.server,
        &site.workspace,
        "tilo",
        (&bob_cert, &site.cert),
    );
    let entered = tilo_test_env::within(
        "the login enters its workspace",
        tilo_api::daemon::enter::connect(&bob_key, &login, Some(bob_laptop.own.lent())),
    )
    .await
    .expect("the login enters");
    tilo_test_env::within(
        "the device's service keeps the workspace",
        bob_laptop.own.hold(&entered),
    )
    .await;
    let mut caught_up = bob_laptop
        .own
        .copies()
        .member_caught_up(workspace_id)
        .expect("the copy is linked to the device serving it");
    tilo_test_env::within(
        "the member copy catches up with its serving device",
        async {
            caught_up
                .wait_for(|caught_up| *caught_up)
                .await
                .expect("the copy's link stays open");
        },
    )
    .await;
    tilo_test_env::within("the folder stops waiting for the workspace", async {
        while folder.status().waiting_for_workspace {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    // The first folder made there is taken by the workspace: nothing in the tree's history is a
    // founding its kind does not derive, and the root is the person's own change.
    let made = folder
        .change(None, |tree| {
            tree.create_dir(tilo_fs::ROOT_INO, "Probe", tilo_clock::unix_now_ms())
                .ok_or_else(|| "the folder could not be made".to_owned())
        })
        .await;
    assert!(made.is_ok(), "the folder takes the change: {made:?}");
    assert!(
        !folder
            .status()
            .stuck
            .iter()
            .any(|waiting| matches!(waiting, tilo_fs::tree_sync::Waiting::Refused(_))),
        "the workspace refused nothing: {:?}",
        folder.status().stuck
    );
    folder.stop(Duration::from_secs(10)).await;
}

/// A folder whose tree an older build named as a founding of its own recovers when this build
/// opens it: what the record reads as is written again on the founding its workspace derives,
/// and the changes made afterwards go out with no one having to repair or delete anything.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_folder_whose_root_was_a_founding_of_its_own_is_written_again_when_it_opens() {
    let (ada, _) = tilo_user_identity::UserIdentity::generate("Ada", 1);
    let (bob, _) = tilo_user_identity::UserIdentity::generate("Bob", 1);
    let (server_key, server_cert) = enrol(&ada, "home-server", DeviceCapabilities::member());
    let (bob_key, bob_cert) = enrol(&bob, "Bob's laptop", DeviceCapabilities::primary());
    let state = tempfile::tempdir().unwrap();
    let server = start_kept_server(
        state.path().join("server"),
        &ada,
        server_key,
        server_cert.clone(),
    )
    .await;
    let hosted = server
        .workspaces()
        .expect("the server has workspaces")
        .clone();
    let workspace = hosted.create("Studio").await.unwrap().workspace;
    hosted
        .add_member(
            &workspace,
            &server_cert,
            tilo_workspace_service::workspaces::AddMemberRequest {
                request_id: fresh_id(),
                user_public_key: bob_cert.user_public_key,
                place: tilo_workspace_service::workspaces::MemberPlace::Role(Role::Editor),
                name: Some("Bob".into()),
            },
        )
        .await
        .expect("the owner adds Bob as an editor");
    hosted
        .enter(&workspace, (&bob_cert, &bob_key))
        .await
        .expect("Bob's laptop is listed in the workspace");
    let site = Site {
        server,
        cert: server_cert.clone(),
        workspace: workspace.clone(),
    };
    let workspace_id =
        tilo_server_protocol::WorkspaceId::parse(&workspace).expect("the workspace's id");
    let bob_laptop = laptop(&state.path().join("bob"), (&bob_key, &bob_cert), &site).await;
    let mut caught_up = bob_laptop
        .own
        .copies()
        .member_caught_up(workspace_id)
        .expect("the copy is linked to the device serving it");
    tilo_test_env::within(
        "the member copy catches up with its serving device",
        async {
            caught_up
                .wait_for(|caught_up| *caught_up)
                .await
                .expect("the copy's link stays open");
        },
    )
    .await;
    // What the older build kept of the tree: its root named as a founding of its own.
    let tree_dir = state.path().join("bob").join("old-tree");
    std::fs::create_dir_all(&tree_dir).unwrap();
    std::fs::write(
        tree_dir.join("0.automerge"),
        a_tree_whose_root_was_named_as_a_founding_of_its_own(&workspace),
    )
    .unwrap();
    let store = Arc::new(
        tilo_fs::ContentStore::open(state.path().join("bob").join("content"))
            .await
            .expect("a content store for the folder"),
    );
    let folder = tilo_workspace_service::files::start(
        bob_laptop.own.copies(),
        workspace_id,
        &tree_dir,
        bob_cert.device_public_key,
        Some(store),
        Some(tilo_workspace_service::content::fixtures::hosts(false, false).a),
    )
    .await
    .expect("the folder opens");
    // No one repairs anything: the changes made here go out as the mount's own.
    let made = folder
        .change(None, |tree| {
            tree.create_dir(tilo_fs::ROOT_INO, "Healed", tilo_clock::unix_now_ms())
                .ok_or_else(|| "the folder could not be made".to_owned())
        })
        .await;
    assert!(made.is_ok(), "the folder takes the change: {made:?}");
    folder.stop(Duration::from_secs(10)).await;
}

/// A folder that hit the refused founding before its workspace was here recovers once it is: the
/// tree is written again as the person's, and the entries made while its history stood refused
/// and any change after that go out with no one having to repair or delete anything.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_folder_that_hit_a_refused_founding_recovers_keeping_its_entries() {
    let (ada, _) = tilo_user_identity::UserIdentity::generate("Ada", 1);
    let (bob, _) = tilo_user_identity::UserIdentity::generate("Bob", 1);
    let (server_key, server_cert) = enrol(&ada, "home-server", DeviceCapabilities::member());
    let (bob_key, bob_cert) = enrol(&bob, "Bob's laptop", DeviceCapabilities::primary());
    let state = tempfile::tempdir().unwrap();
    let server = start_kept_server(
        state.path().join("server"),
        &ada,
        server_key,
        server_cert.clone(),
    )
    .await;
    let hosted = server
        .workspaces()
        .expect("the server has workspaces")
        .clone();
    let workspace = hosted.create("Studio").await.unwrap().workspace;
    hosted
        .add_member(
            &workspace,
            &server_cert,
            tilo_workspace_service::workspaces::AddMemberRequest {
                request_id: fresh_id(),
                user_public_key: bob_cert.user_public_key,
                place: tilo_workspace_service::workspaces::MemberPlace::Role(Role::Editor),
                name: Some("Bob".into()),
            },
        )
        .await
        .expect("the owner adds Bob as an editor");
    hosted
        .enter(&workspace, (&bob_cert, &bob_key))
        .await
        .expect("Bob's laptop is listed in the workspace");
    let site = Site {
        server,
        cert: server_cert.clone(),
        workspace: workspace.clone(),
    };
    let workspace_id =
        tilo_server_protocol::WorkspaceId::parse(&workspace).expect("the workspace's id");
    // Bob's daemon opens the tree an older build kept for the workspace, before it holds the
    // workspace: the record still stands on the founding that build named for its root.
    let bob_dir = state.path().join("bob");
    let bob_laptop = daemon(&bob_dir, (&bob_key, &bob_cert), &site, false).await;
    let tree_dir = bob_dir.join("tree");
    std::fs::create_dir_all(&tree_dir).unwrap();
    std::fs::write(
        tree_dir.join("0.automerge"),
        a_tree_whose_root_was_named_as_a_founding_of_its_own(&workspace),
    )
    .unwrap();
    let store = Arc::new(
        tilo_fs::ContentStore::open(bob_dir.join("content"))
            .await
            .expect("a content store for the folder"),
    );
    let folder = tilo_workspace_service::files::start(
        bob_laptop.own.copies(),
        workspace_id,
        &tree_dir,
        bob_cert.device_public_key,
        Some(store),
        Some(tilo_workspace_service::content::fixtures::hosts(false, false).a),
    )
    .await
    .expect("the folder opens");
    let login = login_to_as(
        &site.server,
        &site.workspace,
        "tilo",
        (&bob_cert, &site.cert),
    );
    let entered = tilo_test_env::within(
        "the login enters its workspace",
        tilo_api::daemon::enter::connect(&bob_key, &login, Some(bob_laptop.own.lent())),
    )
    .await
    .expect("the login enters");
    tilo_test_env::within(
        "the device's service keeps the workspace",
        bob_laptop.own.hold(&entered),
    )
    .await;
    let mut caught_up = bob_laptop
        .own
        .copies()
        .member_caught_up(workspace_id)
        .expect("the copy is linked to the device serving it");
    tilo_test_env::within(
        "the member copy catches up with its serving device",
        async {
            caught_up
                .wait_for(|caught_up| *caught_up)
                .await
                .expect("the copy's link stays open");
        },
    )
    .await;
    // The folder is written again as the person the workspace knows the device as, and a change
    // made here goes out: the folder is the person's, with the entry made while its history
    // stood refused kept.
    let made = folder
        .change(None, |tree| {
            tree.create_dir(tilo_fs::ROOT_INO, "Refused", tilo_clock::unix_now_ms())
                .ok_or_else(|| "the folder could not be made".to_owned())
        })
        .await;
    eprintln!("DEBUG after change: {made:?} status {:?}", folder.status());
    assert!(
        made.is_ok(),
        "the folder takes the change after the repair: {made:?}"
    );
    assert!(
        folder
            .namespace
            .lock()
            .unwrap()
            .resolve_path_ino("Refused")
            .is_some(),
        "the entry made while the history was refused stays"
    );
    tilo_test_env::within("the folder recovers", async {
        let mut attempt = 0;
        loop {
            let made = folder
                .change(None, |tree| {
                    tree.create_dir(
                        tilo_fs::ROOT_INO,
                        format!("Healed{attempt}"),
                        tilo_clock::unix_now_ms(),
                    )
                    .ok_or_else(|| "the folder could not be made".to_owned())
                })
                .await;
            if made.is_ok() {
                return;
            }
            attempt += 1;
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    folder.stop(Duration::from_secs(10)).await;
}
