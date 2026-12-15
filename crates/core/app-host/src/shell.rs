//! The person's shell as the daemon's dispatch serves it (`runtime_collab::wire::shell`).
//!
//! A connection that opens with [`runtime_collab::wire::shell::SHELL_MAGIC`] and the secret of a
//! link the daemon made ([`ShellLinks`]) is the shell that link was made for; a connection with
//! no such secret is refused before its first call, whatever account it runs as. An admitted
//! connection is answered from [`ShellServices`]: the device's own documents, read for the device
//! and written as it (the daemon signs and seals them with the device's key), every action through
//! the device's one dispatch as its person ([`ShellActions`]), and the workspaces' standing as
//! published resources ([`runtime_collab::wire::shell`]). The providers the shell serves are
//! registered with that dispatch for as long as its link lasts, and called on the same link.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use tilo_actions::remote::{ActionProvider, Caller, Pending};
use tilo_peer_state::workspace_documents::DeviceWrites;

use super::services::PublishedResources;

/// The app id the shell's published-resource reads are made as.
pub const SHELL_APP: &str = "so.tilo.shell";

/// The apps the system image ships that run as surfaces of the person's shell: a part's program,
/// which is named after the part it draws (`so.tilo.window-menu`). The daemon admits a session's
/// surface only for one of these or for an app of the image's catalogue, never one the session
/// named of its own.
pub const SURFACE_APPS: &[&str] = &["so.tilo.window-menu"];

/// Who an admitted shell connection acts as: the person the daemon made its link for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShellCaller {
    /// The person's root key.
    pub person: [u8; 32],
}

/// Who a shell link was made for, and the seat it is for, if any.
pub type ShellLink = (ShellCaller, Option<u64>);

/// What is told a seat whose shell link ended ([`ShellLinks::when_seat_ends`]).
pub type SeatEnding = Arc<dyn Fn(u64) + Send + Sync>;

/// The shell links the daemon made and no shell took yet: each a one-use secret the daemon
/// sends on a connection it opens itself, then hands to the shell it starts. And the hand-overs
/// to the device's tilolang processes a linked shell asked for ([`Self::processes`]), which the
/// shell then makes on the daemon's native endpoint ([`Self::hand_processes`]).
#[derive(Default)]
pub struct ShellLinks {
    shells: std::sync::Mutex<std::collections::HashMap<[u8; 32], ShellLink>>,
    processes: std::sync::Mutex<Vec<ProcessesSecret>>,
    /// The device's tilolang processes, once the daemon serves them: `None` where none can start.
    serving: std::sync::OnceLock<ShellProcesses>,
    /// The seats a shell link is admitted for now: a seat has one shell, and a second link for it
    /// is refused while the first stands.
    live: std::sync::Mutex<std::collections::HashSet<u64>>,
    /// Woken when a seat's link ends ([`Self::ended`]): what a wait for the seat to be free
    /// returns on, rather than look again and again.
    freed: std::sync::Condvar,
    /// What is told each seat whose shell link ended ([`Self::when_seat_ends`]): what the daemon
    /// ends with the session that served it.
    endings: std::sync::Mutex<Vec<SeatEnding>>,
    /// Which start of the daemon this is, as a shell's cursors name it: a cursor of another start
    /// reads nothing on from here.
    epoch: std::sync::OnceLock<u64>,
    /// The device's writes as every shell follows them ([`Self::writes`]).
    writes: std::sync::OnceLock<Arc<WritesLog>>,
}

impl ShellLinks {
    /// Which start of the daemon this is: what a shell's cursor of the writes and the standing
    /// names, so one from another start is never read on from.
    #[must_use]
    pub fn epoch(&self) -> u64 {
        *self.epoch.get_or_init(rand::random)
    }

    /// The device's writes as every shell link follows them, kept from the first follow on
    /// (`follow` subscribes to them) so a shell that links again reads on from where it was.
    #[must_use]
    pub fn writes(&self, follow: impl FnOnce() -> DocumentWrites) -> Arc<WritesLog> {
        Arc::clone(
            self.writes
                .get_or_init(|| WritesLog::start(self.epoch(), follow())),
        )
    }

    /// A new link's secret, admitting one connection as `caller`'s shell, for no seat in
    /// particular: what a test's link and a shell with no seat by it are made with.
    #[must_use]
    pub fn make(&self, caller: ShellCaller) -> [u8; 32] {
        self.make_for(caller, None)
    }

    /// A new link's secret, admitting one connection as `caller`'s shell for `seat`, whose one
    /// shell it is: while the seat has a live link, its next link is refused.
    #[must_use]
    pub fn make_for(&self, caller: ShellCaller, seat: Option<u64>) -> [u8; 32] {
        let secret: [u8; 32] = rand::random();
        lock(&self.shells).insert(secret, (caller, seat));
        secret
    }

    /// Let the link with `secret` be made no more: a link whose dispatch could not be reached
    /// never admits a connection, and is not kept waiting for one.
    pub fn forget(&self, secret: &[u8; 32]) {
        lock(&self.shells).remove(secret);
    }

    /// Who the link with `secret` was made for, without taking it: what a daemon asks to know
    /// whose link it is about to make.
    #[must_use]
    pub fn peek(&self, secret: &[u8; 32]) -> Option<ShellCaller> {
        lock(&self.shells).get(secret).map(|(caller, _)| *caller)
    }

    /// The seat the link with `secret` is made for, once the shell that takes it is known: the
    /// secret then admits one connection for that seat, which takes no other while it stands.
    /// `false` when no such secret waits.
    pub fn assign(&self, secret: &[u8; 32], seat: u64) -> bool {
        match lock(&self.shells).get_mut(secret) {
            Some((_, held)) => {
                *held = Some(seat);
                true
            }
            None => false,
        }
    }

    /// Who the link with `secret` was made for and the seat it is, once: a secret is taken by its
    /// first connection.
    #[must_use]
    pub fn take(&self, secret: &[u8; 32]) -> Option<ShellLink> {
        lock(&self.shells).remove(secret)
    }

    /// Whether the seat has a shell link standing now.
    #[must_use]
    pub fn live(&self, seat: u64) -> bool {
        lock(&self.live).contains(&seat)
    }

    /// Whether any seat has a shell link standing now: a Tilo session runs and draws the
    /// person's windows.
    #[must_use]
    pub fn any_live(&self) -> bool {
        !lock(&self.live).is_empty()
    }

    /// The seat's shell link began: `false` when one stands already, which is refused.
    #[must_use]
    pub fn began(&self, seat: u64) -> bool {
        lock(&self.live).insert(seat)
    }

    /// The seat's shell link ended: its seat takes a new one from now on.
    pub fn ended(&self, seat: u64) {
        lock(&self.live).remove(&seat);
        // What the session that ended was serving is told after its seat is free, so what it
        // names next starts rather than waits on it.
        let endings = lock(&self.endings).clone();
        for ending in endings {
            ending(seat);
        }
        self.freed.notify_all();
    }

    /// Tell `ending` each seat whose shell link ends, as the device's processes are told: what
    /// they served for that session ends with it.
    pub fn when_seat_ends(&self, ending: SeatEnding) {
        lock(&self.endings).push(ending);
    }

    /// Whether the seat's link ended within `within`: waited for by a shell that takes the seat
    /// after the one before it ended, which the daemon learns of a moment after that shell does.
    #[must_use]
    #[expect(
        clippy::significant_drop_tightening,
        reason = "the seat's lock is held across the wait it guards, and the wait takes it"
    )]
    pub fn wait_until_free(&self, seat: u64, within: std::time::Duration) -> bool {
        let live = lock(&self.live);
        let (live, _) = self
            .freed
            .wait_timeout_while(live, within, |live| live.contains(&seat))
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        !live.contains(&seat)
    }

    /// Hand the shells' instances to `processes` from now on: the device's tilolang processes,
    /// served once.
    pub fn serve_processes(&self, processes: ShellProcesses) {
        let _ = self.serving.set(processes);
    }

    /// Whether the device's tilolang processes are served here.
    #[must_use]
    pub fn serves_processes(&self) -> bool {
        self.serving.get().is_some()
    }

    /// A secret admitting one hand-over to the device's tilolang processes for `seat`: what a
    /// linked shell is answered when it asks to hand them an instance. Its account is the one of
    /// the seat the shell's link was made for, which the kernel named when the link was asked
    /// for; the secret admits that account alone, once, within
    /// [`PROCESSES_SECRET_LIFETIME`], and names the session what it hands over belongs to.
    #[must_use]
    pub fn processes(&self, seat: u64) -> [u8; 32] {
        self.mint_processes(seat, tilo_clock::now())
    }

    /// [`Self::processes`], as though minted at `minted`: what a test of a secret that outlived
    /// its lifetime mints with.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn processes_minted_at(&self, seat: u64, minted: tilo_clock::time::Instant) -> [u8; 32] {
        self.mint_processes(seat, minted)
    }

    fn mint_processes(&self, seat: u64, minted: tilo_clock::time::Instant) -> [u8; 32] {
        let secret: [u8; 32] = rand::random();
        let mut waiting = lock(&self.processes);
        // A secret no shell spent in time admits nothing, and is not kept.
        let now = tilo_clock::now();
        waiting.retain(|kept| !kept.expired(now));
        waiting.push(ProcessesSecret {
            secret,
            uid: u32::try_from(seat >> 32).unwrap_or(u32::MAX),
            seat,
            minted,
        });
        secret
    }

    /// Hand the device's tilolang processes `packets`, the packet socket a connection from the
    /// account `uid` (the kernel's word for its peer) carried with `secret`. The secret is spent
    /// by being presented, whatever the answer: it admits one hand-over, from the account it was
    /// minted for, within its lifetime.
    ///
    /// # Errors
    /// Why the hand-over is refused: no such secret waits, it outlived its lifetime, it was minted
    /// for another account, or no processes run here.
    pub fn hand_processes(
        &self,
        uid: u32,
        secret: &[u8; 32],
        packets: runtime_portal::packet::Descriptor,
    ) -> Result<(), String> {
        let mut waiting = lock(&self.processes);
        // Every secret is compared, each in constant time, so how long the search takes says
        // nothing of how near a guess came.
        let mut found = None;
        for (at, kept) in waiting.iter().enumerate() {
            if same_secret(&kept.secret, secret) {
                found = Some(at);
            }
        }
        let taken = found.map(|at| waiting.swap_remove(at));
        drop(waiting);
        let Some(taken) = taken else {
            return Err(
                "this secret is no hand-over a shell asked for on its link, or it was spent"
                    .to_owned(),
            );
        };
        if taken.expired(tilo_clock::now()) {
            return Err("this hand-over's secret outlived its lifetime".to_owned());
        }
        if taken.uid != uid {
            return Err(
                "this hand-over's secret was asked for by another account's shell".to_owned(),
            );
        }
        let processes = self
            .serving
            .get()
            .ok_or("no tilolang process can start on this device")?;
        processes(packets, taken.seat);
        Ok(())
    }
}

/// How long a hand-over's secret admits its connection after the shell was answered it: the shell
/// connects at once, so a secret that waits longer was lost, or taken.
pub const PROCESSES_SECRET_LIFETIME: std::time::Duration = std::time::Duration::from_secs(10);

/// A hand-over to the device's tilolang processes a linked shell asked for: the secret, the
/// account it admits, the session whose seat it was minted for, and when it was minted.
struct ProcessesSecret {
    secret: [u8; 32],
    uid: u32,
    seat: u64,
    minted: tilo_clock::time::Instant,
}

impl ProcessesSecret {
    fn expired(&self, now: tilo_clock::time::Instant) -> bool {
        now.saturating_duration_since(self.minted) >= PROCESSES_SECRET_LIFETIME
    }
}

/// Whether two secrets are the same, compared in time that does not depend on where they differ.
fn same_secret(kept: &[u8; 32], presented: &[u8; 32]) -> bool {
    let mut difference = 0_u8;
    for (kept, presented) in kept.iter().zip(presented) {
        difference |= kept ^ presented;
    }
    std::hint::black_box(difference) == 0
}

/// The device's tilolang processes, as the shell reaches them: each takes one connection, a
/// packet socket the shell's admitted connection carried, and answers the one ask on it
/// (`runtime_portal::device_processes`), for the session whose seat handed it over.
pub type ShellProcesses = Arc<dyn Fn(runtime_portal::packet::Descriptor, u64) + Send + Sync>;

fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What a shell's call that has not been answered for long reaches: the call as it was asked,
/// and every thread of the daemon with the stack it waits in, so a stall is found where it
/// happens rather than guessed at from what stopped moving.
pub type StuckCalls = std::sync::Arc<dyn Fn(&str) + Send + Sync>;

/// Who is told of a shell's call that has not been answered for long, once one is.
static STUCK_CALLS: std::sync::OnceLock<StuckCalls> = std::sync::OnceLock::new();

/// Tell a shell's calls who hears of one that has not been answered for long: the device's own
/// thread dump, which names where this program waits.
pub fn watch_stuck_calls(told: StuckCalls) {
    let _ = STUCK_CALLS.set(told);
}

/// When a stall was last dumped: a stall is dumped once, not on every wait it says it still runs
/// through.
static LAST_STALL_DUMP: std::sync::Mutex<Option<tilo_clock::time::Instant>> =
    std::sync::Mutex::new(None);

/// How often a stall is dumped at most: one dump names every thread, and a stall that says it
/// still runs every doubling of its wait is one stall.
const STALL_DUMP_EVERY: std::time::Duration = std::time::Duration::from_secs(30);

/// Tell who watches them that the call `asking` has not been answered for long, at most once
/// every [`STALL_DUMP_EVERY`].
///
/// The dump is taken on a thread of its own: it walks and names every thread's stack, which
/// takes the longer the more the daemon runs, and the thread that noticed the stall (the
/// broker's, answering every other call of every shell and app) goes on answering meanwhile.
/// A slow call is never made the reason every other one waits.
pub(crate) fn dumped_stall(asking: &str) {
    let Some(told) = STUCK_CALLS.get() else {
        return;
    };
    {
        let mut last = LAST_STALL_DUMP
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = tilo_clock::now();
        if last.is_some_and(|at| now.saturating_duration_since(at) < STALL_DUMP_EVERY) {
            return;
        }
        *last = Some(now);
    }
    let (told, asking) = (Arc::clone(told), asking.to_owned());
    if let Err(error) = std::thread::Builder::new()
        .name("tilo-stall-dump".to_owned())
        .spawn(move || told(&asking))
    {
        tracing::warn!(%error, "a stalled call's threads cannot be dumped");
    }
}

/// The dispatch a shell's calls reach, and the caller they are made as there.
pub type ShellDispatch = Pin<
    Box<
        dyn Future<Output = Result<(Arc<dyn ActionProvider + Send + Sync>, Caller), String>> + Send,
    >,
>;

/// The device's one dispatch, as a shell's person reaches it.
pub trait ShellActions: Send + Sync {
    /// The dispatch `caller`'s calls in `workspace` reach, as their person on this device, and
    /// the caller they are made as: what answers every frame a shell sends on its link for the
    /// dispatch. In no workspace, the person's
    /// workspace list, a workspace's key access and membership
    /// (`RemoteActionTarget::workspace_governance`) and the host's own operations.
    ///
    /// `pressed` is where on the shell's screen the person pressed the call, when they did: the
    /// daemon's dispatch keeps it as the question's `pressed`, filling the device and the app
    /// itself. It is the shell connection's word alone: a call without one is a call nobody
    /// pressed, and no other connection may name a window.
    fn dispatch(
        &self,
        caller: &ShellCaller,
        workspace: Option<String>,
        pressed: Option<runtime_collab::wire::shell::ShellPress>,
    ) -> ShellDispatch;

    /// The device's dispatch of the shell's person's calls, as a counter
    /// ([`runtime_collab::wire::shell::ShellCall::DispatchState`]): it moves as the person's part
    /// starts or stops serving the calls, and as a provider this shell serves is offered again.
    /// Answered at once where `after` names another value, and otherwise once it moves, waiting at
    /// most `wait_ms`: what a shell holds a question on rather than a clock of its own. A stand-in
    /// that cannot tell keeps one state and answers it after the wait.
    fn dispatch_state(&self, after: Option<u64>, wait_ms: u32) -> Pending<u64> {
        let (done, state) = tilo_actions::remote::pending();
        let now = after.unwrap_or_default();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(u64::from(wait_ms))).await;
            done.complete(now);
        });
        state
    }

    /// A provider this shell serves was offered, or offered again: the dispatch's counter moves,
    /// so a caller waiting on a record it has yet to take asks again.
    fn moved(&self) {}
}

/// The device's one launcher, as a person's shell reaches it: the daemon decides and records
/// every launch before any process of it exists, and has the process started itself or, where it
/// runs as the device's own account and cannot start one as the person, orders the seat's shell
/// to start it.
pub trait ShellLauncher: Send + Sync {
    /// Decide and record `ask`, the person's launch: the order their shell starts it by, or why
    /// it is refused.
    ///
    /// # Errors
    /// The app is not installed, the workspace is not served here, or its kind may not launch.
    fn launch(
        &self,
        ask: runtime_collab::wire::shell::LaunchAsk,
    ) -> Result<runtime_collab::wire::shell::LaunchOrder, String>;

    /// The launches ordered of the seat's shell since it last asked, waited for until there is
    /// one.
    fn orders(
        &self,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Vec<runtime_collab::wire::shell::LaunchOrder>> + Send>,
    >;

    /// Bind the process the shell started for the ordered launch `ticket`, which it says runs as
    /// `pid` and `process` pins, to that launch: from now on a connection the shell vouches for
    /// with the ticket is admitted as the launch, until the process ends. `window` is the tab of
    /// a launch decided before its open made the tab, bound to it now if it may still start.
    ///
    /// # Errors
    /// No order with that ticket waits for its process, or it may no longer start.
    fn started(
        &self,
        ticket: u64,
        pid: u32,
        window: Option<u64>,
        process: runtime_portal::descriptors::Owned,
    ) -> Result<(), String>;

    /// What the launch `ticket` was recorded as, while it runs: what a connection vouched for
    /// with it is admitted as.
    fn admitted(&self, ticket: u64) -> Option<AdmittedLaunch>;

    /// Verify the original launcher of an ordinary, interpreted Browser
    /// window. Launchers with no process proof cannot retain a page.
    #[cfg(target_os = "linux")]
    fn page_launch(&self, _ticket: u64) -> Result<PageLaunch, &'static str> {
        Err("this device cannot verify a Browser launch")
    }

    /// The link of a shell that was answered the launches `tickets` ended: each one whose process
    /// it never reported is forgotten, as nothing starts it now. A shell decides launches ahead of
    /// the opens that take them, so a link that ends leaves some behind.
    fn link_ended(&self, tickets: &[u64]);

    /// Keep `event`, what became of the launch `ticket` the shell started, on the launch's record.
    ///
    /// # Errors
    /// No launch with that ticket was ordered of the shell.
    fn event(
        &self,
        ticket: u64,
        event: runtime_collab::wire::shell::LaunchEvent,
    ) -> Result<(), String>;

    /// Decide the launch `adopt` describes, which the shell's process `process` runs already, and
    /// bind the process to it: its ticket.
    ///
    /// # Errors
    /// The launch is refused.
    fn adopt(
        &self,
        adopt: runtime_collab::wire::shell::Adopt,
        process: runtime_portal::descriptors::Owned,
    ) -> Result<u64, String>;
}

/// A launch the daemon recorded, as a connection vouched for with its ticket is admitted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdmittedLaunch {
    pub app: String,
    pub workspace: String,
    pub window: Option<u64>,
    pub windowless: bool,
    pub member: Option<String>,
}

/// The daemon's own proof of a Browser window process, held across the
/// store operation. A secondary window shares this launch and its profile.
#[cfg(target_os = "linux")]
pub struct PageLaunch {
    pub workspace: String,
    pub window: u64,
    pub process: tilo_socket::peer::Pinned,
    pub started: u64,
}

/// The writes a device takes to its workspaces' documents, as they come.
pub type DocumentWrites =
    tokio::sync::broadcast::Receiver<tilo_workspace_service::workspaces::ResourceWrite>;

/// The most writes the daemon keeps told: a shell that falls further behind reads everything it
/// follows again.
const KEPT_WRITES: usize = 4096;

/// The device's writes, counted from the daemon's start and the last [`KEPT_WRITES`] of them
/// kept, so a shell's follow names where it read up to and reads on from there, on any link.
pub struct WritesLog {
    epoch: u64,
    kept: std::sync::Mutex<KeptWrites>,
    /// The count of writes told so far: woken on each.
    counted: tokio::sync::watch::Sender<u64>,
}

#[derive(Default)]
struct KeptWrites {
    /// The count of the first write kept.
    first: u64,
    writes: std::collections::VecDeque<runtime_collab::wire::shell::DocumentWritten>,
}

impl WritesLog {
    /// Count and keep each write `writes` tells from now on.
    fn start(epoch: u64, mut writes: DocumentWrites) -> Arc<Self> {
        let log = Arc::new(Self {
            epoch,
            kept: std::sync::Mutex::default(),
            counted: tokio::sync::watch::channel(0).0,
        });
        let kept = Arc::downgrade(&log);
        tokio::spawn(async move {
            use tokio::sync::broadcast::error::RecvError;
            loop {
                let written = writes.recv().await;
                let Some(log) = kept.upgrade() else {
                    return;
                };
                match written {
                    Ok(write) => log.told(runtime_collab::wire::shell::DocumentWritten {
                        workspace: write.workspace,
                        app: write.app,
                        record: write.record,
                    }),
                    Err(RecvError::Lagged(_)) => log.lost(),
                    // The device's service closed: nothing is written any more.
                    Err(RecvError::Closed) => return,
                }
            }
        });
        log
    }

    fn told(&self, write: runtime_collab::wire::shell::DocumentWritten) {
        let mut kept = lock(&self.kept);
        if kept.writes.len() >= KEPT_WRITES {
            kept.writes.pop_front();
            kept.first = kept.first.saturating_add(1);
        }
        kept.writes.push_back(write);
        let count = kept.first.saturating_add(kept.writes.len() as u64);
        drop(kept);
        self.counted.send_replace(count);
    }

    /// Writes went by untold: they count as one, kept by nobody, so every follower from before
    /// them reads everything again and one from after them reads on.
    fn lost(&self) {
        let mut kept = lock(&self.kept);
        let count = kept
            .first
            .saturating_add(kept.writes.len() as u64)
            .saturating_add(1);
        kept.writes.clear();
        kept.first = count;
        drop(kept);
        self.counted.send_replace(count);
    }

    /// Where the writes stand now: a follow from here is told each write after this one.
    #[must_use]
    pub fn now(&self) -> runtime_collab::wire::shell::WritesCursor {
        let kept = lock(&self.kept);
        runtime_collab::wire::shell::WritesCursor {
            epoch: self.epoch,
            told: kept.first.saturating_add(kept.writes.len() as u64),
        }
    }

    /// The writes after `after`, waited for until there is one: with no cursor, none and the
    /// cursor to follow on from; `None` for writes when this log cannot read on from it.
    pub async fn next(
        &self,
        after: Option<runtime_collab::wire::shell::WritesCursor>,
    ) -> runtime_collab::wire::shell::WritesPage {
        use runtime_collab::wire::shell::{WritesCursor, WritesPage};
        let mut counted = self.counted.subscribe();
        loop {
            let page = {
                let kept = lock(&self.kept);
                let count = kept.first.saturating_add(kept.writes.len() as u64);
                let now = WritesCursor {
                    epoch: self.epoch,
                    told: count,
                };
                match after {
                    None => Some(WritesPage {
                        writes: Some(Vec::new()),
                        cursor: now,
                    }),
                    // Writes before the first one kept, from another daemon, or not written yet:
                    // this log cannot read on from there.
                    Some(after)
                        if after.epoch != self.epoch
                            || !(kept.first..=count).contains(&after.told) =>
                    {
                        Some(WritesPage {
                            writes: None,
                            cursor: now,
                        })
                    }
                    Some(after) if after.told < count => {
                        let skip =
                            usize::try_from(after.told.saturating_sub(kept.first)).unwrap_or(0);
                        Some(WritesPage {
                            writes: Some(kept.writes.iter().skip(skip).cloned().collect()),
                            cursor: now,
                        })
                    }
                    Some(_) => None,
                }
            };
            if let Some(page) = page {
                return page;
            }
            if counted.changed().await.is_err() {
                return std::future::pending().await;
            }
        }
    }
}

/// What serves a native connection. A page window must still be the process of this
/// exact ticket when the vault answers it, even if the same package starts again.
pub type ShellNativeParts =
    Arc<dyn Fn(u64, &AdmittedLaunch, tilo_socket::Stream) -> Result<(), String> + Send + Sync>;

/// What the daemon's dispatch answers a person's shell with.
#[derive(Clone)]
pub struct ShellServices {
    /// The links of the shells the daemon starts: a connection is a shell's only with one.
    pub links: Arc<ShellLinks>,
    /// The daemon's native endpoint: where the shell hands the device's tilolang processes an
    /// instance ([`ShellLinks::hand_processes`]), on a connection the kernel names its account on.
    pub socket: std::path::PathBuf,
    /// The device's documents, read for the device itself.
    pub documents: Arc<collab_types::document_read::SharedPort>,
    /// The device's documents, written as the device: signed and sealed with its key.
    pub writes: Arc<dyn DeviceWrites>,
    /// Each write the device takes to a document of its workspaces
    /// ([`tilo_workspace_service::workspaces::Workspaces::document_writes`]): what a shell reads again by.
    pub document_writes: Arc<dyn Fn() -> DocumentWrites + Send + Sync>,
    /// The device's one dispatch, as the shell's person reaches it.
    pub actions: Arc<dyn ShellActions>,
    /// The workspaces' standing ([`runtime_collab::wire::shell`]), watched as published resources.
    pub standing: Arc<dyn PublishedResources>,
    /// The resources this device's services publish to the apps attached to it (its server
    /// settings): the shell link reads and changes them as the app it names, so a session's apps
    /// reach the one copy the daemon keeps.
    pub published: Option<Arc<dyn PublishedResources>>,
    /// The workspaces the device holds: what the resource commands of the apps the shell runs
    /// itself, and its asks of a workspace's vault, run on.
    pub workspaces: tilo_workspace_service::workspaces::Workspaces,
    /// What lets the apps the shell runs itself read and write their records as the device's
    /// person ([`crate::services::DeviceSelf`]): the one the daemon made from the device's
    /// signing key as it started.
    pub device_itself: Arc<crate::services::DeviceSelf>,
    /// The device's identity service, serving a connection the shell took for it from one of the
    /// person's apps: `None` where the device runs none.
    pub identity: Option<std::sync::Arc<dyn Fn(tilo_socket::Stream) + Send + Sync>>,
    /// Tilo's API for the person's own programs on this computer, serving a connection the shell
    /// took at their API socket ([`runtime_collab::wire::shell::HandedTo::Api`]), or MCP for an
    /// agent program of theirs at their agent socket ([`runtime_collab::wire::shell::HandedTo::Agent`]):
    /// `None` where the device serves neither, and the connection is refused.
    pub api: Option<ShellApi>,
    /// What serves a package's native part's link, handed over as a connection its launcher
    /// made at the session's native socket ([`runtime_collab::wire::shell::HandedTo::Native`]),
    /// as the package of the launch the daemon recorded. `None` where the device serves none,
    /// and the connection is refused.
    pub native_parts: Option<ShellNativeParts>,
    /// What carries a link of the shell's live session (`tilo_live::link`), handed over as a
    /// connection the shell made for it ([`runtime_collab::wire::shell::HandedTo::Live`]): the
    /// device's live session, which runs its relay. `None` where the device runs none, and a
    /// link is refused.
    pub live: Option<LiveLinks>,
    /// What carries a link of the device VPN ([`device_vpn::link`]), handed over as a connection
    /// the shell made for it ([`runtime_collab::wire::shell::HandedTo::DeviceVpn`]): the daemon,
    /// which holds this device's endpoint and its key. `None` where the daemon serves none, and
    /// a link is refused.
    pub vpn: Option<DeviceVpnLinks>,
    /// What carries a link of the person's speakers and remote audio
    /// ([`tilo_session_client::speakers`]), handed over as a connection the shell made for it
    /// (`HandedTo::Speakers`): the daemon, which holds this device's endpoint and its key.
    /// `None` where the daemon serves none, and a link is refused.
    pub speakers: Option<SpeakersLinks>,
    /// The device's one word in each workspace's live session, which the shell tells what the
    /// person says of themselves and which call they are in. `None` where the device runs no
    /// live session, and the shell's word is refused.
    pub speaking: Option<Arc<dyn ShellSpeaking>>,
    /// The device's launcher, which decides and records the shell's launches and orders it to
    /// start the ones the daemon cannot start as the person. `None` where the device launches
    /// nothing, and a launch is refused.
    pub launcher: Option<Arc<dyn ShellLauncher>>,
    /// The MCP sessions of the agents this device runs for its person, in the daemon's own
    /// process where the agent's key and the workspace's admission are: what the person's own
    /// session asks for the steps it carries out that land in the workspace as an agent
    /// ([`runtime_collab::wire::shell::ShellCall::Agent`]). `None` where the device runs none, and
    /// such a step says so.
    pub agent_sessions: Option<Arc<dyn ShellAgentSessions>>,
}

/// The MCP sessions of the agents a device runs for its person, as the person's own session asks
/// them: the work a step does with the workspace, under the agent's key the device keeps.
pub trait ShellAgentSessions: Send + Sync {
    /// One MCP request (`request`, JSON-RPC) of `agent` in `workspace`, answered with the session's
    /// answer, or `None` for a notification.
    fn exchange(
        &self,
        workspace: String,
        agent: String,
        request: String,
    ) -> Pin<Box<dyn Future<Output = Result<Option<String>, String>> + Send>>;
}

/// The device's one word in each of its workspaces' live sessions, as the person's shell tells
/// it: the daemon says it, beside what the device's apps say, and holds the media keys of the
/// call the person is in.
pub trait ShellSpeaking: Send + Sync {
    /// The person says `word` of themselves in `workspace` now, or nothing any more (`None`),
    /// and the device executes `agents` there.
    ///
    /// # Errors
    /// The device takes no part in `workspace`'s live session.
    fn say(
        &self,
        workspace: &str,
        word: Option<runtime_collab::wire::shell::ShellWord>,
        agents: Vec<runtime_collab::wire::shell::SpokenFor>,
    ) -> Result<(), String>;

    /// The person joins `call` in `workspace`, or leaves the call they are in (`None`): the
    /// call's channel and its rule's generation once the device holds its media keys.
    fn join(
        &self,
        workspace: &str,
        call: Option<runtime_collab::wire::shell::ShellInCall>,
    ) -> JoinAnswer;

    /// The shell's link ended: the person says nothing of themselves and is in no workspace's
    /// call any more, and the device says only what it is there.
    fn gone(&self);
}

/// What [`ShellSpeaking::join`] answers once the device holds the call's media keys: the call's
/// channel and its rule's generation.
pub type JoinAnswer = Pin<Box<dyn Future<Output = Result<Option<(String, u64)>, String>> + Send>>;

/// Tilo's API as the device serves it to the programs of the shell's person, over HTTP or, for
/// an agent program, over MCP, as the connection was handed to: it serves the connection of a
/// program the shell of the seat named handed over, the process it vouched for pinned by the
/// pidfd it handed with it, or refuses it, saying why, for a shell whose person it does not act
/// for or a process that is not the one at the connection's other end.
pub type ShellApi = Arc<
    dyn Fn(
            &ShellCaller,
            u64,
            runtime_collab::wire::shell::HandedTo,
            &runtime_collab::wire::shell::VouchedProgram,
            tilo_socket::peer::Pinned,
            tilo_socket::Stream,
        ) -> Result<(), String>
        + Send
        + Sync,
>;

/// What carries one device-VPN link of a shell's until it ends.
pub type DeviceVpnLinks = Arc<
    dyn Fn(tilo_socket::tokio::Stream) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync,
>;

/// What carries a link of the person's speakers and remote audio until it ends.
pub type SpeakersLinks = Arc<
    dyn Fn(tilo_socket::tokio::Stream) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync,
>;

/// What carries one admitted link of a shell's live session until it ends.
pub type LiveLinks = Arc<
    dyn Fn(tilo_socket::tokio::Stream) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync,
>;

#[cfg(test)]
mod tests {
    use super::*;

    fn written(record: &str) -> tilo_workspace_service::workspaces::ResourceWrite {
        tilo_workspace_service::workspaces::ResourceWrite {
            workspace: "w".to_owned(),
            app: "so.tilo.notes".to_owned(),
            record: record.to_owned(),
            together: Arc::default(),
        }
    }

    /// Each write a follow is told, in order.
    fn records(page: &runtime_collab::wire::shell::WritesPage) -> Vec<String> {
        page.writes
            .iter()
            .flatten()
            .map(|write| write.record.clone())
            .collect()
    }

    /// A shell that follows the device's writes from a cursor reads on from it on any link to the
    /// same daemon, every write taken meanwhile; a cursor from another start of the daemon, or one
    /// the daemon no longer keeps writes back to, is told to read everything again, never handed
    /// a gap.
    #[tokio::test(flavor = "current_thread")]
    async fn a_follow_reads_on_from_its_cursor_and_hears_when_it_cannot() {
        let links = ShellLinks::default();
        let (writes, _) = tokio::sync::broadcast::channel(4);
        let log = links.writes(|| writes.subscribe());
        let from = log.now();
        writes.send(written("one")).unwrap();
        writes.send(written("two")).unwrap();
        let page = log.next(Some(from)).await;
        assert_eq!(
            records(&page),
            ["one", "two"],
            "both writes are told, in order"
        );
        // The link ended here; the shell follows on from its cursor on the next one.
        writes.send(written("three")).unwrap();
        let again = links
            .writes(|| unreachable!("the log is kept across links"))
            .next(Some(page.cursor))
            .await;
        assert_eq!(
            records(&again),
            ["three"],
            "the write taken between links is told"
        );
        // A follow already at the head waits for the next write.
        let waiting = log.next(Some(again.cursor));
        tokio::pin!(waiting);
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(20), &mut waiting)
                .await
                .is_err(),
            "nothing written, nothing told"
        );
        writes.send(written("four")).unwrap();
        let four = waiting.await;
        assert_eq!(records(&four), ["four"]);
        // A cursor of another start of the daemon reads everything again.
        let restarted = runtime_collab::wire::shell::WritesCursor {
            epoch: from.epoch.wrapping_add(1),
            told: 0,
        };
        assert_eq!(log.next(Some(restarted)).await.writes, None);
        // So does one from before writes the daemon missed itself; it reads on from the cursor it
        // is handed then.
        for record in ["a", "b", "c", "d", "e", "f"] {
            writes.send(written(record)).unwrap();
        }
        let behind = log.next(Some(four.cursor)).await;
        assert_eq!(behind.writes, None, "a gap is never handed as writes");
        writes.send(written("g")).unwrap();
        let after = log.next(Some(behind.cursor)).await;
        assert_eq!(
            records(&after).last().map(String::as_str),
            Some("g"),
            "a follow from after the gap reads on"
        );
    }

    /// A shell's call that has not been answered for long tells who watches the stalls once, not
    /// on every wait it says it still runs through: one stall is one thread dump. The dump is
    /// taken beside the thread that noticed the stall, which answers on while it runs.
    #[test]
    fn a_stall_is_told_once_beside_the_caller() {
        let (told, heard) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let released = std::sync::Mutex::new(released);
        watch_stuck_calls(Arc::new(move |asking: &str| {
            let _ = told.send(asking.to_owned());
            // A dump that takes long: the caller is not held for it.
            let _ = lock(&released).recv();
        }));
        dumped_stall("a read of the workspace's layout");
        assert_eq!(
            heard.recv_timeout(std::time::Duration::from_secs(10)),
            Ok("a read of the workspace's layout".to_owned()),
            "the stall is told where the daemon waits"
        );
        dumped_stall("the same stall, still running");
        assert!(
            heard
                .recv_timeout(std::time::Duration::from_millis(200))
                .is_err(),
            "a stall that keeps saying it still runs is one stall"
        );
        release.send(()).expect("the dump still runs");
    }

    /// A seat has one shell: its link is admitted once, and a second link for the same seat is
    /// refused until the first ends.
    #[test]
    fn a_seat_admits_one_shell_link_at_a_time() {
        let links = ShellLinks::default();
        let caller = ShellCaller { person: [3; 32] };
        let secret = links.make_for(caller, Some(7));
        assert_eq!(
            links.peek(&secret),
            Some(caller),
            "the secret waits for its link"
        );
        assert!(!links.live(7), "nothing is linked yet");
        let (taken, seat) = links
            .take(&secret)
            .expect("the secret admits one connection");
        assert_eq!(taken.person, caller.person);
        assert_eq!(seat, Some(7));
        assert!(links.began(7), "the first connection takes the seat");
        assert!(
            !links.began(7),
            "a second connection for the seat is refused"
        );
        links.ended(7);
        assert!(links.began(7), "a seat whose link ended takes another");
        // A secret that names no seat is admitted and holds none.
        let secret = links.make(caller);
        assert_eq!(links.take(&secret).map(|(_, seat)| seat), Some(None));
    }
}
