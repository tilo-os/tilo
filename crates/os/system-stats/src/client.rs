//! The app's side: one connection per process, many subscriptions on it.

use std::collections::HashMap;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, mpsc};

use crate::protocol::{
    Grants, Handoff, PROTOCOL, Refusal, Reply, Request, SERVICE, Snapshot, Storage, read_message,
    write_handoff, write_message,
};

pub type Notify = Box<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct SubscriptionState {
    latest: Mutex<Option<Snapshot>>,
    /// Signalled with `latest` held when a snapshot, a refusal or the end
    /// of the connection arrives.
    arrived: Condvar,
    refused: Mutex<Option<Refusal>>,
    notify: Option<Notify>,
}

impl SubscriptionState {
    fn wake(&self) {
        drop(lock(&self.latest));
        self.arrived.notify_all();
        if let Some(notify) = &self.notify {
            notify();
        }
    }
}

struct Inner {
    writer: Mutex<UnixStream>,
    subscriptions: Mutex<HashMap<u64, Arc<SubscriptionState>>>,
    pending: Mutex<HashMap<u64, mpsc::Sender<Reply>>>,
    next_id: AtomicU64,
    closed: AtomicBool,
    /// How long one request waits for its answer: a service that took the request and never
    /// answered is a failure the caller reads, not a wait that never ends.
    wait: std::time::Duration,
}

/// How long a request waits for its answer. Reading the machine's storage lists its block devices
/// first, which is given ten seconds of its own, so an answer that takes longer than this is one
/// that is not coming.
const CALL_WAIT: std::time::Duration = std::time::Duration::from_secs(20);

impl Drop for Inner {
    fn drop(&mut self) {
        // The reader thread holds a second descriptor of the socket; shut
        // the socket itself so both it and the service see the end.
        let _ = lock(&self.writer).shutdown(std::net::Shutdown::Both);
    }
}

#[derive(Clone)]
pub struct Client {
    inner: Arc<Inner>,
}

pub struct ClientSubscription {
    client: Client,
    id: u64,
    state: Arc<SubscriptionState>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl ClientSubscription {
    #[must_use]
    pub fn take(&self) -> Option<Snapshot> {
        lock(&self.state.latest).take()
    }

    /// Wait for the next snapshot; `None` when the subscription was refused
    /// or the connection ended instead. The service sends the first one at
    /// once, so a fresh subscription answers as fast as the kernel is read.
    #[must_use]
    pub fn wait(&self) -> Option<Snapshot> {
        let mut latest = lock(&self.state.latest);
        loop {
            if let Some(snapshot) = latest.take() {
                return Some(snapshot);
            }
            if self.client.is_closed() || lock(&self.state.refused).is_some() {
                return None;
            }
            latest = self
                .state
                .arrived
                .wait(latest)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Why the service refused this subscription, if it did.
    #[must_use]
    pub fn refusal(&self) -> Option<Refusal> {
        lock(&self.state.refused).clone()
    }

    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.client.is_closed()
    }

    #[must_use]
    pub fn client(&self) -> &Client {
        &self.client
    }
}

impl Drop for ClientSubscription {
    fn drop(&mut self) {
        lock(&self.client.inner.subscriptions).remove(&self.id);
        let _ = self.client.send(&Request::Unsubscribe {
            subscription: self.id,
        });
    }
}

impl Client {
    pub fn from_stream(stream: UnixStream) -> std::io::Result<Self> {
        Self::from_stream_waiting(stream, CALL_WAIT)
    }

    /// [`Self::from_stream`] with `wait` for a request's answer: the tests that prove a service
    /// which never answers is a failure rather than a wait that never ends ask with a short one.
    fn from_stream_waiting(stream: UnixStream, wait: std::time::Duration) -> std::io::Result<Self> {
        let mut reader = stream.try_clone()?;
        let client = Self {
            inner: Arc::new(Inner {
                writer: Mutex::new(stream),
                subscriptions: Mutex::new(HashMap::new()),
                pending: Mutex::new(HashMap::new()),
                next_id: AtomicU64::new(1),
                closed: AtomicBool::new(false),
                wait,
            }),
        };
        let inner = Arc::downgrade(&client.inner);
        std::thread::Builder::new()
            .name("tilo-system-stats-client".into())
            .spawn(move || {
                loop {
                    let reply = read_message::<_, Reply>(&mut reader);
                    let Some(inner) = inner.upgrade() else { break };
                    if let Ok(Some(reply)) = reply {
                        deliver(&inner, reply);
                    } else {
                        close(&inner);
                        break;
                    }
                }
            })?;
        Ok(client)
    }

    #[must_use]
    pub fn inherited() -> Option<Self> {
        let stream = take_inherited()?;
        Self::from_stream(stream).ok()
    }

    pub fn connect_unconfined(socket: &std::path::Path, app_id: &str) -> std::io::Result<Self> {
        Self::connect_unconfined_with(socket, app_id, Grants::IMAGE_DEFAULT)
    }

    /// The same connection, reading what `grants` names: the session's own service publishes one
    /// reading for the whole device, so it reads the command lines that belong with it.
    pub fn connect_unconfined_with(
        socket: &std::path::Path,
        app_id: &str,
        grants: Grants,
    ) -> std::io::Result<Self> {
        let mut stream = tilo_files::native::socket::connect(socket)?;
        write_handoff(
            &mut stream,
            &Handoff {
                protocol: PROTOCOL,
                app_id: app_id.to_owned(),
                workspace_id: None,
                grants,
                ceiling: Grants::ALL,
            },
        )?;
        Self::from_stream(stream)
    }

    /// This process's connection: the one installed for it, else the one
    /// its launcher handed it, else one dialled at `socket` when it runs
    /// unconfined. `None` when there is no service to reach.
    #[must_use]
    pub fn shared(
        socket: impl FnOnce() -> Option<std::path::PathBuf>,
        app_id: &str,
    ) -> Option<Self> {
        let current = lock(shared_slot())
            .as_ref()
            .filter(|client| !client.is_closed())
            .cloned();
        if current.is_some() {
            return current;
        }
        let client = Self::inherited().or_else(|| {
            if inherited_was_offered() {
                // Sandboxed: the launcher decided. Never dial past it.
                return None;
            }
            Self::connect_unconfined(&socket()?, app_id).ok()
        })?;
        *lock(shared_slot()) = Some(client.clone());
        Some(client)
    }

    pub fn install_shared(client: Self) {
        *lock(shared_slot()) = Some(client);
    }

    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.inner.closed.load(Ordering::Acquire)
    }

    fn next_id(&self) -> u64 {
        self.inner.next_id.fetch_add(1, Ordering::Relaxed)
    }

    fn send(&self, request: &Request) -> std::io::Result<()> {
        write_message(&mut *lock(&self.inner.writer), request)
    }

    /// Push a snapshot every `interval_ms`, with the process list when
    /// `processes`, calling `notify` as each arrives.
    #[must_use]
    pub fn subscribe(
        &self,
        interval_ms: u32,
        processes: bool,
        notify: Option<Notify>,
    ) -> ClientSubscription {
        let id = self.next_id();
        let state = Arc::new(SubscriptionState {
            notify,
            ..SubscriptionState::default()
        });
        lock(&self.inner.subscriptions).insert(id, Arc::clone(&state));
        if self
            .send(&Request::Subscribe {
                subscription: id,
                interval_ms,
                processes,
            })
            .is_err()
        {
            close(&self.inner);
        }
        ClientSubscription {
            client: self.clone(),
            id,
            state,
        }
    }

    /// Send `make(id)` and wait for its answer. Fails cleanly, never hangs: when the connection
    /// goes away the reader drops every waiter, and a service that keeps the connection open but
    /// answers nothing is a failure the caller reads once [`Inner::wait`] passes.
    fn call(&self, make: impl FnOnce(u64) -> Request) -> Result<Reply, Refusal> {
        let gone = || Refusal::Failed {
            detail: "the system information service is not running".into(),
        };
        if self.is_closed() {
            return Err(gone());
        }
        let id = self.next_id();
        let (tx, rx) = mpsc::channel();
        lock(&self.inner.pending).insert(id, tx);
        if self.send(&make(id)).is_err() {
            lock(&self.inner.pending).remove(&id);
            close(&self.inner);
            return Err(gone());
        }
        match rx.recv_timeout(self.inner.wait) {
            Ok(reply) => Ok(reply),
            // A request this waits on no longer has a waiter: a reply that still comes finds
            // none and is dropped, and the connection stays open for the others.
            Err(mpsc::RecvTimeoutError::Timeout) => {
                lock(&self.inner.pending).remove(&id);
                Err(Refusal::Failed {
                    detail: format!(
                        "the system information service did not answer within {}s",
                        self.inner.wait.as_secs()
                    ),
                })
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(gone()),
        }
    }

    pub fn end_process(&self, pid: u32, started_at: u64, force: bool) -> Result<u32, Refusal> {
        ended(self.call(|request| Request::EndProcess {
            request,
            pid,
            started_at,
            force,
        })?)
    }

    pub fn end_app(&self, app: &str, force: bool) -> Result<u32, Refusal> {
        ended(self.call(|request| Request::EndApp {
            request,
            app: app.to_owned(),
            force,
        })?)
    }

    /// The machine's storage: every block device, its partitions,
    /// filesystems and encryption, and each drive's health.
    pub fn storage(&self) -> Result<Storage, Refusal> {
        match self.call(|request| Request::Storage { request })? {
            Reply::Storage { storage, .. } => Ok(*storage),
            Reply::Refused { refusal, .. } => Err(refusal),
            _ => Err(Refusal::Failed {
                detail: "unexpected answer".into(),
            }),
        }
    }
}

fn ended(reply: Reply) -> Result<u32, Refusal> {
    match reply {
        Reply::Ended { ended, .. } => Ok(ended),
        Reply::Refused { refusal, .. } => Err(refusal),
        _ => Err(Refusal::Failed {
            detail: "unexpected answer".into(),
        }),
    }
}

fn deliver(inner: &Inner, reply: Reply) {
    match reply {
        Reply::Snapshot {
            subscription,
            snapshot,
        } => {
            let state = lock(&inner.subscriptions).get(&subscription).cloned();
            if let Some(state) = state {
                *lock(&state.latest) = Some(*snapshot);
                state.wake();
            }
        }
        Reply::SubscriptionRefused {
            subscription,
            refusal,
        } => {
            let state = lock(&inner.subscriptions).get(&subscription).cloned();
            if let Some(state) = state {
                *lock(&state.refused) = Some(refusal);
                state.wake();
            }
        }
        Reply::Grants { request, .. }
        | Reply::Ended { request, .. }
        | Reply::Refused { request, .. }
        | Reply::Storage { request, .. } => {
            let waiter = lock(&inner.pending).remove(&request);
            if let Some(waiter) = waiter {
                let _ = waiter.send(reply);
            }
        }
    }
}

fn close(inner: &Inner) {
    inner.closed.store(true, Ordering::Release);
    lock(&inner.pending).clear();
    let subscriptions: Vec<_> = lock(&inner.subscriptions).values().cloned().collect();
    for state in subscriptions {
        state.wake();
    }
}

fn shared_slot() -> &'static Mutex<Option<Client>> {
    static SHARED: OnceLock<Mutex<Option<Client>>> = OnceLock::new();
    SHARED.get_or_init(|| Mutex::new(None))
}

fn inherited_variable() -> String {
    format!("TILO_SVC_{}_FD", SERVICE.to_uppercase())
}

/// Whether the launcher ran this process: it says so in `TILO_APP_DIR`,
/// whether or not it handed a connection.
fn inherited_was_offered() -> bool {
    std::env::var_os("TILO_APP_DIR").is_some() || std::env::var_os(inherited_variable()).is_some()
}

fn take_inherited() -> Option<UnixStream> {
    static TAKEN: AtomicBool = AtomicBool::new(false);
    let fd: i32 = std::env::var(inherited_variable()).ok()?.parse().ok()?;
    if fd < 0 || TAKEN.swap(true, Ordering::AcqRel) {
        return None;
    }
    // SAFETY: F_GETFD neither reads nor changes the descriptor; it fails
    // with EBADF when the slot is empty.
    if unsafe { libc::fcntl(fd, libc::F_GETFD) } < 0 {
        return None;
    }
    // SAFETY: the launcher handed this slot to this process for this
    // service alone, and `TAKEN` makes this the only owner.
    Some(unsafe { std::os::fd::FromRawFd::from_raw_fd(fd) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;
    use std::time::{Duration, Instant};

    /// A service that takes a request and answers nothing is a failure the caller reads, not a
    /// wait that never ends: the machine's storage is refused within the wait it was given, and
    /// the connection stays open for the next call.
    #[test]
    fn a_request_the_service_never_answers_is_refused() {
        let (app, mut service) = UnixStream::pair().unwrap();
        let client = Client::from_stream_waiting(app, Duration::from_millis(150))
            .expect("a client on the pair");
        std::thread::spawn(move || {
            // Read the request, as a service stuck on a device read of its own does, and never
            // answer it.
            let mut buffer = [0u8; 4096];
            let _ = std::io::Read::read(&mut service, &mut buffer);
            std::thread::sleep(Duration::from_millis(600));
        });
        let began = Instant::now();
        let refusal = client
            .storage()
            .expect_err("a service that answers nothing is refused");
        assert!(
            began.elapsed() < Duration::from_secs(1),
            "the wait is bounded: {:?}",
            began.elapsed()
        );
        match refusal {
            Refusal::Failed { detail } => {
                assert!(detail.contains("did not answer"), "{detail}");
            }
            other => panic!("a missing answer is a failure: {other:?}"),
        }
        assert!(
            !client.is_closed(),
            "the connection stays open for the next call"
        );
    }
}
