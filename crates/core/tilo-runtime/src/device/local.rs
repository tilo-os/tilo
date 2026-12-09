//! The action wire on the daemon's native endpoint ([`crate::daemon`]): a connection whose first
//! line is a [`RemoteActionFrame`] has each line answered by [`tilo_action_line`], over
//! the tree its account is admitted to ([`crate::seats`]). It is what `tilo`'s workspace commands,
//! `tilolang repl` and `tilo-app` call actions over, as the MCP projection beside it is what
//! agents call them over.
//!
//! One connection serves every workspace the device holds: each frame is answered in the
//! workspace it names ([`RemoteActionFrame::workspace`]), admitted there as whoever the
//! connection is (the person, or a key signed in for someone else) and decided by what that
//! workspace lets them do; a frame naming none is answered in the device's own. A workspace that
//! does not admit them refuses the call. A read is decided by the workspace its address names
//! wherever it is asked, so one whose workspace does not admit them is read as the connection's
//! own run, whose reader refuses what that workspace does not let them read.

use std::collections::HashMap;
use std::io::{self, BufRead, Read as _, Write as _};
use std::sync::Arc;
use std::time::Duration;
use tilo_action_line_serve::shells::{Allowed, AppShells, Asker};
use tilo_socket::Stream;

use tilo_actions::remote::{
    self, ActionCallError, ActionProvider, Caller, RemoteActionFrame, RemoteActionMessage,
};

use super::services::Daemon;
use super::unclaimed::DeviceOnly;

/// The tree a connection's frames reach.
type Tree = Arc<dyn ActionProvider + Send + Sync>;

/// The tree a connection's frames reach in a workspace (none: the device's own), and the caller
/// they are there.
type Trees = dyn Fn(Option<&str>) -> io::Result<(Tree, Caller)> + Send + Sync;

/// What an app's connection carries shells by: the workspace it was started in, who asks for
/// them, whether it may open one now, and where this device's shells come from.
type ShellsCarried = (
    String,
    Asker,
    Allowed,
    Arc<dyn tilo_action_line_serve::shells::ShellSource>,
);

/// What a connection's frames are answered by: the tree they reach in each workspace and the
/// caller they are there, and the uploads begun on any connection, so one a lost connection cut
/// is taken up on the next.
#[derive(Clone)]
pub(crate) struct Frames {
    tree: Arc<Trees>,
    uploads: Arc<remote::HostedContentPuts>,
    /// What answers a release of a vault item to the app process the connection is, when it is
    /// one the daemon started.
    own_process: Option<(Tree, Caller)>,
    /// The call lane an app's connection carries, when the connection is an app's: its setup, or
    /// why this device will carry no call for it.
    lane: Option<Result<tilo_live::app_call::CallSetup, String>>,
    /// The sound output lane an app's connection carries: the device's output as that app
    /// process plays it.
    audio: Option<Arc<super::audio_output::AudioLane>>,
    /// The call lane an app's connection carries: the device's call service as that app process
    /// takes part in its workspace's calls, and which call each of its instances reaches.
    media: Option<(
        tilo_app_host::collab_app_broker::CallMediaConnection,
        super::call_media::ReachOf,
    )>,
    /// The presence lane an app's connection carries: the device's live presence as that app's
    /// views say where their person is, and hear where everyone else is.
    app_presence: Option<super::app_presence::Setup>,
    /// Whether an app's connection carries shells, when the connection is an app's: the
    /// workspace it was started in, its grant, or why its package has none, and where this
    /// device's shells come from.
    shells: Option<ShellsCarried>,
    /// Whether a connection may be carried to another of the person's devices
    /// ([`super::carry`]): the person's own alone.
    carrying: super::carry::Carrying,
    /// Whose API answers the connection's requests of `/v1` ([`super::api_lane`]).
    api: super::api_lane::Answering,
    /// The daemon a program that dialled its socket itself is answered by instead, for the
    /// person's own frames ([`Self::for_a_program`]).
    programs: Option<std::sync::Weak<Daemon>>,
    /// Whether what a workspace's host keeps for the person is missing to these frames: an
    /// agent's connection, whose frames would reach it as the person whoever sent them.
    kept_missing: bool,
    /// What an app's connection reaches the web through, when the connection is an app's: what
    /// decides its grant, and the proxies its requests leave through ([`super::web_lane`]).
    web: Option<WebReached>,
}

impl Frames {
    /// Frames answered over the tree `tree` makes in each workspace a connection's frames name.
    pub(crate) fn new(
        tree: impl Fn(Option<&str>) -> io::Result<(Tree, Caller)> + Send + Sync + 'static,
    ) -> Self {
        Self {
            tree: Arc::new(tree),
            uploads: Arc::default(),
            own_process: None,
            lane: None,
            audio: None,
            media: None,
            app_presence: None,
            shells: None,
            carrying: super::carry::Carrying::Refused(super::carry::NOT_THE_PERSON),
            api: super::api_lane::Answering::None,
            programs: None,
            kept_missing: false,
            web: None,
        }
    }

    /// These frames, their connection's web requests made as `app` in `workspace` for `actor`,
    /// as `decides` says it may, through `fetches`' proxies.
    pub(crate) fn fetching(
        mut self,
        (app, workspace): (&str, &str),
        actor: super::web_lane::Actor,
        decides: super::web_lane::Decides,
        fetches: Arc<super::web_lane::WebFetches>,
    ) -> Self {
        self.web = Some(WebReached {
            app: app.to_owned(),
            workspace: workspace.to_owned(),
            actor,
            decides,
            fetches,
        });
        self
    }

    /// The frames of the line of a page session of `app` in `workspace`, the process the daemon
    /// started for `viewer`, another person than the device's: its web requests alone, decided
    /// as that app's in the workspace that published the page, reaching the public internet
    /// alone, and recorded as `viewer`'s ([`super::web_lane`]). Every call on it is refused.
    pub(crate) fn viewing(
        daemon: &Arc<Daemon>,
        (app, workspace): (&str, &str),
        viewer: &str,
    ) -> Self {
        Self::viewing_by(
            (app, workspace),
            viewer,
            decides_of(daemon),
            daemon.apps().web_fetches(),
        )
    }

    /// [`Self::viewing`], decided by `decides` and carried by `fetches`.
    pub(crate) fn viewing_by(
        (app, workspace): (&str, &str),
        viewer: &str,
        decides: super::web_lane::Decides,
        fetches: Arc<super::web_lane::WebFetches>,
    ) -> Self {
        let caller = Caller::local_app(app);
        Self::new(move |_| Ok((Arc::new(super::web_lane::WebOnly) as Tree, caller.clone())))
            .fetching(
                (app, workspace),
                super::web_lane::Actor::Viewer(viewer.to_owned()),
                decides,
                fetches,
            )
    }

    /// What answers the frames of process `pid` instead of the person's own frames, when it is
    /// none of the daemon's known paths: a program, which acts as the person but is never their
    /// own act ([`Caller::from_program`]). `None` for frames that are not the person's own. A
    /// program is no seat's: only the shell's own hand-over, once its person said yes to the
    /// program, stamps one ([`Caller::handed_by_seat`]).
    pub(crate) fn for_a_program(&self, pid: Option<u32>) -> Option<Self> {
        let daemon = self.programs.clone()?;
        // The program's path, the kernel's " (deleted)" kept, names it on a card: never an
        // authority, only what the person reads. The image it runs identifies it to a grant.
        let image = pid.and_then(image_of);
        let program = program_of(pid);
        // Its requests of `/v1` (an SDK on this computer) walk the same trees as its frames, as
        // the program and named by it in History, with no account of the person's beside them.
        let api = super::api_lane::Answering::Own(daemon.clone(), program.clone());
        Some({
            let mut frames = Self::new(move |workspace| {
                let daemon = daemon
                    .upgrade()
                    .ok_or_else(|| io::Error::other("this computer's daemon is stopping"))?;
                daemon.program_tree_from(workspace, &program, image.as_ref())
            });
            frames.api = api;
            // The uploads are the device's, begun on any of its connections: a program that lost
            // its connection takes its upload up on the next, as the person's own connection does.
            frames.uploads = Arc::clone(&self.uploads);
            frames
        })
    }

    /// These frames, their connection's requests of `/v1` answered by an API of its own over
    /// the same trees, named `label` in History.
    fn answering_as(mut self, daemon: &Arc<Daemon>, label: &str) -> Self {
        self.api = super::api_lane::Answering::Own(Arc::downgrade(daemon), label.to_owned());
        self
    }

    /// Frames that refuse the connection in words: a link with nothing behind it names nobody,
    /// so every call on it is told it reads and changes nothing.
    pub(crate) fn refusing(why: &str) -> Self {
        let why = why.to_owned();
        Self::new(move |_| Err(io::Error::other(why.clone())))
    }

    /// The device's own actions alone ([`DeviceOnly`]): what an account the daemon serves no
    /// person for reaches, and every account before the person's services run. It is in no
    /// workspace, so a workspace a frame names reaches the same actions. `caller` is who its
    /// frames are answered as: the device itself, or the person's own program on their own
    /// computer, with the image it runs so a grant naming that program decides it.
    pub(crate) fn of_the_device(answers: DeviceOnly, caller: Caller) -> Self {
        let mut frames =
            Self::new(move |_| Ok((Arc::new(answers.clone()) as Tree, caller.clone())));
        frames.carrying = super::carry::Carrying::Refused(super::carry::DEVICE_ONLY);
        frames
    }

    /// The person's workspaces and account, as a plain connection from their own account reaches
    /// them ([`Daemon::connection_tree_in`]): the person, admitted from who is on the other end
    /// of the daemon's socket, in each workspace a frame names.
    pub(crate) fn of_the_person(daemon: &Arc<Daemon>) -> Self {
        let carrying = super::carry::Carrying::of(daemon);
        let login = super::api_lane::Answering::Person(Arc::downgrade(daemon));
        let daemon = Arc::downgrade(daemon);
        let programs = daemon.clone();
        let mut frames = Self::new(move |workspace| {
            let daemon = daemon
                .upgrade()
                .ok_or_else(|| io::Error::other("this computer's daemon is stopping"))?;
            daemon.connection_tree_in(workspace)
        });
        frames.carrying = carrying;
        frames.api = login;
        frames.programs = Some(programs);
        frames
    }

    /// The person's workspaces and account, as `program`, a program of this device, reaches them
    /// ([`Daemon::program_tree`]): acting as the person, but never as a plain connection's own
    /// act, so what a workspace asks of them is put to them, and what this device keeps for the
    /// person alone is missing to it. An agent's connection answers action frames this way, and
    /// what a workspace's host keeps for the person is missing to them: a host answers a call as
    /// the person, and nothing on it says which process sent it.
    pub(crate) fn of_a_persons_program(daemon: &Arc<Daemon>, program: &str) -> Self {
        let daemon = Arc::downgrade(daemon);
        let program = program.to_owned();
        let mut frames = Self::new(move |workspace| {
            let daemon = daemon
                .upgrade()
                .ok_or_else(|| io::Error::other("this computer's daemon is stopping"))?;
            daemon.program_tree(workspace, &program)
        });
        frames.kept_missing = true;
        frames
    }

    /// A workspace VM's tenant, in each workspace a frame names
    /// ([`Daemon::tenant_tree_in`]): the person's unnamed agent, never the person, so an asked
    /// action still asks.
    pub(crate) fn of_the_tenant(daemon: &Arc<Daemon>) -> Self {
        let weak = Arc::downgrade(daemon);
        Self::new(move |workspace| {
            let daemon = weak
                .upgrade()
                .ok_or_else(|| io::Error::other("this computer's daemon is stopping"))?;
            daemon.tenant_tree_in(workspace)
        })
        .answering_as(daemon, "A workspace VM")
    }

    /// An app the daemon started, in `workspace`: the workspace's broker decides its calls with
    /// the app's grants, never the person's own rights ([`Daemon::app_tree`]). The app acts in
    /// that workspace alone; a frame naming another is refused. A release, a find or a web call
    /// of a vault item is answered for the very process the connection is
    /// ([`super::vault_release`]), on this connection alone.
    pub(crate) fn of_an_app(daemon: &Arc<Daemon>, at: &crate::seats::AppAt) -> Self {
        // The app, on behalf of the person who holds the connection it runs, holding the grant
        // its signed manifest declares where it signs in to the workspace's accounts. A
        // connection nobody holds acts for nobody: every call it makes is told so, never
        // answered as the device's person.
        let caller = match daemon.app_caller(at) {
            Ok(caller) => caller,
            Err(nobody) => {
                let why = nobody.to_string();
                return Self::new(move |_| Err(io::Error::other(why.clone())))
                    .answering_as(daemon, &at.app);
            }
        };
        let own = super::vault_release::OwnProcess::new(daemon, at.pid, &at.app, &at.workspace);
        let lane = daemon.app_call_setup(at);
        let audio = super::audio_output::lane_for(daemon, at).map(Arc::new);
        let media = super::call_media::connection_for(daemon, at);
        let app_presence = super::app_presence::Setup::of(daemon, at);
        let source = super::host_shells::source(daemon);
        let may_open_shell = {
            let (held, at) = (Arc::downgrade(daemon), at.clone());
            Arc::new(move || {
                let daemon = held
                    .upgrade()
                    .ok_or_else(|| "this computer's daemon is stopping".to_owned())?;
                may_open_shell(&daemon, &at)
            }) as Allowed
        };
        let (weak, launched, workspace) =
            (Arc::downgrade(daemon), at.clone(), at.workspace.clone());
        let mut frames = Self::new(move |named| {
            if named.is_some_and(|named| named != workspace) {
                return Err(io::Error::other(format!(
                    "{} was started in another workspace and acts only there",
                    launched.app
                )));
            }
            let daemon = weak
                .upgrade()
                .ok_or_else(|| io::Error::other("this computer's daemon is stopping"))?;
            let (provider, caller) = daemon.app_tree(&launched)?;
            let paths: Tree = Arc::new(super::paths::Paths::wrapping(provider, workspace.clone()));
            Ok((paths, caller))
        })
        .answering_as(daemon, &at.app);
        frames.own_process = Some((Arc::new(own) as Tree, caller));
        frames.lane = Some(lane);
        frames.audio = audio;
        frames.media = media;
        frames.app_presence = app_presence;
        frames.shells = Some((
            at.workspace.clone(),
            shell_asker(daemon, at),
            may_open_shell,
            source,
        ));
        // The web the app reaches is decided by the app this connection was made for, never by
        // what its requests say.
        frames.fetching(
            (&at.app, &at.workspace),
            super::web_lane::Actor::App,
            decides_of(daemon),
            daemon.apps().web_fetches(),
        )
    }

    /// The device's workspaces as the key `key` (certified by `cert`) reaches them: what another
    /// person signed in on the computer calls actions in ([`Daemon::key_tree`]).
    pub(crate) fn of_a_key(
        daemon: &Arc<Daemon>,
        key: ed25519_dalek::SigningKey,
        cert: tilo_user_identity::DeviceCert,
    ) -> Self {
        let label = cert.device_label.clone();
        let weak = Arc::downgrade(daemon);
        Self::new(move |workspace| {
            let daemon = weak
                .upgrade()
                .ok_or_else(|| io::Error::other("this computer's daemon is stopping"))?;
            let (tree, caller) = daemon.key_tree(&key, &cert, workspace)?;
            Ok((Arc::new(tree) as Tree, caller))
        })
        .answering_as(daemon, &label)
    }

    /// Carry `stream`, which asked for `carry` on its first line, to the device it names, reading
    /// its frames from `input`; or tell it why it is not carried ([`super::carry`]).
    pub(crate) fn carry(
        &self,
        stream: Stream,
        carry: &tilo_action_line::Carry,
        input: impl BufRead,
    ) {
        self.carrying.serve(stream, carry, input);
    }

    /// Answer `stream`'s frames, `first` and then each line `input` reads, until it ends
    /// ([`tilo_action_line_serve::serve_lines`]), each in the workspace it names: admitted there
    /// once, on its first frame. `ending`, when the part serves the connection, counts each call
    /// it answers until its answer (a part that ends waits for those, never for the connection a
    /// shell keeps open after them) and says when the part takes no new call.
    #[expect(
        clippy::too_many_lines,
        reason = "one connection's lanes beside the action wire, each named where it is served"
    )]
    pub(crate) fn serve(
        &self,
        mut stream: Stream,
        first: &[u8],
        input: impl BufRead,
        ending: Option<&dyn tilo_action_line_serve::Ending>,
    ) {
        // The tree's actions run their steps on the process's runtime, as they do for MCP.
        let _runtime = tilo_rt::part().handle().enter();
        let own = match (self.tree)(None) {
            Ok(served) => served,
            Err(why) => {
                let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
                let _ = writeln!(
                    stream,
                    "{}",
                    tilo_action_line::line_refusal("unavailable", &why.to_string())
                );
                return;
            }
        };
        let trees = Arc::clone(&self.tree);
        let mut admitted: HashMap<String, (Tree, Caller)> = HashMap::new();
        let own_process = self.own_process.clone();
        let kept_missing = self.kept_missing;
        let in_workspace = move |frame: &RemoteActionFrame| {
            if kept_missing
                && let RemoteActionMessage::Invoke(request) = &frame.message
                && tilo_action_services::kept_by_workspace_host(&request.target.provider)
            {
                return Err(ActionCallError::UnknownAction);
            }
            if let Some(own_process) = &own_process
                && super::vault_release::is_answered_for_this_process(frame)
                && frame
                    .workspace()
                    .is_none_or(|named| own_process.1.workspace() == Some(named))
            {
                return Ok(own_process.clone());
            }
            let Some(workspace) = frame.workspace() else {
                return Ok(own.clone());
            };
            if own.1.workspace() == Some(workspace) {
                return Ok(own.clone());
            }
            // The person's account is no workspace's: its list, its workspaces and their keys
            // are answered wherever the connection names, so a device that logged in with a
            // ticket answers its account as it enters its person's own workspace.
            if names_the_account(&frame.message) {
                return Ok(own.clone());
            }
            if let Some(served) = admitted.get(workspace) {
                return Ok(served.clone());
            }
            match trees(Some(workspace)) {
                Ok(served) => {
                    admitted.insert(workspace.to_owned(), served.clone());
                    Ok(served)
                }
                Err(_) if matches!(frame.message, RemoteActionMessage::ResourceRead { .. }) => {
                    Ok(own.clone())
                }
                Err(why) => Err(ActionCallError::Refused {
                    reason: format!(
                        "the workspace {workspace} does not let you act in it from this \
                         computer: {why}"
                    ),
                }),
            }
        };
        // Every connection carries the API; an app's also carries the call lane of the
        // workspace's live session, its presence and its shells, which no other connection does.
        // The lanes and the action wire write whole lines to the one connection, never into
        // each other's.
        let writer = Arc::new(std::sync::Mutex::new(stream));
        let out = Some({
            let writer = Arc::clone(&writer);
            Arc::new(move |line: String| {
                if let Ok(mut writer) = writer.lock() {
                    let _ = writer.write_all(format!("{line}\n").as_bytes());
                }
            }) as tilo_live::app_call::Out
        });
        let api = out.as_ref().map(|out| {
            super::api_lane::ApiLane::new(self.api.clone(), Arc::clone(&self.tree), Arc::clone(out))
        });
        let web = match (&self.web, &out) {
            (Some(web), Some(out)) => Some(super::web_lane::WebLane::new(
                (&web.app, &web.workspace),
                web.actor.clone(),
                (Arc::clone(&web.decides), Arc::clone(&web.fetches)),
                Arc::clone(out),
            )),
            _ => None,
        };
        let call_media = match (&self.media, &out) {
            (Some(media), Some(out)) => Some(super::call_media::CallMediaLane::new(
                media.clone(),
                Arc::clone(out),
            )),
            _ => None,
        };
        let presence = match (&self.app_presence, &out) {
            (Some(setup), Some(out)) => Some(super::app_presence::PresenceLane::new(
                setup.clone(),
                Arc::clone(out),
            )),
            _ => None,
        };
        let shells = match (&self.shells, &out) {
            (Some((workspace, asker, allowed, source)), Some(out)) => Some(AppShells::new(
                workspace,
                asker.clone(),
                Arc::clone(allowed),
                Arc::clone(source),
                Arc::clone(out),
            )),
            _ => None,
        };
        let call = match (&self.lane, out) {
            (Some(granted), Some(out)) => {
                Some(tilo_live::app_call::AppLane::new(granted.clone(), out))
            }
            _ => None,
        };
        let lanes = Lanes {
            api,
            web,
            call,
            audio: self.audio.as_deref(),
            media: call_media.as_ref(),
            presence: presence.as_ref(),
            shells,
        };
        tilo_action_line_serve::serve_lines_with(
            in_workspace,
            &self.uploads,
            Some(first.to_vec()),
            input,
            Lines {
                writer,
                pending: Vec::new(),
            },
            ending,
            Some(&lanes as &dyn tilo_action_line_serve::CallLanes),
        );
    }
}

/// Who asks for the shells of the app connection `at`, as this device recorded the process at
/// its other end: the person whose computer this is only from the process this device runs
/// Terminal's own windows in for them. Any other app, and any other process of Terminal's (a
/// program running in one of its shells among them), is the app.
fn shell_asker(daemon: &Daemon, at: &crate::seats::AppAt) -> Asker {
    let terminal = at.app == tilo_app_id::apps::TERMINAL
        && at.acts_for == crate::seats::ActsFor::App
        && matches!(
            daemon.apps().process_of(at.pid),
            Some(crate::apps::ProcessOf::Started { app, workspace, own: true })
                if app == at.app && workspace == at.workspace
        );
    if terminal {
        Asker::Person
    } else {
        Asker::App(at.app.clone())
    }
}

/// Whether the app connection `at` may open a shell now, or why not: asked on each open, so an
/// app uninstalled since, one whose delegation was taken back or whose line ended, and one whose
/// workspace now runs its programs elsewhere opens none.
fn may_open_shell(daemon: &Arc<Daemon>, at: &crate::seats::AppAt) -> Result<(), String> {
    // The installed package's signed manifest is the ceiling, never the app's request.
    if !daemon.app_declares(&at.app, tilo_app_package::manifest::SHELLS) {
        return Err(format!(
            "{} may not open shells: its package does not declare that it does (`uses shell`)",
            at.app
        ));
    }
    // What every call of the app's connection is checked against: the program a person holds
    // acts for them only while its delegation, its installed release and its line hold.
    let caller = daemon.app_caller(at).map_err(|why| why.to_string())?;
    daemon
        .app_broker()
        .ok_or_else(|| "the action broker is unavailable".to_owned())?
        .held_launch(&caller)
        .map_err(|why| match why {
            ActionCallError::Refused { reason } => reason,
            other => other.to_string(),
        })?;
    // A workspace other people are members of runs its programs in a VM on a host, never on
    // this computer.
    let (daemon, workspace) = (Arc::clone(daemon), at.workspace.clone());
    super::workspaces::block_on_owned(async move {
        daemon.workspaces().runs_programs_here(&workspace).await
    })
}

/// Whether `message` asks the person's account: its list, its workspaces and their keys, which
/// no workspace of theirs holds. A call of it names the connection's workspace in its frame, as
/// every call on a link does, and is answered by the account's own tree wherever it is asked —
/// so a device that logged in with a ticket answers its account as it enters its person's
/// workspace.
fn names_the_account(message: &RemoteActionMessage) -> bool {
    match message {
        RemoteActionMessage::Invoke(request) => {
            request.target.provider == tilo_api::account::PROVIDER
        }
        RemoteActionMessage::CatalogueRequest { query, .. } => {
            query.provider.as_deref() == Some(tilo_api::account::PROVIDER)
        }
        _ => false,
    }
}

/// The action wire's side of a connection whose lanes write to it too: each line it writes goes
/// out whole, once it is flushed.
struct Lines {
    writer: Arc<std::sync::Mutex<Stream>>,
    pending: Vec<u8>,
}

impl io::Write for Lines {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.pending.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut writer = self
            .writer
            .lock()
            .map_err(|_| io::Error::other("the connection's writer failed"))?;
        writer.write_all(&self.pending)?;
        self.pending.clear();
        writer.flush()
    }
}

/// What an app's connection reaches the web as: the app the daemon made the connection for, in
/// its workspace, what decides what it may reach, and the proxies its requests leave through.
#[derive(Clone)]
struct WebReached {
    app: String,
    workspace: String,
    actor: super::web_lane::Actor,
    decides: super::web_lane::Decides,
    fetches: Arc<super::web_lane::WebFetches>,
}

/// What decides the web an app reaches from this device: its installed manifest and its
/// workspace's grants, read when each request is decided.
fn decides_of(daemon: &Arc<Daemon>) -> super::web_lane::Decides {
    let held = Arc::downgrade(daemon);
    Arc::new(move |app, workspace| {
        held.upgrade()
            .ok_or_else(|| "this computer's daemon is stopping".to_owned())?
            .apps()
            .web_reach(app, workspace)
    })
}

/// The lanes a connection carries beside the action wire: the API, and on an app's its web, its
/// outside calls, its sound output, the call its views take part in, and its shells.
struct Lanes<'a> {
    api: Option<super::api_lane::ApiLane>,
    web: Option<super::web_lane::WebLane>,
    call: Option<Arc<tilo_live::app_call::AppLane>>,
    audio: Option<&'a super::audio_output::AudioLane>,
    media: Option<&'a super::call_media::CallMediaLane>,
    presence: Option<&'a super::app_presence::PresenceLane>,
    shells: Option<AppShells>,
}

impl tilo_action_line_serve::CallLanes for Lanes<'_> {
    fn take(&self, message: &RemoteActionMessage) -> tilo_action_line_serve::Take {
        if let Some(api) = &self.api {
            match tilo_action_line_serve::CallLanes::take(api, message) {
                tilo_action_line_serve::Take::NotCall => {}
                taken => return taken,
            }
        }
        if let Some(web) = &self.web {
            match tilo_action_line_serve::CallLanes::take(web, message) {
                tilo_action_line_serve::Take::NotCall => {}
                taken => return taken,
            }
        }
        if let Some(presence) = self.presence {
            match tilo_action_line_serve::CallLanes::take(presence, message) {
                tilo_action_line_serve::Take::NotCall => {}
                taken => return taken,
            }
        }
        match (self.media, message) {
            (Some(media), _) => match tilo_action_line_serve::CallLanes::take(media, message) {
                tilo_action_line_serve::Take::NotCall => {}
                taken => return taken,
            },
            // A connection with no call, an app's that declares no `calls` among them, is
            // answered as a device that serves none, whatever else its line may do.
            (
                None,
                RemoteActionMessage::CallMediaRequest { correlation, .. }
                | RemoteActionMessage::InstanceCallMediaRequest { correlation, .. },
            ) => {
                return tilo_action_line_serve::Take::Answer(super::call_media::answer_line(
                    *correlation,
                    Err(tilo_actions::remote::native_media::NO_CALL_MEDIA_LANE.to_owned()),
                ));
            }
            (None, _) => {}
        }
        if let Some(shells) = &self.shells {
            match tilo_action_line_serve::CallLanes::take(shells, message) {
                tilo_action_line_serve::Take::NotCall => {}
                taken => return taken,
            }
        }
        if let Some(audio) = self.audio {
            match tilo_action_line_serve::CallLanes::take(audio, message) {
                tilo_action_line_serve::Take::NotCall => {}
                taken => return taken,
            }
        }
        self.call
            .as_ref()
            .map_or(tilo_action_line_serve::Take::NotCall, |call| {
                tilo_action_line_serve::CallLanes::take(call.as_ref(), message)
            })
    }

    fn body_len(&self, message: &RemoteActionMessage) -> Option<usize> {
        self.audio
            .and_then(|audio| tilo_action_line_serve::CallLanes::body_len(audio, message))
    }

    fn take_body(
        &self,
        message: &RemoteActionMessage,
        body: &[u8],
    ) -> tilo_action_line_serve::Take {
        if let (Some(api), RemoteActionMessage::ApiRequest { .. }) = (&self.api, message) {
            return tilo_action_line_serve::CallLanes::take_body(api, message, body);
        }
        if let (Some(web), RemoteActionMessage::WebRequest { .. }) = (&self.web, message) {
            return tilo_action_line_serve::CallLanes::take_body(web, message, body);
        }
        self.audio
            .map_or(tilo_action_line_serve::Take::NotCall, |audio| {
                tilo_action_line_serve::CallLanes::take_body(audio, message, body)
            })
    }
}

impl Drop for Frames {
    fn drop(&mut self) {
        if let Some(audio) = &self.audio {
            // The app's process ended, or its connection did: nothing it opened sounds any more.
            audio.disconnect();
        }
        if let Some(media) = &self.media {
            // Nor is the device still in a call it joined, or capturing for it.
            media.0.disconnect();
        }
    }
}

/// Hand the connector behind `connector` its connection to this device's dispatch, answered as
/// `at`, the app process the daemon started for it, and serve it on a thread of its own: what a
/// program that signs in calls the published actions over, decided under that app's grants.
///
/// # Errors
/// The connection cannot be made, or the connector took none.
pub(crate) fn hand_to_connector(
    daemon: &Arc<Daemon>,
    connector: &runtime_portal::process_link::Descriptor,
    at: &crate::seats::AppAt,
) -> io::Result<()> {
    let (ours, theirs) = tilo_socket::pair()?;
    runtime_portal::origin_connector::send_actions(
        connector,
        runtime_portal::packet::descriptor_of(theirs),
    )?;
    let frames = Frames::of_an_app(daemon, at);
    std::thread::Builder::new()
        .name("tilo-connector-actions".into())
        .spawn(move || {
            let reader = match ours.try_clone() {
                Ok(reader) => reader,
                Err(error) => {
                    tracing::debug!(%error, "a connector's action connection");
                    return;
                }
            };
            serve_app_frames(&frames, ours, reader);
        })?;
    Ok(())
}

/// Serve `stream` as an app's own connection: its first line is read here, as the call the app
/// makes first, and the rest follows. A line nobody sent never reaches the wire, and the first
/// call is answered.
pub(crate) fn serve_app_frames(frames: &Frames, stream: Stream, reader: Stream) {
    let mut reader = io::BufReader::new(reader);
    let mut first = Vec::new();
    if let Err(error) = (&mut reader)
        .take(crate::daemon::FIRST_LINE)
        .read_until(b'\n', &mut first)
    {
        tracing::debug!(%error, "an app's connection");
        return;
    }
    let line = first.strip_suffix(b"\n").unwrap_or(&first).to_vec();
    frames.serve(stream, &line, reader, None);
}

#[cfg(feature = "test-support")]
impl Daemon {
    /// This process's own connection to the daemon's dispatch, answered as `app` in `workspace`
    /// and admitted as the app's held connection there: what a test of an app that signs in
    /// speaks the published actions over, instead of starting the app's process.
    ///
    /// # Errors
    /// The connection cannot be made, or cannot be served.
    pub fn app_connection_for_test(
        self: &Arc<Self>,
        app: &str,
        workspace: &str,
    ) -> io::Result<Stream> {
        let pid = std::process::id();
        self.apps().record_connection_for_test(pid, app, workspace);
        let (ours, theirs) = tilo_socket::pair()?;
        let frames = Frames::of_an_app(
            self,
            &crate::seats::AppAt {
                app: app.to_owned(),
                workspace: workspace.to_owned(),
                pid,
                acts_for: crate::seats::ActsFor::App,
            },
        );
        let reader = ours.try_clone()?;
        std::thread::Builder::new()
            .name("tilo-test-app-connection".into())
            .spawn(move || serve_app_frames(&frames, ours, reader))?;
        Ok(theirs)
    }
}

/// Whether `line` is an action frame rather than MCP or the daemon's own requests.
pub(crate) fn is_frame(line: &[u8]) -> bool {
    RemoteActionFrame::decode(line).is_ok()
}

/// Tell `stream`'s peer why it is not served, and close.
pub(crate) fn refuse(mut stream: Stream, why: &str) {
    let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
    let _ = writeln!(
        stream,
        "{}",
        tilo_action_line::line_refusal("not_permitted", why)
    );
    let _ = stream.shutdown(std::net::Shutdown::Both);
}

#[cfg(test)]
#[path = "local_tests.rs"]
pub(crate) mod tests;

/// The name a program is read by, at the image it runs: the path the kernel gives it, its
/// " (deleted)" kept, on a card the person reads, never an authority.
pub(crate) fn program_of(pid: Option<u32>) -> String {
    pid.and_then(image_of).map_or_else(
        || crate::i18n::t("asked-by-a-program"),
        |(exe, _)| crate::i18n::t_args("asked-by-program", &[("path", exe.into())]),
    )
}

/// The image process `pid` runs ([`peer_facts::image_of`]): the path the kernel gives it and the
/// SHA-256 of the bytes running there.
#[cfg(unix)]
pub(crate) fn image_of(pid: u32) -> Option<(String, [u8; 32])> {
    peer_facts::image_of(pid)
}

/// No kernel here names a running process's image: a program is known by the path it was started
/// from, and a grant or seat that binds its bytes refuses it.
#[cfg(not(unix))]
pub(crate) fn image_of(_pid: u32) -> Option<(String, [u8; 32])> {
    None
}

/// Why process `pid` runs no image of the program a signed package installs.
#[derive(Debug)]
pub enum ProgramMismatch {
    /// The package's entry is not among its signed files, or its manifest does not read.
    Unsigned { why: String },
    /// The kernel names no image for the process.
    NoImage,
    /// The process runs another image, at another path or another build of one at it.
    Other {
        expected: (std::path::PathBuf, [u8; 32]),
        ran: (String, [u8; 32]),
    },
}

impl std::fmt::Display for ProgramMismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsigned { why } => write!(f, "its signed program cannot be named: {why}"),
            Self::NoImage => f.write_str("the kernel names no image for this process"),
            Self::Other { expected, ran } => write!(
                f,
                "{} ({}) does not run {} ({})",
                ran.0,
                hex::encode(ran.1),
                expected.0.display(),
                hex::encode(expected.1)
            ),
        }
    }
}

/// Whether process `pid` runs the program `installed` signed for its app: the entry the signed
/// manifest names, by the path it is installed at and the SHA-256 of the bytes the package
/// signed, matched against the image the daemon reads from `/proc/<pid>/exe`. A seat binds a
/// session surface's ticket only on `Ok`.
///
/// # Errors
/// The process runs another image, the entry is not among the package's signed files, or the
/// kernel names no image for the process: why, and both sides.
pub fn program_matches(
    pid: u32,
    installed: &package_store::registry::InstalledPackage,
) -> Result<(), ProgramMismatch> {
    let expected = expected_image(installed).map_err(|why| ProgramMismatch::Unsigned { why })?;
    matches_image(pid, &expected)
}

/// [`program_matches`] against the program `expected` names directly, for a caller that already
/// holds the path and the signed hash.
fn matches_image(
    pid: u32,
    expected: &(std::path::PathBuf, [u8; 32]),
) -> Result<(), ProgramMismatch> {
    let ran = image_of(pid).ok_or(ProgramMismatch::NoImage)?;
    if std::path::Path::new(&ran.0) == expected.0 && ran.1 == expected.1 {
        return Ok(());
    }
    Err(ProgramMismatch::Other {
        expected: expected.clone(),
        ran,
    })
}

/// The program `installed` signs: its manifest's entry, at the path the payload installs it and
/// with the SHA-256 of the bytes the package's record signed for it.
fn expected_image(
    installed: &package_store::registry::InstalledPackage,
) -> Result<(std::path::PathBuf, [u8; 32]), String> {
    use sha2::Digest as _;
    let manifest = launcher::manifest::read_manifest(&installed.manifest_path)
        .map_err(|error| format!("its manifest does not read: {error}"))?;
    let entry = manifest.entrypoint.bin;
    let bytes = package_store::integrity::signed_files(installed, &[entry.as_str()])
        .map_err(|error| format!("its signed files do not read: {error}"))?
        .into_iter()
        .next()
        .flatten()
        .ok_or_else(|| format!("{entry} is not one of its signed files"))?;
    let mut hasher = sha2::Sha256::new();
    hasher.update(&bytes);
    Ok((
        installed.payload_root.join(&entry),
        hasher.finalize().into(),
    ))
}
