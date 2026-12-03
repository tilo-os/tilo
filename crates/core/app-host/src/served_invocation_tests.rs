// Native launcher-authenticated dispatch for informational progress tests.
struct ProgressFixtureLaunch {
    app: String,
    workspace: String,
}
impl crate::services::LauncherServices for ProgressFixtureLaunch {
    fn applications(&self) -> Vec<crate::services::LaunchableApplication> {
        Vec::new()
    }
    fn launch(
        &self,
        _: &str,
        _: &tilo_desktop_model::Workspace,
        _: Option<&str>,
        _: &crate::services::LaunchPlace,
    ) -> Result<(), String> {
        Err("fixture never launches apps".into())
    }
    fn attest_process(&self, pid: u32, app: &str, workspace: &str) -> bool {
        pid == std::process::id() && app == self.app && workspace == self.workspace
    }
}
fn progress_descriptors() -> Vec<runtime_collab::ActionDescriptor> {
    descriptors_executing(tilo_actions::ExecutionMode::Background { cancellable: true })
}
/// The app's check action, declaring `execution`.
fn descriptors_executing(
    execution: tilo_actions::ExecutionMode,
) -> Vec<runtime_collab::ActionDescriptor> {
    let directory = signed_worker::directory_state("reported-check-r1");
    let mut check = directory.borrow().row().descriptor.unwrap();
    check.address.action = tilo_action_services::approved_checks::ACTION_ID.into();
    check.kind = tilo_actions::OperationKind::Effect;
    check.semantic_identity = Some(tilo_actions::ResourceSemanticIdentity {
        kind: check.resource_kind.clone(),
        key: "check".into(),
    });
    check.contract = tilo_actions::ActionContract {
        kind: tilo_actions::ActionKind::Undoable,
        result: tilo_actions::ResultSpec::Job,
        execution,
        // Its one declared step: the declared probe's run.
        effects: vec![tilo_actions::ActionEffect::new(
            DECLARED_PROBE,
            "checks",
            "run",
        )],
        ..Default::default()
    };
    vec![check]
}
async fn progress_native_connection(
    workspace: &signed_worker::OriginalWorkspace,
    providers: tilo_workspace_service::workspaces::providers::Providers,
) -> Result<
    (
        Arc<AppBrokerState>,
        signed_worker::Connection,
        Rc<LocalActionDirectoryRegistry>,
    ),
    String,
> {
    progress_native_connection_with(workspace, providers, None).await
}

/// [`progress_native_connection`], its device keeping account passwords with `vault`.
async fn progress_native_connection_with(
    workspace: &signed_worker::OriginalWorkspace,
    providers: tilo_workspace_service::workspaces::providers::Providers,
    vault: Option<Arc<dyn crate::services::BrowserServiceSessionServices>>,
) -> Result<
    (
        Arc<AppBrokerState>,
        signed_worker::Connection,
        Rc<LocalActionDirectoryRegistry>,
    ),
    String,
> {
    // The replacement broker reuses the workspace's journal, which has one writer.
    drop(
        workspace
            .state
            .journal
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .take(),
    );
    let (state, bridge) = AppBrokerState::test_state(
        Some(workspace.membership.authority()),
        ProcessServices {
            launcher: Some(Arc::new(ProgressFixtureLaunch {
                app: workspace.route.app_id.clone(),
                workspace: workspace.route.cluster_id.clone(),
            })),
            providers: Some(providers),
            browser_service_sessions: vault,
            // The person's agent the workspace's record lists.
            agents: Some(Arc::new(
                crate::test_support::KeptAgents::default().listing(
                    &workspace.route.cluster_id,
                    (AGENT, &person_id_for_root(workspace.cert.user_public_key)),
                ),
            )),
            ..workspace.membership.services()
        },
    );
    assert!(
        state
            .certificate_authority
            .set(workspace.authority.clone())
            .is_ok()
    );
    let directories = Rc::new(LocalActionDirectoryRegistry::new(bridge));
    let (server, mut client) = std::os::unix::net::UnixStream::pair().unwrap();
    std::io::Write::write_all(&mut client, &launcher::services::COLLAB_LAUNCH_MAGIC).unwrap();
    let handoff = serde_json::to_vec(&serde_json::json!({
        "protocol":launcher::services::COLLAB_LAUNCH_PROTOCOL_VERSION,
        "app_id":workspace.route.app_id,"workspace_id":workspace.route.cluster_id,
    }))
    .unwrap();
    std::io::Write::write_all(
        &mut client,
        &launcher::services::COLLAB_LAUNCH_FRAMING
            .encode(&handoff)
            .unwrap(),
    )
    .unwrap();
    let (rpc, server, client) = signed_worker::rpc_pair(
        state.clone(),
        997,
        server,
        client,
        None,
        directories.clone(),
    );
    let handle = opened(&rpc, &workspace.route.channel_key())
        .await
        .map_err(|error| error.to_string())?;
    Ok((
        state,
        signed_worker::Connection {
            handle,
            server,
            client,
        },
        directories,
    ))
}
/// The host's own person on their own device, as the shell's certified
/// session presents them.
fn person(workspace: &signed_worker::OriginalWorkspace) -> (tilo_actions::remote::Caller, Vec<u8>) {
    (
        tilo_actions::remote::Caller::authenticated(
            workspace.cert.user_public_key,
            workspace.cert.device_public_key,
        )
        .in_workspace(&workspace.route.cluster_id)
        .in_new_execution(),
        signed_worker::presentation(&workspace.route.cluster_id, &workspace.cert, &workspace.key),
    )
}

/// Drive `pending` while the broker's turn resolves directories, as its
/// accept loop does.
#[allow(
    clippy::panic,
    reason = "test code included into the broker module: clippy does not see the cfg(test) on its include!, so it reads the test's checks as production code"
)]
async fn on_broker_turn<T>(
    (state, directories): (&Arc<AppBrokerState>, &Rc<LocalActionDirectoryRegistry>),
    mut pending: tilo_actions::remote::Pending<T>,
) -> T {
    tilo_test_env::within("the broker answers the person", async {
        loop {
            state.take_turn(directories);
            match pending.poll_ready() {
                tilo_actions::remote::PendingPoll::Ready(answer) => return answer,
                tilo_actions::remote::PendingPoll::Waiting => tokio::task::yield_now().await,
                tilo_actions::remote::PendingPoll::Abandoned => panic!("the request was dropped"),
            }
        }
    })
    .await
}

/// The person's certified session with the host: what they ask and
/// cancel there is theirs.
struct PersonSession {
    caller: tilo_actions::remote::Caller,
    provider: Arc<dyn tilo_actions::remote::ActionProvider + Send + Sync>,
}

impl PersonSession {
    fn open(state: &Arc<AppBrokerState>, workspace: &signed_worker::OriginalWorkspace) -> Self {
        let (caller, evidence) = person(workspace);
        Self::of(state, caller, &evidence)
    }

    /// The certified session of whoever `evidence` presents, as `caller`.
    fn of(
        state: &Arc<AppBrokerState>,
        caller: tilo_actions::remote::Caller,
        evidence: &[u8],
    ) -> Self {
        let provider = state
            .certified_local_action_provider(&caller, evidence, false)
            .unwrap();
        Self { caller, provider }
    }

    /// A run of the person's agent [`AGENT`], delegated by their admission on their device, which
    /// calls as the agent.
    fn agent(state: &Arc<AppBrokerState>, workspace: &signed_worker::OriginalWorkspace) -> Self {
        let (person, evidence) = person(workspace);
        let provider = state
            .certified_agent_run(&person, evidence.as_slice(), (AGENT, None))
            .unwrap();
        let caller = tilo_actions::remote::Caller::delegated_agent(
            AGENT,
            workspace.cert.user_public_key,
            workspace.cert.device_public_key,
        )
        .in_workspace(&workspace.route.cluster_id)
        .in_new_execution();
        Self { caller, provider }
    }

    /// Ask `peer`'s approved check on `resource`.
    async fn runs_check(
        &self,
        broker: (&Arc<AppBrokerState>, &Rc<LocalActionDirectoryRegistry>),
        peer: u64,
        resource: &str,
    ) -> tilo_actions::remote::InvocationReceipt {
        let request = signed_worker::invoke_request(
            &peer.to_string(),
            resource,
            tilo_action_services::approved_checks::ACTION_ID,
            Some(serde_json::json!({"check_id": "regression"})),
        );
        let receipt = on_broker_turn(broker, self.provider.invoke(&self.caller, request))
            .await
            .unwrap();
        assert!(
            matches!(
                receipt.status,
                tilo_actions::remote::ReceiptStatus::Accepted
            ),
            "{receipt:?}"
        );
        receipt
    }

    /// Cancel the check `invocation` they asked.
    async fn cancels(
        &self,
        broker: (&Arc<AppBrokerState>, &Rc<LocalActionDirectoryRegistry>),
        invocation: tilo_actions::InvocationId,
    ) {
        self.tries_to_cancel(broker, invocation).await.unwrap();
    }

    /// What their cancel of `invocation` is answered.
    async fn tries_to_cancel(
        &self,
        broker: (&Arc<AppBrokerState>, &Rc<LocalActionDirectoryRegistry>),
        invocation: tilo_actions::InvocationId,
    ) -> Result<(), tilo_actions::remote::ActionCallError> {
        on_broker_turn(broker, self.provider.cancel(&self.caller, &invocation)).await
    }

    /// What they read of `invocation` once it ended.
    async fn ended(
        &self,
        (state, directories): (&Arc<AppBrokerState>, &Rc<LocalActionDirectoryRegistry>),
        invocation: tilo_actions::InvocationId,
    ) -> tilo_actions::InvocationUpdate {
        tilo_test_env::within("the invocation ends", async {
            loop {
                state.take_turn(directories);
                if let Some(observed) = self.provider.observe(&self.caller, &invocation)
                    && observed.update.is_terminal()
                {
                    return observed.update;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
    }
}

async fn progress_parent(
    (state, directories): (&Arc<AppBrokerState>, &Rc<LocalActionDirectoryRegistry>),
    workspace: &signed_worker::OriginalWorkspace,
    connection: &signed_worker::Connection,
    descriptors: &[runtime_collab::ActionDescriptor],
    peer: u64,
) -> (
    runtime_collab::InvocationStream,
    runtime_collab::Invocation,
    PersonSession,
) {
    connection
        .handle
        .publish_actions(descriptors)
        .await
        .unwrap();
    let stream = connection
        .handle
        .subscribe_stable_invocations()
        .await
        .unwrap();
    let session = PersonSession::open(state, workspace);
    let accepted = session
        .runs_check((state, directories), peer, "workspace:atlas")
        .await;
    let parent = stream.read().await.unwrap();
    assert_eq!(parent.invocation_uuid, *accepted.invocation.0.as_bytes());
    (stream, parent, session)
}

/// A device provider an app's action declares as its step, as the device's approved checks are:
/// it keeps what the dispatch told it the call is a step of, says how far it got, and ends when the
/// test ends it.
/// What a provider was told a call serves: the app, workspace, record and action of the
/// delivered invocation.
type Told = (String, String, String, tilo_actions::ActionAddress);

#[derive(Default)]
struct ServedProbe {
    seen: Mutex<Vec<Option<Told>>>,
    ends: Mutex<Vec<tilo_actions::remote::Completer<tilo_actions::remote::Outcome>>>,
    /// Each call's flag its caller's cancel sets.
    stops: Mutex<Vec<Arc<std::sync::atomic::AtomicBool>>>,
}

const DECLARED_PROBE: &str = "tilo.declared-probe";
/// The person's agent.
const AGENT: &str = "scout";
const UNDECLARED_PROBE: &str = "tilo.undeclared-probe";

fn probe_rows(provider: &str) -> Vec<tilo_actions::api::PlacedAction> {
    let descriptor = tilo_actions::ActionDescriptor {
        did: None,
        state: tilo_actions::ActionState::default(),
        semantic_identity: None,
        address: tilo_actions::ActionAddress::new("checks", "run"),
        resource_kind: provider.to_owned(),
        resource_label: "Checks".to_owned(),
        action_label: "Run".to_owned(),
        keywords: Vec::new(),
        icon: None,
        description: None,
        locus: tilo_actions::ExecutionLocus::ClientLocal,
        kind: tilo_actions::OperationKind::Effect,
        contract: tilo_actions::ActionContract {
            kind: tilo_actions::ActionKind::Undoable,
            execution: tilo_actions::ExecutionMode::Background { cancellable: true },
            ..Default::default()
        },
        input: tilo_actions::api::InputSpec::None,
        params: vec![tilo_actions::params::ActionParam::required(
            "check_id",
            tilo_actions::params::ParamType::Text,
            "The check",
        )],
        view: None,
    };
    tilo_actions::remote::admitted::top_level(vec![descriptor])
}

impl ServedProbe {
    fn start(
        &self,
        admitted: &tilo_actions::remote::Admitted,
    ) -> Result<tilo_actions::remote::Pending<tilo_actions::remote::Outcome>, String> {
        self.seen
            .lock()
            .unwrap()
            .push(admitted.serving.as_ref().map(|serving| {
                (
                    serving.app().to_owned(),
                    serving.workspace().to_owned(),
                    serving.record().to_owned(),
                    serving.address().clone(),
                )
            }));
        let serving = admitted
            .serving
            .as_ref()
            .ok_or("no invocation this runs for")?;
        serving.recheck()?;
        (admitted.progress)("tests", Some(1), Some(2));
        self.stops.lock().unwrap().push(Arc::clone(&admitted.stop));
        let (end, outcome) = tilo_actions::remote::pending();
        self.ends.lock().unwrap().push(end);
        Ok(outcome)
    }
}

/// The probe as the provider of the step the action declares.
struct Served(Arc<ServedProbe>);
impl tilo_actions::remote::Admits for Served {
    const PROVIDER: &'static str = DECLARED_PROBE;
    const APP: &'static str = tilo_app_id::apps::SETTINGS;
    fn rows(&self) -> Vec<tilo_actions::api::PlacedAction> {
        probe_rows(DECLARED_PROBE)
    }
    fn start(
        &self,
        _: &tilo_actions::remote::Caller,
        _: &tilo_actions::remote::InvokeRequest,
        admitted: &tilo_actions::remote::Admitted,
    ) -> Result<tilo_actions::remote::Pending<tilo_actions::remote::Outcome>, String> {
        self.0.start(admitted)
    }
}

/// The same probe as a provider of this device the action declares no step of.
struct Other(Arc<ServedProbe>);
impl tilo_actions::remote::Admits for Other {
    const PROVIDER: &'static str = UNDECLARED_PROBE;
    const APP: &'static str = tilo_app_id::apps::SETTINGS;
    fn rows(&self) -> Vec<tilo_actions::api::PlacedAction> {
        probe_rows(UNDECLARED_PROBE)
    }
    fn start(
        &self,
        _: &tilo_actions::remote::Caller,
        _: &tilo_actions::remote::InvokeRequest,
        admitted: &tilo_actions::remote::Admitted,
    ) -> Result<tilo_actions::remote::Pending<tilo_actions::remote::Outcome>, String> {
        self.0.start(admitted)
    }
}

/// What the app's connection hears back when it calls `provider`'s run as the work of `parent`.
async fn app_calls(
    connection: &signed_worker::Connection,
    provider: &str,
    parent: tilo_actions::InvocationId,
) -> (
    tilo_actions::InvocationId,
    tilo_actions::remote::RemoteActionMessage,
) {
    let request = probe_call(provider, Some(parent));
    let invocation = request.invocation;
    (invocation, app_sends(connection, request).await)
}

/// A call of `provider`'s run, as the work of `parent` where it names one.
fn probe_call(
    provider: &str,
    parent: Option<tilo_actions::InvocationId>,
) -> tilo_actions::remote::InvokeRequest {
    tilo_actions::remote::InvokeRequest {
        asks: false,
        invocation: tilo_actions::InvocationId::new(),
        target: tilo_actions::remote::RemoteActionTarget {
            provider: provider.to_owned(),
            address: tilo_actions::ActionAddress::new("checks", "run"),
        },
        argument: tilo_actions::remote::InvokeArgument::Json(
            serde_json::json!({"check_id": "regression"})
                .as_object()
                .cloned()
                .unwrap(),
        ),
        context: None,
        confirmation: None,
        revision: None,
        on_behalf_of: parent,
        wait_ms: None,
        appearance: None,
        signed: None,
    }
}

/// What the app's connection hears back when it sends `request` as it is.
async fn app_sends(
    connection: &signed_worker::Connection,
    request: tilo_actions::remote::InvokeRequest,
) -> tilo_actions::remote::RemoteActionMessage {
    use tilo_actions::remote::{RemoteActionFrame, RemoteActionMessage};
    let frame = RemoteActionFrame::new(RemoteActionMessage::Invoke(request))
        .encode()
        .unwrap();
    RemoteActionFrame::decode(&connection.handle.remote_action(&frame).await.unwrap())
        .unwrap()
        .message
}

/// What the app's connection reads of its call `invocation` once it moved on.
async fn app_observes(
    connection: &signed_worker::Connection,
    invocation: tilo_actions::InvocationId,
) -> tilo_actions::remote::RemoteActionMessage {
    use tilo_actions::remote::{RemoteActionFrame, RemoteActionMessage};
    let frame = RemoteActionFrame::new(RemoteActionMessage::Observe {
        correlation: 1,
        invocation,
        wait_ms: None,
        seen: None,
    })
    .encode()
    .unwrap();
    RemoteActionFrame::decode(&connection.handle.remote_action(&frame).await.unwrap())
        .unwrap()
        .message
}

/// The app's connection cancels its call `invocation`, as a run passes its cancel on.
async fn app_cancels(
    connection: &signed_worker::Connection,
    invocation: tilo_actions::InvocationId,
) {
    use tilo_actions::remote::{RemoteActionFrame, RemoteActionMessage};
    let frame = RemoteActionFrame::new(RemoteActionMessage::Cancel { invocation })
        .encode()
        .unwrap();
    connection.handle.remote_action(&frame).await.unwrap();
}

/// The app's call `invocation`'s end, once it ended.
async fn app_call_ended(
    connection: &signed_worker::Connection,
    invocation: tilo_actions::InvocationId,
) -> tilo_actions::InvocationUpdate {
    tilo_test_env::within("the call ends", async {
        loop {
            if let tilo_actions::remote::RemoteActionMessage::Update {
                state: Some(followed),
                ..
            } = app_observes(connection, invocation).await
                && followed.update.is_terminal()
            {
                return followed.update;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
}

fn status_of(
    answer: &tilo_actions::remote::RemoteActionMessage,
) -> Option<&tilo_actions::remote::ReceiptStatus> {
    match answer {
        tilo_actions::remote::RemoteActionMessage::Receipt(receipt) => Some(&receipt.status),
        _ => None,
    }
}

/// An app's call made inside an invocation delivered to its connection, to an action that
/// invocation's action declares as its step, is covered by the yes the invocation was given: its
/// provider is told exactly that invocation, as delivered, and nobody is asked again; it is
/// followed through the progress it reports to its end. A call to an action the parent declares
/// no step of is decided as any call continuing it, its provider told of no invocation, and
/// naming an invocation not delivered to the connection is refused, a cancelled one too.
#[tokio::test(flavor = "current_thread")]
#[allow(
    clippy::too_many_lines,
    reason = "one app connection's calls, from its delivered invocation to its cancellation"
)]
async fn an_apps_call_for_a_delivered_invocation_reaches_the_device_as_that_invocations_work() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let workspace = signed_worker::OriginalWorkspace::new(
                tilo_user_identity::DeviceCapabilities::primary(),
                None,
                None,
            );
            let probe = Arc::new(ServedProbe::default());
            let providers = tilo_workspace_service::workspaces::providers::Providers::default();
            providers.provide(
                DECLARED_PROBE,
                tilo_app_id::apps::SETTINGS,
                tilo_workspace_service::workspaces::providers::Reach::ThisDevice,
                Arc::new(Served(Arc::clone(&probe))),
            );
            providers.provide(
                UNDECLARED_PROBE,
                tilo_app_id::apps::SETTINGS,
                tilo_workspace_service::workspaces::providers::Reach::ThisDevice,
                Arc::new(Other(Arc::clone(&probe))),
            );
            // Another app's action, another app's own provider, and a provider a program serves:
            // the action declares each, and none is a step of it, as only the device's are.
            let app = "so.tilo.notes";
            let workspace_id = &workspace.route.cluster_id;
            let token = tilo_actions::remote::application_provider_token(workspace_id, app);
            let here = tilo_workspace_service::workspaces::providers::Reach::ThisDevice;
            let other = || Arc::new(Other(Arc::clone(&probe)));
            providers.provide_app(workspace_id, app, here, other());
            providers.provide_own("tilo.its-own", app, here, other());
            providers.serve("tilo.served", app, here, other()).unwrap();
            let foreign = [token.as_str(), "tilo.its-own", "tilo.served"];
            let mut descriptors = progress_descriptors();
            for provider in foreign {
                let step = tilo_actions::ActionEffect::new(provider, "checks", "run");
                descriptors[0].contract.effects.push(step);
            }
            let (state, connection, directories) =
                progress_native_connection(&workspace, providers)
                    .await
                    .unwrap();
            let broker = (&state, &directories);
            let (_invocations, parent, session) =
                progress_parent(broker, &workspace, &connection, &descriptors, 997).await;
            let parent = tilo_actions::InvocationId(uuid::Uuid::from_bytes(parent.invocation_uuid));

            // The work of the delivered invocation runs, told that invocation, and nobody is
            // asked again.
            let (call, answer) = app_calls(&connection, DECLARED_PROBE, parent).await;
            assert!(
                matches!(status_of(&answer).expect("the call is answered with its receipt"), tilo_actions::remote::ReceiptStatus::Accepted),
                "{answer:?}"
            );
            let route = &workspace.route;
            assert_eq!(
                probe.seen.lock().unwrap().as_slice(),
                [Some((
                    route.app_id.clone(),
                    route.cluster_id.clone(),
                    route.document_id.clone(),
                    tilo_actions::ActionAddress::new(
                        "workspace:atlas",
                        tilo_action_services::approved_checks::ACTION_ID
                    ),
                ))],
                "the provider is told the delivered invocation, as delivered"
            );
            // How far it got is read by whoever follows the call.
            let observed = app_observes(&connection, call).await;
            let tilo_actions::remote::RemoteActionMessage::Update {
                state: Some(followed),
                ..
            } = observed
            else {
                panic!("the running call is followed: {observed:?}");
            };
            assert!(
                matches!(
                    &followed.update,
                    tilo_actions::InvocationUpdate::Progress { phase, completed: Some(1), total: Some(2), .. }
                        if phase == "tests"
                ),
                "{followed:?}"
            );
            probe.ends.lock().unwrap().pop().unwrap().complete(Ok(tilo_actions::ActionOutput {
                value: Some(serde_json::json!({"outcome": "exited"})),
                ..Default::default()
            }));
            let ended = tilo_test_env::within("the work ends", async {
                loop {
                    if let tilo_actions::remote::RemoteActionMessage::Update {
                        state: Some(followed),
                        ..
                    } = app_observes(&connection, call).await
                        && followed.update.is_terminal()
                    {
                        return followed.update;
                    }
                    tokio::task::yield_now().await;
                }
            })
            .await;
            assert!(
                matches!(ended, tilo_actions::InvocationUpdate::Succeeded { .. }),
                "{ended:?}"
            );

            // A step the action does not declare is no part of what its yes covered: it is
            // decided as any call continuing the invocation, and its provider is told of no
            // invocation it is a step of.
            let (_, answer) = app_calls(&connection, UNDECLARED_PROBE, parent).await;
            assert!(
                !matches!(
                    status_of(&answer).expect("the call is answered with its receipt"),
                    tilo_actions::remote::ReceiptStatus::Accepted
                        | tilo_actions::remote::ReceiptStatus::Completed { .. }
                ),
                "{answer:?}"
            );
            assert_eq!(
                probe.seen.lock().unwrap().last(),
                Some(&None),
                "an undeclared step's provider is never told the invocation"
            );
            for provider in foreign {
                app_calls(&connection, provider, parent).await;
            }
            let seen = probe.seen.lock().unwrap().len();
            assert!(probe.seen.lock().unwrap()[1..].iter().all(Option::is_none));

            // An invocation this connection was not delivered is no invocation to work for.
            let (_, answer) =
                app_calls(&connection, DECLARED_PROBE, tilo_actions::InvocationId::new()).await;
            assert!(
                matches!(
                    status_of(&answer).expect("the call is answered with its receipt"),
                    tilo_actions::remote::ReceiptStatus::Rejected {
                        error: tilo_actions::remote::ActionCallError::NotPermitted
                    }
                ),
                "{answer:?}"
            );
            assert_eq!(
                probe.seen.lock().unwrap().len(),
                seen,
                "the provider is never handed it"
            );

            // Once the person cancels the invocation, nothing is its step any more: no call
            // starts as its work.
            session.cancels(broker, parent).await;
            let (_, answer) = app_calls(&connection, DECLARED_PROBE, parent).await;
            assert!(
                !matches!(
                    status_of(&answer).expect("the call is answered with its receipt"),
                    tilo_actions::remote::ReceiptStatus::Accepted
                        | tilo_actions::remote::ReceiptStatus::Completed { .. }
                ),
                "{answer:?}"
            );
            assert!(
                probe.seen.lock().unwrap()[seen..].iter().all(Option::is_none),
                "a cancelled invocation's step is never handed on as its work"
            );
        })
        .await;
}

/// An action that declares no cancellation of its own can be cancelled while it waits on a step
/// that can be stopped, in any language: the dispatch admits the cancel because the step it
/// recorded for the invocation, as the app's verified connection was delivered it, still runs.
/// The cancel reaches the app, which passes it on to its call, and the step stops; the
/// invocation answers cancelled. An invocation that waits on no such step is refused, and a
/// cancel never reaches a step another invocation waits on.
#[tokio::test(flavor = "current_thread")]
#[allow(
    clippy::too_many_lines,
    reason = "one invocation's cancel, from its refusal to its step's stop and its answer"
)]
async fn an_invocation_waiting_on_a_cancellable_step_can_be_cancelled() {
    tokio::task::LocalSet::new()
        .run_until(async {
            use std::sync::atomic::Ordering;
            let workspace = signed_worker::OriginalWorkspace::new(
                tilo_user_identity::DeviceCapabilities::primary(),
                None,
                None,
            );
            let probe = Arc::new(ServedProbe::default());
            let providers = tilo_workspace_service::workspaces::providers::Providers::default();
            providers.provide(
                DECLARED_PROBE,
                tilo_app_id::apps::SETTINGS,
                tilo_workspace_service::workspaces::providers::Reach::ThisDevice,
                Arc::new(Served(Arc::clone(&probe))),
            );
            // The action declares no cancellation of its own.
            let descriptors = descriptors_executing(tilo_actions::ExecutionMode::Background {
                cancellable: false,
            });
            let (state, connection, directories) =
                progress_native_connection(&workspace, providers)
                    .await
                    .unwrap();
            let broker = (&state, &directories);
            let (invocations, waiting, session) =
                progress_parent(broker, &workspace, &connection, &descriptors, 997).await;
            let parent =
                tilo_actions::InvocationId(uuid::Uuid::from_bytes(waiting.invocation_uuid));
            let other = session
                .runs_check(broker, 997, "workspace:atlas")
                .await
                .invocation;
            assert_eq!(
                invocations.read().await.unwrap().invocation_uuid,
                *other.0.as_bytes()
            );

            // Waiting on nothing that can be stopped, it cannot be cancelled.
            let refused = session.tries_to_cancel(broker, parent).await;
            assert!(
                matches!(
                    &refused,
                    Err(tilo_actions::remote::ActionCallError::NotCancellable { reason })
                        if reason == "the action did not declare cooperative cancellation"
                ),
                "{refused:?}"
            );

            // Once its app's call of a step that can be stopped runs as its work, it can.
            let (call, answer) = app_calls(&connection, DECLARED_PROBE, parent).await;
            assert!(
                matches!(
                    status_of(&answer).expect("the call is answered with its receipt"),
                    tilo_actions::remote::ReceiptStatus::Accepted
                ),
                "{answer:?}"
            );
            let step = Arc::clone(probe.stops.lock().unwrap().last().unwrap());

            // Another invocation of the same action and app waits on no step: its cancel is
            // refused, and the step another invocation waits on runs on.
            let refused = session.tries_to_cancel(broker, other).await;
            assert!(
                matches!(
                    &refused,
                    Err(tilo_actions::remote::ActionCallError::NotCancellable { .. })
                ),
                "{refused:?}"
            );
            assert!(
                !step.load(Ordering::Acquire),
                "a cancel never reaches a step another invocation waits on"
            );

            session.cancels(broker, parent).await;
            assert!(
                !step.load(Ordering::Acquire),
                "the cancel reaches the app, which stops what its run waits on"
            );
            assert!(
                connection
                    .handle
                    .invocation_cancellation(waiting.id)
                    .await
                    .unwrap(),
                "the app is told its invocation was cancelled"
            );
            app_cancels(&connection, call).await;
            assert!(
                step.load(Ordering::Acquire),
                "the app's cancel of its call stops the step"
            );
            probe
                .ends
                .lock()
                .unwrap()
                .pop()
                .unwrap()
                .complete(Err(Box::new(tilo_actions::ActionFailure {
                    code: "stopped".into(),
                    message: "the check stopped".into(),
                    details: None,
                    retryable: false,
                })));
            assert!(
                matches!(
                    app_call_ended(&connection, call).await,
                    tilo_actions::InvocationUpdate::Cancelled { .. }
                ),
                "the stopped step answers cancelled"
            );
            let cancelled = tilo_actions::InvocationUpdate::Cancelled {
                invocation: parent,
                message: Some("the check stopped".into()),
            };
            connection
                .handle
                .update_invocation(waiting.id, &serde_json::to_string(&cancelled).unwrap())
                .await
                .unwrap();
            assert!(
                matches!(
                    session.ended(broker, parent).await,
                    tilo_actions::InvocationUpdate::Cancelled { .. }
                ),
                "the invocation answers cancelled"
            );
        })
        .await;
}

/// A person stops what their agent runs from their own connection: the run is found by its key,
/// whoever started it, and the one rule lets the person stop it. Another member who knows the
/// run's id is refused exactly as for an id nobody uses, and their sessions list nothing of it,
/// while the person's do.
#[tokio::test(flavor = "current_thread")]
#[allow(
    clippy::too_many_lines,
    reason = "one agent's run, from its start to the person's cancel and another member's refusal"
)]
async fn a_person_stops_their_agents_run_and_another_member_learns_nothing_of_it() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let workspace = signed_worker::OriginalWorkspace::new(
                tilo_user_identity::DeviceCapabilities::primary(),
                None,
                None,
            );
            let person_id = person_id_for_root(workspace.cert.user_public_key);
            // Another member of the workspace, on a device of their own, allowed everything.
            let other_root = ed25519_dalek::SigningKey::from_bytes(&[91; 32]);
            let other_key = ed25519_dalek::SigningKey::from_bytes(&[92; 32]);
            let other_cert = signed_worker::signed_device(
                &other_root,
                &other_key,
                "another member's device",
                tilo_user_identity::DeviceCapabilities::primary(),
                None,
            );
            workspace
                .authority
                .additional_certificates
                .lock()
                .unwrap()
                .push(other_cert.clone());
            {
                let mut tree = workspace.membership.write();
                let first = &mut tree.workspaces[0];
                let other = person_id_for_root(other_cert.user_public_key);
                let node = first.policy.node();
                for (id, grantee) in [
                    ("another-member", tilo_action_policy::Grantee::person(other)),
                    (
                        "the-persons-agent",
                        tilo_action_policy::Grantee::agent(AGENT, person_id.clone()),
                    ),
                ] {
                    first.policy.grant(tilo_action_policy::Grant::new(
                        id,
                        grantee,
                        node.clone(),
                        tilo_action_types::KindSet::ALL,
                        tilo_action_policy::Answer::Allow,
                        tilo_action_policy::Grantee::person(person_id.clone()),
                    ));
                }
            }
            let providers = tilo_workspace_service::workspaces::providers::Providers::default();
            let (state, connection, directories) =
                progress_native_connection(&workspace, providers)
                    .await
                    .unwrap();
            let broker = (&state, &directories);
            connection
                .handle
                .publish_actions(&progress_descriptors())
                .await
                .unwrap();
            let invocations = connection
                .handle
                .subscribe_stable_invocations()
                .await
                .unwrap();

            // The person's agent runs the action, in a session of its own.
            let agent = PersonSession::agent(&state, &workspace);
            let run = agent
                .runs_check(broker, 997, "workspace:atlas")
                .await
                .invocation;
            let delivered = invocations.read().await.unwrap();
            assert_eq!(delivered.invocation_uuid, *run.0.as_bytes());

            let session = PersonSession::open(&state, &workspace);
            let (other_caller, other_evidence) = (
                tilo_actions::remote::Caller::authenticated(
                    other_cert.user_public_key,
                    other_cert.device_public_key,
                )
                .in_workspace(&workspace.route.cluster_id)
                .in_new_execution(),
                signed_worker::presentation(&workspace.route.cluster_id, &other_cert, &other_key),
            );
            let other = PersonSession::of(&state, other_caller.clone(), &other_evidence);

            // Another member who knows the id is answered as for an id nobody uses.
            let refused = other.tries_to_cancel(broker, run).await;
            let unknown = other
                .tries_to_cancel(broker, tilo_actions::InvocationId::new())
                .await;
            assert!(
                matches!(
                    refused,
                    Err(tilo_actions::remote::ActionCallError::UnknownInvocation)
                ),
                "{refused:?}"
            );
            assert_eq!(
                format!("{refused:?}"),
                format!("{unknown:?}"),
                "a refusal says nothing about whether the run exists"
            );
            assert!(
                !connection
                    .handle
                    .invocation_cancellation(delivered.id)
                    .await
                    .unwrap(),
                "the app hears of no refused cancel"
            );
            let others = state
                .certified_action_lifecycle(&other_caller, &other_evidence)
                .unwrap();
            assert!(
                others.status(delivered.id).is_none(),
                "another member sees nothing of it"
            );
            assert!(!others.can_cancel(delivered.id));
            assert!(others.statuses().iter().all(|(id, _)| *id != delivered.id));

            // The person's own sessions list it and stop it.
            let (person_caller, person_evidence) = person(&workspace);
            let persons = state
                .certified_action_lifecycle(&person_caller, &person_evidence)
                .unwrap();
            assert!(
                persons.can_cancel(delivered.id),
                "the person may stop their agent's run"
            );
            assert!(persons.statuses().iter().any(|(id, _)| *id == delivered.id));
            session.cancels(broker, run).await;
            assert!(
                connection
                    .handle
                    .invocation_cancellation(delivered.id)
                    .await
                    .unwrap(),
                "the app is told the person cancelled the run"
            );
        })
        .await;
}

/// A provider of the calling app's own on this device, which keeps who each call it ran was
/// decided as, and whether the call still carried a proof when it got there.
#[derive(Default)]
struct KeptProbe {
    seen: Mutex<Vec<(tilo_member_types::Acting, bool)>>,
}

const KEPT_PROBE: &str = "tilo.kept-probe";

struct Kept(Arc<KeptProbe>);
impl tilo_actions::remote::Admits for Kept {
    const PROVIDER: &'static str = KEPT_PROBE;
    const APP: &'static str = tilo_app_id::apps::WORD_PROCESSOR;
    fn rows(&self) -> Vec<tilo_actions::api::PlacedAction> {
        probe_rows(KEPT_PROBE)
    }
    fn start(
        &self,
        caller: &tilo_actions::remote::Caller,
        request: &tilo_actions::remote::InvokeRequest,
        _: &tilo_actions::remote::Admitted,
    ) -> Result<tilo_actions::remote::Pending<tilo_actions::remote::Outcome>, String> {
        self.0
            .seen
            .lock()
            .unwrap()
            .push((caller.acting().clone(), request.signed.is_some()));
        Ok(tilo_actions::remote::Pending::ready(Ok(
            tilo_actions::ActionOutput::default(),
        )))
    }
}

/// An invocation an agent of the person's signed, which an app could have seen and put on a call
/// of its own: `call` itself, signed under the agent's certified key.
fn an_agents_proof(
    call: &tilo_actions::remote::InvokeRequest,
) -> tilo_server_protocol::invocation::SignedInvocation {
    let root = ed25519_dalek::SigningKey::from_bytes(&[3; 32]);
    let key = ed25519_dalek::SigningKey::from_bytes(&[4; 32]);
    let now = tilo_clock::unix_now_ns();
    let mut cert = tilo_user_identity::DeviceCert {
        user_public_key: root.verifying_key().to_bytes(),
        device_public_key: key.verifying_key().to_bytes(),
        device_label: AGENT.into(),
        capabilities: tilo_user_identity::DeviceCapabilities::agent_grant(
            tilo_user_identity::AgentScope::agent_in([5; 16], AGENT),
        ),
        issued_at_ns: now - 1_000_000_000,
        expires_at_ns: Some(now + 3_600_000_000_000),
        signature: [0; 64],
        issuer: None,
    };
    tilo_user_identity::sign_device_cert(&mut cert, &root).unwrap();
    tilo_server_protocol::invocation::sign_invocation_now("workspace", call, &cert, &key, now)
        .unwrap()
}

/// A proof an app on this device puts on a call of its own (an invocation an agent signed, which
/// it saw) is dropped where its connection's call comes in: the call is decided as the app's own,
/// never as the agent's, and the provider that runs it never sees the proof.
#[tokio::test(flavor = "current_thread")]
async fn a_proof_an_app_puts_on_its_own_call_is_dropped_and_never_makes_it_the_agents() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let workspace = signed_worker::OriginalWorkspace::new(
                tilo_user_identity::DeviceCapabilities::primary(),
                None,
                None,
            );
            let kept = Arc::new(KeptProbe::default());
            let providers = tilo_workspace_service::workspaces::providers::Providers::default();
            providers.provide(
                KEPT_PROBE,
                tilo_app_id::apps::WORD_PROCESSOR,
                tilo_workspace_service::workspaces::providers::Reach::ThisDevice,
                Arc::new(Kept(Arc::clone(&kept))),
            );
            let (state, connection, _directories) =
                progress_native_connection(&workspace, providers)
                    .await
                    .unwrap();
            // The app declared that it calls other actions under its own identity.
            state.set_app_action_access(Arc::new(|_| crate::app_actions::AppActionAccess {
                query: false,
                invoke: true,
            }));

            let mut call = probe_call(KEPT_PROBE, None);
            call.signed = Some(Box::new(an_agents_proof(&call)));
            let answer = app_sends(&connection, call).await;
            let seen = kept.seen.lock().unwrap().clone();
            let [(acting, carried)] = seen.as_slice() else {
                panic!("the app's own call runs once: {seen:?}, {answer:?}");
            };
            assert!(
                !carried,
                "the provider never sees the proof the app put on its call"
            );
            assert!(
                !acting.is_agent(),
                "the call is the app's own, never the agent's: {acting:?}"
            );
        })
        .await;
}

/// The device's keeper of account passwords, as the test serves it: it notes who each ask was
/// decided as, and releases nothing.
#[derive(Default)]
struct AskedAs(Mutex<Vec<tilo_actions::remote::Caller>>);

impl crate::services::BrowserServiceSessionServices for AskedAs {
    fn authorize(
        &self,
        context: &crate::services::BrowserServiceSessionRequestContext,
    ) -> Result<(), String> {
        context.revalidate()
    }

    fn authorize_command(
        &self,
        context: &crate::services::BrowserServiceSessionRequestContext,
        _: &runtime_collab::BrowserServiceSessionCommand,
    ) -> Result<(), String> {
        context.revalidate()
    }

    fn command(
        self: Arc<Self>,
        _: &crate::services::BrowserServiceSessionRequestContext,
        _: runtime_collab::BrowserServiceSessionCommand,
    ) -> crate::services::ItemAnswering {
        Box::pin(std::future::ready(Err("answered later".to_owned())))
    }

    fn answered_later(
        &self,
        context: &crate::services::BrowserServiceSessionRequestContext,
        _: runtime_collab::BrowserServiceSessionCommand,
    ) -> crate::services::ItemAnswering {
        self.0
            .lock()
            .unwrap()
            .push(context.asker().clone().carried());
        Box::pin(std::future::ready(Err(
            "nothing is released here".to_owned()
        )))
    }

    fn disconnect(&self, _: u64) {}
}

impl AskedAs {
    /// Who the app's ask on `connection` for a login is decided as.
    async fn of(&self, connection: &signed_worker::Connection) -> tilo_actions::remote::Caller {
        let asked = connection
            .handle
            .browser_service_session_command(
                &runtime_collab::BrowserServiceSessionCommand::ReleaseAccountSecret {
                    item: "vault.item:0123456789abcdef0123456789abcdef".into(),
                },
            )
            .await;
        assert!(asked.is_err(), "the test's vault releases nothing");
        self.0.lock().unwrap().pop().expect("the vault is asked")
    }
}

/// An app asks for an account's password while it works on a call: the vault decides the ask
/// as whoever made that call, never as the device's person. The person's agent is asked as
/// itself; with nothing running, or only the person's own call, the person is; and an app
/// working for the agent and another member at once could be asking for either, so the vault is
/// never asked.
#[tokio::test(flavor = "current_thread")]
async fn an_apps_ask_for_a_login_is_decided_as_whoever_it_works_for() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let workspace = signed_worker::OriginalWorkspace::new(
                tilo_user_identity::DeviceCapabilities::primary(),
                None,
                None,
            );
            let person_id = person_id_for_root(workspace.cert.user_public_key);
            let other_root = ed25519_dalek::SigningKey::from_bytes(&[93; 32]);
            let other_key = ed25519_dalek::SigningKey::from_bytes(&[94; 32]);
            let other_cert = signed_worker::signed_device(
                &other_root,
                &other_key,
                "another member's device",
                tilo_user_identity::DeviceCapabilities::primary(),
                None,
            );
            workspace
                .authority
                .additional_certificates
                .lock()
                .unwrap()
                .push(other_cert.clone());
            let other = person_id_for_root(other_cert.user_public_key);
            {
                let mut tree = workspace.membership.write();
                let held = &mut tree.workspaces[0];
                let node = held.policy.node();
                for (id, grantee) in [
                    (
                        "another-member",
                        tilo_action_policy::Grantee::person(other.clone()),
                    ),
                    (
                        "the-persons-agent",
                        tilo_action_policy::Grantee::agent(AGENT, person_id.clone()),
                    ),
                ] {
                    held.policy.grant(tilo_action_policy::Grant::new(
                        id,
                        grantee,
                        node.clone(),
                        tilo_action_types::KindSet::ALL,
                        tilo_action_policy::Answer::Allow,
                        tilo_action_policy::Grantee::person(person_id.clone()),
                    ));
                }
            }
            let vault = Arc::new(AskedAs::default());
            let (state, connection, directories) = progress_native_connection_with(
                &workspace,
                tilo_workspace_service::workspaces::providers::Providers::default(),
                Some(Arc::clone(&vault) as Arc<dyn crate::services::BrowserServiceSessionServices>),
            )
            .await
            .unwrap();
            let broker = (&state, &directories);
            connection
                .handle
                .publish_actions(&progress_descriptors())
                .await
                .unwrap();
            let invocations = connection
                .handle
                .subscribe_stable_invocations()
                .await
                .unwrap();

            // Working for nobody, the app asks as its person.
            let asked = vault.of(&connection).await;
            assert_eq!(asked.acting().direct_person(), Some(person_id.as_str()));

            // The person's own call changes nothing.
            let session = PersonSession::open(&state, &workspace);
            session.runs_check(broker, 997, "workspace:atlas").await;
            invocations.read().await.unwrap();
            let asked = vault.of(&connection).await;
            assert_eq!(asked.acting().direct_person(), Some(person_id.as_str()));

            // Working on the person's agent's call, the app asks as that agent.
            let agent = PersonSession::agent(&state, &workspace);
            agent.runs_check(broker, 997, "workspace:atlas").await;
            invocations.read().await.unwrap();
            let asked = vault.of(&connection).await;
            assert_eq!(asked.agent_called(), Some(AGENT), "{:?}", asked.acting());
            assert_eq!(asked.acting().direct_person(), None);

            // Working on another member's call as well, it could be asking for either: the vault
            // is never asked.
            let member = PersonSession::of(
                &state,
                tilo_actions::remote::Caller::authenticated(
                    other_cert.user_public_key,
                    other_cert.device_public_key,
                )
                .in_workspace(&workspace.route.cluster_id)
                .in_new_execution(),
                &signed_worker::presentation(&workspace.route.cluster_id, &other_cert, &other_key),
            );
            member.runs_check(broker, 997, "workspace:atlas").await;
            invocations.read().await.unwrap();
            let refused = connection
                .handle
                .browser_service_session_command(
                    &runtime_collab::BrowserServiceSessionCommand::ReleaseAccountSecret {
                        item: "vault.item:0123456789abcdef0123456789abcdef".into(),
                    },
                )
                .await;
            assert!(refused.is_err());
            assert!(
                vault.0.lock().unwrap().is_empty(),
                "the vault is never asked"
            );
        })
        .await;
}
