//! The device's one dispatch as the person's shell reaches it over its link
//! ([`crate::wire::shell`]): [`ShellDispatch`] carries the shell's own calls to it as the person,
//! as the `tilo_actions::remote::RemoteActionFrame`s an app's connection carries.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, CataloguePage, CatalogueQuery, InvocationReceipt,
    InvocationState, InvokeRequest, MAX_REMOTE_WAIT, Pending, ReadAnswer, ReadsAnswer,
    ReceiptStatus, RemoteActionFrame, RemoteActionMessage, ResourceAddress, ResourceCopy,
    ResourceReadRequest, ResourceReads, ResourceWake, UpdateMark,
};
use tilo_actions::{ActionFailure, InvocationId};

use crate::ShellClient;

/// How long a look at where a call stands waits for the daemon's answer.
const LOOK: Duration = Duration::from_secs(10);

/// How long a wait for a call to move is held at the daemon before it answers as it stands.
fn held() -> Option<u32> {
    u32::try_from(MAX_REMOTE_WAIT.as_millis()).ok()
}

/// The device's one dispatch, as the shell's person: every call goes on the shell's link as the
/// frame it is, in the workspace its caller names. Cheap to clone.
#[derive(Clone)]
pub struct ShellDispatch(Arc<Inner>);

struct Inner {
    shell: ShellClient,
    runtime: tokio::runtime::Handle,
    /// The one thread that drives [`Self::runtime`] when it has only one: the thread every answer
    /// of the daemon arrives on, so a look that waits there for one waits for itself.
    driver: OnceLock<std::thread::ThreadId>,
    /// Where each call the daemon told of last stood, from its receipt or from a wait for it to
    /// move: what the look that follows reads, so a change costs one round trip, and a look made
    /// on the link's own thread (a wait's look after its wake, which runs where the wake arrived)
    /// is answered without the daemon.
    fresh: Mutex<Fresh>,
    next_correlation: AtomicU64,
}

/// What the daemon last said of each call a look has not read yet: where it stood, or `None` when
/// the daemon has no state of it for its caller, with the workspace it was asked in.
#[derive(Default)]
struct Fresh {
    told: HashMap<InvocationId, (Option<InvocationState>, Option<String>, u64)>,
    next: u64,
}

/// The most calls whose last word is kept unread: one a caller never looks at again goes once
/// this many newer ones were told.
const MAX_FRESH: usize = 4096;

impl Fresh {
    fn tell(
        &mut self,
        invocation: InvocationId,
        state: Option<InvocationState>,
        workspace: Option<String>,
    ) {
        if self.told.len() >= MAX_FRESH && !self.told.contains_key(&invocation) {
            let oldest = self
                .told
                .iter()
                .min_by_key(|(_, (_, _, order))| *order)
                .map(|(invocation, _)| *invocation);
            if let Some(oldest) = oldest {
                self.told.remove(&oldest);
            }
        }
        self.next = self.next.wrapping_add(1);
        self.told.insert(invocation, (state, workspace, self.next));
    }
}

impl ShellDispatch {
    pub(crate) fn new(shell: ShellClient) -> Self {
        let runtime = shell.runtime();
        let inner = Arc::new(Inner {
            runtime: runtime.clone(),
            shell,
            driver: OnceLock::new(),
            fresh: Mutex::default(),
            next_correlation: AtomicU64::new(1),
        });
        if runtime.runtime_flavor() == tokio::runtime::RuntimeFlavor::CurrentThread {
            let noted = Arc::clone(&inner);
            runtime.spawn(async move {
                let _ = noted.driver.set(std::thread::current().id());
            });
        }
        Self(inner)
    }

    /// Whether this thread drives the link's runtime: a wait here for the daemon's answer would
    /// stop the very thread that carries it, and every other ask of the desktop's behind it.
    fn on_the_link(&self) -> bool {
        self.0.driver.get() == Some(&std::thread::current().id())
    }

    /// Keep what the daemon said of `invocation`, asked in `workspace`, for the next look at it.
    fn tell(
        &self,
        invocation: InvocationId,
        state: Option<InvocationState>,
        workspace: Option<String>,
    ) {
        self.0
            .fresh
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .tell(invocation, state, workspace);
    }

    /// `message` asked of the daemon's dispatch in `workspace`, answered with the frame that
    /// answers it.
    async fn ask(
        shell: &ShellClient,
        workspace: Option<String>,
        message: RemoteActionMessage,
    ) -> Result<RemoteActionMessage, ActionCallError> {
        Self::ask_as(shell, workspace, None, message, (None, None)).await
    }

    /// [`Self::ask`], as `caller` ([`named`]) where it names one, with the shell's window when
    /// the person pressed the call there (`pressed`), and naming `press`, the compositor's serial
    /// of the person's press on the shell's own surfaces that made it, when one did.
    async fn ask_as(
        shell: &ShellClient,
        workspace: Option<String>,
        caller: Option<Box<tilo_actions::remote::KeptCaller>>,
        message: RemoteActionMessage,
        (pressed, press): (Option<crate::wire::shell::ShellPress>, Option<u32>),
    ) -> Result<RemoteActionMessage, ActionCallError> {
        let mut frame = RemoteActionFrame::new(message).pressed(press);
        frame.workspace = workspace;
        if caller.is_some() || pressed.is_some() {
            frame = frame.named(tilo_actions::remote::Named {
                caller,
                pressed,
                typed: Vec::new(),
            });
        }
        shell
            .ask_frame(frame)
            .await
            .unwrap_or(Err(ActionCallError::Unanswered))
    }

    /// The place a call the person's press on the shell's own surfaces made stands for: the
    /// shell's screen, beside the control the press answered where the session noted it.
    /// `None` for a call no press made, or one that is no invocation.
    fn pressed_on_shell(
        press: Option<u32>,
        message: &RemoteActionMessage,
    ) -> Option<crate::wire::shell::ShellPress> {
        let serial = press?;
        let RemoteActionMessage::Invoke(request) = message else {
            return None;
        };
        Some(crate::wire::shell::ShellPress {
            instance: crate::wire::shell::SHELL_SCREEN.to_owned(),
            resource: request.target.address.resource.clone(),
            at: None,
            control: tilo_actions::remote::press_points::of(serial),
        })
    }

    /// [`Self::ask`] on the dispatch's runtime, answered with what `answer` reads of its reply.
    fn asking<T: Send + 'static>(
        &self,
        caller: &Caller,
        message: RemoteActionMessage,
        answer: impl FnOnce(RemoteActionMessage) -> Result<T, ActionCallError> + Send + 'static,
    ) -> Pending<Result<T, ActionCallError>> {
        let (done, result) = tilo_actions::remote::pending();
        let shell = self.0.shell.clone();
        let workspace = caller.workspace().map(str::to_owned);
        let named = named(caller);
        // The person's own call, made now by their press on the shell's own surfaces, names it.
        let press = (named.is_none() && matches!(message, RemoteActionMessage::Invoke(_)))
            .then(tilo_actions::remote::press_points::handled)
            .flatten();
        let pressed = Self::pressed_on_shell(press, &message);
        self.0.runtime.spawn(async move {
            done.complete(
                Self::ask_as(&shell, workspace, named, message, (pressed, press))
                    .await
                    .and_then(answer),
            );
        });
        result
    }

    /// Invoke `request` in `workspace` and follow it until it ends: the value it answered, or
    /// how it failed, by its code and in its words.
    ///
    /// # Errors
    /// The action was refused, failed or was cancelled, or the daemon could not be asked.
    pub async fn settled(
        &self,
        workspace: Option<String>,
        request: InvokeRequest,
    ) -> Result<serde_json::Value, ActionFailure> {
        Self::settled_output(&self.0.shell, workspace, request, None)
            .await
            .map(|output| output.value.unwrap_or_default())
    }

    /// [`Self::settled`] on the dispatch's own runtime, for a caller that is not on one: what the
    /// action answered whole, told once it ended.
    #[must_use]
    pub fn follow(
        &self,
        workspace: Option<String>,
        request: InvokeRequest,
    ) -> Pending<Result<tilo_actions::ActionOutput, ActionFailure>> {
        let (done, result) = tilo_actions::remote::pending();
        let shell = self.0.shell.clone();
        // The person's own call, made now by their press on the shell's own surfaces, names it.
        let press = tilo_actions::remote::press_points::handled();
        self.0.runtime.spawn(async move {
            done.complete(Self::settled_output(&shell, workspace, request, press).await);
        });
        result
    }

    /// Every action the apps publish on the device's dispatch that the shell's person is offered in
    /// each of `workspaces`, as rows of each app's listing, read on the dispatch's own runtime: what
    /// the shell offers in its search and on an app's links, whether the app is open or closed. Each
    /// workspace is asked on its own, as the dispatch admits the person there; one that refuses
    /// (one this device is not admitted to yet) lists nothing, and the others still list theirs:
    /// the answer fails only when every workspace named refused, saying why the first did.
    #[must_use]
    pub fn app_actions(
        &self,
        workspaces: Vec<String>,
    ) -> Pending<Result<Vec<tilo_actions::remote::CatalogueRow>, String>> {
        let (done, result) = tilo_actions::remote::pending();
        let shell = self.0.shell.clone();
        self.0.runtime.spawn(async move {
            let mut rows = Vec::new();
            let mut refused = None;
            let mut answered = workspaces.is_empty();
            for workspace in workspaces {
                match Self::app_rows(&shell, &workspace).await {
                    Ok(listed) => {
                        answered = true;
                        rows.extend(listed);
                    }
                    Err(error) => {
                        refused.get_or_insert_with(|| format!("{workspace}: {error}"));
                    }
                }
            }
            done.complete(match refused {
                Some(error) if !answered => Err(error),
                _ => Ok(rows),
            });
        });
        result
    }

    async fn app_rows(
        shell: &ShellClient,
        workspace: &str,
    ) -> Result<Vec<tilo_actions::remote::CatalogueRow>, ActionCallError> {
        let publishers = CatalogueQuery {
            max_results: 0,
            ..CatalogueQuery::default()
        };
        let providers = Self::page(shell, workspace, publishers).await?.providers;
        let mut rows = Vec::new();
        for provider in providers {
            // An app's rows are listed by the address its actions are called at, whether it
            // is closed (its installed surface, offered under that provider) or running (the
            // surface its instance published, offered under the instance's peer, whether or not
            // it was opened on a record): a caller finds it by its app, and a call reaches the
            // instance running it.
            let (listed_in, app) =
                match tilo_actions::remote::application_provider(&provider.provider) {
                    Some((listed_in, app)) => (listed_in.to_owned(), app.to_owned()),
                    None if provider.live => (provider.workspace.clone(), provider.app_id.clone()),
                    // What a provider of the device's own publishes: no app's surface.
                    None => continue,
                };
            if listed_in.is_empty() || app.is_empty() {
                continue;
            }
            let listed_at = tilo_actions::remote::application_provider_token(&listed_in, &app);
            let mut query = CatalogueQuery {
                provider: Some(provider.provider.clone()),
                max_results: tilo_actions::remote::MAX_CATALOGUE_PAGE,
                ..CatalogueQuery::default()
            };
            loop {
                let page = Self::page(shell, workspace, query.clone()).await?;
                rows.extend(
                    tilo_actions::remote::expand(page.rows)
                        .into_iter()
                        .filter(|row| row.action.is_some())
                        .map(|mut row| {
                            row.provider.clone_from(&listed_at);
                            row
                        }),
                );
                if page.exhausted || page.next_cursor.is_empty() {
                    break;
                }
                query.revision = Some(page.revision);
                query.cursor = page.next_cursor;
            }
        }
        Ok(rows)
    }

    /// One page of the person's catalogue in `workspace`, asked of the daemon.
    async fn page(
        shell: &ShellClient,
        workspace: &str,
        query: CatalogueQuery,
    ) -> Result<CataloguePage, ActionCallError> {
        match Self::ask(
            shell,
            Some(workspace.to_owned()),
            RemoteActionMessage::CatalogueRequest {
                correlation: 0,
                query,
            },
        )
        .await?
        {
            RemoteActionMessage::CatalogueResponse { result, .. } => result,
            _ => Err(unexpected()),
        }
    }

    async fn settled_output(
        shell: &ShellClient,
        workspace: Option<String>,
        mut request: InvokeRequest,
        press: Option<u32>,
    ) -> Result<tilo_actions::ActionOutput, ActionFailure> {
        let invocation = request.invocation;
        request.wait_ms = held();
        let message = RemoteActionMessage::Invoke(request);
        let pressed = Self::pressed_on_shell(press, &message);
        let receipt = match Self::ask_as(shell, workspace.clone(), None, message, (pressed, press))
            .await
            .map_err(|error| refused(&error))?
        {
            RemoteActionMessage::Receipt(receipt) => receipt,
            other => {
                return Err(worded(
                    &unexpected(),
                    format!("the daemon answered an action with {other:?}"),
                ));
            }
        };
        let mut update = match receipt.status {
            ReceiptStatus::Accepted => tilo_actions::InvocationUpdate::Accepted { invocation },
            status => return settled(status),
        };
        loop {
            if !matches!(
                update,
                tilo_actions::InvocationUpdate::Accepted { .. }
                    | tilo_actions::InvocationUpdate::Progress { .. }
                    | tilo_actions::InvocationUpdate::Item { .. }
            ) {
                return finished(update);
            }
            let observe = RemoteActionMessage::Observe {
                correlation: 0,
                invocation,
                wait_ms: held(),
                seen: Some(UpdateMark::of(&update)),
            };
            update = match Self::ask(shell, workspace.clone(), observe)
                .await
                .map_err(|error| refused(&error))?
            {
                RemoteActionMessage::Update {
                    state: Some(state), ..
                } => state.update,
                RemoteActionMessage::Update { state: None, .. } => {
                    return Err(worded(
                        &ActionCallError::UnknownInvocation,
                        "the daemon lost the action",
                    ));
                }
                other => {
                    return Err(worded(
                        &unexpected(),
                        format!("the daemon answered a look with {other:?}"),
                    ));
                }
            };
        }
    }
}

/// What a receipt that ended at once comes to: its output, or its failure as the action
/// answered it, code and words, never flattened to the words alone.
///
/// # Errors
/// The action was refused, failed, was cancelled or did not finish.
#[allow(
    clippy::result_large_err,
    reason = "ActionFailure is the typed wire refusal returned at invocation boundaries"
)]
pub fn settled(status: ReceiptStatus) -> Result<tilo_actions::ActionOutput, ActionFailure> {
    match status {
        ReceiptStatus::Completed { output } => Ok(output),
        ReceiptStatus::Rejected { error } => Err(refused(&error)),
        ReceiptStatus::Failed { error } => Err(error),
        ReceiptStatus::Cancelled { message } => Err(cancelled(message)),
        ReceiptStatus::Accepted => Err(unfinished()),
    }
}

/// What a call that ended comes to, as [`settled`] reads a receipt.
///
/// # Errors
/// The action failed, was cancelled or did not finish.
#[allow(
    clippy::result_large_err,
    reason = "ActionFailure is the typed wire refusal returned at invocation boundaries"
)]
pub fn finished(
    update: tilo_actions::InvocationUpdate,
) -> Result<tilo_actions::ActionOutput, ActionFailure> {
    use tilo_actions::InvocationUpdate;
    match update {
        InvocationUpdate::Succeeded { output, .. } => Ok(output),
        InvocationUpdate::Failed { error, .. } => Err(error),
        InvocationUpdate::Cancelled { message, .. } => Err(cancelled(message)),
        InvocationUpdate::Accepted { .. }
        | InvocationUpdate::Progress { .. }
        | InvocationUpdate::Item { .. } => Err(unfinished()),
    }
}

/// A call the dispatch refused, or could not carry, as the failure its caller reads: the
/// refusal's own code and words.
#[must_use]
pub fn refused(error: &ActionCallError) -> ActionFailure {
    worded(error, error.to_string())
}

/// `error`'s code, said in `message`.
fn worded(error: &ActionCallError, message: impl Into<String>) -> ActionFailure {
    ActionFailure {
        code: error.code().to_owned(),
        message: message.into(),
        details: None,
        retryable: false,
    }
}

/// A call that was cancelled, saying why when it was told.
fn cancelled(message: Option<String>) -> ActionFailure {
    ActionFailure {
        code: "cancelled".to_owned(),
        message: message.unwrap_or_else(|| "the action was cancelled".to_owned()),
        details: None,
        retryable: false,
    }
}

/// A call that ended without finishing.
fn unfinished() -> ActionFailure {
    ActionFailure {
        code: "unfinished".to_owned(),
        message: "the action did not finish".to_owned(),
        details: None,
        retryable: true,
    }
}

fn unexpected() -> ActionCallError {
    ActionCallError::Unavailable {
        reason: "the daemon answered with something else".into(),
    }
}

/// The copy of the one record a reading answers, as [`ResourceCopy::readable`] writes it: its
/// value, `absent` for one the workspace holds none of, or one still arriving, which every
/// reader is told is unavailable.
fn copy_in(reading: &str) -> Result<ResourceCopy, ActionCallError> {
    let unavailable = |reason: &str| ActionCallError::Unavailable {
        reason: reason.to_owned(),
    };
    let reading: serde_json::Value = serde_json::from_str(reading)
        .map_err(|error| unavailable(&format!("the reading does not read: {error}")))?;
    let record = reading
        .get("records")
        .and_then(|records| records.get(0))
        .ok_or_else(|| unavailable("the reading names no record"))?;
    if record.get("arriving").and_then(serde_json::Value::as_bool) == Some(true) {
        return Err(unavailable("the record is still arriving"));
    }
    if record.get("absent").and_then(serde_json::Value::as_bool) == Some(true) {
        return Ok(ResourceCopy::Absent);
    }
    record.get("value").cloned().map_or_else(
        || Err(unavailable("the reading holds no value")),
        |value| Ok(ResourceCopy::reading(value, None)),
    )
}

/// Who the daemon decides a call as: `None` for the person the shell's link was made for (and for
/// the shell's own system work, which the link carries as that person), else the caller itself,
/// an app or an agent acting for them.
fn named(caller: &Caller) -> Option<Box<tilo_actions::remote::KeptCaller>> {
    let acting = caller.acting();
    let person = acting.is_person()
        && acting.app().is_none()
        && !caller.is_session_delegated()
        && !caller.is_foreign_device();
    (!person && !caller.is_system()).then(|| Box::new(caller.kept()))
}

/// A read or a change of a record outside its app, asked of the daemon, which holds the
/// workspaces and decides it there as the caller asking: the person, or an app or an agent acting
/// for them.
impl ResourceReads for ShellDispatch {
    /// Asked of the daemon as a read that answers only its decision, and followed as every call
    /// on the link is: the record's copy never crosses the link for it.
    fn may_read<'a>(
        &'a self,
        caller: &'a Caller,
        address: &'a tilo_actions::remote::ResourceAddress,
    ) -> tilo_actions::remote::ReadsAnswer<'a, ()> {
        let read = ResourceReadRequest {
            workspace: address.workspace.clone(),
            app: address.app.clone(),
            record: address.record.clone(),
            joined: false,
            after: None,
            wait_ms: None,
            answer: tilo_actions::remote::ReadAnswer::Decision,
        };
        let this = Arc::new(self.clone());
        Box::pin(async move {
            match this.answer_read(caller, 0, read).await {
                RemoteActionMessage::ResourceReading { result, .. } => result.map(|_| ()),
                _ => Err(unexpected()),
            }
        })
    }

    /// Asked of the daemon as a change's decision alone, as [`Self::may_read`] asks a read's: the
    /// record's copy never crosses the link for it.
    fn may_write<'a>(
        &'a self,
        caller: &'a Caller,
        address: &'a tilo_actions::remote::ResourceAddress,
    ) -> tilo_actions::remote::ReadsAnswer<'a, ()> {
        let read = ResourceReadRequest {
            workspace: address.workspace.clone(),
            app: address.app.clone(),
            record: address.record.clone(),
            joined: false,
            after: None,
            wait_ms: None,
            answer: tilo_actions::remote::ReadAnswer::WriteDecision,
        };
        let this = Arc::new(self.clone());
        Box::pin(async move {
            match this.answer_read(caller, 0, read).await {
                RemoteActionMessage::ResourceReading { result, .. } => match result {
                    // A decision answers `null`; a reader that read the record instead cannot
                    // say whether it may be changed, so its copy is no answer.
                    Ok(answer) if answer.trim() == "null" => Ok(()),
                    Ok(_) => Err(unexpected()),
                    Err(error) => Err(error),
                },
                _ => Err(unexpected()),
            }
        })
    }

    fn answer_read(
        self: Arc<Self>,
        caller: &Caller,
        correlation: u64,
        read: ResourceReadRequest,
    ) -> tilo_actions::remote::ReadingAnswer {
        let named = named(caller);
        let shell = self.0.shell.clone();
        let workspace = Some(read.workspace.clone());
        let message = RemoteActionMessage::ResourceRead {
            correlation,
            on_behalf_of: None,
            read,
        };
        Box::pin(async move {
            Self::ask_as(&shell, workspace, named, message, (None, None))
                .await
                .unwrap_or_else(|error| RemoteActionMessage::ResourceReading {
                    correlation,
                    result: Err(error),
                })
        })
    }

    /// A record read whole, asked of the daemon as [`Self::answer_read`] asks it: the copy the
    /// device's reader answers, its own invocations and the questions waiting on them among
    /// them, never its decision alone.
    fn read<'a>(
        &'a self,
        caller: &'a Caller,
        address: &'a ResourceAddress,
    ) -> ReadsAnswer<'a, ResourceCopy> {
        let read = ResourceReadRequest {
            workspace: address.workspace.clone(),
            app: address.app.clone(),
            record: address.record.clone(),
            joined: false,
            after: None,
            wait_ms: None,
            answer: ReadAnswer::Reading,
        };
        let this = Arc::new(self.clone());
        Box::pin(async move {
            match this.answer_read(caller, 0, read).await {
                RemoteActionMessage::ResourceReading { result, .. } => {
                    result.and_then(|reading| copy_in(&reading))
                }
                _ => Err(unexpected()),
            }
        })
    }

    /// A record read over this link answers now: the daemon knows when a record moves, but the
    /// link carries no word of it, so a reader waiting on a change is answered at its deadline
    /// rather than never reading the record at all.
    fn watch<'a>(
        &'a self,
        _: &'a Caller,
        _: &'a ResourceAddress,
        _: &'a ResourceWake,
    ) -> ReadsAnswer<'a, ()> {
        Box::pin(std::future::ready(Ok(())))
    }
}

impl ActionProvider for ShellDispatch {
    fn query(
        &self,
        caller: &Caller,
        query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        let correlation = self.0.next_correlation.fetch_add(1, Ordering::Relaxed);
        self.asking(
            caller,
            RemoteActionMessage::CatalogueRequest { correlation, query },
            |answer| match answer {
                RemoteActionMessage::CatalogueResponse { result, .. } => result,
                _ => Err(unexpected()),
            },
        )
    }

    fn invoke(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let this = self.clone();
        let workspace = caller.workspace().map(str::to_owned);
        self.asking(
            caller,
            RemoteActionMessage::Invoke(request),
            move |answer| match answer {
                RemoteActionMessage::Receipt(receipt) => match receipt.status {
                    ReceiptStatus::Rejected { error } => Err(error),
                    // A call taken up and still running is where its first look finds it: a wait
                    // for it to settle looks as soon as its receipt arrives, on the link's thread.
                    ReceiptStatus::Accepted => {
                        let invocation = receipt.invocation;
                        this.tell(
                            invocation,
                            Some(InvocationState::new(
                                invocation,
                                tilo_actions::InvocationUpdate::Accepted { invocation },
                            )),
                            workspace,
                        );
                        Ok(receipt)
                    }
                    _ => Ok(receipt),
                },
                _ => Err(unexpected()),
            },
        )
    }

    /// What the wait that just woke its caller brought back, else the daemon's answer now.
    fn observe(&self, caller: &Caller, id: &InvocationId) -> Option<InvocationState> {
        let workspace = caller.workspace().map(str::to_owned);
        let fresh = self
            .0
            .fresh
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .told
            .remove(id)
            .filter(|(_, of, _)| *of == workspace);
        if let Some((state, _, _)) = fresh {
            return state;
        }
        // The daemon's answer arrives on this very thread: waiting for it here would hold the
        // link, and every ask of the desktop's behind it, until the look gave up. Nothing told
        // of this call is known here, which is what the look says.
        if self.on_the_link() {
            tracing::error!(
                invocation = %id,
                from = ?std::backtrace::Backtrace::force_capture(),
                "a look at a call was made on the thread that carries the daemon's link, with \
                 nothing told of it yet"
            );
            return None;
        }
        let look = self.asking(
            caller,
            RemoteActionMessage::Observe {
                correlation: 0,
                invocation: *id,
                wait_ms: None,
                seen: None,
            },
            |answer| match answer {
                RemoteActionMessage::Update { state, .. } => Ok(state),
                _ => Err(unexpected()),
            },
        );
        match look.wait_timeout(LOOK) {
            Ok(Some(Ok(state))) => state,
            _ => None,
        }
    }

    /// The dispatch's next move: the person's part starts or stops serving the shell's calls, or
    /// a provider this shell serves is offered again. It resolves then, and at the bound the daemon
    /// holds the wait, as a waiter may not wait on a clock of its own.
    fn session_state_changed(&self, _caller: &Caller) -> Option<Pending<()>> {
        let dispatch = self.clone();
        let (done, changed) = tilo_actions::remote::pending();
        self.0.runtime.spawn(async move {
            let shell = dispatch.0.shell.clone();
            let Ok(now) = shell.dispatch_state(None, std::time::Duration::ZERO).await else {
                return;
            };
            if shell
                .dispatch_state(Some(now), MAX_REMOTE_WAIT)
                .await
                .is_ok()
            {
                done.complete(());
            }
        });
        Some(changed)
    }

    /// A wait the daemon holds until the call moves past where it was last seen.
    fn next_change(&self, caller: &Caller, id: &InvocationId) -> Option<Pending<()>> {
        let seen = self
            .0
            .fresh
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .told
            .get(id)
            .and_then(|(state, _, _)| state.as_ref())
            .map(|state| UpdateMark::of(&state.update));
        let this = self.clone();
        let (invocation, workspace) = (*id, caller.workspace().map(str::to_owned));
        let (changed, change) = tilo_actions::remote::pending();
        self.0.runtime.spawn(async move {
            let asked = Self::ask(
                &this.0.shell,
                workspace.clone(),
                RemoteActionMessage::Observe {
                    correlation: 0,
                    invocation,
                    wait_ms: held(),
                    seen,
                },
            )
            .await;
            // Whatever the daemon answered is what the look this wakes reads: that look runs on
            // this thread, where it cannot wait for the daemon.
            let state = match asked {
                Ok(RemoteActionMessage::Update { state, .. }) => state,
                Ok(_) => {
                    tracing::warn!(%invocation, "the daemon answered a wait for a call with something else");
                    None
                }
                Err(error) => {
                    tracing::warn!(%invocation, %error, "the daemon did not answer a wait for a call");
                    None
                }
            };
            this.tell(invocation, state, workspace);
            changed.complete(());
        });
        Some(change)
    }

    fn cancel(&self, caller: &Caller, id: &InvocationId) -> Pending<Result<(), ActionCallError>> {
        self.asking(
            caller,
            RemoteActionMessage::Cancel { invocation: *id },
            |answer| match answer {
                RemoteActionMessage::CancelResponse { result, .. } => result,
                _ => Err(unexpected()),
            },
        )
    }
}

#[cfg(test)]
#[path = "shell_dispatch_tests.rs"]
mod tests;
