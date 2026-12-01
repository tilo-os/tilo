//! Where the cloud service reads its file accounts and signs in to them.
//!
//! The service keeps no vault and holds no sign-in of its own. The daemon that runs the
//! workspace keeps the accounts and the vault, and answers this device's mount through the one
//! dispatch (`tilo.accounts`): the accounts the workspace keeps, each
//! with the settings its mount reads and never its secret, and, for one account whenever its
//! mount asks, what it signs in with now: a password, a grant's current access token, or an
//! iCloud session's headers. A grant's renewal is kept in the workspace's vault by the daemon,
//! never written here.
//!
//! How each account's mount syncs goes back the same way (`report-sync`),
//! as this device's report in the workspace's accounts.
//!
//! The daemon answers only a connection the person's shell handed over on this computer, which is
//! what this service's connection is: the session starts the service and hands its connection to
//! the person's own API at the login's `api.sock`, so every call here travels as the person, and
//! the device's own endpoint answers a program that dialled it no person's action
//! ([`SessionAccounts::new`]).

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use accounts::{Account, AccountId, SyncHealth};
use cloud_source::{Credential, CredentialSource};
use serde_json::{Map, Value};
use tilo_actions::remote::{ActionCallError, ReceiptStatus, RemoteActionTarget};
use tilo_lock::MutexRecover as _;
use zeroize::Zeroizing;

/// The person's workspaces, as the API's account publishes them.
mod account {
    tilo_resource_macros::bindings!(
        provider = "tilo.account",
        surface = "../tilo-api/account-surface.json"
    );
}

/// The workspace's accounts, as the service that keeps them publishes their actions.
mod workspace_accounts {
    tilo_resource_macros::bindings!(
        provider = "tilo.accounts",
        surface = "../workspace-records/accounts-package.json"
    );
}

/// The cloud service's file accounts and their sign-ins.
pub trait AccountSource: Send + Sync {
    /// The file accounts now.
    fn accounts(&self) -> Vec<Account>;
    /// Call `changed` each time the accounts may have changed, until the returned watch drops.
    fn watch(&self, changed: Box<dyn Fn() + Send + Sync>) -> io::Result<AccountsWatch>;
    /// What `account` signs in with.
    fn credential(&self, account: &Account) -> Arc<dyn CredentialSource>;
    /// Say how `account`'s sync stands on this device, as every member reads it.
    fn report(&self, account: &AccountId, health: SyncHealth);
    /// Whether its person signed in to `account` and no device reported a sync since.
    fn signed_in(&self, account: &AccountId) -> bool;
}

/// Keeps an [`AccountSource::watch`] going; dropping it stops it.
pub struct AccountsWatch {
    stop: Arc<AtomicBool>,
}

impl Drop for AccountsWatch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// How long the watch waits before it reaches the API again, after it did not answer or a
/// workspace's events ended: the API is starting, or the session is restarting it.
const REACH_AGAIN: Duration = Duration::from_secs(2);

/// How long a workspace's events may say nothing before the watch takes the stream as gone: the
/// API says it is alive every 15 s while nothing happens.
const EVENTS_SILENT: Duration = Duration::from_secs(45);

/// How long one action call waits for the daemon's answer.
const ANSWER_WAIT: Duration = Duration::from_secs(60);

/// A file account, and the workspace whose accounts keep it.
#[derive(Clone, Debug)]
struct Held {
    workspace: String,
    account: Account,
    signed_in: bool,
}

/// One action of the daemon's dispatch, as the cloud service asks it.
pub trait Ask: Send + Sync {
    /// Invoke `target` in `workspace` (none: this device's own) and answer its result.
    ///
    /// # Errors
    /// The daemon does not answer ([`Asked::Offline`]), or refused the call.
    fn invoke(
        &self,
        workspace: Option<&str>,
        target: RemoteActionTarget,
        arguments: Map<String, Value>,
    ) -> Result<Value, Asked>;

    /// Follow what happens in `workspace`, telling `told` each event (`Some((kind, data))`), and
    /// that the stream answers (`None`) once it does and each time it says it is alive, until
    /// the stream ends (`Ok`) or `told` answers `false` (`Ok`). An asker that follows nothing
    /// refuses, and its accounts are read only when asked for ([`AccountSource::accounts`]).
    ///
    /// # Errors
    /// The daemon does not answer ([`Asked::Offline`]), or refused to tell the workspace's events.
    fn follow(&self, workspace: &str, told: Told<'_>) -> Result<(), Asked> {
        let _ = (workspace, told);
        Err(Asked::Refused(
            "this asker follows no workspace's events".to_owned(),
        ))
    }
}

/// Who is told a workspace's events as [`Ask::follow`] reads them: an event's kind and data, or
/// `None` when the stream answers or says it is alive; `false` stops the follow.
pub type Told<'a> = &'a mut dyn FnMut(Option<(&str, &Value)>) -> bool;

/// Why an ask did not answer.
#[derive(Debug)]
pub enum Asked {
    /// The daemon does not answer now, or is restarting: asked again later.
    Offline(String),
    /// The daemon refused the call, in words a person reads.
    Refused(String),
}

impl std::fmt::Display for Asked {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Offline(reason) | Self::Refused(reason) => formatter.write_str(reason),
        }
    }
}

/// The daemon's dispatch, over Tilo's API at the login's socket: the connection the person's
/// session handed over for this service, which the daemon serves as them.
pub struct Daemon {
    socket: PathBuf,
}

impl Daemon {
    /// The person's API for this computer's programs, at the socket the session serves.
    ///
    /// # Errors
    /// The login's API socket is not known.
    pub fn here() -> Result<Self, String> {
        Ok(Self::at(api_socket()?))
    }

    /// The person's API listening at `socket`.
    #[must_use]
    pub fn at(socket: PathBuf) -> Self {
        Self { socket }
    }
}

impl Ask for Daemon {
    fn invoke(
        &self,
        workspace: Option<&str>,
        target: RemoteActionTarget,
        arguments: Map<String, Value>,
    ) -> Result<Value, Asked> {
        let route = route(workspace, &target);
        let body = Value::Object(arguments).to_string();
        match post(&self.socket, &route, &body) {
            // A connection that ended asked again on a new one: the session serves the API for
            // as long as it runs, and a hand-over that ended with its program's connection is
            // made again here.
            Err(Asked::Offline(_)) => post(&self.socket, &route, &body),
            answer => answer,
        }
    }

    fn follow(&self, workspace: &str, told: Told<'_>) -> Result<(), Asked> {
        follow_events(
            &self.socket,
            &format!("/v1/workspaces/{}/events", encode(workspace)),
            told,
        )
    }
}

/// The person's API socket in this login's private directory: what the session serves its own
/// programs at ([`tilo_paths::login::API_SOCKET_FILE`]).
///
/// # Errors
/// The login names no private directory, and the environment names no socket.
fn api_socket() -> Result<PathBuf, String> {
    if let Some(named) = std::env::var_os(tilo_paths::login::API_SOCKET_ENV) {
        let named = PathBuf::from(named);
        if named.is_absolute() {
            return Ok(named);
        }
        return Err(format!(
            "{} names no absolute API socket: {}",
            tilo_paths::login::API_SOCKET_ENV,
            named.display()
        ));
    }
    tilo_paths::login::session_dir(std::env::var_os("XDG_RUNTIME_DIR"))
        .map(|directory| directory.join(tilo_paths::login::API_SOCKET_FILE))
        .ok_or_else(|| "this login names no private directory for Tilo's API socket".to_owned())
}

/// The HTTP route that runs `target` in `workspace` (`None`: the person's account) at the API.
fn route(workspace: Option<&str>, target: &RemoteActionTarget) -> String {
    let action = encode(&target.address.action);
    match workspace {
        Some(workspace) => format!(
            "/v1/workspaces/{}/resources/{}/{}/actions/{action}",
            encode(workspace),
            encode_path(&target.provider),
            encode_path(&target.address.resource)
        ),
        // An account's actions are named by their resource path alone (`account/workspaces`),
        // which the account's own provider keeps with dots (`account.workspaces`).
        None => format!(
            "/v1/resources/{}/actions/{action}",
            encode_path(&target.address.resource.replace('.', "/"))
        ),
    }
}

/// `value` percent-encoded as one path segment: letters, digits and `-._~` kept.
fn encode(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let nibble = |value: u8| char::from(*HEX.get(usize::from(value)).unwrap_or(&b'0'));
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push('%');
            encoded.push(nibble(byte >> 4));
            encoded.push(nibble(byte & 0xf));
        }
    }
    encoded
}

/// `path`, each segment percent-encoded, `/` kept as the separator a resource names its parts by.
fn encode_path(path: &str) -> String {
    path.split('/')
        .filter(|segment| !segment.is_empty())
        .map(encode)
        .collect::<Vec<_>>()
        .join("/")
}

/// `body` asked of the API at `socket` on the route `target`: its answer's value, or why there is
/// none.
#[cfg(unix)]
fn post(socket: &std::path::Path, target: &str, body: &str) -> Result<Value, Asked> {
    use std::io::{Read as _, Write as _};

    let offline = |error: std::io::Error| {
        Asked::Offline(format!(
            "this computer's API does not answer at {} ({error})",
            socket.display()
        ))
    };
    let mut stream = tilo_socket::connect(socket).map_err(offline)?;
    stream
        .set_read_timeout(Some(Duration::from_secs(ANSWER_WAIT.as_secs())))
        .map_err(offline)?;
    stream
        .set_write_timeout(Some(Duration::from_secs(ANSWER_WAIT.as_secs())))
        .map_err(offline)?;
    let request = format!(
        "POST {target} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).map_err(offline)?;
    stream.flush().map_err(offline)?;
    let mut reply = Vec::new();
    stream.read_to_end(&mut reply).map_err(offline)?;
    answer_http(&reply)
}

/// The server-sent events the API streams at `target` on `socket`, each told to `told` as it
/// arrives, until the stream ends or `told` answers `false`.
#[cfg(unix)]
fn follow_events(socket: &std::path::Path, target: &str, told: Told<'_>) -> Result<(), Asked> {
    use std::io::{Read as _, Write as _};

    let offline = |error: std::io::Error| {
        Asked::Offline(format!(
            "this computer's API does not answer at {} ({error})",
            socket.display()
        ))
    };
    let mut stream = tilo_socket::connect(socket).map_err(offline)?;
    stream
        .set_read_timeout(Some(EVENTS_SILENT))
        .map_err(offline)?;
    stream
        .set_write_timeout(Some(ANSWER_WAIT))
        .map_err(offline)?;
    let request = format!(
        "GET {target} HTTP/1.1\r\nHost: localhost\r\nAccept: text/event-stream\r\n\
         Connection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).map_err(offline)?;
    stream.flush().map_err(offline)?;
    let mut events = EventStream::default();
    let mut chunk = [0_u8; 8192];
    loop {
        let read = stream.read(&mut chunk).map_err(offline)?;
        if read == 0 {
            return Ok(());
        }
        for frame in events.take(chunk.get(..read).unwrap_or_default())? {
            let going = match &frame {
                Frame::Alive => told(None),
                Frame::Event { kind, data } => told(Some((kind, data))),
            };
            if !going {
                return Ok(());
            }
        }
    }
}

/// A non-Unix computer has no login socket the person's session serves; it follows no events.
#[cfg(not(unix))]
fn follow_events(_: &std::path::Path, _: &str, _: Told<'_>) -> Result<(), Asked> {
    Err(Asked::Offline(
        "this computer serves no Tilo API socket".to_owned(),
    ))
}

/// One frame of an event stream: an event, or the server saying it answers.
#[derive(Debug, PartialEq)]
enum Frame {
    Alive,
    Event { kind: String, data: Value },
}

/// An HTTP answer of server-sent events, read as its bytes arrive: its head, its body's chunks
/// when it is chunked, and the frames the body carries.
#[derive(Default)]
struct EventStream {
    /// Bytes not read into the body's text yet: the head until it ends, then the body's.
    raw: Vec<u8>,
    /// Once the head is read: whether the body comes in chunks.
    body: Option<bool>,
    /// The body's text not yet ended by a blank line.
    text: String,
}

impl EventStream {
    /// The frames `bytes` complete: the first says the stream answers, once its head is read.
    fn take(&mut self, bytes: &[u8]) -> Result<Vec<Frame>, Asked> {
        self.raw.extend_from_slice(bytes);
        let mut frames = Vec::new();
        let chunked = if let Some(chunked) = self.body {
            chunked
        } else {
            let Some(split) = self.raw.windows(4).position(|window| window == b"\r\n\r\n") else {
                return Ok(frames);
            };
            let head =
                String::from_utf8_lossy(self.raw.get(..split).unwrap_or_default()).into_owned();
            let status = head
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().nth(1))
                .and_then(|status| status.parse::<u16>().ok());
            if status != Some(200) {
                let rest = self.raw.get(split.saturating_add(4)..).unwrap_or_default();
                return Err(refusal(status, &String::from_utf8_lossy(rest)));
            }
            let chunked = head
                .to_ascii_lowercase()
                .contains("transfer-encoding: chunked");
            self.raw.drain(..split.saturating_add(4));
            self.body = Some(chunked);
            frames.push(Frame::Alive);
            chunked
        };
        if chunked {
            self.unchunk()?;
        } else {
            let raw = std::mem::take(&mut self.raw);
            self.text.push_str(&String::from_utf8_lossy(&raw));
        }
        while let Some(end) = self.text.find("\n\n") {
            let block: String = self.text.drain(..end.saturating_add(2)).collect();
            frames.extend(frame_of(&block));
        }
        Ok(frames)
    }

    /// Move each whole chunk of the body into its text.
    fn unchunk(&mut self) -> Result<(), Asked> {
        loop {
            let Some(end) = self.raw.windows(2).position(|window| window == b"\r\n") else {
                return Ok(());
            };
            let size = std::str::from_utf8(self.raw.get(..end).unwrap_or_default())
                .ok()
                .and_then(|line| usize::from_str_radix(line.split(';').next()?.trim(), 16).ok())
                .ok_or_else(|| Asked::Offline("an event stream's chunk has no size".to_owned()))?;
            let start = end.saturating_add(2);
            let after = start.saturating_add(size).saturating_add(2);
            if self.raw.len() < after {
                return Ok(());
            }
            let chunk = self
                .raw
                .get(start..start.saturating_add(size))
                .unwrap_or_default();
            self.text.push_str(&String::from_utf8_lossy(chunk));
            self.raw.drain(..after);
        }
    }
}

/// Why the API streamed no events: a refusal in its words, or that it does not answer now.
fn refusal(status: Option<u16>, body: &str) -> Asked {
    let answered: Value = serde_json::from_str(body).unwrap_or_default();
    let message = answered
        .pointer("/error/message")
        .and_then(Value::as_str)
        .map_or_else(
            || format!("the API streamed no events ({status:?}): {body}"),
            str::to_owned,
        );
    // As a call's answer: one the daemon could not take now is asked again ([`answer_http`]).
    let code = answered.pointer("/error/code").and_then(Value::as_str);
    if matches!(status, Some(503) | None)
        || matches!(code, Some("unavailable" | "not_ready" | "unanswered"))
    {
        return Asked::Offline(message);
    }
    Asked::Refused(message)
}

/// The frame a block of an event stream is: an event when it names one, the server saying it
/// answers when it is a comment alone.
fn frame_of(block: &str) -> Option<Frame> {
    let mut kind = None;
    let mut data = String::new();
    let mut comment = false;
    for line in block.lines() {
        if let Some(named) = line.strip_prefix("event:") {
            kind = Some(named.trim().to_owned());
        } else if let Some(line) = line.strip_prefix("data:") {
            if !data.is_empty() {
                data.push('\n');
            }
            data.push_str(line.strip_prefix(' ').unwrap_or(line));
        } else if line.starts_with(':') {
            comment = true;
        }
    }
    if kind.is_none() && data.is_empty() {
        return comment.then_some(Frame::Alive);
    }
    Some(Frame::Event {
        kind: kind.unwrap_or_else(|| "message".to_owned()),
        data: serde_json::from_str(&data).unwrap_or(Value::String(data)),
    })
}

/// A non-Unix computer has no login socket the person's session serves; the service reads its
/// accounts nowhere.
#[cfg(not(unix))]
fn post(_: &std::path::Path, _: &str, _: &str) -> Result<Value, Asked> {
    Err(Asked::Offline(
        "this computer serves no Tilo API socket".to_owned(),
    ))
}

/// What the API answered `reply`, read as the action's answer: its `result`, or why it refused.
fn answer_http(reply: &[u8]) -> Result<Value, Asked> {
    let split = reply
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| Asked::Offline("the API answered no HTTP reply".to_owned()))?;
    let head = String::from_utf8_lossy(reply.get(..split).unwrap_or_default()).into_owned();
    let status: u16 = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|status| status.parse().ok())
        .ok_or_else(|| Asked::Offline(format!("the API answered no status: {head}")))?;
    let lower = head.to_ascii_lowercase();
    let body = if lower.contains("transfer-encoding: chunked") {
        chunks(reply.get(split.saturating_add(4)..).unwrap_or_default())?
    } else if let Some(length) = lower
        .lines()
        .find_map(|line| line.strip_prefix("content-length:"))
        .and_then(|length| length.trim().parse::<usize>().ok())
    {
        reply
            .get(split.saturating_add(4)..)
            .and_then(|body| body.get(..length))
            .unwrap_or_default()
            .to_vec()
    } else {
        reply
            .get(split.saturating_add(4)..)
            .unwrap_or_default()
            .to_vec()
    };
    let answered: Value = serde_json::from_slice(&body)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&body).into_owned()));
    if (200..300).contains(&status) {
        if answered.get("status").and_then(Value::as_str) == Some("pending") {
            return Err(Asked::Offline("the daemon did not answer yet".to_owned()));
        }
        let mut answered = answered;
        return Ok(match answered.as_object_mut() {
            Some(fields) => fields
                .remove("result")
                .unwrap_or_else(|| Value::Object(Map::new())),
            None => Value::Object(Map::new()),
        });
    }
    let error = answered.get("error");
    let field = |name: &str| error.and_then(|error| error.get(name));
    let code = field("code").and_then(Value::as_str).unwrap_or("failed");
    let message = field("message").and_then(Value::as_str).map_or_else(
        || format!("the API refused the call with {status}: {answered}"),
        str::to_owned,
    );
    // A call the daemon could not take now is asked again, as one a workspace refused for not
    // being ready yet is: neither is the person's account's answer.
    if status == 503 || matches!(code, "unavailable" | "not_ready" | "unanswered") {
        return Err(Asked::Offline(message));
    }
    Err(Asked::Refused(message))
}

/// The body of a chunked answer.
fn chunks(mut body: &[u8]) -> Result<Vec<u8>, Asked> {
    let offline = |why: &str| Asked::Offline(why.to_owned());
    let mut whole = Vec::new();
    loop {
        let end = body
            .windows(2)
            .position(|window| window == b"\r\n")
            .ok_or_else(|| offline("a chunked answer ended early"))?;
        let size = std::str::from_utf8(body.get(..end).unwrap_or_default())
            .ok()
            .and_then(|line| usize::from_str_radix(line.split(';').next()?.trim(), 16).ok())
            .ok_or_else(|| offline("a chunked answer has no size"))?;
        body = body.get(end.saturating_add(2)..).unwrap_or_default();
        if size == 0 {
            return Ok(whole);
        }
        let (chunk, rest) = body
            .split_at_checked(size)
            .ok_or_else(|| offline("a chunked answer ended early"))?;
        whole.extend_from_slice(chunk);
        body = rest.strip_prefix(b"\r\n").unwrap_or(rest);
    }
}

/// What a call to the daemon answered, waited for as long as one call waits: its value, or why
/// there is none. What the daemon's own code asks of it in process reads its answer the same way.
///
/// # Errors
/// The daemon did not answer in time ([`Asked::Offline`]), or refused or failed the call.
pub fn answer(
    pending: tilo_actions::remote::Pending<
        Result<tilo_actions::remote::InvocationReceipt, ActionCallError>,
    >,
) -> Result<Value, Asked> {
    let receipt = pending
        .wait_timeout(ANSWER_WAIT)
        .ok()
        .flatten()
        .ok_or_else(|| Asked::Offline("the daemon did not answer".to_owned()))?
        .map_err(not_answered)?;
    match receipt.status {
        ReceiptStatus::Completed { output } => Ok(output.value.unwrap_or_default()),
        ReceiptStatus::Failed { error } => Err(Asked::Refused(error.message)),
        // A call the daemon could not take now is asked again, on a new connection, however it
        // was told: a connection opened before this computer had its person is told so once it
        // has one, and the connection made again reaches them.
        ReceiptStatus::Rejected { error } => Err(not_answered(error)),
        ReceiptStatus::Cancelled { .. } => Err(Asked::Refused("The call was stopped".to_owned())),
        ReceiptStatus::Accepted => Err(Asked::Offline("the daemon did not answer yet".to_owned())),
    }
}

/// Why a call was not answered: the daemon could not take it now ([`Asked::Offline`]), or refused
/// it.
fn not_answered(error: ActionCallError) -> Asked {
    match error {
        ActionCallError::Unavailable { reason } => Asked::Offline(reason),
        other => Asked::Refused(other.own_words()),
    }
}

/// The accounts and sign-ins the daemon of this computer tells.
pub struct SessionAccounts {
    inner: Arc<Inner>,
}

struct Inner {
    ask: Arc<dyn Ask>,
    /// The last accounts the daemon told, and the revision they are.
    latest: Mutex<Option<(u64, Vec<Held>)>>,
    /// The workspaces kept here when the daemon last told them: those whose events the watch
    /// follows.
    workspaces: Mutex<Vec<String>>,
}

impl SessionAccounts {
    /// The accounts the daemon at this computer's native endpoint tells.
    ///
    /// # Errors
    /// This computer's daemon socket is not known.
    pub fn new() -> Result<Self, String> {
        Ok(Self::over(Arc::new(Daemon::here()?)))
    }

    /// The accounts the daemon behind `ask` tells.
    #[must_use]
    pub fn over(ask: Arc<dyn Ask>) -> Self {
        Self {
            inner: Arc::new(Inner {
                ask,
                latest: Mutex::new(None),
                workspaces: Mutex::new(Vec::new()),
            }),
        }
    }
}

impl Inner {
    /// Ask for the accounts and keep what is told. Whether they changed since `after`.
    fn fetch(&self) -> Result<bool, Asked> {
        let listed: account::AccountWorkspaces = serde_json::from_value(self.ask.invoke(
            None,
            account::account_workspaces::list(),
            Map::new(),
        )?)
        .map_err(|error| Asked::Refused(format!("the account's workspace list: {error}")))?;
        let kept: Vec<String> = listed
            .workspaces
            .into_iter()
            .filter(|workspace| workspace.kept_here)
            .map(|workspace| workspace.id)
            .collect();
        self.workspaces.lock_recover().clone_from(&kept);
        let mut accounts = Vec::new();
        for workspace in kept {
            let listed = match self.ask.invoke(
                Some(&workspace),
                workspace_accounts::accounts::cloud_accounts(),
                Map::new(),
            ) {
                Ok(listed) => listed,
                // A workspace this device does not hold now, or does not let it read: the
                // others still mount.
                Err(Asked::Refused(_)) => continue,
                Err(offline) => return Err(offline),
            };
            accounts.extend(held_in(&workspace, &listed));
        }
        let revision = revision_of(&accounts);
        let mut latest = self.latest.lock_recover();
        let changed = latest.as_ref().is_none_or(|(held, _)| *held != revision);
        if changed {
            tracing::info!(
                accounts = accounts.len(),
                "the daemon told other file accounts"
            );
        }
        *latest = Some((revision, accounts));
        Ok(changed)
    }

    /// What the daemon last told of `account`.
    fn held<T>(&self, account: &AccountId, read: impl FnOnce(&Held) -> T) -> Option<T> {
        self.latest.lock_recover().as_ref().and_then(|(_, held)| {
            held.iter()
                .find(|held| held.account.id == *account)
                .map(read)
        })
    }

    fn workspace_of(&self, account: &AccountId) -> Option<String> {
        self.held(account, |held| held.workspace.clone())
    }
}

/// The file accounts `listed` holds for `workspace`.
fn held_in(workspace: &str, listed: &Value) -> Vec<Held> {
    listed
        .get("accounts")
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |accounts| {
            accounts
                .iter()
                .filter_map(|listed| {
                    let account: Account =
                        serde_json::from_value(listed.get("account")?.clone()).ok()?;
                    super::providers::is_file_account(&account).then(|| Held {
                        workspace: workspace.to_owned(),
                        signed_in: listed
                            .get("signedIn")
                            .and_then(Value::as_bool)
                            .unwrap_or_default(),
                        account,
                    })
                })
                .collect()
        })
}

/// The revision of `held`, as what changed when they are another.
fn revision_of(held: &[Held]) -> u64 {
    let mut hasher = DefaultHasher::new();
    for held in held {
        held.workspace.hash(&mut hasher);
        held.account.id.as_str().hash(&mut hasher);
        held.account.type_id.as_str().hash(&mut hasher);
        held.account.display_name.hash(&mut hasher);
        held.account.enabled.hash(&mut hasher);
        held.account.config.to_string().hash(&mut hasher);
        held.signed_in.hash(&mut hasher);
    }
    hasher.finish()
}

impl AccountSource for SessionAccounts {
    fn accounts(&self) -> Vec<Account> {
        // Read anew: a removal must not wait for the watch to tell it.
        if let Err(error) = self.inner.fetch() {
            tracing::info!(?error, "the daemon does not tell the file accounts now");
        }
        self.inner
            .latest
            .lock_recover()
            .as_ref()
            .map(|(_, held)| held.iter().map(|held| held.account.clone()).collect())
            .unwrap_or_default()
    }

    fn watch(&self, changed: Box<dyn Fn() + Send + Sync>) -> io::Result<AccountsWatch> {
        let watch = Arc::new(Watching {
            inner: Arc::clone(&self.inner),
            changed,
            stop: Arc::new(AtomicBool::new(false)),
            following: Mutex::new(Vec::new()),
        });
        let stop = Arc::clone(&watch.stop);
        spawn("cloud-accounts", move || watch.start())?;
        Ok(AccountsWatch { stop })
    }

    fn credential(&self, account: &Account) -> Arc<dyn CredentialSource> {
        let workspace = self.inner.workspace_of(&account.id);
        Arc::new(ProviderCredential {
            inner: Arc::clone(&self.inner),
            account: account.id.clone(),
            workspace,
            rejected: AtomicBool::new(false),
        })
    }

    fn report(&self, account: &AccountId, health: SyncHealth) {
        let Some(workspace) = self.inner.workspace_of(account) else {
            return;
        };
        let mut arguments = Map::new();
        arguments.insert("account".into(), Value::String(account.as_str().to_owned()));
        arguments.insert("health".into(), Value::String(health.word().to_owned()));
        arguments.insert("message".into(), Value::String(health.summary().to_owned()));
        let ask = workspace_accounts::accounts::report_sync();
        match self.inner.ask.invoke(Some(&workspace), ask, arguments) {
            Ok(_) => {}
            Err(error) => {
                tracing::info!(?error, "the daemon took no sync report of a file account");
            }
        }
    }

    fn signed_in(&self, account: &AccountId) -> bool {
        self.inner
            .held(account, |held| held.signed_in)
            .unwrap_or_default()
    }
}

/// The `name`d thread that runs `run`.
#[allow(
    clippy::disallowed_methods,
    reason = "the watch follows the daemon on threads of its own"
)]
fn spawn(name: &str, run: impl FnOnce() + Send + 'static) -> io::Result<()> {
    std::thread::Builder::new()
        .name(name.into())
        .spawn(run)
        .map(drop)
}

/// An [`AccountSource::watch`] going: the accounts are read again when a workspace kept here
/// tells they changed, never on a timer.
struct Watching {
    inner: Arc<Inner>,
    changed: Box<dyn Fn() + Send + Sync>,
    stop: Arc<AtomicBool>,
    /// The workspaces whose events a thread follows now.
    following: Mutex<Vec<String>>,
}

impl Watching {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// Read the accounts once the daemon tells them, then follow each workspace kept here.
    fn start(self: Arc<Self>) {
        while !self.stopped() {
            match self.read_again() {
                Ok(()) => return,
                Err(error) => {
                    tracing::info!(?error, "the daemon's file accounts are not told yet");
                    std::thread::sleep(REACH_AGAIN);
                }
            }
        }
    }

    /// Read the accounts, tell when they changed, and follow each workspace kept here that no
    /// thread follows yet.
    fn read_again(self: &Arc<Self>) -> Result<(), Asked> {
        if self.inner.fetch()? && !self.stopped() {
            (self.changed)();
        }
        let kept = self.inner.workspaces.lock_recover().clone();
        for workspace in kept {
            let mut following = self.following.lock_recover();
            if following.contains(&workspace) {
                continue;
            }
            following.push(workspace.clone());
            drop(following);
            let watch = Arc::clone(self);
            let followed = workspace.clone();
            if let Err(error) = spawn("cloud-accounts", move || watch.follow(&followed)) {
                tracing::warn!(?error, "no thread follows a workspace's accounts");
                self.following
                    .lock_recover()
                    .retain(|held| *held != workspace);
            }
        }
        Ok(())
    }

    /// Read the accounts again, saying so when the daemon does not tell them now.
    fn read_again_now(self: &Arc<Self>) {
        if let Err(error) = self.read_again() {
            tracing::info!(?error, "the daemon's file accounts are not told now");
        }
    }

    /// Follow `workspace`'s events for as long as it is kept here and the watch goes, reading
    /// the accounts again each time they change, and each time the stream answers again: what
    /// changed while it was not followed is read then.
    fn follow(self: Arc<Self>, workspace: &str) {
        let accounts = collab_types::workspace_document_id(accounts::person::AccountList::kind());
        while !self.stopped() {
            let mut answered = false;
            let followed = self.inner.ask.follow(workspace, &mut |event| {
                if self.stopped() {
                    return false;
                }
                match event {
                    None if !answered => {
                        answered = true;
                        self.read_again_now();
                    }
                    Some(("change", data))
                        if changes_record(data, accounts::person::ACCOUNTS_OWNER, &accounts) =>
                    {
                        self.read_again_now();
                    }
                    _ => {}
                }
                true
            });
            if self.stopped() {
                break;
            }
            match followed {
                // A workspace this device no longer keeps, or whose events it may not read:
                // its accounts are not followed.
                Err(Asked::Refused(error)) => {
                    tracing::info!(?error, "a workspace's events are not followed");
                    break;
                }
                Err(Asked::Offline(error)) => {
                    tracing::info!(?error, "a workspace's events are not told now");
                }
                Ok(()) => {}
            }
            std::thread::sleep(REACH_AGAIN);
            if !self
                .inner
                .workspaces
                .lock_recover()
                .iter()
                .any(|kept| kept == workspace)
            {
                break;
            }
        }
        self.following
            .lock_recover()
            .retain(|held| held != workspace);
    }
}

/// Whether the change event `data` changed the record `record` of `app`.
fn changes_record(data: &Value, app: &str, record: &str) -> bool {
    data.get("resources")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|resource| {
            resource.get("app").and_then(Value::as_str) == Some(app)
                && resource.get("record").and_then(Value::as_str) == Some(record)
        })
}

/// An account's sign-in, asked of the daemon each time the mount needs one, and kept in this
/// process's memory only until then.
struct ProviderCredential {
    inner: Arc<Inner>,
    account: AccountId,
    workspace: Option<String>,
    /// The mount refused the last sign-in: the daemon renews the grant once more.
    rejected: AtomicBool,
}

impl CredentialSource for ProviderCredential {
    fn credential(&self) -> cloud_source::Result<Credential> {
        let rejected = self.rejected.swap(false, Ordering::SeqCst);
        let asked = self.ask(rejected);
        match asked {
            Ok(value) => credential_of(&value),
            Err(Asked::Offline(error)) => {
                tracing::info!(
                    ?error,
                    "the daemon does not answer a file account's sign-in"
                );
                Err(cloud_source::Error::Offline)
            }
            Err(Asked::Refused(error)) => {
                tracing::info!(?error, "the daemon released no sign-in for a file account");
                Err(cloud_source::Error::Unauthorized)
            }
        }
    }

    fn rejected(&self) {
        self.rejected.store(true, Ordering::SeqCst);
    }
}

impl ProviderCredential {
    fn ask(&self, rejected: bool) -> Result<Value, Asked> {
        let Some(workspace) = self.workspace.clone() else {
            return Err(Asked::Refused(
                "That account is not one this device mounts".to_owned(),
            ));
        };
        let mut arguments = Map::new();
        arguments.insert(
            "account".into(),
            Value::String(self.account.as_str().to_owned()),
        );
        if rejected {
            arguments.insert("rejected".into(), Value::Bool(true));
        }
        self.inner.ask.invoke(
            Some(&workspace),
            workspace_accounts::accounts::cloud_credential(),
            arguments,
        )
    }
}

/// The credential the daemon answered, as a mount reads it.
fn credential_of(answered: &Value) -> cloud_source::Result<Credential> {
    let kind = answered
        .get("kind")
        .and_then(Value::as_str)
        .ok_or(cloud_source::Error::Unauthorized)?;
    let string = |name: &str| -> String {
        answered
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let expires = answered
        .get("expiresAtMs")
        .and_then(Value::as_u64)
        .and_then(|millis| std::time::UNIX_EPOCH.checked_add(Duration::from_millis(millis)));
    match kind {
        "basic" => Ok(Credential::Basic {
            username: string("username"),
            password: Zeroizing::new(string("secret")),
        }),
        "bearer" => Ok(Credential::Bearer {
            token: Zeroizing::new(string("secret")),
            expires,
        }),
        "session" => Ok(Credential::Session {
            headers: answered
                .get("headers")
                .and_then(Value::as_array)
                .map_or_else(Vec::new, |headers| {
                    headers
                        .iter()
                        .filter_map(|header| {
                            Some((
                                header.get("name")?.as_str()?.to_owned(),
                                Zeroizing::new(header.get("value")?.as_str()?.to_owned()),
                            ))
                        })
                        .collect()
                }),
            expires,
        }),
        _ => Err(cloud_source::Error::Unauthorized),
    }
}

#[cfg(test)]
mod tests {
    use super::{Asked, answer};
    use tilo_actions::InvocationId;
    use tilo_actions::remote::{ActionCallError, InvocationReceipt, Pending, ReceiptStatus};

    fn rejected(error: ActionCallError) -> Result<serde_json::Value, Asked> {
        answer(Pending::ready(Ok(InvocationReceipt {
            invocation: InvocationId::new(),
            status: ReceiptStatus::Rejected { error },
        })))
    }

    /// The request `stream` carries: its head, and the body its `Content-Length` announces. What
    /// the API's server reads, which never waits for the connection to close under it.
    #[cfg(unix)]
    fn read_request(stream: &mut std::os::unix::net::UnixStream) -> String {
        use std::io::Read as _;
        let mut bytes = Vec::new();
        let mut chunk = [0_u8; 4096];
        loop {
            let read = stream.read(&mut chunk).unwrap();
            if read == 0 {
                break;
            }
            bytes.extend_from_slice(&chunk[..read]);
            let Some(split) = bytes.windows(4).position(|window| window == b"\r\n\r\n") else {
                continue;
            };
            let head = String::from_utf8_lossy(&bytes[..split]).to_ascii_lowercase();
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .and_then(|length| length.trim().parse::<usize>().ok())
                .unwrap_or_default();
            if bytes.len() >= split.saturating_add(4).saturating_add(length) {
                break;
            }
        }
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// A call the daemon could not take now is asked again on a new connection, whether it was
    /// told so as the call's error or in its rejected receipt: a connection the daemon opened
    /// before this computer had its person is told so once it has one, in a receipt.
    #[test]
    fn a_call_the_daemon_could_not_take_now_is_asked_again() {
        let unavailable = rejected(ActionCallError::Unavailable {
            reason: "connect again".to_owned(),
        });
        assert!(
            matches!(unavailable, Err(Asked::Offline(ref reason)) if reason == "connect again"),
            "{unavailable:?}"
        );
        let refused = rejected(ActionCallError::Refused {
            reason: "not yours".to_owned(),
        });
        assert!(matches!(refused, Err(Asked::Refused(_))), "{refused:?}");
    }

    /// The service asks the person's account through Tilo's API at their login's socket, as the
    /// program the session handed over: an account's action is an HTTP request on the route its
    /// resource is published at, and its `result` is what the service reads.
    #[test]
    #[cfg(unix)]
    fn an_accounts_action_is_asked_at_the_api_its_resource_is_published_at() {
        use std::io::Write as _;
        use std::sync::Arc;

        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("api.sock");
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let answered = Arc::new(std::sync::Mutex::new(None));
        let seen = Arc::clone(&answered);
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let text = read_request(&mut stream);
            *seen.lock().unwrap() = Some(text);
            let body = r#"{"status":"ok","result":{"workspaces":[{"id":"w","kept_here":true}]}}"#;
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(reply.as_bytes()).unwrap();
        });

        let daemon = super::Daemon::at(socket);
        let target = super::account::account_workspaces::list();
        let answer = super::Ask::invoke(&daemon, None, target, serde_json::Map::new())
            .expect("the person's API answers");
        assert_eq!(answer["workspaces"][0]["id"], "w");
        let request = answered.lock().unwrap().clone().unwrap();
        assert!(
            request.starts_with("POST /v1/resources/account/workspaces/actions/list HTTP/1.1\r\n"),
            "{request}"
        );
    }

    /// A workspace's accounts are asked at the route its provider and resource name, and a
    /// refusal says what the daemon refused it with.
    #[test]
    #[cfg(unix)]
    fn a_workspaces_action_is_asked_at_its_providers_route_and_a_refusal_says_why() {
        use std::io::Write as _;

        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("api.sock");
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let (asked, request) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = asked.send(read_request(&mut stream));
            let body = r#"{"error":{"code":"failed","message":"no such account"}}"#;
            let reply = format!(
                "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(reply.as_bytes()).unwrap();
        });

        let daemon = super::Daemon::at(socket);
        let target = super::workspace_accounts::accounts::cloud_accounts();
        let refused = super::Ask::invoke(&daemon, Some("w1"), target, serde_json::Map::new());
        assert!(
            matches!(refused, Err(Asked::Refused(ref why)) if why == "no such account"),
            "{refused:?}"
        );
        let request = request.recv().unwrap();
        assert!(
            request.starts_with(
                "POST /v1/workspaces/w1/resources/tilo.accounts/accounts/actions/cloud-accounts \
                 HTTP/1.1\r\n"
            ),
            "{request}"
        );
    }

    /// An event stream is read as its bytes arrive, however they are cut: an answer in chunks,
    /// a chunk ending mid-frame, a keep-alive comment and an event of JSON.
    #[test]
    fn an_event_stream_is_read_as_its_bytes_arrive() {
        use super::{EventStream, Frame};
        use std::fmt::Write as _;
        let body = ": alive\n\nevent: change\ndata: {\"what\":\"edited\"}\n\n";
        let (first, second) = body.split_at(20);
        let mut answer = String::from(
            "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\
             transfer-encoding: chunked\r\n\r\n",
        );
        for piece in [first, second] {
            write!(answer, "{:x}\r\n{piece}\r\n", piece.len()).unwrap();
        }
        let mut stream = EventStream::default();
        let mut frames = Vec::new();
        for byte in answer.as_bytes().chunks(7) {
            frames.extend(stream.take(byte).unwrap());
        }
        assert_eq!(
            frames,
            [
                Frame::Alive,
                Frame::Alive,
                Frame::Event {
                    kind: "change".to_owned(),
                    data: serde_json::json!({"what": "edited"}),
                },
            ]
        );
    }

    /// The accounts a stand-in API answers, and the event streams it holds open.
    #[cfg(unix)]
    #[derive(Default)]
    struct Api {
        signed_in: std::sync::atomic::AtomicBool,
        asked: std::sync::atomic::AtomicUsize,
        streams: std::sync::Mutex<Vec<std::os::unix::net::UnixStream>>,
    }

    #[cfg(unix)]
    impl Api {
        fn serve(&self, mut stream: std::os::unix::net::UnixStream) {
            use std::io::Write as _;
            use std::sync::atomic::Ordering;
            let request = read_request(&mut stream);
            if request.starts_with("GET /v1/workspaces/w1/events ") {
                // Held before it answers: a change told once it answered reaches it.
                let mut streams = self.streams.lock().unwrap();
                stream
                    .write_all(
                        b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\
                          transfer-encoding: chunked\r\n\r\n",
                    )
                    .unwrap();
                streams.push(stream);
                return;
            }
            let result = if request.contains("/actions/cloud-accounts ") {
                let mut account = accounts::Account::new("files-1", "webdav");
                account.display_name = "Work files".into();
                account.config = serde_json::json!({
                    "server_url": "https://dav.example.test/",
                    "username": "ada",
                });
                let answer = serde_json::json!({"accounts": [{
                    "account": account,
                    "signedIn": self.signed_in.load(Ordering::SeqCst),
                }]});
                // Counted once answered: a sign-in after the count is not in this answer.
                self.asked.fetch_add(1, Ordering::SeqCst);
                answer
            } else {
                serde_json::json!({"hosts": [], "workspaces": [{
                    "id": "w1",
                    "name": "Work",
                    "labels": {},
                    "unattended": false,
                    "own": true,
                    "kept_here": true,
                }]})
            };
            let body = serde_json::json!({"status": "ok", "result": result}).to_string();
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(reply.as_bytes()).unwrap();
        }

        /// Tell every stream that `app`'s record `record` changed, as the workspace's feed does.
        fn changed(&self, app: &str, record: &str) {
            use std::io::Write as _;
            let data = serde_json::json!({
                "what": "edited",
                "resources": [{"path": "Settings", "app": app, "record": record}],
            });
            let frame = format!("event: change\ndata: {data}\n\n");
            for stream in self.streams.lock().unwrap().iter_mut() {
                stream
                    .write_all(format!("{:x}\r\n{frame}\r\n", frame.len()).as_bytes())
                    .unwrap();
            }
        }
    }

    /// A sign-in reaches the mounts when the workspace's events tell the accounts changed: the
    /// watch reads them when its stream answers and again for each change of the accounts, and
    /// a change of another record asks nothing. No timer asks in between.
    #[test]
    #[cfg(unix)]
    fn a_sign_in_told_on_the_workspaces_events_wakes_the_watch() {
        use super::AccountSource as _;
        use std::sync::Arc;
        use std::sync::atomic::Ordering;
        use std::time::Duration;

        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("api.sock");
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let api = Arc::new(Api::default());
        let serving = Arc::clone(&api);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let api = Arc::clone(&serving);
                std::thread::spawn(move || api.serve(stream.unwrap()));
            }
        });
        let source = super::SessionAccounts::over(Arc::new(super::Daemon::at(socket)));
        let (tell, told) = std::sync::mpsc::channel();
        let _watch = source
            .watch(Box::new(move || {
                let _ = tell.send(());
            }))
            .unwrap();
        let wait = Duration::from_secs(30);
        told.recv_timeout(wait)
            .expect("the accounts are read first");
        // The stream answers, and what changed before it did is read then.
        let started = std::time::Instant::now();
        while api.asked.load(Ordering::SeqCst) < 2 {
            assert!(started.elapsed() < wait, "the stream was never followed");
            std::thread::yield_now();
        }
        assert!(!source.signed_in(&accounts::AccountId::new("files-1")));

        // Another of Settings' records changing asks nothing.
        api.changed(accounts::person::ACCOUNTS_OWNER, "settings");
        // The person signs in: the accounts record changes, and the stream says so.
        api.signed_in.store(true, Ordering::SeqCst);
        let record = collab_types::workspace_document_id(accounts::person::AccountList::kind());
        api.changed(accounts::person::ACCOUNTS_OWNER, &record);
        told.recv_timeout(wait)
            .expect("the sign-in wakes the watch");
        assert!(source.signed_in(&accounts::AccountId::new("files-1")));
        assert_eq!(
            api.asked.load(Ordering::SeqCst),
            3,
            "the accounts were asked when the stream answered and when they changed, and only then"
        );
    }
}
