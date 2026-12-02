//! Adding a directory bot's program saves it as the person's shortcut, through the same
//! workspace action a person's own shortcut save uses.

#![cfg(unix)]

use std::collections::VecDeque;
use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tilo_actions::ActionOutput;
use tilo_actions::remote::{
    ActionCallError, InvocationReceipt, InvokeArgument, ReceiptStatus, RemoteActionFrame,
    RemoteActionMessage, WORKSPACE_GOVERNANCE_PROVIDER, refuse, workspace_governance_child,
};
use tilo_test_env::ScopedEnv;
use tilolang_engine::Provider as _;

/// A bot program as a registry lists it: a schedule that posts in a chat, in the canonical
/// spelling a program file has.
fn program() -> Result<String, String> {
    let shortcut: tilo_automation::Shortcut = serde_json::from_value(json!({
        "id": "echo",
        "name": "Echo",
        "steps": [{
            "id": "post",
            "step": "invoke",
            "action": {"app": "so.tilo.chat", "kind": "chat.workspace", "action": "post"},
            "resource": {"first_of_kind": "chat.workspace"},
            "args": {"text": {"literal": "welcome!"}}
        }],
        "triggers": [{"trigger": "schedule", "schedule": {"every": "interval", "seconds": 60}}]
    }))
    .map_err(|error| format!("the fixture is no shortcut: {error}"))?;
    let bytes = tilo_automation::program::canonical_bytes(&shortcut)
        .map_err(|error| format!("the shortcut does not encode: {error}"))?;
    String::from_utf8(bytes).map_err(|error| format!("a program is no UTF-8: {error}"))
}

/// The workspace this account enters (`account#who`), which the stand-in daemon serves.
const WORKSPACE: &str = "0b5e7f2c-3d41-4a8e-9c6f-1f2e3d4c5b6a";

/// How long a connection the stand-in serves waits for its next line, so a client that stops
/// talking ends the test instead of holding it.
const QUIET: Duration = Duration::from_secs(20);

/// What the stand-in daemon was asked, and what it answers next.
struct Book {
    /// Each workspace action asked over the action wire: `{workspace, path, args}`.
    asked: Vec<Value>,
    answers: VecDeque<Value>,
}

/// The stand-in daemon, serving the native endpoint until it is stopped.
struct Served {
    socket: PathBuf,
    stop: Arc<AtomicBool>,
    accepting: std::thread::JoinHandle<()>,
    book: Arc<Mutex<Book>>,
}

impl Served {
    /// Stop serving: the workspace actions it was asked, in order.
    fn asked(self) -> Result<Vec<Value>, String> {
        self.stop.store(true, Ordering::Release);
        // Wake the accept the thread waits in, so it sees the stop.
        drop(UnixStream::connect(&self.socket));
        self.accepting
            .join()
            .map_err(|_panicked| "the daemon's thread ends".to_owned())?;
        let book = self
            .book
            .lock()
            .map_err(|_poisoned| "the daemon's book".to_owned())?;
        Ok(book.asked.clone())
    }
}

/// Serve the daemon's native endpoint as the daemon does for a program of the person's: say
/// which workspace the account enters, and answer each workspace action asked over the action
/// wire with the next of `answers`, keeping what was asked.
fn daemon(socket: &Path, answers: Vec<Value>) -> std::io::Result<Served> {
    let listener = UnixListener::bind(socket)?;
    let stop = Arc::new(AtomicBool::new(false));
    let book = Arc::new(Mutex::new(Book {
        asked: Vec::new(),
        answers: answers.into(),
    }));
    let accepting = {
        let stop = Arc::clone(&stop);
        let book = Arc::clone(&book);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stop.load(Ordering::Acquire) {
                    return;
                }
                let Ok(stream) = stream else { return };
                let book = Arc::clone(&book);
                std::thread::spawn(move || serve(stream, &book));
            }
        })
    };
    Ok(Served {
        socket: socket.to_owned(),
        stop,
        accepting,
        book,
    })
}

/// Answer one connection's lines until it closes or falls quiet.
fn serve(stream: UnixStream, book: &Mutex<Book>) {
    if stream.set_read_timeout(Some(QUIET)).is_err() {
        return;
    }
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    for line in BufReader::new(stream).lines() {
        let Ok(line) = line else { return };
        let Some(answer) = answer(book, &line) else {
            continue;
        };
        if writeln!(writer, "{answer}").is_err() {
            return;
        }
    }
}

/// The line answering `line`: whose this computer is, or the receipt of a workspace action of
/// [`WORKSPACE`]; anything else asked is refused, and a line that asks nothing gets `None`.
fn answer(book: &Mutex<Book>, line: &str) -> Option<String> {
    if serde_json::from_str::<Value>(line)
        .is_ok_and(|asked| asked.get("native").and_then(Value::as_str) == Some("account#who"))
    {
        return Some(json!({"home": {"workspace": WORKSPACE}}).to_string());
    }
    let frame = RemoteActionFrame::decode(line.as_bytes()).ok()?;
    if let RemoteActionMessage::Invoke(request) = &frame.message
        && request.target.provider == WORKSPACE_GOVERNANCE_PROVIDER
        && let Some(child) = request
            .target
            .address
            .resource
            .strip_prefix(&workspace_governance_child(WORKSPACE, None))
            .and_then(|rest| rest.strip_prefix('/'))
    {
        let args = match &request.argument {
            InvokeArgument::Json(args) => Value::Object(args.clone()),
            _ => Value::Null,
        };
        let mut book = book.lock().ok()?;
        book.asked.push(json!({
            "workspace": WORKSPACE,
            "path": format!("workspace/{child}#{}", request.target.address.action),
            "args": args,
        }));
        let status = match book.answers.pop_front() {
            Some(value) => ReceiptStatus::Completed {
                output: ActionOutput {
                    value: Some(value),
                    ..ActionOutput::default()
                },
            },
            None => ReceiptStatus::Rejected {
                error: ActionCallError::refused("the stand-in has no answer left"),
            },
        };
        drop(book);
        return Some(tilo_action_line::frame_line(RemoteActionMessage::Receipt(
            InvocationReceipt {
                invocation: request.invocation,
                status,
            },
        )));
    }
    let refused = refuse(
        &frame.message,
        ActionCallError::refused("the stand-in answers only its workspace's actions"),
    )?;
    Some(tilo_action_line::frame_line(refused))
}

/// Both tests point the daemon's native endpoint at a scratch runtime, so they take turns.
static RUNTIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Add `program` to the shortcut library the stand-in daemon keeps, answering what was asked and
/// what the store said of it.
fn add(program: &str, saved: &Value) -> Result<(String, Vec<Value>), String> {
    let _runtime = RUNTIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let scratch = tempfile::tempdir().map_err(|error| format!("a scratch directory: {error}"))?;
    let mut env = ScopedEnv::new();
    env.set("XDG_RUNTIME_DIR", scratch.path());
    let sockets = scratch.path().join("tilo");
    std::fs::create_dir_all(&sockets)
        .map_err(|error| format!("the daemon's socket directory: {error}"))?;
    let served = daemon(
        &sockets.join("native.sock"),
        vec![saved.clone(), json!({"id": "echo"})],
    )
    .map_err(|error| format!("the daemon's socket: {error}"))?;
    let store = tilo_store_engine::Store;
    let answer = store.call("add-bot", &json!({"program": program}).to_string());
    let asked = served.asked()?;
    Ok((answer?, asked))
}

#[test]
fn a_directory_bots_program_is_saved_as_the_persons_shortcut() {
    let program = program().unwrap();
    let (answer, asked) = add(&program, &json!([])).unwrap();
    assert!(answer.contains("Echo"), "{answer}");
    assert_eq!(asked.len(), 2, "the shortcut is looked up, then saved");
    assert_eq!(
        asked[0]["workspace"], WORKSPACE,
        "the save is the person's own, in the workspace they enter"
    );
    assert_eq!(asked[0]["path"], "workspace/shortcuts#list");
    assert_eq!(asked[1]["path"], "workspace/shortcuts#create");
    let shortcut = &asked[1]["args"]["shortcut"];
    assert_eq!(shortcut["id"], "echo");
    assert_eq!(shortcut["name"], "Echo");
    assert_eq!(shortcut["triggers"][0]["trigger"], "schedule");
    assert!(
        shortcut.get("saved_by").is_none(),
        "the workspace sets whose shortcut it is"
    );
}

/// A newer program of a bot the workspace already runs replaces what runs: its id names the
/// shortcut, so the save is an update and no second copy stands beside it.
#[test]
fn a_program_the_person_already_saved_is_updated_in_place() {
    let program = program().unwrap();
    let (_, asked) = add(&program, &json!([{"id": "echo", "name": "Echo"}])).unwrap();
    assert_eq!(asked[1]["path"], "workspace/shortcuts#update");
    assert_eq!(asked[1]["args"]["shortcut"]["id"], "echo");
}
