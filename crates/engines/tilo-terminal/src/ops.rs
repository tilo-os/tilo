//! The ops a terminal app asks its device for, over JSON: opening and driving a shell, reading
//! back what it shows, and the environments it can run in.
//!
//! The engine answers `engine.call` and `engine.start` for the Terminal app only, and the app
//! records what it learns in its own resources. A process's output never reaches this API as a
//! state: it is the grid's, and what a run printed comes back once, as the run its shell marked.

use std::sync::Arc;

use serde_json::{Value, json};
use tilolang_engine::{Caller, JobOp, JobSink, Needs, Provider, State};

use crate::live::{self, Event, Live};
use crate::provider::{
    OpenError, OpenOptions, Requester, environments_available, launch_command_from_context,
    ush_binary,
};
use crate::session::Session;
use crate::target::{SessionTarget, parse_target_argument};
use crate::undoability;

/// The app these ops answer for.
pub const APP: &str = "so.tilo.terminal";

// The words a refusal is said in, in the language the person reads.
tilo_label::declared_catalogue!(CATALOGUE);

/// How long an agent's run may take before the op stops waiting for its shell to finish it.
const RUN_PATIENCE: std::time::Duration = std::time::Duration::from_secs(600);

/// What a device does for the Terminal app that only it can: open a link.
pub trait Opener: Send + Sync {
    /// # Errors
    ///
    /// Why nothing opened the address.
    fn open_uri(&self, url: &str) -> Result<(), String>;
}

/// A device that opens no links: a host with no window to hand one to.
pub struct NoOpener;

impl Opener for NoOpener {
    fn open_uri(&self, _url: &str) -> Result<(), String> {
        Err("this device opens no links".to_owned())
    }
}

/// One request answered now, for a run whose caller this device does not know.
///
/// # Errors
///
/// What the op refused, in words the app shows.
pub fn call(op: &str, input: &str, opener: &dyn Opener) -> Result<String, String> {
    call_as(op, input, opener, Caller::Unknown)
}

/// One request answered now, for `caller` as the device admitted the run asking.
///
/// # Errors
///
/// What the op refused, in words the app shows.
pub fn call_as(
    op: &str,
    input: &str,
    opener: &dyn Opener,
    caller: Caller,
) -> Result<String, String> {
    let ask = parse(input);
    match op {
        "open" => open(&ask, caller),
        "send" | "type" => with_live(&ask, caller, |live| {
            answered(live.write(text(&ask)?.as_bytes()))
        }),
        "paste" => with_live(&ask, caller, |live| {
            let bytes = crate::input::encode_paste(text(&ask)?, live.modes());
            answered(live.write(&bytes))
        }),
        "run" => with_live(&ask, caller, |live| {
            answered(live.run_as(text(&ask)?, !caller.is_person(), None))
        }),
        "answer_history" => with_live(&ask, caller, |live| history(&ask, live)),
        "interrupt" => with_live(&ask, caller, |live| answered(live.interrupt())),
        "clear" => with_live(&ask, caller, |live| {
            live.clear();
            Ok("{}".to_owned())
        }),
        "resize" => with_live(&ask, caller, |live| {
            let columns = number(&ask, "columns")?;
            let rows = number(&ask, "rows")?;
            live.resize(columns, rows).map(|()| "{}".to_owned())
        }),
        "focus" => with_live(&ask, caller, |live| {
            live.focus(ask.get("focused").and_then(Value::as_bool).unwrap_or(false));
            Ok("{}".to_owned())
        }),
        "close" => with_live(&ask, caller, |live| {
            live.close();
            let _ = live::release(live.id());
            Ok("{}".to_owned())
        }),
        "allow_clipboard" => with_live(&ask, caller, |live| {
            live.set_allow_clipboard(ask.get("allow").and_then(Value::as_bool).unwrap_or(false));
            Ok("{}".to_owned())
        }),
        // Reads of a shell are its screen and scrollback, often a secret: an ask that is not
        // the person's is refused them as it is refused an act.
        "inspect" => with_live(&ask, caller, |live| Ok(describe(live))),
        // Why an agent's ask on the session would be refused, in the words a missing one is:
        // empty when it would not be, and a shell it may not act in answers as one this device
        // does not run.
        "refuses_agent" => match found(&ask) {
            Ok(live) => Ok(refuse_agent(caller, &live).err().unwrap_or_default()),
            Err(why) => Ok(why),
        },
        "inspect_editor" => with_live(&ask, caller, |live| Ok(editor(live))),
        "replace_editor_selection" => with_live(&ask, caller, |live| {
            let lease = ask.get("lease").and_then(Value::as_str).unwrap_or_default();
            live.replace_editor_selection(lease, text(&ask)?.to_owned())
                .map(|()| "{}".to_owned())
        }),
        "read_screen" => with_live(&ask, caller, |live| Ok(screen(live))),
        "events" => with_live(&ask, caller, |live| Ok(events(&ask, live))),
        "rerun_test" => rerun(&ask),
        "environments" => Ok(environments()),
        "open_link" => opener.open_uri(text(&ask)?).map(|()| "{}".to_owned()),
        other => Err(format!("`{other}` is no op this device runs")),
    }
}

/// `{}` for a write that went through, or why it did not.
fn answered(result: std::io::Result<()>) -> Result<String, String> {
    result
        .map(|()| "{}".to_owned())
        .map_err(|error| error.to_string())
}

/// Answer the shell's ask for the lines its Up recalls.
fn history(ask: &Value, live: &Live) -> Result<String, String> {
    let key = ask.get("key").and_then(Value::as_str).unwrap_or_default();
    let count = |name: &str| {
        ask.get(name)
            .and_then(Value::as_u64)
            .and_then(|count| usize::try_from(count).ok())
            .unwrap_or_default()
    };
    let asked = crate::commands::HistoryAsk {
        skip: count("skip"),
        limit: count("limit"),
        matching: ask
            .get("matching")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
    };
    let lines: Vec<String> = ask
        .get("lines")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    live.answer_history(key, &asked, &lines)
        .map(|()| "{}".to_owned())
        .map_err(|error| error.to_string())
}

/// The session as its drivers read it.
fn describe(live: &Live) -> String {
    json!({
        "shell": live.id(),
        "shell_name": live.session().shell_name(),
        "relay_session": live.session().relay_session().unwrap_or_default(),
        "ended": live.ended(),
        "end": live.end().map(|end| format!("{end:?}")),
        "allows_clipboard": live.allows_clipboard(),
    })
    .to_string()
}

/// What the session's editor connection holds, when it has one.
fn editor(live: &Live) -> String {
    live.editor()
        .map_or_else(
            || json!({"available": false}),
            |snapshot| {
                json!({
                    "available": true,
                    "protocol": tilo_process::editor::VERSION,
                    "lease": serde_json::to_string(&snapshot.lease).unwrap_or_default(),
                    "can_undo": snapshot.can_undo,
                    "can_redo": snapshot.can_redo,
                })
            },
        )
        .to_string()
}

/// What the session's grid shows, with the links a person may be handed.
fn screen(live: &Live) -> String {
    let (text, truncated) = live.readable();
    let modes = live.modes();
    json!({
        "text": text,
        "truncated": truncated,
        "cursor_visible": modes.cursor_visible,
        "links": live
            .links()
            .into_iter()
            .filter(|(_, url)| crate::is_public_web_link(url))
            .map(|(id, url)| json!({"link_id": id, "url": url}))
            .collect::<Vec<_>>(),
    })
    .to_string()
}

/// The session's events past `since`, and the count that reads them next.
fn events(ask: &Value, live: &Live) -> String {
    let since = ask.get("since").and_then(Value::as_u64).unwrap_or(0);
    let (events, next) = live.events(since);
    let events: Vec<Value> = events.into_iter().map(event_value).collect();
    json!({"events": events, "next": next}).to_string()
}

/// The command that runs one test again, as the ask names it.
fn rerun(ask: &Value) -> Result<String, String> {
    let command = ask
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let test = ask.get("test").and_then(Value::as_str).unwrap_or_default();
    let again = crate::parse::rerun_test(command, test)
        .ok_or_else(|| "this command's tool cannot run one test".to_owned())?;
    Ok(json!({"command": again}).to_string())
}

/// Whether the device can run shells of its own.
fn environments() -> String {
    json!({
        "available": far_shells().is_some() || environments_available(false),
        "self_hosted": ush_binary().is_some(),
    })
    .to_string()
}

/// A finished run as the app records it.
pub(crate) fn finished_value(run: &crate::commands::FinishedCommand) -> Value {
    let output = String::from_utf8_lossy(&run.output);
    json!({
        "command": run.command,
        "cwd": run.cwd,
        "started_ms": run.started_ms,
        "ended_ms": run.ended_ms,
        "exit": run.exit,
        "output": crate::parse::plain(&output),
        "truncated": run.truncated,
        "tool": crate::parse::tool_of(&run.command),
        "undoable": undoability::of(&run.command).unwrap_or(false),
        "number": run.number,
        // The Terminal's `Finished` reads a run that is no background job as job 0.
        "job": run.job.unwrap_or(0),
        "refusal": run.refusal,
        "items": crate::parse::items(&run.command, &run.output),
    })
}

fn event_value(event: Event) -> Value {
    match event {
        Event::Title(title) => json!({"kind": "title", "title": title}),
        Event::Finished(run) => json!({"kind": "finished", "run": finished_value(&run)}),
        Event::Exit(code) => json!({"kind": "exit", "code": code}),
        Event::Lost(why) => json!({"kind": "lost", "reason": why}),
        Event::Bell => json!({"kind": "bell"}),
        Event::Clipboard(text, primary) => {
            json!({"kind": "clipboard", "text": text, "primary": primary})
        }
        Event::History { key, ask } => json!({
            "kind": "history",
            "key": key,
            "skip": ask.skip,
            "limit": ask.limit,
            "matching": ask.matching,
        }),
        Event::Held(held) => json!({
            "kind": "held",
            "held": crate::toolkit::held_json(held.as_ref()),
        }),
    }
}

fn parse(input: &str) -> Value {
    serde_json::from_str(input).unwrap_or_else(|_| json!({}))
}

fn text(ask: &Value) -> Result<&str, String> {
    ask.get("text")
        .and_then(Value::as_str)
        .ok_or_else(|| "the ask names no text".to_owned())
}

fn number(ask: &Value, name: &str) -> Result<u16, String> {
    ask.get(name)
        .and_then(Value::as_u64)
        .and_then(|number| u16::try_from(number).ok())
        .ok_or_else(|| format!("the ask names no {name}"))
}

/// The live session `ask` names, as an op that acts on or reads it takes it: through
/// [`refuse_agent`].
fn live_of(ask: &Value, caller: Caller) -> Result<std::sync::Arc<Live>, String> {
    let live = found(ask)?;
    refuse_agent(caller, &live)?;
    Ok(live)
}

/// The live session `ask` names.
fn found(ask: &Value) -> Result<std::sync::Arc<Live>, String> {
    let id = ask
        .get("shell")
        .and_then(Value::as_str)
        .ok_or_else(|| "the ask names no session".to_owned())?;
    live::get(id).ok_or_else(|| missing(id))
}

/// What a device says of a shell it does not answer for, in the person's words.
fn missing(id: &str) -> String {
    tilo_label::Word {
        key: "terminal-no-such-session",
        source: "no session `{$shell}` is live on this device",
        catalogue: Some(&CATALOGUE),
        arguments: vec![("shell", id.into())],
    }
    .read()
}

/// The one check of an agent in the device's own shell, which is its person's: an ask that is
/// not the person's is refused there, by the kind the shell was opened as and never by what
/// the app's record says of it now. Every op that acts on a session or reads one passes it
/// ([`live_of`]), and `refuses_agent` answers it for the app's actions to ask before they act.
/// An ask whose caller the device does not know is no person's either, so it is refused too.
fn refuse_agent(caller: Caller, live: &Live) -> Result<(), String> {
    if caller.is_person() || !live.target().is_some_and(SessionTarget::is_host) {
        return Ok(());
    }
    // Answered as a shell this device does not run: what an agent learns of the device's own
    // shell is no more than it learns of one that is not there.
    Err(missing(live.id()))
}

fn with_live(
    ask: &Value,
    caller: Caller,
    work: impl FnOnce(&Live) -> Result<String, String>,
) -> Result<String, String> {
    let live = live_of(ask, caller)?;
    work(&live)
}

/// Open a session and answer its id, or why it could not open.
fn open(ask: &Value, caller: Caller) -> Result<String, String> {
    let target = match ask.get("target").and_then(Value::as_str) {
        Some(target) if !target.is_empty() => SessionTarget::decode(target)
            .or_else(|| parse_target_argument(target))
            .ok_or_else(|| format!("`{target}` is no target a session runs on"))?,
        _ => SessionTarget::default(),
    };
    // An ask that is not the person's opens what an agent may open: the supervisor keeps an
    // agent off the device's own shell whatever the app records of the session.
    let requested_by = if caller.is_person() {
        Requester::Person
    } else {
        Requester::Agent
    };
    let columns = number(ask, "columns").unwrap_or(80).max(1);
    let rows = number(ask, "rows").unwrap_or(24).max(1);
    let context = ask.get("context").and_then(Value::as_str).unwrap_or("");
    let program = launch_command_from_context(context);
    let relay = ask.get("attach").and_then(Value::as_str);
    let workspace = ask.get("workspace").and_then(Value::as_str);
    let record = ask.get("record").and_then(Value::as_str);
    let options = OpenOptions {
        program: (!program.is_empty()).then_some(program.as_slice()),
        relay_session: relay,
        workspace,
        record,
        ..OpenOptions::default()
    };
    let (store, wake) = device();
    let live = match far_shells() {
        // The device runs this process's shells: it opens one and carries it here.
        Some(far) => {
            let wire = target
                .to_supervisor()
                .ok_or_else(|| "This device's shell service does not serve that target".to_owned())
                .and_then(|wire| serde_json::to_value(wire).map_err(|error| error.to_string()))?;
            let side = far.open(&FarOpen {
                target: wire,
                columns,
                rows,
                agent: requested_by == Requester::Agent,
                program: &program,
                relay_session: relay,
                record,
                commands: crate::commands::new_key(),
            })?;
            Live::of(
                Session::over(side),
                Some(target.clone()),
                store,
                columns,
                rows,
                wake,
            )
        }
        None => Live::open(&target, requested_by, &options, store, columns, rows, wake),
    }
    .map_err(|error| open_error(&error))?;
    Ok(json!({
        "shell": live.id(),
        "shell_name": live.session().shell_name(),
        "target": target.encode(),
        "relay_session": live.session().relay_session().unwrap_or_default(),
        "waiting": false,
    })
    .to_string())
}

/// A shell this process asks its device for: where it runs and how it starts.
pub struct FarOpen<'a> {
    /// Where it runs, as the shell runtime names a session's target.
    pub target: Value,
    pub columns: u16,
    pub rows: u16,
    /// An agent asks for it, rather than the person.
    pub agent: bool,
    /// The program to run instead of the shell, when one is named.
    pub program: &'a [String],
    /// The hosted session to come back to.
    pub relay_session: Option<&'a str>,
    /// The Terminal session record the shell belongs to, in a workspace a server hosts.
    pub record: Option<&'a str>,
    /// The key the shell marks its command lines with.
    pub commands: String,
}

/// Where a process that runs no shell itself has its shells run: its device, which opens each
/// in its shell runtime and carries it here ([`crate::FarSide`]). A sandboxed app's process holds
/// no route of its own to the runtime; the device decides, by the app's grant, whether it opens
/// one at all.
pub trait FarShells: Send + Sync {
    /// Open the shell `open` asks for.
    ///
    /// # Errors
    ///
    /// Why the device opened none, in words the app shows: its refusal, or the runtime's.
    fn open(&self, open: &FarOpen<'_>) -> Result<crate::FarSide, String>;
}

static FAR_SHELLS: std::sync::OnceLock<Arc<dyn FarShells>> = std::sync::OnceLock::new();

/// Have every shell this process opens from now on run where `far` opens it: what a process
/// whose device runs its shells says once, as soon as it has its connection to that device.
pub fn shells_run_at(far: Arc<dyn FarShells>) {
    let _ = FAR_SHELLS.set(far);
}

fn far_shells() -> Option<&'static Arc<dyn FarShells>> {
    FAR_SHELLS.get()
}

/// Why a session did not open, in words the app shows: the supervisor's own reason where it
/// gave one, this device's otherwise.
fn open_error(error: &OpenError) -> String {
    error.to_string()
}

/// What wakes a window when a session's grid changed.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// The content store sessions keep their pictures in, and how their window is woken.
type Device = (tilo_content::ContentStore, Option<Wake>);

/// What the device gives every session: the content store its pictures and transcripts are kept
/// in, and how a window is woken when its grid changed.
fn device() -> Device {
    let held = CONFIGURED.get_or_init(|| (tilo_content::ContentStore::memory(), None::<Wake>));
    (held.0.clone(), held.1.clone())
}

static CONFIGURED: std::sync::OnceLock<Device> = std::sync::OnceLock::new();

/// Tell the ops the device they run on: the content store sessions keep their pictures in, and
/// what wakes a window when a session's grid changed. A session process sets this once, at its
/// start; a process that never does keeps an empty store and wakes nobody.
pub fn configure(content: tilo_content::ContentStore, wake: Option<Wake>) {
    let _ = CONFIGURED.set((content, wake));
}

/// The app's engine, as the process that draws its windows answers `engine.call` and
/// `engine.start`: the ops above, with the device's way to open a link.
struct Answers {
    opener: Arc<dyn Opener>,
}

impl Provider for Answers {
    fn jobs(&self) -> &'static [JobOp] {
        // A run drives a session this process keeps, so it runs here rather than in the device's
        // shared engine host.
        const JOBS: &[JobOp] = &[JobOp::new("run", Needs::APP_STATE)];
        JOBS
    }

    fn call(&self, op: &str, input: &str) -> Result<String, String> {
        call(op, input, &*self.opener)
    }

    fn call_as(&self, op: &str, input: &str, caller: Caller) -> Result<String, String> {
        call_as(op, input, &*self.opener, caller)
    }

    /// A start no admitted caller stands behind is no person's, and is refused on the device's
    /// own shell as an agent's is.
    fn start(&self, job: &str, op: &str, input: &str, moved: JobSink) -> Result<(), String> {
        self.start_as(job, op, input, Caller::Unknown, moved)
    }

    fn start_as(
        &self,
        job: &str,
        op: &str,
        input: &str,
        caller: Caller,
        moved: JobSink,
    ) -> Result<(), String> {
        if op != "run" {
            return Err(format!("`{op}` is no job this device starts"));
        }
        let ask = parse(input);
        let live = live_of(&ask, caller)?;
        let command = text(&ask)?.to_owned();
        begin_run_told(job, live, command, !caller.is_person(), &moved);
        Ok(())
    }

    fn cancel(&self, job: &str) -> bool {
        let Some(live) = running()
            .lock()
            .map(|mut jobs| jobs.remove(job))
            .ok()
            .flatten()
        else {
            return false;
        };
        let _ = live.interrupt();
        true
    }
}

/// Register this crate as the Terminal app's engine: what the process that answers its windows
/// calls once at its start, before the app asks. `opener` is the device's way to open a link a
/// program printed.
pub fn register(opener: Arc<dyn Opener>) {
    tilolang_engine::register(APP, Arc::new(Answers { opener }));
}

/// The sessions the runs started here drive, by the job the device named.
fn running() -> &'static std::sync::Mutex<std::collections::BTreeMap<String, Arc<Live>>> {
    static RUNNING: std::sync::OnceLock<
        std::sync::Mutex<std::collections::BTreeMap<String, Arc<Live>>>,
    > = std::sync::OnceLock::new();
    RUNNING.get_or_init(|| std::sync::Mutex::new(std::collections::BTreeMap::new()))
}

/// The most of what a run printed its answer carries: the end, where a build says how it went.
/// All it kept is put in the app's content, and the answer names it.
const CARRIED_OUTPUT: usize = 64 * 1024;

/// What a run's job says when it ended: the run, and where all it kept of what it printed is
/// when that is longer than its answer carries.
fn run_detail(run: &crate::commands::FinishedCommand) -> Value {
    let mut finished = finished_value(run);
    let Some(output) = finished
        .get("output")
        .and_then(Value::as_str)
        .map(str::to_owned)
    else {
        return json!({"run": finished});
    };
    if output.len() <= CARRIED_OUTPUT {
        return json!({"run": finished});
    }
    let mut from = output.len() - CARRIED_OUTPUT;
    while !output.is_char_boundary(from) {
        from += 1;
    }
    set(
        &mut finished,
        "output",
        json!(output.get(from..).unwrap_or_default()),
    );
    let put = device().0.put(output.as_bytes());
    match put {
        Ok(hash) => {
            json!({"run": finished, "printed": format!("{}{hash}", tilo_content::BLOB_SCHEME)})
        }
        // Kept nowhere, the record keeps the end the answer carries, and says it was cut.
        Err(error) => {
            tracing::error!(%error, "a run's long output was not kept");
            set(&mut finished, "truncated", json!(true));
            json!({"run": finished})
        }
    }
}

/// `value`'s field `name` set to `to`: a run's detail is always an object.
fn set(value: &mut Value, name: &str, to: Value) {
    if let Some(fields) = value.as_object_mut() {
        fields.insert(name.to_owned(), to);
    }
}

/// How often a going run tells what it printed so far.
const GOING_EVERY: std::time::Duration = std::time::Duration::from_millis(250);

/// Run `command` in `live` as the job `job`, telling `moved` each move it makes: running once
/// the line is sent, done with the run the shell marked, or failed why nothing ran.
fn begin_run_told(job: &str, live: Arc<Live>, command: String, agent: bool, moved: &JobSink) {
    let job = job.to_owned();
    if let Ok(mut jobs) = running().lock() {
        jobs.insert(job.clone(), Arc::clone(&live));
    }
    let handle_job = job.clone();
    // The reader thread tells the run's end; a reader that never starts is told here.
    let told = moved.clone();
    let spawned = std::thread::Builder::new()
        .name(format!("terminal-run-{job}"))
        .spawn(move || {
            let job = handle_job;
            let moved = told;
            moved.moved(State::Running, json!({}));
            let (_, cursor) = live.events(0);
            if let Err(error) = live.run_as(&command, agent, Some(&job)) {
                moved.failed(&error.to_string());
                if let Ok(mut jobs) = running().lock() {
                    jobs.remove(&job);
                }
                return;
            }
            let started = std::time::Instant::now();
            let mut cursor = cursor;
            let mut printed = 0;
            let mut told = started;
            loop {
                let (events, next) = live.events(cursor);
                cursor = next;
                for event in events {
                    if let Event::Finished(run) = event {
                        // A run its job's cancel interrupted ends cancelled, with what it did.
                        let stopped = running()
                            .lock()
                            .is_ok_and(|mut jobs| jobs.remove(&job).is_none());
                        let state = if stopped {
                            State::Cancelled
                        } else {
                            State::Done
                        };
                        let mut detail = run_detail(&run);
                        if stopped {
                            set(&mut detail, "why", json!("the run was stopped"));
                        }
                        moved.moved(state, detail);
                        return;
                    }
                    if let Event::Exit(_) | Event::Lost(_) = event {
                        moved.failed("the shell ended before the run did");
                        if let Ok(mut jobs) = running().lock() {
                            jobs.remove(&job);
                        }
                        return;
                    }
                }
                if started.elapsed() > RUN_PATIENCE {
                    moved.failed("the run did not finish in time");
                    if let Ok(mut jobs) = running().lock() {
                        jobs.remove(&job);
                    }
                    return;
                }
                if live.ended() {
                    moved.failed("the shell ended before the run did");
                    if let Ok(mut jobs) = running().lock() {
                        jobs.remove(&job);
                    }
                    return;
                }
                // What it printed so far, as it grows: whoever waits on the run reads it, so a
                // build that takes minutes is never silent. Told at a reader's pace, not at the
                // pace a program prints.
                if told.elapsed() >= GOING_EVERY
                    && let Some((total, tail)) = live.going().filter(|(total, _)| *total != printed)
                {
                    printed = total;
                    told = std::time::Instant::now();
                    moved.moved(State::Running, json!({"total": total, "tail": tail}));
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        });
    if spawned.is_err() {
        moved.failed("the run's reader did not start");
        if let Ok(mut jobs) = running().lock() {
            jobs.remove(&job);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The device's shell is the person's: an ask that is not the person's is refused before a
    /// pty is opened, whether or not it says who it is.
    #[test]
    fn an_agent_never_opens_the_devices_own_shell() {
        for ask in [
            r#"{"target":"host","columns":80,"rows":24}"#,
            r#"{"target":"host","agent":false,"columns":80,"rows":24}"#,
        ] {
            let refused = call_as("open", ask, &NoOpener, Caller::Software)
                .expect_err("an agent's host session is refused");
            assert!(
                refused.contains("agents may not open the device's own shell"),
                "{ask}: {refused}"
            );
            let refused = call("open", ask, &NoOpener)
                .expect_err("an ask with no caller is no person's either");
            assert!(
                refused.contains("agents may not open the device's own shell"),
                "{ask}: {refused}"
            );
        }
    }

    /// What reached a far shell's input.
    #[derive(Clone, Default)]
    struct Typed(Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for Typed {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// A shell the device opened on `target` and carried here, and what reaches its input.
    /// `commands` is the key it marks its runs with, when it marks them.
    fn opened_on(target: SessionTarget, commands: Option<&str>) -> (Arc<Live>, Typed) {
        let typed = Typed::default();
        let far = crate::FarSide {
            writer: Box::new(typed.clone()),
            reader: Box::new(std::io::empty()),
            resize: Box::new(|_, _| {}),
            close: Box::new(|| {}),
            shell_name: "ush".to_owned(),
            ended: Arc::default(),
            relay_session: None,
            commands: commands.map(str::to_owned),
        };
        let store = tilo_content::ContentStore::memory();
        let live = Live::of(Session::over(far), Some(target), store, 80, 24, None).unwrap();
        (live, typed)
    }

    /// An ask that is not the person's never acts in or reads the device's own shell: whatever
    /// op it asks, as a call or as a run, it is refused by the kind the shell was opened as, in
    /// the words a shell this device does not run is answered with, and nothing reaches it. The
    /// person acts and reads there, and an agent in an environment's shell.
    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one shell's rule read whole: every op an agent is refused, the person allowed, and an environment still its own"
    )]
    fn an_ask_that_is_not_the_persons_never_acts_in_or_reads_the_devices_own_shell() {
        let (host, typed) = opened_on(SessionTarget::Host, None);
        let refused = Err(missing(host.id()));
        let ask = |op: &str, caller: Caller| {
            let ask = json!({"shell": host.id(), "text": "rm -rf ~"});
            call_as(op, &ask.to_string(), &NoOpener, caller)
        };
        for op in [
            "send",
            "type",
            "paste",
            "run",
            "answer_history",
            "interrupt",
            "clear",
            "close",
            "inspect",
            "read_screen",
            "inspect_editor",
            "events",
        ] {
            assert_eq!(ask(op, Caller::Software), refused, "{op}, an agent's");
            assert_eq!(ask(op, Caller::Unknown), refused, "{op}, no caller's");
        }
        // A start is refused by the caller the device admitted too: an agent's, a run's the
        // device does not know, and whatever the ask's own fields say.
        let answers = Answers {
            opener: Arc::new(NoOpener),
        };
        let input = json!({"shell": host.id(), "text": "rm -rf ~", "agent": false}).to_string();
        for caller in [Caller::Software, Caller::Unknown] {
            assert_eq!(
                answers.start_as("job", "run", &input, caller, JobSink::new(|_, _| {})),
                Err(missing(host.id())),
                "a start as {caller:?}"
            );
        }
        assert_eq!(
            answers.start("job", "run", &input, JobSink::new(|_, _| {})),
            Err(missing(host.id())),
            "a start with no caller"
        );
        assert_eq!(
            ask("refuses_agent", Caller::Software),
            Ok(missing(host.id()))
        );
        assert_eq!(
            ask("refuses_agent", Caller::Unknown),
            Ok(missing(host.id()))
        );
        // A shell an agent may not act in answers as one this device does not run.
        let absent = json!({"shell": "absent"}).to_string();
        assert_eq!(
            call_as("refuses_agent", &absent, &NoOpener, Caller::Software),
            Ok(missing("absent"))
        );
        assert_eq!(
            call_as("send", &absent, &NoOpener, Caller::Software),
            Err(missing("absent"))
        );
        // A read of a shell an agent may not read answers as one this device does not run, the
        // same words a missing id is answered with: the screen and scrollback stay the person's.
        for op in ["inspect", "read_screen", "inspect_editor", "events"] {
            assert_eq!(
                ask(op, Caller::Software),
                refused,
                "an agent's {op} of the person's shell"
            );
            assert_eq!(
                call_as(op, &absent, &NoOpener, Caller::Software),
                Err(missing("absent")),
                "a missing {op} answers the same"
            );
        }
        assert!(
            typed.0.lock().unwrap().is_empty(),
            "nothing reached the shell"
        );
        assert_eq!(ask("refuses_agent", Caller::Person), Ok(String::new()));
        assert_eq!(
            ask("send", Caller::Person),
            Ok("{}".to_owned()),
            "the person types there"
        );
        assert!(!typed.0.lock().unwrap().is_empty());

        let (environment, typed) = opened_on(SessionTarget::default_environment(), None);
        for op in [
            "send",
            "paste",
            "run",
            "interrupt",
            "clear",
            "refuses_agent",
            "inspect",
            "read_screen",
            "inspect_editor",
            "events",
        ] {
            let ask = json!({"shell": environment.id(), "text": "ls"});
            assert!(
                call_as(op, &ask.to_string(), &NoOpener, Caller::Software).is_ok(),
                "{op}"
            );
        }
        assert!(
            !typed.0.lock().unwrap().is_empty(),
            "the agent works in an environment"
        );
    }

    /// A shell's history answer is only written for the key the shell itself asked with: a key
    /// the caller chose could end the mark early (BEL closes it) and type what follows at the
    /// prompt, which is how an agent ran a command in the person's shell.
    #[test]
    fn history_answers_only_the_key_the_shell_asked_with() {
        let key = "0123456789abcdef0123456789abcdef";
        let (host, typed) = opened_on(SessionTarget::Host, Some(key));
        let ask = |key: &str| {
            json!({
                "shell": host.id(),
                "key": key,
                "skip": 0,
                "limit": 1,
                "matching": "",
                "lines": ["ls"],
            })
            .to_string()
        };
        for key in [
            "x\u{0007}\u{0015}echo agent-recall-$((6*7))\r",
            "not-hex",
            "",
        ] {
            assert!(
                call_as("answer_history", &ask(key), &NoOpener, Caller::Person).is_err(),
                "{key:?} is not the shell's key"
            );
        }
        assert!(
            typed.0.lock().unwrap().is_empty(),
            "nothing reached the shell's input"
        );
        assert_eq!(
            call_as("answer_history", &ask(key), &NoOpener, Caller::Person),
            Ok("{}".to_owned())
        );
        assert!(
            !typed.0.lock().unwrap().is_empty(),
            "the shell's own key is answered"
        );
    }

    /// An ask that names no session, or no op this device runs, is refused in words a person
    /// reads, and never reaches a session.
    #[test]
    fn asks_that_name_nothing_are_refused_in_words() {
        assert_eq!(
            call("send", r#"{"shell":"absent","text":"ls"}"#, &NoOpener),
            Err("no session `absent` is live on this device".to_owned())
        );
        assert_eq!(
            call("frobnicate", "{}", &NoOpener),
            Err("`frobnicate` is no op this device runs".to_owned())
        );
        assert_eq!(
            call("open", r#"{"target":"../../etc"}"#, &NoOpener),
            Err("`../../etc` is no target a session runs on".to_owned())
        );
    }

    /// A run reaches the Terminal app as its `Finished`, whose `job` is a whole number: a run
    /// that is no background job is job 0, never left out or null, so the app reads every run.
    #[test]
    fn a_run_names_its_job_as_the_app_reads_it() {
        let run = |job| crate::FinishedCommand {
            command: "echo hi".to_owned(),
            cwd: "/".to_owned(),
            number: Some(1),
            started_ms: 1,
            ended_ms: 2,
            exit: 0,
            output: b"hi\n".to_vec(),
            printed: 3,
            truncated: false,
            job,
            refusal: None,
        };
        assert_eq!(finished_value(&run(None))["job"], json!(0));
        assert_eq!(finished_value(&run(Some(3)))["job"], json!(3));
    }

    /// What a public link is: an address a terminal may offer whoever reads it, never a local
    /// path or one that carries a credential.
    #[test]
    fn only_plain_web_addresses_are_public_links() {
        assert!(crate::is_public_web_link("https://example.test/docs"));
        assert!(crate::is_public_web_link("http://example.test"));
        assert!(!crate::is_public_web_link(
            "file:///home/me/.ssh/id_ed25519"
        ));
        assert!(!crate::is_public_web_link("https://token@example.test/x"));
        assert!(!crate::is_public_web_link("https://example.test/?q=secret"));
        assert!(!crate::is_public_web_link("https://example.test/#fragment"));
        assert!(!crate::is_public_web_link("javascript:alert(1)"));
    }
}
