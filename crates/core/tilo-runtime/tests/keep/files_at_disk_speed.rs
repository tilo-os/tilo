//! A workspace's files move from a device to the server that hosts the workspace about as fast
//! as a plain copy of the same bytes over the same link.
//!
//! In the setup this measures, the device and the server are different machines with their own
//! CPUs, so the check runs them as two: the server on a runtime and workers of its own, the
//! device on another, disjoint set. The device's threads — its runtime, its blocking pool, the
//! thread that copies into the folder, and whatever they start — are pinned to the device's
//! CPUs, and the server's to its own. What the process shares between them starts on the whole
//! set and is counted apart: the app runtime, the loopback packet relay both dial, and the
//! thread the Automerge worker processes fork from (each worker itself runs on its caller's
//! CPUs). The plain-copy baseline runs on the device's CPUs alone, as a copy on the laptop does.
//!
//! The move is also measured the way the check measured it before the sides were separated: one
//! runtime and one set of CPUs for both, so the server's CPU competes with the device's. Both
//! numbers are reported, the split run's first, so neither hides the other. Only the split run's
//! ratio is held to the bound.
//!
//! The device is a laptop's own workspace service holding the workspace as a member copy, with
//! its Files tree synced by the same tree sync and its content answered from the same content
//! store a mounted folder uses. The files are copied into that folder one after another, through
//! the requests the mount answers, as `cp` into a mounted folder copies them: each version is
//! pushed to the server the moment it is the file's, while the tree sync takes the names out in
//! batches as they land, and the server keeps what it is pushed, as it does for any member. Both
//! run in this process and talk over loopback.
//!
//! What the move takes is measured against a copy of the same files, read from one directory,
//! streamed over a loopback socket and written into another, timed in the same run on the same
//! machine: a fixed number would pass on a fast machine and fail on a slow one for no reason
//! the code gave. The copy runs several times, before the moves and after them, and each move is
//! held to the fastest: on a machine others share, that is what the machine can do, and the
//! slower copies are what its neighbours took from it at the time.
//!
//! Only the `files-at-disk-speed` check runs it, until the content path meets the bound: it runs
//! 10k files by default, and the full size (100k files) with `TILO_FILES_SPEED=full`.
//! `TILO_FILES_SPEED_LOG` (a tracing filter) logs while the files move, and
//! `TILO_FILES_SPEED_SPANS` (another) reports how long the move spent in each span it enables,
//! such as `tilo_fs=trace,tilo_content=trace` for the content path's.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use tilo_server_protocol::WorkspaceId;
use tilo_workspace_service::own_device::{Device, Opened, open_in};

use crate::keep::common::{TestDevice, TestServer, TestUser, device_endpoint, spawn_server};
use tilo_user_identity::DeviceCapabilities;

const WORKSPACE: WorkspaceId = WorkspaceId::from_u128(0x0066_696c_6573_7065_6564);

/// How long the move may take against the plain copy of the same bytes.
const WITHIN_COPY: u32 = 2;
/// The least time the move is given: a copy of a few hundred megabytes takes a fraction of a
/// second, and setting up the first asks of a sync is not what is measured.
const AT_LEAST: Duration = Duration::from_secs(3);

/// How many times the plain copy runs before the first move and after each move.
const COPIES: usize = 3;

/// How long a record written while the files move takes to reach the server: a frame. Content
/// travels apart from the workspace's records, so a bulk transfer holds no write back.
const LIVE_WITHIN: Duration = Duration::from_millis(16);

/// The record the laptop writes while the files move: a message in the workspace's chat, as a
/// person writes one while a copy runs.
const LIVE_RECORD: (&str, &str) = (crate::keep::common::CHAT, "c_general");

/// How many CPUs each machine is given: a small laptop's and a small server's.
const CORES_PER_SIDE: usize = 2;

/// How many workers run each side's runtime: what the one runtime the check had ran, and a
/// side's work is the same work.
const WORKERS: usize = 8;

/// The CPUs this run gives each side: the process's allowed set, the device's first and the
/// server's after it.
#[derive(Clone, Debug)]
struct Cpus {
    device: Vec<usize>,
    server: Vec<usize>,
}

impl Cpus {
    /// The two sets, or a reason the run cannot be two machines' in a plain failure: a check
    /// that models separate CPUs needs at least one per side.
    fn chosen() -> Self {
        let allowed = allowed_cpus();
        if allowed.is_empty() {
            // No way to read or set CPUs here (not Linux): one set, and the report says so.
            return Self {
                device: Vec::new(),
                server: Vec::new(),
            };
        }
        assert!(
            allowed.len() >= 2,
            "the check models a device and a server as two machines and needs two CPUs, and \
             t allows it {allowed:?}: run it as its check, which asks for a timed slot of \
             whole cores"
        );
        let per_side = CORES_PER_SIDE.min(allowed.len() / 2).max(1);
        Self {
            device: allowed.iter().copied().take(per_side).collect(),
            server: allowed
                .iter()
                .copied()
                .skip(per_side)
                .take(per_side)
                .collect(),
        }
    }

    /// Whether the two sides have CPUs of their own.
    fn separated(&self) -> bool {
        !self.server.is_empty() && self.device != self.server
    }

    /// Which side a thread or a worker process that may run on `allowed` is working for: the
    /// device's, the server's, or neither, which is what both sides share.
    fn side_of(&self, allowed: &[usize]) -> Side {
        let within =
            |set: &[usize]| !allowed.is_empty() && allowed.iter().all(|cpu| set.contains(cpu));
        if within(&self.device) {
            Side::Device
        } else if within(&self.server) {
            Side::Server
        } else {
            Side::Shared
        }
    }
}

/// The CPUs the process may run on, from the kernel's own answer.
#[cfg(target_os = "linux")]
fn allowed_cpus() -> Vec<usize> {
    let mut mask = [0_u64; AFFINITY_WORDS];
    // SAFETY: `mask` is a cpu_set_t's worth of bits for the call to fill.
    let filled = unsafe {
        libc::sched_getaffinity(0, std::mem::size_of_val(&mask), mask.as_mut_ptr().cast())
    };
    assert_eq!(
        filled,
        0,
        "the process says which CPUs it may run on: {}",
        std::io::Error::last_os_error()
    );
    cpus_of(&mask)
}

#[cfg(not(target_os = "linux"))]
fn allowed_cpus() -> Vec<usize> {
    Vec::new()
}

/// The most CPUs a mask holds: the `CPU_SETSIZE` of libc's `cpu_set_t`.
const AFFINITY_WORDS: usize = 16;

/// The CPUs `mask` names.
fn cpus_of(mask: &[u64; AFFINITY_WORDS]) -> Vec<usize> {
    let mut cpus = Vec::new();
    for (word, bits) in mask.iter().enumerate() {
        for bit in 0..64 {
            let named = 1_u64
                .checked_shl(u32::try_from(bit).unwrap_or(0))
                .unwrap_or(0);
            if bits & named != 0 {
                cpus.push(word.saturating_mul(64).saturating_add(bit));
            }
        }
    }
    cpus
}

/// Run the current thread on `cpus`, and every thread it starts after this on the same set.
fn pin(cpus: &[usize]) {
    if cpus.is_empty() {
        // No affinity here (not Linux), or none known: the thread keeps the process's set.
        return;
    }
    pin_here(cpus);
    PINNED.fetch_add(1, Ordering::Relaxed);
}

/// The two sides' CPUs, once chosen: what a span's thread is told apart by.
static SIDES: std::sync::OnceLock<Cpus> = std::sync::OnceLock::new();

/// How many times a thread was pinned: a thread's side read before then is read again.
static PINNED: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static SIDE_HERE: std::cell::Cell<Option<(usize, Side)>> = const { std::cell::Cell::new(None) };
}

/// The side the calling thread works for, by the CPUs it may run on.
fn side_here() -> Side {
    let pinned = PINNED.load(Ordering::Relaxed);
    SIDE_HERE.with(|here| match here.get() {
        Some((at, side)) if at == pinned => side,
        _ => {
            let side = SIDES
                .get()
                .map_or(Side::Shared, |cpus| cpus.side_of(&allowed_cpus()));
            here.set(Some((pinned, side)));
            side
        }
    })
}

#[cfg(target_os = "linux")]
fn pin_here(cpus: &[usize]) {
    let mut mask = [0_u64; AFFINITY_WORDS];
    for &cpu in cpus {
        let (word, bit) = (cpu / 64, cpu % 64);
        let named = 1_u64
            .checked_shl(u32::try_from(bit).unwrap_or(0))
            .unwrap_or(0);
        if let Some(bits) = mask.get_mut(word) {
            *bits |= named;
        }
    }
    // SAFETY: `mask` is a cpu_set_t's worth of bits naming CPUs this thread may run on.
    let pinned =
        unsafe { libc::sched_setaffinity(0, std::mem::size_of_val(&mask), mask.as_ptr().cast()) };
    assert_eq!(
        pinned,
        0,
        "this thread runs on {cpus:?}: {}",
        std::io::Error::last_os_error()
    );
}

#[cfg(not(target_os = "linux"))]
fn pin_here(_: &[usize]) {}

/// A runtime of `workers` threads, each pinned to `cpus`: the workers and the blocking-pool
/// threads the runtime starts later.
fn runtime(name: &str, cpus: &[usize]) -> tokio::runtime::Runtime {
    let pinned = cpus.to_vec();
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(WORKERS)
        .thread_name(name)
        .on_thread_start(move || pin(&pinned))
        .enable_all()
        .build()
        .expect("a runtime for one side of the check")
}

/// Which side a thread or a worker process works for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Side {
    Device,
    Server,
    /// Both sides share it: the app runtime, the loopback relay, a worker between requests.
    Shared,
}

/// The CPU each side used, in user space and in the kernel on its behalf.
#[derive(Clone, Copy, Debug, Default)]
struct Sides {
    device: Cpu,
    server: Cpu,
    shared: Cpu,
}

impl Sides {
    fn since(self, before: Self) -> Self {
        Self {
            device: self.device.since(before.device),
            server: self.server.since(before.server),
            shared: self.shared.since(before.shared),
        }
    }

    fn add(&mut self, side: Side, cpu: Cpu) {
        match side {
            Side::Device => self.device = self.device.add(cpu),
            Side::Server => self.server = self.server.add(cpu),
            Side::Shared => self.shared = self.shared.add(cpu),
        }
    }
}

/// What each side of the process used so far: every thread's and worker process's CPU, summed
/// by which side's CPUs it may run on.
fn sides_now(cpus: &Cpus) -> Sides {
    let mut sides = Sides::default();
    let mut children = BTreeSet::new();
    for task in std::fs::read_dir("/proc/self/task")
        .into_iter()
        .flatten()
        .flatten()
    {
        let path = task.path();
        if let Ok(stat) = std::fs::read_to_string(path.join("stat")) {
            sides.add(cpus.side_of(&allowed_of(&path)), cpu_of(&stat));
        }
        let listed = std::fs::read_to_string(path.join("children")).unwrap_or_default();
        for pid in listed
            .split_whitespace()
            .filter_map(|pid| pid.parse::<u32>().ok())
        {
            if !children.insert(pid) {
                continue;
            }
            let dir = PathBuf::from(format!("/proc/{pid}"));
            if let Ok(stat) = std::fs::read_to_string(dir.join("stat")) {
                sides.add(cpus.side_of(&allowed_of(&dir)), cpu_of(&stat));
            }
        }
    }
    sides
}

/// Each thread of the process so far, by its id: the side it works for, its name, and how long
/// it ran on a core and waited ready for one, from the scheduler.
type Threads = BTreeMap<u32, (Side, String, Waiting)>;

fn threads_now(cpus: &Cpus) -> Threads {
    let mut threads = Threads::new();
    for task in std::fs::read_dir("/proc/self/task")
        .into_iter()
        .flatten()
        .flatten()
    {
        let path = task.path();
        let Some(tid) = path
            .file_name()
            .and_then(|tid| tid.to_str()?.parse::<u32>().ok())
        else {
            continue;
        };
        let stat = std::fs::read_to_string(path.join("schedstat")).unwrap_or_default();
        let mut fields = stat
            .split_whitespace()
            .map(|n| Duration::from_nanos(n.parse::<u64>().unwrap_or(0)));
        let waiting = Waiting {
            ran: fields.next().unwrap_or_default(),
            waited: fields.next().unwrap_or_default(),
        };
        let name = std::fs::read_to_string(path.join("comm")).unwrap_or_default();
        threads.insert(
            tid,
            (
                cpus.side_of(&allowed_of(&path)),
                name.trim().to_owned(),
                waiting,
            ),
        );
    }
    threads
}

/// Normalize diagnostics by the files the writer actually closed. With no closes, show totals.
fn file_unit(closed: usize) -> (u32, &'static str) {
    match u32::try_from(closed) {
        Ok(count @ 1..) => (count, "per closed file"),
        _ => (1, "total"),
    }
}

/// The threads that ran since `before`, by side and by name (numbers in a name dropped, so a
/// pool's threads count as one), the busiest first, each with what it ran and waited per file.
fn threads_report(now: &Threads, before: &Threads, files: usize) -> String {
    use std::fmt::Write as _;
    let mut by_name = BTreeMap::<(Side, String), (u32, Waiting)>::new();
    for (tid, (side, name, waiting)) in now {
        let since = before
            .get(tid)
            .map_or(*waiting, |(_, _, then)| waiting.between(*then));
        let name: String = name.chars().filter(|c| !c.is_ascii_digit()).collect();
        let entry = by_name.entry((*side, name)).or_default();
        entry.0 = entry.0.saturating_add(1);
        entry.1.ran = entry.1.ran.saturating_add(since.ran);
        entry.1.waited = entry.1.waited.saturating_add(since.waited);
    }
    let mut busiest: Vec<_> = by_name
        .into_iter()
        .filter(|(_, (_, waiting))| waiting.ran >= Duration::from_millis(5))
        .collect();
    busiest.sort_by_key(|((side, _), (_, waiting))| (*side, std::cmp::Reverse(waiting.ran)));
    let (files, unit) = file_unit(files);
    let mut report = String::new();
    for ((side, name), (count, waiting)) in busiest {
        let _ = writeln!(
            report,
            "  {side:?} {name} ({count}): ran {:.2?} ({:.1?} {unit}), waited {:.2?} for a core",
            waiting.ran,
            waiting.ran / files,
            waiting.waited,
        );
    }
    report
}

/// The CPUs a thread or process's `status` says it may run on.
fn allowed_of(dir: &Path) -> Vec<usize> {
    let status = std::fs::read_to_string(dir.join("status")).unwrap_or_default();
    status
        .lines()
        .find_map(|line| line.strip_prefix("Cpus_allowed_list:"))
        .map(cpus_listed)
        .unwrap_or_default()
}

/// The CPUs a `Cpus_allowed_list` line names, as plain numbers.
fn cpus_listed(list: &str) -> Vec<usize> {
    let mut cpus = Vec::new();
    for part in list.trim().split(',') {
        let (first, last) = part.split_once('-').map_or((part, part), |(a, b)| (a, b));
        let (Ok(first), Ok(last)) = (first.trim().parse::<usize>(), last.trim().parse::<usize>())
        else {
            continue;
        };
        if last.saturating_sub(first) > 4096 {
            continue;
        }
        cpus.extend(first..=last);
    }
    cpus
}

/// The files a run moves.
struct Size {
    files: usize,
    /// Every `large_every`th file is large enough to be kept as chunks a manifest lists.
    large_every: usize,
    large: usize,
}

impl Size {
    /// What the run moves: 10k files, the full size, or as many files as `TILO_FILES_SPEED`
    /// names (a few thousand, to look at where a move's time goes).
    fn chosen() -> Self {
        let chosen = std::env::var("TILO_FILES_SPEED").unwrap_or_default();
        if chosen == "full" {
            return Self {
                files: 100_000,
                large_every: 1_000,
                large: 4 * 1024 * 1024,
            };
        }
        Self {
            files: chosen.parse().unwrap_or(10_000),
            large_every: 500,
            large: 2 * 1024 * 1024,
        }
    }

    /// The length of the `index`th file: most are small, as a workspace's files are, from 1 KiB
    /// to about 60 KiB, and every so often one is large.
    fn len_of(&self, index: usize) -> usize {
        if index.checked_rem(self.large_every) == Some(self.large_every.saturating_sub(1)) {
            return self.large;
        }
        1024_usize
            .saturating_add(
                index
                    .wrapping_mul(7919)
                    .checked_rem(59)
                    .unwrap_or(0)
                    .saturating_mul(1024),
            )
            .saturating_add(index.checked_rem(1000).unwrap_or(0))
    }
}

/// The bytes of the `index`th file: unlike any other file's, and not compressible, so neither
/// side saves work the real files would not let it save.
fn bytes_of(index: usize, len: usize) -> Vec<u8> {
    let mut bytes = vec![0_u8; len];
    blake3::Hasher::new()
        .update(&(index as u64).to_le_bytes())
        .finalize_xof()
        .fill(&mut bytes);
    bytes
}

/// The fastest and the slowest of [`COPIES`] plain copies of the files under `plain`'s `from`,
/// each into a directory of its own that is removed after, on the device's CPUs alone.
fn plain_copies(plain: &Path, names: &[String], device: &[usize]) -> (Duration, Duration) {
    let cpus = device.to_vec();
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                pin(&cpus);
                let from = plain.join("from");
                let (mut fastest, mut slowest) = (Duration::MAX, Duration::ZERO);
                for _ in 0..COPIES {
                    let to = plain.join("to");
                    std::fs::create_dir_all(&to).unwrap();
                    let took = plain_copy(&from, &to, names);
                    std::fs::remove_dir_all(&to).unwrap();
                    fastest = fastest.min(took);
                    slowest = slowest.max(took);
                }
                (fastest, slowest)
            })
            .join()
            .expect("the plain copy ends")
    })
}

/// CPU time, in user space and in the kernel on the process's behalf.
#[derive(Clone, Copy, Debug, Default)]
struct Cpu {
    user: Duration,
    system: Duration,
}

impl Cpu {
    fn total(self) -> Duration {
        self.user.saturating_add(self.system)
    }

    fn since(self, before: Self) -> Self {
        Self {
            user: self.user.saturating_sub(before.user),
            system: self.system.saturating_sub(before.system),
        }
    }

    fn add(self, other: Self) -> Self {
        Self {
            user: self.user.saturating_add(other.user),
            system: self.system.saturating_add(other.system),
        }
    }
}

impl std::fmt::Display for Cpu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{:.2?} ({:.2?} user, {:.2?} system)",
            self.total(),
            self.user,
            self.system
        )
    }
}

/// The CPU time a process or thread used so far, user and system, read from its `stat`.
fn cpu_of(stat: &str) -> Cpu {
    // The fields after the command's name, which is in parentheses and may hold spaces: user
    // and system time are the 12th and 13th of them, in ticks of 1/100 s.
    let after = stat.rsplit_once(')').map_or("", |(_, after)| after);
    let mut ticks = after
        .split_whitespace()
        .skip(11)
        .map(|field| Duration::from_millis(field.parse::<u64>().unwrap_or(0).saturating_mul(10)));
    Cpu {
        user: ticks.next().unwrap_or_default(),
        system: ticks.next().unwrap_or_default(),
    }
}

/// The CPU time this process used so far, and each of its child processes': the workers that
/// apply what a peer sends, each a process of its own. What the move costs whatever else the
/// machine runs meanwhile.
type CpuUsed = (Cpu, BTreeMap<u32, Cpu>);

fn cpu_used() -> CpuUsed {
    let own = cpu_of(&std::fs::read_to_string("/proc/self/stat").unwrap_or_default());
    let mut children = BTreeMap::new();
    for task in std::fs::read_dir("/proc/self/task")
        .into_iter()
        .flatten()
        .flatten()
    {
        let listed = std::fs::read_to_string(task.path().join("children")).unwrap_or_default();
        for pid in listed
            .split_whitespace()
            .filter_map(|pid| pid.parse::<u32>().ok())
        {
            if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
                children.insert(pid, cpu_of(&stat));
            }
        }
    }
    (own, children)
}

/// Copy every file under `from` into `to` the plain way: each is read, streamed over a loopback
/// socket with its name and length, and written on the other side. How long it took.
fn plain_copy(from: &Path, to: &Path, names: &[String]) -> Duration {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let to = to.to_path_buf();
    let count = names.len();
    let started = Instant::now();
    let receiver = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut stream = std::io::BufReader::with_capacity(1 << 20, stream);
        for _ in 0..count {
            let mut head = [0_u8; 16];
            stream.read_exact(&mut head).unwrap();
            let name_len =
                usize::try_from(u64::from_le_bytes(head[..8].try_into().unwrap())).unwrap();
            let len = usize::try_from(u64::from_le_bytes(head[8..].try_into().unwrap())).unwrap();
            let mut name = vec![0_u8; name_len];
            stream.read_exact(&mut name).unwrap();
            let mut bytes = vec![0_u8; len];
            stream.read_exact(&mut bytes).unwrap();
            std::fs::write(to.join(String::from_utf8(name).unwrap()), bytes).unwrap();
        }
    });
    let mut stream =
        std::io::BufWriter::with_capacity(1 << 20, std::net::TcpStream::connect(address).unwrap());
    for name in names {
        let bytes = std::fs::read(from.join(name)).unwrap();
        stream
            .write_all(&(name.len() as u64).to_le_bytes())
            .unwrap();
        stream
            .write_all(&(bytes.len() as u64).to_le_bytes())
            .unwrap();
        stream.write_all(name.as_bytes()).unwrap();
        stream.write_all(&bytes).unwrap();
    }
    stream.flush().unwrap();
    drop(stream);
    receiver.join().unwrap();
    started.elapsed()
}

/// Where the host signs it is reached, as the server names its own address.
async fn host_hint(
    hosted: &tilo_workspace_service::workspaces::Workspaces,
    workspace: &str,
    server_key: [u8; 32],
) -> tilo_workspace_join::TransportHint {
    hosted
        .hosts(workspace)
        .await
        .expect("the server signs where it is reached")
        .into_iter()
        .find(|hint| hint.host.device_public_key == server_key)
        .expect("the server names its own address")
}

/// `TILO_FILES_SPEED_LOG` names what to log while the files move, and `TILO_FILES_SPEED_SPANS`
/// the spans to time, their totals reported once the moves end ([`SpanTimes`]): each a tracing
/// filter. The batches the moves went out in are counted in every run ([`Batches`]).
fn init_speed_log() -> (Arc<Batches>, Option<Arc<SpanTimes>>) {
    use tracing_subscriber::Layer as _;
    use tracing_subscriber::layer::SubscriberExt as _;
    use tracing_subscriber::util::SubscriberInitExt as _;
    let log = std::env::var("TILO_FILES_SPEED_LOG").ok();
    let spans = std::env::var("TILO_FILES_SPEED_SPANS").ok();
    let batches = Arc::new(Batches::default());
    let times = (log.is_some() || spans.is_some()).then(|| Arc::new(SpanTimes::default()));
    // Each layer is there or not, never an absent one: an absent layer is interested in every
    // span, which would make every span of the code under test live and time it too.
    let mut layers: Vec<
        Box<dyn tracing_subscriber::Layer<tracing_subscriber::Registry> + Send + Sync>,
    > = vec![
        Counting(Arc::clone(&batches))
            .with_filter(tracing_subscriber::filter::filter_fn(|meta| {
                meta.is_span() && Batches::COUNTED.contains(&meta.name())
            }))
            .boxed(),
    ];
    if let Some(times) = &times {
        layers.push(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(std::io::stderr)
                .with_filter(tracing_subscriber::EnvFilter::new(log.unwrap_or_default()))
                .boxed(),
        );
        layers.push(
            Timing(Arc::clone(times))
                .with_filter(tracing_subscriber::EnvFilter::new(format!(
                    "{},{LIVE_SPAN}=trace",
                    spans.unwrap_or_default()
                )))
                .boxed(),
        );
    }
    let _ = tracing_subscriber::registry().with(layers).try_init();
    (batches, times)
}

/// Spans observed during the move. A tree pass can find nothing to send and a draft can be
/// refused. A draft can also be for the record written during the copy.
#[derive(Default)]
struct Batches(std::sync::Mutex<BTreeMap<&'static str, u64>>);

impl Batches {
    const COUNTED: [&str; 3] = ["tree.push", "peer.draft", "pushes.read"];

    /// How many of each batch went so far, to tell one move's counts from the next's.
    fn snapshot(&self) -> BTreeMap<&'static str, u64> {
        self.0.lock().unwrap().clone()
    }

    /// How many of each batch went since `before`.
    fn since(&self, before: &BTreeMap<&'static str, u64>) -> BTreeMap<&'static str, u64> {
        let now = self.0.lock().unwrap();
        now.iter()
            .map(|(name, count)| {
                (
                    *name,
                    count.saturating_sub(before.get(name).copied().unwrap_or(0)),
                )
            })
            .collect()
    }

    /// These spans count batches. They don't say how many files, pieces or bytes each held,
    /// and the copy may have stopped before submitting the rest of the planned files.
    fn report(counts: &BTreeMap<&'static str, u64>) -> String {
        let of = |name: &str| counts.get(name).copied().unwrap_or(0);
        let (passes, drafts, pushes) = (of("tree.push"), of("peer.draft"), of("pushes.read"));
        format!(
            "observed {passes} tree sync passes, {drafts} record draft attempts, \
             {pushes} content read batches"
        )
    }
}

/// What counts the spans into [`Batches`]: each is made once per batch.
struct Counting(Arc<Batches>);

impl<S> tracing_subscriber::Layer<S> for Counting
where
    S: tracing::Subscriber + for<'a> tracing_subscriber::registry::LookupSpan<'a>,
{
    fn on_new_span(
        &self,
        attributes: &tracing::span::Attributes<'_>,
        _: &tracing::span::Id,
        _: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let mut counts = self.0.0.lock().unwrap();
        let count = counts.entry(attributes.metadata().name()).or_default();
        *count = count.saturating_add(1);
    }
}

/// The target of the span the record written while the files move is written in: the spans
/// inside it are reported apart, each from its start to its end, waits included.
const LIVE_SPAN: &str = "files_speed";

/// How often each span was entered, how long it was in and how much of that its thread ran, by
/// name, across every thread; and the spans of the record written while the files move, from
/// their start to their end.
#[derive(Default)]
struct SpanTimes(
    std::sync::Mutex<BTreeMap<(Side, &'static str), Spent>>,
    std::sync::Mutex<Vec<(&'static str, Duration)>>,
);

#[derive(Default)]
struct Spent {
    count: u32,
    wall: Duration,
    cpu: Duration,
    /// The longest one time it was in: a span that stalls a thread shows here, where its total
    /// spreads the stall over every file.
    longest: Duration,
}

/// What times the spans into [`SpanTimes`].
struct Timing(Arc<SpanTimes>);

/// When the span was entered, and its thread's CPU time then, kept in its extensions until it is
/// left.
struct Entered(Instant, Duration);

/// When the span was made.
struct Made(Instant);

/// The CPU time the calling thread has used.
fn thread_cpu() -> Duration {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is a valid timespec for the call to fill.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &raw mut now) };
    Duration::new(
        u64::try_from(now.tv_sec).unwrap_or(0),
        u32::try_from(now.tv_nsec).unwrap_or(0),
    )
}

impl<S> tracing_subscriber::Layer<S> for Timing
where
    S: tracing::Subscriber + for<'a> tracing_subscriber::registry::LookupSpan<'a>,
{
    fn on_new_span(
        &self,
        _: &tracing::span::Attributes<'_>,
        id: &tracing::span::Id,
        ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        if let Some(span) = ctx.span(id) {
            span.extensions_mut().insert(Made(Instant::now()));
        }
    }

    fn on_close(&self, id: tracing::span::Id, ctx: tracing_subscriber::layer::Context<'_, S>) {
        let Some(span) = ctx.span(&id) else { return };
        if !span
            .scope()
            .any(|outer| outer.metadata().target() == LIVE_SPAN)
        {
            return;
        }
        let Some(lived) = span.extensions().get::<Made>().map(|Made(at)| at.elapsed()) else {
            return;
        };
        self.0.1.lock().unwrap().push((span.name(), lived));
    }

    fn on_enter(&self, id: &tracing::span::Id, ctx: tracing_subscriber::layer::Context<'_, S>) {
        if let Some(span) = ctx.span(id) {
            span.extensions_mut()
                .replace(Entered(Instant::now(), thread_cpu()));
        }
    }

    fn on_exit(&self, id: &tracing::span::Id, ctx: tracing_subscriber::layer::Context<'_, S>) {
        let Some(span) = ctx.span(id) else { return };
        let Some(Entered(at, cpu)) = span.extensions_mut().remove::<Entered>() else {
            return;
        };
        let (wall, cpu) = (at.elapsed(), thread_cpu().saturating_sub(cpu));
        let mut times = self.0.0.lock().unwrap();
        let spent = times.entry((side_here(), span.name())).or_default();
        spent.count = spent.count.saturating_add(1);
        spent.wall = spent.wall.saturating_add(wall);
        spent.cpu = spent.cpu.saturating_add(cpu);
        spent.longest = spent.longest.max(wall);
    }
}

impl SpanTimes {
    /// Each span's count by the side whose thread was in it, and its time and CPU time per
    /// file closed locally and per span, since the last report.
    fn report(&self, files: usize) -> String {
        use std::fmt::Write as _;
        let (files, unit) = file_unit(files);
        let mut report = String::new();
        for ((side, name), spent) in std::mem::take(&mut *self.0.lock().unwrap()) {
            let each = spent.count.max(1);
            let _ = writeln!(
                report,
                "{side:?} {name}: {} in {:.2?} ({:.2?} CPU), {unit} {:.3?} ({:.3?} CPU), each {:.3?} ({:.3?} CPU), longest {:.2?}",
                spent.count,
                spent.wall,
                spent.cpu,
                spent.wall / files,
                spent.cpu / files,
                spent.wall / each,
                spent.cpu / each,
                spent.longest,
            );
        }
        let _ = writeln!(report, "mid-copy record spans, if attempted:");
        for (name, lived) in std::mem::take(&mut *self.1.lock().unwrap()) {
            let _ = writeln!(report, "  {name}: {lived:.3?}");
        }
        report
    }
}

/// How long the move may take, or longer when `TILO_FILES_SPEED_WAIT` (seconds) says so: a run
/// that waits past the bound measures how long a slower move is.
fn waited_for(allowed: Duration) -> Duration {
    std::env::var("TILO_FILES_SPEED_WAIT")
        .ok()
        .and_then(|seconds| seconds.parse().ok())
        .map_or(allowed, Duration::from_secs)
        .max(allowed)
}

/// How long a thread has run on a core and waited ready for one, from the scheduler.
fn scheduled() -> (Duration, Duration) {
    let stat = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap_or_default();
    let mut fields = stat
        .split_whitespace()
        .map(|n| n.parse::<u64>().unwrap_or(0));
    let mut next = || Duration::from_nanos(fields.next().unwrap_or(0));
    (next(), next())
}

/// How long a thread ran and how long it was runnable but waited for a core, between two of
/// [`scheduled`]'s readings.
#[derive(Clone, Copy, Debug, Default)]
struct Waiting {
    ran: Duration,
    waited: Duration,
}

impl Waiting {
    /// What the current thread has done so far.
    fn now() -> Self {
        let (ran, waited) = scheduled();
        Self { ran, waited }
    }

    /// What the current thread did since `before`.
    fn between(self, before: Self) -> Self {
        Self {
            ran: self.ran.saturating_sub(before.ran),
            waited: self.waited.saturating_sub(before.waited),
        }
    }

    /// The share of the time the thread was runnable that it waited for a core.
    fn share(self) -> f64 {
        let runnable = self.ran.as_secs_f64() + self.waited.as_secs_f64();
        if runnable == 0.0 {
            0.0
        } else {
            self.waited.as_secs_f64() / runnable
        }
    }
}

/// What one layout's move measured, before the plain copy's final time is known.
struct Measured {
    files: usize,
    pieces: usize,
    total: u64,
    /// How many files were copied into the folder, when the copy ended, and when the tree had
    /// taken their names out.
    copied: usize,
    copied_in: Duration,
    naming_took: Option<Duration>,
    /// The CPU each side used while the files moved.
    cpu: Sides,
    /// The copy thread's running and waiting, while it copied.
    waiting: Waiting,
    arrived: usize,
    /// The budget when this layout started. Later plain copies can lower the final bound.
    waited: Duration,
    took: Duration,
    live: Option<Duration>,
    /// The pieces the server lacks once the move ended.
    lacking: Vec<String>,
}

impl Measured {
    /// Only report a whole-move rate when the copy, the tree send and the piece check finished.
    /// The timed check's assertions are separate.
    fn finished(&self) -> bool {
        self.copied == self.files && self.naming_took.is_some() && self.arrived == self.pieces
    }
}

/// What a layout's move did, for the report: its time against the plain copy, each side's CPU,
/// the copy thread's wait for a core, and the record written meanwhile.
fn move_line(name: &str, measured: &Measured, plain: &Plain, allowed: Duration) -> String {
    let (files, pieces, total) = (measured.files, measured.pieces, measured.total);
    let (copied, copied_in) = (measured.copied, measured.copied_in);
    let (arrived, took) = (measured.arrived, measured.took);
    let (cpu, waiting, live) = (measured.cpu, measured.waiting, measured.live);
    let move_took = if measured.finished() {
        format!(
            "server kept {arrived} of {pieces} pieces in {took:.2?} ({rate:.0} pieces/s, {:.1} MB/s, \
             {:.1}x the plain copy)",
            (f64::from(u32::try_from(total).unwrap_or(u32::MAX))
                * f64::from(u32::try_from(arrived).unwrap_or(u32::MAX))
                / f64::from(u32::try_from(pieces).unwrap_or(u32::MAX)))
                / 1_000_000.0
                / took.as_secs_f64(),
            took.as_secs_f64() / plain.fastest.as_secs_f64(),
            rate = f64::from(u32::try_from(arrived).unwrap_or(u32::MAX)) / took.as_secs_f64(),
        )
    } else {
        let state = if copied < files || arrived < pieces {
            "incomplete"
        } else {
            "completion unconfirmed"
        };
        format!(
            "{state} after {took:.2?} of observation, server kept {arrived} of {pieces} \
             planned pieces ({} missing on server)",
            pieces - arrived,
        )
    };
    let named = match measured.naming_took {
        Some(at) => format!("tree send confirmed at {at:.2?}"),
        None if copied < files => {
            "tree send check skipped because the copy stopped early".to_owned()
        }
        None => "tree send unconfirmed".to_owned(),
    };
    let live = live.map_or_else(
        || "mid-copy record not attempted".to_owned(),
        |time| format!("mid-copy record reached the server in {time:.2?}"),
    );
    format!(
        "{name}: planned {files} files, {pieces} pieces, {total} bytes; the plain copy took \
         {:.2?} at its fastest ({} copies, the slowest {:.2?}); wait budget {:.2?}, final \
         bound {allowed:.2?}; closed {copied} of {files} files locally in {copied_in:.2?} \
         ({} unstarted); {named}; {move_took}; {live}; CPU was {} on the device, {} on the \
         server, and {} in what both share; the copy thread waited for a core {:.1}% of the \
         time it was runnable",
        plain.fastest,
        plain.copies,
        plain.slowest,
        measured.waited,
        files - copied,
        cpu.device,
        cpu.server,
        cpu.shared,
        waiting.share() * 100.0,
    )
}

/// Progress at cutoff, or the move's time and its ratio over the plain copy as a pair t reads
/// from one line: `the split run: the move took 3.71s | over the plain copy 7.2x`.
///
/// A check that fails its bound has one round's log kept. A paired run can read each finished
/// round's ratio off the round itself without treating a partial observation as a move time.
fn move_metrics(name: &str, measured: &Measured, plain: &Plain) -> String {
    if !measured.finished() {
        return format!(
            "{name}: observation {:.2}s | files closed {} | files planned {} | \
             pieces kept {} | pieces planned {}",
            measured.took.as_secs_f64(),
            measured.copied,
            measured.files,
            measured.arrived,
            measured.pieces,
        );
    }
    format!(
        "{name}: the move took {:.2}s | over the plain copy {:.1}x",
        measured.took.as_secs_f64(),
        measured.took.as_secs_f64() / plain.fastest.as_secs_f64(),
    )
}

/// The move met the bound, and the record written while it moved reached the server within a
/// frame.
fn assert_move(
    lacking: &[String],
    took: Duration,
    allowed: Duration,
    live: Option<Duration>,
    report: &str,
) {
    assert!(
        lacking.is_empty() && took <= allowed,
        "the server must keep all planned pieces within {allowed:.2?}: {report}"
    );
    let live = live.expect("a record was written while the files moved");
    assert!(
        live <= LIVE_WITHIN,
        "a record written while the files moved took longer than a frame: {report}"
    );
}

/// The plain copy's files, and the copies of them timed so far: the fastest and the slowest.
struct Plain {
    dir: tempfile::TempDir,
    names: Vec<String>,
    copies: usize,
    fastest: Duration,
    slowest: Duration,
}

impl Plain {
    /// Time the copy [`COPIES`] times more, on the device's CPUs.
    fn copy_again(&mut self, device: &[usize]) {
        let (fastest, slowest) = plain_copies(self.dir.path(), &self.names, device);
        self.record_copies(fastest, slowest);
    }

    fn record_copies(&mut self, fastest: Duration, slowest: Duration) {
        self.copies += COPIES;
        self.fastest = self.fastest.min(fastest);
        self.slowest = self.slowest.max(slowest);
    }
}

/// Write this run's files into a directory, for the plain copy and as what the move copies into
/// the laptop's folder, and time the plain copy. Answers each file's path in the folder, the
/// pieces the content store makes of them, their bytes, and the plain copy.
fn prepare_files(size: &Size, device: &[usize]) -> (Vec<String>, Vec<String>, u64, Plain) {
    let plain = tempfile::tempdir().unwrap();
    let from = plain.path().join("from");
    std::fs::create_dir_all(&from).unwrap();
    let mut names = Vec::with_capacity(size.files);
    let mut blobs: Vec<String> = Vec::new();
    let mut total = 0_u64;
    for index in 0..size.files {
        let bytes = bytes_of(index, size.len_of(index));
        let name = format!("file-{index:06}.bin");
        std::fs::write(from.join(&name), &bytes).unwrap();
        // What the store makes of a new file's bytes: its manifest and the chunks it lists.
        let (manifest, _) = tilo_fs::content::build(&bytes, None);
        blobs.push(hex::encode(manifest.id()));
        blobs.extend(
            manifest
                .chunks()
                .iter()
                .map(|chunk| hex::encode(chunk.hash)),
        );
        total = total.saturating_add(bytes.len() as u64);
        names.push(name);
    }
    blobs.sort_unstable();
    blobs.dedup();

    let (fastest, slowest) = plain_copies(plain.path(), &names, device);
    let in_folder = names
        .iter()
        .enumerate()
        .map(|(index, name)| format!("folder-{}/{name}", index / 1_000))
        .collect();
    let plain = Plain {
        dir: plain,
        names,
        copies: COPIES,
        fastest,
        slowest,
    };
    (in_folder, blobs, total, plain)
}

/// How far the copy into the laptop's folder got.
#[derive(Default)]
struct Copying {
    /// How many files it wrote.
    files: AtomicUsize,
    /// Whether every file is written.
    finished: AtomicBool,
    /// Told when it finished, and when the tree named every file.
    moved: tokio::sync::Notify,
    /// Whether the tree's names of every file went out.
    named: AtomicBool,
    /// The copying thread's running and waiting for a core, while it copied.
    waiting: std::sync::Mutex<Option<Waiting>>,
}

/// How much of a file each `write` a mount is asked carries: what the kernel hands a FUSE mount
/// of a copy's writes at a time.
const WRITE_SIZE: usize = 128 * 1024;

/// How long each kind of request the copy makes of the mount took to be answered: a copy held
/// up shows in the request that holds it.
#[derive(Default)]
struct Requests {
    took: std::collections::BTreeMap<&'static str, Answered>,
    /// How long the copying thread had run and waited ready for a core when the copy began.
    began: (Duration, Duration),
}

/// The requests of one kind: how long each took, and how long the copying thread was on a core
/// for them.
#[derive(Default)]
struct Answered {
    took: Vec<Duration>,
    running: Duration,
}

impl Requests {
    fn new() -> Self {
        Self {
            took: std::collections::BTreeMap::new(),
            began: scheduled(),
        }
    }

    /// Answer `request` by `answer`, timed as one `name`.
    fn time<T>(&mut self, name: &'static str, answer: impl FnOnce() -> T) -> T {
        let running = thread_cpu();
        let at = Instant::now();
        let answered = answer();
        let took = at.elapsed();
        let kind = self.took.entry(name).or_default();
        kind.took.push(took);
        kind.running += thread_cpu().saturating_sub(running);
        answered
    }

    /// Each kind of request: how many, how long all of them took and how much of that the
    /// copying thread was on a core, and how long one took at the median, the 99th percentile
    /// and longest. Then how long the copying thread waited ready for a core in all: the time
    /// off a core that was not spent asleep on a lock, a disk or another thread.
    fn report(mut self) -> String {
        let (ran, waited) = scheduled();
        let mut lines = Vec::new();
        for (name, kind) in &mut self.took {
            let took = &mut kind.took;
            took.sort_unstable();
            let at = |share: usize| took[(took.len() - 1) * share / 100];
            let total: Duration = took.iter().sum();
            lines.push(format!(
                "{name}: {} answered in {total:.2?} ({:.2?} on a core), p50 {:.1?}, p99 {:.1?}, \
                 longest {:.2?}",
                took.len(),
                kind.running,
                at(50),
                at(99),
                took[took.len() - 1],
            ));
        }
        lines.push(format!(
            "the copying thread ran {:.2?} and waited {:.2?} for a core",
            ran.saturating_sub(self.began.0),
            waited.saturating_sub(self.began.1),
        ));
        lines.join("; ")
    }
}

/// Copy the plain copy's files into the laptop's folder one after another, as `cp` into a
/// mounted folder does: each folder is made, and each file created, written and closed, by the
/// requests the kernel makes of the mount for it, answered by the same code that answers them
/// there. A close keeps the file's bytes in the content store and its version in the tree, and
/// tells the pushes its version the moment it is the file's. A copy still going at `until` stops
/// there: the move has had what it was given.
fn copy_into_folder(
    fs: &tilo_fs::QuickFS,
    (from, names): (&Path, &[String]),
    in_folder: &[String],
    copying: &Copying,
    until: Instant,
    device: &[usize],
) {
    let pid = std::process::id();
    pin(device);
    let mut folders = std::collections::HashMap::<&str, u64>::new();
    let window = names.len().div_ceil(20).max(1);
    let (mut at, mut thread_at, mut process_at) =
        (Instant::now(), thread_cpu(), cpu_used().0.total());
    // The longest a file took from its create to its release in each window, and which: a copy
    // that stalls shows here, where the window's mean spreads it over every file.
    let mut longest = (Duration::ZERO, 0_usize);
    let mut requests = Requests::new();
    let began = Waiting::now();
    for (index, (name, path)) in names.iter().zip(in_folder).enumerate() {
        if Instant::now() >= until {
            break;
        }
        let file_at = Instant::now();
        let (folder, file) = path.split_once('/').expect("each file is in a folder");
        let parent = match folders.get(folder) {
            Some(parent) => *parent,
            None => {
                let made = requests
                    .time("mkdir", || {
                        fs.mkdir_request(
                            pid,
                            tilo_fs::namespace::ROOT_INO,
                            folder.as_bytes(),
                            0o755,
                        )
                    })
                    .unwrap_or_else(|errno| panic!("the folder makes {folder}: errno {errno}"))
                    .ino
                    .0;
                folders.insert(folder, made);
                made
            }
        };
        let bytes = requests.time("read the plain file", || {
            std::fs::read(from.join(name)).unwrap()
        });
        let (created, handle) = requests
            .time("create", || {
                fs.create_request(
                    pid,
                    parent,
                    file.as_bytes(),
                    0o644,
                    libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC,
                )
            })
            .unwrap_or_else(|errno| panic!("the folder creates {path}: errno {errno}"));
        let ino = created.ino.0;
        let mut offset = 0_u64;
        for part in bytes.chunks(WRITE_SIZE) {
            let written = requests
                .time("write", || fs.write_request(ino, handle, offset, part))
                .unwrap_or_else(|errno| panic!("the folder writes {path}: errno {errno}"));
            offset = offset.saturating_add(u64::from(written));
        }
        requests
            .time("flush", || fs.flush_request(pid, ino))
            .unwrap_or_else(|errno| panic!("the folder closes {path}: errno {errno}"));
        requests
            .time("release", || fs.release_request(ino, handle))
            .unwrap_or_else(|errno| panic!("the folder releases {path}: errno {errno}"));
        copying.files.fetch_add(1, Ordering::Relaxed);
        longest = longest.max((file_at.elapsed(), index));
        if (index + 1) % window == 0 {
            let (thread, process) = (thread_cpu(), cpu_used().0.total());
            let files = u32::try_from(window).unwrap_or(u32::MAX);
            eprintln!(
                "copied {}: per file {:.3?} ({:.3?} on the copying thread, {:.3?} in the process), \
                 the longest {:.2?} (file {})",
                index + 1,
                at.elapsed() / files,
                thread.saturating_sub(thread_at) / files,
                process.saturating_sub(process_at) / files,
                longest.0,
                longest.1,
            );
            longest = (Duration::ZERO, 0);
            (at, thread_at, process_at) = (Instant::now(), thread, process);
        }
    }
    eprintln!("the copy's requests: {}", requests.report());
    let ended = Waiting::now();
    *copying.waiting.lock().unwrap() = Some(ended.between(began));
}

/// The process's resident memory now, in megabytes: how it grows while the files move says what
/// holds on to them, where the peak says only how far it got.
fn resident_mb() -> u64 {
    let pages = std::fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|statm| statm.split_whitespace().nth(1)?.parse::<u64>().ok())
        .unwrap_or(0);
    // SAFETY: `sysconf` reads a constant of the system.
    let page = u64::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).unwrap_or(4096);
    pages.saturating_mul(page) / (1024 * 1024)
}

/// What an endpoint's UDP sockets carried so far: sends and the datagrams in them, and reads and
/// the datagrams in them. GSO and GRO batch many datagrams into one send or read.
fn link_io(endpoint: &iroh::Endpoint) -> [u64; 4] {
    let socket = &endpoint.metrics().socket;
    [
        socket.send_ip_ios.get(),
        socket.send_ip_datagrams.get(),
        socket.recv_ip_ios.get(),
        socket.recv_ip_datagrams.get(),
    ]
}

/// What `endpoint` carried since `before`, per file closed locally.
fn link_report(name: &str, endpoint: &iroh::Endpoint, before: [u64; 4], files: usize) -> String {
    let now = link_io(endpoint);
    let [sends, sent, reads, read] =
        std::array::from_fn::<u64, 4, _>(|at| now[at].saturating_sub(before[at]));
    let (files, unit) = file_unit(files);
    let per_file =
        |count: u64| f64::from(u32::try_from(count).unwrap_or(u32::MAX)) / f64::from(files);
    format!(
        "{name}: {sends} sends of {sent} datagrams ({:.1} and {:.1} {unit}), {reads} reads of \
         {read} datagrams ({:.1} and {:.1} {unit})",
        per_file(sends),
        per_file(sent),
        per_file(reads),
        per_file(read),
    )
}

/// What the kernel did for the process so far: its read and write calls, the times its threads
/// waited or were taken off a core, and its page faults. Read before and after the move, so the
/// system time it spent can be told apart by what asked for it.
#[derive(Clone, Copy, Default)]
struct Kernel {
    reads: u64,
    writes: u64,
    waits: u64,
    preempted: u64,
    faults: u64,
    /// How long the process's cgroup held it off its cores for using its share, in µs.
    throttled: u64,
}

/// What the process's cgroup says of its CPU: `field` of its `cpu.stat`, or its `cpu.max`.
fn cgroup_cpu(file: &str) -> String {
    let cgroup = std::fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
    let path = cgroup
        .lines()
        .find_map(|line| line.strip_prefix("0::"))
        .unwrap_or("/");
    std::fs::read_to_string(format!("/sys/fs/cgroup{path}/{file}")).unwrap_or_default()
}

/// The cores the move may use: those it may run on, and its cgroup's share of them.
fn cores() -> String {
    let on = std::thread::available_parallelism().map_or(0, std::num::NonZero::get);
    let share = match cgroup_cpu("cpu.max").split_whitespace().collect::<Vec<_>>()[..] {
        [quota, period] => match (quota.parse::<f64>(), period.parse::<f64>()) {
            (Ok(quota), Ok(period)) => format!("{:.1} cores", quota / period),
            _ => "no limit".to_owned(),
        },
        _ => "no cgroup limit read".to_owned(),
    };
    format!("{on} cores to run on, its cgroup's share {share}")
}

impl Kernel {
    fn now() -> Self {
        let io = std::fs::read_to_string("/proc/self/io").unwrap_or_default();
        let field = |name: &str| {
            io.lines()
                .find_map(|line| line.strip_prefix(name)?.trim().parse::<u64>().ok())
                .unwrap_or(0)
        };
        // SAFETY: an all-zero rusage is valid for `getrusage` to fill.
        let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
        // SAFETY: `usage` is a valid rusage for the call to fill.
        unsafe { libc::getrusage(libc::RUSAGE_SELF, &raw mut usage) };
        let count = |value: libc::c_long| u64::try_from(value).unwrap_or(0);
        Self {
            reads: field("syscr:"),
            writes: field("syscw:"),
            waits: count(usage.ru_nvcsw),
            preempted: count(usage.ru_nivcsw),
            faults: count(usage.ru_minflt).saturating_add(count(usage.ru_majflt)),
            throttled: cgroup_cpu("cpu.stat")
                .lines()
                .find_map(|line| line.strip_prefix("throttled_usec")?.trim().parse().ok())
                .unwrap_or(0),
        }
    }

    /// What it did since `before`, per file closed locally.
    fn report(self, before: Self, files: usize) -> String {
        let (files, unit) = file_unit(files);
        let per_file = |now: u64, then: u64| {
            f64::from(u32::try_from(now.saturating_sub(then)).unwrap_or(u32::MAX))
                / f64::from(files)
        };
        format!(
            "kernel ({unit}) answered {:.1} reads and {:.1} writes, switched {:.1} waiting \
             and {:.1} preempted threads, and took {:.1} page faults; the cgroup held it off its \
             cores {:.2?} ({})",
            per_file(self.reads, before.reads),
            per_file(self.writes, before.writes),
            per_file(self.waits, before.waits),
            per_file(self.preempted, before.preempted),
            per_file(self.faults, before.faults),
            Duration::from_micros(self.throttled.saturating_sub(before.throttled)),
            cores(),
        )
    }
}

/// The process's peak resident memory, page faults and context switches, for the report.
fn usage() -> String {
    // SAFETY: an all-zero rusage is valid for `getrusage` to fill.
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    // SAFETY: `usage` is a valid rusage for the call to fill.
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &raw mut usage) };
    format!(
        "peak RSS {} MB, {} minor and {} major page faults, {} voluntary and {} involuntary \
         context switches",
        usage.ru_maxrss / 1024,
        usage.ru_minflt,
        usage.ru_majflt,
        usage.ru_nvcsw,
        usage.ru_nivcsw,
    )
}

/// Wait until the files are copied into the folder and the laptop's pushes of their pieces are
/// answered kept, writing a record once half the files are copied in: answers how long that
/// write took to reach the server.
///
/// A push is answered by the server when it keeps the content, so the pushes still going are the
/// pieces still lacking, counted without asking the server's store: a store looked at while it is
/// written reads its whole index again for every look.
async fn wait_for_move(
    copies: &tilo_workspace_service::workspaces::Workspaces,
    hosted: &tilo_workspace_service::workspaces::Workspaces,
    workspace: &str,
    copying: &Copying,
    (started, waited): (Instant, Duration),
    (files, pieces): (usize, usize),
) -> Option<Duration> {
    let mut told = Instant::now();
    let mut live = None;
    loop {
        // Both waits are made before looking, so a push answered or a copy ended between the
        // look and the wait is not missed.
        let moved = copying.moved.notified();
        let answered = copies.content_moved();
        let going = copies.content_going(workspace);
        // Halfway through the copy, the laptop writes a record, and the server takes it in as
        // fast as when nothing else moves: content travels apart from the workspace's records.
        if live.is_none() && copying.files.load(Ordering::Relaxed).saturating_mul(2) >= files {
            let span = tracing::trace_span!(target: LIVE_SPAN, "live_record");
            live = Some(
                tracing::Instrument::instrument(
                    write_live_record(copies, hosted, workspace, "written_while_files_move"),
                    span,
                )
                .await,
            );
        }
        // While files are still copied in, every push can be answered and the move not over:
        // more versions come.
        if (copying.finished.load(Ordering::Acquire) && going == 0) || started.elapsed() >= waited {
            break;
        }
        if told.elapsed() >= Duration::from_secs(1) {
            told = Instant::now();
            eprintln!(
                "{:>6.1?}: {} files copied in, {going} of {pieces} pieces going, {} MB resident",
                started.elapsed(),
                copying.files.load(Ordering::Relaxed),
                resident_mb(),
            );
        }
        // The push moved when an answer came, or the copy or the naming ended: looked at again
        // then, and at the end of what the move is given in case one answer never comes.
        let left = waited.saturating_sub(started.elapsed());
        let _ = tokio::time::timeout(left.max(Duration::from_millis(250)), async {
            tokio::select! {
                () = answered => {}
                () = moved => {}
            }
        })
        .await;
    }
    live
}

/// Set `field` of [`LIVE_RECORD`] on the laptop, through the workspace's own write of a record,
/// and wait for the server (`hosted`) to take it in: answers how long that took.
async fn write_live_record(
    laptop: &tilo_workspace_service::workspaces::Workspaces,
    hosted: &tilo_workspace_service::workspaces::Workspaces,
    workspace: &str,
    field: &str,
) -> Duration {
    // Read from before the write until it arrives, on a task of its own, so the writes the
    // tree's names make meanwhile never fill the channel while the record is being written; any
    // other record's arrival and the tree's do not count.
    let mut writes = hosted.document_writes();
    let looked_for = workspace.to_owned();
    let arrived = tokio::spawn(async move {
        loop {
            match writes.recv().await {
                Ok(write) if write.is(&looked_for, LIVE_RECORD.0, LIVE_RECORD.1) => {
                    return Instant::now();
                }
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(missed)) => {
                    panic!("{missed} of the server's writes went by unread")
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                    panic!("the server stopped telling its writes")
                }
            }
        }
    });
    // Written as an app writes it: the workspace runs the app already, so nothing reads the
    // installed apps first.
    let (app, record) = LIVE_RECORD;
    let kind = tilo_workspace_service::workspaces::fixtures::record_kind(app);
    let written = Instant::now();
    laptop
        .author_record(workspace, (app, &kind, record), |doc| {
            use automerge::transaction::Transactable as _;
            doc.put(automerge::ROOT, field, true)
                .map_err(|error| error.to_string())
        })
        .await
        .expect("the workspace takes the laptop's write");
    let kept = written.elapsed();
    let arrived =
        tilo_test_env::within("the server takes in the record written meanwhile", arrived)
            .await
            .expect("the server's writes are read");
    eprintln!("the record was kept on the laptop in {kept:.2?}");
    arrived.saturating_duration_since(written)
}

/// Copy the files into the laptop's folder through `fs`, and once all are, wait for the tree to
/// take their names out: answers how long after `started` the copy and the naming ended, if it
/// did. Neither is waited for past what the move is given; the move's report then says how far
/// it got.
async fn copy_and_name(
    fs: Arc<tilo_fs::QuickFS>,
    tree: &tilo_fs::tree_sync::TreeSync,
    plain: &Plain,
    in_folder: Vec<String>,
    copying: &Arc<Copying>,
    (started, waited): (Instant, Duration),
    device: Vec<usize>,
) -> (Duration, Option<Duration>) {
    let (from, names, told) = (
        plain.dir.path().join("from"),
        plain.names.clone(),
        Arc::clone(copying),
    );
    let until = started.checked_add(waited).unwrap_or(started);
    tokio::task::spawn_blocking(move || {
        // This thread is the copy's: it runs, and every thread it starts reads, on the device's
        // CPUs, whatever set the blocking pool made it with.
        pin(&device);
        copy_into_folder(&fs, (&from, &names), &in_folder, &told, until, &device);
    })
    .await
    .expect("the copy into the folder ends");
    let copied = started.elapsed();
    copying.finished.store(true, Ordering::Release);
    copying.moved.notify_waiters();
    if copying.files.load(Ordering::Relaxed) == plain.names.len()
        && tree.wait_sent(waited.saturating_sub(copied)).await.is_ok()
    {
        copying.named.store(true, Ordering::Release);
        copying.moved.notify_waiters();
        return (copied, Some(started.elapsed()));
    }
    (copied, None)
}

/// Move the files into the laptop's folder of `server`'s workspace and wait until the server
/// keeps them all: the whole scenario, on whatever runtime the caller drives it from, with the
/// server's answers coming from wherever `server` runs. Answers what the move measured.
#[allow(
    clippy::too_many_arguments,
    reason = "a move's fixtures are what a scenario has, and bundling them hides which is which"
)]
async fn run_move(
    name: &str,
    laptop: &TestDevice,
    server_key: [u8; 32],
    server: &TestServer,
    plain: &Plain,
    size: &Size,
    (in_folder, blobs, total): (&[String], &[String], u64),
    cpus: &Cpus,
    batches: &Batches,
) -> Measured {
    let hosted = server
        .server
        .workspaces()
        .expect("the server holds workspaces");
    let workspace = WORKSPACE.to_string();
    let hint = host_hint(hosted, &workspace, server_key).await;

    let state = tempfile::tempdir().unwrap();
    let laptop_endpoint = device_endpoint(laptop).await;
    let server_endpoint = server.server.endpoint();
    let signer: std::sync::Arc<dyn collab_types::signer::DeviceSigner> =
        std::sync::Arc::new(laptop.sk.clone());
    let Opened { service, keys } = open_in(
        state.path(),
        Device {
            cert: &laptop.cert,
            signer: &signer,
            itself: None,
        },
        key_group::VaultKey::new([3; 32]),
        laptop_endpoint.clone(),
        |config| config,
    )
    .await
    .unwrap();
    let copies = service.workspaces().clone();
    tilo_test_env::within(
        "the laptop holds the workspace as a member copy",
        copies.hold_as_member(WORKSPACE, &hint),
    )
    .await
    .expect("the server admits the laptop's membership");

    // The laptop's files, in its content store, answered for the workspace and named by its tree.
    let store = Arc::new(
        tilo_fs::ContentStore::open(state.path().join("content"))
            .await
            .expect("the laptop's content store opens"),
    );
    let routed = tilo_workspace_service::content::routes_content(
        &copies,
        Arc::new(tilo_workspace_service::files::StoreShelf(Arc::clone(
            &store,
        ))),
    );
    let tree = tilo_workspace_service::files::start(
        &copies,
        WORKSPACE,
        &state.path().join("tree"),
        laptop.device_pubkey(),
        Some(Arc::clone(&store)),
        Some(Arc::clone(&routed.content)),
    )
    .await
    .expect("the laptop's tree opens");

    // The laptop's folder as its mount serves it: over the tree's namespace, staging writes as
    // the device's mount does, keeping what is written in the store and the tree's journal, and
    // pushing each version written to the host.
    let written = tilo_workspace_service::files::WrittenPushes::start(copies.clone(), WORKSPACE, {
        let store = Arc::clone(&store);
        Arc::new(move |version| store.local_now(version).map(|bytes| bytes.to_vec()))
    });
    let fs = Arc::new(
        tilo_fs::QuickFS::over(
            Arc::clone(&tree.namespace),
            Arc::new(tilo_fs::hydration::Hydrator::new(Arc::clone(&store))),
        )
        .with_write_stage_dir(state.path().join("write-stage"))
        .with_change_journal(tree.journal())
        .with_written_content(Arc::new(move |file, version| written.wrote(file, version))),
    );
    fs.sync_on_window(Arc::clone(&store), Some(tree.sync_journal()));

    // The record written while the files move is founded first, with the app it belongs to, so
    // the write timed then is one more change of it.
    tilo_workspace_service::workspaces::fixtures::declare_record_kind(&copies, LIVE_RECORD.0);
    tilo_workspace_service::workspaces::fixtures::runs_app(&copies, &workspace, LIVE_RECORD.0)
        .await
        .expect("the laptop's workspace runs the record's app");
    let founded = write_live_record(&copies, hosted, &workspace, "founded").await;
    eprintln!("{name}: the record to write while the files move was founded in {founded:.2?}");

    let pieces = blobs.len();
    let kept = server
        .server
        .content()
        .get(&workspace)
        .expect("the server keeps the workspace's content");
    let waited = waited_for(plain.fastest.saturating_mul(WITHIN_COPY).max(AT_LEAST));
    // The move: the files are copied into the folder, each version goes to the server as it is
    // written, the tree's names go out as they land, and the server takes in all of it.
    let copying = Arc::new(Copying::default());
    let batches_before = batches.snapshot();
    let cpu_before = sides_now(cpus);
    let threads_before = threads_now(cpus);
    let kernel_before = Kernel::now();
    let (laptop_io, server_io) = (link_io(&laptop_endpoint), link_io(&server_endpoint));
    let started = Instant::now();
    let ((copied_in, naming_took), live) = tokio::join!(
        copy_and_name(
            Arc::clone(&fs),
            &tree,
            plain,
            in_folder.to_vec(),
            &copying,
            (started, waited),
            cpus.device.clone(),
        ),
        wait_for_move(
            &copies,
            hosted,
            &workspace,
            &copying,
            (started, waited),
            (size.files, pieces),
        ),
    );
    let took = started.elapsed();
    let cpu = sides_now(cpus).since(cpu_before);
    let copied = copying.files.load(Ordering::Relaxed);
    eprintln!(
        "{name}: the threads that ran while the files moved:\n{}",
        threads_report(&threads_now(cpus), &threads_before, copied)
    );
    let waiting = copying.waiting.lock().unwrap().unwrap_or_default();
    // Each piece is asked of the server's store once, after the pushes were answered: whether it
    // is there, not only that the laptop heard it was.
    let lacking: Vec<String> = blobs
        .iter()
        .filter(|blob| !kept.has(blob.as_str()))
        .cloned()
        .collect();
    let kernel = Kernel::now().report(kernel_before, copied);
    eprintln!(
        "{name}: through the server inventory check: {}; {kernel}; {}",
        Batches::report(&batches.since(&batches_before)),
        usage()
    );
    eprintln!(
        "{name}: network through the server inventory check:\n{}\n{}",
        link_report("laptop", &laptop_endpoint, laptop_io, copied),
        link_report("server", &server_endpoint, server_io, copied),
    );

    let arrived = pieces.saturating_sub(lacking.len());
    drop(fs);
    drop(tree);
    drop(routed);
    drop(copies);
    service.shutdown().await;
    drop(service);
    drop(keys);
    // The next layout's device binds this one's key again: this endpoint is closed before it
    // goes, not left to close as it drops.
    laptop_endpoint.close().await;
    Measured {
        files: size.files,
        pieces,
        total,
        copied,
        copied_in,
        naming_took,
        cpu,
        waiting,
        arrived,
        waited,
        took,
        live,
        lacking,
    }
}

#[test]
#[ignore = "run by the files-at-disk-speed check"]
fn a_workspaces_files_reach_its_server_within_twice_a_plain_copy() {
    let (batches, span_times) = init_speed_log();
    let size = Size::chosen();
    let cpus = Cpus::chosen();
    let _ = SIDES.set(cpus.clone());
    // What both sides share in this process starts here, on every CPU the run may use: the app
    // runtime's thread, the loopback packet relay both dial, and the thread the Automerge
    // worker processes are forked from. Their work is neither side's to pin, and the CPU they
    // use is reported apart from each side's.
    let _ = tilo_rt::try_app();
    let _ = test_server::loopback();
    let device = runtime("device-rt", &cpus.device);
    let server = runtime("server-rt", &cpus.server);

    let ada = TestUser::fresh("Ada");
    let server_device = ada.enrol("home-server", DeviceCapabilities::member());
    let laptop = ada.enrol("laptop", DeviceCapabilities::primary());
    let server_key = server_device.device_pubkey();

    // The files the moves move, and the plain copy timed on the device's CPUs alone.
    let (in_folder, blobs, total, mut plain) = prepare_files(&size, &cpus.device);

    // The split run: the server on a runtime and CPUs of its own, the device on another set,
    // as the two machines of the setup this measures.
    // The thread that drives each side's work while it is set up and moved is that side's: what
    // it starts, it starts on that side's CPUs.
    pin(&cpus.server);
    let host = server.block_on(spawn_server(
        &ada,
        server_device.clone(),
        &[WORKSPACE],
        &[&laptop],
    ));
    pin(&cpus.device);
    let split = device.block_on(run_move(
        "the split run",
        &laptop,
        server_key,
        &host,
        &plain,
        &size,
        (&in_folder, &blobs, total),
        &cpus,
        &batches,
    ));
    server.block_on(async { host.server.shutdown().await });
    plain.copy_again(&cpus.device);
    if let Some(times) = &span_times {
        eprintln!(
            "time in each span, the split run including setup and shutdown:\n{}",
            times.report(split.copied)
        );
    }

    // The shared-core run: both sides on the device's runtime and CPUs, as the check measured
    // before the sides were separated. The server's CPU competes with the device's here, and the
    // ratio says by how much.
    let shared = device.block_on(async {
        let host = spawn_server(&ada, server_device, &[WORKSPACE], &[&laptop]).await;
        let measured = run_move(
            "the shared-core run",
            &laptop,
            server_key,
            &host,
            &plain,
            &size,
            (&in_folder, &blobs, total),
            &cpus,
            &batches,
        )
        .await;
        host.server.shutdown().await;
        measured
    });
    plain.copy_again(&cpus.device);

    let allowed = plain.fastest.saturating_mul(WITHIN_COPY).max(AT_LEAST);
    let split_line = move_line("the split run", &split, &plain, allowed);
    let shared_line = move_line("the shared-core run", &shared, &plain, allowed);
    eprintln!("{split_line}\n{shared_line}");
    eprintln!("{}", move_metrics("the split run", &split, &plain));
    eprintln!("{}", move_metrics("the shared-core run", &shared, &plain));
    if !cpus.separated() {
        eprintln!(
            "the sides were not separated: the CPUs this run may use are {:?}",
            cpus.device
        );
    }
    if let Some(times) = &span_times {
        eprintln!(
            "time in each span, the shared-core run including setup and shutdown:\n{}",
            times.report(shared.copied)
        );
    }
    assert_move(&split.lacking, split.took, allowed, split.live, &split_line);
}

#[test]
fn batch_counts_do_not_invent_batch_sizes() {
    let counts = BTreeMap::from([("tree.push", 2), ("pushes.read", 5)]);
    assert_eq!(
        Batches::report(&counts),
        "observed 2 tree sync passes, 0 record draft attempts, 5 content read batches"
    );
    assert_eq!(file_unit(0), (1, "total"));
    assert_eq!(file_unit(2), (2, "per closed file"));
}

#[test]
fn a_cutoff_is_reported_separately_from_a_finished_move() {
    let mut plain = Plain {
        dir: tempfile::tempdir().unwrap(),
        names: Vec::new(),
        copies: COPIES,
        fastest: Duration::from_millis(2_100),
        slowest: Duration::from_millis(2_200),
    };
    plain.record_copies(Duration::from_secs(2), Duration::from_millis(2_200));
    plain.record_copies(Duration::from_millis(2_100), Duration::from_millis(2_300));
    let allowed = plain.fastest.saturating_mul(WITHIN_COPY).max(AT_LEAST);
    let mut measured = Measured {
        files: 4,
        pieces: 8,
        total: 16_384,
        copied: 1,
        copied_in: Duration::from_millis(4_210),
        naming_took: None,
        cpu: Sides::default(),
        waiting: Waiting::default(),
        arrived: 2,
        waited: Duration::from_millis(4_200),
        took: Duration::from_millis(4_400),
        live: None,
        lacking: vec![String::new(); 6],
    };
    let line = move_line("split", &measured, &plain, allowed);
    assert!(line.contains("9 copies, the slowest 2.30s"));
    assert!(line.contains("wait budget 4.20s, final bound 4.00s"));
    assert!(line.contains("3 unstarted"));
    assert!(line.contains("tree send check skipped"));
    assert!(line.contains("mid-copy record not attempted"));
    assert!(!line.contains("MB/s"));
    assert_eq!(
        move_metrics("split", &measured, &plain),
        "split: observation 4.40s | files closed 1 | files planned 4 | pieces kept 2 | pieces planned 8"
    );

    measured.copied = 0;
    measured.arrived = 0;
    measured.lacking = vec![String::new(); measured.pieces];
    let empty = move_line("split", &measured, &plain, allowed);
    assert!(empty.contains("0 of 4 files locally"));
    assert!(empty.contains("4 unstarted"));
    assert!(empty.contains("8 missing on server"));
    assert!(!empty.contains("MB/s"));
    assert!(!move_metrics("split", &measured, &plain).contains("the move took"));

    measured.copied = measured.files;
    measured.arrived = 2;
    measured.lacking.truncate(6);
    measured.live = Some(Duration::from_millis(8));
    measured.waited = Duration::from_secs(6);
    measured.naming_took = Some(Duration::from_millis(4_300));
    assert!(move_line("split", &measured, &plain, allowed).contains("server kept 2 of 8"));
    assert!(!move_metrics("split", &measured, &plain).contains("over the plain copy"));

    measured.arrived = measured.pieces;
    measured.lacking.clear();
    measured.naming_took = None;
    assert!(move_line("split", &measured, &plain, allowed).contains("tree send unconfirmed"));
    assert!(!move_metrics("split", &measured, &plain).contains("over the plain copy"));

    measured.naming_took = Some(Duration::from_millis(4_300));
    assert_eq!(
        move_metrics("split", &measured, &plain),
        "split: the move took 4.40s | over the plain copy 2.2x"
    );
}
