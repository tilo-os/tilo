//! This process's connection to the device's daemon, when it runs one app's own instances.
//!
//! The process's sandbox holds its link and nothing else: no socket of the daemon's. The daemon
//! that started it hands it this line over the link (`ToProcess::Daemon`), and only when the
//! process runs one app's own instances, never a task's host or a page's window. It is the one
//! path from a tilolang app's process to the daemon, which serves it exactly as the connection of
//! a sandboxed app it started: as that app, bound to this process. A page session of another
//! person is handed a line that carries its web requests alone, made as that person's, and every
//! other call on it is refused. Its Rust host calls on it what
//! a sandboxed app calls on its held connection for itself: keeping and reading back its own
//! secrets, and the key the device holds for it. Nothing the app's tilolang code holds reaches
//! it, and no answer of it reaches that code.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use runtime_portal::process_link::Descriptor;
use serde_json::{Map, Value};
use tilo_action_line::LineClient;
use tilo_actions::remote::native_media::{Request as CallMediaRequest, Snapshot as CallSnapshot};
use tilo_actions::remote::{
    ActionCallError, ActionProvider as _, Caller, InvokeRequest, ReceiptStatus, RemoteActionTarget,
};

/// How long a call on the line is waited for before it is given up on.
const ANSWERED_WITHIN: Duration = Duration::from_secs(30);

/// What a process the daemon handed no line is told.
const NO_LINE: &str = "This process has no connection to your computer's daemon: only the \
                       process that runs an app's own instances is handed one";

fn line() -> &'static OnceLock<LineClient> {
    static LINE: OnceLock<LineClient> = OnceLock::new();
    &LINE
}

/// The hosts that asked to be woken before the daemon handed this process its line: the line
/// wakes them once it is kept ([`wake_with`]).
fn waiting_wakes() -> &'static std::sync::Mutex<Vec<std::sync::Weak<dyn Fn() + Send + Sync>>> {
    static WAKES: std::sync::Mutex<Vec<std::sync::Weak<dyn Fn() + Send + Sync>>> =
        std::sync::Mutex::new(Vec::new());
    &WAKES
}

/// Wake `wake`'s host whenever the daemon's line keeps something its next frame takes: another
/// member's caret, a word of the call. A host sleeps until something arrives, and without this
/// it would show another member's caret only once something else woke it. Held while the host
/// keeps `wake`.
pub fn wake_with(wake: &Arc<dyn Fn() + Send + Sync>) {
    if let Some(line) = line().get() {
        line.wake_on_kept(wake);
        return;
    }
    let mut waiting = waiting_wakes()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    waiting.push(Arc::downgrade(wake));
    // The line may have been kept meanwhile: hand it what waits, so nothing is missed.
    if let Some(line) = line().get() {
        for wake in waiting.drain(..).filter_map(|wake| wake.upgrade()) {
            line.wake_on_kept(&wake);
        }
    }
}

/// Keep `line`, the connection the daemon handed this process, for its Rust host's calls: the
/// first one handed, which the daemon sends once.
pub fn keep(line: Descriptor) {
    #[cfg(unix)]
    {
        let stream = std::os::unix::net::UnixStream::from(line);
        match LineClient::of_stream(stream) {
            Ok(client) => {
                // The shells the app opens run at the device, which carries them on this line.
                #[cfg(feature = "app-launch")]
                let shells = shells_over(client.clone());
                if self::line().set(client.clone()).is_err() {
                    tracing::warn!("the daemon handed this process a second line: it is dropped");
                    return;
                }
                let waiting = std::mem::take(
                    &mut *waiting_wakes()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner),
                );
                for wake in waiting.into_iter().filter_map(|wake| wake.upgrade()) {
                    client.wake_on_kept(&wake);
                }
                // The same line carries the device changes this process's Rust host asks for:
                // `app_cli`'s daemon calls go over it, as the call the work continues.
                tilo_action_line::keep_own(client);
                // The line is the one way this process reaches a secret: an app's store is the
                // device's vault, read and kept over it.
                tilo_secrets::keep_for_process(Arc::new(VaultSecrets));
                #[cfg(feature = "app-launch")]
                tilo_terminal::ops::shells_run_at(shells);
            }
            Err(error) => tracing::error!(%error, "the daemon's line does not read"),
        }
    }
    #[cfg(not(unix))]
    {
        drop(line);
        tracing::warn!("the daemon's line is not taken on this platform");
    }
}

/// Whether the daemon handed this process its line.
#[must_use]
pub fn held() -> bool {
    line().get().is_some()
}

/// Call `target` with `argument` on the daemon's line as this process's app, waiting for its
/// answer: the value it answered, or what refused it, in words a person reads.
///
/// # Errors
/// The process has no line, the daemon refused the call, or did not answer in time.
pub fn call(target: RemoteActionTarget, argument: Map<String, Value>) -> Result<Value, String> {
    ask(InvokeRequest::plain(target, argument))
}

/// Call the action at the settled address `address` (`so.tilo.notes/notes/n1#find`) with
/// `argument`: the daemon walks the address as an agent's call and the command line do, and
/// calls the target that walk finds. A call made while this process serves the invocation
/// `serving` continues it, decided as whoever asked for it; with none it is this process's app's
/// own.
///
/// # Errors
/// As [`call`], and an address the walk does not resolve.
pub fn call_at(
    address: &str,
    argument: Map<String, Value>,
    serving: Option<tilo_actions::InvocationId>,
) -> Result<Value, String> {
    let mut request = InvokeRequest::at_path(address, argument);
    request.on_behalf_of = serving;
    ask(request)
}

/// Ask `request` on the daemon's line, as this process's app, and read its receipt.
fn ask(request: InvokeRequest) -> Result<Value, String> {
    let line = line().get().ok_or_else(|| NO_LINE.to_owned())?;
    // The daemon knows the caller by the line: the call names nobody.
    let caller = Caller::local_person("");
    let said = |error: ActionCallError| match error {
        ActionCallError::Refused { reason } => reason,
        other => other.to_string(),
    };
    let answer = line
        .invoke(&caller, request)
        .wait_timeout(ANSWERED_WITHIN)
        .map_err(|_| "Your computer's daemon did not answer in time".to_owned())?
        .ok_or_else(|| "Your computer's daemon did not answer".to_owned())?
        .map_err(said)?;
    match answer.status {
        ReceiptStatus::Completed { output } => Ok(output.value.unwrap_or_default()),
        ReceiptStatus::Failed { error } => Err(error.message),
        ReceiptStatus::Rejected { error } => Err(said(error)),
        ReceiptStatus::Cancelled { .. } => Err("The call was stopped".to_owned()),
        ReceiptStatus::Accepted => Err("Your computer's daemon did not answer".to_owned()),
    }
}

/// One request on the web, as this process's Rust host asks the device to make it.
#[derive(Clone, Copy)]
pub struct Web<'a> {
    pub method: &'a str,
    pub url: &'a str,
    pub headers: &'a [(String, String)],
    pub body: &'a [u8],
    /// The most bytes of the reply's body read.
    pub most: usize,
    /// How long the request may take.
    pub wait: Duration,
}

/// What the device answered a web request with: the status and its reason phrase, the headers,
/// and as much of the body as was asked for, `whole` when that was all of it.
pub struct Fetched {
    pub status: u16,
    pub status_text: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub whole: bool,
}

/// How often a request on its way asks whether its caller stopped waiting.
const STOP_ASKED_EVERY: Duration = Duration::from_millis(100);

/// Have the device make `web` on the web as this process's app, under that app's network grant:
/// the one way this process reaches a server, since its sandbox holds no network. The body streams
/// in piece by piece; once `stopped` says so, or once more than [`Web::most`] bytes came, the
/// request is let go, which stops it at the device.
///
/// # Errors
/// The process has no line, the device refused the request (the app may not reach the network,
/// or not that host), the server was not reached or stopped answering, or the request took
/// longer than [`Web::wait`]: why, in words a person reads.
pub fn web(web: Web<'_>, stopped: &dyn Fn() -> bool) -> Result<Fetched, String> {
    use tilo_action_line::WebHeard;
    use tilo_actions::remote::api::{MAX_WEB_WAIT_MS, WebRequest};
    let line = line().get().ok_or_else(|| NO_LINE.to_owned())?;
    let wait_ms = u32::try_from(web.wait.as_millis())
        .unwrap_or(u32::MAX)
        .min(MAX_WEB_WAIT_MS);
    let reading = line
        .web_request(
            WebRequest {
                method: web.method.to_owned(),
                url: web.url.to_owned(),
                headers: web.headers.to_vec(),
                body: 0,
                most: web.most as u64,
                wait_ms,
            },
            web.body,
        )
        .map_err(|error| match error {
            ActionCallError::Refused { reason } | ActionCallError::Unavailable { reason } => reason,
            other => other.to_string(),
        })?;
    // The device bounds the request by its wait; this side gives it a little longer to say so.
    let until = std::time::Instant::now()
        .checked_add(web.wait.saturating_add(Duration::from_secs(5)))
        .ok_or("the request's time is out of range")?;
    let mut body = Vec::new();
    loop {
        if stopped() {
            return Err("The request was cancelled.".to_owned());
        }
        let left = until.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return Err(format!(
                "No answer within {} seconds.",
                web.wait.as_secs().max(1)
            ));
        }
        match reading.body.recv_timeout(left.min(STOP_ASKED_EVERY)) {
            Ok(WebHeard::Piece(piece)) => {
                body.extend_from_slice(&piece);
                if body.len() > web.most {
                    // Dropping the reading stops the request: nothing past this is read.
                    body.truncate(web.most);
                    return Ok(fetched(&reading.head, body, false));
                }
            }
            Ok(WebHeard::End(None)) => return Ok(fetched(&reading.head, body, true)),
            Ok(WebHeard::End(Some(failed))) => return Err(failed),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                return Err("Your computer's daemon stopped answering".to_owned());
            }
        }
    }
}

fn fetched(head: &tilo_actions::remote::api::WebHead, body: Vec<u8>, whole: bool) -> Fetched {
    Fetched {
        status: head.status,
        status_text: head.status_text.clone(),
        headers: head.headers.clone(),
        body,
        whole,
    }
}

/// The device's vault as this process's secret store, over the line it was handed: a secret is
/// kept with `vault#keep` under the purpose its key names, found again by that purpose
/// (`vault#find`) and read back by the reference that answers (`vault#release`), so this process
/// holds a secret no longer than the call that read it.
struct VaultSecrets;

impl tilo_secrets::SecretBackend for VaultSecrets {
    fn protection(&self) -> tilo_secrets::Protection {
        tilo_secrets::Protection::WorkspaceVault
    }

    fn get(
        &self,
        app: &str,
        key: &str,
    ) -> Result<Option<tilo_secrets::Secret>, tilo_secrets::SecretError> {
        use tilo_action_services::vault::{ItemRef, VAULT_FIND, VAULT_RELEASE, vault_target};
        #[derive(serde::Deserialize)]
        struct Found {
            reference: Option<ItemRef>,
        }
        #[derive(serde::Deserialize)]
        struct Released {
            secret: String,
        }
        let mut argument = Map::new();
        argument.insert("app".to_owned(), Value::String(app.to_owned()));
        argument.insert("purpose".to_owned(), Value::String(key.to_owned()));
        let found: Found = asked(
            call(vault_target(VAULT_FIND), argument),
            "the item a key names",
        )?;
        let Some(reference) = found.reference else {
            return Ok(None);
        };
        let released: Released = asked(
            call(reference.target(VAULT_RELEASE), Map::new()),
            "the secret the vault keeps",
        )?;
        Ok(Some(tilo_secrets::Secret::new(
            released.secret.into_bytes(),
        )))
    }

    fn put(
        &self,
        _app: &str,
        key: &str,
        value: &[u8],
        _label: &str,
    ) -> Result<(), tilo_secrets::SecretError> {
        use tilo_action_services::vault::{VAULT_KEEP, vault_target};
        let value = std::str::from_utf8(value).map_err(|_| {
            tilo_secrets::SecretError::Failed("a secret the vault keeps is text".to_owned())
        })?;
        let mut argument = Map::new();
        argument.insert("purpose".to_owned(), Value::String(key.to_owned()));
        argument.insert("value".to_owned(), Value::String(value.to_owned()));
        let _: Value = asked(
            call(vault_target(VAULT_KEEP), argument),
            "the item the secret is kept as",
        )?;
        Ok(())
    }

    fn delete(&self, _app: &str, _key: &str) -> Result<(), tilo_secrets::SecretError> {
        Err(tilo_secrets::SecretError::Failed(
            "a secret the vault keeps is forgotten in Passwords, not by the app that kept it"
                .to_owned(),
        ))
    }
}

/// What `answer` answered, read as `T`, or what refused it.
fn asked<T: serde::de::DeserializeOwned>(
    answer: Result<Value, String>,
    what: &str,
) -> Result<T, tilo_secrets::SecretError> {
    let value = answer.map_err(tilo_secrets::SecretError::Failed)?;
    serde_json::from_value(value).map_err(|error| {
        tilo_secrets::SecretError::Failed(format!("{what} could not be read: {error}"))
    })
}

/// The key the device holds for this process's app's own `purpose`
/// (`tilo.vault` `vault#device-key`).
///
/// # Errors
/// As [`call`], and an answer that holds no key.
pub fn device_key(purpose: &str) -> Result<[u8; 32], String> {
    use tilo_action_services::vault::{VAULT_DEVICE_KEY, vault_target};
    const NO_KEY: &str = "Your computer's daemon answered no key";
    let mut argument = Map::new();
    argument.insert("purpose".to_owned(), Value::String(purpose.to_owned()));
    let answered = call(vault_target(VAULT_DEVICE_KEY), argument)?;
    let digits = answered
        .get("key")
        .and_then(Value::as_str)
        .ok_or(NO_KEY)?
        .as_bytes();
    if digits.len() != 64 {
        return Err(NO_KEY.to_owned());
    }
    let mut bytes = [0_u8; 32];
    for (byte, pair) in bytes.iter_mut().zip(digits.chunks_exact(2)) {
        let text = std::str::from_utf8(pair).map_err(|_| NO_KEY.to_owned())?;
        *byte = u8::from_str_radix(text, 16).map_err(|_| NO_KEY.to_owned())?;
    }
    Ok(bytes)
}

/// Ask one command of the call this app's views take part in, without waiting for its answer.
/// The correlation it answers is what [`call_media_answers`] hands the answer back by, so a held
/// watch or picture collection never stops the frames this process runs.
///
/// # Errors
/// The process has no line, or it closed.
pub fn call_media_ask(request: CallMediaRequest) -> Result<u64, String> {
    line()
        .get()
        .ok_or_else(|| NO_LINE.to_owned())?
        .call_media_ask(request)
        .map_err(|error| error.own_words())
}

/// The answers to the call commands this process sent since the last time, each by the
/// correlation [`call_media_ask`] answered.
#[must_use]
pub fn call_media_answers() -> Vec<(u64, Result<CallSnapshot, ActionCallError>)> {
    line()
        .get()
        .map(LineClient::call_media_answers)
        .unwrap_or_default()
}

/// Say `said`, one word of this app's person in its workspace, on the daemon's line: the
/// device's live presence says it in the workspace's live session for this process's app, and
/// the workspace's other devices hear it.
///
/// # Errors
/// The process has no line, the device refused the word, or it did not answer in time.
pub fn say_presence(said: &collab_types::presence::Said) -> Result<(), String> {
    let line = line().get().ok_or_else(|| NO_LINE.to_owned())?;
    let said = serde_json::to_value(said).map_err(|error| error.to_string())?;
    line.say_presence(&said).map_err(|error| error.own_words())
}

/// What the device's live session heard in this process's workspace since the last look, oldest
/// first.
#[must_use]
pub fn presence_heard() -> Vec<collab_types::presence::Heard> {
    line()
        .get()
        .map(LineClient::presence_heard)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|heard| match serde_json::from_str(&heard) {
            Ok(heard) => Some(heard),
            Err(error) => {
                tracing::warn!(%error, "a presence word does not read");
                None
            }
        })
        .collect()
}

/// The shells an app's own process opens: the device opens each in its shell runtime, if the
/// app's signed manifest grants it shells, and carries it on this process's line. The process
/// never reaches the runtime itself.
#[cfg(feature = "app-launch")]
struct Shells(LineClient);

/// The shells an app's process opens at the device at the far end of `line`: what this process
/// opens once the daemon handed it its line.
#[cfg(feature = "app-launch")]
#[must_use]
pub fn shells_over(line: LineClient) -> std::sync::Arc<dyn tilo_terminal::ops::FarShells> {
    std::sync::Arc::new(Shells(line))
}

#[cfg(feature = "app-launch")]
impl tilo_terminal::ops::FarShells for Shells {
    fn open(
        &self,
        open: &tilo_terminal::ops::FarOpen<'_>,
    ) -> Result<tilo_terminal::FarSide, String> {
        use std::sync::{Arc, Mutex};
        use tilo_actions::remote::shell::ShellOpen;
        let line = self.0.clone();
        let (opened, heard) = line
            .open_shell(ShellOpen {
                target: open.target.clone(),
                cols: open.columns,
                rows: open.rows,
                agent: open.agent,
                command: open.program.to_vec(),
                relay_session: open.relay_session.map(str::to_owned),
                record: open.record.map(str::to_owned),
                commands: Some(open.commands.clone()),
            })
            .map_err(|error| match error {
                ActionCallError::Refused { reason } | ActionCallError::Unavailable { reason } => {
                    reason
                }
                other => other.to_string(),
            })?;
        let shell = opened.shell;
        let ended = Arc::new(Mutex::new(None));
        let (resizing, closing) = (line.clone(), line.clone());
        Ok(tilo_terminal::FarSide {
            writer: Box::new(Typed { line, shell }),
            reader: Box::new(Printed {
                heard,
                ended: Arc::clone(&ended),
                pending: Vec::new(),
                at: 0,
            }),
            resize: Box::new(move |cols, rows| {
                let _ = resizing.resize_shell(shell, cols, rows);
            }),
            close: Box::new(move || {
                let _ = closing.close_shell(shell);
            }),
            shell_name: opened.name,
            ended,
            relay_session: opened.relay_session,
            commands: opened.commands.then(|| open.commands.clone()),
        })
    }
}

/// What the grid types into a shell the device carries.
#[cfg(feature = "app-launch")]
struct Typed {
    line: LineClient,
    shell: u64,
}

#[cfg(feature = "app-launch")]
impl std::io::Write for Typed {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.line
            .type_into_shell(self.shell, bytes)
            .map_err(|error| {
                std::io::Error::new(std::io::ErrorKind::BrokenPipe, error.to_string())
            })?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// What a shell the device carries printed, until it ended: its end is told before its output
/// stops, so a lost one is never taken for a shell that exited.
#[cfg(feature = "app-launch")]
struct Printed {
    heard: std::sync::mpsc::Receiver<tilo_action_line::ShellHeard>,
    ended: std::sync::Arc<std::sync::Mutex<Option<tilo_terminal::SessionEnd>>>,
    pending: Vec<u8>,
    at: usize,
}

#[cfg(feature = "app-launch")]
impl std::io::Read for Printed {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        use tilo_action_line::ShellHeard;
        while self.at >= self.pending.len() {
            match self.heard.recv() {
                Ok(ShellHeard::Output(bytes)) => {
                    self.pending = bytes;
                    self.at = 0;
                }
                Ok(ShellHeard::Ended(report)) => {
                    if !report.is_empty() {
                        *self
                            .ended
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner) =
                            Some(tilo_terminal::SessionEnd::from_report(report.as_bytes()));
                    }
                    return Ok(0);
                }
                // Let go here: the session closed it.
                Err(_) => return Ok(0),
            }
        }
        let unread = self.pending.get(self.at..).unwrap_or_default();
        let taken = unread.len().min(buffer.len());
        for (to, from) in buffer.iter_mut().zip(unread) {
            *to = *from;
        }
        self.at = self.at.saturating_add(taken);
        Ok(taken)
    }
}
