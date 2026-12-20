//! The files mount serves the workspace this device's session shows, not the one the device was
//! founded with: a session whose workspace differs from the device's own finds its files under
//! `.workspaces/<its id>`, and a file written there is the workspace's.
//!
//! The daemon is the shipped `fs serve`, run as a device runs it, with a stand-in for its device
//! daemon and for the workspace service that serves the trees. The service answers the workspace
//! the session shows, as a device's daemon keeps it in the session's record; the mount names that
//! workspace when it opens its tree.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::too_many_lines,
    reason = "a failed unwrap or index in a test is its assertion"
)]

use std::io::{self, Read as _, Seek as _, Write as _};
use std::os::unix::fs::MetadataExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use tilo_fs::tree_sync::remote::{Ask, FRAMING, Told};
use tilo_fs::tree_sync::{Reading, Wake};
use tilo_server_protocol::DocumentAnswer;
use tilo_test_env::{DiesWithTheTest as _, SpawnUnderEnvLock as _};
use tokio::net::UnixListener;

/// The workspace the session shows: a work workspace, minted on the device.
const SESSION_WORKSPACE: &str = "207953f8-1cd4-47a9-9b7e-c0c49d69934d";

/// How long the mount may take to answer as a mount.
const MOUNT_WITHIN: Duration = Duration::from_secs(60);
/// How long the workspace's folder may take to show.
const FOLDER_WITHIN: Duration = Duration::from_secs(60);

/// A certified device of a person, written under `root`, as a machine that joined leaves it.
fn certified_identity(root: &Path) -> [u8; 32] {
    use tilo_user_identity::{DeviceCapabilities, DeviceCert, sign_device_cert};
    let root_key = ed25519_dalek::SigningKey::from_bytes(&[51; 32]);
    let device = ed25519_dalek::SigningKey::from_bytes(&[52; 32]);
    let paths = tilo_device_identity::IdentityPaths::under(root);
    paths.ensure_directories().expect("identity directories");
    let person = root_key.verifying_key().to_bytes();
    tilo_device_identity::persist::write_public_key(&paths.user_pubkey, &person)
        .expect("write person");
    let mut cert = DeviceCert {
        user_public_key: person,
        device_public_key: device.verifying_key().to_bytes(),
        device_label: "fixture".into(),
        capabilities: DeviceCapabilities::primary(),
        issued_at_ns: 1,
        expires_at_ns: None,
        signature: [0; 64],
        issuer: None,
    };
    sign_device_cert(&mut cert, &root_key).expect("sign the device");
    tilo_device_identity::persist::write_device_cert(&paths.device_cert_for_user(&person), &cert)
        .expect("write the certificate");
    person
}

/// The parent polls both stand-ins alongside its bounded work. No worker is
/// spawned. Returning, timing out or unwinding drops both accept futures and
/// any accepted streams, even midway through reading a request or writing.
struct Listeners {
    device: UnixListener,
    trees: UnixListener,
}

impl Listeners {
    fn bind(device: &Path, trees: &Path) -> Self {
        Self {
            device: UnixListener::bind(device).expect("daemon socket"),
            trees: UnixListener::bind(trees).expect("trees socket"),
        }
    }

    async fn during<T>(self, hello: mpsc::Sender<String>, work: impl Future<Output = T>) -> T {
        tokio::select! {
            biased;
            result = work => result,
            () = serve_device(self.device) => panic!("device listener ended"),
            () = serve_trees(self.trees, hello) => panic!("trees listener ended"),
        }
    }
}

async fn serve_device(listener: UnixListener) {
    use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};

    let device = ed25519_dalek::SigningKey::from_bytes(&[52; 32])
        .verifying_key()
        .to_bytes();
    loop {
        let (mut stream, _) = listener.accept().await.expect("accept device request");
        let mut line = String::new();
        if !matches!(BufReader::new(&mut stream).read_line(&mut line).await, Ok(n) if n > 0) {
            continue;
        }
        let answer = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "result": {
                "content": [{"type": "text", "text": ""}],
                "structuredContent": {
                    "status": "ok",
                    "result": {"device": hex::encode(device)},
                },
            },
        });
        let _ = stream.write_all(format!("{answer}\n").as_bytes()).await;
    }
}

/// The workspace service answers the workspace the session shows and
/// serves an empty tree for it, as on a device with no local edits.
async fn serve_trees(listener: UnixListener, hello: mpsc::Sender<String>) {
    loop {
        let (mut stream, _) = listener.accept().await.expect("accept tree request");
        while let Ok(Some(asked)) = FRAMING.read_value_async::<_, Ask>(&mut stream).await {
            let told = match asked {
                Ask::Shown => Some(Told::Shown(Some(SESSION_WORKSPACE.to_owned()))),
                Ask::Hello { workspace } | Ask::HelloAt { workspace, .. } => {
                    let _ = hello.send(workspace);
                    None
                }
                Ask::Open(chunk) => Some(Told::Wake(Wake::Opened {
                    chunk,
                    answer: DocumentAnswer::Sent { frames: 0 },
                })),
                Ask::Read { id, .. } => Some(Told::Read {
                    id,
                    reading: Ok(Reading::Absent),
                }),
                Ask::Served { id, .. } => Some(Told::Served { id, served: Ok(()) }),
                Ask::Want { id, .. } => Some(Told::Content { id, bytes: None }),
                _ => None,
            };
            if let Some(told) = told
                && FRAMING.write_value_async(&mut stream, &told).await.is_err()
            {
                break;
            }
        }
    }
}

/// An outstanding read may need the daemon to die before the kernel lets the
/// client exit. Signal both before waiting for either, including on unwind.
struct Programs {
    daemon: Child,
    client: Option<Child>,
}

const CLEANUP: Duration = Duration::from_secs(5);

fn finish(child: &mut Child, within: Duration) -> io::Result<ExitStatus> {
    poll_until(within, || child.try_wait())
}

// While the parent waits, keep polling pending socket requests on this thread.
async fn while_serving<T>(
    within: Duration,
    mut poll: impl FnMut() -> io::Result<Option<T>>,
) -> io::Result<T> {
    let deadline = deadline(within);
    loop {
        match poll() {
            Ok(Some(done)) => return Ok(done),
            Err(error) if error.kind() != io::ErrorKind::Interrupted => return Err(error),
            _ => {}
        }
        tokio::time::sleep(pause(deadline)?).await;
    }
}

fn deadline(within: Duration) -> Instant {
    tilo_test_env::hang_deadline().min(
        Instant::now()
            .checked_add(within)
            .expect("fixture deadline"),
    )
}

fn pause(deadline: Instant) -> io::Result<Duration> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(io::ErrorKind::TimedOut.into());
    }
    Ok(left.min(Duration::from_millis(10)))
}

fn poll_until<T>(
    within: Duration,
    mut poll: impl FnMut() -> io::Result<Option<T>>,
) -> io::Result<T> {
    let deadline = deadline(within);
    loop {
        match poll() {
            Ok(Some(done)) => return Ok(done),
            Err(error) if error.kind() != io::ErrorKind::Interrupted => return Err(error),
            _ => {}
        }
        std::thread::sleep(pause(deadline)?);
    }
}

impl Programs {
    fn start_client(&mut self, command: &mut Command) -> io::Result<&mut Child> {
        // Linux keeps the parent-death signal on the task calling exec.
        // A libtest worker created afterwards has its own signal setting.
        command.dies_with_the_test();
        // SAFETY: this runs after the framework's pre-exec hook, on that
        // same task. Only PR_GET_PDEATHSIG and nonallocating error conversion
        // run between fork and exec.
        unsafe {
            command.pre_exec(|| {
                if rustix::process::parent_process_death_signal()?
                    != Some(rustix::process::Signal::TERM)
                {
                    return Err(io::Error::from_raw_os_error(libc::EPROTO));
                }
                Ok(())
            });
        }
        Ok(self.client.insert(command.spawn_locked()?))
    }

    async fn run_client(
        &mut self,
        command: &mut Command,
        within: Duration,
        marker: &str,
    ) -> io::Result<()> {
        // A pipe could fill before the client exits, or an inherited writer
        // could keep it open. This private report lives outside the mount.
        let mut report = tempfile::tempfile()?;
        let client = self.start_client(command.stdout(report.try_clone()?))?;
        let status = while_serving(within, || client.try_wait()).await?;
        if !status.success() {
            return Err(io::Error::other(format!(
                "workspace client exited with {status}"
            )));
        }
        report.rewind()?;
        let mut stdout = String::new();
        report.read_to_string(&mut stdout)?;
        if !stdout.contains("test result: ok. 1 passed; 0 failed; 0 ignored;")
            || !stdout.contains(marker)
        {
            return Err(io::Error::other(
                "workspace client did not verify one complete case",
            ));
        }
        Ok(())
    }
}

fn cleanup_result(result: io::Result<()>) {
    if let Err(error) = result {
        if std::thread::panicking() {
            eprintln!("Files fixture cleanup failed: {error}");
        } else {
            panic!("Files fixture cleanup failed: {error}");
        }
    }
}

impl Drop for Programs {
    fn drop(&mut self) {
        if let Some(client) = &mut self.client {
            let _ = client.kill();
        }
        let _ = self.daemon.kill();
        let daemon = finish(&mut self.daemon, CLEANUP);
        let client = self.client.as_mut().map(|c| finish(c, CLEANUP)).transpose();
        cleanup_result(daemon.and(client).map(|_| ()));
    }
}

/// Declared before the programs, so teardown never waits for a live daemon.
/// Do not stat a possibly stalled filesystem to decide whether it detached.
struct Mounted(PathBuf);

impl Mounted {
    fn detach(&self) -> io::Result<()> {
        if tilo_fs::fuse_session::is_mounted(&self.0) {
            let mut helper = Command::new(tilo_fs::fuse_session::FUSERMOUNT)
                .args(["-u", "-z"])
                .arg(&self.0)
                .dies_with_the_test()
                .spawn_locked()?;
            if let Err(error) = finish(&mut helper, CLEANUP) {
                let _ = helper.kill();
                finish(&mut helper, CLEANUP)?;
                return Err(error);
            }
        }
        // AutoUnmount may have won the race with the helper.
        std::fs::read_to_string("/proc/self/mounts")?;
        if tilo_fs::fuse_session::is_mounted(&self.0) {
            return Err(io::Error::other("Files mount still present after cleanup"));
        }
        std::fs::remove_dir(&self.0)
    }
}

impl Drop for Mounted {
    fn drop(&mut self) {
        cleanup_result(self.detach());
    }
}

fn wait_until(what: &str, within: Duration, mut check: impl FnMut() -> bool) {
    tilo_test_env::wait_for_within(what, within, || check().then_some(()));
}

/// A shell blocked on its parent's open input is an inert, deterministic
/// stand-in. No service, filesystem session or account change is involved.
#[tokio::test]
async fn a_stalled_client_and_its_service_are_stopped_on_unwind() {
    let mut programs = inert_programs();
    let mut blocked = Command::new("/bin/sh");
    blocked.args(["-c", "read -r line"]).stdin(Stdio::piped());
    assert_eq!(
        programs
            .run_client(&mut blocked, Duration::ZERO, READBACK)
            .await
            .unwrap_err()
            .kind(),
        io::ErrorKind::TimedOut
    );
    let client = programs.client.as_mut().unwrap();
    assert!(client.try_wait().unwrap().is_none());
    assert!(programs.daemon.try_wait().unwrap().is_none());
    let ids = [client.id(), programs.daemon.id()];
    let stopped = std::panic::catch_unwind(move || {
        let _programs = programs;
        std::panic::resume_unwind(Box::new("fixture interrupted"));
    });
    assert!(stopped.is_err());
    for pid in ids {
        let pid = rustix::process::Pid::from_raw(i32::try_from(pid).unwrap()).unwrap();
        assert_eq!(
            rustix::process::waitpid(Some(pid), rustix::process::WaitOptions::NOHANG).unwrap_err(),
            rustix::io::Errno::CHILD,
            "the guard reaped its child"
        );
    }
}

fn inert_programs() -> Programs {
    let daemon = Command::new("/bin/sh")
        .args(["-c", "read -r line"])
        .stdin(Stdio::piped())
        .dies_with_the_test()
        .spawn_locked()
        .unwrap();
    Programs {
        daemon,
        client: None,
    }
}

#[test]
fn the_exact_client_ends_with_its_launching_thread() {
    use std::os::unix::process::ExitStatusExt as _;

    const READY: &str = "TILO_TEST_FILES_READY";
    if std::env::var_os(READY).is_some() {
        check_client_parent();
        println!("workspace client worker ready");
        io::stdout().flush().unwrap();
        let mut line = String::new();
        io::stdin().read_line(&mut line).unwrap();
        panic!("the client must end on its parent's signal");
    }

    // Keep stdin open. The launching thread must live until the exact
    // libtest worker is running, and its exit must end the whole process.
    let mut programs = std::thread::spawn(|| {
        let mut programs = inert_programs();
        let ready = tempfile::NamedTempFile::new().unwrap();
        let mut command =
            client_case("files_mount::the_exact_client_ends_with_its_launching_thread");
        command
            .env(READY, "1")
            .stdout(ready.reopen().unwrap())
            .stdin(Stdio::piped());
        let child = programs.start_client(&mut command).unwrap();
        poll_until(CLEANUP, || {
            if let Some(status) = child.try_wait()? {
                return Err(io::Error::other(format!(
                    "client left before ready: {status}"
                )));
            }
            Ok(
                (std::fs::read_to_string(ready.path())?.contains("workspace client worker ready"))
                    .then_some(()),
            )
        })
        .expect("the exact client reached its worker");
        programs
    })
    .join()
    .unwrap();
    let client = programs.client.as_mut().unwrap();
    for child in [client, &mut programs.daemon] {
        assert_eq!(
            finish(child, CLEANUP).unwrap().signal(),
            Some(libc::SIGTERM)
        );
    }
}

#[tokio::test]
async fn only_a_client_that_finishes_its_readback_counts() {
    let mut programs = inert_programs();
    let dir = tempfile::tempdir().unwrap();
    let mut missing = Command::new(dir.path().join("absent"));
    assert_eq!(
        programs
            .run_client(&mut missing, CLEANUP, READBACK)
            .await
            .unwrap_err()
            .kind(),
        io::ErrorKind::NotFound
    );
    for script in [
        "exit 1",
        "echo 'test result: ok. 1 passed; 0 failed; 0 ignored;'",
    ] {
        let result = programs
            .run_client(
                Command::new("/bin/sh").args(["-c", script]),
                CLEANUP,
                READBACK,
            )
            .await;
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Other);
    }
    // The same binary and libtest invocation as the real client, at the
    // current uid. An empty selection exits successfully but must fail here.
    let empty = programs
        .run_client(
            &mut client_case("files_mount::no_such_case"),
            CLEANUP,
            OWNER_CHECK,
        )
        .await;
    assert_eq!(empty.unwrap_err().kind(), io::ErrorKind::Other);
    programs
        .run_client(
            &mut client_case(
                "files_mount::the_service_mount_answers_only_the_named_person_at_its_root",
            ),
            CLEANUP,
            OWNER_CHECK,
        )
        .await
        .unwrap();
}

const OWNER_CHECK: &str = "in-memory owner checks complete";
const READBACK: &str = "workspace client verified readback";

const CLIENT_PARENT: &str = "TILO_TEST_FILES_PARENT";

fn check_client_parent() {
    let expected = std::env::var(CLIENT_PARENT)
        .unwrap()
        .parse::<i32>()
        .unwrap();
    assert_eq!(rustix::process::getppid().unwrap().as_raw_pid(), expected);
}

fn client_case(name: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", name, "--nocapture"])
        .env_clear()
        .env(CLIENT_PARENT, std::process::id().to_string())
        .stdin(Stdio::null());
    command
}

// The same ordinary guest account as the multi-user mount control. The machine
// service owns its private state and mounts. Only the person uses the files.
const PERSON: u32 = 65534;
const CLIENT_MOUNT: &str = "TILO_TEST_FILES_CLIENT_MOUNT";
const CLIENT_OWN: &str = "TILO_TEST_FILES_CLIENT_OWN";

#[tokio::test]
async fn the_service_mount_answers_only_the_named_person_at_its_root() {
    use std::sync::{Arc, Mutex};
    use tilo_fs::fs::layout::{Layout, TREES_INO};
    use tilo_fs::fs::{Asker, QuickFS};
    use tilo_fs::hydration::Hydrator;
    use tilo_fs::namespace::{Namespace, ROOT_INO};

    let layout = Layout::default();
    layout.serve(SESSION_WORKSPACE).unwrap();
    let fs = QuickFS::over(
        Arc::new(Mutex::new(Namespace::new("studio").unwrap())),
        Arc::new(Hydrator::new(Arc::new(tilo_fs::ContentStore::memory()))),
    )
    .with_layout(layout)
    .with_owner(Some((0, 0)));
    let caller = |uid| Asker::new(4200, uid, uid);
    let root = |fs: &QuickFS, uid| fs.getattr_request(caller(uid), ROOT_INO, None);
    for uid in [0, PERSON] {
        assert_eq!(root(&fs, uid).unwrap_err(), libc::EACCES);
    }
    let fs = fs.with_owner(Some((PERSON, PERSON)));
    let attr = root(&fs, PERSON).unwrap();
    assert_eq!((attr.uid, attr.gid), (PERSON, PERSON));
    fs.lookup_request(caller(PERSON), TREES_INO, SESSION_WORKSPACE.as_bytes())
        .unwrap();
    assert_eq!(
        fs.lookup_request(caller(PERSON), TREES_INO, b"another-workspace")
            .unwrap_err(),
        libc::ENOENT
    );
    for uid in [0, 65533] {
        assert_eq!(root(&fs, uid).unwrap_err(), libc::EACCES);
    }
    println!("{OWNER_CHECK}");
}

async fn assert_listeners_closed(device: &Path, trees: &Path) {
    for path in [device, trees] {
        assert_eq!(
            tokio::net::UnixStream::connect(path)
                .await
                .unwrap_err()
                .kind(),
            io::ErrorKind::ConnectionRefused
        );
    }
}

#[tokio::test]
async fn idle_listeners_close_when_the_work_finishes() {
    let dir = tempfile::tempdir().unwrap();
    let device = dir.path().join("device.sock");
    let trees = dir.path().join("trees.sock");
    let (hello, _heard) = mpsc::channel();
    tokio::time::timeout(CLEANUP, async {
        // The first poll yields so both stand-ins enter accept.
        Listeners::bind(&device, &trees)
            .during(hello, tokio::task::yield_now())
            .await;
        assert_listeners_closed(&device, &trees).await;
    })
    .await
    .expect("both idle listeners stopped");
}

#[tokio::test]
async fn partial_requests_close_when_the_client_times_out() {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::UnixStream;

    let dir = tempfile::tempdir().unwrap();
    let device = dir.path().join("device.sock");
    let trees = dir.path().join("trees.sock");
    let (hello, _heard) = mpsc::channel();
    tokio::time::timeout(CLEANUP, async {
        let listeners = Listeners::bind(&device, &trees);
        let mut line = UnixStream::connect(&device).await.unwrap();
        let mut frames = UnixStream::connect(&trees).await.unwrap();
        line.write_all(b"{").await.unwrap();
        // One complete request followed by only one byte of the next length.
        let mut request = FRAMING.encode_value(&Ask::Shown).unwrap();
        request.push(1);
        frames.write_all(&request).await.unwrap();
        let result = listeners
            .during(hello, async {
                let response = FRAMING
                    .read_value_async::<_, Told>(&mut frames)
                    .await
                    .unwrap();
                assert!(matches!(response, Some(Told::Shown(Some(id))) if id == SESSION_WORKSPACE));
                for peer in [&line, &frames] {
                    assert_eq!(
                        peer.try_read(&mut [0]).unwrap_err().kind(),
                        io::ErrorKind::WouldBlock
                    );
                }
                while_serving::<()>(Duration::ZERO, || Ok(None)).await
            })
            .await;
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
        // Neither peer has sent EOF. Both incomplete reads must be cancelled.
        for peer in [&mut line, &mut frames] {
            assert_eq!(peer.read(&mut [0]).await.unwrap(), 0);
        }
        assert_listeners_closed(&device, &trees).await;
    })
    .await
    .expect("partial requests must not hold either listener open");
}

fn character_device(device: &Path) -> io::Result<()> {
    use std::os::unix::fs::FileTypeExt as _;
    if !device.metadata()?.file_type().is_char_device() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a character device",
        ));
    }
    Ok(())
}

fn mount_helper(device: &Path, path: Option<&std::ffi::OsStr>) -> io::Result<()> {
    use rustix::fs::{Access, AtFlags, CWD, accessat};
    use tilo_fs::fuse_session::{FUSERMOUNT, mountable};

    let path =
        path.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no PATH for fusermount3"))?;
    let mut unavailable = false;
    for dir in std::env::split_paths(path) {
        let helper = dir.join(FUSERMOUNT);
        match helper.metadata() {
            Ok(meta)
                if meta.is_file()
                    && mountable(device, Some(dir.as_os_str()))
                    && accessat(CWD, &helper, Access::EXEC_OK, AtFlags::EACCESS).is_ok() =>
            {
                return Ok(());
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            _ => unavailable = true,
        }
    }
    if unavailable {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "fusermount3 is not executable",
        ))
    } else {
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            "fusermount3 is missing",
        ))
    }
}

#[test]
fn the_mount_parent_requires_an_executable_helper() {
    use tilo_fs::fuse_session::FUSERMOUNT;
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing");
    assert_eq!(
        character_device(&missing).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    let placeholder = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
    assert_eq!(
        character_device(placeholder.path()).unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );
    // Isolate helper lookup with an existing path. No device or helper is opened.
    let path = dir.path().as_os_str();
    let check = || mount_helper(placeholder.path(), Some(path));
    assert_eq!(
        mount_helper(placeholder.path(), None).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    assert_eq!(check().unwrap_err().kind(), io::ErrorKind::NotFound);
    let helper = dir.path().join(FUSERMOUNT);
    std::fs::write(&helper, b"not executable").unwrap();
    assert_eq!(check().unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    let available = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(
        std::env::current_exe().unwrap(),
        available.path().join(FUSERMOUNT),
    )
    .unwrap();
    let paths = std::env::join_paths([dir.path(), available.path()]).unwrap();
    mount_helper(placeholder.path(), Some(&paths)).unwrap();
}

#[tokio::test]
async fn the_mount_serves_the_workspace_the_session_shows() {
    let device = Path::new("/dev/fuse");
    tilo_test_env::require_capability!(Fuse, character_device(device), "requires /dev/fuse");
    if let Some(mount) = std::env::var_os(CLIENT_MOUNT) {
        let uid = rustix::process::geteuid().as_raw();
        assert_ne!(uid, 0);
        check_client_parent();
        if std::env::var_os("TILO_TEST_MACHINE_CLIENT").is_some() {
            assert_eq!(uid, PERSON);
            assert_eq!(rustix::process::getegid().as_raw(), PERSON);
            assert!(rustix::process::getgroups().unwrap().is_empty());
        }
        check_workspace(Path::new(&mount), &std::env::var(CLIENT_OWN).unwrap());
        println!("{READBACK}");
        return;
    }
    // Only the mounting parent and its service need a helper. The file
    // client runs with an empty PATH and never mounts or detaches anything.
    tilo_test_env::require_capability!(
        Fuse,
        mount_helper(device, std::env::var_os("PATH").as_deref()),
        "requires executable fusermount3"
    );
    let dir = tempfile::tempdir().expect("isolated fixture");
    let root = dir.path();
    let identity = root.join("identity");
    let person = certified_identity(&identity);
    let own = tilo_action_policy::roles::person_workspace_id(&person);
    assert_ne!(own, SESSION_WORKSPACE, "the session shows a work workspace");
    let run = root.join("run");
    // The session makes the directory its daemon's sockets are named in this account's own and
    // private (0700), and the mount refuses a shared one: the fixture makes it as the session does.
    {
        use std::os::unix::fs::DirBuilderExt as _;
        std::fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(run.join("tilo"))
            .expect("the daemon's sockets, private to this account");
    }
    let state = root.join("state");
    std::fs::create_dir_all(&state).expect("the mount's state");
    // In the VM the person must not traverse the service's private directory.
    // Only the mount itself has a name directly under the guest's temporary directory.
    let machine = rustix::process::geteuid().as_raw() == 0;
    let point = tempfile::tempdir_in("/tmp").expect("the mount point");

    // What a session sends a mount whose person has write access to the workspace's folder by
    // their role: the folder bounded, and the person granted inside it
    // (`sessions_list` in the daemon's own tests).
    let acl = root.join("fs-capabilities.json");
    {
        use tilo_action_policy::{Grantee, Role};
        use tilo_capabilities::Access;
        use tilo_capabilities::CapOverride;
        use tilo_capabilities::Effect;
        use tilo_capabilities::FsAuthority;
        use tilo_capabilities::Scope;
        let scope = Scope::FsPath(format!("/var/workspace/.workspaces/{SESSION_WORKSPACE}"));
        let capabilities = vec![
            CapOverride::new(
                Grantee::role(Role::Viewer),
                scope.clone(),
                Effect::WorkspaceFileBoundary,
                Access::Read,
            ),
            CapOverride::new(
                Grantee::person(hex::encode(person)),
                scope,
                Effect::WorkspaceFileAccess,
                Access::Write,
            ),
        ];
        std::fs::write(
            &acl,
            serde_json::to_vec(&FsAuthority { capabilities }).expect("the access list"),
        )
        .expect("the session's access list");
    }
    let native = root.join("native.sock");
    let listeners = Listeners::bind(&native, &run.join("tilo/files-tree.sock"));
    let (hello, heard) = mpsc::channel();

    let mut service = Command::new(tilo_test_env::package_binary!("fs"));
    service.arg("serve");
    if machine {
        // With an explicit owner the service uses the system socket on a
        // managed machine. This fixture must use only its private runtime.
        assert!(!tilo_machine::system_daemon(), "expected an isolated guest");
        service
            .arg("--native-owner")
            .arg(format!("{PERSON}:{PERSON}"));
    }
    // Never recursively clean a mount point if detaching it failed.
    let mounted = Mounted(point.keep());
    let mount = &mounted.0;
    let daemon = service
        .arg("--mount-point")
        .arg(mount)
        .args(["--cache-dir"])
        .arg(&state)
        .args(["--blob-sock"])
        .arg(run.join("fs-blobs.sock"))
        .args(["--acl"])
        .arg(&acl)
        .args(["--backend", "fuse"])
        .env("HOME", root)
        .env("XDG_STATE_HOME", root.join("xdg-state"))
        .env("XDG_RUNTIME_DIR", &run)
        .env("TILO_IDENTITY_ROOT", &identity)
        .env("TILO_DAEMON_NATIVE", &native)
        .env("RUST_LOG", "warn,tilo_fs=info")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .dies_with_the_test()
        .spawn_locked()
        .expect("run the shipped Files daemon");
    let mut programs = Programs {
        daemon,
        client: None,
    };
    // The daemon names the workspace the session shows, not the device's own.
    listeners
        .during(hello, async {
            while_serving(MOUNT_WITHIN, || {
                if let Some(status) = programs.daemon.try_wait().unwrap() {
                    panic!("Files exited before opening the tree: {status}");
                }
                match heard.try_recv() {
                    Ok(named) => {
                        assert_eq!(named, SESSION_WORKSPACE);
                        Ok(Some(()))
                    }
                    Err(mpsc::TryRecvError::Empty) => Ok(None),
                    Err(mpsc::TryRecvError::Disconnected) => panic!("tree service stopped"),
                }
            })
            .await
            .expect("the daemon names the tree it opens");
            // The parent stays off the mount, even when both processes have the same
            // account. A blocked filesystem call cannot prevent the parent timing out.
            let mut client =
                client_case("files_mount::the_mount_serves_the_workspace_the_session_shows");
            client
                .env("TILO_REQUIRE_FUSE", "1")
                .env(CLIENT_MOUNT, mount)
                .env(CLIENT_OWN, &own);
            if machine {
                // As in tilo_test_env's identity probe, drop groups and credentials
                // before exec. The client verifies its account before any filesystem call.
                client
                    .gid(PERSON)
                    .uid(PERSON)
                    .env("TILO_TEST_MACHINE_CLIENT", "1");
            }
            programs
                .run_client(&mut client, MOUNT_WITHIN + FOLDER_WITHIN, READBACK)
                .await
                .expect("the workspace client verifies the mounted session");
        })
        .await;
}

fn check_workspace(mount: &Path, own: &str) {
    let outside = std::fs::metadata(mount.parent().unwrap())
        .expect("the mount's parent")
        .dev();
    wait_until("the mount to answer", MOUNT_WITHIN, || {
        let meta = std::fs::metadata(mount).expect("the person can stat the mount point");
        if meta.dev() == outside {
            return false;
        }
        assert_eq!(meta.uid(), rustix::process::geteuid().as_raw());
        if std::env::var_os("TILO_TEST_MACHINE_CLIENT").is_some() {
            assert_eq!(meta.gid(), PERSON);
        }
        true
    });
    let folder = mount.join(".workspaces").join(SESSION_WORKSPACE);
    wait_until("the workspace's folder in the mount", FOLDER_WITHIN, || {
        folder.is_dir()
    });
    assert_eq!(
        std::fs::metadata(mount.join(".workspaces").join(own))
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::NotFound,
        "the device's own workspace is not the session's, and is not served"
    );
    // A file written where the person's files of the workspace are is the workspace's tree.
    let file = folder.join("Lisbon.md");
    std::fs::write(&file, b"# Lisbon in May\n").expect("write the workspace's file");
    assert_eq!(
        std::fs::read(&file).expect("read it back"),
        b"# Lisbon in May\n"
    );
    assert!(
        folder.join("Lisbon.md").is_file(),
        "the mount lists the file the workspace holds"
    );
}
