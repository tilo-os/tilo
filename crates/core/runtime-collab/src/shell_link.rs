//! The person's shell's link to its daemon ([`crate::wire::shell`]): one action-wire connection
//! both ways (`tilo_action_line::link`). The shell asks the daemon's own actions of it
//! ([`ShellClient::call`]) and every other action through the device's one dispatch
//! ([`ShellDispatch`]); the daemon calls the providers the shell serves ([`ShellClient::provide`])
//! on the same connection, naming the caller it admitted each call for. Descriptors travel on it
//! both ways. A daemon that restarts leaves a desktop that keeps what it shows, says it is
//! reconnecting ([`ShellLink`]), and links again ([`ShellClient::following`]).

use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::sync::{Arc, Mutex, OnceLock};

use runtime_portal::NotAvailable;
use tilo_action_line::link::{Again, Link, LinkStatus, Relink};
use tilo_actions::InvocationId;
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, CataloguePage, InvocationReceipt, InvocationState,
    InvokeRequest, Pending, RemoteActionFrame, RemoteActionMessage, RemoteActionTarget, Serve,
};
use tilo_lock::MutexRecover as _;

use crate::wire::shell::{
    HandedTo, SHELL_ACTIONS, ShellCall, ShellReply, StandingAt, VouchedApp, VouchedProgram,
    action_of, reply_of,
};
use crate::{ConnectionEnd, Reading, Snapshot};

pub use crate::shell_dispatch::ShellDispatch;

/// The person's shell's connection to the daemon's dispatch: the device's documents, its actions,
/// and how its workspaces stand, asked as the person its account is signed in as. Cheap to clone.
#[derive(Clone)]
pub struct ShellClient(Arc<Shell>);

struct Shell {
    /// The link the daemon handed this shell first, standing until it ends.
    first: Link,
    /// The link kept standing across the daemon's restarts, once the shell follows it.
    relink: OnceLock<Relink>,
    /// The providers this shell serves on the daemon's dispatch, each offered again on a new
    /// link.
    served: Arc<Mutex<HashMap<String, Served>>>,
    /// The runtime the shell's waits run on: whoever holds the client reaches the daemon from
    /// any thread, in a runtime or not.
    runtime: tokio::runtime::Handle,
    /// Each new link's count: what a follower watches to read its subscriptions again.
    generation: tokio::sync::watch::Sender<u64>,
    /// How this process answers a call one of the providers it serves is asked, which the host
    /// that runs it hands in: the shell links none of the machinery that answers calls.
    serve: Serve,
}

/// A provider this shell serves, kept so it is offered again on a new link.
struct Served {
    catalogue: CataloguePage,
    answers: Arc<dyn ActionProvider + Send + Sync>,
}

/// Why a call is unavailable while the shell's link to the device's daemon is down, in the words a
/// person is shown: the daemon is Tilo on this computer to them.
pub const TILO_NOT_ANSWERING: &str =
    "Tilo on this computer isn't answering, so this can't be done right now.";

/// A call the device's daemon cannot answer: its link ended, or it does not take a new one.
fn not_answering() -> ActionCallError {
    ActionCallError::Unavailable {
        reason: TILO_NOT_ANSWERING.to_owned(),
    }
}

/// Why a call is unavailable while the shell asks the daemon for a new link, as a person is told.
const TILO_RECONNECTING: &str = "Tilo on this computer is reconnecting. Try again in a moment.";

/// Whether the shell's link reaches its daemon now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShellLink {
    /// The daemon answers on the link.
    Linked,
    /// The link ended and the daemon is asked for a new one: what a person is told while the
    /// desktop keeps showing what it has.
    Reconnecting,
    /// The daemon did not answer the last ask for a link, and is asked again: the last refusal.
    Unreachable {
        /// What the ask was refused with.
        why: String,
    },
}

impl From<LinkStatus> for ShellLink {
    fn from(status: LinkStatus) -> Self {
        match status {
            LinkStatus::Linked => Self::Linked,
            LinkStatus::Reconnecting => Self::Reconnecting,
            LinkStatus::Unreachable { why } => Self::Unreachable { why },
        }
    }
}

/// What a desktop is told of a call its link could not carry.
fn unlinked(error: &ActionCallError) -> NotAvailable {
    match error {
        ActionCallError::Unavailable { reason } => NotAvailable::ConnectionFailed(
            std::io::Error::new(std::io::ErrorKind::BrokenPipe, reason.clone()),
        ),
        ActionCallError::Unanswered => NotAvailable::ConnectionFailed(std::io::Error::new(
            std::io::ErrorKind::BrokenPipe,
            "the shell's link to its daemon ended before it answered",
        )),
        other => NotAvailable::Refused(other.own_words()),
    }
}

/// The calls that do the same however often they run: asked once more on the next link when the
/// link dropped before they were answered. Every other call is refused where its caller sees it.
const fn again(call: &ShellCall) -> Again {
    match call {
        ShellCall::Readable { .. }
        | ShellCall::Workspaces
        | ShellCall::Writes { .. }
        | ShellCall::Standing { .. }
        | ShellCall::KeepsReceipts { .. }
        | ShellCall::Authorizes { .. }
        | ShellCall::MemberChanges { .. }
        | ShellCall::Orders
        | ShellCall::DispatchState { .. }
        | ShellCall::Provide { .. }
        | ShellCall::Withdraw { .. }
        | ShellCall::Served { .. } => Again::Once,
        _ => Again::Never,
    }
}

/// The request asking the daemon `call` as one of its actions of the shell.
fn request_of(call: &ShellCall) -> Result<InvokeRequest, NotAvailable> {
    let (action, input) = action_of(call).map_err(NotAvailable::Refused)?;
    Ok(InvokeRequest::plain(
        RemoteActionTarget {
            provider: SHELL_ACTIONS.to_owned(),
            address: tilo_actions::ActionAddress::new(SHELL_ACTIONS, action),
        },
        input,
    ))
}

/// The answer a shell action's output carries.
fn reply_from(output: tilo_actions::ActionOutput) -> Result<ShellReply, NotAvailable> {
    reply_of(output.value.unwrap_or_default()).map_err(NotAvailable::Refused)
}

/// The end of the link the daemon handed this shell: its own actions' calls reach the providers
/// this shell serves, as the caller the daemon names, with what the person typed answering a
/// call's record put back into its approval.
fn open(
    stream: std::os::unix::net::UnixStream,
    served: &Arc<Mutex<HashMap<String, Served>>>,
    runtime: &tokio::runtime::Handle,
    serve: Serve,
) -> std::io::Result<Link> {
    let served = Arc::clone(served);
    let runtime = runtime.clone();
    Link::open(
        stream,
        Box::new(move |frame: &RemoteActionFrame| {
            let provider = match &frame.message {
                RemoteActionMessage::Invoke(request) => request.target.provider.clone(),
                RemoteActionMessage::CatalogueRequest { query, .. } => query
                    .provider
                    .clone()
                    .or_else(|| query.target.as_ref().map(|target| target.resource.clone()))
                    .unwrap_or_default(),
                _ => String::new(),
            };
            let answers = served
                .lock_recover()
                .get(&provider)
                .map(|served| Arc::clone(&served.answers))
                .ok_or(ActionCallError::UnknownAction)?;
            // Who the call is the daemon's word, on the link it made for this shell alone.
            let named = frame.named.clone().unwrap_or_default();
            let caller = named.caller.ok_or_else(|| ActionCallError::Refused {
                reason: "the daemon names who calls a provider the shell serves".to_owned(),
            })?;
            Ok((
                Answering {
                    answers,
                    typed: Arc::new(named.typed),
                    runtime: runtime.clone(),
                },
                caller.carried(),
            ))
        }),
        serve,
    )
}

/// A provider this shell serves, answering one call the daemon made: what the person typed
/// answering the call's record goes back into the approve it answers, on this device alone. Each
/// call runs on the shell's runtime, off the link's own thread: a provider that asks the daemon
/// in turn holds up no other call.
#[derive(Clone)]
struct Answering {
    answers: Arc<dyn ActionProvider + Send + Sync>,
    typed: Arc<Vec<zeroize::Zeroizing<String>>>,
    runtime: tokio::runtime::Handle,
}

impl Answering {
    /// `call` of the provider, run on the shell's runtime, its answer handed back once it comes.
    fn run<T: Send + 'static>(
        &self,
        call: impl FnOnce(&(dyn ActionProvider + Send + Sync)) -> Pending<Result<T, ActionCallError>>
        + Send
        + 'static,
    ) -> Pending<Result<T, ActionCallError>> {
        let (done, answer) = tilo_actions::remote::pending();
        let answers = Arc::clone(&self.answers);
        let runtime = self.runtime.clone();
        self.runtime.spawn_blocking(move || {
            let answered = call(answers.as_ref());
            runtime.spawn(async move {
                done.complete(answered.await.unwrap_or(Err(ActionCallError::Unanswered)));
            });
        });
        answer
    }
}

impl ActionProvider for Answering {
    fn wrapped(&self) -> Option<&dyn ActionProvider> {
        Some(self.answers.as_ref())
    }

    fn query(
        &self,
        caller: &Caller,
        query: tilo_actions::remote::CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        let caller = caller.clone();
        self.run(move |answers| answers.query(&caller, query))
    }

    fn invoke(
        &self,
        caller: &Caller,
        mut request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        if !self.typed.is_empty() {
            match &mut request.confirmation {
                Some(tilo_actions::remote::Confirmation::Asked(approval)) => {
                    approval.typed.clone_from(self.typed.as_ref());
                }
                _ => {
                    return Pending::ready(Err(ActionCallError::InvalidRequest {
                        reason: "typed answers go with the approve of a call's record alone"
                            .to_owned(),
                    }));
                }
            }
        }
        let caller = caller.clone();
        self.run(move |answers| answers.invoke(&caller, request))
    }

    fn observe(&self, caller: &Caller, id: &InvocationId) -> Option<InvocationState> {
        let _entered = self.runtime.enter();
        self.answers.observe(caller, id)
    }

    fn cancel(&self, caller: &Caller, id: &InvocationId) -> Pending<Result<(), ActionCallError>> {
        let (caller, id) = (caller.clone(), *id);
        self.run(move |answers| answers.cancel(&caller, &id))
    }
}

impl ShellClient {
    /// Open the shell's connection over `link`, the shell link the daemon made and handed this
    /// process, and what resolves once it ended. `serve` answers a call one of the providers this
    /// shell serves is asked, as the host that runs it answers calls (`tilo_action_calls::serve`):
    /// this crate links none of that machinery itself.
    ///
    /// # Panics
    /// Outside a tokio runtime: the shell's waits run on the one it is opened on.
    #[must_use]
    #[expect(
        clippy::expect_used,
        reason = "a process with no descriptors left for a socket pair has no shell to run"
    )]
    pub fn open(link: tokio::net::UnixStream, serve: Serve) -> (Self, ConnectionEnd) {
        let served = Arc::default();
        let runtime = tokio::runtime::Handle::current();
        let stream = link
            .into_std()
            .and_then(|stream| open(stream, &served, &runtime, serve))
            .unwrap_or_else(|error| {
                // A link that cannot be carried is one that ended: every ask hears so.
                tracing::warn!(%error, "the shell link the daemon handed does not open");
                let (ours, _theirs) = std::os::unix::net::UnixStream::pair()
                    .expect("a socket pair is always available");
                open(ours, &served, &runtime, serve).expect("a fresh socket pair opens")
            });
        let closed = stream.closed();
        let shell = Self(Arc::new(Shell {
            first: stream,
            relink: OnceLock::new(),
            served,
            runtime,
            generation: tokio::sync::watch::channel(0).0,
            serve,
        }));
        (
            shell,
            Box::pin(async move {
                let _ = closed.await;
            }),
        )
    }

    /// Ask `socket`, this device's daemon, for a new link for this seat whenever the link ends,
    /// until this client is dropped: what keeps a desktop working while its daemon restarts.
    /// `wake` is called when the link moved, so the session shows the wait and hides it.
    pub fn following(
        &self,
        _end: ConnectionEnd,
        socket: std::path::PathBuf,
        wake: Option<Arc<dyn Fn() + Send + Sync>>,
    ) {
        let served = Arc::clone(&self.0.served);
        let runtime = self.0.runtime.clone();
        let serve = self.0.serve;
        let kept = Relink::keep(
            self.0.first.clone(),
            Box::new(move || request_link(&socket)),
            Box::new(move |stream| open(stream, &served, &runtime, serve)),
        );
        let relink = match kept {
            Ok(relink) => relink,
            Err(error) => {
                tracing::warn!(%error, "this shell's link is not kept across its daemon's restarts");
                return;
            }
        };
        // Every provider this shell serves is offered on the new link before anything asks on it:
        // what the daemon knew of the old one went with it.
        let served = Arc::clone(&self.0.served);
        relink.on_link(Arc::new(move |link: &Link| replay(link, &served)));
        let generation = self.0.generation.clone();
        relink.on_status(Arc::new(move |status: &LinkStatus| {
            if *status == LinkStatus::Linked {
                generation.send_modify(|count| *count = count.wrapping_add(1));
            }
            if let Some(wake) = &wake {
                wake();
            }
        }));
        if self.0.relink.set(relink).is_err() {
            tracing::warn!("this shell's link was followed already");
        }
    }

    /// End this shell's link: the daemon lets go of the seat it held for it, and no follower of
    /// this client asks for another. What a session does as it ends, so the session that starts on
    /// the same seat next finds it free, however many holders of this client are still about.
    pub fn end(&self) {
        if let Some(relink) = self.0.relink.get() {
            relink.stop();
        }
        self.0.first.end();
    }

    /// The link as it stands: what a call made now travels on, or what it waits for.
    fn link(&self) -> Result<Link, ShellLink> {
        match self.0.relink.get() {
            Some(relink) => relink.link().map_err(ShellLink::from),
            None if self.0.first.ended().is_some() => Err(ShellLink::Reconnecting),
            None => Ok(self.0.first.clone()),
        }
    }

    /// The descriptors the daemon handed over on this link, by their numbers on it: a call that
    /// names one takes it.
    #[must_use]
    pub fn handed(&self) -> Handed {
        Handed(self.clone())
    }

    /// The runtime this shell's waits run on.
    #[must_use]
    pub fn runtime(&self) -> tokio::runtime::Handle {
        self.0.runtime.clone()
    }

    /// Which link this is: a follower that sees another reads its subscriptions again.
    #[must_use]
    pub fn generation(&self) -> u64 {
        *self.0.generation.borrow()
    }

    /// Keep the link of this generation alone. Launch tickets and the descriptors they admit
    /// belong to the daemon that issued them. Even a call polled after a reconnect must use
    /// that same link or fail.
    #[must_use]
    pub fn for_generation(&self, generation: u64) -> Option<Self> {
        let link = self.link().ok()?;
        // A relink installs its link before reporting Linked to followers. Check the counter
        // of the link itself too, after taking the link, to cover that interval.
        if self.link_status() != ShellLink::Linked
            || self.generation() != generation
            || self
                .0
                .relink
                .get()
                .is_some_and(|kept| kept.generation() != generation)
            || link.ended().is_some()
        {
            return None;
        }
        Some(Self(Arc::new(Shell {
            first: link,
            relink: OnceLock::new(),
            served: Arc::clone(&self.0.served),
            runtime: self.runtime(),
            generation: tokio::sync::watch::channel(generation).0,
            serve: self.0.serve,
        })))
    }

    /// Watch for a new link: reading the value says which link stands now.
    #[must_use]
    pub fn linking(&self) -> tokio::sync::watch::Receiver<u64> {
        self.0.generation.subscribe()
    }

    /// Whether the link reaches the daemon now, or what it is waiting for.
    #[must_use]
    pub fn link_status(&self) -> ShellLink {
        match self.0.relink.get() {
            Some(relink) => relink.status().into(),
            None if self.0.first.ended().is_some() => ShellLink::Reconnecting,
            None => ShellLink::Linked,
        }
    }

    /// Ask the device `call`.
    ///
    /// # Errors
    /// The daemon refused it, or the link is down.
    pub async fn call(&self, call: ShellCall) -> Result<ShellReply, NotAvailable> {
        let again = again(&call);
        let request = request_of(&call)?;
        let output = match self.0.relink.get() {
            Some(relink) => relink.call(None, request, again).await,
            None => match self.link() {
                Ok(link) => link.call(None, request).await,
                Err(_) => {
                    return Err(NotAvailable::ConnectionFailed(std::io::Error::new(
                        std::io::ErrorKind::BrokenPipe,
                        "the shell's link to its daemon ended",
                    )));
                }
            },
        };
        reply_from(output.map_err(|error| unlinked(&error))?)
    }

    /// Tell the device `call` without waiting for its answer: the link writes what it is told in
    /// the order it is told, so a call made after this one reaches the daemon after it. The answer
    /// is dropped. What a call that must arrive on the link in order needs, where the daemon's
    /// answer may be slow.
    pub fn tell(&self, call: &ShellCall) {
        let (Ok(link), Ok(request)) = (self.link(), request_of(call)) else {
            return;
        };
        drop(link.client().invoke(&Caller::local_system(), request));
    }

    /// Ask the daemon `frame` as it stands: one of the device's dispatch's, as the person or as
    /// who it names.
    #[must_use]
    pub fn ask_frame(
        &self,
        frame: RemoteActionFrame,
    ) -> Pending<Result<RemoteActionMessage, ActionCallError>> {
        match self.link() {
            // An ask the link's end answered is told the daemon is gone, in the person's words,
            // never the line's own word for its end.
            Ok(link) => {
                let asked_on = link.clone();
                link.client()
                    .ask_frame(frame)
                    .map(move |answer| match answer {
                        Err(ActionCallError::Unavailable { .. })
                            if asked_on.client().ended() || asked_on.ended().is_some() =>
                        {
                            Err(not_answering())
                        }
                        answer => answer,
                    })
            }
            Err(ShellLink::Unreachable { why }) => {
                tracing::warn!(%why, "the device's daemon is not answering this shell's link");
                Pending::ready(Err(not_answering()))
            }
            Err(_) => Pending::ready(Err(ActionCallError::Unavailable {
                reason: TILO_RECONNECTING.to_owned(),
            })),
        }
    }

    /// Ask the device's one dispatch `message` in `workspace` (none: the device's own), as this
    /// shell's person: the frame that answers it.
    ///
    /// # Errors
    /// The link is down, or the dispatch answered nothing.
    pub async fn act(
        &self,
        workspace: Option<String>,
        message: RemoteActionMessage,
    ) -> Result<RemoteActionMessage, NotAvailable> {
        let mut frame = RemoteActionFrame::new(message);
        frame.workspace = workspace;
        match self.ask_frame(frame).await {
            Some(Ok(answer)) => Ok(answer),
            Some(Err(error)) => Err(unlinked(&error)),
            None => Err(unlinked(&ActionCallError::Unanswered)),
        }
    }

    /// The device's one dispatch, as this shell's person, on this link.
    #[must_use]
    pub fn dispatch(&self) -> ShellDispatch {
        ShellDispatch::new(self.clone())
    }

    /// Serve `provider`, a provider of the shell's own ([`crate::wire::shell::serves`]), on the
    /// device's dispatch with `answers`, offering what `catalogue` lists: each call the dispatch
    /// admits reaches `answers` as the caller it admitted it for, until the shell withdraws it or
    /// its link ends. It is offered again on each new link.
    ///
    /// # Errors
    /// The daemon refused the provider: not the shell's own, or served by another already.
    pub async fn provide(
        &self,
        provider: &str,
        catalogue: &CataloguePage,
        answers: Arc<dyn ActionProvider + Send + Sync>,
    ) -> Result<Provided, NotAvailable> {
        {
            let mut served = self.0.served.lock_recover();
            // A provider this shell served already is its own: it is not taken over in its place.
            if served.contains_key(provider) {
                return Err(NotAvailable::Refused(format!(
                    "{provider} is served on this shell already"
                )));
            }
            served.insert(
                provider.to_owned(),
                Served {
                    catalogue: catalogue.clone(),
                    answers,
                },
            );
        }
        match self
            .call(ShellCall::Provide {
                provider: provider.to_owned(),
                catalogue: catalogue.clone(),
            })
            .await
        {
            // A link that ended offers it again when it comes back.
            Ok(ShellReply::Providing) | Err(NotAvailable::ConnectionFailed(_)) => Ok(Provided {
                shell: self.clone(),
                provider: provider.to_owned(),
            }),
            refused => {
                self.0.served.lock_recover().remove(provider);
                Err(match refused {
                    Err(refused) => refused,
                    Ok(other) => NotAvailable::Refused(format!(
                        "the daemon answered a provider with {other:?}"
                    )),
                })
            }
        }
    }

    /// Hand the daemon `connection`, made on this shell's app socket, to serve: as the launch
    /// `app` names by its ticket when the shell attested it (its `process` number is filled here
    /// from the pidfd of the connecting process), or as a client admitted by what it presents.
    /// From here on the connection speaks to the daemon directly.
    ///
    /// # Errors
    /// The link is down, or the daemon refused the vouch.
    pub async fn vouch(
        &self,
        connection: OwnedFd,
        app: Option<(VouchedApp, OwnedFd)>,
    ) -> Result<(), NotAvailable> {
        self.hand(HandedTo::Collaboration, connection, app, None)
            .await
    }

    /// Hand the daemon's identity service `connection`, made on this shell's socket for it, to
    /// serve as a client that presents itself.
    ///
    /// # Errors
    /// The link is down, or the daemon refused the connection.
    pub async fn hand_identity(&self, connection: OwnedFd) -> Result<(), NotAvailable> {
        self.hand(HandedTo::Identity, connection, None, None).await
    }

    /// Hand the daemon `connection`, which `program`, one of the person's own programs the person
    /// said yes to, made at this login's API socket, to serve as Tilo's API for them, with
    /// `process`, a pidfd of the program's process.
    ///
    /// # Errors
    /// The link is down, or the daemon refused the connection.
    pub async fn hand_api(
        &self,
        connection: OwnedFd,
        process: OwnedFd,
        program: VouchedProgram,
    ) -> Result<(), NotAvailable> {
        self.hand(HandedTo::Api, connection, None, Some((program, process)))
            .await
    }

    /// Hand the daemon `connection`, which `program`, an agent program of the person's they said
    /// yes to, made at this login's agent socket, to serve over MCP as the person's agent for that
    /// program, with `process`, a pidfd of the program's process.
    ///
    /// # Errors
    /// The link is down, or the daemon refused the connection.
    pub async fn hand_agent(
        &self,
        connection: OwnedFd,
        process: OwnedFd,
        program: VouchedProgram,
    ) -> Result<(), NotAvailable> {
        self.hand(HandedTo::Agent, connection, None, Some((program, process)))
            .await
    }

    /// Hand the daemon `connection`, the link a launcher of this shell's launch `app` made at the
    /// session's native socket for the package's native part, to serve as that package's
    /// ([`HandedTo::Native`]).
    ///
    /// # Errors
    /// The link is down, or the daemon refused the connection.
    pub async fn hand_native(
        &self,
        connection: OwnedFd,
        app: (VouchedApp, OwnedFd),
    ) -> Result<(), NotAvailable> {
        self.hand(HandedTo::Native, connection, Some(app), None)
            .await
    }

    /// A connection the daemon carries as one link of this shell's live session
    /// (`tilo_live::link`): one end of a pair made here, the other handed over on this link.
    ///
    /// # Errors
    /// The link is down, or the daemon runs no live session.
    pub async fn live(&self) -> Result<tokio::net::UnixStream, NotAvailable> {
        self.paired(HandedTo::Live).await
    }

    /// A connection the daemon carries as one link of this shell's device VPN
    /// (`device_vpn::link`): one end of a pair made here, the other handed over on this link.
    ///
    /// # Errors
    /// The link is down, or the daemon serves no device VPN.
    pub async fn device_vpn(&self) -> Result<tokio::net::UnixStream, NotAvailable> {
        self.paired(HandedTo::DeviceVpn).await
    }

    /// A connection the daemon carries as one link of the person's speakers and remote audio:
    /// one end of a pair made here, the other handed over on this link.
    ///
    /// # Errors
    /// The link is down, or the daemon serves no speakers link.
    pub async fn speakers(&self) -> Result<tokio::net::UnixStream, NotAvailable> {
        self.paired(HandedTo::Speakers).await
    }

    /// One end of a pair made here, the other handed to the daemon as `to`.
    async fn paired(&self, to: HandedTo) -> Result<tokio::net::UnixStream, NotAvailable> {
        let (ours, theirs) = std::os::unix::net::UnixStream::pair()?;
        self.hand(to, OwnedFd::from(theirs), None, None).await?;
        ours.set_nonblocking(true)?;
        Ok(tokio::net::UnixStream::from_std(ours)?)
    }

    /// Hand the daemon `connection` as `to`, naming the program that made it, and handing a pidfd
    /// of its process, where the shell knows it. The descriptors and the call naming them go on
    /// one link.
    async fn hand(
        &self,
        to: HandedTo,
        connection: OwnedFd,
        app: Option<(VouchedApp, OwnedFd)>,
        program: Option<(VouchedProgram, OwnedFd)>,
    ) -> Result<(), NotAvailable> {
        let link = self.link().map_err(|status| {
            NotAvailable::ConnectionFailed(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                format!("the shell's link is not standing: {status:?}"),
            ))
        })?;
        let connection = link.hand(connection)?;
        let app = match app {
            Some((mut app, process)) => {
                app.process = link.hand(process)?;
                Some(app)
            }
            None => None,
        };
        let program = match program {
            Some((mut program, process)) => {
                program.process = link.hand(process)?;
                Some(program)
            }
            None => None,
        };
        let call = ShellCall::Vouch(crate::wire::shell::Vouch {
            connection,
            app,
            to,
            program,
        });
        let output = link
            .call(None, request_of(&call)?)
            .await
            .map_err(|error| unlinked(&error))?;
        match reply_from(output)? {
            ShellReply::Vouched => Ok(()),
            other => Err(NotAvailable::Refused(format!(
                "the daemon answered a vouch with {other:?}"
            ))),
        }
    }

    /// Ask the daemon to launch `ask` as this shell's person: the order this shell starts it by,
    /// once the daemon decided and recorded it.
    ///
    /// # Errors
    /// The daemon refused the launch, or the link is down.
    pub async fn launch(
        &self,
        ask: crate::wire::shell::LaunchAsk,
    ) -> Result<crate::wire::shell::LaunchOrder, NotAvailable> {
        match self.call(ShellCall::Launch(ask)).await? {
            ShellReply::Launching(answer) => answer.map_err(NotAvailable::Refused),
            other => Err(NotAvailable::Refused(format!(
                "the daemon answered a launch with {other:?}"
            ))),
        }
    }

    /// The device's dispatch of this shell's person's calls, as a counter: its value now when
    /// `after` names another, and otherwise once the dispatch moves, waiting at most `wait`.
    ///
    /// # Errors
    /// The link is down.
    pub async fn dispatch_state(
        &self,
        after: Option<u64>,
        wait: std::time::Duration,
    ) -> Result<u64, NotAvailable> {
        let wait_ms = u32::try_from(wait.as_millis()).unwrap_or(u32::MAX);
        match self
            .call(ShellCall::DispatchState { after, wait_ms })
            .await?
        {
            ShellReply::DispatchState(state) => Ok(state),
            other => Err(NotAvailable::Refused(format!(
                "the daemon answered a dispatch's state with {other:?}"
            ))),
        }
    }

    /// The launches the daemon ordered this shell to start, waited for until there is one.
    ///
    /// # Errors
    /// The link is down.
    pub async fn orders(&self) -> Result<Vec<crate::wire::shell::LaunchOrder>, NotAvailable> {
        match self.call(ShellCall::Orders).await? {
            ShellReply::Orders(orders) => Ok(orders),
            other => Err(NotAvailable::Refused(format!(
                "the daemon answered a follow of its orders with {other:?}"
            ))),
        }
    }

    /// Tell the daemon the ordered launch `ticket` runs as `pid`, pinned by `process` (its pidfd),
    /// held at its launch hold: answered once the daemon bound the process to the launch.
    ///
    /// # Errors
    /// The daemon refused the process, or the link is down.
    pub async fn started(
        &self,
        ticket: u64,
        pid: u32,
        window: Option<u64>,
        process: OwnedFd,
    ) -> Result<(), NotAvailable> {
        let link = self.standing_link()?;
        let process = link.hand(process)?;
        let call = ShellCall::Started {
            ticket,
            pid,
            process,
            window,
        };
        let output = link
            .call(None, request_of(&call)?)
            .await
            .map_err(|error| unlinked(&error))?;
        match reply_from(output)? {
            ShellReply::Started(answer) => answer.map_err(NotAvailable::Refused),
            other => Err(NotAvailable::Refused(format!(
                "the daemon answered a started launch with {other:?}"
            ))),
        }
    }

    /// Tell the daemon what became of the launch `ticket` this shell started.
    ///
    /// # Errors
    /// The daemon knows no such launch, or the link is down.
    pub async fn launch_event(
        &self,
        ticket: u64,
        event: crate::wire::shell::LaunchEvent,
    ) -> Result<(), NotAvailable> {
        match self.call(ShellCall::LaunchEvent { ticket, event }).await? {
            ShellReply::Noted(answer) => answer.map_err(NotAvailable::Refused),
            other => Err(NotAvailable::Refused(format!(
                "the daemon answered a launch's event with {other:?}"
            ))),
        }
    }

    /// Bind the process `process` pins (a pidfd), which `adopt` describes, to a launch the daemon
    /// decides now: its ticket.
    ///
    /// # Errors
    /// The daemon refused the launch, or the link is down.
    pub async fn adopt(
        &self,
        mut adopt: crate::wire::shell::Adopt,
        process: OwnedFd,
    ) -> Result<u64, NotAvailable> {
        let link = self.standing_link()?;
        adopt.process = link.hand(process)?;
        let call = ShellCall::Adopt(adopt);
        let output = link
            .call(None, request_of(&call)?)
            .await
            .map_err(|error| unlinked(&error))?;
        match reply_from(output)? {
            ShellReply::Adopted(answer) => answer.map_err(NotAvailable::Refused),
            other => Err(NotAvailable::Refused(format!(
                "the daemon answered an adopted launch with {other:?}"
            ))),
        }
    }

    /// Attach a mapped Browser window's memory on the link that issued
    /// `ticket`. A restart must make its own decision about the same launch.
    #[cfg(target_os = "linux")]
    pub async fn retain_page(
        &self,
        ticket: u64,
        instance: u64,
        item: &str,
        memory: OwnedFd,
        restore: bool,
    ) -> Result<(), NotAvailable> {
        if ticket == 0 || instance == 0 || !runtime_portal::process_link::page_item(item) {
            return Err(NotAvailable::Refused(
                "invalid Browser window or item".into(),
            ));
        }
        let link = self.standing_link()?;
        let call = ShellCall::RetainPage {
            ticket,
            instance,
            item: item.to_owned(),
            memory: link.hand(memory)?,
            restore,
        };
        let output = link
            .call(None, request_of(&call)?)
            .await
            .map_err(|error| unlinked(&error))?;
        match reply_from(output)? {
            ShellReply::PageRetained => Ok(()),
            _ => Err(NotAvailable::Refused(
                "unexpected Browser retention reply".into(),
            )),
        }
    }

    /// Confirm the renderer accepted this exact page on the same connection
    /// as its tentative restoration. A confirmation is never sent again.
    #[cfg(target_os = "linux")]
    pub async fn confirm_page(
        &self,
        ticket: u64,
        instance: u64,
        item: &str,
    ) -> Result<(), NotAvailable> {
        if ticket == 0 || instance == 0 || !runtime_portal::process_link::page_item(item) {
            return Err(NotAvailable::Refused(
                "invalid Browser window or item".into(),
            ));
        }
        let link = self.standing_link()?;
        let call = ShellCall::ConfirmPage {
            ticket,
            instance,
            item: item.to_owned(),
        };
        let output = link
            .call(None, request_of(&call)?)
            .await
            .map_err(|error| unlinked(&error))?;
        match reply_from(output)? {
            ShellReply::PageConfirmed => Ok(()),
            _ => Err(NotAvailable::Refused(
                "unexpected Browser confirmation reply".into(),
            )),
        }
    }

    /// Release a closed window or a refused handover on this link alone.
    #[cfg(target_os = "linux")]
    pub async fn release_page(&self, ticket: u64, instance: u64) -> Result<(), NotAvailable> {
        let link = self.standing_link()?;
        let call = ShellCall::ReleasePage { ticket, instance };
        let output = link
            .call(None, request_of(&call)?)
            .await
            .map_err(|error| unlinked(&error))?;
        match reply_from(output)? {
            ShellReply::PageReleased => Ok(()),
            _ => Err(NotAvailable::Refused(
                "unexpected Browser release reply".into(),
            )),
        }
    }

    /// The link that stands now, for a call whose descriptors and frame go on one link.
    fn standing_link(&self) -> Result<Link, NotAvailable> {
        self.link().map_err(|status| {
            NotAvailable::ConnectionFailed(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                format!("the shell's link is not standing: {status:?}"),
            ))
        })
    }

    /// A packet socket to the device's tilolang processes, for one ask
    /// (`runtime_portal::device_processes`): admitted on the shell's own link, then handed over on
    /// the daemon's native socket with the secret it answered ([`hand_processes`]).
    ///
    /// # Errors
    /// The daemon refused it, or its socket does not answer.
    #[cfg(target_os = "linux")]
    pub async fn processes(&self) -> Result<OwnedFd, NotAvailable> {
        let (socket, secret) = match self.call(ShellCall::Processes).await? {
            ShellReply::Processes { socket, secret } => (socket, secret),
            other => {
                return Err(NotAvailable::Refused(format!(
                    "the daemon answered a hand-over with {other:?}"
                )));
            }
        };
        tokio::task::spawn_blocking(move || hand_processes(&socket, &secret))
            .await
            .map_err(|error| NotAvailable::Refused(format!("the hand-over did not run: {error}")))?
    }

    /// How the person's workspaces stand: the resources of `crate::wire::shell::view`,
    /// read and followed.
    #[must_use]
    pub fn standing(&self) -> Standing {
        Standing(self.clone())
    }
}

/// The descriptors the daemon handed the shell on its link that stands now.
#[derive(Clone)]
pub struct Handed(ShellClient);

impl Handed {
    /// The descriptor the daemon handed as `number`, taken: `None` once taken, or for one it
    /// never handed on the link that stands.
    #[must_use]
    pub fn take(&self, number: u32) -> Option<OwnedFd> {
        self.0.link().ok()?.take(number)
    }
}

/// A provider the shell serves on the device's dispatch ([`ShellClient::provide`]). Dropping it
/// leaves it served until the link ends; [`Self::withdraw`] ends it sooner.
pub struct Provided {
    shell: ShellClient,
    provider: String,
}

impl Provided {
    /// Offer what `catalogue` lists from now on: what the dispatch lists, and admits calls of.
    /// The daemon is handed it again on a new link, so a link that ended is no error here.
    ///
    /// # Errors
    /// The daemon refused the catalogue.
    pub async fn publish(&self, catalogue: &CataloguePage) -> Result<(), NotAvailable> {
        let served = self
            .shell
            .0
            .served
            .lock_recover()
            .get_mut(&self.provider)
            .map(|entry| entry.catalogue = catalogue.clone());
        if served.is_none() {
            return Err(NotAvailable::Refused(format!(
                "{} is served on this shell no more",
                self.provider
            )));
        }
        match self
            .shell
            .call(ShellCall::Provide {
                provider: self.provider.clone(),
                catalogue: catalogue.clone(),
            })
            .await
        {
            Ok(_) | Err(NotAvailable::ConnectionFailed(_)) => Ok(()),
            Err(refused) => Err(refused),
        }
    }

    /// Serve it no more: the dispatch finds no such provider from now on.
    pub fn withdraw(self) {
        self.shell.0.served.lock_recover().remove(&self.provider);
        self.shell.tell(&ShellCall::Withdraw {
            provider: self.provider,
        });
    }
}

/// Offer every provider this shell serves on `link`, a new one: what the daemon knew of the old
/// one went with it.
fn replay(link: &Link, served: &Mutex<HashMap<String, Served>>) {
    let offers: Vec<(String, CataloguePage)> = served
        .lock_recover()
        .iter()
        .map(|(provider, served)| (provider.clone(), served.catalogue.clone()))
        .collect();
    for (provider, catalogue) in offers {
        let call = ShellCall::Provide {
            provider: provider.clone(),
            catalogue,
        };
        let Ok(request) = request_of(&call) else {
            continue;
        };
        let offered = link
            .client()
            .invoke(&Caller::local_system(), request)
            .wait_timeout(std::time::Duration::from_secs(10));
        if !matches!(offered, Ok(Some(Ok(_)))) {
            tracing::warn!(
                provider,
                "the daemon is handed this provider's steps no more"
            );
        }
    }
}

/// How the person's workspaces stand, as the daemon publishes them
/// (`crate::wire::shell::view`). Cheap to clone.
#[derive(Clone)]
pub struct Standing(ShellClient);

/// How long one follow of a resource is held at the daemon before it answers as it stands.
const FOLLOW_WAIT: std::time::Duration = std::time::Duration::from_secs(25);

impl Standing {
    /// What `resource` reads now; `None` when nothing publishes it.
    ///
    /// # Errors
    /// The daemon refused the read, or the link is down.
    pub async fn snapshot(&self, resource: &str) -> Result<Snapshot, NotAvailable> {
        let read = self.read(resource, None, 0).await?;
        Ok(Snapshot {
            revision: read.at.revision,
            reading: read.reading,
        })
    }

    /// `resource`'s reading now, and each time it changes: each follow names where the last
    /// stood, so a follower that lost its link reads on from there on the next, and one whose
    /// daemon restarted reads what stands now.
    ///
    /// # Errors
    /// The daemon refused the read, or the link is down.
    pub async fn watch(&self, resource: &str) -> Result<StandingStream, NotAvailable> {
        // The first reading answers whether the daemon publishes it to this shell at all.
        let first = self.read(resource, None, 0).await?;
        Ok(StandingStream {
            standing: self.clone(),
            resource: resource.to_owned(),
            at: Arc::new(tokio::sync::Mutex::new((None, Some(first)))),
        })
    }

    async fn read(
        &self,
        resource: &str,
        after: Option<StandingAt>,
        wait_ms: u32,
    ) -> Result<crate::wire::shell::StandingReading, NotAvailable> {
        match self
            .0
            .call(ShellCall::Standing {
                resource: resource.to_owned(),
                after,
                wait_ms,
            })
            .await?
        {
            ShellReply::Standing(reading) => Ok(reading),
            other => Err(NotAvailable::Refused(format!(
                "the daemon answered a reading with {other:?}"
            ))),
        }
    }

    /// Invoke `action` of `resource` with `arguments`.
    ///
    /// # Errors
    /// The host refuses the call or the link is down. A refusal by the API is a
    /// [`crate::wire::Receipt::Refused`], not an error.
    pub async fn invoke(
        &self,
        resource: &str,
        action: &str,
        arguments: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<crate::wire::Receipt, NotAvailable> {
        match self
            .0
            .call(ShellCall::StandingInvoke {
                resource: resource.to_owned(),
                action: action.to_owned(),
                arguments: arguments.clone(),
            })
            .await?
        {
            ShellReply::StandingInvoked(receipt) => Ok(receipt),
            other => Err(NotAvailable::Refused(format!(
                "the daemon answered an invocation with {other:?}"
            ))),
        }
    }
}

/// A followed resource's readings, as it stands and then on each change.
#[derive(Clone)]
pub struct StandingStream {
    standing: Standing,
    resource: String,
    /// Where the last reading stood, and the first one still to hand out.
    #[allow(clippy::type_complexity, reason = "one follower's own state")]
    at: Arc<
        tokio::sync::Mutex<(
            Option<StandingAt>,
            Option<crate::wire::shell::StandingReading>,
        )>,
    >,
}

impl StandingStream {
    /// The next reading: the one standing now, then each one that differs.
    ///
    /// # Errors
    /// The daemon refused the read, or the link stayed down past its bound.
    pub async fn read(&self) -> Result<Reading, NotAvailable> {
        let (after, first) = {
            let mut at = self.at.lock().await;
            let first = at.1.take();
            if let Some(first) = &first {
                at.0 = Some(first.at);
            }
            (at.0, first)
        };
        if let Some(first) = first {
            return Ok(Reading {
                resource: self.resource.clone(),
                revision: first.at.revision,
                reading: first.reading,
            });
        }
        let wait_ms = u32::try_from(FOLLOW_WAIT.as_millis()).unwrap_or(u32::MAX);
        loop {
            let read = self.standing.read(&self.resource, after, wait_ms).await?;
            if Some(read.at) != after {
                self.at.lock().await.0 = Some(read.at);
                return Ok(Reading {
                    resource: self.resource.clone(),
                    revision: read.at.revision,
                    reading: read.reading,
                });
            }
        }
    }
}

/// Hand the device's tilolang processes one end of a packet socket pair on the daemon's native
/// socket at `socket`, with `secret`, the one-use secret the daemon answered this shell's
/// [`ShellCall::Processes`] with ([`crate::wire::shell::SHELL_PROCESSES`]), and answer the other
/// end. The daemon admits the hand-over by the account the kernel names for this connection and
/// by the secret.
///
/// # Errors
/// The daemon's socket does not answer, or the daemon refused the hand-over.
#[cfg(target_os = "linux")]
pub fn hand_processes(
    socket: &std::path::Path,
    secret: &[u8; crate::wire::shell::SHELL_SECRET_BYTES],
) -> Result<OwnedFd, NotAvailable> {
    use std::io::BufRead as _;
    let refused = |what: String| {
        NotAvailable::Refused(format!(
            "the device's processes at {}: {what}",
            socket.display()
        ))
    };
    let stream = tilo_socket::connect(socket)?;
    stream.set_read_timeout(Some(std::time::Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(std::time::Duration::from_secs(10)))?;
    let (ours, theirs) = runtime_portal::packet::pair()?;
    let secret = secret.iter().fold(String::new(), |mut hex, byte| {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
        hex
    });
    let request = serde_json::json!({
        "native": crate::wire::shell::SHELL_PROCESSES,
        "secret": secret,
    })
    .to_string()
        + "\n";
    runtime_portal::fd_transport::send_with_fd(&stream, request.as_bytes(), &theirs)?;
    drop(theirs);
    let mut answer = String::new();
    std::io::BufReader::new(&stream).read_line(&mut answer)?;
    let answer: serde_json::Value = serde_json::from_str(&answer)
        .map_err(|error| refused(format!("an answer that does not read: {error}")))?;
    if let Some(why) = answer.get("error").and_then(serde_json::Value::as_str) {
        return Err(refused(format!("the hand-over was refused: {why}")));
    }
    if answer.get("handed").and_then(serde_json::Value::as_bool) != Some(true) {
        return Err(refused(format!("no hand-over: {answer}")));
    }
    Ok(ours)
}

/// Ask this device's daemon at `socket` for a shell link for the seat this process is, and take
/// the link it answers with: the one typed request that establishes a shell link, made on the
/// daemon's own socket. It is what the daemon started this shell with, and what a shell asks for
/// again when its link ends.
fn request_link(socket: &std::path::Path) -> Result<std::os::unix::net::UnixStream, String> {
    use std::io::Write as _;
    let complain = |what: &str| format!("{what} at {}: ", socket.display());
    let mut stream = tilo_socket::connect(socket)
        .map_err(|error| format!("{}{error}", complain("this device's daemon")))?;
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(10)));
    let request = b"{\"native\":\"shells#link\"}\n";
    stream
        .write_all(request)
        .map_err(|error| format!("{}{error}", complain("this device's daemon")))?;
    let (bytes, descriptors) = runtime_portal::fd_transport::recv_with_fds(&stream)
        .map_err(|error| format!("{}{error}", complain("this device's daemon")))?;
    let answer: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|error| format!("{}an answer that does not read: {error}", complain("")))?;
    if answer.get("sign_in").and_then(serde_json::Value::as_bool) == Some(true) {
        return Err(crate::wire::shell::SIGN_IN_AGAIN.to_owned());
    }
    if let Some(why) = answer.get("error").and_then(serde_json::Value::as_str) {
        return Err(format!("{}a shell link was refused: {why}", complain("")));
    }
    let Some(descriptor) = descriptors.into_iter().next() else {
        return Err(format!("{}no shell link: {answer}", complain("")));
    };
    Ok(std::os::unix::net::UnixStream::from(descriptor))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A call holding a launch ticket cannot switch to the new daemon, even if it is first
    /// polled after a relink. The shell itself keeps following the new connection.
    #[tokio::test]
    async fn a_generation_holds_just_the_link_that_issued_its_tickets() {
        use tokio::io::AsyncBufReadExt as _;
        use tokio::time::timeout;

        let dir = tilo_test_env::runtime_tempdir().unwrap();
        let socket = dir.path().join("daemon");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let (near, far) = tokio::net::UnixStream::pair().unwrap();
        let (shell, end) = ShellClient::open(near, tilo_action_calls::serve);
        let mut linking = shell.linking();
        shell.following(end, socket, None);
        let first = shell.for_generation(0).unwrap();
        assert!(shell.for_generation(1).is_none());
        drop(far);
        let bound = tilo_test_env::hang_bound();
        let (mut asking, _) = timeout(bound, listener.accept()).await.unwrap().unwrap();
        let mut request = String::new();
        timeout(
            bound,
            tokio::io::BufReader::new(&mut asking).read_line(&mut request),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(request.contains(crate::wire::shell::SHELL_LINK));
        let (next, peer) = std::os::unix::net::UnixStream::pair().unwrap();
        runtime_portal::fd_transport::send_with_fd(&asking, b"{}", next).unwrap();
        timeout(bound, linking.changed()).await.unwrap().unwrap();
        assert!(shell.for_generation(0).is_none());
        assert!(first.link().is_err());
        let second = shell.for_generation(1).unwrap();
        assert!(second.link().unwrap().same(&shell.link().unwrap()));
        shell.end();
        drop(peer);
    }
}
