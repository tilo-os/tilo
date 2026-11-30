//! An app a test plays from its own process: the launch the device's daemon records for it, and
//! the connections its window joins with.
//!
//! The daemon decides every launch before any process exists, and admits an app's connection only
//! for a launch it recorded under a ticket, from the process it started: a test that speaks as an
//! app from its own process has no such launch, and its connection is refused.
//!
//! So the session starts one. The launcher it starts its apps through is a stand-in that
//! re-executes this test binary in the mode [`the_child`] names, in place of itself: the process
//! the session recorded is the process that plays the app. That child waits for the session's
//! release, connects the app wire and its identity as the launch names them, and hands both
//! connections back here over a private socket, one pair per window. The test's own host speaks on
//! them, so the closures that drive the app stay in the test.
//!
//! A tilolang app's code runs in no process of its own: the session hands each run it starts,
//! with the connections it made for it, to the device's tilolang host. The test is that host for
//! the apps it plays: the session hands their runs here, and the test's own host speaks on
//! the run's connections as the device's would. Every other run goes on to the device.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "test fixtures: a failed step is the assertion"
)]

use std::io::Write as _;
use std::os::fd::{AsFd as _, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Mutex;

use tilo_app_host::services::LauncherServices as _;
use tilo_session::apps::Apps;
use tilo_session::{AppActions, Launches, Options, Session};

/// The app the child plays, the workspace it was launched in, and where it finds the test it
/// answers and the sockets it connects: what the stand-in launcher hands the launch.
const APP: &str = "TILO_PLAYED_APP";
const WORKSPACE: &str = "TILO_PLAYED_APP_WORKSPACE";
const CONTROL: &str = "TILO_PLAYED_APP_CONTROL";
const WIRE: &str = "TILO_PLAYED_APP_WIRE";
const IDENTITY: &str = "TILO_PLAYED_APP_IDENTITY";

/// Where the stand-in launcher reads the workspace a host launch plays in: the machine's own app
/// is started for a place, and the launcher's arguments name no workspace for it.
const HOST_WORKSPACE: &str = "played-host.workspace";

/// The launcher a session starts its apps through, so that each launch of an app is this test
/// binary playing it, and the connections that come back from it.
pub struct Played {
    /// The stand-in launcher, kept for as long as a session may start an app through it.
    launcher: tilo_test_env::StandIn,
    /// Where the children announce themselves, and take their orders.
    control: UnixListener,
    /// The launches this session records: where a start asks the session's own path.
    launches: std::sync::Arc<Launches>,
    /// The children playing an app, each for the app and the workspace it plays.
    children: Mutex<Vec<Child>>,
    /// The runs of tilolang apps this test plays, as the session handed them over, and the
    /// starts it waits on to hand one.
    hosted: std::sync::Arc<Mutex<Hosting>>,
    /// The test's own directory: where a host launch's workspace stands for the launcher.
    root: PathBuf,
    /// The windows the children were handed on their links, not taken yet.
    windows: Mutex<Vec<HandedWindow>>,
}

/// A window a child was handed on its link, as a window process is: the window's end of its patch
/// connection to the instance the device runs, and of the connection the device signs the
/// person's presses at it on.
struct HandedWindow {
    app: String,
    workspace: String,
    patch: OwnedFd,
    presses: Option<OwnedFd>,
}

/// The tilolang runs the session hands this test, which plays them as their host.
#[derive(Default)]
struct Hosting {
    /// The app and workspace of each start the test waits on, one per start.
    wanted: Vec<(String, String)>,
    /// The runs handed over for them, not yet joined.
    handed: Vec<HostedRun>,
}

/// One tilolang run the session handed this test: its collaboration connection, attested as
/// the call that started it, and its identity connection.
struct HostedRun {
    app: String,
    workspace: String,
    collaboration: OwnedFd,
    identity: OwnedFd,
}

/// One playing app: the end of its control connection, and the process it runs as.
struct Child {
    app: String,
    workspace: String,
    control: UnixStream,
    pid: u32,
}

impl Played {
    /// A test's playing apps, with `wire` the app socket its session serves.
    ///
    /// # Panics
    /// The control socket cannot be bound, which only a directory this account cannot write causes.
    #[track_caller]
    pub fn new(root: &Path, launches: std::sync::Arc<Launches>, wire: &Path) -> Self {
        let control_path = root.join("played-app.sock");
        let control = UnixListener::bind(&control_path).expect("the control socket");
        control
            .set_nonblocking(true)
            .expect("the control socket is looked at, not waited on");
        let identity = launcher::services::identity_socket();
        let exe = std::env::current_exe().expect("this test's program");
        // The launcher the session starts an app through: its arguments name the app and the
        // workspace for a package, and the app alone for a host launch, whose workspace stands in
        // the file this test writes before it asks for one. The child plays exactly the launch the
        // session recorded for it.
        let stand_in = tilo_test_env::stand_in(
            root.join("tilo-launcher"),
            &format!(
                "app=''; workspace=''\n\
                 if [ \"$1\" = machine-app ]; then\n\
                 \x20 while [ \"$#\" -gt 0 ]; do\n\
                 \x20   case \"$1\" in --desktop-id) app=\"$2\" ;; esac\n\
                 \x20   shift\n\
                 \x20 done\n\
                 \x20 workspace=\"$(cat '{host}' 2>/dev/null)\"\n\
                 else\n\
                 \x20 while [ \"$#\" -gt 1 ]; do\n\
                 \x20   case \"$1\" in\n\
                 \x20     --app-id) app=\"$2\" ;;\n\
                 \x20     --workspace-id) workspace=\"$2\" ;;\n\
                 \x20   esac\n\
                 \x20   shift\n\
                 \x20 done\n\
                 fi\n\
                 TILO_PLAYED_APP=\"$app\" TILO_PLAYED_APP_WORKSPACE=\"$workspace\" \
                 TILO_PLAYED_APP_CONTROL='{control}' TILO_PLAYED_APP_WIRE='{wire}' \
                 TILO_PLAYED_APP_IDENTITY='{identity}' \
                 exec '{exe}' --exact 'common::played_app::the_child' --nocapture\n",
                host = root.join(HOST_WORKSPACE).display(),
                control = control_path.display(),
                wire = wire.display(),
                identity = identity.display(),
                exe = exe.display(),
            ),
        )
        .expect("the stand-in launcher");
        Self {
            launcher: stand_in,
            control,
            launches,
            children: Mutex::new(Vec::new()),
            hosted: std::sync::Arc::default(),
            root: root.to_path_buf(),
            windows: Mutex::new(Vec::new()),
        }
    }

    /// The launcher `Options.apps` and `Options.launch` name, for a test that builds its own apps.
    #[must_use]
    pub fn launcher(&self) -> &Path {
        self.launcher.path()
    }

    /// `options` with the session starting its apps through this, and recording their launches
    /// where this asks for them.
    #[must_use]
    pub fn starting(&self, options: Options) -> Options {
        let hosted = std::sync::Arc::clone(&self.hosted);
        let apps = Rc::new(
            Apps::with_launcher(
                tilo_app_launch::SessionEnvironment::from_process(),
                None,
                Some(self.launcher.path().to_owned()),
            )
            .hosting_runs_in(std::sync::Arc::new(move |device, handed, fds| {
                // A window's run is the device's to run, whose presses only it signs: the test
                // plays runs that show nothing, and is a window's process instead
                // ([`Self::open_window`]).
                if fds.patch.is_some() {
                    return device.hand_over(handed, fds);
                }
                let mut hosting = hosted.lock().expect("the hosted runs");
                let Some(at) = hosting.wanted.iter().position(|(app, workspace)| {
                    *app == handed.app && *workspace == handed.workspace
                }) else {
                    drop(hosting);
                    return device.hand_over(handed, fds);
                };
                hosting.wanted.remove(at);
                hosting.handed.push(HostedRun {
                    app: handed.app,
                    workspace: handed.workspace,
                    collaboration: fds.collaboration,
                    identity: fds.identity,
                });
                Ok(true)
            })),
        );
        Options {
            apps: Some(Rc::clone(&apps) as Rc<dyn AppActions>),
            launch: Some(apps),
            launches: std::sync::Arc::clone(&self.launches),
            ..options
        }
    }

    /// Start `app` in `workspace`, with no window, through the session's own launch path: the
    /// daemon decides it, and records the ticket the child's connections are admitted by. Runs the
    /// session's frames until the child has connected, and does nothing once it has. A tilolang
    /// app's start runs the session's frames until it handed the run here, which one window
    /// joins: each window of it is a start of its own.
    ///
    /// # Panics
    /// The session refused the launch, or the child never connected.
    #[track_caller]
    pub fn start(&self, session: &mut Session, app: &str, workspace: &str) {
        if self.playing(app, workspace) {
            return;
        }
        // A tilolang app's start hands its run here; any other's starts a child.
        self.hosted
            .lock()
            .expect("the hosted runs")
            .wanted
            .push((app.to_owned(), workspace.to_owned()));
        let mut started = self
            .launches
            .windowless(app, workspace, None, None)
            .unwrap_or_else(|why| panic!("the session starts {app} in {workspace}: {why}"))
            .unwrap_or_else(|| panic!("{app} is no package this session starts without a window"));
        let mut answered = false;
        super::wait_for(
            session,
            format!("the launch of {app} in {workspace} to connect"),
            |_| {
                if !answered {
                    match started.try_recv() {
                        Ok(Err(why)) => {
                            panic!("the session did not start {app} in {workspace}: {why}")
                        }
                        Ok(Ok(())) => answered = true,
                        Err(tokio::sync::oneshot::error::TryRecvError::Empty) => {}
                        Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {
                            panic!("the launch of {app} in {workspace} went unanswered")
                        }
                    }
                }
                self.accepted(app, workspace)
                    .or_else(|| self.handed(app, workspace).then_some(()))
            },
        );
        // A start that started a child hands no run: the test waits on none.
        let mut hosting = self.hosted.lock().expect("the hosted runs");
        if let Some(at) = hosting
            .wanted
            .iter()
            .position(|(wanted, inside)| wanted == app && inside == workspace)
        {
            hosting.wanted.remove(at);
        }
    }

    /// Start the machine's own app `app` in `workspace`, as a program the session runs itself: it
    /// is no package, so it starts unconfined and the session records it as a program of its own,
    /// with a window it never shows. The daemon decides the launch, and the child plays it as it
    /// plays a package's. Runs the session's frames until the child has connected.
    ///
    /// # Panics
    /// The session refused the launch, the desktop entry does not read, or the child never
    /// connected.
    #[track_caller]
    pub fn start_host(&self, session: &mut Session, app: &str, workspace: &str) {
        if self.playing(app, workspace) {
            return;
        }
        std::fs::write(self.root.join(HOST_WORKSPACE), workspace)
            .expect("the host launch's workspace");
        declare(app);
        // The session starts the launch on its own loop, which answers the ask once it has: the
        // ask waits here, off the thread that steps the session.
        let launches = std::sync::Arc::clone(&self.launches);
        let (asks, answered) = std::sync::mpsc::channel();
        let (named, place) = (app.to_owned(), workspace.to_owned());
        std::thread::spawn(move || {
            let _ = asks.send(launches.ask(
                tilo_app_launch::Launch::Host {
                    desktop_id: named,
                    open: None,
                },
                &place,
                tilo_app_host::services::LaunchPlace::Focus,
                None,
            ));
        });
        super::wait_for(
            session,
            format!("the launch of {app} in {workspace} to connect"),
            |_| {
                if let Ok(Err(why)) = answered.try_recv() {
                    panic!("the session did not start {app} in {workspace}: {why}");
                }
                self.accepted(app, workspace)
            },
        );
    }

    /// Open a window of `app` in `workspace` as the person does, through the session's own launch
    /// path: the daemon decides it, the device runs its instance, and the window process the
    /// session hands the window to is a child of this test, which hands the window's ends back
    /// here. What the test then does at the window is what a window process does: each press is
    /// signed by the device before it reaches the instance. Runs the session's frames until the
    /// window is handed here and the launch answered.
    ///
    /// # Panics
    /// The session refused the launch, or no child was handed the window.
    #[track_caller]
    pub fn open_window(&self, session: &mut Session, app: &str, workspace: &str) -> Window {
        // The launch is answered by the session's loop, which the test turns on this thread.
        let asked = {
            let launches = std::sync::Arc::clone(&self.launches);
            let (app, workspace) = (app.to_owned(), workspace.to_owned());
            std::thread::spawn(move || {
                launches.ask(
                    tilo_app_launch::Launch::Package { app, open: None },
                    &workspace,
                    tilo_app_host::services::LaunchPlace::Focus,
                    None,
                )
            })
        };
        let handed = super::wait_for(
            session,
            format!("the window of {app} in {workspace} to reach its window process"),
            |_| {
                self.accepted(app, workspace);
                self.take_window(app, workspace)
            },
        );
        super::wait_for(
            session,
            format!("the launch of {app}'s window in {workspace} to be answered"),
            |_| asked.is_finished().then_some(()),
        );
        asked
            .join()
            .expect("the asking thread")
            .unwrap_or_else(|why| panic!("the session opens {app} in {workspace}: {why}"));
        Window::over(handed)
    }

    /// The window of `app` in `workspace` a child was handed, taken.
    fn take_window(&self, app: &str, workspace: &str) -> Option<HandedWindow> {
        let mut windows = self.windows.lock().expect("the handed windows");
        let at = windows
            .iter()
            .position(|window| window.app == app && window.workspace == workspace)?;
        Some(windows.remove(at))
    }

    /// The connections of a run of `app` in `workspace` the session handed this test, taken:
    /// each is joined once.
    fn take_handed(&self, app: &str, workspace: uuid::Uuid) -> Option<(UnixStream, UnixStream)> {
        let mut hosting = self.hosted.lock().expect("the hosted runs");
        let at = hosting.handed.iter().position(|handed| {
            handed.app == app
                && uuid::Uuid::parse_str(&handed.workspace).is_ok_and(|id| id == workspace)
        })?;
        let handed = hosting.handed.remove(at);
        Some((
            UnixStream::from(handed.collaboration),
            UnixStream::from(handed.identity),
        ))
    }

    /// Whether the session handed this test a run of `app` in `workspace` not joined yet.
    fn handed(&self, app: &str, workspace: &str) -> bool {
        self.hosted
            .lock()
            .expect("the hosted runs")
            .handed
            .iter()
            .any(|handed| handed.app == app && handed.workspace == workspace)
    }

    /// The window of `app` in `workspace`, whose records are of `kind`, joined as the launcher
    /// hands an app its collaboration connection and its identity: the connection the session
    /// admits as the launch the daemon recorded. Waits out the workspace's founding membership,
    /// which reaches the identity service a few turns after the shell shows the workspace, as a
    /// window started that early would.
    ///
    /// # Panics
    /// The app was not started there, or the window's route is never joined.
    #[track_caller]
    pub fn join(
        &self,
        app: &str,
        kind: &str,
        workspace: uuid::Uuid,
    ) -> collaboration::CollaborationManager {
        // A run the session handed over joins once, as the device's host joins it: its
        // connections are the ones the session made for that start.
        if let Some((wire, identity)) = self.take_handed(app, workspace) {
            return joined(app, kind, workspace, wire, identity)
                .unwrap_or_else(|why| panic!("{why}"));
        }
        let deadline = std::time::Instant::now()
            .checked_add(tilo_test_env::hang_bound())
            .expect("a test deadline");
        loop {
            match self.connect(app, kind, workspace) {
                Ok(manager) => return manager,
                Err(why) if waiting(&why) && std::time::Instant::now() < deadline => {
                    std::thread::park_timeout(std::time::Duration::from_millis(100));
                }
                Err(why) => panic!("{why}"),
            }
        }
    }

    /// One connection of `app`'s child, joined: each attempt is the app's own, as a window the
    /// launcher starts for it would be.
    fn connect(
        &self,
        app: &str,
        kind: &str,
        workspace: uuid::Uuid,
    ) -> Result<collaboration::CollaborationManager, String> {
        let (wire, identity) = self.open(app, workspace)?;
        joined(app, kind, workspace, wire, identity)
    }

    /// A connection of `app`'s child to the app wire and to its identity, as the launcher hands a
    /// window both: the app's own, naming the launch the session admitted it by. A test that speaks
    /// the app's wire itself takes the first and lets the second go.
    ///
    /// # Errors
    /// The app is not playing in `workspace`, or the child refused the connection.
    pub fn open(
        &self,
        app: &str,
        workspace: uuid::Uuid,
    ) -> Result<(UnixStream, UnixStream), String> {
        if let Some(handed) = self.take_handed(app, workspace) {
            return Ok(handed);
        }
        let mut children = self.children.lock().expect("the playing apps");
        let child = children
            .iter_mut()
            .find(|child| {
                child.app == app
                    && uuid::Uuid::parse_str(&child.workspace).is_ok_and(|held| held == workspace)
            })
            .ok_or_else(|| format!("{app} is not playing in {workspace}"))?;
        runtime_portal::message::send(child.control.as_fd(), &[b"connect"], &[])
            .map_err(|error| format!("the app takes its orders: {error}"))?;
        let mut buffer = [0u8; 1024];
        let (read, fds) = runtime_portal::message::receive(child.control.as_fd(), &mut buffer)
            .map_err(|error| format!("the app answers: {error}"))?
            .ok_or_else(|| "the app's child ended before it answered".to_owned())?;
        let [wire, identity] = fds.as_slice() else {
            return Err(format!(
                "the app's connection: {}",
                String::from_utf8_lossy(&buffer[..read])
            ));
        };
        let wire = UnixStream::from(wire.try_clone().map_err(|error| error.to_string())?);
        let identity = UnixStream::from(identity.try_clone().map_err(|error| error.to_string())?);
        Ok((wire, identity))
    }

    /// The connection of `app`'s child to the app wire alone, naming the launch the session
    /// admitted it by: the connection a test that reads and invokes the session's services itself
    /// speaks on, without the identity a window joins its route with.
    ///
    /// # Errors
    /// The app is not playing in `workspace`, or the child refused the connection.
    pub fn wire(&self, app: &str, workspace: uuid::Uuid) -> Result<UnixStream, String> {
        if let Some((wire, _identity)) = self.take_handed(app, workspace) {
            return Ok(wire);
        }
        let mut children = self.children.lock().expect("the playing apps");
        let child = children
            .iter_mut()
            .find(|child| {
                child.app == app
                    && uuid::Uuid::parse_str(&child.workspace).is_ok_and(|held| held == workspace)
            })
            .ok_or_else(|| format!("{app} is not playing in {workspace}"))?;
        runtime_portal::message::send(child.control.as_fd(), &[b"wire"], &[])
            .map_err(|error| format!("the app takes its orders: {error}"))?;
        let mut buffer = [0u8; 1024];
        let (read, fds) = runtime_portal::message::receive(child.control.as_fd(), &mut buffer)
            .map_err(|error| format!("the app answers: {error}"))?
            .ok_or_else(|| "the app's child ended before it answered".to_owned())?;
        let [wire] = fds.as_slice() else {
            return Err(format!(
                "the app's connection: {}",
                String::from_utf8_lossy(&buffer[..read])
            ));
        };
        Ok(UnixStream::from(
            wire.try_clone().map_err(|error| error.to_string())?,
        ))
    }

    /// Whether a child plays `app` in `workspace`.
    fn playing(&self, app: &str, workspace: &str) -> bool {
        self.children
            .lock()
            .expect("the playing apps")
            .iter()
            .any(|child| child.app == app && child.workspace == workspace)
    }

    /// Take every child that connected since the last look, and answer `app` when one of them plays
    /// it in `workspace`.
    fn accepted(&self, app: &str, workspace: &str) -> Option<()> {
        loop {
            let (control, _) = match self.control.accept() {
                Ok(accepted) => accepted,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(error) => panic!("a played app's connection: {error}"),
            };
            control
                .set_read_timeout(Some(tilo_test_env::hang_bound()))
                .expect("the child answers at once");
            let mut buffer = [0u8; 1024];
            let Some((read, fds)) = runtime_portal::message::receive(control.as_fd(), &mut buffer)
                .ok()
                .flatten()
            else {
                continue;
            };
            let said = runtime_portal::message::decode(&buffer[..read]);
            // A window a child was handed on its link: its ends, on a connection of their own.
            if let [b"window", app, workspace] = said.as_slice() {
                let mut fds = fds.into_iter();
                if let Some(patch) = fds.next() {
                    self.windows
                        .lock()
                        .expect("the handed windows")
                        .push(HandedWindow {
                            app: String::from_utf8_lossy(app).into_owned(),
                            workspace: String::from_utf8_lossy(workspace).into_owned(),
                            patch,
                            presses: fds.next(),
                        });
                }
                continue;
            }
            let [launched, pid, played, held] = said.as_slice() else {
                continue;
            };
            if *launched != b"launched".as_slice() {
                continue;
            }
            let Ok(pid) = String::from_utf8_lossy(pid).parse::<u32>() else {
                continue;
            };
            let child = Child {
                app: String::from_utf8_lossy(played).into_owned(),
                workspace: String::from_utf8_lossy(held).into_owned(),
                control,
                pid,
            };
            let mut children = self.children.lock().expect("the playing apps");
            if !children
                .iter()
                .any(|known| known.app == child.app && known.workspace == child.workspace)
            {
                children.push(child);
            }
        }
        self.playing(app, workspace).then_some(())
    }
}

/// The window of `app` in `workspace`, whose records are of `kind`, joined on its connection to
/// the app wire `wire` and its identity `identity`.
fn joined(
    app: &str,
    kind: &str,
    workspace: uuid::Uuid,
    wire: UnixStream,
    identity: UnixStream,
) -> Result<collaboration::CollaborationManager, String> {
    collaboration::CollaborationManager::join_instance(
        &collab_types::document::ResourceType::new(kind.to_owned()),
        OwnedFd::from(wire),
        &OwnedFd::from(identity),
        collaboration::RouteSpec::app(app.to_owned(), workspace),
    )
    .map_err(|error| format!("the app joins: {error:?}"))?
    .finish_join()
    .map_err(|error| format!("the app's route is joined: {error:?}"))
}

impl Drop for Played {
    fn drop(&mut self) {
        // The end of its control connection ends each child, as the end of a launch's hold does;
        // the process it plays is pinned, so a child that ended already is no later process.
        let children = std::mem::take(&mut *self.children.get_mut().expect("the playing apps"));
        for child in children {
            if let Some(pinned) = tilo_app_launch::kept::pidfd(child.pid) {
                let _ = rustix::process::pidfd_send_signal(&pinned, rustix::process::Signal::TERM);
            }
            drop(child.control);
        }
    }
}

/// Write the desktop entry naming `app` among the person's applications, where the session finds
/// the machine's own apps: the entry's program is the stand-in launcher's to run, as the session
/// starts every app through it.
///
/// # Panics
/// The person has no data directory, or the entry cannot be written.
#[track_caller]
fn declare(app: &str) {
    let applications = tilo_paths::xdg::data_home()
        .expect("the person's data directory")
        .join("applications");
    std::fs::create_dir_all(&applications).expect("the person's applications");
    std::fs::write(
        applications.join(format!("{app}.desktop")),
        format!("[Desktop Entry]\nType=Application\nName={app}\nExec=/bin/true %f\n"),
    )
    .expect("the app's desktop entry");
    desktop_entry::cache::invalidate();
}

/// Whether `why` is the identity service or the workspace's store not yet holding what the window's
/// join asks for: a window started that early joins again.
fn waiting(why: &str) -> bool {
    [
        "not a member",
        "not available on this device",
        "no identity to sign in with",
    ]
    .iter()
    .any(|said| why.contains(said))
}

/// The app a launch started, played by this test binary: the mode the stand-in launcher runs,
/// which waits for the session's release, connects the app's wire and its identity as the launch
/// names them, and hands both back to the test that started it. It is a test so that this binary
/// can run it; without the launcher's environment it does nothing.
#[test]
fn the_child() {
    let Ok(config) = Config::of_the_launch() else {
        return;
    };
    // The session holds every launch it records before the app may connect: the app goes on only
    // once it is released. A host launch the session starts on the shell's own pass is recorded as
    // it starts and installed no release, and there the child goes on at once.
    if std::env::var_os(runtime_portal::launch_hold::LAUNCH_REGISTRATION_STDIN_ENV).is_some()
        && runtime_portal::launch_hold::wait_on_stdin().is_err()
    {
        return;
    }
    let pid = std::process::id().to_string();
    let announced = runtime_portal::message::send(
        config.control.as_fd(),
        &[
            b"launched",
            pid.as_bytes(),
            config.app.as_bytes(),
            config.workspace.as_bytes(),
        ],
        &[],
    );
    if announced.is_err() {
        return;
    }
    // A window process's link, when the session handed one with the release: the windows it is
    // handed there go to the test, which is the window from then on.
    if let Some(link) = runtime_portal::launch_hold::take_window_link() {
        let control = PathBuf::from(std::env::var_os(CONTROL).unwrap_or_default());
        std::thread::spawn(move || hand_windows(&link, &control));
    }
    let mut buffer = [0u8; 1024];
    // The test says when to join: a connection closes only when the test that played the app is
    // gone, so nothing polls and nothing waits for a time.
    while let Ok(Some((read, _))) =
        runtime_portal::message::receive(config.control.as_fd(), &mut buffer)
    {
        let asked = runtime_portal::message::decode(&buffer[..read]);
        // A test that speaks the app's wire itself, and signs nothing as the app, takes the wire
        // alone: the identity connection is made only for a window that joins its route on it.
        if asked == [b"wire".as_slice()] {
            match config.connect_wire() {
                Ok(wire) => {
                    let sent = runtime_portal::message::send(
                        config.control.as_fd(),
                        &[b"wired"],
                        &[wire.as_fd()],
                    );
                    if sent.is_err() {
                        return;
                    }
                    drop(wire);
                }
                Err(error) => {
                    let _ = runtime_portal::message::send(
                        config.control.as_fd(),
                        &[b"refused", error.to_string().as_bytes()],
                        &[],
                    );
                }
            }
            continue;
        }
        if asked != [b"connect".as_slice()] {
            continue;
        }
        match config.connect() {
            Ok((wire, identity)) => {
                let sent = runtime_portal::message::send(
                    config.control.as_fd(),
                    &[b"connected"],
                    &[wire.as_fd(), identity.as_fd()],
                );
                if sent.is_err() {
                    return;
                }
                // The test holds these from here: this process keeps playing the app, so the
                // launch it belongs to runs, and has no connection of its own.
                drop((wire, identity));
            }
            Err(error) => {
                let _ = runtime_portal::message::send(
                    config.control.as_fd(),
                    &[b"refused", error.to_string().as_bytes()],
                    &[],
                );
            }
        }
    }
}

/// Hand each window the session hands this window process on `link` to the test at `control`:
/// the window's patch connection and its presses connection, which the session sends before it
/// asks for the window, named by the app and workspace the window is of. The link is kept open
/// for as long as the session keeps it, as a window process keeps it.
fn hand_windows(link: &OwnedFd, control: &Path) {
    use runtime_portal::process_link::{Packet as _, ToProcess};
    let mut patches = std::collections::BTreeMap::new();
    let mut bound: Option<(String, String)> = None;
    while let Ok(Some(message)) = ToProcess::receive(link) {
        let instance = match message {
            ToProcess::Patch {
                instance,
                patch,
                presses,
            } => {
                patches.insert(instance, (patch, presses));
                continue;
            }
            ToProcess::Bind { binding, .. } => {
                bound = Some((binding.app.clone(), binding.workspace.clone()));
                binding.window.instance
            }
            ToProcess::Window { request, .. } => request.instance,
            _ => continue,
        };
        let (Some((app, workspace)), Some((patch, presses))) =
            (bound.as_ref(), patches.remove(&instance))
        else {
            continue;
        };
        let Ok(test) = UnixStream::connect(control) else {
            return;
        };
        let mut fds = vec![patch.as_fd()];
        fds.extend(presses.as_ref().map(std::os::fd::AsFd::as_fd));
        if runtime_portal::message::send(
            test.as_fd(),
            &[b"window", app.as_bytes(), workspace.as_bytes()],
            &fds,
        )
        .is_err()
        {
            return;
        }
    }
}

/// A window of an app the test is, as a window process is: what it sends its instance over the
/// patch connection, each press signed by the device first, and what the instance sends it,
/// taken as it comes so the instance never waits on the window.
pub struct Window {
    transport: std::sync::Arc<Mutex<tilo_render_protocol::patch::unix::ChannelTransport>>,
    presses: OwnedFd,
    taking: Option<std::thread::JoinHandle<()>>,
}

impl Window {
    /// The window over the ends a child was handed.
    fn over(handed: HandedWindow) -> Self {
        let presses = handed
            .presses
            .unwrap_or_else(|| panic!("the window of {} has no presses connection", handed.app));
        let channel = tilo_render_protocol::channel::Channel::from_socket(handed.patch)
            .expect("the window's patch connection");
        let watched = channel
            .as_fd()
            .try_clone_to_owned()
            .expect("the patch connection, to wait on");
        let transport = tilo_render_protocol::patch::unix::ChannelTransport::new(channel)
            .expect("the window's transport");
        let transport = std::sync::Arc::new(Mutex::new(transport));
        let taking = Self::taker(std::sync::Arc::clone(&transport), watched);
        Self {
            transport,
            presses,
            taking: Some(taking),
        }
    }

    /// What takes what the instance sends over `transport`, on a thread of its own, until the
    /// connection ends.
    fn taker(
        transport: std::sync::Arc<Mutex<tilo_render_protocol::patch::unix::ChannelTransport>>,
        watched: OwnedFd,
    ) -> std::thread::JoinHandle<()> {
        use tilo_render_protocol::patch::Transport as _;
        std::thread::spawn(move || {
            loop {
                let mut ready = libc::pollfd {
                    fd: std::os::fd::AsRawFd::as_raw_fd(&watched),
                    events: libc::POLLIN,
                    revents: 0,
                };
                // SAFETY: one pollfd, for a descriptor this thread owns.
                if unsafe { libc::poll(&raw mut ready, 1, -1) } < 0 {
                    return;
                }
                loop {
                    let received = transport.lock().expect("the window's transport").recv();
                    match received {
                        Ok(Some(_)) => {}
                        Ok(None) => break,
                        Err(_) => return,
                    }
                }
            }
        })
    }

    /// Press `message` at the window as the person: the device signs a call for the press on the
    /// window's presses connection, and the instance carries the press out serving it, as a
    /// window process sends a press ([`tilo_app_window::window::press_of`]).
    ///
    /// # Panics
    /// `message` is no press, or the device signed none for it.
    pub fn press(&self, message: tilo_render_protocol::patch::ToApp) {
        use runtime_portal::device_processes::{Press, PressSigned};
        use runtime_portal::packet::Packet as _;
        use tilo_render_protocol::patch::{ToApp, Transport as _};
        let act = tilo_app_window::window::press_of(&message)
            .unwrap_or_else(|| panic!("{message:?} is no press"));
        Press {
            act: serde_json::Value::Object(act).to_string(),
        }
        .send(&self.presses)
        .expect("the window asks the device to sign its press");
        let (call, invoker) = match PressSigned::receive(&self.presses) {
            Ok(Some(PressSigned::Signed { call, invoker })) => (call, invoker),
            other => panic!("the device signs the person's press: {other:?}"),
        };
        let batch = tilo_render_protocol::patch::encode_batch(&[
            ToApp::Serving {
                call,
                invoker: Some(invoker),
            },
            message,
            ToApp::Serving {
                call: Vec::new(),
                invoker: None,
            },
        ])
        .expect("the press encodes");
        self.transport
            .lock()
            .expect("the window's transport")
            .send(batch)
            .expect("the instance takes the press");
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = self
            .transport
            .lock()
            .expect("the window's transport")
            .channel()
            .shut_down();
        if let Some(taking) = self.taking.take() {
            let _ = taking.join();
        }
    }
}

/// What the launcher handed the child.
struct Config {
    app: String,
    workspace: String,
    control: UnixStream,
    wire: PathBuf,
    identity: PathBuf,
}

impl Config {
    /// The launch's own words, when this run is such a launch.
    fn of_the_launch() -> Result<Self, std::env::VarError> {
        Ok(Self {
            app: std::env::var(APP)?,
            workspace: std::env::var(WORKSPACE)?,
            control: UnixStream::connect(std::env::var(CONTROL)?)
                .map_err(|_| std::env::VarError::NotPresent)?,
            wire: PathBuf::from(std::env::var(WIRE)?),
            identity: PathBuf::from(std::env::var(IDENTITY)?),
        })
    }

    /// One connection of the app, as the launcher hands it to a window: the app's wire, with its
    /// handoff naming the launch, and its identity, with the handshake naming the same.
    fn connect(&self) -> std::io::Result<(UnixStream, UnixStream)> {
        let wire = self.connect_wire()?;
        let mut identity = UnixStream::connect(&self.identity)?;
        launcher::services::write_identity_handshake(&mut identity, &self.app, &self.workspace)?;
        identity.flush()?;
        Ok((wire, identity))
    }

    /// The app's wire alone, its handoff naming the launch: a test that reads and invokes the
    /// session's services itself, and signs nothing as the app.
    fn connect_wire(&self) -> std::io::Result<UnixStream> {
        let mut wire = UnixStream::connect(&self.wire)?;
        launcher::services::write_collab_handoff(&mut wire, &self.app, &self.workspace)?;
        wire.flush()?;
        Ok(wire)
    }
}
