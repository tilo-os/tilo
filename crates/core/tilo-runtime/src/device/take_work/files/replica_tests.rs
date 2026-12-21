//! A workspace a server hosts, its files held by the member that takes the
//! workspace's work and by a person's device, each a runtime of its own; and
//! the same files read by a device that joins once the member that wrote them
//! has left, from what the server kept of them.
#![allow(
    clippy::significant_drop_tightening,
    reason = "the server, the runtimes and the person's device live for the whole scenario"
)]

use crate::RuntimeServices as _;
use crate::device::services::Daemon;
use crate::device::services::tests::{isolated_command, isolated_home, isolated_root};
use ed25519_dalek::SigningKey;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tilo_test_env::SpawnUnderEnvLock as _;
use tilo_user_identity::{DeviceCapabilities, DeviceCert, RevocationList, sign_device_cert};
use tilo_workspace_join::Role;
use tilo_workspace_service::content::{ContentScope, ContentShelf};
use tilo_workspace_service::workspaces::IssueInvitationRequest;

const TEST: &str = "device::take_work::files::replica::tests::\
    a_file_made_on_the_vm_host_reaches_a_persons_device_and_their_edit_reaches_the_vm_host";
/// The invitation the person's device redeems, in its own process.
const PERSON_INVITATION: &str = "TILO_REPLICA_TEST_PERSON_INVITATION";
const KEPT_TEST: &str = "device::take_work::files::replica::tests::\
    a_file_the_server_kept_reaches_a_device_that_joins_after_its_writer_left";
const RETURN_TEST: &str = "device::take_work::files::replica::tests::\
    content_the_server_let_go_of_comes_back_from_the_writer_that_was_away";
const FOUNDED_TEST: &str = "device::take_work::files::replica::tests::\
    a_computer_with_no_login_keeps_its_files_in_the_workspace_founded_on_it";
/// The invitation the device that joins last redeems, in its own process.
const JOINER_INVITATION: &str = "TILO_REPLICA_TEST_JOINER_INVITATION";
const WORKSPACE_NAME: &str = "Project";
/// How much sooner than the test's own bound a wait fails, so it fails
/// with what the folders hold rather than as a hang.
const WAIT_LEAD: Duration = Duration::from_secs(20);

/// `future`, run to its end on the runtime the profile's services run on.
fn run<T>(future: impl std::future::Future<Output = T>) -> T {
    tilo_rt::app().block_on(Box::pin(future)).unwrap()
}

/// Join `device` to the workspace `invitation` names, holding its files from
/// the join on as the runtime does for the workspaces a profile joined.
/// Answers the joined workspace's id.
fn join(device: &Daemon, invitation: &str) -> String {
    let workspaces = std::sync::Arc::clone(device.serving());
    let (workspace, name) = run(async move {
        let workspace = Box::pin(workspaces.copies().join_member(invitation)).await?;
        let name = workspaces
            .copies()
            .member_copy(workspace)
            .await
            .map_or_else(|| "Workspace".to_owned(), |(name, _)| name);
        Ok::<_, String>((workspace, name))
    })
    .unwrap();
    if let Some(replicas) = device.replicas() {
        // The normal hold_files wrapper logs the error with the workspace id and returns None.
        // Keep the underlying OS error here without printing workspace or device identifiers.
        if let Err(error) = replicas.hold(&workspace.to_string(), &name) {
            eprintln!(
                "holding the folder failed: {:?}, errno {:?}",
                error.kind(),
                error.raw_os_error()
            );
        }
    }
    workspace.to_string()
}

/// A device certificate of `root` for `key`, as an enrollment issues one.
fn certificate(
    root: &SigningKey,
    key: &SigningKey,
    capabilities: DeviceCapabilities,
) -> DeviceCert {
    let mut cert = DeviceCert {
        user_public_key: root.verifying_key().to_bytes(),
        device_public_key: key.verifying_key().to_bytes(),
        device_label: "fixture".into(),
        capabilities,
        issued_at_ns: tilo_clock::unix_now_ns().saturating_sub(60_000_000_000),
        expires_at_ns: None,
        signature: [0; 64],
        issuer: None,
    };
    sign_device_cert(&mut cert, root).unwrap();
    cert
}

/// The server tilo.sh runs: a certified host of its operator, hosting the
/// workspaces it creates.
async fn server(state: &Path, operator: &SigningKey) -> crate::device::keep::server::KeptServer {
    let key = SigningKey::from_bytes(&tilo_test_env::node_key());
    // It owns the workspaces it hosts, so it takes part in their channels
    // and their records are sealed.
    let cert = certificate(
        operator,
        &key,
        DeviceCapabilities {
            can_own_workspaces: true,
            ..DeviceCapabilities::member()
        },
    );
    // On the endpoint the other tests here dial through: a server handed an
    // endpoint waits for it to name where it is reached, which an endpoint
    // naming nowhere holds for the whole wait.
    let endpoint = test_server::endpoint(iroh::SecretKey::from_bytes(&key.to_bytes())).await;
    crate::device::keep::server::KeptServer::on_endpoint(
        tilo_server_protocol::config::ServerConfig::default(),
        state.join("state"),
        crate::device::keep::server::ServerIdentity {
            user_public_key: operator.verifying_key().to_bytes(),
            device_signing_key: key,
            device_cert: cert,
            revocations: RevocationList::new(),
        },
        endpoint,
        tilo_workspace_service::Reaching::OnItsOwn,
        Vec::new(),
    )
    .await
    .unwrap()
}

/// An editor's invitation to `workspace`, as text, that the operator's own
/// device `shell` issues; for anyone's device when `person` is `None`.
async fn invitation(
    server: &crate::device::keep::server::Server,
    workspace: &str,
    shell: &DeviceCert,
    person: Option<[u8; 32]>,
    request: u8,
) -> String {
    let issued = server
        .workspaces()
        .unwrap()
        .issue(
            workspace,
            shell,
            IssueInvitationRequest {
                request_id: [request; 32],
                role: Role::Editor,
                recipient_user_public_key: person,
                invitee_name: None,
                expires_at_ns: tilo_clock::unix_now_ns().saturating_add(600_000_000_000),
                inviter_name: None,
            },
        )
        .await
        .unwrap();
    tilo_workspace_join::encode_invitation_text(&issued.signed_invitation)
}

/// Wait until `path` holds exactly `bytes`, failing with what it holds.
fn wait_for_file(path: &Path, bytes: &[u8], what: &str, log: &Path) {
    let started = std::time::Instant::now();
    let bound = tilo_test_env::hang_bound().saturating_sub(WAIT_LEAD);
    loop {
        let held = std::fs::read(path);
        if held.as_ref().is_ok_and(|held| held == bytes) {
            return;
        }
        assert!(
            started.elapsed() <= bound,
            "{what}: {} expected {} bytes, read {:?}\nthe person's device:\n{}\n{}",
            path.display(),
            bytes.len(),
            held.map(|held| held.len()),
            std::fs::read_to_string(log).unwrap_or_default(),
            std::fs::read_to_string(log.with_extension("err")).unwrap_or_default(),
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// What the files under `dir` take, every directory below it included.
fn bytes_under(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| match entry.file_type() {
                    Ok(kind) if kind.is_dir() => bytes_under(&entry.path()),
                    _ => entry.metadata().map_or(0, |kept| kept.len()),
                })
                .fold(0, u64::saturating_add)
        })
        .unwrap_or_default()
}

/// Wait until the server's blobs under `dir` take `bytes` together.
fn wait_for_kept(dir: &Path, bytes: u64, what: &str) {
    let started = std::time::Instant::now();
    let bound = tilo_test_env::hang_bound().saturating_sub(WAIT_LEAD);
    loop {
        let kept = bytes_under(dir);
        if kept >= bytes {
            return;
        }
        assert!(
            started.elapsed() <= bound,
            "{what}: the server keeps {kept} bytes of them under {}",
            dir.display(),
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Bytes no two calls with different `seed`s share, `length` of them, with no
/// stretch of them repeating: content is kept by its hash, so a file whose
/// chunks repeat takes less workspace than its length wherever it is kept.
fn content(seed: u32, length: usize) -> Vec<u8> {
    (0..length)
        .map(|at| {
            // SplitMix64 over the seed and the position.
            let at = u64::try_from(at).unwrap();
            let mut mixed = (u64::from(seed) << 40 | at).wrapping_add(0x9e37_79b9_7f4a_7c15);
            mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            (mixed ^ (mixed >> 31)).to_le_bytes()[0]
        })
        .collect()
}

/// A joined workspace's folder is a FUSE mount; the real-fuse check requires it.
macro_rules! require_fuse {
    () => {
        tilo_test_env::require_capability!(
            Fuse,
            tilo_fs::fuse_session::mountable(
                Path::new("/dev/fuse"),
                std::env::var_os("PATH").as_deref()
            ),
            "a joined workspace's folder is a FUSE mount"
        );
    };
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one file, from the host that makes it to the edit that returns, read top to bottom"
)]
fn a_file_made_on_the_vm_host_reaches_a_persons_device_and_their_edit_reaches_the_vm_host() {
    require_fuse!();
    // The person's device: a runtime of its own that joins the workspace and
    // holds its files until the test stops it.
    let _ = tracing_subscriber::fmt()
        .with_env_filter("warn,tilo_fs=debug,tilo_runtime=debug,key_group=debug")
        .with_writer(std::io::stderr)
        .try_init();
    if let Some(invitation) = std::env::var_os(PERSON_INVITATION) {
        let profile = isolated_root(TEST).unwrap();
        let device = Daemon::start_reporting(&profile, &mut |_| {}).unwrap();
        join(&device, invitation.to_str().unwrap());
        loop {
            std::thread::sleep(Duration::from_secs(1));
        }
    }
    let Some(profile) = isolated_root(TEST) else {
        return;
    };
    let scenario = profile.parent().unwrap().to_path_buf();

    // The VM host's member: the runtime that takes the workspace's work.
    let member = Daemon::start_reporting(&profile, &mut |_| {}).unwrap();
    let (_, dev) =
        tilo_identity::trusted_device::current(&member.workspace().expect("the workspace"))
            .unwrap();

    // The server hosts the workspace; its operator's shell owns it.
    let operator = SigningKey::from_bytes(&[41; 32]);
    let shell = certificate(
        &operator,
        &SigningKey::from_bytes(&[43; 32]),
        DeviceCapabilities::primary(),
    );
    let server = run(server(&scenario.join("server"), &operator));
    let workspaces = server.workspaces().unwrap();
    let workspace = run(async {
        let created = workspaces.create(WORKSPACE_NAME).await?;
        workspaces
            .enter(
                &created.workspace,
                (&shell, &SigningKey::from_bytes(&[43; 32])),
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok::<_, String>(created.workspace)
    })
    .unwrap();

    // The member joins and holds the workspace's files at a folder.
    let issued = run(invitation(
        &server,
        &workspace,
        &shell,
        Some(dev.user_public_key),
        1,
    ));
    let joined = join(&member, &issued);
    assert_eq!(joined, workspace);
    let member_folder = member
        .joined_files_folder(&workspace)
        .expect("the member holds the joined workspace's files");
    assert_eq!(
        member_folder,
        isolated_home(&scenario).join("Tilo").join(WORKSPACE_NAME)
    );

    // The person's device joins in a process of its own.
    let person_root = scenario.join("person");
    std::fs::create_dir_all(&person_root).unwrap();
    let log = person_root.join("device.log");
    let mut person = isolated_command(TEST, &person_root)
        .env(
            PERSON_INVITATION,
            run(invitation(&server, &workspace, &shell, None, 2)),
        )
        .env(
            tilo_test_env::hang::HANG_BOUND_ENV,
            crate::device::services::tests::helper_hang_bound(),
        )
        .stdout(std::fs::File::create(&log).unwrap())
        .stderr(std::fs::File::create(person_root.join("device.err")).unwrap())
        .spawn_locked()
        .unwrap();
    let person_folder: PathBuf = isolated_home(&person_root)
        .join("Tilo")
        .join(WORKSPACE_NAME);

    // A command in the workspace's VM writes into the member's folder: the
    // person's device holds the same bytes, a small file and one large
    // enough to be kept as file-backed content alike.
    let report = content(1, 300_000);
    let build = content(2, 3 * 1024 * 1024);
    std::fs::create_dir_all(member_folder.join("out")).unwrap();
    std::fs::write(member_folder.join("report.txt"), &report).unwrap();
    std::fs::write(member_folder.join("out").join("build.bin"), &build).unwrap();
    wait_for_file(
        &person_folder.join("report.txt"),
        &report,
        "the file the VM made, on the person's device",
        &log,
    );
    wait_for_file(
        &person_folder.join("out").join("build.bin"),
        &build,
        "the large file the VM made, on the person's device",
        &log,
    );

    // The person edits on their device: the VM host's folder holds the edit.
    let edited = content(3, 40_000);
    std::fs::write(person_folder.join("report.txt"), &edited).unwrap();
    wait_for_file(
        &member_folder.join("report.txt"),
        &edited,
        "the person's edit, in the VM host's folder",
        &log,
    );

    let _ = person.kill();
    let _ = person.wait();
    drop(member);
    run(server.shutdown());
}

/// Keep this process's logs at the channels these tests read.
fn keep_logs() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter("warn,tilo_fs=debug,tilo_runtime=debug")
        .with_writer(std::io::stderr)
        .try_init();
}

/// Leave out identifiers, the absolute folder path and free-form refusal messages.
fn folder_status(device: &Daemon, workspace: &str) -> String {
    let Some(s) = device.joined_files_status(workspace) else {
        return "unavailable".to_owned();
    };
    format!(
        "{:?}, opened={}, sent={}, durable={}, host lacks={:?}, files={}, bytes={}, local={}, refused={}",
        s.state,
        s.opened,
        s.sent,
        s.durable,
        s.host_lacks,
        s.files,
        s.bytes,
        s.local_bytes,
        s.refused_for_good.is_some()
    )
}

/// Report only changes while the parent waits for this device to show the files.
fn report_folder(device: &Daemon, workspace: &str, profile: &Path) -> ! {
    let expected = isolated_home(profile.parent().unwrap())
        .join("Tilo")
        .join(WORKSPACE_NAME);
    let mut last = None;
    loop {
        let at = device.joined_files_folder(workspace);
        assert!(
            at.as_ref().is_none_or(|folder| folder == &expected),
            "the joined folder is not Tilo/Project"
        );
        let report = format!(
            "folder held={}, expected path={}, mounted={}, sync={}",
            at.is_some(),
            at.as_ref() == Some(&expected),
            at.as_deref().is_some_and(tilo_fs::fuse_session::is_mounted),
            folder_status(device, workspace),
        );
        if last.as_ref() != Some(&report) {
            eprintln!("{report}");
            last = Some(report);
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// In the helper process the test starts: join the workspace and hold its files until the test
/// stops this process.
fn join_as_the_device_that_joins_last(invitation: &std::ffi::OsStr) {
    let profile = isolated_root(KEPT_TEST).unwrap();
    let device = Daemon::start_reporting(&profile, &mut |_| {}).unwrap();
    let workspace = join(&device, invitation.to_str().unwrap());
    report_folder(&device, &workspace, &profile)
}

/// A mount from another build gets the version refusal and then EOF, even
/// if it keeps its own end open to read the service's last word.
#[test]
fn a_refused_folder_protocol_ends_the_connection() {
    use crate::device::workspaces::ServiceWorkspaces;
    use std::sync::Arc;
    use tilo_fs::tree_sync::remote::{Ask, FRAMING, Told, WIRE};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (server, workspace, shell) = hosted_project(root);
    let endpoint = tilo_server_client::ServerAddress::at(server.node_addr());
    let (key, cert) = tilo_workspace_service::workspaces::fixtures::laptop(79);
    let writer = run(ServiceWorkspaces::open_for_test(
        &root.join("writer"),
        &key,
        &cert,
        &endpoint,
    ))
    .unwrap();
    let person = cert.user_public_key;
    let join = run(invitation(&server, &workspace, &shell, Some(person), 1));
    run(writer.copies().join_member(&join)).unwrap();
    let daemons = Arc::new(tilo_workspace_service::files::socket::Daemons::default());
    crate::device::content::document_content(
        &writer,
        &root.join("blob.sock"),
        Arc::clone(&daemons),
    );
    let socket = root.join("tree.sock");
    let listener = crate::device::files_tree::serve(
        &socket,
        &writer,
        daemons,
        Arc::new(|_| None),
        root.join("identity.sock"),
        (hex::encode(person), cert.device_public_key),
    )
    .unwrap();
    run(tilo_test_env::within(
        "refused folder connections close after their answer",
        async {
            while !socket.exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            for version in [None, Some(WIRE - 1)] {
                let mut stream = tilo_socket::tokio::connect(&socket).await.unwrap();
                let hello = match version {
                    None => Ask::Hello {
                        workspace: workspace.clone(),
                    },
                    Some(wire) => Ask::HelloAt {
                        workspace: workspace.clone(),
                        wire,
                    },
                };
                FRAMING
                    .write_value_async(&mut stream, &hello)
                    .await
                    .unwrap();
                loop {
                    match FRAMING
                        .read_value_async::<_, Told>(&mut stream)
                        .await
                        .unwrap()
                    {
                        Some(Told::Shown(_)) => {}
                        Some(Told::Unsupported { ours, theirs }) => {
                            assert_eq!(ours, WIRE);
                            assert_eq!(theirs, version);
                            break;
                        }
                        _ => panic!("the service did not refuse an incompatible folder protocol"),
                    }
                }
                assert!(
                    FRAMING
                        .read_value_async::<_, Told>(&mut stream)
                        .await
                        .unwrap()
                        .is_none()
                );
            }
        },
    ));
    drop(listener);
    run(writer.shutdown());
    drop(writer);
    run(server.shutdown());
}

fn hosted_project(
    scenario: &Path,
) -> (crate::device::keep::server::KeptServer, String, DeviceCert) {
    // The server hosts the workspace; its operator's shell owns it.
    let operator = SigningKey::from_bytes(&[51; 32]);
    let shell = certificate(
        &operator,
        &SigningKey::from_bytes(&[53; 32]),
        DeviceCapabilities::primary(),
    );
    let state = scenario.join("server");
    let server = run(server(&state, &operator));
    let workspaces = server.workspaces().unwrap();
    let workspace = run(async {
        let created = workspaces.create(WORKSPACE_NAME).await?;
        workspaces
            .enter(
                &created.workspace,
                (&shell, &SigningKey::from_bytes(&[53; 32])),
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok::<_, String>(created.workspace)
    })
    .unwrap();

    (server, workspace, shell)
}

/// The files a server keeps reach a device that joins after the member that
/// wrote them left.
///
/// The server reads the tree only once the member that opened its channel let
/// the server's device in: the member is linked to the server directly, and
/// hears the server's access request on that link.
#[test]
fn a_file_the_server_kept_reaches_a_device_that_joins_after_its_writer_left() {
    require_fuse!();
    // The device that joins last: a runtime of its own that joins the
    // workspace and holds its files until the test stops it.
    keep_logs();
    if let Some(invitation) = std::env::var_os(JOINER_INVITATION) {
        join_as_the_device_that_joins_last(&invitation);
    }
    let Some(profile) = isolated_root(KEPT_TEST) else {
        return;
    };
    let scenario = profile.parent().unwrap().to_path_buf();

    // The member that writes the files: the runtime that takes the
    // workspace's work.
    let member = Daemon::start_reporting(&profile, &mut |_| {}).unwrap();
    let (_, member_device) =
        tilo_identity::trusted_device::current(&member.workspace().unwrap()).unwrap();

    let (server, workspace, shell) = hosted_project(&scenario);
    // The member joins and holds the workspace's files at a folder.
    let issued = run(invitation(
        &server,
        &workspace,
        &shell,
        Some(member_device.user_public_key),
        1,
    ));
    let joined = join(&member, &issued);
    assert_eq!(joined, workspace);
    let member_folder = member
        .joined_files_folder(&workspace)
        .expect("the member holds the joined workspace's files");

    // A command in the workspace's VM writes into the member's folder: a file
    // kept as loose blobs, and one large enough to be kept as chunks.
    assert!(tilo_fs::fuse_session::is_mounted(&member_folder));
    let report = content(11, 300_000);
    let build = content(12, 3 * 1024 * 1024);
    std::fs::create_dir_all(member_folder.join("out")).unwrap();
    std::fs::write(member_folder.join("report.txt"), &report).unwrap();
    std::fs::write(member_folder.join("out").join("build.bin"), &build).unwrap();

    // The server keeps the content of both while the member that wrote them is
    // still here: the member leaves entirely before anything reads them again.
    let expected = [
        (Path::new("report.txt"), report.as_slice()),
        (Path::new("out/build.bin"), build.as_slice()),
    ];
    wait_until_kept(
        &server,
        &workspace,
        &expected,
        std::time::Instant::now(),
        &|| folder_status(&member, &workspace),
    );
    drop(member);

    // The device that joins afterwards is given the same bytes, from the server
    // alone: nothing else keeps a copy.
    let joiner_root = scenario.join("joiner");
    std::fs::create_dir_all(&joiner_root).unwrap();
    let log = joiner_root.join("device.log");
    let mut later = isolated_command(KEPT_TEST, &joiner_root)
        .env(
            JOINER_INVITATION,
            run(invitation(&server, &workspace, &shell, None, 2)),
        )
        .env(
            tilo_test_env::hang::HANG_BOUND_ENV,
            crate::device::services::tests::helper_hang_bound(),
        )
        .stdout(std::fs::File::create(&log).unwrap())
        .stderr(std::fs::File::create(joiner_root.join("device.err")).unwrap())
        .spawn_locked()
        .unwrap();
    let joiner_folder: PathBuf = isolated_home(&joiner_root)
        .join("Tilo")
        .join(WORKSPACE_NAME);
    wait_for_file(
        &joiner_folder.join("report.txt"),
        &report,
        "the file the server kept, on the device that joined after its writer left",
        &log,
    );
    wait_for_file(
        &joiner_folder.join("out").join("build.bin"),
        &build,
        "the large file the server kept, on the device that joined after its writer left",
        &log,
    );

    assert!(tilo_fs::fuse_session::is_mounted(&joiner_folder));
    let _ = later.kill();
    let _ = later.wait();
    run(server.shutdown());
}

/// A member that comes back to a server lacking the bytes of a file its
/// tree names, ones the server let go of while the member was away (a store
/// put back from an older copy, content collected while nothing named it
/// yet), gives them to the server again: the server asks the writer for
/// them, as for any content a record names and the server lacks, and keeps
/// them once more.
#[test]
fn content_the_server_let_go_of_comes_back_from_the_writer_that_was_away() {
    require_fuse!();
    let _ = tracing_subscriber::fmt()
        .with_env_filter("warn,tilo_fs=debug,tilo_runtime=debug")
        .with_writer(std::io::stderr)
        .try_init();
    let Some(profile) = isolated_root(RETURN_TEST) else {
        return;
    };
    let scenario = profile.parent().unwrap().to_path_buf();
    let member = Daemon::start_reporting(&profile, &mut |_| {}).unwrap();
    let (_, member_device) =
        tilo_identity::trusted_device::current(&member.workspace().unwrap()).unwrap();
    let operator = SigningKey::from_bytes(&[61; 32]);
    let shell = certificate(
        &operator,
        &SigningKey::from_bytes(&[63; 32]),
        DeviceCapabilities::primary(),
    );
    let state = scenario.join("server");
    let server = run(server(&state, &operator));
    let workspaces = server.workspaces().unwrap();
    let workspace = run(async {
        let created = workspaces.create(WORKSPACE_NAME).await?;
        workspaces
            .enter(
                &created.workspace,
                (&shell, &SigningKey::from_bytes(&[63; 32])),
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok::<_, String>(created.workspace)
    })
    .unwrap();
    let issued = run(invitation(
        &server,
        &workspace,
        &shell,
        Some(member_device.user_public_key),
        1,
    ));
    let joined = join(&member, &issued);
    assert_eq!(joined, workspace);
    let member_folder = member
        .joined_files_folder(&workspace)
        .expect("the member holds the joined workspace's files");

    // The member saves a draft, large enough to be kept as chunks, and the
    // server keeps its bytes.
    let draft = content(21, 300_000);
    std::fs::write(member_folder.join("draft.txt"), &draft).unwrap();
    let kept = state
        .join("state")
        .join(crate::device::keep::content::DIRECTORY)
        .join(&workspace);
    let length = u64::try_from(draft.len()).unwrap();
    wait_for_kept(&kept, length, "the draft the member wrote, on the server");

    // The member goes away, and the server lets go of the draft's bytes.
    drop(member);
    let past_the_grace = std::time::SystemTime::now() + Duration::from_secs(60);
    let collected = server
        .content()
        .collect(
            &workspace,
            &std::collections::BTreeSet::new(),
            past_the_grace,
        )
        .unwrap();
    assert!(
        !collected.hashes.is_empty() && bytes_under(&kept) < length,
        "the server let go of the draft: {collected:?}, {} bytes kept",
        bytes_under(&kept),
    );

    // The member comes back; the server asks it for the draft its tree names
    // and keeps it again. The member's folder says it is in sync only once
    // the server says it lacks none of the files: until then the draft is on
    // the member alone, and wiping it would lose it.
    let member = Daemon::start_reporting(&profile, &mut |_| {}).unwrap();
    wait_for_kept(
        &kept,
        length,
        "the draft the server let go of, taken back from its writer",
    );
    let back = std::time::Instant::now();
    loop {
        let status = member.joined_files_status(&workspace);
        if status.as_ref().is_some_and(|status| {
            status.state == tilo_fs::tree_sync::FolderState::InSync && status.host_lacks == Some(0)
        }) {
            break;
        }
        assert!(
            back.elapsed() <= tilo_test_env::hang_bound(),
            "the member's folder never says it is in sync, with the server's word that it lacks \
             none of the files, once the server keeps the draft: {status:?}",
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    drop(member);
    run(server.shutdown());
}

const CLONE_TEST: &str = "device::take_work::files::replica::tests::\
    a_repository_cloned_into_the_vm_hosts_folder_reaches_a_persons_device_whole";

/// Writes a repository into `folder` as `git clone` does: the pack grows in a
/// temporary file renamed into place once whole, its index likewise, then
/// more worktree files land at once than one folder pass carries, and git's
/// index replaces its lock file. Answers every file it leaves, with its bytes.
fn clone_like_git(folder: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    use std::io::Write as _;

    let repo = folder.join("repo");
    let pack_dir = repo.join(".git").join("objects").join("pack");
    std::fs::create_dir_all(&pack_dir).unwrap();
    let mut files = vec![(
        repo.join(".git").join("HEAD"),
        b"ref: refs/heads/main\n".to_vec(),
    )];
    std::fs::write(&files[0].0, &files[0].1).unwrap();
    // The pack, written a step at a time while the folder's passes see it.
    let temporary = pack_dir.join("tmp_pack_x0Ab9z");
    let mut pack = Vec::new();
    {
        let mut file = std::fs::File::create(&temporary).unwrap();
        for step in 0..8_u32 {
            let part = content(step.saturating_add(100), 1024 * 1024);
            file.write_all(&part).unwrap();
            file.flush().unwrap();
            pack.extend_from_slice(&part);
            std::thread::sleep(Duration::from_millis(300));
        }
    }
    let packed = pack_dir.join("pack-5f0c.pack");
    std::fs::rename(&temporary, &packed).unwrap();
    files.push((packed, pack));
    let index = content(200, 200_000);
    std::fs::write(pack_dir.join("tmp_idx_q1"), &index).unwrap();
    let indexed = pack_dir.join("pack-5f0c.idx");
    std::fs::rename(pack_dir.join("tmp_idx_q1"), &indexed).unwrap();
    files.push((indexed, index));
    // The worktree: more small files than one pass carries, across many
    // directories.
    for file in 0..700_u32 {
        let dir = repo.join(format!("crates/c{}/src", file % 30));
        std::fs::create_dir_all(&dir).unwrap();
        let length = usize::try_from(file % 7).unwrap().saturating_mul(300);
        let bytes = content(file.saturating_add(1000), length.saturating_add(600));
        let path = dir.join(format!("m{file}.rs"));
        std::fs::write(&path, &bytes).unwrap();
        files.push((path, bytes));
    }
    // The index, as git writes it: a lock file renamed over it.
    let staged = content(300, 150_000);
    let lock = repo.join(".git").join("index.lock");
    std::fs::write(&lock, &staged).unwrap();
    std::fs::rename(&lock, repo.join(".git").join("index")).unwrap();
    files.push((repo.join(".git").join("index"), staged));
    files
}

/// Wait until `person_folder` holds every file of `cloned`, made in
/// `member_folder`, failing with what the member (its log at `said`) and the
/// person's device (under `person_root`) said.
fn wait_for_clone(
    cloned: &[(PathBuf, Vec<u8>)],
    member_folder: &Path,
    person_folder: &Path,
    said: &Path,
    person_root: &Path,
) {
    let started = std::time::Instant::now();
    let bound = tilo_test_env::hang_bound().saturating_sub(WAIT_LEAD);
    loop {
        let missing: Vec<&Path> = cloned
            .iter()
            .filter(|(path, bytes)| {
                let at = person_folder.join(path.strip_prefix(member_folder).unwrap());
                std::fs::read(at).ok().as_ref() != Some(bytes)
            })
            .map(|(path, _)| path.as_path())
            .collect();
        if missing.is_empty() {
            return;
        }
        assert!(
            started.elapsed() <= bound,
            "{} of the {} files cloned on the VM host are not on the person's device, {:?} \
             among them\nthe member:\n{}\nthe person's device:\n{}",
            missing.len(),
            cloned.len(),
            missing.first(),
            std::fs::read_to_string(said).unwrap_or_default(),
            std::fs::read_to_string(person_root.join("device.err")).unwrap_or_default(),
        );
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// A repository cloned into the VM host's folder reaches a person's device
/// whole, the member it was cloned on taking part in the workspace all along:
/// its changes are never refused as if the workspace were no longer held.
#[test]
fn a_repository_cloned_into_the_vm_hosts_folder_reaches_a_persons_device_whole() {
    require_fuse!();
    if let Some(invitation) = std::env::var_os(PERSON_INVITATION) {
        let profile = isolated_root(CLONE_TEST).unwrap();
        let device = Daemon::start_reporting(&profile, &mut |_| {}).unwrap();
        join(&device, invitation.to_str().unwrap());
        loop {
            std::thread::sleep(Duration::from_secs(1));
        }
    }
    // The member, in the process `isolated_root` starts, says what it does
    // into a file the test reads.
    if let Some(profile) = std::env::var_os(crate::device::services::tests::PROCESS_ROOT) {
        let file = std::fs::File::create(PathBuf::from(profile).with_extension("log")).unwrap();
        let _ = tracing_subscriber::fmt()
            .with_env_filter("warn,tilo_fs=info,tilo_runtime=debug")
            .with_ansi(false)
            .with_writer(std::sync::Mutex::new(file))
            .try_init();
    }
    let Some(profile) = isolated_root(CLONE_TEST) else {
        return;
    };
    let scenario = profile.parent().unwrap().to_path_buf();
    let said = profile.with_extension("log");
    let member = Daemon::start_reporting(&profile, &mut |_| {}).unwrap();
    let (_, member_device) =
        tilo_identity::trusted_device::current(&member.workspace().unwrap()).unwrap();
    let operator = SigningKey::from_bytes(&[71; 32]);
    let shell = certificate(
        &operator,
        &SigningKey::from_bytes(&[73; 32]),
        DeviceCapabilities::primary(),
    );
    let server = run(server(&scenario.join("server"), &operator));
    let workspaces = server.workspaces().unwrap();
    let workspace = run(async {
        let created = workspaces.create(WORKSPACE_NAME).await?;
        workspaces
            .enter(
                &created.workspace,
                (&shell, &SigningKey::from_bytes(&[73; 32])),
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok::<_, String>(created.workspace)
    })
    .unwrap();
    let issued = run(invitation(
        &server,
        &workspace,
        &shell,
        Some(member_device.user_public_key),
        1,
    ));
    let joined = join(&member, &issued);
    assert_eq!(joined, workspace);
    let member_folder = member
        .joined_files_folder(&workspace)
        .expect("the member holds the joined workspace's files");

    let person_root = scenario.join("person");
    std::fs::create_dir_all(&person_root).unwrap();
    let log = person_root.join("device.log");
    let mut person = isolated_command(CLONE_TEST, &person_root)
        .env(
            PERSON_INVITATION,
            run(invitation(&server, &workspace, &shell, None, 2)),
        )
        .env(
            tilo_test_env::hang::HANG_BOUND_ENV,
            crate::device::services::tests::helper_hang_bound(),
        )
        .stdout(std::fs::File::create(&log).unwrap())
        .stderr(std::fs::File::create(person_root.join("device.err")).unwrap())
        .spawn_locked()
        .unwrap();
    let person_folder: PathBuf = isolated_home(&person_root)
        .join("Tilo")
        .join(WORKSPACE_NAME);

    let cloned = clone_like_git(&member_folder);
    wait_for_clone(&cloned, &member_folder, &person_folder, &said, &person_root);
    let said = std::fs::read_to_string(&said).unwrap_or_default();
    assert!(
        !said.contains("no longer hosted"),
        "the member's own changes were refused:\n{said}"
    );
    let _ = person.kill();
    let _ = person.wait();
    drop(member);
    run(server.shutdown());
}

const WIPED_TEST: &str = "device::take_work::files::replica::tests::\
    a_member_whose_disk_was_wiped_gets_the_workspaces_files_back";
/// The invitation the member redeems, in its own process, each time it starts.
const MEMBER_INVITATION: &str = "TILO_REPLICA_TEST_MEMBER_INVITATION";

/// The FUSE mounts still up under `root`: the member's folders, its own workspace's among them.
fn mounts_under(root: &Path) -> Vec<PathBuf> {
    let mounts = std::fs::read_to_string("/proc/self/mounts").unwrap();
    member_mounts(&mounts, root)
}

fn member_mounts(mounts: &str, root: &Path) -> Vec<PathBuf> {
    mounts
        .lines()
        .filter_map(|line| {
            let mut fields = line.split(' ');
            let _source = fields.next();
            let point = PathBuf::from(tilo_fs::fuse_session::unescape(fields.next()?));
            let kind = fields.next()?;
            (point != root && point.starts_with(root) && kind.starts_with("fuse")).then_some(point)
        })
        .collect()
}

#[test]
fn the_members_mounts_include_its_own_folder_by_its_actual_name() {
    let mounts = r"tilo /member/Tilo/Project fuse rw 0 0
tilo /member/Tilo/Pat\040Lee fuse.tilo rw 0 0
tilo /member/Tilo/Pat\134040Lee fuse rw 0 0
tilo /member2/Tilo/Project fuse rw 0 0
tmpfs /member/other tmpfs rw 0 0";
    assert_eq!(
        member_mounts(mounts, Path::new("/member")),
        [
            Path::new("/member/Tilo/Project"),
            Path::new("/member/Tilo/Pat Lee"),
            Path::new(r"/member/Tilo/Pat\040Lee"),
        ]
    );
}

/// A member killed the hard way leaves its folders mounted with no daemon behind them: an
/// owner-only mount has no unmount guardian, and the member's next start clears them. A wiped
/// disk is a computer that starts afresh, with nothing mounted: they go as a restart takes them,
/// since a folder still mounted cannot be removed (ENOTCONN).
fn unmount_as_a_restart(root: &Path) {
    for left in mounts_under(root) {
        tilo_fs::fuse_session::clear_stale_mount(&left).unwrap_or_else(|error| {
            panic!(
                "the stopped member's mount at {} stays: {error}",
                left.display()
            )
        });
    }
    let left = mounts_under(root);
    assert!(
        left.is_empty(),
        "the stopped member's mounts never went: {left:?}"
    );
}

/// Empties the disk of the device whose process runs under `root`, as a VM
/// host moved to a new disk finds it: its profile, with every workspace it
/// held, and its home, with every folder. What is left is its identity and the
/// device settings that name the relay the test reaches.
fn wipe_all_but_identity(root: &Path) {
    let environment = root.join("environment");
    for gone in [
        root.join("profile"),
        environment.join("home"),
        environment.join("state"),
        environment.join("cache"),
    ] {
        if gone.exists() {
            std::fs::remove_dir_all(&gone).unwrap_or_else(|error| {
                let mounts = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
                panic!(
                    "could not wipe {}: {error}; mounted:\n{mounts}",
                    gone.display()
                )
            });
        }
        std::fs::create_dir_all(&gone).unwrap();
    }
}

/// The member's process: this device joins with `invitation` and holds the
/// workspace's files until the test stops it.
fn serve_as_member(invitation: &std::ffi::OsStr) -> ! {
    let _ = tracing_subscriber::fmt()
        .with_env_filter("warn,tilo_fs=info,tilo_runtime=info")
        .with_ansi(false)
        .with_writer(std::io::stderr)
        .try_init();
    let profile = isolated_root(WIPED_TEST).unwrap();
    let device = Daemon::start_reporting(&profile, &mut |_| {}).unwrap();
    let workspace = join(&device, invitation.to_str().unwrap());
    report_folder(&device, &workspace, &profile)
}

/// Writes small files across folders under `folder`, and a file large enough
/// to be kept as chunks. Answers every file it wrote, with its bytes.
fn write_tree(folder: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files = Vec::new();
    for file in 0..150_u32 {
        let dir = folder.join(format!("src/m{}", file % 12));
        std::fs::create_dir_all(&dir).unwrap();
        let length = usize::try_from(file % 5).unwrap().saturating_mul(400);
        let bytes = content(file.saturating_add(2000), length.saturating_add(500));
        let path = dir.join(format!("f{file}.rs"));
        std::fs::write(&path, &bytes).unwrap();
        files.push((path, bytes));
    }
    let large = content(2999, 3 * 1024 * 1024);
    std::fs::write(folder.join("build.bin"), &large).unwrap();
    files.push((folder.join("build.bin"), large));
    files
}

/// Wait until every file of `files` holds its bytes, failing, once the test
/// that `started` then has run as long as it may, with how many do not, what
/// `folder` holds, and what the member `said`.
fn wait_for_files(
    files: &[(PathBuf, Vec<u8>)],
    folder: &Path,
    started: std::time::Instant,
    said: &dyn Fn() -> String,
) {
    let bound = tilo_test_env::hang_bound().saturating_sub(WAIT_LEAD);
    loop {
        let mounted = tilo_fs::fuse_session::is_mounted(folder);
        let missing: Vec<_> = files
            .iter()
            .filter_map(|(path, bytes)| {
                let held = std::fs::read(path);
                (!held.as_ref().is_ok_and(|held| held == bytes)).then(|| {
                    (
                        path.strip_prefix(folder).unwrap(),
                        held.map(|held| held.len()),
                    )
                })
            })
            .collect();
        if mounted && missing.is_empty() {
            return;
        }
        assert!(
            started.elapsed() <= bound,
            "{} of the {} files differ, first path and read result {:?}, mounted={mounted}, folder bytes={}\nthe member:\n{}",
            missing.len(),
            files.len(),
            missing.first(),
            bytes_under(folder),
            said(),
        );
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Only the host's own disk, with no route to ask another device for missing content.
struct HostedFiles(std::sync::Arc<tilo_content::WorkspaceStores>);

impl ContentShelf for HostedFiles {
    fn read(&self, scope: &ContentScope, hash: &str) -> Option<Vec<u8>> {
        if scope.app != fs_protocol::tree::FILES_APP {
            return None;
        }
        self.0.get(&scope.workspace).ok()?.read(hash)
    }

    fn keep(&self, _: &ContentScope, _: &str, _: &[u8]) -> Result<(), String> {
        Err("the retention check is read only".to_owned())
    }
}

/// A content push can finish before the tree that names it. Read every path from the
/// server's own tree and every referenced blob from its own store before losing the writer.
fn wait_until_kept(
    server: &crate::device::keep::server::Server,
    workspace: &str,
    expected: &[(&Path, &[u8])],
    started: std::time::Instant,
    said: &dyn Fn() -> String,
) {
    use tilo_workspace_service::workspaces::RecordRead;
    let written = expected
        .iter()
        .map(|(_, bytes)| u64::try_from(bytes.len()).unwrap())
        .fold(0, u64::saturating_add);
    let workspaces = server.workspaces().unwrap();
    let stores = server.content();
    let kept = stores.dir().join(workspace);
    let store = stores.get(workspace).unwrap();
    let id = collab_types::WorkspaceId::parse(workspace).unwrap();
    let local = tilo_workspace_service::files::OpenedFiles::new(
        workspaces.clone(),
        std::sync::Arc::new(HostedFiles(stores)),
    );
    let bound = tilo_test_env::hang_bound().saturating_sub(WAIT_LEAD);
    loop {
        let held = workspaces.content_held(workspace);
        let bytes = bytes_under(&kept);
        let result = if bytes >= written && held.held >= expected.len() && held.going == 0 {
            read_tree(|record| {
                match run(workspaces.resource_document_after(
                    workspace,
                    fs_protocol::tree::FILES_APP,
                    record,
                    &[],
                )) {
                    Ok(RecordRead::Kept(Some(saved))) => Ok(saved.into_bytes()),
                    Ok(RecordRead::Kept(None)) => Err("no tree record visible on the host"),
                    Ok(RecordRead::Arriving) => Err("a tree record is still arriving"),
                    Err(_) => Err("the host could not read a tree record"),
                }
            })
            .map_err(String::from)
            .and_then(|tree| {
                referenced_files(&tree, &store, expected, &|hash| {
                    local.content(id, hash).ok()
                })
            })
        } else {
            Err("content is still arriving".to_owned())
        };
        if result.is_ok() {
            return;
        }
        assert!(
            started.elapsed() <= bound,
            "server: {result:?}, {bytes} of {written} bytes, {} addresses held, {} arriving, {} files expected\n{}",
            held.held,
            held.going,
            expected.len(),
            said(),
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn referenced_files(
    tree: &fs_protocol::tree::Tree,
    store: &tilo_content::ContentStore,
    expected: &[(&Path, &[u8])],
    open: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Result<(), String> {
    let files = fs_protocol::tree::live_files(tree);
    for &(path, bytes) in expected {
        let size = u64::try_from(bytes.len()).unwrap();
        let name = path.display();
        let file = files
            .iter()
            .find(|file| Path::new(&file.path) == path)
            .ok_or_else(|| format!("the tree lacks {name}"))?;
        if file.node.size != size {
            return Err(format!(
                "{name} has size {}, expected {size}",
                file.node.size
            ));
        }
        let hash = file
            .node
            .hash
            .as_deref()
            .ok_or_else(|| format!("no address for {name}"))?;
        let stored = store
            .read(hash)
            .ok_or_else(|| format!("no readable content for {name}"))?;
        if fs_content::begins_manifest(&stored) {
            let manifest = fs_content::Manifest::decode(&stored)
                .map_err(|_| format!("invalid manifest for {name}"))?;
            if manifest.total_len() != size {
                return Err(format!(
                    "{name} manifest size {}, expected {size}",
                    manifest.total_len()
                ));
            }
            for (index, chunk) in manifest.chunks().iter().enumerate() {
                let needed = manifest.stored_len(chunk);
                let actual = store
                    .read(&hex::encode(chunk.hash))
                    .map(|part| u64::try_from(part.len()).unwrap());
                if actual != Some(needed) {
                    return Err(format!(
                        "{name} chunk {index} expected {needed} bytes, found {actual:?}"
                    ));
                }
            }
        }
        let read = open(hash).ok_or_else(|| format!("cannot open {name} on the host"))?;
        if read != bytes {
            return Err(format!(
                "{name} content differs, expected {size} bytes, found {}",
                read.len()
            ));
        }
    }
    Ok(())
}

#[test]
fn stored_bytes_do_not_establish_that_the_tree_and_its_content_arrived() {
    use fs_protocol::tree::{Placing, ROOT_ID, Tree, place};
    let dir = tempfile::tempdir().unwrap();
    let store = tilo_content::ContentStore::in_dir(dir.path());
    let bytes = content(12, 3 * 1024 * 1024);
    let size = u64::try_from(bytes.len()).unwrap();
    let path = Path::new("out/build.bin");
    let expected = [(path, bytes.as_slice())];
    let check = |tree: &Tree, store: &tilo_content::ContentStore, files: &[(&Path, &[u8])]| {
        referenced_files(tree, store, files, &|address| {
            fs_content::whole(store.read(address)?, size, |hash| {
                store.read(&hex::encode(hash))
            })
        })
    };
    // Even the whole file sitting in the store does not supply its missing name or chunks.
    let raw = store.put_public(&bytes).unwrap();
    assert!(bytes_under(dir.path()) >= size);
    let mut tree = Tree::default();
    assert!(check(&tree, &store, &expected).is_err());

    let (manifest, _) = fs_content::build(&bytes, None);
    let address = store.put_public(&manifest.encode()).unwrap();
    let mut doc = automerge::AutoCommit::new();
    let out = place(
        (&mut doc, 1),
        &mut tree,
        ROOT_ID,
        "out",
        Placing::Folder,
        (1, "writer"),
    )
    .unwrap();
    place(
        (&mut doc, 1),
        &mut tree,
        &out.id,
        "build.bin",
        Placing::File {
            hash: &address,
            size,
        },
        (2, "writer"),
    )
    .unwrap();
    let saved = doc.save();
    let tree = Tree::of_document(&saved).unwrap();
    assert!(manifest.chunks().len() > 1);
    for (index, chunk) in manifest.chunks().iter().enumerate() {
        let range = manifest.chunk_range(index).unwrap();
        let piece =
            &bytes[usize::try_from(range.start).unwrap()..usize::try_from(range.end).unwrap()];
        if index == manifest.chunks().len().saturating_sub(1) {
            let missing = check(&tree, &store, &expected).unwrap_err();
            assert!(missing.contains(&format!("chunk {index} ")));
        }
        assert_eq!(store.put_public(piece).unwrap(), hex::encode(chunk.hash));
    }
    drop(store);
    let store = tilo_content::ContentStore::in_dir(dir.path());
    check(&tree, &store, &expected).unwrap();
    assert!(check(&tree, &store, &[(Path::new("build.bin"), &bytes)]).is_err());
    let wrong = content(13, bytes.len());
    assert!(check(&tree, &store, &[(path, &wrong)]).is_err());
    let mut tree = tree;
    let node = tree
        .nodes
        .values_mut()
        .find(|node| node.hash.is_some())
        .unwrap();
    node.hash = Some(raw);
    check(&tree, &store, &expected).unwrap();
    assert!(check(&tree, &store, &[(path, &wrong)]).is_err());
    let whole = fs_content::whole(store.read(&address).unwrap(), size, |hash| {
        store.read(&hex::encode(hash))
    });
    assert_eq!(whole.as_ref(), Some(&bytes));
}

/// A member whose disk was wiped, a VM host that moved to a new disk with its
/// identity alone, holds the workspace's files again in its folder: every
/// file the workspace holds, with its bytes, though nothing on its disk
/// remembers them and the workspace's tree names this very device as the
/// writer of each.
#[test]
fn a_member_whose_disk_was_wiped_gets_the_workspaces_files_back() {
    require_fuse!();
    if let Some(invitation) = std::env::var_os(MEMBER_INVITATION) {
        serve_as_member(&invitation);
    }
    let Some(profile) = isolated_root(WIPED_TEST) else {
        return;
    };
    let scenario = profile.parent().unwrap().to_path_buf();
    let operator = SigningKey::from_bytes(&[81; 32]);
    let shell = certificate(
        &operator,
        &SigningKey::from_bytes(&[83; 32]),
        DeviceCapabilities::primary(),
    );
    let state = scenario.join("server");
    let server = run(server(&state, &operator));
    let workspaces = server.workspaces().unwrap();
    let workspace = run(async {
        let created = workspaces.create(WORKSPACE_NAME).await?;
        workspaces
            .enter(
                &created.workspace,
                (&shell, &SigningKey::from_bytes(&[83; 32])),
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok::<_, String>(created.workspace)
    })
    .unwrap();

    // The member, a device of its own, joins and holds the workspace's files.
    let member_root = scenario.join("member");
    std::fs::create_dir_all(&member_root).unwrap();
    let start = |request: u8, run_name: &str| {
        isolated_command(WIPED_TEST, &member_root)
            .env(
                MEMBER_INVITATION,
                run(invitation(&server, &workspace, &shell, None, request)),
            )
            .env(
                tilo_test_env::hang::HANG_BOUND_ENV,
                crate::device::services::tests::helper_hang_bound(),
            )
            .stdout(std::fs::File::create(member_root.join(format!("{run_name}.log"))).unwrap())
            .stderr(std::fs::File::create(member_root.join(format!("{run_name}.err"))).unwrap())
            .spawn_locked()
            .unwrap()
    };
    let said = |run_name: &str| {
        std::fs::read_to_string(member_root.join(format!("{run_name}.err"))).unwrap_or_default()
    };
    let folder = isolated_home(&member_root)
        .join("Tilo")
        .join(WORKSPACE_NAME);
    let mut first = start(1, "first");
    let started = std::time::Instant::now();
    let bound = tilo_test_env::hang_bound().saturating_sub(WAIT_LEAD);
    // The workspace's files are shown once the folder is mounted.
    while !tilo_fs::fuse_session::is_mounted(&folder) {
        assert!(
            started.elapsed() <= bound,
            "the member never showed the workspace's files:\n{}",
            said("first")
        );
        std::thread::sleep(Duration::from_millis(100));
    }

    // A tree of files written on the member reaches the server whole.
    let written_files = write_tree(&folder);
    let expected: Vec<_> = written_files
        .iter()
        .map(|(path, bytes)| (path.strip_prefix(&folder).unwrap(), bytes.as_slice()))
        .collect();
    wait_until_kept(&server, &workspace, &expected, started, &|| said("first"));
    let _ = first.kill();
    let _ = first.wait();
    eprintln!("the server kept the tree after {:?}", started.elapsed());

    unmount_as_a_restart(&member_root);

    // The member's disk is wiped; it starts again with its identity alone and
    // takes part in the workspace again.
    wipe_all_but_identity(&member_root);
    let mut second = start(2, "second");
    wait_for_files(&written_files, &folder, started, &|| said("second"));
    let _ = second.kill();
    let _ = second.wait();
    run(server.shutdown());
}

/// The Files tree the workspace founded on `daemon` keeps, its own record and every chunk it
/// lists: `None` until it keeps the tree's record.
fn kept_tree(daemon: &Daemon) -> Option<fs_protocol::tree::Tree> {
    let workspace = collab_types::WorkspaceId::parse(&daemon.workspace().ok()?)?;
    read_tree(|record| {
        daemon
            .serving()
            .test_kept_document(workspace, tilo_fs::tree_sync::FILES_APP, record)
            .map_err(|_| "the daemon could not read a tree record")
    })
    .ok()
}

fn read_tree(
    read: impl Fn(&str) -> Result<Vec<u8>, &'static str>,
) -> Result<fs_protocol::tree::Tree, &'static str> {
    let load = |record: &str| {
        automerge::AutoCommit::load(&read(record)?).map_err(|_| "invalid tree record")
    };
    let index = load(&fs_protocol::tree::document_id())?;
    let mut chunks = fs_protocol::TreeChunks::default();
    chunks.read_index(&index);
    for chunk in chunks.listed() {
        let record = fs_protocol::tree::chunk_record(&index, chunk);
        chunks.read_chunk(chunk, &load(&record)?);
    }
    Ok(chunks.tree())
}

/// Wait until `daemon`'s workspace keeps, in its Files tree, a file of `size` bytes with its
/// content named.
fn wait_for_kept_file(daemon: &Daemon, size: usize, what: &str) {
    let size = u64::try_from(size).unwrap();
    let started = std::time::Instant::now();
    let bound = tilo_test_env::hang_bound().saturating_sub(WAIT_LEAD);
    loop {
        let tree = kept_tree(daemon);
        if tree.as_ref().is_some_and(|tree| {
            tree.nodes
                .values()
                .any(|node| node.size == size && node.hash.is_some())
        }) {
            return;
        }
        assert!(
            started.elapsed() <= bound,
            "{what}: the tree holds {tree:?}; the folder's sync says {:?}",
            daemon.joined_files_status(&daemon.workspace().unwrap())
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// A computer with no login keeps the person's files in the workspace founded on it, as Tilo
/// with no server does: its folder shows them, and a file written there is the workspace's, so
/// it comes back though the folder and everything the folder's sync kept are gone.
#[test]
fn a_computer_with_no_login_keeps_its_files_in_the_workspace_founded_on_it() {
    require_fuse!();
    let Some(profile) = isolated_root(FOUNDED_TEST) else {
        return;
    };
    let folder = super::super::folder_in(
        &isolated_home(profile.parent().unwrap()),
        &crate::device::first_workspace::founded_name(),
    );
    let written = content(77, 200_000);
    {
        let daemon = Daemon::start_reporting(&profile, &mut |_| {}).unwrap();
        assert_eq!(
            daemon.joined_files_folder(&daemon.workspace().unwrap()),
            Some(folder.clone()),
            "the founded workspace's files are shown at its folder"
        );
        std::fs::write(folder.join("notes.bin"), &written).unwrap();
        wait_for_kept_file(
            &daemon,
            written.len(),
            "the file reaches the workspace's tree",
        );
    }
    std::fs::remove_dir_all(&folder).unwrap();
    std::fs::remove_dir_all(profile.join("files")).unwrap();
    let daemon = Daemon::start_reporting(&profile, &mut |_| {}).unwrap();
    wait_for_file(
        &folder.join("notes.bin"),
        &written,
        "the workspace's file is in its folder again",
        &profile.join("none.log"),
    );
    drop(daemon);
}

/// Delay outbound reads until the next service opens the same store. Local writes still
/// go through the normal Files shelf. This makes shutdown before a host answer deterministic.
struct BeforeRestart(tilo_workspace_service::files::StoreShelf);

impl ContentShelf for BeforeRestart {
    fn read(&self, _: &ContentScope, _: &str) -> Option<Vec<u8>> {
        None
    }
    fn keep(&self, scope: &ContentScope, hash: &str, bytes: &[u8]) -> Result<(), String> {
        self.0.keep(scope, hash, bytes)
    }
}

/// Use the same content offers and workspace change as a file write, with the
/// multi-part representation a Files folder hands to its workspace.
fn offer_build(
    copies: &tilo_workspace_service::workspaces::Workspaces,
    route: &tilo_workspace_service::content::RouteContent,
    id: collab_types::WorkspaceId,
    bytes: &[u8],
) -> (String, usize) {
    use tilo_workspace_service::content::CrdtRoute;
    let scope = CrdtRoute::app(fs_protocol::tree::FILES_APP, id.to_string());
    write_build(copies, id, bytes, false, |hash, bytes| {
        route.offer(&scope, hash, bytes).unwrap();
    })
}

fn write_build(
    copies: &tilo_workspace_service::workspaces::Workspaces,
    id: collab_types::WorkspaceId,
    bytes: &[u8],
    replace: bool,
    keep: impl Fn(&str, &[u8]),
) -> (String, usize) {
    let (manifest, _) = fs_content::build(bytes, None);
    assert!(manifest.chunks().len() > 1);
    for (index, chunk) in manifest.chunks().iter().enumerate() {
        let range = manifest.chunk_range(index).unwrap();
        let part =
            &bytes[usize::try_from(range.start).unwrap()..usize::try_from(range.end).unwrap()];
        keep(&hex::encode(chunk.hash), part);
    }
    let encoded = manifest.encode();
    let address = tilo_content::hash_bytes(&encoded);
    keep(&address, &encoded);
    tilo_rt::part()
        .handle()
        .block_on(copies.puts().change(id, None, &mut |tree| {
            tree.write_file(
                "out",
                "build.bin",
                (&address, manifest.total_len()),
                replace,
                tilo_clock::unix_now_ms(),
            )
            .map(|_| serde_json::Value::Null)
        }))
        .unwrap();
    (address, manifest.chunks().len())
}

fn caught_up(
    copies: &tilo_workspace_service::workspaces::Workspaces,
    id: collab_types::WorkspaceId,
) {
    let mut progress = copies.member_caught_up(id).unwrap();
    run(async {
        progress.wait_for(|ready| *ready).await.unwrap();
    });
}

#[test]
fn a_restarted_writer_waits_for_the_host_to_keep_its_files() {
    use crate::device::workspaces::ServiceWorkspaces;
    use std::sync::Arc;
    use tilo_workspace_service::files::{Paths, StoreShelf};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (server, workspace, shell) = hosted_project(root);
    let address = tilo_server_client::ServerAddress::at(server.node_addr());
    let (key, cert) = tilo_workspace_service::workspaces::fixtures::laptop(76);
    let start = || {
        run(ServiceWorkspaces::open_for_test(
            &root.join("writer"),
            &key,
            &cert,
            &address,
        ))
        .unwrap()
    };
    let disk = || Arc::new(run(tilo_fs::ContentStore::open(&root.join("content"))).unwrap());
    let bytes = content(12, 3 * 1024 * 1024);
    let discarded = content(11, 300_000);
    let removed = tilo_content::hash_bytes(&discarded);
    let kept = server.content().get(&workspace).unwrap();
    let path = "out/build.bin";
    let writer = start();
    let join = run(invitation(
        &server,
        &workspace,
        &shell,
        Some(cert.user_public_key),
        1,
    ));
    let id = run(writer.copies().join_member(&join)).unwrap();
    caught_up(writer.copies(), id);
    let store = disk();
    let route = crate::device::content::record_content_on(
        &writer,
        Arc::new(BeforeRestart(StoreShelf(Arc::clone(&store)))),
    );
    let (hash, chunks) = offer_build(writer.copies(), &route, id, &bytes);
    let paths = Paths::new(
        writer.copies().clone(),
        Some(route),
        tilo_rt::part().handle().clone(),
    );
    paths.write(&workspace, "gone", &discarded, false).unwrap();
    paths.trash(&workspace, "gone").unwrap();
    assert_eq!(
        writer.copies().content_going(&workspace),
        chunks.saturating_add(2)
    );
    drop(paths);
    run(writer.shutdown());
    drop(writer);
    run(store.shutdown()).unwrap();
    drop(store);
    assert!(kept.read(&hash).is_none());

    let writer = start();
    let store = disk();
    check_reopened_build(&store, &hash, &bytes);
    assert!(writer.copies().content_going(&workspace) > 0);
    let route = crate::device::content::record_content_on(
        &writer,
        Arc::new(StoreShelf(Arc::clone(&store))),
    );
    // The replica may still have read a blob just before the file was trashed.
    // Re-offering it cannot promote an unanswered retry to a new live write.
    let scope = tilo_workspace_service::content::CrdtRoute::app(
        fs_protocol::tree::FILES_APP,
        workspace.clone(),
    );
    route.offer(&scope, &removed, &discarded).unwrap();
    let sync = run(tilo_workspace_service::files::start(
        writer.copies(),
        id,
        &root.join("tree"),
        cert.device_public_key,
        Some(Arc::clone(&store)),
        Some(route),
    ))
    .unwrap();
    let started = std::time::Instant::now();
    wait_for_confirmed_sync(&sync, &kept, &hash, &bytes, started);
    drop(sync);
    run(writer.shutdown());
    drop(writer);
    run(store.shutdown()).unwrap();
    drop(store);
    wait_until_kept(
        &server,
        &workspace,
        &[(Path::new(path), &bytes)],
        started,
        &String::new,
    );
    assert!(kept.read(&removed).is_none());
    check_finished_transfer(&start, &workspace, &disk);
    read_after_restart(&server, &workspace, &shell, root, path, &bytes);
    run(server.shutdown());
}

fn check_reopened_build(store: &tilo_fs::ContentStore, hash: &str, bytes: &[u8]) {
    let root_bytes = store.local_now(hash.parse().unwrap()).unwrap();
    let whole = fs_content::whole(
        root_bytes.to_vec(),
        u64::try_from(bytes.len()).unwrap(),
        |part| {
            store
                .local_now(iroh_blobs::Hash::from(*part))
                .map(|bytes| bytes.to_vec())
        },
    );
    assert!(
        whole.is_some_and(|read| read == bytes),
        "the reopened file differs"
    );
}

fn check_finished_transfer(
    start: &dyn Fn() -> std::sync::Arc<crate::device::workspaces::ServiceWorkspaces>,
    workspace: &str,
    disk: &dyn Fn() -> std::sync::Arc<tilo_fs::ContentStore>,
) {
    use std::sync::Arc;
    use tilo_workspace_service::files::{Paths, StoreShelf};
    let writer = start();
    assert_eq!(writer.copies().content_going(workspace), 0);
    let log = writer
        .copies()
        .dir()
        .join(format!("{workspace}.files-pending"));
    // The log was readable on open, but the next atomic update cannot replace a
    // directory. Restoring the previous valid file must not hide an accepted edit.
    let id = collab_types::WorkspaceId::parse(workspace).unwrap();
    caught_up(writer.copies(), id);
    let store = disk();
    let route = crate::device::content::record_content_on(
        &writer,
        Arc::new(BeforeRestart(StoreShelf(Arc::clone(&store)))),
    );
    let paths = Paths::new(
        writer.copies().clone(),
        Some(route),
        tilo_rt::part().handle().clone(),
    );
    let previous = log.with_extension("previous");
    std::fs::rename(&log, &previous).unwrap();
    std::fs::create_dir(&log).unwrap();
    let edit = paths.write(workspace, "out/build.bin", b"unrecorded replacement", true);
    std::fs::remove_dir(&log).unwrap();
    std::fs::rename(previous, &log).unwrap();
    assert!(edit.unwrap_err().contains("pending transfer"));
    assert!(writer.copies().content_going(workspace) > 0);
    drop(paths);
    run(writer.shutdown());
    drop(writer);
    run(store.shutdown()).unwrap();
    drop(store);
    let reopened = start();
    caught_up(reopened.copies(), id);
    assert_eq!(reopened.copies().content_going(workspace), 0);
    let store = disk();
    let route = crate::device::content::record_content_on(
        &reopened,
        Arc::new(StoreShelf(Arc::clone(&store))),
    );
    let paths = Paths::new(
        reopened.copies().clone(),
        Some(route),
        tilo_rt::part().handle().clone(),
    );
    let previous = content(12, 3 * 1024 * 1024);
    assert!(
        paths
            .read(workspace, "out/build.bin")
            .unwrap()
            .eq(&previous)
    );
    drop(paths);
    run(reopened.shutdown());
    drop(reopened);
    run(store.shutdown()).unwrap();
    drop(store);
    // The header of a different or damaged log cannot certify completion.
    let cleared = std::fs::read(&log).unwrap();
    assert_eq!(cleared.len(), 40);
    let mut wrong = cleared.clone();
    *wrong.first_mut().unwrap() ^= 1;
    std::fs::write(&log, &wrong).unwrap();
    let mismatched = start();
    assert!(mismatched.copies().content_going(workspace) > 0);
    run(mismatched.shutdown());
    drop(mismatched);
    assert_eq!(std::fs::read(&log).unwrap(), wrong);
    std::fs::write(&log, cleared).unwrap();
    // A torn transfer log must not be mistaken for an acknowledgement of every push.
    std::fs::OpenOptions::new()
        .write(true)
        .open(&log)
        .unwrap()
        .set_len(7)
        .unwrap();
    let interrupted = start();
    assert!(interrupted.copies().content_going(workspace) > 0);
    run(interrupted.shutdown());
    drop(interrupted);
}

fn read_after_restart(
    server: &crate::device::keep::server::Server,
    workspace: &str,
    shell: &DeviceCert,
    root: &Path,
    path: &str,
    bytes: &[u8],
) {
    use crate::device::workspaces::ServiceWorkspaces;
    use std::sync::Arc;
    use tilo_workspace_service::files::{Paths, StoreShelf};
    let id = collab_types::WorkspaceId::parse(workspace).unwrap();
    let reader = run(ServiceWorkspaces::test_of_person());
    let offer = run(invitation(server, workspace, shell, None, 2));
    assert_eq!(run(reader.0.copies().join_member(&offer)).unwrap(), id);
    caught_up(reader.0.copies(), id);
    let local = Arc::new(run(tilo_fs::ContentStore::open(&root.join("reader"))).unwrap());
    let route = crate::device::content::record_content_on(
        &reader.0,
        Arc::new(StoreShelf(Arc::clone(&local))),
    );
    let paths = Paths::new(
        reader.0.copies().clone(),
        Some(route),
        tilo_rt::part().handle().clone(),
    );
    assert_eq!(paths.stat(workspace, path).unwrap().unwrap().path, path);
    let read = paths.read(workspace, path).unwrap();
    assert!(
        read.as_slice().eq(bytes),
        "the reader received different bytes"
    );
    assert!(paths.stat(workspace, "gone").unwrap().is_none());
    drop(paths);
    run(reader.0.shutdown());
    run(local.shutdown()).unwrap();
}

fn wait_for_confirmed_sync(
    sync: &tilo_fs::tree_sync::TreeSync,
    kept: &tilo_content::ContentStore,
    hash: &str,
    bytes: &[u8],
    started: std::time::Instant,
) {
    loop {
        let status = tilo_fs::tree_sync::TreeSync::status(sync);
        if status.state == tilo_fs::tree_sync::FolderState::InSync {
            assert_eq!(status.host_lacks, Some(0));
            assert!(
                kept.read(hash)
                    .and_then(|manifest| fs_content::whole(
                        manifest,
                        u64::try_from(bytes.len()).unwrap(),
                        |part| kept.read(&hex::encode(part))
                    ))
                    .as_deref()
                    == Some(bytes),
                "InSync before the host kept the file"
            );
            break;
        }
        assert!(
            started.elapsed() < tilo_test_env::hang_bound().saturating_sub(WAIT_LEAD),
            "waiting for the host: {:?}, missing {:?}, files {}, manifest present {}",
            status.state,
            status.host_lacks,
            status.files,
            kept.read(hash).is_some()
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// The production folder adapter has not yet read its first manifest. A newer save
/// of that file and a different file both need to survive losing the adapter.
#[test]
fn dropping_a_folder_with_a_blocked_read_preserves_the_latest_versions() {
    use crate::device::workspaces::ServiceWorkspaces;
    use std::sync::Arc;
    use tilo_workspace_service::files::StoreShelf;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (server, workspace, shell) = hosted_project(root);
    let address = tilo_server_client::ServerAddress::at(server.node_addr());
    let (key, cert) = tilo_workspace_service::workspaces::fixtures::laptop(79);
    let start = || {
        run(ServiceWorkspaces::open_for_test(
            &root.join("writer"),
            &key,
            &cert,
            &address,
        ))
        .unwrap()
    };
    let disk = || Arc::new(run(tilo_fs::ContentStore::open(&root.join("content"))).unwrap());
    let writer = start();
    let join = run(invitation(
        &server,
        &workspace,
        &shell,
        Some(cert.user_public_key),
        1,
    ));
    let id = run(writer.copies().join_member(&join)).unwrap();
    caught_up(writer.copies(), id);
    let store = disk();
    let build = content(73, 3 * 1024 * 1024);
    let other = content(74, 300_000);
    let old = content(72, 300_000);
    let kept = server.content().get(&workspace).unwrap();
    let hash = block_folder_reader(&writer, id, &store, &old, &build, &other, &kept);
    assert!(writer.copies().content_going(&workspace) >= 2);
    run(writer.shutdown());
    drop(writer);
    run(store.shutdown()).unwrap();
    drop(store);
    assert!(kept.read(&tilo_content::hash_bytes(&other)).is_none());
    let writer = start();
    let store = disk();
    check_reopened_build(&store, &hash, &build);
    assert!(writer.copies().content_going(&workspace) >= 2);
    let route = crate::device::content::record_content_on(
        &writer,
        Arc::new(StoreShelf(Arc::clone(&store))),
    );
    let sync = run(tilo_workspace_service::files::start(
        writer.copies(),
        id,
        &root.join("tree"),
        cert.device_public_key,
        Some(Arc::clone(&store)),
        Some(route),
    ))
    .unwrap();
    let started = std::time::Instant::now();
    wait_for_confirmed_sync(&sync, &kept, &hash, &build, started);
    assert!(
        kept.read(&tilo_content::hash_bytes(&other))
            .is_some_and(|bytes| bytes == other)
    );
    assert!(kept.read(&tilo_content::hash_bytes(&old)).is_none());
    drop(sync);
    run(writer.shutdown());
    drop(writer);
    run(store.shutdown()).unwrap();
    drop(store);
    wait_until_kept(
        &server,
        &workspace,
        &[
            (Path::new("out/build.bin"), &build),
            (Path::new("report.txt"), &other),
        ],
        started,
        &String::new,
    );
    read_after_restart(&server, &workspace, &shell, root, "out/build.bin", &build);
    run(server.shutdown());
}

fn block_folder_reader(
    writer: &std::sync::Arc<crate::device::workspaces::ServiceWorkspaces>,
    id: collab_types::WorkspaceId,
    store: &std::sync::Arc<tilo_fs::ContentStore>,
    old: &[u8],
    build: &[u8],
    other: &[u8],
    kept: &tilo_content::ContentStore,
) -> String {
    use std::sync::{Arc, Mutex, mpsc};
    use tilo_workspace_service::files::{StoreShelf, WrittenPushes};
    let copies = writer.copies();
    let workspace = id.to_string();
    let shelf = Arc::new(StoreShelf(Arc::clone(store)));
    let route = crate::device::content::record_content_on(writer, shelf.clone());
    let (began, reading) = mpsc::channel();
    let (finish, blocked) = mpsc::channel();
    let blocked = Mutex::new(blocked);
    let source = Arc::clone(store);
    let folder = WrittenPushes::start(
        copies.clone(),
        id,
        Arc::new(move |version| {
            began.send(()).unwrap();
            blocked.lock().unwrap().recv().unwrap();
            source.local_now(version).map(|bytes| bytes.to_vec())
        }),
    );
    let scope = ContentScope {
        workspace,
        app: fs_protocol::tree::FILES_APP.to_owned(),
    };
    let write = |directory: &str, name: &str, bytes: &[u8], inode| {
        let hash = tilo_content::hash_bytes(bytes);
        shelf.keep(&scope, &hash, bytes).unwrap();
        tilo_rt::part()
            .handle()
            .block_on(copies.puts().change(id, None, &mut |tree| {
                tree.write_file(
                    directory,
                    name,
                    (&hash, u64::try_from(bytes.len()).unwrap()),
                    false,
                    tilo_clock::unix_now_ms(),
                )
                .map(|_| serde_json::Value::Null)
            }))
            .unwrap();
        folder.wrote(inode, iroh_blobs::Hash::new(bytes));
    };
    write("out", "build.bin", old, 1);
    reading.recv_timeout(Duration::from_secs(10)).unwrap();
    let (address, _) = write_build(copies, id, build, true, |hash, bytes| {
        shelf.keep(&scope, hash, bytes).unwrap();
    });
    folder.wrote(1, address.parse().unwrap());
    write("", "report.txt", other, 2);
    // The replica's other keeper can offer the manifest while its chunks still
    // wait. Even a genuine host answer for that address must leave the rest due.
    let manifest = store.local_now(address.parse().unwrap()).unwrap();
    route
        .offer(
            &tilo_workspace_service::content::CrdtRoute::app(
                fs_protocol::tree::FILES_APP,
                id.to_string(),
            ),
            &address,
            &manifest,
        )
        .unwrap();
    let started = std::time::Instant::now();
    while copies
        .going_now(&scope.workspace)
        .any(std::slice::from_ref(&address))
    {
        assert!(started.elapsed() < Duration::from_secs(15));
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        kept.read(&address)
            .is_some_and(|bytes| bytes.as_slice() == manifest.as_ref())
    );
    drop(folder);
    finish.send(()).unwrap();
    address
}

/// The folder installed the version before notifying the service. Unlike a
/// failed typed write, a failed handoff cannot undo that publication.
#[test]
fn a_failed_version_log_stays_pending_on_restart() {
    use crate::device::workspaces::ServiceWorkspaces;
    use std::sync::Arc;
    use tilo_workspace_service::files::StoreShelf;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (server, workspace, shell) = hosted_project(root);
    let endpoint = tilo_server_client::ServerAddress::at(server.node_addr());
    let (key, cert) = tilo_workspace_service::workspaces::fixtures::laptop(79);
    let start = || {
        run(ServiceWorkspaces::open_for_test(
            &root.join("writer"),
            &key,
            &cert,
            &endpoint,
        ))
        .unwrap()
    };
    let disk = || Arc::new(run(tilo_fs::ContentStore::open(&root.join("content"))).unwrap());
    let writer = start();
    let join = run(invitation(
        &server,
        &workspace,
        &shell,
        Some(cert.user_public_key),
        1,
    ));
    let id = run(writer.copies().join_member(&join)).unwrap();
    caught_up(writer.copies(), id);
    let store = disk();
    let build = content(73, 3 * 1024 * 1024);

    let copies = writer.copies();
    let local = Arc::new(StoreShelf(Arc::clone(&store)));
    let scope = ContentScope {
        workspace: workspace.clone(),
        app: fs_protocol::tree::FILES_APP.to_owned(),
    };
    let (manifest, _) = write_build(copies, id, &build, false, |hash, bytes| {
        local.keep(&scope, hash, bytes).unwrap();
    });
    let log = copies.dir().join(format!("{workspace}.files-pending"));
    assert!(!log.exists());
    std::fs::create_dir(&log).unwrap();
    let folder =
        tilo_workspace_service::files::WrittenPushes::start(copies.clone(), id, Arc::new(|_| None));
    folder.wrote(1, manifest.parse().unwrap());
    assert!(copies.content_going(&workspace) > 0);
    drop(folder);
    run(writer.shutdown());
    drop(writer);
    drop(local);
    run(store.shutdown()).unwrap();
    drop(store);
    std::fs::remove_dir(&log).unwrap();
    let writer = start();
    caught_up(writer.copies(), id);
    let store = disk();
    check_reopened_build(&store, &manifest, &build);
    let kept = server.content().get(&workspace).unwrap();
    assert!(kept.read(&manifest).is_none());
    let pending = writer.copies().content_going(&workspace);
    assert!(pending > 0, "restart forgot the accepted version");
    let route = crate::device::content::record_content_on(
        &writer,
        Arc::new(StoreShelf(Arc::clone(&store))),
    );
    let sync = run(tilo_workspace_service::files::start(
        writer.copies(),
        id,
        &root.join("tree"),
        cert.device_public_key,
        Some(Arc::clone(&store)),
        Some(route),
    ))
    .unwrap();
    let started = std::time::Instant::now();
    wait_for_confirmed_sync(&sync, &kept, &manifest, &build, started);
    drop(sync);
    run(writer.shutdown());
    drop(writer);
    run(store.shutdown()).unwrap();
    drop(store);
    wait_until_kept(
        &server,
        &workspace,
        &[(Path::new("out/build.bin"), &build)],
        started,
        &String::new,
    );
    read_after_restart(&server, &workspace, &shell, root, "out/build.bin", &build);
    run(server.shutdown());
}

/// The local save path a folder uses after staging. A failed reservation
/// must not replace a previously published version, even across a restart.
#[test]
fn a_folder_refuses_an_unrecordable_save_before_installing_it() {
    use crate::device::peer::mount;
    use crate::device::workspaces::ServiceWorkspaces;
    use std::sync::Arc;
    use tilo_workspace_service::files::StoreShelf;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (server, workspace, shell) = hosted_project(root);
    let endpoint = tilo_server_client::ServerAddress::at(server.node_addr());
    let (key, cert) = tilo_workspace_service::workspaces::fixtures::laptop(79);
    let start = || {
        run(ServiceWorkspaces::open_for_test(
            &root.join("writer"),
            &key,
            &cert,
            &endpoint,
        ))
        .unwrap()
    };
    let writer = start();
    let join = run(invitation(
        &server,
        &workspace,
        &shell,
        Some(cert.user_public_key),
        1,
    ));
    let id = run(writer.copies().join_member(&join)).unwrap();
    caught_up(writer.copies(), id);
    let store = Arc::new(run(tilo_fs::ContentStore::open(&root.join("content"))).unwrap());
    let route = crate::device::content::record_content_on(
        &writer,
        Arc::new(StoreShelf(Arc::clone(&store))),
    );
    let sync = run(tilo_workspace_service::files::start(
        writer.copies(),
        id,
        &root.join("tree"),
        cert.device_public_key,
        Some(Arc::clone(&store)),
        Some(route),
    ))
    .unwrap();
    let fs = {
        let _entered = tilo_rt::part().handle().enter();
        let hydrator = Arc::new(tilo_fs::Hydrator::new(Arc::clone(&store)));
        let fs = tilo_fs::QuickFS::over(Arc::clone(&sync.namespace), hydrator)
            .with_change_journal(sync.journal())
            .with_write_stage_dir(root.join("stage"))
            .with_unsaved_store(
                tilo_fs::unsaved::UnsavedStore::open(root.join("unsaved")).unwrap(),
            );
        mount::with_pushes(fs, &mount::pushed_to_host(writer.copies(), id, &store))
    };
    let path = Path::new("saved.bin");
    let previous = content(81, 300_000);
    let refused = content(82, 3 * 1024 * 1024);
    let started = std::time::Instant::now();
    let handle = commit_folder_save(&fs, &previous);
    let verify = || {
        wait_until_kept(
            &server,
            &workspace,
            &[(path, &previous)],
            started,
            &String::new,
        );
    };
    verify();
    assert_eq!(
        run(writer
            .copies()
            .content_delivered(&workspace, Duration::from_secs(20))),
        0
    );
    let log = writer
        .copies()
        .dir()
        .join(format!("{workspace}.files-pending"));
    refuse_folder_saves(&fs, &log, path, handle, &refused);
    assert_no_replay(root);
    assert!(
        fs.read_path(path).unwrap().eq(&previous),
        "the refused save changed the previously published bytes"
    );
    drop(fs);
    drop(sync);
    run(writer.shutdown());
    drop(writer);
    run(store.shutdown()).unwrap();
    drop(store);
    let reopened = start();
    caught_up(reopened.copies(), id);
    assert_eq!(reopened.copies().content_going(&workspace), 0);
    run(reopened.shutdown());
    drop(reopened);
    check_not_offered(&server.content().get(&workspace).unwrap(), &refused);
    verify();
    read_after_restart(&server, &workspace, &shell, root, "saved.bin", &previous);
    run(server.shutdown());
}

fn check_not_offered(kept: &tilo_content::ContentStore, refused: &[u8]) {
    let (manifest, _) = fs_content::build(refused, None);
    assert!(
        kept.read(&tilo_content::hash_bytes(&manifest.encode()))
            .is_none()
    );
    assert!(kept.read(&tilo_content::hash_bytes(refused)).is_none());
    for chunk in manifest.chunks() {
        assert!(kept.read(&hex::encode(chunk.hash)).is_none());
    }
}

fn commit_folder_save(fs: &tilo_fs::QuickFS, bytes: &[u8]) -> (u64, u64) {
    let pid = std::process::id();
    let (file, handle) = fs
        .create_request(
            pid,
            tilo_fs::ROOT_INO,
            b"saved.bin",
            0o600,
            libc::O_WRONLY | libc::O_CREAT,
        )
        .unwrap();
    let ino = file.ino.0;
    assert_eq!(
        fs.write_request(ino, handle, 0, bytes).unwrap() as usize,
        bytes.len()
    );
    fs.flush_request(pid, ino).unwrap();
    (ino, handle)
}

fn assert_no_replay(root: &Path) {
    let store = tilo_fs::unsaved::UnsavedStore::open(root.join("unsaved")).unwrap();
    let (unsaved, errors) = store.load_all();
    assert!(unsaved.is_empty() && errors.is_empty());
}

fn refuse_folder_saves(
    fs: &tilo_fs::QuickFS,
    log: &Path,
    path: &Path,
    (ino, handle): (u64, u64),
    refused: &[u8],
) {
    let saved = log.with_extension("previous");
    let installed = log.with_extension("files-pending-installed");
    std::fs::rename(log, &saved).unwrap();
    std::fs::create_dir(log).unwrap();
    std::fs::create_dir(&installed).unwrap();
    // The write only stages bytes. The close must say the commit failed, and
    // neither release nor shutdown may publish the refused stage.
    assert_eq!(
        fs.write_request(ino, handle, 0, refused).unwrap() as usize,
        refused.len()
    );
    assert_eq!(fs.flush_request(std::process::id(), ino), Err(libc::EIO));
    assert_eq!(fs.release_request(ino, handle), Err(libc::EIO));
    fs.persist_all_buffers();
    let new = Path::new("never-created.bin");
    for target in [path, new] {
        assert_eq!(
            fs.apply_local_file(target, refused, tilo_clock::unix_now_ms()),
            Err(libc::EIO)
        );
    }
    assert_eq!(fs.read_path(new), Err(libc::ENOENT));
    std::fs::remove_dir(log).unwrap();
    std::fs::remove_dir(installed).unwrap();
    std::fs::rename(saved, log).unwrap();
}
