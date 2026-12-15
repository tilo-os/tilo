//! The seat this session holds for its device, served to the device's daemon over the shell link
//! (`tilo_app_host::seat`): the screen and its windows' notes, the sound apps play,
//! the calls they capture, the person's settings and the displays Settings changes, the board of
//! live activities, what the session's services publish, the roles that follow records, and the
//! asks about a workspace's nodes.
//!
//! The daemon admits every app and forwards each call of these services here with the facts it
//! admitted the app on; no app reaches this provider itself. Each call is answered by the same
//! service code the session ran when it admitted apps itself.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use tilo_actions::outcome::{ActionFailure, ActionOutput};
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, CataloguePage, CatalogueQuery, InvocationReceipt,
    InvocationState, InvokeArgument, InvokeRequest, Pending, ReceiptStatus,
};
use tilo_app_host::collab_app_broker::{AudioOutputServices, CallMediaServices};
use tilo_app_host::seat::{self, MediaContext, SeatReading, SeatView, calls};
use tilo_app_host::services::{
    BrowserServiceSessionServices, DisplayControlContext, DisplayControlServices,
    PublishedResources,
};

/// How long a wait for a change is held here before it is answered as it stands: the daemon asks
/// again, so a wait whose app went away ends too.
const HELD: Duration = Duration::from_secs(25);

/// What the session holds for its seat, each piece the service it ran for its apps.
pub(crate) struct SeatParts {
    /// The device's output, which apps' sound plays on.
    pub audio_output: Option<Arc<dyn AudioOutputServices>>,
    /// The calls this session's apps join.
    pub call_media: Option<Arc<dyn CallMediaServices>>,
    /// What each window shows, as its app reports it.
    pub continuations: Arc<dyn tilo_broker_core::steps::ContinuationServices>,
    /// What notes the workspaces' records changing, for the roles that follow them.
    pub records: Option<Arc<crate::resource_index::RecordChanges>>,
    /// What the session's services publish (the sound, the network, the displays), as apps read
    /// and change it.
    pub published: Arc<dyn PublishedResources>,
    /// The asks about a workspace's nodes, as the person here answers them.
    pub workspace_nodes: Option<Arc<dyn tilo_broker_core::services::WorkspaceNodeActions>>,
    /// The person's settings, in their own home.
    pub settings: Option<Arc<dyn settings_store::SettingsSource>>,
    /// The displays Settings changes.
    pub display_control: Option<Arc<dyn DisplayControlServices>>,
    /// The board every app's live activity shows on.
    pub live_activities: Arc<runtime_collab::LiveActivities>,
    /// The launches the session's loop makes: where an app's window opens.
    pub launches: Option<Arc<crate::launches::Launches>>,
    /// The device's keyboard shortcuts, read from the keymap this session runs:
    /// `crate::keyboard_shortcuts::servable()`.
    pub keyboard_shortcuts: Arc<dyn tilo_broker_core::services::KeyboardShortcutServices>,
    /// The person's account credentials, in the vault this session opens:
    /// `crate::service_sessions::ServiceSessions::new(engine, item_lending, service)`, `None`
    /// for a session with no engine (no workspace of its own).
    pub service_sessions: Option<Arc<dyn BrowserServiceSessionServices>>,
    /// Files' clipboard, whose copies reach the compositor's loop: the same
    /// `crate::file_clipboard::NativeFileClipboard` the loop takes the published copies from.
    pub file_clipboard: Option<Arc<crate::file_clipboard::NativeFileClipboard>>,
    /// The workspaces' agents as the records this session reads name them, and the agent
    /// sessions it serves: whom the daemon's broker admits as an agent, and whether a turn's
    /// session goes.
    pub agents: Option<SeatAgents>,
    /// What the session's loop answers a connection: a level of the services' records, which
    /// their listing reads.
    pub services: Option<Arc<crate::session_services::SessionServices>>,
    /// The person's home folder, which the device's search asks this session for: only the
    /// person's session reads it.
    pub home: Option<tilo_desktop_search::home_files::HomeFiles>,
}

/// What [`SeatParts::agents`] holds.
pub(crate) struct SeatAgents {
    pub roster: Arc<crate::agents::Roster>,
    pub sessions: Arc<crate::agent_sessions::AgentSessions>,
    /// Wakes the session's loop when a session moves, so the doing line it shows is redrawn.
    pub wake: tilo_service::Wake,
}

impl SeatAgents {
    fn table(&self) -> seat::AgentTable {
        seat::AgentTable::of(self.roster.seat_agents(), self.sessions.seat_sessions())
    }

    /// The table once its revision differs from `after`, or as it stands after [`HELD`].
    async fn read(&self, after: u64) -> seat::AgentTable {
        let waited = tokio::time::timeout(HELD, async {
            loop {
                let (listed, going) = (self.roster.moved(), self.sessions.moved());
                tokio::pin!(listed, going);
                listed.as_mut().enable();
                going.as_mut().enable();
                let table = self.table();
                if table.revision != after {
                    return table;
                }
                tokio::select! {
                    () = listed => {}
                    () = going => {}
                }
            }
        })
        .await;
        waited.unwrap_or_else(|_| self.table())
    }
}

/// Serve the seat on the device's daemon over `shell`, its shell link, for as long as the link
/// lasts.
pub(crate) fn serve_on(shell: runtime_collab::ShellClient, parts: SeatParts) {
    let runtime = match tilo_rt::try_app() {
        Ok(runtime) => runtime,
        Err(error) => {
            tracing::warn!(%error, "the device's daemon reaches none of this session's seat");
            return;
        }
    };
    let provider = Arc::new(SeatProvider {
        parts: Arc::new(parts),
        runtime: runtime.handle().clone(),
        shell: shell.clone(),
    });
    runtime.spawn(async move {
        if let Err(error) = shell
            .provide(seat::PROVIDER, &CataloguePage::default(), provider)
            .await
        {
            tracing::warn!(%error, "the device's daemon reaches none of this session's seat");
        }
    });
}

/// The seat's one provider, as the daemon's forwarders call it.
struct SeatProvider {
    parts: Arc<SeatParts>,
    runtime: tokio::runtime::Handle,
    /// The shell link, whose descriptors the daemon hands over: each file one is taken by the
    /// call that names it, on the link that stands when the call comes.
    shell: runtime_collab::ShellClient,
}

type Answer = Pin<Box<dyn Future<Output = Result<Value, String>> + Send>>;

/// `value` read as a `T`, or why not.
fn read<T: serde::de::DeserializeOwned>(value: &Value) -> Result<T, String> {
    serde_json::from_value(value.clone()).map_err(|error| format!("unreadable call: {error}"))
}

/// The field `name` of `arguments`, read as a `T`.
fn field<T: serde::de::DeserializeOwned>(arguments: &Value, name: &str) -> Result<T, String> {
    read(&arguments[name]).map_err(|error| format!("{name}: {error}"))
}

/// `value` as an answer.
fn answered<T: serde::Serialize>(value: T) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|error| error.to_string())
}

/// `work` run where it may block, answered.
fn blocking<T: serde::Serialize + Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Answer {
    Box::pin(async move {
        tokio::task::spawn_blocking(work)
            .await
            .map_err(|error| error.to_string())?
            .and_then(answered)
    })
}

/// A settings view of `app`, with a revision that changes exactly when the view does.
fn settings_view(
    source: &dyn settings_store::SettingsSource,
    app: &str,
    grants: &[String],
) -> SeatView {
    use std::hash::{Hash as _, Hasher as _};
    let document = Value::Object(runtime_collab::settings::host::view(source, app, grants));
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    document.to_string().hash(&mut hasher);
    SeatView {
        revision: hasher.finish().max(1),
        document,
    }
}

/// The device's keyboard shortcuts as `shortcuts` answers them from the keymap this session runs,
/// with a revision that changes exactly when the table does.
fn shortcuts_now(
    shortcuts: &dyn tilo_broker_core::services::KeyboardShortcutServices,
) -> seat::ShortcutTable {
    use std::hash::{Hash as _, Hasher as _};
    let keymap = settings_store::hardware::ShortcutConfig::load();
    let rows = shortcuts.catalogue_rows("", &keymap);
    let answers = rows
        .iter()
        .filter_map(|row| row.action.as_ref())
        .map(|action| seat::ShortcutAnswer {
            address: action.address.clone(),
            answer: shortcuts
                .apply(&keymap, &action.address, None)
                .map_err(|failure| *failure),
        })
        .collect::<Vec<_>>();
    let mut table = seat::ShortcutTable {
        revision: 0,
        app_id: shortcuts.app_id().to_owned(),
        rows,
        answers,
    };
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    serde_json::to_string(&table)
        .unwrap_or_default()
        .hash(&mut hasher);
    table.revision = hasher.finish().max(1);
    table
}

/// The shortcut table once its revision differs from `after`, or as it stands after [`HELD`]: the
/// keymap is the person's settings, so a change of them is when it is read again, and a while
/// otherwise (the language its names are in).
async fn shortcut_table(
    shortcuts: Arc<dyn tilo_broker_core::services::KeyboardShortcutServices>,
    settings: Option<Arc<dyn settings_store::SettingsSource>>,
    after: u64,
) -> Result<seat::ShortcutTable, String> {
    const AGAIN: Duration = Duration::from_secs(5);
    let changed = Arc::new(tokio::sync::Notify::new());
    let wake = Arc::clone(&changed);
    let listener: Arc<settings_store::Listener> = Arc::new(move || wake.notify_waiters());
    if let Some(settings) = &settings {
        settings.changes().listen(&listener);
    }
    let read = || {
        let shortcuts = Arc::clone(&shortcuts);
        async move {
            tokio::task::spawn_blocking(move || shortcuts_now(shortcuts.as_ref()))
                .await
                .map_err(|error| error.to_string())
        }
    };
    let waited = tokio::time::timeout(HELD, async {
        loop {
            let notified = changed.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let table = read().await?;
            if table.revision != after {
                return Ok(table);
            }
            let _ = tokio::time::timeout(AGAIN, notified).await;
        }
    })
    .await;
    let table =
        match tilo_failure::ignored!("a wait that ran out reads the table as it stands", waited) {
            Ok(table) => table,
            Err(_elapsed) => read().await,
        };
    drop(listener);
    table
}

/// The step `arguments` names of an agent session: its doing line, the record it changed, and the
/// loop woken to draw them.
fn took_step(agents: &SeatAgents, arguments: &Value) -> Result<Value, String> {
    let session = field::<String>(arguments, "session")?;
    let step: tilo_broker_core::services::AgentStep = field(arguments, "step")?;
    let session = tilo_member_types::AgentSessionId::new(session);
    let _ = agents.sessions.acting(
        &session,
        crate::agent_sessions::Doing {
            action: step.action,
            step: step.step,
            app: step.app,
        },
    );
    if let Some((app, record)) = &step.changed {
        agents.sessions.changed(&session, app, record);
    }
    (agents.wake)();
    Ok(Value::Null)
}

/// Answer a follow of `resource` for `caller` at `after`, as the seat reads a published
/// resource: the reading once it moved, or as it stands after [`HELD`]. A follow the app is
/// refused stops and waits for the app lists to be read again, since a grant arrives only with an
/// install, an update or a removal: it never asks on a timer, and a grant that comes is followed
/// at once.
async fn follow(
    published: Arc<dyn PublishedResources>,
    launches: Option<Arc<crate::launches::Launches>>,
    caller: tilo_app_host::services::Caller,
    resource: String,
    after: u64,
) -> Result<Value, String> {
    let reading = |(revision, reading): (u64, Option<Vec<u8>>)| SeatReading {
        revision,
        reading: reading.and_then(|reading| {
            tilo_failure::ignored!(
                "a reading that does not read shows nothing",
                serde_json::from_slice(&reading).ok()
            )
        }),
    };
    loop {
        let (sink, mut readings) = tokio::sync::mpsc::unbounded_channel();
        let watch = match published.watch(&caller, &resource, sink) {
            Ok(watch) => watch,
            Err(reason) => {
                let Some(launches) = &launches else {
                    return Err(reason);
                };
                let granted = launches.grants();
                launches.wait_for_grants(granted).await;
                continue;
            }
        };
        let waited = tokio::time::timeout(HELD, async {
            while let Some(event) = readings.recv().await {
                if let runtime_collab::wire::Event::Reading {
                    revision,
                    reading: read,
                    ..
                } = event
                    && revision != after
                {
                    return Some((revision, read));
                }
            }
            None
        })
        .await;
        published.unwatch(watch);
        return match waited {
            Ok(Some(read)) => answered(reading(read)),
            Ok(None) => Err(format!("the session publishes `{resource}` no more")),
            Err(_) => answered(SeatReading {
                revision: after,
                reading: None,
            }),
        };
    }
}

impl SeatProvider {
    #[expect(
        clippy::too_many_lines,
        reason = "one table: each call of the seat, and the service that answers it"
    )]
    fn answer(&self, service: &str, call: &str, arguments: Value) -> Answer {
        let parts = Arc::clone(&self.parts);
        let failed = |why: String| -> Answer { Box::pin(std::future::ready(Err(why))) };
        let unserved = |what: &str| -> Answer {
            Box::pin(std::future::ready(Err(format!(
                "this session serves no {what}"
            ))))
        };
        match (service, call) {
            (calls::AUDIO_OUTPUT, calls::COMMAND) => {
                let Some(output) = parts.audio_output.clone() else {
                    return unserved("app audio");
                };
                match (
                    field::<MediaContext>(&arguments, "context"),
                    field(&arguments, "request"),
                    field(&arguments, "samples"),
                ) {
                    (Ok(context), Ok(request), Ok(samples)) => {
                        let played = output.output(context.context(), request, samples);
                        Box::pin(async move { answered(played.await?) })
                    }
                    (Err(why), _, _) | (_, Err(why), _) | (_, _, Err(why)) => failed(why),
                }
            }
            (calls::AUDIO_OUTPUT, calls::DISCONNECT) => {
                if let (Some(output), Ok(peer)) =
                    (&parts.audio_output, field::<u64>(&arguments, "peer"))
                {
                    output.disconnect(peer);
                }
                Box::pin(std::future::ready(Ok(Value::Null)))
            }
            (calls::NATIVE_MEDIA, calls::COMMAND) => {
                let Some(media) = parts.call_media.clone() else {
                    return unserved("calls");
                };
                match (
                    field::<MediaContext>(&arguments, "context"),
                    field(&arguments, "request"),
                ) {
                    (Ok(context), Ok(request)) => {
                        let answer = media.command(context.context(), request);
                        Box::pin(async move { answered(answer.await?) })
                    }
                    (Err(why), _) | (_, Err(why)) => failed(why),
                }
            }
            (calls::NATIVE_MEDIA, calls::DISCONNECT) => {
                if let (Some(media), Ok(peer)) =
                    (&parts.call_media, field::<u64>(&arguments, "peer"))
                {
                    media.disconnect(peer);
                }
                Box::pin(std::future::ready(Ok(Value::Null)))
            }
            (calls::CONTINUATIONS, call) => {
                let workspace = match field(&arguments, "workspace") {
                    Ok(workspace) => workspace,
                    Err(why) => return failed(why),
                };
                let (app, instance) = match (
                    field::<String>(&arguments, "app"),
                    field::<u64>(&arguments, "instance"),
                ) {
                    (Ok(app), Ok(instance)) => (app, instance),
                    (Err(why), _) | (_, Err(why)) => return failed(why),
                };
                let notes = &parts.continuations;
                let done = match call {
                    calls::REPORT => field(&arguments, "schema").and_then(|schema| {
                        notes.report(
                            workspace,
                            app,
                            instance,
                            schema,
                            field(&arguments, "metadata")?,
                        )
                    }),
                    calls::CLEAR => notes.clear(workspace, &app, instance),
                    other => Err(format!("windows' notes take no {other}")),
                };
                Box::pin(std::future::ready(done.map(|()| Value::Null)))
            }
            (calls::RECORDS, calls::CHANGED) => {
                let Some(records) = parts.records.clone() else {
                    return unserved("record changes");
                };
                let changed = (|| {
                    records.changed(
                        &field::<String>(&arguments, "workspace")?,
                        &field::<String>(&arguments, "app")?,
                        &field::<String>(&arguments, "record")?,
                    );
                    Ok(Value::Null)
                })();
                Box::pin(std::future::ready(changed))
            }
            (calls::PUBLISHED, call) => self.published(call, &arguments),
            (calls::HOME_FILES, calls::FIND) => self.home_files(arguments),
            (calls::WORKSPACE_NODES, calls::ASK) => {
                let Some(nodes) = parts.workspace_nodes.clone() else {
                    return unserved("workspaces' nodes");
                };
                let asked = field::<String>(&arguments, "workspace").and_then(|workspace| {
                    let node = field::<String>(&arguments, "node")?;
                    let ask = seat::workspace_node_ask(
                        arguments.get("ask").ok_or("the call names no ask")?,
                    )?;
                    nodes.ask(&workspace, &node, ask)
                });
                match asked {
                    Ok(answer) => {
                        Box::pin(async move { answer.await.ok_or("the workspace did not answer")? })
                    }
                    Err(why) => failed(why),
                }
            }
            (calls::SETTINGS, call) => {
                let Some(source) = parts.settings.clone() else {
                    return unserved("settings");
                };
                let (app, grants, providers) = match (
                    field::<String>(&arguments, "app"),
                    field::<Vec<String>>(&arguments, "grants"),
                    field::<bool>(&arguments, "providers"),
                ) {
                    (Ok(app), Ok(grants), Ok(providers)) => (app, grants, providers),
                    (Err(why), _, _) | (_, Err(why), _) | (_, _, Err(why)) => return failed(why),
                };
                match call {
                    calls::READ => Box::pin(async move {
                        let after = field::<u64>(&arguments, "after")?;
                        let changed = Arc::new(tokio::sync::Notify::new());
                        let wake = Arc::clone(&changed);
                        let listener: Arc<settings_store::Listener> =
                            Arc::new(move || wake.notify_waiters());
                        source.changes().listen(&listener);
                        let waited = tokio::time::timeout(HELD, async {
                            loop {
                                let notified = changed.notified();
                                tokio::pin!(notified);
                                notified.as_mut().enable();
                                let view = settings_view(source.as_ref(), &app, &grants);
                                if view.revision != after {
                                    return view;
                                }
                                notified.await;
                            }
                        })
                        .await;
                        let view = waited
                            .unwrap_or_else(|_| settings_view(source.as_ref(), &app, &grants));
                        drop(listener);
                        answered(view)
                    }),
                    calls::UPDATE => blocking(move || {
                        let values = serde_json::to_vec(
                            arguments.get("values").ok_or("the call names no values")?,
                        )
                        .map_err(|error| error.to_string())?;
                        let action = arguments.get("action").and_then(Value::as_str);
                        // Model Providers' writes are held to the providers' own rules.
                        let check: Option<runtime_collab::settings::host::Check> =
                            providers.then(|| {
                                Arc::new(agent_provider_config::management::check_write)
                                    as runtime_collab::settings::host::Check
                            });
                        runtime_collab::settings::host::update(
                            source.as_ref(),
                            &app,
                            (&grants, check.as_ref()),
                            (&field::<String>(&arguments, "section")?, &values, action),
                        )?;
                        Ok(settings_view(source.as_ref(), &app, &grants))
                    }),
                    other => failed(format!("settings take no {other}")),
                }
            }
            (calls::DISPLAY_CONTROL, calls::COMMAND) => {
                let Some(display) = parts.display_control.clone() else {
                    return unserved("display control");
                };
                blocking(move || {
                    let context = field::<DisplayControlContext>(&arguments, "context")?;
                    let command = field::<Vec<u8>>(&arguments, "command")?;
                    display.command(&context, &command)
                })
            }
            (calls::LIVE_ACTIVITIES, calls::SHOW) => {
                let board = Arc::clone(&parts.live_activities);
                Box::pin(std::future::ready(field::<String>(&arguments, "app").map(
                    |app| {
                        let activity = arguments.get("activity").cloned().filter(Value::is_object);
                        board.show(&app, activity);
                        Value::Null
                    },
                )))
            }
            (calls::LIVE_ACTIVITIES, calls::CONTROLS) => {
                let board = Arc::clone(&parts.live_activities);
                Box::pin(async move {
                    let app = field::<String>(&arguments, "app")?;
                    let after = field::<u64>(&arguments, "after")?;
                    match tilo_failure::ignored!(
                        "a wait for the board that ran out answers as it stands",
                        tokio::time::timeout(HELD, board.controls(&app, after)).await
                    ) {
                        Ok(taken) => answered(taken),
                        Err(_elapsed) => Ok(Value::Null),
                    }
                })
            }
            (calls::LAUNCHES, calls::LAUNCH) => {
                let Some(launches) = parts.launches.clone() else {
                    return unserved("launches");
                };
                blocking(move || {
                    let app = field::<String>(&arguments, "app")?;
                    let workspace = field::<String>(&arguments, "workspace")?;
                    let record = field::<Option<String>>(&arguments, "record")?;
                    let place = seat::launch_place(
                        arguments.get("place").ok_or("the call names no place")?,
                    )?;
                    let started = launches.launch_in(&app, &workspace, record.as_deref(), &place);
                    if let Err(error) = &started {
                        tracing::warn!(%app, %error, "an app's launch did not start");
                    }
                    started
                })
            }
            (calls::KEYBOARD_SHORTCUTS, calls::READ) => {
                let shortcuts = Arc::clone(&parts.keyboard_shortcuts);
                let settings = parts.settings.clone();
                Box::pin(async move {
                    let after = field::<u64>(&arguments, "after")?;
                    answered(shortcut_table(shortcuts, settings, after).await?)
                })
            }
            (calls::BROWSER_SERVICE_SESSIONS, call) => self.service_sessions(call, &arguments),
            (calls::FILE_CLIPBOARD, calls::COMMAND) => {
                // Every file the call names is taken now, so none outlives it.
                let selected =
                    seat::handed_files(&|number| self.shell.handed().take(number), &arguments);
                let Some(clipboard) = parts.file_clipboard.clone() else {
                    return unserved("Files clipboard");
                };
                Box::pin(async move {
                    let context = field::<seat::ClipboardFacts>(&arguments, "context")?;
                    let command = field(&arguments, "command")?;
                    answered(
                        tilo_app_host::services::FileClipboardServices::command(
                            clipboard,
                            &context.context(selected?),
                            command,
                        )
                        .await?,
                    )
                })
            }
            (calls::FILE_CLIPBOARD, calls::DISCONNECT) => {
                if let (Some(clipboard), Ok(peer)) =
                    (&parts.file_clipboard, field::<u64>(&arguments, "peer"))
                {
                    tilo_app_host::services::FileClipboardServices::disconnect(
                        clipboard.as_ref(),
                        peer,
                    );
                }
                Box::pin(std::future::ready(Ok(Value::Null)))
            }
            (calls::AGENTS, call) => {
                let Some(agents) = parts.agents.as_ref() else {
                    return unserved("agents");
                };
                match call {
                    calls::READ => Box::pin(async move {
                        let after = field::<u64>(&arguments, "after")?;
                        let agents = parts
                            .agents
                            .as_ref()
                            .ok_or("this session serves no agents")?;
                        answered(agents.read(after).await)
                    }),
                    calls::KEEP_ANSWER => {
                        let kept = field::<String>(&arguments, "session").and_then(|session| {
                            tilo_broker_core::services::AgentSessions::keep_answer(
                                agents.sessions.as_ref(),
                                &session,
                                field(&arguments, "grant")?,
                            );
                            Ok(Value::Null)
                        });
                        Box::pin(std::future::ready(kept))
                    }
                    calls::ACTING => Box::pin(std::future::ready(took_step(agents, &arguments))),
                    other => failed(format!("agents take no {other}")),
                }
            }
            (service, call) => failed(format!("the seat serves no {service}#{call}")),
        }
    }

    /// A call of the person's account credentials, for the connection the daemon's broker admitted
    /// and checked: this session decides the rest against the workspace it keeps, then opens the
    /// vault.
    fn service_sessions(&self, call: &str, arguments: &Value) -> Answer {
        let failed = |why: String| -> Answer { Box::pin(std::future::ready(Err(why))) };
        let Some(sessions) = self.parts.service_sessions.clone() else {
            return failed("this session keeps no account credentials".to_owned());
        };
        if call == calls::DISCONNECT {
            if let Ok(peer) = field::<u64>(arguments, "peer") {
                sessions.disconnect(peer);
            }
            return Box::pin(std::future::ready(Ok(Value::Null)));
        }
        let (context, command) = match (
            field::<seat::ServiceSessionFacts>(arguments, "context"),
            field::<runtime_collab::BrowserServiceSessionCommand>(arguments, "command"),
        ) {
            (Ok(facts), Ok(command)) => (facts.context(), command),
            (Err(why), _) | (_, Err(why)) => return failed(why),
        };
        match call {
            calls::COMMAND => {
                let answer = sessions.command(&context, command);
                Box::pin(async move { answered(answer.await?) })
            }
            calls::ITEM_USE => {
                let answer = sessions.item_use(&context, command);
                Box::pin(async move { answered(answer.await?) })
            }
            calls::ANSWERED_LATER => Box::pin(async move {
                // What the workspace says of the person (whether they are still in it, whether
                // they administer it) is decided here, before the vault opens.
                let (sessions, context, command) = tokio::task::spawn_blocking(move || {
                    sessions
                        .authorize_command(&context, &command)
                        .map(|()| (sessions, context, command))
                })
                .await
                .map_err(|error| error.to_string())??;
                answered(sessions.answered_later(&context, command).await?)
            }),
            other => failed(format!("account credentials take no {other}")),
        }
    }

    /// A call of what the session's services publish.
    fn published(&self, call: &str, arguments: &Value) -> Answer {
        if call == calls::LEVEL {
            return self.level(arguments);
        }
        let published = Arc::clone(&self.parts.published);
        let caller = arguments.get("caller");
        let opened_for = caller.and_then(|caller| caller.get("opened_for")).cloned();
        let caller = match (
            caller
                .and_then(|caller| caller.get("app_id"))
                .and_then(Value::as_str),
            caller
                .and_then(|caller| caller.get("workspace"))
                .and_then(Value::as_str),
            opened_for.map(serde_json::from_value::<Option<tilo_actions::remote::KeptCaller>>),
        ) {
            (Some(app_id), Some(workspace), Some(Ok(opened_for))) => {
                tilo_app_host::services::Caller {
                    app_id: app_id.to_owned(),
                    workspace: workspace.to_owned(),
                    opened_for: opened_for.map(tilo_actions::remote::KeptCaller::carried),
                }
            }
            _ => {
                return Box::pin(std::future::ready(Err(
                    "the call names no caller".to_owned()
                )));
            }
        };
        let Some(resource) = arguments["resource"].as_str().map(str::to_owned) else {
            return Box::pin(std::future::ready(Err(
                "the call names no resource".to_owned()
            )));
        };
        let reading = |(revision, reading): (u64, Option<Vec<u8>>)| SeatReading {
            revision,
            reading: reading.and_then(|reading| {
                tilo_failure::ignored!(
                    "a reading that does not read shows nothing",
                    serde_json::from_slice(&reading).ok()
                )
            }),
        };
        match call {
            calls::SNAPSHOT => {
                let snapshot = published.snapshot(&caller, &resource);
                Box::pin(async move {
                    let read = snapshot
                        .await
                        .map_err(|_| "the session dropped the reading".to_owned())??;
                    answered(reading(read))
                })
            }
            calls::READ => {
                let after = arguments["after"].as_u64().unwrap_or(0);
                let launches = self.parts.launches.clone();
                Box::pin(follow(published, launches, caller, resource, after))
            }
            calls::INVOKE => {
                let action = arguments["action"].as_str().unwrap_or_default().to_owned();
                let invoked = serde_json::to_vec(&arguments["arguments"])
                    .map(|arguments| published.invoke(&caller, &resource, &action, arguments));
                Box::pin(async move {
                    let receipt = invoked
                        .map_err(|error| error.to_string())?
                        .await
                        .map_err(|_| "the session dropped the call".to_owned())?;
                    answered(receipt)
                })
            }
            other => Box::pin(std::future::ready(Err(format!(
                "published resources take no {other}"
            )))),
        }
    }
}

impl SeatProvider {
    /// What the person's home folder holds that the call's words find, within what the asking
    /// caller's grant reaches, as the device's search asks it: read on a thread of its own, since
    /// the content index reads the disk.
    fn home_files(&self, arguments: Value) -> Answer {
        let Some(home) = self.parts.home.clone() else {
            return Box::pin(std::future::ready(Err(
                "this session keeps no home folder".to_owned()
            )));
        };
        let find: tilo_workspace_records::search::HomeFind = match serde_json::from_value(arguments)
        {
            Ok(find) => find,
            Err(error) => {
                return Box::pin(std::future::ready(Err(format!(
                    "the search of the home folder does not read: {error}"
                ))));
            }
        };
        Box::pin(async move {
            let found = tokio::task::spawn_blocking(move || home.find(&find))
                .await
                .map_err(|error| error.to_string())?;
            answered(found)
        })
    }
}

impl SeatProvider {
    /// The page the call's `query` asks of a level of the services' records under its parent,
    /// answered on the loop's pass: what the device's dispatch lists the session's services by
    /// below the records their page names.
    fn level(&self, arguments: &Value) -> Answer {
        let Some(services) = self.parts.services.clone() else {
            return Box::pin(std::future::ready(Err(
                "this session runs no services to list".to_owned(),
            )));
        };
        let query = match field::<tilo_actions::remote::CatalogueQuery>(arguments, "query") {
            Ok(query) => query,
            Err(why) => return Box::pin(std::future::ready(Err(why))),
        };
        let (done, page) = tilo_actions::remote::pending();
        services.level(query, done);
        Box::pin(async move {
            answered(
                page.await
                    .ok_or("the session ended before it listed its services' records")?,
            )
        })
    }
}

impl ActionProvider for SeatProvider {
    fn query(
        &self,
        _caller: &Caller,
        query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        Pending::ready(Ok(CataloguePage::from_rows(
            String::new(),
            Vec::new(),
            &query,
        )))
    }

    fn cancel(
        &self,
        _caller: &Caller,
        _id: &tilo_actions::InvocationId,
    ) -> Pending<Result<(), ActionCallError>> {
        Pending::ready(Err(ActionCallError::UnknownInvocation))
    }

    fn invoke(
        &self,
        _caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let invocation = request.invocation;
        let address = request.target.address;
        let arguments = match request.argument {
            InvokeArgument::Json(arguments) => Value::Object(arguments),
            _ => Value::Null,
        };
        let answer = self.answer(&address.resource, &address.action, arguments);
        let (done, receipt) = tilo_actions::remote::pending();
        self.runtime.spawn(async move {
            let status = match answer.await {
                Ok(value) => ReceiptStatus::Completed {
                    output: ActionOutput {
                        value: Some(value),
                        ..ActionOutput::default()
                    },
                },
                Err(message) => ReceiptStatus::Failed {
                    error: ActionFailure {
                        code: "seat".to_owned(),
                        message,
                        details: None,
                        retryable: false,
                    },
                },
            };
            done.complete(Ok(InvocationReceipt { invocation, status }));
        });
        receipt
    }

    fn observe(
        &self,
        _caller: &Caller,
        _id: &tilo_actions::InvocationId,
    ) -> Option<InvocationState> {
        None
    }
}

#[cfg(all(test, target_os = "linux"))]
pub(crate) mod tests {
    use super::*;
    use tilo_broker_core::services::{AgentRoster as _, AgentSessions as _, ListedAgent};

    /// A session's app wire as an app's call reaches it in production: the daemon's broker hands
    /// the call to the seat, which asks it of the session over the shell link.
    pub(crate) struct ThroughTheSeat {
        daemon: crate::daemon_fixture::TestDaemon,
        /// The session's link, open while it serves the seat, as a running session keeps it.
        _shell: runtime_collab::ShellClient,
        link: Arc<crate::app_wire::Link>,
    }

    impl ThroughTheSeat {
        /// A session running for `person` that serves its app wire on the daemon's seat.
        pub(crate) fn serving(person: &str) -> Self {
            let daemon = crate::daemon_fixture::TestDaemon::start();
            let link = crate::app_wire::Link::new(tilo_service::LoopWake::default().handle());
            link.runs_for(person);
            let shell = daemon.shell_client();
            serve_on(
                shell.clone(),
                SeatParts {
                    published: Arc::clone(&link) as Arc<dyn PublishedResources>,
                    ..serving_nothing()
                },
            );
            tilo_test_env::wait_until("the session serves the seat", || daemon.seat().served());
            Self {
                daemon,
                _shell: shell,
                link,
            }
        }

        /// `caller`'s call of `action` on `resource`, as the session's loop answers it on
        /// `services`.
        pub(crate) fn invoke(
            &self,
            services: &mut tilo_service::Services,
            caller: &tilo_app_host::services::Caller,
            resource: &str,
            action: &str,
            arguments: &[u8],
        ) -> runtime_collab::wire::Receipt {
            let mut answered = {
                let _inside = tilo_rt::app().handle().enter();
                tilo_app_host::seat::SeatPublished::new(self.daemon.seat()).invoke(
                    caller,
                    resource,
                    action,
                    arguments.to_vec(),
                )
            };
            tilo_test_env::wait_for("the session to answer the call", || {
                self.link.serve(services);
                answered.try_recv().ok()
            })
        }

        /// `record` as the daemon's reader of what the session publishes reads it for `caller`,
        /// as the session's loop answers it on `services`.
        pub(crate) fn read(
            &self,
            services: &mut tilo_service::Services,
            caller: tilo_actions::remote::Caller,
            record: tilo_actions::remote::ResourceAddress,
        ) -> Result<tilo_actions::remote::ResourceCopy, tilo_actions::remote::ActionCallError>
        {
            use tilo_actions::remote::ResourceReads as _;
            let reads = Arc::new(tilo_app_host::seat::SeatReads {
                seat: self.daemon.seat(),
                serving: None,
            });
            let (reply, mut answered) = tokio::sync::oneshot::channel();
            tilo_rt::app().handle().spawn(async move {
                let _ = reply.send(reads.read(&caller, &record).await);
            });
            tilo_test_env::wait_for("the session to answer the read", || {
                self.link.serve(services);
                answered.try_recv().ok()
            })
        }
    }

    /// The seat of a session that serves nothing.
    fn serving_nothing() -> SeatParts {
        SeatParts {
            audio_output: None,
            call_media: None,
            continuations: crate::launches::Launches::default().notes(),
            records: None,
            published: crate::app_wire::Link::new(tilo_service::LoopWake::default().handle()),
            workspace_nodes: None,
            settings: None,
            display_control: None,
            live_activities: Arc::new(runtime_collab::LiveActivities::default()),
            launches: None,
            keyboard_shortcuts: crate::keyboard_shortcuts::servable(),
            service_sessions: None,
            file_clipboard: None,
            agents: None,
            services: None,
            home: None,
        }
    }

    /// A resource a session's service publishes, read back as it stands.
    struct Lamp;

    impl tilo_service::Service for Lamp {
        fn resources(&self) -> Vec<tilo_actions::ResourceSpec> {
            vec![tilo_actions::ResourceSpec::new("lamp", "test.lamp", "Lamp")]
        }

        fn read(&self, resource: &str) -> Option<Value> {
            (resource == "lamp").then(|| serde_json::json!({ "on": true }))
        }

        fn invoke(
            &mut self,
            resource: &str,
            action: &str,
            _arguments: &serde_json::Map<String, Value>,
        ) -> Result<tilo_service::Started, tilo_actions::ApiError> {
            Err(tilo_actions::ApiError::Unknown(
                tilo_actions::ActionAddress::new(resource, action),
            ))
        }
    }

    /// A record the session publishes, read through the daemon's reader of the seat (a Settings
    /// section another of the person's devices reads), is answered by the session: the seat
    /// names the reading app and no caller the instance was opened for.
    #[test]
    fn a_record_the_daemons_reader_asks_of_the_seat_is_answered_by_the_session() {
        let seat = ThroughTheSeat::serving("ada");
        let mut services = tilo_service::Services::default();
        services.add(Box::new(Lamp));
        let read = seat.read(
            &mut services,
            tilo_actions::remote::Caller::authenticated([7; 32], [8; 32]),
            tilo_actions::remote::ResourceAddress {
                workspace: "studio".to_owned(),
                app: "test.lamp".to_owned(),
                record: "lamp".to_owned(),
            },
        );
        match read {
            Ok(tilo_actions::remote::ResourceCopy::Reading { value, .. }) => {
                assert_eq!(
                    value,
                    serde_json::json!({ "on": true }),
                    "what the lamp reads"
                );
            }
            other => panic!("the session answers the read: {other:?}"),
        }
    }

    /// A follow of a reading the app does not declare is refused until an install grants it: the
    /// follow waits on the app lists, never on a timer, and reads the moment the grant comes.
    #[tokio::test]
    async fn a_refused_follow_waits_for_the_grants_and_reads_once_they_come() {
        use tilo_actions::ResourceSpec;

        const APP: &str = "so.tilo.test.undeclared";
        const SCREEN: &str = "session:screen";

        /// The session's screen, under the kind its row declares: a personal reading.
        struct Screen;

        impl tilo_service::Service for Screen {
            fn resources(&self) -> Vec<ResourceSpec> {
                let kind = <crate::controls::Screen as tilo_resource::words::RowType>::KIND;
                vec![ResourceSpec::new(SCREEN, kind, "Screen").with_personal_reading()]
            }

            fn read(&self, resource: &str) -> Option<serde_json::Value> {
                (resource == SCREEN).then(|| serde_json::json!({ "output": "DP-1" }))
            }

            fn invoke(
                &mut self,
                _resource: &str,
                _action: &str,
                _: &serde_json::Map<String, serde_json::Value>,
            ) -> Result<tilo_service::Started, tilo_actions::ApiError> {
                Ok(tilo_service::Started::Done(
                    tilo_actions::ActionOutput::default(),
                ))
            }
        }

        // An install reads the lists again: the app's package and the kind it declares move
        // together, as they do on a device.
        let declared = std::sync::Arc::new(std::sync::Mutex::new(false));
        let lists = crate::lists::Lists::follow("test-grants", Vec::new(), {
            let declared = std::sync::Arc::clone(&declared);
            move || {
                let kind = <crate::controls::Screen as tilo_resource::words::RowType>::KIND;
                let granted = *declared
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let mut lists = crate::lists::AppLists::default();
                if granted {
                    lists.packages.insert(APP.to_owned(), 1);
                    lists
                        .resource_kinds
                        .insert(APP.to_owned(), vec![kind.to_owned()]);
                }
                lists
            }
        })
        .expect("the lists follow");
        let launches = std::sync::Arc::new(crate::launches::Launches::default());
        launches.watching(lists.clone());
        // A follow that registers its watch wakes the session's loop, which is what reads the
        // reading to it: what the test plays here, as the loop would.
        let woken = std::sync::Arc::new(tokio::sync::Notify::new());
        let wake = std::sync::Arc::clone(&woken);
        let link = crate::app_wire::Link::new(std::sync::Arc::new(move || wake.notify_one()));
        link.admitting(std::sync::Arc::clone(&launches));
        let mut services = tilo_service::Services::default();
        services.add(Box::new(Screen));
        link.read_personal(&services);

        let (sent, mut answered) = tokio::sync::oneshot::channel();
        let published: std::sync::Arc<dyn PublishedResources> = link.clone();
        let caller = tilo_app_host::services::Caller {
            app_id: APP.to_owned(),
            workspace: String::new(),
            opened_for: None,
        };
        tokio::spawn(async move {
            let read = follow(published, Some(launches), caller, SCREEN.to_owned(), 0).await;
            let _ = sent.send(read);
        });
        assert!(
            tokio::time::timeout(Duration::from_millis(200), &mut answered)
                .await
                .is_err(),
            "a refused follow waits on the grants: it answers neither a reading nor a refusal"
        );

        *declared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = true;
        lists.refresh();
        tokio::time::timeout(Duration::from_secs(5), woken.notified())
            .await
            .expect("the granted follow registers its watch");
        link.publish(&services);
        let read = tokio::time::timeout(Duration::from_secs(5), answered)
            .await
            .expect("the follow answers once the grant arrives")
            .expect("the follow's answer is sent")
            .expect("the granted follow reads the screen");
        assert_eq!(
            read["reading"],
            serde_json::json!({ "output": "DP-1" }),
            "the follow reads what the session publishes once the app declares its kind: {read}"
        );
    }

    /// The daemon admits an agent and the turn it works in on what the person's session
    /// keeps, over the shell link: the agents the workspace's record names as the session read it,
    /// and the sessions the person admitted at its agent socket. The person's "allow" for the rest
    /// of a session reaches the session, and a session that ended goes at the daemon too.
    #[test]
    fn the_daemon_admits_agents_on_what_the_session_holds_over_its_link() {
        const WORKSPACE: &str = "5c07c075-0000-4000-8000-0000000000a1";
        let daemon = crate::daemon_fixture::TestDaemon::start();
        let roster = Arc::new(crate::agents::Roster::default());
        let sessions = crate::agent_sessions::AgentSessions::new();
        // The session's link stays open while it serves the seat, as a running session keeps it.
        let shell = daemon.shell_client();
        serve_on(
            shell.clone(),
            SeatParts {
                agents: Some(SeatAgents {
                    roster: Arc::clone(&roster),
                    sessions: Arc::clone(&sessions),
                    wake: Arc::new(|| {}),
                }),
                ..serving_nothing()
            },
        );
        let agents = {
            let _inside = tilo_rt::app().handle().enter();
            tilo_app_host::seat::SeatAgents::follow(daemon.seat())
        };

        roster.list(
            WORKSPACE,
            ListedAgent {
                id: "scribe".to_owned(),
                name: "Scribe".to_owned(),
                avatar: None,
                acts_for: "ada".to_owned(),
            },
        );
        let session = sessions.joining(None);
        sessions.admit(
            &session,
            WORKSPACE,
            "scribe",
            "Claude Code",
            "claude-code",
            "Studio",
        );
        tilo_test_env::wait_for("the daemon to read the session's agents", || {
            (agents.lists(
                WORKSPACE,
                &tilo_member_types::MemberId::agent("scribe", "ada"),
            ) && agents
                .going(WORKSPACE, "scribe", session.as_str())
                .is_some())
            .then_some(())
        });
        assert!(
            agents
                .listed("5c07c075-0000-4000-8000-0000000000a2")
                .is_empty()
        );
        assert!(
            agents
                .going(WORKSPACE, "another", session.as_str())
                .is_none(),
            "a session is its own agent's only"
        );

        let node = tilo_desktop_model::Workspace::new(
            tilo_desktop_model::WorkspaceId::parse(WORKSPACE).expect("a workspace id"),
            "Studio",
        )
        .policy
        .node();
        let allowed = tilo_action_policy::Grant::new(
            "session-answer:scribe",
            tilo_action_policy::Grantee::agent("scribe", "ada".to_owned()),
            node,
            tilo_action_types::KindSet::ALL,
            tilo_action_policy::Answer::Allow,
            tilo_action_policy::Grantee::person("ada".to_owned()),
        );
        agents.keep_answer(session.as_str(), allowed.clone());
        tilo_test_env::wait_for("the person's answer to reach the session", || {
            sessions
                .going(WORKSPACE, "scribe", session.as_str())
                .filter(|going| going.answers == vec![allowed.clone()])
                .map(drop)
        });

        sessions.left(&session);
        tilo_test_env::wait_for("the ended session to go at the daemon", || {
            agents
                .going(WORKSPACE, "scribe", session.as_str())
                .is_none()
                .then_some(())
        });
        drop(shell);
    }

    /// The step the daemon tells the session of is its doing line and the record it changed, and
    /// the session's loop is woken to draw them.
    #[test]
    fn a_step_the_daemon_tells_of_moves_the_sessions_doing_line() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let sessions = crate::agent_sessions::AgentSessions::new();
        let session = sessions.joining(None);
        sessions.admit(
            &session,
            "w1",
            "agent-1",
            "Claude Code",
            "claude-code",
            "Studio",
        );
        let woken = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&woken);
        let agents = SeatAgents {
            roster: Arc::new(crate::agents::Roster::default()),
            sessions: Arc::clone(&sessions),
            wake: Arc::new(move || flag.store(true, Ordering::SeqCst)),
        };
        took_step(
            &agents,
            &serde_json::json!({
                "session": session.as_str(),
                "step": {
                    "action": "Replace text at a place",
                    "step": "write",
                    "app": "so.tilo.notes",
                    "changed": ["so.tilo.notes", "main"],
                },
            }),
        )
        .expect("the step is taken");
        assert!(woken.load(Ordering::SeqCst), "the loop is woken to draw it");
        let present = sessions
            .here()
            .into_iter()
            .find(|present| present.session == session)
            .expect("the session shows");
        assert_eq!(
            present.doing,
            Some(crate::agent_sessions::Doing {
                action: "Replace text at a place".to_owned(),
                step: Some(tilo_actions::StepKind::Write),
                app: Some("so.tilo.notes".to_owned()),
            })
        );
        assert_eq!(
            sessions.working(&session).unwrap().changed,
            [("so.tilo.notes".to_owned(), "main".to_owned())]
        );
    }

    /// A record whose change the daemon's store takes reaches the session's roles that follow
    /// records (the person's mentions, the activity), named by the document they read it as.
    #[test]
    fn a_record_the_daemon_takes_a_change_of_reaches_the_sessions_roles() {
        use collab_types::store::wire::{Command, Edit};

        use crate::references::testing::{NOTES, command, groceries, stamp};

        const KITCHEN: &str = "6d1c1f36-0000-4000-8000-0000000000b1";
        let daemon = crate::daemon_fixture::TestDaemon::writing(&[KITCHEN]);
        let changes = daemon.changes();
        let shell = daemon.shell_client();
        serve_on(
            shell.clone(),
            SeatParts {
                records: Some(crate::resource_index::RecordChanges::start(
                    &daemon.reads(),
                    &daemon.view(),
                    changes.clone(),
                )),
                ..serving_nothing()
            },
        );
        {
            let _inside = tilo_rt::app().handle().enter();
            tilo_app_host::seat::tell_record_changes(
                daemon.seat(),
                daemon.workspaces().document_writes(),
            );
        }
        tilo_test_env::wait_until("the session serves the seat", || daemon.seat().served());
        let followed = changes.reader();

        let note = groceries(&daemon, KITCHEN);
        command(
            &daemon,
            KITCHEN,
            NOTES,
            Command::Edit {
                kind: note.kind.clone(),
                id: note.record.clone(),
                edits: vec![Edit::Set {
                    field: "title".to_owned(),
                    value: serde_json::json!("Groceries and more"),
                }],
                stamp: stamp("add"),
            },
        )
        .expect("the note is retitled");
        let heard = tilo_test_env::wait_for("the session hears of the note changing", || {
            followed.try_iter().find(|changed| {
                changed.app == NOTES
                    && tilo_resource_store::content_resource(&changed.record)
                        == Some((note.kind.as_str(), note.record.as_str()))
            })
        });
        assert_eq!(heard.workspace, KITCHEN);
        assert!(!heard.replayed, "a change made now is news");
        drop(shell);
    }

    /// A service that runs every call as the person at this device, saying who it was asked as.
    struct Door(Arc<std::sync::Mutex<Vec<String>>>);

    impl tilo_service::Service for Door {
        fn resources(&self) -> Vec<tilo_actions::ResourceSpec> {
            let mut card = tilo_actions::ResourceSpec::new("test:card", "test.card", "Card");
            card.personal = true;
            vec![
                tilo_actions::ResourceSpec::new("test:door", "test", "Door").with_action(
                    tilo_actions::ActionSpec::immediate_encoded(
                        "open",
                        "Open",
                        tilo_actions::ExecutionLocus::ClientLocal,
                        tilo_actions::EncodedAction {
                            type_id: "test.open".into(),
                            payload: Vec::new(),
                        },
                    ),
                ),
                card,
            ]
        }

        fn read(&self, resource: &str) -> Option<Value> {
            matches!(resource, "test:door" | "test:card")
                .then(|| serde_json::json!({ "open": false }))
        }

        fn invoke(
            &mut self,
            _: &str,
            _: &str,
            _: &serde_json::Map<String, Value>,
        ) -> Result<tilo_service::Started, tilo_actions::ApiError> {
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push("the person at this device".to_owned());
            Ok(tilo_service::Started::Done(ActionOutput::default()))
        }
    }

    /// An instance of an app the device opened for another member (Bo, at a page this device
    /// serves) reaches none of the session's services, which act as the person whose session this
    /// is: its call reads as an action that does not exist. The person's own page and their agent
    /// keep what they reached.
    #[test]
    fn an_instance_opened_for_another_member_is_not_the_devices_person() {
        let seat = ThroughTheSeat::serving("ada");
        let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut services = tilo_service::Services::default();
        services.add(Box::new(Door(Arc::clone(&asked))));
        let opened_for = |caller: tilo_actions::remote::Caller| tilo_app_host::services::Caller {
            app_id: "so.tilo.settings".to_owned(),
            workspace: "studio".to_owned(),
            opened_for: Some(caller),
        };

        let bo = opened_for(Caller::authenticated([9; 32], [10; 32]).in_workspace("studio"));
        let answered = seat.invoke(&mut services, &bo, "test:door", "open", b"{}");
        let missing = seat.invoke(&mut services, &bo, "test:none", "open", b"{}");
        let missing = format!("{missing:?}").replace("test:none", "test:door");
        assert_eq!(
            format!("{answered:?}"),
            missing,
            "Bo's instance is refused as a resource this session does not publish"
        );
        assert!(
            asked
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .is_empty(),
            "and nothing ran with the device's person's reach"
        );

        for (theirs, why) in [
            (Caller::local_person("ada"), "the person's own page"),
            (Caller::local_agent("helper", "ada"), "the person's agent"),
        ] {
            let answered = seat.invoke(
                &mut services,
                &opened_for(theirs),
                "test:door",
                "open",
                b"{}",
            );
            assert!(
                matches!(answered, runtime_collab::wire::Receipt::Done(_)),
                "{why} keeps its reach: {answered:?}"
            );
        }
        assert_eq!(
            asked
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .len(),
            2,
            "both ran"
        );
    }

    /// Every reading of the session's services reads to an instance the device opened for another
    /// member as one no service publishes, whether it reads it once or follows it: the person's
    /// activity across all their workspaces, a reading of the person's own, any other. The
    /// person's own page, named by their root key as the session names its person, reads them.
    #[test]
    fn an_instance_opened_for_another_member_reads_every_reading_as_missing() {
        let root = [1; 32];
        let seat = ThroughTheSeat::serving(&hex::encode(root));
        let mut services = tilo_service::Services::default();
        services.add(Box::new(Door(Arc::default())));
        services.add(Box::new(crate::activity_service::Served::new(
            tilo_session_core::desktop::session::activity_requests(Arc::default()),
        )));
        let opened_for = |caller: Caller| tilo_app_host::services::Caller {
            app_id: "so.tilo.settings".to_owned(),
            workspace: "studio".to_owned(),
            opened_for: Some(caller.in_workspace("studio")),
        };
        let mut read = |caller: &tilo_app_host::services::Caller, resource: &str| {
            let mut answered = {
                let _inside = tilo_rt::app().handle().enter();
                tilo_app_host::seat::SeatPublished::new(seat.daemon.seat())
                    .snapshot(caller, resource)
            };
            let snapshot = tilo_test_env::wait_for("the session to answer the read", || {
                seat.link.serve(&mut services);
                answered.try_recv().ok()
            });
            let (sink, mut events) = tokio::sync::mpsc::unbounded_channel();
            let watch = PublishedResources::watch(&*seat.link, caller, resource, sink).unwrap();
            seat.link.serve(&mut services);
            seat.link.unwatch(watch);
            let followed = format!("{:?}", events.try_recv()).replace(resource, "the resource");
            (snapshot, followed)
        };
        let bo = opened_for(Caller::authenticated([9; 32], [10; 32]));
        let missing = read(&bo, "test:none");
        let resources = [
            "test:door".to_owned(),
            "test:card".to_owned(),
            crate::activity_service::feed_resource("all", "all-time", "", 0),
        ];
        for resource in &resources {
            assert_eq!(
                read(&bo, resource),
                missing,
                "Bo's instance reads `{resource}` as one no service publishes"
            );
        }
        let ada = opened_for(Caller::authenticated(root, [2; 32]));
        for resource in &resources {
            let (snapshot, _) = read(&ada, resource);
            assert!(
                matches!(snapshot, Ok((_, Some(_)))),
                "the person's own page reads `{resource}`: {snapshot:?}"
            );
        }
    }

    /// The same instance calls the workspace's own governance (Settings' Save) in a workspace this
    /// device's person founded: the call goes to the daemon named as the one it was opened for,
    /// and the daemon refuses it, since it takes only this device's person and their agents named
    /// on the shell link. So it is refused for Bo whether he is no member or a member whose place
    /// would let him set the policy, and the policy stays as it was.
    #[test]
    fn an_instance_opened_for_another_member_sets_no_policy_as_the_founder() {
        const STUDIO: &str = "5c07c075-0000-4000-8000-0000000000c2";
        let daemon = crate::daemon_fixture::TestDaemon::writing(&[STUDIO]);
        let link = crate::app_wire::Link::new(tilo_service::LoopWake::default().handle());
        link.runs_for("ada");
        let shell = daemon.shell_client();
        link.dispatching(Arc::new(shell.dispatch()) as Arc<dyn crate::app_wire::WorkspaceActions>);
        serve_on(
            shell.clone(),
            SeatParts {
                published: Arc::clone(&link) as Arc<dyn PublishedResources>,
                ..serving_nothing()
            },
        );
        tilo_test_env::wait_until("the session serves the seat", || daemon.seat().served());
        let workspaces = daemon.workspaces().clone();
        tilo_rt::app()
            .block_on(workspaces.add_member(
                STUDIO,
                &daemon.certificate(),
                tilo_workspace_service::workspaces::AddMemberRequest {
                    request_id: [12; 32],
                    user_public_key: [11; 32],
                    place: tilo_workspace_service::workspaces::MemberPlace::Administrator,
                    name: Some("Bo".to_owned()),
                },
            ))
            .expect("the runtime runs")
            .expect("the founder makes Bo an administrator");
        let policy = || {
            tilo_rt::app()
                .block_on(workspaces.content_policy(STUDIO))
                .expect("the runtime runs")
        };
        let before = policy();
        assert!(
            before.is_some(),
            "the founder's device holds the workspace's policy"
        );
        let mut services = tilo_service::Services::default();
        for (bo, who) in [([9; 32], "no member"), ([11; 32], "an administrator")] {
            let mut answered = {
                let _inside = tilo_rt::app().handle().enter();
                tilo_app_host::seat::SeatPublished::new(daemon.seat()).invoke(
                    &tilo_app_host::services::Caller {
                        app_id: "so.tilo.settings".to_owned(),
                        workspace: STUDIO.to_owned(),
                        opened_for: Some(Caller::authenticated(bo, [10; 32]).in_workspace(STUDIO)),
                    },
                    "workspace/content",
                    "set-policy",
                    serde_json::to_vec(&serde_json::json!({ "file_bytes": 1_048_576 })).unwrap(),
                )
            };
            let answered = tilo_test_env::wait_for("the session answers the call", || {
                link.serve(&mut services);
                answered.try_recv().ok()
            });
            assert!(
                matches!(answered, runtime_collab::wire::Receipt::Refused { .. }),
                "Bo's instance, Bo {who}, set the workspace's policy: {answered:?}"
            );
            assert_eq!(policy(), before, "and the policy is as it was");
        }
        drop(shell);
    }
}
