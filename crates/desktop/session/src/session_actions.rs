//! The session's own actions, offered to a turn's agent as steps of the broker
//! (`docs/designs/app-language/shell.md` §8.1, "Any action").
//!
//! The agent answering a person's turn arranges the screen as the REPL does: the
//! layout's `place` and `place-found`, the undo steps, the windows and the notices.
//! Those are published by the session on its own API, on the loop's thread, and this is
//! the provider its broker answers them under, so one catalogue names them for every caller
//! that has a broker: the MCP server, a launched agent, and a task's program alike.
//!
//! Each step is decided where it lands: the broker admits it as the turn's step (the
//! person's grants, the agent's, the issue's), and the session carries it out on the loop's
//! pass, attributed to the agent and the person who asked, as a change the person takes
//! back like any other. The layout is `Rc<RefCell<…>>` on the loop's thread and is
//! never shared: its rows are read on the pass and handed here, and an invocation is handed
//! to the session's API ([`SessionSteps`](crate::platform::steps::SessionSteps)) and answered
//! on the pass, as the API's own calls are.
//!
//! One step is not on the loop: the person's own tilolang line (`session:programs#run-line`,
//! [`wire::RUN_LINE`]). It runs as a step of the device's programs, which the daemon hosts as the
//! person
//! ([`Programs`](tilo_workspace_service::workspaces::task_programs::Programs)), so it makes no
//! frame wait, and the person may stop it while it runs.
#![cfg_attr(
    target_arch = "wasm32",
    allow(
        dead_code,
        reason = "the page offers the layout and the windows as steps next"
    )
)]

use std::sync::Arc;

use tilo_action_services::session_actions as wire;
use tilo_actions::remote::{
    ActionProvider, Admitted, Caller, InvokeRequest, Outcome, Pending, ReceiptStatus, pending,
};
use tilo_actions::{ActionDescriptor, ActionFailure};
use tilo_broker_core::BrokerActor;
use tilo_lock::{MutexRecover as _, RwLockRecover as _};

use crate::platform::steps::{Running, SessionSteps, Step};
use crate::session_services::Dispatch;

/// The session's own actions, as the broker's catalogue names them.
pub(crate) struct SessionActions {
    steps: Arc<dyn SessionSteps>,
    /// The steps handed to the session that have not answered: what a caller's cancel stops.
    running: Arc<Running>,
    /// The device's one dispatch: where the person's own line is run, by the daemon that hosts
    /// every task's programs. `None` until the session's wire serves it, and on a session that
    /// serves none.
    dispatch: std::sync::OnceLock<Arc<Dispatch>>,
    /// The rows the session's own API offered on its last pass: what the catalogue lists.
    /// Read on the loop and written here, so a catalogue built on the broker's own thread
    /// never waits on the session, and never reads the layout from off its thread.
    rows: std::sync::RwLock<Vec<tilo_actions::api::PlacedAction>>,
    /// Where the API stood when the rows were last read
    /// ([`tilo_session_core::surfaces::Surfaces::revision`]).
    read_at: std::sync::Mutex<Vec<(usize, u64)>>,
    /// How many times the rows changed: the revision of the catalogue the daemon is handed.
    generation: std::sync::atomic::AtomicU64,
    /// Told each time the rows changed, for the daemon to be handed them.
    moved: tokio::sync::Notify,
}

impl SessionActions {
    /// The session's actions, whose rows the session hands over on each pass through `steps`.
    pub(crate) fn new(steps: Arc<dyn SessionSteps>) -> Self {
        Self {
            steps,
            running: Arc::default(),
            dispatch: std::sync::OnceLock::new(),
            rows: std::sync::RwLock::default(),
            read_at: std::sync::Mutex::default(),
            generation: std::sync::atomic::AtomicU64::new(0),
            moved: tokio::sync::Notify::new(),
        }
    }

    /// The device's one dispatch, once the session's wire serves it: where a line typed in the
    /// session is run, by the daemon that hosts every task's programs.
    pub(crate) fn keep_dispatch(&self, dispatch: Arc<Dispatch>) {
        let _ = self.dispatch.set(dispatch);
    }

    /// Whether the API moved since its rows were last read: equal revisions offer the same rows,
    /// so a pass reads them again only once what a surface offers moved.
    pub(crate) fn rows_moved(&self, revision: Vec<(usize, u64)>) -> bool {
        let mut read_at = self.read_at.lock_recover();
        let moved = *read_at != revision;
        *read_at = revision;
        moved
    }

    /// Publish the rows the session's own API offers now, as its pass read them: what the
    /// broker's catalogue lists from here on. Whether they are new: a pass that read the same
    /// rows again changes nothing, and no catalogue is rebuilt for it.
    pub(crate) fn offer(&self, rows: Vec<tilo_actions::api::PlacedAction>) -> bool {
        let mut held = self.rows.write_recover();
        let changed = *held != rows;
        *held = rows;
        drop(held);
        if changed {
            self.generation
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            self.moved.notify_one();
        }
        changed
    }

    /// The rows offered now, as the last pass read them.
    pub(crate) fn offered(&self) -> Vec<tilo_actions::api::PlacedAction> {
        self.rows.read_recover().clone()
    }

    /// Serve them on the device's dispatch too, over the shell's link `shell`, for as long as it
    /// lasts: offering the rows the session's last pass read, and the rows again each time a pass
    /// reads other ones.
    #[cfg(unix)]
    pub(crate) fn serve_on(self: &Arc<Self>, shell: runtime_collab::ShellClient) {
        let runtime = match tilo_rt::try_app() {
            Ok(runtime) => runtime,
            Err(error) => {
                tracing::warn!(%error, "the device's dispatch reaches none of the session's own actions");
                return;
            }
        };
        let actions = Arc::clone(self);
        runtime.spawn(async move {
            let provided = match shell
                .provide(
                    wire::PROVIDER,
                    &actions.page(),
                    Arc::clone(&actions) as Arc<dyn ActionProvider + Send + Sync>,
                )
                .await
            {
                Ok(provided) => provided,
                Err(error) => {
                    tracing::warn!(%error, "the device's dispatch reaches none of the session's own actions");
                    return;
                }
            };
            loop {
                actions.moved.notified().await;
                if let Err(error) = provided.publish(&actions.page()).await {
                    tracing::warn!(%error, "the daemon is handed the session's actions no more: they stop changing in its dispatch");
                    return;
                }
            }
        });
    }

    /// Every step the session offers now, as the daemon lists them.
    #[cfg(unix)]
    fn page(&self) -> tilo_actions::remote::CataloguePage {
        let revision = self
            .generation
            .load(std::sync::atomic::Ordering::Acquire)
            .to_string();
        tilo_actions::remote::CataloguePage {
            revision,
            rows: self
                .rows()
                .into_iter()
                .map(|placed| {
                    tilo_actions::remote::CatalogueRow::for_placed_action(
                        wire::PROVIDER,
                        wire::PROVIDER,
                        placed,
                    )
                })
                .collect(),
            exhausted: true,
            ..tilo_actions::remote::CataloguePage::default()
        }
    }
}

const LINE: tilo_actions::ActionParam = tilo_actions::ActionParam::required(
    "line",
    tilo_actions::ParamType::Text,
    "The tilolang line to run as you.",
);
const LINE_PARAMS: &[tilo_actions::ActionParam] = &[LINE];

/// The person's own line, described for the broker's catalogue: a background step, which the
/// person may stop while it runs. The line itself only reads: every change it makes is its own
/// invocation, decided where it lands, and credited to the person.
fn line_descriptor() -> ActionDescriptor {
    use tilo_session_core::desktop::i18n::t;
    let mut contract = tilo_actions::ActionContract {
        execution: tilo_actions::ExecutionMode::Background { cancellable: true },
        result: tilo_actions::ResultSpec::Json {
            schema: serde_json::json!({
                "type": "object",
                "required": ["text", "person_text", "failed"],
            }),
        },
        ..tilo_actions::ActionContract::view()
    };
    // A line runs as the person who typed it, never as an agent: agents' listings leave it out.
    contract.set_audience(tilo_actions::Audience::People);
    ActionDescriptor {
        did: None,
        state: tilo_actions::ActionState::default(),
        semantic_identity: None,
        address: tilo_actions::ActionAddress::new(wire::PROGRAMS_RESOURCE, wire::RUN_LINE),
        resource_kind: wire::PROGRAMS_RESOURCE.into(),
        resource_label: t("programs-resource"),
        action_label: t("programs-run-line"),
        keywords: Vec::new(),
        icon: None,
        description: Some(t("programs-run-line-detail")),
        locus: tilo_actions::ExecutionLocus::default(),
        kind: tilo_actions::OperationKind::View,
        contract,
        input: tilo_actions::InputSpec::None,
        params: LINE_PARAMS.to_vec(),
        view: None,
    }
}

/// The line `slot` carries, as the broker sent it.
fn line_of(slot: Option<&str>) -> Result<String, String> {
    let Some(slot) = slot else {
        return Err("a line takes its text: `line`".into());
    };
    let json = slot
        .strip_prefix(tilo_actions::ARGUMENTS_JSON_PREFIX)
        .ok_or("a line takes its arguments by name")?;
    let arguments: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(json).map_err(|error| error.to_string())?;
    arguments
        .get("line")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| "a line takes its text: `line`".into())
}

impl SessionActions {
    /// Every step the session offers, as the row it stands in.
    fn rows(&self) -> Vec<tilo_actions::api::PlacedAction> {
        let mut rows = self.offered();
        rows.push(tilo_actions::api::PlacedAction {
            parent: String::new(),
            has_children: false,
            presentation: None,
            action: line_descriptor(),
        });
        rows
    }
}

impl tilo_actions::remote::Admits for SessionActions {
    const PROVIDER: &'static str = wire::PROVIDER;
    const APP: &'static str = wire::PROVIDER;

    fn rows(&self) -> Vec<tilo_actions::api::PlacedAction> {
        self.rows()
    }

    /// Carry out an invocation the device's dispatch admitted for `caller`: a turn's step,
    /// decided by the turn that asked for it, exactly as an app's action the same agent takes in
    /// it is, and answered for an agent working no turn and for one whose grants refuse it with
    /// the same refusal the app action hears.
    fn start(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
        admitted: &Admitted,
    ) -> Result<Pending<Outcome>, String> {
        if request.target.address.resource == wire::PROGRAMS_RESOURCE
            && request.target.address.action == wire::RUN_LINE
        {
            return self.start_line(caller, request, admitted);
        }
        let actor = BrokerActor::for_caller(caller);
        let (done, asked) = pending();
        // The place the ask is in: an agent's turn is the conversation the person wrote in, and
        // a place it opens stands beside that conversation
        // (`docs/designs/app-language/one-app-model.md` §3). The person's own step stands beside
        // the place in front.
        let beside = actor
            .turn()
            .map(|turn| tilo_session_core::layout::turn_key(&turn.conversation, &turn.message))
            .unwrap_or_default();
        let stop = Arc::clone(&admitted.stop);
        self.steps.invoke_step(
            Step::of(
                actor.actor().clone(),
                caller,
                request,
                beside,
                Arc::clone(&stop),
            ),
            done,
        );
        let asked = self.running.follow(request.invocation, &stop, asked);
        Ok(asked.map(|ran| {
            ran.map_err(|error| {
                Box::new(ActionFailure {
                    code: error.code().to_owned(),
                    // A refusal is said in its own words, which is what its caller shows.
                    message: match &error {
                        tilo_actions::remote::ActionCallError::Refused { reason } => reason.clone(),
                        other => other.to_string(),
                    },
                    details: None,
                    retryable: false,
                })
            })
            .map(Option::unwrap_or_default)
        }))
    }

    /// Stop a step still waiting for what it waits for: the session's pass sees it stopped,
    /// and the step answers so.
    fn stop_call(&self, _caller: &Caller, id: &tilo_actions::InvocationId) -> bool {
        if !self.running.stop(id) {
            return false;
        }
        self.steps.stopped();
        true
    }
}

impl SessionActions {
    /// Run the person's own line: as a step of the device's programs, which the daemon hosts for
    /// them, off the loop, and answered when the program ends. The session hands the daemon the
    /// run's group with it, and stops the step there when the person stops the line.
    fn start_line(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
        _admitted: &Admitted,
    ) -> Result<Pending<Outcome>, String> {
        let actor = BrokerActor::for_caller(caller);
        if actor.is_agent() {
            return Err("a line runs as the person at this device, never as an agent".into());
        }
        if actor.actor().person_id().is_none() {
            return Err("a line runs as the person at this device".into());
        }
        let argument = request.argument.to_slot();
        let program = line_of(argument.as_deref())?;
        let Some(dispatch) = self.dispatch.get().map(Arc::clone) else {
            return Err("this desktop runs no tilolang programs".into());
        };
        if caller.workspace().is_none() {
            return Err("a line runs in no workspace of this device".into());
        }
        let group = request
            .context
            .as_ref()
            .and_then(|context| context.group.clone())
            .unwrap_or_else(|| tilo_actions::WorkGroup {
                id: wire::PROGRAMS_RESOURCE.to_owned(),
                label: None,
                // The person's own REPL, as their API's program sessions are: what the line
                // does is grouped there, and nothing an agent did is.
                kind: "api".into(),
                declared_id: None,
                session: None,
            });
        let mut step = InvokeRequest::plain(
            tilo_action_services::task_programs::target(),
            serde_json::Map::from_iter([("program".to_owned(), serde_json::json!(program))]),
        );
        step.context = Some(tilo_actions::ActionContext {
            group: Some(group),
            ..tilo_actions::ActionContext::default()
        });
        let (stopped_at, stop_where_it_runs) = (request.invocation, step.invocation);
        let (stopping, stopped) = (Arc::clone(&dispatch), caller.clone());
        let (ended, running) = tilo_actions::remote::pending();
        let (following, asker) = (Arc::clone(&dispatch), caller.clone());
        dispatch
            .invoke(caller, step)
            .then(move |receipt| match receipt {
                Some(Ok(receipt)) => match receipt.status {
                    ReceiptStatus::Completed { output } => ended.complete(Ok(output)),
                    ReceiptStatus::Failed { error } => ended.complete(Err(Box::new(error))),
                    // The daemon took the step up and runs it on: the line follows it there to
                    // its end, however long the program takes.
                    ReceiptStatus::Accepted => {
                        followed(following, asker, receipt.invocation, None, ended);
                    }
                    // The daemon hosts every program to its end: any other receipt is the step it
                    // could not take.
                    other => ended.complete(Err(Box::new(ActionFailure {
                        code: "task_program_unavailable".to_owned(),
                        message: format!("the program's step answered {other:?}"),
                        details: None,
                        retryable: true,
                    }))),
                },
                Some(Err(error)) => ended.complete(Err(Box::new(ActionFailure {
                    code: error.code().to_owned(),
                    message: error.to_string(),
                    details: None,
                    retryable: true,
                }))),
                None => drop(ended),
            });
        Ok(self.running.following(
            stopped_at,
            Arc::new(move || {
                // The daemon stops what it hosts: the cancel is sent now, and answered there.
                drop(stopping.cancel(&stopped, &stop_where_it_runs));
            }),
            running,
        ))
    }
}

/// Follow the program's step `invocation`, which the daemon took up, to how it ended, answering
/// `ended` then: each look waits on the daemon for the step to move past `seen`.
fn followed(
    dispatch: Arc<Dispatch>,
    caller: Caller,
    invocation: tilo_actions::InvocationId,
    seen: Option<tilo_actions::remote::UpdateMark>,
    ended: tilo_actions::remote::Completer<tilo_actions::remote::Outcome>,
) {
    let until = tilo_actions::remote::wait_deadline(tilo_actions::remote::MAX_REMOTE_WAIT_MS);
    tilo_action_calls::settle_with(&*dispatch, &caller, invocation, seen, until).then(
        move |state| {
            let Some(state) = state.flatten() else {
                ended.complete(Err(Box::new(ActionFailure {
                    code: "task_program_unavailable".to_owned(),
                    message: "the daemon no longer knows the program's step".to_owned(),
                    details: None,
                    retryable: true,
                })));
                return;
            };
            match state.update {
                tilo_actions::InvocationUpdate::Succeeded { output, .. } => {
                    ended.complete(Ok(output));
                }
                tilo_actions::InvocationUpdate::Failed { error, .. } => {
                    ended.complete(Err(Box::new(error)));
                }
                tilo_actions::InvocationUpdate::Cancelled { message, .. } => {
                    ended.complete(Err(Box::new(ActionFailure {
                        code: "cancelled".to_owned(),
                        message: message.unwrap_or_else(|| "the program was stopped".to_owned()),
                        details: None,
                        retryable: false,
                    })));
                }
                moving => {
                    let seen = Some(tilo_actions::remote::UpdateMark::of(&moving));
                    followed(dispatch, caller, invocation, seen, ended);
                }
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tilo_actions::remote::{ActionCallError, Caller, PendingPoll};
    #[cfg(target_os = "linux")]
    use tilo_actions::remote::{ActionProvider as _, ReceiptStatus};

    /// The device's daemon, started over a profile of the test's own, and the session running in
    /// this process as its shell on the link the daemon made
    /// ([`crate::shell_session::start_in_process`]): every call the tests make is the daemon's,
    /// as an app's or an agent's is.
    #[cfg(target_os = "linux")]
    struct Device {
        /// Stopped first: its link closing is what ends the providers it served there.
        session: crate::Session,
        _daemon: tilo_runtime::daemon::Running,
        /// The profile the daemon serves, its sockets inside it.
        _profile: tempfile::TempDir,
    }

    #[cfg(target_os = "linux")]
    impl std::ops::Deref for Device {
        type Target = crate::Session;

        fn deref(&self) -> &Self::Target {
            &self.session
        }
    }

    #[cfg(target_os = "linux")]
    impl std::ops::DerefMut for Device {
        fn deref_mut(&mut self) -> &mut Self::Target {
            &mut self.session
        }
    }

    #[cfg(target_os = "linux")]
    impl Device {
        /// The device's one dispatch over the session's link: where a call goes, and where it is
        /// followed, as the person the link was made for or the caller the session names.
        fn dispatch(&self) -> runtime_collab::ShellDispatch {
            let link = self
                .session
                .shared
                .daemon
                .link()
                .expect("the session runs on the daemon's link");
            link.dispatch()
        }

        /// Run one frame of the session, whose pass carries what its own steps asked.
        fn frame(&mut self) {
            self.session
                .step(Duration::from_millis(1))
                .expect("a frame");
        }
    }

    /// A headless session serving the session's own actions on the device's daemon, with a
    /// workspace in front: where the daemon is asked for the session's own steps.
    #[cfg(target_os = "linux")]
    fn serving(
        state: &std::path::Path,
        app_wire: &std::path::Path,
        person: &str,
        workspace: &str,
    ) -> Device {
        power_session(state, app_wire, person, workspace, Vec::new())
    }

    /// What `ask` answers, run until the session's pass has answered it: a host step's rows and
    /// its invocation are read on the loop, which steps here until the answer is in. The ask is
    /// the device's, answered off this thread, so the loop is free to carry out what it asked.
    fn answered<T: Send + 'static>(
        session: &mut crate::Session,
        ask: impl FnOnce() -> tilo_actions::remote::Pending<Result<T, ActionCallError>>,
    ) -> Result<T, ActionCallError> {
        let (done, mut answered) = tilo_actions::remote::pending();
        ask().then(move |answer| done.complete(answer));
        let deadline = tilo_test_env::hang_deadline();
        while std::time::Instant::now() < deadline {
            session.step(Duration::from_millis(1)).expect("a frame");
            if let PendingPoll::Ready(answer) = answered.poll_ready() {
                return answer.expect("the daemon answers");
            }
        }
        Err(ActionCallError::Refused {
            reason: "the session did not answer".to_owned(),
        })
    }

    /// The line `line`, as a composer asks it: the session's own provider, running it as the
    /// person who typed it.
    #[cfg(target_os = "linux")]
    fn run_line(line: &str) -> tilo_actions::remote::InvokeRequest {
        tilo_actions::remote::InvokeRequest::plain(
            tilo_action_services::session_actions::run_line_target(),
            serde_json::Map::from_iter([("line".to_owned(), serde_json::json!(line))]),
        )
    }

    /// What the line `request` answered as `person`, running the session until the invocation
    /// ends at the device's daemon: its output, or why it ended otherwise.
    #[cfg(target_os = "linux")]
    fn ended_line(
        device: &mut Device,
        person: &Caller,
        request: &tilo_actions::remote::InvokeRequest,
    ) -> Result<serde_json::Value, ActionCallError> {
        let dispatch = device.dispatch();
        let receipt = answered(&mut *device, || dispatch.invoke(person, request.clone()))
            .expect("the daemon admits the person's line");
        // A line that ended before its receipt answered: what it answered is the receipt's.
        if let ReceiptStatus::Completed { output } = receipt.status {
            return Ok(output.value.unwrap_or_default());
        }
        followed(device, &dispatch, person, request)
    }

    /// Where the line `request`, already admitted for `person`, ended: its output, or why it
    /// ended otherwise. The daemon follows a background one as the session answers it, so the
    /// loop steps until the line has ended.
    #[cfg(target_os = "linux")]
    fn followed(
        device: &mut Device,
        dispatch: &runtime_collab::ShellDispatch,
        person: &Caller,
        request: &tilo_actions::remote::InvokeRequest,
    ) -> Result<serde_json::Value, ActionCallError> {
        let deadline = tilo_test_env::hang_deadline();
        while std::time::Instant::now() < deadline {
            device.frame();
            // Where the daemon last followed the line to: a background one is read off its
            // record, which the session answers without waiting on its pass.
            if let Some(state) = dispatch.observe(person, &request.invocation)
                && state.update.is_terminal()
            {
                return match state.update {
                    tilo_actions::InvocationUpdate::Succeeded { output, .. } => {
                        Ok(output.value.unwrap_or_default())
                    }
                    tilo_actions::InvocationUpdate::Failed { error, .. } => {
                        Err(ActionCallError::Refused {
                            reason: error.message,
                        })
                    }
                    tilo_actions::InvocationUpdate::Cancelled { message, .. } => {
                        Err(ActionCallError::Refused {
                            reason: message.unwrap_or_else(|| "stopped".to_owned()),
                        })
                    }
                    _ => Err(ActionCallError::Unanswered),
                };
            }
        }
        Err(ActionCallError::Refused {
            reason: "the line never ended".to_owned(),
        })
    }

    /// A headless session whose workspace the person at this device owns, running as the
    /// device's daemon's shell: the shell's own actions are enough for a line to change something.
    #[cfg(target_os = "linux")]
    fn line_session(
        state: &std::path::Path,
        app_wire: &std::path::Path,
        person: &str,
        workspace: &str,
    ) -> Device {
        // The daemon runs the line in a task's host it starts through the launcher, on the
        // runtimes an installed app runs on: the launcher is named to this process and the shell
        // installed in the device's store before the daemon starts, as a person's computer has
        // them.
        test_server::dev_apps::furnished()
            .expect("the run built the launcher and the tilolang host a line runs in");
        let store = tilo_paths::device_data_dir().expect("the device's app store");
        test_server::dev_apps::install_named(&store, &["so.tilo.shell"]);
        test_server::dev_apps::install_runtimes(&store.join("runtimes"));
        let mut device = power_session(state, app_wire, person, workspace, Vec::new());
        for _ in 0..4 {
            device.frame();
        }
        device
    }

    /// The person's own line runs as them, in the run the daemon hands their programs: what it
    /// changes lands on their layout, where the person sees it.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_line_runs_as_the_person_and_what_it_changes_is_theirs() {
        const WORKSPACE: &str = "3b6a8f2c-3d4e-4f5a-8b9c-0d1e2f3a4b5f";
        let _settled = tilo_ui_base::motion::testing::settled();
        let state = tempfile::tempdir().expect("a state directory");
        let (_env, _identity_root, person_id) = listed_workspace(state.path(), WORKSPACE);
        let app_wire = tempfile::tempdir().expect("a directory to serve the broker in");
        let mut session = line_session(state.path(), app_wire.path(), &person_id, WORKSPACE);
        let person = Caller::local_person(person_id).in_workspace(WORKSPACE);
        let rows = session.layout().borrow().reading().rows.len();

        // The daemon runs the person's line in the run it hands their programs, which admits it
        // as them: its call reaches the session, and what it asks for lands on their layout.
        let answer = ended_line(
            &mut session,
            &person,
            &run_line("session.new_strip(name: \"Mine\")"),
        )
        .expect("the line runs as the person");
        assert_eq!(answer["failed"], serde_json::json!(false), "{answer}");
        assert_eq!(
            answer["answer"]["changed"],
            serde_json::json!(1),
            "the line changed the layout: {answer}"
        );
        assert_eq!(
            (
                &answer["answer"]["steps"][0]["app"],
                &answer["answer"]["steps"][0]["action"]
            ),
            (
                &serde_json::json!("so.tilo.session"),
                &serde_json::json!("new-strip")
            ),
            "the line's one step is the session's new-strip: {answer}"
        );
        // The strip the line made is a row of the person's layout: what the shell draws for them,
        // a pass or more after the line ended.
        let deadline = tilo_test_env::hang_deadline();
        while session.layout().borrow().reading().rows.len() == rows {
            assert!(
                std::time::Instant::now() < deadline,
                "the line's strip stands on the person's layout: {answer}"
            );
            session.frame();
        }
        let reading = session.layout().borrow().reading();
        assert_eq!(
            reading.rows.len(),
            rows + 1,
            "the line made one strip: {answer}"
        );
        assert!(
            reading.rows.iter().any(|row| row.name == "Mine"),
            "the strip stands by the name the line gave it: {answer}"
        );
    }

    /// A line that does not parse is answered with where it went wrong, never run.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_line_that_does_not_parse_is_answered_with_its_place() {
        const WORKSPACE: &str = "4b6a8f2c-3d4e-4f5a-8b9c-0d1e2f3a4b50";
        let _settled = tilo_ui_base::motion::testing::settled();
        let state = tempfile::tempdir().expect("a state directory");
        let (_env, _identity_root, person_id) = listed_workspace(state.path(), WORKSPACE);
        let app_wire = tempfile::tempdir().expect("a directory to serve the broker in");
        let mut session = line_session(state.path(), app_wire.path(), &person_id, WORKSPACE);
        let person = Caller::local_person(person_id).in_workspace(WORKSPACE);

        let answer = ended_line(&mut session, &person, &run_line("session.new_strip("))
            .expect("a line that does not parse is still an answer");
        assert_eq!(answer["failed"], serde_json::json!(true), "{answer}");
        let said = answer["person_text"]
            .as_str()
            .filter(|said| !said.is_empty())
            .or_else(|| answer["text"].as_str())
            .unwrap_or_default();
        assert!(
            said.contains("1:"),
            "the answer names the line and column it went wrong at: {answer}"
        );
    }

    /// A person who is no member of the workspace cannot have a line run there, and hears the
    /// system's word for it.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_line_in_a_workspace_the_person_is_no_member_of_is_refused() {
        const WORKSPACE: &str = "5b6a8f2c-3d4e-4f5a-8b9c-0d1e2f3a4b51";
        /// A workspace this device holds nothing of: the person at it is no member there.
        const ELSEWHERE: &str = "5b6a8f2c-3d4e-4f5a-8b9c-0d1e2f3a4b59";
        let _settled = tilo_ui_base::motion::testing::settled();
        let state = tempfile::tempdir().expect("a state directory");
        let (_env, _identity_root, person_id) = listed_workspace(state.path(), WORKSPACE);
        let app_wire = tempfile::tempdir().expect("a directory to serve the broker in");
        let mut device = line_session(state.path(), app_wire.path(), &person_id, WORKSPACE);
        // The daemon decides each call in the workspace its caller names: one this device holds
        // nothing of, and the person at it is in no way a member of.
        let elsewhere = Caller::local_person(person_id).in_workspace(ELSEWHERE);
        let dispatch = device.dispatch();
        let request = run_line("session.new_strip()");
        // Refused where it was asked: nothing ran.
        if let Err(refused) = answered(&mut device, || dispatch.invoke(&elsewhere, request.clone()))
        {
            assert!(
                matches!(
                    refused,
                    ActionCallError::NotPermitted
                        | ActionCallError::Refused { .. }
                        | ActionCallError::Unavailable { .. }
                ),
                "the line is refused in the system's words: {refused:?}"
            );
        } else {
            // Admitted where it was asked, and the line ends where it runs: it ran nowhere.
            let ended = followed(&mut device, &dispatch, &elsewhere, &request);
            assert!(
                ended.is_err(),
                "the line runs nowhere in a workspace the person is no member of: {ended:?}"
            );
        }
    }

    /// A line the person stops while it runs makes no change and reads cancelled. The line asks
    /// them for a grant, and waits on their yes while it runs: stopping it is stopping a call
    /// that has not run, never one that ended already.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_line_the_person_stops_ends_cancelled_and_makes_no_change() {
        const WORKSPACE: &str = "6b6a8f2c-3d4e-4f5a-8b9c-0d1e2f3a4b52";
        let _settled = tilo_ui_base::motion::testing::settled();
        let state = tempfile::tempdir().expect("a state directory");
        let (_env, _identity_root, person_id) = listed_workspace(state.path(), WORKSPACE);
        let app_wire = tempfile::tempdir().expect("a directory to serve the broker in");
        let mut device = line_session(state.path(), app_wire.path(), &person_id, WORKSPACE);
        let person = Caller::local_person(person_id).in_workspace(WORKSPACE);
        let rows = device.layout().borrow().reading().rows.len();
        let dispatch = device.dispatch();
        // A grant that lets an app drive a device is the person's to give: the line's call waits
        // in its asked record until then, so the line is still running whatever the pass did.
        let request = run_line(&format!(
            "use tilo.workspace as workspace\n\
             workspace.access.set_drive(workspace: \"{WORKSPACE}\", app: \"so.tilo.session\", \
             device: \"{}\", kinds: \"read\", allowed: true)",
            "00".repeat(32),
        ));

        // The line's call waits for the person's yes, which only they give: it runs on.
        answered(&mut device, || dispatch.invoke(&person, request.clone()))
            .expect("the daemon admits the person's line");
        answered(&mut device, || {
            dispatch.cancel(&person, &request.invocation)
        })
        .expect("the person stops the line");

        let deadline = tilo_test_env::hang_deadline();
        let mut ended = None;
        while std::time::Instant::now() < deadline {
            device.frame();
            if let Some(state) = dispatch.observe(&person, &request.invocation)
                && state.update.is_terminal()
            {
                ended = Some(state.update);
                break;
            }
        }
        assert!(
            matches!(
                ended,
                Some(tilo_actions::InvocationUpdate::Cancelled { .. })
            ),
            "a stopped line reads cancelled: {ended:?}"
        );
        assert_eq!(
            device.layout().borrow().reading().rows.len(),
            rows,
            "the stopped line made no change"
        );
    }

    /// The session's own actions are the device's: the layout the session publishes offers the
    /// `place` the person at this device asks the daemon for, the daemon admits the step by the
    /// session's own address, and the session carries it out on its pass as the person's — what
    /// they take back like any step of theirs.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_sessions_own_actions_are_the_devices() {
        const WORKSPACE: &str = "7b6a8f2c-3d4e-4f5a-8b9c-0d1e2f3a4b53";
        let _settled = tilo_ui_base::motion::testing::settled();
        let state = tempfile::tempdir().expect("a state directory");
        let (_env, _identity_root, me) = listed_workspace(state.path(), WORKSPACE);
        let app_wire = tempfile::tempdir().expect("a directory to serve the actions in");
        let mut device = serving(state.path(), app_wire.path(), &me, WORKSPACE);
        device.frame();
        let workspace = device
            .handle()
            .read(|tree| tree.active_workspace().map(|held| held.id().to_string()))
            .expect("a workspace is in front");
        let person = Caller::local_person(me.clone()).in_workspace(workspace);

        // The resource itself: the layout is the session's own, and the place is its action.
        let actions = actions_on(&device, tilo_session_core::layout::RESOURCE);
        assert!(
            actions.iter().any(|action| action == "place"),
            "the layout offers the place the daemon is asked for: {actions:?}"
        );

        // The daemon invokes it on the session's own provider as the person, and the session
        // carries it out on its pass: the step is theirs to take back.
        let placed = invoke_session_step(
            &mut device,
            &person,
            tilo_session_core::layout::RESOURCE,
            "place",
            serde_json::Map::from_iter([
                ("resource".to_owned(), serde_json::json!("notes:1")),
                ("x".to_owned(), serde_json::json!(80)),
                ("y".to_owned(), serde_json::json!(60)),
            ]),
        );
        assert!(
            placed.is_ok(),
            "the daemon carries out the person's place: {placed:?}"
        );
        // The step lands on the session's pass, and it is the person's to take back.
        let deadline = tilo_test_env::hang_deadline();
        loop {
            device.frame();
            if device.layout().borrow_mut().undo(&me) {
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the place the daemon carried out never became the person's step"
            );
        }
    }

    #[cfg(target_os = "linux")]
    struct FakeSystem {
        power: std::sync::Mutex<tilo_system_service::model::Power>,
        power_reads: std::sync::atomic::AtomicUsize,
        refusal: std::sync::Mutex<Option<String>>,
        changes: std::sync::Mutex<Vec<tilo_system_service::device::Change>>,
    }

    #[cfg(target_os = "linux")]
    impl FakeSystem {
        fn new() -> std::sync::Arc<Self> {
            use tilo_system_service::model::{Power, PowerMode};
            std::sync::Arc::new(Self {
                power: std::sync::Mutex::new(Power {
                    modes: vec![PowerMode::Saver, PowerMode::Balanced],
                    mode: Some(PowerMode::Balanced),
                    ..Power::default()
                }),
                power_reads: std::sync::atomic::AtomicUsize::new(0),
                refusal: std::sync::Mutex::new(None),
                changes: std::sync::Mutex::new(Vec::new()),
            })
        }

        fn changes(&self) -> Vec<tilo_system_service::device::Change> {
            self.changes.lock().expect("changes lock").clone()
        }

        fn power_reads(&self) -> usize {
            self.power_reads.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    #[cfg(target_os = "linux")]
    impl tilo_system_service::device::System for FakeSystem {
        fn power(&self) -> tilo_system_service::model::Power {
            self.power_reads
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.power.lock().expect("power lock").clone()
        }

        fn power_mode(&self) -> Option<tilo_system_service::model::PowerMode> {
            self.power.lock().expect("power lock").mode
        }

        fn user_switching(&self) -> bool {
            self.power.lock().expect("power lock").user_switching
        }

        fn update(&self) -> tilo_system_service::update::Update {
            tilo_system_service::update::Update::default()
        }

        fn time(&self) -> tilo_system_service::model::Time {
            tilo_system_service::model::Time::default()
        }

        fn keyboard_light(&self) -> tilo_system_service::model::KeyboardLight {
            tilo_system_service::model::KeyboardLight::default()
        }

        fn change(&self, change: &tilo_system_service::device::Change) -> Result<(), String> {
            self.changes
                .lock()
                .expect("changes lock")
                .push(change.clone());
            if let tilo_system_service::device::Change::PowerMode(mode) = change {
                let refusal = self.refusal.lock().expect("refusal lock").clone();
                if let Some(reason) = refusal {
                    return Err(reason);
                }
                self.power.lock().expect("power lock").mode = Some(*mode);
            }
            Ok(())
        }

        fn locate(&self) -> Result<settings_store::day_schedule::Location, String> {
            Err("no fix".into())
        }

        fn nearest_zone(
            &self,
            _location: settings_store::day_schedule::Location,
        ) -> Option<String> {
            None
        }
    }

    /// Build an invoke request for `(resource, action)` with `arguments`, at `provider`.
    #[cfg(target_os = "linux")]
    fn session_step_at(
        provider: &str,
        resource: &str,
        action: &str,
        arguments: serde_json::Map<String, serde_json::Value>,
    ) -> tilo_actions::remote::InvokeRequest {
        tilo_actions::remote::InvokeRequest {
            argument: tilo_actions::remote::InvokeArgument::Json(arguments),
            ..tilo_actions::remote::InvokeRequest::plain(
                tilo_actions::remote::RemoteActionTarget {
                    provider: provider.to_owned(),
                    address: tilo_actions::ActionAddress::new(resource, action),
                },
                serde_json::Map::new(),
            )
        }
    }

    /// Build a session-action invoke request for `(resource, action)` with `arguments`, at the
    /// session's own provider: a surface it draws.
    #[cfg(target_os = "linux")]
    fn session_step(
        resource: &str,
        action: &str,
        arguments: serde_json::Map<String, serde_json::Value>,
    ) -> tilo_actions::remote::InvokeRequest {
        session_step_at(
            tilo_action_services::session_actions::PROVIDER,
            resource,
            action,
            arguments,
        )
    }

    /// Give the session a real device identity and put `workspace` under it so the broker
    /// admits the person's and their agent's calls on this device.
    #[cfg(target_os = "linux")]
    fn listed_workspace(
        state: &std::path::Path,
        workspace: &str,
    ) -> (tilo_test_env::ScopedEnv, tempfile::TempDir, String) {
        use std::os::unix::fs::PermissionsExt as _;

        let root = tempfile::tempdir().expect("an identity directory");
        let xdg = root.path().join("config");
        let system = root.path().join("system");
        let runtime = root.path().join("run");
        std::fs::create_dir_all(&runtime).expect("a runtime directory");
        std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o700))
            .expect("the runtime directory is this user's");
        let mut env = tilo_test_env::ScopedEnv::new();
        env.set("XDG_CONFIG_HOME", &xdg)
            .set("XDG_DATA_HOME", root.path().join("data"))
            .set("XDG_CACHE_HOME", root.path().join("cache"))
            .set("XDG_RUNTIME_DIR", &runtime)
            // The device's daemon keeps the person's workspaces under the state home, and this
            // session's own state is there too: one store, which the daemon holds.
            .set("XDG_STATE_HOME", state)
            .set("TILO_IDENTITY_ROOT", &system)
            .set(tilo_identity::provisioning::FILE_SECRETS_ENV, "1");
        let paths = tilo_device_identity::IdentityPaths::under(&system);
        // The account's own store below the identity directory, where every reader looks.
        tilo_identity::sources::test_trust::install();
        // This process stands in for the machine's daemon while the identity is provisioned: the
        // daemon the tests start afterwards takes the key itself, so it is let go of here.
        let taken_key = tilo_identity::provisioning::provisioned_as_its_daemon(
            &tilo_identity::store::account_identity_dir(&xdg.join("tilo/identity")),
            &paths,
            tilo_identity::provisioning::IdentityStorage::Files,
        )
        .expect("this computer's identity");
        let device = taken_key.key().clone();
        let cert = tilo_device_identity::persist::read_owner_cert(&paths)
            .expect("this device's certificate")
            .expect("the owner's certificate");
        drop(taken_key);
        workspace_held_here(state, workspace, &cert, &device);
        (env, root, hex::encode(cert.user_public_key))
    }

    /// Found `workspace` on this computer's own workspace service, below the state home: the
    /// copy this device's daemon opens when it starts, and holds from then on, and the workspace
    /// the shell's membership is read against.
    #[cfg(target_os = "linux")]
    fn workspace_held_here(
        state: &std::path::Path,
        workspace: &str,
        cert: &tilo_user_identity::DeviceCert,
        key: &ed25519_dalek::SigningKey,
    ) {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("a runtime for this device's own workspace service");
        runtime.block_on(async {
            let endpoint = iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
                .relay_mode(iroh::RelayMode::Disabled)
                .secret_key(iroh::SecretKey::from_bytes(&key.to_bytes()))
                .bind()
                .await
                .expect("this device's endpoint");
            let signer: std::sync::Arc<dyn collab_types::signer::DeviceSigner> =
                std::sync::Arc::new(key.clone());
            // The key service stays open while the service runs, as the daemon keeps it: its pass
            // founds the groups the workspace's first writes seal under.
            let tilo_workspace_service::own_device::Opened {
                service,
                keys: _keys,
            } = tilo_workspace_service::own_device::open_in(
                &state.join("tilo").join("device").join("own"),
                tilo_workspace_service::own_device::Device {
                    cert,
                    signer: &signer,
                    itself: None,
                },
                tilo_workspace_service::own_device::vault_key(key),
                endpoint.clone(),
                std::sync::Arc::new(key_group::NoSealChecks),
                |config| tilo_workspace_service::service::ServiceConfig {
                    reaching: tilo_endpoint_reachability::Reaching::WhenNeeded,
                    founding_registries: tilo_workspace_service::service::RegistriesFile::default(),
                    ..config
                },
            )
            .await
            .expect("this device's own workspace service opens");
            // This device founds its person's workspaces: their own workspace, which names it
            // as the device that does, is founded before any other.
            tilo_workspace_service::workspaces::person_workspace::found_named_by_the_fixture(
                service.workspaces(),
            )
            .await
            .expect("this device founds its person's own workspace");
            service
                .place_own_workspace(workspace, "Shell", cert)
                .await
                .expect("this device's service places the workspace");
            drop(service);
            endpoint.close().await;
        });
    }

    /// Step `session` until `power` has no pending action left and return its reading.
    #[cfg(target_os = "linux")]
    fn settled_power(session: &mut crate::Session) -> serde_json::Value {
        let deadline = tilo_test_env::hang_deadline();
        while std::time::Instant::now() < deadline {
            session.step(Duration::from_millis(1)).expect("a frame");
            let reading = session
                .read(tilo_system_service::POWER)
                .expect("power reading");
            if reading["pending"] == serde_json::json!([]) {
                return reading;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("power action never settled")
    }

    /// Start the device's daemon over a profile of the test's own and, on the link it makes, a
    /// headless session mounted with `services` as its shell: a workspace in front where
    /// `person_id` owns the workspace and agent `scribe` is allowed to read and act.
    #[cfg(target_os = "linux")]
    fn power_session(
        state: &std::path::Path,
        app_wire: &std::path::Path,
        person_id: &str,
        workspace_id: &str,
        services: Vec<Box<dyn tilo_service::Service>>,
    ) -> Device {
        use std::os::unix::fs::PermissionsExt as _;

        std::fs::set_permissions(app_wire, std::fs::Permissions::from_mode(0o700))
            .expect("the actions directory is this user's");
        let profile = tempfile::tempdir().expect("a profile for the daemon");
        std::fs::set_permissions(profile.path(), std::fs::Permissions::from_mode(0o700))
            .expect("the profile is this user's");
        let (daemon, mut session) = crate::shell_session::start_in_process(
            profile.path(),
            crate::Options {
                presentation: ui::headless::fixture_runner_inputs,
                services,
                person: person_id.to_owned(),
                collab: false,
                state: Some(state.to_path_buf()),
                app_socket: crate::AppSocket::At(app_wire.join("collab.sock")),
                ..crate::Options::default()
            },
            &[tilo_compositor::OutputConfig::new("HEADLESS-1", 1280, 800)],
            Duration::from_secs(60),
        )
        .expect("the daemon starts and the session runs as its shell");
        let id = tilo_desktop_model::WorkspaceId::parse(workspace_id).expect("workspace id");
        let mut workspace = tilo_desktop_model::Workspace::new(id, "Shell");
        workspace.policy.owner = Some(person_id.to_owned());
        workspace.policy.grants.push(tilo_action_policy::Grant::new(
            "agent-member:scribe:session",
            tilo_action_policy::Grantee::agent("scribe", person_id.to_owned()),
            workspace.policy.node(),
            tilo_action_types::KindSet::ALL,
            tilo_action_policy::Answer::Allow,
            tilo_action_policy::Grantee::person(person_id.to_owned()),
        ));
        session.handle().replace_tree(tilo_desktop_model::Layout {
            active: workspace.id(),
            workspaces: vec![workspace],
            ..tilo_desktop_model::Layout::default()
        });
        for _ in 0..4 {
            session.step(Duration::from_millis(1)).expect("a frame");
        }
        Device {
            session,
            _daemon: daemon,
            _profile: profile,
        }
    }

    /// Every power-profile or power-mode action the session publishes, by the resource it is on,
    /// the action, and the resource's kind: what the device's daemon invokes on the session's own
    /// provider.
    #[cfg(target_os = "linux")]
    fn power_profile_actions(device: &Device) -> Vec<(String, String, String)> {
        fn walk(resources: &[tilo_actions::ResourceSpec], out: &mut Vec<(String, String, String)>) {
            for resource in resources {
                let id = resource.id.as_str();
                if id == tilo_system_service::POWER || id.starts_with("power:") {
                    for action in &resource.actions {
                        if action.id.contains("mode") || action.id.contains("profile") {
                            out.push((id.to_owned(), action.id.clone(), resource.kind.clone()));
                        }
                    }
                }
                walk(&resource.children, out);
            }
        }
        let mut actions = Vec::new();
        walk(&device.resources(), &mut actions);
        actions
    }

    /// Build a one-field JSON argument map for a session action call.
    #[cfg(target_os = "linux")]
    fn single_arg(key: &str, value: &str) -> serde_json::Map<String, serde_json::Value> {
        let mut map = serde_json::Map::new();
        map.insert(key.to_owned(), serde_json::json!(value));
        map
    }

    /// Build a settled `SystemService` backed by a fresh `FakeSystem` test double.
    #[cfg(target_os = "linux")]
    fn fake_system_service() -> (std::sync::Arc<FakeSystem>, Box<dyn tilo_service::Service>) {
        let fake = FakeSystem::new();
        let mut service = tilo_system_service::SystemService::new(
            std::sync::Arc::clone(&fake) as std::sync::Arc<dyn tilo_system_service::device::System>,
            None,
        )
        .expect("system");
        tilo_service::Service::settle(&mut service);
        (fake, Box::new(service))
    }

    /// Invoke a session action on the device's dispatch as `person`, as Settings' window's own
    /// click is: the daemon admits it, and the session carries it out on its pass.
    #[cfg(target_os = "linux")]
    fn invoke_session_step(
        device: &mut Device,
        person: &Caller,
        resource: &str,
        action: &str,
        arguments: serde_json::Map<String, serde_json::Value>,
    ) -> Result<tilo_actions::remote::InvocationReceipt, ActionCallError> {
        let dispatch = device.dispatch();
        answered(device, || {
            dispatch.invoke(person, session_step(resource, action, arguments))
        })
    }

    /// Invoke a service's action on the device's dispatch as `person`, where the person's
    /// listing names it: the services' provider, which is where the shell's own press of it
    /// goes ([`crate::services::app_wire::SERVICES_PROVIDER`]). The session's own provider
    /// lists the surfaces it draws, never a second copy of a service's.
    #[cfg(target_os = "linux")]
    fn invoke_service_step(
        device: &mut Device,
        person: &Caller,
        resource: &str,
        action: &str,
        arguments: serde_json::Map<String, serde_json::Value>,
    ) -> Result<tilo_actions::remote::InvocationReceipt, ActionCallError> {
        let dispatch = device.dispatch();
        let request = session_step_at(
            crate::services::app_wire::SERVICES_PROVIDER,
            resource,
            action,
            arguments,
        );
        answered(device, || dispatch.invoke(person, request))
    }

    /// Build a `PowerLink` populated with the three standard power-profiles-daemon profiles.
    #[cfg(target_os = "linux")]
    fn populated_power_link() -> tilo_session_power::PowerLink {
        let link = tilo_session_power::PowerLink::default();
        link.bridge().note_profiles(vec![
            "performance".into(),
            "balanced".into(),
            "power-saver".into(),
        ]);
        link.bridge().note_active_profile("balanced");
        link
    }

    /// With both the power service and the system service mounted, the listing offers exactly
    /// one power-profile action on `power` / `power:*`: `power#set-power-mode`. Invoking it
    /// where the listing names it — the services' provider — changes the profile through the
    /// system service's test double, and a device refusal surfaces in `problem`.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_session_publishes_one_power_profile_action_and_invoking_it_switches_the_profile() {
        use tilo_system_service::device::Change;
        use tilo_system_service::model::PowerMode;

        const WORKSPACE: &str = "1b6a8f2c-3d4e-4f5a-8b9c-0d1e2f3a4b5d";
        let _settled = tilo_ui_base::motion::testing::settled();
        let state = tempfile::tempdir().expect("a state directory");
        let (_env, _identity_root, person_id) = listed_workspace(state.path(), WORKSPACE);
        let app_wire = tempfile::tempdir().expect("a directory to serve actions in");
        let power_link = populated_power_link();
        let power_service =
            tilo_session_power::SessionPower::without_daemons(power_link.clone()).expect("power");
        let (fake_system, system_service) = fake_system_service();
        let mut session = power_session(
            state.path(),
            app_wire.path(),
            &person_id,
            WORKSPACE,
            vec![Box::new(power_service), system_service],
        );
        assert_eq!(
            power_profile_actions(&session),
            vec![(
                "power".to_owned(),
                "set-power-mode".to_owned(),
                "so.tilo.system.power".to_owned(),
            )],
            "the catalogue offers exactly one power-profile action"
        );
        let person = Caller::local_person(person_id).in_workspace(WORKSPACE);

        // The retired `power:sleep#set-profile` name is gone: no alias, no forwarding.
        let retired = single_arg("profile", "power-saver");
        assert_eq!(
            session.invoke(tilo_session_power::SLEEP, "set-profile", &retired),
            Err(tilo_actions::ApiError::Unknown(
                tilo_actions::ActionAddress::new(tilo_session_power::SLEEP, "set-profile"),
            )),
            "power:sleep#set-profile is unknown on Session::invoke"
        );
        assert_eq!(
            invoke_service_step(
                &mut session,
                &person,
                tilo_session_power::SLEEP,
                "set-profile",
                retired,
            ),
            Err(ActionCallError::UnknownAction),
            "power:sleep#set-profile is unknown on the catalogue provider"
        );
        assert!(power_link.bridge().drain_commands().is_empty());

        // Invoking the one published action switches the profile through the system service.
        invoke_service_step(
            &mut session,
            &person,
            tilo_system_service::POWER,
            "set-power-mode",
            single_arg("mode", "saver"),
        )
        .expect("invoking power#set-power-mode succeeds");
        let power = settled_power(&mut session);
        assert_eq!(power["mode"], serde_json::json!("saver"));
        assert_eq!(power["problem"], serde_json::Value::Null);
        assert_eq!(
            fake_system.changes(),
            vec![Change::PowerMode(PowerMode::Saver)]
        );
        assert!(power_link.bridge().drain_commands().is_empty());

        // A refusal from the device surfaces in `problem` and leaves the mode unchanged.
        *fake_system.refusal.lock().expect("refusal lock") =
            Some("power-profiles-daemon denied the switch".into());
        invoke_service_step(
            &mut session,
            &person,
            tilo_system_service::POWER,
            "set-power-mode",
            single_arg("mode", "balanced"),
        )
        .expect("the refusal lands asynchronously on the resource");
        let power = settled_power(&mut session);
        assert_eq!(power["mode"], serde_json::json!("saver"));
        assert_eq!(
            power["problem"],
            serde_json::json!("power-profiles-daemon denied the switch")
        );

        // An unoffered mode is rejected synchronously with its exact message.
        assert_eq!(
            session.invoke(
                tilo_system_service::POWER,
                "set-power-mode",
                &single_arg("mode", "performance"),
            ),
            Err(tilo_actions::ApiError::InvalidArguments(
                "this device offers no power mode performance".to_owned()
            ))
        );
    }

    /// With only the system service mounted (no power service / no `PowerLink`),
    /// `power#set-power-mode` is still offered and switches the profile through the system
    /// service's test double.
    #[cfg(target_os = "linux")]
    #[test]
    fn without_the_power_service_the_session_still_offers_and_runs_set_power_mode() {
        use tilo_system_service::device::Change;
        use tilo_system_service::model::PowerMode;

        const WORKSPACE: &str = "2b6a8f2c-3d4e-4f5a-8b9c-0d1e2f3a4b5e";

        let _settled = tilo_ui_base::motion::testing::settled();
        let state = tempfile::tempdir().expect("a state directory");
        let (_env, _identity_root, person_id) = listed_workspace(state.path(), WORKSPACE);
        let app_wire = tempfile::tempdir().expect("a directory to serve headless actions in");
        let (fake_system, system_service) = fake_system_service();

        let mut session = power_session(
            state.path(),
            app_wire.path(),
            &person_id,
            WORKSPACE,
            vec![system_service],
        );
        assert_eq!(
            power_profile_actions(&session),
            vec![(
                "power".to_owned(),
                "set-power-mode".to_owned(),
                "so.tilo.system.power".to_owned(),
            )],
            "headless start still offers power#set-power-mode"
        );

        let person = Caller::local_person(person_id).in_workspace(WORKSPACE);
        invoke_service_step(
            &mut session,
            &person,
            tilo_system_service::POWER,
            "set-power-mode",
            single_arg("mode", "saver"),
        )
        .expect("invoking power#set-power-mode in headless session succeeds");
        let power = settled_power(&mut session);
        assert_eq!(power["mode"], serde_json::json!("saver"));
        assert_eq!(
            fake_system.changes(),
            vec![Change::PowerMode(PowerMode::Saver)]
        );
    }

    /// Mount both `SessionPower` and `SystemService` wired through a shared `PowerLink`.
    #[cfg(target_os = "linux")]
    fn live_power_session(
        state: &std::path::Path,
        app_wire: &std::path::Path,
        person_id: &str,
        workspace_id: &str,
        fake_system: &std::sync::Arc<FakeSystem>,
        profiles: Vec<String>,
        active: &str,
    ) -> (tilo_session_power::PowerLink, Device) {
        let power_link = tilo_session_power::PowerLink::default();
        power_link.attached();
        power_link.bridge().note_profiles(profiles);
        power_link.bridge().note_active_profile(active);
        let power_service =
            tilo_session_power::SessionPower::without_daemons(power_link.clone()).expect("power");
        let mut system_service = crate::power::system_service(
            std::sync::Arc::clone(fake_system)
                as std::sync::Arc<dyn tilo_system_service::device::System>,
            None,
            Some(&power_link),
        )
        .expect("system");
        tilo_service::Service::settle(&mut system_service);
        let session = power_session(
            state,
            app_wire,
            person_id,
            workspace_id,
            vec![Box::new(power_service), Box::new(system_service)],
        );
        (power_link, session)
    }

    /// With a `PowerLink`, a profile change arriving from the daemon reaches the `power`
    /// reading live without waiting for a poll of `System::power`.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_daemon_profile_change_reaches_power_without_polling() {
        const WORKSPACE: &str = "3b6a8f2c-3d4e-4f5a-8b9c-0d1e2f3a4b5f";

        let _settled = tilo_ui_base::motion::testing::settled();
        let state = tempfile::tempdir().expect("a state directory");
        let (_env, _identity_root, person_id) = listed_workspace(state.path(), WORKSPACE);
        let app_wire = tempfile::tempdir().expect("a directory to serve live power actions in");

        let fake_system = FakeSystem::new();
        // Give the test double a different mode so any poll of `System::power` would disagree.
        *fake_system.power.lock().expect("power lock") = tilo_system_service::model::Power {
            modes: vec![tilo_system_service::model::PowerMode::Performance],
            mode: Some(tilo_system_service::model::PowerMode::Performance),
            user_switching: true,
            ..tilo_system_service::model::Power::default()
        };
        let (power_link, mut session) = live_power_session(
            state.path(),
            app_wire.path(),
            &person_id,
            WORKSPACE,
            &fake_system,
            vec!["balanced".into(), "power-saver".into()],
            "balanced",
        );

        let reading = session
            .read(tilo_system_service::POWER)
            .expect("power reading");
        assert_eq!(reading["modes"], serde_json::json!(["balanced", "saver"]));
        assert_eq!(reading["mode"], serde_json::json!("balanced"));
        assert_eq!(reading["user-switching"], serde_json::json!(true));

        // The daemon changes profile externally; one session step surfaces it without polling.
        power_link.bridge().note_active_profile("power-saver");
        session.step(Duration::from_millis(1)).expect("a frame");

        let updated = session
            .read(tilo_system_service::POWER)
            .expect("updated power reading");
        assert_eq!(updated["mode"], serde_json::json!("saver"));
        assert_eq!(updated["modes"], serde_json::json!(["balanced", "saver"]));
        assert_eq!(
            fake_system.power_reads(),
            0,
            "the system service never polled System::power()"
        );

        let sleep = session
            .read(tilo_session_power::SLEEP)
            .expect("sleep reading");
        assert_eq!(sleep.get("profile"), None, "{sleep}");
        assert_eq!(sleep.get("profiles"), None, "{sleep}");
    }

    /// What `power` lists as `modes` is exactly what `power#set-power-mode` accepts,
    /// including after the daemon changes the advertised profile list.
    #[cfg(target_os = "linux")]
    #[test]
    fn power_modes_and_set_power_mode_stay_in_step_when_the_daemon_list_changes() {
        use tilo_system_service::device::Change;
        use tilo_system_service::model::PowerMode;

        const WORKSPACE: &str = "4b6a8f2c-3d4e-4f5a-8b9c-0d1e2f3a4b60";

        let _settled = tilo_ui_base::motion::testing::settled();
        let state = tempfile::tempdir().expect("a state directory");
        let (_env, _identity_root, person_id) = listed_workspace(state.path(), WORKSPACE);
        let app_wire = tempfile::tempdir().expect("a directory to serve live mode-list actions in");
        let fake_system = FakeSystem::new();
        let (power_link, mut session) = live_power_session(
            state.path(),
            app_wire.path(),
            &person_id,
            WORKSPACE,
            &fake_system,
            vec!["balanced".into(), "power-saver".into()],
            "balanced",
        );

        assert_eq!(
            session.read(tilo_system_service::POWER).expect("power")["modes"],
            serde_json::json!(["balanced", "saver"])
        );
        assert_eq!(
            session.invoke(
                tilo_system_service::POWER,
                "set-power-mode",
                &single_arg("mode", "performance"),
            ),
            Err(tilo_actions::ApiError::InvalidArguments(
                "this device offers no power mode performance".to_owned()
            ))
        );

        // The daemon now advertises performance and balanced, without power-saver.
        power_link
            .bridge()
            .note_profiles(vec!["performance".into(), "balanced".into()]);
        session.step(Duration::from_millis(1)).expect("a frame");
        assert_eq!(
            session.read(tilo_system_service::POWER).expect("power")["modes"],
            serde_json::json!(["performance", "balanced"])
        );
        assert!(
            session
                .invoke(
                    tilo_system_service::POWER,
                    "set-power-mode",
                    &single_arg("mode", "performance"),
                )
                .is_ok(),
            "performance is accepted once the daemon advertises it"
        );
        let _ = settled_power(&mut session);
        assert_eq!(
            fake_system.changes(),
            vec![Change::PowerMode(PowerMode::Performance)]
        );
        assert_eq!(
            session.invoke(
                tilo_system_service::POWER,
                "set-power-mode",
                &single_arg("mode", "saver"),
            ),
            Err(tilo_actions::ApiError::InvalidArguments(
                "this device offers no power mode saver".to_owned()
            )),
            "saver is refused once the daemon no longer advertises it"
        );

        // When the daemon advertises no profiles, the action becomes unavailable.
        power_link.bridge().note_profiles(Vec::new());
        session.step(Duration::from_millis(1)).expect("a frame");
        assert_eq!(
            session.read(tilo_system_service::POWER).expect("power")["modes"],
            serde_json::json!([])
        );
        assert_eq!(
            session.invoke(
                tilo_system_service::POWER,
                "set-power-mode",
                &single_arg("mode", "balanced"),
            ),
            Err(tilo_actions::ApiError::Unavailable {
                code: "no_power_daemon".to_owned(),
                reason: "This device offers no power modes".to_owned(),
            })
        );
    }

    /// When the session has a `PowerLink` whose power service never attached or fed a
    /// daemon reading, `power` still polls `System::power()` and `set-power-mode` works.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_unattached_power_service_falls_back_to_polling_and_runs_set_power_mode() {
        use tilo_system_service::device::Change;
        use tilo_system_service::model::PowerMode;

        const WORKSPACE: &str = "5b6a8f2c-3d4e-4f5a-8b9c-0d1e2f3a4b61";

        let _settled = tilo_ui_base::motion::testing::settled();
        let state = tempfile::tempdir().expect("a state directory");
        let (_env, _identity_root, person_id) = listed_workspace(state.path(), WORKSPACE);
        let app_wire = tempfile::tempdir().expect("a directory to serve unattached power actions");

        let power_link = tilo_session_power::PowerLink::default();
        let power_service =
            tilo_session_power::SessionPower::without_daemons(power_link.clone()).expect("power");
        let fake_system = FakeSystem::new();
        let mut system_service = crate::power::system_service(
            std::sync::Arc::clone(&fake_system)
                as std::sync::Arc<dyn tilo_system_service::device::System>,
            None,
            Some(&power_link),
        )
        .expect("system");
        tilo_service::Service::settle(&mut system_service);
        let mut session = power_session(
            state.path(),
            app_wire.path(),
            &person_id,
            WORKSPACE,
            vec![Box::new(power_service), Box::new(system_service)],
        );

        let reading = session
            .read(tilo_system_service::POWER)
            .expect("power reading");
        assert_eq!(reading["modes"], serde_json::json!(["saver", "balanced"]));
        assert_eq!(reading["mode"], serde_json::json!("balanced"));
        assert!(
            fake_system.power_reads() >= 1,
            "an unattached power service falls back to polling System::power()"
        );

        let person = Caller::local_person(person_id).in_workspace(WORKSPACE);
        invoke_service_step(
            &mut session,
            &person,
            tilo_system_service::POWER,
            "set-power-mode",
            single_arg("mode", "saver"),
        )
        .expect("set-power-mode works while falling back to polling");
        let power = settled_power(&mut session);
        assert_eq!(power["mode"], serde_json::json!("saver"));
        assert_eq!(
            fake_system.changes(),
            vec![Change::PowerMode(PowerMode::Saver)]
        );
    }

    /// On the live path, the first `power` reading in which `pending` clears after
    /// `set-power-mode` lands already carries the new `mode` without waiting for a D-Bus signal.
    #[cfg(target_os = "linux")]
    #[test]
    fn on_the_live_path_the_first_reading_after_set_power_mode_lands_carries_the_new_mode() {
        const WORKSPACE: &str = "6b6a8f2c-3d4e-4f5a-8b9c-0d1e2f3a4b62";

        let _settled = tilo_ui_base::motion::testing::settled();
        let state = tempfile::tempdir().expect("a state directory");
        let (_env, _identity_root, person_id) = listed_workspace(state.path(), WORKSPACE);
        let app_wire = tempfile::tempdir().expect("a directory to serve live mode actions");
        let fake_system = FakeSystem::new();
        let (_power_link, mut session) = live_power_session(
            state.path(),
            app_wire.path(),
            &person_id,
            WORKSPACE,
            &fake_system,
            vec!["balanced".into(), "power-saver".into()],
            "balanced",
        );

        assert!(
            session
                .invoke(
                    tilo_system_service::POWER,
                    "set-power-mode",
                    &single_arg("mode", "saver"),
                )
                .is_ok()
        );
        // Do NOT push a D-Bus signal onto `power_link.bridge()`; the very first reading
        // where `pending` clears must already carry `"saver"`.
        let reading = settled_power(&mut session);
        assert_eq!(reading["pending"], serde_json::json!([]));
        assert_eq!(reading["mode"], serde_json::json!("saver"));
        assert_eq!(fake_system.power_reads(), 0);
    }

    /// Every action the session publishes on `resource`, by its id.
    #[cfg(target_os = "linux")]
    fn actions_on(device: &Device, resource: &str) -> Vec<String> {
        fn walk(resources: &[tilo_actions::ResourceSpec], named: &str, out: &mut Vec<String>) {
            for resource in resources {
                if resource.id.as_str() == named {
                    out.extend(resource.actions.iter().map(|action| action.id.clone()));
                }
                walk(&resource.children, named, out);
            }
        }
        let mut out = Vec::new();
        walk(&device.resources(), resource, &mut out);
        out
    }
}
