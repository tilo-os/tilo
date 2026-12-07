use super::{Mode, parse_args};
use crate::device::services::Daemon;
use std::{ffi::OsString, io, time::Duration};
use tilo_mcp::lines::{
    Frame, MAX_REQUEST_BYTES, mcp_answer, read_frame, serve_lines, spawn_reader, write_reply,
};
use tilo_test_env::SpawnUnderEnvLock as _;

tilo_test_env::scenario! {
    fn the_daemons_sockets_activate_open_and_answer_as_requests_finish;

    phase default_admission_activates_a_live_owner_and_retries_after_its_exit;
    {
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::net::UnixListener;
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };
        struct Endpoint {
            active: Arc<AtomicBool>,
            stop: Arc<AtomicBool>,
            thread: Option<std::thread::JoinHandle<()>>,
        }
        impl Drop for Endpoint {
            fn drop(&mut self) {
                self.stop.store(true, Ordering::SeqCst);
                if let Some(thread) = self.thread.take() {
                    thread.join().unwrap();
                }
            }
        }
        let directory = tempfile::tempdir().unwrap();
        // The endpoint the daemon serving this profile asks: a named profile's sockets are the
        // account's own, never inside the profile.
        let socket = super::native_socket(directory.path()).unwrap();
        let listener = UnixListener::bind(&socket).unwrap();
        listener.set_nonblocking(true).unwrap();
        let active = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let (serving, stopping) = (active.clone(), stop.clone());
        let endpoint = Endpoint {
            active,
            stop,
            thread: Some(std::thread::spawn(move || {
                while !stopping.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            stream
                                .set_read_timeout(Some(tilo_test_env::hang_bound()))
                                .unwrap();
                            let mut request = String::new();
                            BufReader::new(stream.try_clone().unwrap())
                                .read_line(&mut request)
                                .unwrap();
                            let request: serde_json::Value = serde_json::from_str(&request).unwrap();
                            assert_eq!(
                                request,
                                serde_json::json!({"native":"activate", "app_id":"so.tilo.fixture"})
                            );
                            writeln!(
                                stream,
                                "{}",
                                serde_json::json!({"activated": serving.load(Ordering::SeqCst)})
                            )
                            .unwrap();
                        }
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(1));
                        }
                        Err(error) => panic!("activation endpoint failed: {error}"),
                    }
                }
            })),
        };
        let grace = Duration::from_millis(60);
        let first = super::default_launch_guard(directory.path(), "so.tilo.fixture", grace)
            .unwrap()
            .unwrap();
        endpoint.active.store(true, Ordering::SeqCst);
        assert!(
            super::default_launch_guard(directory.path(), "so.tilo.fixture", grace)
                .unwrap()
                .is_none(),
            "a second healthy launch attaches without replacing its owner"
        );
        endpoint.active.store(false, Ordering::SeqCst);
        let refusal =
            super::default_launch_guard(directory.path(), "so.tilo.fixture", grace).unwrap_err();
        assert_eq!(refusal.kind(), io::ErrorKind::WouldBlock);
        assert!(refusal.to_string().contains("owner was retained"));
        drop(first);
        // The stale PID left in the lock file never counts as a live owner.
        let retry = super::default_launch_guard(directory.path(), "so.tilo.fixture", grace)
            .unwrap()
            .expect("owner exit releases the kernel lease for a fresh launch");
        drop(retry);
        drop(endpoint);
    }

    phase a_result_another_process_was_handed_opens_through_the_action_provider;
    {
        let host = PageHost::default();
        host.offered
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let search = std::sync::Arc::new(tilo_os_search::OsSearch::new(
            std::sync::Arc::new(host.clone()),
            tilo_actions::remote::Caller::local_person("owner").in_workspace("workspace"),
        ));
        let runtime = tilo_rt::try_app().unwrap();
        runtime.handle().block_on(search.refresh()).unwrap();
        let entry = search.search("travel", 1)[0].id;

        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("native.sock");
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let serving = {
            let (host, search) = (host.clone(), std::sync::Arc::clone(&search));
            std::thread::spawn(move || {
                for _ in 0..2 {
                    let (stream, _) = listener.accept().unwrap();
                    let server = std::sync::Arc::new(tilo_mcp::McpServer::for_person(
                        host.clone(),
                        "workspace".into(),
                        "owner",
                    ));
                    super::serve_connection(
                        &stream.try_clone().unwrap(),
                        stream,
                        &|| Ok::<_, std::io::Error>(std::sync::Arc::clone(&server)),
                        &super::Status {
                            version: 1,
                            pid: 1,
                            workspace: "workspace".into(),
                        },
                        &std::sync::OnceLock::from(std::sync::Arc::clone(&search)),
                        None,
                        None,
                        None,
                        None,
                    )
                    .unwrap();
                }
            })
        };

        // What the app a Spotlight click woke sends: the daemon opens it.
        tilo_host_search::open(&socket, &entry.to_string()).unwrap();
        let invoked = host.invoked.lock().unwrap().clone();
        assert_eq!(invoked.len(), 1);
        assert_eq!(
            invoked[0].target.address,
            tilo_actions::ActionAddress::new("page:1", "open")
        );

        // Access is revoked before the next walk: the daemon re-checks and refuses.
        host.offered
            .store(false, std::sync::atomic::Ordering::SeqCst);
        let refused = tilo_host_search::open(&socket, &entry.to_string()).unwrap_err();
        assert!(refused.to_string().contains("NotOffered"), "{refused}");
        assert_eq!(host.invoked.lock().unwrap().len(), 1, "nothing more ran");
        serving.join().unwrap();
    }

    phase native_socket_serves_parallel_requests;
    // The daemon's native socket answers one session's MCP requests as they
    // finish, not in the order asked: a `tilo_status` and one that cancels
    // answer while two invokes of the same connection wait.
    {
        use tilo_mcp::test_hosts::{HeldHost, overlapping_lines};
        let host = HeldHost::default();
        let search = std::sync::Arc::new(tilo_os_search::OsSearch::new(
            std::sync::Arc::new(host.clone()),
            tilo_actions::remote::Caller::local_person("owner").in_workspace("workspace"),
        ));
        let (client, served) = std::os::unix::net::UnixStream::pair().unwrap();
        let serving = {
            let host = host.clone();
            std::thread::spawn(move || {
                let server = std::sync::Arc::new(tilo_mcp::McpServer::for_person(
                    host,
                    "workspace".into(),
                    "owner",
                ));
                super::serve_connection(
                    &served.try_clone().unwrap(),
                    served,
                    &|| Ok::<_, std::io::Error>(std::sync::Arc::clone(&server)),
                    &super::Status {
                        version: 1,
                        pid: 1,
                        workspace: "workspace".into(),
                    },
                    &std::sync::OnceLock::from(std::sync::Arc::clone(&search)),
                    None,
                    None,
                    None,
                    None,
                )
            })
        };
        overlapping_lines(&host, &client);
        serving.join().unwrap().unwrap();
    }

    phase the_proxy_delivers_each_reply_before_the_stream_ends;
    // The `--connect` proxy hands each reply to the client as it arrives, while
    // the connection stays open: a client that waits for one answer before it
    // asks the next must not wait for a reply that is sitting in a buffer.
    {
        /// A writer that records what reached its destination: only flushed bytes.
        #[derive(Default)]
        struct Client {
            pending: Vec<u8>,
            delivered: Vec<u8>,
        }
        impl io::Write for Client {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                self.pending.extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                self.delivered.append(&mut self.pending);
                Ok(())
            }
        }
        /// The daemon's side: one reply, then a stream that is still open.
        struct OpenStream(Vec<Vec<u8>>);
        impl io::Read for OpenStream {
            fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
                let Some(chunk) = self.0.pop() else {
                    return Err(io::Error::new(io::ErrorKind::WouldBlock, "still open"));
                };
                buffer[..chunk.len()].copy_from_slice(&chunk);
                Ok(chunk.len())
            }
        }
        let mut client = Client::default();
        let reply = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\n".to_vec();
        let mut daemon = OpenStream(vec![reply[16..].to_vec(), reply[..16].to_vec()]);
        let still_open = tilo_mcp::session_api::relay(&mut daemon, &mut client).unwrap_err();
        assert_eq!(still_open.kind(), io::ErrorKind::WouldBlock);
        assert_eq!(
            client.delivered, reply,
            "the whole reply reached the client while the stream is open"
        );
    }
}

tilo_test_env::scenario! {
    #[expect(
        clippy::naive_bytecount,
        reason = "counts the newlines of one short test reply"
    )]
    fn the_stdio_host_frames_bounded_lines_and_answers_as_requests_finish;

    phase bounded_framing_recovers_after_an_oversized_line;
    {
        let mut bytes = vec![b'x'; MAX_REQUEST_BYTES + 1];
        bytes.extend_from_slice(b"\n{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n");
        let mut input = std::io::BufReader::new(bytes.as_slice());

        assert_eq!(read_frame(&mut input).unwrap(), Frame::TooLong);
        let Frame::Line(next) = read_frame(&mut input).unwrap() else {
            panic!("expected the complete request after the oversized line");
        };
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&next).unwrap()["method"],
            "ping"
        );
        assert_eq!(read_frame(&mut input).unwrap(), Frame::Eof);
    }

    phase line_at_the_one_mib_limit_is_accepted;
    {
        let mut bytes = vec![b' '; MAX_REQUEST_BYTES];
        bytes.push(b'\n');
        let mut input = std::io::BufReader::new(bytes.as_slice());
        let Frame::Line(line) = read_frame(&mut input).unwrap() else {
            panic!("line at limit must be accepted");
        };
        assert_eq!(line.len(), MAX_REQUEST_BYTES);
    }

    phase framing_joins_lines_split_across_buffer_refills;
    {
        // A three-byte buffer forces every line to span several `fill_buf` calls,
        // including a refill that starts exactly at a newline.
        let bytes = b"abcdef\r\n\nxy\nlast";
        let mut input = std::io::BufReader::with_capacity(3, bytes.as_slice());
        assert_eq!(
            read_frame(&mut input).unwrap(),
            Frame::Line(b"abcdef".to_vec())
        );
        assert_eq!(read_frame(&mut input).unwrap(), Frame::Line(Vec::new()));
        assert_eq!(read_frame(&mut input).unwrap(), Frame::Line(b"xy".to_vec()));
        assert_eq!(
            read_frame(&mut input).unwrap(),
            Frame::Line(b"last".to_vec())
        );
        assert_eq!(read_frame(&mut input).unwrap(), Frame::Eof);
    }

    phase protocol_writer_emits_one_json_line_and_flushes;
    {
        #[derive(Default)]
        struct Output {
            bytes: Vec<u8>,
            flushes: usize,
        }
        impl std::io::Write for Output {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.bytes.extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                self.flushes += 1;
                Ok(())
            }
        }
        let mut output = Output::default();
        write_reply(
            &mut output,
            &serde_json::json!({"jsonrpc":"2.0","id":1,"result":{}}),
        )
        .unwrap();
        assert_eq!(output.flushes, 1);
        assert_eq!(output.bytes.last(), Some(&b'\n'));
        assert_eq!(
            output.bytes.iter().filter(|byte| **byte == b'\n').count(),
            1
        );
        serde_json::from_slice::<serde_json::Value>(&output.bytes).unwrap();
    }

    phase parallel_requests_complete_out_of_order;
    // The stdio host answers one session's requests as they finish, not in
    // the order asked: a `tilo_status` and one that cancels answer while two
    // invokes wait, and every reply is one whole line.
    {
        use tilo_mcp::test_hosts::{HeldHost, overlapping_lines};
        let host = HeldHost::default();
        let server = std::sync::Arc::new(tilo_mcp::McpServer::for_person(
            host.clone(),
            "workspace".into(),
            "owner",
        ));
        let (client, end) = std::os::unix::net::UnixStream::pair().unwrap();
        let input = spawn_reader(end.try_clone().unwrap()).unwrap();
        let serving = std::thread::spawn(move || {
            let mut writer = end;
            serve_lines(
                tilo_rt::try_app().unwrap(),
                input,
                &mut writer,
                |request| mcp_answer(&server, request),
                Some(&mut || Ok(())),
            )
        });
        overlapping_lines(&host, &client);
        serving.join().unwrap().unwrap();
    }
}

tilo_test_env::scenario! {
    fn the_command_line_names_one_mode_and_the_status_names_its_workspace;

    phase run_app_takes_a_workspace_and_never_a_program;
    {
        let args = |list: &[&str]| parse_args(list.iter().map(OsString::from));
        let workspace = "6f1b4a7e-0b2f-4d3a-9a1e-2c3d4e5f6a7b";
        let run = |rest: &[&str]| {
            args(&[&["--profile", "/tmp/profile", "--run-app", "so.tilo.photos"], rest].concat())
        };
        let named = run(&["--workspace", workspace]).unwrap();
        let Mode::RunApp {
            workspace: Some(id),
            ..
        } = &named.mode
        else {
            panic!("the launch was parsed as {:?}", named.mode);
        };
        assert_eq!(id, workspace);
        assert!(run(&["--workspace", "not-a-workspace"]).is_err());
        // A program named after the app never runs: what runs is the app this computer has
        // installed.
        assert!(run(&["/bin/true"]).is_err());
        assert!(run(&["--", "/bin/true"]).is_err());
        // No capture flags are read: a launch shows the app.
        assert!(run(&["--headless-drive", r#"{"actions":[]}"#]).is_err());
    }

    phase the_status_probe_answers_the_workspace_it_serves;
    // Launchers and scripts read the answer's `workspace`.
    {
        let workspace = "6f1b4a7e-0b2f-4d3a-9a1e-2c3d4e5f6a7b";
        let status: super::Status = serde_json::from_str(&format!(
            "{{\"version\":1,\"pid\":42,\"workspace\":\"{workspace}\"}}"
        ))
        .unwrap();
        assert_eq!(
            serde_json::to_value(&status).unwrap()["workspace"],
            serde_json::json!(workspace)
        );
    }

    phase the_daemon_is_plain_tilo_runtime;
    {
        let args = |list: &[&str]| parse_args(list.iter().map(OsString::from));
        assert_eq!(args(&[]).unwrap().mode, Mode::Daemon, "plain tilo-runtime");
        // The daemon takes no dev flag: a development daemon is started in process by a test.
        assert!(args(&["--profile", "/tmp/profile", "--dev"]).is_err());
    }

    phase connect_asks_for_a_workspace_by_its_id;
    // `--connect --workspace ID` asks the desktop's API for that workspace: it
    // is a client's request of the person, so it goes with `--connect` alone,
    // never with a standalone runtime of the client's own.
    {
        let args = |list: &[&str]| parse_args(list.iter().map(OsString::from));
        let workspace = "6f1b4a7e-0b2f-4d3a-9a1e-2c3d4e5f6a7b";
        let asked = args(&["--connect", "--workspace", workspace]).unwrap();
        assert_eq!(asked.mode, Mode::Connect);
        assert_eq!(asked.workspace.as_deref(), Some(workspace));
        assert_eq!(args(&["--connect"]).unwrap().workspace, None);
        for invalid in [
            vec!["--connect", "--workspace"],
            vec!["--connect", "--workspace", "not-a-workspace"],
            vec![
                "--connect",
                "--workspace",
                workspace,
                "--workspace",
                workspace,
            ],
            vec!["--connect", "--standalone", "--workspace", workspace],
            vec![
                "--profile",
                "/tmp/profile",
                "--connect",
                "--workspace",
                workspace,
            ],
            vec![
                "--profile",
                "/tmp/profile",
                "--workspace",
                workspace,
            ],
        ] {
            assert!(args(&invalid).is_err(), "{invalid:?}");
        }
    }
}

/// A profile's daemon is looked for as long as the daemon itself gives a caller: a probe that
/// missed in its short read is asked again, so a machine busy with other work does not make the
/// client say no daemon serves the profile while one is starting.
#[test]
fn a_probe_that_missed_is_asked_again_within_the_daemons_bound() {
    use std::{
        io::{BufRead, BufReader, Write},
        os::unix::net::UnixListener,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
    };
    // A profile is private to its account, as every daemon's is: one anyone else may enter is
    // refused before it is looked in.
    let directory = tempfile::Builder::new()
        .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
        .tempdir()
        .unwrap();
    let socket = super::native_socket(directory.path()).unwrap();
    let listener = UnixListener::bind(&socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let answering = {
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || {
            // The first look is out before this daemon writes its answer, as a busy machine's
            // is: every look that reaches it from then on is answered.
            std::thread::sleep(Duration::from_millis(600));
            while !stop.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let mut request = String::new();
                        let _ = BufReader::new(stream.try_clone().unwrap()).read_line(&mut request);
                        let _ = writeln!(
                            stream,
                            "{}",
                            serde_json::json!({"version": 1, "pid": 4242, "workspace": ""})
                        );
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    Err(error) => panic!("the profile's endpoint failed: {error}"),
                }
            }
        })
    };
    let status = super::running(directory.path()).expect("the daemon answers a second look");
    assert_eq!(status.pid, 4242);
    stop.store(true, Ordering::SeqCst);
    answering.join().unwrap();
}

/// A client that names a profile chose a standalone runtime itself; one that
/// names none reaches this computer's daemon.
#[test]
fn standalone_is_the_clients_own_explicit_choice_for_connect() {
    let args = |list: &[&str]| parse_args(list.iter().map(OsString::from));
    assert!(args(&["--connect", "--standalone"]).unwrap().standalone);
    assert!(
        args(&["--profile", "/tmp/profile", "--connect"])
            .unwrap()
            .standalone,
        "a named profile is a standalone runtime's"
    );
    assert!(args(&["--profile", "/tmp/profile", "--standalone"]).is_err());
    assert!(args(&["--connect", "--standalone", "--standalone"]).is_err());
}

/// Host search asks the host the person's part admitted only while that part lives: when the
/// part ends (a restart through another server, a stop), its admission is retired and every
/// later ask would be refused, so the feed ends with it and lets the host go.
#[test]
fn host_search_ends_with_the_part_it_was_admitted_under() {
    let host = PageHost::default();
    host.offered
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let search = std::sync::Arc::new(tilo_os_search::OsSearch::new(
        std::sync::Arc::new(host.clone()),
        tilo_actions::remote::Caller::local_person("owner").in_workspace("workspace"),
    ));
    let part = std::sync::Arc::new(());
    let runtime = tilo_rt::try_app().unwrap();
    let feeding = {
        let (search, part) = (
            std::sync::Arc::clone(&search),
            std::sync::Arc::downgrade(&part),
        );
        runtime.handle().spawn(async move {
            crate::os_search::feed(&search, &part, std::time::Duration::from_millis(5)).await;
        })
    };
    runtime.handle().block_on(tilo_test_env::within(
        "the feed walks the catalogue",
        async {
            while search.search("travel", 1).is_empty() {
                tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            }
        },
    ));
    drop(part);
    runtime
        .handle()
        .block_on(tilo_test_env::within(
            "the feed ends with its part",
            feeding,
        ))
        .unwrap();
    drop(search);
    assert_eq!(
        std::sync::Arc::strong_count(&host.offered),
        1,
        "the ended feed holds the part's host no longer"
    );
}

/// One page resource with an `open` view action, offered by publisher `7`,
/// and every invocation the host was asked to run.
#[derive(Clone, Default)]
struct PageHost {
    offered: std::sync::Arc<std::sync::atomic::AtomicBool>,
    invoked: std::sync::Arc<std::sync::Mutex<Vec<tilo_actions::remote::InvokeRequest>>>,
}

impl tilo_actions::remote::ActionProvider for PageHost {
    fn query(
        &self,
        _caller: &tilo_actions::remote::Caller,
        query: tilo_actions::remote::CatalogueQuery,
    ) -> tilo_actions::remote::Pending<
        Result<tilo_actions::remote::CataloguePage, tilo_actions::remote::ActionCallError>,
    > {
        use tilo_actions::remote::{CatalogueProvider, CatalogueResource, CatalogueRow};
        let rows: Vec<CatalogueRow> = if self.offered.load(std::sync::atomic::Ordering::SeqCst) {
            vec![CatalogueRow {
                offered: None,
                provider: "7".into(),
                app_id: "so.tilo.notes".into(),
                parent_resource: String::new(),
                resource: CatalogueResource {
                    id: "page:1".into(),
                    kind: "notes.page".into(),
                    label: "Travel plans".into(),
                    presentation: None,
                },
                action: Some(tilo_actions::ActionDescriptor {
                    did: None,
                    state: tilo_actions::ActionState::default(),
                    semantic_identity: None,
                    address: tilo_actions::ActionAddress::new("page:1", "open"),
                    resource_kind: "notes.page".into(),
                    resource_label: "Travel plans".into(),
                    action_label: "Open note".into(),
                    keywords: Vec::new(),
                    icon: None,
                    description: None,
                    locus: tilo_actions::ExecutionLocus::ClientLocal,
                    kind: tilo_actions::OperationKind::View,
                    contract: tilo_actions::ActionContract::view(),
                    input: tilo_actions::InputSpec::None,
                    params: Vec::new(),
                    view: None,
                }),
                has_children: false,
                visibility: None,
                surface: None,
            }]
        } else {
            Vec::new()
        };
        let mut page = tilo_actions::remote::CataloguePage::from_rows("1".into(), rows, &query);
        if query.provider.is_none() {
            page.providers = vec![CatalogueProvider {
                provider: "7".into(),
                app_id: "so.tilo.notes".into(),
                workspace: "workspace".into(),
                document_id: String::new(),
                browsable: true,
                live: false,
            }];
        }
        tilo_actions::remote::Pending::ready(Ok(page))
    }

    fn invoke(
        &self,
        _caller: &tilo_actions::remote::Caller,
        request: tilo_actions::remote::InvokeRequest,
    ) -> tilo_actions::remote::Pending<
        Result<tilo_actions::remote::InvocationReceipt, tilo_actions::remote::ActionCallError>,
    > {
        let invocation = request.invocation;
        self.invoked.lock().unwrap().push(request);
        tilo_actions::remote::Pending::ready(Ok(tilo_actions::remote::InvocationReceipt {
            invocation,
            status: tilo_actions::remote::ReceiptStatus::Accepted,
        }))
    }

    fn observe(
        &self,
        _caller: &tilo_actions::remote::Caller,
        _id: &tilo_actions::InvocationId,
    ) -> Option<tilo_actions::remote::InvocationState> {
        None
    }

    fn cancel(
        &self,
        _caller: &tilo_actions::remote::Caller,
        _id: &tilo_actions::InvocationId,
    ) -> tilo_actions::remote::Pending<Result<(), tilo_actions::remote::ActionCallError>> {
        tilo_actions::remote::Pending::ready(Err(
            tilo_actions::remote::ActionCallError::UnknownInvocation,
        ))
    }
}

/// The server writes the workspace and the agent key into the client's `initialize` and nothing
/// else: a probe before it and every line after it reach the API as sent.
#[test]
fn the_server_writes_the_workspace_and_key_into_the_initialize_alone() {
    let sent = concat!(
        r#"{"jsonrpc":"2.0","id":0,"method":"server/discover"}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"capabilities":{"experimental":{"so.tilo":{"actsAs":"agent"}}},"clientInfo":{"name":"Claude Code"}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{"workspace":"x"}}"#,
        "\n",
    );
    let mut relayed = Vec::new();
    let asking = tilo_mcp::session_api::Asking {
        workspace: Some("w-1".into()),
        key: Some("tilo_ak_0123".into()),
        session_name: Some("Office Hours".into()),
    };
    let total =
        tilo_mcp::session_api::relay_asking(&mut sent.as_bytes(), &mut relayed, &asking).unwrap();
    assert_eq!(total, sent.len() as u64, "every byte read is relayed");
    let lines: Vec<serde_json::Value> = relayed
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_slice(line).unwrap())
        .collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0]["method"], "server/discover");
    assert_eq!(
        lines[1].pointer(tilo_mcp::session_api::KEY),
        Some(&serde_json::json!("tilo_ak_0123")),
        "the agent key rides in the initialize"
    );
    assert_eq!(
        lines[1].pointer(tilo_mcp::session_api::WORKSPACE),
        Some(&serde_json::json!("w-1"))
    );
    assert_eq!(
        lines[1].pointer("/params/capabilities/experimental/so.tilo/actsAs"),
        Some(&serde_json::json!("agent")),
        "what the client asked is kept"
    );
    assert_eq!(
        lines[2],
        serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{"workspace":"x"}})
    );
    let hello =
        tilo_mcp::session_api::parse_hello(&serde_json::to_vec(&lines[1]).unwrap()).unwrap();
    assert_eq!(hello.workspace.as_deref(), Some("w-1"), "the API reads it");
    assert_eq!(
        hello.key.as_deref(),
        Some("tilo_ak_0123"),
        "the API reads the key"
    );
    assert_eq!(
        hello.request.pointer(tilo_mcp::session_api::KEY),
        None,
        "the key is kept out of the request the API goes on to answer"
    );
    assert_eq!(
        hello.session_name.as_deref(),
        Some("Office Hours"),
        "the session the client named rides in the initialize, and the API reads it"
    );
}

/// A device no person's certificate names yet answers on its native endpoint at once: its own
/// actions are answered, and one that needs a person is refused saying the device has none yet.
/// Nothing waits for a claim.
#[test]
fn an_unclaimed_device_answers_its_own_actions_at_once_and_says_it_has_no_person_yet() {
    use io::{BufRead as _, Write as _};
    let dir = tempfile::tempdir().unwrap();
    let keys = tilo_device_identity::IdentityPaths::under(dir.path().join("identity"));
    let (key, _) = tilo_device_identity::persist::load_or_create_device_key(&keys).unwrap();
    let place = tilo_device_identity::login::Place::at(dir.path().join("login"), keys);
    let native = std::sync::Arc::new(super::Native::new(
        crate::device::unclaimed::DeviceOnly::new(key.clone(), place),
        crate::seats::peer_of,
        tilo_api::daemon::admission::here(|| rustix::process::geteuid().as_raw()),
    ));
    let listener =
        tilo_files::native::private::bind_socket(&dir.path().join("native.sock")).unwrap();
    {
        let native = std::sync::Arc::clone(&native);
        std::thread::spawn(move || native.accept(&listener));
    }
    let stream = std::os::unix::net::UnixStream::connect(dir.path().join("native.sock")).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut reader = io::BufReader::new(stream.try_clone().unwrap());
    let mut writer = stream;
    let mut ask = |request: serde_json::Value| {
        writeln!(writer, "{request}").unwrap();
        let mut line = String::new();
        reader
            .read_line(&mut line)
            .expect("the device answers at once");
        serde_json::from_str::<serde_json::Value>(&line).unwrap()
    };

    let status = ask(serde_json::json!({"native": "status"}));
    assert_eq!(
        status["workspace"], "",
        "no workspace is served yet: {status}"
    );

    let info = ask(
        serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "tilo_do", "arguments": {"path": "devices#info"}}}),
    );
    let text = info["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    assert_ne!(info["result"]["isError"], true, "{info}");
    assert!(
        text.contains(&hex::encode(key.verifying_key().to_bytes())),
        "the device says what it is: {info}"
    );

    let person = ask(
        serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
        "params": {"name": "tilo_do", "arguments": {"path": "notes#create"}}}),
    );
    let text = person["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    assert!(
        text.contains("this device has no person yet"),
        "what needs a person says the device has none: {person}"
    );
}

/// A process the daemon started is its app, and its connection is served as that app alone: while
/// the app's services are not up it is refused before anything reads its first line, the device's
/// own actions and the device key's routing among what it never reaches. The same call from the
/// same account, from a process no launch record names, is the device's own: the launch record
/// alone diverted the app's.
#[test]
fn an_apps_connection_is_refused_before_the_device_key_is_routed() {
    use io::{BufRead as _, Write as _};
    use serde_json::json;
    use std::os::unix::net::UnixStream;
    use std::sync::atomic::{AtomicU32, Ordering};

    const APP: u32 = 40_002;
    /// The process the next connection comes from.
    static PID: AtomicU32 = AtomicU32::new(0);
    #[expect(
        clippy::unnecessary_wraps,
        reason = "it stands in for the kernel's answer, which can fail"
    )]
    fn peer(_: &UnixStream) -> io::Result<crate::seats::Peer> {
        Ok(crate::seats::Peer {
            uid: rustix::process::geteuid().as_raw(),
            pid: Some(PID.load(Ordering::SeqCst)),
        })
    }

    let dir = tempfile::tempdir().unwrap();
    let keys = tilo_device_identity::IdentityPaths::under(dir.path().join("identity"));
    let (key, _) = tilo_device_identity::persist::load_or_create_device_key(&keys).unwrap();
    let place = tilo_device_identity::login::Place::at(dir.path().join("login"), keys);
    let native = std::sync::Arc::new(super::Native::new(
        crate::device::unclaimed::DeviceOnly::new(key, place),
        peer,
        tilo_api::daemon::admission::here(|| rustix::process::geteuid().as_raw()),
    ));
    // The process at `APP` is one the daemon started, as an app of the person's.
    native.seats.follow_launches(std::sync::Arc::new(|pid| {
        (pid == APP).then(|| {
            (
                "so.tilo.notes".to_owned(),
                "a-workspace".to_owned(),
                crate::seats::ActsFor::App,
            )
        })
    }));
    let socket = dir.path().join("native.sock");
    let listener = tilo_files::native::private::bind_socket(&socket).unwrap();
    {
        let native = std::sync::Arc::clone(&native);
        std::thread::spawn(move || native.accept(&listener));
    }
    let message = b"the app asks the device to sign this";
    let signing = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "tilo_do", "arguments": {"path": "devices#sign",
        "args": {"message": hex::encode(message)}}}});
    let answer = |pid: u32, request: Option<&serde_json::Value>| {
        PID.store(pid, Ordering::SeqCst);
        let stream = UnixStream::connect(&socket).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        if let Some(request) = request {
            writeln!(stream.try_clone().unwrap(), "{request}").unwrap();
        }
        let mut line = String::new();
        io::BufReader::new(stream.try_clone().unwrap())
            .read_line(&mut line)
            .expect("the daemon answers at once");
        serde_json::from_str::<serde_json::Value>(&line).unwrap()
    };

    // The app's connection asks nothing of the device key's routing: it is refused on the seat
    // alone, with no app's services to serve it.
    let refused = answer(APP, None);
    assert_eq!(refused["err"]["code"], "not_permitted", "{refused}");
    assert!(
        refused["err"]["message"]
            .as_str()
            .is_some_and(|why| why.contains("not serving its apps' workspaces yet")),
        "an app's connection is refused until its services run: {refused}"
    );

    // The same call from the same account, from a process no launch record names, is the device's
    // own actions: the device key's routing is reached there, which asks the person before a
    // program uses the key (here with no person to ask, in words that say so).
    let theirs = answer(APP + 1, Some(&signing));
    let text = theirs["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    assert!(
        text.contains("Tilo asks you on your devices"),
        "a plain program of the account reaches the device key's routing: {theirs}"
    );
}

/// Before anyone logs a device in, an account on it changes its package cache over the native
/// endpoint the way it would after: it puts the host files a runtime is built from, then asks the
/// cache to build the runtime from them, and the runtime is installed. A host path that leaves
/// the root it names is refused before anything is copied.
#[cfg(target_os = "linux")]
#[test]
fn before_a_login_an_account_builds_a_runtime_from_files_it_puts() {
    use io::{BufRead as _, Write as _};
    use serde_json::json;
    let home = tilo_test_env::TestHome::new().unwrap();
    let bundles = home.data().join("bundles");
    let mut env = tilo_test_env::ScopedEnv::new();
    env.set("TILO_RUNTIME_BUNDLE_DIR", &bundles);
    let dir = tempfile::tempdir().unwrap();
    let keys = tilo_device_identity::IdentityPaths::under(dir.path().join("identity"));
    let (key, _) = tilo_device_identity::persist::load_or_create_device_key(&keys).unwrap();
    let place = tilo_device_identity::login::Place::at(dir.path().join("login"), keys);
    let cache = crate::device::packages::PackageCache::new(
        &key,
        true,
        &dir.path().join("packages"),
        std::sync::Arc::new(crate::device::control::DeviceContent::at(
            &dir.path().join("content"),
        )),
    );
    let native = std::sync::Arc::new(super::Native::new(
        crate::device::unclaimed::DeviceOnly::new(key, place)
            .with_packages(std::sync::Arc::new(cache)),
        crate::seats::peer_of,
        tilo_api::daemon::admission::here(|| rustix::process::geteuid().as_raw()),
    ));
    let listener =
        tilo_files::native::private::bind_socket(&dir.path().join("native.sock")).unwrap();
    {
        let native = std::sync::Arc::clone(&native);
        std::thread::spawn(move || native.accept(&listener));
    }
    let stream = std::os::unix::net::UnixStream::connect(dir.path().join("native.sock")).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(120)))
        .unwrap();
    let mut reader = io::BufReader::new(stream.try_clone().unwrap());
    let mut writer = stream;
    let mut id = 0;
    let mut call = |tool: &str, arguments: serde_json::Value| {
        id += 1;
        let request = json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": tool, "arguments": arguments}});
        writeln!(writer, "{request}").unwrap();
        let mut line = String::new();
        reader.read_line(&mut line).expect("the device answers");
        serde_json::from_str::<serde_json::Value>(&line).unwrap()
    };

    let host = [
        "/lib64/ld-linux-x86-64.so.2",
        "/lib64/libc.so.6",
        "/lib64/libm.so.6",
        "/lib64/libdl.so.2",
        "/etc/ld.so.cache",
    ];
    let bytes = |path: &str| format!("stub: {path}\n").into_bytes();
    let put = call(
        "tilo_put_many",
        json!({"files": host.iter().map(|path| base64(&bytes(path))).collect::<Vec<_>>()}),
    );
    assert_ne!(put["result"]["isError"], true, "{put}");
    let from: Vec<serde_json::Value> = host
        .iter()
        .map(|path| {
            let source = format!("tilo.content:{}", blake3::hash(&bytes(path)).to_hex());
            assert!(put.to_string().contains(&source), "{path} is put: {put}");
            json!({"path": path, "file": {"source": source}})
        })
        .collect();

    let escaping = call(
        "tilo_do",
        json!({"path": "packages#runtime-install", "wait_ms": 60_000, "args": {
            "version": "escaped", "arch": "x86_64",
            "from": [{"path": "/lib64/../../outside", "file": from[1]["file"]}]}}),
    );
    assert!(
        escaping
            .to_string()
            .contains("a host path names only directories and a file"),
        "a host path that leaves its root is refused: {escaping}"
    );
    assert!(!bundles.join("escaped").exists(), "{escaping}");

    let installed = call(
        "tilo_do",
        json!({"path": "packages#runtime-install", "wait_ms": 60_000, "args": {
            "version": "vv", "arch": "x86_64", "from": from}}),
    );
    assert_ne!(installed["result"]["isError"], true, "{installed}");
    assert!(
        installed
            .to_string()
            .contains("installed runtime bundle: tilo-runtime/vv"),
        "the cache says what it installed: {installed}"
    );
    assert_eq!(
        std::fs::read(bundles.join("vv/lib/lib64/libc.so.6")).unwrap(),
        bytes("/lib64/libc.so.6"),
        "the runtime is built from the files put"
    );
}

/// `bytes` as standard base64, the way a client puts a file.
#[cfg(target_os = "linux")]
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for chunk in bytes.chunks(3) {
        let word = chunk
            .iter()
            .zip([16, 8, 0])
            .fold(0u32, |word, (byte, shift)| word | u32::from(*byte) << shift);
        for (at, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            text.push(if at <= chunk.len() {
                char::from(ALPHABET[(word >> shift & 63) as usize])
            } else {
                '='
            });
        }
    }
    text
}

/// A device nobody set up founds no person by itself: it stays its device alone until its own
/// account starts one (`devices#found`), as a laptop's first command does through the place every
/// client finds the daemon at. An account that is a stranger to this daemon may not, and a device
/// with a person starts no other.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one account founding a person, its refusals and the device it leaves alone, read top to bottom"
)]
fn a_device_founds_its_person_only_when_its_own_account_asks() {
    use io::{BufRead as _, Write as _};
    use serde_json::{Value, json};
    use std::sync::atomic::Ordering;
    const OWN: u32 = 990;
    const OTHER: u32 = 1000;

    let mut home = tilo_test_env::TestHome::new().unwrap();
    home.env()
        .set(tilo_identity::provisioning::FILE_SECRETS_ENV, "1");
    let root = home.root().to_owned();
    // This computer's one device key, which also seals the root it keeps for an account.
    let keys = tilo_api::calls::device_keys();
    let (key, _) = tilo_device_identity::persist::load_or_create_device_key(&keys).unwrap();
    // The test serves the daemon's native endpoint itself, so it takes the key as the daemon
    // does: founding signs as the device.
    let _key_taken = tilo_device_identity::persist::take_device_key(&keys).unwrap();
    let device = hex::encode(key.verifying_key().to_bytes());
    let place = tilo_device_identity::login::Place::at(root.join("login"), keys);
    let admission: &'static tilo_api::daemon::admission::Admission = Box::leak(Box::new(
        tilo_api::daemon::admission::Admission::new(OWN, false),
    ));
    let answers = crate::device::unclaimed::DeviceOnly::at(key, place, root.clone(), OWN);
    let native = std::sync::Arc::new(super::Native::new(
        answers.clone(),
        founding_peer,
        admission,
    ));
    let sockets = root.join("sockets");
    std::fs::create_dir_all(&sockets).unwrap();
    let listener =
        tilo_files::native::private::bind_socket(&sockets.join(tilo_machine::DAEMON_NATIVE))
            .unwrap();
    {
        let native = std::sync::Arc::clone(&native);
        std::thread::spawn(move || native.accept(&listener));
    }
    let daemon = tilo_api::daemon::DaemonPlace::at(&sockets, &root.join("login"));
    let ask = |uid: u32, request: Value| {
        FOUNDING_PEER.store(uid, Ordering::SeqCst);
        let stream = std::os::unix::net::UnixStream::connect(daemon.native()).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        let mut writer = stream.try_clone().unwrap();
        writeln!(writer, "{request}").unwrap();
        let mut line = String::new();
        io::BufReader::new(stream)
            .read_line(&mut line)
            .expect("the device answers");
        serde_json::from_str::<Value>(&line).unwrap()
    };
    let found = |uid: u32| {
        let answer = ask(
            uid,
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {"name": "tilo_do", "arguments": {"path": "devices#found"}}}),
        );
        let text = answer["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        (answer["result"]["isError"] == true, text)
    };

    let fresh = ask(OWN, json!({"native": "account#who"}));
    assert_eq!(
        fresh["person"],
        Value::Null,
        "nothing founds a person by itself: {fresh}"
    );
    assert_eq!(fresh["claimed"], false, "{fresh}");

    let (refused, why) = found(OTHER);
    assert!(refused, "another account started a person: {why}");
    assert!(why.contains("only an account signed in"), "{why}");
    assert_eq!(ask(OWN, json!({"native": "account#who"}))["claimed"], false);

    // The laptop's first command: through the place every client finds the daemon at. Founding
    // is answered once the person's services run, so it is asked where a daemon's start runs it:
    // the person's part starts behind the call, and the call is answered when it does.
    FOUNDING_PEER.store(OWN, Ordering::SeqCst);
    let founding = {
        let daemon = daemon.clone();
        std::thread::spawn(move || {
            daemon.found(&tilo_api::daemon::Founding {
                name: Some("Ada".to_owned()),
                ..tilo_api::daemon::Founding::default()
            })
        })
    };
    // The person's certificate names the device once the founding has made them: their services
    // start from there, as the daemon starts them behind the call. The device's own actions
    // stand in for them here.
    tilo_test_env::wait_until("the founding makes this computer's person", || {
        answers.claimed()
    });
    let frames = crate::device::local::Frames::of_the_device(
        answers.clone(),
        tilo_actions::remote::Caller::local_system(),
    );
    native.serve_the_person(super::Endpoint {
        session_factory: std::sync::Arc::new(move |_| {
            Ok(tilo_mcp::McpServer::for_agent(
                answers.clone(),
                String::new(),
                "agent",
                "",
            ))
        }),
        status: std::sync::Arc::new(|| super::Status {
            version: 1,
            pid: std::process::id(),
            workspace: "home".into(),
        }),
        search: std::sync::Arc::new(std::sync::OnceLock::new()),
        media: None,
        other_devices: None,
        agents: None,
        frames,
        to_agents: None,
        launch: None,
        connections: None,
        acting: None,
        device: None,
    });
    founding
        .join()
        .expect("the founding thread did not panic")
        .expect("the person is founded");
    let who = ask(OWN, json!({"native": "account#who"}));
    let person = who["person"].as_str().expect("a person now").to_owned();
    assert_eq!(who["claimed"], true, "{who}");
    assert_eq!(who["device"], device, "{who}");
    // The person is made where a session on this account reads them, named as asked and holding
    // their root here: what `tilo login --new-identity` and first-run setup ask for. The root is
    // kept for the account that asked alone.
    let identity_dir = crate::device::services::account_identity_dir(OWN).unwrap();
    let active = tilo_identity::store::resolve_active_identity(&identity_dir)
        .expect("the person's record, where the session reads it");
    let metadata = tilo_identity::store::load_metadata_from_path(&active).unwrap();
    assert_eq!(hex::encode(metadata.group_public_key), person);
    assert_eq!(metadata.display_name, "Ada");
    assert!(metadata.single_device, "this computer holds the root");

    let (refused, why) = found(OWN);
    assert!(refused, "a device with a person started another: {why}");
    assert!(
        why.contains(tilo_device_identity::login::ALREADY_A_PERSONS),
        "{why}"
    );
    let again = daemon
        .found(&tilo_api::daemon::Founding {
            name: Some("Someone else".to_owned()),
            tickets: vec![tilo_api::daemon::TicketKind::Server],
        })
        .expect("a command on a device with a person goes on as that person");
    assert!(
        again.is_none(),
        "a person made already is founded no second time, and issues no first ticket: {again:?}"
    );
    assert_eq!(
        ask(OWN, json!({"native": "account#who"}))["person"],
        person,
        "the person stays the one first started"
    );
    assert_eq!(
        tilo_identity::store::load_metadata_from_path(&active)
            .unwrap()
            .display_name,
        "Ada",
        "a second ask names nobody again"
    );
}

/// The account the founding test's next native connection comes from, apart from [`PEER`]: the
/// tests run side by side.
static FOUNDING_PEER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

#[expect(
    clippy::unnecessary_wraps,
    reason = "it stands in for the kernel's answer, which can fail"
)]
fn founding_peer(_: &std::os::unix::net::UnixStream) -> io::Result<crate::seats::Peer> {
    Ok(crate::seats::Peer {
        uid: FOUNDING_PEER.load(std::sync::atomic::Ordering::SeqCst),
        pid: Some(std::process::id()),
    })
}

/// The account a test's next native connection comes from, as the daemon reads it.
static PEER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The process the next connection [`test_peer`] names is from, when it is not the one the kernel
/// names (this test's own, standing in for the person's session, or a process it started): `0` for
/// the kernel's.
static PEER_PROCESS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The connection's peer: the account the test set, and the process the kernel names unless the
/// test set another. A process this test started (a nested shell) is its own seat, as it is on a
/// computer.
fn test_peer(stream: &std::os::unix::net::UnixStream) -> io::Result<crate::seats::Peer> {
    let process = PEER_PROCESS.load(std::sync::atomic::Ordering::SeqCst);
    let pid = if process == 0 {
        crate::seats::peer_of(stream)?.pid
    } else {
        Some(process)
    };
    Ok(crate::seats::Peer {
        uid: PEER.load(std::sync::atomic::Ordering::SeqCst),
        pid,
    })
}

/// Under the system unit every account reaches the native endpoint, and the account is what it is
/// answered as: root says who signed in (and nobody else may), an account signed in is its person
/// and is served, and any other account is answered the device's own actions alone. `account#who`
/// tells each which it is. A shell hands its processes over only on Linux, where the system unit
/// runs.
#[cfg(target_os = "linux")]
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one sign-in and sign-out, read top to bottom"
)]
fn the_system_daemon_answers_each_account_as_who_signed_in() {
    use io::{BufRead as _, Write as _};
    use serde_json::{Value, json};
    use std::sync::atomic::Ordering;
    use tilo_api::daemon::admission::{Admission, ROOT};
    const DAEMON: u32 = 990;
    const ADA: u32 = 1000;
    const BOB: u32 = 1001;
    // A process the daemon started as an app of Ada's.
    const APP_PROCESS: u32 = 4_000_001;

    // A device bound to Ada: her root certified its key.
    let home = tilo_test_env::TestHome::new().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let keys = tilo_device_identity::IdentityPaths::under(dir.path().join("identity"));
    keys.ensure_directories().unwrap();
    let (key, _) = tilo_device_identity::persist::load_or_create_device_key(&keys).unwrap();
    let _key_taken = tilo_device_identity::persist::take_device_key(&keys).unwrap();
    let ada = ed25519_dalek::SigningKey::from_bytes(&[9; 32]);
    let person = ada.verifying_key().to_bytes();
    let device = key.verifying_key().to_bytes();
    tilo_device_identity::persist::write_public_key(&keys.user_pubkey, &person).unwrap();
    let mut cert = tilo_user_identity::DeviceCert {
        user_public_key: person,
        device_public_key: device,
        device_label: "desk".into(),
        capabilities: tilo_user_identity::DeviceCapabilities::member(),
        issued_at_ns: 1_000,
        expires_at_ns: None,
        signature: [0; 64],
        issuer: None,
    };
    tilo_user_identity::sign_device_cert(&mut cert, &ada).unwrap();
    tilo_device_identity::persist::write_device_cert(&keys.device_cert_for_user(&person), &cert)
        .unwrap();
    // Ada's account keeps what its identity store names, and the profile records that account as
    // the one the device was set up from: whose identity the device's own actions start as.
    let profile = home.root().to_owned();
    tilo_identity::provisioning::complete_enrolled_device(
        &crate::device::services::account_identity_dir(ADA).unwrap(),
        &keys,
        tilo_clock::unix_now_ns(),
    )
    .unwrap();
    let record = tilo_api::daemon::admission::person_record(&profile, ADA);
    std::fs::create_dir_all(record.parent().unwrap()).unwrap();
    std::fs::write(
        &record,
        serde_json::json!({"person": hex::encode(person), "device": true}).to_string(),
    )
    .unwrap();

    let answers = crate::device::unclaimed::DeviceOnly::at(
        key,
        tilo_device_identity::login::Place::at(dir.path().join("login"), keys),
        profile,
        DAEMON,
    );
    // The profile records that account for the identity check; this daemon's own admission
    // has not recorded it yet, which the sign-in section below asks about.
    let admission: &'static Admission = Box::leak(Box::new(Admission::new(DAEMON, true)));
    let native = std::sync::Arc::new(super::Native::new(answers.clone(), test_peer, admission));
    // The person's services run, answering as the workspace `home`.
    let frames = crate::device::local::Frames::of_the_device(
        answers.clone(),
        tilo_actions::remote::Caller::local_system(),
    );
    native.serve_the_person(super::Endpoint {
        session_factory: std::sync::Arc::new(move |_| {
            Ok(tilo_mcp::McpServer::for_agent(
                answers.clone(),
                String::new(),
                "agent",
                "",
            ))
        }),
        status: std::sync::Arc::new(|| super::Status {
            version: 1,
            pid: std::process::id(),
            workspace: "home".into(),
        }),
        search: std::sync::Arc::new(std::sync::OnceLock::new()),
        media: None,
        other_devices: None,
        agents: None,
        frames,
        to_agents: None,
        launch: None,
        connections: None,
        acting: None,
        device: None,
    });
    let socket = dir.path().join("native.sock");
    let listener = tilo_files::native::private::bind_socket(&socket).unwrap();
    {
        let native = std::sync::Arc::clone(&native);
        std::thread::spawn(move || native.accept(&listener));
    }
    // One request on a connection of `uid`'s, and its answer.
    let ask = |uid: u32, request: Value| {
        PEER.store(uid, Ordering::SeqCst);
        let stream = std::os::unix::net::UnixStream::connect(&socket).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut writer = stream.try_clone().unwrap();
        writeln!(writer, "{request}").unwrap();
        let mut line = String::new();
        io::BufReader::new(stream)
            .read_line(&mut line)
            .expect("the daemon answers");
        serde_json::from_str::<Value>(&line).unwrap()
    };
    let who = |uid: u32| ask(uid, json!({"native": "account#who"}));
    // A seat action called as any action is: whether it failed, and what it answered.
    let act = |uid: u32, path: &str, args: Value| {
        let answer = ask(
            uid,
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {"name": "tilo_do", "arguments": {"path": path, "args": args}}}),
        );
        let text = answer["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        (answer["result"]["isError"] == true, text)
    };
    let status = |uid: u32| ask(uid, json!({"native": "status"}));
    // A seat action whose answer may carry a descriptor: its text, and the descriptor.
    let act_handed = |uid: u32, path: &str, args: Value| {
        PEER.store(uid, Ordering::SeqCst);
        let stream = std::os::unix::net::UnixStream::connect(&socket).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let request = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "tilo_do", "arguments": {"path": path, "args": args}}});
        writeln!(&stream, "{request}").unwrap();
        let (mut line, fd) = runtime_portal::fd_transport::recv_with_fd(&stream).unwrap();
        while line.last() != Some(&b'\n') {
            let mut rest = Vec::new();
            io::BufReader::new(&stream)
                .read_until(b'\n', &mut rest)
                .unwrap();
            line.extend(rest);
        }
        let answer: Value = serde_json::from_slice(&line).unwrap();
        assert_ne!(answer["result"]["isError"], true, "{answer}");
        let text = answer["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        (text, fd)
    };

    // Before anyone signed in, Ada's account is a stranger: no person, and the device alone.
    let unknown = who(ADA);
    assert_eq!(unknown["person"], Value::Null, "{unknown}");
    assert_eq!(unknown["device"], hex::encode(device), "{unknown}");
    assert_eq!(unknown["claimed"], true, "{unknown}");
    assert_eq!(
        status(ADA)["workspace"],
        "",
        "a stranger is not served the person"
    );

    // An account that only names the device's person is not them: the daemon has no record of
    // it as theirs.
    let signing_in = json!({"person": hex::encode(person), "uid": ADA});
    let (failed, why) = act(ROOT, "seats#signed-in", signing_in.clone());
    assert!(failed && why.contains("set up from"), "{why}");
    // This computer was made the person's by no account (a ticket, with nobody at it): root says
    // Ada's account is theirs here. Neither Ada nor the daemon's own account may say it.
    for by in [ADA, DAEMON] {
        let (failed, why) = act(by, "seats#joined", json!({"uid": ADA}));
        assert!(failed, "{by} said whose account the person is: {why}");
    }
    let (failed, why) = act(ROOT, "seats#joined", json!({"uid": ADA}));
    assert!(!failed && why.contains(&hex::encode(person)), "{why}");
    // Saying it again is the same; another account is never made that person beside her.
    let (failed, why) = act(ROOT, "seats#joined", json!({"uid": ADA}));
    assert!(!failed, "{why}");
    let (failed, why) = act(ROOT, "seats#joined", json!({"uid": BOB}));
    assert!(failed && why.contains("already"), "{why}");
    // Her account on that computer holds no proof of her, so the sign-in pam_tilo says names
    // only the account, and it comes before her services serve her (a box's session starts as
    // her services do): the daemon answers it as her, handing her session the connection it
    // claims her link with once they serve her.
    let early_sign_in = || {
        let (early, fd) = act_handed(
            ROOT,
            "seats#signed-in",
            json!({"uid": ADA, "importing": true}),
        );
        assert!(early.contains(&hex::encode(person)), "{early}");
        fd.expect("the sign-in hands her session a connection")
    };
    // A session of `uid` showing `shown` for its link: the answer, and the link when one came.
    let present = |uid: u32, shown: &std::os::fd::OwnedFd| {
        PEER.store(uid, Ordering::SeqCst);
        let stream = std::os::unix::net::UnixStream::connect(&socket).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let request = format!("{}\n", json!({"native": "shells#link"}));
        runtime_portal::fd_transport::send_with_fd(&stream, request.as_bytes(), shown).unwrap();
        stream
    };
    let answered = |stream: &std::os::unix::net::UnixStream| {
        let (line, fd) = runtime_portal::fd_transport::recv_with_fd(stream).unwrap();
        (serde_json::from_slice::<Value>(&line).unwrap(), fd)
    };
    let refused_for = |answer: &Value, words: &str| {
        answer["error"]
            .as_str()
            .is_some_and(|why| why.contains(words))
    };
    let early = early_sign_in();
    // Until her session claims it, the sign-in makes nobody her: her account is still a
    // stranger, served no workspace; another account's session and an app of hers are refused
    // her link, and leave it hers.
    assert_eq!(who(ADA)["person"], Value::Null, "{}", who(ADA));
    assert_eq!(status(ADA)["workspace"], "", "nobody is served her yet");
    let (taken, fd) = answered(&present(BOB, &early));
    assert!(
        refused_for(&taken, "account that signed in") && fd.is_none(),
        "{taken}"
    );
    native.seats.follow_launches(std::sync::Arc::new(|pid| {
        (pid == APP_PROCESS).then(|| {
            (
                "so.tilo.notes".to_owned(),
                "home".to_owned(),
                crate::seats::ActsFor::App,
            )
        })
    }));
    PEER_PROCESS.store(APP_PROCESS, Ordering::SeqCst);
    let (taken, fd) = answered(&present(ADA, &early));
    PEER_PROCESS.store(0, Ordering::SeqCst);
    // An app's connection is refused before it reaches the seats, or by them.
    assert!(
        (taken["error"].is_object() || refused_for(&taken, "account that signed in"))
            && fd.is_none(),
        "{taken}"
    );
    // Her session claims it before her services serve her: it waits, and meanwhile neither it
    // nor any other program of hers is her. Shown twice at once, it is taken once.
    let (first, second) = (present(ADA, &early), present(ADA, &early));
    assert_eq!(who(ADA)["person"], Value::Null, "{}", who(ADA));
    assert_eq!(
        status(ADA)["workspace"],
        "",
        "a waiting sign-in serves nobody"
    );
    // Her services do not start: the claim that waited is answered why, and the other was
    // refused, the connection claimed already.
    native
        .seats
        .did_not_start("her services did not start".to_owned());
    let answers = [answered(&first), answered(&second)];
    assert!(
        answers
            .iter()
            .all(|(answer, fd)| answer["error"].is_string() && fd.is_none())
            && answers
                .iter()
                .any(|(answer, _)| refused_for(answer, "did not start")),
        "{answers:?}"
    );
    // One such connection stands per account, and it lives as long as her sign-in: a sign-in
    // replaces the one before, and it ends with her leaving.
    let replaced = early_sign_in();
    let latest = early_sign_in();
    let (answer, fd) = answered(&present(ADA, &replaced));
    assert!(
        refused_for(&answer, "no connection a sign-in handed") && fd.is_none(),
        "{answer}"
    );
    let (failed, why) = act(ROOT, "seats#left", json!({"uid": ADA}));
    assert!(!failed, "{why}");
    let (answer, fd) = answered(&present(ADA, &latest));
    assert!(
        refused_for(&answer, "no connection a sign-in handed") && fd.is_none(),
        "{answer}"
    );
    // A sign-in while they are failed is answered a connection again, for when they serve her.
    let early = early_sign_in();
    // Only root says who signed in: neither Ada herself nor the daemon's own account may.
    for by in [ADA, DAEMON] {
        let (failed, why) = act(by, "seats#signed-in", signing_in.clone());
        assert!(failed, "{by} said who signed in: {why}");
    }
    // Bob naming her says nothing about him.
    let (failed, why) = act(
        ROOT,
        "seats#signed-in",
        json!({"person": hex::encode(person), "uid": BOB}),
    );
    assert!(failed, "{why}");
    // A person who arrives has a workspace found for them, unless their session hands over the
    // ones their desktop kept, and root is handed the connection her session claims her link
    // with, with its answer, for the session it starts.
    let shells = std::sync::Arc::new(Linked::default());
    shells.person(person);
    native.seats.serve(std::sync::Arc::clone(&shells) as _);
    // The session her sign-in started claims her link with the connection the answer handed it,
    // in her own account.
    let claim = |shown: Option<std::os::fd::OwnedFd>| {
        let (answer, fd) = answered(&present(ADA, &shown.expect("a sign-in hands a connection")));
        assert!(answer["error"].is_null(), "{answer}");
        fd.expect("the link is handed with its answer")
    };
    // The session that signed in before her services served her is linked as her now, and the
    // daemon names her to it. Shown twice at once, the connection links one session; the other
    // is refused, and so is any showing after.
    let (first, second) = (present(ADA, &early), present(ADA, &early));
    let mut links = Vec::new();
    for waiting in [&first, &second] {
        let (answer, fd) = answered(waiting);
        match fd {
            Some(link) => links.push(link),
            None => assert!(answer["error"].is_string(), "{answer}"),
        }
    }
    assert_eq!(links.len(), 1, "one connection, one link");
    shells.reaches(links.pop().unwrap());
    assert_eq!(who(ADA)["person"], hex::encode(person), "{}", who(ADA));
    // Her session hands over the workspaces its desktop kept, as its sign-in said: none is
    // found for her.
    assert_eq!(
        shells.arrivals.load(Ordering::SeqCst),
        0,
        "her desktop's are hers"
    );
    let (again, fd) = answered(&present(ADA, &early));
    assert!(again["error"].is_string() && fd.is_none(), "{again}");
    let mut importing = signing_in.clone();
    importing["importing"] = json!(true);
    let (signed_in, fd) = act_handed(ROOT, "seats#signed-in", importing);
    assert!(signed_in.contains(&hex::encode(person)), "{signed_in}");
    shells.reaches(claim(fd));
    assert_eq!(
        shells.arrivals.load(Ordering::SeqCst),
        0,
        "the desktop's workspace is hers"
    );
    let (signed_in, fd) = act_handed(ROOT, "seats#signed-in", signing_in);
    assert!(signed_in.contains(&hex::encode(person)), "{signed_in}");
    shells.reaches(claim(fd));
    assert_eq!(
        shells.arrivals.load(Ordering::SeqCst),
        1,
        "she is found a workspace"
    );
    // A link is only asked for by the seat it was admitted for: another account reaches none.
    let refused = ask(BOB, json!({"native": "shells#link"}));
    assert!(refused["error"].is_string(), "{refused}");

    // Her shell hands the device's tilolang processes its windows' instances on this endpoint,
    // with a secret its link was answered for her seat's account. The account is the kernel's
    // word for the connection (here the peer this test stands in for it), never the request's,
    // and the endpoint is every account's, so no file's mode admits anything.
    let reached = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    shells.links.serve_processes({
        let reached = std::sync::Arc::clone(&reached);
        std::sync::Arc::new(move |_, _seat| {
            reached.fetch_add(1, Ordering::SeqCst);
        })
    });
    let hand = |uid: u32, secret: &[u8; 32]| {
        PEER.store(uid, Ordering::SeqCst);
        runtime_collab::hand_processes(&socket, secret)
            .map(drop)
            .map_err(|error| error.to_string())
    };
    // The seat an account's own shell holds: its account, and the shell's process.
    let seat_of = |uid: u32| u64::from(uid) << 32;
    let handed = || reached.load(Ordering::SeqCst);
    // Hers, from her account: handed over once, and never again.
    let secret = shells.links.processes(seat_of(ADA));
    hand(ADA, &secret).unwrap();
    assert_eq!(handed(), 1, "her hand-over reached the processes");
    let refused = hand(ADA, &secret).unwrap_err();
    assert!(refused.contains("spent"), "a secret admits once: {refused}");
    // Her valid secret from any other account is refused, and spent by being shown.
    for by in [BOB, DAEMON, ROOT] {
        let secret = shells.links.processes(seat_of(ADA));
        let refused = hand(by, &secret).unwrap_err();
        assert!(refused.contains("refused"), "{by}: {refused}");
        let refused = hand(ADA, &secret).unwrap_err();
        assert!(refused.contains("spent"), "{by} spent it: {refused}");
    }
    let refused = hand(DAEMON, &shells.links.processes(seat_of(ADA))).unwrap_err();
    assert!(refused.contains("another account"), "{refused}");
    // Another account's own valid secret admits that account, never her.
    let bobs = shells.links.processes(seat_of(BOB));
    let refused = hand(ADA, &bobs).unwrap_err();
    assert!(refused.contains("another account"), "{refused}");
    // A secret older than its lifetime admits nothing.
    let minted = tilo_clock::now()
        .checked_sub(tilo_app_host::shell::PROCESSES_SECRET_LIFETIME)
        .unwrap();
    let old = shells.links.processes_minted_at(seat_of(ADA), minted);
    let refused = hand(ADA, &old).unwrap_err();
    assert!(refused.contains("lifetime"), "{refused}");
    // One the daemon never minted admits nothing.
    let refused = hand(ADA, &[9; 32]).unwrap_err();
    assert!(refused.contains("spent"), "{refused}");
    // A hand-over that names no secret is refused.
    let refused = {
        PEER.store(ADA, Ordering::SeqCst);
        let stream = std::os::unix::net::UnixStream::connect(&socket).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let (_, theirs) = runtime_portal::packet::pair().unwrap();
        let request = format!("{}\n", json!({"native": "shells#processes"}));
        runtime_portal::fd_transport::send_with_fd(&stream, request.as_bytes(), &theirs).unwrap();
        let mut line = String::new();
        io::BufReader::new(stream).read_line(&mut line).unwrap();
        serde_json::from_str::<Value>(&line).unwrap()
    };
    assert!(
        refused["error"]
            .as_str()
            .is_some_and(|why| why.contains("names the secret")),
        "{refused}"
    );
    assert_eq!(handed(), 1, "no refused hand-over reached the processes");
    // A daemon of the system's starts no shell itself: root starts each with the link it got.
    let started = ask(
        ADA,
        json!({"native": "shells#start", "args": ["-c", "exit 0"], "env": {}}),
    );
    assert!(started["error"].is_string(), "{started}");

    // Ada is her person now, and served, on the path her session came by; Bob still a stranger;
    // root the device, no person.
    assert_eq!(who(ADA)["person"], hex::encode(person));
    assert_eq!(
        status(ADA)["workspace"],
        "home",
        "a signed-in account is served"
    );
    // A program of her account that dials the daemon's socket itself (no session holding her
    // link, no launch the session vouched for, no shell's endpoint) is answered what the device
    // answers anyone: no person, and nothing of hers served. Unsetting the variable that names a
    // shell's endpoint reaches no more than that.
    PEER_PROCESS.store(std::process::id().wrapping_add(1), Ordering::SeqCst);
    let (raw, raw_status) = (who(ADA), status(ADA));
    PEER_PROCESS.store(0, Ordering::SeqCst);
    assert_eq!(raw["person"], Value::Null, "{raw}");
    assert_eq!(
        raw_status["workspace"], "",
        "a raw connection of her account is not served"
    );
    assert_eq!(who(BOB)["person"], Value::Null);
    assert_eq!(status(BOB)["workspace"], "");
    assert_eq!(who(ROOT)["person"], Value::Null);

    // She leaves: only root says so. Her person's root is opened only while she is signed in, so
    // her account is served no more; it stays the account that set the device's person up.
    let leaving = json!({"uid": ADA});
    assert!(act(ADA, "seats#left", leaving.clone()).0);
    let (failed, left) = act(ROOT, "seats#left", leaving);
    assert!(!failed && left.contains("true"), "{left}");
    assert_eq!(who(ADA)["person"], Value::Null);
    assert_eq!(
        status(ADA)["workspace"],
        "",
        "an account that left is served"
    );
    assert_eq!(
        admission.recorded_person(ADA),
        Some(tilo_api::daemon::admission::AccountPerson {
            person,
            device: true
        })
    );
    assert_eq!(who(BOB)["person"], Value::Null);
}

/// Two people signed in on one computer each act as themselves: the device's own person as
/// before, and another person as a key of theirs this daemon made at their sign-in, once their
/// root certified it. Neither is served as the other, an account that holds no certificate for
/// its key is served the device's own actions alone, and a key stops acting when its account
/// left.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "two sign-ins, a certificate and a sign-out, read top to bottom"
)]
fn a_second_person_on_the_computer_acts_as_their_own_certified_key() {
    use io::{BufRead as _, Write as _};
    use serde_json::{Value, json};
    use std::sync::atomic::Ordering;
    use tilo_api::daemon::admission::{Admission, ROOT};
    const DAEMON: u32 = 990;
    const ADA: u32 = 1000;
    const BO: u32 = 1001;

    // A device bound to Ada: her root certified its key. Bo is another person, with a root of
    // their own. Each account keeps its own person's record, which only its own asks change.
    let _home = tilo_test_env::TestHome::new().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let keys = tilo_device_identity::IdentityPaths::under(dir.path().join("identity"));
    keys.ensure_directories().unwrap();
    let (key, _) = tilo_device_identity::persist::load_or_create_device_key(&keys).unwrap();
    let ada = ed25519_dalek::SigningKey::from_bytes(&[9; 32]);
    let bo = ed25519_dalek::SigningKey::from_bytes(&[11; 32]);
    let device = key.verifying_key().to_bytes();
    let certified = |root: &ed25519_dalek::SigningKey, key: [u8; 32]| {
        let now = tilo_clock::unix_now_ns();
        let mut cert = tilo_user_identity::DeviceCert {
            user_public_key: root.verifying_key().to_bytes(),
            device_public_key: key,
            device_label: "desk".into(),
            capabilities: tilo_user_identity::DeviceCapabilities::member(),
            issued_at_ns: now.saturating_sub(60_000_000_000),
            expires_at_ns: Some(now.saturating_add(3_600_000_000_000)),
            signature: [0; 64],
            issuer: None,
        };
        tilo_user_identity::sign_device_cert(&mut cert, root).unwrap();
        cert
    };
    let person = |root: &ed25519_dalek::SigningKey| hex::encode(root.verifying_key().to_bytes());
    tilo_device_identity::persist::write_public_key(
        &keys.user_pubkey,
        &ada.verifying_key().to_bytes(),
    )
    .unwrap();
    tilo_device_identity::persist::write_device_cert(
        &keys.device_cert_for_user(&ada.verifying_key().to_bytes()),
        &certified(&ada, device),
    )
    .unwrap();
    let _key_taken = tilo_device_identity::persist::take_device_key(&keys).unwrap();
    let (now, enrolled) = (tilo_clock::unix_now_ns(), keys.clone());
    let profile = |uid| {
        let dir = crate::device::services::account_identity_dir(uid).unwrap();
        tilo_identity::provisioning::complete_enrolled_device(&dir, &enrolled, now).unwrap();
        let active = tilo_identity::store::resolve_active_identity(&dir).unwrap();
        tilo_identity::store::load_metadata_from_path(&active).unwrap()
    };
    let (adas, _) = (profile(ADA), profile(BO));

    let answers = crate::device::unclaimed::DeviceOnly::new(
        key,
        tilo_device_identity::login::Place::at(dir.path().join("login"), keys),
    );
    let admission: &'static Admission = Box::leak(Box::new(Admission::new(DAEMON, true)));
    // Ada's account set the device's person up.
    admission
        .founded_by(ADA, ada.verifying_key().to_bytes())
        .unwrap();
    let native = std::sync::Arc::new(super::Native::new(answers.clone(), test_peer, admission));
    // The device's person's services run, answering as the workspace `home`.
    let own = answers.clone();
    let frames = crate::device::local::Frames::of_the_device(
        answers.clone(),
        tilo_actions::remote::Caller::local_system(),
    );
    native.serve_the_person(super::Endpoint {
        session_factory: std::sync::Arc::new(move |_| {
            Ok(tilo_mcp::McpServer::for_agent(
                answers.clone(),
                String::new(),
                "agent",
                "",
            ))
        }),
        status: std::sync::Arc::new(|| super::Status {
            version: 1,
            pid: std::process::id(),
            workspace: "home".into(),
        }),
        search: std::sync::Arc::new(std::sync::OnceLock::new()),
        media: None,
        other_devices: None,
        agents: None,
        frames,
        to_agents: None,
        launch: None,
        connections: None,
        acting: None,
        device: None,
    });
    // Another person's connection is served by an endpoint of the key it acts as, which says
    // that key and its person as the workspace it serves.
    native.serve_keys(Box::new(
        move |stream: std::os::unix::net::UnixStream,
              slot: super::ConnectionSlot,
              seated: crate::seats::Seated,
              key: ed25519_dalek::SigningKey,
              cert: tilo_user_identity::DeviceCert| {
            assert_eq!(key.verifying_key().to_bytes(), cert.device_public_key);
            let answers = own.seated(seated.clone());
            let acting = format!(
                "{} as {}",
                hex::encode(cert.user_public_key),
                hex::encode(cert.device_public_key)
            );
            super::Endpoint {
                session_factory: {
                    let answers = answers.clone();
                    std::sync::Arc::new(move |_| {
                        Ok(tilo_mcp::McpServer::for_agent(
                            answers.clone(),
                            String::new(),
                            "agent",
                            "",
                        ))
                    })
                },
                status: std::sync::Arc::new(move || super::Status {
                    version: 1,
                    pid: std::process::id(),
                    workspace: acting.clone(),
                }),
                search: std::sync::Arc::new(std::sync::OnceLock::new()),
                media: None,
                other_devices: None,
                agents: None,
                frames: crate::device::local::Frames::of_the_device(
                    answers,
                    tilo_actions::remote::Caller::local_system(),
                ),
                to_agents: None,
                launch: None,
                connections: None,
                acting: None,
                device: None,
            }
            .take(stream, slot, Some(seated))
        },
    ));
    let shells = std::sync::Arc::new(Linked::default());
    shells.person(ada.verifying_key().to_bytes());
    native.seats.serve(std::sync::Arc::clone(&shells) as _);
    let socket = dir.path().join("native.sock");
    let listener = tilo_files::native::private::bind_socket(&socket).unwrap();
    {
        let native = std::sync::Arc::clone(&native);
        std::thread::spawn(move || native.accept(&listener));
    }
    // One request on a connection of `uid`'s, and its answer.
    let ask = |uid: u32, request: Value| {
        PEER.store(uid, Ordering::SeqCst);
        let stream = std::os::unix::net::UnixStream::connect(&socket).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        writeln!(&stream, "{request}").unwrap();
        let mut line = String::new();
        io::BufReader::new(stream)
            .read_line(&mut line)
            .expect("the daemon answers");
        serde_json::from_str::<Value>(&line).unwrap()
    };
    let who = |uid: u32| ask(uid, json!({"native": "account#who"}));
    let status = |uid: u32| ask(uid, json!({"native": "status"}));
    // A seat action: whether it failed, and what it answered.
    let act = |uid: u32, path: &str, args: Value| {
        let answer = ask(
            uid,
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {"name": "tilo_do", "arguments": {"path": path, "args": args}}}),
        );
        let text = answer["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        (answer["result"]["isError"] == true, text)
    };
    let sign_in = |root: &ed25519_dalek::SigningKey, uid: u32| {
        let (failed, said) = act(
            ROOT,
            "seats#signed-in",
            json!({"person": person(root), "uid": uid}),
        );
        assert!(!failed, "{said}");
        said
    };
    let certify = |uid: u32, cert: &tilo_user_identity::DeviceCert| {
        act(
            uid,
            "seats#certified",
            json!({"cert": hex::encode(
                tilo_user_identity::canonical::canonical_bytes(cert).unwrap()
            )}),
        )
    };
    // The key `uid`'s account is to certify, as it reads it from who it is.
    let to_certify = |uid: u32| {
        let who = who(uid);
        assert_eq!(who["certify"]["person"], person(&bo), "{who}");
        let key: [u8; 32] = hex::decode(who["certify"]["key"].as_str().unwrap())
            .unwrap()
            .try_into()
            .unwrap();
        key
    };

    // Ada signs in as the device's person, as before, and her session claims her link with the
    // connection the answer handed it: the path her account acts as her on.
    PEER.store(ROOT, Ordering::SeqCst);
    let (said, handed) = signed_in_handing(&socket, &json!({"person": person(&ada), "uid": ADA}));
    assert_eq!(said["shell"], true, "{said}");
    PEER.store(ADA, Ordering::SeqCst);
    let (linked, _) = ask_handing(
        &socket,
        &json!({"native": "shells#link"}),
        Some(&handed.expect("her sign-in hands her session a connection")),
    );
    assert!(linked["error"].is_null(), "{linked}");
    assert_eq!(who(ADA)["person"], person(&ada));
    assert_eq!(status(ADA)["workspace"], "home");

    // Bo signs in too: not taken as Ada when naming her, and naming themselves they are to act
    // as a key this daemon made them, which they have yet to certify.
    let (failed, why) = act(
        ROOT,
        "seats#signed-in",
        json!({"person": person(&ada), "uid": BO}),
    );
    assert!(failed, "{why}");
    let said = sign_in(&bo, BO);
    let first = to_certify(BO);
    assert!(said.contains(&hex::encode(first)), "{said}");
    // Until they certified it, their account is served the device's own actions alone.
    assert_eq!(who(BO)["person"], Value::Null);
    assert_eq!(status(BO)["workspace"], "", "an uncertified key acts");

    // Only Bo's own root certifies Bo's key, only for the key made for them, and only their own
    // account hands it.
    let (failed, why) = certify(BO, &certified(&ada, first));
    assert!(failed, "Ada certified Bo's key: {why}");
    let (failed, why) = certify(BO, &certified(&bo, [4; 32]));
    assert!(failed, "a key the daemon did not make acts: {why}");
    for other in [ADA, ROOT, DAEMON] {
        let (failed, why) = certify(other, &certified(&bo, first));
        assert!(failed, "{other} handed Bo's certificate: {why}");
    }
    assert_eq!(status(BO)["workspace"], "");
    let (failed, why) = certify(BO, &certified(&bo, first));
    assert!(!failed, "{why}");

    // Each acts as themselves now: Bo as their key, never the device's person's endpoint; Ada
    // as before, never Bo's key.
    let bo_who = who(BO);
    assert_eq!(bo_who["person"], person(&bo), "{bo_who}");
    assert_eq!(bo_who["key"], hex::encode(first), "{bo_who}");
    assert_eq!(bo_who["home"], Value::Null, "{bo_who}");
    assert_eq!(
        status(BO)["workspace"],
        format!("{} as {}", person(&bo), hex::encode(first)),
        "Bo is not served as their key"
    );
    assert_eq!(status(ADA)["workspace"], "home");
    assert_eq!(who(ADA)["key"], Value::Null);
    let asked = json!({"name": "Bo", "photo": {"width": 1, "height": 1, "rgba": [9, 9, 9, 9]}});
    let (_, why) = act(BO, "devices#setProfile", asked);
    assert_eq!(profile(BO).display_name, "Bo", "{why}");
    assert!(profile(BO).profile_photo.is_some());
    assert_eq!(profile(ADA), adas, "Bo's profile changed Ada's");

    // Bo leaves: their key acts no more, and a new sign-in makes a new one, which the old
    // certificate does not certify.
    let (failed, left) = act(ROOT, "seats#left", json!({"uid": BO}));
    assert!(!failed && left.contains("true"), "{left}");
    assert_eq!(who(BO)["person"], Value::Null);
    assert_eq!(
        status(BO)["workspace"],
        "",
        "a key acts after its account left"
    );
    sign_in(&bo, BO);
    let second = to_certify(BO);
    assert_ne!(first, second, "a new sign-in acts as a new key");
    let (failed, why) = certify(BO, &certified(&bo, first));
    assert!(failed, "the key of an account that left acts again: {why}");
    assert_eq!(status(BO)["workspace"], "");
    // Ada was served throughout.
    assert_eq!(status(ADA)["workspace"], "home");
}

/// An app that is its own computer's daemon runs it in its process, and may stop it and start it
/// again there: each start answers on its native endpoint at once, and each stop closes it and
/// lets go of the device, so the next start takes the device again.
#[test]
fn a_daemon_in_this_process_stops_and_starts_again_on_its_device() {
    use io::{BufRead as _, Write as _};
    use std::os::unix::fs::DirBuilderExt as _;
    let dir = tempfile::tempdir().unwrap();
    let private = |path: &std::path::Path| {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)
            .unwrap();
    };
    let (home, run, profile) = (
        dir.path().join("home"),
        dir.path().join("run"),
        dir.path().join("profile"),
    );
    for path in [&home, &run, &profile] {
        private(path);
    }
    // A device nobody set up founds no person by itself: it waits for one, answering its own
    // actions.
    let mut env = tilo_test_env::ScopedEnv::new();
    env.set("HOME", &home)
        .set("XDG_RUNTIME_DIR", &run)
        .set("TILO_IDENTITY_ROOT", dir.path().join("identity"))
        .remove("CREDENTIALS_DIRECTORY")
        .remove("TILO_RUNTIME_PROFILE");
    for start in ["first", "again"] {
        let running = super::Running::start(&profile).unwrap();
        let socket = running.native_socket().to_owned();
        let stream = std::os::unix::net::UnixStream::connect(&socket).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut reader = io::BufReader::new(stream.try_clone().unwrap());
        let mut writer = stream;
        writeln!(
            writer,
            "{}",
            serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {"name": "tilo_do", "arguments": {"path": "devices#info"}}})
        )
        .unwrap();
        let mut line = String::new();
        reader
            .read_line(&mut line)
            .expect("the device answers at once");
        let info: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_ne!(info["result"]["isError"], true, "{start} start: {info}");
        writeln!(writer, "{}", serde_json::json!({"native": "account#who"})).unwrap();
        let mut line = String::new();
        reader
            .read_line(&mut line)
            .expect("the device says who asks");
        let who: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(
            who["person"],
            serde_json::Value::Null,
            "{start} start: {who}"
        );
        assert_eq!(who["claimed"], false, "{start} start: {who}");
        // `tilo status` asks the same endpoint what the device holds, as a connection's first
        // line too.
        let status = std::os::unix::net::UnixStream::connect(&socket).unwrap();
        status
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        writeln!(
            &status,
            "{}",
            serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": tilo_api::daemon::PEER_STATUS})
        )
        .unwrap();
        let mut line = String::new();
        io::BufReader::new(&status)
            .read_line(&mut line)
            .expect("the device says what it holds");
        let peer: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(
            peer["result"]["pid"],
            std::process::id(),
            "{start} start: {peer}"
        );
        running.stop().unwrap();
        assert!(
            !socket.exists(),
            "the {start} start's endpoint is gone once it stopped"
        );
        assert!(
            std::os::unix::net::UnixStream::connect(&socket).is_err(),
            "nothing answers there after the {start} start stopped"
        );
    }
}

/// A person's shells as a test serves them: each sign-in counted unless it imports, and each
/// link a pair whose other end the test keeps; a shell is started as `/bin/sh` with what it asks.
#[derive(Default)]
struct Linked {
    arrivals: std::sync::atomic::AtomicUsize,
    ends: std::sync::Mutex<Vec<std::os::unix::net::UnixStream>>,
    /// The person the links are made for, once the test knows them.
    person: std::sync::Mutex<Option<[u8; 32]>>,
    /// The hand-overs to the device's processes the shells' links were answered, as the
    /// daemon's own links keep them.
    links: tilo_app_host::shell::ShellLinks,
}

impl Linked {
    fn person(&self, person: [u8; 32]) {
        *self.person.lock().unwrap() = Some(person);
    }

    /// Whether `link` is the other end of the newest link made.
    fn reaches(&self, link: std::os::fd::OwnedFd) {
        use io::{Read as _, Write as _};
        let mut link = std::os::unix::net::UnixStream::from(link);
        let mut end = self.ends.lock().unwrap().pop().unwrap();
        end.write_all(b"shell").unwrap();
        let mut read = [0; 5];
        link.read_exact(&mut read).unwrap();
        assert_eq!(
            &read, b"shell",
            "the handed descriptor is the link the daemon made"
        );
    }

    fn made(&self) -> std::os::unix::net::UnixStream {
        let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        self.ends.lock().unwrap().push(ours);
        theirs
    }
}

impl crate::seats::Shells for Linked {
    fn token(&self, importing: bool) -> io::Result<[u8; 32]> {
        if !importing {
            self.arrivals
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        Ok([7; 32])
    }

    fn redeem(&self, _secret: [u8; 32], _seat: u64) -> io::Result<std::os::unix::net::UnixStream> {
        Ok(self.made())
    }

    fn link_for(
        &self,
        _person: [u8; 32],
        _seat: u64,
    ) -> io::Result<std::os::unix::net::UnixStream> {
        Ok(self.made())
    }

    fn live(&self, _seat: u64) -> bool {
        false
    }

    fn serves(&self, person: [u8; 32]) -> bool {
        *self.person.lock().unwrap() == Some(person)
    }

    fn hand_processes(
        &self,
        uid: u32,
        secret: &[u8; 32],
        packets: std::os::fd::OwnedFd,
    ) -> Result<(), String> {
        self.links.hand_processes(uid, secret, packets)
    }

    fn start(
        &self,
        args: Vec<std::ffi::OsString>,
        env: Vec<(std::ffi::OsString, std::ffi::OsString)>,
        _: Option<std::os::fd::OwnedFd>,
    ) -> io::Result<std::process::Child> {
        std::process::Command::new("/bin/sh")
            .args(args)
            .env_clear()
            .envs(env)
            .spawn_locked()
    }
}

/// One request on the native endpoint at `socket`, `shown` riding it as its one descriptor when
/// there is one, as a session's first `shells#link` carries the connection its sign-in handed it:
/// the answer, and the descriptor it carried. Whose connection it is, the test's stand-in for the
/// kernel says, set before.
#[cfg(target_os = "linux")]
fn ask_handing(
    socket: &std::path::Path,
    request: &serde_json::Value,
    shown: Option<&std::os::fd::OwnedFd>,
) -> (serde_json::Value, Option<std::os::fd::OwnedFd>) {
    use io::{BufRead as _, Write as _};
    let stream = std::os::unix::net::UnixStream::connect(socket).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    let line = format!("{request}\n");
    match shown {
        Some(shown) => {
            runtime_portal::fd_transport::send_with_fd(&stream, line.as_bytes(), shown).unwrap();
        }
        None => (&stream).write_all(line.as_bytes()).unwrap(),
    }
    let (mut answer, fd) = runtime_portal::fd_transport::recv_with_fd(&stream).unwrap();
    if answer.last() != Some(&b'\n') {
        io::BufReader::new(&stream)
            .read_until(b'\n', &mut answer)
            .unwrap();
    }
    (serde_json::from_slice(&answer).unwrap(), fd)
}

/// Root's `seats#signed-in` with `args` on the native endpoint at `socket`, as `pam_tilo` asks it:
/// the action's own answer, and the connection it hands the session. That the connection is
/// root's, the test's stand-in for the kernel says, set before.
#[cfg(target_os = "linux")]
fn signed_in_handing(
    socket: &std::path::Path,
    args: &serde_json::Value,
) -> (serde_json::Value, Option<std::os::fd::OwnedFd>) {
    let (answer, fd) = ask_handing(
        socket,
        &serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "tilo_do", "arguments": {"path": "seats#signed-in", "args": args}}}),
        None,
    );
    assert_ne!(answer["result"]["isError"], true, "{answer}");
    // `tilo_do` says `ok` above the action's own answer.
    let text = answer["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    let said = serde_json::from_str(text.strip_prefix("ok\n").unwrap_or(text)).unwrap();
    (said, fd)
}

/// A system daemon on a computer whose person was set up from Ada's account, the person's
/// services serving her, and root about to say she signed in.
#[cfg(target_os = "linux")]
struct AdasComputer {
    native: std::sync::Arc<super::Native>,
    answers: crate::device::unclaimed::DeviceOnly,
    shells: std::sync::Arc<Linked>,
    socket: std::path::PathBuf,
    person: [u8; 32],
    dir: tempfile::TempDir,
    _home: tilo_test_env::TestHome,
}

/// Ada's account on [`AdasComputer`].
#[cfg(target_os = "linux")]
const ADAS: u32 = 1000;

#[cfg(target_os = "linux")]
impl AdasComputer {
    fn new() -> Self {
        let home = tilo_test_env::TestHome::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let keys = tilo_device_identity::IdentityPaths::under(dir.path().join("identity"));
        keys.ensure_directories().unwrap();
        let (key, _) = tilo_device_identity::persist::load_or_create_device_key(&keys).unwrap();
        let ada = ed25519_dalek::SigningKey::from_bytes(&[9; 32]);
        let person = ada.verifying_key().to_bytes();
        let device = key.verifying_key().to_bytes();
        tilo_device_identity::persist::write_public_key(&keys.user_pubkey, &person).unwrap();
        let mut cert = tilo_user_identity::DeviceCert {
            user_public_key: person,
            device_public_key: device,
            device_label: "desk".into(),
            capabilities: tilo_user_identity::DeviceCapabilities::member(),
            issued_at_ns: 1_000,
            expires_at_ns: None,
            signature: [0; 64],
            issuer: None,
        };
        tilo_user_identity::sign_device_cert(&mut cert, &ada).unwrap();
        tilo_device_identity::persist::write_device_cert(
            &keys.device_cert_for_user(&person),
            &cert,
        )
        .unwrap();
        let profile = home.root().to_owned();
        let record = tilo_api::daemon::admission::person_record(&profile, ADAS);
        std::fs::create_dir_all(record.parent().unwrap()).unwrap();
        std::fs::write(
            &record,
            serde_json::json!({"person": hex::encode(person), "device": true}).to_string(),
        )
        .unwrap();
        let answers = crate::device::unclaimed::DeviceOnly::at(
            key,
            tilo_device_identity::login::Place::at(dir.path().join("login"), keys),
            profile,
            990,
        );
        let mut computer = Self {
            native: std::sync::Arc::new(super::Native::new(
                answers.clone(),
                test_peer,
                Box::leak(Box::new(tilo_api::daemon::admission::Admission::new(
                    990, true,
                ))),
            )),
            answers,
            shells: std::sync::Arc::default(),
            socket: std::path::PathBuf::new(),
            person,
            dir,
            _home: home,
        };
        computer.restart();
        // This computer was made Ada's by no account (a ticket, with nobody at it): root says
        // her account is hers here.
        PEER.store(0, std::sync::atomic::Ordering::SeqCst);
        let (joined, _) = ask_handing(
            &computer.socket,
            &serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {"name": "tilo_do", "arguments": {"path": "seats#joined",
                    "args": {"uid": ADAS}}}}),
            None,
        );
        assert_ne!(joined["result"]["isError"], true, "{joined}");
        computer
    }

    /// Start the daemon again over the same computer: a new one, which keeps nothing of the one
    /// before but what the computer keeps.
    fn restart(&mut self) {
        let admission = Box::leak(Box::new(tilo_api::daemon::admission::Admission::new(
            990, true,
        )));
        self.native = std::sync::Arc::new(super::Native::new(
            self.answers.clone(),
            test_peer,
            admission,
        ));
        self.shells = std::sync::Arc::new(Linked::default());
        self.shells.person(self.person);
        self.native
            .seats
            .serve(std::sync::Arc::clone(&self.shells) as _);
        self.socket = self
            .dir
            .path()
            .join(format!("native-{}.sock", rand::random::<u32>()));
        let listener = tilo_files::native::private::bind_socket(&self.socket).unwrap();
        let native = std::sync::Arc::clone(&self.native);
        std::thread::spawn(move || native.accept(&listener));
    }

    /// Root says Ada signed in: the action's answer, and the connection handed her session.
    fn sign_in(&self) -> (serde_json::Value, Option<std::os::fd::OwnedFd>) {
        use std::sync::atomic::Ordering;
        PEER.store(0, Ordering::SeqCst);
        PEER_PROCESS.store(0, Ordering::SeqCst);
        signed_in_handing(&self.socket, &serde_json::json!({"uid": ADAS}))
    }

    /// `shells#link` from the account `uid`'s process `pid` (`0`: this test's own, standing in
    /// for her session), `shown` riding it.
    fn link(
        &self,
        uid: u32,
        pid: u32,
        shown: Option<&std::os::fd::OwnedFd>,
    ) -> (serde_json::Value, Option<std::os::fd::OwnedFd>) {
        use std::sync::atomic::Ordering;
        PEER.store(uid, Ordering::SeqCst);
        PEER_PROCESS.store(pid, Ordering::SeqCst);
        let request = serde_json::json!({"native": "shells#link"});
        let answered = ask_handing(&self.socket, &request, shown);
        PEER_PROCESS.store(0, Ordering::SeqCst);
        answered
    }

    /// Who Ada's session is to the daemon now.
    fn who(&self) -> serde_json::Value {
        use std::sync::atomic::Ordering;
        PEER.store(ADAS, Ordering::SeqCst);
        ask_handing(
            &self.socket,
            &serde_json::json!({"native": "account#who"}),
            None,
        )
        .0
    }
}

/// A process of Ada's account that starts before her session, or reads what it can of it, never
/// takes her link: no secret it shows `shells#link` opens one, whether it read one in what the
/// sign-in answered or made one up, and a connection of its own shown in place of her session's
/// opens nothing. Her session, showing the connection its sign-in handed it, is linked as her.
#[cfg(target_os = "linux")]
#[test]
fn a_process_of_the_account_that_starts_first_takes_no_sign_ins_link() {
    let computer = AdasComputer::new();
    let (said, handed) = computer.sign_in();
    assert_eq!(said["shell"], true, "{said}");
    let other = std::process::id().wrapping_add(1);
    // Every secret the answer names, and one made up, shown by another process of her account.
    let text = said.to_string();
    let mut secrets: Vec<String> = text
        .split('"')
        .filter(|part| part.len() == 64 && part.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .filter(|part| *part != hex::encode(computer.person))
        .map(str::to_owned)
        .collect();
    secrets.push(hex::encode([5_u8; 32]));
    for secret in secrets {
        use std::sync::atomic::Ordering;
        PEER.store(ADAS, Ordering::SeqCst);
        PEER_PROCESS.store(other, Ordering::SeqCst);
        let request = serde_json::json!({"native": "shells#link", "token": secret});
        let (taken, link) = ask_handing(&computer.socket, &request, None);
        PEER_PROCESS.store(0, Ordering::SeqCst);
        assert!(
            taken["error"].is_string() && link.is_none(),
            "a secret opened her link: {taken}"
        );
    }
    // A connection of its own, shown where her session shows the one it was handed.
    let (own, _) = std::os::unix::net::UnixStream::pair().unwrap();
    let (taken, link) = computer.link(ADAS, other, Some(&own.into()));
    assert!(
        taken["error"].is_string() && link.is_none(),
        "another connection opened her link: {taken}"
    );
    // Her session is linked, as her.
    let handed = handed.expect("the sign-in hands her session a connection");
    let (linked, link) = computer.link(ADAS, 0, Some(&handed));
    assert!(linked["error"].is_null(), "{linked}");
    computer
        .shells
        .reaches(link.expect("her session is answered its link"));
    assert_eq!(computer.who()["person"], hex::encode(computer.person));
}

/// The connection a sign-in handed Ada's session opens her link only from her own account: shown
/// from another account's connection (the account the kernel names for it, here the test's stand
/// in for the kernel), it is refused and stays hers.
#[cfg(target_os = "linux")]
#[test]
fn a_sign_ins_connection_shown_from_another_account_is_refused() {
    const BOBS: u32 = 1001;
    let computer = AdasComputer::new();
    let (_, handed) = computer.sign_in();
    let handed = handed.expect("the sign-in hands her session a connection");
    let (taken, link) = computer.link(BOBS, 0, Some(&handed));
    assert!(
        taken["error"]
            .as_str()
            .is_some_and(|why| why.contains("account that signed in")),
        "another account opened her link: {taken}"
    );
    assert!(link.is_none(), "another account was handed her link");
    let (linked, link) = computer.link(ADAS, 0, Some(&handed));
    assert!(linked["error"].is_null(), "{linked}");
    computer
        .shells
        .reaches(link.expect("her session is answered its link"));
}

/// The session a sign-in started, showing the connection it was handed, is linked as the person
/// who signed in, once: the connection opens no second link. The daemon that starts again over
/// the same computer links that same process again, asked with nothing.
#[cfg(target_os = "linux")]
#[test]
fn a_sign_ins_session_is_linked_as_its_person_and_again_after_a_restart() {
    let mut computer = AdasComputer::new();
    let (said, handed) = computer.sign_in();
    assert_eq!(said["person"], hex::encode(computer.person), "{said}");
    let handed = handed.expect("the sign-in hands her session a connection");
    let (linked, link) = computer.link(ADAS, 0, Some(&handed));
    assert!(linked["error"].is_null(), "{linked}");
    computer
        .shells
        .reaches(link.expect("her session is answered its link"));
    assert_eq!(computer.who()["person"], hex::encode(computer.person));
    let (again, link) = computer.link(ADAS, 0, Some(&handed));
    assert!(again["error"].is_string() && link.is_none(), "{again}");
    computer.restart();
    let (relinked, link) = computer.link(ADAS, 0, None);
    assert!(relinked["error"].is_null(), "{relinked}");
    computer
        .shells
        .reaches(link.expect("the same session is linked again"));
}

/// A daemon that runs as its person's own account starts their shell when that account asks, and
/// answers how it ended, the shell asked for before the person's services run once they do; no
/// other account starts one, and a request that asks for one founds nothing.
#[test]
fn the_persons_own_daemon_starts_their_shell_when_their_account_asks() {
    use io::{BufRead as _, Write as _};
    use serde_json::{Value, json};
    use std::sync::atomic::Ordering;
    use tilo_api::daemon::admission::Admission;
    const DAEMON: u32 = 1000;
    const OTHER: u32 = 1001;

    let dir = tempfile::tempdir().unwrap();
    let keys = tilo_device_identity::IdentityPaths::under(dir.path().join("identity"));
    let (key, _) = tilo_device_identity::persist::load_or_create_device_key(&keys).unwrap();
    let answers = crate::device::unclaimed::DeviceOnly::new(
        key,
        tilo_device_identity::login::Place::at(dir.path().join("login"), keys),
    );
    let admission: &'static Admission = Box::leak(Box::new(Admission::new(DAEMON, false)));
    let frames = crate::device::local::Frames::of_the_device(
        answers.clone(),
        tilo_actions::remote::Caller::local_system(),
    );
    let native = std::sync::Arc::new(super::Native::new(answers, test_peer, admission));
    // The person's endpoint founds their workspace as a connection is admitted to it.
    let founded = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    native.serve_the_person(super::Endpoint::<crate::device::unclaimed::DeviceOnly> {
        session_factory: {
            let founded = std::sync::Arc::clone(&founded);
            std::sync::Arc::new(move |_| {
                founded.fetch_add(1, Ordering::SeqCst);
                Err(io::Error::other("no workspace in this test"))
            })
        },
        status: std::sync::Arc::new(|| super::Status {
            version: 1,
            pid: std::process::id(),
            workspace: String::new(),
        }),
        search: std::sync::Arc::new(std::sync::OnceLock::new()),
        media: None,
        other_devices: None,
        agents: None,
        frames,
        to_agents: None,
        launch: None,
        connections: None,
        acting: None,
        device: None,
    });
    let socket = dir.path().join("native.sock");
    let listener = tilo_files::native::private::bind_socket(&socket).unwrap();
    {
        let native = std::sync::Arc::clone(&native);
        std::thread::spawn(move || native.accept(&listener));
    }
    // A connection of `uid`'s.
    let connect = |uid: u32| {
        PEER.store(uid, Ordering::SeqCst);
        let stream = std::os::unix::net::UnixStream::connect(&socket).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        (io::BufReader::new(stream.try_clone().unwrap()), stream)
    };
    // One request on `connection`, and its answer.
    let ask = |connection: &mut (
        io::BufReader<std::os::unix::net::UnixStream>,
        std::os::unix::net::UnixStream,
    ),
               request: &Value| {
        writeln!(connection.1, "{request}").unwrap();
        let mut line = String::new();
        connection
            .0
            .read_line(&mut line)
            .expect("the daemon answers");
        serde_json::from_str::<Value>(&line).unwrap()
    };

    let start =
        json!({"native": "shells#start", "args": ["-c", "exit \"$CODE\""], "env": {"CODE": "7"}});
    // Asked while the person's services still start (a sign-in as the computer boots): the shell
    // starts once they run.
    let mut person = connect(DAEMON);
    writeln!(person.1, "{start}").unwrap();
    native.seats.serve(std::sync::Arc::new(Linked::default()));
    let mut line = String::new();
    person.0.read_line(&mut line).expect("the daemon answers");
    let started: Value = serde_json::from_str(&line).unwrap();
    let pid = started["pid"].clone();
    assert!(pid.is_u64(), "{started}");
    let ended = ask(&mut person, &json!({"native": "shells#wait", "pid": pid}));
    assert_eq!(
        ended["code"], 7,
        "the shell ran as asked, and its end is told: {ended}"
    );
    assert_eq!(
        founded.load(Ordering::SeqCst),
        0,
        "starting a shell founds nothing"
    );

    // A shell is waited for once, and only one this daemon started.
    let again = ask(
        &mut connect(DAEMON),
        &json!({"native": "shells#wait", "pid": pid}),
    );
    assert!(again["error"].is_string(), "{again}");
    // Another account starts no shell of this person's.
    let refused = ask(&mut connect(OTHER), &start);
    assert!(refused["error"].is_string(), "{refused}");
}

/// A daemon that runs as its person's own account says who it serves from the one record of the
/// device's person: the person its account filed first, and the name their certificate gives the
/// device, though another person's certificate names the device's key too.
#[test]
fn the_persons_own_daemon_serves_the_person_filed_first() {
    use io::{BufRead as _, Write as _};
    use serde_json::{Value, json};
    use tilo_api::daemon::admission::Admission;
    const DAEMON: u32 = 1000;

    let dir = tempfile::tempdir().unwrap();
    let keys = tilo_device_identity::IdentityPaths::under(dir.path().join("identity"));
    let (key, _) = tilo_device_identity::persist::load_or_create_device_key(&keys).unwrap();
    let _taken = tilo_device_identity::persist::take_device_key(&keys).unwrap();
    let place = tilo_device_identity::login::Place::at(dir.path().join("login"), keys);
    let (person, other) = (
        ed25519_dalek::SigningKey::from_bytes(&[0x72; 32]),
        ed25519_dalek::SigningKey::from_bytes(&[0x71; 32]),
    );
    for root in [&person, &other] {
        let mut cert = tilo_user_identity::DeviceCert {
            user_public_key: root.verifying_key().to_bytes(),
            device_public_key: key.verifying_key().to_bytes(),
            device_label: "laptop".to_owned(),
            capabilities: tilo_user_identity::DeviceCapabilities::member(),
            issued_at_ns: tilo_clock::unix_now_ns(),
            expires_at_ns: None,
            signature: [0; 64],
            issuer: None,
        };
        tilo_user_identity::sign_device_cert(&mut cert, root).unwrap();
        tilo_device_identity::login::file_certificate(&place, &cert).unwrap();
    }
    let answers = crate::device::unclaimed::DeviceOnly::new(key, place);
    let admission: &'static Admission = Box::leak(Box::new(Admission::new(DAEMON, false)));
    let native = std::sync::Arc::new(super::Native::new(answers, test_peer, admission));
    let socket = dir.path().join("native.sock");
    let listener = tilo_files::native::private::bind_socket(&socket).unwrap();
    std::thread::spawn(move || native.accept(&listener));

    PEER.store(DAEMON, std::sync::atomic::Ordering::SeqCst);
    let mut stream = std::os::unix::net::UnixStream::connect(&socket).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    writeln!(stream, "{}", json!({"native": "account#who"})).unwrap();
    let mut line = String::new();
    io::BufReader::new(stream)
        .read_line(&mut line)
        .expect("the daemon answers");
    let who: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(
        who["person"],
        hex::encode(person.verifying_key().to_bytes()),
        "the account's person is the device's: {who}"
    );
    assert_eq!(who["label"], "laptop", "{who}");
}

/// Names the test below when this executable runs as the shell a session asked the daemon to
/// start with it.
const NESTED_SHELL: &str = "TILO_NESTED_SHELL_HELPER";
/// Where the shell the daemon started asks for its link: the daemon's own socket.
const NESTED_SHELL_SOCKET: &str = "TILO_NESTED_SHELL_SOCKET";
/// Where that shell says its link reached the daemon, once it has: the session that started it
/// reads it, so a test that selected nothing cannot pass as one.
const NESTED_SHELL_REACHED: &str = "TILO_NESTED_SHELL_REACHED";
/// The test the started shell runs: this one.
const NESTED_SHELL_TEST: &str = "daemon::tests::a_session_started_with_a_link_starts_a_nested_shell_with_its_own_link_and_window";

/// A session that holds a link of its own asks this computer's daemon to start another shell
/// (`shells#start`), handing it the connection the new shell draws its window on as a descriptor
/// of the call. The daemon starts that shell with the connection and a link of its own, which
/// reaches the daemon's workspaces: the link passes from the daemon to the shell it started.
#[cfg(target_os = "linux")]
#[cfg(any(debug_assertions, feature = "dev-overrides"))]
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one sign-in, the shell it starts and the link that crosses the daemon, read top to bottom"
)]
fn a_session_started_with_a_link_starts_a_nested_shell_with_its_own_link_and_window() {
    use crate::RuntimeServices as _;
    use std::io::{BufRead as _, Write as _};
    use tilo_api::daemon::admission::Admission;

    if std::env::var_os(NESTED_SHELL).is_some() {
        // The shell the daemon started takes the link it handed it, which reaches the daemon, and
        // the window connection the asking session sent came with its start.
        use std::os::fd::FromRawFd as _;
        let fd = std::env::var(runtime_collab::wire::shell::SHELL_LINK_FD_ENV)
            .expect("the daemon hands its shell a link")
            .parse::<std::os::fd::RawFd>()
            .expect("a descriptor");
        // SAFETY: the daemon handed this process the descriptor of its link.
        let link =
            std::os::unix::net::UnixStream::from(unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) });
        link.set_nonblocking(true).unwrap();
        assert_eq!(
            std::env::var("WAYLAND_SOCKET").as_deref(),
            Ok("4"),
            "the window the asking session sent is handed at its own descriptor"
        );
        let mut window = [0_u8; 6];
        // SAFETY: fd 4 is this process's window connection, handed to it as `WAYLAND_SOCKET`.
        let read = unsafe { libc::read(4, window.as_mut_ptr().cast(), window.len()) };
        assert_eq!(read, 6, "the window connection reaches the shell");
        assert_eq!(
            &window, b"window",
            "and it is the connection the session sent"
        );
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let link = tokio::net::UnixStream::from_std(link).unwrap();
            let (shell, _) = runtime_collab::ShellClient::open(link, tilo_action_calls::serve);
            let answer = shell
                .call(runtime_collab::wire::shell::ShellCall::Workspaces)
                .await;
            assert!(
                matches!(
                    &answer,
                    Ok(runtime_collab::wire::shell::ShellReply::Workspaces(held)) if !held.is_empty()
                ),
                "the nested shell reaches the daemon's workspaces over its own link: {answer:?}"
            );
        });
        std::fs::write(
            std::env::var_os(NESTED_SHELL_REACHED).expect("the session names where to say so"),
            b"reached",
        )
        .unwrap();
        return;
    }
    let Some(root) = crate::device::services::tests::isolated_root(NESTED_SHELL_TEST) else {
        return;
    };
    let session = std::sync::Arc::new(Daemon::start_in_dev_mode(&root, &mut |_| {}).unwrap());
    // The person's workspace, founded with their root as the daemon started.
    session.workspace().unwrap();
    // The session that asks was started with a link of its own.
    let parent = session.shell_link().unwrap();
    // This computer's daemon as a person's own service: its seats answer the account that runs
    // it, and start the person's shell when that account asks.
    let keys = tilo_device_identity::IdentityPaths::under(root.join("identity"));
    let (key, _) = tilo_device_identity::persist::load_or_create_device_key(&keys).unwrap();
    let answers = crate::device::unclaimed::DeviceOnly::new(
        key,
        tilo_device_identity::login::Place::at(root.join("login"), keys),
    );
    let own = rustix::process::geteuid().as_raw();
    let admission: &'static Admission = Box::leak(Box::new(Admission::new(own, false)));
    let native = std::sync::Arc::new(super::Native::new(answers, test_peer, admission));
    native.seats.serve(std::sync::Arc::new(NestedShells(
        std::sync::Arc::downgrade(&session),
    )));
    let socket = root.join("native.sock");
    let listener = tilo_files::native::private::bind_socket(&socket).unwrap();
    {
        let native = std::sync::Arc::clone(&native);
        std::thread::spawn(move || native.accept(&listener));
    }
    // The window connection the asking session keeps: the shell it starts is handed the other
    // end.
    let (mut window_ours, window_theirs) = std::os::unix::net::UnixStream::pair().unwrap();
    let reached = root.join("nested-shell.reached");
    let mut env: serde_json::Map<String, serde_json::Value> = std::env::vars_os()
        .filter_map(|(name, value)| {
            Some((name.into_string().ok()?, value.into_string().ok()?.into()))
        })
        .collect();
    env.insert(NESTED_SHELL.to_owned(), "1".into());
    env.insert(
        NESTED_SHELL_REACHED.to_owned(),
        reached.display().to_string().into(),
    );
    env.insert(
        NESTED_SHELL_SOCKET.to_owned(),
        socket.display().to_string().into(),
    );
    let start = serde_json::json!({
        "native": "shells#start",
        "args": [
            std::env::current_exe().unwrap().display().to_string(),
            "--exact",
            NESTED_SHELL_TEST,
            "--nocapture",
        ],
        "env": env,
    });
    // The start goes as a session in a window sends it: the request line and the window
    // connection in one message, over the connection the session already has.
    PEER.store(own, std::sync::atomic::Ordering::SeqCst);
    let stream = std::os::unix::net::UnixStream::connect(&socket).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(60)))
        .unwrap();
    runtime_portal::fd_transport::send_with_fd(
        &stream,
        format!("{start}\n").as_bytes(),
        &window_theirs,
    )
    .unwrap();
    drop(window_theirs);
    window_ours.write_all(b"window").unwrap();
    let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let started: serde_json::Value = serde_json::from_str(&line).unwrap();
    let pid = started["pid"]
        .as_u64()
        .unwrap_or_else(|| panic!("the daemon starts the shell: {started}"));
    writeln!(
        &stream,
        "{}",
        serde_json::json!({"native": "shells#wait", "pid": pid})
    )
    .unwrap();
    let mut ended = String::new();
    reader.read_line(&mut ended).unwrap();
    let ended: serde_json::Value = serde_json::from_str(&ended).unwrap();
    assert_eq!(ended["code"], 0, "the nested shell passed: {ended}");
    assert_eq!(
        std::fs::read_to_string(&reached).unwrap_or_default(),
        "reached",
        "the nested shell reached the daemon's workspaces over its own link"
    );
    // The link the asking session holds answers too: the nested shell has a link of its own.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        parent.set_nonblocking(true).unwrap();
        let (shell, _) = runtime_collab::ShellClient::open(
            tokio::net::UnixStream::from_std(parent).unwrap(),
            tilo_action_calls::serve,
        );
        let answer = shell
            .call(runtime_collab::wire::shell::ShellCall::Workspaces)
            .await;
        assert!(
            matches!(
                &answer,
                Ok(runtime_collab::wire::shell::ShellReply::Workspaces(held)) if !held.is_empty()
            ),
            "the session's own link still answers: {answer:?}"
        );
    });
}

/// The person's shells as a test runs them: [`super::PersonShells`] but for the shell being the
/// program the asking session names first in its start, where a computer starts the installed
/// `tilo-session` beside its daemon.
#[cfg(target_os = "linux")]
struct NestedShells(std::sync::Weak<Daemon>);

#[cfg(target_os = "linux")]
impl crate::seats::Shells for NestedShells {
    fn token(&self, _: bool) -> io::Result<[u8; 32]> {
        Err(io::Error::other("a test starts no shell at a sign-in"))
    }

    fn redeem(&self, secret: [u8; 32], seat: u64) -> io::Result<std::os::unix::net::UnixStream> {
        self.0
            .upgrade()
            .ok_or_else(|| io::Error::other("this computer's daemon is stopping"))?
            .shell_redeem(secret, seat)
    }

    fn link_for(&self, person: [u8; 32], seat: u64) -> io::Result<std::os::unix::net::UnixStream> {
        let daemon = self
            .0
            .upgrade()
            .ok_or_else(|| io::Error::other("this computer's daemon is stopping"))?;
        let secret = daemon.shell_token_for(person, seat)?;
        daemon.shell_link_of(secret)
    }

    fn live(&self, seat: u64) -> bool {
        self.0
            .upgrade()
            .is_some_and(|daemon| daemon.shell_live(seat))
    }

    fn serves(&self, person: [u8; 32]) -> bool {
        self.0.upgrade().is_some_and(|daemon| daemon.serves(person))
    }

    fn hand_processes(
        &self,
        uid: u32,
        secret: &[u8; 32],
        packets: std::os::fd::OwnedFd,
    ) -> Result<(), String> {
        self.0
            .upgrade()
            .ok_or("this computer's daemon is stopping")?
            .hand_processes(uid, secret, packets)
    }

    fn start(
        &self,
        args: Vec<std::ffi::OsString>,
        env: Vec<(std::ffi::OsString, std::ffi::OsString)>,
        window: Option<std::os::fd::OwnedFd>,
    ) -> io::Result<std::process::Child> {
        let daemon = self
            .0
            .upgrade()
            .ok_or_else(|| io::Error::other("this computer's daemon is stopping"))?;
        let program = args
            .first()
            .ok_or_else(|| io::Error::other("a start names the program to run"))?;
        let mut command = std::process::Command::new(program);
        command
            .args(args.get(1..).unwrap_or_default())
            .stdin(std::process::Stdio::null());
        super::the_shells_environment(&mut command, env);
        daemon.start_shell(command, window.as_ref())
    }
}

/// The person's services start when this device's own account founds them (`devices#found`),
/// without the daemon restarting: before founding they are not there and a call as the person is
/// refused, and after it answers the person's key they come up and answer a call as them.
#[test]
#[allow(
    clippy::too_many_lines,
    reason = "the whole first start: before, founding, and the services it brings up"
)]
fn the_persons_services_start_when_this_device_founds_them() {
    use io::{BufRead as _, Write as _};
    use std::os::unix::fs::DirBuilderExt as _;
    use tilo_actions::remote::{ReceiptStatus, RemoteActionFrame, RemoteActionMessage};

    let dir = tempfile::tempdir().unwrap();
    let private = |path: &std::path::Path| {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)
            .unwrap();
    };
    let (home, run, profile) = (
        dir.path().join("home"),
        dir.path().join("run"),
        dir.path().join("profile"),
    );
    for path in [
        home.clone(),
        run.clone(),
        profile.clone(),
        home.join(".local/state"),
        home.join(".config"),
        home.join(".local/share"),
    ] {
        private(&path);
    }
    let mut env = tilo_test_env::ScopedEnv::new();
    env.set("HOME", &home)
        .set("XDG_RUNTIME_DIR", &run)
        .set("XDG_STATE_HOME", home.join(".local/state"))
        .set("XDG_CONFIG_HOME", home.join(".config"))
        .set("XDG_DATA_HOME", home.join(".local/share"))
        .set(tilo_identity::provisioning::FILE_SECRETS_ENV, "1")
        .set("TILO_IDENTITY_ROOT", dir.path().join("identity"))
        .remove("CREDENTIALS_DIRECTORY")
        .remove("TILO_RUNTIME_PROFILE");
    let running = super::Running::start(&profile).unwrap();
    let socket = running.native_socket().to_owned();

    // One call to the device's actions, over the frame wire every client reaches it with.
    let call = |action: &str| -> ReceiptStatus {
        let request = RemoteActionMessage::Invoke(crate::device::test_support::invoke_json(
            tilo_device_identity::login::PROVIDER,
            tilo_device_identity::login::RESOURCE,
            action,
            serde_json::Map::new(),
        ));
        let stream = std::os::unix::net::UnixStream::connect(&socket).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(60)))
            .unwrap();
        let mut writer = stream.try_clone().unwrap();
        writer
            .write_all(&RemoteActionFrame::new(request).encode().unwrap())
            .unwrap();
        writer.write_all(b"\n").unwrap();
        let mut line = String::new();
        io::BufReader::new(stream)
            .read_line(&mut line)
            .expect("the daemon answers");
        match RemoteActionFrame::decode(line.trim_end().as_bytes())
            .expect("the answer is a frame")
            .message
        {
            RemoteActionMessage::Receipt(receipt) => receipt.status,
            other => panic!("a call is answered with a receipt, not {other:?}"),
        }
    };

    // Before founding, the person's services are not there and a call as them is refused.
    assert!(
        running.person.within(Duration::from_millis(200)).is_err(),
        "nothing serves a person before one is founded"
    );
    let before = call(tilo_device_identity::login::IDENTITIES);
    assert!(
        matches!(before, ReceiptStatus::Rejected { .. }),
        "a call as the person is refused before one is founded: {before:?}"
    );

    // This device's own account founds them; the action answers the person's key, in hex.
    let found = call(tilo_device_identity::login::FOUND);
    let ReceiptStatus::Completed { output } = found else {
        panic!("the device founds a person: {found:?}");
    };
    let person = output
        .value
        .as_ref()
        .and_then(|value| value.get("person"))
        .and_then(serde_json::Value::as_str)
        .expect("the found action answers the person")
        .to_owned();
    assert_eq!(
        person.len(),
        64,
        "the person is their root key, in hex: {person}"
    );

    // Without a restart, their services come up, and a frame now answers as them.
    running
        .person
        .within(Duration::from_secs(120))
        .expect("the person's services start once this device founds them");
    let after = call(tilo_device_identity::login::IDENTITIES);
    assert!(
        matches!(after, ReceiptStatus::Completed { .. }),
        "the person's services answer a call as them: {after:?}"
    );
    running.stop().unwrap();
}

/// The provider a shell serves on this device as the person's settings are: it takes every call
/// sent to it and answers it, which is all the test below reads of it.
struct DeviceServedAnswer;

impl tilo_actions::remote::ActionProvider for DeviceServedAnswer {
    fn query(
        &self,
        _: &tilo_actions::remote::Caller,
        _: tilo_actions::remote::CatalogueQuery,
    ) -> tilo_actions::remote::Pending<
        Result<tilo_actions::remote::CataloguePage, tilo_actions::remote::ActionCallError>,
    > {
        tilo_actions::remote::Pending::ready(Ok(tilo_actions::remote::CataloguePage::default()))
    }

    fn invoke(
        &self,
        _: &tilo_actions::remote::Caller,
        request: tilo_actions::remote::InvokeRequest,
    ) -> tilo_actions::remote::Pending<
        Result<tilo_actions::remote::InvocationReceipt, tilo_actions::remote::ActionCallError>,
    > {
        tilo_actions::remote::Pending::ready(Ok(tilo_actions::remote::InvocationReceipt {
            invocation: request.invocation,
            status: tilo_actions::remote::ReceiptStatus::Completed {
                output: tilo_actions::ActionOutput::default(),
            },
        }))
    }

    fn observe(
        &self,
        _: &tilo_actions::remote::Caller,
        _: &tilo_actions::InvocationId,
    ) -> Option<tilo_actions::remote::InvocationState> {
        None
    }

    fn cancel(
        &self,
        _: &tilo_actions::remote::Caller,
        _: &tilo_actions::InvocationId,
    ) -> tilo_actions::remote::Pending<Result<(), tilo_actions::remote::ActionCallError>> {
        tilo_actions::remote::Pending::ready(Ok(()))
    }
}

/// A program that dials this device's native socket and says it is an agent's connection reaches
/// what this device keeps for the person alone as the program it is: the Wi-Fi passphrases, the
/// vault's seed and the settings their shell serves here are all missing to it, as an action
/// nothing answers is.
#[allow(
    clippy::too_many_lines,
    reason = "the whole dial: the environment, the founding, the providers a desktop serves and the calls"
)]
#[test]
fn a_programs_agent_line_gets_none_of_what_this_device_keeps_for_its_person() {
    use io::{BufRead as _, Write as _};
    use std::os::unix::fs::DirBuilderExt as _;
    use tilo_actions::remote::{
        InvokeArgument, InvokeRequest, ReceiptStatus, RemoteActionFrame, RemoteActionMessage,
        RemoteActionTarget,
    };
    use tilo_actions::{ActionAddress, InvocationId};

    let dir = tempfile::tempdir().unwrap();
    let private = |path: &std::path::Path| {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)
            .unwrap();
    };
    let (home, run, profile) = (
        dir.path().join("home"),
        dir.path().join("run"),
        dir.path().join("profile"),
    );
    for path in [
        home.clone(),
        run.clone(),
        profile.clone(),
        home.join(".local/state"),
        home.join(".config"),
        home.join(".local/share"),
    ] {
        private(&path);
    }
    let mut env = tilo_test_env::ScopedEnv::new();
    env.set("HOME", &home)
        .set("XDG_RUNTIME_DIR", &run)
        .set("XDG_STATE_HOME", home.join(".local/state"))
        .set("XDG_CONFIG_HOME", home.join(".config"))
        .set("XDG_DATA_HOME", home.join(".local/share"))
        .set(tilo_identity::provisioning::FILE_SECRETS_ENV, "1")
        .set("TILO_IDENTITY_ROOT", dir.path().join("identity"))
        .remove("CREDENTIALS_DIRECTORY")
        .remove("TILO_RUNTIME_PROFILE");
    let running = super::Running::start(&profile).unwrap();
    let socket = running.native_socket().to_owned();

    let device_call = |action: &str| -> ReceiptStatus {
        let request = RemoteActionMessage::Invoke(InvokeRequest {
            asks: false,
            invocation: InvocationId::new(),
            target: RemoteActionTarget {
                provider: tilo_device_identity::login::PROVIDER.to_owned(),
                address: ActionAddress::new(tilo_device_identity::login::RESOURCE, action),
            },
            argument: InvokeArgument::Json(serde_json::Map::new()),
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        });
        let stream = std::os::unix::net::UnixStream::connect(&socket).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(60)))
            .unwrap();
        let mut writer = stream.try_clone().unwrap();
        writer
            .write_all(&RemoteActionFrame::new(request).encode().unwrap())
            .unwrap();
        writer.write_all(b"\n").unwrap();
        let mut line = String::new();
        io::BufReader::new(stream)
            .read_line(&mut line)
            .expect("the daemon answers");
        match RemoteActionFrame::decode(line.trim_end().as_bytes())
            .expect("the answer is a frame")
            .message
        {
            RemoteActionMessage::Receipt(receipt) => receipt.status,
            other => panic!("a call is answered with a receipt, not {other:?}"),
        }
    };

    // This device's own account founds the person, whose services then run.
    let found = device_call(tilo_device_identity::login::FOUND);
    assert!(
        matches!(found, ReceiptStatus::Completed { .. }),
        "the device founds a person: {found:?}"
    );
    let daemon = running
        .person
        .within(Duration::from_secs(120))
        .expect("the person's services start once this device founds them");
    let workspace = daemon
        .first_workspace()
        .expect("this device holds the person's own workspace")
        .to_owned();
    // What a desktop serves on this device for the person: the vault's actions, and the settings
    // their shell's seat serves.
    let _ = tilo_rt::app().block_on(async {
        tilo_app_host::vault_actions::register(daemon.workspaces());
    });
    daemon
        .workspaces()
        .providers()
        .serve(
            tilo_actions::remote::settings_resources::PROVIDER,
            tilo_actions::remote::settings_resources::APP,
            tilo_workspace_service::workspaces::providers::Reach::ThisDevice,
            std::sync::Arc::new(DeviceServedAnswer),
        )
        .expect("no shell serves the person's settings on a test device");

    // The agents' line first, as `tilo mcp` asks to be an agent's connection, then a call.
    let ask = |provider: &str,
               resource: &str,
               action: &str,
               argument: &serde_json::Value|
     -> ReceiptStatus {
        let request = RemoteActionMessage::Invoke(InvokeRequest {
            asks: false,
            invocation: InvocationId::new(),
            target: RemoteActionTarget {
                provider: provider.to_owned(),
                address: ActionAddress::new(resource, action),
            },
            argument: InvokeArgument::Json(argument.as_object().cloned().unwrap_or_default()),
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: Some(55_000),
            appearance: None,
            signed: None,
        });
        let stream = std::os::unix::net::UnixStream::connect(&socket).unwrap();
        stream
            .set_read_timeout(Some(tilo_test_env::hang_bound()))
            .unwrap();
        let mut writer = stream.try_clone().unwrap();
        writeln!(&mut writer, "{}", tilo_api::daemon::AGENT_LINE).unwrap();
        writer
            .write_all(
                &RemoteActionFrame::new(request)
                    .in_workspace(Some(workspace.clone()))
                    .encode()
                    .unwrap(),
            )
            .unwrap();
        writer.write_all(b"\n").unwrap();
        let mut line = String::new();
        io::BufReader::new(stream)
            .read_line(&mut line)
            .expect("the daemon answers");
        match RemoteActionFrame::decode(line.trim_end().as_bytes())
            .expect("the answer is a frame")
            .message
        {
            RemoteActionMessage::Receipt(receipt) => receipt.status,
            other => panic!("a call is answered with a receipt, not {other:?}"),
        }
    };

    for (provider, resource, action, argument) in [
        (
            "tilo.wifi",
            "wifi",
            "lookup",
            serde_json::json!({"ssid": "Home", "security": "wpa3"}),
        ),
        (
            "so.tilo.vault",
            "vault.item",
            "keep",
            serde_json::json!({"issuer": "made-up-service", "secret": "JBSWY3DPEHPK3PXP"}),
        ),
        (
            tilo_actions::remote::settings_resources::PROVIDER,
            "settings.appearance",
            "set",
            serde_json::json!({"edit": {"field": "theme", "value": "dark"}}),
        ),
    ] {
        let answered = ask(provider, resource, action, &argument);
        assert!(
            matches!(
                answered,
                ReceiptStatus::Rejected {
                    error: tilo_actions::remote::ActionCallError::UnknownAction,
                    ..
                }
            ),
            "a program's agent line reaches {provider} as the person: {answered:?}"
        );
    }
    running.stop().unwrap();
}

/// A process the daemon started is the app it runs, with that app's grants, and any other
/// process of the same account is no app: its pid names no launch record, so it reaches only
/// what a plain connection of the account reaches.
#[test]
fn a_process_the_daemon_started_is_its_app_and_another_process_of_the_account_is_no_app() {
    use crate::seats::{AppAt, Peer, Seats};
    use std::os::unix::net::UnixStream;
    use std::sync::atomic::{AtomicU32, Ordering};
    use tilo_api::daemon::admission::Admission;

    /// The pid a test's next connection comes from, as the daemon reads it.
    static PID: AtomicU32 = AtomicU32::new(0);

    fn peer(_: &UnixStream) -> Peer {
        Peer {
            uid: rustix::process::geteuid().as_raw(),
            pid: Some(PID.load(Ordering::SeqCst)),
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let keys = tilo_device_identity::IdentityPaths::under(dir.path().join("identity"));
    let (key, _) = tilo_device_identity::persist::load_or_create_device_key(&keys).unwrap();
    let place = tilo_device_identity::login::Place::at(dir.path().join("login"), keys);
    let own = rustix::process::geteuid().as_raw();
    let admission: &'static Admission = Box::leak(Box::new(Admission::new(own, false)));
    let seats = Seats::new(
        admission,
        crate::device::unclaimed::DeviceOnly::new(key, place),
        |stream| Ok(peer(stream)),
    );
    let started = 424_242;
    seats.follow_launches(std::sync::Arc::new(move |pid| {
        (pid == started).then(|| {
            (
                "so.tilo.notes".to_owned(),
                "a-workspace".to_owned(),
                crate::seats::ActsFor::App,
            )
        })
    }));
    let (_ours, theirs) = UnixStream::pair().unwrap();

    PID.store(started, Ordering::SeqCst);
    let seat = seats.seat(&theirs);
    assert_eq!(
        seat.app,
        Some(AppAt {
            app: "so.tilo.notes".to_owned(),
            workspace: "a-workspace".to_owned(),
            pid: started,
            acts_for: crate::seats::ActsFor::App,
        }),
        "the process the daemon started is the app it runs"
    );

    PID.store(started + 1, Ordering::SeqCst);
    let seat = seats.seat(&theirs);
    assert!(
        seat.app.is_none(),
        "another process of the same account is no app: it reaches only what a plain connection does"
    );
    assert_eq!(
        seat.admitted,
        tilo_api::daemon::admission::Admitted::Device,
        "the account is still the device's own"
    );
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "it stands in for the kernel's answer, which can fail"
)]
fn root_peer(_: &std::os::unix::net::UnixStream) -> io::Result<crate::seats::Peer> {
    Ok(crate::seats::Peer {
        uid: tilo_api::daemon::admission::ROOT,
        pid: None,
    })
}

/// Root acts as the device only under the system unit, where it says who signed in. A person's
/// own daemon that runs as root (a container's, a test sandbox's) is root's own: its connections
/// reach the person's services once they run, as its account's do anywhere.
#[test]
fn root_reaches_the_person_in_their_own_daemon_and_the_device_under_the_system_unit() {
    use io::{BufRead as _, Write as _};
    use tilo_api::daemon::admission::{Admission, ROOT};

    let served_as_root = |system: bool| -> String {
        let dir = tempfile::tempdir().unwrap();
        let keys = tilo_device_identity::IdentityPaths::under(dir.path().join("identity"));
        keys.ensure_directories().unwrap();
        let (key, _) = tilo_device_identity::persist::load_or_create_device_key(&keys).unwrap();
        let answers = crate::device::unclaimed::DeviceOnly::new(
            key,
            tilo_device_identity::login::Place::at(dir.path().join("login"), keys),
        );
        let admission: &'static Admission = Box::leak(Box::new(Admission::new(ROOT, system)));
        let native = std::sync::Arc::new(super::Native::new(answers.clone(), root_peer, admission));
        // The person's services run, answering as the workspace `home`.
        let frames = crate::device::local::Frames::of_the_device(
            answers.clone(),
            tilo_actions::remote::Caller::local_system(),
        );
        native.serve_the_person(super::Endpoint {
            session_factory: std::sync::Arc::new(move |_| {
                Ok(tilo_mcp::McpServer::for_agent(
                    answers.clone(),
                    String::new(),
                    "agent",
                    "",
                ))
            }),
            status: std::sync::Arc::new(|| super::Status {
                version: 1,
                pid: std::process::id(),
                workspace: "home".into(),
            }),
            search: std::sync::Arc::new(std::sync::OnceLock::new()),
            media: None,
            other_devices: None,
            agents: None,
            frames,
            to_agents: None,
            launch: None,
            connections: None,
            acting: None,
            device: None,
        });
        let socket = dir.path().join("native.sock");
        let listener = tilo_files::native::private::bind_socket(&socket).unwrap();
        {
            let native = std::sync::Arc::clone(&native);
            std::thread::spawn(move || native.accept(&listener));
        }
        let stream = std::os::unix::net::UnixStream::connect(&socket).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        writeln!(&stream, "{}", serde_json::json!({"native": "status"})).unwrap();
        let mut line = String::new();
        io::BufReader::new(stream)
            .read_line(&mut line)
            .expect("the daemon answers");
        let status: serde_json::Value = serde_json::from_str(&line).unwrap();
        status["workspace"].as_str().unwrap_or_default().to_owned()
    };

    assert_eq!(
        served_as_root(false),
        "home",
        "a person's own daemon running as root serves root the person's services"
    );
    assert_eq!(
        served_as_root(true),
        "",
        "under the system unit root is answered as the device, never the person"
    );
}

/// Under the system unit root asks where this computer enters its person's workspaces: a ticket
/// joined this computer to a person no account made it for, so its device is that person's, and
/// root acting as the device is told the entry the ticket's login left — what a staged server's
/// installer reads to hand its disk's recovery key over as root. An account that made the device's
/// person is the one it acts for, and root is told nothing of theirs.
#[test]
fn a_computer_a_ticket_joined_tells_root_where_it_enters() {
    use io::{BufRead as _, Write as _};
    use serde_json::{Value, json};
    use std::sync::atomic::Ordering;
    use tilo_api::daemon::admission::{Admission, ROOT};
    const TEST: &str = "daemon::tests::a_computer_a_ticket_joined_tells_root_where_it_enters";
    // The account this daemon and its person run as, and another account of the computer.
    let own = rustix::process::geteuid().as_raw();
    let ada = own + 1;

    // A process of its own, found here: this device's key is certified for the account's person.
    // A ticket then joins the computer to that person without an account making them, and writes
    // where it enters down, as a login does.
    let Some(_root) = crate::device::services::tests::isolated_root(TEST) else {
        return;
    };
    let profile = super::default_profile().unwrap();
    let keys = tilo_api::calls::device_keys();
    let person = tilo_device_identity::persist::read_public_key(&keys.user_pubkey).unwrap();
    let cert = tilo_device_identity::persist::read_device_cert(&keys.device_cert_for_user(&person))
        .unwrap();
    let workspace = tilo_server_protocol::servers::person_workspace_id(&person);
    let place = tilo_device_identity::login::Place::here(keys.clone()).unwrap();
    let entry = tilo_device_identity::login::Device {
        site: "https://tilo.test/".into(),
        host_origin: "https://eu1.tilo.test".into(),
        workspace: workspace.clone(),
        workspace_name: Some("Ada's".into()),
        agent: String::new(),
        cert: cert.clone(),
        server_cert: cert,
        server_address: None,
    };
    tilo_device_identity::login::file_entry(&place, &entry).unwrap();

    // The daemon serves the person the ticket joined, its device entering where the entry says.
    // Its person's part serving the device is when `account#who` answers where this computer
    // enters.
    let running = super::Running::start(&profile).unwrap();
    running
        .wait_for_person(Duration::from_secs(60))
        .expect("the person's services run");
    // The device is served from a moment after their services run, and `account#who` answers
    // where it enters from then on.
    let started = std::time::Instant::now();
    while crate::device::home().is_none() {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the person's part does not serve this device"
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    // This computer's endpoint under the system unit, admitting each connection by its uid.
    let admission: &'static Admission = Box::leak(Box::new(Admission::new(own, true)));
    let key = tilo_device_identity::persist::read_device_key(&keys.device_privkey).unwrap();
    let device = crate::device::unclaimed::DeviceOnly::at(key, place, profile.clone(), own);
    let native = std::sync::Arc::new(super::Native::new(device, test_peer, admission));
    let socket = profile.join("who.sock");
    let listener = tilo_files::native::private::bind_socket(&socket).unwrap();
    {
        let native = std::sync::Arc::clone(&native);
        std::thread::spawn(move || native.accept(&listener));
    }
    let who = |uid: u32| {
        PEER.store(uid, Ordering::SeqCst);
        let stream = std::os::unix::net::UnixStream::connect(&socket).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        writeln!(&stream, "{}", json!({"native": "account#who"})).unwrap();
        let mut line = String::new();
        io::BufReader::new(stream)
            .read_line(&mut line)
            .expect("the daemon answers");
        serde_json::from_str::<Value>(&line).unwrap()
    };

    // Root acts as the device, which is the person's: it is told where this computer enters.
    let answer = who(ROOT);
    assert_eq!(answer["person"], Value::Null, "root is no person: {answer}");
    assert_eq!(answer["claimed"], true, "{answer}");
    assert_eq!(
        answer["home"]["workspace"], workspace,
        "root is told where this computer enters: {answer}"
    );
    assert_eq!(answer["home"]["site"], entry.site, "{answer}");
    assert_eq!(answer["home"]["host_origin"], entry.host_origin, "{answer}");

    // An account that made the device's person acts for it, and root is told none of it.
    admission.founded_by(ada, person).unwrap();
    let answer = who(ROOT);
    assert_eq!(
        answer["home"],
        Value::Null,
        "an account made this computer's person: {answer}"
    );

    // The account that spent a ticket can check enrolment from an SSH
    // process. Only its linked desktop may read where the person enters.
    admission.adopted(ada, person).unwrap();
    let plain = who(ada);
    assert_eq!(plain["claimed"], true);
    assert_eq!(plain["person"], Value::Null);
    assert_eq!(plain["home"], Value::Null);
    running.stop().unwrap();
}

/// The account and process a test's next connection comes from, as the kernel reads them.
static KERNEL_UID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static KERNEL_PID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The kernel's answer for a connection's other end, as [`KERNEL_UID`] and [`KERNEL_PID`] stand
/// in for it: a test's next connection is the account and process they name.
#[expect(
    clippy::unnecessary_wraps,
    reason = "it stands in for the kernel's answer, which can fail"
)]
fn kernel_peer(_: &std::os::unix::net::UnixStream) -> io::Result<crate::seats::Peer> {
    use std::sync::atomic::Ordering;
    Ok(crate::seats::Peer {
        uid: KERNEL_UID.load(Ordering::SeqCst),
        pid: Some(KERNEL_PID.load(Ordering::SeqCst)),
    })
}

/// A person's own daemon in `dir`, serving their services as the workspace `home`, which serves
/// the account `own` as its person and no other: every connection is admitted as whoever
/// [`kernel_peer`] says is at its other end, and the process `launched` is followed as the app it
/// runs. The socket it answers on.
fn person_served_as_the_kernel_says(
    dir: &std::path::Path,
    launched: u32,
    own: u32,
) -> std::path::PathBuf {
    use tilo_api::daemon::admission::Admission;

    let keys = tilo_device_identity::IdentityPaths::under(dir.join("identity"));
    keys.ensure_directories().unwrap();
    let (key, _) = tilo_device_identity::persist::load_or_create_device_key(&keys).unwrap();
    let answers = crate::device::unclaimed::DeviceOnly::new(
        key,
        tilo_device_identity::login::Place::at(dir.join("login"), keys),
    );
    // A person's own daemon: it serves its own account and root, and no other.
    let admission: &'static Admission = Box::leak(Box::new(Admission::new(own, false)));
    let native = std::sync::Arc::new(super::Native::new(answers.clone(), kernel_peer, admission));
    // The person's services run, answering as the workspace `home`.
    let frames = crate::device::local::Frames::of_the_device(
        answers.clone(),
        tilo_actions::remote::Caller::local_system(),
    );
    native.serve_the_person(super::Endpoint {
        session_factory: std::sync::Arc::new(move |_| {
            Ok(tilo_mcp::McpServer::for_agent(
                answers.clone(),
                String::new(),
                "agent",
                "",
            ))
        }),
        status: std::sync::Arc::new(|| super::Status {
            version: 1,
            pid: std::process::id(),
            workspace: "home".into(),
        }),
        search: std::sync::Arc::new(std::sync::OnceLock::new()),
        media: None,
        other_devices: None,
        agents: None,
        frames,
        to_agents: None,
        launch: None,
        connections: None,
        acting: None,
        device: None,
    });
    // A process the daemon started is the app it runs.
    native
        .seats
        .follow_launches(std::sync::Arc::new(move |pid| {
            (pid == launched).then(|| {
                (
                    "so.tilo.notes".to_owned(),
                    "a-workspace".to_owned(),
                    crate::seats::ActsFor::App,
                )
            })
        }));
    let socket = dir.join("native.sock");
    let listener = tilo_files::native::private::bind_socket(&socket).unwrap();
    {
        let native = std::sync::Arc::clone(&native);
        std::thread::spawn(move || native.accept(&listener));
    }
    socket
}

/// One request on a connection of `uid`'s from process `pid`, and its answer.
fn asked_as(socket: &std::path::Path, uid: u32, pid: u32) -> serde_json::Value {
    use std::io::{BufRead as _, Write as _};
    use std::os::unix::net::UnixStream;
    use std::sync::atomic::Ordering;

    KERNEL_UID.store(uid, Ordering::SeqCst);
    KERNEL_PID.store(pid, Ordering::SeqCst);
    let stream = UnixStream::connect(socket).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    writeln!(&stream, "{}", serde_json::json!({"native": "status"})).unwrap();
    let mut line = String::new();
    io::BufReader::new(stream)
        .read_line(&mut line)
        .expect("the daemon answers");
    serde_json::from_str(&line).unwrap()
}

/// A connection to a person's own daemon is admitted as whoever the kernel says is at its other
/// end ([`crate::seats::Peer`]): the person's own account reaches their services, and another
/// account on the same computer is answered the device's own actions alone, never the person's.
/// A process the daemon started is the app it runs and is served that app's actions, never the
/// person's, whichever account it runs as.
#[test]
fn a_plain_socket_peer_is_the_person_only_from_the_persons_own_account() {
    let dir = tempfile::tempdir().unwrap();
    let launched = 424_242;
    let own = rustix::process::geteuid().as_raw();
    let socket = person_served_as_the_kernel_says(dir.path(), launched, own);
    let unrelated = 1_000_000;

    // The person's own account is the person: their services answer it.
    assert_eq!(
        asked_as(&socket, own, unrelated)["workspace"],
        "home",
        "the person's own account reaches their services"
    );
    // Another account on the same computer is answered the device's own actions alone.
    let stranger = own.wrapping_add(1);
    assert_eq!(
        asked_as(&socket, stranger, unrelated)["workspace"],
        "",
        "another account on the same computer is refused the person's services"
    );
    // A process the daemon started is the app it runs, and is served that app's actions alone.
    let app = asked_as(&socket, own, launched);
    assert_eq!(
        app["error"]["code"], "not_permitted",
        "an app's process is no person: {app}"
    );
    assert!(
        app["error"]["message"]
            .as_str()
            .is_some_and(|why| why.contains("apps' workspaces")),
        "the app's endpoint answers, not the person's: {app}"
    );
}

/// A program in the same process as a person's own daemon — a phone's app, which runs the daemon
/// beside its windows — reaches the person's account over the native endpoint as `tilo` does,
/// and is answered: the daemon founds their workspace on that first call, and the answer comes
/// back at once rather than waiting for the copy of the workspace the same process serves.
#[test]
fn a_client_in_the_persons_own_daemons_process_is_answered_at_once() {
    use std::os::unix::fs::DirBuilderExt as _;
    use std::time::Instant;

    let dir = tempfile::tempdir().unwrap();
    let private = |path: &std::path::Path| {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)
            .unwrap();
    };
    let (home, files, run) = (
        dir.path().join("home"),
        dir.path().join("files"),
        dir.path().join("run"),
    );
    for path in [
        home.clone(),
        files.join("data"),
        files.join("config"),
        files.join("state"),
        files.join("cache"),
        run.clone(),
    ] {
        private(&path);
    }
    let mut env = tilo_test_env::ScopedEnv::new();
    env.set("HOME", &home)
        .set("XDG_DATA_HOME", files.join("data"))
        .set("XDG_CONFIG_HOME", files.join("config"))
        .set("XDG_STATE_HOME", files.join("state"))
        .set("XDG_CACHE_HOME", files.join("cache"))
        .set("XDG_RUNTIME_DIR", &run)
        .set("TILO_IDENTITY_ROOT", files.join("data/tilo"))
        .set(tilo_identity::provisioning::FILE_SECRETS_ENV, "1")
        .remove("TILO_RUNTIME_PROFILE")
        .remove("CREDENTIALS_DIRECTORY");
    let profile = super::default_profile().unwrap();
    private(&profile);

    // This device's own account starts its person, and the daemon starts again to serve them, as
    // the phone's does.
    let running = super::Running::start(&profile).unwrap();
    tilo_api::daemon::this_computer()
        .unwrap()
        .found(&tilo_api::daemon::Founding::default())
        .expect("the device starts its person");
    running.stop().unwrap();
    let running = super::Running::start(&profile).unwrap();
    running
        .person
        .within(Duration::from_secs(120))
        .expect("the person's services start");

    // A client of this process, as the phone's app is, calls the person's account: the first
    // call founds their workspace, and is answered.
    let asked = Instant::now();
    let listed = {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime
            .block_on(async {
                let calls = tilo_api::calls::Calls::open(tilo_api::calls::Reach::default()).await?;
                calls.workspaces().await
            })
            .expect("the person's account is answered")
    };
    assert!(
        !listed.workspaces.is_empty(),
        "the person's workspace is listed: {listed:?}"
    );
    assert!(
        asked.elapsed() < Duration::from_secs(10),
        "the account is answered at once, not after a wait this process causes: {:?}",
        asked.elapsed()
    );

    running.stop().unwrap();
}

/// A profile's path is the person's state, which can be longer than a socket's address holds. A
/// named profile's daemon keeps its sockets in a short directory of its own, and the client
/// helper names that same directory, so finding a daemon and binding one agree.
#[test]
fn a_long_profile_path_keeps_its_sockets_where_every_client_finds_them() {
    let dir = tempfile::tempdir().unwrap();
    let profile = dir
        .path()
        .join("people")
        .join("a".repeat(90))
        .join("state")
        .join("server");
    std::fs::create_dir_all(&profile).unwrap();
    assert!(
        tilo_api::daemon::socket_fits(&profile.join(tilo_machine::DAEMON_NATIVE)).is_err(),
        "the test's profile is long enough that a socket cannot live in it"
    );
    let sockets = super::sockets_dir(&profile).unwrap();
    assert_ne!(sockets, profile, "{}", sockets.display());
    assert!(!sockets.starts_with(&profile), "{}", sockets.display());
    tilo_api::daemon::socket_fits(&sockets.join(tilo_machine::DAEMON_NATIVE)).unwrap();
    assert_eq!(
        tilo_api::daemon::profile_sockets(&profile).unwrap(),
        sockets,
        "the daemon and every client name one directory"
    );
}

/// A person's own daemon that started again, as a phone's does, answers the person's own account
/// as their device, and not as a question for another device of theirs to allow: the list of
/// their workspaces comes back from that daemon. A call that arrives before the person's part
/// runs waits for that part and is answered by the same daemon; it is never kept as an asked
/// record waiting on a device that keeps their root.
#[test]
fn a_restarted_daemons_own_account_lists_its_workspaces_without_asking() {
    use std::os::unix::fs::DirBuilderExt as _;
    use std::time::Instant;

    // The daemon's own account of what it did, when a failing run needs it.
    if let Ok(directives) = std::env::var("TILO_TEST_LOG") {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(tracing_subscriber::EnvFilter::new(directives))
            .with_test_writer()
            .try_init();
    }

    let dir = tempfile::tempdir().unwrap();
    let private = |path: &std::path::Path| {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)
            .unwrap();
    };
    let (home, files, run) = (
        dir.path().join("home"),
        dir.path().join("files"),
        dir.path().join("run"),
    );
    for path in [
        home.clone(),
        files.join("data"),
        files.join("config"),
        files.join("state"),
        files.join("cache"),
        run.clone(),
    ] {
        private(&path);
    }
    let mut env = tilo_test_env::ScopedEnv::new();
    env.set("HOME", &home)
        .set("XDG_DATA_HOME", files.join("data"))
        .set("XDG_CONFIG_HOME", files.join("config"))
        .set("XDG_STATE_HOME", files.join("state"))
        .set("XDG_CACHE_HOME", files.join("cache"))
        .set("XDG_RUNTIME_DIR", &run)
        .set("TILO_IDENTITY_ROOT", files.join("data/tilo"))
        .set(tilo_identity::provisioning::FILE_SECRETS_ENV, "1")
        .remove("TILO_RUNTIME_PROFILE")
        .remove("CREDENTIALS_DIRECTORY");
    let profile = super::default_profile().unwrap();
    private(&profile);

    // The device starts its person, and the daemon starts again to serve them, as the phone's
    // does after its own `found`.
    let mut device = crate::in_process::Device::start(&profile).unwrap();
    device.found().expect("the device starts its person");

    // Right away: the phone's view asks the daemon that just started again for the person's
    // workspaces, before the person's part has run. A call that comes before it waits for it;
    // what comes back must never be the wait for another device's approval.
    let deadline = Instant::now() + Duration::from_secs(60);
    let listed = loop {
        match device.devices() {
            Ok(devices) if !devices.workspaces.is_empty() => break devices,
            Ok(devices) => assert!(
                Instant::now() < deadline,
                "the person's own workspace is never listed: {devices:?}"
            ),
            Err(error) => {
                let said = format!("{error:#}");
                let awaiting = tilo_api::calls::Refusal::of(&error).is_some_and(|refusal| {
                    refusal.code() == tilo_actions::remote::AWAITING_APPROVAL
                }) || said.contains("Waiting for your approval");
                assert!(
                    !awaiting,
                    "the person's own account asked their own daemon and was told it waits for an \
                     approval: {said}"
                );
                assert!(
                    Instant::now() < deadline,
                    "the person's own account is never answered: {said}"
                );
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(
        listed.signed_in,
        "the phone is its new person's: {listed:?}"
    );
    device.stop().expect("the phone's daemon stops");
}

/// A daemon of the computer's binds its services' sockets in a directory only it may enter,
/// named for the account the person is, while its native endpoint stays in the directory every
/// account reaches: a broker's socket refuses one another account can read.
#[test]
fn a_system_daemons_services_are_the_accounts_and_its_native_endpoint_is_everyones() {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

    let directory = tempfile::tempdir().unwrap();
    let shared = directory.path().join("run");
    std::fs::create_dir(&shared).unwrap();
    std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o755)).unwrap();
    let native = shared.join(tilo_machine::DAEMON_NATIVE);

    // The daemon answers at its native endpoint before anyone signs in, and a founding then makes
    // the services' directory: the endpoint is still there, and still reached through the
    // directory every account may enter.
    let listener = std::os::unix::net::UnixListener::bind(&native).unwrap();
    let services = super::service_sockets_at(&shared, true, Some(1000)).unwrap();
    assert_eq!(
        services,
        shared.join("accounts/1000"),
        "the services are the account's own"
    );
    assert_eq!(
        std::fs::symlink_metadata(&shared).unwrap().mode() & 0o777,
        0o755,
        "making the services' directory left the native endpoint's directory as every account \
         reaches it"
    );
    std::os::unix::net::UnixStream::connect(&native).expect("an account reaches native.sock");
    drop(listener);
    let metadata = std::fs::symlink_metadata(&services).unwrap();
    assert_eq!(
        metadata.mode() & 0o777,
        0o700,
        "the services' directory is the daemon's alone: {:o}",
        metadata.mode() & 0o777
    );
    assert_eq!(
        metadata.uid(),
        rustix::process::geteuid().as_raw(),
        "the services' directory is the daemon's"
    );
    let named = super::Sockets::in_dir(&shared);
    assert_eq!(named.native, native, "every account reaches native.sock");
    for name in ["collab.sock", "identity.sock", "blobs.sock"] {
        assert_eq!(services.join(name).parent(), Some(services.as_path()));
        assert_ne!(
            shared.join(name),
            services.join(name),
            "the service socket stayed in the directory every account reaches"
        );
    }

    // One account's own daemon keeps its services beside its native endpoint. A daemon of the
    // computer's that serves a person no account of it made — a computer joined with a ticket —
    // keeps them below it too, in the device's own directory, never in the one every account
    // reaches: a broker refuses that one.
    assert_eq!(
        super::service_sockets_at(&shared, false, Some(1000)).unwrap(),
        shared
    );
    let device = super::service_sockets_at(&shared, true, None).unwrap();
    assert_eq!(device, shared.join("accounts/device"));
    let metadata = std::fs::symlink_metadata(&device).unwrap();
    assert_eq!(
        metadata.mode() & 0o777,
        0o700,
        "the joined person's services are the daemon's alone: {:o}",
        metadata.mode() & 0o777
    );
    assert_eq!(metadata.uid(), rustix::process::geteuid().as_raw());
}

/// A connection whose session cannot be made is told so within seconds: a daemon whose person's
/// part is not up never holds a caller unanswered.
#[test]
fn a_session_that_cannot_be_made_is_refused_within_seconds() {
    let started = std::time::Instant::now();
    let refused = super::admit_within::<crate::device::unclaimed::DeviceOnly>(|| {
        std::thread::sleep(std::time::Duration::from_secs(60));
        Err(std::io::Error::other("too late"))
    });
    let Err(refused) = refused else {
        panic!("a session that is not made is refused");
    };
    assert!(
        refused.to_string().contains("didn't answer in time"),
        "the refusal says why: {refused}"
    );
    assert!(
        started.elapsed() < std::time::Duration::from_secs(45),
        "the refusal came within its bound: {:?}",
        started.elapsed()
    );
}

/// A daemon of the computer's that no person's certificate names yet answers root's sign-in over
/// its native endpoint as one typed action, as `pam_tilo` says it; the account then founds its
/// person through the same endpoint, and root's next sign-in answers a person. An action that
/// needs a person before one exists is refused at once.
#[cfg(target_os = "linux")]
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "a sign-in, its founding link, a refusal, founding and the second sign-in, read top to bottom"
)]
fn an_unclaimed_system_daemon_answers_roots_sign_in_then_has_a_person() {
    use io::{BufRead as _, Write as _};
    use serde_json::{Value, json};
    use std::sync::atomic::Ordering;
    const DAEMON: u32 = 990;
    const ADA: u32 = 1000;

    let mut home = tilo_test_env::TestHome::new().unwrap();
    home.env()
        .set(tilo_identity::provisioning::FILE_SECRETS_ENV, "1");
    let root = home.root().to_owned();
    let keys = tilo_api::calls::device_keys();
    let (key, _) = tilo_device_identity::persist::load_or_create_device_key(&keys).unwrap();
    // The daemon signs as this device: it takes the key before founding a person for an account.
    let _key_taken = tilo_device_identity::persist::take_device_key(&keys).unwrap();
    let place = tilo_device_identity::login::Place::at(root.join("login"), keys);
    let admission: &'static tilo_api::daemon::admission::Admission = Box::leak(Box::new(
        tilo_api::daemon::admission::Admission::new(DAEMON, true),
    ));
    let answers = crate::device::unclaimed::DeviceOnly::at(key, place, root.clone(), DAEMON);
    let native = std::sync::Arc::new(super::Native::new(
        answers.clone(),
        founding_peer,
        admission,
    ));
    let sockets = root.join("sockets");
    std::fs::create_dir_all(&sockets).unwrap();
    let listener =
        tilo_files::native::private::bind_socket(&sockets.join(tilo_machine::DAEMON_NATIVE))
            .unwrap();
    {
        let native = std::sync::Arc::clone(&native);
        std::thread::spawn(move || native.accept(&listener));
    }
    let native_socket = sockets.join(tilo_machine::DAEMON_NATIVE);
    let ask = |uid: u32, request: Value| {
        FOUNDING_PEER.store(uid, Ordering::SeqCst);
        let stream = std::os::unix::net::UnixStream::connect(&native_socket).unwrap();
        // A request nothing answers fails here, rather than in a wait the walk would report.
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut writer = stream.try_clone().unwrap();
        writeln!(writer, "{request}").unwrap();
        let mut line = String::new();
        io::BufReader::new(stream)
            .read_line(&mut line)
            .expect("the daemon answers at once");
        serde_json::from_str::<Value>(&line).unwrap()
    };
    let call = |uid: u32, path: &str, args: Value| {
        let answer = ask(
            uid,
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {"name": "tilo_do", "arguments": {"path": path, "args": args}}}),
        );
        let text = answer["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        (answer["result"]["isError"] == true, text)
    };

    // An action that needs a person is refused at once, before any person exists.
    let started = std::time::Instant::now();
    let (refused, why) = call(0, "notes#create", json!({}));
    assert!(refused, "an action needing a person answered: {why}");
    assert!(
        why.contains("no person"),
        "the refusal says the device has no person: {why}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the refusal came at once: {:?}",
        started.elapsed()
    );

    // Root says the account signed in, as `pam_tilo` says it: one typed action over the native
    // endpoint, answered the same way by every caller. The account has no identity yet, so its
    // session is handed the connection it claims a founding link with.
    FOUNDING_PEER.store(0, Ordering::SeqCst);
    let (said, handed) = signed_in_handing(&native_socket, &json!({"uid": ADA}));
    assert_eq!(said["founding"], true, "a person is to be made: {said}");
    assert_eq!(
        said["shell"], true,
        "the account's session is handed its link: {said}"
    );
    assert!(
        said.get("token").is_none(),
        "no secret leaves the daemon: {said}"
    );

    // The account's session claims it: the daemon ties the link to this process, and answers
    // no link yet, as the person's services do not run.
    FOUNDING_PEER.store(ADA, Ordering::SeqCst);
    let (answer, _) = ask_handing(
        &native_socket,
        &json!({"native": "shells#link"}),
        Some(&handed.expect("the sign-in hands its session a connection")),
    );
    assert_eq!(answer["founding"], true, "{answer}");
    assert_eq!(answer["shell"], false, "{answer}");

    // A founding link reaches what makes or joins its person, and nothing else of the computer:
    // another action is refused, saying what this session may do until it has one.
    let (refused, why) = call(ADA, "devices#renewCertificates", json!({}));
    assert!(refused, "a founding link asked beyond its setup: {why}");
    assert!(
        why.contains("may make one or join one"),
        "the refusal says what a founding session does: {why}"
    );

    // The account's session founds its person through the same endpoint, and the person's part
    // starts behind the call as the daemon starts it: the founding is answered once their
    // services run, so it waits for the part while it comes up.
    let (failed, said) = std::thread::scope(|scope| {
        let founding = scope.spawn(|| call(ADA, "devices#found", json!({})));
        // The person's services run, as the daemon starts them behind the founding call.
        let frames = crate::device::local::Frames::of_the_device(
            answers.clone(),
            tilo_actions::remote::Caller::local_system(),
        );
        native.serve_the_person(super::Endpoint {
            session_factory: std::sync::Arc::new(move |_| {
                Ok(tilo_mcp::McpServer::for_agent(
                    answers.clone(),
                    String::new(),
                    "agent",
                    "",
                ))
            }),
            status: std::sync::Arc::new(|| super::Status {
                version: 1,
                pid: std::process::id(),
                workspace: "home".into(),
            }),
            search: std::sync::Arc::new(std::sync::OnceLock::new()),
            media: None,
            other_devices: None,
            agents: None,
            frames,
            to_agents: None,
            launch: None,
            connections: None,
            acting: None,
            device: None,
        });
        founding.join().expect("the founding call answered")
    });
    assert!(!failed, "the account founded its person: {said}");
    // The same seat acts as the person now, over the link it made them with and with no new
    // sign-in: a call of the person's is no longer held to the setup's reach.
    let (_, why) = call(ADA, "devices#renewCertificates", json!({}));
    assert!(
        !why.contains("may make one or join one"),
        "the session that made the person is still held to its setup: {why}"
    );
    // Another account of the computer, which the device does not serve, changes no person here.
    let (refused, why) = call(ADA + 1, "devices#setProfile", json!({"name": "Mallory"}));
    assert!(
        refused,
        "an account the device does not serve named a person: {why}"
    );
    // The same seat certifies the key its person's root made it, with no new sign-in: the seat
    // is that person's from now on.
    let (failed, said) = call(ADA, "seats#certified", json!({}));
    assert!(!failed, "the session certified its person's key: {said}");
    let who = ask(ADA, json!({"native": "account#who"}));
    assert_eq!(
        who["person"].as_str().map(str::len),
        Some(64),
        "the session that made the person acts as them: {who}"
    );

    // Root says it signed in again, and the daemon answers the person, not a second founding.
    let (failed, said) = call(0, "seats#signed-in", json!({"uid": ADA}));
    assert!(!failed, "{said}");
    assert!(
        said.contains("\"person\""),
        "the sign-in answers the person: {said}"
    );
    assert!(
        !said.contains("\"founding\":true"),
        "the person is made already: {said}"
    );
}

/// The connection a sign-in hands its session claims that account's own person's link, once and
/// from that account alone, and the seat that made the person links again; another account's
/// seat or another start of a pid is refused.
#[cfg(target_os = "linux")]
#[allow(
    clippy::too_many_lines,
    reason = "one sign-in's whole walk: what it is answered, the link it makes and the seat it becomes"
)]
#[test]
fn a_sign_ins_connection_claims_its_own_persons_link_and_the_seat_that_made_them_links() {
    use serde_json::json;
    use std::sync::Arc;
    use std::sync::atomic::Ordering;
    let founded = founded_daemon(false);
    let sign_in = || {
        FOUNDING_PEER.store(0, Ordering::SeqCst);
        signed_in_handing(&founded.socket, &json!({"uid": founded.uid}))
    };
    let claim = |uid: u32, shown: &std::os::fd::OwnedFd| {
        FOUNDING_PEER.store(uid, Ordering::SeqCst);
        ask_handing(
            &founded.socket,
            &json!({"native": "shells#link"}),
            Some(shown),
        )
    };
    // A start that failed is replaced by the part that runs now.
    founded
        .native
        .seats
        .did_not_start("the first start failed".to_owned());
    let other = Arc::new(Linked::default());
    other.person([0x52; 32]);
    founded.native.seats.serve(Arc::clone(&other) as _);
    // The account is handed a connection for the link it starts, and never a secret: not the
    // daemon's, nor the other person's part's.
    let (answered, handed) = sign_in();
    assert!(
        answered.get("token").is_none() && !answered.to_string().contains(&hex::encode([7u8; 32])),
        "a sign-in's answer names a secret: {answered}"
    );
    let handed = handed.expect("the sign-in hands its session a connection");
    // That connection is this account's alone: another account showing it is refused, so it can
    // never make a link as another person, and it stays this account's.
    let (refused_elsewhere, fd) = claim(founded.uid + 1, &handed);
    assert!(
        refused_elsewhere["error"]
            .as_str()
            .is_some_and(|why| why.contains("account that signed in"))
            && fd.is_none(),
        "another account claims this account's sign-in: {refused_elsewhere}"
    );
    // Claimed by its own account while another person's part serves, it waits for the services
    // that serve this account's own person, and links as that person, never as the part serving
    // then ([0x52; 32]).
    let (socket, uid) = (founded.socket.clone(), founded.uid);
    let shown = handed.try_clone().unwrap();
    let claiming = std::thread::spawn(move || {
        FOUNDING_PEER.store(uid, Ordering::SeqCst);
        ask_handing(&socket, &json!({"native": "shells#link"}), Some(&shown))
    });
    let serving = Arc::new(Linked::default());
    serving.person(founded.person);
    founded.native.seats.serve(Arc::clone(&serving) as _);
    let (linked, link) = claiming.join().expect("the claim answers");
    assert!(
        linked["error"].is_null() && link.is_some(),
        "the account's own sign-in links its seat: {linked}"
    );
    let who = founding_ask(
        founded.uid,
        &founded.socket,
        &json!({"native": "account#who"}),
    );
    assert_eq!(
        who["person"].as_str(),
        Some(hex::encode(founded.person).as_str()),
        "the link is this account's own person: {who}"
    );
    // It is spent as it links: showing it again makes no second seat.
    let (spent, fd) = claim(founded.uid, &handed);
    assert!(
        spent["error"]
            .as_str()
            .is_some_and(|why| why.contains("no connection a sign-in handed"))
            && fd.is_none(),
        "a sign-in links once: {spent}"
    );
    let (_, handed) = sign_in();
    let handed = handed.expect("a sign-in hands its session a connection");
    let linked = founding_ask(
        founded.uid,
        &founded.socket,
        &json!({"native": "shells#link"}),
    );
    assert!(
        linked["error"].is_null(),
        "the seat that made the person: {linked}"
    );
    // Another account's program, with no seat record, is refused, the sign-in's connection or
    // not: a_founding_link_is_never_an_apps_or_another_programs.
    let (refused, fd) = claim(1001, &handed);
    assert!(
        refused["error"]
            .as_str()
            .is_some_and(|w| w.contains("account that signed in"))
            && fd.is_none(),
        "{refused}"
    );
    let (pid, person) = (std::process::id(), hex::encode(founded.person));
    let record = founded
        .home
        .root()
        .join("seats")
        .join(format!("1001-{pid}.json"));
    std::fs::write(
        &record,
        format!("{{\"uid\":1001,\"pid\":{pid},\"start\":0,\"person\":\"{person}\"}}"),
    )
    .unwrap();
    let stale = founding_ask(1001, &founded.socket, &json!({"native": "shells#link"}));
    assert!(
        stale["error"]
            .as_str()
            .is_some_and(|w| w.contains("no seat")),
        "{stale}"
    );
}

/// An action the device does not answer itself is answered by its person's part, not refused as
/// one this computer offers not at all: asked on the device's own endpoint while that part runs,
/// the person's tree answers it for the seat their shell linked, as the connection that reached
/// it a moment later would be.
#[test]
fn a_device_action_that_needs_the_person_is_answered_by_their_part() {
    use crate::seats::{Seat, Seated, Seats};
    use std::sync::Arc;
    use tilo_actions::remote::{ActionProvider as _, Caller, ReceiptStatus};
    use tilo_api::daemon::admission::{Admission, Admitted};

    let Some(_root) = crate::device::services::tests::isolated_root(
        "daemon::tests::a_device_action_that_needs_the_person_is_answered_by_their_part",
    ) else {
        return;
    };
    let profile = super::default_profile().unwrap();
    let mut device = crate::in_process::Device::start(&profile).unwrap();
    // This computer starts its person, and the daemon starts again to serve them: their part runs.
    device.found().expect("the device starts its person");
    let session = device
        .services(Duration::from_secs(30))
        .expect("the person's part serves");
    let keys = tilo_api::calls::device_keys();
    let key = tilo_device_identity::persist::read_device_key(&keys.device_privkey)
        .expect("the device key its daemon took");
    let answers = crate::device::unclaimed::DeviceOnly::at(
        key,
        tilo_device_identity::login::Place::here(keys).expect("this computer's login"),
        profile,
        crate::device::services::this_account_uid(),
    );
    assert!(
        answers.claimed(),
        "the person's certificate names this device's key"
    );
    // As the daemon hands the part over once it starts, for the seat its person's shell linked:
    // the one connection of their account that is the person's own act.
    answers.serving(&session);
    let own = crate::device::services::this_account_uid();
    let admission: &'static Admission = Box::leak(Box::new(Admission::new(own, false)));
    let seats = Arc::new(Seats::new(admission, answers.clone(), founding_peer));
    let linked = Seated::new(
        Seat {
            uid: own,
            pid: None,
            pin: None,
            admitted: Admitted::Device,
            account: Admitted::Device,
            app: None,
            founding: false,
            linked: true,
        },
        seats,
    );
    // `devices#identities` is the person's to ask: the device's own actions answer it not.
    let request = crate::device::test_support::invoke_json(
        tilo_device_identity::login::PROVIDER,
        tilo_device_identity::login::RESOURCE,
        tilo_device_identity::login::IDENTITIES,
        serde_json::Map::new(),
    );
    // The endpoint takes every connection as the program it is, the person's own seat included:
    // what it hands on carries that program, and is answered as theirs.
    let person = crate::device::services::device_person().expect("the device holds its person");
    let answered = answers
        .seated(linked)
        .invoke(
            &Caller::local_person(hex::encode(person)).from_program("tilo"),
            request,
        )
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten();
    assert!(
        matches!(
            answered,
            Some(Ok(ref receipt)) if matches!(receipt.status, ReceiptStatus::Completed { .. })
        ),
        "the person's part answers what the device does not: {answered:?}"
    );
    device.stop().expect("the device's daemon stops");
}

/// The session a sign-in answered a founding link is the one process the daemon tied the link to:
/// an app the account runs, and any other program of theirs, is not that session. Neither claims
/// the sign-in's connection, and neither makes a person.
#[cfg(target_os = "linux")]
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "a sign-in, an app's try, the session's link and another program's, read top to bottom"
)]
fn a_founding_link_is_never_an_apps_or_another_programs() {
    use io::{BufRead as _, Write as _};
    use serde_json::{Value, json};
    use std::sync::atomic::{AtomicU32, Ordering};
    use tilo_api::daemon::admission::Admission;

    /// The account the next connection comes from.
    static UID: AtomicU32 = AtomicU32::new(0);
    /// The process the next connection comes from.
    static PID: AtomicU32 = AtomicU32::new(0);
    #[expect(
        clippy::unnecessary_wraps,
        reason = "it stands in for the kernel's answer, which can fail"
    )]
    fn peer(_: &std::os::unix::net::UnixStream) -> io::Result<crate::seats::Peer> {
        Ok(crate::seats::Peer {
            uid: UID.load(Ordering::SeqCst),
            pid: Some(PID.load(Ordering::SeqCst)),
        })
    }
    const ROOT: u32 = 0;
    const DAEMON: u32 = 990;
    const ADA: u32 = 1000;
    const SESSION: u32 = 40_001;
    const APP: u32 = 40_002;
    const PROGRAM: u32 = 40_003;

    let mut home = tilo_test_env::TestHome::new().unwrap();
    home.env()
        .set(tilo_identity::provisioning::FILE_SECRETS_ENV, "1");
    let root = home.root().to_owned();
    let keys = tilo_api::calls::device_keys();
    let (key, _) = tilo_device_identity::persist::load_or_create_device_key(&keys).unwrap();
    let place = tilo_device_identity::login::Place::at(root.join("login"), keys);
    let admission: &'static Admission = Box::leak(Box::new(Admission::new(DAEMON, true)));
    let answers = crate::device::unclaimed::DeviceOnly::at(key, place, root.clone(), DAEMON);
    let native = std::sync::Arc::new(super::Native::new(answers, peer, admission));
    // The process at `APP` is one the daemon started, as an app of Ada's.
    native.seats.follow_launches(std::sync::Arc::new(|pid| {
        (pid == APP).then(|| {
            (
                "so.tilo.notes".to_owned(),
                "a-workspace".to_owned(),
                crate::seats::ActsFor::App,
            )
        })
    }));
    // The app's connection is served as the app: the seats answer the link it asks, which is no
    // session's, and the device's own actions answer what it asks of them.
    let app_answers = std::sync::Arc::clone(&native);
    native.serve_apps(Box::new(move |stream, slot, seated, _app| {
        let (first, rest, descriptors) = super::first_line(&stream, Vec::new())?;
        let asks = serde_json::from_slice::<Value>(first.strip_suffix(b"\n").unwrap_or(&first))
            .is_ok_and(|request| super::Seats::asks(&request));
        if asks {
            super::serve_the_read_seat(&stream, &seated, first, rest, descriptors);
            return Ok(());
        }
        // The device's own actions answer it, on a thread of its own as the app's connection is
        // served.
        let answers = std::sync::Arc::clone(&app_answers);
        std::thread::spawn(move || {
            let _slot = slot;
            answers.device_answered(stream, &seated, (first, rest, descriptors));
        });
        Ok(())
    }));
    let sockets = root.join("sockets");
    std::fs::create_dir_all(&sockets).unwrap();
    let listener =
        tilo_files::native::private::bind_socket(&sockets.join(tilo_machine::DAEMON_NATIVE))
            .unwrap();
    {
        let native = std::sync::Arc::clone(&native);
        std::thread::spawn(move || native.accept(&listener));
    }
    let native_socket = sockets.join(tilo_machine::DAEMON_NATIVE);
    let ask = |uid: u32, pid: u32, request: Value| {
        UID.store(uid, Ordering::SeqCst);
        PID.store(pid, Ordering::SeqCst);
        let stream = std::os::unix::net::UnixStream::connect(&native_socket).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut writer = stream.try_clone().unwrap();
        writeln!(writer, "{request}").unwrap();
        let mut line = String::new();
        io::BufReader::new(stream)
            .read_line(&mut line)
            .expect("the daemon answers");
        serde_json::from_str::<Value>(&line).unwrap()
    };
    let call = |uid: u32, pid: u32, path: &str| {
        let answer = ask(
            uid,
            pid,
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {"name": "tilo_do", "arguments": {"path": path, "args": {}}}}),
        );
        let text = answer["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        (answer["result"]["isError"] == true, text)
    };

    // Root says Ada signed in with no identity yet: her session is handed the connection it
    // claims its founding link with.
    let from = |uid: u32, pid: u32| {
        UID.store(uid, Ordering::SeqCst);
        PID.store(pid, Ordering::SeqCst);
    };
    from(ROOT, SESSION);
    let (_, handed) = signed_in_handing(&native_socket, &json!({"uid": ADA}));
    let handed = handed.expect("the sign-in hands her session a connection");

    // An app of the account's showing it gets no founding link, and makes no person.
    from(ADA, APP);
    let (theirs, fd) = ask_handing(
        &native_socket,
        &json!({"native": "shells#link"}),
        Some(&handed),
    );
    assert!(
        theirs["error"].as_str().is_some_and(|why| {
            why.contains("an app is no session") || why.contains("account that signed in")
        }) && fd.is_none(),
        "an app claims no founding link: {theirs}"
    );
    let (refused, why) = call(ADA, APP, "devices#found");
    assert!(refused, "an app made a person: {why}");

    // The session claims the link the app could not, with the connection its sign-in handed it.
    from(ADA, SESSION);
    let (linked, _) = ask_handing(
        &native_socket,
        &json!({"native": "shells#link"}),
        Some(&handed),
    );
    assert_eq!(linked["founding"], true, "{linked}");

    // Another program of the account has no link, and makes no person.
    let theirs = ask(ADA, PROGRAM, json!({"native": "shells#link"}));
    assert!(
        theirs["error"].is_string(),
        "another program is no seat a link was admitted for: {theirs}"
    );
    let (refused, why) = call(ADA, PROGRAM, "devices#found");
    assert!(refused, "another program made a person: {why}");
}

/// A system daemon whose account set the person up: a session signed in, redeemed its founding
/// link, founded the person and certified the key this computer made its account, all before the
/// person's services started. The link it asks for is the one that waits for them.
#[cfg(target_os = "linux")]
struct Founded {
    native: std::sync::Arc<super::Native>,
    answers: crate::device::unclaimed::DeviceOnly,
    socket: std::path::PathBuf,
    uid: u32,
    person: [u8; 32],
    home: tilo_test_env::TestHome,
    _key: tilo_device_identity::persist::DeviceKeyLock,
}

/// One request on the native endpoint, from the account `uid`, as the daemon answers it: no
/// descriptor rides with it.
#[cfg(target_os = "linux")]
#[track_caller]
fn founding_ask(
    uid: u32,
    socket: &std::path::Path,
    request: &serde_json::Value,
) -> serde_json::Value {
    use io::{BufRead as _, Write as _};
    use std::sync::atomic::Ordering;
    FOUNDING_PEER.store(uid, Ordering::SeqCst);
    let stream = std::os::unix::net::UnixStream::connect(socket).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    let mut writer = stream.try_clone().unwrap();
    writeln!(writer, "{request}").unwrap();
    let mut line = String::new();
    io::BufReader::new(stream)
        .read_line(&mut line)
        .expect("the daemon answers");
    serde_json::from_str(&line).unwrap()
}

/// What a test asks the device's own actions as one typed call, waiting on it within the time its
/// connection reads: a founding call is answered once the person's services run.
#[cfg(target_os = "linux")]
fn founding_call(uid: u32, socket: &std::path::Path, path: &str) -> serde_json::Value {
    founding_ask(
        uid,
        socket,
        &serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "tilo_do", "arguments": {
                "path": path, "args": {}, "wait_ms": 25_000}}}),
    )
}

#[cfg(target_os = "linux")]
fn founded_daemon(certified: bool) -> Founded {
    use serde_json::json;
    const DAEMON: u32 = 990;
    const ADA: u32 = 1000;

    let mut home = tilo_test_env::TestHome::new().unwrap();
    home.env()
        .set(tilo_identity::provisioning::FILE_SECRETS_ENV, "1");
    let root = home.root().to_owned();
    let keys = tilo_api::calls::device_keys();
    let (key, _) = tilo_device_identity::persist::load_or_create_device_key(&keys).unwrap();
    let key_taken = tilo_device_identity::persist::take_device_key(&keys).unwrap();
    let place = tilo_device_identity::login::Place::at(root.join("login"), keys);
    let admission: &'static tilo_api::daemon::admission::Admission = Box::leak(Box::new(
        tilo_api::daemon::admission::Admission::new(DAEMON, true),
    ));
    let answers = crate::device::unclaimed::DeviceOnly::at(key, place, root.clone(), DAEMON);
    // The daemon's other half, which this fixture stands in for: this computer's person's services
    // run, as they do once a daemon starts serving them. A founding call is answered when they do.
    answers.founding_record().person_serves();
    let native = std::sync::Arc::new(super::Native::new(
        answers.clone(),
        founding_peer,
        admission,
    ));
    let sockets = root.join("sockets");
    std::fs::create_dir_all(&sockets).unwrap();
    let listener =
        tilo_files::native::private::bind_socket(&sockets.join(tilo_machine::DAEMON_NATIVE))
            .unwrap();
    {
        let native = std::sync::Arc::clone(&native);
        std::thread::spawn(move || native.accept(&listener));
    }
    let socket = sockets.join(tilo_machine::DAEMON_NATIVE);
    // Root says Ada's account signed in with no identity: her session is handed the connection it
    // claims its founding link with.
    FOUNDING_PEER.store(0, std::sync::atomic::Ordering::SeqCst);
    let (_, handed) = signed_in_handing(&socket, &json!({"uid": ADA}));
    FOUNDING_PEER.store(ADA, std::sync::atomic::Ordering::SeqCst);
    let (linked, _) = ask_handing(
        &socket,
        &json!({"native": "shells#link"}),
        Some(&handed.expect("the sign-in hands her session a connection")),
    );
    assert_eq!(linked["founding"], true, "{linked}");
    // The session founds its person, and certifies the key this computer made its account.
    let mut actions = vec!["devices#found"];
    if certified {
        actions.push("seats#certified");
    }
    for action in actions {
        let answer = founding_call(ADA, &socket, action);
        assert_ne!(answer["result"]["isError"], true, "{action}: {answer}");
    }
    let who = founding_ask(ADA, &socket, &json!({"native": "account#who"}));
    let person = who["person"]
        .as_str()
        .expect("the session that made the person acts as them");
    let person = hex::decode(person)
        .ok()
        .and_then(|person| <[u8; 32]>::try_from(person).ok())
        .expect("the person is their root key");
    Founded {
        native,
        answers,
        socket,
        uid: ADA,
        person,
        home,
        _key: key_taken,
    }
}

/// The person's part has not started — its start waits out what the network answers, a relay's net
/// report among it — and `account#who` is answered while it has not: the seats answer who a
/// connection is, never behind the person's part. A session asking who the account is to this
/// computer has its answer in a moment, rather than reading the end of a fixed wait as "this
/// account's identity was not made on this computer".
#[cfg(target_os = "linux")]
#[test]
fn who_answers_while_the_persons_part_has_not_started() {
    use serde_json::json;
    use std::sync::atomic::Ordering;

    let founded = founded_daemon(true);
    FOUNDING_PEER.store(founded.uid, Ordering::SeqCst);
    let asked = std::time::Instant::now();
    let who = founding_ask(
        founded.uid,
        &founded.socket,
        &json!({"native": "account#who"}),
    );
    let waited = asked.elapsed();
    assert_eq!(who["person"], json!(hex::encode(founded.person)), "{who}");
    assert!(
        waited < Duration::from_secs(5),
        "the daemon answered who only once the person's part was waited for: {waited:?}"
    );
}

/// A caller that follows a call this device took is recognised by the request it sends, not by a
/// look at the socket a moment after it opens: one whose request arrives in two parts, the second
/// later than a look would wait, is still a follow, and is answered rather than refused as a
/// connection the person's part has not taken.
#[cfg(target_os = "linux")]
#[test]
fn a_follow_that_arrives_in_two_parts_is_still_recognised() {
    use io::{BufRead as _, Write as _};
    use serde_json::json;
    use std::sync::atomic::Ordering;

    let founded = founded_daemon(true);
    FOUNDING_PEER.store(founded.uid, Ordering::SeqCst);
    let stream = std::os::unix::net::UnixStream::connect(&founded.socket).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut writer = stream.try_clone().unwrap();
    let invocation = tilo_actions::InvocationId::new().0.to_string();
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "tilo_do",
            "arguments": {"path": "devices#info", "args": {},
                "invocation_id": invocation, "wait_ms": 100},
            "_meta": {"so.tilo.mcp": {"structured": true}}},
    })
    .to_string();
    // The first part names the call's action alone; the invocation it follows comes with the
    // second, later than a second-long look at the socket would have waited.
    let at = request
        .find("\"invocation_id\"")
        .expect("the request names the invocation it follows");
    let (head, tail) = request.split_at(at);
    write!(writer, "{head}").unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    writeln!(writer, "{tail}").unwrap();
    let mut line = String::new();
    io::BufReader::new(stream)
        .read_line(&mut line)
        .expect("the device answers the follow it was sent");
    let answer: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_ne!(
        answer["result"]["isError"], true,
        "a follow read whole is answered, not refused: {answer}"
    );
    assert_eq!(
        answer["result"]["structuredContent"]["status"], "ok",
        "the call it follows is answered: {answer}"
    );
    assert!(
        !line.contains("isn't ready for its person yet"),
        "the follow was refused as a connection the person's part had not taken: {answer}"
    );
}

/// A founding link's ask that arrives in two parts still reaches the device's own actions, never
/// the person's part: the connection's first message is read, and the split, later than a look at
/// the socket would wait, changes nothing. What the person's part answers is not the device's, so
/// an ask that reached it is answered as taken, never with what the device says.
#[cfg(target_os = "linux")]
#[test]
fn a_founding_links_ask_that_arrives_in_two_parts_reaches_the_device() {
    use io::{BufRead as _, Write as _};
    use serde_json::json;
    use std::sync::atomic::Ordering;

    let founded = founded_daemon(true);
    FOUNDING_PEER.store(founded.uid, Ordering::SeqCst);
    let frames = crate::device::local::Frames::of_the_device(
        founded.answers.clone(),
        tilo_actions::remote::Caller::local_system(),
    );
    founded.native.serve_the_person(super::Endpoint {
        session_factory: std::sync::Arc::new(|_| {
            Ok(tilo_mcp::McpServer::for_agent(
                PageHost::default(),
                String::new(),
                "agent",
                "",
            ))
        }),
        status: std::sync::Arc::new(|| super::Status {
            version: 1,
            pid: std::process::id(),
            workspace: "home".into(),
        }),
        search: std::sync::Arc::new(std::sync::OnceLock::new()),
        media: None,
        other_devices: None,
        agents: None,
        frames,
        to_agents: None,
        launch: None,
        connections: None,
        acting: None,
        device: None,
    });
    let stream = std::os::unix::net::UnixStream::connect(&founded.socket).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut writer = stream.try_clone().unwrap();
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "tilo_do",
            "arguments": {"path": "devices#info", "args": {}, "wait_ms": 100},
            "_meta": {"so.tilo.mcp": {"structured": true}}},
    })
    .to_string();
    // The first part stops before the path it asks is whole; the rest comes later than a
    // second-long look at the socket would have waited.
    let at = request
        .find("\"path\"")
        .expect("the request names the path it asks");
    let (head, tail) = request.split_at(at);
    write!(writer, "{head}").unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    writeln!(writer, "{tail}").unwrap();
    let mut line = String::new();
    io::BufReader::new(stream)
        .read_line(&mut line)
        .expect("the device answers the ask it was sent");
    let answer: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(
        answer["result"]["structuredContent"]["status"], "ok",
        "the device's own actions answered the founding link's ask: {answer}"
    );
}

/// The account and process a program's connection comes from in
/// [`a_programs_ask_what_the_device_is_reaches_the_device_not_an_agents_key`], apart from
/// [`FOUNDING_PEER`]: this test's own, so another test's sign-in is never taken for its own.
static PROGRAM_UID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// The process, when the test names one: `0` for the kernel's, as this test's session is.
static PROGRAM_PID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn programs_peer(stream: &std::os::unix::net::UnixStream) -> io::Result<crate::seats::Peer> {
    let process = PROGRAM_PID.load(std::sync::atomic::Ordering::SeqCst);
    let pid = if process == 0 {
        crate::seats::peer_of(stream)?.pid
    } else {
        Some(process)
    };
    Ok(crate::seats::Peer {
        uid: PROGRAM_UID.load(std::sync::atomic::Ordering::SeqCst),
        pid,
    })
}

/// One request on the native endpoint at `socket`, from the account `uid` and the process this
/// test named last, as the daemon answers it.
#[track_caller]
fn program_ask(
    uid: u32,
    socket: &std::path::Path,
    request: &serde_json::Value,
) -> serde_json::Value {
    use io::{BufRead as _, Write as _};
    use std::sync::atomic::Ordering;
    PROGRAM_UID.store(uid, Ordering::SeqCst);
    let stream = std::os::unix::net::UnixStream::connect(socket).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    writeln!(&stream, "{request}").unwrap();
    let mut line = String::new();
    io::BufReader::new(stream)
        .read_line(&mut line)
        .expect("the daemon answers");
    serde_json::from_str(&line).unwrap()
}

/// A service of the device's asks what this device is before it acts: the files mount learns
/// which key its certificate must name, so it can mount the workspace as the device. The
/// person's MCP endpoint admits every client it serves as an agent under a key only their root
/// certifies — a computer that joined with a ticket keeps none — so the device's own program
/// asking the device about itself there is refused for a key it never needed. The device
/// answers what it is itself, whichever seat asks.
#[cfg(target_os = "linux")]
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one sign-in, one mount's ask and one refusal, read top to bottom"
)]
fn a_programs_ask_what_the_device_is_reaches_the_device_not_an_agents_key() {
    use serde_json::json;
    use std::sync::atomic::Ordering;

    const DAEMON: u32 = 991;
    const ADA: u32 = 1001;
    const PROGRAM: u32 = 30_001;

    let mut home = tilo_test_env::TestHome::new().unwrap();
    home.env()
        .set(tilo_identity::provisioning::FILE_SECRETS_ENV, "1");
    let root = home.root().to_owned();
    let keys = tilo_api::calls::device_keys();
    let (key, _) = tilo_device_identity::persist::load_or_create_device_key(&keys).unwrap();
    let device = key.verifying_key().to_bytes();
    let key_taken = tilo_device_identity::persist::take_device_key(&keys).unwrap();
    let place = tilo_device_identity::login::Place::at(root.join("login"), keys);
    let admission: &'static tilo_api::daemon::admission::Admission = Box::leak(Box::new(
        tilo_api::daemon::admission::Admission::new(DAEMON, true),
    ));
    let answers = crate::device::unclaimed::DeviceOnly::at(key, place, root.clone(), DAEMON);
    answers.founding_record().person_serves();
    // The setup is the session's own: its connections come from this process, as the link's.
    PROGRAM_PID.store(0, Ordering::SeqCst);
    let native = std::sync::Arc::new(super::Native::new(
        answers.clone(),
        programs_peer,
        admission,
    ));
    let sockets = root.join("sockets");
    std::fs::create_dir_all(&sockets).unwrap();
    let listener =
        tilo_files::native::private::bind_socket(&sockets.join(tilo_machine::DAEMON_NATIVE))
            .unwrap();
    {
        let native = std::sync::Arc::clone(&native);
        std::thread::spawn(move || native.accept(&listener));
    }
    let socket = sockets.join(tilo_machine::DAEMON_NATIVE);
    // Root says Ada's account signed in with no identity: her session is handed the connection
    // it claims the founding link with, claims it, and makes her.
    PROGRAM_UID.store(0, Ordering::SeqCst);
    let (_, handed) = signed_in_handing(&socket, &json!({"uid": ADA}));
    PROGRAM_UID.store(ADA, Ordering::SeqCst);
    let (linked, _) = ask_handing(
        &socket,
        &json!({"native": "shells#link"}),
        Some(&handed.expect("the sign-in hands her session a connection")),
    );
    assert_eq!(linked["founding"], true, "{linked}");
    let made = program_ask(
        ADA,
        &socket,
        &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "tilo_do",
                "arguments": {"path": "devices#found", "args": {}, "wait_ms": 25_000}}}),
    );
    assert_ne!(
        made["result"]["isError"], true,
        "the person is made: {made}"
    );

    // The person's part serves as a computer that keeps no root of theirs serves: every MCP
    // client of it is admitted as an agent whose key no root here certifies.
    let frames = crate::device::local::Frames::of_the_device(
        answers,
        tilo_actions::remote::Caller::local_system(),
    );
    native.serve_the_person(super::Endpoint {
        session_factory: std::sync::Arc::new(|_| -> io::Result<tilo_mcp::McpServer<PageHost>> {
            Err(io::Error::other(
                "this computer keeps no root of this person's, so it cannot certify a key for \
                 their agent",
            ))
        }),
        status: std::sync::Arc::new(|| super::Status {
            version: 1,
            pid: std::process::id(),
            workspace: "home".into(),
        }),
        search: std::sync::Arc::new(std::sync::OnceLock::new()),
        media: None,
        other_devices: None,
        agents: None,
        frames,
        to_agents: None,
        launch: None,
        connections: None,
        acting: None,
        device: None,
    });

    // The device's own account, as its files daemon runs: its own program, not the session the
    // link was made for, asking which device it is.
    PROGRAM_PID.store(PROGRAM, Ordering::SeqCst);
    let answer = program_ask(
        DAEMON,
        &socket,
        &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "tilo_do",
                "arguments": {"path": "devices#info", "args": {}, "wait_ms": 25_000},
                "_meta": {"so.tilo.mcp": {"structured": true}}}}),
    );
    let text = answer["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    assert_ne!(
        answer["result"]["isError"], true,
        "the device answers what it is, with no agent's key: {answer}"
    );
    assert_eq!(
        answer["result"]["structuredContent"]["status"], "ok",
        "the device's own action answered: {answer}"
    );
    assert_eq!(
        answer["result"]["structuredContent"]["result"]["device"],
        hex::encode(device),
        "the device says which it is, as the mount reads it: {answer}"
    );
    assert!(
        text.contains(&hex::encode(device)),
        "the device says which it is, as the mount reads it: {answer}"
    );

    // What the device is is all the device answers: the same program's call into the workspace
    // is the person's, and a computer that keeps no root of theirs says so in words rather
    // than opening a path to what the mount reaches by its grants alone.
    let refused = program_ask(
        DAEMON,
        &socket,
        &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "tilo_do",
                "arguments": {"path": "notes#create", "args": {"title": "a note"}}}}),
    );
    assert_eq!(
        refused["result"]["isError"], true,
        "a program of the account reads no workspace where the device keeps no root: {refused}"
    );
    let why = refused["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    assert!(
        why.contains("keeps no root of this person's"),
        "the refusal says why in words: {refused}"
    );
    drop(key_taken);
}

/// A link is asked while the person's services start, as a sign-in as the computer boots asks
/// one: the daemon holds that one request, without refusing it or holding anything else, and
/// answers it once they run, in the person's seat.
#[cfg(target_os = "linux")]
#[test]
fn a_shell_link_asked_while_the_persons_services_start_is_answered_once_they_run() {
    use io::Write as _;
    use serde_json::json;
    use std::sync::atomic::Ordering;

    let founded = founded_daemon(true);
    FOUNDING_PEER.store(founded.uid, Ordering::SeqCst);
    let stream = std::os::unix::net::UnixStream::connect(&founded.socket).unwrap();
    let mut writer = stream.try_clone().unwrap();
    writeln!(writer, "{}", json!({"native": "shells#link"})).unwrap();
    let (asked, answer) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = asked.send(runtime_portal::fd_transport::recv_with_fd(&stream));
    });
    assert!(
        answer.recv_timeout(Duration::from_millis(300)).is_err(),
        "the link is not refused while the person's services start"
    );

    // Their services come up, and the link the request waited for is made.
    let shells = std::sync::Arc::new(Linked::default());
    shells.person(founded.person);
    founded
        .native
        .seats
        .serve(std::sync::Arc::clone(&shells) as _);
    let (said, link) = tilo_test_env::recv("the link's answer", &answer)
        .expect("the daemon answers the link it held");
    let answer: serde_json::Value = serde_json::from_slice(&said).unwrap();
    assert_eq!(answer["shell"], true, "{answer}");
    assert!(answer["error"].is_null(), "{answer}");
    shells.reaches(link.expect("the link is handed with its answer"));
    let who = founding_ask(
        founded.uid,
        &founded.socket,
        &json!({"native": "account#who"}),
    );
    assert_eq!(
        who["person"],
        json!(hex::encode(founded.person)),
        "the seat acts as the person its link was made for: {who}"
    );
}

/// The person's services that do not start answer the link that waited for them with their own
/// failure, so the screen that says Tilo did not start says what kept it from starting.
#[cfg(target_os = "linux")]
#[test]
fn a_shell_link_whose_persons_services_did_not_start_answers_why() {
    use io::Write as _;
    use serde_json::json;
    use std::sync::atomic::Ordering;

    let founded = founded_daemon(true);
    FOUNDING_PEER.store(founded.uid, Ordering::SeqCst);
    let stream = std::os::unix::net::UnixStream::connect(&founded.socket).unwrap();
    let mut writer = stream.try_clone().unwrap();
    writeln!(writer, "{}", json!({"native": "shells#link"})).unwrap();
    let (asked, answer) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = asked.send(runtime_portal::fd_transport::recv_with_fd(&stream));
    });
    assert!(
        answer.recv_timeout(Duration::from_millis(300)).is_err(),
        "the link waits for the person's services"
    );

    founded.native.seats.did_not_start(
        "this computer's person's services did not start: the device's store could not be opened"
            .to_owned(),
    );
    let (said, link) = tilo_test_env::recv("the link's answer", &answer)
        .expect("the daemon answers the link it held");
    let answer: serde_json::Value = serde_json::from_slice(&said).unwrap();
    assert!(link.is_none(), "no link is handed: {answer}");
    let why = answer["error"]
        .as_str()
        .expect("the link is answered why it is not made");
    assert!(
        why.contains("the device's store could not be opened"),
        "the answer is the failure's own: {why}"
    );
}

/// A computer whose person's part cannot start at all — the store their workspaces are kept in
/// cannot be opened — answers the shell link that waited for it with that failure: a real daemon
/// starts, its part fails, and the seat that asked before asks again on the next start.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "a first start that founds the person, the store it cannot open, and the next start's link, read top to bottom"
)]
fn a_shell_link_answers_why_the_persons_part_did_not_start() {
    use io::{BufRead as _, Write as _};
    use serde_json::json;
    use std::os::unix::fs::DirBuilderExt as _;

    let dir = tempfile::tempdir().unwrap();
    let private = |path: &std::path::Path| {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)
            .unwrap();
    };
    let (home, run, profile) = (
        dir.path().join("home"),
        dir.path().join("run"),
        dir.path().join("profile"),
    );
    for path in [&home, &run, &profile] {
        private(path);
    }
    let mut env = tilo_test_env::ScopedEnv::new();
    env.set("HOME", &home)
        .set("XDG_RUNTIME_DIR", &run)
        .set("TILO_IDENTITY_ROOT", dir.path().join("identity"))
        .remove("CREDENTIALS_DIRECTORY")
        .remove("TILO_RUNTIME_PROFILE");
    // One request on the daemon's own endpoint, from this process, answered on a line.
    let ask = |socket: &std::path::Path, request: &serde_json::Value| {
        let stream = std::os::unix::net::UnixStream::connect(socket).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(60)))
            .unwrap();
        writeln!(&stream, "{request}").unwrap();
        let mut line = String::new();
        io::BufReader::new(stream).read_line(&mut line).unwrap();
        serde_json::from_str::<serde_json::Value>(&line).unwrap()
    };

    // A first start founds this computer's person, as its first boot does, and stops: what they
    // read and write is kept for the start that follows.
    let first = super::Running::start(&profile).unwrap();
    let socket = first.native_socket().to_owned();
    let found = ask(
        &socket,
        &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "tilo_do", "arguments": {
                "path": "devices#found", "wait_ms": 55_000}}}),
    );
    assert_ne!(found["result"]["isError"], true, "{found}");
    let who = ask(&socket, &json!({"native": "account#who"}));
    let person = who["person"]
        .as_str()
        .expect("the account that founded the person acts as them")
        .to_owned();
    first.stop().unwrap();
    // The seat this process held a link on before the daemon restarted: what a session asks with
    // again once its link ended.
    let uid = rustix::process::geteuid().as_raw();
    let pid = std::process::id();
    // SAFETY: pidfd_open takes a pid and flags and returns a new descriptor or -1.
    let pidfd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    let pidfd = i32::try_from(pidfd)
        .ok()
        .filter(|fd| *fd >= 0)
        .expect("pidfd_open");
    // SAFETY: pidfd_open returned a new descriptor nothing else owns.
    let pidfd = unsafe { <std::os::fd::OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(pidfd) };
    let this = tilo_socket::peer::Pinned::from_pidfd(pidfd).unwrap();
    let process = this.process().expect("this kernel names a process");
    let seats = profile.join("seats");
    std::fs::create_dir_all(&seats).unwrap();
    let record = json!({"uid": uid, "pid": pid, "process": process, "person": person});
    tilo_files::native::atomic::write_private(
        &seats.join(format!("{uid}-{pid}.json")),
        record.to_string().as_bytes(),
    )
    .unwrap();
    // The store this device keeps its workspaces in cannot be opened: where its directory belongs
    // stands a file, as a disk damaged or restored over it leaves.
    let store = tilo_device_identity::login::Place::here(tilo_api::calls::device_keys())
        .unwrap()
        .dir()
        .join("own");
    match std::fs::remove_dir_all(&store) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => panic!("the store this device keeps: {error}"),
    }
    std::fs::write(&store, b"").unwrap();

    // Its person's part cannot start, and the link asked while it would have is answered that
    // failure rather than held for a part that will not come.
    let second = super::Running::start(&profile).unwrap();
    let socket = second.native_socket().to_owned();
    let stream = std::os::unix::net::UnixStream::connect(&socket).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(60)))
        .unwrap();
    writeln!(&stream, "{}", json!({"native": "shells#link"})).unwrap();
    let (said, link) =
        runtime_portal::fd_transport::recv_with_fd(&stream).expect("the daemon answers the link");
    let answer: serde_json::Value = serde_json::from_slice(&said).unwrap();
    assert!(link.is_none(), "no link is handed: {answer}");
    let why = answer["error"]
        .as_str()
        .expect("the link is answered why it is not made");
    assert!(
        why.contains("did not start"),
        "the answer says the person's services did not start: {why}"
    );
    assert!(
        why.contains("this device's workspace service"),
        "the answer is the daemon's own words for the store it could not open: {why}"
    );
    assert!(
        !why.contains("ask again in a moment"),
        "the link is not told to ask again: {why}"
    );
    // What waits for the person's services in this process (a phone's view of its device) is
    // told the same failure at once, never left to wait out its time.
    let waited = std::time::Instant::now();
    let Err(refused) = second.services(Duration::from_secs(600)) else {
        panic!("the person's services that did not start are not handed out");
    };
    assert!(
        waited.elapsed() < Duration::from_secs(60),
        "the wait ended with the failure, not its time: {refused}"
    );
    assert!(
        refused
            .to_string()
            .contains("this device's workspace service"),
        "the wait is told the failure's own words: {refused}"
    );
    let ended = second
        .stop()
        .expect_err("the daemon ends when its person's part cannot start");
    assert!(
        format!("{ended}").contains("this device's workspace service"),
        "its end says which store could not be opened: {ended}"
    );
}

/// This computer signs in as someone else while one of its person's calls runs: that call hears
/// its own answer however long it takes, a call asked meanwhile is told at once that the computer
/// signed in as someone else, and once the part ends none of its connections reaches the part of
/// the person it signed in as. That part's calls come only on connections of its own.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one sign-in as another person, from the call in flight to the next person's part, \
              read top to bottom"
)]
fn a_sign_in_as_someone_else_answers_the_calls_in_flight_and_hands_nothing_on() {
    use io::{BufRead as _, Write as _};
    use std::sync::{Arc, Mutex, atomic::Ordering};
    use tilo_actions::remote::TestProvider;
    use tilo_actions::remote::{
        ActionCallError, Caller, InvokeArgument, ReceiptStatus, RemoteActionFrame,
        RemoteActionMessage, pending,
    };
    use tilo_api::daemon::admission::Admission;
    // The person's own account, which their daemon runs as.
    const DAEMON: u32 = 990;

    let dir = tempfile::tempdir().unwrap();
    let keys = tilo_device_identity::IdentityPaths::under(dir.path().join("identity"));
    keys.ensure_directories().unwrap();
    let (key, _) = tilo_device_identity::persist::load_or_create_device_key(&keys).unwrap();
    let answers = crate::device::unclaimed::DeviceOnly::new(
        key,
        tilo_device_identity::login::Place::at(dir.path().join("login"), keys),
    );
    let admission: &'static Admission = Box::leak(Box::new(Admission::new(DAEMON, true)));
    let native = Arc::new(super::Native::new(answers.clone(), test_peer, admission));

    // A part of `person`'s, answering their calls with `provider` and holding its connections
    // in `connections`.
    let part = |person: &'static str,
                provider: &Arc<TestProvider>,
                connections: &Arc<super::Connections>| {
        let provider = Arc::clone(provider);
        let answers = answers.clone();
        super::Endpoint {
            session_factory: Arc::new(move |_| {
                Ok(tilo_mcp::McpServer::for_agent(
                    answers.clone(),
                    String::new(),
                    "agent",
                    "",
                ))
            }),
            status: Arc::new(|| super::Status {
                version: 1,
                pid: std::process::id(),
                workspace: "home".into(),
            }),
            search: Arc::new(std::sync::OnceLock::new()),
            media: None,
            other_devices: None,
            agents: None,
            frames: crate::device::local::Frames::new(move |_| {
                Ok((
                    Arc::clone(&provider)
                        as Arc<dyn tilo_actions::remote::ActionProvider + Send + Sync>,
                    Caller::local_person(person),
                ))
            }),
            to_agents: None,
            launch: None,
            connections: Some(Arc::clone(connections)),
            acting: None,
            device: None,
        }
    };

    // Ada's call runs until the test lets it finish.
    let (running, ran) = std::sync::mpsc::channel();
    let ada = Arc::new({
        let running = Mutex::new(running);
        TestProvider::new().answering(move |_, request| {
            let (completer, answer) = pending();
            running
                .lock()
                .unwrap()
                .send((completer, request.invocation))
                .unwrap();
            answer
        })
    });
    let adas = Arc::new(super::Connections::default());
    native.serve_the_person(part("ada", &ada, &adas));
    native.seats.serve(Arc::new(Linked::default()));
    let socket = dir.path().join("native.sock");
    let listener = tilo_files::native::private::bind_socket(&socket).unwrap();
    {
        let native = Arc::clone(&native);
        std::thread::spawn(move || native.accept(&listener));
    }

    let call = |path: &str| {
        let mut request = crate::device::test_support::invoke_action(
            "test",
            "workspaces",
            path,
            InvokeArgument::default(),
        );
        request.wait_ms = Some(30_000);
        let mut line = RemoteActionFrame::new(RemoteActionMessage::Invoke(request.clone()))
            .encode()
            .unwrap();
        line.push(b'\n');
        (request.invocation, line)
    };
    let connect = || {
        PEER.store(DAEMON, Ordering::SeqCst);
        let stream = std::os::unix::net::UnixStream::connect(&socket).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        let read = io::BufReader::new(stream.try_clone().unwrap());
        (stream, read)
    };
    let answer = |read: &mut io::BufReader<std::os::unix::net::UnixStream>| {
        let mut line = String::new();
        read.read_line(&mut line)
            .expect("the call is answered on the connection it was made on");
        match RemoteActionFrame::decode(line.as_bytes()).unwrap().message {
            RemoteActionMessage::Receipt(receipt) => (receipt.invocation, receipt.status),
            other => panic!("a receipt answers the call: {other:?}"),
        }
    };

    let (stream, mut read) = connect();
    let (long, line) = call("create");
    (&stream).write_all(&line).unwrap();
    let (completer, invocation) = ran.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(invocation, long);

    // The computer signs in as someone else: Ada's part takes no new call from now on, and ends
    // once every call it took was answered, however long that takes.
    let finishing = {
        let adas = Arc::clone(&adas);
        std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_time()
                .build()
                .unwrap()
                .block_on(adas.finish(ActionCallError::unavailable(
                    "this computer signed in as someone else",
                )));
        })
    };
    while tilo_action_line_serve::Ending::ending(&*adas).is_none() {
        std::thread::sleep(Duration::from_millis(5));
    }
    let refused_why = |status: &ReceiptStatus| {
        matches!(
            status,
            ReceiptStatus::Rejected {
                error: ActionCallError::Unavailable { reason }
            } if reason == "this computer signed in as someone else"
        )
    };
    // A call asked now, on the same connection or a new one, is told why at once, never run.
    let (asked, line) = call("list");
    (&stream).write_all(&line).unwrap();
    let (answered, status) = answer(&mut read);
    assert_eq!(answered, asked);
    assert!(refused_why(&status), "{status:?}");
    let (other, mut other_read) = connect();
    let (asked, line) = call("list");
    (&other).write_all(&line).unwrap();
    let (answered, status) = answer(&mut other_read);
    assert_eq!(answered, asked);
    assert!(refused_why(&status), "{status:?}");
    assert!(
        ran.try_recv().is_err(),
        "a call asked as the part ends is never run by it"
    );

    // The call in flight runs as long as it runs, and hears its own answer.
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        !finishing.is_finished(),
        "the part ends before its call in flight is answered"
    );
    completer.complete(Ok(tilo_actions::remote::InvocationReceipt {
        invocation: long,
        status: ReceiptStatus::Completed {
            output: tilo_actions::ActionOutput::default(),
        },
    }));
    let (answered, status) = answer(&mut read);
    assert_eq!(answered, long);
    assert!(
        matches!(status, ReceiptStatus::Completed { .. }),
        "{status:?}"
    );
    finishing.join().unwrap();

    // Ada's part ends: its connections close, and none of them is served by the next part.
    native.forget_the_person();
    assert_eq!(adas.end(), 2, "both of Ada's connections are closed");
    let bea = Arc::new(TestProvider::new());
    native.serve_the_person(part("bea", &bea, &Arc::new(super::Connections::default())));
    let (_, line) = call("list");
    let _ = (&stream).write_all(&line);
    let mut rest = String::new();
    assert!(
        matches!(read.read_line(&mut rest), Ok(0) | Err(_)),
        "Ada's connection reaches the next part: {rest}"
    );
    assert!(
        bea.asked().is_empty(),
        "the next part was asked on a connection of Ada's"
    );

    // A connection of its own reaches the part the computer signed in as.
    let (stream, mut read) = connect();
    let (asked, line) = call("list");
    (&stream).write_all(&line).unwrap();
    let (answered, status) = answer(&mut read);
    assert_eq!(answered, asked);
    assert!(
        matches!(status, ReceiptStatus::Completed { .. }),
        "{status:?}"
    );
    assert_eq!(bea.asked().len(), 1);
}

/// A connection whose first line is an action frame far larger than a request line (a package
/// file's piece, uploaded to the workspace) has the whole frame read as its first line: cut
/// short, it reads as no frame and its caller waits on an answer that is never sent.
#[cfg(unix)]
#[test]
fn a_first_line_as_long_as_a_frame_is_read_whole() {
    use std::io::Write as _;
    let (ours, mut theirs) = tilo_socket::pair().unwrap();
    let long = 512 * 1024;
    let writing = std::thread::spawn(move || {
        let mut line = vec![b'a'; long];
        line.push(b'\n');
        theirs.write_all(&line).unwrap();
        theirs.write_all(b"after").unwrap();
    });
    let (first, _rest, _descriptors) = super::first_line(&ours, Vec::new()).unwrap();
    writing.join().unwrap();
    assert_eq!(first.len(), long + 1);
    assert_eq!(first.last(), Some(&b'\n'));
}

/// The shell the daemon starts draws with the machine's drivers, and keeps its own shader cache:
/// a cache path the daemon's user was given is not one the person's session can write, and a
/// shader that cannot be cached is compiled in the frame that first draws with it.
#[cfg(target_os = "linux")]
#[test]
fn the_shell_keeps_the_daemons_driver_but_not_the_cache_it_names() {
    use std::ffi::OsStr;
    for driver in [
        "VK_DRIVER_FILES",
        "VK_ICD_FILENAMES",
        "LIBGL_ALWAYS_SOFTWARE",
        "GALLIUM_DRIVER",
        "MESA_SHADER_CACHE_DISABLE",
        "WGPU_BACKEND",
    ] {
        assert!(
            super::shell_keeps_from_the_daemon(OsStr::new(driver)),
            "{driver} is how the daemon's display draws, and its shell must too"
        );
    }
    for cache in [
        "MESA_SHADER_CACHE_DIR",
        "MESA_DISK_CACHE_SINGLE_FILE",
        "MESA_DISK_CACHE_MULTI_FILE",
        "MESA_DISK_CACHE_DATABASE",
        "MESA_DISK_CACHE_READ_ONLY_FOZ_DBS_DYNAMIC_LIST",
    ] {
        assert!(
            !super::shell_keeps_from_the_daemon(OsStr::new(cache)),
            "{cache} names a cache the person's session keeps for itself"
        );
    }
}

/// A person who signs in again on a computer they founded is answered by root's own `tilo do`,
/// which asks the seats on the device's own endpoint in no workspace: root is no person here and
/// has no workspace of theirs to list.
#[cfg(target_os = "linux")]
#[test]
fn roots_command_answers_the_sign_in_a_person_makes_again() {
    use std::sync::atomic::Ordering;

    let founded = founded_daemon(true);
    // The endpoint where this computer's programs find its daemon, as root's command does.
    let here = tilo_api::daemon::this_computer().unwrap().native();
    std::fs::create_dir_all(here.parent().unwrap()).unwrap();
    let listener = tilo_files::native::private::bind_socket(&here).unwrap();
    {
        let native = std::sync::Arc::clone(&founded.native);
        std::thread::spawn(move || native.accept(&listener));
    }
    // Root's own command opens its calls as the device, and the sign-in the person makes again
    // is answered with who they are.
    FOUNDING_PEER.store(0, Ordering::SeqCst);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let signed = runtime
        .block_on(async {
            let calls = tilo_api::calls::Calls::open(tilo_api::calls::Reach::default()).await?;
            calls
                .start_waiting(
                    None,
                    "seats#signed-in",
                    &serde_json::json!({"uid": founded.uid}),
                    "seats#signed-in",
                    tilo_api::calls::WAIT_MS,
                )
                .await
        })
        .expect("root's sign-in again is answered");
    let said = signed.to_string();
    assert!(
        said.contains(&hex::encode(founded.person)),
        "the sign-in answers the person: {said}"
    );
    assert!(
        !said.contains("\"founding\":true"),
        "the person is made already: {said}"
    );
}

/// A program of the person's account that connected to the computer's daemon as it started,
/// before it had its person (its files service), was answered by the device's own actions. Once
/// the computer has its person, that connection is told to connect again, so the endpoint admits
/// it afresh; one opened since is refused the person's actions on the device's own endpoint.
#[test]
fn a_connection_from_before_the_person_is_told_to_connect_again() {
    use crate::seats::{Seat, Seated, Seats};
    use tilo_actions::remote::{
        ActionCallError, ActionProvider as _, Caller, InvokeRequest, ReceiptStatus,
        RemoteActionTarget,
    };
    use tilo_api::daemon::admission::{Admission, Admitted};

    let Some(_root) = crate::device::services::tests::isolated_root(
        "daemon::tests::a_connection_from_before_the_person_is_told_to_connect_again",
    ) else {
        return;
    };
    let profile = super::default_profile().unwrap();
    // The device's own actions as its daemon answers them from boot, before it starts its person.
    let keys = tilo_api::calls::device_keys();
    let (key, _) = tilo_device_identity::persist::load_or_create_device_key(&keys).unwrap();
    let answers = crate::device::unclaimed::DeviceOnly::at(
        key,
        tilo_device_identity::login::Place::here(keys).expect("this computer's login"),
        profile.clone(),
        crate::device::services::this_account_uid(),
    );
    assert!(
        !answers.claimed(),
        "no person's certificate names this computer yet"
    );
    // The computer's daemon, and a program of an account on it.
    let admission: &'static Admission = Box::leak(Box::new(Admission::new(990, true)));
    let seats = std::sync::Arc::new(Seats::new(admission, answers.clone(), founding_peer));
    let program = Seated::new(
        Seat {
            uid: 1000,
            pid: None,
            pin: None,
            admitted: Admitted::Stranger,
            account: Admitted::Stranger,
            app: None,
            founding: false,
            linked: false,
        },
        seats,
    );
    let ask = |answers: &crate::device::unclaimed::DeviceOnly| {
        let request = InvokeRequest::plain(
            RemoteActionTarget {
                provider: tilo_api::account::PROVIDER.into(),
                address: tilo_actions::ActionAddress::new(tilo_api::account::WORKSPACES, "list"),
            },
            serde_json::Map::new(),
        );
        answers
            .invoke(&Caller::local_person(""), request)
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .expect("the device answers")
            .and_then(|receipt| match receipt.status {
                ReceiptStatus::Rejected { error } => Err(error),
                _ => Ok(receipt),
            })
            .expect_err("the device's own actions list no person's workspaces")
    };
    let early = answers.seated(program.clone());
    let before = ask(&early);
    assert!(
        before.to_string().contains("no person yet"),
        "a computer with no person says so: {before}"
    );

    let mut device = crate::in_process::Device::start(&profile).unwrap();
    device.found().expect("the device starts its person");
    assert!(
        answers.claimed(),
        "the person's certificate names this computer"
    );

    let after = ask(&early);
    assert!(
        matches!(&after, ActionCallError::Unavailable { reason }
            if reason == crate::device::unclaimed::PERSON_SINCE),
        "the connection from before the person is told to connect again: {after:?}"
    );
    let since = ask(&answers.seated(program));
    assert!(
        matches!(&since, ActionCallError::Refused { reason }
            if reason.contains("which this endpoint does not serve")),
        "one opened since is refused on the device's own endpoint: {since:?}"
    );
    device.stop().expect("the device's daemon stops");
}

/// A program of the person's own account that dialled the computer's endpoint itself is refused
/// the person's workspaces, however the account signed in: on the system's daemon only a path the
/// person's shell set up reaches them, and the connection this program made is none. The files
/// service reaches them the other way, handed over by the session it starts, so this is the
/// refusal the device's endpoint keeps for every program no seat handed over.
#[test]
fn an_accounts_program_the_shell_did_not_hand_over_is_refused_the_persons_workspaces() {
    use crate::seats::{Seat, Seated, Seats};
    use tilo_actions::remote::{
        ActionCallError, ActionProvider as _, Caller, InvokeRequest, ReceiptStatus,
        RemoteActionTarget,
    };
    use tilo_api::daemon::admission::{Admission, Admitted, ROOT};

    let Some(_root) = crate::device::services::tests::isolated_root(
        "daemon::tests::an_accounts_program_the_shell_did_not_hand_over_is_refused_the_persons_workspaces",
    ) else {
        return;
    };
    let profile = super::default_profile().unwrap();
    let keys = tilo_api::calls::device_keys();
    let (key, _) = tilo_device_identity::persist::load_or_create_device_key(&keys).unwrap();
    let answers = crate::device::unclaimed::DeviceOnly::at(
        key,
        tilo_device_identity::login::Place::here(keys).expect("this computer's login"),
        profile.clone(),
        crate::device::services::this_account_uid(),
    );
    let mut device = crate::in_process::Device::start(&profile).unwrap();
    device.found().expect("the device starts its person");
    let person = answers
        .person()
        .expect("the person's certificate names this computer");
    // The account is signed in as the person: the refusal is not one about who signed in.
    let admission: &'static Admission = Box::leak(Box::new(Admission::new(990, true)));
    admission.signed_in(ROOT, 1000, person).unwrap();
    assert_eq!(admission.admit(1000), Admitted::Person(person));
    let seats = std::sync::Arc::new(Seats::new(admission, answers.clone(), founding_peer));
    // The connection the program dialled: its account, with no shell link and no app behind it,
    // which the system daemon withholds from the person's endpoint.
    let program = Seated::new(
        Seat {
            uid: 1000,
            pid: Some(4242),
            pin: None,
            admitted: Admitted::Stranger,
            account: Admitted::Person(person),
            app: None,
            founding: false,
            linked: false,
        },
        seats,
    );
    let request = InvokeRequest::plain(
        RemoteActionTarget {
            provider: tilo_api::account::PROVIDER.into(),
            address: tilo_actions::ActionAddress::new(tilo_api::account::WORKSPACES, "list"),
        },
        serde_json::Map::new(),
    );
    let refused = answers
        .seated(program)
        .invoke(&Caller::local_person(""), request)
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the device answers")
        .and_then(|receipt| match receipt.status {
            ReceiptStatus::Rejected { error } => Err(error),
            _ => Ok(receipt),
        })
        .expect_err("the device's own actions list no program's person's workspaces");
    assert!(
        matches!(&refused, ActionCallError::Refused { reason }
            if reason.contains("which this endpoint does not serve")),
        "the unhanded program is refused the person's workspaces: {refused:?}"
    );
    device.stop().expect("the device's daemon stops");
}

/// A daemon serves for as long as nobody tells it to stop: the bound a stop has starts with the
/// stop. A daemon whose serving thread outlived the bound of a stop nobody told used to end as one
/// that would not stop, taking every session it served with it.
#[test]
fn a_daemon_serves_past_a_stops_bound_until_told_and_then_stops_within_it() {
    use std::time::Instant;
    let takes = Duration::from_millis(50);

    // Untold, it is waited for as long as it serves; it ends by itself when another takes the
    // device over.
    let stop = crate::device::serve::Stop::default();
    let serving = std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(400));
        Ok(())
    });
    let began = Instant::now();
    super::joined(serving, &stop, takes).expect("a daemon nobody told to stop is not stopping");
    assert!(began.elapsed() >= Duration::from_millis(400));

    // Told, it ends within the bound.
    let stop = crate::device::serve::Stop::default();
    let told = stop.clone();
    let serving = std::thread::spawn(move || {
        while !told.wait(Duration::from_secs(60)) {}
        Ok(())
    });
    let teller = stop.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        teller.tell();
    });
    super::joined(serving, &stop, takes).expect("a daemon told to stop that stopped");

    // Told and still serving after the bound, it is reported with the step it was in.
    let stop = crate::device::serve::Stop::default();
    stop.waiting_on("serving this device");
    let (keep, kept) = std::sync::mpsc::channel::<()>();
    let serving = std::thread::spawn(move || {
        let _ = kept.recv();
        Ok(())
    });
    stop.tell();
    let error = super::joined(serving, &stop, takes).expect_err("a daemon that did not stop");
    assert!(error.to_string().contains("serving this device"), "{error}");
    drop(keep);
}

const NATIVE_PART_TEST: &str =
    "daemon::tests::a_native_parts_link_is_served_as_its_package_and_reaches_no_account";

/// A launch a session asked for: the person's own launch of `app` in `workspace`, with no
/// window and no agent behind it.
fn a_launch(app: &str, workspace: &str) -> tilo_app_host::shell::AdmittedLaunch {
    tilo_app_host::shell::AdmittedLaunch {
        app: app.to_owned(),
        workspace: workspace.to_owned(),
        window: None,
        windowless: false,
        member: None,
    }
}

/// A package's native part's link, served as `launch` names it: the held end a test speaks as
/// the part over. A launch of `None` serves the link with nothing behind it.
fn served_native_part(
    daemon: &std::sync::Arc<Daemon>,
    launch: Option<&tilo_app_host::shell::AdmittedLaunch>,
) -> std::sync::Arc<tilo_action_line::LineClient> {
    let (served, held) = std::os::unix::net::UnixStream::pair().unwrap();
    served.set_nonblocking(true).unwrap();
    super::serve_native_part(daemon, launch, served).unwrap();
    std::sync::Arc::new(tilo_action_line::LineClient::of_stream(held).unwrap())
}

/// Ask `read` over `line` as a native part does: the part names nobody on its link, and the
/// device decides the read from the launch the link belongs to.
fn part_read(
    line: &std::sync::Arc<tilo_action_line::LineClient>,
    read: tilo_actions::remote::ResourceReadRequest,
) -> Result<String, tilo_actions::remote::ActionCallError> {
    use tilo_actions::remote::{Caller, RemoteActionMessage, ResourceReads as _};
    let caller = Caller::local_person("").in_workspace(&read.workspace);
    let answer = futures::executor::block_on(tilo_test_env::within(
        "the part's read",
        std::sync::Arc::clone(line).answer_read(&caller, 0, read),
    ));
    match answer {
        RemoteActionMessage::ResourceReading { result, .. } => result,
        other => Err(tilo_actions::remote::ActionCallError::Unavailable {
            reason: format!("the device answered a read with {other:?}"),
        }),
    }
}

/// A package's native part's link, handed over as the session's runtime took it (non-blocking),
/// is served as the package: its asks are answered, and it reaches no more than the package
/// does. The person's account, which answers as their own key, refuses it by the package's name.
#[test]
fn a_native_parts_link_is_served_as_its_package_and_reaches_no_account() {
    use crate::RuntimeServices as _;
    use std::time::Instant;
    use tilo_actions::remote::{
        ActionCallError, ActionProvider as _, Caller, InvokeRequest, ReceiptStatus,
    };
    const PART: &str = "com.example.shapes";
    let Some(root) = crate::device::services::tests::isolated_root(NATIVE_PART_TEST) else {
        return;
    };
    let daemon = std::sync::Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().expect("the person's workspace");
    let launch = a_launch(PART, &workspace);
    let line = served_native_part(&daemon, Some(&launch));
    // The part names nobody: the link says whose it is.
    let caller = Caller::local_person("").in_workspace(&workspace);
    let deadline = Instant::now() + tilo_test_env::hang_bound();
    let status = loop {
        let ask = InvokeRequest::at_path("account/workspaces#list", serde_json::Map::new());
        match line
            .invoke(&caller, ask)
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
        {
            Some(Ok(receipt)) => break receipt.status,
            other => {
                assert!(
                    Instant::now() < deadline,
                    "the part's ask was never answered: {other:?}"
                );
                std::thread::park_timeout(Duration::from_millis(50));
            }
        }
    };
    match status {
        ReceiptStatus::Rejected {
            error: ActionCallError::Refused { reason },
        } => assert!(
            reason.contains(PART) && reason.contains("the person's account"),
            "refused as the package, in words that say whose the account is: {reason}"
        ),
        other => panic!("a native part reached the person's account: {other:?}"),
    }
}

const NATIVE_PART_READ_TEST: &str =
    "daemon::tests::a_native_parts_read_of_its_packages_record_is_answered_not_left_arriving";

/// A package's native part reads its package's records over its link, as the app does for the
/// person whose launch it serves in that workspace: the read is decided as the app through that
/// person's grants, and answered. A record the workspace holds none of reads as absent, never as
/// one still arriving, which a follower would wait out for good — so a colour its package writes
/// shows in the part's window as the write lands, not after the hold runs out.
#[test]
fn a_native_parts_read_of_its_packages_record_is_answered_not_left_arriving() {
    use crate::RuntimeServices as _;
    use tilo_actions::remote::{ReadAnswer, ResourceReadRequest};
    const PART: &str = "com.example.shapes";
    let Some(root) = crate::device::services::tests::isolated_root(NATIVE_PART_READ_TEST) else {
        return;
    };
    let daemon = std::sync::Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().expect("the person's workspace");
    let launch = a_launch(PART, &workspace);
    let line = served_native_part(&daemon, Some(&launch));
    let read = ResourceReadRequest {
        workspace,
        app: PART.to_owned(),
        record: "root-unwritten".to_owned(),
        joined: false,
        after: None,
        wait_ms: None,
        answer: ReadAnswer::Reading,
    };
    let result = part_read(&line, read);
    let readings: serde_json::Value =
        serde_json::from_str(&result.expect("the part reads its package's records")).unwrap();
    assert_eq!(
        readings["records"][0]["absent"],
        serde_json::Value::Bool(true),
        "a record nobody wrote reads as absent, not as still arriving: {readings}"
    );
}

const NATIVE_PART_OTHER_APP_TEST: &str =
    "daemon::tests::a_native_part_is_refused_another_apps_records";

/// A package's native part reaches its own app's records and no other app's: the manifest it
/// runs from declares no read of another package's resources, so the read is refused, in words.
#[test]
fn a_native_part_is_refused_another_apps_records() {
    use crate::RuntimeServices as _;
    use tilo_actions::remote::{ActionCallError, ReadAnswer, ResourceReadRequest};
    const PART: &str = "com.example.shapes";
    let Some(root) = crate::device::services::tests::isolated_root(NATIVE_PART_OTHER_APP_TEST)
    else {
        return;
    };
    let daemon = std::sync::Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().expect("the person's workspace");
    let launch = a_launch(PART, &workspace);
    let line = served_native_part(&daemon, Some(&launch));
    let read = ResourceReadRequest {
        workspace,
        app: "so.tilo.notes".to_owned(),
        record: "a-note".to_owned(),
        joined: false,
        after: None,
        wait_ms: None,
        answer: ReadAnswer::Reading,
    };
    let refused = part_read(&line, read).expect_err("another app's record is not the part's");
    let ActionCallError::Refused { reason } = refused else {
        panic!("another app's record is refused, not {refused:?}");
    };
    assert!(
        reason.contains(PART) && reason.contains("declares no read"),
        "refused in words that say the package declares no read of it: {reason}"
    );
}

const NATIVE_PART_OTHER_WORKSPACE_TEST: &str =
    "daemon::tests::a_native_part_is_refused_a_workspace_it_was_not_launched_in";

/// A package's native part reads the workspace its launch is of alone: another workspace of the
/// person's, which they may read themselves, is refused, in words.
#[test]
fn a_native_part_is_refused_a_workspace_it_was_not_launched_in() {
    use crate::RuntimeServices as _;
    use tilo_actions::remote::{ReadAnswer, ResourceReadRequest};
    const PART: &str = "com.example.shapes";
    let Some(root) =
        crate::device::services::tests::isolated_root(NATIVE_PART_OTHER_WORKSPACE_TEST)
    else {
        return;
    };
    let daemon = std::sync::Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().expect("the person's workspace");
    let second = tilo_rt::app()
        .block_on(tilo_test_env::within(
            "the person makes a second workspace",
            daemon.workspaces().create("Second"),
        ))
        .expect("the runtime runs the make")
        .expect("the person makes a second workspace")
        .workspace;
    let launch = a_launch(PART, &workspace);
    let line = served_native_part(&daemon, Some(&launch));
    let read = ResourceReadRequest {
        workspace: second,
        app: PART.to_owned(),
        record: "root-unwritten".to_owned(),
        joined: false,
        after: None,
        wait_ms: None,
        answer: ReadAnswer::Reading,
    };
    let refused = part_read(&line, read).expect_err("the part reads only its launch's workspace");
    assert!(
        matches!(
            refused,
            tilo_actions::remote::ActionCallError::Refused { .. }
        ),
        "a workspace its launch is not of is refused, not {refused:?}"
    );
}

const NATIVE_PART_UNLAUNCHED_TEST: &str =
    "daemon::tests::a_native_part_with_no_launch_reads_nothing";

/// A package's native part whose link names no launch behind it names nobody, and so reads
/// nothing: every read is refused in words.
#[test]
fn a_native_part_with_no_launch_reads_nothing() {
    use crate::RuntimeServices as _;
    use tilo_actions::remote::{ActionCallError, ReadAnswer, ResourceReadRequest};
    const PART: &str = "com.example.shapes";
    let Some(root) = crate::device::services::tests::isolated_root(NATIVE_PART_UNLAUNCHED_TEST)
    else {
        return;
    };
    let daemon = std::sync::Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().expect("the person's workspace");
    let line = served_native_part(&daemon, None);
    let read = ResourceReadRequest {
        workspace,
        app: PART.to_owned(),
        record: "root-unwritten".to_owned(),
        joined: false,
        after: None,
        wait_ms: None,
        answer: ReadAnswer::Reading,
    };
    let refused = part_read(&line, read).expect_err("a part with no launch reads nothing");
    let said = match refused {
        ActionCallError::Refused { reason } | ActionCallError::Unavailable { reason } => reason,
        other => panic!("a part with no launch is refused in words, not {other:?}"),
    };
    assert!(
        said.contains("no person's launch") && said.contains("reads nothing"),
        "refused in words that say it names nobody and reads nothing: {said}"
    );
}

/// A supervisor of the device login dials the native endpoint like any
/// unlinked program. Only the return call of an admitted open is served.
#[cfg(target_os = "linux")]
#[test]
fn shell_callback_serves_only_the_requested_workspace_and_open() {
    use crate::RuntimeServices as _;
    use serde_json::json;
    use std::sync::Arc;
    use std::sync::atomic::Ordering;
    use tilo_api::daemon::admission::{Admission, ROOT};
    use tilo_device_identity::login::{OPEN_TERMINAL, TERMINAL_RECORDS, daemon::DeviceActions};
    const UID: u32 = 1000;
    let Some(root) = crate::device::services::tests::isolated_root(
        "daemon::tests::shell_callback_serves_only_the_requested_workspace_and_open",
    ) else {
        return;
    };
    let running = super::Running::start(&root).unwrap();
    let daemon = running.services(tilo_test_env::hang_bound()).unwrap();
    let workspace = daemon.workspace().unwrap();
    let keys = tilo_api::calls::device_keys();
    let person = tilo_device_identity::persist::read_public_key(&keys.user_pubkey).unwrap();
    let cert = tilo_device_identity::persist::read_device_cert(&keys.device_cert_for_user(&person))
        .unwrap();
    let key = tilo_device_identity::persist::read_device_key(&keys.device_privkey).unwrap();
    let place = tilo_device_identity::login::Place::here(keys).unwrap();
    let device = crate::device::unclaimed::DeviceOnly::at(key, place, root.clone(), 990);
    device.serving(&daemon);
    let admission: &'static Admission = Box::leak(Box::new(Admission::new(990, true)));
    admission.founded_by(UID, person).unwrap();
    admission
        .signed_in_founding(ROOT, UID, cert.device_public_key)
        .unwrap();
    admission.founded(UID, person).unwrap();
    let native = Arc::new(super::Native::new(device, test_peer, admission));
    let socket = root.join("return.sock");
    let listener = tilo_files::native::private::bind_socket(&socket).unwrap();
    PEER.store(UID, Ordering::SeqCst);
    std::thread::spawn(move || native.accept(&listener));
    let actions = DeviceActions::at(socket);
    let grant = crate::device::ush_line::register(
        UID,
        &workspace,
        &json!({"op":"open-session", "cols":80, "rows":24,"record":"first"}),
    )
    .unwrap();
    let ticket = grant.ticket;
    let read = |id: &str, proof: &str| {
        actions.ask(TERMINAL_RECORDS,
        json!({"workspace":id, "command":collab_types::store::wire::Command::Records, "callback":proof}))
    };
    // A ticket alone cannot use a key still waiting for its certificate.
    assert!(read(&workspace, &ticket).is_err());
    admission.certified(UID, cert).unwrap();
    assert!(read(&workspace, "unknown").is_err());
    assert!(read("another", &ticket).is_err());
    assert!(read(&workspace, &ticket).unwrap().get("reply").is_some());
    let open = |record: &str| {
        actions.ask(OPEN_TERMINAL,
        json!({"workspace":workspace, "cols":80, "rows":24, "record":record, "callback":ticket}))
    };
    assert!(open("second").is_err());
    assert_eq!(open("first").unwrap()["hosted"], false);
    assert!(open("first").is_err());
    assert!(read(&workspace, &ticket).unwrap().get("reply").is_some());
    drop(grant.lease);
    assert!(read(&workspace, &ticket).is_err());
    // A later login acts as the device person, without the founding key.
    admission.left(ROOT, UID).unwrap();
    admission.signed_in(ROOT, UID, person).unwrap();
    let later =
        crate::device::ush_line::register(UID, &workspace, &json!({"op":"list-environments"}))
            .unwrap();
    assert!(read(&workspace, &later.ticket).is_ok());
    PEER.store(UID + 1, Ordering::SeqCst);
    assert!(read(&workspace, &later.ticket).is_err());
    running.stop().unwrap();
}
