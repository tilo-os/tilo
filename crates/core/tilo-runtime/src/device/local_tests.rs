use super::*;
use crate::RuntimeServices as _;
use crate::device::services::Daemon;
use crate::device::services::tests::isolated_root;
use serde_json::Value;
use std::io::BufReader;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use tilo_actions::remote::{CatalogueQuery, RemoteActionMessage};
use tilo_test_env::SpawnUnderEnvLock as _;

/// The account the daemon runs as in these tests: the person's own.
pub(crate) const OWN: u32 = 4242;
/// Another account of the same computer, signed in as nobody the daemon serves.
const STRANGER: u32 = 4243;

/// The account a test's next connection comes from, as the daemon reads it.
static PEER: AtomicU32 = AtomicU32::new(OWN);

/// The process a test's next connection comes from, as the daemon reads it: none when 0.
static PEER_PID: AtomicU32 = AtomicU32::new(0);

#[expect(
    clippy::unnecessary_wraps,
    reason = "it stands in for the kernel's answer, which can fail"
)]
fn test_peer(_: &UnixStream) -> io::Result<crate::seats::Peer> {
    Ok(crate::seats::Peer {
        uid: PEER.load(Ordering::SeqCst),
        pid: Some(PEER_PID.load(Ordering::SeqCst)).filter(|pid| *pid != 0),
    })
}

/// `daemon`'s native endpoint, served in `root` as the daemon process serves it once the
/// person's services run, the person's own account being [`OWN`].
pub(crate) fn native_endpoint(daemon: &Arc<Daemon>, root: &Path) -> PathBuf {
    let keys = tilo_api::calls::device_keys();
    let key = tilo_device_identity::persist::load_device_key(&keys).unwrap();
    let place = tilo_device_identity::login::Place::here(keys).unwrap();
    let admission: &'static tilo_api::daemon::admission::Admission = Box::leak(Box::new(
        tilo_api::daemon::admission::Admission::new(OWN, false),
    ));
    let socket = root.join("native.sock");
    let seats = crate::daemon::serve_for_test(
        daemon,
        DeviceOnly::new(key, place),
        test_peer,
        admission,
        &socket,
    )
    .unwrap();
    *SEATS.lock().unwrap() = Some(seats);
    socket
}

/// The seats of the endpoint [`native_endpoint`] serves last.
static SEATS: std::sync::Mutex<Option<Arc<crate::seats::Seats>>> = std::sync::Mutex::new(None);

/// A client of the daemon's frames on a connection of its own, as `uid`.
pub(crate) fn line_client(socket: &Path, uid: u32) -> Arc<tilo_action_line::LineClient> {
    PEER.store(uid, Ordering::SeqCst);
    PEER_PID.store(0, Ordering::SeqCst);
    let stream = UnixStream::connect(socket).unwrap();
    let client = Arc::new(tilo_action_line::LineClient::of_stream(stream).unwrap());
    // The daemon reads the account as it takes the connection: a catalogue answered says it did.
    let _ = listed_to(&client);
    client
}

/// A client of the daemon's frames from process `pid`, once it was linked as the person's
/// session is: their own connection, where every other process is a program.
fn session_client(daemon: &Daemon, socket: &Path, pid: u32) -> Arc<tilo_action_line::LineClient> {
    PEER.store(OWN, Ordering::SeqCst);
    PEER_PID.store(pid, Ordering::SeqCst);
    let person = daemon.serving().device_cert().user_public_key;
    SEATS
        .lock()
        .unwrap()
        .as_ref()
        .expect("the native endpoint is served")
        .linked_for_test((OWN, pid), person);
    let stream = UnixStream::connect(socket).unwrap();
    let client = Arc::new(tilo_action_line::LineClient::of_stream(stream).unwrap());
    let _ = listed_to(&client);
    client
}

/// The providers the catalogue lists to `client`.
fn listed_to(client: &tilo_action_line::LineClient) -> Vec<String> {
    client
        .query(&Caller::local_system(), CatalogueQuery::default())
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the catalogue was answered")
        .map(|page| {
            page.providers
                .into_iter()
                .map(|provider| provider.provider)
                .collect()
        })
        .unwrap_or_default()
}

const FRAMES_TEST: &str =
    "device::local::tests::the_native_endpoints_frames_carry_a_commands_calls_as_its_account";

/// A command of the person's calls actions in frames on the daemon's native endpoint, walked in
/// its own process as `tilo ls` walks them: the workspace the daemon serves, and what it keeps.
/// Another account of the computer, which the daemon serves no person for, reaches the device's
/// own actions alone: none of the person's workspaces, and nothing put into them.
#[test]
fn the_native_endpoints_frames_carry_a_commands_calls_as_its_account() {
    let Some(root) = isolated_root(FRAMES_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let socket = native_endpoint(&daemon, &root);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    // Whom a client names does not count: the daemon decides by the account connecting.
    let anyone = Caller::local_system();

    let person = line_client(&socket, OWN);
    let calls = runtime
        .block_on(tilo_api::calls::Calls::over(person))
        .unwrap();
    let workspace = daemon.workspace().expect("the workspace");
    assert_eq!(calls.served_workspace(), Some(workspace.as_str()));
    let listed = runtime
        .block_on(calls.list(Some(workspace.as_str()), None, None))
        .unwrap();
    assert!(
        listed.get("rows").and_then(Value::as_array).is_some(),
        "{listed}"
    );

    let account = |listed: &[String]| {
        listed
            .iter()
            .any(|provider| provider == tilo_api::account::PROVIDER)
    };
    assert!(
        account(&listed_to(&line_client(&socket, OWN))),
        "the person lists their account"
    );
    let stranger = line_client(&socket, STRANGER);
    assert!(
        !account(&listed_to(&stranger)),
        "another account lists none of the person's account"
    );
    let put = stranger
        .content_puts()
        .map(|puts| puts.put_many(&anyone, &[b"hello".to_vec()]));
    assert!(
        !matches!(put, Some(Ok(_))),
        "another account puts nothing into the person's workspace: {put:?}"
    );
    let refused = runtime
        .block_on(tilo_api::calls::Calls::over(stranger))
        .err()
        .expect("another account's frames do not reach the person's account");
    assert!(
        refused.to_string().contains("refused"),
        "it is told the daemon refused it: {refused}"
    );
}

const MIGRATE_TEST: &str =
    "device::local::tests::a_commands_migration_steps_reach_the_devices_own_migrations";

/// `tilo migrate` invokes the device's migrations as any caller does: a step it sends on the
/// daemon's native endpoint, as the person whose account connects, reaches the provider the
/// daemon registered on `devices/<this device>/migrate`, and its answer comes back on that
/// invocation. No Migrations app is installed here: listing the sources is the engine's own
/// action, so it works on a device without the app.
#[test]
fn a_commands_migration_steps_reach_the_devices_own_migrations() {
    let Some(root) = isolated_root(MIGRATE_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    daemon.serve_migrations();
    let socket = native_endpoint(&daemon, &root);
    let person = line_client(&socket, OWN);
    // Whom a client names does not count: the daemon decides by the account connecting.
    let anyone = Caller::local_system();

    let request = tilo_actions::remote::InvokeRequest::plain(
        tilo_actions::remote::RemoteActionTarget {
            provider: tilo_migrate::provider::PROVIDER.into(),
            address: tilo_actions::ActionAddress::new(
                tilo_migrate::provider::resource(&daemon.device_key()),
                "sources",
            ),
        },
        serde_json::Map::new(),
    );
    let id = request.invocation;
    let receipt = person
        .invoke(&anyone, request)
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the daemon answered")
        .expect("the person's step is admitted");
    let mut status = receipt.status;
    // The connection is the person's own: the step is theirs to run, and it answers on the
    // invocation it was asked in, nothing waiting for a yes.
    let until = std::time::Instant::now()
        .checked_add(tilo_test_env::hang_bound())
        .expect("a time in reach");
    let answer = loop {
        match status {
            tilo_actions::remote::ReceiptStatus::Accepted => {}
            tilo_actions::remote::ReceiptStatus::Completed { output } => {
                break output.value.expect("sources answers a value");
            }
            other => panic!("sources did not answer: {other:?}"),
        }
        assert!(std::time::Instant::now() < until, "sources never ended");
        if let Some(change) = person.next_change(&anyone, &id) {
            let _ = change.wait_timeout(tilo_test_env::hang_bound());
        }
        status = person
            .observe(&anyone, &id)
            .expect("the person follows their own step")
            .receipt()
            .status;
    };
    // What the engine answers is the JSON text the app that lists the sources decodes.
    let listed: serde_json::Value =
        serde_json::from_str(answer.as_str().expect("the sources are JSON text"))
            .expect("the sources are JSON");
    let sources: Vec<&str> = listed["sources"]
        .as_array()
        .expect("every source")
        .iter()
        .filter_map(|source| source["source"].as_str())
        .collect();
    assert!(
        sources.contains(&"thunderbird") && sources.contains(&"linear"),
        "{answer:#}"
    );
}

const FILES_TEST: &str =
    "device::local::tests::a_file_put_over_the_native_endpoint_reads_back_by_its_hash";

/// `len` bytes no two runs of which repeat for a while, so a piece sent twice or out of place
/// reads back wrong.
fn file_bytes(len: usize, seed: u32) -> Vec<u8> {
    let mut state = seed;
    (0..len)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            state.to_be_bytes()[0]
        })
        .collect()
}

/// `tilo files put` on this computer: a file larger than one piece goes over the daemon's
/// socket into the workspace it serves, piece by piece, and reads back by its hash, the same
/// bytes. An upload whose connection is lost goes on from where it stood on the next, for the
/// person who began it and nobody else.
#[test]
fn a_file_put_over_the_native_endpoint_reads_back_by_its_hash() {
    use tilo_actions::remote::ContentPut as _;
    let Some(root) = isolated_root(FILES_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let socket = native_endpoint(&daemon, &root);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let workspace = daemon.workspace().expect("the workspace");
    let calls = runtime
        .block_on(tilo_api::calls::Calls::over(line_client(&socket, OWN)))
        .unwrap();

    // A file of a megabyte and a bit: more than one piece of a put.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scan.pdf");
    let bytes = file_bytes(1024 * 1024 + 17, 7);
    std::fs::write(&path, &bytes).unwrap();
    let hash = blake3::hash(&bytes).to_hex().to_string();
    let have = |hash: &str| {
        runtime
            .block_on(calls.have_contents(&workspace, &[hash.to_owned()]))
            .unwrap()
    };
    assert_eq!(have(&hash), [false], "the workspace does not have it yet");
    let content = runtime
        .block_on(calls.upload_file(&workspace, &path))
        .unwrap();
    assert_eq!(content, format!("tilo.content:{hash}"));
    assert_eq!(have(&hash), [true], "the workspace has it now");
    let mut read = Vec::new();
    let mut told = Vec::new();
    let written = runtime
        .block_on(
            calls.download(&workspace, &content, &mut read, &mut |at, size| {
                told.push((at, size));
            }),
        )
        .unwrap();
    assert_eq!(written, bytes.len() as u64);
    assert!(read == bytes, "the bytes read back are the bytes put");
    assert!(told.len() > 1, "it reads back a piece at a time: {told:?}");

    // An upload whose connection is lost halfway goes on, on a new connection, from the bytes
    // the daemon has of it.
    let second = file_bytes(600 * 1024, 11);
    let second_hash = blake3::hash(&second).to_hex().to_string();
    let half = second.len() / 2;
    let upload = {
        let lost = line_client(&socket, OWN);
        let mut put = lost.begin_put(second.len() as u64).unwrap();
        put.append(0, &second[..half]).unwrap();
        put.upload()
    };
    assert_eq!(have(&second_hash), [false], "half a file is no content yet");
    let mut put = line_client(&socket, OWN)
        .resume_put(upload, second.len() as u64)
        .unwrap();
    assert_eq!(put.written(), half as u64, "it goes on where it stood");
    // A piece sent again from the start is refused with where the upload stands.
    let refused = put.append(0, &second[..half]).unwrap_err();
    assert!(
        refused.to_string().contains(&format!("offset {half}")),
        "{refused}"
    );
    put.append(half as u64, &second[half..]).unwrap();
    let second_content = Box::new(put).finish().unwrap();
    assert_eq!(second_content, format!("tilo.content:{second_hash}"));
    let mut read = Vec::new();
    runtime
        .block_on(calls.download(&workspace, &second_content, &mut read, &mut |_, _| {}))
        .unwrap();
    assert!(read == second, "the resumed file reads back whole");

    // Nobody else takes it up: another account of the same computer finds no such upload.
    let lost = line_client(&socket, OWN);
    let upload = {
        let mut put = lost.begin_put(second.len() as u64).unwrap();
        put.append(0, &second[..half]).unwrap();
        put.upload()
    };
    assert!(
        line_client(&socket, STRANGER)
            .resume_put(upload, second.len() as u64)
            .is_err(),
        "another account takes up no upload of the person's"
    );
}

const FOLDER_TEST: &str = "device::local::tests::a_folder_put_again_sends_none_of_its_bytes";

/// A client of the person's at the daemon's `socket` whose every frame toward the daemon is kept
/// in `sent`, as the daemon receives it.
fn watched(
    socket: &Path,
    sent: &Arc<std::sync::Mutex<Vec<RemoteActionMessage>>>,
) -> Arc<tilo_action_line::LineClient> {
    PEER.store(OWN, Ordering::SeqCst);
    let daemon = UnixStream::connect(socket).unwrap();
    let (ours, theirs) = UnixStream::pair().unwrap();
    let (mut answers, mut to_us) = (daemon.try_clone().unwrap(), theirs.try_clone().unwrap());
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut answers, &mut to_us);
        let _ = to_us.shutdown(std::net::Shutdown::Both);
    });
    let sent = Arc::clone(sent);
    std::thread::spawn(move || {
        let mut daemon = daemon;
        for line in BufReader::new(theirs).split(b'\n') {
            let Ok(line) = line else { break };
            if let Ok(frame) = RemoteActionFrame::decode(&line) {
                sent.lock().unwrap().push(frame.message);
            }
            if daemon
                .write_all(&line)
                .and_then(|()| daemon.write_all(b"\n"))
                .is_err()
            {
                break;
            }
        }
        let _ = daemon.shutdown(std::net::Shutdown::Write);
    });
    Arc::new(tilo_action_line::LineClient::of_stream(ours).unwrap())
}

/// The content put steps among `sent`, in the order the daemon received them.
fn put_steps(
    sent: &std::sync::Mutex<Vec<RemoteActionMessage>>,
) -> Vec<tilo_actions::remote::ContentPutStep> {
    sent.lock()
        .unwrap()
        .iter()
        .filter_map(|message| match message {
            RemoteActionMessage::ContentPutRequest { step, .. } => Some(step.clone()),
            _ => None,
        })
        .collect()
}

/// `tilo files put` of a folder: the daemon is asked which of its files the workspace has
/// before any bytes go, the small files go many to a step and the large one in pieces. Put
/// again, the folder sends none of its bytes: the daemon receives only the question.
#[test]
fn a_folder_put_again_sends_none_of_its_bytes() {
    use tilo_actions::remote::ContentPutStep;
    let Some(root) = isolated_root(FOLDER_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let socket = native_endpoint(&daemon, &root);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let workspace = daemon.workspace().expect("the workspace");
    let dir = tempfile::tempdir().unwrap();
    let mut paths = Vec::new();
    let mut expected = Vec::new();
    for (index, len) in (0..40_u32)
        .map(|index| (index, 1024 + index as usize * 97))
        .chain([(40, 900 * 1024)])
    {
        let bytes = file_bytes(len, index + 1);
        let path = dir.path().join(format!("page-{index:02}.txt"));
        std::fs::write(&path, &bytes).unwrap();
        expected.push(format!("tilo.content:{}", blake3::hash(&bytes).to_hex()));
        paths.push(path);
    }
    let put = |sent: &Arc<std::sync::Mutex<Vec<RemoteActionMessage>>>| {
        let calls = runtime
            .block_on(tilo_api::calls::Calls::over(watched(&socket, sent)))
            .unwrap();
        let mut told = 0_u64;
        let contents = runtime
            .block_on(calls.put_files(&workspace, &paths, &mut |bytes| told += bytes))
            .unwrap();
        let total: u64 = paths
            .iter()
            .map(|path| std::fs::metadata(path).unwrap().len())
            .sum();
        assert_eq!(told, total, "every file's bytes are told once");
        contents
    };

    let first = Arc::default();
    assert_eq!(put(&first), expected);
    let steps = put_steps(&first);
    assert!(
        matches!(steps.first(), Some(ContentPutStep::Have { hashes }) if hashes.len() == paths.len()),
        "the workspace is asked about every file before any bytes go: {steps:?}"
    );
    let many: Vec<usize> = steps
        .iter()
        .filter_map(|step| match step {
            ContentPutStep::Many { files, .. } => Some(files.len()),
            _ => None,
        })
        .collect();
    assert_eq!(
        many.iter().sum::<usize>(),
        40,
        "the small files go many to a step"
    );
    assert!(many.len() < 40, "{many:?}");
    let begun = steps
        .iter()
        .filter(|step| matches!(step, ContentPutStep::Begin { .. }))
        .count();
    assert_eq!(begun, 1, "the large file goes in pieces, alone");

    let again = Arc::default();
    assert_eq!(
        put(&again),
        expected,
        "the same folder keeps the same references"
    );
    let steps = put_steps(&again);
    assert!(
        !steps.is_empty()
            && steps
                .iter()
                .all(|step| matches!(step, ContentPutStep::Have { .. })),
        "a folder the workspace has sends none of its bytes: {steps:?}"
    );
}

const FIRST_CONNECT_TEST: &str = "device::local::tests::a_command_right_after_the_daemon_starts_is_answered_in_a_workspace_it_opens";

/// `tilo ls` right after the daemon starts, on a computer that just made its person's root: the
/// start founds their workspace, the one step that founds it, and the command that connects right
/// after is answered there.
#[test]
fn a_command_right_after_the_daemon_starts_is_answered_in_a_workspace_it_opens() {
    let Some(root) = isolated_root(FIRST_CONNECT_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let own = crate::device::first_workspace::own_workspace(
        &daemon.serving().device_cert().user_public_key,
    );
    let held = |serving: Arc<crate::device::workspaces::ServiceWorkspaces>| {
        tilo_rt::app()
            .block_on(async move { serving.keeps(own).await })
            .expect("the runtime asks")
    };
    assert!(
        held(Arc::clone(daemon.serving())),
        "the start that made the person's root founded their workspace"
    );
    let socket = native_endpoint(&daemon, &root);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();

    let calls = runtime
        .block_on(tilo_api::calls::Calls::over(line_client(&socket, OWN)))
        .expect("the command reaches the daemon");
    let listed = runtime
        .block_on(calls.list(None, None, None))
        .expect("the command is answered");
    assert!(
        listed.get("rows").and_then(Value::as_array).is_some(),
        "{listed}"
    );
    assert_eq!(
        daemon.workspace().expect("the workspace"),
        own.to_string(),
        "the command is answered in the person's own workspace"
    );
}

const WORKSPACES_TEST: &str = "device::local::tests::the_native_endpoint_serves_every_workspace_the_person_is_in_and_no_other";

/// The provider whose one action asks its person first, as its contract says.
pub(crate) const ASKS: &str = "so.tilo.probe";

/// A provider offering `probe#publish`, which asks its person before it runs.
fn asking() -> Arc<tilo_actions::remote::TestProvider> {
    probe(tilo_actions::ConfirmationPolicy::Confirm)
}

/// A provider offering `probe#publish` as an action of the person's own device that asks them
/// first, and refuses every call for want of their yes as its own code does: the shape of a
/// question a program raises through the shell.
pub(crate) fn this_device_asking() -> Arc<tilo_actions::remote::TestProvider> {
    use tilo_actions::remote::{ActionCallError, Pending};
    Arc::new(
        catalogue(ASKS, tilo_actions::ConfirmationPolicy::Confirm, true).answering(
            |_, _request| {
                Pending::ready(Err(ActionCallError::ConfirmationRequired(Box::default())))
            },
        ),
    )
}

/// A provider offering `probe#publish`, confirmed as `confirmation` says.
fn probe(
    confirmation: tilo_actions::ConfirmationPolicy,
) -> Arc<tilo_actions::remote::TestProvider> {
    Arc::new(catalogue(ASKS, confirmation, false))
}

/// [`probe`], offered as the provider `named`.
fn probe_named(
    named: &'static str,
    confirmation: tilo_actions::ConfirmationPolicy,
) -> Arc<tilo_actions::remote::TestProvider> {
    Arc::new(catalogue(named, confirmation, false))
}

/// A provider offering `probe#publish`, whose action is one of the person's own device when
/// `own_device`: decided by the device for the person, not by a workspace, and asked of them
/// where its contract says so.
fn catalogue(
    named: &'static str,
    confirmation: tilo_actions::ConfirmationPolicy,
    own_device: bool,
) -> tilo_actions::remote::TestProvider {
    use tilo_actions::remote::TestProvider;
    use tilo_actions::remote::{CataloguePage, CatalogueProvider, CatalogueRow};
    let tags = if own_device {
        vec![tilo_actions::OWN_DEVICE_SCOPE.to_owned()]
    } else {
        Vec::new()
    };
    TestProvider::new().with_catalogue(move |caller, query| {
        let row = CatalogueRow::for_action(
            named,
            named,
            tilo_actions::ActionDescriptor {
                did: None,
                state: tilo_actions::ActionState::default(),
                semantic_identity: None,
                address: tilo_actions::ActionAddress::new("probe", "publish"),
                resource_kind: "probe".into(),
                resource_label: "Probe".into(),
                action_label: "Publish".into(),
                keywords: Vec::new(),
                icon: None,
                description: None,
                locus: tilo_actions::ExecutionLocus::ClientLocal,
                kind: tilo_actions::OperationKind::Effect,
                contract: tilo_actions::ActionContract {
                    confirmation: confirmation.clone(),
                    tags: tags.clone(),
                    ..tilo_actions::ActionContract::default()
                },
                input: tilo_actions::InputSpec::None,
                params: Vec::new(),
                view: None,
            },
        );
        let mut page = CataloguePage::from_rows("1".into(), vec![row], &query);
        if query.provider.is_none() {
            page.providers.push(CatalogueProvider {
                provider: named.into(),
                app_id: named.into(),
                workspace: caller.workspace().unwrap_or_default().to_owned(),
                document_id: String::new(),
                browsable: true,
                live: false,
            });
        }
        Ok(page)
    })
}

/// What `pending` answers, within the hang bound.
pub(crate) fn answered<T: Send + 'static>(pending: tilo_actions::remote::Pending<T>) -> T {
    pending
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the daemon answered")
}

/// A person in two workspaces calls and reads in the second one through the daemon's one native
/// endpoint, each frame naming its workspace: the call their account's connection makes there
/// waits for their yes as its asked record, the connection reads that record among the second
/// workspace's invocations, and the answer is theirs alone, as in their own workspace: the
/// connection's resolve is refused, theirs through their own dispatch there answers it. A
/// workspace they are not in refuses both the read and the call.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "two workspaces, one connection and the writes each reaches, read top to bottom"
)]
fn the_native_endpoint_serves_every_workspace_the_person_is_in_and_no_other() {
    use tilo_actions::remote::{InvokeRequest, ReceiptStatus, RemoteActionTarget};
    use tilo_device_identity::login::CERTIFY_KEY;
    let Some(root) = isolated_root(WORKSPACES_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let own = daemon.workspace().unwrap();
    let studio = tilo_desktop_model::WorkspaceId::new();
    let serving = Arc::clone(daemon.serving());
    tilo_rt::app()
        .block_on(async move { serving.found(studio, "Studio").await })
        .expect("the runtime runs the founding")
        .expect("the device founds Studio");
    let studio = studio.to_string();
    let probe = asking();
    daemon.provide(ASKS, Arc::clone(&probe) as _);
    let socket = native_endpoint(&daemon, &root);
    let person = line_client(&socket, OWN);
    // Whom a client names does not count, only the workspace it names: the daemon decides who by
    // the account connecting.
    let in_studio = Caller::local_person("").in_workspace(studio.clone());
    let publish = || {
        InvokeRequest::plain(
            RemoteActionTarget {
                provider: ASKS.into(),
                address: tilo_actions::ActionAddress::new("probe", "publish"),
            },
            serde_json::Map::new(),
        )
    };

    // The person's call in the second workspace waits for their yes, nothing of it run.
    let receipt = answered(person.invoke(&in_studio, publish())).expect("the call is admitted");
    assert!(
        matches!(receipt.status, ReceiptStatus::Accepted),
        "the call waits for its person: {receipt:?}"
    );
    assert!(probe.asked().is_empty(), "nothing of it ran yet");

    // They read its asked record among the second workspace's invocations, as `tilo migrate`
    // reads the questions that wait for them.
    let steps = |workspace: &str| {
        tilo_migrate::provider::caller::Steps::new(
            Arc::clone(&person) as _,
            Caller::local_person("").in_workspace(workspace.to_owned()),
            &daemon.device_key(),
            workspace.to_owned(),
            None,
        )
    };
    let questions = tilo_rt::app()
        .block_on(steps(&studio).questions())
        .expect("the app runtime")
        .expect("the questions read");
    let question = questions
        .iter()
        .find(|question| question.action.ends_with("#publish"))
        .unwrap_or_else(|| panic!("the call's question reads there: {questions:?}"))
        .clone();
    assert_eq!(question.workspace, studio, "{question:?}");
    assert!(
        tilo_rt::app()
            .block_on(steps(&own).questions())
            .expect("the app runtime")
            .unwrap()
            .iter()
            .all(|asked| asked.workspace != studio),
        "the device's own workspace lists none of the second one's questions"
    );

    // The connection is a program of theirs, which never answers its own question: their shell
    // answers it there, and their yes runs the call it answers, once it is admitted again for
    // its caller.
    let record = format!("{studio}/{}", question.record.record);
    let refused = |program: Arc<tilo_action_line::LineClient>| {
        let calls = tilo_api::calls::Calls::over(program);
        let own = tilo_rt::app()
            .block_on(async { calls.await?.answer_asked(&record, true).await })
            .expect("the app runtime")
            .expect_err("a program answers no question of its own");
        let confirmed = tilo_actions::remote::asked::CONFIRMED_BY_THE_SYSTEM;
        assert!(own.to_string().contains(confirmed), "{own:#}");
    };
    refused(Arc::clone(&person));
    // A seat is its process, by its start: a later process at a linked pid is a program.
    let mut ended = a_process();
    drop(session_client(&daemon, &socket, ended.id()));
    ended.kill().unwrap();
    ended.wait().unwrap();
    PEER_PID.store(ended.id(), Ordering::SeqCst);
    let stream = UnixStream::connect(&socket).unwrap();
    refused(Arc::new(
        tilo_action_line::LineClient::of_stream(stream).unwrap(),
    ));
    let resolve = || {
        let mut approve = serde_json::Map::new();
        approve.insert("resolution".into(), serde_json::json!("approve"));
        InvokeRequest::plain(
            RemoteActionTarget {
                provider: tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER.into(),
                address: tilo_actions::ActionAddress::new(
                    question.record.record.clone(),
                    tilo_actions::remote::asked::RESOLVE,
                ),
            },
            approve,
        )
    };
    let (shell, in_shell) = daemon.own_shell_in(&studio).unwrap();
    let resolved = answered(shell.invoke(&in_shell, resolve())).expect("the answer is admitted");
    assert!(
        matches!(resolved.status, ReceiptStatus::Completed { .. }),
        "the answer goes through: {resolved:?}"
    );
    let deadline = std::time::Instant::now() + tilo_test_env::hang_bound();
    while probe.asked().is_empty() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(probe.asked().len(), 1, "their yes runs the call it answers");
    // Their root certifies a key by their own shell alone: the plain session a program opens
    // is refused it, and the press on their shell's link signs the same key.
    let key = ed25519_dalek::SigningKey::from_bytes(&[9; 32])
        .verifying_key()
        .to_bytes();
    let refused = tilo_device_identity::login::daemon::DeviceActions::at(&socket)
        .ask_followed(CERTIFY_KEY, serde_json::json!({"key": hex::encode(key)}))
        .expect_err("a plain session certifies no key by itself");
    assert!(
        refused.message.contains("refused")
            && refused
                .message
                .contains(crate::i18n::t("device-root-action-needs-your-press").as_str()),
        "a plain session is refused the key, told it is the person's own press: {}",
        refused.message
    );
    let certify = InvokeRequest::plain(
        RemoteActionTarget {
            provider: tilo_device_identity::login::PROVIDER.to_owned(),
            address: tilo_actions::ActionAddress::new(
                tilo_device_identity::login::RESOURCE,
                CERTIFY_KEY,
            ),
        },
        serde_json::Map::from_iter([("key".to_owned(), serde_json::json!(hex::encode(key)))]),
    );
    let signed = answered(shell.invoke(&in_shell, certify)).expect("the shell's call is admitted");
    let ReceiptStatus::Completed { output } = signed.status else {
        panic!("their shell signs the key: {:?}", signed.status);
    };
    let certified = output.value.expect("the certify answers its certificate");
    assert!(certified["cert"].is_string(), "{certified}");
    assert!(
        tilo_rt::app()
            .block_on(steps(&studio).questions())
            .expect("the app runtime")
            .unwrap()
            .iter()
            .all(|asked| asked.record.record != question.record.record),
        "the answered question waits no more"
    );

    // A workspace the person is not in refuses their read and their call alike.
    let elsewhere = tilo_desktop_model::WorkspaceId::new().to_string();
    let refused = tilo_rt::app()
        .block_on(steps(&elsewhere).questions())
        .expect("the app runtime")
        .expect_err("a workspace they are not in reads nothing");
    assert!(
        refused
            .to_string()
            .contains(tilo_actions::remote::RESOURCE_READ_REFUSED),
        "{refused:#}"
    );
    let ran = probe.asked().len();
    let refused = answered(person.invoke(
        &Caller::local_person("").in_workspace(elsewhere.clone()),
        publish(),
    ));
    let refusal = match refused {
        Err(error)
        | Ok(tilo_actions::remote::InvocationReceipt {
            status: ReceiptStatus::Rejected { error },
            ..
        }) => error.to_string(),
        Ok(receipt) => panic!("a workspace they are not in runs nothing: {receipt:?}"),
    };
    assert!(
        refusal.contains(&elsewhere) && refusal.contains("does not let you act"),
        "{refusal}"
    );
    assert_eq!(probe.asked().len(), ran, "nothing ran in it");
}

const CLI_TEST: &str =
    "device::local::tests::the_clis_calls_reach_a_second_workspace_through_the_daemon_and_no_other";

/// `tilo ls -w <workspace>` and `tilo do -w <workspace>` on a computer whose person is in two
/// workspaces: the command's calls go to the daemon as every command's do, each naming the
/// workspace it was given, and the second workspace answers them as it admits the person's
/// account. A workspace the person is not in refuses the command, saying so, and runs nothing.
#[test]
fn the_clis_calls_reach_a_second_workspace_through_the_daemon_and_no_other() {
    let Some(root) = isolated_root(CLI_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let own = daemon
        .workspace()
        .expect("the device founds its person's workspace");
    let studio = tilo_desktop_model::WorkspaceId::new();
    let serving = Arc::clone(daemon.serving());
    tilo_rt::app()
        .block_on(async move { serving.found(studio, "Studio").await })
        .expect("the runtime runs the founding")
        .expect("the device founds Studio");
    let studio = studio.to_string();
    let probe = probe(tilo_actions::ConfirmationPolicy::default());
    daemon.provide(ASKS, Arc::clone(&probe) as _);
    let socket = native_endpoint(&daemon, &root);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    // The command's calls, as `tilo` opens them on this computer: over the daemon's socket.
    let calls = runtime
        .block_on(tilo_api::calls::Calls::over(line_client(&socket, OWN)))
        .unwrap();
    assert_eq!(calls.served_workspace(), Some(own.as_str()));
    let ls = |workspace: &str| {
        runtime.block_on(async {
            let workspace = calls.workspace_id(workspace).await?;
            calls.list(Some(&workspace), Some("probe"), None).await
        })
    };

    // `tilo ls probe -w <studio>`: the second workspace lists what the probe offers there, asked
    // of the probe in that workspace.
    let listed = ls(&studio).expect("the second workspace lists what it holds");
    assert!(
        listed.to_string().contains("publish"),
        "the probe's action is listed: {listed:#}"
    );
    let asked_in: Vec<Option<String>> = probe
        .callers()
        .iter()
        .map(|caller| caller.workspace().map(str::to_owned))
        .collect();
    assert!(
        asked_in.contains(&Some(studio.clone())),
        "the listing was asked in the second workspace: {asked_in:?}"
    );

    // `tilo do -w <studio> probe#publish`: the action runs there, once, and the command reads
    // its answer.
    let act = |workspace: &str| {
        runtime.block_on(async {
            let workspace = calls.workspace_id(workspace).await?;
            let started = calls
                .start(
                    Some(&workspace),
                    "probe",
                    "publish",
                    &serde_json::json!({}),
                    "probe#publish",
                )
                .await?;
            calls.follow(Some(&workspace), started).await
        })
    };
    let answer = act(&studio).expect("the action runs in the second workspace");
    assert_eq!(
        answer.get("status").and_then(Value::as_str),
        Some("ok"),
        "{answer:#}"
    );
    assert_eq!(probe.asked().len(), 1, "the action ran once");
    assert!(
        probe
            .callers()
            .last()
            .is_some_and(|caller| caller.workspace() == Some(studio.as_str())),
        "it ran in the second workspace: {:?}",
        probe.callers()
    );

    // `tilo ls probe -w <elsewhere>` and `tilo do -w <elsewhere> probe#publish`, in a workspace the
    // person is not in: each refused, saying which workspace refused it.
    let elsewhere = tilo_desktop_model::WorkspaceId::new().to_string();
    let refused_by = |said: String| {
        assert!(
            said.contains(&elsewhere) && said.contains("does not let you act"),
            "the command says the workspace refused it: {said}"
        );
    };
    let asked_before = probe.callers().len();
    refused_by(format!(
        "{:#}",
        ls(&elsewhere).expect_err("a workspace they are not in lists nothing")
    ));
    refused_by(format!(
        "{:#}",
        act(&elsewhere).expect_err("a workspace they are not in runs nothing")
    ));
    assert_eq!(
        probe.callers().len(),
        asked_before,
        "nothing reached the provider from it"
    );
    assert_eq!(probe.asked().len(), 1, "nothing ran in it");
}

const LAUNCH_TEST: &str =
    "device::local::tests::an_app_starts_in_any_workspace_the_computer_holds_and_no_other";

/// The app a launch test asks for.
const APP: &str = "so.tilo.chat";

/// The daemon's answer to `tilo-runtime --run-app <app> --workspace <workspace>`, as the person's
/// account asks it over the native endpoint at `socket`.
fn launched(socket: &Path, app: &str, workspace: &str) -> Value {
    use std::io::{BufRead as _, Write as _};
    PEER.store(OWN, Ordering::SeqCst);
    PEER_PID.store(0, Ordering::SeqCst);
    let mut stream = UnixStream::connect(socket).unwrap();
    let request = runtime_portal::native::LaunchRequest::new(app, workspace, false);
    writeln!(stream, "{}", serde_json::to_string(&request).unwrap()).unwrap();
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer).unwrap();
    serde_json::from_str(&answer).unwrap()
}

/// A computer holding two workspaces of its person's starts an app in the one its daemon does
/// not show now, as `--run-app APP --workspace W` asks, and that leaves the computer's own
/// workspace where it was. A workspace the computer does not hold is refused, named.
#[test]
fn an_app_starts_in_any_workspace_the_computer_holds_and_no_other() {
    let Some(root) = isolated_root(LAUNCH_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let own = daemon.workspace().unwrap();
    let studio = tilo_desktop_model::WorkspaceId::new();
    let serving = Arc::clone(daemon.serving());
    tilo_rt::app()
        .block_on(async move { serving.found(studio, "Studio").await })
        .expect("the runtime runs the founding")
        .expect("the device founds Studio");
    let studio = studio.to_string();
    let socket = native_endpoint(&daemon, &root);
    // No app is installed here, so a launch the workspace admits ends at the installed package:
    // what it says names the app, never the workspace.
    let not_installed = |answer: &Value| {
        answer
            .get("error")
            .and_then(Value::as_str)
            .is_some_and(|error| error.contains(&format!("{APP} is not installed")))
    };

    let answer = launched(&socket, APP, &studio);
    assert!(
        not_installed(&answer),
        "the launch reaches the app in the second workspace: {answer}"
    );
    assert_eq!(
        daemon.workspace().unwrap(),
        own,
        "the computer's own workspace stays where it was"
    );
    let answer = launched(&socket, APP, &own);
    assert!(
        not_installed(&answer),
        "the launch reaches the app in the computer's own workspace: {answer}"
    );

    let elsewhere = tilo_desktop_model::WorkspaceId::new().to_string();
    let answer = launched(&socket, APP, &elsewhere);
    let refusal = answer
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or_default();
    assert!(
        refusal.contains(&format!("holds no workspace {elsewhere}")),
        "a workspace the computer does not hold is refused, named: {answer}"
    );
}

const DESCENDANT_TEST: &str =
    "device::local::tests::a_process_an_app_started_is_judged_as_that_app_and_never_its_person";

/// A process an app started (the shell in a terminal, a helper it runs) connects to the daemon as
/// a process of the person's account, and is judged as the app it descends from: an action the
/// person may run is refused it as that app's, which holds no grant for it. The person's own
/// process beside it is answered.
#[test]
fn a_process_an_app_started_is_judged_as_that_app_and_never_its_person() {
    use std::io::BufRead as _;
    use tilo_actions::remote::{InvokeRequest, ReceiptStatus, RemoteActionTarget};
    let Some(root) = isolated_root(DESCENDANT_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let probe = probe(tilo_actions::ConfirmationPolicy::default());
    daemon.provide(ASKS, Arc::clone(&probe) as _);
    let socket = native_endpoint(&daemon, &root);
    let publish = || {
        InvokeRequest::plain(
            RemoteActionTarget {
                provider: ASKS.into(),
                address: tilo_actions::ActionAddress::new("probe", "publish"),
            },
            serde_json::Map::new(),
        )
    };
    let in_workspace = Caller::local_person("").in_workspace(workspace.clone());

    // The app the daemon started, and a helper the app started in turn.
    let mut app = std::process::Command::new("/bin/sh")
        .args(["-c", "sleep 60 & echo $!; wait"])
        .stdout(std::process::Stdio::piped())
        .spawn_locked()
        .unwrap();
    let mut said = String::new();
    BufReader::new(app.stdout.take().unwrap())
        .read_line(&mut said)
        .unwrap();
    let helper: u32 = said.trim().parse().unwrap();
    daemon.apps().record_started(app.id(), APP, &workspace);
    assert_eq!(
        daemon.apps().attested(helper),
        Some((APP.to_owned(), workspace)),
        "the helper runs as the app it descends from"
    );

    // The person's own process runs the action.
    let person = line_client(&socket, OWN);
    let receipt = answered(person.invoke(&in_workspace, publish())).expect("the person's call");
    assert!(
        matches!(receipt.status, ReceiptStatus::Completed { .. }),
        "the person's call runs: {receipt:?}"
    );
    assert_eq!(probe.asked().len(), 1);

    // The helper's call is the app's, which holds no grant for it: nothing runs.
    PEER.store(OWN, Ordering::SeqCst);
    PEER_PID.store(helper, Ordering::SeqCst);
    let stream = UnixStream::connect(&socket).unwrap();
    let helpers = tilo_action_line::LineClient::of_stream(stream).unwrap();
    let refusal = match answered(helpers.invoke(&in_workspace, publish())) {
        Err(error)
        | Ok(tilo_actions::remote::InvocationReceipt {
            status: ReceiptStatus::Rejected { error },
            ..
        }) => error,
        Ok(receipt) => panic!("the app's helper acts on its person's authority: {receipt:?}"),
    };
    assert!(
        matches!(refusal, tilo_actions::remote::ActionCallError::NotPermitted),
        "the helper is refused as the app it descends from, which holds no grant: {refusal}"
    );
    assert_eq!(probe.asked().len(), 1, "nothing ran for the helper");

    app.kill().unwrap();
    app.wait().unwrap();
    // The helper outlives the shell that started it; it is ended by its pid.
    let _ = std::process::Command::new("kill")
        .arg(helper.to_string())
        .status_locked();
}

const API_TEST: &str = "device::local::tests::an_apps_api_requests_are_decided_with_its_own_grants_and_never_its_persons";

/// What `client` asks of the API on its connection to the daemon: the answer's status and its
/// body as JSON.
fn api(client: &tilo_action_line::LineClient, method: &str, target: &str) -> (u16, Value) {
    let (status, bytes) = api_bytes(client, method, target, Vec::new(), b"{}");
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// What `client` asks of the API with `headers` and `body`: the answer's status and its bytes.
fn api_bytes(
    client: &tilo_action_line::LineClient,
    method: &str,
    target: &str,
    headers: Vec<(String, String)>,
    body: &[u8],
) -> (u16, Vec<u8>) {
    let (head, answer) = client
        .api_request(method, target, headers, body)
        .expect("the daemon answered");
    let mut bytes = Vec::new();
    loop {
        match answer.recv_timeout(tilo_test_env::hang_bound()) {
            Ok(tilo_action_line::ApiHeard::Piece(piece)) => bytes.extend(piece),
            Ok(tilo_action_line::ApiHeard::End) => break,
            Err(error) => panic!("the answer's body did not end: {error}"),
        }
    }
    (head.status, bytes)
}

/// The API (`/v1`) on the daemon's native endpoint is answered as the connection is admitted. The
/// person's own process runs an action through it; a process an app started, asking the same of
/// the same workspace, is the app, which has no grant for that action: it is refused as such,
/// nothing runs, and the person's account is out of its reach.
#[test]
fn an_apps_api_requests_are_decided_with_its_own_grants_and_never_its_persons() {
    let Some(root) = isolated_root(API_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let probe = probe(tilo_actions::ConfirmationPolicy::default());
    daemon.provide(ASKS, Arc::clone(&probe) as _);
    let socket = native_endpoint(&daemon, &root);
    let publish = format!("/v1/workspaces/{workspace}/resources/probe/actions/publish");

    // The person's own act is their session's connection, the one holding their shell's link: a
    // process of theirs that dialled this socket itself is a program, which reaches their
    // workspace over `/v1` as its frames do, but never their account.
    let person = session_client(&daemon, &socket, 4100);
    let (status, answer) = api(&person, "POST", &publish);
    assert_eq!(status, 200, "the person's call runs: {answer}");
    assert_eq!(probe.asked().len(), 1);
    let program = line_client(&socket, OWN);
    let listing = format!("/v1/workspaces/{workspace}/resources");
    let (status, listed) = api(&program, "GET", &listing);
    assert_eq!(
        status, 200,
        "a program lists its workspace's resources: {listed}"
    );
    let (status, keys) = api(&program, "GET", "/v1/resources/account/keys");
    assert!(
        status >= 400,
        "the person's keys are out of a program's reach: {status} {keys}"
    );

    // A file larger than one request goes up in two pieces and comes back whole.
    let file: Vec<u8> = (0..tilo_actions::remote::api::MAX_API_BODY + 17)
        .map(|index| u8::try_from(index % 251).expect("below 251"))
        .collect();
    let contents = format!(
        "/v1/workspaces/{workspace}/contents/{}",
        blake3::hash(&file)
    );
    let range = |from: usize, to: usize| {
        vec![(
            "content-range".to_owned(),
            format!("bytes {from}-{}/{}", to - 1, file.len()),
        )]
    };
    let split = tilo_actions::remote::api::MAX_API_BODY;
    let (status, _) = api_bytes(&person, "PUT", &contents, range(0, split), &file[..split]);
    assert_eq!(status, 200, "the first piece is kept");
    let (status, put) = api_bytes(
        &person,
        "PUT",
        &contents,
        range(split, file.len()),
        &file[split..],
    );
    assert_eq!(
        status,
        201,
        "the last piece finishes it: {}",
        String::from_utf8_lossy(&put)
    );
    let (status, back) = api_bytes(&person, "GET", &contents, Vec::new(), &[]);
    assert_eq!(status, 200);
    assert!(
        back == file,
        "the same bytes come back: {} of {}",
        back.len(),
        file.len()
    );

    let mut app = std::process::Command::new("/bin/sleep")
        .arg("60")
        .spawn_locked()
        .unwrap();
    daemon.apps().record_started(app.id(), APP, &workspace);
    PEER.store(OWN, Ordering::SeqCst);
    PEER_PID.store(app.id(), Ordering::SeqCst);
    let apps =
        tilo_action_line::LineClient::of_stream(UnixStream::connect(&socket).unwrap()).unwrap();
    let (status, refusal) = api(&apps, "POST", &publish);
    assert_eq!(status, 403, "the app is refused the action: {refusal}");
    assert_eq!(
        refusal.pointer("/error/code").and_then(Value::as_str),
        Some("not_permitted"),
        "{refusal}"
    );
    assert_eq!(probe.asked().len(), 1, "nothing ran for the app");
    let (status, keys) = api(&apps, "GET", "/v1/resources/account/keys");
    assert!(
        status >= 400,
        "the person's keys are out of the app's reach: {status} {keys}"
    );

    app.kill().unwrap();
    app.wait().unwrap();
}

const SHELL_TEST: &str = "device::local::tests::a_shell_the_runtime_tells_of_acts_as_terminal_and_a_forged_record_is_refused";

/// What the daemon answers the shell runtime's record `record`, told on a connection from `pid`
/// of the person's account: the answer's line, `Null` when it is none.
fn told(socket: &Path, pid: u32, record: &runtime_portal::native::ShellRecord) -> Value {
    use std::io::{BufRead as _, Write as _};
    PEER.store(OWN, Ordering::SeqCst);
    PEER_PID.store(pid, Ordering::SeqCst);
    let mut stream = UnixStream::connect(socket).unwrap();
    stream.write_all(&record.line().unwrap()).unwrap();
    let mut answer = String::new();
    let _ = BufReader::new(stream).read_line(&mut answer);
    serde_json::from_str(answer.trim()).unwrap_or(Value::Null)
}

/// The shell runtime tells the daemon of a shell it started for Terminal, as `ush` does for every
/// shell: the shell, and a program typed in it, are judged as Terminal in the workspace from then
/// on. An action the person runs is refused them as Terminal's, which holds no grant for it, and
/// so is what the person's seat keeps (the account this computer is signed in to). A record whose
/// start time is not the shell's, one told by a process that did not start it, and one told by a
/// process in the shell are refused. The person's own programs, the runtime's among them, stay
/// the person's.
#[cfg(target_os = "linux")]
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "the record, its forgeries and what each process reaches, read top to bottom"
)]
fn a_shell_the_runtime_tells_of_acts_as_terminal_and_a_forged_record_is_refused() {
    use runtime_portal::native::ShellRecord;
    use std::io::BufRead as _;
    use tilo_actions::remote::{
        ActionCallError, InvocationReceipt, InvokeRequest, ReceiptStatus, RemoteActionTarget,
        SERVER_ACCOUNT_PROVIDER,
    };
    const TERMINAL: &str = tilo_app_id::apps::TERMINAL;
    let Some(root) = isolated_root(SHELL_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let probe = probe(tilo_actions::ConfirmationPolicy::default());
    daemon.provide(ASKS, Arc::clone(&probe) as _);
    let account = probe_named(
        SERVER_ACCOUNT_PROVIDER,
        tilo_actions::ConfirmationPolicy::default(),
    );
    daemon.provide(SERVER_ACCOUNT_PROVIDER, Arc::clone(&account) as _);
    let socket = native_endpoint(&daemon, &root);
    let publish = |provider: &str| {
        InvokeRequest::plain(
            RemoteActionTarget {
                provider: provider.into(),
                address: tilo_actions::ActionAddress::new("probe", "publish"),
            },
            serde_json::Map::new(),
        )
    };
    let in_workspace = Caller::local_person("").in_workspace(workspace.clone());
    let from = |pid: u32| {
        PEER.store(OWN, Ordering::SeqCst);
        PEER_PID.store(pid, Ordering::SeqCst);
        tilo_action_line::LineClient::of_stream(UnixStream::connect(&socket).unwrap()).unwrap()
    };
    let refusal = |answer: Result<InvocationReceipt, ActionCallError>| match answer {
        Err(error)
        | Ok(InvocationReceipt {
            status: ReceiptStatus::Rejected { error },
            ..
        }) => error,
        Ok(receipt) => panic!("a program in the shell acts on its person's authority: {receipt:?}"),
    };

    // This test stands in for the runtime: the shell is its child, and a program typed in the
    // shell its grandchild.
    let runtime = std::process::id();
    let mut shell = std::process::Command::new("/bin/sh")
        .args(["-c", "sleep 60 & echo $!; wait"])
        .stdout(std::process::Stdio::piped())
        .spawn_locked()
        .unwrap();
    let mut said = String::new();
    BufReader::new(shell.stdout.take().unwrap())
        .read_line(&mut said)
        .unwrap();
    let typed: u32 = said.trim().parse().unwrap();
    let started = crate::apps::process_start_time(shell.id()).unwrap();

    // A record whose start time is not the shell's is refused: a process that took its pid since
    // is never the shell.
    let forged = told(
        &socket,
        runtime,
        &ShellRecord::new(shell.id(), started + 1, TERMINAL, ""),
    );
    assert!(
        forged.get("error").is_some(),
        "a record with another start time is refused: {forged}"
    );
    // A process that did not start the shell tells of nothing.
    let mut beside = a_process();
    let not_its = told(
        &socket,
        beside.id(),
        &ShellRecord::new(shell.id(), started, TERMINAL, ""),
    );
    assert!(
        not_its.get("error").is_some(),
        "a record of a process the teller did not start is refused: {not_its}"
    );
    assert_eq!(
        daemon.apps().attested(typed),
        None,
        "a refused record judges nothing"
    );

    // The runtime tells of its shell, in the primary workspace, as it does when it starts one.
    PEER.store(OWN, Ordering::SeqCst);
    PEER_PID.store(runtime, Ordering::SeqCst);
    assert_eq!(
        ush::shell_record::record_at(&socket, shell.id(), TERMINAL, ""),
        Ok(ush::shell_record::Recorded::In(workspace.clone())),
        "the runtime's primary workspace is the daemon's own"
    );
    let as_terminal = Some((TERMINAL.to_owned(), workspace.clone()));
    assert_eq!(daemon.apps().attested(shell.id()), as_terminal);
    assert_eq!(
        daemon.apps().attested(typed),
        as_terminal,
        "a program typed in the shell acts as Terminal"
    );
    assert_eq!(
        daemon.apps().process_of(typed),
        Some(crate::apps::ProcessOf::Started {
            app: TERMINAL.to_owned(),
            workspace,
            own: false,
        }),
        "with none of the standing of a process the daemon started for Terminal itself"
    );
    assert_eq!(
        daemon.apps().attested(runtime),
        None,
        "the runtime that told of it stays the person's"
    );

    // The person's own program runs the action.
    let person = from(beside.id());
    let receipt = answered(person.invoke(&in_workspace, publish(ASKS))).expect("the person's call");
    assert!(
        matches!(receipt.status, ReceiptStatus::Completed { .. }),
        "the person's call runs: {receipt:?}"
    );
    assert_eq!(probe.asked().len(), 1);

    // The program typed in the shell is Terminal, which holds no grant for it: nothing runs.
    let in_shell = from(typed);
    assert!(
        matches!(
            refusal(answered(in_shell.invoke(&in_workspace, publish(ASKS)))),
            ActionCallError::NotPermitted
        ),
        "a program in the shell is refused as Terminal"
    );
    assert_eq!(
        probe.asked().len(),
        1,
        "nothing ran for the program in the shell"
    );
    // Nor does it reach the account this computer is signed in to.
    let _ = refusal(answered(
        in_shell.invoke(&in_workspace, publish(SERVER_ACCOUNT_PROVIDER)),
    ));
    assert!(
        account.asked().is_empty(),
        "the seat's account is not reached from the shell"
    );

    // A process in the shell cannot tell of another app's shell below it: it is Terminal's.
    let typed_started = crate::apps::process_start_time(typed).unwrap();
    let from_the_shell = told(
        &socket,
        shell.id(),
        &ShellRecord::new(typed, typed_started, "so.tilo.files", ""),
    );
    assert!(
        from_the_shell.get("workspace").is_none(),
        "a process in the shell tells of no shell: {from_the_shell}"
    );
    assert_eq!(daemon.apps().attested(typed), as_terminal);

    for process in [&mut shell, &mut beside] {
        process.kill().unwrap();
        process.wait().unwrap();
    }
    // The program outlives the shell that started it; it is ended by its pid.
    let _ = std::process::Command::new("kill")
        .arg(typed.to_string())
        .status_locked();
}

const UNSEEN_TEST: &str = "device::local::tests::a_shells_endpoint_acts_as_terminal_where_the_daemon_sees_no_process_of_the_person";

/// On Tilo OS the daemon runs as an account of its own and sees none of the person's processes,
/// so it cannot judge a program by the shell above it. The shell runtime's record of a shell is
/// answered as unseen and judges nothing; the shell's own endpoint, which the runtime serves it in
/// place of the daemon's, carries each connection over one the daemon made for Terminal: a call
/// there is refused as Terminal's, the seat's account included, while the person's own program
/// runs it. A connection judged as an app asks for no such connection.
#[cfg(target_os = "linux")]
#[test]
fn a_shells_endpoint_acts_as_terminal_where_the_daemon_sees_no_process_of_the_person() {
    use runtime_portal::native::{ShellLine, ShellRecord};
    use tilo_actions::remote::{
        ActionCallError, InvocationReceipt, InvokeRequest, ReceiptStatus, RemoteActionTarget,
        SERVER_ACCOUNT_PROVIDER,
    };
    const TERMINAL: &str = tilo_app_id::apps::TERMINAL;
    /// A process no daemon sees: above the kernel's largest pid.
    const UNSEEN: u32 = 1 << 30;
    let Some(root) = isolated_root(UNSEEN_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let probe = probe(tilo_actions::ConfirmationPolicy::default());
    daemon.provide(ASKS, Arc::clone(&probe) as _);
    let account = probe_named(
        SERVER_ACCOUNT_PROVIDER,
        tilo_actions::ConfirmationPolicy::default(),
    );
    daemon.provide(SERVER_ACCOUNT_PROVIDER, Arc::clone(&account) as _);
    let socket = native_endpoint(&daemon, &root);
    let publish = |provider: &str| {
        InvokeRequest::plain(
            RemoteActionTarget {
                provider: provider.into(),
                address: tilo_actions::ActionAddress::new("probe", "publish"),
            },
            serde_json::Map::new(),
        )
    };
    let in_workspace = Caller::local_person("").in_workspace(workspace.clone());
    let refusal = |answer: Result<InvocationReceipt, ActionCallError>| match answer {
        Err(error)
        | Ok(InvocationReceipt {
            status: ReceiptStatus::Rejected { error },
            ..
        }) => error,
        Ok(receipt) => panic!("a program in the shell acts on its person's authority: {receipt:?}"),
    };

    // The person's own program runs the action.
    let person = line_client(&socket, OWN);
    let receipt = answered(person.invoke(&in_workspace, publish(ASKS))).expect("the person's call");
    assert!(
        matches!(receipt.status, ReceiptStatus::Completed { .. }),
        "the person's call runs: {receipt:?}"
    );
    assert_eq!(probe.asked().len(), 1);

    // From here on the daemon sees no process of the person's: the runtime's included.
    let mut shell = a_process();
    let started = crate::apps::process_start_time(shell.id()).unwrap();
    assert_eq!(
        told(
            &socket,
            UNSEEN,
            &ShellRecord::new(shell.id(), started, TERMINAL, "")
        ),
        serde_json::json!({ "unseen": true }),
        "a daemon that sees no process of the person's judges nothing by them"
    );
    assert_eq!(daemon.apps().attested(shell.id()), None);

    // The shell's endpoint, as the runtime serves it: a program's connection there is Terminal's.
    let endpoint = ush::shell_record::ShellEndpoint::serve(
        &root.join("shells"),
        "s",
        socket.clone(),
        (TERMINAL, ""),
    )
    .unwrap();
    PEER.store(OWN, Ordering::SeqCst);
    PEER_PID.store(UNSEEN, Ordering::SeqCst);
    let in_shell =
        tilo_action_line::LineClient::of_stream(UnixStream::connect(endpoint.path()).unwrap())
            .unwrap();
    assert!(
        matches!(
            refusal(answered(in_shell.invoke(&in_workspace, publish(ASKS)))),
            ActionCallError::NotPermitted
        ),
        "a program in the shell is refused as Terminal"
    );
    let _ = refusal(answered(
        in_shell.invoke(&in_workspace, publish(SERVER_ACCOUNT_PROVIDER)),
    ));
    assert_eq!(
        probe.asked().len(),
        1,
        "nothing ran for the program in the shell"
    );
    assert!(
        account.asked().is_empty(),
        "the seat's account is not reached from the shell"
    );

    // A connection the daemon judges as an app asks for no connection of a shell.
    daemon
        .apps()
        .record_started(shell.id(), TERMINAL, &workspace);
    let from_an_app = told_line(&socket, shell.id(), &ShellLine::new(TERMINAL, ""));
    assert!(
        from_an_app.get("workspace").is_none(),
        "an app asks for no connection of a shell: {from_an_app}"
    );

    drop(endpoint);
    shell.kill().unwrap();
    shell.wait().unwrap();
}

const OWN_COMPUTER_TEST: &str =
    "device::local::tests::a_terminals_own_computer_calls_reach_the_daemon";

/// A program in the device's own shell asks the daemon itself who its account is (`who`,
/// `login`), where its workspace calls reach the shell's endpoint as Terminal. The shell
/// runtime names both: the daemon's own endpoint and the shell's. `found` is not one of those: it
/// sets people up on Tilo's own screen, so it stays on the shell's endpoint, which refuses every
/// line that is no action frame, and makes no person here. `tilo status --daemon` asks the own
/// endpoint too, and its own test in the CLI says so.
#[test]
fn a_terminals_own_computer_calls_reach_the_daemon() {
    use std::os::unix::fs::PermissionsExt as _;
    const TERMINAL: &str = tilo_app_id::apps::TERMINAL;
    let Some(root) = isolated_root(OWN_COMPUTER_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let socket = native_endpoint(&daemon, &root);
    let endpoint = ush::shell_record::ShellEndpoint::serve(
        &root.join("shells"),
        "s",
        socket.clone(),
        (TERMINAL, ""),
    )
    .unwrap();
    // This account's own endpoint as this computer derives it, with the daemon's socket at it.
    let runtime = root.join("run");
    let own = runtime.join("tilo");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::set_permissions(&own, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::os::unix::fs::symlink(&socket, own.join("native.sock")).unwrap();
    let mut env = tilo_test_env::ScopedEnv::new();
    env.set("XDG_RUNTIME_DIR", &runtime)
        .remove(tilo_machine::DAEMON_PROFILE_VAR);
    let account = tilo_api::daemon::this_computer().unwrap();
    let account_who =
        tilo_api::daemon::who::who_at_within(&account.native(), std::time::Duration::from_secs(5))
            .expect("the account's own endpoint answers who");

    // The device's own shell, as `serve_host` names it: the daemon's own endpoint for who its
    // programs are, and the shell's endpoint for their workspace calls.
    env.set(tilo_machine::DAEMON_NATIVE_VAR, endpoint.path())
        .set(tilo_machine::DAEMON_OWN_VAR, &socket);
    // A workspace call keeps the shell's endpoint: `tilo do` and `tilo ls` in the device's own
    // shell still act as Terminal, as the socket every workspace command names is the shell's.
    assert_eq!(
        tilo_api::calls::daemon_socket().unwrap(),
        endpoint.path(),
        "a workspace call keeps the shell's endpoint"
    );
    let who = tilo_api::daemon::who::who_within(std::time::Duration::from_secs(5))
        .expect("who reaches the daemon itself");
    assert_eq!(who.person, account_who.person, "the account's person");
    assert_eq!(who.device, account_who.device, "the account's device");

    // A login names the same daemon: it answers that an agent is needed, not that it speaks
    // the action wire alone as an app's endpoint does.
    let login = tilo_api::daemon::who::log_in("a ticket", "", "")
        .expect_err("a login with no agent is refused");
    assert!(
        login.contains("the agent that runs on this computer is needed"),
        "the login reaches the daemon's own actions: {login}"
    );

    // Founding in a terminal makes nobody: it stays on the shell's endpoint, which refuses every
    // line that is no action frame, and the account's person stays the one this computer serves.
    let found = tilo_api::daemon::this_computer()
        .unwrap()
        .found(&tilo_api::daemon::Founding::default());
    let refused = found.expect_err("a terminal sets up no person");
    assert!(
        refused.contains("an app's connection speaks the action wire alone"),
        "the call is refused in the daemon's words: {refused}"
    );
    let after =
        tilo_api::daemon::who::who_at_within(&account.native(), std::time::Duration::from_secs(5))
            .expect("the account's own endpoint answers who");
    assert_eq!(
        after.person, account_who.person,
        "the account's person stays"
    );
}

const OWN_SOCKET_TEST: &str = "device::local::tests::a_recorded_programs_connection_to_the_daemons_own_socket_speaks_the_action_wire_alone";

/// A process of the person's account that the daemon does not record asks the daemon's own
/// socket who its account is and is answered, as the person's own programs are. One the daemon
/// records as an app — what a program in a shell is — is refused there: `who`, `found` and
/// `logIn` all speak the action wire alone. The refusal is the daemon's admission of the
/// connection, never a check in a client.
#[test]
fn a_recorded_programs_connection_to_the_daemons_own_socket_speaks_the_action_wire_alone() {
    use std::io::{BufRead as _, Write as _};
    const TERMINAL: &str = tilo_app_id::apps::TERMINAL;

    /// What the daemon at `socket` answers `ask`, made on a connection from process `pid`.
    fn answer(socket: &Path, pid: u32, ask: &Value) -> Value {
        PEER.store(OWN, Ordering::SeqCst);
        PEER_PID.store(pid, Ordering::SeqCst);
        let mut stream = UnixStream::connect(socket).unwrap();
        stream.write_all(format!("{ask}\n").as_bytes()).unwrap();
        let mut line = String::new();
        let _ = std::io::BufReader::new(stream).read_line(&mut line);
        serde_json::from_str(line.trim()).unwrap_or(Value::Null)
    }

    let Some(root) = isolated_root(OWN_SOCKET_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let socket = native_endpoint(&daemon, &root);
    let who = serde_json::json!({"native": tilo_api::daemon::who::WHO});

    // A process the daemon records as nothing is the person's own: who it is is answered.
    let unrecorded = answer(&socket, 0, &who);
    assert!(
        unrecorded.get("device").and_then(Value::as_str).is_some(),
        "an unrecorded process of the account is answered who it is: {unrecorded}"
    );

    // A process recorded as an app is refused every line that is no action frame, on every
    // verb a terminal's program asks of the daemon itself.
    let mut app = a_process();
    daemon.apps().record_started(app.id(), TERMINAL, &workspace);
    let log_in = serde_json::json!({"ticket": "K7Q-MX2P", "agent": "", "label": ""});
    for ask in [
        who,
        serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": tilo_device_identity::login::FOUND, "arguments": {}}}),
        serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": {"name": tilo_device_identity::login::LOG_IN, "arguments": log_in}}),
    ] {
        let refused = answer(&socket, app.id(), &ask);
        assert_eq!(
            refused.pointer("/error/message").and_then(Value::as_str),
            Some("an app's connection speaks the action wire alone"),
            "a recorded app's {ask} is refused as the action wire alone: {refused}"
        );
    }
    app.kill().unwrap();
    app.wait().unwrap();
}

const A_PROGRAMS_FRAME_TEST: &str =
    "device::local::tests::a_frame_of_the_account_that_is_not_the_linked_seat_is_a_program";

/// A connection of the person's account that is not their session's link is a program of theirs,
/// and its frames act as one: the device installs a development build for the person's own
/// connection alone, never for a plain program of the account. The seat's own connection would
/// be that person's own act; a process that dialled the socket itself is not, whatever account it
/// runs under.
#[test]
fn a_frame_of_the_account_that_is_not_the_linked_seat_is_a_program() {
    let Some(root) = isolated_root(A_PROGRAMS_FRAME_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let socket = native_endpoint(&daemon, &root);
    // Whom a client names does not count: the daemon decides by the account connecting.
    let anyone = Caller::local_system();
    let request = tilo_actions::remote::InvokeRequest::plain(
        tilo_actions::remote::RemoteActionTarget {
            provider: crate::device::packages::PROVIDER.to_owned(),
            address: tilo_actions::ActionAddress::new(
                crate::device::packages::resource(&daemon.device_key()),
                "install-dev",
            ),
        },
        serde_json::Map::new(),
    );
    let answered = line_client(&socket, OWN)
        .invoke(&anyone, request)
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the daemon answered the call");
    let refusal = match answered {
        Err(error) => error.to_string(),
        Ok(receipt) => match receipt.status {
            tilo_actions::remote::ReceiptStatus::Rejected { error } => error.to_string(),
            other => panic!("a plain program installed a development build: {other:?}"),
        },
    };
    assert!(
        refusal.contains("a development build is installed by the person"),
        "the call is judged a program's, not the person's own act: {refusal}"
    );
}

/// What the daemon answers `ask`, made on a connection from `pid` of the person's account: the
/// answer's line, `Null` when it is none.
fn told_line(socket: &Path, pid: u32, ask: &runtime_portal::native::ShellLine) -> Value {
    use std::io::{BufRead as _, Write as _};
    PEER.store(OWN, Ordering::SeqCst);
    PEER_PID.store(pid, Ordering::SeqCst);
    let mut stream = UnixStream::connect(socket).unwrap();
    stream.write_all(&ask.line().unwrap()).unwrap();
    let mut answer = String::new();
    let _ = BufReader::new(stream).read_line(&mut answer);
    serde_json::from_str(answer.trim()).unwrap_or(Value::Null)
}

const OWN_LINE_TEST: &str =
    "device::local::tests::an_apps_own_process_keeps_reads_back_and_is_keyed_on_its_daemon_line";

/// A process standing in for one the daemon started, alive until it is ended.
fn a_process() -> std::process::Child {
    std::process::Command::new("cat")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn_locked()
        .unwrap()
}

/// `client`'s call of `target` with `argument`: the value answered, or the reason refused.
fn called(
    client: &tilo_action_line::LineClient,
    target: tilo_actions::remote::RemoteActionTarget,
    argument: Value,
) -> Result<Value, String> {
    use tilo_actions::remote::{ActionCallError, InvokeRequest, ReceiptStatus};
    let argument = match argument {
        Value::Object(fields) => fields,
        _ => serde_json::Map::new(),
    };
    let answer = client
        .invoke(
            &Caller::local_person(""),
            InvokeRequest::plain(target, argument),
        )
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the daemon answers on the line");
    match answer {
        Err(ActionCallError::Refused { reason }) => Err(reason),
        Err(other) => Err(other.to_string()),
        Ok(receipt) => match receipt.status {
            ReceiptStatus::Completed { output } => Ok(output.value.unwrap_or_default()),
            ReceiptStatus::Rejected {
                error: ActionCallError::Refused { reason },
            } => Err(reason),
            other => Err(format!("{other:?}")),
        },
    }
}

/// The line the daemon makes for the process `pid` of `app` in `workspace`, as a client.
fn own_line(
    daemon: &Arc<Daemon>,
    (pid, app, workspace): (u32, &str, &str),
) -> tilo_action_line::LineClient {
    let line = crate::daemon::own_lines(daemon)(pid, app, workspace, None).unwrap();
    tilo_action_line::LineClient::of_stream(UnixStream::from(line)).unwrap()
}

/// The tilolang process the daemon started to run an app's own instances is answered on the line
/// the daemon handed it, as that app's own connection, and as nothing else: it keeps its secret
/// and reads it back with nobody asked, is answered one key per purpose, the same on every ask,
/// and is refused another app's item. A task's host of the same app is refused all of it, and
/// a line whose process ended speaks for nobody.
#[test]
fn an_apps_own_process_keeps_reads_back_and_is_keyed_on_its_daemon_line() {
    use tilo_workspace_records::vault as workspace_vault;
    const BRIDGE: &str = "so.tilo.bridge";
    const READER: &str = "so.tilo.reader";
    const TOKEN: &str = "made-up-bridge-token-0123456789abcdef";
    let Some(root) = isolated_root(OWN_LINE_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().expect("the workspace");
    let (mut bridge, mut reader, mut task) = (a_process(), a_process(), a_process());
    daemon
        .apps()
        .record_own_tilolang(bridge.id(), BRIDGE, &workspace);
    daemon
        .apps()
        .record_own_tilolang(reader.id(), READER, &workspace);
    daemon.apps().record_started(task.id(), BRIDGE, &workspace);
    let bridges = own_line(&daemon, (bridge.id(), BRIDGE, &workspace));
    let readers = own_line(&daemon, (reader.id(), READER, &workspace));
    let tasks = own_line(&daemon, (task.id(), BRIDGE, &workspace));

    // The bridge keeps its token, and reads it back with nobody asked.
    let kept = called(
        &bridges,
        workspace_vault::target(workspace_vault::KEEP),
        serde_json::json!({"purpose": "bot-token", "value": TOKEN}),
    )
    .expect("the bridge's own process keeps its token");
    let kept: workspace_vault::Kept = serde_json::from_value(kept).unwrap();
    let released = called(
        &bridges,
        workspace_vault::ItemRef::target(&kept.reference, workspace_vault::RELEASE),
        Value::Null,
    )
    .expect("and reads it back");
    let released: workspace_vault::Released = serde_json::from_value(released).unwrap();
    assert_eq!(released.secret, TOKEN);

    // One key per purpose, the same on every ask.
    let key = |client: &tilo_action_line::LineClient, purpose: &str| {
        called(
            client,
            workspace_vault::target(workspace_vault::DEVICE_KEY),
            serde_json::json!({ "purpose": purpose }),
        )
        .map(|key| serde_json::from_value::<workspace_vault::DeviceKey>(key).unwrap())
    };
    let first = key(&bridges, "grayjay-noise").expect("the bridge's process is keyed");
    assert_eq!(key(&bridges, "grayjay-noise").unwrap(), first);
    assert_ne!(key(&bridges, "signing").unwrap(), first);
    assert_ne!(key(&readers, "grayjay-noise").unwrap(), first);

    // The reader's own process is refused the bridge's item.
    assert!(
        called(
            &readers,
            workspace_vault::ItemRef::target(&kept.reference, workspace_vault::RELEASE),
            Value::Null
        )
        .is_err_and(|refused| refused.contains(READER)),
        "another app's own process is refused the bridge's item"
    );

    // A task's host of the bridge runs code that is not the bridge's: refused all of it.
    let from_a_task = tilo_person_services::vault_release::from_a_tilolang_process(BRIDGE);
    assert_eq!(key(&tasks, "grayjay-noise"), Err(from_a_task.clone()));
    assert_eq!(
        called(
            &tasks,
            workspace_vault::ItemRef::target(&kept.reference, workspace_vault::RELEASE),
            Value::Null
        ),
        Err(from_a_task.clone())
    );
    assert_eq!(
        called(
            &tasks,
            workspace_vault::target(workspace_vault::KEEP),
            serde_json::json!({"purpose": "bot-token", "value": TOKEN}),
        ),
        Err(from_a_task)
    );

    // Once the bridge's process ended, its line speaks for nobody.
    bridge.kill().unwrap();
    bridge.wait().unwrap();
    assert!(
        key(&bridges, "grayjay-noise").is_err_and(|refused| refused.contains("no longer")),
        "a line outliving its process is refused"
    );
    for process in [&mut reader, &mut task] {
        process.kill().unwrap();
        process.wait().unwrap();
    }
}

const HOST_SHELL_TEST: &str =
    "device::local::tests::only_the_persons_terminal_is_answered_with_the_computers_own_shell";

/// An app's line asks the daemon for this computer's own shell. Who asks is what the daemon
/// recorded of the process at the line's other end, never what the open says: another app that
/// says no agent asks is refused it, and so is a program running in one of Terminal's shells.
/// The process the daemon runs Terminal's own windows in is refused it when its open says an
/// agent asks, and otherwise goes on to what is checked on each open: here, that the Terminal
/// this computer holds is no installed package declaring shells, so no shell opens.
#[test]
fn only_the_persons_terminal_is_answered_with_the_computers_own_shell() {
    use tilo_actions::remote::shell::ShellOpen;
    const NOTES: &str = "so.tilo.notes";
    const TERMINAL: &str = tilo_app_id::apps::TERMINAL;
    let Some(root) = isolated_root(HOST_SHELL_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().expect("the workspace");
    let (mut notes, mut window, mut program) = (a_process(), a_process(), a_process());
    daemon
        .apps()
        .record_own_tilolang(notes.id(), NOTES, &workspace);
    daemon
        .apps()
        .record_own_tilolang(window.id(), TERMINAL, &workspace);
    daemon
        .apps()
        .record_started(program.id(), TERMINAL, &workspace);
    let refusal = |pid: u32, app: &str, agent: bool| {
        let opened = own_line(&daemon, (pid, app, &workspace)).open_shell(ShellOpen {
            target: serde_json::json!({"kind": "host"}),
            cols: 80,
            rows: 24,
            agent,
            ..ShellOpen::default()
        });
        match opened {
            Err(tilo_actions::remote::ActionCallError::Refused { reason }) => reason,
            other => panic!("{app} is refused this computer's own shell: {other:?}"),
        }
    };

    assert_eq!(
        refusal(notes.id(), NOTES, false),
        format!(
            "{NOTES} may not open this computer's own shell: only Terminal opens it, for the \
             person whose computer this is"
        )
    );
    assert_eq!(
        refusal(program.id(), TERMINAL, false),
        format!(
            "{TERMINAL} may not open this computer's own shell: only Terminal opens it, for the \
             person whose computer this is"
        ),
        "a program in one of Terminal's shells is the app, never the person"
    );
    assert_eq!(
        refusal(window.id(), TERMINAL, true),
        "Agents may not open this computer's own shell"
    );
    assert_eq!(
        refusal(window.id(), TERMINAL, false),
        format!(
            "{TERMINAL} may not open shells: its package does not declare that it does \
             (`uses shell`)"
        ),
        "the person's Terminal is asked on each open whether it is still installed with shells"
    );
    for process in [&mut notes, &mut window, &mut program] {
        process.kill().unwrap();
        process.wait().unwrap();
    }
}

const OWN_WATCH_TEST: &str =
    "device::local::tests::a_launched_apps_line_watches_the_workspace_as_the_persons_session_does";

/// The first piece of the event stream `client` opens on `target`: the answer's status and what
/// the stream said first. The stream runs on; the piece is what a watch is answered with.
fn first_event(client: &tilo_action_line::LineClient, target: &str) -> (u16, String) {
    let (head, answer) = client
        .api_request("GET", target, Vec::new(), b"")
        .expect("the daemon answered");
    match answer.recv_timeout(tilo_test_env::hang_bound()) {
        Ok(tilo_action_line::ApiHeard::Piece(piece)) => {
            (head.status, String::from_utf8_lossy(&piece).into_owned())
        }
        Ok(tilo_action_line::ApiHeard::End) => (head.status, String::new()),
        Err(error) => panic!("the stream said nothing: {error}"),
    }
}

/// A process the daemon launched for an app, a connector's program reaching the daemon through
/// the SDK on the line handed to it, watches the workspace over `/v1` as the person's session
/// does: the watch reads the workspace's invocations through the device's one record reader, and
/// is never refused as if the device read no records.
#[test]
fn a_launched_apps_line_watches_the_workspace_as_the_persons_session_does() {
    let Some(root) = isolated_root(OWN_WATCH_TEST) else {
        return;
    };
    // The app the line is for, and the runtime it runs on, are installed on this device as a
    // person's are before their device's daemon starts: a daemon lists the apps its store
    // holds once it starts. A process recorded as started is no installed app.
    let store = tilo_paths::device_data_dir().expect("this device's app store");
    test_server::dev_apps::furnish_store(&store, &[APP]);
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().expect("the workspace");
    let socket = native_endpoint(&daemon, &root);
    let person = session_client(&daemon, &socket, 4100);
    let mut app = a_process();
    daemon.apps().record_started(app.id(), APP, &workspace);
    let apps = own_line(&daemon, (app.id(), APP, &workspace));

    let target = format!("/v1/workspaces/{workspace}/events?path={APP}");
    let (theirs, their_first) = first_event(&person, &target);
    assert_eq!(theirs, 200, "the person's session watches: {their_first}");
    let (status, first) = first_event(&apps, &target);
    assert_eq!(status, 200, "the app's line watches: {first}");
    assert!(
        !first.contains("event: error"),
        "the app's watch reads the workspace through the device's reader: {first}"
    );

    app.kill().unwrap();
    app.wait().unwrap();
}

const OTHERS_CALLS_TEST: &str =
    "device::local::tests::a_launched_apps_watch_never_carries_a_call_on_records_it_may_not_read";

/// What the event stream `answer` says until `seen` holds of what it said so far, or `quiet`
/// passes with nothing more said: everything it said.
fn heard_until(
    answer: &std::sync::mpsc::Receiver<tilo_action_line::ApiHeard>,
    quiet: std::time::Duration,
    seen: impl Fn(&str) -> bool,
) -> String {
    let mut heard = String::new();
    while let Ok(tilo_action_line::ApiHeard::Piece(piece)) = answer.recv_timeout(quiet) {
        heard.push_str(&String::from_utf8_lossy(&piece));
        if seen(&heard) {
            break;
        }
    }
    heard
}

/// A launched app watches the workspace with its own grants, never its person's: the person's
/// call on records the app holds no grant for reaches the person's watch, and the app's watch
/// says nothing of it, neither the call nor what it was asked with.
#[test]
fn a_launched_apps_watch_never_carries_a_call_on_records_it_may_not_read() {
    const ASKED_WITH: &str = "asked-with-words-only-its-person-reads";
    let Some(root) = isolated_root(OTHERS_CALLS_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().expect("the workspace");
    let probe = probe(tilo_actions::ConfirmationPolicy::default());
    daemon.provide(ASKS, Arc::clone(&probe) as _);
    let socket = native_endpoint(&daemon, &root);
    let person = session_client(&daemon, &socket, 4100);
    let mut app = a_process();
    daemon.apps().record_started(app.id(), APP, &workspace);
    let apps = own_line(&daemon, (app.id(), APP, &workspace));

    let watch = format!("/v1/workspaces/{workspace}/events");
    let (_, theirs) = person
        .api_request("GET", &watch, Vec::new(), b"")
        .expect("the person's session watches");
    let (_, its) = apps
        .api_request("GET", &watch, Vec::new(), b"")
        .expect("the app's line watches");
    let quiet = std::time::Duration::from_secs(3);
    heard_until(&theirs, quiet, |_| false);
    heard_until(&its, quiet, |_| false);

    let publish = format!("/v1/workspaces/{workspace}/resources/probe/actions/publish");
    let body = serde_json::json!({ "note": ASKED_WITH }).to_string();
    let (status, called) = api_bytes(&person, "POST", &publish, Vec::new(), body.as_bytes());
    let called: Value = serde_json::from_slice(&called).unwrap_or(Value::Null);
    assert_eq!(status, 200, "the person's call runs: {called}");
    assert_eq!(probe.asked().len(), 1);
    let invocation = called["invocation"]
        .as_str()
        .expect("the call names its invocation")
        .to_owned();

    let told = heard_until(&theirs, tilo_test_env::hang_bound(), |heard| {
        heard.contains(&invocation)
    });
    assert!(
        told.contains(&invocation),
        "the person's watch carries their call: {told}"
    );
    let told = heard_until(&its, quiet, |_| false);
    for secret in [invocation.as_str(), ASKED_WITH, "publish"] {
        assert!(
            !told.contains(secret),
            "the app's watch carries nothing of a call on records it may not read ({secret}): {told}"
        );
    }

    app.kill().unwrap();
    app.wait().unwrap();
}

/// `workspace` lets `app` do `kinds` on what `node` names, as its person decides it: the
/// workspace's own app-grant action, asked on the person's connection, which decides the change
/// as every grant is and keeps it in the workspace.
pub(crate) fn grant_app(
    daemon: &Arc<Daemon>,
    workspace: &str,
    app: &str,
    (node, kinds): (tilo_action_policy::TreePath, tilo_action_types::KindSet),
) {
    use tilo_actions::remote::{
        ActionProvider as _, InvokeArgument, ReceiptStatus, RemoteActionTarget, WORKSPACE_APP_GRANT,
    };
    let (tree, caller) = daemon
        .connection_tree_in(Some(workspace))
        .expect("the person's own connection reaches the workspace");
    let kinds = if kinds.contains(tilo_action_types::ActionKind::Undoable)
        || kinds.contains(tilo_action_types::ActionKind::Outside)
    {
        "all"
    } else {
        "read"
    };
    let request = crate::device::test_support::invoke_request(
        RemoteActionTarget::workspace_governance(workspace, WORKSPACE_APP_GRANT),
        InvokeArgument::Json(serde_json::Map::from_iter([
            ("app".to_owned(), Value::String(app.to_owned())),
            ("node".to_owned(), Value::String(node.to_string())),
            ("kinds".to_owned(), Value::String(kinds.to_owned())),
            ("allowed".to_owned(), Value::Bool(true)),
        ])),
    );
    let receipt = tree
        .invoke(&caller, request)
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the workspace answers the person's grant")
        .expect("the workspace admits the person's grant");
    assert!(
        matches!(receipt.status, ReceiptStatus::Completed { .. }),
        "the grant is committed: {:?}",
        receipt.status
    );
}

const ANOTHER_APPS_GRANT_TEST: &str =
    "device::local::tests::a_grant_to_another_app_lets_a_launched_app_see_no_call";

/// A grant the person gave one app reads nothing for another: with Reader let read probe's
/// records, a launched Chat, granted nothing, still hears nothing of the person's call there.
#[test]
fn a_grant_to_another_app_lets_a_launched_app_see_no_call() {
    const ASKED_WITH: &str = "asked-with-words-only-its-person-reads";
    const READER: &str = "so.tilo.reader";
    let Some(root) = isolated_root(ANOTHER_APPS_GRANT_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().expect("the workspace");
    let probe = probe(tilo_actions::ConfirmationPolicy::default());
    daemon.provide(ASKS, Arc::clone(&probe) as _);
    grant_app(
        &daemon,
        &workspace,
        READER,
        (
            tilo_action_policy::TreePath::workspace(&workspace).app(ASKS),
            tilo_action_types::KindSet::READ,
        ),
    );
    let socket = native_endpoint(&daemon, &root);
    let person = session_client(&daemon, &socket, 4100);
    let mut app = a_process();
    daemon.apps().record_started(app.id(), APP, &workspace);
    let apps = own_line(&daemon, (app.id(), APP, &workspace));

    let watch = format!("/v1/workspaces/{workspace}/events");
    let (_, theirs) = person
        .api_request("GET", &watch, Vec::new(), b"")
        .expect("the person's session watches");
    let (_, its) = apps
        .api_request("GET", &watch, Vec::new(), b"")
        .expect("the app's line watches");
    let quiet = std::time::Duration::from_secs(3);
    heard_until(&theirs, quiet, |_| false);
    heard_until(&its, quiet, |_| false);

    let publish = format!("/v1/workspaces/{workspace}/resources/probe/actions/publish");
    let body = serde_json::json!({ "note": ASKED_WITH }).to_string();
    let (status, called) = api_bytes(&person, "POST", &publish, Vec::new(), body.as_bytes());
    let called: Value = serde_json::from_slice(&called).unwrap_or(Value::Null);
    assert_eq!(status, 200, "the person's call runs: {called}");
    let invocation = called["invocation"]
        .as_str()
        .expect("the call names its invocation")
        .to_owned();

    let told = heard_until(&theirs, tilo_test_env::hang_bound(), |heard| {
        heard.contains(&invocation)
    });
    assert!(
        told.contains(&invocation),
        "the person's watch carries their call: {told}"
    );
    let told = heard_until(&its, quiet, |_| false);
    for secret in [invocation.as_str(), ASKED_WITH, "publish"] {
        assert!(
            !told.contains(secret),
            "Reader's grant reads nothing for Chat ({secret}): {told}"
        );
    }

    app.kill().unwrap();
    app.wait().unwrap();
}

const DEVICES_TEST: &str =
    "device::local::tests::a_daemon_founds_its_person_workspace_and_lists_itself_in_their_devices";

/// A computer whose person has no workspace yet founds theirs when its daemon first needs one,
/// and lists itself in the record of their devices in the same breath: the entry that lists this
/// device and, where it keeps their root, the mark that says so. Both are kept, the record is
/// placed, and a write of it after the founding finds it.
#[test]
fn a_daemon_founds_its_person_workspace_and_lists_itself_in_their_devices() {
    use tilo_workspace_service::workspaces::person_workspace::devices;

    let Some(root) = isolated_root(DEVICES_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let own = daemon
        .workspace()
        .expect("the device founds its person's workspace");
    let serving = Arc::clone(daemon.serving());
    let cert = serving.device_cert();
    let person = cert.user_public_key;
    let copies = serving.copies().clone();
    let read = tilo_rt::app()
        .block_on({
            let copies = copies.clone();
            async move { devices::of(&copies, &person).await }
        })
        .expect("the runtime runs the read");
    assert!(
        read.listed(&person)
            .iter()
            .any(|listed| listed.cert.device_public_key == cert.device_public_key),
        "the device that founded {own} is listed in the record of its person's devices: {read:?}"
    );
    // The record is placed: this device's own write of it after the founding finds it.
    let kept = tilo_rt::app()
        .block_on(async move {
            devices::keep_own_fact(&copies, &cert, devices::SEEN_FACT, "0000000000000000").await
        })
        .expect("the runtime runs the write");
    assert_eq!(
        kept,
        Ok(()),
        "a later write of the record of the person's devices finds the record its founding placed"
    );
}

/// A grant to a program names the image it runs: the path the kernel gave it and the SHA-256 of
/// the bytes there. Another binary later at the same path is not that program, so the grant is
/// refused and the person is asked again.
#[test]
fn a_grant_to_a_program_names_the_image_it_runs_not_its_path_alone() {
    use tilo_action_policy::Grantee;
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("tool");
    // A binary whose bytes are ours to change, and that stays running while it is asked about.
    let copied = |tail: &[u8]| {
        use std::os::unix::fs::PermissionsExt as _;
        let mut bytes = std::fs::read("/bin/sleep").unwrap();
        bytes.extend_from_slice(tail);
        std::fs::write(&program, bytes).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut child = std::process::Command::new(&program)
            .arg("30")
            .spawn_locked()
            .unwrap();
        let image = image_of(child.id()).expect("the running image");
        child.kill().unwrap();
        child.wait().unwrap();
        image
    };
    let first = copied(&[]);
    let second = copied(&[0_u8]);
    assert_eq!(first.0, second.0, "the kernel names one path for both");
    assert_ne!(first.1, second.1, "another image at the same path");
    let granted = Grantee::Program {
        path: first.0.clone(),
        sha256: first.1,
    };
    assert!(granted.is_program(&first.0, &first.1), "the image granted");
    let caller = |image: &(String, [u8; 32])| {
        tilo_actions::remote::Caller::local_person(String::from("person"))
            .from_program("a program")
            .with_program_image(image.0.clone(), image.1)
    };
    let replaced = caller(&second);
    assert!(
        !replaced
            .program_image()
            .is_some_and(|(path, sha256)| granted.is_program(path, &sha256)),
        "another binary at the path is no program the grant names"
    );
}

/// A session surface whose binary differs from its installed record is refused: the seat binds
/// its ticket only on the image the record signs.
#[test]
fn the_seat_refuses_a_session_surface_running_another_binary_at_the_path() {
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("surface");
    let copied = |tail: &[u8]| {
        use std::os::unix::fs::PermissionsExt as _;
        let mut bytes = std::fs::read("/bin/sleep").unwrap();
        bytes.extend_from_slice(tail);
        std::fs::write(&program, bytes).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let child = std::process::Command::new(&program)
            .arg("30")
            .spawn_locked()
            .unwrap();
        let image = image_of(child.id()).expect("the running image");
        (image, child)
    };
    let (installed, mut first) = copied(&[]);
    assert!(matches_image(first.id(), &(installed.0.clone().into(), installed.1)).is_ok());
    first.kill().unwrap();
    first.wait().unwrap();
    let (other, mut second) = copied(&[0_u8]);
    let refused = matches_image(second.id(), &(installed.0.clone().into(), installed.1));
    let Err(ProgramMismatch::Other { ran, .. }) = refused else {
        panic!("another binary at the path is refused as another image: {refused:?}");
    };
    assert_eq!(ran.0, other.0);
    assert_ne!(ran.1, installed.1);
    second.kill().unwrap();
    second.wait().unwrap();
}

const PROGRAM_BOUND_TEST: &str = "device::local::tests::a_program_its_person_granted_in_one_workspace_reaches_nothing_in_another";

/// A path its person's grant may name: a binary of the system, never a temporary one.
const GRANTED_PROGRAM: &str = "/bin/sleep";

/// A daemon whose person founded Studio beside their own workspace and gave the program at
/// [`GRANTED_PROGRAM`] a grant to read Notes in their own workspace alone: the daemon, their
/// own workspace, Studio and the person.
fn granted_notes_in_own(root: &Path) -> (Arc<Daemon>, String, String, String) {
    use tilo_action_policy::{Answer, Grant, Grantee, TreePath};
    use tilo_action_types::KindSet;
    use tilo_peer_state::workspace_membership::WorkspaceMembershipCommand;
    let daemon = Arc::new(Daemon::start_reporting(root, &mut |_| {}).unwrap());
    let own = daemon
        .workspace()
        .expect("the device founds its person's workspace");
    let studio = tilo_desktop_model::WorkspaceId::new();
    let serving = Arc::clone(daemon.serving());
    let founding = Arc::clone(&serving);
    tilo_rt::app()
        .block_on(async move { founding.found(studio, "Studio").await })
        .expect("the runtime runs the founding")
        .expect("the device founds Studio");
    let copies = serving.copies();
    let person = hex::encode(copies.device_cert().user_public_key);
    let grant = Grant::new(
        "program:tool",
        Grantee::Program {
            path: GRANTED_PROGRAM.to_owned(),
            sha256: [3; 32],
        },
        TreePath::workspace(&own).app("tilo.notes"),
        KindSet::READ,
        Answer::Allow,
        Grantee::person(&person),
    );
    tilo_rt::app()
        .handle()
        .block_on(copies.commit_own_change(&own, WorkspaceMembershipCommand::Grant { grant }, None))
        .expect("the person's grant is written");
    (daemon, own, studio.to_string(), person)
}

/// The tree and caller of the program at `path` in `workspace`, as the daemon takes its
/// connection with the image the kernel named.
fn program_in(
    daemon: &Arc<Daemon>,
    workspace: &str,
    path: &str,
) -> (tilo_api::session::Provider, Caller) {
    let image = (path.to_owned(), [3; 32]);
    daemon
        .program_tree_from(Some(workspace), "tool", Some(&image))
        .expect("the program's tree")
}

/// A program its person gave a grant in one of their workspaces is held to their grants in every
/// workspace from the connection the daemon takes for it: in the workspace of its grant it reaches
/// what the grant names and nothing beside it, and in another workspace, where they gave it
/// nothing, it reaches nothing. Its person reaches both, and a program they gave nothing is them.
#[test]
fn a_program_its_person_granted_in_one_workspace_reaches_nothing_in_another() {
    use tilo_action_policy::TreePath;
    use tilo_action_types::ActionKind;
    use tilo_workspace_service::workspaces::server_controls::caller_may;
    let Some(root) = isolated_root(PROGRAM_BOUND_TEST) else {
        return;
    };
    let (daemon, own, studio, person) = granted_notes_in_own(&root);
    let copies = daemon.serving().copies();
    let may = |caller: &Caller, (workspace, app): (&str, &str)| {
        let policy = tilo_rt::app()
            .handle()
            .block_on(copies.policy_of(workspace))
            .expect("the workspace's policy");
        let node = TreePath::workspace(workspace).app(app);
        caller_may(&policy, caller, &node, ActionKind::Read)
    };
    let granted = program_in(&daemon, &own, GRANTED_PROGRAM).1;
    assert!(
        may(&granted, (&own, "tilo.notes")),
        "within its grant it reads"
    );
    assert!(
        !may(&granted, (&own, "tilo.chat")),
        "beside its grant nothing"
    );
    let elsewhere = program_in(&daemon, &studio, GRANTED_PROGRAM).1;
    assert!(
        !may(&elsewhere, (&studio, "tilo.notes")),
        "where its person gave it nothing it reads nothing"
    );
    let person = Caller::local_person(person);
    assert!(
        may(&person, (&studio, "tilo.notes")),
        "its person reads there"
    );
    let ungranted = program_in(&daemon, &studio, "/bin/true").1;
    assert!(
        may(&ungranted, (&studio, "tilo.notes")),
        "a program nobody gave a grant is its person"
    );
}

const PROGRAM_READS_TEST: &str =
    "device::local::tests::a_program_granted_in_one_workspace_reads_and_finds_nothing_in_another";

/// The daemon's own reader, which reads and search decide by, holds a program its person gave a
/// grant in their own workspace alone to nothing in Studio: a record kept there answers it
/// exactly as one nobody wrote, and search finds neither. Its person, and a program they gave
/// nothing, read the kept record.
#[test]
fn a_program_granted_in_one_workspace_reads_and_finds_nothing_in_another() {
    use tilo_actions::remote::{ActionProvider as _, ResourceAddress, ResourceCopy};
    use tilo_workspace_service::workspaces::fixtures;
    const APP: (&str, &str) = ("so.tilo.garden", "so.tilo.garden.Bed");
    let Some(root) = isolated_root(PROGRAM_READS_TEST) else {
        return;
    };
    let (daemon, _, studio, person) = granted_notes_in_own(&root);
    let copies = daemon.serving().copies();
    fixtures::declare_record_kind_named(copies, APP.0, APP.1);
    tilo_rt::app()
        .handle()
        .block_on(async {
            fixtures::runs_app(copies, &studio, APP.0).await?;
            copies
                .author_record(&studio, (APP.0, APP.1, "kept"), |document| {
                    use automerge::transaction::Transactable as _;
                    document
                        .put(automerge::ROOT, "body", "roses")
                        .map_err(|error| error.to_string())
                })
                .await
        })
        .expect("Studio runs the app and keeps its record");
    let reads = daemon
        .action_provider()
        .expect("the daemon's provider")
        .resource_reads()
        .expect("the daemon's reader");
    let address = |record: &str| ResourceAddress {
        workspace: studio.clone(),
        app: APP.0.to_owned(),
        record: record.to_owned(),
    };
    let read = |caller: &Caller, record: &str| {
        let answer = tilo_rt::app()
            .handle()
            .block_on(reads.read(caller, &address(record)));
        let found = tilo_rt::app()
            .handle()
            .block_on(reads.may_read(caller, &address(record)));
        (answer, found)
    };
    let program = program_in(&daemon, &studio, GRANTED_PROGRAM).1;
    let (kept, found_kept) = read(&program, "kept");
    let (made_up, found_made_up) = read(&program, "never");
    assert_eq!(
        format!("{kept:?}"),
        format!("{made_up:?}"),
        "a record kept where it was given nothing answers as one nobody wrote"
    );
    assert!(!matches!(kept, Ok(ResourceCopy::Document(_))), "{kept:?}");
    assert!(
        found_kept.is_err() && format!("{found_kept:?}") == format!("{found_made_up:?}"),
        "search finds nothing there: {found_kept:?}"
    );
    let person = Caller::local_person(person).in_workspace(&studio);
    let ungranted = program_in(&daemon, &studio, "/bin/true").1;
    for (who, caller) in [
        ("its person", person),
        ("a program nobody granted", ungranted),
    ] {
        let (kept, found) = read(&caller, "kept");
        assert!(
            matches!(kept, Ok(ResourceCopy::Document(_))) && found.is_ok(),
            "{who} reads it: {kept:?} {found:?}"
        );
    }
}

const PROGRAM_SEAT_TEST: &str =
    "device::local::tests::a_program_at_the_daemons_socket_is_refused_the_seats_account";

/// A program of the person's that dialled the daemon itself, in a process that redeemed no
/// shell's link, asks the account this computer is signed in to, as their desktop's seat serves
/// it: the seat's providers are their shell's alone, so the call is refused and the seat's
/// provider is never asked.
#[cfg(target_os = "linux")]
#[test]
fn a_program_at_the_daemons_socket_is_refused_the_seats_account() {
    use tilo_actions::remote::{
        InvocationReceipt, InvokeRequest, ReceiptStatus, RemoteActionTarget,
        SERVER_ACCOUNT_PROVIDER,
    };

    let Some(root) = isolated_root(PROGRAM_SEAT_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let account = probe_named(
        SERVER_ACCOUNT_PROVIDER,
        tilo_actions::ConfirmationPolicy::default(),
    );
    daemon.provide(SERVER_ACCOUNT_PROVIDER, Arc::clone(&account) as _);
    let socket = native_endpoint(&daemon, &root);
    // A process of the person's account that is no shell's link: the daemon takes its calls as
    // a program of theirs, as the kernel's word for the connection says.
    let mut beside = a_process();
    PEER.store(OWN, Ordering::SeqCst);
    PEER_PID.store(beside.id(), Ordering::SeqCst);
    let program =
        tilo_action_line::LineClient::of_stream(UnixStream::connect(&socket).unwrap()).unwrap();
    let answer = answered(program.invoke(
        &Caller::local_person("").in_workspace(workspace),
        InvokeRequest::plain(
            RemoteActionTarget {
                provider: SERVER_ACCOUNT_PROVIDER.into(),
                address: tilo_actions::ActionAddress::new("probe", "publish"),
            },
            serde_json::Map::new(),
        ),
    ));
    beside.kill().unwrap();
    beside.wait().unwrap();
    let refused = match answer {
        Err(error)
        | Ok(InvocationReceipt {
            status: ReceiptStatus::Rejected { error },
            ..
        }) => error.to_string(),
        Ok(receipt) => panic!("the program reaches the seat's account: {receipt:?}"),
    };
    assert!(
        refused.contains("through your desktop"),
        "the program is refused the seat's account: {refused}"
    );
    assert!(
        account.asked().is_empty(),
        "the seat's account is never asked"
    );
}

const SEAT_SERVED_TEST: &str =
    "device::local::tests::the_persons_shell_is_served_the_seats_account";

/// The person's own shell, whose dispatch the daemon serves from their seat, asks the account
/// this computer is signed in to: the seat's providers are the shell's own, so the provider
/// answers it.
#[cfg(target_os = "linux")]
#[test]
fn the_persons_shell_is_served_the_seats_account() {
    use tilo_actions::remote::{
        InvokeRequest, ReceiptStatus, RemoteActionTarget, SERVER_ACCOUNT_PROVIDER,
    };

    let Some(root) = isolated_root(SEAT_SERVED_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let account = probe_named(
        SERVER_ACCOUNT_PROVIDER,
        tilo_actions::ConfirmationPolicy::default(),
    );
    daemon.provide(SERVER_ACCOUNT_PROVIDER, Arc::clone(&account) as _);
    let (shell, in_shell) = daemon.own_shell_in(&workspace).unwrap();
    let answer = answered(shell.invoke(
        &in_shell,
        InvokeRequest::plain(
            RemoteActionTarget {
                provider: SERVER_ACCOUNT_PROVIDER.into(),
                address: tilo_actions::ActionAddress::new("probe", "publish"),
            },
            serde_json::Map::new(),
        ),
    ))
    .expect("the seat's provider answers the shell");
    assert!(
        matches!(answer.status, ReceiptStatus::Completed { .. }),
        "the person's own shell is served the seat's account: {answer:?}"
    );
    assert_eq!(account.asked().len(), 1, "the seat's provider answered");
}

const FRAMES_SEAT_TEST: &str =
    "device::local::tests::a_programs_action_frames_are_refused_the_seats_account";

/// An agent's connection answers action frames as a program of the person's at this device:
/// those frames reach no seat provider, so the call is refused and the seat's provider is
/// never asked.
#[test]
fn a_programs_action_frames_are_refused_the_seats_account() {
    use tilo_actions::remote::{
        InvocationReceipt, InvokeRequest, ReceiptStatus, RemoteActionTarget,
        SERVER_ACCOUNT_PROVIDER,
    };

    let Some(root) = isolated_root(FRAMES_SEAT_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let account = probe_named(
        SERVER_ACCOUNT_PROVIDER,
        tilo_actions::ConfirmationPolicy::default(),
    );
    daemon.provide(SERVER_ACCOUNT_PROVIDER, Arc::clone(&account) as _);
    let (frames, as_program) = daemon
        .program_tree(Some(&workspace), "agent-frames")
        .unwrap();
    let answer = answered(frames.invoke(
        &as_program,
        InvokeRequest::plain(
            RemoteActionTarget {
                provider: SERVER_ACCOUNT_PROVIDER.into(),
                address: tilo_actions::ActionAddress::new("probe", "publish"),
            },
            serde_json::Map::new(),
        ),
    ));
    let refused = match answer {
        Err(error)
        | Ok(InvocationReceipt {
            status: ReceiptStatus::Rejected { error },
            ..
        }) => error.to_string(),
        Ok(receipt) => panic!("the frames reach the seat's account: {receipt:?}"),
    };
    assert!(
        refused.contains("through your desktop"),
        "the frames are refused the seat's account: {refused}"
    );
    assert!(
        account.asked().is_empty(),
        "the seat's account is never asked"
    );
}

const ANSWERS_TEST: &str =
    "device::local::tests::a_program_of_the_persons_writes_none_of_their_device_answers";

/// The call the session makes when the person allows `app` the camera on the card, always: the
/// record's own typed action, as its resource publishes it, on this device.
pub(crate) fn allowing_the_camera(
    cert: &tilo_user_identity::DeviceCert,
    app: &str,
) -> tilo_actions::remote::InvokeRequest {
    use tilo_workspace_service::workspaces::person_workspace::device_answers::DeviceAnswers;
    answers_call(&DeviceAnswers::answering(
        &tilo_capabilities::device_answers::DeviceAnswer {
            device: hex::encode(cert.device_public_key),
            app: app.to_owned(),
            cap: tilo_capabilities::DeviceCap::Camera,
            answer: tilo_action_policy::Answer::Allow,
            lifetime: tilo_action_types::Lifetime::UntilRevoked,
        },
    ))
}

/// `typed` as a call at the person's record of their device answers.
fn answers_call(
    typed: &tilo_resource::Invoke<
        tilo_workspace_service::workspaces::person_workspace::device_answers::DeviceAnswers,
    >,
) -> tilo_actions::remote::InvokeRequest {
    use tilo_actions::remote::{InvokeRequest, RemoteActionTarget};
    use tilo_workspace_service::workspaces::person_workspace::device_answers::DEVICE_ANSWERS;
    InvokeRequest::plain(
        RemoteActionTarget {
            provider: DEVICE_ANSWERS.0.to_owned(),
            address: typed.address(),
        },
        typed.arguments.clone(),
    )
}

/// What `caller` is told of `request` by `provider`, in words a failed assertion shows.
pub(crate) fn told_of(
    provider: &dyn tilo_actions::remote::ActionProvider,
    caller: &Caller,
    request: tilo_actions::remote::InvokeRequest,
) -> String {
    use tilo_actions::remote::ReceiptStatus;
    match provider
        .invoke(caller, request)
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
    {
        Some(Ok(receipt)) => match receipt.status {
            ReceiptStatus::Rejected { error } => format!("rejected: {error:?}"),
            other => format!("accepted: {other:?}"),
        },
        Some(Err(error)) => format!("refused: {error:?}"),
        None => "no answer".to_owned(),
    }
}

/// What the daemon decides of `app` and the camera once `told` settled, while it is not `from`:
/// a change to the person's record shows as soon as their record keeps it, and is waited for no
/// longer than one takes.
pub(crate) fn camera_decided(
    daemon: &Daemon,
    app: &str,
    (told, from): (&str, tilo_action_policy::Answer),
) -> tilo_action_policy::Answer {
    let grants = daemon.apps().device_grants();
    let decide = || grants.decide(app, None, tilo_capabilities::DeviceCap::Camera);
    let deadline = tilo_test_env::hang_deadline();
    let mut decided = decide();
    while decided == from && told.starts_with("accepted") && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(20));
        decided = decide();
    }
    decided
}

/// Only the person's press on the system card answers for a device of theirs. A program of
/// theirs that dialled the daemon's socket, sending what their session sends when they press,
/// is told what it is told of an action there is none of, keeps no answer in their record, and
/// the next time the app asks for the camera, they are asked.
#[test]
fn a_program_of_the_persons_writes_none_of_their_device_answers() {
    use tilo_action_policy::Answer;
    let Some(root) = isolated_root(ANSWERS_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let socket = native_endpoint(&daemon, &root);
    let cert = daemon.serving().device_cert();
    let workspace = tilo_server_protocol::servers::person_workspace_id(&cert.user_public_key);
    let program = line_client(&socket, OWN);
    let caller = Caller::local_system().in_workspace(&workspace);

    let told = told_of(
        &*program,
        &caller,
        allowing_the_camera(&cert, "org.example.Recorder"),
    );
    assert_eq!(
        camera_decided(&daemon, "org.example.Recorder", (&told, Answer::Ask)),
        Answer::Ask,
        "a program kept the person's camera answer with no press of theirs (it was told {told})"
    );
    let mut missing = allowing_the_camera(&cert, "org.example.Recorder");
    missing.target.address.resource = "tilo.no-such-record".to_owned();
    assert_eq!(
        told,
        told_of(&*program, &caller, missing),
        "the program is told what it is told of an action there is none of"
    );
}

const SHELL_ANSWERS_TEST: &str =
    "device::local::tests::the_persons_shell_keeps_and_takes_back_their_device_answers";

/// What the person answers on the card reaches their record over the link the daemon made for
/// their shell, as their session carries it: the camera is decided Allow from then on, and their
/// Take back in the privacy list, carried the same way, makes the app ask again.
#[test]
fn the_persons_shell_keeps_and_takes_back_their_device_answers() {
    use tilo_action_policy::Answer;
    use tilo_workspace_service::workspaces::person_workspace::device_answers::DeviceAnswers;
    let Some(root) = isolated_root(SHELL_ANSWERS_TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let cert = daemon.serving().device_cert();
    let workspace = tilo_server_protocol::servers::person_workspace_id(&cert.user_public_key);
    let (shell, in_shell) = daemon.own_shell_in(&workspace).unwrap();

    let told = told_of(
        &*shell,
        &in_shell,
        allowing_the_camera(&cert, "org.example.Recorder"),
    );
    assert_eq!(
        camera_decided(&daemon, "org.example.Recorder", (&told, Answer::Ask)),
        Answer::Allow,
        "the person's yes on the card was not kept (their shell was told {told})"
    );

    let taking_back = answers_call(&DeviceAnswers::taking_back(
        &hex::encode(cert.device_public_key),
        "org.example.Recorder",
        tilo_capabilities::DeviceCap::Camera,
    ));
    let told = told_of(&*shell, &in_shell, taking_back);
    assert_eq!(
        camera_decided(&daemon, "org.example.Recorder", (&told, Answer::Allow)),
        Answer::Ask,
        "the person's Take back was not kept (their shell was told {told})"
    );
}

/// Opening a package lends the Store a file. Its own process has no person's
/// invocation to read workspace governance, even in the person's own workspace.
#[test]
fn a_stores_own_line_cannot_read_the_persons_workspace_catalogue_or_trust() {
    const TEST: &str = "device::local::tests::a_stores_own_line_cannot_read_the_persons_workspace_catalogue_or_trust";
    let Some(root) = isolated_root(TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let mut app = a_process();
    let store = "so.tilo.store";
    daemon
        .apps()
        .record_own_tilolang(app.id(), store, &workspace);
    let wire = app_cli::device::Wire::in_workspace(
        own_line(&daemon, (app.id(), store, &workspace)),
        &workspace,
    );
    for (path, args) in [
        (
            "workspace/apps#offers",
            serde_json::json!({"catalogue": true}),
        ),
        ("workspace/apps#installed", serde_json::json!({})),
        ("workspace/trust#list", serde_json::json!({})),
    ] {
        assert_eq!(
            wire.workspace(path, &args),
            Err(ActionCallError::UnknownAction.said()),
            "{path}"
        );
    }
    app.kill().unwrap();
    app.wait().unwrap();
}
