//! The shells of a workspace's Terminal sessions that run on this device.
//!
//! Terminal is a system service beside the workspace, not a window: a workspace's shell lives
//! with the device that keeps the workspace's Linux machine. The device that keeps it answers
//! the app's record actions here, in its own dispatch:
//!
//! - `open-terminal` starts the session's shell on a terminal and hands its stream to the device
//!   that asked, with the id a later open names to come back to it.
//! - What is typed there is recorded on the session through the record's own `record_command`
//!   as each command line ends.
//!
//! A command line an agent or a key runs is the Terminal app's own `run`, which waits on the
//! session's shell and answers what the command did.
//!
//! A fresh window shows its tab's default session record, which no device wrote yet: the window's
//! own app process opens or founds it at that id before it asks for its shell. The record actions
//! here change it through the app process that holds it, as any caller's action does.
//!
//! The provider decides no grant itself: the device action service, or the embedder's own
//! dispatch, admits each call by the workspace's ordinary grants before it arrives here.

use std::sync::{Arc, Mutex};

use automerge::ReadDoc as _;
use serde_json::{Map, Value, json};
use tilo_action_calls::InvocationLog;
use tilo_action_services::environment_commands::Person;
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, CataloguePage, CatalogueQuery, CatalogueRow,
    InvocationReceipt, InvocationState, InvokeArgument, InvokeRequest, Pending, pending, record_in,
    record_path,
};
use tilo_actions::{
    ActionAddress, ActionContract, ActionDescriptor, ActionOutput, ActionParam, ExecutionLocus,
    ExecutionMode, InputSpec, InvocationId, InvocationUpdate, OperationKind, ParamType, ResultSpec,
};
use tilo_agent_session::shell::{Opened, Opening, Recorder, ShellRan, WorkspaceShell, person_of};
use tilo_lock::MutexRecover as _;

use super::Workspaces;
use super::applications::RecordAction;

/// The app whose records these are: Terminal's session records, and the document its machine
/// reads.
pub const TERMINAL_APP: &str = tilo_app_id::apps::TERMINAL;

/// The provider id this device registers the Terminal shells under: a session's call names the
/// app, and the session by its path (`tl.so.tilo.terminal.Session/<record id>`).
pub const PROVIDER: &str = tilo_app_id::apps::TERMINAL;

/// A session record's action that opens its shell on a terminal for the caller's device.
const OPEN: &str = "open-terminal";
/// The resource a session's own actions are on: the Terminal package's session record type.
const SESSION_RESOURCE: &str = "tl.so.tilo.terminal.Session";
/// The workspace's own Terminal session: the Terminal's root `session`, the one record its
/// windows show and every device of the workspace meets on. A root's record is `root-<type id>`,
/// and the Terminal package's ids lock gives `Session` the id `vgkud5dv`, which never changes.
const WORKSPACE_SESSION: &str = "root-vgkud5dv";
/// The key a Terminal session's record keeps where its shell runs under: the `target` field's id
/// in the Terminal package's ids lock, which never changes once given.
const SESSION_TARGET: &str = "fzio5css";
/// The resource of the document the workspace's machine reads: the vault items its programs get.
const SECRETS_RESOURCE: &str = "tl.so.tilo.terminal.MachineSecrets";
/// The document's action that names a vault item a program in the machine gets.
const ADD_SECRET: &str = "add_secret";
/// The document's action that takes an item back.
const REMOVE_SECRET: &str = "remove_secret";
/// The session record's action that records a command that ended.
const RECORD_COMMAND: &str = "record_command";
/// The verbs of a session record's shell: what this device answers, and how it describes them to
/// a caller reading the record.
const SESSION_VERBS: [&str; 1] = [OPEN];
/// What an agent is refused when the session it asks runs in the device's own shell: a shell of
/// its person's computer is theirs alone, as the app refuses it too.
const HOST_SHELL_REFUSED: &str = "an agent never runs commands in the device's own shell";
/// The window a terminal opens at when the caller names none.
const DEFAULT_SIZE: (u16, u16) = (80, 24);
/// The widest and tallest window a terminal opens at.
const MAX_SIDE: u16 = 1000;
/// How long founding a fresh tab's session record is followed before the open refuses, so a
/// write that waits is answered with why rather than leaving the caller's window to time out.
const FOUNDING_WITHIN: std::time::Duration = std::time::Duration::from_secs(10);
/// What a command's record keeps of its output at most: its end, as much as Terminal keeps of a
/// command typed at its prompt.
pub const RECORDED_OUTPUT: usize = 4 * 1024 * 1024;
/// The most of a command's output its record call carries itself: more is kept on the device's
/// content shelf first and the call names it, as one call travels to the app within the bytes
/// an event may hold.
const CALLED_OUTPUT: usize = 256 * 1024;

/// The device's content shelf, once it keeps one: where an output too long for its record call
/// is kept for the Terminal app to read.
pub type OutputShelf = Arc<dyn Fn() -> Option<Arc<dyn crate::content::ContentShelf>> + Send + Sync>;

/// The host-side Terminal: a workspace's shells, and the records of their sessions.
#[derive(Clone)]
pub struct TerminalService {
    copies: Workspaces,
    shells: Arc<dyn WorkspaceShell>,
    runtime: tokio::runtime::Handle,
    log: Arc<Mutex<InvocationLog<InvocationState>>>,
    /// Where a long output is kept before its record call names it.
    shelf: Option<OutputShelf>,
}

impl TerminalService {
    /// The shells of `copies`' workspaces, run on this device by `shells`, answering on
    /// `runtime`.
    #[must_use]
    pub fn new(
        copies: Workspaces,
        shells: Arc<dyn WorkspaceShell>,
        runtime: tokio::runtime::Handle,
    ) -> Self {
        Self {
            copies,
            shells,
            runtime,
            log: Arc::new(Mutex::new(InvocationLog::default())),
            shelf: None,
        }
    }

    /// These shells, keeping an output too long for its record call on the shelf `kept_on`
    /// answers.
    #[must_use]
    pub fn keeping_output_on(mut self, kept_on: OutputShelf) -> Self {
        self.shelf = Some(kept_on);
        self
    }

    /// `output`, a command's in `workspace`, kept on the device's shelf where the Terminal app
    /// reads it: the file its record call names in its place.
    fn kept_output(&self, workspace: &str, output: &str) -> Result<Value, String> {
        let content = self
            .shelf
            .as_ref()
            .and_then(|kept_on| kept_on())
            .ok_or("this device keeps no content")?;
        let hash = tilo_content::hash_bytes(output.as_bytes());
        let scope = crate::content::ContentScope {
            workspace: workspace.to_owned(),
            app: TERMINAL_APP.to_owned(),
        };
        content.keep(&scope, &hash, output.as_bytes())?;
        Ok(json!({"file": {
            "hash": hash,
            "name": "output.txt",
            "media": "text/plain",
            "size": output.len(),
        }}))
    }

    /// The workspace and record a `request` of this provider names.
    fn resolved(
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Result<(String, String), ActionCallError> {
        let resource = &request.target.address.resource;
        let record = (request.target.provider == TERMINAL_APP)
            .then(|| {
                record_in(resource, SESSION_RESOURCE)
                    .or_else(|| record_in(resource, SECRETS_RESOURCE))
            })
            .flatten()
            .ok_or(ActionCallError::UnknownAction)?;
        let workspace = caller.workspace().map(str::to_owned).ok_or_else(|| {
            ActionCallError::InvalidRequest {
                reason: "a Terminal session's shell runs in one workspace".into(),
            }
        })?;
        Ok((workspace, record.to_owned()))
    }

    /// Whether the session record `record` says it runs in the device's own shell: an agent may
    /// not run a command there, and is refused rather than quietly given the workspace's shell.
    async fn runs_on_host(&self, workspace: &str, record: &str) -> bool {
        let Ok(Some(bytes)) = self
            .copies
            .resource_document(workspace, TERMINAL_APP, record)
            .await
        else {
            return false;
        };
        let Ok(document) = automerge::Automerge::load(&bytes) else {
            return false;
        };
        let Ok(Some((value, at))) = document.get(&automerge::ROOT, SESSION_TARGET) else {
            return false;
        };
        match value {
            automerge::Value::Scalar(scalar) => match scalar.as_ref() {
                automerge::ScalarValue::Str(target) => names_the_host_shell(target),
                _ => false,
            },
            automerge::Value::Object(automerge::ObjType::Text) => document
                .text(&at)
                .is_ok_and(|target| names_the_host_shell(&target)),
            automerge::Value::Object(_) => false,
        }
    }

    /// Start a session's shell on a terminal for `caller`'s device, then hand the stream over.
    /// The answer names the stream and the session to come back to.
    async fn opening(
        self: &Arc<Self>,
        caller: &Caller,
        workspace: &str,
        record: &str,
        mut opening: Opening,
    ) -> Result<ActionOutput, ActionCallError> {
        self.machine(workspace).await?;
        if caller.acting().is_agent() && self.runs_on_host(workspace, record).await {
            return Err(ActionCallError::Refused {
                reason: HOST_SHELL_REFUSED.into(),
            });
        }
        opening.workspace = workspace.to_owned();
        // The shell this opens is the session's own, whichever caller asked for it: the record
        // names the session, and what is typed on the terminal is recorded there.
        opening.session = record.to_owned();
        opening.person = self.person(workspace, caller).await;
        self.shells
            .started(&opening.workspace, &opening.session, caller);
        let shells = Arc::clone(&self.shells);
        let recorder: Recorder = {
            let service = Arc::clone(self);
            let caller = caller.clone();
            let workspace = workspace.to_owned();
            let record = record.to_owned();
            Arc::new(move |ran: ShellRan| {
                service.record(&workspace, &record, &caller, &ran);
            })
        };
        // The host opens the shell synchronously, reading the workspace as it starts it: it runs
        // off this reactor, which is the one that answers what those reads wait on (a write just
        // before them among it), so the open never waits on the thread that has to answer it.
        let opened = {
            let caller = caller.clone();
            self.runtime
                .spawn_blocking(move || shells.open(&opening, &caller, recorder))
                .await
                .map_err(|error| ActionCallError::Unavailable {
                    reason: format!("the terminal's shell stopped before it opened: {error}"),
                })?
        };
        let Opened { stream, session } =
            opened.map_err(|reason| ActionCallError::Refused { reason })?;
        // A fresh tab shows its window's default session record, which no device wrote yet: the
        // host founds it at that id with the genesis every device derives for it, so what the
        // device writes there later merges with this. A record the workspace holds already is
        // left as it is. The shell is started first: it is opened on the workspace's reads, and
        // they must not wait behind the founding. The founding is a record write, so it is
        // carried on the service's writes thread, not on the reactor answering this open: the
        // write waits on the key service and the link the caller asked over, and that reactor is
        // what answers them.
        if collab_types::document::DocumentId::is_window_record(record)
            && !collab_types::document::DocumentId::is_window_view(record)
        {
            let copies = self.copies.clone();
            let (founding_workspace, founding_record) = (workspace.to_owned(), record.to_owned());
            // Boxed: a record's write is a large future, and the answer carries only the shell.
            let founding: std::pin::Pin<
                Box<dyn std::future::Future<Output = Result<(), String>> + Send>,
            > = Box::pin(async move {
                copies
                    .author_record(
                        &founding_workspace,
                        (TERMINAL_APP, SESSION_RESOURCE, founding_record.as_str()),
                        |_| Ok(()),
                    )
                    .await
            });
            tokio::time::timeout(FOUNDING_WITHIN, self.copies.carry_write(founding))
                .await
                .map_err(|_| ActionCallError::Unavailable {
                    reason: format!(
                        "the fresh tab's session record was not founded within {}s",
                        FOUNDING_WITHIN.as_secs()
                    ),
                })?
                .map_err(|reason| ActionCallError::Unavailable { reason })?;
        }
        Ok(ActionOutput {
            value: Some(json!({ "stream": stream, "session": session })),
            resources: Vec::new(),
        })
    }

    /// Whether this computer is `workspace`'s machine ([`Workspaces::runs_programs_here`]).
    async fn machine(&self, workspace: &str) -> Result<(), ActionCallError> {
        self.copies
            .runs_programs_here(workspace)
            .await
            .map_err(|reason| ActionCallError::Refused { reason })
    }

    /// Run the app's `action` on the workspace's machine secrets document through the app's own
    /// process, started with no window and opening or founding the record there.
    async fn declared(
        &self,
        caller: &Caller,
        workspace: &str,
        record: &str,
        action: &str,
        arguments: Map<String, Value>,
        confirmation: Option<tilo_actions::remote::Confirmation>,
    ) -> Result<ActionOutput, ActionCallError> {
        let asked = RecordAction {
            app: TERMINAL_APP,
            record,
            action,
            arguments,
        };
        self.copies
            .apply_app_action(workspace, caller, asked, confirmation)
            .await
    }

    /// Record `ran`, a command line the session ran, on its session record through the app's
    /// `record_command` as the command's invoker. Answers the command's id.
    ///
    /// The record keeps the end of the output, at most [`RECORDED_OUTPUT`], as content where it
    /// is too long to live in the record itself.
    fn record(&self, workspace: &str, record: &str, caller: &Caller, ran: &ShellRan) -> String {
        let id = uuid::Uuid::new_v4().simple().to_string();
        let mut finished = Map::new();
        finished.insert("command".into(), json!(ran.command));
        finished.insert("cwd".into(), json!(ran.cwd));
        finished.insert("started_ms".into(), json!(ran.started_ms));
        finished.insert("ended_ms".into(), json!(ran.ended_ms));
        finished.insert("exit".into(), json!(ran.exit));
        finished.insert("tool".into(), json!(""));
        finished.insert("undoable".into(), json!(false));
        finished.insert("items".into(), json!([]));
        finished.insert("id".into(), json!(id));
        // The end of what it printed, as the app keeps a command typed at its prompt: its
        // record holds it as content, kept where the record's readers fetch it.
        let (output, mut cut) = tail(&ran.output, RECORDED_OUTPUT);
        if output.len() <= CALLED_OUTPUT {
            finished.insert("output".into(), json!(output));
        } else {
            match self.kept_output(workspace, &output) {
                Ok(file) => {
                    finished.insert("output_file".into(), file);
                }
                // Kept nowhere, the record keeps the end its call carries.
                Err(error) => {
                    tracing::error!(%workspace, %error, "a command's long output was not kept");
                    let (end, _) = tail(output.as_bytes(), CALLED_OUTPUT);
                    finished.insert("output".into(), json!(end));
                    cut = true;
                }
            }
        }
        finished.insert("truncated".into(), json!(cut || ran.truncated));
        let copies = self.copies.clone();
        let (workspace, record) = (workspace.to_owned(), record.to_owned());
        let caller = caller.clone();
        self.runtime.spawn(async move {
            let asked = RecordAction {
                app: TERMINAL_APP,
                record: &record,
                action: RECORD_COMMAND,
                arguments: finished,
            };
            if let Err(error) = copies
                .apply_app_action(&workspace, &caller, asked, None)
                .await
            {
                tracing::error!(%workspace, %record, %error, "a Terminal command was not recorded");
            }
        });
        id
    }

    /// Who `caller` is in `workspace`, as the workspace names them: the name and address its
    /// programs record as the author of what they make.
    async fn person(&self, workspace: &str, caller: &Caller) -> Option<Person> {
        let summary = self.copies.summary(workspace).await.ok()?;
        let names: Vec<(tilo_actions::MemberId, String)> = summary
            .members
            .into_iter()
            .map(|member| (member.id.clone(), member.name))
            .collect();
        person_of(caller, &names, &format!("{}.tilo", summary.name))
    }
}

/// Whether `target`, a session's recorded target, names the device's own shell: the engine
/// encodes it as `{"kind":"host"}`, a tilolang app writes `host` plainly, and an older encoding
/// wrote `"Host"`.
fn names_the_host_shell(target: &str) -> bool {
    let target = target.trim();
    target.eq_ignore_ascii_case("host")
        || serde_json::from_str::<Value>(target).is_ok_and(|target| match target {
            Value::String(name) => name.eq_ignore_ascii_case("host"),
            Value::Object(mut fields) => {
                let kind_is_host = fields
                    .remove("kind")
                    .as_ref()
                    .and_then(Value::as_str)
                    .is_some_and(|kind| kind.eq_ignore_ascii_case("host"));
                kind_is_host || fields.remove("Host").is_some()
            }
            _ => false,
        })
}

/// The action `action` of a session record, as this device declares it: the workspace's own
/// shell, an effect on the workspace's records rather than an app's action that may reach the
/// device's host shell. The app's own `run` stays what its surface declares, so invoking it on
/// the app still asks its person first; a session's shell on the device that keeps the
/// workspace's machine is the workspace's own work, as Files' verbs on its folder are.
/// The action `action` of the session `record` names, at the session's path.
fn session_descriptor(record: &str, action: &str) -> Option<ActionDescriptor> {
    let (label, description, params, execution) = match action {
        OPEN => (
            "Open on a terminal",
            "Open the workspace's shell on a terminal for this device",
            vec![
                ActionParam::optional("cols", ParamType::Integer, "The window's width, in columns"),
                ActionParam::optional("rows", ParamType::Integer, "The window's height, in rows"),
                ActionParam::optional(
                    "attach",
                    ParamType::Text,
                    "The session to come back to, by the id an open answered",
                ),
            ],
            ExecutionMode::Immediate,
        ),
        _ => return None,
    };
    Some(ActionDescriptor {
        did: None,
        state: tilo_actions::ActionState::default(),
        semantic_identity: None,
        address: ActionAddress::new(record_path(SESSION_RESOURCE, record), action),
        resource_kind: SESSION_RESOURCE.into(),
        resource_label: "Terminal".into(),
        action_label: crate::i18n::action_words(TERMINAL_APP, action, label),
        keywords: Vec::new(),
        icon: None,
        description: Some(description.into()),
        locus: ExecutionLocus::default(),
        kind: OperationKind::Effect,
        contract: ActionContract {
            // A terminal a program types into reaches beyond the workspace's records, as the
            // Terminal package declared its open: the person is asked first.
            kind: if action == OPEN {
                tilo_actions::ActionKind::Outside
            } else {
                ActionContract::default().kind
            },
            execution,
            result: ResultSpec::Json {
                schema: json!({"type": ["object", "array", "null"]}),
            },
            ..ActionContract::default()
        },
        input: InputSpec::None,
        params,
        view: None,
    })
}

/// The terminal `arguments` ask for, opened for `device`: its window (80 by 24 unless named),
/// and the session to come back to.
fn opening_of(arguments: &Map<String, Value>, device: [u8; 32]) -> Result<Opening, String> {
    let side = |name: &str, default: u16| match arguments.get(name) {
        None | Some(Value::Null) => Ok(default),
        Some(value) => value
            .as_u64()
            .and_then(|side| u16::try_from(side).ok())
            .filter(|side| (1..=MAX_SIDE).contains(side))
            .ok_or_else(|| format!("{name} is a whole number from 1 to {MAX_SIDE}")),
    };
    let text = |name: &str, fits: fn(&str) -> bool, what: &str| match arguments.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_str()
            .filter(|text| fits(text))
            .map(|text| Some(text.to_owned()))
            .ok_or_else(|| format!("{name} is {what}")),
    };
    Ok(Opening {
        workspace: String::new(),
        session: String::new(),
        device,
        cols: side("cols", DEFAULT_SIZE.0)?,
        rows: side("rows", DEFAULT_SIZE.1)?,
        person: None,
        attach: text(
            "attach",
            |id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()),
            "a session's id, 32 hex characters",
        )?,
    })
}

/// The last `max` bytes of `output` as text, and whether any were left out.
fn tail(output: &[u8], max: usize) -> (String, bool) {
    let start = output.len().saturating_sub(max);
    let text = String::from_utf8_lossy(output.get(start..).unwrap_or_default());
    let text = if start > 0 {
        // Start at a whole line.
        text.split_once('\n')
            .map_or_else(|| text.as_ref(), |(_, rest)| rest)
            .to_owned()
    } else {
        text.into_owned()
    };
    (text, start > 0)
}

impl ActionProvider for TerminalService {
    fn serves(&self, provider: &str) -> bool {
        provider == PROVIDER
    }

    fn query(
        &self,
        _caller: &Caller,
        query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        // A session record's actions are its app's, and the catalogue lists them where the app
        // runs. A call naming the session's path reaches this device's shells, and a query naming
        // it ([`CatalogueQuery::target`]) reads what its shell answers here; one naming none reads
        // the workspace's own session's.
        let record = (query.provider.as_deref() == Some(PROVIDER)).then(|| {
            query
                .target
                .as_ref()
                .map_or(Some(WORKSPACE_SESSION), |target| {
                    record_in(&target.resource, SESSION_RESOURCE)
                })
        });
        let Some(record) = record.flatten() else {
            return Pending::ready(Ok(CataloguePage {
                exhausted: true,
                ..CataloguePage::default()
            }));
        };
        let rows: Vec<CatalogueRow> = SESSION_VERBS
            .iter()
            .filter_map(|action| session_descriptor(record, action))
            .map(|action| CatalogueRow::for_action(PROVIDER.to_owned(), TERMINAL_APP, action))
            .collect();
        Pending::ready(Ok(CataloguePage::from_rows(
            rows.len().to_string(),
            rows,
            &query,
        )))
    }

    fn invocation(
        &self,
        address: &ActionAddress,
        _argument: Option<&str>,
    ) -> Option<ActionDescriptor> {
        let record = record_in(&address.resource, SESSION_RESOURCE)?;
        session_descriptor(record, &address.action)
    }

    fn invoke(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        if let Err(refused) = tilo_actions::appearance::refuse_here(&request) {
            return Pending::ready(Err(refused));
        }
        let (workspace, record) = match Self::resolved(caller, &request) {
            Ok(resolved) => resolved,
            Err(refused) => return Pending::ready(Err(refused)),
        };
        let service = Arc::new(self.clone());
        let invocation = request.invocation;
        let update = |output: ActionOutput, invocation: InvocationId| InvocationUpdate::Succeeded {
            invocation,
            output,
        };
        match request.target.address.action.as_str() {
            OPEN => {
                let Some(device) = caller.device_public_key().copied() else {
                    return Pending::ready(Err(ActionCallError::InvalidRequest {
                        reason: "a terminal opens for a device, and this caller has none".into(),
                    }));
                };
                let arguments = match &request.argument {
                    InvokeArgument::Json(arguments) => arguments.clone(),
                    _ => Map::new(),
                };
                let opening = match opening_of(&arguments, device) {
                    Ok(opening) => opening,
                    Err(reason) => {
                        return Pending::ready(Err(ActionCallError::InvalidRequest { reason }));
                    }
                };
                let caller = caller.clone();
                let (completer, answer) = pending();
                self.runtime.spawn(async move {
                    let answered =
                        match service.opening(&caller, &workspace, &record, opening).await {
                            Ok(output) => {
                                let state =
                                    InvocationState::new(invocation, update(output, invocation));
                                service
                                    .log
                                    .lock_recover()
                                    .complete(&invocation, state.clone());
                                Ok(state.receipt())
                            }
                            Err(refusal) => Err(refusal),
                        };
                    completer.complete(answered);
                });
                answer
            }
            // What the workspace's machine reads: the items its programs get, changed by the
            // app's own actions on the record, which its process opens or founds.
            ADD_SECRET | REMOVE_SECRET
                if record_in(&request.target.address.resource, SECRETS_RESOURCE).is_some() =>
            {
                let arguments = match &request.argument {
                    InvokeArgument::Json(arguments) => arguments.clone(),
                    _ => Map::new(),
                };
                let action = request.target.address.action.clone();
                // The person's approve of the call this one answers, where it is a resend:
                // the app's own call carries it, so the step it takes keeps their yes.
                let confirmation = request.confirmation.clone();
                let caller = caller.clone();
                let (completer, answer) = pending();
                self.runtime.spawn(async move {
                    let answered = match service
                        .declared(
                            &caller,
                            &workspace,
                            &record,
                            &action,
                            arguments,
                            confirmation,
                        )
                        .await
                    {
                        Ok(output) => {
                            let state =
                                InvocationState::new(invocation, update(output, invocation));
                            service
                                .log
                                .lock_recover()
                                .complete(&invocation, state.clone());
                            Ok(state.receipt())
                        }
                        Err(refusal) => Err(refusal),
                    };
                    completer.complete(answered);
                });
                answer
            }
            _ => Pending::ready(Err(ActionCallError::UnknownAction)),
        }
    }

    fn observe(&self, caller: &Caller, id: &InvocationId) -> Option<InvocationState> {
        self.log.lock_recover().get(caller, id).cloned()
    }

    fn cancel(&self, caller: &Caller, id: &InvocationId) -> Pending<Result<(), ActionCallError>> {
        // An open answers at once: nothing of it is left to stop.
        Pending::ready(Err(match self.log.lock_recover().get(caller, id) {
            Some(_) => ActionCallError::NotCancellable {
                reason: "a terminal's open has nothing left to stop".into(),
            },
            None => ActionCallError::UnknownInvocation,
        }))
    }
}

impl Workspaces {
    /// Whether this computer runs `workspace`'s programs: the workspace is the person's own, its
    /// only people the person this device acts for. A workspace other people are members of
    /// runs its programs in a VM on a host, never unconfined on someone's computer.
    ///
    /// # Errors
    ///
    /// Why not, in words for the person who asked.
    pub async fn runs_programs_here(&self, workspace: &str) -> Result<(), String> {
        let state = self
            .workspace(workspace)
            .await
            .map_err(|error| format!("the workspace's people could not be read: {error}"))?;
        // Whoever its governance has, this device's person among them; not the summary a
        // listing shows, which leaves this host's own person out.
        if state.lock().await.summary().people() > 1 {
            return Err("this computer runs only its own person's workspace's programs".into());
        }
        Ok(())
    }
}
