//! A workspace's files move from a device to the server that hosts the workspace about as fast
//! as a plain copy of the same bytes over the same link.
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
//! the code gave. The copy runs several times, before the move and after it, and the move is
//! held to the fastest: on a machine others share, that is what the machine can do, and the
//! slower copies are what its neighbours took from it at the time.
//!
//! Only the `files-at-disk-speed` check runs it, until the content path meets the bound: it runs
//! 10k files by default, and the full size (100k pieces, 3 GB) with `TILO_FILES_SPEED=full`.
//! `TILO_FILES_SPEED_LOG` (a tracing filter) logs while the files move, and
//! `TILO_FILES_SPEED_SPANS` (another) reports how long the move spent in each span it enables,
//! such as `tilo_fs=trace,tilo_content=trace` for the content path's.

use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use tilo_server_protocol::WorkspaceId;
use tilo_workspace_service::own_device::{Device, Opened, open_in};

use crate::keep::common::{TestUser, device_endpoint, spawn_server};
use tilo_user_identity::DeviceCapabilities;

const WORKSPACE: WorkspaceId = WorkspaceId::from_u128(0x0066_696c_6573_7065_6564);

/// How long the move may take against the plain copy of the same bytes.
const WITHIN_COPY: u32 = 2;
/// The least time the move is given: a copy of a few hundred megabytes takes a fraction of a
/// second, and setting up the first asks of a sync is not what is measured.
const AT_LEAST: Duration = Duration::from_secs(3);

/// How many times the plain copy runs before the move, and again after it.
const COPIES: usize = 3;

/// How long a record written while the files move takes to reach the server: a frame. Content
/// travels apart from the workspace's records, so a bulk transfer holds no write back.
const LIVE_WITHIN: Duration = Duration::from_millis(16);

/// The record the laptop writes while the files move: a message in the workspace's chat, as a
/// person writes one while a copy runs.
const LIVE_RECORD: (&str, &str) = (crate::keep::common::CHAT, "c_general");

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
/// each into a directory of its own that is removed after.
fn plain_copies(plain: &Path, names: &[String]) -> (Duration, Duration) {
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

/// The CPU time a process used so far, user and system, read from its `stat`.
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

/// The CPU time used since `before`: this process's, and its children's together.
fn cpu_since(before: &CpuUsed) -> (Cpu, Cpu) {
    let (own, children) = cpu_used();
    let workers = children
        .iter()
        .map(|(pid, used)| used.since(before.1.get(pid).copied().unwrap_or_default()))
        .fold(Cpu::default(), Cpu::add);
    (own.since(before.0), workers)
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
/// the spans to time, their totals reported once the move ends ([`SpanTimes`]): each a tracing
/// filter. The batches the move went out in are counted in every run ([`Batches`]).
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

/// How many batches the move went out in, by the span each batch is made in: the tree sync's
/// passes, the records drafted (each document of the tree written, and the record written
/// meanwhile), and the pushes of content to the server.
#[derive(Default)]
struct Batches(std::sync::Mutex<BTreeMap<&'static str, u64>>);

impl Batches {
    const COUNTED: [&str; 3] = ["tree.push", "peer.draft", "pushes.read"];

    fn of(&self, name: &str) -> u64 {
        self.0.lock().unwrap().get(name).copied().unwrap_or(0)
    }

    /// How many of each batch went, and how much one held on average.
    fn report(&self, (files, pieces, total): (usize, usize, u64)) -> String {
        let mean = |of: u64, count: u64| {
            f64::from(u32::try_from(of).unwrap_or(u32::MAX))
                / f64::from(u32::try_from(count.max(1)).unwrap_or(u32::MAX))
        };
        let (passes, drafts, pushes) = (
            self.of("tree.push"),
            self.of("peer.draft"),
            self.of("pushes.read"),
        );
        let files = u64::try_from(files).unwrap_or(u64::MAX);
        let pieces = u64::try_from(pieces).unwrap_or(u64::MAX);
        format!(
            "{passes} passes of the tree sync, {drafts} records drafted ({:.1} files each), \
             {pushes} content pushes ({:.1} pieces, {:.2} MB each)",
            mean(files, drafts),
            mean(pieces, pushes),
            mean(total / 1_000, pushes) / 1_000.0,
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
    std::sync::Mutex<BTreeMap<&'static str, Spent>>,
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
        let spent = times.entry(span.name()).or_default();
        spent.count = spent.count.saturating_add(1);
        spent.wall = spent.wall.saturating_add(wall);
        spent.cpu = spent.cpu.saturating_add(cpu);
        spent.longest = spent.longest.max(wall);
    }
}

impl SpanTimes {
    /// Each span's count, and its time and CPU time per file moved and each time.
    fn report(&self, files: usize) -> String {
        use std::fmt::Write as _;
        let files = u32::try_from(files.max(1)).unwrap_or(u32::MAX);
        let mut report = String::new();
        for (name, spent) in self.0.lock().unwrap().iter() {
            let each = spent.count.max(1);
            let _ = writeln!(
                report,
                "{name}: {} in {:.2?} ({:.2?} CPU), per file {:.3?} ({:.3?} CPU), each {:.3?} ({:.3?} CPU), longest {:.2?}",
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
        let _ = writeln!(
            report,
            "the record written while the files moved, each span from its start to its end:"
        );
        for (name, lived) in self.1.lock().unwrap().iter() {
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

/// What a move measured, for its report.
struct Figures {
    files: usize,
    pieces: usize,
    total: u64,
    copy_took: Duration,
    copy_slowest: Duration,
    /// How many files were copied into the folder, when the copy ended, and when the tree had
    /// taken their names out.
    copied: usize,
    copied_in: Duration,
    naming_took: Option<Duration>,
    /// The CPU this process used, and its workers beside it.
    cpu: (Cpu, Cpu),
    arrived: usize,
    took: Duration,
    rate: f64,
    live: Option<Duration>,
}

fn move_report(figures: &Figures) -> String {
    let Figures {
        files,
        pieces,
        total,
        copy_took,
        copy_slowest,
        copied,
        copied_in,
        naming_took,
        cpu,
        arrived,
        took,
        rate,
        live,
    } = *figures;
    // A move cut off at the bound kept fewer pieces than it was moving: its time is the bound it
    // was given, not the move, so it has no rate and no ratio to the copy.
    let move_took = if arrived == pieces {
        format!(
            "kept {arrived} of {pieces} pieces in {took:.2?} ({rate:.0} pieces/s, {:.1} MB/s, \
             {:.1}x the copy)",
            (f64::from(u32::try_from(total).unwrap_or(u32::MAX))
                * f64::from(u32::try_from(arrived).unwrap_or(u32::MAX))
                / f64::from(u32::try_from(pieces).unwrap_or(u32::MAX)))
                / 1_000_000.0
                / took.as_secs_f64(),
            took.as_secs_f64() / copy_took.as_secs_f64(),
        )
    } else {
        format!("kept {arrived} of {pieces} pieces in {took:.2?}, not finished")
    };
    format!(
        "{} files, {pieces} pieces, {} MB: the plain copy took {copy_took:.2?} at its fastest \
         ({} copies, the slowest {copy_slowest:.2?}); the move copied {copied} into the folder in \
         {copied_in:.2?}, its tree named them all at the server after {naming_took:.2?}, and the \
         server {move_took}, using {} of CPU and {} more in its workers; a record \
         written meanwhile took {live:.2?}",
        files,
        total / 1_000_000,
        COPIES * 2,
        cpu.0,
        cpu.1,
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
        "the move took more than {WITHIN_COPY}x the plain copy ({allowed:.2?}): {report}"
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
    fastest: Duration,
    slowest: Duration,
}

impl Plain {
    /// Time the copy [`COPIES`] times more.
    fn copy_again(&mut self) {
        let (fastest, slowest) = plain_copies(self.dir.path(), &self.names);
        self.fastest = self.fastest.min(fastest);
        self.slowest = self.slowest.max(slowest);
    }
}

/// Write this run's files into a directory, for the plain copy and as what the move copies into
/// the laptop's folder, and time the plain copy. Answers each file's path in the folder, the
/// pieces the content store makes of them, their bytes, and the plain copy.
fn prepare_files(size: &Size) -> (Vec<String>, Vec<String>, u64, Plain) {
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

    let (fastest, slowest) = plain_copies(plain.path(), &names);
    let in_folder = names
        .iter()
        .enumerate()
        .map(|(index, name)| format!("folder-{}/{name}", index / 1_000))
        .collect();
    let plain = Plain {
        dir: plain,
        names,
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

/// How long this thread has run on a core and waited ready for one, from the scheduler.
fn scheduled() -> (Duration, Duration) {
    let stat = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap_or_default();
    let mut fields = stat
        .split_whitespace()
        .map(|n| n.parse::<u64>().unwrap_or(0));
    let mut next = || Duration::from_nanos(fields.next().unwrap_or(0));
    (next(), next())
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
) {
    let pid = std::process::id();
    let mut folders = std::collections::HashMap::<&str, u64>::new();
    let window = names.len().div_ceil(20).max(1);
    let (mut at, mut thread_at, mut process_at) =
        (Instant::now(), thread_cpu(), cpu_used().0.total());
    // The longest a file took from its create to its release in each window, and which: a copy
    // that stalls shows here, where the window's mean spreads it over every file.
    let mut longest = (Duration::ZERO, 0_usize);
    let mut requests = Requests::new();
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

/// What `endpoint` carried since `before`, per file moved.
fn link_report(name: &str, endpoint: &iroh::Endpoint, before: [u64; 4], files: usize) -> String {
    let now = link_io(endpoint);
    let [sends, sent, reads, read] =
        std::array::from_fn::<u64, 4, _>(|at| now[at].saturating_sub(before[at]));
    let per_file = |count: u64| {
        f64::from(u32::try_from(count).unwrap_or(u32::MAX))
            / f64::from(u32::try_from(files.max(1)).unwrap_or(u32::MAX))
    };
    format!(
        "{name}: {sends} sends of {sent} datagrams ({:.1} and {:.1} per file), {reads} reads of \
         {read} datagrams ({:.1} and {:.1} per file)",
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

    /// What it did since `before`, per file moved.
    fn report(self, before: Self, files: usize) -> String {
        let per_file = |now: u64, then: u64| {
            f64::from(u32::try_from(now.saturating_sub(then)).unwrap_or(u32::MAX))
                / f64::from(u32::try_from(files.max(1)).unwrap_or(u32::MAX))
        };
        format!(
            "per file the kernel answered {:.1} reads and {:.1} writes, switched {:.1} waiting \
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
) -> (Duration, Option<Duration>) {
    let (from, names, told) = (
        plain.dir.path().join("from"),
        plain.names.clone(),
        Arc::clone(copying),
    );
    let until = started.checked_add(waited).unwrap_or(started);
    tokio::task::spawn_blocking(move || {
        copy_into_folder(&fs, (&from, &names), &in_folder, &told, until);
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

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
#[ignore = "run by the files-at-disk-speed check"]
async fn a_workspaces_files_reach_its_server_within_twice_a_plain_copy() {
    let (batches, span_times) = init_speed_log();
    let size = Size::chosen();
    let ada = TestUser::fresh("Ada");
    let server_device = ada.enrol("home-server", DeviceCapabilities::member());
    let laptop = ada.enrol("laptop", DeviceCapabilities::primary());
    let server_key = server_device.device_pubkey();
    let server = spawn_server(&ada, server_device, &[WORKSPACE], &[&laptop]).await;
    let hosted = server
        .server
        .workspaces()
        .expect("the server holds workspaces");
    let workspace = WORKSPACE.to_string();
    let hint = host_hint(hosted, &workspace, server_key).await;

    let state = tempfile::tempdir().unwrap();
    let laptop_endpoint = device_endpoint(&laptop).await;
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
    eprintln!("the record to write while the files move was founded in {founded:.2?}");

    // The files in a directory, for the plain copy and to copy into the folder.
    let (in_folder, blobs, total, mut plain) = prepare_files(&size);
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
    let cpu_before = cpu_used();
    let kernel_before = Kernel::now();
    let (laptop_io, server_io) = (link_io(&laptop_endpoint), link_io(&server_endpoint));
    let started = Instant::now();
    let ((copied_in, naming_took), live) = tokio::join!(
        copy_and_name(
            Arc::clone(&fs),
            &tree,
            &plain,
            in_folder,
            &copying,
            (started, waited)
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
    // Each piece is asked of the server's store once, after the pushes were answered: whether it
    // is there, not only that the laptop heard it was.
    let lacking: Vec<String> = blobs.into_iter().filter(|blob| !kept.has(blob)).collect();
    let took = started.elapsed();
    let cpu = cpu_since(&cpu_before);
    let kernel = Kernel::now().report(kernel_before, size.files);
    plain.copy_again();
    let copy_took = plain.fastest;
    let allowed = copy_took.saturating_mul(WITHIN_COPY).max(AT_LEAST);
    let arrived = pieces - lacking.len();
    let rate = f64::from(u32::try_from(arrived).unwrap_or(u32::MAX)) / took.as_secs_f64();
    let report = move_report(&Figures {
        files: size.files,
        pieces,
        total,
        copy_took,
        copy_slowest: plain.slowest,
        copied: copying.files.load(Ordering::Relaxed),
        copied_in,
        naming_took,
        cpu,
        arrived,
        took,
        rate,
        live,
    });
    eprintln!(
        "{report}; {}; {kernel}; {}",
        batches.report((size.files, pieces, total)),
        usage()
    );
    eprintln!(
        "{}\n{}",
        link_report("laptop", &laptop_endpoint, laptop_io, size.files),
        link_report("server", &server_endpoint, server_io, size.files),
    );
    if let Some(times) = &span_times {
        eprintln!("time in each span:\n{}", times.report(size.files));
    }
    assert_move(&lacking, took, allowed, live, &report);

    drop(fs);
    drop(tree);
    drop(routed);
    drop(copies);
    service.shutdown().await;
    drop(keys);
}
