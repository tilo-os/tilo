//! The window of a tilolang app whose instance a tilolang host runs: presentation alone.
//!
//! The session started this process as the app's window (`TILO_TILOLANG_HOSTED`): the launcher
//! gave it no collaboration connection, so it holds and commits none of the app's data. The
//! app's instance runs in the tilolang host of its workspace and author, on the app's own
//! connection, and sends this window component patches over a patch connection the session
//! hands it over its window link (`ui::window_link::take_patch`). The window shows them through
//! the app window's half (`tilo_app_window::AppWindow`) and sends back what the person did. Its own
//! launch identity stays for its surface and accessibility.
//!
//! Without a session (`tilolang dev`, a capture), there is no host to run the instance: the
//! window runs one in its own process ([`start`]), over the app's document on this device alone,
//! and turns it on its own frames. The instance runs the same either way. On Windows its patch
//! connection is a pipe, carried down to it by the daemon that started it.

use std::cell::RefCell;
#[cfg(unix)]
use std::os::fd::{AsRawFd as _, OwnedFd};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use crate::TilolangProcess;
use crate::hosted::{Hosted, Spec};
use crate::phrases::Phrases;
use media::playback::OutputState;
use media::playback_bridge::{CollectionOutput, PlaybackBridge};
use media::playback_cast::transport::ProjectorTransport;
use media::playback_sink::SystemSinkFactory;
use tilo_app_window::AppWindow;
use tilo_app_window::window::PageRecovery;
use tilo_process_services::time::{self, Instant};
use tilolang_tilo::bundle::Bundle;
use ui::widget::DrawChild;
use ui::widget::{AppModel, ModelPath, Widget};

/// Whether this process is the window of an instance a tilolang host runs: a spare window
/// process the session bound to an app ([`super::bound`]), or on a Mac, where there is no spare,
/// a launch of the app's window ([`runtime_portal::process_link::HOSTED_ENV`]).
#[must_use]
pub fn is_hosted() -> bool {
    #[cfg(target_os = "macos")]
    if std::env::var(runtime_portal::process_link::HOSTED_ENV).is_ok_and(|value| value == "1") {
        return true;
    }
    super::bound().is_some()
}

pub use crate::{PatchConnection, patch_connection};

/// The instance of the window being built: the one the shell asked the running process for, or
/// the process's first window's.
#[must_use]
pub fn window_instance() -> Option<u64> {
    let requested = ui::window_link::requested_instance();
    // A Mac launches each window of the app on its own, naming its instance.
    #[cfg(target_os = "macos")]
    let requested = requested.or_else(|| {
        let value = std::env::var("TILO_CONTINUITY_INSTANCE").ok()?;
        value
            .parse()
            .inspect_err(|error| {
                tracing::error!(value, %error, "the window's instance is not a number");
            })
            .ok()
    });
    requested
}

/// The call the device signs on `presses` for `press`, as JSON, and the member it names: `None`,
/// said, where it signed none, which leaves the press's writes the app's own.
fn signed_press(
    presses: &runtime_portal::process_link::Descriptor,
    press: &serde_json::Map<String, serde_json::Value>,
) -> Option<(Vec<u8>, String)> {
    use runtime_portal::device_processes::{Press, PressSigned};
    use runtime_portal::packet::Packet as _;
    let asked = Press {
        act: serde_json::Value::Object(press.clone()).to_string(),
    };
    let answered = asked
        .send(presses)
        .and_then(|()| PressSigned::receive(presses));
    match answered {
        Ok(Some(PressSigned::Signed { call, invoker })) => Some((call, invoker)),
        Ok(Some(PressSigned::Refused(why))) => {
            tracing::warn!(%why, "the device signed no call for a press");
            None
        }
        Ok(None) => {
            tracing::warn!("the device let go of the window's presses");
            None
        }
        Err(error) => {
            tracing::warn!(%error, "the device was not asked to sign a press");
            None
        }
    }
}

/// Wakes the window whenever its patch connection has something, and only then: a thread waits
/// on the connection, wakes the window once, and waits again only after the window took what
/// arrived. Idle, nothing runs.
///
/// It wakes the component that runs the window now. The window is made by the component shown
/// before the document ([`ui::framework::Opened`]) and taken over by the one the document opens,
/// which closes the first: a wake captured once would go to a closed component, and the window
/// would show what its instance sent only when something else woke it. Every pass of the
/// window points the watch at the component running it ([`Watch::follow`]).
struct Watch {
    /// Also checked synchronously when the shell replaces a page's connection.
    /// The watcher can still be waiting for us to take its previous wake.
    #[cfg(target_os = "linux")]
    channel: Arc<OwnedFd>,
    /// Marked by the thread when it woke the window; the window resumes it after reading.
    woke: Arc<Woken>,
    /// Set when the instance's end of the connection hung up: what the window waits for will
    /// never come, so it stops waiting for a view that never arrives.
    gone: Arc<std::sync::atomic::AtomicBool>,
    resume: std::sync::mpsc::Sender<()>,
    /// What the thread wakes: the component running the window.
    wake: Arc<Mutex<tilo_process_services::wake::WakeHandle>>,
    /// Closed when the window goes: the thread stops waiting on the connection, and lets go of
    /// the descriptor it holds, so the instance sees its window close and ends.
    #[cfg(unix)]
    stop: Option<std::io::PipeWriter>,
    /// Set when the window goes: the thread stops waiting on the connection, and lets go of the
    /// pipe it holds, so the instance sees its window close and ends.
    #[cfg(windows)]
    stop: std::sync::Arc<std::os::windows::io::OwnedHandle>,
    /// Set while what the window sent waits for room in the connection: the thread then wakes
    /// the window once the instance read enough to make it, so it goes though the instance sends
    /// nothing back and the person does nothing more.
    #[cfg(unix)]
    room: Arc<std::sync::atomic::AtomicBool>,
    /// Written when the window starts waiting for room: the thread, waiting on the connection,
    /// waits for room in it from then on.
    #[cfg(unix)]
    rearm: std::io::PipeWriter,
    /// The thread, joined as the window goes: once it is, the window holds nothing of the
    /// connection, and the instance's next turn finds it closed.
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Watch {
    #[cfg(unix)]
    fn start(
        fd: OwnedFd,
        wake: Arc<Mutex<tilo_process_services::wake::WakeHandle>>,
    ) -> Option<Self> {
        let signalled = Arc::new(Woken::default());
        let (resume, resumed) = std::sync::mpsc::channel::<()>();
        let flag = Arc::clone(&signalled);
        let gone = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let hung_up = Arc::clone(&gone);
        let waking = Arc::clone(&wake);
        let (stopped, stop) = std::io::pipe().ok()?;
        let (mut rearmed, rearm) = std::io::pipe().ok()?;
        let room = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let wants_room = Arc::clone(&room);
        #[cfg(target_os = "linux")]
        let channel = Arc::new(fd);
        #[cfg(target_os = "linux")]
        let fd = Arc::clone(&channel);
        let thread = std::thread::Builder::new()
            .name("tilolang-patches".into())
            .spawn(move || {
                loop {
                    let room = wants_room.load(std::sync::atomic::Ordering::Acquire);
                    let mut poll = [
                        libc::pollfd {
                            fd: stopped.as_raw_fd(),
                            events: libc::POLLIN,
                            revents: 0,
                        },
                        libc::pollfd {
                            fd: fd.as_raw_fd(),
                            events: if room {
                                libc::POLLIN | libc::POLLOUT
                            } else {
                                libc::POLLIN
                            },
                            revents: 0,
                        },
                        libc::pollfd {
                            fd: rearmed.as_raw_fd(),
                            events: libc::POLLIN,
                            revents: 0,
                        },
                    ];
                    // SAFETY: three initialized pollfds naming descriptors this thread owns.
                    let ready = unsafe { libc::poll(poll.as_mut_ptr(), 3, -1) };
                    if ready < 0 {
                        if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
                        {
                            continue;
                        }
                        return;
                    }
                    // The window went: what the thread holds of the connection goes with it.
                    if poll[0].revents != 0 {
                        return;
                    }
                    // The window waits for room now: wait for it too, from the next poll on.
                    if poll[2].revents != 0 {
                        let mut drained = [0_u8; 64];
                        if std::io::Read::read(&mut rearmed, &mut drained).is_err() {
                            return;
                        }
                    }
                    if poll[1].revents == 0 {
                        continue;
                    }
                    flag.mark();
                    waking
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .wake();
                    // The host hung up: the window keeps its last frame.
                    if poll[1].revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0 {
                        hung_up.store(true, std::sync::atomic::Ordering::Release);
                        return;
                    }
                    if resumed.recv().is_err() {
                        return;
                    }
                }
            })
            .inspect_err(|error| {
                tracing::error!(
                    %error,
                    "no thread watches the window's patch connection: it shows what arrives \
                     only when something else wakes it"
                );
            })
            .ok()?;
        Some(Self {
            #[cfg(target_os = "linux")]
            channel,
            woke: signalled,
            gone,
            resume,
            wake,
            stop: Some(stop),
            room,
            rearm,
            thread: Some(thread),
        })
    }

    #[cfg(windows)]
    fn start(
        pipe: tilo_socket::Stream,
        wake: Arc<Mutex<tilo_process_services::wake::WakeHandle>>,
    ) -> Option<Self> {
        use std::os::windows::io::{AsHandle as _, FromRawHandle as _};
        let signalled = Arc::new(Woken::default());
        let (resume, resumed) = std::sync::mpsc::channel::<()>();
        let flag = Arc::clone(&signalled);
        let gone = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let hung_up = Arc::clone(&gone);
        let waking = Arc::clone(&wake);
        // SAFETY: no attributes and no name; manual reset, unset.
        let event = unsafe {
            windows_sys::Win32::System::Threading::CreateEventW(
                std::ptr::null(),
                1,
                0,
                std::ptr::null(),
            )
        };
        if event.is_null() {
            tracing::error!(
                error = %std::io::Error::last_os_error(),
                "no event stops the watch of the window's patch connection"
            );
            return None;
        }
        // SAFETY: an event CreateEventW just returned, owned from here.
        let stop = Arc::new(unsafe { std::os::windows::io::OwnedHandle::from_raw_handle(event) });
        let stopped = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name("tilolang-patches".into())
            .spawn(move || {
                loop {
                    if tilo_socket::link::wait(&[&pipe], &[stopped.as_handle()], None).is_err() {
                        return;
                    }
                    // The window went: what the thread holds of the connection goes with it.
                    if crate::wait::signalled(stopped.as_handle()) {
                        return;
                    }
                    flag.mark();
                    waking
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .wake();
                    // The host hung up: the window keeps its last frame.
                    if pipe.hung_up() {
                        hung_up.store(true, std::sync::atomic::Ordering::Release);
                        return;
                    }
                    if resumed.recv().is_err() {
                        return;
                    }
                }
            })
            .inspect_err(|error| {
                tracing::error!(
                    %error,
                    "no thread watches the window's patch connection: it shows what arrives \
                     only when something else wakes it"
                );
            })
            .ok()?;
        Some(Self {
            woke: signalled,
            gone,
            resume,
            wake,
            stop,
            thread: Some(thread),
        })
    }

    /// Whether the instance's end of the connection hung up: nothing more will arrive.
    #[cfg(target_os = "linux")]
    fn peer_closed(&self) -> bool {
        runtime_portal::process_link::hung_up(&self.channel)
    }

    // Only Linux retains the channel for a synchronous check during page recovery.
    #[cfg(not(target_os = "linux"))]
    const fn peer_closed(_: &Self) -> bool {
        false
    }

    #[cfg(target_os = "linux")]
    fn watch_page(&self, view: &mut AppWindow) {
        let channel = Arc::clone(&self.channel);
        view.watch_page_peer(move || runtime_portal::process_link::hung_up(&channel));
    }

    fn gone(&self) -> bool {
        self.gone.load(std::sync::atomic::Ordering::Acquire)
    }

    /// Wake the component running the window from now on: the one whose pass this is, when it
    /// is another than the one the watch wakes.
    fn follow(&self) {
        let running = tilo_process_services::wake::WakeHandle::new();
        // A pass outside any component's scope names none to wake.
        if !running.same_open_scope(&running) {
            return;
        }
        let mut wake = self
            .wake
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !wake.same_open_scope(&running) {
            *wake = running;
        }
    }

    /// Whether what the window sent waits for room in the connection: while it does, the thread
    /// wakes the window once there is room, as it does when something arrives.
    #[cfg(unix)]
    fn wait_for_room(&self, waits: bool) {
        let was = self.room.swap(waits, std::sync::atomic::Ordering::AcqRel);
        if waits && !was {
            // A full pipe already holds a wake the thread has not taken: it reads this anyway.
            let _ = std::io::Write::write(&mut &self.rearm, &[0]);
        }
    }

    /// A pipe never fills on Windows: what the window sends goes when it is sent.
    #[cfg(windows)]
    fn wait_for_room(&self, _waits: bool) {}

    /// The window took what arrived: wait for more.
    fn took(&self) {
        if self.woke.take() {
            let _ = self.resume.send(());
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        #[cfg(unix)]
        drop(self.stop.take());
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle as _;
            // SAFETY: the event this watch owns.
            unsafe { windows_sys::Win32::System::Threading::SetEvent(self.stop.as_raw_handle()) };
        }
        // A thread waiting for the window to take what arrived waits no more.
        let _ = self.resume.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// What says a host has work for its next turn: its instances' connections and the work they
/// do off the frame wake it through [`Self::waker`], and its runner waits on it.
#[derive(Default)]
pub struct Woken {
    woken: Mutex<bool>,
    signal: Condvar,
}

impl Woken {
    /// What wakes the host: marks it woken.
    pub fn waker(self: &Arc<Self>) -> tilolang_tilo::background::Waker {
        self.waker_and(|| {})
    }

    /// [`Self::waker`], and `then` after each wake: the window the host runs in, woken too.
    pub fn waker_and(
        self: &Arc<Self>,
        then: impl Fn() + Send + Sync + 'static,
    ) -> tilolang_tilo::background::Waker {
        let woken = Arc::clone(self);
        Arc::new(move || {
            woken.mark();
            then();
        })
    }

    fn mark(&self) {
        *self
            .woken
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = true;
        self.signal.notify_all();
    }

    /// Whether the host was woken since this was last asked.
    pub fn take(&self) -> bool {
        std::mem::take(
            &mut *self
                .woken
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }

    /// Wait until the host is woken, `timeout` at most; without one, until it is.
    pub fn wait(&self, timeout: Option<std::time::Duration>) {
        let woken = self
            .woken
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match timeout {
            Some(timeout) => drop(
                self.signal
                    .wait_timeout_while(woken, timeout, |woken| !*woken),
            ),
            None => drop(self.signal.wait_while(woken, |woken| !*woken)),
        }
    }
}

/// A tilolang host in this process running the one instance `spec` of `bundle` on `route`, its
/// resources in a store of this device's own kept under `storage` (in memory without), its words
/// read by `phrases`, woken by `wake`. Answers the host
/// and the window's end of the instance's patch connection: what a window shows it through
/// ([`HostedWindow::over`]). The host is the one a session runs, and turns as it does; its
/// instance takes over the later builds `tilolang dev` publishes for it ([`super::updates`]).
///
/// # Errors
/// The app's data cannot be kept, or the patch connection cannot be made.
pub fn start(
    spec: Spec,
    route: crate::connection::Route,
    bundle: Arc<Bundle>,
    phrases: &Rc<Phrases>,
    mut storage: Option<std::path::PathBuf>,
    wake: tilolang_tilo::background::Waker,
) -> Result<(TilolangProcess, PatchConnection), StartError> {
    let port = match storage.take() {
        Some(storage) => {
            tilolang_tilo::resources::LocalPort::at(storage.join(&spec.app).join("resources"))
                .map_err(StartError::Store)?
                .named(spec.app.clone())
        }
        None => tilolang_tilo::resources::LocalPort::in_memory().named(spec.app.clone()),
    };
    let store = tilolang_tilo::resources::ResourceStore::new(Rc::new(port));
    host_over(
        spec,
        (crate::connection::Connection::local(route), store),
        bundle,
        phrases,
        wake,
    )
}

/// [`start`] over the workspace's one store: the instance joins `route` on `collaboration`, the
/// connection the device's daemon made for this window and attests as it, signing what it writes
/// as the person `identity` holds, and every record it reads and writes is the workspace's, as
/// an instance a tilolang host runs reads and writes its own. Waits for the workspace to take the
/// join. `identity` must outlive the host.
///
/// # Errors
/// The connection was refused or ended before the workspace took the join, or the patch
/// connection cannot be made.
pub fn start_joined(
    spec: Spec,
    route: crate::connection::Route,
    bundle: Arc<Bundle>,
    phrases: &Rc<Phrases>,
    (collaboration, identity): (
        runtime_portal::process_link::Descriptor,
        &runtime_portal::process_link::Descriptor,
    ),
    wake: tilolang_tilo::background::Waker,
) -> Result<(TilolangProcess, PatchConnection), StartError> {
    let kind = collab_types::document::ResourceType::new(
        tilolang_tilo::meta::MetaExt::resource_type(&bundle.meta),
    );
    let connection =
        joined(&bundle, &kind, route, (collaboration, identity)).map_err(StartError::Join)?;
    let store = tilolang_tilo::resources::ResourceStore::new(Rc::new(connection.port(None)));
    host_over(spec, (connection, store), bundle, phrases, wake)
}

/// The connection a window of `bundle`'s app opens: its instance joins `route` as the record
/// kind `kind` on `collaboration`, the connection the device's daemon made for that window and
/// attests as it, signing what it writes as the person `identity` holds. Waits for the workspace
/// to take the join. `identity` must outlive what is opened on it.
///
/// # Errors
/// The app's surface cannot be read, or the connection was refused or ended before the workspace
/// took the join.
pub fn joined(
    bundle: &Bundle,
    kind: &collab_types::document::ResourceType,
    route: crate::connection::Route,
    (collaboration, identity): (
        runtime_portal::process_link::Descriptor,
        &runtime_portal::process_link::Descriptor,
    ),
) -> Result<crate::connection::Connection, String> {
    // Receivers decide each change against the app's surface: its package's own.
    let surface = bundle.surface().map_err(|error| error.to_string())?;
    collab_types::app_surface::register_package(&bundle.meta.app, &surface);
    // The session joined this connection and handed it over, outside any wake scope this
    // process waits on: the connection joins in a scope of its own, and every store answer it
    // delivers wakes the port that asked.
    crate::connection::Connection::join(|| {
        collaboration::CollaborationManager::join_instance(kind, collaboration, identity, route)
            .map_err(|error| format!("{error:?}"))?
            .finish_join()
            .map_err(|error| error.to_string())
    })
}

/// The port a device carrying the documents it kept before anyone signed in writes them into the
/// workspace through, as an app's own window would: the window of `bundle`'s app joined to
/// `route` as no one kind, so a record it writes may be of any kind that app's surface declares
/// (the records a window writes are its app's root's). `identity` must outlive the port.
///
/// # Errors
/// As [`joined`].
pub fn joined_port(
    bundle: &Bundle,
    route: crate::connection::Route,
    (collaboration, identity): (
        runtime_portal::process_link::Descriptor,
        &runtime_portal::process_link::Descriptor,
    ),
) -> Result<crate::connection::CallPort, String> {
    let kind = collab_types::document::ResourceType::new(String::new());
    Ok(joined(bundle, &kind, route, (collaboration, identity))?.port(None))
}

/// The host running the one instance `spec` of `bundle` on `connection`, its resources in
/// `store`, and the window's end of the instance's patch connection.
fn host_over(
    spec: Spec,
    (connection, store): (
        crate::connection::Connection,
        tilolang_tilo::resources::ResourceStore,
    ),
    bundle: Arc<Bundle>,
    phrases: &Rc<Phrases>,
    wake: tilolang_tilo::background::Waker,
) -> Result<(TilolangProcess, PatchConnection), StartError> {
    let mut host = TilolangProcess::new(Arc::clone(&wake));
    let (ours, theirs) = crate::patch_pair()?;
    let (transport, watched) = crate::patch_transport(ours)?;
    super::updates::start(&spec.app);
    host.follow_builds(&spec.app, super::updates::builds());
    let hosted = Hosted::new(
        spec,
        connection,
        (store, crate::hosted::memory_content()),
        bundle,
        &crate::hosted::Kept::default(),
        transport,
        (phrases, host.formats()),
        wake,
    );
    host.add(hosted, Some(watched));
    Ok((host, theirs))
}

/// Why [`start`] ran no instance.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("the app's resources cannot be kept: {0}")]
    Store(String),
    #[error("the app did not join its workspace: {0}")]
    Join(String),
}

/// The longest a capture waits for the instance it runs to show what it stages.
const STAGE_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

/// The host a window runs in its own process ([`start`]), and what wakes it.
struct InProcess {
    host: TilolangProcess,
    /// The app the instance runs.
    app: String,
    woken: Arc<Woken>,
    /// What a search hit or an agent's `open` asked the window to show, for its instance.
    reveals: Rc<RefCell<Vec<String>>>,
    /// The identity connection the instance signs on, when it joined its workspace: it outlives
    /// the host, which is dropped first.
    _identity: Option<runtime_portal::process_link::Descriptor>,
}

impl InProcess {
    /// The host's turns until it has nothing more to take in now. Whether anything changed.
    fn turn(&mut self) -> bool {
        let _phase = ui::tilo_resource::profiling::Phase::start("instance.turn");
        for anchor in self.reveals.borrow_mut().drain(..) {
            if let Some(hosted) = self.host.instances_mut().next() {
                hosted.reveal(anchor);
            }
        }
        let mut changed = false;
        // A turn's work can be what the next one takes in (a change committed, then answered).
        for _ in 0..16 {
            self.woken.take();
            if !self.host.turn() {
                break;
            }
            changed = true;
        }
        changed
    }

    /// The host's turns until it owes nothing: what a capture stages is all shown.
    fn settle(&mut self) {
        let began = std::time::Instant::now();
        while began.elapsed() < STAGE_WAIT {
            if self.turn() {
                continue;
            }
            if !self.host.owes_work() {
                return;
            }
            self.woken
                .wait(Some(STAGE_WAIT.saturating_sub(began.elapsed())));
        }
        tracing::error!(owed = ?self.host.owed(), "the instance did not settle for the capture");
    }

    /// Close the instance as a session's host does when its window goes: its document is written
    /// to disk.
    fn close(mut self) {
        let _phase = ui::tilo_resource::profiling::Phase::start("tl.instance.close");
        let began = std::time::Instant::now();
        while !self.host.is_empty() && began.elapsed() < STAGE_WAIT {
            if !self.host.turn() {
                let _waiting = ui::tilo_resource::profiling::Phase::start("instance.close_wait");
                self.woken.wait(Some(std::time::Duration::from_millis(50)));
            }
        }
    }
}

/// The window, once its patch connection arrived, and what wakes it.
struct Connected {
    view: AppWindow,
    watch: Option<Watch>,
    /// The shell waits for acceptance of this candidate alone. Every other
    /// outcome drops the stream with its connection, including a timeout.
    accepted: Option<runtime_portal::process_link::Descriptor>,
    /// Where the app's playback plays: its `outputs` Collection, applied to the computer's sound
    /// devices and to a television a person casts to.
    playback: PlaybackBridge<SystemSinkFactory, ProjectorTransport>,
    /// What each place is called, by its id, from the outputs the app last sent: a refusal or a
    /// drop is said by the name the person gave it.
    labels: std::collections::BTreeMap<String, String>,
}

impl Connected {
    /// The renderer has handed this instance the original live document.
    /// Consume its confirmation stream exactly once, even if the shell left.
    fn page_resumed(&mut self) {
        let Some(accepted) = self.accepted.take() else {
            return;
        };
        #[cfg(target_os = "linux")]
        {
            use std::io::Write as _;
            let mut stream = std::os::unix::net::UnixStream::from(accepted);
            if let Err(error) = stream.write_all(&[1]) {
                tracing::warn!(%error, "the shell did not receive the page confirmation");
            }
        }
        #[cfg(not(target_os = "linux"))]
        drop(accepted);
    }

    /// A later daemon may supersede an abandoned recovery of this very
    /// item. A normal move or a live proposal keeps its place.
    fn stale_proposal(&self, item: &str) -> bool {
        self.view.recovering_item() == Some(item)
            && self.watch.as_ref().is_some_and(Watch::peer_closed)
    }

    /// What the window owes its instance, sent; what the connection has no room for yet waits
    /// for the watch to wake the window once it has.
    fn flush(&mut self) {
        self.view.flush();
        if let Some(watch) = &self.watch {
            watch.wait_for_room(self.view.waits_for_room());
        }
    }
}

type Picker = Arc<dyn tilo_app_window::window::PagePicker>;

/// An instance host can serve several apps, each with its own chooser. A spare window
/// process is bound once to one app in one workspace. Its later windows arrive over
/// the same authenticated link, without another copy of the chooser descriptor.
enum PagePickers {
    Instances(Mutex<std::collections::HashMap<u64, Picker>>),
    #[cfg(target_os = "linux")]
    Bound(Picker),
}

static PAGE_PICKERS: std::sync::OnceLock<PagePickers> = std::sync::OnceLock::new();

impl PagePickers {
    fn for_window(&self, instance: Option<u64>, visitor: bool) -> Option<Picker> {
        let instance = instance.filter(|_| !visitor)?;
        match self {
            Self::Instances(pickers) => pickers
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(&instance)
                .cloned(),
            #[cfg(target_os = "linux")]
            Self::Bound(picker) => Some(Arc::clone(picker)),
        }
    }
}

/// How long the person may take to choose a file for a page.
const PICKER_WAIT: Duration = Duration::from_secs(10 * 60);

/// The session's chooser for the page's file inputs and approved downloads.
pub struct SessionPicker(pub std::sync::Arc<dyn tilo_dialogs::FilePicker>);

impl tilo_app_window::window::PagePicker for SessionPicker {
    fn pick(&self, files: &tilo_app_window::window::PageFiles) -> Vec<String> {
        use tilo_dialogs::portal::{FileFilter, MultiOutcome, PickRequest, PortalOutcome};
        let mut request = if files.folder {
            PickRequest::directory(&files.title, "")
        } else if files.several {
            PickRequest::open_multiple(&files.title, "")
        } else {
            PickRequest::open(&files.title, "")
        }
        .thread_name("tilo-page-file-chooser");
        // The input's accepted types narrow what the picker shows; the page still checks what it
        // was given.
        if !files.accept.is_empty() {
            let mut filter = FileFilter::new("Files");
            for accepted in &files.accept {
                filter = filter.mimetype(accepted);
            }
            request = request.filter(filter);
        }
        let paths = if files.several {
            match self.0.pick_multiple(request).recv_timeout(PICKER_WAIT) {
                Ok(MultiOutcome::Selected(paths)) => paths,
                _ => return Vec::new(),
            }
        } else {
            match self.0.pick(request).recv_timeout(PICKER_WAIT) {
                Ok(PortalOutcome::Opened(path)) => vec![path],
                _ => return Vec::new(),
            }
        };
        paths
            .into_iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect()
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn save_download(
        &self,
        name: &str,
        mut source: std::fs::File,
        cancel: &tilo_dialogs::portal::PickCancellation,
    ) -> Result<Option<(String, String)>, String> {
        use std::io::Seek as _;
        use tilo_dialogs::portal::{OpenFileOutcome, PickRequest, is_document_reference};
        use tilo_ui_base::i18n::widget_text;

        // Only a name goes to the chooser. The page never chooses a folder or sees the
        // engine's file. The person may give the download another name there.
        let suggested = name
            .rsplit(['/', '\\'])
            .next()
            .filter(|part| !matches!(*part, "." | "..") && !part.contains(char::is_control))
            .unwrap_or_default();
        let title = widget_text("widget-filepicker-title-save-file");
        if cancel.is_cancelled() {
            return Ok(None);
        }
        let request = PickRequest::save(&title, "", suggested)
            .thread_name("tilo-page-save")
            .cancelled_by(cancel.clone());
        let opened = match self.0.save_file(request).recv_timeout(PICKER_WAIT) {
            Ok(OpenFileOutcome::Opened(opened)) => opened,
            Ok(OpenFileOutcome::Cancelled) => return Ok(None),
            Ok(OpenFileOutcome::Failed(why)) => return Err(why),
            Err(_) => {
                cancel.cancel();
                return Err(widget_text("save-status-failed"));
            }
        };
        let display_name = opened.display_name().to_owned();
        let (file, reference) = opened.into_parts();
        // A PickedFile commits on drop. Disarm it before any fallible step so a failed
        // copy cannot publish a partial download. Only a confirmed commit counts as saved.
        let mut destination = file.into_std();
        if cancel.is_cancelled() {
            return Ok(None);
        }
        let reference = reference
            .as_deref()
            .filter(|path| is_document_reference(path))
            .and_then(std::path::Path::to_str)
            .ok_or_else(|| widget_text("save-status-failed"))?;
        source
            .rewind()
            .and_then(|()| std::io::copy(&mut source, &mut destination))
            .and_then(|_| destination.sync_all())
            .map_err(|error| error.to_string())?;
        drop(destination);
        if cancel.is_cancelled() {
            return Ok(None);
        }
        self.0
            .commit_saved(std::path::Path::new(reference))
            .recv_timeout(PICKER_WAIT)
            .map_err(|_| widget_text("save-status-failed"))??;
        Ok(Some((display_name, reference.to_owned())))
    }
}

/// Keep `picker` as the chooser of the instance `instance`: a page its window shows asks the
/// person with this picker.
pub fn keep_page_picker(
    instance: u64,
    picker: std::sync::Arc<dyn tilo_app_window::window::PagePicker>,
) {
    match PAGE_PICKERS.get_or_init(|| PagePickers::Instances(Mutex::default())) {
        PagePickers::Instances(pickers) => {
            pickers
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(instance, picker);
        }
        #[cfg(target_os = "linux")]
        PagePickers::Bound(_) => tracing::error!("a bound window cannot host another app's picker"),
    }
}

/// The single chooser connection the session handed this app's window process at bind.
#[cfg(target_os = "linux")]
pub(super) fn bind_page_picker(picker: SessionPicker) {
    if PAGE_PICKERS
        .set(PagePickers::Bound(Arc::new(picker)))
        .is_err()
    {
        tracing::error!("the window process was already given a picker");
    }
}

/// The window. See the module docs.
pub struct HostedWindow {
    instance: Option<u64>,
    connected: Option<Connected>,
    /// The connection to the process the window's instance moved to, until it sent its first
    /// view: the window shows the one it showed until then, never an empty frame, and lets the
    /// old connection go once the new one shows the instance.
    arriving: Option<(Connected, Instant)>,
    /// Whether a frame showing the instance's tree was drawn yet.
    tree_drawn: bool,
    /// When its connection to the instance was made and its first tree composed, for the
    /// launch timing's line of its first view.
    opening: Opening,
    /// Whether any frame was drawn yet.
    drawn: bool,
    /// The instance asked for the window to come forward ("Show this window").
    activation: std::cell::Cell<bool>,
    /// Shown until the patch connection arrives: the platform's loading state.
    waiting: ui::widget::Element,
    /// The host running the window's instance in this process, without a session.
    in_process: Option<InProcess>,
    /// The window is opened for whoever works its record (an agent), not for the person: its
    /// page browses as a visitor, with none of the person's cookies, sign-ins or saved logins.
    visitor: bool,
    /// The window's one save status, the framework's: this page's saves are reported into it, so
    /// the bar says one save — the app's — and the framework's record adds to the same one.
    saves: Option<ui::mount::Saves>,
    /// The instance sent something no frame drew yet: the frame that puts it on screen is owed
    /// now (it needs a redraw), so a host waiting for the window to come to rest draws it.
    received: std::cell::Cell<bool>,
}

impl HostedWindow {
    /// The window of the instance `instance`.
    #[must_use]
    pub fn new(instance: Option<u64>) -> Self {
        if instance.is_none() {
            tracing::error!("a hosted tilolang window has no instance");
        }
        let mut window = Self {
            instance,
            connected: None,
            arriving: None,
            tree_drawn: false,
            opening: Opening::default(),
            drawn: false,
            activation: std::cell::Cell::new(false),
            waiting: Box::new(ui::widget::Spinner::new()),
            in_process: None,
            visitor: ui::window_link::requested_visitor(),
            saves: None,
            received: std::cell::Cell::new(false),
        };
        window.connect();
        window
    }

    /// Present this page's save status in the window's framework bar, as its own: the bar says
    /// one save, the app's, and a refusal the person's Try again answers.
    pub fn present_saves(&mut self, saves: ui::mount::Saves) {
        self.saves = Some(saves);
        if let Some(connected) = &mut self.connected {
            Self::report_saves(connected, self.saves.clone());
        }
    }

    /// Hand the window's save status the page's: what it says is the app's save.
    fn report_saves(connected: &mut Connected, saves: Option<ui::mount::Saves>) {
        if let Some(saves) = saves {
            connected
                .view
                .report_saves_to(Rc::new(move |state| saves.report(state)));
        }
    }

    /// Take the patch connection, once the shell sent it. A later one replaces it: the window's
    /// instance moved to another process (its app was installed again on other runtimes), and
    /// the window shows it from there, letting the old connection go, which ends the instance it
    /// ran in the old process.
    fn connect(&mut self) -> bool {
        if self.in_process.is_some() {
            return false;
        }
        let Some(instance) = self.instance else {
            return false;
        };
        let Some((patch, presses, recovery)) =
            ui::window_link::take_patch(instance, tilo_process_services::wake::WakeHandle::new())
        else {
            return false;
        };
        let budget = if recovery.is_some() {
            Self::RECONNECT_PAGE
        } else {
            Self::MOVE_SHOWS_OLD
        };
        // This process is bound once to one app in one workspace. Only the shell
        // can replace the same instance's connection and attest its local item.
        if let Some(proposal) = recovery.as_ref() {
            let Some(old) = self.connected.as_ref() else {
                return false;
            };
            if self.visitor
                || presses.is_none()
                || super::bound().is_none_or(|bound| bound.app != tilo_app_id::apps::BROWSER)
                || old.watch.is_none()
            {
                return self.refuse_page_recovery();
            }
            if let Some((pending, _)) = &self.arriving {
                if !pending.stale_proposal(&proposal.item) {
                    return false;
                }
                self.arriving = None;
            }
        }
        let shown = self.connected.take();
        let connected = match patch_connection(patch) {
            Ok(channel) => {
                tilo_startup_metrics::mark("tilolang-patch-connected");
                let connected = self.take_channel(
                    channel,
                    Arc::new(Mutex::new(tilo_process_services::wake::WakeHandle::new())),
                    recovery.is_some(),
                );
                // The device signs each press of the person at the window, and only theirs: a
                // window an agent works presses for the agent, so none of its presses is signed.
                if let Some(presses) = presses.filter(|_| !self.visitor) {
                    self.sign_presses(Box::new(move |press| signed_press(&presses, press)));
                }
                connected
            }
            Err(error) => {
                tracing::error!(%error, "a hosted tilolang window's patch connection is unusable");
                false
            }
        };
        if let Some(proposal) = recovery
            && !self
                .connected
                .as_mut()
                .zip(shown.as_ref())
                .is_some_and(|(new, old)| {
                    if new.watch.is_none()
                        || !new.view.begin_page_recovery(&old.view, proposal.item)
                    {
                        return false;
                    }
                    new.accepted = Some(proposal.accepted);
                    true
                })
        {
            self.connected = shown;
            return self.refuse_page_recovery();
        }
        if shown.is_some() {
            tracing::info!(
                instance,
                "the window's instance moved: it shows it from its new process once that sends its view"
            );
            let now = time::now();
            let deadline = now.checked_add(budget).unwrap_or(now);
            self.arriving =
                std::mem::replace(&mut self.connected, shown).map(|arriving| (arriving, deadline));
        }
        connected
    }

    fn refuse_page_recovery(&mut self) -> bool {
        if let Some(shown) = self.connected.as_mut() {
            shown.view.page_recovery_refused();
        }
        true
    }

    /// The longest the window shows what its instance showed before it moved, waiting for the
    /// process it moved to: past it, the window shows that process whatever it has.
    const MOVE_SHOWS_OLD: Duration = Duration::from_secs(5);

    /// A fresh daemon can take a full workspace connection attempt
    /// before it answers the host. Keep the original read-only view
    /// until the first verified frame or this deadline. Leave time for
    /// the receipt to reach the shell within its twenty-second wait.
    const RECONNECT_PAGE: Duration = Duration::from_secs(15);

    fn recovery_deadline(&self) -> Option<Instant> {
        let (arriving, deadline) = self.arriving.as_ref()?;
        (arriving.accepted.is_some() || arriving.view.recovering_page()).then_some(*deadline)
    }

    fn expire_recovery(&mut self, now: Instant) -> bool {
        if self
            .recovery_deadline()
            .is_some_and(|deadline| deadline <= now)
        {
            let received_root = self
                .arriving
                .as_ref()
                .is_some_and(|(arrival, _)| arrival.view.root_target().is_some());
            let previous_closed = self
                .connected
                .as_ref()
                .and_then(|active| active.watch.as_ref())
                .is_some_and(Watch::peer_closed);
            tracing::warn!(
                received_root,
                previous_closed,
                "the page did not finish reconnecting in time"
            );
            self.arriving = None;
            return self.refuse_page_recovery();
        }
        false
    }

    /// A sync alone can take the old peer's last wake. Give a provisional
    /// page that wake after retiring the peer, even if no patch was read.
    fn after_receive(&mut self, received: bool) -> bool {
        let arrived = self.recovery_deadline().is_some() && self.arrive();
        let changed = received || arrived;
        if changed {
            self.received.set(true);
        }
        changed
    }

    /// Show the connection the instance moved to once it sent its view, or once it took too long:
    /// the old connection goes then, which ends what the old process ran. Whether it is shown now.
    fn arrive(&mut self) -> bool {
        if self.arriving.is_none() {
            return false;
        }
        let now = time::now();
        if self.expire_recovery(now) {
            return true;
        }
        let Some((arriving, deadline)) = &mut self.arriving else {
            return false;
        };
        // A connection with a confirmation stream must never fall through to
        // a normal move or read app commands without its staged page binding.
        if arriving.accepted.is_some() != arriving.view.recovering_page() {
            self.arriving = None;
            return self.refuse_page_recovery();
        }
        arriving.flush();
        Self::receive(arriving, &self.activation);
        if arriving.view.recovering_page() {
            let result = self
                .connected
                .as_mut()
                .map_or(PageRecovery::Refused, |shown| {
                    arriving.view.resume_page(&mut shown.view)
                });
            match result {
                PageRecovery::Waiting => return false,
                PageRecovery::Refused => {
                    self.arriving = None;
                    return self.refuse_page_recovery();
                }
                PageRecovery::Resumed => {
                    // The new connection has its own press signer. No press, form
                    // answer or queued gesture from the previous instance follows it.
                    Self::page_services(&mut arriving.view, self.instance, self.visitor);
                    arriving.page_resumed();
                    tracing::info!("the window accepted its previous page");
                    self.connected = self.arriving.take().map(|(arriving, _)| arriving);
                    return true;
                }
            }
        }
        if arriving.view.composed().is_none() && now < *deadline {
            return false;
        }
        // What the person typed into the window's fields that the old process never took goes to
        // the new one; what waits for the window's answer waits in the window, which stays.
        let typing = self
            .connected
            .as_mut()
            .map(|shown| shown.view.hand_on_typing());
        self.connected = self.arriving.take().map(|(arriving, _)| arriving);
        if let Some((connected, typing)) = self.connected.as_mut().zip(typing) {
            connected.view.take_over_typing(typing);
        }
        true
    }

    /// The window over the patch connection `channel`, whose other end its instance's host
    /// holds: what the session hands it over the window link.
    #[must_use]
    pub fn over(channel: PatchConnection) -> Self {
        let mut window = Self::unconnected();
        window.take_channel(
            channel,
            Arc::new(Mutex::new(tilo_process_services::wake::WakeHandle::new())),
            false,
        );
        window
    }

    fn unconnected() -> Self {
        Self {
            instance: None,
            connected: None,
            arriving: None,
            tree_drawn: false,
            opening: Opening::default(),
            drawn: false,
            activation: std::cell::Cell::new(false),
            waiting: Box::new(ui::widget::Spinner::new()),
            in_process: None,
            visitor: ui::window_link::requested_visitor(),
            saves: None,
            received: std::cell::Cell::new(false),
        }
    }

    /// The window running its instance in this process ([`start`]): `spec` of `bundle` on
    /// `route`, the host keeping the app's data under `storage`. The window turns
    /// the host on its frames, and is woken when the host's work off the frame is ready.
    ///
    /// # Errors
    /// As [`start`].
    pub fn in_process(
        spec: Spec,
        route: crate::connection::Route,
        bundle: Arc<Bundle>,
        storage: Option<std::path::PathBuf>,
    ) -> Result<Self, StartError> {
        let (wake, woken, waker) = Self::wakes();
        let phrases = Rc::new(Phrases::from_env());
        let app = spec.app.clone();
        let (host, channel) = start(spec, route, bundle, &phrases, storage, waker)?;
        Ok(Self::running(host, channel, (app, wake, woken), None))
    }

    /// [`Self::in_process`] over the workspace's one store ([`start_joined`]): the instance joins
    /// `route` on `collaboration`, the connection the device's daemon made for this window, as the
    /// person `identity` holds, so what it keeps is the workspace's and reaches the person's other
    /// devices. What a phone opens once a person's identity has it.
    ///
    /// # Errors
    /// As [`start_joined`].
    pub fn in_process_joined(
        spec: Spec,
        route: crate::connection::Route,
        bundle: Arc<Bundle>,
        (collaboration, identity): (
            runtime_portal::process_link::Descriptor,
            runtime_portal::process_link::Descriptor,
        ),
    ) -> Result<Self, StartError> {
        let (wake, woken, waker) = Self::wakes();
        let phrases = Rc::new(Phrases::from_env());
        let app = spec.app.clone();
        let (host, channel) = start_joined(
            spec,
            route,
            bundle,
            &phrases,
            (collaboration, &identity),
            waker,
        )?;
        Ok(Self::running(
            host,
            channel,
            (app, wake, woken),
            Some(identity),
        ))
    }

    /// What wakes a window whose instance runs in this process: the window's handle, what the
    /// host marks, and the waker the host is handed, which does both.
    fn wakes() -> (
        Arc<Mutex<tilo_process_services::wake::WakeHandle>>,
        Arc<Woken>,
        tilolang_tilo::background::Waker,
    ) {
        let wake = Arc::new(Mutex::new(tilo_process_services::wake::WakeHandle::new()));
        let woken = Arc::new(Woken::default());
        let waking = Arc::clone(&wake);
        let waker = woken.waker_and(move || {
            waking
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .wake();
        });
        (wake, woken, waker)
    }

    /// The window over `host`, which runs its instance in this process and holds the other end of
    /// `channel`; `identity` is the identity connection the instance signs on, kept as long as
    /// the host runs.
    fn running(
        mut host: TilolangProcess,
        channel: PatchConnection,
        (app, wake, woken): (
            String,
            Arc<Mutex<tilo_process_services::wake::WakeHandle>>,
            Arc<Woken>,
        ),
        identity: Option<runtime_portal::process_link::Descriptor>,
    ) -> Self {
        let mut window = Self::unconnected();
        window.take_channel(channel, wake, false);
        // The window names the app it runs: the process installs no package, so nothing else here
        // would tell its actions and its surface which app they are.
        if let Some(connected) = &mut window.connected {
            connected.view.set_app_id(app.as_str());
        }
        // No compositor proves a press at a window running in this process: a question its press
        // raises waits as the person's asked record, which their computer's shell shows, and the
        // window says where to answer it.
        if let Some(hosted) = host.instances_mut().next() {
            hosted.answer_elsewhere();
        }
        window.in_process = Some(InProcess {
            host,
            app,
            woken,
            reveals: Rc::default(),
            _identity: identity,
        });
        window
    }

    /// Where a search hit or an agent's `open` asks the window to show what it names: its
    /// instance shows it on the next frame. `None` for a window whose instance runs elsewhere.
    #[must_use]
    pub fn reveals(&self) -> Option<Rc<RefCell<Vec<String>>>> {
        self.in_process
            .as_ref()
            .map(|running| Rc::clone(&running.reveals))
    }

    /// Keep the types of the package with an origin in step with `origin`'s service, in a window
    /// whose instance runs in this process.
    pub fn add_origin(&mut self, origin: tilolang_tilo::origin::SharedOrigin) {
        if let Some(hosted) = self
            .in_process
            .as_mut()
            .and_then(|running| running.host.instances_mut().next())
        {
            hosted.add_origin(origin);
        }
    }

    /// Keep the types of the package with an origin in step with its service, in a window whose
    /// instance runs in this process.
    ///
    /// A window that runs its instance here has no more network than a host has, so it reaches the
    /// service over the connection the device's daemon made for it, as a hosted instance is handed
    /// its own: the daemon runs the origin's connector, and the launch handed this process the
    /// connection that reaches it ([`runtime_portal::origin_connector::take_reader`]). A window
    /// the daemon did not start has none. A package declares one origin.
    #[cfg(all(unix, feature = "app-launch"))]
    pub fn attach_handed_origins(&mut self) {
        let Some(meta) = super::installed_bundle().map(|bundle| &bundle.meta) else {
            return;
        };
        let Some(label) = ["youtube", "music"]
            .into_iter()
            .find(|origin| tilolang_tilo::origin::uses_origin(meta, origin))
        else {
            return;
        };
        let Some(connection) = runtime_portal::origin_connector::take_reader() else {
            return;
        };
        let wake = tilo_process_services::wake::WakeHandle::new();
        let waker = std::sync::Arc::new(move || wake.wake());
        let attached = match label {
            "youtube" => tilolang_youtube::remote_origin(connection.into(), waker)
                .map(|origin| origin as tilolang_tilo::origin::SharedOrigin),
            "music" => tilolang_music::remote_origin(connection.into(), waker)
                .map(|origin| origin as tilolang_tilo::origin::SharedOrigin),
            other => Err(format!("there is no connector for the origin `{other}`")),
        };
        match attached {
            Ok(origin) => self.add_origin(origin),
            Err(error) => {
                tracing::error!(
                    %error,
                    origin = label,
                    "the app's origin is not kept in step with its service"
                );
            }
        }
    }

    /// Keep the types of the package with an origin in step with its service, where this build
    /// runs no origin connector.
    #[cfg(not(all(unix, feature = "app-launch")))]
    pub fn attach_handed_origins(&mut self) {}

    /// The app the window runs, when it runs one in this process.
    #[must_use]
    pub fn app(&self) -> Option<&str> {
        self.in_process.as_ref().map(|running| running.app.as_str())
    }

    /// The window's half of the app window, once its patch connection arrived.
    #[must_use]
    pub fn view(&self) -> Option<&AppWindow> {
        self.connected.as_ref().map(|connected| &connected.view)
    }

    /// [`Self::view`], to act on: what the person asks of the app at the window.
    pub fn view_mut(&mut self) -> Option<&mut AppWindow> {
        self.connected.as_mut().map(|connected| &mut connected.view)
    }

    /// Send its instance what the window owes it, and wait until the instance sends something the
    /// window has not shown, or hangs up: whether anything watches its connection. An instance
    /// this window runs itself runs on its passes, and is not waited for here.
    #[must_use]
    pub fn wait_for_app(&mut self) -> bool {
        let Some(connected) = self
            .connected
            .as_mut()
            .filter(|_| self.in_process.is_none())
        else {
            return false;
        };
        connected.flush();
        // While the instance moves, what the window waits for is its view from the new process.
        if let Some((arriving, deadline)) = &mut self.arriving {
            arriving.flush();
            if let Some(watch) = arriving.watch.as_ref().filter(|watch| !watch.gone()) {
                watch
                    .woke
                    .wait(Some(deadline.saturating_duration_since(time::now())));
            }
            return true;
        }
        let Some(watch) = connected.watch.as_ref() else {
            return false;
        };
        // An instance that hung up before this pass sends nothing more: nothing is left to wait
        // for, and it is read as hung up below rather than waited on. One that hangs up while
        // the window waits is found the same way when the wait returns.
        let gone = if watch.gone() {
            true
        } else {
            watch.woke.wait(None);
            watch.gone()
        };
        // The instance hung up without a view: the window says so rather than waiting for one
        // that will never come. What it sent before it went is read first: a session that
        // refused it said why ([`tilo_render_protocol::patch::ToUi::NotStarted`]).
        if gone {
            connected.view.receive();
            connected
                .view
                .app_gone("the app's window closed before it opened");
        }
        true
    }

    /// Have `sign` sign each press of the person at the window, which its instance serves the
    /// call for while it carries the press out ([`AppWindow::sign_presses`]). Nothing before the
    /// window connected.
    pub fn sign_presses(&mut self, sign: Box<tilo_app_window::window::PressSigner>) {
        if let Some(connected) = &mut self.connected {
            connected.view.sign_presses(sign);
        }
    }

    /// What the person does from now on serves `call`, the invocation they signed for it as its
    /// JSON, as the member `invoker` names; an empty call ends it
    /// ([`tilo_render_protocol::patch::ToApp::Serving`]). Nothing before the window connected.
    pub fn serve_call(&mut self, call: Vec<u8>, invoker: Option<String>) {
        if let Some(connected) = &mut self.connected {
            connected.flush();
            connected
                .view
                .tell(tilo_render_protocol::patch::ToApp::Serving { call, invoker });
            connected.flush();
        }
    }

    /// Hand the instance `layout`, the desktop the device shows this window on as its person
    /// reads it there ([`tilo_render_protocol::patch::ToApp::Desktop`]), as a press it answers
    /// once it took it. Nothing before the window connected.
    pub fn hand_desktop(&mut self, layout: String) {
        if let Some(connected) = &mut self.connected {
            connected.view.hand_desktop(layout);
            connected.flush();
        }
    }

    /// The layout's actions the instance asked the desktop this window is shown on to carry out
    /// since this was last asked, each `(action, argument)`
    /// ([`tilo_render_protocol::patch::ToUi::Desktop`]).
    pub fn take_desktop_asks(&mut self) -> Vec<(String, String)> {
        self.connected
            .as_mut()
            .map(|connected| connected.view.take_desktop_asks())
            .unwrap_or_default()
    }

    fn take_channel(
        &mut self,
        channel: PatchConnection,
        wake: Arc<Mutex<tilo_process_services::wake::WakeHandle>>,
        recovering: bool,
    ) -> bool {
        match crate::patch_transport(channel) {
            Ok((transport, watched)) => {
                #[cfg(windows)]
                let watched = match watched.into_stream() {
                    Ok(pipe) => pipe,
                    Err(error) => {
                        tracing::error!(%error, "a hosted tilolang window's patch connection is unusable");
                        return false;
                    }
                };
                let watch = Watch::start(watched, wake);
                let mut view = AppWindow::new(transport, Vec::new());
                view.use_hosted_terminals();
                if let Some(saves) = self.saves.clone() {
                    view.report_saves_to(Rc::new(move |state| saves.report(state)));
                }
                if self.visitor {
                    view.browse_as_visitor();
                }
                // A floating surface the view asks for mirrors its app's own player.
                if let Some(app) = super::bound()
                    .map(|bound| bound.app.as_str())
                    .or_else(|| super::installed_bundle().map(|bundle| bundle.meta.app.as_str()))
                {
                    view.set_app_id(app);
                    #[cfg(target_os = "linux")]
                    if app == tilo_app_id::apps::BROWSER
                        && super::bound().is_some()
                        && let Some(watch) = &watch
                    {
                        watch.watch_page(&mut view);
                    }
                }
                if !recovering {
                    Self::page_services(&mut view, self.instance, self.visitor);
                }
                self.connected = Some(Connected {
                    view,
                    watch,
                    accepted: None,
                    playback: PlaybackBridge::new(SystemSinkFactory, ProjectorTransport::new()),
                    labels: std::collections::BTreeMap::new(),
                });
                true
            }
            Err(error) => {
                tracing::error!(%error, "a hosted tilolang window's patch connection is unusable");
                false
            }
        }
    }

    /// The bound process's services for fresh gestures in this window. A
    /// replacement gets none while its document and owner are still unknown.
    fn page_services(view: &mut AppWindow, instance: Option<u64>, visitor: bool) {
        if visitor {
            return;
        }
        #[cfg(target_os = "linux")]
        if super::bound().is_some_and(|bound| bound.app == tilo_app_id::apps::BROWSER) {
            use tilo_app_window::window::PageClipboard;
            use ui::winit::platform::wayland::KeyEventExtWayland as _;
            static CLIPBOARD: std::sync::LazyLock<PageClipboard> = std::sync::LazyLock::new(|| {
                PageClipboard::new(tilo_clipboard::system(), |key| {
                    key.wayland_serial_time().map(|(serial, _)| serial)
                })
            });
            if let Some((generation, workspace, line)) = ui::window_link::take_page_service() {
                tilo_app_window::page_runner::renew_vault(generation, &workspace, line);
            }
            view.set_page_clipboard(CLIPBOARD.clone());
        }
        if let Some(picker) = PAGE_PICKERS
            .get()
            .and_then(|pickers| pickers.for_window(instance, visitor))
        {
            view.set_page_picker(picker);
        }
        #[cfg(target_os = "linux")]
        view.set_page_accounts(Arc::new(super::accounts::Accounts::of_browser()));
    }

    /// What arrived, shown; the watch resumed. A request to come forward is kept for the
    /// runner, which brings the window forward.
    fn receive(connected: &mut Connected, activation: &std::cell::Cell<bool>) -> bool {
        if let Some(watch) = &connected.watch {
            watch.follow();
        }
        let received = connected.view.receive();
        if connected.view.recovering_page() {
            if let Some(watch) = &connected.watch {
                watch.took();
            }
            return received;
        }
        // The app's playback changed: its places play where the person put them, on this
        // computer's devices and on a television. A place that refuses is said, and the others
        // keep playing.
        while let Some(outputs) = connected.view.take_outputs() {
            match serde_json::from_slice::<Vec<CollectionOutput>>(&outputs) {
                Ok(outputs) => {
                    connected.labels = outputs
                        .iter()
                        .map(|output| (output.id.clone(), output.label()))
                        .collect();
                    if let Err(failed) = connected.playback.apply(&outputs) {
                        // What the app's view cannot show itself — the system's own doing, not
                        // the app's — is said in the window that plays it.
                        for why in failed {
                            let said = Self::named(connected, &why);
                            connected
                                .view
                                .say_notice(&said, tilo_render_protocol::patch::NoticeKind::Error);
                        }
                    }
                }
                Err(error) => tracing::warn!(%error, "a playback's outputs do not read"),
            }
        }
        // A cast that dropped is started again; one that keeps dropping fails in words.
        let _ = connected.playback.poll();
        for event in connected.playback.events() {
            match (&event.state, &event.detail) {
                (OutputState::Failed, detail) => {
                    let label = Self::named(connected, &event.id);
                    let why = detail.as_deref().unwrap_or("it stopped playing.");
                    let said = format!("{label}: {why}");
                    connected
                        .view
                        .say_notice(&said, tilo_render_protocol::patch::NoticeKind::Error);
                }
                (state, Some(detail)) => {
                    tracing::info!(output = %event.id, ?state, %detail, "a playback output");
                }
                (state, None) => {
                    tracing::info!(output = %event.id, ?state, "a playback output");
                }
            }
        }
        if connected.view.take_activation() {
            activation.set(true);
        }
        if let Some(watch) = &connected.watch {
            watch.wait_for_room(connected.view.waits_for_room());
            watch.took();
        }
        received
    }

    /// What a place is called, as the app last named it: `at` is the place's id, or a failure
    /// of it as `"<id>: why"`, and the reason is kept beside the name.
    fn named(connected: &Connected, at: &str) -> String {
        let (id, why) = at.split_once(": ").unwrap_or((at, ""));
        let label = connected
            .labels
            .get(id)
            .cloned()
            .unwrap_or_else(|| id.to_owned());
        if why.is_empty() {
            label
        } else {
            format!("{label}: {why}")
        }
    }

    /// Play the sound the window's player decoded since the last frame in every place the
    /// session's outputs name: one stream, every speaker and cast target.
    fn play_sound(connected: &mut Connected) {
        let samples = connected.view.take_audio();
        if !samples.is_empty() {
            connected.playback.write(&samples);
        }
    }

    fn content(&self) -> &(dyn Widget + 'static) {
        match &self.connected {
            Some(connected) => &connected.view,
            None => self.waiting.as_ref(),
        }
    }

    fn content_mut(&mut self) -> &mut (dyn Widget + 'static) {
        match &mut self.connected {
            Some(connected) => &mut connected.view,
            None => self.waiting.as_mut(),
        }
    }
}

impl Drop for HostedWindow {
    /// A window running its instance in this process closes it as a session's host does: the
    /// patch connection goes first, and the instance ends, its document written to disk.
    fn drop(&mut self) {
        // Only a hosted mount registers an instance. The two connections
        // involved in a move belong to this one window until it closes.
        if let Some(instance) = self.instance.take() {
            ui::window_link::forget_patch(instance);
        }
        if let Some(running) = self.in_process.take() {
            self.connected = None;
            running.close();
        }
    }
}

/// A window running its instance in this process is its mount's staged view: what a capture
/// stages runs in the instance, and is shown once the instance settled.
impl ui::mount::Staged for HostedWindow {
    fn stage(&mut self, scenario: Option<&str>) {
        let Some(running) = &mut self.in_process else {
            return;
        };
        // A capture of a scenario that did not run whole pictures nothing it tells: the capture
        // stops on the step that failed, in the words of why ([`take_stage_failure`]).
        if let Some(scenario) = scenario
            && let Some(hosted) = running.host.instances_mut().next()
            && let Err(why) = hosted.stage(scenario)
        {
            STAGE_FAILED.with(|failed| *failed.borrow_mut() = Some(why));
        }
        running.settle();
        // One staged before the device answered ran as the window settled.
        if let Some(why) = running
            .host
            .instances_mut()
            .next()
            .and_then(Hosted::take_stage_failure)
        {
            STAGE_FAILED.with(|failed| *failed.borrow_mut() = Some(why));
        }
    }
}

thread_local! {
    /// Why the scenario a capture staged in the window this thread draws did not run whole,
    /// until the capture takes it. The framework stages a surface on its next frame, with no
    /// answer of its own, and asks the app afterwards whether the scene stands.
    static STAGE_FAILED: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Why the scenario the window this thread draws staged did not run whole, taken once: the
/// step that failed, its action and why.
pub(crate) fn take_stage_failure() -> Option<String> {
    STAGE_FAILED.with(|failed| failed.borrow_mut().take())
}

impl ui::component_lifecycle::WindowActivation for HostedWindow {
    fn take_window_activation_intent(&self) -> bool {
        self.activation.replace(false)
    }
}

/// The window's undo and redo (Ctrl+Z, Ctrl+Shift+Z, Edit › Undo) are the document's, and the
/// document is the instance's: they go to the instance, which takes back the person's last step
/// there, typing into a field included, and sends the window what it shows then. The window
/// holds no document, so no undo of its own could take anything back; and a field keeps no
/// history beside the document's.
impl ui::undo::LocalUndo for HostedWindow {
    /// What the instance last said of the undos and redos at this window: it holds the document,
    /// so only it knows whether taking a step back would find one of the person's. `None` before
    /// the window connects, `Pending` while it has not said yet.
    fn local_undo_status(&self) -> Option<ui::undo::LocalUndoStatus> {
        let connected = self.connected.as_ref()?;
        Some(match connected.view.undoable() {
            Some((can_undo, can_redo)) => ui::undo::LocalUndoStatus::Ready(ui::undo::UndoStatus {
                can_undo,
                can_redo,
                ..ui::undo::UndoStatus::default()
            }),
            None => ui::undo::LocalUndoStatus::Pending,
        })
    }

    fn handle_local_undo_request(&mut self, request: ui::undo::UndoRequest) -> bool {
        let Some(connected) = &mut self.connected else {
            // Nothing shown yet: nothing of the person's to take back.
            return false;
        };
        // What the person typed before asking goes first: the undo takes it back too.
        connected.flush();
        connected.view.tell(match request {
            ui::undo::UndoRequest::Undo => tilo_render_protocol::patch::ToApp::Undo,
            ui::undo::UndoRequest::Redo => tilo_render_protocol::patch::ToApp::Redo,
        });
        connected.flush();
        true
    }
}

/// A change mark in the window asks the shell to show the task run that made the change.
impl ui::component_lifecycle::HostIntents for HostedWindow {
    fn take_process_intent(&mut self) -> Option<ui::widget::AppProcessIntent> {
        let connected = self.connected.as_mut()?;
        let run = connected.view.take_shown_run()?;
        Some(ui::widget::AppProcessIntent::ShowTaskRun { group: run })
    }
}

/// What the instance's connection heard of the people at the app: the window shows it as a window
/// with a connection of its own does.
impl ui::component_lifecycle::HearsElsewhere for HostedWindow {
    fn take_heard(&mut self) -> Vec<ui::component_lifecycle::Heard> {
        self.connected
            .as_mut()
            .map_or_else(Vec::new, |connected| connected.view.take_heard())
    }

    fn say(&mut self, said: &ui::component_lifecycle::Said) -> bool {
        self.connected.as_mut().is_some_and(|connected| {
            connected.view.say(said);
            true
        })
    }
}

/// The window is named by what it shows: the item it shows as its page, else the page, the document,
/// the place its instance's composed shell names in its content header. Two windows of the app
/// read apart in the desktop's tabs, the switcher and assistive technology without either being
/// opened.
impl ui::component_lifecycle::WindowTitle for HostedWindow {
    fn window_title(&self) -> Option<&str> {
        self.view().and_then(tilo_app_window::AppWindow::title)
    }
}

/// The window bar's History is the app window's: the instance shows the system's history of what
/// the window shows. The window offers it from the start, so the bar finds it once something shows.
impl ui::widget::WindowHistory for HostedWindow {
    fn set_window_presents_history(&mut self, _tab_presents: bool) {}

    fn window_history_control(&self) -> Option<ui::history_api::HistoryControl> {
        self.view()
            .and_then(ui::widget::WindowHistory::window_history_control)
    }

    fn invoke_window_history_control(
        &mut self,
        control: ui::history_api::HistoryControl,
    ) -> Result<(), String> {
        let connected = self.connected.as_mut().ok_or("History is unavailable")?;
        ui::widget::WindowHistory::invoke_window_history_control(&mut connected.view, control)?;
        connected.flush();
        Ok(())
    }
}

/// A call delivered to this window names one of its app's actions: the app runs it and answers
/// what it made, as it answers the calls a session's broker delivers to it
/// ([`Hosted::run_for_window`]). A person's own choice from the window's palette is their press,
/// which the app runs as it stands, so it keeps the app window's own answer.
impl tilo_ui_base::host_operation::ResourceOperations for HostedWindow {
    fn local_resource_operation_handlers(&self) -> &'static [&'static str] {
        &[tilo_app_window::catalogue::HOSTED_ACTION]
    }

    fn start_operation(
        &mut self,
        op: &tilo_ui_base::host_operation::ResourceOperation<'_>,
        doc: &mut tilo_ui_base::widget::Edits<'_>,
        path: &ui::automerge::ObjId,
    ) -> Result<Option<tilo_ui_base::host_operation::ResourceOperationStart>, String> {
        if let Some(started) = self.run_in_app(op)? {
            return Ok(Some(started));
        }
        // Every other operation is the app window's, as it was before the window answered any:
        // its own handler first, then the children it routes to.
        let inner = ui::widget::Decorator::inner_mut(self);
        tilo_ui_base::host_operation::start_operation(&mut *inner, op, doc, path)
    }

    fn poll_resource_operation(
        &mut self,
        invocation: tilo_actions::InvocationId,
        cancellation_requested: bool,
        doc: &ui::automerge::AutoCommit,
        path: &ui::automerge::ObjId,
    ) -> Option<tilo_actions::InvocationUpdate> {
        let inner = ui::widget::Decorator::inner_mut(self);
        tilo_ui_base::host_operation::poll_resource_operation(
            &mut *inner,
            invocation,
            cancellation_requested,
            doc,
            path,
        )
    }
}

impl HostedWindow {
    /// What the app makes of a call delivered to this window, when `op` is one of its actions:
    /// `None` for a press the person chose, and for everything the app window answers itself.
    fn run_in_app(
        &mut self,
        op: &tilo_ui_base::host_operation::ResourceOperation<'_>,
    ) -> Result<Option<tilo_ui_base::host_operation::ResourceOperationStart>, String> {
        let request = op.request();
        if request.type_id != tilo_app_window::catalogue::HOSTED_ACTION
            || collaboration::invocation_scope::delivered_invocation().is_none()
        {
            return Ok(None);
        }
        let chosen: tilo_app_window::catalogue::Chosen = serde_json::from_slice(request.payload)
            .map_err(|error| format!("a delivered action did not read back: {error}"))?;
        // A window whose app runs in a session's host asks that host nothing here: what the app
        // makes of the call is that host's to answer, and this window only shows it.
        let Some(running) = self.in_process.as_mut() else {
            return Ok(None);
        };
        let app = running.app.clone();
        let hosted = running
            .host
            .instances_mut()
            .find(|hosted| hosted.spec().app == app)
            .ok_or_else(|| "the app's instance is not running".to_owned())?;
        let (invoker, kind) = collaboration::invocation_scope::delivered_for(op.invocation())
            .ok_or_else(|| "This call no longer belongs to the running action".to_owned())?;
        // What the host that admitted the call attested — a person's own press among it, and the
        // approve it came back with — goes with the run, as it does on a session's broker: a
        // palette press shows what it made, and an agent's call does not.
        let context = tilo_actions::ActionContext {
            kind: Some(kind),
            source_invocation: Some(op.invocation()),
            invoker: Some(invoker.clone()),
            ..collaboration::invocation_scope::delivered_context().unwrap_or_default()
        };
        let argument = chosen.argument();
        let address = tilo_actions::ActionAddress::new(chosen.resource, chosen.action);
        let answer = hosted.run_for_window(
            op.invocation(),
            &address,
            argument.as_deref(),
            &invoker,
            Some(&context),
        )?;
        Ok(Some(
            tilo_ui_base::host_operation::ResourceOperationStart::Completed(answer),
        ))
    }
}

/// Until the app's patch connection arrived the window shows its loading state: what the person
/// types waits for the app's first view.
impl ui::widget::AwaitsContent for HostedWindow {
    fn awaits_content(&self) -> bool {
        self.connected
            .as_ref()
            .is_none_or(|connected| ui::widget::AwaitsContent::awaits_content(&connected.view))
    }

    fn awaits_answer(&self) -> bool {
        self.connected
            .as_ref()
            .is_some_and(|connected| ui::widget::AwaitsContent::awaits_answer(&connected.view))
    }
}

/// When a window's connection to its instance was made and its first tree composed.
#[derive(Default)]
struct Opening {
    connected_epoch_us: Option<u64>,
    composed_epoch_us: Option<u64>,
}

/// The window stands for what it shows (the app window's window, or the loading state before it)
/// in the layout and in every walk of the widgets: it adds no node of its own.
impl ui::widget::Decorator for HostedWindow {
    type Inner = dyn Widget;

    // What the window itself answers, and everything else the widget it shows: the app window's
    // window publishes the app's actions for the command palette and does the one the person
    // chooses ([`tilo_app_window::catalogue`]), so a request for either reaches it through here.
    ui::provides!(
        dyn ui::component_lifecycle::WindowActivation,
        dyn ui::component_lifecycle::WindowTitle,
        dyn ui::component_lifecycle::HostIntents,
        dyn ui::undo::LocalUndo,
        dyn ui::component_lifecycle::HearsElsewhere,
        dyn ui::widget::AwaitsContent,
        dyn ui::widget::WindowHistory,
        dyn ui::mount::Staged,
        dyn tilo_ui_base::host_operation::ResourceOperations;
        decorated
    );

    fn inner(&self) -> &(dyn Widget + 'static) {
        self.content()
    }

    fn inner_mut(&mut self) -> &mut (dyn Widget + 'static) {
        self.content_mut()
    }

    fn name(&self) -> &'static str {
        "TilolangProcessedWindow"
    }

    fn sync(&mut self, state: &AppModel, path: &ModelPath) {
        let received = self.connected.as_mut().is_some_and(|connected| {
            let received = Self::receive(connected, &self.activation);
            // What the window answered the instance as it took what arrived — keys typed after
            // a press it just heard ran — goes at once, not on a frame that may not come.
            connected.flush();
            received
        });
        self.after_receive(received);
        self.content_mut().sync(state, path);
        if let Some(connected) = &mut self.connected {
            Self::play_sound(connected);
        }
    }

    fn update(&mut self, state: &AppModel, path: &ModelPath) -> bool {
        let mut connected_now = self.connect();
        if self.recovery_deadline().is_none() {
            connected_now |= self.arrive();
        }
        if connected_now && self.opening.connected_epoch_us.is_none() {
            self.opening.connected_epoch_us = Some(tilo_clock::unix_now_ns() / 1_000);
        }
        let received = match &mut self.connected {
            Some(connected) => {
                connected.flush();
                // The bar's Try again on the app's save asks the app to submit it once more.
                if self
                    .saves
                    .as_ref()
                    .is_some_and(ui::mount::Saves::take_retry)
                {
                    connected.view.save_again();
                }
                // What the person did runs before what it shows is read.
                if let Some(running) = &mut self.in_process {
                    running.turn();
                }
                Self::receive(connected, &self.activation)
            }
            None => false,
        };
        let received = self.after_receive(received);
        if self.opening.composed_epoch_us.is_none()
            && self
                .connected
                .as_ref()
                .is_some_and(|connected| connected.view.composed().is_some())
        {
            self.opening.composed_epoch_us = Some(tilo_clock::unix_now_ns() / 1_000);
        }
        let child = self.content_mut().update(state, path);
        if let Some(connected) = &mut self.connected {
            Self::play_sound(connected);
        }
        // What the window still owes its instance — a range of rows it asked for, keys typed
        // after a press it heard ran — goes on the next pass: the frame that wrote it is not
        // the last one the window needs.
        let owed = self
            .connected
            .as_ref()
            .is_some_and(|connected| connected.view.owes());
        connected_now || received || child || owed
    }

    fn apply_layout(
        &mut self,
        taffy: &ui::taffy::TaffyTree<()>,
        node: ui::taffy::NodeId,
        origin: ui::vello::kurbo::Point,
    ) {
        self.content_mut().apply_layout(taffy, node, origin);
        // A late first view can be the last frame until input. Deliver the
        // measured space and visible row ranges while this frame is active.
        if let Some(connected) = &mut self.connected
            && connected.view.owes()
        {
            connected.flush();
        }
    }

    fn handle_event(
        &mut self,
        event: &ui::winit::event::WindowEvent,
        ctx: &mut ui::widget::EventCtx<'_>,
    ) {
        self.content_mut().handle_event(event, ctx);
        // What the person did goes to the instance at once, not on the next frame.
        if let Some(connected) = &mut self.connected {
            connected.flush();
        }
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        // What the window's first frames show, for its launch timing: the instance's own
        // tree, or the loading state before it arrived.
        let showing_tree = self
            .connected
            .as_ref()
            .is_some_and(|connected| connected.view.composed().is_some());
        if showing_tree && !self.tree_drawn {
            self.tree_drawn = true;
            tilo_startup_metrics::mark("tilolang-first-tree-drawn");
            // The app's own view on screen, after the loading state: when a person sees what they
            // opened, on the launch timing's own lines.
            // A bound window is a spare's, which only Linux runs.
            #[cfg(target_os = "linux")]
            if let Some(bound) = super::bound() {
                let took = super::spare::took();
                tracing::info!(
                    target: tilo_startup_metrics::LAUNCH_LATENCY_TARGET,
                    package_id = %bound.app,
                    instance = self.instance,
                    drawn_epoch_us = tilo_clock::unix_now_ns() / 1_000,
                    bound_epoch_us = took.map(|took| took.bound_epoch_us),
                    module_us = took.map(|took| took.module_us),
                    surface_us = took.map(|took| took.surface_us),
                    bind_us = took.map(|took| took.bind_us),
                    adopt_us = took.map(|took| took.adopt_us),
                    connected_epoch_us = self.opening.connected_epoch_us,
                    composed_epoch_us = self.opening.composed_epoch_us,
                    "a tilolang window drew its instance's first view"
                );
            }
        } else if !showing_tree && !self.drawn {
            tilo_startup_metrics::mark("tilolang-first-draw-before-tree");
        }
        self.drawn = true;
        // This frame puts what the instance sent on screen: the window asks for no frame of its
        // own again until more arrives.
        self.received.set(false);
        self.content_mut()
            .draw_child(scene, transform, text, theme, &env);
    }

    fn needs_idle_sync(&self) -> bool {
        self.in_process
            .as_ref()
            .is_some_and(|running| running.host.owes_work())
            || self.content().needs_idle_sync()
    }

    /// What the instance sent is a frame owed now, never work a deadline completes: a window that
    /// received a change and shows a date that next reads differently in a month draws the change
    /// at once, and leaves the date to its wake.
    fn needs_redraw(&self) -> bool {
        self.received.get() || self.content().needs_redraw()
    }

    fn has_pending_visual_work(&self) -> bool {
        self.in_process
            .as_ref()
            .is_some_and(|running| running.host.owes_work())
            || self.content().has_pending_visual_work()
    }

    fn next_wake_deadline(&self) -> Option<tilo_process_services::time::Instant> {
        let host = self
            .in_process
            .as_ref()
            .and_then(|running| running.host.wakes_in())
            .and_then(|wait| tilo_process_services::time::now().checked_add(wait));
        [
            host,
            self.content().next_wake_deadline(),
            self.recovery_deadline(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn serve_deadline(&mut self, now: Instant) -> bool {
        let expired = self.expire_recovery(now);
        self.content_mut().serve_deadline(now) || expired
    }

    fn take_structure_dirty(&mut self) -> bool {
        match &mut self.connected {
            Some(connected) => Widget::take_structure_dirty(&mut connected.view),
            None => self.waiting.take_structure_dirty(),
        }
    }

    fn take_structure_change(&mut self) -> ui::widget::StructureChange {
        match &mut self.connected {
            Some(connected) => Widget::take_structure_change(&mut connected.view),
            None => self.waiting.take_structure_change(),
        }
    }
}

#[cfg(test)]
mod picker_tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use tilo_dialogs::portal::{
        LaunchChannel, LaunchOutcome, LaunchRequest, MultiChannel, MultiOutcome, OpenFileChannel,
        OpenFileOutcome, PickRequest, PortalChannel, PortalOutcome,
    };

    use tilo_app_window::window::PagePicker;

    use super::SessionPicker;

    #[cfg(target_os = "linux")]
    #[test]
    fn a_bound_picker_follows_the_apps_windows_but_never_a_visitor() {
        use super::{PagePickers, Picker};

        let picker: Picker = Arc::new(SessionPicker(tilo_dialogs::unavailable_picker()));
        let bound = PagePickers::Bound(Arc::clone(&picker));
        for instance in [1, 2] {
            let own = bound.for_window(Some(instance), false).unwrap();
            assert!(Arc::ptr_eq(&own, &picker));
            assert!(bound.for_window(Some(instance), true).is_none());
        }
        assert!(bound.for_window(None, false).is_none());

        // A host running multiple apps only received the chooser for one instance.
        let host = PagePickers::Instances(std::sync::Mutex::new(std::collections::HashMap::from(
            [(1, picker)],
        )));
        assert!(host.for_window(Some(1), false).is_some());
        assert!(host.for_window(Some(1), true).is_none());
        assert!(host.for_window(Some(2), false).is_none());
    }

    /// A chooser answering what the test says the person chose.
    struct Picks {
        one: Option<PathBuf>,
        many: Vec<PathBuf>,
    }

    impl tilo_dialogs::FilePicker for Picks {
        fn pick(&self, _request: PickRequest) -> PortalChannel {
            let (answers, channel) = std::sync::mpsc::channel();
            let outcome = match &self.one {
                Some(path) => PortalOutcome::Opened(path.clone()),
                None => PortalOutcome::Cancelled,
            };
            let _ = answers.send(outcome);
            channel
        }

        fn pick_multiple(&self, _request: PickRequest) -> MultiChannel {
            let (answers, channel) = std::sync::mpsc::channel();
            let outcome = if self.many.is_empty() {
                MultiOutcome::Cancelled
            } else {
                MultiOutcome::Selected(self.many.clone())
            };
            let _ = answers.send(outcome);
            channel
        }

        fn open_handle(&self, _request: PickRequest) -> OpenFileChannel {
            let (answers, channel) = std::sync::mpsc::channel();
            let _ = answers.send(OpenFileOutcome::Cancelled);
            channel
        }

        fn launch(&self, _request: LaunchRequest) -> LaunchChannel {
            let (answers, channel) = std::sync::mpsc::channel();
            let _ = answers.send(LaunchOutcome::Opened);
            channel
        }
    }

    /// The session's chooser, as a page's input asks it: the person's exact paths, several of
    /// them for a multiple input, and none when they cancelled.
    #[test]
    fn the_sessions_picker_answers_the_pages_files() {
        let one = PathBuf::from("/home/ada/picture.png");
        let picker = SessionPicker(Arc::new(Picks {
            one: Some(one.clone()),
            many: Vec::new(),
        }));
        let files = |several, folder| tilo_app_window::window::PageFiles {
            title: "Upload".to_owned(),
            several,
            folder,
            accept: vec!["image/png".to_owned()],
        };
        assert_eq!(picker.pick(&files(false, false)), ["/home/ada/picture.png"]);
        assert_eq!(picker.pick(&files(false, true)), ["/home/ada/picture.png"]);

        let two = PathBuf::from("/home/ada/second.png");
        let picker = SessionPicker(Arc::new(Picks {
            one: None,
            many: vec![one, two],
        }));
        assert_eq!(
            picker.pick(&files(true, false)),
            ["/home/ada/picture.png", "/home/ada/second.png"]
        );

        let cancelled = SessionPicker(Arc::new(Picks {
            one: None,
            many: Vec::new(),
        }));
        assert!(
            cancelled.pick(&files(false, false)).is_empty(),
            "a cancelled chooser answers no paths"
        );
    }
}

#[cfg(all(test, unix))]
mod download_tests {
    use std::fs::File;
    use std::io::Write as _;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use super::SessionPicker;
    use tilo_app_window::window::PagePicker as _;
    use tilo_dialogs::chooser_service::{
        Asked, Caller, Choice, Granted, Grants, Opens, Person, Question, Serving, pair,
    };
    use tilo_dialogs::portal::PickCancellation;

    const REFERENCE: &str = "/run/tilo/chosen/records/report/renamed.pdf";

    /// The person chooses a different name. The real chooser service hands the descriptor
    /// over and checks the grant again when the page finishes writing.
    struct Save {
        file: Granted,
        cancel: bool,
        revoked: bool,
    }

    impl Person for Save {
        fn choose(
            &self,
            caller: &Caller,
            _handle: String,
            question: &Question,
        ) -> Result<Vec<PathBuf>, Asked> {
            if self.cancel {
                return Err(Asked::Cancelled);
            }
            if caller.app != "so.tilo.browser"
                || question.choice() != Choice::Save
                || question.current_name.as_deref() != Some("report.pdf")
                || question.title.contains("report.pdf")
            {
                return Err(Asked::Failed);
            }
            Ok(vec![self.file.host.clone()])
        }
    }

    impl Grants for Save {
        fn grant(&self, _: &Caller, _: &Path, _: Choice) -> Result<Granted, String> {
            Ok(self.file.clone())
        }

        fn document(&self, _: &Caller, reference: &Path) -> Option<Granted> {
            (!self.revoked && reference == self.file.reference).then(|| self.file.clone())
        }
    }

    impl Opens for Save {
        fn open(&self, _: &str, _: &str) -> Result<Option<()>, String> {
            Ok(None)
        }
    }

    impl Save {
        fn to(path: &Path) -> Self {
            Self {
                file: Granted {
                    host: path.to_owned(),
                    name: "renamed.pdf".to_owned(),
                    reference: REFERENCE.into(),
                    choice: Choice::Save,
                    save_sibling: Some(".pending".into()),
                },
                cancel: false,
                revoked: false,
            }
        }

        fn picker(self) -> std::io::Result<SessionPicker> {
            let host = Arc::new(self);
            let serving = Serving {
                person: Some(host.clone()),
                grants: host.clone(),
                opens: host,
            };
            let link = pair(serving, "so.tilo.browser", "workspace")?;
            tilo_dialogs::shell::picker(link, tilo_dialogs::unavailable_picker()).map(SessionPicker)
        }
    }

    #[test]
    fn an_approved_download_replaces_only_the_chosen_file_and_returns_its_reference() {
        let folder = tempfile::tempdir().unwrap();
        let chosen = folder.path().join("renamed.pdf");
        std::fs::write(&chosen, "old").unwrap();
        let mut source = tempfile::tempfile().unwrap();
        let bytes = b"%PDF-1.7\n".repeat(16_384);
        source.write_all(&bytes).unwrap();
        let saved = Save::to(&chosen)
            .picker()
            .unwrap()
            .save_download("folder/report.pdf", source, &PickCancellation::default())
            .unwrap();
        assert_eq!(saved, Some(("renamed.pdf".into(), REFERENCE.into())));
        assert_eq!(std::fs::read(&chosen).unwrap(), bytes);
    }

    #[test]
    fn cancelling_or_failing_a_download_never_commits_the_staged_file() {
        let folder = tempfile::tempdir().unwrap();
        let chosen = folder.path().join("renamed.pdf");
        std::fs::write(&chosen, "old").unwrap();
        let try_save = |save: Save, source| {
            save.picker()
                .unwrap()
                .save_download("report.pdf", source, &PickCancellation::default())
        };
        let gone = PickCancellation::default();
        gone.cancel();
        assert_eq!(
            Save::to(&chosen).picker().unwrap().save_download(
                "report.pdf",
                tempfile::tempfile().unwrap(),
                &gone,
            ),
            Ok(None)
        );
        let mut cancelled = Save::to(&chosen);
        cancelled.cancel = true;
        assert_eq!(try_save(cancelled, tempfile::tempfile().unwrap()), Ok(None));
        let unreadable = File::create(folder.path().join("write-only")).unwrap();
        assert!(try_save(Save::to(&chosen), unreadable).is_err());
        let mut revoked = Save::to(&chosen);
        revoked.revoked = true;
        assert!(try_save(revoked, tempfile::tempfile().unwrap()).is_err());
        let mut unconfined = Save::to(&chosen);
        unconfined.file.reference = chosen.clone();
        assert!(try_save(unconfined, tempfile::tempfile().unwrap()).is_err());
        assert_eq!(std::fs::read(&chosen).unwrap(), b"old");
    }
}

#[cfg(all(test, unix))]
mod watching_tests {
    use super::HostedWindow;

    /// A window whose instance hung up before it sent a view stops waiting for one, and says the
    /// app could not be opened: a page would otherwise wait for a view that never comes.
    #[test]
    fn a_window_whose_instance_hung_up_stops_waiting_and_says_so() {
        let (window_end, instance_end) = crate::patch_pair().expect("a patch connection");
        let mut window = HostedWindow::over(window_end);
        drop(instance_end);
        assert!(window.wait_for_app(), "the window watches its connection");
        assert!(
            !ui::widget::AwaitsContent::awaits_content(&window),
            "the window waits for no view once its instance is gone"
        );
    }
}

#[cfg(test)]
mod frame_tests {
    use tilo_render_protocol::patch::{self, Level, ToUi};

    use super::HostedWindow;

    /// A view the instance sent is a frame the window owes now, until one draws it: a host draws
    /// the change at once, not the view from before it, and never waits for a deadline to.
    #[test]
    fn a_view_the_instance_sent_is_a_frame_owed_until_one_places_it() {
        let (app, window) = crate::patch_pair().expect("a patch pair");
        let mut window = HostedWindow::over(window);
        let batch = patch::encode_batch(&[ToUi::Open {
            level: Level::Root,
            target: patch::ResourceRef {
                id: "root".to_owned(),
                ty: "test.Board".to_owned(),
            },
            tree: patch::Node::empty("ui.Text", "text"),
            front: None,
            capture_protected: false,
        }])
        .expect("encodes");
        let (mut instance, _watched) = crate::patch_transport(app).expect("a transport");
        instance.send(batch).expect("sends");
        // The window's pass takes in what the instance sent; no frame placed it yet.
        let model = automerge::AutoCommit::new();
        ui::widget::Widget::sync(&mut window, &model, &automerge::ROOT);
        assert!(
            ui::widget::Widget::needs_redraw(&window),
            "the window owes the frame that draws what its instance sent"
        );
        assert!(
            !ui::widget::Widget::has_pending_visual_work(&window),
            "what the instance sent is drawn now, not work a deadline completes"
        );
    }
}

#[cfg(all(test, unix))]
mod move_tests {
    #![allow(clippy::expect_used, reason = "a test's expect is its assertion")]

    use tilo_render_protocol::patch::{
        self, Binding, Event, Level, Node, ResourceRef, ToApp, ToUi, Transport, Value,
    };

    use super::HostedWindow;

    /// The window link hands the window of `instance` a patch connection, as the shell does when
    /// the instance starts in a process: the end that process speaks over.
    fn hand_patch(instance: u64) -> Box<dyn Transport> {
        let (app, window) = tilo_render_protocol::channel::Channel::pair().expect("a pair");
        let handed = window
            .as_fd()
            .try_clone_to_owned()
            .expect("the window's end");
        drop(window);
        ui::window_link::patch_arrived(instance, handed, None);
        crate::patch_transport(app).expect("a transport").0
    }

    #[test]
    fn page_recovery_close_releases_only_this_windows_undelivered_patch() {
        let instance = 0x7e57_3011;
        let sibling = 0x7e57_3012;
        let window = HostedWindow::new(Some(instance));
        let mut other = HostedWindow::new(Some(sibling));
        let mut abandoned = hand_patch(instance);
        let mut retained = hand_patch(sibling);
        drop(window);
        assert_eq!(
            abandoned.recv(),
            Err(tilo_render_protocol::WireError::Closed)
        );
        assert_eq!(retained.recv(), Ok(None));
        assert!(other.connect(), "only the sibling still has its connection");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn page_recovery_confirms_only_the_accepted_connection_once() {
        use std::io::Read as _;
        use std::os::unix::net::UnixStream;
        let (host, end) = crate::patch_pair().expect("patch pair");
        let mut window = HostedWindow::over(end);
        let (abandoned, mut first) = UnixStream::pair().expect("first proposal");
        let candidate = window.connected.as_mut().expect("candidate");
        candidate.accepted = Some(abandoned.into());
        // Closing a provisional window is never an acceptance.
        drop(window);
        drop(host);
        first.set_nonblocking(true).expect("nonblocking");
        assert_eq!(first.read(&mut [0; 1]).expect("unconfirmed EOF"), 0);

        let (_host, end) = crate::patch_pair().expect("new patch pair");
        let mut window = HostedWindow::over(end);
        let (accepted, mut shell) = UnixStream::pair().expect("new proposal");
        shell.set_nonblocking(true).expect("nonblocking");
        let candidate = window.connected.as_mut().expect("candidate");
        candidate.accepted = Some(accepted.into());
        candidate.flush();
        assert_eq!(
            shell
                .read(&mut [0; 1])
                .expect_err("still provisional")
                .kind(),
            std::io::ErrorKind::WouldBlock
        );
        candidate.page_resumed();
        candidate.page_resumed();
        let mut answer = Vec::new();
        shell.read_to_end(&mut answer).expect("one byte then EOF");
        assert_eq!(answer, [1]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn page_recovery_ordinary_frames_discard_buffered_messages_on_hangup() {
        let (host, window) = crate::patch_pair().expect("a pair");
        let mut host = patch::unix::ChannelTransport::new(host).expect("a transport");
        let mut window = HostedWindow::over(window);
        let connected = window.connected.as_mut().expect("connected");
        let watch = connected.watch.as_ref().expect("watching");
        watch.watch_page(&mut connected.view);
        host.send(patch::encode_batch(&note_page()).expect("a patch"))
            .expect("sent");
        assert!(!watch.peer_closed());
        drop(host);
        assert!(watch.peer_closed());
        let model = automerge::AutoCommit::new();
        ui::widget::Widget::sync(&mut window, &model, &automerge::ROOT);
        let _ = ui::widget::Widget::update(&mut window, &model, &automerge::ROOT);
        let view = window.view().expect("the window stayed open");
        assert!(view.root_target().is_none(), "the old patch did not run");
        assert!(view.failed().is_some());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn page_recovery_uses_the_old_peers_last_wake_even_on_sync_alone() {
        use std::io::Read as _;
        use std::os::unix::net::UnixStream;

        let model = automerge::AutoCommit::new();
        for (instance, sync_only) in [(0x7e57_3013, true), (0x7e57_3014, false)] {
            let mut old = hand_patch(instance);
            let mut window = HostedWindow::new(Some(instance));
            let shown = window.connected.as_mut().expect("old view");
            shown
                .watch
                .as_ref()
                .expect("watch")
                .watch_page(&mut shown.view);

            let mut replacement = hand_patch(instance);
            assert!(window.connect());
            let (accepted, mut shell) = UnixStream::pair().expect("confirmation pair");
            shell.set_nonblocking(true).expect("nonblocking");
            // A provisional stream without a verified page must be refused.
            // Its refusal is visible only if the old peer has already retired.
            let (pending, _) = window.arriving.as_mut().expect("waiting proposal");
            pending.accepted = Some(accepted.into());
            send(&mut replacement, &note_page());
            send(&mut old, &note_page());
            drop(old);

            if sync_only {
                ui::widget::Widget::sync(&mut window, &model, &automerge::ROOT);
            } else {
                assert!(ui::widget::Widget::update(
                    &mut window,
                    &model,
                    &automerge::ROOT
                ));
            }
            assert!(window.arriving.is_none(), "no second wake is needed");
            let shown = window.view().expect("original window");
            assert!(shown.root_target().is_none(), "neither command ran");
            let refused = tilo_app_window::i18n::t("tilolang-page-reopen");
            assert_eq!(shown.failed(), Some(refused.as_str()));
            assert_eq!(shell.read(&mut [0; 1]).expect("unconfirmed EOF"), 0);
            assert!(ui::widget::Widget::needs_redraw(&window));
        }
    }

    #[test]
    fn sync_leaves_an_ordinary_move_for_update() {
        let instance = 0x7e57_3015;
        let _old = hand_patch(instance);
        let mut window = HostedWindow::new(Some(instance));
        let mut moved = hand_patch(instance);
        assert!(window.connect());
        send(&mut moved, &note_page());
        let model = automerge::AutoCommit::new();
        ui::widget::Widget::sync(&mut window, &model, &automerge::ROOT);
        assert!(window.arriving.is_some());
        assert!(window.view().expect("old view").root_target().is_none());
        assert!(ui::widget::Widget::update(
            &mut window,
            &model,
            &automerge::ROOT
        ));
        assert!(window.arriving.is_none());
        assert!(window.view().expect("new view").root_target().is_some());
    }

    /// A note's title and text, bound to its fields, under an Add that presses the app.
    fn note_page() -> Vec<ToUi> {
        page_for("doc/notes:a")
    }

    fn page_for(id: &str) -> Vec<ToUi> {
        let field = |key: &str| {
            let mut input = Node::empty("ui.TextInput", key);
            input.binding = Some(Binding {
                field: Some((id.to_owned(), key.to_owned())),
                kind: Some("notes.Note".to_owned()),
                name: key.to_owned(),
            });
            input
        };
        let mut add = Node::empty("ui.Button", "add");
        add.props.insert("label".to_owned(), Value::text("Add"));
        add.events.insert("press".to_owned(), Event::default());
        let mut page = Node::empty("stack", "page");
        page.children = vec![add, field("title"), field("text")];
        let bound = |key: &str| ToUi::Bound {
            level: Level::Root,
            key: key.to_owned(),
            value: Value::text(""),
            acked: 0,
        };
        vec![
            ToUi::Open {
                level: Level::Root,
                target: ResourceRef {
                    id: id.to_owned(),
                    ty: "notes.Note".to_owned(),
                },
                tree: page,
                front: None,
                capture_protected: false,
            },
            bound("title"),
            bound("text"),
        ]
    }

    fn send(instance: &mut Box<dyn Transport>, batch: &[ToUi]) {
        instance
            .send(patch::encode_batch(batch).expect("encodes"))
            .expect("sends");
    }

    /// What the process heard from the window since it last looked.
    fn heard(instance: &mut Box<dyn Transport>) -> Vec<ToApp> {
        let mut heard = Vec::new();
        while let Ok(Some(batch)) = instance.recv() {
            heard.extend(patch::decode_batch::<ToApp>(&batch).expect("a batch"));
        }
        heard
    }

    /// Each field's key and the words it took, in the order they went.
    fn typed_words(heard: &[ToApp]) -> Vec<(String, String)> {
        heard
            .iter()
            .filter_map(|message| match message {
                ToApp::Splice { key, insert, .. }
                | ToApp::Edit {
                    key, text: insert, ..
                } => Some((key.clone(), insert.clone())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn launched_redraw() {
        use tilo_app_window::reconcile::UiEvent;
        let mut counts = Vec::new();
        for instance in 0x7e57_3030..=0x7e57_3033 {
            let mut app = hand_patch(instance);
            let mut page = note_page();
            for message in &mut page {
                if let ToUi::Open { tree, .. } = message {
                    tree.children.push(Node::empty("ui.Text", "status"));
                }
            }
            let mut detail = page_for("doc/notes:b");
            for message in &mut detail {
                if let ToUi::Open { level, .. } | ToUi::Bound { level, .. } = message {
                    *level = Level::Detail;
                }
            }
            page.extend(detail);
            send(&mut app, &page);
            let mut hosted = HostedWindow::new(Some(instance));
            let view = hosted.view_mut().expect("connected");
            view.receive();
            let shell = view.composed().expect("shell");
            assert!(shell.events.contains_key("back"));
            let next = ResourceRef {
                id: "doc/notes:c".into(),
                ty: "notes.Note".into(),
            };
            view.act(match instance {
                0x7e57_3030 => UiEvent::Fire(shell.key.clone(), "back".into(), None, None),
                0x7e57_3031 => UiEvent::Open(next.clone()),
                _ => UiEvent::OpenReference(next.id.clone()),
            });
            for status in ["First", "Second", "Third"] {
                send(
                    &mut app,
                    &[ToUi::Patch {
                        level: Level::Root,
                        patches: vec![patch::Patch::SetProp {
                            path: vec!["status".into()],
                            name: "value".into(),
                            value: Some(Value::text(status)),
                        }],
                    }],
                );
            }
            if instance == 0x7e57_3033 {
                send(
                    &mut app,
                    &[ToUi::Patch {
                        level: Level::Root,
                        patches: vec![patch::Patch::SetEvent {
                            path: vec!["add".into()],
                            event: "press".into(),
                            action: None,
                        }],
                    }],
                );
            }
            let mut driver = launch_hosted(hosted);
            frames(&mut driver);
            frames(&mut driver);
            let sent = heard(&mut app);
            let mut navigation = Vec::new();
            for message in sent {
                match message {
                    ToApp::Back => navigation.push("back"),
                    ToApp::Open { resource } => {
                        assert_eq!(resource, next);
                        navigation.push("open");
                    }
                    ToApp::OpenReference { reference } => {
                        assert_eq!(reference, next.id);
                        navigation.push("reference");
                    }
                    ToApp::Resend => panic!("redraw rejected"),
                    _ => {}
                }
            }
            counts.push(navigation);
        }
        assert_eq!(
            counts,
            [vec!["back"], vec!["open"], vec!["reference"], vec![]]
        );
    }

    fn launch_hosted(mut hosted: HostedWindow) -> ui::headless::Driver {
        let mount = crate::window::mount::mount();
        let folder = tempfile::tempdir().expect("scratch");
        let plan = ui::mount::WindowPlan::new(
            ui::application::MountIdentity::capture(mount.app_id(), "garden".into(), 7),
            ui::storage::AppFiles::at(ui::storage::AppPaths::under(
                folder.path().to_owned(),
                mount.app_id(),
            )),
            None,
            ui::mount::RunMode::Capture,
            Vec::new(),
            Vec::new(),
            &[],
            None,
            None,
        );
        hosted.present_saves(plan.cx(mount).saves());
        let root = ui::framework::launch_root(&plan.cx(mount), Box::new(hosted));
        ui::headless::Driver::new(ui::State::new(), root, (960, 720))
    }

    #[test]
    fn launched_close() {
        use ui::component_lifecycle::{
            checkpoint_components, on_window_close_requested, take_window_close_intent,
        };
        use ui::widget::WindowCloseAdmission::{Allow, Defer};
        let mut app = hand_patch(0x7e57_3021);
        send(&mut app, &note_page());
        let mut hosted = HostedWindow::new(Some(0x7e57_3021));
        // The launched root syncs incoming frames before flushing the old
        // controls. A different document now occupies the same field keys.
        let view = hosted.view_mut().expect("connected");
        view.receive();
        let old = view.root_target().expect("original").clone();
        view.act(tilo_app_window::reconcile::UiEvent::Open(old));
        send(&mut app, &page_for("doc/notes:b"));
        let mut driver = launch_hosted(hosted);
        frames(&mut driver);
        assert!(matches!(
            on_window_close_requested(driver.root_widget_mut()),
            Allow
        ));
        assert!(
            !heard(&mut app)
                .iter()
                .any(|m| matches!(m, ToApp::Open { .. }))
        );
        driver.click_named("title").expect("title");
        driver.type_text("Pear");
        frames(&mut driver);
        assert!(!typed_words(&heard(&mut app)).is_empty());
        for _ in 0..2 {
            assert!(matches!(
                on_window_close_requested(driver.root_widget_mut()),
                Defer
            ));
            frames(&mut driver);
            assert!(driver.a11y_node_named("Discard local edits").is_some());
            driver.key("Escape");
            frames(&mut driver);
            assert!(driver.a11y_node_named("Discard local edits").is_none());
            assert!(!take_window_close_intent(driver.root_widget_mut()));
        }
        assert!(matches!(
            on_window_close_requested(driver.root_widget_mut()),
            Defer
        ));
        frames(&mut driver);
        let id = driver
            .a11y_node_named("Discard local edits")
            .expect("offer");
        driver
            .perform_a11y_action(id, &tilo_ui_base::a11y::Action::Activate)
            .expect("discard");
        frames(&mut driver);
        let root = driver.root_widget_mut();
        assert!(take_window_close_intent(root));
        assert!(matches!(on_window_close_requested(root), Allow));
        assert!(checkpoint_components(root).is_empty());
        assert!(!take_window_close_intent(root));
        assert!(typed_words(&heard(&mut app)).is_empty());
    }

    fn frames(window: &mut ui::headless::Driver) {
        for _ in 0..6 {
            let _ = window.poll_frame();
        }
    }

    #[test]
    fn a_late_first_view_learns_the_phone_width_before_any_input() {
        let instance = 0x7e57_3016;
        let mut app = hand_patch(instance);
        let mut window = ui::headless::Driver::new(
            ui::State::new(),
            Box::new(HostedWindow::new(Some(instance))),
            (390, 844),
        );
        frames(&mut window);
        send(&mut app, &note_page());
        window.relayout_at((390, 844)).expect("first view");
        assert!(heard(&mut app).iter().any(|message| matches!(
            message,
            ToApp::Space { level: Level::Root, key, width, rem, .. }
                if key.is_empty() && (width * rem - 390.0).abs() < 1.0
        )));
    }

    /// What the person typed after a press that the process the window's instance ran in never
    /// answered goes on in the window once the instance shows from the process it moved to: in
    /// the order it was typed, there only, and once.
    #[test]
    fn keys_held_for_an_answer_land_in_the_process_the_instance_moved_to() {
        let instance = 0x7e57_3001;
        let mut first = hand_patch(instance);
        send(&mut first, &note_page());
        let mut window = ui::headless::Driver::new(
            ui::State::new(),
            Box::new(HostedWindow::new(Some(instance))),
            (1280, 800),
        );
        frames(&mut window);
        window.click_named("add").expect("Add stands");
        frames(&mut window);
        let fired = heard(&mut first)
            .into_iter()
            .filter(|message| matches!(message, ToApp::Fire { .. }))
            .count();
        assert_eq!(fired, 1, "the press goes to the first process");
        window.type_text("a");
        window.key("Tab");
        window.type_text("b");
        frames(&mut window);
        assert_eq!(
            typed_words(&heard(&mut first)),
            [],
            "what was typed waits for the answer"
        );
        // The instance moves: the process it moved to shows the note, the keyboard in its title.
        let mut moved = hand_patch(instance);
        let mut page = note_page();
        page.push(ToUi::Focus {
            key: Some("title".to_owned()),
        });
        send(&mut moved, &page);
        frames(&mut window);
        assert_eq!(
            typed_words(&heard(&mut moved)),
            [
                ("title".to_owned(), "a".to_owned()),
                ("text".to_owned(), "b".to_owned())
            ],
            "the letter before Tab is the title's, the one after it the text's, each once"
        );
        assert_eq!(
            typed_words(&heard(&mut first)),
            [],
            "the process the instance left heard none of it"
        );
    }
}
