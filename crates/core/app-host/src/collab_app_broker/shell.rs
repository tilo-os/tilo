//! A person's shell's link to the daemon ([`runtime_collab::wire::shell`]), served as one
//! action-wire connection both ways (`tilo_action_line::link`): the shell's own calls are
//! actions of [`SHELL_ACTIONS`], answered from the dispatch's [`ShellServices`] as the person it
//! admitted; every other frame it sends is asked of the device's one dispatch; and the providers
//! it serves there are called back on the same connection.

use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::rc::Rc;
use std::sync::Arc;
use tilo_person_services::PersonServices;

use runtime_collab::wire::shell::{
    SHELL_ACTIONS, SHELL_MAGIC, ShellCall, ShellMemberChange, ShellReply,
};
use tilo_action_line::link::{Answers, Link};
use tilo_actions::InvocationId;
use tilo_actions::remote::{
    ActionCallError, Caller, Completer, InvocationReceipt, InvokeArgument, ReceiptStatus,
    RemoteActionFrame, RemoteActionMessage, ResourceReadRequest,
};
use tilo_peer_state::workspace_documents::DocumentWriting;

use crate::services::{Caller as ServiceCaller, PublishedResources};
use crate::shell::{ShellCaller, ShellServices};

#[cfg(target_os = "linux")]
mod pages;

/// A connection the daemon's dispatch admitted as a person's shell.
#[derive(Clone)]
pub(super) struct Shell {
    pub(super) caller: ShellCaller,
    /// The seat the shell's link was made for: its account and process, as the kernel named them
    /// when the link was asked for. `None` for a link made for no seat.
    pub(super) seat: Option<u64>,
    pub(super) services: Arc<ShellServices>,
    /// The link itself: the descriptors the shell handed over on it (the connections of the apps
    /// it vouches for, and the processes they run in), and where the daemon hands the shell the
    /// open objects a call of the seat names.
    link: Link,
    /// Where a connection the shell hands over is served: the dispatch's own broker.
    broker: Rc<Broker>,
    /// The launches the device's launcher answered on this link whose process the shell has not
    /// reported yet: forgotten when the link ends ([`LinkLaunches`]).
    unstarted: Arc<std::sync::Mutex<Vec<u64>>>,
    /// Only this authenticated connection can release its window records.
    #[cfg(target_os = "linux")]
    pages: Rc<RefCell<pages::Pages>>,
    /// The providers the shell serves on the device's dispatch, by name, for as long as the link
    /// lasts.
    served: Rc<RefCell<HashMap<String, super::shell_served::Served>>>,
    /// The shell's own calls under way, by invocation: what its cancel of one ends.
    running: Rc<RefCell<HashMap<InvocationId, tokio::task::AbortHandle>>>,
    /// Where the device's writes stood when the link opened: what a follow that names no cursor
    /// reads on from, so no write taken after the link opened is missed.
    writes_from: runtime_collab::wire::shell::WritesCursor,
    /// Which of the daemon's shell links this is: what the presses its compositor attests are
    /// kept by ([`super::presses::PressLink`]), until it ends ([`LinkPresses`]).
    presses: u64,
}

impl Shell {
    /// How a call of the seat this shell serves hands it a file: queued on the link, ahead of
    /// the call that names it by the number answered.
    pub(super) fn hand_over(&self) -> tilo_workspace_service::workspaces::providers::HandOver {
        let link = self.link.clone();
        Arc::new(move |file: std::fs::File| link.hand(std::os::fd::OwnedFd::from(file)))
    }

    /// The descriptor the shell handed as `number`, taken.
    fn taken(&self, number: u32, what: &str) -> Result<std::os::fd::OwnedFd, String> {
        self.link
            .take(number)
            .ok_or_else(|| format!("the shell handed no {what} as descriptor {number}"))
    }
}

/// The broker a shell's handed connections are served by, on the dispatch's `LocalSet`.
pub(super) struct Broker {
    pub(super) state: Arc<super::AppBrokerState>,
    pub(super) directories: Rc<super::LocalActionDirectoryRegistry>,
}

/// One frame the shell sent, and where its answer goes.
type Asked = (RemoteActionFrame, Completer<RemoteActionMessage>);

/// Serve `stream`, which opened with the shell's marker, as the shell its link's secret was made
/// for; a connection whose secret is no link's is refused before its first call.
#[allow(
    clippy::future_not_send,
    reason = "a connection is served on the dispatch's LocalSet, as every other is"
)]
pub(super) async fn serve(
    mut stream: tilo_socket::tokio::Stream,
    services: Arc<ShellServices>,
    broker: Broker,
) -> Result<(), crate::BrokerError> {
    use runtime_collab::wire::shell::SHELL_SECRET_BYTES;
    use tokio::io::AsyncReadExt as _;
    let unread = |error: std::io::Error| {
        crate::BrokerError::failed(format!("a shell link's opening does not read: {error}"))
    };
    let mut marker = [0_u8; SHELL_MAGIC.len()];
    stream.read_exact(&mut marker).await.map_err(unread)?;
    let mut secret = [0_u8; SHELL_SECRET_BYTES];
    stream.read_exact(&mut secret).await.map_err(unread)?;
    let Some((caller, seat)) = services.links.take(&secret) else {
        tracing::warn!("refused a connection that named no shell link the daemon made");
        return Ok(());
    };
    let Some(_seat) = SeatLink::take(&services.links, seat) else {
        tracing::warn!("refused a second shell link for a seat that has one");
        return Ok(());
    };
    let unstarted = Arc::new(std::sync::Mutex::new(Vec::new()));
    let _launches = LinkLaunches {
        launcher: services.launcher.clone(),
        unstarted: Arc::clone(&unstarted),
    };
    // Held across the connection: a shell that ends says nothing of its person any more, and is
    // in no call.
    let speaking = services.speaking.clone();
    // Each frame the shell sends is answered here, on the dispatch's own thread: the link's
    // thread hands it over and writes the answer once it comes.
    let (frames, mut asked) = tokio::sync::mpsc::unbounded_channel::<Asked>();
    let answers: Answers = Arc::new(move |frame: RemoteActionFrame| {
        let (done, answer) = tilo_actions::remote::pending();
        if let Err(unsent) = frames.send((frame, done)) {
            let (frame, done) = unsent.0;
            if let Some(refused) = tilo_actions::remote::refuse(
                &frame.message,
                ActionCallError::Unavailable {
                    reason: "this shell's link to its daemon has ended".to_owned(),
                },
            ) {
                done.complete(refused);
            }
        }
        answer
    });
    let link = stream
        .into_std()
        .and_then(|stream| Link::answering(stream, answers, Box::new(|| {})))
        .map_err(|error| {
            crate::BrokerError::failed(format!("a shell link does not open: {error}"))
        })?;
    let writes_from = services.links.writes(|| (services.document_writes)()).now();
    // Declared after the seat's hold, so it is let go first: what the link's compositor attested
    // is forgotten before the seat takes the next session's link.
    let presses = LinkPresses::begin(Arc::clone(&broker.state));
    let shell = Shell {
        presses: presses.link,
        caller,
        seat,
        writes_from,
        services,
        link,
        broker: Rc::new(broker),
        unstarted,
        #[cfg(target_os = "linux")]
        pages: Rc::default(),
        served: Rc::default(),
        running: Rc::default(),
    };
    let mut answering = tokio::task::JoinSet::new();
    while let Some((frame, done)) = asked.recv().await {
        while answering.try_join_next().is_some() {}
        // The shell let go of one of its own calls: it ends here, and nothing answers it.
        if let RemoteActionMessage::Cancel { invocation } = &frame.message
            && let Some(running) = shell.running.borrow_mut().remove(invocation)
        {
            running.abort();
            done.complete(RemoteActionMessage::CancelResponse {
                invocation: *invocation,
                result: Ok(()),
            });
            continue;
        }
        let own = match &frame.message {
            RemoteActionMessage::Invoke(request) if request.target.provider == SHELL_ACTIONS => {
                Some(request.invocation)
            }
            _ => None,
        };
        let answered = answering.spawn_local(super::load::named(
            super::load::Running::ShellCall,
            answer_frame(shell.clone(), frame, done),
        ));
        if let Some(invocation) = own {
            shell.running.borrow_mut().insert(invocation, answered);
        }
    }
    // The link ended: what still runs for it stops, and its providers go, a call of one under
    // way failing.
    answering.abort_all();
    #[cfg(target_os = "linux")]
    shell.pages.borrow_mut().disconnect();
    for (_, served) in shell.served.borrow_mut().drain() {
        served.close();
    }
    if let Some(speaking) = &speaking {
        speaking.gone();
    }
    Ok(())
}

/// Answer `frame`, which the shell sent, into `done`: one of its own calls, or a frame for the
/// device's dispatch.
#[allow(
    clippy::future_not_send,
    reason = "a shell's frames are answered on the dispatch's LocalSet"
)]
async fn answer_frame(
    shell: Shell,
    frame: RemoteActionFrame,
    done: Completer<RemoteActionMessage>,
) {
    let answer = match frame.message {
        RemoteActionMessage::Invoke(request) if request.target.provider == SHELL_ACTIONS => {
            let invocation = request.invocation;
            let status = match own_call(&shell, request).await {
                Ok(output) => ReceiptStatus::Completed { output },
                Err(reason) => ReceiptStatus::Rejected {
                    error: ActionCallError::Refused { reason },
                },
            };
            shell.running.borrow_mut().remove(&invocation);
            RemoteActionMessage::Receipt(InvocationReceipt { invocation, status })
        }
        message => {
            let asked = message.clone();
            let named = frame.named.map(|named| *named).unwrap_or_default();
            let answered = dispatched(
                &shell,
                frame.workspace,
                (named.caller, named.pressed, frame.press),
                message,
            )
            .await;
            match answered {
                Ok(answer) => answer,
                Err(reason) => {
                    let Some(refused) = tilo_actions::remote::refuse(
                        &asked,
                        ActionCallError::Unavailable { reason },
                    ) else {
                        return;
                    };
                    refused
                }
            }
        }
    };
    done.complete(answer);
}

/// One of the shell's own calls ([`SHELL_ACTIONS`]), answered with what it replies.
#[allow(
    clippy::future_not_send,
    reason = "a shell's frames are answered on the dispatch's LocalSet"
)]
async fn own_call(
    shell: &Shell,
    request: tilo_actions::remote::InvokeRequest,
) -> Result<tilo_actions::ActionOutput, String> {
    let input = match request.argument {
        InvokeArgument::None => serde_json::Map::new(),
        InvokeArgument::Json(input) => input,
        InvokeArgument::Text(_) => {
            return Err("the shell's own calls take named input".to_owned());
        }
    };
    let call = runtime_collab::wire::shell::call_of(&request.target.address.action, input)?;
    // Counted as the broker counts every message it answers: which call held its thread.
    let kind = format!("shell {}", super::load::variant(&call));
    let reply = super::load::timed(
        kind,
        std::time::Duration::ZERO,
        Box::pin(answer(shell.clone(), call)),
    )
    .await?;
    Ok(tilo_actions::ActionOutput {
        value: Some(runtime_collab::wire::shell::reply_value(&reply)?),
        ..tilo_actions::ActionOutput::default()
    })
}

/// A frame the shell sent for the device's dispatch, in `workspace`: the person's own call, made
/// by the press it names on the shell's own surfaces (a palette's row, a menu's item, a
/// shortcut's key), runs as their act once the compositor's record of that press proves it, as a
/// window's press proves its app's call. A call for an app or an agent the shell names follows no
/// press of theirs.
#[allow(
    clippy::future_not_send,
    reason = "a shell's frames are answered on the dispatch's LocalSet"
)]
async fn dispatched(
    shell: &Shell,
    workspace: Option<String>,
    (named, pressed, press): (
        Option<Box<tilo_actions::remote::KeptCaller>>,
        Option<runtime_collab::wire::shell::ShellPress>,
        Option<u32>,
    ),
    message: RemoteActionMessage,
) -> Result<RemoteActionMessage, String> {
    if named.is_none()
        && let RemoteActionMessage::Invoke(request) = &message
    {
        shell
            .broker
            .state
            .shell_pressed((request.invocation, shell.caller.person), press)
            .await;
    }
    let asking = shown(format_args!("{message:?}"));
    let patience = if message.waits() {
        SLOW_CALL.saturating_add(tilo_actions::remote::MAX_REMOTE_WAIT)
    } else {
        SLOW_CALL
    };
    watched(
        Box::pin(dispatch(
            &shell.services,
            &shell.caller,
            workspace,
            named,
            pressed,
            message,
        )),
        asking,
        patience,
    )
    .await
}

/// The presses a shell link's compositor attested, which prove nothing once the link ends.
struct LinkPresses {
    state: Arc<super::AppBrokerState>,
    link: u64,
}

impl LinkPresses {
    /// A new shell link's presses, under a number no other link of this daemon has had.
    fn begin(state: Arc<super::AppBrokerState>) -> Self {
        static LINKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let link = LINKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        state.shell_link_opened(link);
        Self { state, link }
    }
}

impl Drop for LinkPresses {
    fn drop(&mut self) {
        self.state.shell_link_ended(self.link);
    }
}

/// A shell link's hold on its seat: the seat takes no new link until this one ends.
struct SeatLink {
    links: Arc<crate::shell::ShellLinks>,
    seat: Option<u64>,
}

/// The launches a shell's link was answered and never started, which the device's launcher
/// forgets once the link ends.
struct LinkLaunches {
    launcher: Option<Arc<dyn crate::shell::ShellLauncher>>,
    unstarted: Arc<std::sync::Mutex<Vec<u64>>>,
}

impl Drop for LinkLaunches {
    fn drop(&mut self) {
        let unstarted = std::mem::take(
            &mut *self
                .unstarted
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        if let Some(launcher) = &self.launcher
            && !unstarted.is_empty()
        {
            launcher.link_ended(&unstarted);
        }
    }
}

impl SeatLink {
    /// The hold of a link made for `seat` on it: `None` while another link holds it. A seat has
    /// one shell, so two shells never act as one person; the link that took the seat lets it go
    /// when it ends.
    fn take(links: &Arc<crate::shell::ShellLinks>, seat: Option<u64>) -> Option<Self> {
        if let Some(seat) = seat
            && !links.began(seat)
        {
            return None;
        }
        Some(Self {
            links: Arc::clone(links),
            seat,
        })
    }
}

impl Drop for SeatLink {
    fn drop(&mut self) {
        if let Some(seat) = self.seat {
            self.links.ended(seat);
        }
    }
}

/// A hand-over to the device's tilolang processes for `shell`: the secret admits the account of
/// the seat its link was made for, which the kernel named when the link was asked for on the
/// native endpoint. The hand-over is made there, and admitted by the account the kernel names for
/// that connection.
fn hand_over(shell: &Shell) -> Result<ShellReply, String> {
    if !shell.services.links.serves_processes() {
        return Err("no tilolang process can start on this device".to_owned());
    }
    let seat = shell
        .seat
        .ok_or("this shell link was made for no seat, so no account hands its processes over")?;
    Ok(ShellReply::Processes {
        socket: shell.services.socket.clone(),
        secret: shell.services.links.processes(seat),
    })
}

/// One MCP request of the agent a step lands under, answered by the session the device runs it
/// in: the key and the workspace's admission are the device's, the step and its files the
/// person's ([`runtime_collab::wire::shell::ShellCall::Agent`]).
fn agent_mcp(
    shell: &Shell,
    asked: runtime_collab::wire::shell::AgentMcp,
) -> impl Future<Output = Result<ShellReply, String>> + Send {
    // What answers is found here, so the future carries only what it may: the shell itself holds
    // the broker's own handle, which no thread but its own may send.
    let sessions = shell.services.agent_sessions.clone();
    async move {
        let sessions = sessions.ok_or("this device runs no agent's session")?;
        Ok(ShellReply::Agent(
            sessions
                .exchange(asked.workspace, asked.agent, asked.request)
                .await,
        ))
    }
}

/// An app's connection a shell handed over and vouched for by the ticket of a launch the daemon
/// recorded ([`ShellCall::Vouch`]), with the process it pinned: served as that launch, as one the
/// daemon started itself would be.
struct Handed {
    ticket: u64,
    launch: crate::shell::AdmittedLaunch,
    question_window: Option<u64>,
    process: super::app_process::PeerProcess,
}

impl Handed {
    /// Admit a shell's handoff against the launch its ticket names. A window of the
    /// same process can have a question of its own without adding any caller authority.
    fn from_seat(
        shell: &Shell,
        vouch: runtime_collab::wire::shell::VouchedApp,
    ) -> Result<Self, String> {
        let task = shell.taken(vouch.process, "app process")?;
        // Admitted from the daemon's own record of the launch alone: a ticket it holds no
        // running launch for admits nothing.
        let launch = launcher(&shell.services)?
            .admitted(vouch.ticket)
            .ok_or_else(|| format!("no launch with ticket {} runs here", vouch.ticket))?;
        // Only the authenticated seat can hand over this hint. It never changes the
        // window in the daemon's launch, including for an input serial or a grant.
        let question_window = match vouch.question_window {
            Some(window)
                if window.instance != 0
                    && !launch.windowless
                    && window.app == launch.app
                    && window.workspace == launch.workspace
                    && tilo_desktop_model::window_share::page_window(&launch.app) =>
            {
                Some(window.instance)
            }
            Some(_) => {
                return Err("the question's window does not belong to this launch".to_owned());
            }
            None => None,
        };
        let process = super::app_process::PeerProcess::handed(task, None)
            .ok_or("the app the shell vouched for has ended")?;
        Ok(Handed {
            ticket: vouch.ticket,
            launch,
            question_window,
            process,
        })
    }

    /// What the daemon's record of the launch establishes about the connection: the app's
    /// process, and the launch its open is tied back to.
    fn admitted(self) -> Result<super::socket::AuthenticatedHandoff, String> {
        let Self {
            ticket,
            launch: recorded,
            process,
            question_window,
        } = self;
        let launch = crate::services::AuthenticatedApplicationLaunch {
            continuation_instance: recorded.window,
            launch_ticket: Some(ticket),
            windowless: recorded.windowless,
            opened_for: None,
            opened_with: None,
        };
        let opened = Some(super::workspace_open::ConnectedLaunch {
            ticket,
            app_id: recorded.app.clone(),
            workspace: recorded.workspace.clone(),
        });
        let local_media = super::app_process::LocalAppConnection::attested_keeping(
            (recorded.app, recorded.workspace, recorded.member),
            process,
            launch,
            question_window,
        )
        .ok_or("the app the shell vouched for has ended")?;
        Ok(super::socket::AuthenticatedHandoff {
            local_media: Some(local_media),
            launch: opened,
            session_view: false,
        })
    }
}

/// Serve one end of a connection the shell handed over, as the service that carries it, until it
/// ends: on the device's service runtime, never on the broker's own loop.
///
/// The stream is made before the shell is answered, with that runtime's context entered, so it
/// registers with the runtime that will poll it and a stream that cannot be made is refused to
/// the shell as it was when the broker served the link itself.
///
/// A carried link waits on frames and on clocks of its own for as long as the shell holds it. Run
/// on the broker's loop — one thread that answers every app and the shell — each of those waits
/// would wake that thread, and an idle link would keep it waking with nothing to answer.
///
/// A handover that lands after the part the device's services ran in ended is refused: the check
/// and the spawn are one act on the part's runtime ([`tilo_rt::with_part_runtime`]), so a part
/// ending as the link arrives refuses it instead of leaving it on the app runtime.
fn carry_service<F>(what: &str, connection: tilo_socket::Stream, service: F) -> Result<(), String>
where
    F: FnOnce(tilo_socket::tokio::Stream) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send>>
        + Send
        + 'static,
{
    tilo_rt::with_part_runtime(|runtime| {
        let stream = {
            let _on_the_services = runtime.handle().enter();
            tilo_socket::tokio::from_std(connection)
                .map_err(|error| format!("{what} cannot be carried: {error}"))?
        };
        runtime.spawn(service(stream));
        Ok(())
    })
    .map_err(|ended| format!("{what} cannot be carried: {ended}"))?
}

/// `service`, or the error saying this device serves none: `what` names it as a person reads it.
fn served<T>(service: Option<T>, what: &str) -> Result<T, String> {
    service.ok_or_else(|| format!("this device serves no {what}"))
}

/// Carry `connection`, which the shell handed over as a link of its live session, into the
/// device's live session until it ends.
fn carry_live(shell: &Shell, connection: std::os::fd::OwnedFd) -> Result<ShellReply, String> {
    let live = served(shell.services.live.clone(), "live session")?;
    carry_service("the live link", handed_stream(connection)?, move |stream| {
        live(stream)
    })?;
    Ok(ShellReply::Vouched)
}

/// Serve `connection`, a program's connection at the person's API or agent socket, as Tilo's API
/// to that program, over what it was handed `to`. Being local is not being the person's: a connection is served only as the program
/// the person said yes to, which the shell names.
fn serve_api(
    shell: &Shell,
    connection: std::os::fd::OwnedFd,
    to: runtime_collab::wire::shell::HandedTo,
    program: Option<runtime_collab::wire::shell::VouchedProgram>,
) -> Result<ShellReply, String> {
    let program = program.ok_or(
        "a program's API connection names no program the person said yes to, so it is not served",
    )?;
    let api = shell
        .services
        .api
        .as_ref()
        .ok_or("this device serves no API to its person's programs")?;
    // The program is the seat's: its calls reach what that seat's shell serves, and no other's.
    let seat = shell
        .seat
        .ok_or("a shell made for no seat hands over no program's API connection")?;
    let process = shell.taken(program.process, "process")?;
    let run = pinned_program(process)?;
    api(
        &shell.caller,
        seat,
        to,
        &program,
        run,
        handed_stream(connection)?,
    )?;
    Ok(ShellReply::Vouched)
}

/// The process a shell vouched for by the pidfd `process`: one that has already ended is no
/// program to serve.
#[cfg(target_os = "linux")]
fn pinned_program(process: std::os::fd::OwnedFd) -> Result<tilo_socket::peer::Pinned, String> {
    tilo_socket::peer::Pinned::from_pidfd(process)
        .map_err(|_| "the program the shell vouched for has ended".to_owned())
}

/// Only Linux's shells hand the daemon a program's pinned process.
#[cfg(not(target_os = "linux"))]
fn pinned_program(_: std::os::fd::OwnedFd) -> Result<tilo_socket::peer::Pinned, String> {
    Err("a program's process is handed over on Linux alone".to_owned())
}

/// Serve `connection`, a native part's link the shell vouched for with the launch `app` names, as
/// that launch's package.
fn serve_native_part(
    shell: &Shell,
    app: Option<runtime_collab::wire::shell::VouchedApp>,
    connection: runtime_portal::descriptors::Owned,
) -> Result<ShellReply, String> {
    let vouch = app.ok_or("a native part's link is vouched for by its launch")?;
    let ticket = vouch.ticket;
    let process = shell.taken(vouch.process, "app process")?;
    // Admitted from the daemon's own record of the launch alone, as an app's connection is.
    let launch = launcher(&shell.services)?
        .admitted(ticket)
        .ok_or_else(|| format!("no launch with ticket {ticket} runs here"))?;
    super::app_process::PeerProcess::handed(process, None)
        .ok_or("the native part the shell vouched for has ended")?;
    let parts = shell
        .services
        .native_parts
        .as_ref()
        .ok_or("this device serves no native part")?;
    parts(ticket, &launch, handed_stream(connection)?)?;
    Ok(ShellReply::Vouched)
}

/// Serve the connection `vouch` hands over as the app it names, on `shell`'s broker: the
/// descriptors it numbers are taken off the shell's link.
fn vouch_for(
    shell: &Shell,
    runtime_collab::wire::shell::Vouch {
        connection,
        app,
        to,
        program,
    }: runtime_collab::wire::shell::Vouch,
) -> Result<ShellReply, String> {
    let connection = shell.taken(connection, "connection")?;
    if to == runtime_collab::wire::shell::HandedTo::Live {
        if app.is_some() {
            return Err("a link of the live session is vouched for by no launch".to_owned());
        }
        return carry_live(shell, connection);
    }
    if to == runtime_collab::wire::shell::HandedTo::DeviceVpn {
        if app.is_some() {
            return Err("a device VPN link is vouched for by no launch".to_owned());
        }
        let vpn = served(shell.services.vpn.clone(), "device VPN")?;
        carry_service(
            "the device VPN link",
            handed_stream(connection)?,
            move |stream| vpn(stream),
        )?;
        return Ok(ShellReply::Vouched);
    }
    if to == runtime_collab::wire::shell::HandedTo::Speakers {
        if app.is_some() {
            return Err("a speakers link is vouched for by no launch".to_owned());
        }
        let speakers = served(shell.services.speakers.clone(), "speakers link")?;
        carry_service(
            "a speakers link",
            handed_stream(connection)?,
            move |stream| speakers(stream),
        )?;
        return Ok(ShellReply::Vouched);
    }
    if matches!(
        to,
        runtime_collab::wire::shell::HandedTo::Api | runtime_collab::wire::shell::HandedTo::Agent
    ) {
        if app.is_some() {
            return Err("a program's API connection is vouched for by no launch".to_owned());
        }
        return serve_api(shell, connection, to, program);
    }
    if to == runtime_collab::wire::shell::HandedTo::Native {
        return serve_native_part(shell, app, connection);
    }
    if to == runtime_collab::wire::shell::HandedTo::Identity {
        if app.is_some() {
            return Err("an identity connection is vouched for by no launch".to_owned());
        }
        let identity = shell
            .services
            .identity
            .as_ref()
            .ok_or("this device runs no identity service")?;
        identity(handed_stream(connection)?);
        return Ok(ShellReply::Vouched);
    }
    let handed = app.map(|app| Handed::from_seat(shell, app)).transpose()?;
    let stream = tilo_socket::tokio::from_std(handed_stream(connection)?)
        .map_err(|error| format!("the app's connection cannot be served: {error}"))?;
    let broker = Rc::clone(&shell.broker);
    let state = Arc::clone(&broker.state);
    let directories = Rc::clone(&broker.directories);
    let peer_id = state.next_peer_id();
    let app = handed
        .as_ref()
        .map_or_else(String::new, |handed| handed.launch.app.clone());
    tokio::task::spawn_local(super::load::named(
        super::load::Running::Connection,
        async move {
            let handed = handed.map(Handed::admitted);
            if let Err(error) =
                super::session::drive_connection(stream, state, directories, peer_id, None, handed)
                    .await
            {
                tracing::warn!(%app, "collaboration broker: peer-{peer_id} disconnected: {error}");
            }
        },
    ));
    Ok(ShellReply::Vouched)
}

/// Answer a shell's launch, its follow of the launches ordered of it, or its report of one it
/// started, from the device's launcher.
#[allow(
    clippy::future_not_send,
    reason = "a connection is served on the dispatch's LocalSet, as every other is"
)]
async fn launching(
    shell: &Shell,
    services: &ShellServices,
    call: ShellCall,
) -> Result<ShellReply, String> {
    let launcher = launcher(services)?;
    Ok(match call {
        // Deciding reads the device's packages and grants: it runs off the dispatch, which goes
        // on answering every other call meanwhile.
        ShellCall::Launch(ask) => {
            // A slow open's log says where its decision went: waiting for a blocking thread,
            // deciding, or waiting for the dispatch to carry the answer back.
            let app = ask.app.clone();
            let asked = tilo_clock::now();
            let decided = tokio::task::spawn_blocking(move || {
                let began = tilo_clock::now();
                (began, launcher.launch(ask), tilo_clock::now())
            })
            .await
            .map_err(|error| format!("the launch was not decided: {error}"))?;
            let (began, answer, done) = decided;
            let us = |from: tilo_clock::time::Instant, to: tilo_clock::time::Instant| {
                to.saturating_duration_since(from).as_micros()
            };
            tracing::info!(
                target: "tilo::launch_latency",
                package_id = %app,
                queued_us = us(asked, began),
                decided_us = us(began, done),
                carried_us = us(done, tilo_clock::now()),
                "the daemon decided a launch"
            );
            if let Ok(order) = &answer {
                shell
                    .unstarted
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(order.ticket);
            }
            ShellReply::Launching(answer)
        }
        ShellCall::Orders => ShellReply::Orders(launcher.orders().await),
        ShellCall::Started {
            ticket,
            pid,
            process,
            window,
        } => {
            let process = shell.taken(process, "started process")?;
            let own = {
                let mut pending = shell
                    .unstarted
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let own = pending.iter().position(|held| *held == ticket);
                if let Some(at) = own {
                    pending.swap_remove(at);
                }
                drop(pending);
                own.is_some()
            };
            let answer = launcher.started(ticket, pid, window, process);
            #[cfg(target_os = "linux")]
            if own && answer.is_ok() {
                shell
                    .pages
                    .borrow_mut()
                    .admit(&*launcher, ticket, pid, false);
            }
            #[cfg(not(target_os = "linux"))]
            let _ = own;
            ShellReply::Started(answer)
        }
        ShellCall::LaunchEvent { ticket, event } => {
            #[cfg(target_os = "linux")]
            if matches!(event, runtime_collab::wire::shell::LaunchEvent::Ended(_)) {
                shell.pages.borrow_mut().ended(ticket);
            }
            ShellReply::Noted(launcher.event(ticket, event))
        }
        ShellCall::Adopt(adopt) => {
            let number = adopt.process;
            let process = shell.taken(number, "adopted process")?;
            #[cfg(target_os = "linux")]
            let browser = pages::adoption(&adopt, &process);
            let answer = launcher.adopt(adopt, process);
            #[cfg(target_os = "linux")]
            if let (Some(pid), Ok(ticket)) = (browser, &answer) {
                shell
                    .pages
                    .borrow_mut()
                    .admit(&*launcher, *ticket, pid, true);
            }
            ShellReply::Adopted(answer)
        }
        other => return Err(format!("{other:?} is no launch")),
    })
}

/// The device's launcher, which a shell's launches reach.
fn launcher(services: &ShellServices) -> Result<Arc<dyn crate::shell::ShellLauncher>, String> {
    services
        .launcher
        .clone()
        .ok_or_else(|| "this device launches no app for its shell".to_owned())
}

/// The connection a shell handed over as a descriptor.
#[allow(
    clippy::unnecessary_wraps,
    reason = "every hand-over is answered as one that may be refused"
)]
fn handed_stream(connection: std::os::fd::OwnedFd) -> Result<tilo_socket::Stream, String> {
    Ok(tilo_socket::Stream::from(connection))
}

/// How long a shell's call runs before the daemon says it still does, and the wait doubles each
/// time it says so again.
const SLOW_CALL: std::time::Duration = std::time::Duration::from_secs(5);

/// How much of a call a slow one says it asked.
const ASKING_SHOWN: usize = 300;

/// Answer `call` for `shell`. A call that runs long says what it asked while it runs: every other
/// ask of the shell's that waits on it, and the desktop that waits on those, is found from it.
#[allow(
    clippy::future_not_send,
    reason = "a shell's calls are answered on the dispatch's LocalSet"
)]
async fn answer(shell: Shell, call: ShellCall) -> Result<ShellReply, String> {
    // The shell's follow of the writes it took waits for the next one, however long that is.
    if matches!(call, ShellCall::Writes { .. } | ShellCall::Orders) {
        return answered(shell, call).await;
    }
    // A follow of the standing that asked to be held until it moves is held at most its wait:
    // only past that is it slow.
    let patience = match &call {
        ShellCall::Standing { wait_ms, .. } | ShellCall::DispatchState { wait_ms, .. } => {
            SLOW_CALL.saturating_add(std::time::Duration::from_millis(u64::from(*wait_ms)))
        }
        _ => SLOW_CALL,
    };
    let asking = asking(&call);
    watched(answered(shell, call), asking, patience).await
}

/// `answer`, saying what it asked once it ran past `first`, and every time it ran as long
/// again as it had.
async fn watched<T>(
    answer: impl Future<Output = T>,
    asking: String,
    first: std::time::Duration,
) -> T {
    let mut answer = std::pin::pin!(answer);
    let started = tilo_clock::now();
    let mut patience = first;
    loop {
        if let Ok(answered) = tokio::time::timeout(patience, &mut answer).await {
            if patience > first {
                tracing::warn!(
                    running_ms = running_ms(started),
                    asking = %asking,
                    "a shell's call was answered after a long wait"
                );
            }
            return answered;
        }
        tracing::warn!(
            running_ms = running_ms(started),
            asking = %asking,
            "a shell's call is still running"
        );
        crate::shell::dumped_stall(&asking);
        patience = patience.saturating_mul(2);
    }
}

/// How long a call that started at `started` has run, in milliseconds.
fn running_ms(started: tilo_clock::time::Instant) -> u64 {
    let running = tilo_clock::now().saturating_duration_since(started);
    u64::try_from(running.as_millis()).unwrap_or(u64::MAX)
}

/// What `call` asks, as a slow one says it: a write's document rather than its changes, and no
/// more of any than is shown.
fn asking(call: &ShellCall) -> String {
    match call {
        ShellCall::Write {
            workspace,
            app,
            record,
            ..
        } => shown(format_args!("Write of {app} {record} in {workspace}")),
        #[cfg(target_os = "linux")]
        ShellCall::RetainPage { .. } => "Retain Browser window".to_owned(),
        #[cfg(target_os = "linux")]
        ShellCall::ConfirmPage { .. } => "Confirm Browser window".to_owned(),
        #[cfg(target_os = "linux")]
        ShellCall::ReleasePage { .. } => "Release Browser window".to_owned(),
        other => shown(format_args!("{other:?}")),
    }
}

/// `what`, as much of it as a slow call shows.
fn shown(what: std::fmt::Arguments<'_>) -> String {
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
    if start.write_fmt(what).is_err() {
        start.0.push('…');
    }
    start.0
}

/// [`answer`], unwatched.
#[expect(
    clippy::too_many_lines,
    reason = "one arm per call the person's shell makes, each answered where it is decided"
)]
#[allow(
    clippy::future_not_send,
    reason = "a shell's calls are answered on the dispatch's LocalSet"
)]
async fn answered(shell: Shell, call: ShellCall) -> Result<ShellReply, String> {
    {
        let services = Arc::clone(&shell.services);
        let reply = match call {
            ShellCall::Readable {
                workspace,
                app,
                resource,
            } => readable_reply(&services, workspace, app, resource).await?,
            ShellCall::Workspaces => ShellReply::Workspaces(services.documents.workspaces()),
            ShellCall::MemberChanges { workspace } => {
                member_changes_reply(&services, workspace).await?
            }
            ShellCall::AgentKey(call) => agent_key_reply(shell.caller, call).await?,
            call @ ShellCall::Write { .. } => write(&services, call).await?,
            ShellCall::Served {
                workspace,
                documents,
            } => served_reply(&services, workspace, documents).await,
            ShellCall::Press { window, serial, at } => {
                // The compositor saw the person's input reach this window and issued `serial` with
                // it: the daemon keeps it, and a call whose app connection is that window runs as
                // the person once when it names it.
                shell
                    .broker
                    .state
                    .note_press(shell.presses, (window, serial), at);
                ShellReply::Pressed
            }
            ShellCall::Writes { after } => ShellReply::Writes(
                services
                    .links
                    .writes(|| (services.document_writes)())
                    .next(Some(after.unwrap_or(shell.writes_from)))
                    .await,
            ),
            ShellCall::Standing {
                resource,
                after,
                wait_ms,
            } => ShellReply::Standing(standing(&services, resource, after, wait_ms).await?),
            ShellCall::StandingInvoke {
                resource,
                action,
                arguments,
            } => {
                let arguments = serde_json::to_vec(&arguments)
                    .map_err(|error| format!("the action's arguments do not encode: {error}"))?;
                let receipt = services
                    .standing
                    .invoke(&standing_caller(), &resource, &action, arguments)
                    .await
                    .map_err(|_| "the standing dropped the call".to_owned())?;
                ShellReply::StandingInvoked(receipt)
            }
            ShellCall::Say {
                workspace,
                word,
                agents,
            } => {
                let speaking = services
                    .speaking
                    .as_ref()
                    .ok_or("this device takes part in no live session")?;
                speaking.say(&workspace, word.map(|word| *word), agents)?;
                ShellReply::Said
            }
            ShellCall::Join { workspace, call } => {
                let speaking = services
                    .speaking
                    .as_ref()
                    .ok_or("this device takes part in no live session")?;
                ShellReply::Joined(speaking.join(&workspace, Some(call)).await)
            }
            ShellCall::Leave { workspace } => {
                let speaking = services
                    .speaking
                    .as_ref()
                    .ok_or("this device takes part in no live session")?;
                ShellReply::Joined(speaking.join(&workspace, None).await)
            }
            call @ (ShellCall::Resources { .. }
            | ShellCall::Vault(_)
            | ShellCall::Receipt { .. }
            | ShellCall::KeepsReceipts { .. }
            | ShellCall::Authorizes { .. }) => {
                Box::pin(kept(&services.workspaces, &services.device_itself, call)).await
            }
            ShellCall::Vouch(vouch) => vouch_for(&shell, vouch)?,
            #[cfg(target_os = "linux")]
            ShellCall::RetainPage {
                ticket,
                instance,
                item,
                memory,
                restore,
            } => {
                let memory = shell
                    .link
                    .take(memory)
                    .ok_or("Browser's page memory did not arrive")?;
                Box::pin(pages::retain(
                    &shell,
                    ticket,
                    instance,
                    item,
                    memory.into(),
                    restore,
                ))
                .await?;
                ShellReply::PageRetained
            }
            #[cfg(target_os = "linux")]
            ShellCall::ReleasePage { ticket, instance } => {
                pages::release(&shell, ticket, instance)?;
                ShellReply::PageReleased
            }
            #[cfg(target_os = "linux")]
            ShellCall::ConfirmPage {
                ticket,
                instance,
                item,
            } => {
                pages::confirm(&shell, ticket, instance, &item).await?;
                ShellReply::PageConfirmed
            }
            call @ (ShellCall::Launch(_)
            | ShellCall::Orders
            | ShellCall::Started { .. }
            | ShellCall::LaunchEvent { .. }
            | ShellCall::Adopt(_)) => launching(&shell, &services, call).await?,
            ShellCall::Processes => hand_over(&shell)?,
            ShellCall::DispatchState { after, wait_ms } => {
                dispatch_state_reply(&services, after, wait_ms).await?
            }
            ShellCall::Agent(asked) => agent_mcp(&shell, asked).await?,
            ShellCall::Provide {
                provider,
                catalogue,
            } => provide(&shell, provider, catalogue)?,
            ShellCall::Withdraw { provider } => {
                if let Some(served) = shell.served.borrow_mut().remove(&provider) {
                    served.close();
                    services.actions.moved();
                }
                ShellReply::Providing
            }
        };
        Ok(reply)
    }
}

/// Serve `provider` on the device's dispatch for `shell`, offering `catalogue`; a provider it
/// serves already offers what it lists now.
fn provide(
    shell: &Shell,
    provider: String,
    catalogue: tilo_actions::remote::CataloguePage,
) -> Result<ShellReply, String> {
    let services = &shell.services;
    if let Some(served) = shell.served.borrow().get(&provider) {
        served.publish(catalogue);
        services.actions.moved();
        return Ok(ShellReply::Providing);
    }
    let served = super::shell_served::Served::register(
        &services.workspaces.providers(),
        (provider.clone(), catalogue),
        shell.link.clone(),
        services.workspaces.asked_store(),
        Some(shell.hand_over()),
        shell.seat,
    )?;
    shell.served.borrow_mut().insert(provider, served);
    services.actions.moved();
    Ok(ShellReply::Providing)
}

/// Who the shell reads the workspaces' standing as.
fn standing_caller() -> ServiceCaller {
    ServiceCaller {
        app_id: crate::shell::SHELL_APP.to_owned(),
        workspace: String::new(),
        opened_for: None,
    }
}

/// `resource` of the workspaces' standing, once it stands elsewhere than `after`, waiting at most
/// `wait_ms` for it to move.
async fn standing(
    services: &ShellServices,
    resource: String,
    after: Option<runtime_collab::wire::shell::StandingAt>,
    wait_ms: u32,
) -> Result<runtime_collab::wire::shell::StandingReading, String> {
    use runtime_collab::wire::shell::{StandingAt, StandingReading};
    let epoch = services.links.epoch();
    let caller = standing_caller();
    let read = |services: &ShellServices| {
        let snapshot = services.standing.snapshot(&caller, &resource);
        async move {
            let (revision, reading) = snapshot
                .await
                .map_err(|_| "the standing dropped the read".to_owned())??;
            let reading = reading
                .map(String::from_utf8)
                .transpose()
                .map_err(|error| format!("a reading is not JSON text: {error}"))?;
            Ok::<_, String>(StandingReading {
                at: StandingAt { epoch, revision },
                reading,
            })
        }
    };
    let Some(after) = after else {
        return read(services).await;
    };
    // Watched from before it is read, so a move between the two is not missed.
    let (tell, mut moves) = tokio::sync::mpsc::unbounded_channel();
    let watch = services.standing.watch(&caller, &resource, tell)?;
    let wait = std::time::Duration::from_millis(u64::from(wait_ms));
    let changed = tokio::time::timeout(wait, async {
        loop {
            let now = read(services).await;
            if !matches!(&now, Ok(now) if now.at == after) {
                return Some(now);
            }
            moves.recv().await?;
        }
    })
    .await;
    // Past its wait, or nothing watches any more: it stands where it stood.
    let answer = match changed.ok().flatten() {
        Some(answer) => answer,
        None => read(services).await,
    };
    services.standing.unwatch(watch);
    answer
}

/// What [`ShellCall::DispatchState`] answers: the device's dispatch counter, held until it differs
/// from `after` or the wait ends, as the shell asked.
async fn dispatch_state_reply(
    services: &ShellServices,
    after: Option<u64>,
    wait_ms: u32,
) -> Result<ShellReply, String> {
    let state = services.actions.dispatch_state(after, wait_ms).await;
    Ok(ShellReply::DispatchState(
        state.ok_or("the dispatch answered no state of itself")?,
    ))
}

/// What the device's documents say of `app`'s resource `resource` in `workspace`, as their
/// window may read it.
async fn readable_reply(
    services: &ShellServices,
    workspace: String,
    app: String,
    resource: String,
) -> Result<ShellReply, String> {
    let documents = Arc::clone(&services.documents);
    Ok(ShellReply::Is(
        tokio::task::spawn_blocking(move || documents.readable(&workspace, &app, &resource))
            .await
            .map_err(|_| "the read stopped before it answered".to_owned())?,
    ))
}

/// A build that runs no agents makes no agent's key, so it refuses what the shell asks of one.
#[cfg(not(all(feature = "agents", not(target_arch = "wasm32"))))]
fn agent_key_reply(
    _shell: crate::shell::ShellCaller,
    _call: runtime_collab::wire::shell::AgentKeyCall,
) -> std::future::Ready<Result<ShellReply, String>> {
    std::future::ready(Err(
        "this device's workspace service runs no agents, so it holds no agent's key".to_owned(),
    ))
}

/// What the shell asks of the key of an agent its person admitted, answered with the keys this
/// device makes and its person's root certifies ([`crate::agents::agent_keys::this_device`]): a
/// key of the shell's own person's agents alone, which never leaves the device.
#[cfg(all(feature = "agents", not(target_arch = "wasm32")))]
async fn agent_key_reply(
    shell: crate::shell::ShellCaller,
    call: runtime_collab::wire::shell::AgentKeyCall,
) -> Result<ShellReply, String> {
    use runtime_collab::wire::shell::{AgentKeyAnswer, AgentKeyCall};
    let workspace_of = |workspace: &str| {
        tilo_desktop_model::WorkspaceId::parse(workspace)
            .ok_or_else(|| format!("{workspace} names no workspace"))
    };
    let answered = tokio::task::spawn_blocking(move || {
        let keys = crate::agents::agent_keys::this_device()?;
        match call {
            AgentKeyCall::Grant {
                workspace,
                agent,
                name,
                person,
            } => {
                if person != shell.person {
                    return Err("the shell admits agents of its own person only".to_owned());
                }
                keys.grant(workspace_of(&workspace)?, &agent, &name, person)
                    .map(AgentKeyAnswer::Granted)
            }
            AgentKeyCall::Sign {
                workspace,
                key,
                request,
            } => {
                let (cert, _) = keys.made(&key).ok_or(
                    "the agent's key was not made on this device, or its person revoked it",
                )?;
                if cert.user_public_key != shell.person {
                    return Err("the key is no agent's of the shell's person".to_owned());
                }
                let mut request: tilo_actions::remote::InvokeRequest =
                    serde_json::from_slice(&request).map_err(|error| error.to_string())?;
                keys.sign(workspace_of(&workspace)?, &key, &mut request)?;
                serde_json::to_vec(&request)
                    .map(AgentKeyAnswer::Signed)
                    .map_err(|error| error.to_string())
            }
            AgentKeyCall::Revocation { person, key } => keys
                .revocation(&person, &key)?
                .map(|entry| serde_json::to_vec(&entry).map_err(|error| error.to_string()))
                .transpose()
                .map(AgentKeyAnswer::Revocation),
        }
    })
    .await
    .map_err(|_| "the agent's key stopped before it answered".to_owned())?;
    Ok(ShellReply::AgentKey(answered))
}

/// The member changes of `workspace`, as the device's documents read them.
async fn member_changes_reply(
    services: &ShellServices,
    workspace: String,
) -> Result<ShellReply, String> {
    let documents = Arc::clone(&services.documents);
    Ok(ShellReply::MemberChanges(
        tokio::task::spawn_blocking(move || documents.member_changes(&workspace))
            .await
            .map_err(|_| "the read stopped before it answered".to_owned())?
            .map(|changes| {
                changes
                    .into_iter()
                    .map(|change| ShellMemberChange {
                        change: change.change,
                        message: change.message,
                        time: change.time,
                        subjects: change.subjects,
                    })
                    .collect()
            }),
    ))
}

/// What the device's writes record of `documents` in `workspace`, once it is served.
async fn served_reply(
    services: &ShellServices,
    workspace: String,
    documents: Vec<(String, String)>,
) -> ShellReply {
    let named: Vec<(&str, &str)> = documents
        .iter()
        .map(|(app, document)| (app.as_str(), document.as_str()))
        .collect();
    let serving = services.writes.served(&workspace, &named);
    ShellReply::Served(match serving {
        Some(serving) => Some(serving.await),
        None => None,
    })
}

/// The frame the device's services publish the action of `request` as, where they publish the
/// record it names (its app, and the record's path), changed as an action of the app that
/// invokes it, or as the person (or agent) the link attested when it names no app, never as the
/// app it names: `None` where they do not, or publish it only to be read, and the dispatch
/// answers instead.
async fn published_invoke_answer(
    services: &ShellServices,
    named: Option<&Caller>,
    workspace: Option<String>,
    request: &tilo_actions::remote::InvokeRequest,
) -> Result<Option<RemoteActionMessage>, String> {
    let Some(published) = &services.published else {
        return Ok(None);
    };
    let (app, record) = (
        request.target.provider.as_str(),
        request.target.address.resource.as_str(),
    );
    if !tilo_actions::remote::names_app(app) || !published.takes_actions(record) {
        return Ok(None);
    }
    let workspace = workspace.unwrap_or_default();
    // A press that names no app is the person's own on their shell, and an agent acting through
    // no app stays the agent: the session reads both from the caller it was opened for.
    let invoker = ServiceCaller {
        app_id: named.map_or_else(String::new, |named| acting_app(Some(named))),
        opened_for: named
            .filter(|named| named.acting().app().is_none() || named.is_foreign_device())
            .map(|named| named.clone().in_workspace(&workspace)),
        workspace,
    };
    if !published_publishes(published, &invoker, record).await? {
        return Ok(None);
    }
    let arguments = match &request.argument {
        InvokeArgument::Json(arguments) => serde_json::to_vec(arguments)
            .map_err(|error| format!("the arguments do not encode: {error}"))?,
        InvokeArgument::None => br"{}".to_vec(),
        InvokeArgument::Text(_) => {
            return Err("a published resource's action takes named arguments".into());
        }
    };
    Ok(Some(RemoteActionMessage::Receipt(receipt_of(
        request.invocation,
        published_action(
            published,
            &invoker,
            record,
            &request.target.address.action,
            arguments,
        )
        .await,
    ))))
}

/// `frame`, a `tilo_actions::remote::RemoteActionFrame` request the shell made in `workspace`,
/// answered as the person the shell's link was made for, or as the app or agent acting for them
/// the shell names (`named`): the frame answering it. A read of resources is answered by the
/// device's one resource reader, as every device of theirs reads; a typed action of a resource by
/// the provider that applies it; any other request by the device's one dispatch.
async fn dispatch(
    services: &ShellServices,
    caller: &ShellCaller,
    workspace: Option<String>,
    named: Option<Box<tilo_actions::remote::KeptCaller>>,
    pressed: Option<runtime_collab::wire::shell::ShellPress>,
    message: RemoteActionMessage,
) -> Result<RemoteActionMessage, String> {
    let workspaces = &services.workspaces;
    let device = workspaces.device_cert();
    if caller.person != device.user_public_key {
        return Err("this device acts for its own person only".to_owned());
    }
    let named = named
        .map(|named| named_caller(*named, device))
        .transpose()?;
    let person = named
        .clone()
        .unwrap_or_else(|| Caller::authenticated(device.user_public_key, device.device_public_key));
    let answer = match message {
        RemoteActionMessage::ResourceRead {
            correlation, read, ..
        } => {
            if let Some(answer) =
                published_read_answer(services, named.as_ref(), correlation, &read).await?
            {
                return Ok(answer);
            }
            read_answer(
                services,
                workspaces,
                caller,
                named.is_some(),
                &person,
                correlation,
                read,
            )
            .await?
        }
        message => {
            // A resource the device's services publish themselves is changed by the app the
            // request names, as its own action.
            if let RemoteActionMessage::Invoke(request) = &message
                && let Some(answer) =
                    published_invoke_answer(services, named.as_ref(), workspace.clone(), request)
                        .await?
            {
                return Ok(answer);
            }
            let (dispatch, admitted) = services
                .actions
                .dispatch(caller, workspace.clone(), pressed)
                .await?;
            let caller = match (named, workspace) {
                (Some(named), Some(workspace)) => named.in_workspace(workspace),
                (Some(named), None) => named,
                (None, _) => admitted,
            };
            tilo_action_calls::serve(&dispatch, &caller, message)
                .ok_or("the dispatch answers requests, and that frame is none")?
                .await
                .ok_or("the dispatch dropped the request")?
        }
    };
    Ok(answer)
}

/// The frame the device's services publish `read` as, where they publish it (this device's
/// server settings), read as the app that reads it: `None` where they do not, and the device's
/// reader of its workspaces answers instead.
async fn published_read_answer(
    services: &ShellServices,
    named: Option<&Caller>,
    correlation: u64,
    read: &ResourceReadRequest,
) -> Result<Option<RemoteActionMessage>, String> {
    if read.app == tilo_actions::remote::DEVICE_SETTINGS {
        return Ok(None);
    }
    let Some(published) = &services.published else {
        return Ok(None);
    };
    let reader = published_reader(named, read);
    let Some(revision) = published_revision(published, &reader, read).await? else {
        return Ok(None);
    };
    Ok(Some(RemoteActionMessage::ResourceReading {
        correlation,
        result: published_read(published, &reader, read, revision)
            .await
            .map_err(|reason| ActionCallError::Unavailable { reason }),
    }))
}

/// The answer to reading `read` as `person`: by the device's reader of its workspaces, or the
/// dispatch's for an app or an agent acting for the person (`named`, `caller`), which decides
/// each call as the one actor it decides its calls as.
async fn read_answer(
    services: &ShellServices,
    workspaces: &tilo_workspace_service::workspaces::Workspaces,
    caller: &ShellCaller,
    named: bool,
    person: &Caller,
    correlation: u64,
    read: ResourceReadRequest,
) -> Result<tilo_actions::remote::RemoteActionMessage, String> {
    let reads: Arc<dyn tilo_actions::remote::ResourceReads> = if named {
        let (dispatch, _) = services
            .actions
            .dispatch(caller, Some(read.workspace.clone()), None)
            .await?;
        dispatch
            .resource_reads()
            .ok_or("this device's dispatch reads no records")?
    } else {
        workspaces.resource_reads()
    };
    let reader = person.clone().in_workspace(read.workspace.clone());
    Ok(reads.answer_read(&reader, correlation, read).await)
}

/// The caller the shell names on its link (`named`): the device's person acting through an app,
/// or an agent acting for them, decided as itself from here on. The
/// shell speaks for its own person alone, so a caller that names another person, another root, a
/// system caller, or that claims this device's own key without being the person, is refused. So
/// is one acted by anything but a person or an agent: an app acting by itself is the one its
/// device's daemon launched, never one the shell names, and nothing borrows an app's grants by
/// naming it.
fn named_caller(
    named: tilo_actions::remote::KeptCaller,
    device: &tilo_user_identity::DeviceCert,
) -> Result<Caller, String> {
    let caller = named.carried();
    let member = caller
        .acting()
        .member_id()
        .is_some_and(|member| member.is_person() || member.is_agent());
    if !member {
        return Err(format!(
            "the shell names {} as a caller, and it speaks only for a person or an agent",
            caller.acting().by
        ));
    }
    let person = super::person_id_for_root(device.user_public_key);
    let root = &device.user_public_key;
    let acting = caller.acting();
    let named_person = caller
        .acting_for_person()
        .or_else(|| acting.person_id().filter(|person| !person.is_empty()));
    let plain_person = acting.is_person() && acting.app().is_none();
    let theirs = !caller.is_system()
        && caller.user_public_key().is_none_or(|key| key == root)
        && caller.turn_person().is_none_or(|key| key == root)
        && (plain_person || caller.device_public_key() != Some(&device.device_public_key))
        && match named_person {
            Some(named) => named == person,
            None => caller.user_public_key() == Some(root),
        };
    if !theirs {
        return Err("the shell names a caller that does not act for its person".to_owned());
    }
    Ok(caller.in_new_execution())
}

/// Who a vault ask the shell relays for an app is decided as: the device's person, an agent
/// acting for them ([`named_caller`]), or a Shortcut's run for them, bound by the rules its person
/// saved with it. So a run or an agent an app was working for is never released a login as the
/// person.
fn vault_caller(
    named: tilo_actions::remote::KeptCaller,
    device: &tilo_user_identity::DeviceCert,
) -> Result<Caller, String> {
    let caller = named.clone().carried();
    if !caller.acting().is_automation() {
        return named_caller(named, device);
    }
    let root = &device.user_public_key;
    let person = super::person_id_for_root(*root);
    let theirs = !caller.is_system()
        && caller
            .acting_for_person()
            .is_some_and(|named| named == person)
        && caller.user_public_key().is_none_or(|key| key == root)
        && caller.turn_person().is_none_or(|key| key == root);
    if !theirs {
        return Err("the shell names a run that does not act for its person".to_owned());
    }
    Ok(caller.in_new_execution())
}

/// The app a read relayed on the shell's link is decided as: the app the session names on the
/// link (`named`), which the session that runs it attests, or no app for an agent acting through
/// none. A read that names nobody is the shell's own, for its person, and reads as the shell's
/// package ([`crate::shell::SHELL_APP`]). So no caller borrows an app's standing by naming it,
/// the shell included: the session names the app on the link for whatever it relays for one.
/// An invoke that names nobody is the person's own press, and is decided as them
/// ([`published_invoke_answer`]).
fn acting_app(named: Option<&Caller>) -> String {
    match named {
        Some(named) => named
            .acting()
            .app()
            .map(|app| app.as_str().to_owned())
            .unwrap_or_default(),
        None => crate::shell::SHELL_APP.to_owned(),
    }
}

/// Who reads `read` of what the device's services publish: [`acting_app`], for [`opened_for`].
fn published_reader(named: Option<&Caller>, read: &ResourceReadRequest) -> ServiceCaller {
    ServiceCaller {
        app_id: acting_app(named),
        workspace: read.workspace.clone(),
        opened_for: opened_for(named, &read.workspace),
    }
}

/// Whom a call relayed on the shell's link is decided for in `workspace`, besides its app: the
/// caller the shell names (`named`), an agent or the person on a device the workspace caps, as
/// itself; `None` for the device's own person, whose reads are the device's.
fn opened_for(named: Option<&Caller>, workspace: &str) -> Option<Caller> {
    let own = |named: &&Caller| named.acting().is_person() && !named.is_foreign_device();
    named
        .filter(|named| !own(named))
        .map(|named| named.clone().in_workspace(workspace))
}

/// Whether the device's services publish `record`, decided for `caller`: `None` when none here
/// publishes it, so the read falls to the workspaces' records; why `caller` may not read it,
/// when one does.
async fn published_revision(
    published: &Arc<dyn PublishedResources>,
    caller: &ServiceCaller,
    read: &ResourceReadRequest,
) -> Result<Option<u64>, String> {
    let asked = published
        .snapshot(caller, &read.record)
        .await
        .map_err(|_| "the device's read stopped before it answered".to_owned())?;
    match asked {
        Ok((revision, Some(_))) => Ok(Some(revision)),
        Ok((_, None)) => Ok(None),
        Err(reason) => Err(reason),
    }
}

/// How long a read asking to wait `wait_ms` is held: never past [`MAX_REMOTE_WAIT`], so a follow
/// asking for longer is answered with the reading as it stands and asks again.
///
/// [`MAX_REMOTE_WAIT`]: tilo_actions::remote::MAX_REMOTE_WAIT
fn held_for(wait_ms: u32) -> std::time::Duration {
    std::time::Duration::from_millis(u64::from(wait_ms)).min(tilo_actions::remote::MAX_REMOTE_WAIT)
}

/// A read of a resource the device's services publish: its reading now, or the next one past
/// `revision` when the read waits for it.
pub(super) async fn published_read(
    published: &Arc<dyn PublishedResources>,
    caller: &ServiceCaller,
    read: &ResourceReadRequest,
    revision: u64,
) -> Result<String, String> {
    let mut current = published
        .snapshot(caller, &read.record)
        .await
        .map_err(|_| "the device's read stopped before it answered".to_owned())??;
    let waited = read.wait_ms.unwrap_or(0);
    if read.after.as_deref() == Some(revision.to_string().as_str()) && waited > 0 {
        let (sink, mut readings) = tokio::sync::mpsc::unbounded_channel();
        let watch = published.watch(caller, &read.record, sink)?;
        let waiting = async {
            while let Some(runtime_collab::wire::Event::Reading {
                revision: moved,
                reading,
                ..
            }) = readings.recv().await
            {
                if moved != revision {
                    return Some((moved, reading));
                }
            }
            None
        };
        if let Ok(Some(moved)) = tokio::time::timeout(held_for(waited), waiting).await {
            current = moved;
        }
        published.unwatch(watch);
    }
    let value: serde_json::Value = match current.1 {
        Some(reading) => serde_json::from_slice(&reading)
            .map_err(|error| format!("the reading does not read: {error}"))?,
        None => serde_json::Value::Null,
    };
    Ok(serde_json::json!({
        "revision": current.0.to_string(),
        "records": [{"record": read.record, "value": value}],
    })
    .to_string())
}

/// Whether the device's services publish `record` for `caller`; why they refuse it to them, when
/// one publishes it and they may not read it.
async fn published_publishes(
    published: &Arc<dyn PublishedResources>,
    caller: &ServiceCaller,
    record: &str,
) -> Result<bool, String> {
    let asked = published
        .snapshot(caller, record)
        .await
        .map_err(|_| "the device's read stopped before it answered".to_owned())?;
    match asked {
        Ok((_, Some(_))) => Ok(true),
        Ok((_, None)) => Ok(false),
        Err(reason) => Err(reason),
    }
}

/// `action` of `record`, a resource the device's services publish, as `caller`: its receipt.
async fn published_action(
    published: &Arc<dyn PublishedResources>,
    caller: &ServiceCaller,
    record: &str,
    action: &str,
    arguments: Vec<u8>,
) -> runtime_collab::wire::Receipt {
    match published.invoke(caller, record, action, arguments).await {
        Ok(receipt) => receipt,
        Err(error) => {
            tracing::warn!(%error, %record, %action, "the device's published action stopped");
            runtime_collab::wire::Receipt::Refused {
                code: "unanswered".to_owned(),
                message: "the device's action stopped before it answered".to_owned(),
            }
        }
    }
}

/// `receipt`, what the device's services answered for `invocation`, as the action wire says it.
fn receipt_of(
    invocation: tilo_actions::InvocationId,
    receipt: runtime_collab::wire::Receipt,
) -> tilo_actions::remote::InvocationReceipt {
    use tilo_actions::remote::ActionCallError;
    let status = match receipt {
        runtime_collab::wire::Receipt::Accepted => ReceiptStatus::Accepted,
        runtime_collab::wire::Receipt::Done(output) => match serde_json::from_slice(&output) {
            Ok(output) => ReceiptStatus::Completed { output },
            Err(error) => ReceiptStatus::Rejected {
                error: ActionCallError::Unavailable {
                    reason: format!("the device's action answered what does not read: {error}"),
                },
            },
        },
        runtime_collab::wire::Receipt::Refused { code, message } => ReceiptStatus::Rejected {
            error: if code == "unknown_action" {
                ActionCallError::UnknownAction
            } else {
                ActionCallError::Refused { reason: message }
            },
        },
    };
    tilo_actions::remote::InvocationReceipt { invocation, status }
}

/// A [`ShellCall::Write`], written as the device.
async fn write(services: &ShellServices, call: ShellCall) -> Result<ShellReply, String> {
    let ShellCall::Write {
        workspace,
        app,
        kind,
        record,
        changes,
    } = call
    else {
        return Err("that is no write".to_owned());
    };
    let written = services
        .writes
        .write(
            &workspace,
            &changes,
            DocumentWriting {
                app: &app,
                kind: kind.as_deref(),
                record: &record,
            },
        )
        .await;
    Ok(ShellReply::Written(match written {
        Ok(()) => Ok(()),
        Err(refusal) => Err(serde_json::to_string(&refusal)
            .map_err(|error| format!("a refusal does not encode: {error}"))?),
    }))
}

/// `call`, a resource command, a vault ask, a receipt or a read to decide, answered from the
/// workspaces the device holds.
async fn kept(
    workspaces: &tilo_workspace_service::workspaces::Workspaces,
    itself: &crate::services::DeviceSelf,
    call: ShellCall,
) -> ShellReply {
    match call {
        ShellCall::Receipt {
            workspace,
            redacted,
        } => ShellReply::Receipted(
            workspaces
                .commit_member_effect_receipt(&workspace, &redacted)
                .await,
        ),
        ShellCall::KeepsReceipts { workspace } => {
            ShellReply::Is(workspaces.is_member(&workspace).await.unwrap_or(false))
        }
        ShellCall::Authorizes {
            workspace,
            app,
            resource,
            certificate,
        } => ShellReply::Authorized(
            serde_json::from_str(&certificate)
                .map_err(|error| format!("the certificate does not read: {error}"))
                .and_then(|certificate| {
                    workspaces.authorizes_resource_read(&workspace, &certificate, &app, &resource)
                }),
        ),
        ShellCall::Resources {
            workspace,
            app,
            command,
        } => ShellReply::Resources(resources(workspaces, itself, &workspace, &app, &command).await),
        ShellCall::Vault(call) => ShellReply::Vault(
            Box::pin(vault(workspaces, call))
                .await
                .map(runtime_collab::wire::shell::VaultAnswer),
        ),
        _ => ShellReply::Resources(Err("that is no resource command or vault ask".to_owned())),
    }
}

/// `command` run on `app`'s resources in `workspace` as the device's person, answered as the
/// store's reply. A step the session stamped as serving an invocation (an agent's, set through
/// a setter) is that invoker's.
async fn resources(
    workspaces: &tilo_workspace_service::workspaces::Workspaces,
    itself: &crate::services::DeviceSelf,
    workspace: &str,
    app: &str,
    command: &str,
) -> Result<String, String> {
    let command: collab_types::store::wire::Command = serde_json::from_str(command)
        .map_err(|error| format!("the resource command does not read: {error}"))?;
    let serving = invokers(&command);
    let reply = workspaces
        .own_resource_command(itself, workspace, app, command, serving)
        .await?;
    serde_json::to_string(&reply).map_err(|error| error.to_string())
}

/// The invocations `command`'s steps were stamped as serving, with who invoked each and how, as
/// the session recorded it.
fn invokers(
    command: &collab_types::store::wire::Command,
) -> Vec<(tilo_actions::InvocationId, tilo_actions::Acting)> {
    use collab_types::store::wire::Command;
    let stamp = match command {
        Command::Put { stamp, .. }
        | Command::Remove { stamp, .. }
        | Command::Undo { stamp, .. }
        | Command::Edit { stamp, .. }
        | Command::Checkpoint { stamp, .. }
        | Command::Restore { stamp, .. } => stamp,
        Command::Batch(commands) => return commands.iter().flat_map(invokers).collect(),
        _ => return Vec::new(),
    };
    let invoker = stamp.action_context().invoker.map(|invoker| invoker.acting);
    match (uuid::Uuid::parse_str(&stamp.invocation), invoker) {
        (Ok(invocation), Some(acting)) => vec![(tilo_actions::InvocationId(invocation), acting)],
        _ => Vec::new(),
    }
}

/// `call` asked of its workspace's vault and accounts.
async fn vault(
    workspaces: &tilo_workspace_service::workspaces::Workspaces,
    call: runtime_collab::wire::shell::VaultCall,
) -> Result<String, String> {
    use runtime_collab::wire::shell::VaultCall;
    use tilo_action_services::vault::ItemRef;
    use tilo_actions::remote::Caller;
    let item_of =
        |item: &str| ItemRef::parse(item).ok_or_else(|| format!("{item} names no vault entry"));
    match call {
        VaultCall::Keep {
            workspace,
            caller,
            item,
            title,
            username,
            places,
            password,
        } => {
            let places = places
                .iter()
                .map(|place| accounts::vault_items::Place::parse(place))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| error.to_string())?;
            let item = item.as_deref().map(item_of).transpose()?;
            let by =
                vault_caller(*caller, workspaces.device_cert())?.in_workspace(workspace.clone());
            let kept = PersonServices::of(workspaces)
                .keep_account_password(
                    &workspace,
                    (&by, None),
                    item.as_ref(),
                    tilo_person_services::account_logins::AccountLogin {
                        title,
                        username,
                        places,
                    },
                    zeroize::Zeroizing::new(password),
                )
                .await?;
            Ok(kept.to_string())
        }
        VaultCall::Release {
            workspace,
            caller,
            app,
            item,
        } => {
            let item = item_of(&item)?;
            let by =
                vault_caller(*caller, workspaces.device_cert())?.in_workspace(workspace.clone());
            let released = PersonServices::of(workspaces)
                .account_secret(&workspace, &by, &app, &item)
                .await?;
            Ok(String::clone(&released.secret))
        }
        VaultCall::ReportSync {
            workspace,
            person,
            device,
            account,
            health,
            signed_in,
            message,
        } => {
            let health = accounts::SyncHealth::from_word(&health)
                .ok_or_else(|| format!("{health} is no account's sync health"))?;
            let by = Caller::authenticated(person, device).in_workspace(workspace.clone());
            Box::pin(PersonServices::of(workspaces).report_account_sync(
                (&workspace, by.acting(), None),
                &account,
                health,
                signed_in,
                (&message, ""),
                (true, false),
                None,
            ))
            .await?;
            Ok(account)
        }
        VaultCall::WebsiteSession {
            workspace,
            person,
            command,
        } => {
            let reply = Box::pin(
                PersonServices::of(workspaces).website_session_ask(&workspace, person, command),
            )
            .await?;
            serde_json::to_string(&reply).map_err(|error| error.to_string())
        }
    }
}

#[cfg(test)]
mod named_caller_tests {
    use tilo_actions::remote::{Caller, KeptCaller};

    fn device() -> tilo_user_identity::DeviceCert {
        tilo_user_identity::DeviceCert {
            user_public_key: [3; 32],
            device_public_key: [4; 32],
            device_label: "laptop".into(),
            capabilities: tilo_user_identity::DeviceCapabilities::member(),
            issued_at_ns: 1,
            expires_at_ns: None,
            signature: [0; 64],
            issuer: None,
        }
    }

    /// A caller crafted on the shell's link to be an app acting by itself, for the device's
    /// person, is refused: the shell cannot lend any app's grants to whoever it names.
    #[test]
    fn a_shell_naming_an_app_by_itself_is_refused() {
        let device = device();
        let person = super::super::person_id_for_root(device.user_public_key);
        let mut wire = serde_json::to_value(Caller::local_app("so.tilo.chat").kept())
            .expect("a kept caller is written");
        wire["acting"]["for"] =
            serde_json::to_value(vec![tilo_member_types::Acting::person(person.clone())])
                .expect("an acting is written");
        let crafted: KeptCaller = serde_json::from_value(wire).expect("the link reads it");
        let refused = super::named_caller(crafted, &device)
            .expect_err("an app acting by itself is never one the shell names");
        assert!(refused.contains("person or an agent"), "{refused}");

        let through = Caller::local_app("so.tilo.chat").acting_for(person).kept();
        assert!(
            super::named_caller(through, &device).is_ok(),
            "the person acting through an app is named"
        );
    }

    /// A vault ask the shell relays for an app is decided as whoever the app was working for: a
    /// Shortcut's run, bound by the rules its person saved with it, or an agent, never the person
    /// they act for. A run for another person is refused.
    #[test]
    fn a_vault_ask_is_decided_as_the_run_or_agent_the_app_worked_for() {
        let device = device();
        let person = super::super::person_id_for_root(device.user_public_key);
        let own = Caller::authenticated(device.user_public_key, device.device_public_key)
            .in_workspace("w");

        let run = own
            .clone()
            .running_shortcut("file-notes")
            .within_shortcut(Vec::new());
        let decided = super::vault_caller(run.kept(), &device).expect("their own run is named");
        assert!(decided.acting().is_automation(), "{:?}", decided.acting());
        assert_eq!(decided.acting_for_person(), Some(person.as_str()));
        assert_eq!(
            decided.shortcut_grant(),
            Some(&[][..]),
            "the run keeps its saved rules"
        );

        let agent = Caller::local_agent("scout", person.clone());
        let decided = super::vault_caller(agent.kept(), &device).expect("their agent is named");
        assert_eq!(decided.agent_called(), Some("scout"));

        let decided = super::vault_caller(own.kept(), &device).expect("the person is named");
        assert_eq!(decided.acting().direct_person(), Some(person.as_str()));

        let theirs = Caller::authenticated([9; 32], [8; 32])
            .in_workspace("w")
            .running_shortcut("file-notes");
        assert!(
            super::vault_caller(theirs.kept(), &device).is_err(),
            "another person's run is refused"
        );
    }
}

#[cfg(test)]
mod receipt_tests {
    use tilo_actions::remote::{ActionCallError, ReceiptStatus};

    /// An app's process answers over a wire that has no revocation in it: one that refuses with
    /// the code only this device's check of the caller answers with is heard as its refusal, in
    /// its words.
    #[test]
    fn an_apps_refusal_with_the_callers_code_is_only_its_refusal() {
        let invocation = tilo_actions::InvocationId::new();
        let receipt = super::receipt_of(
            invocation,
            runtime_collab::wire::Receipt::Refused {
                code: tilo_actions::remote::KEY_REVOKED.to_owned(),
                message: "key_revoked: this device was removed at 5".to_owned(),
            },
        );
        assert_eq!(
            receipt.status,
            ReceiptStatus::Rejected {
                error: ActionCallError::Refused {
                    reason: "key_revoked: this device was removed at 5".to_owned()
                }
            }
        );
        let wire = tilo_actions::remote::RemoteActionFrame::new(
            tilo_actions::remote::RemoteActionMessage::Receipt(receipt),
        )
        .encode()
        .expect("the receipt encodes");
        let read = tilo_actions::remote::RemoteActionFrame::decode(&wire).expect("it reads");
        let tilo_actions::remote::RemoteActionMessage::Receipt(read) = read.message else {
            panic!("a receipt");
        };
        assert!(
            matches!(
                read.status,
                ReceiptStatus::Rejected {
                    error: ActionCallError::Refused { .. }
                }
            ),
            "it stays a refusal on the wire: {:?}",
            read.status
        );
    }
}
