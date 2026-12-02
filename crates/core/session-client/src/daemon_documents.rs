//! The documents of the person's workspaces as the desktop reads and writes them: through the
//! device's daemon, which keeps the workspaces, on the shell link the daemon handed the desktop
//! when it started it ([`runtime_collab::wire::shell`]).
//!
//! The desktop keeps no copy of a workspace and none of its keys: a read is answered from
//! the daemon's copy, and a write is signed and sealed by the daemon as the device. A desktop the
//! daemon did not start has no link, and each of its asks is refused saying so.

#![cfg(unix)]

use std::sync::Arc;

use runtime_collab::ShellClient;
use runtime_collab::wire::shell::{DocumentWritten, ShellCall, ShellReply};
use tilo_actions::remote::{
    InvokeRequest, ReceiptStatus, RemoteActionFrame, RemoteActionMessage, ResourceReadRequest,
};
use tilo_peer_state::owner::WriteRefusal;
use tilo_peer_state::workspace_documents::{
    DeviceWrites, DocumentPort, DocumentRead, DocumentServing, DocumentWrite, DocumentWriting,
};

/// What a desktop the daemon did not start is told of each ask of its workspaces.
pub const NOT_STARTED_BY_THE_DAEMON: &str =
    "this desktop was not started by the device's daemon, which keeps the person's workspaces";

/// The shell link the daemon gave this process when it started it, or `handed`, the link it made
/// for a session a test runs in its own process, opened on `runtime`, and what resolves when that
/// link ends; or why there is none.
///
/// # Errors
/// The daemon did not start this process, or the descriptor it handed is no socket.
pub fn inherited_link(
    handed: Option<std::os::fd::OwnedFd>,
    runtime: &tokio::runtime::Handle,
) -> Result<(ShellClient, runtime_collab::ConnectionEnd), String> {
    let link = match handed {
        Some(link) => {
            let link = std::os::unix::net::UnixStream::from(link);
            link.set_nonblocking(true).map(|()| link)
        }
        None => return Err(NOT_STARTED_BY_THE_DAEMON.to_owned()),
    }
    .map_err(|error| format!("the link the device's daemon handed this desktop: {error}"))?;
    let _entered = runtime.enter();
    let link = tokio::net::UnixStream::from_std(link)
        .map_err(|error| format!("the link the device's daemon handed this desktop: {error}"))?;
    Ok(ShellClient::open(link, tilo_action_calls::serve))
}

/// What asking the daemon for a link with a one-use secret answered: the shell's link, or that
/// the secret admits a founding link, which is no shell's.
pub enum ShellLinkAnswer {
    /// The descriptor of the link the secret admits.
    Shell(std::os::fd::OwnedFd),
    /// The secret is the sign-in's founding one: this process may make or join this computer's
    /// person, and asks again for a person's link once it has.
    Founding,
}

/// Ask the daemon at `socket` for a link, handing `token` when the daemon started this session
/// with one: the same typed request a desktop makes when its link ended, made once to get the
/// first.
///
/// # Errors
/// The daemon did not answer, refused the token, or answered no link.
pub fn link_with(socket: &std::path::Path, token: Option<&str>) -> Result<ShellLinkAnswer, String> {
    use std::io::Write as _;
    let mut stream = tilo_socket::connect(socket)
        .map_err(|error| format!("this device's daemon at {}: {error}", socket.display()))?;
    // No read bound: the daemon answers a link once the person's services run, which a start
    // may take a while to reach, and the wait is the daemon's to give.
    let request = match token {
        Some(token) => serde_json::json!({"native": "shells#link", "token": token}),
        None => serde_json::json!({"native": "shells#link"}),
    }
    .to_string()
        + "\n";
    stream
        .write_all(request.as_bytes())
        .map_err(|error| format!("this device's daemon at {}: {error}", socket.display()))?;
    let (bytes, descriptors) = runtime_portal::fd_transport::recv_with_fds(&stream)
        .map_err(|error| format!("this device's daemon at {}: {error}", socket.display()))?;
    let answer: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|error| format!("this device's daemon answered unreadably: {error}"))?;
    if let Some(why) = answer.get("error").and_then(serde_json::Value::as_str) {
        return Err(format!(
            "this device's daemon refused the shell's link: {why}"
        ));
    }
    match descriptors.into_iter().next() {
        Some(link) => Ok(ShellLinkAnswer::Shell(link)),
        None if answer.get("founding").and_then(serde_json::Value::as_bool) == Some(true) => {
            Ok(ShellLinkAnswer::Founding)
        }
        None => Err(format!("this device's daemon answered no link: {answer}")),
    }
}

/// [`link_with`] with the one-use secret the daemon gave this session, answering the descriptor
/// of the shell's link.
///
/// # Errors
/// The daemon did not answer, refused the token, or answered no link — a founding link, which
/// is no shell's, among them.
pub fn link_from_token(
    socket: &std::path::Path,
    token: &str,
) -> Result<std::os::fd::OwnedFd, String> {
    match link_with(socket, Some(token))? {
        ShellLinkAnswer::Shell(link) => Ok(link),
        ShellLinkAnswer::Founding => Err(
            "this device's daemon answered the sign-in's founding link, not a shell's".to_owned(),
        ),
    }
}

/// How long a blocking ask may wait before it says where it waits from, and again each time it
/// waited as long once more.
const SLOW_ASK: std::time::Duration = std::time::Duration::from_secs(2);
/// How long a blocking ask waits for the daemon's answer before it fails, saying what it asked,
/// how long it waited, and whether the runtime that carries the link ever ran it: a daemon
/// answers a desktop's ask in milliseconds, so one that waits this long waits on something held.
pub const ASK_DEADLINE: std::time::Duration = std::time::Duration::from_secs(30);
/// What a blocking ask the daemon did not answer in time says first ([`ASK_DEADLINE`]): a caller
/// tells a daemon that did not answer apart from one that refused.
pub const DID_NOT_ANSWER: &str = "the device's daemon did not answer";
/// Why a blocking ask of `asking` failed after waiting `waited`: the daemon never answered it,
/// or, where the runtime that carries the link never `ran` it, that runtime's thread is held and
/// the daemon was never asked.
fn unanswered(asking: &str, waited: std::time::Duration, ran: bool) -> String {
    let seconds = waited.as_secs();
    let why = if ran {
        format!("{DID_NOT_ANSWER} it in {seconds} s")
    } else {
        format!(
            "the thread that carries the device daemon's link ran nothing for {seconds} s, so the \
             daemon was never asked"
        )
    };
    tracing::error!(asking = %asking, waited_s = seconds, ran, "{why}");
    format!("{why}: {asking}")
}

/// What a blocking ask made on the thread that carries the daemon's link is told: it could
/// never be answered.
pub const ASKED_ON_THE_LINK: &str =
    "a blocking ask of the device's daemon was made on the thread that carries its link";

std::thread_local! {
    /// Whether this thread is running a pass of the desktop session's loop.
    static ON_THE_LOOP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// This thread runs a pass of the desktop session's loop while it is held: every frame, every
/// answer on the session's control socket and every app's request waits for the pass, so what the
/// pass does never waits on the daemon ([`on_the_loop`]).
#[must_use = "the loop is marked only while the mark is held"]
pub struct OnTheLoop {
    was: bool,
    /// The mark is the thread's: it is never sent to another.
    _thread: std::marker::PhantomData<*const ()>,
}

impl OnTheLoop {
    /// Mark this thread as running a pass of the session's loop, until the mark is dropped.
    pub fn mark() -> Self {
        Self {
            was: ON_THE_LOOP.with(|on| on.replace(true)),
            _thread: std::marker::PhantomData,
        }
    }
}

impl Drop for OnTheLoop {
    fn drop(&mut self) {
        ON_THE_LOOP.with(|on| on.set(self.was));
    }
}

/// Whether this thread is running a pass of the desktop session's loop ([`OnTheLoop::mark`]): what
/// a caller asks before reading the daemon, so the loop follows a read instead of waiting for it.
#[must_use]
pub fn on_the_loop() -> bool {
    ON_THE_LOOP.with(std::cell::Cell::get)
}

/// How much of what a waiting ask asked it says.
const ASKING_SHOWN: usize = 200;

/// The start of `call`, as a wait says what it asked: written no further than it is shown, so a
/// call that carries a document costs no more than one that does not.
fn shown(call: &impl std::fmt::Debug) -> String {
    use std::fmt::Write as _;
    /// Takes what is written up to [`ASKING_SHOWN`] bytes, and refuses the rest.
    struct Start(String);
    impl std::fmt::Write for Start {
        fn write_str(&mut self, written: &str) -> std::fmt::Result {
            let room = ASKING_SHOWN.saturating_sub(self.0.len());
            let mut end = written.len().min(room);
            while !written.is_char_boundary(end) {
                end = end.saturating_sub(1);
            }
            self.0.push_str(written.get(..end).unwrap_or_default());
            if end < written.len() {
                return Err(std::fmt::Error);
            }
            Ok(())
        }
    }
    let mut start = Start(String::new());
    // A call longer than what is shown stops the writing there, and says it goes on.
    if write!(start, "{call:?}").is_err() {
        start.0.push('…');
    }
    start.0
}

/// The shell's connection to the device's daemon.
#[derive(Clone)]
pub struct DaemonShell {
    inner: Arc<Inner>,
}

struct Inner {
    /// The shell link, or why this desktop has none.
    link: Result<ShellClient, String>,
    /// What carries the connection's frames: a runtime with a worker of its own, never the thread
    /// a synchronous reader blocks.
    runtime: tokio::runtime::Handle,
    /// The one thread that drives [`Self::runtime`] when it has only one: a blocking ask made on
    /// it waits for frames only it could carry.
    driver: Arc<std::sync::OnceLock<std::thread::ThreadId>>,
    /// How long a blocking ask waits for the daemon's answer before it fails ([`ASK_DEADLINE`]).
    deadline: std::time::Duration,
    /// The person's presses waiting to be handed to the daemon, taken one at a time in the order
    /// they were pressed ([`serving_presses`]).
    presses: tokio::sync::mpsc::UnboundedSender<Press>,
}

/// One of the person's presses, waiting to be told to the daemon.
struct Press {
    window: u64,
    serial: u32,
    at: Option<tilo_actions::remote::asked::PressPoint>,
}

impl std::fmt::Debug for DaemonShell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DaemonShell")
            .field("linked", &self.inner.link.is_ok())
            .finish_non_exhaustive()
    }
}

impl DaemonShell {
    /// The shell's connection to the daemon over `link`, carried on `runtime`.
    #[must_use]
    pub fn new(link: Result<ShellClient, String>, runtime: tokio::runtime::Handle) -> Self {
        Self::answering_within(link, runtime, ASK_DEADLINE)
    }

    /// [`Self::new`], whose blocking asks give up on the daemon after `deadline` rather than
    /// [`ASK_DEADLINE`]: what a test of a daemon that does not answer waits for, in place of the
    /// half minute a person's desktop gives it.
    #[must_use]
    pub fn answering_within(
        link: Result<ShellClient, String>,
        runtime: tokio::runtime::Handle,
        deadline: std::time::Duration,
    ) -> Self {
        let driver = Arc::new(std::sync::OnceLock::new());
        if runtime.runtime_flavor() == tokio::runtime::RuntimeFlavor::CurrentThread {
            let noted = Arc::clone(&driver);
            runtime.spawn(async move {
                let _ = noted.set(std::thread::current().id());
            });
        }
        let (presses, waiting) = tokio::sync::mpsc::unbounded_channel();
        let inner = Arc::new(Inner {
            link,
            runtime,
            driver,
            deadline,
            presses,
        });
        inner
            .runtime
            .spawn(serving_presses(Arc::downgrade(&inner), waiting));
        Self { inner }
    }

    /// The shell link, or why this desktop has none: what its apps' connections are vouched for
    /// on. While the daemon is asked for a new link, this says so rather than waiting.
    pub fn link(&self) -> Result<ShellClient, String> {
        let link = self.inner.link.clone()?;
        match link.link_status() {
            runtime_collab::ShellLink::Linked => Ok(link),
            status => Err(reconnecting(&status)),
        }
    }

    /// Ask the daemon `call`.
    ///
    /// # Errors
    /// The desktop has no link, the daemon refused the call, or the link ended.
    pub async fn ask(&self, call: ShellCall) -> Result<ShellReply, String> {
        let inner = Arc::clone(&self.inner);
        self.inner
            .runtime
            .spawn(async move { inner.ask(call).await })
            .await
            .map_err(|_| "the daemon's connection stopped before it answered".to_owned())?
    }

    /// How long a blocking ask waits for the daemon's answer before it fails: what an ask made on
    /// the link instead gives up after, so a daemon that never answers costs the same wait
    /// whichever way the answer was asked for.
    #[must_use]
    pub fn deadline(&self) -> std::time::Duration {
        self.inner.deadline
    }

    /// [`Self::ask`] from a thread that is not the runtime's: what a synchronous reader waits
    /// with.
    ///
    /// # Errors
    /// As [`Self::ask`].
    pub fn ask_blocking(&self, call: ShellCall) -> Result<ShellReply, String> {
        // What the call asks, for a wait that has to say so: its kind and the start of its fields.
        let asking = shown(&call);
        self.blocking(&asking, move |inner| async move { inner.ask(call).await })
    }

    /// [`Self::act`] from a thread that is not the runtime's: what a synchronous reader waits
    /// with.
    ///
    /// # Errors
    /// As [`Self::act`].
    pub fn act_blocking(&self, call: ActionCall) -> Result<RemoteActionMessage, String> {
        let asking = shown(&call);
        self.blocking(&asking, move |inner| async move { inner.act(call).await })
    }

    /// Ask the device's one dispatch `call`, a frame as an app's connection carries it, as the
    /// person: the frame that answers it.
    ///
    /// # Errors
    /// The desktop has no link, the dispatch refused it, or the link ended.
    pub async fn act(&self, call: ActionCall) -> Result<RemoteActionMessage, String> {
        let inner = Arc::clone(&self.inner);
        self.inner
            .runtime
            .spawn(async move { inner.act(call).await })
            .await
            .map_err(|_| "the daemon's connection stopped before it answered".to_owned())?
    }

    /// `ask` run on the link's runtime, waited for here, saying `asking` while it waits long.
    fn blocking<T: Send + 'static, F: Future<Output = Result<T, String>> + Send + 'static>(
        &self,
        asking: &str,
        ask: impl FnOnce(Arc<Inner>) -> F,
    ) -> Result<T, String> {
        // The thread that carries the link's frames would wait for itself, and every other ask of
        // the desktop's after it: it is refused at once, saying where it was asked from.
        if self.inner.driver.get() == Some(&std::thread::current().id()) {
            tracing::error!(
                asking = %asking,
                from = ?std::backtrace::Backtrace::force_capture(),
                "a blocking ask of the device's daemon was made on the thread that carries its link"
            );
            return Err(ASKED_ON_THE_LINK.to_owned());
        }
        let (answered, answer) = std::sync::mpsc::sync_channel(1);
        let inner = Arc::clone(&self.inner);
        // Whether the runtime that carries the link ran the ask at all: one that never did is
        // held by something else, and the daemon was never asked.
        let ran = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let running = Arc::clone(&ran);
        let asked = ask(inner);
        self.inner.runtime.spawn(async move {
            running.store(true, std::sync::atomic::Ordering::Release);
            let _ = answered.send(asked.await);
        });
        let asked = tilo_clock::now();
        // A thread that waits here waits on the daemon: one that waits long says what it asked
        // and where it waits from while it still waits, so a wait that never ends is found too,
        // and a wait on the desktop's own loop is moved off it.
        let mut said = false;
        let answered = loop {
            match answer.recv_timeout(SLOW_ASK.min(self.inner.deadline)) {
                Ok(answered) => break answered,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    let waited = tilo_clock::now().saturating_duration_since(asked);
                    if waited >= self.inner.deadline {
                        return Err(unanswered(
                            asking,
                            waited,
                            ran.load(std::sync::atomic::Ordering::Acquire),
                        ));
                    }
                    tracing::warn!(
                        waited_ms = u64::try_from(waited.as_millis()).unwrap_or(u64::MAX),
                        thread = std::thread::current().name().unwrap_or("unnamed"),
                        asking = %asking,
                        from = ?std::backtrace::Backtrace::force_capture(),
                        "a blocking ask of the device's daemon is still waiting"
                    );
                    said = true;
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("the daemon's connection stopped before it answered".to_owned());
                }
            }
        };
        if said {
            let waited = tilo_clock::now().saturating_duration_since(asked);
            tracing::warn!(
                waited_ms = u64::try_from(waited.as_millis()).unwrap_or(u64::MAX),
                asking = %asking,
                "a blocking ask of the device's daemon was answered after a long wait"
            );
        }
        answered
    }

    /// What carries the connection's frames: where a follower of a read waits.
    #[must_use]
    pub fn runtime(&self) -> &tokio::runtime::Handle {
        &self.inner.runtime
    }

    /// Tell the daemon the person pressed in `window` (its tab id, as `device.Window.key` names
    /// it), at `at` in it where a pointer or a finger pressed, delivered with the input serial
    /// `serial` the compositor issued: a call an app's window makes that names it runs as the
    /// person, once, and a question it raises stands at `at`. Sent without waiting: a press the
    /// daemon hears late proves nothing, and the call it makes possible waits for it. Presses go
    /// over the link in the order they were pressed, each written and not waited for
    /// ([`serving_presses`]).
    pub fn press(
        &self,
        window: u64,
        serial: u32,
        at: Option<tilo_actions::remote::asked::PressPoint>,
    ) {
        if self
            .inner
            .presses
            .send(Press { window, serial, at })
            .is_err()
        {
            tracing::debug!(
                "the device's daemon was not told of the person's press: its connection stopped"
            );
        }
    }

    /// Ask the device's one dispatch `message` as the person, in `workspace` where it is an
    /// action of one of its resources: the readings a read answers, or the value an action
    /// answered, as JSON.
    ///
    /// # Errors
    /// As [`Self::ask`], or the dispatch refused it, saying why.
    pub async fn dispatch(
        &self,
        workspace: Option<&str>,
        message: &RemoteActionMessage,
    ) -> Result<serde_json::Value, String> {
        action_value(self.act(action_call(workspace, message)?).await?)
    }

    /// Run `request`, a typed action of a resource of `workspace`, as the person, saying where
    /// on this shell's screen they pressed it: what the daemon keeps as the question's
    /// `pressed` when the call waits for their yes.
    ///
    /// # Errors
    /// As [`Self::dispatch`]; a refusal says why.
    pub async fn invoke_pressed(
        &self,
        workspace: Option<&str>,
        request: InvokeRequest,
        pressed: runtime_collab::wire::shell::ShellPress,
    ) -> Result<serde_json::Value, String> {
        let call = ActionCall {
            workspace: workspace.map(str::to_owned),
            message: RemoteActionMessage::Invoke(request),
            pressed: Some(pressed),
        };
        action_value(self.act(call).await?)
    }

    /// Run `request`, a typed action of a resource of `workspace`, as the person, and answer its
    /// receipt as it stands: completed, accepted to wait for their yes, or refused. What a call
    /// the dispatch keeps as an asked record answers with, where [`Self::dispatch`] waits for it
    /// to settle.
    ///
    /// # Errors
    /// As [`Self::ask`], or the dispatch answered no receipt.
    pub async fn invoke_receipt(
        &self,
        workspace: Option<&str>,
        request: InvokeRequest,
    ) -> Result<tilo_actions::remote::InvocationReceipt, String> {
        let call = action_call(workspace, &RemoteActionMessage::Invoke(request))?;
        match self.act(call).await? {
            RemoteActionMessage::Receipt(receipt) => Ok(receipt),
            other => Err(format!("the dispatch answered something else: {other:?}")),
        }
    }

    /// [`Self::invoke_receipt`] from a thread that is not the runtime's.
    ///
    /// # Errors
    /// As [`Self::invoke_receipt`].
    pub fn invoke_receipt_blocking(
        &self,
        workspace: Option<&str>,
        request: InvokeRequest,
    ) -> Result<tilo_actions::remote::InvocationReceipt, String> {
        let call = action_call(workspace, &RemoteActionMessage::Invoke(request))?;
        match self.act_blocking(call)? {
            RemoteActionMessage::Receipt(receipt) => Ok(receipt),
            other => Err(format!("the dispatch answered something else: {other:?}")),
        }
    }

    /// How the invocation `invocation` stands, as the daemon's dispatch keeps its record of it:
    /// the record asks the provider the call went to, so an action answered before it ran (the
    /// person's write to their own workspace before this device holds it) says here once it was
    /// made, or why it could not be. The answer waits up to `wait_ms` for the invocation to
    /// settle, and holds no thread meanwhile. `None` for an invocation the daemon keeps none of,
    /// or one whose caller this connection is not.
    ///
    /// # Errors
    /// As [`Self::ask`], or the dispatch answered something else.
    pub async fn observe(
        &self,
        workspace: Option<&str>,
        invocation: tilo_actions::InvocationId,
        wait_ms: Option<u32>,
    ) -> Result<Option<tilo_actions::remote::InvocationState>, String> {
        let message = RemoteActionMessage::Observe {
            correlation: 0,
            invocation,
            wait_ms,
            seen: None,
        };
        let call = action_call(workspace, &message)?;
        match self.act(call).await? {
            RemoteActionMessage::Update { state, .. } => Ok(state),
            other => Err(format!("the dispatch answered something else: {other:?}")),
        }
    }

    /// The readings of `read`, as the device reads them for the person.
    ///
    /// # Errors
    /// As [`Self::dispatch`].
    pub async fn read(&self, read: ResourceReadRequest) -> Result<serde_json::Value, String> {
        self.dispatch(None, &read_message(read)).await
    }

    /// What the device says the person may do of `ask`'s actions, in `workspace`, which keeps
    /// them: now, or, once `ask` names the verdicts shown and a wait, when the grants change or
    /// the wait passes.
    ///
    /// # Errors
    /// As [`Self::dispatch`].
    pub async fn shown(
        &self,
        workspace: &str,
        ask: tilo_actions::shown::ShownAsk,
    ) -> Result<Vec<tilo_actions::shown::ActionDecision>, String> {
        let message = RemoteActionMessage::ShownActionsRequest {
            correlation: 0,
            actions: ask.actions,
            after: ask.after,
            wait_ms: ask.wait_ms,
        };
        serde_json::from_value(self.dispatch(Some(workspace), &message).await?)
            .map_err(|error| format!("the device's verdicts do not read: {error}"))
    }

    /// The documents the device took a write to after `after`, waited for until there is one,
    /// and the cursor to read on from; with no cursor, those after the link opened. Their
    /// writes are `None` when the daemon cannot read on from `after` (it restarted, or took more
    /// than it keeps told).
    ///
    /// # Errors
    /// As [`Self::ask`].
    pub async fn next_writes(
        &self,
        after: Option<runtime_collab::wire::shell::WritesCursor>,
    ) -> Result<runtime_collab::wire::shell::WritesPage, String> {
        match self.ask(ShellCall::Writes { after }).await? {
            ShellReply::Writes(writes) => Ok(writes),
            other => Err(unexpected(&other)),
        }
    }
}

/// Hand the person's presses to the daemon in the order they were pressed: the compositor issues
/// their serials in order, and the daemon decides a call naming a serial it has attested past, so
/// an earlier press may never arrive after a later one. Each is written to the link and not
/// waited for, so a daemon slow to answer one delays no later press; its answer is matched by the
/// call's id as it returns and dropped. The task holds the shell weakly: a desktop whose shell is
/// gone waits for nothing.
async fn serving_presses(
    inner: std::sync::Weak<Inner>,
    mut waiting: tokio::sync::mpsc::UnboundedReceiver<Press>,
) {
    while let Some(press) = waiting.recv().await {
        let Some(inner) = inner.upgrade() else {
            return;
        };
        let call = ShellCall::Press {
            window: press.window,
            serial: press.serial,
            at: press.at,
        };
        match inner.link.as_ref() {
            Ok(link) => link.tell(&call),
            Err(error) => {
                tracing::debug!(%error, "the device's daemon was not told of the person's press");
            }
        }
    }
}

impl Inner {
    async fn act(&self, call: ActionCall) -> Result<RemoteActionMessage, String> {
        let link = self.link.as_ref().map_err(Clone::clone)?;
        let mut frame = RemoteActionFrame::new(call.message);
        frame.workspace = call.workspace;
        if call.pressed.is_some() {
            frame = frame.named(tilo_actions::remote::Named {
                caller: None,
                pressed: call.pressed,
                typed: Vec::new(),
            });
        }
        match link.ask_frame(frame).await {
            Some(Ok(answer)) => Ok(answer),
            // The link ended under the ask: the session asks its daemon for another, and the ask
            // fails now saying so rather than waiting on a link that is gone.
            Some(Err(tilo_actions::remote::ActionCallError::Unanswered)) | None => {
                Err(reconnecting(&link.link_status()))
            }
            Some(Err(tilo_actions::remote::ActionCallError::Unavailable { .. }))
                if link.link_status() != runtime_collab::ShellLink::Linked =>
            {
                Err(reconnecting(&link.link_status()))
            }
            Some(Err(error)) => Err(error.to_string()),
        }
    }

    async fn ask(&self, call: ShellCall) -> Result<ShellReply, String> {
        #[cfg(any(test, feature = "test-support"))]
        holds::wait(&call).await?;
        let link = self.link.as_ref().map_err(Clone::clone)?;
        match link.call(call).await {
            Ok(reply) => Ok(reply),
            Err(runtime_portal::NotAvailable::Refused(reason)) => Err(reason),
            // The link ended under the ask: the session asks its daemon for another, and the ask
            // fails now saying so rather than waiting on a link that is gone.
            Err(runtime_portal::NotAvailable::ConnectionFailed(_)) => {
                Err(reconnecting(&link.link_status()))
            }
            Err(error) => Err(format!("the device's daemon: {error}")),
        }
    }
}

/// The daemon's answers a test holds back, and then lets through or fails: what a test of what a
/// session draws while one of its reads is on its way waits on.
#[cfg(any(test, feature = "test-support"))]
pub mod holds {
    use std::sync::{Arc, Mutex};

    use runtime_collab::wire::shell::ShellCall;
    use tilo_lock::MutexRecover as _;

    /// The answers this process holds, while a test's [`Hold`] stands.
    static HELD: Mutex<Option<Arc<Gate>>> = Mutex::new(None);

    struct Gate {
        /// What the hold answers: the calls it keeps back.
        matching: Box<dyn Fn(&ShellCall) -> bool + Send + Sync>,
        /// What the held calls are answered with: nothing while they wait, then the answer.
        verdict: tokio::sync::watch::Sender<Option<Result<(), String>>>,
        /// Kept open so the answer given before a call waits is still there when it does.
        _kept: tokio::sync::watch::Receiver<Option<Result<(), String>>>,
    }

    /// The daemon's answers to the calls a test names, held until it says how they end. Dropping
    /// it lets every held call through.
    #[must_use]
    pub struct Hold(Arc<Gate>);

    impl Hold {
        /// Let the held calls through to the daemon.
        pub fn release(&self) {
            let _ = self.0.verdict.send(Some(Ok(())));
        }

        /// Answer the held calls with `why` in place of the daemon's answer.
        pub fn fail(&self, why: &str) {
            let _ = self.0.verdict.send(Some(Err(why.to_owned())));
        }
    }

    impl Drop for Hold {
        fn drop(&mut self) {
            self.release();
            *HELD.lock_recover() = None;
        }
    }

    /// Hold the daemon's answers to the calls `matching` names, from now on, until the returned
    /// hold ends them.
    pub fn hold(matching: impl Fn(&ShellCall) -> bool + Send + Sync + 'static) -> Hold {
        let (verdict, kept) = tokio::sync::watch::channel(None);
        let gate = Arc::new(Gate {
            matching: Box::new(matching),
            verdict,
            _kept: kept,
        });
        *HELD.lock_recover() = Some(Arc::clone(&gate));
        Hold(gate)
    }

    /// Answer `call` where a hold keeps it back: the wait, then the answer the test gave.
    ///
    /// # Errors
    /// The words [`Hold::fail`] gave, once the test failed the call.
    pub(crate) async fn wait(call: &ShellCall) -> Result<(), String> {
        let Some(gate) = HELD.lock_recover().clone() else {
            return Ok(());
        };
        if !(gate.matching)(call) {
            return Ok(());
        }
        let mut verdict = gate.verdict.subscribe();
        loop {
            let answered = verdict.borrow().clone();
            if let Some(answered) = answered {
                return answered;
            }
            if verdict.changed().await.is_err() {
                return Ok(());
            }
        }
    }
}

/// What an ask made while the daemon is asked for a new link is told: legible, and saying the
/// desktop reaches its daemon again by itself.
fn reconnecting(status: &runtime_collab::ShellLink) -> String {
    match status {
        runtime_collab::ShellLink::Linked => RECONNECTING.to_owned(),
        runtime_collab::ShellLink::Reconnecting => {
            "the device's daemon is reconnecting: this desktop reaches it again by itself"
                .to_owned()
        }
        runtime_collab::ShellLink::Unreachable { why } => {
            format!("the device's daemon is not answering: {why}; this desktop keeps asking")
        }
    }
}

/// What the shell says while it asks its daemon for a new link.
pub const RECONNECTING: &str = "the device's daemon is reconnecting";

/// Whether `why`, what an ask failed with, is the daemon not being reached — a link reconnecting,
/// or a daemon that is not answering — rather than its refusing what was asked: a read that read
/// nothing is asked again, never answered as one the daemon refused.
#[must_use]
pub fn unreached(why: &str) -> bool {
    why.contains("reconnecting") || why.contains("is not answering")
}

/// A frame for the device's one dispatch, asked as the person in `workspace` where it is an
/// action of one of its resources: what [`DaemonShell::act`] carries.
#[derive(Clone, Debug)]
pub struct ActionCall {
    workspace: Option<String>,
    message: RemoteActionMessage,
    /// Where on this shell's screen the person pressed the call, when they did.
    pressed: Option<runtime_collab::wire::shell::ShellPress>,
}

/// `message` as the shell link carries it, in `workspace` where it is one of its resources': the
/// call a thread that cannot await asks the daemon with ([`DaemonShell::act_blocking`]), and the
/// async calls build for themselves.
///
/// # Errors
/// None: a frame always goes as it is. Kept fallible for the callers that build one beside other
/// fallible steps.
#[allow(
    clippy::unnecessary_wraps,
    reason = "every caller asks it beside the reads and writes that may fail"
)]
pub fn action_call(
    workspace: Option<&str>,
    message: &RemoteActionMessage,
) -> Result<ActionCall, String> {
    Ok(ActionCall {
        workspace: workspace.map(str::to_owned),
        message: message.clone(),
        pressed: None,
    })
}

/// The JSON the dispatch answered with: the readings of a read, or the value an action that
/// settled answered; or why it refused. A receipt keeps an action's value inside its output,
/// and what [`DaemonShell::dispatch`] and the calls on it answer is the value itself.
///
/// # Errors
/// The answer does not read, or the action did not settle.
pub fn action_value(message: RemoteActionMessage) -> Result<serde_json::Value, String> {
    match message {
        RemoteActionMessage::ResourceReading { result, .. } => {
            serde_json::from_str(&result.map_err(|error| error.to_string())?)
                .map_err(|error| format!("the dispatch's answer does not read: {error}"))
        }
        RemoteActionMessage::ShownActionsResponse { result, .. } => {
            serde_json::to_value(result.map_err(|error| error.to_string())?)
                .map_err(|error| format!("the dispatch's answer does not read: {error}"))
        }
        RemoteActionMessage::Receipt(receipt) => match receipt.status {
            ReceiptStatus::Completed { output } => Ok(output.value.unwrap_or_default()),
            ReceiptStatus::Rejected { error } => Err(error.to_string()),
            ReceiptStatus::Failed { error } => Err(error.message),
            status => Err(format!("the action did not settle: {status:?}")),
        },
        other => Err(format!("the dispatch answered something else: {other:?}")),
    }
}

/// The call that asks the daemon for the readings `read` answers.
///
/// # Errors
/// The message does not encode.
pub fn read_call(read: ResourceReadRequest) -> Result<ActionCall, String> {
    action_call(None, &read_message(read))
}

/// `read` as the dispatch takes it.
const fn read_message(read: ResourceReadRequest) -> RemoteActionMessage {
    RemoteActionMessage::ResourceRead {
        correlation: 0,
        on_behalf_of: None,
        read,
    }
}

/// A read of `app`'s `resource` of `workspace`, whole, as it stands now.
#[must_use]
pub fn whole(workspace: &str, app: &str, resource: &str) -> ResourceReadRequest {
    ResourceReadRequest {
        workspace: workspace.to_owned(),
        app: app.to_owned(),
        record: resource.to_owned(),
        joined: false,
        after: None,
        wait_ms: None,
        answer: tilo_actions::remote::ReadAnswer::Document,
    }
}

/// What one resource of `readings` is: its document whole, `Absent`, or `Pending` while it is on
/// its way. A reading a provider publishes at the route (`{"value"}`) is no document: a reader of
/// documents holds nothing of it, and it reads as `Absent` until a document is written there.
///
/// # Errors
/// The readings name no resource, or its document does not read.
pub fn document_read(readings: &serde_json::Value) -> Result<DocumentRead, String> {
    let resource = readings["records"]
        .get(0)
        .ok_or("the read answered no resource")?;
    if resource["absent"].as_bool() == Some(true) || resource.get("value").is_some() {
        return Ok(DocumentRead::Absent);
    }
    if resource["arriving"].as_bool() == Some(true) {
        return Ok(DocumentRead::Pending);
    }
    let bytes = resource["document"]
        .as_str()
        .ok_or("the read answered no document")
        .and_then(|hex| hex::decode(hex).map_err(|_| "a document's bytes do not read"))?;
    let mut doc = automerge::AutoCommit::load(&bytes)
        .map_err(|error| format!("a document does not read: {error}"))?;
    let heads = doc.get_heads().iter().map(|head| head.0).collect();
    let revision = readings["revision"].as_str().unwrap_or_default();
    let revision = hex::decode(revision)
        .ok()
        .and_then(|revision| <[u8; 32]>::try_from(revision).ok())
        .unwrap_or_else(|| *blake3::hash(revision.as_bytes()).as_bytes());
    Ok(DocumentRead::Whole {
        revision,
        heads,
        bytes,
        hint: None,
    })
}

fn unexpected(reply: &ShellReply) -> String {
    format!("the daemon answered something else: {reply:?}")
}

/// [`DocumentPort`] answered by the device's daemon.
#[derive(Clone, Debug)]
pub struct DaemonDocuments(pub DaemonShell);

impl DaemonDocuments {
    /// Whether the member whose device `certificate` names may read `app`'s `resource` of
    /// `workspace`, as the daemon decides it at the resource.
    ///
    /// # Errors
    /// The member may not, or the daemon did not answer.
    pub fn authorizes(
        &self,
        workspace: &str,
        app: &str,
        resource: &str,
        certificate: &tilo_user_identity::DeviceCert,
    ) -> Result<(), String> {
        let certificate = serde_json::to_string(certificate)
            .map_err(|error| format!("a certificate does not encode: {error}"))?;
        match self.0.ask_blocking(ShellCall::Authorizes {
            workspace: workspace.to_owned(),
            app: app.to_owned(),
            resource: resource.to_owned(),
            certificate,
        })? {
            ShellReply::Authorized(allowed) => allowed,
            other => Err(unexpected(&other)),
        }
    }
}

impl DocumentPort for DaemonDocuments {
    fn read(
        &self,
        workspace: &str,
        app: &str,
        resource: &str,
        since: Option<&[[u8; 32]]>,
    ) -> Result<DocumentRead, String> {
        // A read answers the document whole, whatever the reader holds of it already.
        let _ = since;
        let call = read_call(whole(workspace, app, resource))?;
        document_read(&action_value(self.0.act_blocking(call)?)?)
    }

    fn readable(&self, workspace: &str, app: &str, resource: &str) -> bool {
        let asked = self.0.ask_blocking(ShellCall::Readable {
            workspace: workspace.to_owned(),
            app: app.to_owned(),
            resource: resource.to_owned(),
        });
        answered_is(asked, resource)
    }

    fn listing(
        &self,
        workspace: &str,
    ) -> Result<Vec<tilo_actions::remote::ListedResource>, String> {
        // The daemon lists every resource the workspace publishes, and who is in it and the keys
        // it admitted are read from what it is, never stored: no document holds them, and a
        // reader that follows the documents would ask for one that is not there.
        let call = read_call(listing(workspace))?;
        let mut listed = tilo_actions::remote::ListedResource::read_listing(
            workspace,
            "",
            &action_value(self.0.act_blocking(call)?)?,
        );
        listed.retain(|listed| {
            ![
                tilo_actions::remote::PRESENCE,
                tilo_actions::remote::KEY_GRANTS,
            ]
            .contains(&listed.address.app.as_str())
        });
        Ok(listed)
    }

    fn holds(&self, workspace: &str, app: &str, resource: &str) -> bool {
        match self.read(workspace, app, resource, None) {
            Ok(read) => !matches!(read, DocumentRead::Absent),
            Err(error) => {
                tracing::warn!(resource, %error, "the daemon did not say");
                false
            }
        }
    }

    fn member_changes(
        &self,
        workspace: &str,
    ) -> Result<Vec<tilo_peer_state::workspace_documents::MemberChange>, String> {
        match self.0.ask_blocking(ShellCall::MemberChanges {
            workspace: workspace.to_owned(),
        })? {
            ShellReply::MemberChanges(changes) => Ok(changes?
                .into_iter()
                .map(
                    |change| tilo_peer_state::workspace_documents::MemberChange {
                        change: change.change,
                        message: change.message,
                        time: change.time,
                        subjects: change.subjects,
                    },
                )
                .collect()),
            other => Err(unexpected(&other)),
        }
    }

    fn workspaces(&self) -> Vec<String> {
        match self.0.ask_blocking(ShellCall::Workspaces) {
            Ok(ShellReply::Workspaces(workspaces)) => workspaces,
            Ok(other) => {
                tracing::warn!(answer = %unexpected(&other), "the device's workspaces did not read");
                Vec::new()
            }
            Err(error) => {
                tracing::warn!(%error, "the device's workspaces did not read");
                Vec::new()
            }
        }
    }
}

/// A read of every resource `workspace` holds, by its app and route.
#[must_use]
pub fn listing(workspace: &str) -> ResourceReadRequest {
    let mut listing = whole(workspace, "", "");
    listing.answer = tilo_actions::remote::ReadAnswer::Listing;
    listing
}

/// A yes or no the daemon answered about `resource`; no where it could not say.
fn answered_is(asked: Result<ShellReply, String>, resource: &str) -> bool {
    match asked {
        Ok(ShellReply::Is(is)) => is,
        Ok(other) => {
            tracing::warn!(resource, answer = %unexpected(&other), "the daemon did not say");
            false
        }
        Err(error) => {
            tracing::warn!(resource, %error, "the daemon did not say");
            false
        }
    }
}

/// The device's one search, as the daemon answers it for the person on the shell link: the same
/// index, and the same reads decided per record, that `tilo do`, an agent's `find` and every other
/// caller of the daemon search. The daemon answers the link's person: a caller here is who the
/// link was handed to.
#[derive(Clone, Debug)]
pub struct DaemonSearch(pub DaemonShell);

impl DaemonSearch {
    /// Ask the daemon's search `request`, and read what it answered.
    fn asked(
        &self,
        request: InvokeRequest,
    ) -> tilo_actions::remote::Pending<
        Result<serde_json::Value, tilo_actions::remote::ActionCallError>,
    > {
        let (answer, pending) = tilo_actions::remote::pending();
        let shell = self.0.clone();
        self.0.runtime().spawn(async move {
            let answered = shell
                .dispatch(None, &RemoteActionMessage::Invoke(request))
                .await
                .map_err(|reason| tilo_actions::remote::ActionCallError::Unavailable { reason });
            answer.complete(answered);
        });
        pending
    }
}

impl tilo_workspace_records::search::Answers for DaemonSearch {
    fn find(
        &self,
        caller: &tilo_actions::remote::Caller,
        needle: &str,
    ) -> tilo_actions::remote::Pending<
        Result<Vec<tilo_workspace_records::search::Found>, tilo_actions::remote::ActionCallError>,
    > {
        self.find_within(
            caller,
            needle,
            &tilo_workspace_records::search::Within::default(),
        )
    }

    fn find_within(
        &self,
        _caller: &tilo_actions::remote::Caller,
        needle: &str,
        within: &tilo_workspace_records::search::Within,
    ) -> tilo_actions::remote::Pending<
        Result<Vec<tilo_workspace_records::search::Found>, tilo_actions::remote::ActionCallError>,
    > {
        use tilo_workspace_records::search::{Found, SearchAction, request};
        let within = (!within.is_everything()).then(|| within.clone());
        let request = request(&SearchAction::Find {
            needle: needle.to_owned(),
            within,
        });
        self.asked(request)
            .map(|answer| answer.and_then(read::<Vec<Found>>))
    }

    fn pictures(
        &self,
        _caller: &tilo_actions::remote::Caller,
    ) -> tilo_actions::remote::Pending<
        Result<Vec<tilo_workspace_records::search::Picture>, tilo_actions::remote::ActionCallError>,
    > {
        use tilo_workspace_records::search::{Picture, SearchAction, request};
        self.asked(request(&SearchAction::Pictures))
            .map(|answer| answer.and_then(read::<Vec<Picture>>))
    }

    fn describe(
        &self,
        _caller: &tilo_actions::remote::Caller,
        description: tilo_workspace_records::search::Description,
    ) -> tilo_actions::remote::Pending<Result<(), tilo_actions::remote::ActionCallError>> {
        use tilo_workspace_records::search::{SearchAction, request};
        self.asked(request(&SearchAction::Describe { description }))
            .map(|answer| answer.map(|_| ()))
    }
}

/// What the search answered `value` as `T`.
fn read<T: serde::de::DeserializeOwned>(
    value: serde_json::Value,
) -> Result<T, tilo_actions::remote::ActionCallError> {
    serde_json::from_value(value).map_err(|error| {
        tilo_actions::remote::ActionCallError::Unavailable {
            reason: format!("the search's answer does not read: {error}"),
        }
    })
}

/// [`DeviceWrites`] the device's daemon signs and seals as the device.
#[derive(Clone, Debug)]
pub struct DaemonWrites(pub DaemonShell);

impl DeviceWrites for DaemonWrites {
    fn write(
        &self,
        workspace: &str,
        changes: &[u8],
        writing: DocumentWriting<'_>,
    ) -> DocumentWrite {
        let call = ShellCall::Write {
            workspace: workspace.to_owned(),
            app: writing.app.to_owned(),
            kind: writing.kind.map(str::to_owned),
            record: writing.record.to_owned(),
            changes: changes.to_vec(),
        };
        let shell = self.0.clone();
        Box::pin(async move {
            match shell.ask(call).await.map_err(WriteRefusal::Refused)? {
                ShellReply::Written(Ok(())) => Ok(()),
                ShellReply::Written(Err(refusal)) => {
                    Err(serde_json::from_str(&refusal).unwrap_or(WriteRefusal::Refused(refusal)))
                }
                other => Err(WriteRefusal::Refused(unexpected(&other))),
            }
        })
    }

    fn served(&self, workspace: &str, documents: &[(&str, &str)]) -> Option<DocumentServing> {
        let call = ShellCall::Served {
            workspace: workspace.to_owned(),
            documents: documents
                .iter()
                .map(|(app, document)| ((*app).to_owned(), (*document).to_owned()))
                .collect(),
        };
        // Whether the daemon has a serving device to ask is its answer; until it answered, this
        // waits as a wait on that device does.
        let shell = self.0.clone();
        Some(Box::pin(async move {
            match shell.ask(call).await? {
                ShellReply::Served(Some(served)) => served,
                // The daemon keeps the workspace itself: what it took is served.
                ShellReply::Served(None) => Ok(()),
                other => Err(unexpected(&other)),
            }
        }))
    }
}

/// The documents and writes of the device's daemon on the shell's `link`, carried on `runtime`.
#[must_use]
pub fn on_daemon(
    link: Result<ShellClient, String>,
    runtime: tokio::runtime::Handle,
) -> (
    Arc<collab_types::document_read::SharedPort>,
    Arc<dyn DeviceWrites>,
    DaemonShell,
) {
    on_shell(DaemonShell::new(link, runtime))
}

/// The documents and writes of the device's daemon on `shell`, and `shell` itself.
#[must_use]
pub fn on_shell(
    shell: DaemonShell,
) -> (
    Arc<collab_types::document_read::SharedPort>,
    Arc<dyn DeviceWrites>,
    DaemonShell,
) {
    (
        Arc::new(DaemonDocuments(shell.clone())),
        Arc::new(DaemonWrites(shell.clone())),
        shell,
    )
}

/// The receipts of the effects the desktop's own actions had, recorded by the device's daemon in
/// their workspaces as this device's: the desktop keeps no copy to record them in.
#[derive(Clone, Debug)]
pub struct DaemonReceipts(pub DaemonShell);

impl tilo_broker_core::workspace_commits::WorkspaceCommits for DaemonReceipts {
    fn projects_workspace(&self, workspace: tilo_desktop_model::WorkspaceId) -> bool {
        let workspace = workspace.to_string();
        let asked = self.0.ask_blocking(ShellCall::KeepsReceipts {
            workspace: workspace.clone(),
        });
        answered_is(asked, &workspace)
    }

    fn health(&self) -> Result<(), String> {
        self.0.link().map(drop)
    }

    fn effect(
        &self,
        workspace: String,
        redacted: Vec<u8>,
    ) -> tilo_broker_core::workspace_commits::EffectFuture {
        let shell = self.0.clone();
        Box::pin(async move {
            match shell
                .ask(ShellCall::Receipt {
                    workspace,
                    redacted,
                })
                .await?
            {
                ShellReply::Receipted(kept) => kept,
                other => Err(unexpected(&other)),
            }
        })
    }
}

/// Followers of the device's writes, told each document written as the daemon tells it.
#[derive(Clone)]
pub struct DaemonWritesFeed {
    told: tokio::sync::broadcast::Sender<DocumentWritten>,
    /// Held by every copy of the feed: while one is, a follower may still subscribe.
    kept: std::sync::Arc<()>,
}

/// How many writes a follower may fall behind by before it reads everything again.
const FOLLOWED_WRITES: usize = 256;

/// How long the feed waits before it asks a daemon that did not answer again.
const ASK_AGAIN: std::time::Duration = std::time::Duration::from_secs(1);

impl DaemonWritesFeed {
    /// Tell every follower of `shell`'s writes, for as long as the feed is followed: a follower
    /// is told each write whether or not anything still holds the feed it subscribed from.
    #[must_use]
    pub fn start(shell: &DaemonShell) -> Self {
        let (told, _) = tokio::sync::broadcast::channel(FOLLOWED_WRITES);
        let feed = Self {
            told: told.clone(),
            kept: std::sync::Arc::default(),
        };
        // A desktop with no link hears of no write: there is no daemon to tell it one.
        if shell.inner.link.is_err() {
            return feed;
        }
        let shell = shell.clone();
        let kept = std::sync::Arc::downgrade(&feed.kept);
        shell.inner.runtime.clone().spawn(async move {
            // Where the follow read up to: asked on from there on every link, so a link that ended
            // and came back to the same daemon misses no write, and one to a daemon that restarted
            // reads everything again.
            let mut after = None;
            loop {
                let answer = shell.next_writes(after).await;
                // Nobody follows the writes any more, and nobody can start to.
                if told.receiver_count() == 0 && kept.strong_count() == 0 {
                    return;
                }
                match answer {
                    Ok(page) => {
                        match page.writes {
                            // The first answer only says where the follow starts.
                            Some(writes) => {
                                for write in writes {
                                    let _ = told.send(write);
                                }
                            }
                            None => behind(&told),
                        }
                        after = Some(page.cursor);
                    }
                    // Asked again from where it read up to once the daemon answers.
                    Err(error) => {
                        tracing::warn!(%error, "the device's writes are not followed now");
                        tokio::time::sleep(ASK_AGAIN).await;
                    }
                }
            }
        });
        feed
    }

    /// Each document written from now on.
    #[must_use]
    pub fn follow(&self) -> tokio::sync::broadcast::Receiver<DocumentWritten> {
        self.told.subscribe()
    }
}

/// Every follower of `told` falls behind, and reads everything it follows again, as it does when
/// it missed writes on its own: the daemon took writes it did not tell.
fn behind(told: &tokio::sync::broadcast::Sender<DocumentWritten>) {
    for _ in 0..=FOLLOWED_WRITES {
        let _ = told.send(DocumentWritten {
            workspace: String::new(),
            app: String::new(),
            record: String::new(),
        });
    }
}

#[cfg(test)]
#[path = "daemon_documents_tests.rs"]
mod tests;
