//! The render broker: which workspace's render service draws which app, and keeping those
//! services alive. The session serves it; the daemon serves it when no session does (an app's
//! window on another desktop's display), so an app draws through it the same way everywhere.
//!
//! The launcher writes each app's id and workspace before the app holds the broker's connection
//! ([`tilo_render_protocol::broker`]); the broker reads that, never what the app says. The
//! person's private workspaces share one service and every other workspace gets its own, so an
//! app never shares a device, a cache or GPU memory with another workspace's apps. A workspace
//! that turns private keeps the service it draws on: its own shares a device with no other
//! workspace's apps, which is stricter than the private one, and a window that just opened must
//! not lose the channel it drew its first frame on.

use std::collections::{BTreeSet, HashMap};
use std::io;
use std::os::fd::{AsFd, AsRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::RENDER_NODE_ENV;
use crate::broker::{FromService, MODE, ToService};
use tilo_files::native::socket::SocketAcceptor;
use tilo_lock::MutexRecover as _;
use tilo_render_protocol::broker as wire;
use tilo_render_protocol::channel::Channel;

/// The service name of the person's private workspaces.
pub const PRIVATE: &str = "private";

/// How long a request waits for a starting service to be ready.
const READY_WAIT: Duration = Duration::from_secs(10);

/// A service that lived at least this long is not crash-looping.
const STABLE_AFTER: Duration = Duration::from_secs(30);

/// Most channels one app connection may hold open on the broker's books.
const MAX_CHANNELS_PER_APP: usize = 32;

/// Environment a service must not inherit: it talks to no display and no bus.
const STRIPPED_ENV: &[&str] = &[
    "WAYLAND_DISPLAY",
    "WAYLAND_SOCKET",
    "DISPLAY",
    "DBUS_SESSION_BUS_ADDRESS",
    "TILO_SVC_RENDER_FD",
    "TILO_RENDER_SOCKET",
];

/// Which service draws the apps of `workspace`, given the workspaces that draw privately: the
/// person's own when nobody else may read it, and one of its own otherwise.
#[must_use]
pub fn render_key(private: &BTreeSet<String>, workspace: Option<&str>) -> String {
    match workspace {
        // A workspace the broker does not know is nobody's private one.
        Some(workspace) if !private.contains(workspace) => format!("workspace:{workspace}"),
        // Launched outside any workspace: by the person, from their own session.
        _ => PRIVATE.to_owned(),
    }
}

/// Whether an app's channel moves to another service now that its workspace draws where `key`
/// says: out of the private service when the workspace gains another member, never into it. A
/// workspace that turns private keeps the service it draws on, which shares a device with no
/// other workspace's apps.
fn moves(current: &str, key: &str, workspace: Option<&str>) -> bool {
    key != current && !(key == PRIVATE && workspace.is_some())
}

/// Whether a broker answers at the socket the launcher connects apps to: a session's, or one
/// another process serves.
#[must_use]
pub fn served() -> bool {
    tilo_files::native::socket::connect(&tilo_paths::xdg::service_socket(wire::SERVICE)).is_ok()
}

/// The render node of the GPU the firmware brought the display up on (`boot_vga`), which a
/// desktop composites on unless told otherwise: what a broker serving another desktop's display
/// draws on, where no compositor of its own names a node. `None` when no GPU is the boot one.
#[must_use]
pub fn boot_render_node() -> Option<PathBuf> {
    boot_render_node_in(Path::new("/sys/class/drm"), Path::new("/dev/dri"))
}

fn boot_render_node_in(sys: &Path, dev: &Path) -> Option<PathBuf> {
    let mut nodes: Vec<String> = std::fs::read_dir(sys)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.starts_with("renderD"))
        .collect();
    nodes.sort();
    nodes
        .into_iter()
        .find(|name| {
            std::fs::read_to_string(sys.join(name).join("device/boot_vga"))
                .is_ok_and(|flag| flag.trim() == "1")
        })
        .map(|name| dev.join(name))
}

/// Whether a service has come up: `Some(Ok(device))` once ready,
/// `Some(Err(()))` if it failed, `None` while it starts; signalled when it
/// changes.
type Readiness = Arc<(Mutex<Option<Result<String, ()>>>, Condvar)>;

/// A running service.
struct Service {
    channel: Arc<Channel>,
    /// `Some(device)` once ready; `None` while it starts.
    ready: Readiness,
    child: std::process::Child,
}

impl Drop for Service {
    fn drop(&mut self) {
        // The watcher holds a second reference to the socket. Dropping our
        // reference alone would leave both ends waiting for one another.
        let _ = self.channel.shut_down();
        let pid = self.child.id();
        match bounded_command::wait_or_kill(&mut self.child, Duration::from_millis(250)) {
            Ok(Some(status)) if status.success() => {}
            Ok(Some(status)) => tracing::warn!(pid, %status, "render service exited"),
            Ok(None) => tracing::warn!(pid, "stopped an unresponsive render service"),
            Err(error) => tracing::warn!(pid, %error, "could not reap render service"),
        }
    }
}

/// Restart bookkeeping for one key.
#[derive(Default, Clone, Copy)]
struct Crashes {
    count: u32,
    last_start: Option<Instant>,
}

/// An app channel the broker handed out.
struct Live {
    key: String,
    workspace: Option<String>,
}

struct Inner {
    /// The workspaces whose apps draw in the private service, as last set ([`render_key`]): what
    /// an app connecting on its own thread is placed by.
    private: Mutex<BTreeSet<String>>,
    /// The render node of the GPU the display composites on: what every service opens.
    node: Option<PathBuf>,
    /// The program a service runs as, in its own mode.
    exe: PathBuf,
    stopped: AtomicBool,
    clients: Mutex<HashMap<RawFd, Arc<UnixStream>>>,
    services: Mutex<HashMap<String, Service>>,
    crashes: Mutex<HashMap<String, Crashes>>,
    live: Mutex<HashMap<u64, Live>>,
    next_connection: AtomicU64,
}

/// The broker; serves until dropped.
pub struct Broker {
    _acceptor: SocketAcceptor,
    inner: Arc<Inner>,
}

impl Drop for Broker {
    fn drop(&mut self) {
        // Registration checks this flag under each map's lock, so neither a
        // late connection nor the warm-up thread can restart a drained service.
        self.inner.stopped.store(true, Ordering::Release);
        for client in self.inner.clients.lock_recover().values() {
            let _ = client.shutdown(std::net::Shutdown::Both);
        }
        let services = std::mem::take(&mut *self.inner.services.lock_recover());
        // Let every workspace start exiting before we wait for any of them.
        for service in services.values() {
            let _ = service.channel.shut_down();
        }
        drop(services);
    }
}

impl Broker {
    /// Bind the broker's socket where the launcher connects apps to it
    /// ([`tilo_paths::xdg::service_socket`]) and start the private workspaces' service so the
    /// first app finds it warm.
    ///
    /// `private` are the workspaces nobody but the person may read ([`Broker::set_private`]).
    /// `node` is the render node of the GPU the display composites on; with none, a service
    /// draws in software, in a service of the same shape. `exe` is the program a service runs
    /// as, in its own mode ([`crate::dispatch`]).
    ///
    /// # Errors
    ///
    /// When the socket cannot be bound or the acceptor cannot start.
    #[allow(
        clippy::disallowed_methods,
        reason = "the broker accepts and serves on its own threads"
    )]
    pub fn start(
        private: BTreeSet<String>,
        node: Option<PathBuf>,
        exe: PathBuf,
    ) -> Result<Self, String> {
        tilo_files::native::private::directory(&tilo_paths::xdg::services_dir())
            .map_err(|error| format!("create render broker directory: {error}"))?;
        let path = tilo_paths::xdg::service_socket(wire::SERVICE);
        if path.exists() {
            std::fs::remove_file(&path)
                .map_err(|error| format!("remove stale render broker socket: {error}"))?;
        }
        let listener = tilo_files::native::socket::bind(&path)
            .map_err(|error| format!("bind render broker {}: {error}", path.display()))?;
        let inner = Arc::new(Inner {
            private: Mutex::new(private),
            node,
            exe,
            stopped: AtomicBool::new(false),
            clients: Mutex::default(),
            services: Mutex::default(),
            crashes: Mutex::default(),
            live: Mutex::default(),
            next_connection: AtomicU64::new(1),
        });
        let acceptor = Arc::clone(&inner);
        let listener =
            SocketAcceptor::spawn("tilo-render-accept", listener, move |listener, stopped| {
                for stream in listener.incoming() {
                    if stopped.load(Ordering::Acquire) {
                        break;
                    }
                    match stream {
                        Ok(stream) => {
                            let inner = Arc::clone(&acceptor);
                            if let Err(error) = std::thread::Builder::new()
                                .name("tilo-render-app".into())
                                .spawn(move || inner.serve_app(stream))
                            {
                                tracing::warn!(%error, "a render connection could not be served");
                            }
                        }
                        Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                        Err(error) => {
                            tracing::warn!(%error, "render broker accept failed");
                            std::thread::sleep(Duration::from_millis(100));
                        }
                    }
                }
            })
            .map_err(|error| format!("render broker: {error}"))?;
        let broker = Self {
            _acceptor: listener,
            inner,
        };
        // Warm before the first app asks: starting a service opens its device and builds every
        // vello pipeline, which the first app's first frame would otherwise wait on. A machine
        // that draws on the CPU builds them too, in its software adapter, and slower than a GPU
        // does: a cold service there held the first app's window for over a second.
        let warm = Arc::clone(&broker.inner);
        std::thread::Builder::new()
            .name("tilo-render-warm".into())
            .spawn(move || {
                if let Err(error) = warm.service(PRIVATE) {
                    tracing::warn!(%error, "the private workspaces' render service did not start");
                }
            })
            .map_err(|error| format!("render broker: {error}"))?;
        tracing::info!(path = %path.display(), "serving apps' render services");
        Ok(broker)
    }

    /// The workspaces nobody but the person may read are `private` now: move apps of a workspace
    /// that changed hands out of the private service, and close their channels to do it.
    ///
    /// A workspace that turns out private keeps the service it draws on: a service of its own
    /// shares a device with no other workspace's apps, which is stricter than the one private
    /// workspaces share, and a window that has just opened must not lose the channel it drew its
    /// first frame on because the workspace's membership settled a moment after it did. Only a
    /// workspace that gains another member moves, and it must: what it drew on the private
    /// service may not stay there, shared with the person's private workspaces.
    pub fn set_private(&self, private: BTreeSet<String>) {
        *self.inner.private.lock_recover() = private;
        let mut moved = Vec::new();
        {
            let mut live = self.inner.live.lock_recover();
            live.retain(|connection, channel| {
                let key = self.inner.key(channel.workspace.as_deref());
                if !moves(&channel.key, &key, channel.workspace.as_deref()) {
                    return true;
                }
                moved.push((*connection, channel.key.clone()));
                false
            });
        }
        let services = self.inner.services.lock_recover();
        for (connection, key) in moved {
            tracing::info!(
                connection,
                %key,
                "a workspace changed hands: its app renders elsewhere now"
            );
            if let Some(service) = services.get(&key) {
                let _ = service.channel.send(&ToService::Drop { connection }, &[]);
            }
        }
    }
}

impl Inner {
    /// Which service draws the apps of `workspace`, as the loop last decided.
    fn key(&self, workspace: Option<&str>) -> String {
        render_key(&self.private.lock_recover(), workspace)
    }

    /// Serve one app's broker connection: its handshake, then its requests.
    fn serve_app(self: &Arc<Self>, stream: UnixStream) {
        let stream = Arc::new(stream);
        let fd = stream.as_raw_fd();
        {
            let mut clients = self.clients.lock_recover();
            if self.stopped.load(Ordering::Acquire) {
                return;
            }
            clients.insert(fd, Arc::clone(&stream));
        }
        self.requests(&stream);
        self.clients.lock_recover().remove(&fd);
    }

    fn requests(self: &Arc<Self>, mut stream: &UnixStream) {
        if let Err(error) = stream.set_read_timeout(Some(Duration::from_secs(5))) {
            tracing::warn!(%error, "render broker: the handshake read has no timeout");
        }
        let handshake = match wire::read_handshake(&mut stream) {
            Ok(handshake) => handshake,
            Err(error) => {
                tracing::warn!(%error, "render broker: no handshake");
                return;
            }
        };
        if let Err(error) = stream.set_read_timeout(None) {
            tracing::warn!(%error, "render broker: the connection keeps its handshake timeout");
        }
        let mut mine: Vec<u64> = Vec::new();
        while matches!(wire::read_request(stream.as_fd()), Ok(true)) {
            mine.retain(|connection| self.live.lock_recover().contains_key(connection));
            let channel = if mine.len() >= MAX_CHANNELS_PER_APP {
                Err("too many windows".to_owned())
            } else {
                self.connect(&handshake)
            };
            match channel {
                Ok((connection, channel)) => {
                    mine.push(connection);
                    if wire::answer(stream.as_fd(), Some(&channel)).is_err() {
                        break;
                    }
                }
                Err(error) => {
                    tracing::warn!(app = %handshake.app_id, %error, "no render service for the app");
                    if wire::answer(stream.as_fd(), None).is_err() {
                        break;
                    }
                }
            }
        }
        let mut live = self.live.lock_recover();
        for connection in mine {
            live.remove(&connection);
        }
    }

    /// A channel to the service of the app's workspace. A workspace that already draws on a
    /// service of its own keeps it when it turns out private ([`Broker::set_private`]): its
    /// windows join each other there rather than one of them standing on another device.
    fn connect(self: &Arc<Self>, handshake: &wire::Handshake) -> Result<(u64, Channel), String> {
        let mut key = self.key(handshake.workspace_id.as_deref());
        if key == PRIVATE
            && let Some(workspace) = handshake.workspace_id.as_deref()
        {
            let own = format!("workspace:{workspace}");
            if self.services.lock_recover().contains_key(&own) {
                key = own;
            }
        }
        let service = self.service(&key)?;
        let (app, theirs) = Channel::pair().map_err(|error| error.to_string())?;
        let connection = self.next_connection.fetch_add(1, Ordering::Relaxed);
        service
            .send(
                &ToService::Connect {
                    connection,
                    app_id: handshake.app_id.clone(),
                    workspace: key.clone(),
                },
                &[theirs.as_fd()],
            )
            .map_err(|error| error.to_string())?;
        self.live.lock_recover().insert(
            connection,
            Live {
                key,
                workspace: handshake.workspace_id.clone(),
            },
        );
        Ok((connection, app))
    }

    /// The running, ready service for `key` , started if there is none.
    fn service(self: &Arc<Self>, key: &str) -> Result<Arc<Channel>, String> {
        let (channel, ready) = {
            let mut services = self.services.lock_recover();
            if self.stopped.load(Ordering::Acquire) {
                return Err("render broker stopped".into());
            }
            if let Some(service) = services.get(key) {
                (Arc::clone(&service.channel), Arc::clone(&service.ready))
            } else {
                let service = self.spawn(key)?;
                let found = (Arc::clone(&service.channel), Arc::clone(&service.ready));
                services.insert(key.to_owned(), service);
                found
            }
        };
        let (state, signal) = &*ready;
        let (state, timeout) = signal
            .wait_timeout_while(state.lock_recover(), READY_WAIT, |state| state.is_none())
            .map_err(|_| "render service state poisoned".to_owned())?;
        match &*state {
            Some(Ok(_)) => Ok(channel),
            Some(Err(())) => Err(format!("the {key} render service failed to start")),
            None if timeout.timed_out() => Err(format!("the {key} render service is not ready")),
            None => Err("render service state".to_owned()),
        }
    }

    /// Start the service for `key` , waiting out the backoff of one that keeps dying.
    #[allow(
        clippy::disallowed_methods,
        reason = "each service is watched by a thread of its own"
    )]
    fn spawn(self: &Arc<Self>, key: &str) -> Result<Service, String> {
        let delay = {
            let mut crashes = self.crashes.lock_recover();
            let record = crashes.entry(key.to_owned()).or_default();
            let delay = backoff(*record);
            record.last_start = Some(Instant::now());
            drop(crashes);
            delay
        };
        if !delay.is_zero() {
            tracing::warn!(
                %key,
                ?delay,
                "render service keeps dying; waiting before starting it again"
            );
            std::thread::sleep(delay);
        }
        let (ours, theirs) = Channel::pair().map_err(|error| error.to_string())?;
        let mut command = std::process::Command::new(&self.exe);
        command
            .arg(MODE)
            .env(
                RENDER_NODE_ENV,
                // Once the compositor gave its GPU up (`tilo_ui_base::gpu::recover`), a service started after
                // draws on the CPU too, instead of opening the dead GPU again.
                self.node
                    .clone()
                    .filter(|_| tilo_ui_base::gpu::software_fallback().is_none())
                    .map(PathBuf::into_os_string)
                    .unwrap_or_default(),
            )
            // The service's socket, as its stdin, which it moves to the one descriptor it keeps:
            // a descriptor placed anywhere else takes a `pre_exec` step, and that makes
            // `Command::spawn` `fork()` the compositor (`runtime_portal::launch_hold`).
            .stdin(std::process::Stdio::from(
                theirs
                    .as_fd()
                    .try_clone_to_owned()
                    .map_err(|error| error.to_string())?,
            ));
        for variable in STRIPPED_ENV {
            command.env_remove(variable);
        }
        let child = command
            .spawn()
            .map_err(|error| format!("start the {key} render service: {error}"))?;
        // The service's end goes with the command: only the service holds it from here.
        drop((command, theirs));
        tracing::info!(%key, pid = child.id(), "render service started");
        let channel = Arc::new(ours);
        let ready = Arc::new((Mutex::new(None), Condvar::new()));
        let watch = Watch {
            key: key.to_owned(),
            channel: Arc::clone(&channel),
            ready: Arc::clone(&ready),
            started: Instant::now(),
            broker: Arc::downgrade(self),
        };
        let service = Service {
            channel,
            ready,
            child,
        };
        std::thread::Builder::new()
            .name("tilo-render-watch".into())
            .spawn(move || watch.run())
            .map_err(|error| format!("watch the {key} render service: {error}"))?;
        Ok(service)
    }

    /// The service for `key` ended: forget it (if it is still the one on the books), so the next
    /// request starts another, and count the death if it died young.
    fn ended(&self, key: &str, channel: &Arc<Channel>, lived: Duration) {
        let mut services = self.services.lock_recover();
        if !services
            .get(key)
            .is_some_and(|service| Arc::ptr_eq(&service.channel, channel))
        {
            return;
        }
        let ended = services.remove(key);
        let mut crashes = self.crashes.lock_recover();
        let record = crashes.entry(key.to_owned()).or_default();
        record.count = if lived < STABLE_AFTER {
            record.count.saturating_add(1)
        } else {
            0
        };
        drop(crashes);
        self.live.lock_recover().retain(|_, live| live.key != key);
        drop(services);
        drop(ended);
    }
}

/// Watches one service: its ready message, then its end.
struct Watch {
    key: String,
    channel: Arc<Channel>,
    ready: Readiness,
    started: Instant,
    broker: std::sync::Weak<Inner>,
}

impl Watch {
    fn run(self) {
        loop {
            match self.channel.recv::<FromService>() {
                Ok(received) => {
                    let FromService::Ready { device, gpu } = received.message;
                    tracing::info!(key = %self.key, %device, gpu, "render service ready");
                    let (state, signal) = &*self.ready;
                    *state.lock_recover() = Some(Ok(device));
                    signal.notify_all();
                }
                Err(error) => {
                    tracing::debug!(key = %self.key, %error, "render service channel closed");
                    let (state, signal) = &*self.ready;
                    {
                        let mut state = state.lock_recover();
                        if state.is_none() {
                            *state = Some(Err(()));
                        }
                    }
                    signal.notify_all();
                    if let Some(broker) = self.broker.upgrade() {
                        broker.ended(&self.key, &self.channel, self.started.elapsed());
                    }
                    return;
                }
            }
        }
    }
}

/// How long to wait before starting a service again that last started at `record.last_start` and
/// died `record.count` times in a row young.
fn backoff(record: Crashes) -> Duration {
    match record.last_start {
        Some(started) if started.elapsed() < STABLE_AFTER => Duration::from_millis(
            100_u64.saturating_mul(1_u64.checked_shl(record.count.min(6)).unwrap_or(64)),
        )
        .min(Duration::from_secs(5)),
        _ => Duration::ZERO,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspaces_render_in_the_private_service_only_while_nobody_else_is_in_them() {
        let private: BTreeSet<String> = ["mine".to_owned()].into();
        assert_eq!(render_key(&private, Some("mine")), PRIVATE);
        assert_eq!(
            render_key(&private, None),
            PRIVATE,
            "a launch outside any workspace"
        );
        assert_eq!(
            render_key(&private, Some("elsewhere")),
            "workspace:elsewhere"
        );
        assert_eq!(
            render_key(&BTreeSet::new(), Some("mine")),
            "workspace:mine",
            "a broker that knows no private workspace gives each its own service"
        );
    }

    #[test]
    fn a_workspace_that_turns_private_keeps_the_service_it_draws_on() {
        assert!(
            !moves("workspace:mine", PRIVATE, Some("mine")),
            "a window that just opened keeps the channel it drew its first frame on"
        );
        assert!(
            moves(PRIVATE, "workspace:mine", Some("mine")),
            "a workspace that gains a member leaves the private service"
        );
        assert!(!moves("workspace:mine", "workspace:mine", Some("mine")));
        assert!(!moves(PRIVATE, PRIVATE, None));
    }

    #[test]
    fn a_service_that_keeps_dying_young_waits_longer_each_time() {
        let young = |count| Crashes {
            count,
            last_start: Some(Instant::now()),
        };
        assert_eq!(
            backoff(Crashes::default()),
            Duration::ZERO,
            "the first start"
        );
        assert!(backoff(young(1)) < backoff(young(3)));
        assert_eq!(backoff(young(30)), Duration::from_secs(5), "bounded");
    }

    #[test]
    fn the_boot_gpus_render_node_is_drawn_on() {
        let root = std::env::temp_dir().join(format!("tilo-boot-node-{}", std::process::id()));
        let sys = root.join("drm");
        for (node, boot) in [("renderD128", "1"), ("renderD129", "0")] {
            std::fs::create_dir_all(sys.join(node).join("device")).unwrap();
            std::fs::write(sys.join(node).join("device/boot_vga"), boot).unwrap();
        }
        std::fs::create_dir_all(sys.join("card0/device")).unwrap();
        std::fs::write(sys.join("card0/device/boot_vga"), "1").unwrap();
        assert_eq!(
            boot_render_node_in(&sys, Path::new("/dev/dri")),
            Some(PathBuf::from("/dev/dri/renderD128"))
        );
        std::fs::write(sys.join("renderD128/device/boot_vga"), "0").unwrap();
        assert_eq!(
            boot_render_node_in(&sys, Path::new("/dev/dri")),
            None,
            "no boot GPU"
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
