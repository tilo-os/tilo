//! The person's shell and the device's daemon call each other through the daemon's one dispatch
//! over the link the daemon hands the shell (`runtime_collab::wire::shell`): the shell's own
//! calls are answered as the person, and a provider the shell serves is called by the dispatch
//! as any provider registered on the device is, for as long as the link lasts.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use runtime_collab::ShellClient;
use serde_json::{Map, json};
use tilo_actions::remote::TestProvider;
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, CataloguePage, CatalogueQuery, CatalogueRow,
    Completer, Confirmation, InvocationReceipt, InvocationState, InvokeArgument, InvokeRequest,
    Pending, ReceiptStatus, RemoteActionTarget,
};
use tilo_actions::{ActionAddress, ActionOutput, InvocationId, InvocationUpdate};

use crate::language::agent_fixture::mcp_agent;
use crate::language::host;
use tilo_action_policy::agent_answers::{self, AnswerScope};
use tilo_action_policy::{Answer, Change, Grantee};
use tilo_action_types::ActionKind;
use tilo_peer_state::workspace_membership::WorkspaceMembershipCommand;
use tilo_test_env::SpawnUnderEnvLock as _;

const PROBE: &str = "so.tilo.probe";
const ASKS: &str = "session.asks";
const WAITS: &str = "session.waits";
const BOARD: &str = "session.board";
const SESSION: &str = tilo_action_services::session_actions::PROVIDER;
const MODELS: &str = tilo_actions::remote::MODELS_PROVIDER;
const SERVER_ACCOUNT: &str = tilo_actions::remote::SERVER_ACCOUNT_PROVIDER;
const SETTINGS: &str = tilo_actions::remote::settings_resources::PROVIDER;
/// The person's appearance, as their seat publishes it.
const APPEARANCE: &str = "settings/appearance";

/// What `provider` offers: `resource#action`, taking an `echo`.
fn offered(provider: &str, app: &str, resource: &str, action: &str) -> CataloguePage {
    offered_showing(
        provider,
        app,
        (resource, action),
        tilo_actions::ActionState::default(),
    )
}

/// [`offered`], the action showing `state` of what it acts on: a setter, what its field holds.
fn offered_showing(
    provider: &str,
    app: &str,
    (resource, action): (&str, &str),
    state: tilo_actions::ActionState,
) -> CataloguePage {
    let row = CatalogueRow::for_action(
        provider,
        app,
        tilo_actions::ActionDescriptor {
            did: None,
            state,
            semantic_identity: None,
            address: ActionAddress::new(resource, action),
            resource_kind: resource.into(),
            resource_label: resource.into(),
            action_label: action.into(),
            keywords: Vec::new(),
            icon: None,
            description: None,
            locus: tilo_actions::ExecutionLocus::ClientLocal,
            kind: tilo_actions::OperationKind::Effect,
            contract: tilo_actions::ActionContract::default(),
            input: tilo_actions::InputSpec::None,
            params: vec![tilo_actions::ActionParam::optional(
                "echo",
                tilo_actions::ParamType::Text,
                "What the provider answers",
            )],
            view: None,
        },
    );
    CataloguePage::from_rows(
        "1".into(),
        vec![row],
        &tilo_actions::remote::CatalogueQuery::default(),
    )
}

/// A provider answering each call with what it was asked to echo.
fn echoing(page: CataloguePage) -> Arc<TestProvider> {
    Arc::new(
        TestProvider::new()
            .with_catalogue(move |_, _| Ok(page.clone()))
            .completing(|request| ActionOutput {
                value: match &request.argument {
                    InvokeArgument::Json(arguments) => arguments.get("echo").cloned(),
                    _ => None,
                },
                ..ActionOutput::default()
            }),
    )
}

/// A provider that takes each call and holds it: a receipt saying the call goes on, a state that
/// says so, and a next change that never comes, as a provider still at work on it.
struct Holding {
    asked: Mutex<Vec<InvokeRequest>>,
    /// The completers that hold each call's next change: kept alive, they are what keeps the call
    /// from moving until the shell that served it goes.
    held: Mutex<Vec<Completer<()>>>,
}

impl Holding {
    fn new() -> Self {
        Self {
            asked: Mutex::new(Vec::new()),
            held: Mutex::new(Vec::new()),
        }
    }

    /// The requests asked so far, oldest first.
    fn asked(&self) -> Vec<InvokeRequest> {
        self.asked.lock().unwrap().clone()
    }
}

impl ActionProvider for Holding {
    fn query(
        &self,
        _caller: &Caller,
        _query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        Pending::ready(Ok(CataloguePage::default()))
    }

    fn invoke(
        &self,
        _caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        self.asked.lock().unwrap().push(request.clone());
        Pending::ready(Ok(InvocationReceipt {
            invocation: request.invocation,
            status: ReceiptStatus::Accepted,
        }))
    }

    fn observe(&self, _caller: &Caller, id: &InvocationId) -> Option<InvocationState> {
        Some(InvocationState::new(
            *id,
            InvocationUpdate::Accepted { invocation: *id },
        ))
    }

    fn next_change(&self, _caller: &Caller, _id: &InvocationId) -> Option<Pending<()>> {
        let (held, wait) = tilo_actions::remote::pending::<()>();
        self.held.lock().unwrap().push(held);
        Some(wait)
    }

    fn cancel(&self, _caller: &Caller, _id: &InvocationId) -> Pending<Result<(), ActionCallError>> {
        Pending::ready(Ok(()))
    }
}

/// `provider`'s `resource#action`, asked to echo `echo`.
fn request(provider: &str, resource: &str, action: &str, echo: &str) -> InvokeRequest {
    let mut arguments = Map::new();
    arguments.insert("echo".into(), json!(echo));
    InvokeRequest::plain(
        RemoteActionTarget {
            provider: provider.into(),
            address: ActionAddress::new(resource, action),
        },
        arguments,
    )
}

/// The shell's end of a link the daemon made, as the shell it starts holds it.
fn shell_of(host: &host::Host) -> ShellClient {
    let link = host.daemon().shell_link().unwrap();
    link.set_nonblocking(true).unwrap();
    ShellClient::open(
        tokio::net::UnixStream::from_std(link).unwrap(),
        tilo_action_calls::serve,
    )
    .0
}

/// How the call `id` ends at the daemon's dispatch, as the person follows it.
async fn ended(host: &host::Host, id: tilo_actions::InvocationId) -> InvocationUpdate {
    let (dispatch, caller) = (host.dispatch(), host.caller());
    tilo_test_env::within("the call ends", async move {
        loop {
            if let Some(state) = dispatch.observe(&caller, &id)
                && state.is_terminal()
            {
                return state.update;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
}

/// The session takes its dispatch on its own threads (its frame loop, its compositor's start),
/// outside any runtime: the dispatch carries its calls on the runtime the link runs on, and the
/// call is answered as one taken inside it.
#[test]
fn a_dispatch_taken_outside_any_runtime_reaches_the_daemon() {
    host::run(|host| async move {
        let workspace = host.workspace().to_owned();
        let probe = echoing(offered(PROBE, PROBE, "probe", "ping"));
        host.daemon().provide(PROBE, Arc::clone(&probe) as _);
        let shell = shell_of(&host);

        let dispatch = std::thread::spawn(move || shell.dispatch())
            .join()
            .expect("a dispatch is taken on a thread outside the runtime");
        let answered = dispatch
            .settled(
                Some(workspace),
                request(PROBE, "probe", "ping", "from the frame loop"),
            )
            .await;
        assert_eq!(answered, Ok(json!("from the frame loop")));
    });
}

/// The shell's own call is answered by the daemon's dispatch, as the person; a call the dispatch
/// makes of a provider the shell serves reaches it over the link and is answered, its approval
/// on the same frame.
#[test]
fn the_shell_and_the_daemon_call_each_other_through_the_one_dispatch() {
    host::run(|host| async move {
        let workspace = host.workspace().to_owned();
        let probe = echoing(offered(PROBE, PROBE, "probe", "ping"));
        host.daemon().provide(PROBE, Arc::clone(&probe) as _);
        let shell = shell_of(&host);

        // The shell's call, answered by the daemon's dispatch as the person.
        let answered = shell
            .dispatch()
            .settled(
                Some(workspace.clone()),
                request(PROBE, "probe", "ping", "from the shell"),
            )
            .await;
        assert_eq!(answered, Ok(json!("from the shell")));
        let callers = probe.callers();
        assert!(
            callers
                .iter()
                .any(|caller| caller.acting().person_id() == Some(host.person())),
            "the dispatch ran the shell's call as the person: {callers:?}"
        );

        // A provider the shell serves, called by the dispatch: the shell's own call of it goes
        // to the daemon and comes back over the same link.
        let asks = echoing(offered(ASKS, "so.tilo.shell", "asks/one", "answer"));
        let _served = shell
            .provide(
                ASKS,
                &offered(ASKS, "so.tilo.shell", "asks/one", "answer"),
                Arc::clone(&asks) as _,
            )
            .await
            .unwrap();
        let answered = shell
            .dispatch()
            .settled(
                Some(workspace.clone()),
                request(ASKS, "asks/one", "answer", "round trip"),
            )
            .await;
        assert_eq!(answered, Ok(json!("round trip")));

        // The phrase the person typed for a call travels with the call, on the frame the provider is
        // handed.
        let mut approved = request(ASKS, "asks/one", "answer", "approved");
        approved.confirmation = Some(Confirmation::Phrase("approved".into()));
        let receipt = host
            .dispatch()
            .invoke(&host.caller(), approved.clone())
            .await
            .unwrap()
            .unwrap();
        let update = ended(&host, receipt.invocation).await;
        assert!(
            matches!(&update, InvocationUpdate::Succeeded { output, .. } if output.value == Some(json!("approved"))),
            "the dispatch's call of the shell's provider is answered: {update:?}"
        );
        let asked = asks.asked();
        let reached = asked
            .iter()
            .find(|asked| asked.invocation == approved.invocation)
            .expect("the provider was handed the approved call");
        assert_eq!(
            reached.confirmation,
            Some(Confirmation::Phrase("approved".into()))
        );
        // The shell is told who the dispatch admitted the call for.
        assert!(
            asks.callers().iter().all(|caller| {
                caller.acting().person_id() == Some(host.person())
                    && caller.workspace() == Some(workspace.as_str())
            }),
            "the shell's provider hears the call as the person's, in its workspace: {:?}",
            asks.callers()
        );

        // Another provider by the same name is refused; so is one that is not the shell's own.
        let taken = shell
            .provide(ASKS, &CataloguePage::default(), Arc::clone(&asks) as _)
            .await;
        assert!(
            taken.is_err(),
            "a provider served already is not taken over"
        );
        let foreign = shell
            .provide(PROBE, &CataloguePage::default(), Arc::clone(&asks) as _)
            .await;
        assert!(foreign.is_err(), "the shell serves its own providers alone");
        // Nor does it serve one as an app's own: which providers are Passwords' own (its vault),
        // and so reached by a press in its window, is the device's code to say, never a link's.
        for app_own in [tilo_app_id::apps::PASSWORDS, "tilo.vault"] {
            let posed = shell
                .provide(app_own, &CataloguePage::default(), Arc::clone(&asks) as _)
                .await;
            assert!(posed.is_err(), "the shell serves no provider as {app_own}");
        }
    });
}

/// The person's model providers, which their seat serves: the shell's own call of them reaches
/// the provider it serves over the link, whatever else the device registered for the models.
#[test]
fn the_seats_model_providers_answer_the_persons_shell() {
    host::run(|host| async move {
        let workspace = host.workspace().to_owned();
        let shell = shell_of(&host);
        let page = offered(MODELS, "so.tilo.settings", "models", "list");
        let models = echoing(page.clone());
        let _served = shell
            .provide(MODELS, &page, Arc::clone(&models) as _)
            .await
            .unwrap();
        let answered = shell
            .dispatch()
            .settled(Some(workspace), request(MODELS, "models", "list", "listed"))
            .await;
        assert_eq!(answered, Ok(json!("listed")), "the seat's models answer");
        assert_eq!(
            models.asked().len(),
            1,
            "the call reached the seat's provider"
        );
    });
}

/// The person's settings, which their seat serves, are changed by the same action wherever it is
/// called from: an agent of theirs finds the appearance's `set-mode`, and its call waits for the
/// person's yes, the seat's provider not asked yet. Once the person refuses the agent Settings,
/// its call is refused without asking them, and the seat's provider is never asked.
#[test]
fn an_agent_asks_to_set_the_persons_appearance_until_they_refuse_it_settings() {
    host::run(|host| async move {
        let shell = shell_of(&host);
        let page = offered(
            SETTINGS,
            tilo_app_id::apps::SETTINGS,
            APPEARANCE,
            "set-mode",
        );
        let settings = echoing(page.clone());
        let _served = shell
            .provide(SETTINGS, &page, Arc::clone(&settings) as _)
            .await
            .unwrap();
        let agent = host.agent();
        let (listed, failed) =
            host::said(&agent.tool("tilo_ls", &json!({"path": APPEARANCE})).await);
        assert!(
            !failed && listed.contains("set-mode"),
            "the agent is listed the appearance's setter: {listed}"
        );
        let set = |echo: &'static str| {
            let agent = &agent;
            async move {
                host::said(
                    &agent
                        .tool(
                            "tilo_do",
                            &json!({"path": format!("{APPEARANCE}#set-mode"),
                                    "args": {"echo": echo}}),
                        )
                        .await,
                )
            }
        };
        let (asked, failed) = set("light").await;
        assert!(
            !failed && asked.starts_with("asked:"),
            "the agent's call waits for the person: {asked}"
        );
        assert!(settings.asked().is_empty(), "the seat's provider waits too");

        for kind in [ActionKind::Read, ActionKind::Undoable, ActionKind::Outside] {
            let grant = agent_answers::grant(
                host.workspace(),
                (&mcp_agent(host.person()), host.person()),
                (&AnswerScope::app(tilo_app_id::apps::SETTINGS), kind),
                Answer::Deny,
                Grantee::person(host.person().to_owned()),
            );
            host.daemon()
                .workspaces()
                .commit_own_change(
                    host.workspace(),
                    WorkspaceMembershipCommand::Member {
                        change: Change::Grant(grant),
                    },
                    None,
                )
                .await
                .expect("the workspace takes the person's answer for their agent");
        }
        let (refused, failed) = set("dark").await;
        assert!(
            failed && !refused.starts_with("asked:"),
            "the refused agent's call is refused, the person not asked: {refused}"
        );
        assert!(
            settings.asked().is_empty(),
            "the seat's provider was not asked for the refused call"
        );
    });
}

/// An agent finds what the person finds in Settings: the Appearance page the device's search
/// answers is named by the section of the person's settings it shows, and listing that path
/// reads each setter with what its setting holds now; a page that shows no section is answered
/// as Settings' action that opens it. Once the person refuses the agent Settings, no listing
/// tells it a value and its change is refused, as before.
#[test]
fn an_agent_finds_the_appearance_page_and_lists_its_settings_with_their_values() {
    host::run(|host| async move {
        let shell = shell_of(&host);
        let page = offered_showing(
            SETTINGS,
            tilo_app_id::apps::SETTINGS,
            (APPEARANCE, "set-mode"),
            tilo_actions::ActionState::badge("Dark mode"),
        );
        let _served = shell
            .provide(SETTINGS, &page, echoing(page.clone()) as _)
            .await
            .unwrap();
        let agent = host.agent();
        let (found, failed) = host::said(
            &agent
                .tool("tilo_find", &json!({"query": "appearance"}))
                .await,
        );
        assert!(
            !failed
                && found
                    .lines()
                    .any(|line| line.starts_with(&format!("{APPEARANCE} "))),
            "the Appearance page is found as the section it shows: {found}"
        );
        let (listed, failed) =
            host::said(&agent.tool("tilo_ls", &json!({"path": APPEARANCE})).await);
        assert!(
            listed
                .lines()
                .next()
                .is_some_and(|header| header.starts_with(&format!("{APPEARANCE}  ("))),
            "the listing is headed by the path the page was found at: {listed}"
        );
        assert!(
            !failed
                && listed
                    .lines()
                    .any(|line| line.starts_with("#set-mode") && line.ends_with("now Dark mode")),
            "the page lists its style's setter with what it holds now: {listed}"
        );
        let (bluetooth, failed) = host::said(
            &agent
                .tool("tilo_find", &json!({"query": "bluetooth"}))
                .await,
        );
        assert!(
            !failed
                && bluetooth.lines().any(|line| line
                    .starts_with("settings#open_pane  Bluetooth  with {\"page\":\"bluetooth\"}")),
            "a page that shows no section is found as the action that opens it: {bluetooth}"
        );

        for kind in [ActionKind::Read, ActionKind::Undoable, ActionKind::Outside] {
            let grant = agent_answers::grant(
                host.workspace(),
                (&mcp_agent(host.person()), host.person()),
                (&AnswerScope::app(tilo_app_id::apps::SETTINGS), kind),
                Answer::Deny,
                Grantee::person(host.person().to_owned()),
            );
            host.daemon()
                .workspaces()
                .commit_own_change(
                    host.workspace(),
                    WorkspaceMembershipCommand::Member {
                        change: Change::Grant(grant),
                    },
                    None,
                )
                .await
                .expect("the workspace takes the person's answer for their agent");
        }
        let (refused, _) = host::said(&agent.tool("tilo_ls", &json!({"path": APPEARANCE})).await);
        assert!(
            !refused.contains("Dark mode"),
            "an agent refused Settings is told none of its values: {refused}"
        );
        let (refused, failed) = host::said(
            &agent
                .tool(
                    "tilo_do",
                    &json!({"path": format!("{APPEARANCE}#set-mode"), "args": {"echo": "light"}}),
                )
                .await,
        );
        assert!(failed, "the refused agent's change is refused: {refused}");
    });
}

/// Once the shell's link closes, what it served is gone, and a call it had not answered ends
/// failed, saying so.
#[test]
fn a_closed_link_takes_the_shells_providers_and_fails_their_calls() {
    host::run(|host| async move {
        let shell = shell_of(&host);
        // A provider that takes a call and holds it while the link lasts.
        let waits = Arc::new(Holding::new());
        let served = shell
            .provide(
                WAITS,
                &offered(WAITS, "so.tilo.shell", "waits/one", "answer"),
                Arc::clone(&waits) as _,
            )
            .await
            .unwrap();
        let waiting = request(WAITS, "waits/one", "answer", "never");
        let receipt = host
            .dispatch()
            .invoke(&host.caller(), waiting.clone())
            .await
            .unwrap()
            .unwrap();
        tilo_test_env::within("the shell is handed the call", async {
            while waits.asked().is_empty() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await;

        drop((served, shell));
        let update = ended(&host, receipt.invocation).await;
        let InvocationUpdate::Failed { error, .. } = &update else {
            panic!("the waiting call fails once the link closed: {update:?}");
        };
        assert!(
            error.message.contains("has closed"),
            "the failure says the shell closed: {}",
            error.message
        );
        // The provider went with the link.
        let gone: Result<InvocationReceipt, _> =
            tilo_test_env::within("the provider goes", async {
                loop {
                    let again = host
                        .dispatch()
                        .invoke(
                            &host.caller(),
                            request(WAITS, "waits/one", "answer", "again"),
                        )
                        .await
                        .unwrap();
                    match again {
                        Err(error) => return Err(error),
                        Ok(_) => tokio::time::sleep(Duration::from_millis(20)).await,
                    }
                }
            })
            .await;
        assert!(gone.is_err(), "nothing serves {WAITS} once the link closed");
    });
}

/// The session's own actions are served over the link too, as a turn's steps: what the daemon's
/// endpoint asks of them reaches the session, and what the session offers next is what the
/// dispatch admits from then on.
#[test]
fn the_sessions_own_actions_are_answered_through_the_daemons_dispatch() {
    host::run(|host| async move {
        let workspace = host.workspace().to_owned();
        let shell = shell_of(&host);
        let layout = echoing(offered(SESSION, SESSION, "shell:layout", "place"));
        let served = shell
            .provide(
                SESSION,
                &offered(SESSION, SESSION, "shell:layout", "place"),
                Arc::clone(&layout) as _,
            )
            .await
            .unwrap();

        // The daemon's endpoint answers each call through its dispatch, as the person.
        let placed = request(SESSION, "shell:layout", "place", "placed");
        let receipt = host
            .dispatch()
            .invoke(&host.caller(), placed.clone())
            .await
            .unwrap()
            .unwrap();
        let update = ended(&host, receipt.invocation).await;
        assert!(
            matches!(&update, InvocationUpdate::Succeeded { output, .. } if output.value == Some(json!("placed"))),
            "the session answers its layout's step: {update:?}"
        );
        assert!(
            layout
                .asked()
                .iter()
                .any(|asked| asked.invocation == placed.invocation),
            "the step reached the session"
        );
        assert_eq!(
            shell
                .dispatch()
                .settled(
                    Some(workspace.clone()),
                    request(SESSION, "shell:layout", "place", "from the shell"),
                )
                .await,
            Ok(json!("from the shell"))
        );

        // A step the session offers only from its next pass on is admitted once it is offered.
        let later = request(SESSION, "shell:notices", "dismiss", "dismissed");
        let unknown = host
            .dispatch()
            .invoke(&host.caller(), later.clone())
            .await
            .unwrap();
        assert!(
            unknown.is_err(),
            "a step the session does not offer is refused"
        );
        let mut both = offered(SESSION, SESSION, "shell:layout", "place");
        both.rows
            .extend(offered(SESSION, SESSION, "shell:notices", "dismiss").rows);
        served.publish(&both).await.unwrap();
        let later = request(SESSION, "shell:notices", "dismiss", "dismissed");
        let receipt = host
            .dispatch()
            .invoke(&host.caller(), later.clone())
            .await
            .unwrap()
            .unwrap();
        let update = ended(&host, receipt.invocation).await;
        assert!(
            matches!(&update, InvocationUpdate::Succeeded { output, .. } if output.value == Some(json!("dismissed"))),
            "a step offered from the session's next pass on is answered: {update:?}"
        );
    });
}

/// A test's session is the daemon's shell as a sign-in starts it: the daemon runs, hands the
/// shell the link it made for it, and both stop together.
///
/// The person's shell is the desktop session's, which only a Linux device runs.
#[cfg(target_os = "linux")]
#[test]
fn a_shell_session_starts_the_persons_shell_on_its_link_and_stops_with_it() {
    host::in_own_process(|profile| {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let (session, socket, shell) = started_shell(profile, &runtime);
        let answered =
            runtime.block_on(shell.call(runtime_collab::wire::shell::ShellCall::Workspaces));
        assert!(
            matches!(
                answered,
                Ok(runtime_collab::wire::shell::ShellReply::Workspaces(ref held)) if !held.is_empty()
            ),
            "the link the daemon hands a shell it starts reaches its workspaces: {answered:?}"
        );
        assert!(
            std::os::unix::net::UnixStream::connect(&socket).is_ok(),
            "the daemon's endpoint answers while the session runs"
        );
        session.stop().unwrap();
        assert!(
            !socket.exists(),
            "the endpoint is gone once the session stopped"
        );
    });
}

/// A started shell session's link, as the daemon hands it to the shell: the session, the daemon's
/// endpoint, and a link of the person's taken here, beside the shell it started.
#[cfg(target_os = "linux")]
fn started_shell(
    profile: &std::path::Path,
    runtime: &tokio::runtime::Runtime,
) -> (
    tilo_runtime::daemon::ShellSession,
    std::path::PathBuf,
    ShellClient,
) {
    let mut shell = std::process::Command::new("/bin/sh");
    // The shell stays up while the test calls the daemon beside it.
    shell
        .args(["-c", "sleep 120"])
        .stdout(std::process::Stdio::piped());
    let session =
        tilo_runtime::daemon::ShellSession::start(profile, shell, Duration::from_secs(120))
            .unwrap();
    let socket = session.native_socket().to_owned();
    let link = session
        .daemon()
        .expect("the session's daemon")
        .link_seat(Duration::from_secs(120))
        .expect("the link the daemon admits a shell seat by")
        .pop()
        .expect("the link");
    let link = std::os::unix::net::UnixStream::from(link);
    link.set_nonblocking(true).unwrap();
    let _inside = runtime.enter();
    let (shell, _) = ShellClient::open(
        tokio::net::UnixStream::from_std(link).unwrap(),
        tilo_action_calls::serve,
    );
    (session, socket, shell)
}

/// The answers to `requests`, sent as an MCP client sends them over one connection to the
/// daemon's endpoint at `socket`, read until the last of them is answered.
#[cfg(target_os = "linux")]
fn mcp_over(socket: &std::path::Path, requests: &[serde_json::Value]) -> Vec<serde_json::Value> {
    use std::io::{BufRead as _, Write as _};
    let stream = std::os::unix::net::UnixStream::connect(socket).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(60)))
        .unwrap();
    let mut writer = stream.try_clone().unwrap();
    for request in requests {
        writeln!(writer, "{request}").unwrap();
    }
    let last = requests
        .iter()
        .filter_map(|request| request.get("id").cloned())
        .next_back()
        .expect("a request to answer");
    let mut answers = Vec::new();
    for line in std::io::BufReader::new(stream).lines() {
        let answer: serde_json::Value = serde_json::from_str(&line.unwrap()).unwrap();
        let done = answer.get("id") == Some(&last);
        answers.push(answer);
        if done {
            return answers;
        }
    }
    panic!("the daemon closed the connection before answering: {answers:?}");
}

/// An agent's `tilo-runtime --connect` in a Tilo login, with no profile named, reaches this
/// computer's daemon: the socket a desktop session once served its agents at hears nothing.
#[cfg(target_os = "linux")]
#[test]
fn connect_in_a_tilo_login_reaches_the_computers_daemon() {
    use std::io::{BufRead as _, Write as _};
    use std::os::unix::fs::DirBuilderExt as _;
    host::in_own_process(|_| {
        // This computer's own daemon, over the profile its account keeps.
        let profile = tilo_machine::account_daemon_profile().expect("the test's home");
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&profile)
            .unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let (session, _, _shell) = started_shell(&profile, &runtime);
        let run = std::path::PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap());
        let old = run.join("tilo-session");
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&old)
            .unwrap();
        let unheard = std::os::unix::net::UnixListener::bind(old.join("agent.sock")).unwrap();
        unheard.set_nonblocking(true).unwrap();
        let mut client = std::process::Command::new(tilo_test_env::package_binary!("tilo-runtime"))
            .arg("--connect")
            .env("XDG_CURRENT_DESKTOP", "tilo:GNOME")
            .env_remove("TILO_RUNTIME_PROFILE")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn_locked()
            .unwrap();
        let mut stdin = client.stdin.take().unwrap();
        for request in [
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-06-18", "capabilities": {},
                "clientInfo": {"name": "an agent", "version": "1"}}}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        ] {
            writeln!(stdin, "{request}").unwrap();
        }
        let listed = std::io::BufReader::new(client.stdout.take().unwrap())
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(&line.unwrap()).unwrap())
            .find(|answer| answer["id"] == json!(2))
            .expect("the tools are listed");
        let tools = listed["result"]["tools"].to_string();
        assert!(tools.contains("tilo_do"), "the daemon's tools: {listed}");
        assert!(
            matches!(unheard.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock),
            "nothing dials the session's old socket"
        );
        drop(stdin);
        let _ = client.kill();
        let _ = client.wait();
        session.stop().unwrap();
    });
}

/// What the person's session serves on the device's dispatch, `tilo do` and an agent's MCP
/// client reach at the daemon's one socket: the session opens no socket of its own for them.
/// Their settings are among it. What the person's seat keeps for them (the account this computer
/// is signed in to, their model keys) is their desktop's alone: a program of theirs at the same
/// socket neither lists nor calls it.
#[cfg(target_os = "linux")]
#[test]
fn tilo_do_and_an_agent_reach_what_the_session_serves_at_the_daemons_socket() {
    host::in_own_process(|profile| {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let (session, socket, shell) = started_shell(profile, &runtime);
        // A fresh device holds no workspace until its shell founds the person's first, as the
        // desktop does when it starts.
        let mut first = Map::new();
        first.insert("name".into(), json!("Home"));
        first.insert("id".into(), json!(uuid::Uuid::new_v4().to_string()));
        runtime
            .block_on(shell.dispatch().settled(
                None,
                tilo_session_client::workspace_view::request(
                    RemoteActionTarget {
                        provider: tilo_action_policy::agent_answers::ACCOUNT_APP.into(),
                        address: ActionAddress::new(
                            runtime_collab::wire::shell::LIST,
                            runtime_collab::wire::shell::CREATE,
                        ),
                    },
                    first,
                ),
            ))
            .expect("the shell founds the person's first workspace");
        let board = echoing(offered(BOARD, "so.tilo.shell", "board/notes", "pin-note"));
        let _served = runtime
            .block_on(shell.provide(
                BOARD,
                &offered(BOARD, "so.tilo.shell", "board/notes", "pin-note"),
                Arc::clone(&board) as _,
            ))
            .unwrap();
        // The account this computer is signed in to, as their desktop's seat serves it.
        let account = echoing(offered(
            SERVER_ACCOUNT,
            "so.tilo.settings",
            "account/server",
            "reveal-token",
        ));
        let _account = runtime
            .block_on(shell.provide(
                SERVER_ACCOUNT,
                &offered(
                    SERVER_ACCOUNT,
                    "so.tilo.settings",
                    "account/server",
                    "reveal-token",
                ),
                Arc::clone(&account) as _,
            ))
            .unwrap();

        // The person's settings, as their desktop's seat serves them.
        let page = offered(
            SETTINGS,
            tilo_app_id::apps::SETTINGS,
            APPEARANCE,
            "set-mode",
        );
        let settings = echoing(page.clone());
        let _settings = runtime
            .block_on(shell.provide(SETTINGS, &page, Arc::clone(&settings) as _))
            .unwrap();

        // `tilo do`, as the person types it, with no desktop's socket anywhere: a call of the
        // agent surface's walk over the daemon's socket.
        let (done, listed) = runtime.block_on(async {
            let calls = tilo_api::calls::Calls::connect(Some(&socket), None)
                .await
                .expect("tilo reaches the daemon");
            let workspace = calls.served_workspace().map(str::to_owned);
            let done = calls
                .start_waiting(
                    workspace.as_deref(),
                    "shell/board/notes#pin-note",
                    &json!({"echo": "pinned by hand"}),
                    "Pin a note",
                    30_000,
                )
                .await
                .map_err(|error| format!("{error:#}"));
            let set = calls
                .start_waiting(
                    workspace.as_deref(),
                    &format!("{APPEARANCE}#set-mode"),
                    &json!({"echo": "light"}),
                    "Set the mode",
                    30_000,
                )
                .await
                .map_err(|error| format!("{error:#}"));
            let mut listed = vec![format!("{set:?}")];
            for path in [None, Some("shell/board/notes"), Some(APPEARANCE)] {
                listed.push(format!(
                    "{:?}",
                    calls.list(workspace.as_deref(), path, None).await
                ));
            }
            let listed = listed.join("\n");
            (done, listed)
        });
        // An agent's MCP client, at the same socket.
        let answers = mcp_over(
            &socket,
            &[
                json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                    "protocolVersion": "2025-06-18", "capabilities": {},
                    "clientInfo": {"name": "an agent", "version": "1"}}}),
                json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
                json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
                    "name": "tilo_find", "arguments": {"query": "pin-note"}}}),
                json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {
                    "name": "tilo_do",
                    "arguments": {"path": "shell/board/notes#pin-note",
                                  "args": {"echo": "pinned by an agent"}}}}),
            ],
        );
        // The agent's change waits for the person's yes.
        let called = answers.last().unwrap();
        let (text, failed) = host::said(&called["result"]);
        assert!(
            !failed && text.starts_with("asked:"),
            "the agent's call reaches the session's action, and asks: {called}\nwhat it finds: {}",
            answers[answers.len() - 2]
        );
        let out = match &done {
            Ok(answer) => answer.to_string(),
            Err(error) => {
                panic!("tilo do reaches the session's action: {error}\nwhat it lists:\n{listed}")
            }
        };
        assert!(
            listed.contains("pin-note"),
            "the session's action is listed: {listed}"
        );
        let typed_echo = board.asked().first().map(|asked| asked.argument.clone());
        assert!(
            matches!(&typed_echo, Some(InvokeArgument::Json(arguments)) if arguments.get("echo") == Some(&json!("pinned by hand"))),
            "the session's provider is asked what was typed: {typed_echo:?}"
        );
        assert!(
            out.contains("pinned by hand"),
            "tilo do says what it answered: {out}"
        );
        assert_eq!(
            board.asked().len(),
            1,
            "the person's call reached the session's provider"
        );

        // The person's settings are theirs to change from a program of theirs, by the same
        // action Settings' window calls.
        assert!(
            listed.contains("set-mode"),
            "the appearance's setter is listed: {listed}"
        );
        assert!(
            settings.asked().iter().any(|asked| matches!(
                &asked.argument,
                InvokeArgument::Json(arguments) if arguments.get("echo") == Some(&json!("light"))
            )),
            "tilo do reaches the settings the seat serves: {listed}"
        );

        // The seat's: not listed to the command, and refused when called by name.
        assert!(
            !listed.contains("reveal-token"),
            "the seat's actions are not listed: {listed}"
        );
        let program = tilo_action_line::LineClient::of_stream(
            std::os::unix::net::UnixStream::connect(&socket).unwrap(),
        )
        .unwrap();
        for (provider, resource, action) in [
            (SERVER_ACCOUNT, "account/server", "reveal-token"),
            (MODELS, "models", "list"),
        ] {
            let answer = program
                .invoke(
                    &tilo_actions::remote::Caller::local_person(""),
                    request(provider, resource, action, "the secret"),
                )
                .wait_timeout(Duration::from_secs(30))
                .ok()
                .flatten()
                .expect("the daemon answers the program");
            let refused = match answer {
                Err(error) => error.to_string(),
                Ok(receipt) => format!("{:?}", receipt.status),
            };
            assert!(
                refused.contains("reached through your desktop"),
                "a program of the person's is refused {provider}: {refused}"
            );
        }
        assert!(
            account.asked().is_empty(),
            "the seat's provider was never asked"
        );
        session.stop().unwrap();
    });
}

/// The answer `grant` gives an agent on a device, written into the workspace as its person's.
async fn answered(host: &host::Host, grant: tilo_action_policy::Grant) {
    host.daemon()
        .workspaces()
        .commit_own_change(
            host.workspace(),
            WorkspaceMembershipCommand::Member {
                change: Change::Grant(grant),
            },
            None,
        )
        .await
        .expect("the workspace takes the person's answer for their agent");
}

/// The answer the workspace holds for `agent` on this device, if any.
async fn answer_here(host: &host::Host, agent: &str) -> Option<Answer> {
    let id = tilo_action_policy::roles::agent_device_grant_id(
        agent,
        host.person(),
        &host.daemon().workspaces().device_cert().device_public_key,
    );
    let policy = host
        .daemon()
        .workspaces()
        .policy_of(host.workspace())
        .await
        .expect("the daemon holds the workspace");
    policy
        .grants
        .iter()
        .find(|grant| grant.id == id)
        .map(|grant| grant.answer)
}

/// What `agent` is told setting the appearance through the person's seat: what it answered, and
/// whether it failed.
async fn sets_mode<H: ActionProvider + Send + Sync + 'static>(
    agent: &host::Agent<H>,
    echo: &str,
) -> (String, bool) {
    host::said(
        &agent
            .tool(
                "tilo_do",
                &json!({"path": format!("{APPEARANCE}#set-mode"), "args": {"echo": echo}}),
            )
            .await,
    )
}

/// Whether `agent` is listed the appearance's setter.
async fn lists_set_mode<H: ActionProvider + Send + Sync + 'static>(agent: &host::Agent<H>) -> bool {
    let (listed, failed) = host::said(&agent.tool("tilo_ls", &json!({"path": APPEARANCE})).await);
    !failed && listed.contains("set-mode")
}

/// The person's answer to `agent`'s call of the appearance's setter, `echo`, waiting on their
/// card: the call is told it waits as their question, and ends once they answer `resolution`
/// there, as `tilo_status` follows it.
async fn person_answers_set_mode(
    host: &host::Host,
    agent: &host::Agent,
    echo: &str,
    resolution: &str,
) -> serde_json::Value {
    let started = agent
        .tool_structured(
            "tilo_do",
            &json!({"path": format!("{APPEARANCE}#set-mode"), "args": {"echo": echo}}),
        )
        .await;
    let id = started["structuredContent"]["invocation_id"]
        .as_str()
        .unwrap_or_else(|| panic!("the change waits as a call to follow: {started}"))
        .to_owned();
    let status = || async {
        agent
            .tool_structured("tilo_status", &json!({"invocation_id": id}))
            .await["structuredContent"]
            .clone()
    };
    let deadline = tilo_test_env::hang_deadline();
    let record = loop {
        let now = status().await;
        if now["status"] == "asked" {
            break now["record"]
                .as_str()
                .expect("the ask names its record")
                .to_owned();
        }
        assert_eq!(
            now["status"], "pending",
            "the change waits for the person: {now}"
        );
        assert!(
            std::time::Instant::now() < deadline,
            "the person was never asked: {now}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    host::answer_ask(host, &record, resolution).await;
    loop {
        let now = status().await;
        if !matches!(now["status"].as_str(), Some("pending" | "asked")) {
            return now;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the change never ended: {now}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The device a person's agent runs on is theirs, and admitting it there under their session
/// (`tilo mcp`) is their act: the agent gets the services this device keeps for them (their
/// settings, their session's layout) to look at, as a grant from them which Access lists, and
/// asks them before it changes any of it. Their no leaves the setting as it is, their yes changes
/// it. Once they keep it off, it neither lists nor calls them, and admitting it again never lets
/// it back.
#[test]
fn an_agent_its_person_starts_here_looks_and_asks_before_it_changes_this_device() {
    host::run(|host| async move {
        let shell = shell_of(&host);
        let page = offered(
            SETTINGS,
            tilo_app_id::apps::SETTINGS,
            APPEARANCE,
            "set-mode",
        );
        let settings = echoing(page.clone());
        let _settings = shell
            .provide(SETTINGS, &page, Arc::clone(&settings) as _)
            .await
            .unwrap();
        let agent = host.agent();
        let named = mcp_agent(host.person());
        let device = host.daemon().workspaces().device_cert().device_public_key;
        let id = tilo_action_policy::roles::agent_device_grant_id(&named, host.person(), &device);
        let policy = host
            .daemon()
            .workspaces()
            .policy_of(host.workspace())
            .await
            .unwrap();
        let grant = policy.grants.iter().find(|grant| grant.id == id);
        assert!(
            grant.is_some_and(|grant| grant.answer == Answer::Allow
                && grant.kinds == tilo_action_types::KindSet::READ),
            "admitting their agent on their own device lets it look, from them: {grant:?}"
        );
        assert!(
            lists_set_mode(&agent).await,
            "the agent is listed its settings"
        );

        let declined = person_answers_set_mode(&host, &agent, "light", "decline").await;
        assert_eq!(declined["status"], "failed", "{declined}");
        assert_eq!(declined["error"]["message"], "declined", "{declined}");
        assert!(settings.asked().is_empty(), "declined, the setting stays");
        let allowed = person_answers_set_mode(&host, &agent, "light", "approve").await;
        assert_eq!(allowed["status"], "ok", "{allowed}");
        assert_eq!(settings.asked().len(), 1, "allowed, the setting changes");

        answered(
            &host,
            tilo_action_policy::roles::agent_device_grant(
                host.workspace(),
                (&named, host.person()),
                &device,
                Answer::Deny,
                host.person(),
            ),
        )
        .await;
        assert!(
            !lists_set_mode(&agent).await,
            "an agent kept off is listed nothing this device keeps"
        );
        let (refused, failed) = sets_mode(&agent, "dark").await;
        assert!(failed, "an agent kept off is refused: {refused}");
        assert_eq!(settings.asked().len(), 1, "the seat was not asked again");

        let again = host.agent();
        assert_eq!(
            answer_here(&host, &named).await,
            Some(Answer::Deny),
            "admitting the agent again leaves the person's answer as it is"
        );
        let (refused, failed) = sets_mode(&again, "dark").await;
        assert!(failed, "admitted again, it is still kept off: {refused}");
        assert_eq!(settings.asked().len(), 1, "the seat was not asked again");
    });
}

/// A device once let its person's agent do everything there unasked, writing it a grant for
/// every kind of action. An agent holding such a grant only looks: its change still asks.
#[test]
fn an_agent_a_device_let_do_everything_before_still_asks_before_it_changes_it() {
    host::run(|host| async move {
        let shell = shell_of(&host);
        let page = offered(
            SETTINGS,
            tilo_app_id::apps::SETTINGS,
            APPEARANCE,
            "set-mode",
        );
        let settings = echoing(page.clone());
        let _settings = shell
            .provide(SETTINGS, &page, Arc::clone(&settings) as _)
            .await
            .unwrap();
        let named = mcp_agent(host.person());
        let device = host.daemon().workspaces().device_cert().device_public_key;
        let everything = tilo_action_policy::roles::agent_device_grant(
            host.workspace(),
            (&named, host.person()),
            &device,
            Answer::Allow,
            host.person(),
        );
        let key = tilo_action_policy::agent_answers::agent_key(&named, host.person());
        answered(
            &host,
            tilo_action_policy::Grant {
                id: tilo_action_policy::GrantId(format!(
                    "device-agent:{key}:{}",
                    hex::encode(device)
                )),
                ..everything
            },
        )
        .await;
        let agent = host.agent();
        let declined = person_answers_set_mode(&host, &agent, "light", "decline").await;
        assert_eq!(declined["status"], "failed", "{declined}");
        assert!(settings.asked().is_empty(), "declined, the setting stays");
    });
}

/// What the session serves the daemon on `session.services` is decided by the kinds its surfaces
/// commit: joining a workspace from the directory (open, look, a link or code), copying an invite
/// link and adding an agent each reach outside, so an agent its person lets look asks them first,
/// the session's service never called meanwhile.
#[test]
fn an_agent_asks_before_the_sessions_services_reach_outside_for_it() {
    host::run(|host| async move {
        const SERVICES: &str = runtime_collab::wire::shell::SESSION_SERVICES;
        let shell = shell_of(&host);
        let surfaces = tilolang_tilo::platform::device_surfaces().unwrap();
        let mut rows = Vec::new();
        for (kind, verb) in [
            ("workspace_directory", "open"),
            ("workspace_directory", "look"),
            ("workspace_directory", "link-or-code"),
            ("invite_sheet", "copy"),
            ("workspace_settings", "add-agent"),
        ] {
            let committed = surfaces
                .iter()
                .filter(|surface| surface.kind == kind)
                .flat_map(|surface| &surface.verbs)
                .find(|declared| declared.id == verb)
                .unwrap_or_else(|| panic!("the session's {kind} offers {verb}"))
                .kind;
            let mut page = offered(SERVICES, "so.tilo.shell", &format!("desktop:{kind}"), verb);
            for row in &mut page.rows {
                if let Some(descriptor) = row.action.as_mut() {
                    descriptor.contract.kind = committed;
                }
            }
            rows.append(&mut page.rows);
        }
        let page = CataloguePage::from_rows("1".into(), rows, &CatalogueQuery::default());
        let services = echoing(page.clone());
        let _services = shell
            .provide(SERVICES, &page, Arc::clone(&services) as _)
            .await
            .unwrap();
        let agent = host.agent();
        for path in [
            "session/desktop:workspace_directory#open",
            "session/desktop:workspace_directory#look",
            "session/desktop:workspace_directory#link-or-code",
            "session/desktop:invite_sheet#copy",
            "session/desktop:workspace_settings#add-agent",
        ] {
            let (asked, failed) = host::said(
                &agent
                    .tool("tilo_do", &json!({"path": path, "args": {"echo": "on"}}))
                    .await,
            );
            assert!(
                !failed && asked.starts_with("asked:"),
                "{path} waits for the person: {asked}"
            );
        }
        assert!(
            services.asked().is_empty(),
            "the session's service waits too"
        );
    });
}

/// Whether an agent may use the device is its person's answer alone: an agent kept off that calls
/// the action letting itself back on, from wherever it reaches it, is refused, the provider never
/// asked and its grant unchanged, while the person's own call of it goes through.
#[test]
fn an_agent_cannot_let_itself_onto_the_device() {
    host::run(|host| async move {
        const ACCESS: &str = "session.access";
        let shell = shell_of(&host);
        let mut page = offered(ACCESS, "so.tilo.shell", "access/agents", "set-agent-device");
        for row in &mut page.rows {
            if let Some(descriptor) = row.action.as_mut() {
                descriptor.contract.kind = tilo_actions::ActionKind::Outside;
                descriptor
                    .contract
                    .tags
                    .push(tilo_actions::PERSON_ANSWERS_TAG.to_owned());
            }
        }
        let access = echoing(page.clone());
        let _access = shell
            .provide(ACCESS, &page, Arc::clone(&access) as _)
            .await
            .unwrap();
        // A look at the board, which an agent its person let in makes without asking them.
        let mut board_page = offered(BOARD, "so.tilo.shell", "board/notes", "pin-note");
        for row in &mut board_page.rows {
            if let Some(descriptor) = row.action.as_mut() {
                descriptor.contract.kind = tilo_actions::ActionKind::Read;
            }
        }
        let board = echoing(board_page.clone());
        let _board = shell
            .provide(BOARD, &board_page, Arc::clone(&board) as _)
            .await
            .unwrap();
        let agent = host.agent();
        let named = mcp_agent(host.person());
        let call = |path: &'static str| {
            let agent = &agent;
            async move {
                host::said(
                    &agent
                        .tool("tilo_do", &json!({"path": path, "args": {"echo": "on"}}))
                        .await,
                )
            }
        };
        let (pinned, failed) = call("shell/board/notes#pin-note").await;
        assert!(
            !failed && pinned.contains("on"),
            "the agent reaches the session's own actions: {pinned}"
        );
        let (refused, failed) = call("shell/access/agents#set-agent-device").await;
        assert!(
            failed,
            "an agent does not answer for its own reach: {refused}"
        );
        assert!(access.asked().is_empty(), "the provider was never asked");

        let device = host.daemon().workspaces().device_cert().device_public_key;
        answered(
            &host,
            tilo_action_policy::roles::agent_device_grant(
                host.workspace(),
                (&named, host.person()),
                &device,
                Answer::Deny,
                host.person(),
            ),
        )
        .await;
        let (refused, failed) = call("shell/access/agents#set-agent-device").await;
        assert!(failed, "kept off, it cannot let itself back on: {refused}");
        assert!(access.asked().is_empty(), "the provider was never asked");
        assert_eq!(
            answer_here(&host, &named).await,
            Some(Answer::Deny),
            "nothing was written: the person's answer stands"
        );

        // The person's own call of it is theirs to make.
        let (own, person) = host
            .daemon()
            .own_shell_in(host.workspace())
            .expect("the person's shell reaches their workspace");
        let receipt = own
            .invoke(
                &person,
                host::call(
                    ACCESS,
                    ActionAddress::new("access/agents", "set-agent-device"),
                    &json!({"echo": "on"}),
                ),
            )
            .await
            .expect("the dispatch answers")
            .unwrap_or_else(|error| panic!("the person's own call is taken: {error:?}"));
        assert!(
            !matches!(receipt.status, ReceiptStatus::Rejected { .. }),
            "the person's own call goes through: {receipt:?}"
        );
        assert_eq!(access.asked().len(), 1, "the provider answered the person");
    });
}

/// Where an agent runs grants it nothing: a turn of the person's agent this device makes no grant
/// for (as a server runs a member's turns) reaches none of what the device keeps, a grant on
/// another device of theirs does not reach this one, and a grant here from anyone but this
/// device's person counts for nothing. The device's person granting it here lets it in.
#[test]
fn an_agent_reaches_this_device_only_by_its_persons_grant_here() {
    host::run(|host| async move {
        let shell = shell_of(&host);
        let page = offered(
            SETTINGS,
            tilo_app_id::apps::SETTINGS,
            APPEARANCE,
            "set-mode",
        );
        let settings = echoing(page.clone());
        let _settings = shell
            .provide(SETTINGS, &page, Arc::clone(&settings) as _)
            .await
            .unwrap();
        // The person's agent, made in the workspace as the Assistant app makes one.
        crate::language::hosted_turns::make_scout(&host).await;
        let turn = host.turn_agent("scout", "Scout");
        assert!(
            !lists_set_mode(&turn).await,
            "an agent with no grant here is listed nothing this device keeps"
        );
        let (refused, failed) = sets_mode(&turn, "light").await;
        assert!(failed, "an agent with no grant here is refused: {refused}");

        answered(
            &host,
            tilo_action_policy::roles::agent_device_grant(
                host.workspace(),
                ("scout", host.person()),
                &[7; 32],
                Answer::Allow,
                host.person(),
            ),
        )
        .await;
        let (refused, failed) = sets_mode(&turn, "light").await;
        assert!(
            failed,
            "a grant on another device reaches nothing here: {refused}"
        );
        assert!(settings.asked().is_empty(), "the seat was never asked");

        let device = host.daemon().workspaces().device_cert().device_public_key;
        answered(
            &host,
            tilo_action_policy::roles::agent_device_grant(
                host.workspace(),
                ("scout", host.person()),
                &device,
                Answer::Allow,
                host.person(),
            ),
        )
        .await;
        assert!(
            lists_set_mode(&turn).await,
            "granted here, it is listed them"
        );
        let (done, failed) = sets_mode(&turn, "light").await;
        assert!(
            !failed && done.contains("light"),
            "granted here, it sets them: {done}"
        );
    });
}

/// A device that is not the agent's person's own writes them no grant when it makes their agent
/// its key, as a server running a member's turns does: the member's agent reaches what the
/// server keeps only once the server's person grants it.
#[test]
fn a_device_not_the_agents_persons_own_grants_it_nothing() {
    host::run(|host| async move {
        let member: [u8; 32] = [9; 32];
        let caller = Caller::delegated_agent("their-agent", member, [10; 32])
            .in_workspace(host.workspace().to_owned());
        let granted = tilo_app_host::agents::agent_on_device::grant_device_once(
            host.daemon().workspaces(),
            host.workspace(),
            &caller,
        )
        .await
        .expect("the workspace is read");
        assert!(
            !granted,
            "a device not the member's own grants their agent nothing"
        );
        let policy = host
            .daemon()
            .workspaces()
            .policy_of(host.workspace())
            .await
            .unwrap();
        assert!(
            policy
                .grants
                .iter()
                .all(
                    |grant| tilo_action_policy::roles::agent_device_of(grant.id.as_str())
                        .is_none_or(|(agent, _, _)| agent != "their-agent")
                ),
            "no grant for the member's agent on this device"
        );
    });
}
