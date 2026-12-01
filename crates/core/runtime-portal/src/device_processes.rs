//! The device's tilolang processes, as a desktop session reaches them.
//!
//! The device's daemon runs every tilolang process of this computer, one per workspace and app,
//! whether or not anyone is signed in at a desktop. A desktop session is one of its clients: it
//! opens each window's connections (its patch connection, its collaboration connection attested
//! from the session's own launch record, its identity service, the content store, the chooser and
//! the clipboard) and hands them to the daemon with the instance ([`ToDevice::Instance`]), which
//! verifies the app's installation, attaches the instance to its app's origin connector when the
//! app has one, and hands it to the process of its workspace and app. The session's own services
//! reach an app's origin connector the same way ([`ToDevice::Origin`]): the daemon runs every
//! connector of the device. What changed for the processes already running is said the
//! same way: the person's formats and language ([`ToDevice::Locale`]).
//!
//! Each ask is one packet socket of its own: one [`ToDevice`] with the descriptors it carries, one
//! [`FromDevice`] back. The session asks for it on the shell link the daemon started it with
//! (`runtime_collab::wire::shell::ShellCall::Processes`) and hands it over on the daemon's native
//! socket (`runtime_collab::wire::shell::SHELL_PROCESSES`), admitted by the account the kernel
//! names for that connection and the one-use secret its link was answered: no other process of
//! another account, and none of the apps the daemon started.

use std::io;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::packet::{Descriptor, Packet};
use crate::process_link::{Locale, MediaCommand, MediaView, OpenRequest, TaskFds, TaskRequest};

/// What a session asks of the device's processes.
#[derive(Debug, Serialize, Deserialize)]
pub enum ToDevice {
    /// Run `instance` in the process of its workspace and app, starting it when none runs.
    Instance {
        instance: Box<HandedInstance>,
        fds: HandedFds,
    },
    /// The person's formats or language changed: every process running is told.
    Locale(Locale),
    /// What the person may do in apps of `workspace`, which a window now asks its device
    /// instead: read so a caller that still sends it is not refused, and let go.
    Access {
        workspace: String,
        apps: Vec<crate::process_link::RetiredAccess>,
    },
    /// The processes running now.
    Running,
    /// Run `command` as the Playback `id`'s own action, on the instance that plays it.
    Media { id: String, command: MediaCommand },
    /// Tell this connection what each app plays from now on, as its Playback moves
    /// ([`FromDevice::Media`], after [`FromDevice::Following`]), in place of the connection told
    /// before: what the desktop's media controls show.
    FollowMedia,
    /// Attach `connection` to `app`'s connector of `origin` in `workspace`, starting the connector
    /// when none runs: what one of the session's services reads that outside service over.
    Origin {
        app: String,
        origin: String,
        workspace: String,
        #[serde(with = "crate::packet::fd")]
        connection: Descriptor,
    },
    /// Start an agent task's host for `request`, with its program connection and the apps its
    /// programs compile against in `fds`: a tilolang process of the task's own.
    Task {
        request: Box<TaskRequest>,
        fds: TaskFds,
    },
    /// Show `anchor` in the window `instance` of `app` in `workspace`, as a search hit's `open`
    /// shows it: a place in the document the window shows.
    Reveal {
        workspace: String,
        app: String,
        instance: u64,
        anchor: String,
    },
    /// Tell this connection, from now on, of the windows this session handed over whose instances
    /// must move to another process ([`FromDevice::Moved`], after [`FromDevice::Following`]): their
    /// app was installed again on other runtimes than the process they run in, which only a process
    /// of those runtimes runs. The session hands each window's instance over again, and the window
    /// shows it from the new process.
    FollowMoves,
}

impl Packet for ToDevice {}

/// The daemon's answer to a [`ToDevice`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum FromDevice {
    /// The instance runs: whether its process started for it. `Err` says why it runs nowhere
    /// (the workspace is not the person's here, the app does not verify, no process took it).
    Handed(Result<bool, String>),
    /// The processes running now.
    Running(Vec<Running>),
    /// What changed was said to the processes it is about.
    Told,
    /// A [`ToDevice::Media`]: whether a process here plays that Playback. A
    /// [`ToDevice::Reveal`]: whether a process here runs that window.
    Pressed(bool),
    /// A [`ToDevice::FollowMedia`]: what each app plays follows on this connection. A
    /// [`ToDevice::FollowMoves`]: the instances that must move follow on it.
    Following,
    /// What an app plays now, on a connection that follows it.
    Media(MediaChange),
    /// A [`ToDevice::Origin`]: the connection is attached to the connector, or why it is not.
    Attached(Result<(), String>),
    /// A [`ToDevice::Task`]: the task's host started, or why it did not.
    Started(Result<(), String>),
    /// On a connection that follows moves: these instances of the app in the workspace, which this
    /// session handed over, run in a process of runtimes their app's installed build no longer
    /// names. Each is to be handed over again, with its window's new connections.
    Moved(Running),
}

/// What one of the device's apps plays, as the system's media controls hear it: the Playback's
/// whole view when it moved, or the id of the one that stopped playing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum MediaChange {
    Playing(MediaView),
    Stopped(String),
}

impl Packet for FromDevice {}

/// One press of the person at a window, as the window asks its device to sign it: what was
/// pressed, as a JSON object, which the call names as its argument. The device signs the call for
/// the app and workspace the window's instance was handed over in, and nothing else.
#[derive(Debug, Serialize, Deserialize)]
pub struct Press {
    pub act: String,
}

impl Packet for Press {}

/// The device's answer to a [`Press`].
#[derive(Debug, Serialize, Deserialize)]
pub enum PressSigned {
    /// The call it signed, as JSON (`tilo_actions::remote::SignedCall`), and the member it
    /// names, as a write's stamp names its invoker.
    Signed { call: Vec<u8>, invoker: String },
    /// Why it signed none.
    Refused(String),
}

impl Packet for PressSigned {}

/// One process running: its workspace and app, and the calls it runs.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Running {
    pub workspace: String,
    pub app: String,
    pub instances: Vec<u64>,
}

/// One instance, as a session hands it over: the app and workspace it runs in, the window it
/// draws (or none, for a call that shows nothing), who is at it, and what it opens.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HandedInstance {
    pub app: String,
    pub workspace: String,
    /// The window's instance: the tab it takes.
    pub instance: u64,
    /// The member at the window, whose steps its undo takes back.
    pub person: String,
    /// The record the window was asked to show, by its id.
    pub document: Option<String>,
    /// The item the window opens on, by its anchor.
    pub reveal: Option<String>,
    /// What the window opens: a file of the content store, or a link.
    pub open: Option<OpenRequest>,
    /// The person's formats and language, as the session resolved them.
    pub locale: Locale,
    /// Where the workspace's resources open on the web, as JSON, when the session knows it.
    pub link_home: Option<String>,
}

/// The connections a session opened for one instance.
#[derive(Debug, Serialize, Deserialize)]
pub struct HandedFds {
    /// The process's end of the window's patch connection: `None` for a call that shows nothing.
    #[serde(with = "crate::packet::optional_fd")]
    pub patch: Option<Descriptor>,
    /// The instance's collaboration connection, attested as that window of the app's launch, or
    /// as a call that shows nothing.
    #[serde(with = "crate::packet::fd")]
    pub collaboration: Descriptor,
    /// Its identity-service connection, named for the app and workspace.
    #[serde(with = "crate::packet::fd")]
    pub identity: Descriptor,
    /// Its connection to the device's content store, scoped to the app in its workspace.
    #[serde(with = "crate::packet::optional_fd")]
    pub content: Option<Descriptor>,
    /// Its connection to the person's chooser, when the session serves one.
    #[serde(with = "crate::packet::optional_fd")]
    pub chooser: Option<Descriptor>,
    /// Its connection to the person's clipboard, when the session serves one.
    #[serde(with = "crate::packet::optional_fd")]
    pub clipboard: Option<Descriptor>,
    /// Its connection to the session's tools service, made for this app in its workspace.
    #[serde(with = "crate::packet::optional_fd")]
    pub tools: Option<Descriptor>,
    /// The device's end of the connection on which the window asks it to sign each press of the
    /// person at it ([`Press`]), for this app in its workspace: what makes the writes a press
    /// makes theirs. `None` for a call that shows nothing.
    #[serde(with = "crate::packet::optional_fd")]
    pub presses: Option<Descriptor>,
}

/// What opens one connection to the device's processes, for one ask.
pub type Connect = dyn Fn() -> io::Result<Descriptor> + Send + Sync;

/// The device's processes, as the person's shell asks them.
#[derive(Clone)]
pub struct Device {
    connect: Arc<Connect>,
}

impl std::fmt::Debug for Device {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Device")
    }
}

impl Device {
    /// The processes each ask reaches on a connection `connect` opens.
    #[must_use]
    pub fn over(connect: Arc<Connect>) -> Self {
        Self { connect }
    }

    /// Run `instance` with its connections `fds` in the process of its workspace and app: whether
    /// its process started for it.
    ///
    /// # Errors
    /// [`io::ErrorKind::PermissionDenied`] with why it runs nowhere, or the connection's error.
    pub fn hand_over(&self, instance: HandedInstance, fds: HandedFds) -> io::Result<bool> {
        let asked = ToDevice::Instance {
            instance: Box::new(instance),
            fds,
        };
        match self.ask(&asked)? {
            FromDevice::Handed(Ok(started)) => Ok(started),
            FromDevice::Handed(Err(refusal)) => {
                Err(io::Error::new(io::ErrorKind::PermissionDenied, refusal))
            }
            other => Err(unexpected(&other)),
        }
    }

    /// Tell every process running that the person's formats or language are now `locale`.
    ///
    /// # Errors
    /// The connection's error.
    pub fn locale_changed(&self, locale: Locale) -> io::Result<()> {
        self.told(&ToDevice::Locale(locale))
    }

    /// The processes running now.
    ///
    /// # Errors
    /// The connection's error.
    pub fn running(&self) -> io::Result<Vec<Running>> {
        match self.ask(&ToDevice::Running)? {
            FromDevice::Running(running) => Ok(running),
            other => Err(unexpected(&other)),
        }
    }

    /// Run `command` as the Playback `id`'s own action: whether a process here plays it.
    ///
    /// # Errors
    /// The connection's error.
    pub fn media_command(&self, id: &str, command: MediaCommand) -> io::Result<bool> {
        match self.ask(&ToDevice::Media {
            id: id.to_owned(),
            command,
        })? {
            FromDevice::Pressed(pressed) => Ok(pressed),
            other => Err(unexpected(&other)),
        }
    }

    /// Show `anchor` in the window `instance` of `app` in `workspace`: whether a process here
    /// runs that window.
    ///
    /// # Errors
    /// The connection's error.
    pub fn reveal(
        &self,
        workspace: &str,
        app: &str,
        instance: u64,
        anchor: &str,
    ) -> io::Result<bool> {
        match self.ask(&ToDevice::Reveal {
            workspace: workspace.to_owned(),
            app: app.to_owned(),
            instance,
            anchor: anchor.to_owned(),
        })? {
            FromDevice::Pressed(shown) => Ok(shown),
            other => Err(unexpected(&other)),
        }
    }

    /// A connection each [`MediaChange`] of the device's apps follows on, as
    /// [`FromDevice::Media`], from now on: read it with [`Packet::receive`] until it ends, which
    /// it does when another follows them instead or the daemon ends.
    ///
    /// # Errors
    /// The connection's error.
    pub fn follow_media(&self) -> io::Result<Descriptor> {
        let connection = (self.connect)()?;
        ToDevice::FollowMedia.send(&connection)?;
        match FromDevice::receive(&connection)? {
            Some(FromDevice::Following) => Ok(connection),
            Some(other) => Err(unexpected(&other)),
            None => Err(io::Error::new(
                io::ErrorKind::ConnectionRefused,
                "the device's daemon closed the connection without following its apps' media",
            )),
        }
    }

    /// A connection the daemon tells of the instances of this session that must move to another
    /// process ([`FromDevice::Moved`]), from now on: read it with [`Packet::receive`] until it
    /// ends, which it does when this session follows them on another or the daemon ends.
    ///
    /// # Errors
    /// The connection's error.
    pub fn follow_moves(&self) -> io::Result<Descriptor> {
        let connection = (self.connect)()?;
        ToDevice::FollowMoves.send(&connection)?;
        match FromDevice::receive(&connection)? {
            Some(FromDevice::Following) => Ok(connection),
            Some(other) => Err(unexpected(&other)),
            None => Err(io::Error::new(
                io::ErrorKind::ConnectionRefused,
                "the device's daemon closed the connection without following moves",
            )),
        }
    }

    /// A connection to `app`'s connector of `origin` in `workspace`, which the daemon starts when
    /// none runs.
    ///
    /// # Errors
    /// [`io::ErrorKind::PermissionDenied`] with why no connector is reached, or the connection's
    /// error.
    #[cfg(unix)]
    pub fn origin(&self, app: &str, origin: &str, workspace: &str) -> io::Result<Descriptor> {
        let (ours, connection) = crate::origin_connector::connection()?;
        let asked = ToDevice::Origin {
            app: app.to_owned(),
            origin: origin.to_owned(),
            workspace: workspace.to_owned(),
            connection,
        };
        match self.ask(&asked)? {
            FromDevice::Attached(Ok(())) => Ok(ours),
            FromDevice::Attached(Err(refusal)) => {
                Err(io::Error::new(io::ErrorKind::PermissionDenied, refusal))
            }
            other => Err(unexpected(&other)),
        }
    }

    /// Start an agent task's host for `request`, with its program connection and apps `fds`.
    ///
    /// # Errors
    /// [`io::ErrorKind::PermissionDenied`] with why it starts nowhere, or the connection's error.
    pub fn start_task(&self, request: TaskRequest, fds: TaskFds) -> io::Result<()> {
        let asked = ToDevice::Task {
            request: Box::new(request),
            fds,
        };
        match self.ask(&asked)? {
            FromDevice::Started(Ok(())) => Ok(()),
            FromDevice::Started(Err(refusal)) => {
                Err(io::Error::new(io::ErrorKind::PermissionDenied, refusal))
            }
            other => Err(unexpected(&other)),
        }
    }

    fn told(&self, message: &ToDevice) -> io::Result<()> {
        match self.ask(message)? {
            FromDevice::Told => Ok(()),
            other => Err(unexpected(&other)),
        }
    }

    /// Ask the daemon `message` on a connection of its own, and read its answer.
    fn ask(&self, message: &ToDevice) -> io::Result<FromDevice> {
        let connection = (self.connect)()?;
        message.send(&connection)?;
        FromDevice::receive(&connection)?.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::ConnectionRefused,
                "the device's daemon closed the connection without answering: it takes \
                 hand-overs from the shell it started alone",
            )
        })
    }
}

fn unexpected(answer: &FromDevice) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("the device's daemon answered something else: {answer:?}"),
    )
}
