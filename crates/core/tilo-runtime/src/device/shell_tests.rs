use std::sync::Arc;

use tilo_action_policy::{Answer, Authority, Context, Grantee, Role, TreePath};
use tilo_action_types::ActionKind;
use tilo_actions::remote::RemoteActionTarget;
use tilo_peer_state::workspace_membership::WorkspaceMembershipCommand;
use tilo_test_env::SpawnUnderEnvLock as _;

use super::*;

/// The unpressed calls a desktop session sends through its authenticated link stay usable
/// across a workspace enrollment change. Each fresh question needs its own confirmation.
#[cfg(unix)]
#[test]
fn an_open_shell_can_raise_a_new_question_after_its_workspace_rejoins() {
    use crate::RuntimeServices as _;
    use crate::device::services::{Daemon, tests::isolated_root};
    use tilo_actions::remote::TestProvider;
    use tilo_actions::{ActionSpec, EncodedAction, ExecutionLocus, ResourceSpec};
    use tilo_workspace_service::workspaces::{Refusal, fixtures::close_workspace_runs};

    let Some(root) = isolated_root(
        "device::shell::tests::an_open_shell_can_raise_a_new_question_after_its_workspace_rejoins",
    ) else {
        return;
    };
    let daemon = Daemon::start_reporting(&root, &mut |_| {}).unwrap();
    let workspace = daemon.workspace().unwrap();
    let id = WorkspaceId::parse(&workspace).unwrap();
    let link = daemon.shell_link().unwrap();
    link.set_nonblocking(true).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let (shell, _link) = runtime_collab::ShellClient::open(
            tokio::net::UnixStream::from_std(link).unwrap(),
            tilo_action_calls::serve,
        );
        let action = ActionSpec::typed(
            "answer",
            "Answer",
            "",
            ExecutionLocus::ClientLocal,
            vec![],
            |_| EncodedAction {
                type_id: "answer".into(),
                payload: vec![],
            },
        );
        let row = ResourceSpec::new("question", "session.asks", "Program").with_action(action);
        let offered = CataloguePage::published("session.asks", &[row], &CatalogueQuery::default());
        let program = Arc::new(TestProvider::new().answering(|_, _| {
            Pending::ready(Err(ActionCallError::ConfirmationRequired(Box::default())))
        }));
        let _served = shell
            .provide("session.asks", &offered, program.clone())
            .await
            .unwrap();
        let dispatch = shell.dispatch();
        let caller = Caller::local_system().in_workspace(workspace.clone());
        let ask = || {
            crate::device::test_support::invoke_json(
                "session.asks",
                "question",
                "answer",
                Map::new(),
            )
        };
        let cards = daemon.workspaces().asked_store().unwrap();
        let raise = || async {
            let request = ask();
            let invocation = request.invocation;
            let receipt = dispatch.invoke(&caller, request).await.unwrap().unwrap();
            assert!(matches!(receipt.status, ReceiptStatus::Accepted));
            assert!(
                cards
                    .waiting_in(&workspace)
                    .iter()
                    .any(|card| card.invocation == invocation)
            );
            invocation
        };
        let first = raise().await;
        let old = close_workspace_runs(daemon.workspaces(), id);
        assert!(!old.is_empty());
        let second = raise().await;
        assert_ne!(first, second);
        for run in &old {
            assert!(matches!(
                run.check(daemon.workspaces()),
                Err(Refusal::Ended)
            ));
        }

        // A deliberate withdrawal still tells the shell why it cannot ask. It does not
        // open a new run, and the provider sees no extra attempt.
        daemon
            .workspaces()
            .end_callers(Some(id), &|_| Some("Access withdrawn".into()));
        assert!(matches!(
            dispatch.invoke(&caller, ask()).await,
            Some(Err(ActionCallError::Refused { reason })) if reason == "Access withdrawn"
        ));
        let sent = program.asked();
        assert!(sent.iter().all(|request| request.approval().is_none()));
        assert_eq!(
            sent.iter()
                .map(|request| request.invocation)
                .collect::<Vec<_>>(),
            [first, second]
        );
    });
}

/// The shell's change `command` to `workspace`'s people and settings, as it asks it.
fn membership(workspace: &str, command: &WorkspaceMembershipCommand) -> InvokeRequest {
    let mut arguments = Map::new();
    arguments.insert(
        "command".to_owned(),
        serde_json::to_value(command).expect("a change encodes"),
    );
    crate::device::test_support::invoke_request(
        RemoteActionTarget::workspace_governance(workspace, MEMBERSHIP),
        InvokeArgument::Json(arguments),
    )
}

/// `workspace`'s policy as this device keeps it now.
fn policy(
    workspaces: &ServiceWorkspaces,
    workspace: WorkspaceId,
) -> tilo_action_policy::WorkspacePolicy {
    workspaces
        .peer(workspace)
        .expect("this device keeps the workspace")
        .governance()
        .member_policy()
        .expect("the workspace's policy reads")
}

/// An app's share of one node of the workspace (Chat sharing what a window shows with the
/// members) is the workspace's own member list: the shell asks the daemon, everyone's role over
/// the node is written into the workspace this device keeps, signed as the device, and its end
/// takes it back. Nobody but the device's own person asks it.
#[test]
#[allow(
    clippy::result_large_err,
    reason = "test helper checks wire ActionFailure directly"
)]
fn an_apps_share_of_a_node_is_the_workspaces_own_grants() {
    let placed = WorkspaceId::new();
    let (workspaces, _directory) = tilo_rt::app()
        .block_on(ServiceWorkspaces::test_hosting(placed))
        .expect("the runtime runs");
    let workspace = placed.to_string();
    let person = ShellCaller {
        person: workspaces.device_cert().user_public_key,
    };
    let node = TreePath::workspace(workspace.clone())
        .app("so.tilo.notes")
        .kind("notes.notebook")
        .resource("plan");
    let asked = |caller: ShellCaller, command: WorkspaceMembershipCommand| {
        let workspaces = Arc::clone(&workspaces);
        let request = membership(&workspace, &command);
        tilo_rt::app()
            .block_on(async move { Box::pin(ask(&workspaces, caller, request)).await })
            .expect("the runtime runs")
    };
    let set = |role| WorkspaceMembershipCommand::Member {
        change: tilo_action_policy::Change::SetScopedRole {
            grantee: Grantee::role(Role::Viewer),
            scope: node.clone(),
            role,
        },
    };
    let shared = |policy: &tilo_action_policy::WorkspacePolicy| {
        policy
            .everyone
            .iter()
            .filter(|entry| entry.scope == node)
            .count()
    };

    let stranger = ShellCaller { person: [7; 32] };
    assert!(
        asked(stranger, set(Some(Role::Viewer))).is_err(),
        "the daemon acts for its own person only"
    );
    assert_eq!(
        shared(&policy(&workspaces, placed)),
        0,
        "a refused share writes nothing"
    );

    asked(person, set(Some(Role::Viewer))).expect("the workspace's owner shares what they hold");
    let policy_now = policy(&workspaces, placed);
    assert_eq!(shared(&policy_now), 1, "the share is the workspace's own");
    assert_eq!(
        Authority::person(policy_now.party_of(Grantee::role(Role::Viewer)))
            .decide(&node, ActionKind::Read, &Context::at_secs(0))
            .answer,
        Answer::Allow,
        "a member reads what is shared"
    );

    asked(person, set(None)).expect("the share ends");
    assert_eq!(
        shared(&policy(&workspaces, placed)),
        0,
        "nothing of the share is left in the workspace"
    );
}

/// A follower that subscribed before a workspace existed reads its standing once it is founded: a
/// shell that opened before the workspace did is never left believing the device holds nothing.
#[test]
fn a_follower_reads_a_workspace_founded_after_it_subscribed() {
    let (service, _directory, _key, cert, _lock) = tilo_rt::app()
        .block_on(ServiceWorkspaces::test_of_person())
        .expect("the fixture opens");
    let standing = Standing::new(service.copies().clone(), cert.clone(), service.signer());
    standing.follow();
    let id = tilo_action_policy::roles::person_workspace_id(&cert.user_public_key);
    let workspace = WorkspaceId::parse(&id).expect("the person's workspace names a workspace");
    let named = resource(&id);
    let (sink, mut events) = mpsc::unbounded_channel();
    let caller = tilo_app_host::services::Caller {
        app_id: "tilo.test".to_owned(),
        workspace: String::new(),
        opened_for: None,
    };
    let _watch = standing
        .watch(&caller, &named, sink)
        .expect("the standing watches");
    // Nothing publishes the workspace yet: the follower's first event says it reads nothing.
    let first = tilo_rt::app()
        .block_on(events.recv())
        .expect("the runtime runs");
    assert!(
        matches!(
            first,
            Some(Event::Reading { ref reading, .. }) if reading.is_none()
        ),
        "a workspace not held yet reads nothing"
    );
    // Founding it publishes its standing, and a follower subscribed before that reads it.
    tilo_rt::app()
        .block_on(service.found(workspace, "Home"))
        .expect("the runtime runs")
        .expect("the workspace is founded");
    let reading = tilo_rt::app()
        .block_on(async {
            loop {
                match events.recv().await {
                    Some(Event::Reading {
                        reading: Some(bytes),
                        ..
                    }) => break bytes,
                    Some(_) => {}
                    None => panic!("the standing's stream ended before the workspace's reading"),
                }
            }
        })
        .expect("the runtime runs");
    let reading: runtime_collab::wire::shell::WorkspaceReading =
        serde_json::from_slice(&reading).expect("a standing reads");
    assert_eq!(
        reading.id, id,
        "the follower reads the workspace it waited for"
    );
}

/// A shell asking for the workspace it starts in while the founding of the person's own
/// workspace is still settling it waits on that step — one founding at a time — and is answered
/// the founded workspace: asking never founds a second one beside it.
#[test]
fn asking_for_the_first_workspace_waits_on_its_founding_and_founds_no_second() {
    let (workspaces, _directory, _key, cert, _lock) = tilo_rt::app()
        .block_on(ServiceWorkspaces::test_of_person())
        .expect("the fixture opens");
    let own = tilo_action_policy::roles::person_workspace_id(&cert.user_public_key);
    let own_id = WorkspaceId::parse(&own).expect("the person's workspace names one");
    // Their workspace founded here as the start founds it, before its settling writes their list.
    tilo_rt::app()
        .block_on(workspaces.found(own_id, "Home"))
        .expect("the runtime runs")
        .expect("the workspace is founded");
    let mut arguments = Map::new();
    arguments.insert(
        "id".to_owned(),
        Value::String(WorkspaceId::new().to_string()),
    );
    arguments.insert("name".to_owned(), Value::String("Workspace".to_owned()));
    let asking = Arc::clone(&workspaces);
    let answer = tilo_rt::app()
        .block_on(async move {
            // A founding in progress here, as the start's is while it settles: the ask waits on
            // it rather than found a second workspace beside it.
            let founding = super::super::founding_create::one_at_a_time(cert.user_public_key).await;
            let mut ask = Box::pin(listed(&asking, FIRST, &arguments));
            assert!(
                futures::poll!(ask.as_mut()).is_pending(),
                "an ask during the founding waits on that step"
            );
            drop(founding);
            ask.await
        })
        .expect("the runtime runs")
        .expect("the ask is answered");
    assert_eq!(answer["workspace"], own, "it is the person's own workspace");
    assert_eq!(
        workspaces.workspaces().len(),
        1,
        "no second workspace is founded beside it"
    );
}

/// The dispatch's counter: a waiter on the state as it stood waits until the dispatch moves —
/// the person's part serving calls, or a provider its shell serves offered again — and is answered
/// with the state now. The state as it stands is answered at once, never waited for.
#[test]
fn a_waiter_on_the_dispatch_hears_it_move_and_never_waits_on_a_clock() {
    tilo_rt::app()
        .block_on(async {
            let dispatching = Dispatching::default();
            let now = dispatching
                .state(None, 0)
                .await
                .expect("the state as it stands is answered at once");
            let mut waiting = Box::pin(dispatching.state(
                Some(now),
                u32::try_from(tilo_actions::remote::MAX_REMOTE_WAIT.as_millis()).expect("millis"),
            ));
            assert!(
                futures::poll!(waiting.as_mut()).is_pending(),
                "nothing moved, so the waiter waits"
            );
            dispatching.moved();
            assert_eq!(
                waiting.await,
                Some(now.wrapping_add(1)),
                "the dispatch's move answers the wait"
            );
        })
        .expect("the runtime runs");
}

/// A program a shell hands over is served as the run the shell vouched for by the pidfd it handed
/// with it: the process at the other end of the connection, under the seat's own account. The
/// daemon need not see the person's processes to tell (an OS hides them from it): another
/// process's pidfd, another person's seat, and a pidfd whose process ended, its pid free for
/// another, are refused, and what was kept for an ended run is let go.
#[cfg(target_os = "linux")]
#[test]
fn a_handed_over_program_is_the_run_its_shell_vouched_for_by_pidfd() {
    let dir = tempfile::tempdir().expect("a directory");
    let path = dir.path().join("api.sock");
    let listener = std::os::unix::net::UnixListener::bind(&path).expect("the API socket");
    // Real started children that connect as programs at the API socket do.
    let start = || {
        let child = std::process::Command::new("python3")
            .args([
                "-c",
                "import socket, sys, time\n\
                 s = socket.socket(socket.AF_UNIX)\n\
                 s.connect(sys.argv[1])\n\
                 time.sleep(60)\n",
            ])
            .arg(&path)
            .spawn_locked()
            .expect("the program starts");
        let (stream, _) = listener.accept().expect("the program connects");
        // What the shell hands over: the pidfd of the connection's peer.
        let process = peer_facts::peer_pidfd(&stream).expect("the connection pins its process");
        let run = tilo_socket::peer::Pinned::from_pidfd(process).expect("it runs");
        (child, stream, run)
    };
    let (mut child, stream, run) = start();
    let (mut other, other_stream, other_run) = start();
    assert_eq!(
        run.pid(),
        child.id(),
        "the run is the child, not who started it"
    );
    // This account, as the socket it made is owned.
    let uid = std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(&path).expect("the socket"));
    let seat = crate::seats::seat_id(uid, std::process::id());

    assert_eq!(vouched_run(seat, &stream, &run), Ok(()));
    let refused = vouched_run(seat, &stream, &other_run).unwrap_err();
    assert!(
        refused.contains("not the program the shell vouched for"),
        "{refused}"
    );
    let another_persons = crate::seats::seat_id(uid.wrapping_add(1), std::process::id());
    let refused = vouched_run(another_persons, &stream, &run).unwrap_err();
    assert!(refused.contains("own person's programs only"), "{refused}");

    // Kept for the run, while it runs.
    let key = (seat, run.pid(), "/usr/bin/python3".to_owned());
    let mut programs = HashMap::from([(key.clone(), (run.clone(), 7_u8))]);
    assert_eq!(kept(&mut programs, &key), Some(7));

    child.kill().expect("the program is ended");
    child.wait().expect("the program ends");
    // Its pid may be another process's from now on: its pidfd says it ended.
    let refused = vouched_run(seat, &stream, &run).unwrap_err();
    assert!(refused.contains("has ended"), "{refused}");
    assert_eq!(
        kept(&mut programs, &key),
        None,
        "an ended run's API is let go"
    );
    assert!(programs.is_empty());

    assert_eq!(vouched_run(seat, &other_stream, &other_run), Ok(()));
    other.kill().expect("the other program is ended");
    other.wait().expect("the other program ends");
}

/// A join the workspace refuses reaches the person's shell as a failed action carrying the
/// join's own code and words, as the session's link carries the daemon's answer: what the
/// session branches on is the code, never the words, and no answer that succeeded says a join
/// failed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_join_the_workspace_refuses_reaches_the_shell_as_its_code() {
    use tilo_server_protocol::web::{PageHost, PageHostAddress};
    use tilo_user_identity::DeviceCapabilities;

    use crate::device::test_support::{enrol, invoke_json, start_kept_server};

    // Bob's host keeps the Lounge, its entry closed; Ada's laptop asks to come in through it.
    let (bob, _) = tilo_user_identity::UserIdentity::generate("Bob", 1);
    let (host_key, host_cert) = enrol(&bob, "lounge-host", DeviceCapabilities::member());
    let (ada, _) = tilo_user_identity::UserIdentity::generate("Ada", 1);
    let (laptop_key, laptop_cert) = enrol(&ada, "Ada's laptop", DeviceCapabilities::primary());
    let state = tempfile::tempdir().unwrap();
    let server =
        start_kept_server(state.path().join("host"), &bob, host_key, host_cert.clone()).await;
    let hosted = server
        .workspaces()
        .expect("the host has workspaces")
        .clone();
    let lounge = hosted.create("Lounge").await.unwrap().workspace;
    let host = PageHost {
        server_cert: host_cert.clone(),
        address: Some(PageHostAddress {
            endpoint_addr: server.node_addr(),
            relay_url: None,
            web: None,
        }),
        origin: None,
    };
    let reached = tilo_server_client::ServerAddress::at(server.node_addr());
    let own = ServiceWorkspaces::open_for_test(
        &state.path().join("laptop"),
        &laptop_key,
        &laptop_cert,
        &reached,
    )
    .await
    .expect("the laptop's own service opens");
    let kept = Kept {
        workspaces: Arc::clone(&own),
        changed: Arc::default(),
    };

    // The join, as the person's session asks it of the daemon.
    let request = invoke_json(
        tilo_server_protocol::workspaces::HOST_ACTIONS_PROVIDER,
        LIST,
        JOIN,
        Map::from_iter([
            ("workspace".to_owned(), Value::from(lounge.clone())),
            ("host".to_owned(), serde_json::to_value(&host).unwrap()),
        ]),
    );
    let receipt = tilo_test_env::within(
        "the entry answers its refusal",
        kept.invoke(
            ShellCaller {
                person: laptop_cert.user_public_key,
            },
            request,
        ),
    )
    .await
    .expect("the daemon answers the join")
    .expect("the daemon takes the join");
    let ReceiptStatus::Failed { error } = receipt.status else {
        panic!(
            "a join that gave no workspace is a failed action, not an answer: {:?}",
            receipt.status
        );
    };
    assert_eq!(
        error.code, "403",
        "the failure carries the join's own code, the workspace's refusal: {error:?}"
    );
    assert!(
        error.message.contains("not public"),
        "the failure says why in the entry's words: {error:?}"
    );
    assert!(
        !own.copies().is_member(&lounge).await.unwrap(),
        "a refused join holds nothing"
    );

    server.shutdown().await;
}
