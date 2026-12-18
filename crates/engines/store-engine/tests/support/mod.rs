//! A workspace daemon answering the Store over its native action line.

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
/// The workspace this account enters (`account#who`), which the stand-in daemon serves.
pub const WORKSPACE: &str = "0b5e7f2c-3d41-4a8e-9c6f-1f2e3d4c5b6a";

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
pub struct Served {
    socket: PathBuf,
    stop: Arc<AtomicBool>,
    accepting: std::thread::JoinHandle<()>,
    book: Arc<Mutex<Book>>,
}

impl Served {
    /// Stop serving: the workspace actions it was asked, in order.
    pub fn asked(self) -> Result<Vec<Value>, String> {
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
pub fn daemon(socket: &Path, answers: Vec<Value>) -> std::io::Result<Served> {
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
            "serving": request.on_behalf_of.map(|id| id.to_string()),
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
