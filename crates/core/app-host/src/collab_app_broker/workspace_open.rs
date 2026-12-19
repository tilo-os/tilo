//! A workspace's `open` answers with the instance it started.
//!
//! The launcher answers a ticket for each instance it starts
//! ([`Launched::Started`]), and keeps it in its own launch record; the
//! instance's collaboration connection presents it when the broker
//! authenticates that connection. The `open` stays accepted until then and
//! completes once the instance has published a catalogue offering its
//! resources (or fails when it exits first), naming it by peer id: what the
//! caller reads and runs next in the app is there, two opens of one app racing
//! each other each get their own instance, and a slow start never answers with
//! another one.
use super::AppBrokerState;
use super::host_action_admission::AdmittedHostAction;
use crate::services::Launched;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tilo_actions::{ActionFailure, ActionOutput, InvocationUpdate};
use tilo_lock::MutexRecover as _;

/// How long an `open` waits for the instance it started to connect: as long
/// as a host keeps the launch record that instance connects with.
pub(super) const CONNECT_WAIT: Duration = Duration::from_secs(30);

/// The key an `open`'s answer names its instance by, in
/// [`ActionOutput::value`].
pub(super) const OPENED_PEER_FIELD: &str = "peer_id";

/// An authenticated connection's launch: the ticket its host recorded, and
/// the app and workspace the connection was admitted for.
pub(super) struct ConnectedLaunch {
    pub(super) ticket: u64,
    pub(super) app_id: String,
    pub(super) workspace: String,
}

/// One `open` waiting for the instance it started.
struct Opening {
    admitted: AdmittedHostAction,
    ticket: u64,
    app_id: String,
    workspace: String,
    /// The instance, once it connected with the ticket: from then on the
    /// `open` ends only with its catalogue or its exit.
    peer: Option<u64>,
    /// Until when the instance may take to connect.
    deadline: Instant,
}

/// The workspace `open`s waiting for their instances.
#[derive(Default)]
pub(super) struct WorkspaceOpens(Mutex<Vec<Opening>>);

/// An `open`'s terminal update, for the broker to record.
struct Opened {
    admitted: AdmittedHostAction,
    update: InvocationUpdate,
}

impl Opening {
    fn opened(self, peer: Option<u64>) -> Opened {
        Opened {
            update: InvocationUpdate::Succeeded {
                invocation: self.admitted.invocation,
                output: ActionOutput {
                    value: peer.map(|peer| serde_json::json!({ OPENED_PEER_FIELD: peer })),
                    ..tilo_actions::ActionOutput::default()
                },
            },
            admitted: self.admitted,
        }
    }

    fn failed(self, code: &str, message: String) -> Opened {
        Opened {
            update: InvocationUpdate::Failed {
                invocation: self.admitted.invocation,
                error: ActionFailure {
                    code: code.into(),
                    message,
                    details: None,
                    retryable: false,
                },
            },
            admitted: self.admitted,
        }
    }
}

impl WorkspaceOpens {
    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Opening>> {
        self.0.lock_recover()
    }

    /// The `open` waiting for `peer` to publish, taken.
    fn take_peer(&self, peer: u64) -> Option<Opening> {
        let mut openings = self.lock();
        let index = openings
            .iter()
            .position(|opening| opening.peer == Some(peer))?;
        Some(openings.swap_remove(index))
    }

    /// The earliest moment an `open` gives up waiting for its instance to
    /// connect.
    pub(super) fn next_deadline(&self) -> Option<Instant> {
        self.lock()
            .iter()
            .filter(|opening| opening.peer.is_none())
            .map(|opening| opening.deadline)
            .min()
    }
}

impl AppBrokerState {
    /// Record job `job`'s `open` of `app_id` in `workspace`: done at once when
    /// the host cannot say what it started, else accepted until the
    /// instance holding the launch's ticket connects and publishes.
    pub(super) fn record_launch(
        &self,
        admitted: AdmittedHostAction,
        (app_id, workspace): (&str, &str),
        launched: Launched,
    ) -> Result<(), tilo_actions::remote::ActionCallError> {
        let Launched::Started { ticket } = launched else {
            self.complete_host_action(
                &admitted,
                InvocationUpdate::Succeeded {
                    invocation: admitted.invocation,
                    output: tilo_actions::ActionOutput::default(),
                },
            )?;
            return Ok(());
        };
        let deadline = tilo_clock::now()
            .checked_add(CONNECT_WAIT)
            .unwrap_or_else(Instant::now);
        self.workspace_opens.lock().push(Opening {
            admitted,
            ticket,
            app_id: app_id.to_owned(),
            workspace: workspace.to_owned(),
            peer: None,
            deadline,
        });
        // The accept loop sleeps until its next deadline, which is now
        // this open's.
        self.local_turn.notify_one();
        Ok(())
    }

    /// Connection `peer` was authenticated as `launch`: the `open` holding
    /// its ticket, for exactly its app and workspace, now waits for it to
    /// publish its catalogue, however long its start takes.
    pub(super) fn launch_connected(&self, peer: u64, launch: &ConnectedLaunch) {
        if let Some(opening) = self.workspace_opens.lock().iter_mut().find(|opening| {
            opening.peer.is_none()
                && opening.ticket == launch.ticket
                && opening.app_id == launch.app_id
                && opening.workspace == launch.workspace
        }) {
            opening.peer = Some(peer);
        }
    }

    /// `surface` was published on a record the app joined as `resource_type`.
    /// Once it offers that record, the `open` that started its connection is
    /// done, opened at the route that published: an app publishes while it
    /// starts too, before its view holds its record, and what a caller reads
    /// and runs next is the record's. An app naming no kind is done once it
    /// offers anything.
    pub(super) fn launch_published(
        &self,
        surface: &super::PublishedSurface,
        resource_type: Option<&str>,
    ) {
        let offers = |action: &super::ActionDescriptor| {
            resource_type.is_none_or(|kind| action.resource_kind == kind)
        };
        if !surface.actions.iter().any(offers) {
            return;
        }
        let peer = surface.peer_id;
        if let Some(opening) = self.workspace_opens.take_peer(self.connection_of(peer)) {
            self.complete_open(opening.opened(Some(peer)));
        }
    }

    /// `peer` disconnected before it published: its `open` failed.
    pub(super) fn launch_disconnected(&self, peer: u64) {
        if let Some(opening) = self.workspace_opens.take_peer(peer) {
            let message = format!("{} exited before it published its actions", opening.app_id);
            self.complete_open(opening.failed("application_exited", message));
        }
    }

    /// Give up on every `open` whose instance did not connect by `now`:
    /// without an authenticated connection, launch completion remains
    /// uncertain.
    pub(super) fn expire_workspace_opens(&self, now: Instant) {
        let expired = {
            let mut openings = self.workspace_opens.lock();
            let (expired, waiting) = std::mem::take(&mut *openings)
                .into_iter()
                .partition::<Vec<_>, _>(|opening| {
                    opening.peer.is_none() && opening.deadline <= now
                });
            *openings = waiting;
            expired
        };
        for opening in expired {
            let opened = opening.failed(
                "application_connection_timeout",
                "the application did not connect before the launch deadline".into(),
            );
            if let Err(error) = self.complete_uncertain_host_action(&opened.admitted, opened.update)
            {
                tracing::error!(?error, "could not record uncertain application launch");
            }
        }
    }

    fn complete_open(&self, opened: Opened) {
        if let Err(error) = self.complete_host_action(&opened.admitted, opened.update) {
            tracing::error!(?error, "could not record application launch completion");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::AppBrokerState;
    use super::{CONNECT_WAIT, ConnectedLaunch};
    use crate::services::{LaunchContent, LaunchPlace, Launched};
    use crate::test_support::{Workspace, WorkspaceId, WorkspaceTree};
    use std::sync::{Arc, Mutex};
    use tilo_actions::InvocationUpdate;
    use tilo_actions::remote::{Caller, InvokeArgument, InvokeRequest, RemoteActionTarget};

    const APP: &str = tilo_app_id::apps::WORD_PROCESSOR;

    /// Starts each launch with the next ticket.
    #[derive(Default)]
    struct Ticketed {
        next: Mutex<u64>,
        outcome: Mutex<Option<Result<Launched, String>>>,
    }

    impl crate::services::LauncherServices for Ticketed {
        fn applications(&self) -> Vec<crate::services::LaunchableApplication> {
            vec![crate::services::LaunchableApplication {
                capabilities: Vec::new(),
                package_id: APP.into(),
                display_name: "Writer".into(),
                unconfined: false,
                offers: Vec::new(),
                surface: None,
            }]
        }
        fn launch(
            &self,
            _: &str,
            _: &tilo_desktop_model::Workspace,
            _: Option<&str>,
            _: &LaunchPlace,
        ) -> Result<(), String> {
            Ok(())
        }
        fn launch_content(
            &self,
            _: &str,
            _: &tilo_desktop_model::Workspace,
            _: LaunchContent<'_>,
            _: &LaunchPlace,
        ) -> Result<Launched, String> {
            let outcome = self.outcome.lock().unwrap().take();
            if let Some(outcome) = outcome {
                return outcome;
            }
            let mut next = self.next.lock().unwrap();
            *next = next.wrapping_add(1);
            Ok(Launched::Started { ticket: *next })
        }
        fn attest_process(&self, _: u32, _: &str, _: &str) -> bool {
            false
        }
        fn closes_applications(&self) -> bool {
            true
        }
        fn close(&self, _: &str, _: &tilo_desktop_model::Workspace) -> Result<(), String> {
            Ok(())
        }
    }

    fn broker() -> (Arc<AppBrokerState>, String) {
        let owner = hex::encode([41; 32]);
        let mut workspace = Workspace::new(WorkspaceId::from_u128(9), "Opens");
        workspace.policy.set_owner(owner);
        let workspace_id = workspace.id().to_string();
        let mut tree = WorkspaceTree::default();
        tree.workspaces.push(workspace);
        let (state, _bridge_rx) = AppBrokerState::test_state(
            Some(tree.shared().authority()),
            crate::services::ProcessServices {
                launcher: Some(Arc::new(Ticketed::default())),
                ..Default::default()
            },
        );
        (state, workspace_id)
    }

    fn request(workspace: &str) -> InvokeRequest {
        InvokeRequest {
            asks: false,
            invocation: tilo_actions::InvocationId::new(),
            target: RemoteActionTarget {
                provider: tilo_actions::remote::workspace_provider(workspace),
                address: tilo_actions::ActionAddress::new(format!("app.{APP}"), "open"),
            },
            argument: InvokeArgument::None,
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        }
    }

    fn invoke(
        state: &Arc<AppBrokerState>,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Result<u64, tilo_actions::remote::ActionCallError> {
        state
            .action_invoke(caller, None, None, request)
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .expect("host admission answers immediately")?;
        Ok(state.remote_job(caller, &request.invocation).unwrap())
    }

    fn open(state: &Arc<AppBrokerState>, workspace: &str) -> u64 {
        let caller = Caller::local_person(hex::encode([41; 32])).in_workspace(workspace);
        invoke(state, &caller, &request(workspace)).unwrap()
    }

    fn connected(ticket: u64, workspace: &str) -> ConnectedLaunch {
        ConnectedLaunch {
            ticket,
            app_id: APP.into(),
            workspace: workspace.into(),
        }
    }

    /// What a succeeded open answered: the value of its output, null when
    /// it named nothing; `None` while it has not succeeded.
    fn answered(state: &AppBrokerState, job: u64) -> Option<serde_json::Value> {
        match state.invocation_status(job)? {
            InvocationUpdate::Succeeded { output, .. } => {
                Some(output.value.unwrap_or(serde_json::Value::Null))
            }
            _ => None,
        }
    }

    fn naming(peer: u64) -> serde_json::Value {
        serde_json::json!({ super::OPENED_PEER_FIELD: peer })
    }

    fn accepted(state: &AppBrokerState, job: u64) -> bool {
        matches!(
            state.invocation_status(job),
            Some(InvocationUpdate::Accepted { .. })
        )
    }

    struct NativePerson(tilo_user_identity::DeviceCert);
    impl crate::services::LocalPersonServices for NativePerson {
        fn certificate(
            &self,
            _: &str,
            person: &str,
        ) -> Result<tilo_user_identity::DeviceCert, String> {
            if person != hex::encode(self.0.user_public_key) {
                return Err("person changed".into());
            }
            Ok(self.0.clone())
        }
    }

    /// A broker serving the person at this device, with `launcher` and a durable
    /// journal: what the session's own control apis and palette invoke through.
    struct NativeDevice {
        state: Arc<AppBrokerState>,
        bridge: std::sync::mpsc::Receiver<super::super::ActionDirectoryBridgeRequest>,
        caller: Caller,
        workspace_id: String,
        certificate: tilo_user_identity::DeviceCert,
        /// The owner's policy clock the device decides at, kept while the device lives.
        _clock: (
            crate::policy_clock::OwnerPolicyClock,
            crate::policy_clock::PolicyOrigin,
        ),
        /// The device's key, taken as its daemon takes it, for as long as this lives.
        _taken_key: tilo_device_identity::persist::DeviceKeyLock,
        _env: tilo_test_env::ScopedEnv,
        _scratch: tempfile::TempDir,
    }

    impl NativeDevice {
        fn new(launcher: Arc<dyn crate::services::LauncherServices>) -> Self {
            use tilo_identity::provisioning::{self, IdentityStorage};
            let scratch = tempfile::tempdir().unwrap();
            let config = scratch.path().join("config");
            let system = scratch.path().join("system");
            let mut env = tilo_test_env::ScopedEnv::new();
            env.set("XDG_CONFIG_HOME", &config)
                .set("TILO_IDENTITY_ROOT", &system)
                .set(provisioning::FILE_SECRETS_ENV, "1");
            tilo_identity::sources::test_trust::install();
            let taken_key = provisioning::provisioned_as_its_daemon(
                &tilo_identity::store::account_identity_dir(&config.join("tilo/identity")),
                &tilo_device_identity::IdentityPaths::under(&system),
                IdentityStorage::Files,
            )
            .unwrap();
            let mut workspace = Workspace::new(WorkspaceId::from_u128(9), "Signed opens");
            let workspace_id = workspace.id().to_string();
            let (_, certificate) = tilo_identity::trusted_device::current(&workspace_id).unwrap();
            let person = hex::encode(certificate.user_public_key);
            workspace.policy.set_owner(person.clone());
            let mut tree = WorkspaceTree::default();
            tree.workspaces.push(workspace);
            let (state, bridge) = AppBrokerState::test_state(
                Some(tree.shared().authority()),
                crate::services::ProcessServices {
                    launcher: Some(launcher),
                    local_person: Some(Arc::new(NativePerson(certificate.clone()))),
                    ..Default::default()
                },
            );
            let clock = crate::policy_clock::OwnerPolicyClock::new().unwrap();
            let origin = clock.new_origin();
            assert!(
                state
                    .certificate_authority
                    .set(Arc::new(
                        crate::test_support::TestAuthority::reject_all(
                            "this fixture admits only the native device",
                        )
                        .with_time(origin.capture().unwrap()),
                    ))
                    .is_ok()
            );
            *state.journal.lock().unwrap() = Ok(Some(
                tilo_invocation_journal::InvocationJournal::open(&scratch.path().join("journal"))
                    .unwrap(),
            ));
            let caller = Caller::local_person(person).in_workspace(&workspace_id);
            Self {
                state,
                bridge,
                caller,
                workspace_id,
                certificate,
                _clock: (clock, origin),
                _taken_key: taken_key,
                _env: env,
                _scratch: scratch,
            }
        }
    }

    /// A launcher whose launch waits until it is let go: as the session's does, until its loop
    /// has made the launch.
    struct Held {
        entered: tokio::sync::mpsc::UnboundedSender<()>,
        release: Mutex<std::sync::mpsc::Receiver<()>>,
    }

    impl crate::services::LauncherServices for Held {
        fn applications(&self) -> Vec<crate::services::LaunchableApplication> {
            Ticketed::default().applications()
        }
        fn launch(
            &self,
            _: &str,
            _: &tilo_desktop_model::Workspace,
            _: Option<&str>,
            _: &LaunchPlace,
        ) -> Result<(), String> {
            self.entered.send(()).unwrap();
            self.release
                .lock()
                .unwrap()
                .recv_timeout(tilo_test_env::hang_bound())
                .map_err(|_| "nothing let the launch go".to_owned())
        }
        fn attest_process(&self, _: u32, _: &str, _: &str) -> bool {
            false
        }
    }

    tilo_test_env::scenario! {
        #[allow(
            clippy::significant_drop_tightening,
            clippy::too_many_lines,
            reason = "one scenario, end to end, reads as one test; the test keeps its fixture and guards alive through its assertions"
        )]
        fn opening_an_app_keeps_ownership_and_its_ticket;

        phase native_launch_and_close_keep_certified_ownership_and_signed_terminals;
        {
            let launcher = Arc::new(Ticketed::default());
            let NativeDevice { state, bridge, caller, workspace_id, certificate, _clock, _env, _scratch, _taken_key } =
                NativeDevice::new(launcher.clone());
            for step in 0..6 {
                match step {
                    4 => *launcher.outcome.lock().unwrap() = Some(Ok(Launched::Unconfirmed)),
                    5 => {
                        *launcher.outcome.lock().unwrap() =
                            Some(Err("application could not start".into()));
                    }
                    _ => {}
                }
                let mut request = request(&workspace_id);
                if step == 3 {
                    request.target.address.action = "close".into();
                }
                let pending = state.action_invoke_local_person(&caller, &request);
                // Native ownership is inert until the broker services its admission
                // turn. Drive the same eager dispatch as the live accept loop,
                // rather than waiting for a worker this fixture never started.
                let super::super::ActionDirectoryBridgeRequest::InvokeEager(invoke) = bridge
                    .recv_timeout(tilo_test_env::hang_bound())
                    .expect("native invoke reaches the broker turn")
                else {
                    panic!("native open must enqueue eager admission");
                };
                std::thread::scope(|scope| {
                    scope.spawn(|| state.invoke_bridged(*invoke)).join().unwrap();
                });
                pending
                    .wait_timeout(tilo_test_env::hang_bound())
                    .ok()
                    .flatten()
                    .expect("serviced native admission answers")
                    .unwrap();
                let job = state.remote_job(&caller, &request.invocation).unwrap();
                match step {
                    0 => {
                        state.launch_connected(80, &connected(1, &workspace_id));
                        state.launch_published(&offering(80), None);
                    }
                    1 => {
                        state.launch_connected(81, &connected(2, &workspace_id));
                        state.launch_disconnected(81);
                    }
                    2 => {
                        state.expire_workspace_opens(
                            tilo_clock::now().checked_add(CONNECT_WAIT).unwrap(),
                        );
                    }
                    _ => {}
                }
                let update = state.invocation_status(job).unwrap();
                assert!(update.is_terminal());
                assert_eq!(
                    matches!(update, InvocationUpdate::Failed { .. }),
                    matches!(step, 1 | 2 | 5)
                );
                assert_eq!(update.invocation(), request.invocation);
                let journal = state.journal.lock().unwrap();
                let journal = journal.as_ref().unwrap().as_ref().unwrap();
                let key = super::super::InvocationKey {
                    workspace: workspace_id.clone(),
                    host: journal.host(),
                    owner: super::super::InvocationOwner::AuthenticatedLocal {
                        root: certificate.user_public_key,
                        device: certificate.device_public_key,
                        agent: None,
                    },
                    invocation: request.invocation,
                };
                let record = journal.lookup(&key).unwrap().unwrap();
                assert_eq!(record.update, update);
                assert_eq!(record.uncertain, step == 2);
                assert_eq!(
                    record.terminal.as_ref().unwrap().category,
                    if step == 2 {
                        tilo_invocation_journal::action_evidence::TerminalCategory::Uncertain
                    } else if matches!(step, 1 | 5) {
                        tilo_invocation_journal::action_evidence::TerminalCategory::Failed
                    } else {
                        tilo_invocation_journal::action_evidence::TerminalCategory::Succeeded
                    }
                );
                let evidence = record.admission.as_ref().unwrap();
                tilo_invocation_journal::action_evidence::verify_terminal(
                    record.terminal.as_ref().unwrap(),
                    evidence.public_receipt(),
                )
                .unwrap();
                let facts =
                    tilo_invocation_journal::evidence_facts(&key, &record.intent).unwrap();
                evidence.validate(&facts).unwrap();
            }
        }

        phase the_broker_serves_its_apps_while_an_open_waits_for_the_launch;
        {
            // The person opens an app at their device. While the launcher makes the launch, the
            // broker's loop goes on: here, a task of it is what lets the launch go.
            let (entered, mut entered_rx) = tokio::sync::mpsc::unbounded_channel();
            let (release, release_rx) = std::sync::mpsc::channel();
            let held = Arc::new(Held { entered, release: Mutex::new(release_rx) });
            let NativeDevice { state, bridge, caller, workspace_id, _clock, _env, _scratch, .. } =
                NativeDevice::new(held);
            let directories =
                std::rc::Rc::new(super::super::LocalActionDirectoryRegistry::new(bridge));
            let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
            let request = request(&workspace_id);
            let job = tokio::task::LocalSet::new().block_on(&runtime, async {
                let pending = state.action_invoke_local_person(&caller, &request);
                state.take_turn(&directories);
                tokio::task::spawn_local(async move {
                    entered_rx.recv().await.unwrap();
                    release.send(()).unwrap();
                })
                .await
                .unwrap();
                tokio::task::spawn_blocking(move || {
                    pending.wait_timeout(tilo_test_env::hang_bound())
                })
                .await
                .unwrap()
                .ok()
                .flatten()
                .expect("the open answers")
                .unwrap();
                state.remote_job(&caller, &request.invocation).unwrap()
            });
            let update = state.invocation_status(job);
            assert!(matches!(update, Some(InvocationUpdate::Succeeded { .. })), "{update:?}");
        }

        phase an_agent_showing_a_result_needs_no_open_action_inside_the_app;
        {
            let (state, workspace) = broker();
            let owner = Caller::local_person(hex::encode([41; 32]));
            let agent = owner.delegated_to("scribe").in_workspace(&workspace);
            let mut show = request(&workspace);
            show.target.provider = tilo_actions::remote::application_provider_token(&workspace, APP);
            let stranger = Caller::local_person(hex::encode([42; 32]))
                .delegated_to("scribe")
                .in_workspace(&workspace);
            assert!(invoke(&state, &stranger, &show).is_err());
            assert!(state.workspace_opens.next_deadline().is_none());
            show.invocation = tilo_actions::InvocationId::new();
            let job = invoke(&state, &agent, &show).unwrap();
            assert!(accepted(&state, job));
            assert_eq!(invoke(&state, &agent, &show).unwrap(), job);
            state.launch_connected(77, &connected(1, &workspace));
            state.launch_published(&offering(77), None);
            assert_eq!(answered(&state, job), Some(naming(77)));
        }

        phase launch_preserves_the_requested_uuid_through_the_terminal_journal_record;
        {
            let (state, workspace) = broker();
            let scratch = tempfile::tempdir().unwrap();
            *state.journal.lock().unwrap() = Ok(Some(
                tilo_invocation_journal::InvocationJournal::open(
                    &scratch.path().join("journal"),
                )
                .unwrap(),
            ));
            let caller = Caller::local_person(hex::encode([41; 32])).in_workspace(&workspace);
            let request = request(&workspace);
            let job = invoke(&state, &caller, &request).unwrap();
            assert_ne!(request.invocation.0, uuid::Uuid::from_u128(u128::from(job)));
            assert_eq!(
                state.invocation_status(job),
                Some(InvocationUpdate::Accepted {
                    invocation: request.invocation
                })
            );
            state.launch_connected(77, &connected(1, &workspace));
            state.launch_published(&offering(77), None);
            let terminal = state.invocation_status(job).unwrap();
            assert_eq!(terminal.invocation(), request.invocation);
            assert_eq!(answered(&state, job), Some(naming(77)));
            let journal = state.journal.lock().unwrap();
            let journal = journal.as_ref().unwrap().as_ref().unwrap();
            let key = super::super::InvocationKey {
                workspace,
                host: journal.host(),
                owner: super::super::InvocationOwner::Local {
                    actor: tilo_actions::Actor::from(tilo_actions::MemberId::person(hex::encode([41; 32]))),
                },
                invocation: request.invocation,
            };
            let record = journal.lookup(&key).unwrap().unwrap();
            assert_eq!(record.update, terminal);
        }

        phase missing_original_ownership_cannot_launch_or_allocate_a_ticket;
        {
            let (state, workspace) = broker();
            let caller = Caller::authenticated([41; 32], [42; 32]).in_workspace(&workspace);
            assert!(invoke(&state, &caller, &request(&workspace)).is_err());
            assert!(state.workspace_opens.next_deadline().is_none());
            assert!(state.completed_invocations.lock().unwrap().is_empty());
            let job = open(&state, &workspace);
            state.launch_connected(78, &connected(1, &workspace));
            state.launch_published(&offering(78), None);
            assert_eq!(answered(&state, job), Some(naming(78)));
        }

        phase a_failed_admission_barrier_never_calls_the_launcher;
        {
            let (state, workspace) = broker();
            let scratch = tempfile::tempdir().unwrap();
            let mut journal = tilo_invocation_journal::InvocationJournal::open(
                &scratch.path().join("journal"),
            )
            .unwrap();
            journal.fail_at = Some(tilo_invocation_journal::BarrierFailure::File);
            *state.journal.lock().unwrap() = Ok(Some(journal));
            let caller = Caller::local_person(hex::encode([41; 32])).in_workspace(&workspace);
            assert!(invoke(&state, &caller, &request(&workspace)).is_err());
            assert!(state.workspace_opens.next_deadline().is_none());
            assert!(state.completed_invocations.lock().unwrap().is_empty());
            *state.journal.lock().unwrap() = Ok(None);
            let job = open(&state, &workspace);
            state.launch_connected(79, &connected(1, &workspace));
            state.launch_published(&offering(79), None);
            assert_eq!(answered(&state, job), Some(naming(79)));
        }

        phase an_open_completes_with_the_instance_holding_its_ticket;
        {
            let (state, workspace) = broker();
            let first = open(&state, &workspace);
            let second = open(&state, &workspace);
            assert!(accepted(&state, first) && accepted(&state, second));

            // The second launch's instance comes up first, as peer 5; another
            // app of the workspace, not started by either, publishes too.
            state.launch_connected(5, &connected(2, &workspace));
            state.launch_published(&offering(4), None);
            assert!(accepted(&state, first) && accepted(&state, second));
            state.launch_published(&offering(5), None);
            assert_eq!(answered(&state, second), Some(naming(5)));
            assert!(accepted(&state, first), "peer 5 is not the first's");

            // A connection naming the first's ticket for another app or workspace
            // is not its instance.
            state.launch_connected(
                6,
                &ConnectedLaunch {
                    app_id: "so.tilo.sheets".into(),
                    ..connected(1, &workspace)
                },
            );
            state.launch_connected(6, &connected(1, "another-workspace"));
            state.launch_published(&offering(6), None);
            assert!(accepted(&state, first));
            state.launch_connected(7, &connected(1, &workspace));
            state.launch_published(&offering(7), None);
            assert_eq!(answered(&state, first), Some(naming(7)));
        }

        phase an_open_never_names_an_instance_it_did_not_start;
        {
            let (state, workspace) = broker();
            let silent = open(&state, &workspace);
            let quiet = open(&state, &workspace);
            let exits = open(&state, &workspace);
            state.launch_connected(8, &connected(2, &workspace));
            state.launch_connected(9, &connected(3, &workspace));
            state.launch_disconnected(9);
            assert!(matches!(
                state.invocation_status(exits),
                Some(InvocationUpdate::Failed { error, .. }) if error.code == "application_exited"
                    && error.message.contains("exited before it published its actions")
            ));
            // Peer 10 of the same app connects with no ticket: not the open's.
            state.launch_published(&offering(10), None);

            let now = tilo_clock::now();
            state.expire_workspace_opens(now);
            assert!(accepted(&state, silent) && accepted(&state, quiet));
            state.expire_workspace_opens(now.checked_add(CONNECT_WAIT).unwrap());
            assert!(matches!(
                state.invocation_status(silent),
                Some(InvocationUpdate::Failed { error, .. })
                    if error.code == "application_connection_timeout"
            ));
            // A connected instance is waited for however slowly it starts: its
            // open ends with a catalogue offering something, never on a clock.
            assert!(accepted(&state, quiet));
            assert!(state.workspace_opens.next_deadline().is_none());
            let mut starting = offering(8);
            state.launch_published(&starting, Some("files.folder"));
            assert!(accepted(&state, quiet), "its record is not offered yet");
            starting.actions.clear();
            state.launch_published(&starting, None);
            assert!(accepted(&state, quiet), "nothing offered yet");
            state.launch_published(&offering(8), Some("files.entry"));
            assert_eq!(answered(&state, quiet), Some(naming(8)));
        }
    }

    /// What `peer` publishes once it offers something.
    fn offering(peer: u64) -> super::super::PublishedSurface {
        super::super::tests::catalogue_surface(peer, "workspace", "entry")
    }
}
