//! The person's shell on the daemon's dispatch.
//!
//! A desktop session never enters its person's workspaces itself: the device's daemon holds
//! them, and the session is its client. The daemon admits a shell by its seat: it hands the shell
//! it starts its link, and a sign-in's session a connection it claims its link with, as an
//! inherited descriptor ([`SHELL_LINK_FD_ENV`]); no secret of a link ever leaves the daemon. A
//! shell whose link ended asks for another for the same seat ([`SHELL_LINK`]), proved by
//! the account and process the kernel names and the link the daemon admitted before, so a daemon
//! restart leaves no dead desktop. A process the daemon admitted no link for, whatever account it
//! runs as, is not the shell.
//!
//! The link is the action wire both ways (`tilo_action_line::link`): each end calls the
//! providers the other serves with the frames an app's connection carries, and descriptors travel
//! on it beside them. The shell asks:
//!
//! - the daemon's own actions of the shell ([`SHELL_ACTIONS`]), each one [`ShellCall`] kind
//!   answered with its [`ShellReply`] ([`action_of`], [`call_of`]): the documents of the
//!   workspaces the device holds, read for the device itself and written as it (the daemon signs
//!   and seals each write with the device's key, so the shell holds no key of any workspace), the
//!   device's tilolang processes ([`ShellCall::Processes`]), the connections it hands over
//!   ([`HandedTo`]), its launches, and how each workspace stands ([`ShellCall::Standing`]);
//! - any other action, as the person or as the app or agent acting for them it names
//!   (`tilo_actions::remote::Named`): the device's one dispatch answers it, a workspace's key
//!   access and membership and the host's own operations among them.
//!
//! The other way, the shell serves providers on the daemon's dispatch ([`ShellCall::Provide`]):
//! the daemon calls one on the same link, naming the caller it admitted the call for.

use serde::{Deserialize, Serialize};

pub mod view;

pub use view::{
    BRANCH, CREATE, CallGate, CallGateReading, DELETE, DeviceChoiceReading, FIRST, Holder, Hosting,
    JOIN, LIST, Listed, MEMBERSHIP, NotDeletable, PLACE, Part, Quarantined, RENAME, SHOW, UNLIST,
    WorkspaceReading, part, part_of, resource, workspace_of,
};

/// What a shell link opens with, before its first call: as long as an app's launch marker, which
/// it is told apart from. The one-use secret the daemon made for the link follows it.
pub const SHELL_MAGIC: &[u8; 4] = b"QSH1";

/// What the connection a sign-in hands its session holds unread, which no link opens with: the
/// session tells it apart from a link by it, and sends it with its first [`SHELL_LINK`].
pub const SIGN_IN_MAGIC: &[u8; 4] = b"QSI1";

/// How many bytes the one-use secret of a shell link takes.
pub const SHELL_SECRET_BYTES: usize = 32;

/// Names the descriptor the session is handed its link by: the link itself, which the daemon made
/// for the seat of the shell it started, or the connection a sign-in answered
/// ([`SIGN_IN_MAGIC`]), which the session's process claims its link with.
pub const SHELL_LINK_FD_ENV: &str = "TILO_SHELL_LINK_FD";

/// The request a shell makes for its link on the daemon's native socket: `{"native":"shells#link"}`,
/// carrying the connection its sign-in handed it as the line's one descriptor the first time, and
/// none again for the same seat, which the kernel names by the connection's account and process.
pub const SHELL_LINK: &str = "shells#link";

/// Why a shell's link could not be made again, when the daemon answers `{"sign_in":true}`: it
/// cannot tell this session from a later process at its pid, so only signing in again links it.
pub const SIGN_IN_AGAIN: &str = "sign in again to link this session";

/// The request a shell hands the device's tilolang processes an instance with, on the daemon's
/// native socket: `{"native":"shells#processes","secret":"<hex>"}`, the one-use secret the daemon
/// answered the shell's [`ShellCall::Processes`] with, sent with the daemon's end of a packet
/// socket pair (`runtime_portal::packet::pair`) as the line's one descriptor. It is answered
/// `{"handed":true}`, or `{"error":…}`. The daemon admits it by the account the kernel names for
/// the connection's peer, which must be the account of the seat the shell's link was made for,
/// and by the secret, which admits one hand-over within a few seconds of being answered. The
/// processes then take the hand-over on that packet socket (`runtime_portal::device_processes`).
pub const SHELL_PROCESSES: &str = "shells#processes";

/// A connection the shell hands the daemon ([`ShellCall::Vouch`]), made on the shell's app
/// socket: the apps the person runs reach the shell there, and only the shell can tell them apart
/// (they run as the person, beside it; the daemon runs as the device's own account and sees
/// neither their processes nor the sockets they could reach). The connection itself travels on
/// the shell link as a descriptor, so it speaks to the daemon directly from then on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Vouch {
    /// The number, on the shell link, of the descriptor of the connection.
    pub connection: u32,
    /// The app the shell launched and attested the connection as, by its own launch record: the
    /// daemon admits the connection as that app, workspace and window. `None` for a client that
    /// named no launch, which the daemon admits by what it presents, as it admits any connection
    /// to its socket.
    pub app: Option<VouchedApp>,
    /// The service of the daemon's the connection was made for.
    #[serde(default)]
    pub to: HandedTo,
    /// The program that made the connection, as the kernel named it to the shell: what an API
    /// connection ([`HandedTo::Api`]) is the person's on, and an agent's ([`HandedTo::Agent`]) is
    /// the person's agent for, once the person said yes to that program.
    #[serde(default)]
    pub program: Option<VouchedProgram>,
}

/// The program at the other end of a connection the shell hands over: its executable, as the
/// kernel named it for the process pinned by the connection's pidfd, and that pidfd itself. The
/// person said yes to this program before the shell handed its connection over; where the
/// connection came from never did.
///
/// The shell vouches for its own person's processes alone: the daemon serves the connection only
/// when the process the pidfd names is the one at its other end, still running, under the account
/// of the seat whose shell handed it over. What the shell says of it never widens what the
/// person's session may do: its image only bounds the program by the grants the person gave it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VouchedProgram {
    pub exe: std::path::PathBuf,
    /// The workspace an agent's connection works in, by id: the one the client asked for, the
    /// confined environment's the program runs in, or the one in front of the person. `None` for
    /// an API connection, which acts as the person wherever they call. The daemon admits the agent
    /// only where the person may let one in.
    #[serde(default)]
    pub workspace: Option<String>,
    /// What an agent's client calls itself (its `clientInfo.name`, or the session its harness
    /// names): the label the person sees it by, never what it is. The program is [`Self::exe`].
    #[serde(default)]
    pub label: Option<String>,
    /// The agent session the shell keeps for the connection, which its presence, Stop and the
    /// steps the person allowed it for are kept under.
    #[serde(default)]
    pub session: Option<String>,
    /// The number, on the shell link, of the descriptor of a pidfd of the process: the run the
    /// daemon serves, and keeps serving while that pidfd says it runs. The daemon runs as an
    /// account of its own, and an OS hides the person's processes from it: the pidfd is what it
    /// tells this run from a later process at the same pid by.
    pub process: u32,
    /// The image the process runs, as the shell read it from the process's own entry: its path
    /// and the SHA-256 of its bytes, which the person's grants to the program bound its calls by,
    /// where the daemon cannot read it itself.
    #[serde(default)]
    pub image: Option<(String, [u8; 32])>,
}

impl VouchedProgram {
    /// A program of the person's at `exe`, running `image`, that reached Tilo's API: it acts as
    /// the person wherever they call. Its process is numbered as the shell hands it over.
    #[must_use]
    pub const fn api(exe: std::path::PathBuf, image: Option<(String, [u8; 32])>) -> Self {
        Self {
            exe,
            workspace: None,
            label: None,
            session: None,
            process: 0,
            image,
        }
    }

    /// An agent's program at `exe`, working in `workspace` as `label` under the agent `session`.
    /// Its process is numbered as the shell hands it over.
    #[must_use]
    pub fn agent(
        exe: std::path::PathBuf,
        workspace: String,
        label: String,
        session: String,
    ) -> Self {
        Self {
            exe,
            workspace: Some(workspace),
            label: Some(label),
            session: Some(session),
            process: 0,
            image: None,
        }
    }
}

/// The service of the daemon's a [`Vouch`]'s connection was made for: each the shell serves at a
/// socket of its own, where the person's apps reach it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum HandedTo {
    /// The collaboration broker: the app's documents, actions and services.
    #[default]
    Collaboration,
    /// The identity service: what the app signs with in its workspace. An app presents itself
    /// there by what it says, so the connection carries no [`VouchedApp`].
    Identity,
    /// The device's live session: the connection is one link of the shell's (`tilo_live::link`),
    /// which the daemon carries into the relay it runs or on to another device's. It is the
    /// shell's own, so it carries no [`VouchedApp`].
    Live,
    /// Tilo's API for the person's own programs on this computer (the `tilo` command, the SDKs,
    /// scripts): a connection one of them made at the API socket in the login's private
    /// directory, which only this account's own programs reach and the shell took after the
    /// kernel said its peer is one of them, and the person said yes to the program that made it
    /// ([`Vouch::program`]). The daemon serves it as the person, so it carries
    /// no [`VouchedApp`].
    Api,
    /// The device VPN: the connection is one link of the shell's (`device_vpn::link`), which the
    /// daemon carries on this device's endpoint, where only it dials as the device. It is the
    /// shell's own, so it carries no [`VouchedApp`].
    DeviceVpn,
    /// The person's speakers and the audio routes between their devices: the connection is one
    /// link of the shell's (`tilo_session_client::speakers`), which the daemon carries on this
    /// device's endpoint, handing each envelope to the device it is for. It is the shell's own,
    /// so it carries no [`VouchedApp`].
    Speakers,
    /// MCP for an agent program of the person's: a connection it made at the agent socket in the
    /// login's private directory, or at a confined environment's, which the shell took as
    /// [`Self::Api`] takes its own, and the person said yes to the program that made it
    /// ([`Vouch::program`]). The daemon serves it as the person's agent for that program, in the
    /// workspace the shell named.
    Agent,
    /// A package's native part's one link to the device: a connection the launcher of a launch
    /// this shell started made at the session's native socket, from its own process before the
    /// sandbox. The daemon serves it as the package of the launch the [`VouchedApp`] names, in
    /// that launch's workspace: its action frames are the package's own calls.
    Native,
}

/// The launch a [`Vouch`] admits its connection as: the daemon decided and recorded the launch
/// before any process of it existed, so the connection is admitted from that record (its app,
/// workspace, window and the member it acts as), never from what the shell says of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VouchedApp {
    /// The ticket of the daemon's launch the connecting process belongs to: the launch's own
    /// process, or one the shell judged descends from it.
    pub ticket: u64,
    /// The number of the descriptor pinning the connecting process (a pidfd).
    pub process: u32,
    /// Where a question from this window belongs when the process runs several windows.
    /// This only places the card. The ticket remains the authority for the connection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_window: Option<QuestionWindow>,
}

/// The seat's one-use record of the window whose connection it just made. An app's
/// connection of its own carries none. These fields never establish a press.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionWindow {
    pub app: String,
    pub workspace: String,
    pub instance: u64,
}

/// The machine's own kinds of application, which run unconfined as the person: what a host launch
/// is, and the daemon decides whether one may start.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostKind {
    /// A Flatpak, in its own sandbox.
    Flatpak,
    /// An `AppImage` the person downloaded.
    AppImage,
    /// A program the person added.
    Program,
    /// One of the operating system's applications.
    System,
}

/// The machine's own application a host launch starts, as the shell names it: the executor
/// resolves it to a command from the entry it names, never from a command the asker wrote.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostEntry {
    /// A desktop entry, by its id, with the files and links it opens and whether it is asked for
    /// another window of an app already showing one.
    Desktop {
        id: String,
        files: Vec<String>,
        urls: Vec<String>,
        new_window: bool,
    },
    /// A program file with no desktop entry (a downloaded `AppImage`, an executable opened in
    /// Files).
    Program { path: std::path::PathBuf },
}

impl HostEntry {
    /// The id the launch is recorded and shown under: the desktop entry's, or the program's file
    /// name.
    #[must_use]
    pub fn id(&self) -> String {
        match self {
            Self::Desktop { id, .. } => id.clone(),
            Self::Program { path } => path
                .file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned()),
        }
    }
}

/// What a launch starts. A Tilo package's command is only ever built by the daemon, from the
/// package's signed manifest; a host launch names the entry its executor resolves. Neither turns
/// into the other: a package asked for as a host app is refused.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LaunchKind {
    Package,
    Host {
        kind: HostKind,
        entry: HostEntry,
    },
    /// One of the system image's own apps, run by the person's shell as a surface of its own (the
    /// lock screen, a part the person bound to a program's view): the daemon records it only where
    /// the app is one the image ships, never one the session named of its own.
    Session,
    /// A tilolang app's run that shows nothing, which the shell hands to the device's
    /// tilolang host: no process of the shell's runs it, so the daemon counts the launch as running
    /// once it decided it, and the run's one connection is vouched for with its ticket.
    Hosted,
}

/// A launch the shell asks the daemon for ([`ShellCall::Launch`]): the daemon checks the app is
/// installed, the workspace is served here and the kind may launch, records the launch and only
/// then orders the shell to start its process ([`LaunchOrder`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchAsk {
    /// The app: a package id, or the host entry's id.
    pub app: String,
    /// The workspace it runs in; empty for a host app launched into none.
    pub workspace: String,
    pub kind: LaunchKind,
    /// The record or link the app's window opens (`tilo://…`), for a package.
    pub open: Option<String>,
    /// The window opens the record for whoever works it, with none of the person's sign-ins.
    pub visitor: bool,
    /// The tab the shell holds for the launch's window.
    pub window: Option<u64>,
    /// The app runs with no window, for an action that shows nothing.
    pub windowless: bool,
    /// The workspace agent the app acts as; `None` for the person.
    pub member: Option<String>,
}

impl LaunchAsk {
    /// The person's launch of the package `app` in `workspace`, showing a window.
    #[must_use]
    pub fn package(app: impl Into<String>, workspace: impl Into<String>) -> Self {
        Self {
            app: app.into(),
            workspace: workspace.into(),
            kind: LaunchKind::Package,
            open: None,
            visitor: false,
            window: None,
            windowless: false,
            member: None,
        }
    }

    /// The person's launch of the machine's own application `entry`, of `kind`, in `workspace`.
    #[must_use]
    pub fn host(kind: HostKind, entry: HostEntry, workspace: impl Into<String>) -> Self {
        Self {
            app: entry.id(),
            workspace: workspace.into(),
            kind: LaunchKind::Host { kind, entry },
            open: None,
            visitor: false,
            window: None,
            windowless: false,
            member: None,
        }
    }
}

/// A Tilo package's launch as the daemon built it from the package's signed manifest: what
/// `tilo-launcher run` is started with. The shell adds what is the person's own: the display, its
/// services, its environment, and the grants the person gave the app (the workspace's, the
/// devices they allowed it, the files they chose for it and, for Files, their home), which it
/// writes where the launcher reads them, exactly as for a launch it asked for itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageCommand {
    pub manifest: std::path::PathBuf,
    pub payload_root: std::path::PathBuf,
    /// The hash the package was admitted with, which the launcher checks before it runs.
    pub package_hash: String,
    /// The record or link the window opens.
    pub open: Option<String>,
    pub visitor: bool,
}

/// What a [`LaunchOrder`] starts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrderCommand {
    Package(PackageCommand),
    Host {
        kind: HostKind,
        entry: HostEntry,
    },
    /// Nothing for the shell to start: a [`LaunchKind::Hosted`] launch runs in the device's
    /// tilolang host.
    Hosted,
}

/// A launch the daemon decided and recorded, which this shell starts as its person: one the shell
/// asked for itself ([`ShellReply::Launching`]), or one the daemon ordered of it for another
/// caller ([`ShellReply::Orders`]) because it runs as the device's own account and cannot start a
/// process as the person or reach their display. The shell starts it held, reports it
/// ([`ShellCall::Started`]), and lets it go on once the daemon bound the process to the ticket.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchOrder {
    pub ticket: u64,
    pub app: String,
    /// The name the app is shown by.
    pub title: String,
    pub workspace: String,
    pub window: Option<u64>,
    pub windowless: bool,
    pub command: OrderCommand,
}

/// What became of a launch the daemon decided, as the shell that started its process saw it
/// ([`ShellCall::LaunchEvent`]): the daemon keeps it on the launch's record, which is what the
/// device answers about the launch from then on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LaunchEvent {
    /// A phase of the launch's start was reached (`planned`, `spawned`, `connected`,
    /// `window`), `after_ms` after it was asked for.
    Phase { phase: String, after_ms: u64 },
    /// A window of the launch was shown, its process `pid` as the shell's display names it: the
    /// process a connection naming the window comes from.
    Window { pid: u32 },
    /// The memory tier the launch runs in now.
    Tier(MemoryTier),
    /// The launch's process ended.
    Ended(LaunchEnd),
}

/// The memory tier a launch's cgroup is in: what it is served and what it gives back first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryTier {
    /// Still opening: served before everything else.
    Startup,
    /// A window of it is shown.
    Foreground,
    /// Nothing of it is shown: it gives memory back first.
    Background,
}

/// How a launch's process ended ([`LaunchEvent::Ended`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchEnd {
    /// The exit code, when it exited.
    pub code: Option<i32>,
    /// The signal that ended it, when one did.
    pub signal: Option<i32>,
    /// Why memory ended it, when memory did.
    pub memory: Option<MemoryKill>,
    /// The last lines it wrote to its standard error.
    pub stderr: Vec<String>,
    /// The person asked it to end.
    pub asked_to_end: bool,
}

/// Why memory ended a launch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryKill {
    /// The kernel's out-of-memory killer.
    Kernel,
    /// The session's memory guard, which ends the one app growing out of control.
    Runaway,
}

/// A process of the person's that runs a launch the shell did not ask the daemon for in this link
/// ([`ShellCall::Adopt`]): a kept app it takes back after the desktop restarted in place, or a
/// window the shell draws itself for an app with no process of its own. The daemon decides it as
/// any launch, binds `process` to it and answers its ticket; a process it already holds a launch
/// of for the same app, workspace and window keeps that launch's ticket.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Adopt {
    pub app: String,
    pub workspace: String,
    pub kind: LaunchKind,
    pub window: Option<u64>,
    pub windowless: bool,
    /// The process's id as the shell sees it.
    pub pid: u32,
    /// The number of the descriptor pinning it (a pidfd).
    pub process: u32,
}

/// The window a press on the system's own surfaces (the shell's palette, menus and shortcuts)
/// stands for in [`ShellCall::Press`]: no app's window, so no app's call can name it, and only the
/// person's own calls on the shell's link prove themselves with it.
pub const SHELL_SURFACES: u64 = u64::MAX;

/// The window a press on the shell's own surfaces stands for in a question it asks: the shell's
/// screen, no app's window. The whole shell draws it, so the question stands beside the control
/// the person pressed wherever the shell is (`so.tilo.shell`'s `asked_over_shell` reads it).
pub const SHELL_SCREEN: &str = "screen";

pub use tilo_actions::remote::asked::ShellPress;

/// What a shell asks of the device's documents and actions.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ShellCall {
    /// Whether `app`'s `resource` of `workspace` reads now: held here, nothing it waits for still
    /// on its way.
    Readable {
        workspace: String,
        app: String,
        resource: String,
    },
    /// The workspaces the device holds, by their ids.
    Workspaces,
    /// Write `changes` to `app`'s record `record` of `workspace`, signed and sealed as the device:
    /// founding the record from them when the workspace holds none of it. `kind` names the
    /// record's kind, where the writer knows it.
    Write {
        workspace: String,
        app: String,
        kind: Option<String>,
        record: String,
        changes: Vec<u8>,
    },
    /// Wait until the device serving `workspace` answered every write the device made to
    /// `documents` (each an app and a document of it) before this call.
    Served {
        workspace: String,
        documents: Vec<(String, String)>,
    },
    /// The person pressed in `window` on this shell's screen, delivered with the input serial
    /// `serial` the compositor issued to that window while it had focus and did not send
    /// elsewhere: what lets a call an app's window makes that names `serial` run as the person,
    /// once. Only the shell connection, which the compositor told, may send one, and a shell
    /// names only the device's own person's press.
    Press {
        /// The window the press reached, by its tab id, as `device.Window.key` names it, or
        /// [`SHELL_SURFACES`] for the system's own.
        window: u64,
        /// The input serial the compositor issued to that window with the press.
        serial: u32,
        /// Where in the window the press was, for a pointer's or a finger's: where a question
        /// the call it proves raises stands. Always written: the wire reads by position.
        at: Option<tilo_actions::remote::asked::PressPoint>,
    },
    /// The documents the device took a write to after `after`, the cursor an earlier answer
    /// gave, waited for until there is one: the device's own writes, its apps' and every other
    /// device's alike. With no cursor, the writes after the link opened.
    Writes { after: Option<WritesCursor> },
    /// How the workspaces stand: the reading of `resource`, one of
    /// `tilo_peer_state::workspace_view`'s, once it stands elsewhere than `after` (at once with
    /// none), waiting at most `wait_ms`.
    Standing {
        resource: String,
        after: Option<StandingAt>,
        wait_ms: u32,
    },
    /// Invoke `action` of `resource`, one of the standing's resources, with `arguments`.
    StandingInvoke {
        resource: String,
        action: String,
        arguments: serde_json::Map<String, serde_json::Value>,
    },
    /// Run a resource store command (`collab_types::store::wire::Command` JSON) on `app`'s
    /// resources in `workspace`, as the device's person: what an app the shell runs in its own
    /// process reads and writes its resources with.
    Resources {
        workspace: String,
        app: String,
        command: String,
    },
    /// Keep or release an account's sign-in in a workspace's vault, or forget the account.
    Vault(VaultCall),
    /// Admit the connection the vouch hands over as the app it names, which the shell launched:
    /// answered once the daemon serves it.
    Vouch(Vouch),
    /// Record the receipt of an effect an action the shell ran had, in `workspace`, as this
    /// device's: `redacted` is the redacted `tilo_actions::receipt::WorkspaceEffectReceipt` JSON.
    Receipt {
        workspace: String,
        redacted: Vec<u8>,
    },
    /// Whether the device records the receipts of effects in `workspace`: it does in a workspace
    /// it joined, each device in its own slice of it.
    KeepsReceipts { workspace: String },
    /// Whether the member whose device `certificate` names (`tilo_user_identity::DeviceCert` JSON)
    /// may read `app`'s `resource` of `workspace`: decided at the resource, for an agent the shell
    /// admitted itself, before the shell reads it for that agent.
    Authorizes {
        workspace: String,
        app: String,
        resource: String,
        certificate: String,
    },
    /// Serve `provider` on the device's dispatch from now on, offering what `catalogue` lists:
    /// each call of it reaches the shell on its link. Only a provider of the shell's own
    /// ([`serves`]) that nothing else serves. Asked again for a provider it serves already, the
    /// shell's catalogue of it is what `catalogue` lists from then on. It goes when the shell
    /// withdraws it ([`ShellCall::Withdraw`]) or its link ends, and a call it had not answered
    /// fails.
    Provide {
        provider: String,
        catalogue: tilo_actions::remote::CataloguePage,
    },
    /// Serve `provider` no more: the dispatch finds no such provider from now on.
    Withdraw { provider: String },
    /// Admit one hand-over to the device's tilolang processes: answered with the daemon's native
    /// socket and the one-use secret the hand-over is made with there ([`SHELL_PROCESSES`]).
    Processes,
    /// What the person says of themselves in `workspace` now, as their shell knows it
    /// ([`ShellWord`]), or nothing any more (`None`), and the runs this device executes there,
    /// each said as a member of its own: the device's daemon says it as the device's one word in
    /// the workspace's live session, beside what its apps say.
    Say {
        workspace: String,
        word: Option<Box<ShellWord>>,
        agents: Vec<SpokenFor>,
    },
    /// The person joins the call `call` names in `workspace`: answered with its channel and the
    /// generation of its rule once the daemon holds its media keys
    /// ([`ShellReply::Joined`]), or with why the call does not take this device.
    Join {
        workspace: String,
        call: ShellInCall,
    },
    /// The person leaves the call they are in in `workspace`.
    Leave { workspace: String },
    /// Every change of `workspace`'s members its governance names, oldest first: what a feed of
    /// the workspace's changes lists as changes of its members.
    MemberChanges { workspace: String },
    /// The key of an agent the person admitted at the shell: made, certified and kept by the
    /// device, which signs as it, so no key of an agent's is ever the shell's.
    AgentKey(AgentKeyCall),
    /// Launch an app as the person: answered with the order the shell starts it by once the
    /// daemon decided and recorded it ([`ShellReply::Launching`]), or why it refused, before any
    /// process exists.
    Launch(LaunchAsk),
    /// The launches the daemon ordered this shell to start since it last asked, waited for until
    /// there is one ([`ShellReply::Orders`]).
    Orders,
    /// The process of the ordered launch `ticket` started, held at its launch hold: `process` is
    /// the number of the descriptor pinning it (a pidfd), and `pid` its id as the shell sees it.
    /// Answered once the daemon bound it to the launch ([`ShellReply::Started`]); only then does
    /// the shell let the process go on. `window` is the tab the process shows a window in, for a
    /// launch the daemon decided ahead of the open that took it, before that tab existed: the
    /// daemon checks the launch may still start and binds the window to it.
    Started {
        ticket: u64,
        pid: u32,
        process: u32,
        window: Option<u64>,
    },
    /// What became of the launch `ticket` this shell started ([`ShellReply::Noted`]).
    LaunchEvent { ticket: u64, event: LaunchEvent },
    /// Bind a process this shell holds to a launch the daemon decides now
    /// ([`ShellReply::Adopted`]).
    Adopt(Adopt),
    /// Ask the daemon one MCP request (`request`, JSON-RPC) of the agent `agent` it runs for its
    /// person in `workspace`, answered with the session's answer ([`ShellReply::Agent`]). The
    /// device holds the agent's key and the workspace's admission, so the work that lands a run
    /// there is the daemon's; the session that does it is the person's, which is where the files
    /// it reads are. No key leaves the daemon, and the answer is the one the same session would
    /// give it.
    Agent(AgentMcp),
    /// The device's dispatch of this shell's person's calls, as a counter that moves when the
    /// person's part starts or stops serving them and when a provider this shell serves is offered
    /// again: answered [`ShellReply::DispatchState`] at once where `after` names another value,
    /// and otherwise once it moves, waiting at most `wait_ms`. A shell holds what it has to raise
    /// on the dispatch on this signal, never on a clock of its own.
    DispatchState { after: Option<u64>, wait_ms: u32 },
    /// Attach this live Browser window's anonymous memory to its own local
    /// record. The ticket supplies the workspace and launch identity. After
    /// readmission, restore only the previously attached record.
    #[cfg(target_os = "linux")]
    RetainPage {
        ticket: u64,
        instance: u64,
        item: String,
        memory: u32,
        restore: bool,
    },
    /// The seat saw this window close. Losing the shell link is a separate
    /// event and leaves the live window's memory intact.
    #[cfg(target_os = "linux")]
    ReleasePage { ticket: u64, instance: u64 },
    /// The same mapped window accepted the engine and record on the new
    /// connection. This confirms only a pending restore on this shell link.
    #[cfg(target_os = "linux")]
    ConfirmPage {
        ticket: u64,
        instance: u64,
        item: String,
    },
}

/// One MCP request of an agent the device runs, asked of the daemon by the person's session
/// ([`ShellCall::Agent`]): what a job the session carries out does where it needs the device's
/// workspace and the agent's key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentMcp {
    /// The workspace the agent works in.
    pub workspace: String,
    /// The agent's name, as the device knows it (`migrate`).
    pub agent: String,
    /// The request, as JSON-RPC.
    pub request: String,
}

/// What the shell asks of the key of an agent its person admitted ([`ShellCall::AgentKey`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentKeyCall {
    /// The key `agent`, which the person's devices list as `name`, signs with in `workspace`,
    /// certified by the root of `person`, the shell's own person: answered
    /// [`AgentKeyAnswer::Granted`].
    Grant {
        workspace: String,
        agent: String,
        name: String,
        person: [u8; 32],
    },
    /// `request` (a `tilo_actions::remote::InvokeRequest` as JSON) signed in `workspace` with
    /// `key`, a key a [`Self::Grant`] gave: answered [`AgentKeyAnswer::Signed`].
    Sign {
        workspace: String,
        key: [u8; 32],
        request: Vec<u8>,
    },
    /// The revocation the root of `person` signed for `key`, as their devices say now: answered
    /// [`AgentKeyAnswer::Revocation`].
    Revocation { person: [u8; 32], key: [u8; 32] },
}

/// The answer to an [`AgentKeyCall`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentKeyAnswer {
    /// The agent's public key.
    Granted([u8; 32]),
    /// The request, signed, as JSON.
    Signed(Vec<u8>),
    /// The revocation (a `tilo_user_identity::RevocationEntry` as JSON), or none while the key
    /// acts.
    Revocation(Option<Vec<u8>>),
}

/// What the person says of themselves in one workspace, as their shell knows it: what the
/// device's daemon says on the workspace's live session as the device's word
/// (`tilo_live::presence::Own`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ShellWord {
    /// Their name, as everyone sees it.
    pub label: String,
    /// What this device calls itself.
    pub device: String,
    /// The person this device belongs to, their root key as hex.
    pub user: Option<String>,
    /// When they last changed their profile, in Unix milliseconds; `0` for none known.
    pub profile_ms: u64,
    /// What they are doing, and whether the device read it off their steps.
    pub status: Option<(String, bool)>,
    /// How available they say they are.
    pub availability: collab_types::presence::Availability,
    /// The call they are in here.
    pub call: Option<ShellInCall>,
    /// Whose view they follow, by that member's publisher.
    pub following: Option<String>,
    /// The last wave they sent here.
    pub wave: Option<collab_types::presence::ShownWave>,
    /// Their pointer over a tile: its tab and the point in the tile's pixels.
    pub pointer: Option<(u64, f32, f32)>,
    /// Their screen, as a shell draws it.
    pub shell: Option<Box<collab_types::presence::ShellPresence>>,
    /// What each app the shell runs itself last said of them, under each of its keys.
    pub apps: Vec<collab_types::presence::Presence>,
}

/// A call the person is in, as their presence says it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "camera, screen, muted and deafened are each their own flag a person shows in a call"
)]
pub struct ShellInCall {
    pub call: collab_types::presence::CallPresence,
    pub camera: bool,
    pub screen: bool,
    pub muted: bool,
    pub deafened: bool,
}

/// One run this device executes, said as a member of its own in a workspace: its session, the
/// member it is, and its face.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpokenFor {
    pub session: String,
    pub member: String,
    pub face: collab_types::presence::ShellPresence,
}

/// What the name of every provider a shell serves begins with, besides the session's own actions
/// ([`tilo_actions::remote::SESSION_ACTIONS_PROVIDER`]).
pub const SHELL_PROVIDERS: &str = "session.";

/// The provider a shell serves its session's services as (the apps it runs and their records, the
/// screen, the sound): what the session publishes beside its own actions, so it is listed and
/// admitted under the session's own app, and a path under `session` reaches both.
pub const SESSION_SERVICES: &str = "session.services";

/// The providers a shell serves under the ids apps have always called them by, each with the
/// application the dispatch admits its calls under (the one whose window offers them). Each needs
/// the person's seat, so the desktop session answers it: the activity the shell shows, the person's
/// settings and model keys on this computer, the account this computer is signed in to, the
/// machines it plans, and the workspace's events, which read the shortcuts this session saves.
/// They answer the person's shell alone: what they hold is their secrets, which no other program
/// of the person's reaches ([`PERSON_PROVIDERS`] is the contrary). The settings are the one
/// exception: a section holds no secret, and the person's programs and agents call its actions
/// as Settings' window does, by the workspace's grants.
pub const SEAT_PROVIDERS: &[(&str, &str)] = {
    use tilo_actions::remote::{
        MACHINES_PROVIDER, MODELS_PROVIDER, SERVER_ACCOUNT_PROVIDER, WORKSPACE_ACTIVITY_PROVIDER,
        WORKSPACE_EVENTS_PROVIDER, settings_resources,
    };
    const SETTINGS: &str = settings_resources::APP;
    &[
        (WORKSPACE_ACTIVITY_PROVIDER, tilo_app_id::apps::ACTIVITY),
        (MACHINES_PROVIDER, "so.tilo.imager"),
        (MODELS_PROVIDER, SETTINGS),
        (SERVER_ACCOUNT_PROVIDER, SETTINGS),
        (settings_resources::PROVIDER, SETTINGS),
        (WORKSPACE_EVENTS_PROVIDER, WORKSPACE_EVENTS_PROVIDER),
    ]
};

/// The providers a shell serves for the person rather than for their seat, each with the
/// application the dispatch admits its calls under: the person's own work, run in their session
/// because it reads and writes their files, and reached by their apps and programs as any other
/// provider is, by the workspace's grants.
pub const PERSON_PROVIDERS: &[(&str, &str)] = &[
    // A device's migrations (provider `so.tilo.migrate.engine`): a device whose daemon is the
    // computer's own never reads a person's files as its own account, so the person's session
    // runs every step, and lands each in the workspace through the agent session the device
    // keeps ([`ShellCall::Agent`]).
    ("so.tilo.migrate.engine", "so.tilo.migrate"),
];

/// The providers a shell serves for its device, each with the application the dispatch admits its
/// calls under: what only this device has, which the person's other devices read through an app
/// the workspace lets drive it, decided by that grant. Each is reached at the fixed addresses its
/// listing names.
pub const DEVICE_PROVIDERS: &[(&str, &str)] = &[(
    tilo_actions::remote::DEVICE_OFFERS_PROVIDER,
    tilo_actions::remote::DEVICE_APP,
)];

/// The application the dispatch admits the calls of `provider` under, when it is one a shell
/// serves for its device ([`DEVICE_PROVIDERS`]).
#[must_use]
pub fn device_app(provider: &str) -> Option<&'static str> {
    DEVICE_PROVIDERS
        .iter()
        .find_map(|(served, app)| (*served == provider).then_some(*app))
}

/// The application the dispatch admits the calls of `provider` under, when it is one of the
/// [`SEAT_PROVIDERS`].
#[must_use]
pub fn seat_app(provider: &str) -> Option<&'static str> {
    SEAT_PROVIDERS
        .iter()
        .find_map(|(served, app)| (*served == provider).then_some(*app))
}

/// The application the dispatch admits the calls of `provider` under, when it is one a shell
/// serves for the person rather than for their seat ([`PERSON_PROVIDERS`]).
#[must_use]
pub fn person_app(provider: &str) -> Option<&'static str> {
    PERSON_PROVIDERS
        .iter()
        .find_map(|(served, app)| (*served == provider).then_some(*app))
}

/// Whether `provider` is one a shell serves: its own, one of the [`SEAT_PROVIDERS`], the
/// [`PERSON_PROVIDERS`] or the [`DEVICE_PROVIDERS`], never one the device or an app answers.
#[must_use]
pub fn serves(provider: &str) -> bool {
    provider == tilo_actions::remote::SESSION_ACTIONS_PROVIDER
        || seat_app(provider).is_some()
        || person_app(provider).is_some()
        || device_app(provider).is_some()
        || provider
            .strip_prefix(SHELL_PROVIDERS)
            .is_some_and(|name| !name.is_empty())
}

/// What a person typed into the fields of an ask an approved call answers (a password, a
/// passphrase), in the order the ask took them. It travels on the shell link alone, beside the
/// call's frame and never in it, and is never shown in a log.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Typed(pub Vec<zeroize::Zeroizing<String>>);

impl std::fmt::Debug for Typed {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "Typed({} answers)", self.0.len())
    }
}

/// A shell's ask of a workspace's vault and accounts. The vault opens on this device alone, so the
/// shell asks, and is answered only what the person who asks may have.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum VaultCall {
    /// Keep `password` as the sign-in of the account titled `title`, replacing the entry `item`
    /// names when it names one, as `caller` asks: the device's person, or the run or agent the
    /// app that asked was working for, decided as itself. Answered with the entry's reference
    /// (`vault.item:<id>`).
    Keep {
        workspace: String,
        caller: Box<tilo_actions::remote::KeptCaller>,
        item: Option<String>,
        title: String,
        username: String,
        /// The servers the sign-in is for, and nowhere else.
        places: Vec<String>,
        password: String,
    },
    /// Release the sign-in of the entry `item` to `app`, as `caller` asks: the device's person,
    /// or the run or agent `app` was working for, decided as itself. Answered with the secret.
    Release {
        workspace: String,
        caller: Box<tilo_actions::remote::KeptCaller>,
        app: String,
        item: String,
    },
    /// Write how this device's sync of the account `account` went (`health`, a word of
    /// `accounts::SyncHealth`, whether it is signed in, and what it said) into the workspace's
    /// accounts as this device's report, as `person` asks from `device`. Answered with the
    /// account.
    ReportSync {
        workspace: String,
        person: [u8; 32],
        device: [u8; 32],
        account: String,
        health: String,
        signed_in: bool,
        message: String,
    },
    /// Browser's ask `command` for one of the website sessions the person `person` selected,
    /// decided where the vault is. Answered with Browser's reply, as JSON.
    WebsiteSession {
        workspace: String,
        person: [u8; 32],
        command: crate::BrowserServiceSessionCommand,
    },
}

impl std::fmt::Debug for VaultCall {
    /// Names the call and what it is about, never the password it carries.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Keep {
                workspace, title, ..
            } => write!(
                formatter,
                "Keep {{ workspace: {workspace}, title: {title} }}"
            ),
            Self::Release {
                workspace,
                app,
                item,
                ..
            } => write!(
                formatter,
                "Release {{ workspace: {workspace}, app: {app}, item: {item} }}"
            ),
            Self::ReportSync {
                workspace,
                account,
                health,
                ..
            } => write!(
                formatter,
                "ReportSync {{ workspace: {workspace}, account: {account}, health: {health} }}"
            ),
            Self::WebsiteSession { workspace, .. } => {
                write!(formatter, "WebsiteSession {{ workspace: {workspace} }}")
            }
        }
    }
}

/// What a [`VaultCall`] is answered with: an entry's reference, a released secret, the account
/// reported, or Browser's reply about a website session. Never shown in a log.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultAnswer(pub String);

impl std::fmt::Debug for VaultAnswer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("VaultAnswer(..)")
    }
}

/// The daemon's answer to a [`ShellCall`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShellReply {
    /// A [`ShellCall::Readable`] or [`ShellCall::KeepsReceipts`].
    Is(bool),
    /// A [`ShellCall::Workspaces`].
    Workspaces(Vec<String>),
    /// A [`ShellCall::Write`]: the workspace holds it, or why it took nothing of it, as
    /// `WriteRefusal` JSON.
    Written(Result<(), String>),
    /// A [`ShellCall::Served`]: `Ok` once the serving device holds each write, `Err` with why it
    /// refused one. `None` when the workspace has no serving device to ask: one the device keeps
    /// itself.
    Served(Option<Result<(), String>>),
    /// A [`ShellCall::Writes`].
    Writes(WritesPage),
    /// A [`ShellCall::Standing`].
    Standing(StandingReading),
    /// A [`ShellCall::StandingInvoke`]: what the action did.
    StandingInvoked(super::Receipt),
    /// A [`ShellCall::Press`]: the press is recorded, and proves one call.
    Pressed,
    /// A [`ShellCall::Say`]: the daemon says it from now on.
    Said,
    /// A [`ShellCall::Join`]: the call's channel and the generation of its rule, or why the call
    /// does not take this device. A [`ShellCall::Leave`] is answered `Ok(None)`.
    Joined(Result<Option<(String, u64)>, String>),
    /// A [`ShellCall::Resources`]: the store's `collab_types::store::wire::Reply` as JSON, or why
    /// the command was not run.
    Resources(Result<String, String>),
    /// A [`ShellCall::Vault`]: what the call is answered with, or why it was refused.
    Vault(Result<VaultAnswer, String>),
    /// A [`ShellCall::Vouch`]: the daemon serves the connection as the app.
    Vouched,
    /// A [`ShellCall::Receipt`]: kept in the workspace, or why it was not.
    Receipted(Result<(), String>),
    /// A [`ShellCall::Authorizes`]: allowed, or why not.
    Authorized(Result<(), String>),
    /// A [`ShellCall::Provide`] or a [`ShellCall::Withdraw`]: done.
    Providing,
    /// A [`ShellCall::Processes`]: the daemon's native socket the hand-over is made on
    /// ([`SHELL_PROCESSES`]), and the secret it is made with.
    Processes {
        socket: std::path::PathBuf,
        secret: [u8; SHELL_SECRET_BYTES],
    },
    /// A [`ShellCall::MemberChanges`], or why the device holds none.
    MemberChanges(Result<Vec<ShellMemberChange>, String>),
    /// A [`ShellCall::AgentKey`], or why the device refused it.
    AgentKey(Result<AgentKeyAnswer, String>),
    /// A [`ShellCall::Launch`]: the order the shell starts the launch by, or why the daemon
    /// refused it.
    Launching(Result<LaunchOrder, String>),
    /// A [`ShellCall::Orders`].
    Orders(Vec<LaunchOrder>),
    /// A [`ShellCall::Started`]: the process is the launch's, or why the daemon refused it (the
    /// shell then ends it).
    Started(Result<(), String>),
    /// A [`ShellCall::LaunchEvent`]: kept, or why the daemon knows no such launch.
    Noted(Result<(), String>),
    /// A [`ShellCall::Adopt`]: the launch's ticket, or why the daemon refused it.
    Adopted(Result<u64, String>),
    /// A [`ShellCall::Agent`]: the session's answer as JSON-RPC, `None` for a notification, or why
    /// the daemon could not ask the session.
    Agent(Result<Option<String>, String>),
    /// A [`ShellCall::DispatchState`]: the counter now.
    DispatchState(u64),
    /// The daemon is following the window's local record.
    #[cfg(target_os = "linux")]
    PageRetained,
    /// The daemon let go of the closed window's record.
    #[cfg(target_os = "linux")]
    PageReleased,
    /// The daemon accepted the window's acknowledgment of its restored page.
    #[cfg(target_os = "linux")]
    PageConfirmed,
}

/// One change of a workspace's members as its governance names it: the change's hash, the
/// message naming its action and who decided it, the time its commit carries (Unix seconds), and
/// the people it is about, as the signed operations it wrote name them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellMemberChange {
    pub change: [u8; 32],
    pub message: String,
    pub time: i64,
    pub subjects: Vec<String>,
}

/// A document the device took a write to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentWritten {
    pub workspace: String,
    pub app: String,
    /// The record's id on the wire, `""` for the app's primary.
    pub record: String,
}

/// How far a follower of the device's writes read: how many writes it was told of, as the daemon
/// that told it counts them. A daemon that restarted counts anew (another `epoch`), and a
/// follower whose cursor it cannot read on from is told to read everything again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WritesCursor {
    /// Which daemon counted: a new one for each start of it.
    pub epoch: u64,
    /// How many writes the follower was told of.
    pub told: u64,
}

/// What a [`ShellCall::Writes`] answers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WritesPage {
    /// Each document written after the cursor, oldest first. `None` when the daemon cannot say
    /// what was written after it (it restarted, or more was written than it keeps), so the
    /// follower reads everything it follows again: nothing written is ever missed.
    pub writes: Option<Vec<DocumentWritten>>,
    /// The cursor to follow on from.
    pub cursor: WritesCursor,
}

/// Where one of the standing's resources stands, as the daemon that read it counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StandingAt {
    /// Which daemon read it: a new one for each start of it.
    pub epoch: u64,
    /// The revision of the daemon's published resources it was read at.
    pub revision: u64,
}

/// What a [`ShellCall::Standing`] answers: the reading as JSON, `None` when nothing publishes
/// the resource, and where it stands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StandingReading {
    pub at: StandingAt,
    pub reading: Option<String>,
}

/// The provider the daemon serves the shell's own actions under, one per [`ShellCall`] kind.
pub const SHELL_ACTIONS: &str = "device.shell";

/// The action of [`SHELL_ACTIONS`] that asks `call`, and its input.
///
/// # Errors
/// The call does not encode.
pub fn action_of(
    call: &ShellCall,
) -> Result<(String, serde_json::Map<String, serde_json::Value>), String> {
    let (kind, input) = match serde_json::to_value(call).map_err(|error| error.to_string())? {
        serde_json::Value::String(kind) => (kind, serde_json::Map::new()),
        serde_json::Value::Object(tagged) if tagged.len() == 1 => {
            let Some((kind, input)) = tagged.into_iter().next() else {
                return Err("a shell call names its kind".to_owned());
            };
            match input {
                serde_json::Value::Object(input) => (kind, input),
                other => (
                    kind,
                    serde_json::Map::from_iter([("value".to_owned(), other)]),
                ),
            }
        }
        other => return Err(format!("a shell call encodes as {other}")),
    };
    Ok((kebab(&kind), input))
}

/// The [`ShellCall`] `action` of [`SHELL_ACTIONS`] asks with `input`.
///
/// # Errors
/// No shell call is that action, or the input is not its.
pub fn call_of(
    action: &str,
    input: serde_json::Map<String, serde_json::Value>,
) -> Result<ShellCall, String> {
    let kind = camel(action);
    let tagged = if input.is_empty() {
        serde_json::Value::String(kind.clone())
    } else {
        match input.get("value") {
            Some(value) if input.len() == 1 => serde_json::Value::Object(
                serde_json::Map::from_iter([(kind.clone(), value.clone())]),
            ),
            _ => serde_json::Value::Object(serde_json::Map::from_iter([(
                kind.clone(),
                serde_json::Value::Object(input.clone()),
            )])),
        }
    };
    serde_json::from_value(tagged)
        .or_else(|_| {
            serde_json::from_value(serde_json::Value::Object(serde_json::Map::from_iter([(
                kind,
                serde_json::Value::Object(input),
            )])))
        })
        .map_err(|error| format!("{action} is no call of the shell's: {error}"))
}

/// Every action of [`SHELL_ACTIONS`], by name, with what it does: the catalogue the daemon lists.
pub const SHELL_ACTION_NAMES: &[(&str, &str)] = &[
    ("readable", "Whether a record of a workspace reads now"),
    ("workspaces", "The workspaces this device holds"),
    (
        "write",
        "Write changes to a record, signed and sealed as this device",
    ),
    (
        "served",
        "Wait until the serving device holds this device's writes",
    ),
    ("press", "Record the person's press in a window"),
    ("writes", "The documents written after a cursor"),
    ("standing", "How a workspace stands"),
    (
        "standing-invoke",
        "Invoke an action of how a workspace stands",
    ),
    (
        "resources",
        "Run a record command of an app the shell runs itself",
    ),
    (
        "vault",
        "Keep or release an account's sign-in in a workspace's vault",
    ),
    ("vouch", "Hand the daemon a connection to serve"),
    ("receipt", "Record the receipt of an effect"),
    (
        "keeps-receipts",
        "Whether this device records receipts in a workspace",
    ),
    ("authorizes", "Whether a device may read a record"),
    (
        "provide",
        "Serve a provider of the shell's on the device's dispatch",
    ),
    ("withdraw", "Serve a provider of the shell's no more"),
    (
        "processes",
        "Admit one hand-over to the device's tilolang processes",
    ),
    ("say", "What the person says of themselves in a workspace"),
    ("join", "Join a call"),
    ("leave", "Leave a call"),
    ("member-changes", "Every change of a workspace's members"),
    ("agent-key", "The key of an agent the person admitted"),
    ("launch", "Launch an app as the person"),
    (
        "orders",
        "The launches the daemon ordered this shell to start",
    ),
    ("started", "The process of an ordered launch started"),
    ("launch-event", "What became of a launch"),
    ("adopt", "Bind a process to a launch"),
    #[cfg(target_os = "linux")]
    (
        "retain-page",
        "Keep a live Browser window's record in memory",
    ),
    #[cfg(target_os = "linux")]
    ("release-page", "Release a closed Browser window's record"),
    #[cfg(target_os = "linux")]
    (
        "confirm-page",
        "Confirm the restored page in a Browser window",
    ),
    ("agent", "One request of an agent the device runs"),
    (
        "dispatch-state",
        "The device's dispatch of the person's calls, as a counter",
    ),
];

/// The daemon's answer `reply`, as the output value of the action that asked it.
///
/// # Errors
/// The reply does not encode.
pub fn reply_value(reply: &ShellReply) -> Result<serde_json::Value, String> {
    serde_json::to_value(reply).map_err(|error| error.to_string())
}

/// The [`ShellReply`] an action of [`SHELL_ACTIONS`] answered as `value`.
///
/// # Errors
/// The value is no reply.
pub fn reply_of(value: serde_json::Value) -> Result<ShellReply, String> {
    serde_json::from_value(value)
        .map_err(|error| format!("the daemon's answer does not read: {error}"))
}

/// `UpperCamel` as `kebab-case`.
fn kebab(kind: &str) -> String {
    let mut kebab = String::with_capacity(kind.len().saturating_add(4));
    for (at, letter) in kind.chars().enumerate() {
        if letter.is_ascii_uppercase() {
            if at > 0 {
                kebab.push('-');
            }
            kebab.push(letter.to_ascii_lowercase());
        } else {
            kebab.push(letter);
        }
    }
    kebab
}

/// `kebab-case` as `UpperCamel`.
fn camel(action: &str) -> String {
    action
        .split('-')
        .map(|word| {
            let mut letters = word.chars();
            letters.next().map_or_else(String::new, |first| {
                first.to_ascii_uppercase().to_string() + letters.as_str()
            })
        })
        .collect()
}

#[cfg(test)]
mod actions_tests {
    use super::*;

    /// Every kind of call is one action of the shell's, by the name the catalogue lists, and
    /// reads back as the call it was.
    #[test]
    fn each_call_is_an_action_and_back() {
        let calls = [
            ShellCall::Workspaces,
            ShellCall::Orders,
            ShellCall::Writes { after: None },
            ShellCall::MemberChanges {
                workspace: "w".into(),
            },
            ShellCall::DispatchState {
                after: Some(3),
                wait_ms: 10,
            },
            #[cfg(target_os = "linux")]
            ShellCall::RetainPage {
                ticket: 9,
                instance: 42,
                item: "root-pages/one".into(),
                memory: 7,
                restore: true,
            },
            #[cfg(target_os = "linux")]
            ShellCall::ReleasePage {
                ticket: 9,
                instance: 42,
            },
            #[cfg(target_os = "linux")]
            ShellCall::ConfirmPage {
                ticket: 9,
                instance: 42,
                item: "root-pages/one".into(),
            },
            ShellCall::Write {
                workspace: "w".into(),
                app: "a".into(),
                kind: None,
                record: String::new(),
                changes: vec![1, 2, 3],
            },
            ShellCall::Vault(VaultCall::Release {
                workspace: "w".into(),
                caller: Box::new(
                    tilo_actions::remote::Caller::authenticated([1; 32], [2; 32])
                        .running_shortcut("nightly")
                        .kept(),
                ),
                app: "a".into(),
                item: "vault.item:1".into(),
            }),
        ];
        for call in calls {
            let (action, input) = action_of(&call).unwrap();
            assert!(
                SHELL_ACTION_NAMES.iter().any(|(name, _)| *name == action),
                "{action} is listed"
            );
            assert_eq!(call_of(&action, input).unwrap(), call);
        }
        assert!(call_of("no-such", serde_json::Map::new()).is_err());
    }
}
