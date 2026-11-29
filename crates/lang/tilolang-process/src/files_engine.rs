//! The Files app's engine work, as a package reaches it: `engine.start("transfer")` answered for
//! `so.tilo.file-explorer` by copying or moving entries into a folder on this device, and
//! `engine.call("facts")` by what a file's own header says it is: how long a recording plays, how
//! many pages a document has, and its codec and container.
//!
//! A transfer is long work — a folder of photos onto a slow drive — so it is a job: it says how
//! many bytes of how many it has written, which entry it is on, and it can be stopped, which
//! takes away the entry it was half way through so nothing half-copied is left behind. A name
//! the folder already holds is kept both ("photo (2).jpg") unless the person chose another of
//! the three answers when Files asked: skip it, or move the existing entry to the trash and put
//! the new one in its place.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde::Deserialize;

use tilolang_engine::{JobOp, JobSink, Needs, State};

use crate::files::{STOPPED, copy_tree_told, remove_tree};

/// The app this engine answers for.
pub const APP: &str = "so.tilo.file-explorer";

/// Registers the engine for the Files app, once per process.
pub fn register() {
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| tilolang_engine::register(APP, Arc::new(Transfers)));
}

/// The registry's entry for the Files app.
struct Transfers;

impl tilolang_engine::Provider for Transfers {
    /// A transfer reads and writes the files of the device the app's window is on, so it runs in
    /// the app's own process. A cloud import reads a connected account's own files through the
    /// cloud service and writes them here, so it runs here too.
    fn jobs(&self) -> &'static [JobOp] {
        const JOBS: &[JobOp] = &[
            JobOp::new("transfer", Needs::APP_STATE),
            JobOp::new("cloud-import", Needs::APP_STATE),
        ];
        JOBS
    }

    fn call(&self, op: &str, input: &str) -> Result<String, String> {
        match op {
            "facts" => facts(Path::new(input)),
            "empty-trash" => crate::files::empty_trash()
                .map(|emptied| serde_json::json!({ "emptied": emptied }).to_string()),
            "cloud-browse" => cloud_browse(input),
            other => Err(format!("`{other}` is no op this device runs for {APP}")),
        }
    }

    fn start(&self, job: &str, op: &str, input: &str, moved: JobSink) -> Result<(), String> {
        match op {
            "transfer" => {
                let ask: Ask = serde_json::from_str(input).map_err(|error| error.to_string())?;
                transfer(job, ask, moved)
            }
            "cloud-import" => {
                let ask: CloudAsk =
                    serde_json::from_str(input).map_err(|error| error.to_string())?;
                cloud_import(job, ask, moved)
            }
            other => Err(format!("`{other}` is no op this device runs for {APP}")),
        }
    }

    fn cancel(&self, job: &str) -> bool {
        cancel(job)
    }
}

/// What a cloud browse asks: the account, and the folder in it to list (`None` for its top).
#[derive(Debug, Deserialize)]
struct CloudBrowseAsk {
    account: String,
    #[serde(default)]
    folder: Option<String>,
}

/// What a cloud import is asked: the account and the folder in it the person browsed, the entries
/// they chose there, and the folder on this computer they land in.
#[derive(Debug, Deserialize)]
struct CloudAsk {
    account: String,
    #[serde(default)]
    folder: Option<String>,
    items: Vec<String>,
    to: String,
}

/// The folder `ask` names as browsing it answers it, as JSON: each entry's id, name, whether it is
/// a folder, how much it holds, and the extension a document that lives in the provider lands
/// under.
fn cloud_browse(input: &str) -> Result<String, String> {
    let ask: CloudBrowseAsk = serde_json::from_str(input).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        let socket = cloud_socket()?;
        cloud_browse_at(&socket, &ask)
    }
    #[cfg(not(unix))]
    {
        let _ = ask;
        Err("a cloud account comes over on a Linux computer for now".to_owned())
    }
}

/// The folder `ask` names, as browsing it through the service at `socket` answers it.
#[cfg(unix)]
fn cloud_browse_at(socket: &Path, ask: &CloudBrowseAsk) -> Result<String, String> {
    browse_with(ask, &mut cloud_client_at(socket)?)
}

/// The folder `ask` names, as browsing it through `client` answers it.
#[cfg(unix)]
fn browse_with(
    ask: &CloudBrowseAsk,
    client: &mut tilo_fs_client::cloud::CloudClient,
) -> Result<String, String> {
    let entries = client
        .browse(&ask.account, ask.folder.clone())
        .map_err(|error| error.to_string())?;
    let listed: Vec<serde_json::Value> = entries
        .iter()
        .map(|entry| {
            serde_json::json!({
                "key": entry.id,
                "name": entry.name,
                "folder": entry.folder,
                "size": entry.size.unwrap_or(0),
                "exported_as": entry.exported_as,
            })
        })
        .collect();
    Ok(serde_json::json!({ "entries": listed }).to_string())
}

/// A connection to the cloud service's file socket, which answers an account's browsing and its
/// items' bytes.
#[cfg(unix)]
fn cloud_client_at(socket: &Path) -> Result<tilo_fs_client::cloud::CloudClient, String> {
    tilo_fs_client::cloud::CloudClient::connect(socket).map_err(|error| error.to_string())
}

/// Where this computer's cloud service answers the file socket.
#[cfg(unix)]
fn cloud_socket() -> Result<PathBuf, String> {
    tilo_fs_client::cloud::default_files_socket()
        .ok_or_else(|| "no cloud service is running on this computer".to_owned())
}

/// The cloud imports under way, each with the flag that stops it.
fn cloud_jobs() -> &'static Mutex<BTreeMap<String, Arc<AtomicBool>>> {
    static JOBS: OnceLock<Mutex<BTreeMap<String, Arc<AtomicBool>>>> = OnceLock::new();
    JOBS.get_or_init(|| Mutex::new(BTreeMap::new()))
}

/// What a cloud import has done so far, as the window reads it: bytes written of how many, the
/// entry it is on, and each entry it put in place, by where it came from and where it landed.
#[derive(Default)]
struct CloudSaid {
    done: u64,
    total: u64,
    count: usize,
    current: String,
    placed: Vec<(String, String)>,
    error: Option<String>,
    cancelled: bool,
}

impl CloudSaid {
    /// The fields the device's job record carries as a transfer's: the same names, so the window
    /// reads a cloud import's progress and a copy's alike.
    fn detail(&self, started: std::time::Instant) -> serde_json::Value {
        let placed: Vec<serde_json::Value> = self
            .placed
            .iter()
            .map(|(from, to)| serde_json::json!({ "from": from, "to": to }))
            .collect();
        serde_json::json!({
            "done": self.done,
            "total": self.total.max(self.done),
            "items": self.placed.len(),
            "count": self.count,
            "current": self.current,
            "placed": placed,
            "visible": started.elapsed() >= SHOW_AFTER,
            "why": self.error.clone().unwrap_or_default(),
        })
    }
}

/// Starts the cloud import `id` on a thread of its own: the entries the person chose in `ask` are
/// read through the cloud service into `ask.to`, a folder on this computer, keeping a name the
/// folder holds already both. It says how far it got as it writes, and can be stopped.
fn cloud_import(id: &str, ask: CloudAsk, moved: JobSink) -> Result<(), String> {
    if ask.items.is_empty() {
        return Err("there is nothing to import".to_owned());
    }
    #[cfg(unix)]
    let socket = Some(cloud_socket()?);
    #[cfg(not(unix))]
    let socket = None;
    cloud_import_at(id, ask, socket, moved)
}

/// Starts the cloud import `id` against the service at `socket`.
fn cloud_import_at(
    id: &str,
    ask: CloudAsk,
    socket: Option<PathBuf>,
    moved: JobSink,
) -> Result<(), String> {
    let to = local(&ask.to);
    if !to.is_dir() {
        return Err(format!("{} is not a folder", to.display()));
    }
    let stop = Arc::new(AtomicBool::new(false));
    cloud_jobs()
        .lock()
        .map_err(|_| "the cloud jobs are unreadable".to_owned())?
        .insert(id.to_owned(), Arc::clone(&stop));
    let id = id.to_owned();
    std::thread::Builder::new()
        .name("files-cloud-import".to_owned())
        .spawn(move || {
            let started = std::time::Instant::now();
            let mut said = CloudSaid {
                count: ask.items.len(),
                ..CloudSaid::default()
            };
            moved.moved(State::Running, said.detail(started));
            #[cfg(unix)]
            let outcome = match socket.as_deref() {
                Some(socket) => import_chosen(&ask, &to, &stop, &mut said, &moved, started, socket),
                None => Err("a cloud account comes over on a Linux computer for now".to_owned()),
            };
            #[cfg(not(unix))]
            let outcome = {
                let _ = socket;
                import_chosen(&ask, &to, &stop, &mut said, &moved, started)
            };
            let state = match outcome {
                Err(error) => {
                    said.error = Some(error);
                    State::Failed
                }
                Ok(()) if stop.load(Ordering::Relaxed) || said.cancelled => State::Cancelled,
                Ok(()) => State::Done,
            };
            if let Ok(mut jobs) = cloud_jobs().lock() {
                jobs.remove(&id);
            }
            moved.moved(state, said.detail(started));
        })
        .map_err(|error| format!("the import did not start: {error}"))?;
    Ok(())
}

/// Imports the entries the person chose from `ask`'s folder into `to`.
#[cfg(unix)]
fn import_chosen(
    ask: &CloudAsk,
    to: &Path,
    stop: &AtomicBool,
    said: &mut CloudSaid,
    moved: &JobSink,
    started: std::time::Instant,
    socket: &Path,
) -> Result<(), String> {
    let mut client = cloud_client_at(socket)?;
    let entries = client
        .browse(&ask.account, ask.folder.clone())
        .map_err(|error| error.to_string())?;
    // How much the chosen files hold, where the provider states it: a folder's content counts as
    // it is walked, so the bar never runs past its end.
    for entry in entries.iter().filter(|entry| ask.items.contains(&entry.id)) {
        said.total = said.total.saturating_add(entry.size.unwrap_or(0));
    }
    for entry in entries.iter().filter(|entry| ask.items.contains(&entry.id)) {
        if stop.load(Ordering::Relaxed) {
            said.cancelled = true;
            return Ok(());
        }
        said.current.clone_from(&entry.name);
        if entry.folder {
            let into = free_path(to, &entry.name);
            std::fs::create_dir_all(&into)
                .map_err(|error| format!("{}: {error}", into.display()))?;
            said.placed.push((
                format!("cloud:{}:{}", ask.account, entry.id),
                into.display().to_string(),
            ));
            let mut walk = Walk {
                account: ask.account.clone(),
                stop,
                said: &mut *said,
                moved,
                started,
            };
            walk.folder(&mut client, &entry.id, &into)?;
        } else {
            let target = free_path(to, &landing_name(entry));
            let landed = client
                .fetch(&ask.account, &entry.id, &target.to_string_lossy())
                .map_err(|error| error.to_string())?;
            said.done = said.done.saturating_add(entry.size.unwrap_or(0));
            said.placed
                .push((format!("cloud:{}:{}", ask.account, entry.id), landed));
        }
        moved.moved(State::Running, said.detail(started));
    }
    Ok(())
}

#[cfg(not(unix))]
fn import_chosen(
    _ask: &CloudAsk,
    _to: &Path,
    _stop: &AtomicBool,
    _said: &mut CloudSaid,
    _moved: &JobSink,
    _started: std::time::Instant,
) -> Result<(), String> {
    Err("a cloud account comes over on a Linux computer for now".to_owned())
}

/// A cloud import's walk through one account's folders: what it reports into as it goes.
#[cfg(unix)]
struct Walk<'a> {
    account: String,
    stop: &'a AtomicBool,
    said: &'a mut CloudSaid,
    moved: &'a JobSink,
    started: std::time::Instant,
}

#[cfg(unix)]
impl Walk<'_> {
    /// Imports everything the folder `folder` of the walk's account holds into `to`, walking the
    /// folders in it.
    fn folder(
        &mut self,
        client: &mut tilo_fs_client::cloud::CloudClient,
        folder: &str,
        to: &Path,
    ) -> Result<(), String> {
        let entries = client
            .browse(&self.account, Some(folder.to_owned()))
            .map_err(|error| error.to_string())?;
        let account = self.account.clone();
        for entry in &entries {
            if self.stop.load(Ordering::Relaxed) {
                self.said.cancelled = true;
                return Ok(());
            }
            self.said.current.clone_from(&entry.name);
            if entry.folder {
                let into = free_path(to, &entry.name);
                std::fs::create_dir_all(&into)
                    .map_err(|error| format!("{}: {error}", into.display()))?;
                self.said.placed.push((
                    format!("cloud:{account}:{}", entry.id),
                    into.display().to_string(),
                ));
                self.folder(client, &entry.id, &into)?;
            } else {
                let target = free_path(to, &landing_name(entry));
                let landed = client
                    .fetch(&account, &entry.id, &target.to_string_lossy())
                    .map_err(|error| error.to_string())?;
                self.said.done = self.said.done.saturating_add(entry.size.unwrap_or(0));
                self.said
                    .placed
                    .push((format!("cloud:{account}:{}", entry.id), landed));
            }
            self.moved
                .moved(State::Running, self.said.detail(self.started));
        }
        Ok(())
    }
}

/// The name an entry lands under: its own, with the extension a document that lives in the
/// provider is exported as.
#[cfg(unix)]
fn landing_name(entry: &tilo_fs_client::cloud::CloudEntry) -> String {
    match &entry.exported_as {
        Some(extension) if !extension.is_empty() => {
            let stem = entry
                .name
                .rsplit_once('.')
                .map_or(entry.name.as_str(), |(stem, _)| stem);
            format!("{stem}.{extension}")
        }
        _ => entry.name.clone(),
    }
}

/// What the file at `path` states in its header, as JSON: `width`, `height`, `duration` in milliseconds, `pages`, `codec` and
/// `container`, each `0` or empty when it states none. A file too long to read whole is read at
/// its start and its end, where a recording often keeps its index.
fn facts(path: &Path) -> Result<String, String> {
    use std::io::{Read, Seek, SeekFrom};
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut found = tilo_content::MediaFacts::default();
    if tilo_content::has_facts(&name) {
        let mut file = std::fs::File::open(path).map_err(|error| error.to_string())?;
        let len = file.metadata().map_err(|error| error.to_string())?.len();
        let scan = tilo_content::FACTS_SCAN_BYTES as u64;
        let mut bytes = Vec::new();
        file.by_ref()
            .take(scan)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        if len > scan.saturating_mul(2) {
            let back = i64::try_from(scan)
                .ok()
                .and_then(i64::checked_neg)
                .unwrap_or(i64::MIN);
            file.seek(SeekFrom::End(back))
                .map_err(|error| error.to_string())?;
            file.read_to_end(&mut bytes)
                .map_err(|error| error.to_string())?;
        } else {
            file.read_to_end(&mut bytes)
                .map_err(|error| error.to_string())?;
        }
        found = tilo_content::facts(&name, &bytes).unwrap_or_default();
    }
    Ok(serde_json::json!({
        "width": found.width.unwrap_or(0),
        "height": found.height.unwrap_or(0),
        "duration": found.duration_ms.unwrap_or(0),
        "pages": found.page_count.unwrap_or(0),
        "codec": found.codec.unwrap_or_default(),
        "container": found.container.unwrap_or_default(),
    })
    .to_string())
}

/// What a transfer is asked to do: put the entries at `paths` into `folder`, moving them or
/// copying them, and what to do with a name the folder already holds: "skip", "replace", or
/// nothing for keeping both.
#[derive(Debug, Deserialize)]
struct Ask {
    paths: Vec<String>,
    folder: String,
    #[serde(default)]
    moving: bool,
    #[serde(default)]
    clash: String,
}

/// What to do when the folder already holds the name an entry arrives under.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Clash {
    /// Keep both: the arriving entry lands as "name (2).ext".
    #[default]
    KeepBoth,
    /// Leave the entry where it is.
    Skip,
    /// Move the entry the folder holds to this device's trash, and put the arriving one there.
    Replace,
}

impl Clash {
    /// The answer `word` names, or keeping both for anything else.
    fn of(word: &str) -> Self {
        match word {
            "skip" => Self::Skip,
            "replace" => Self::Replace,
            _ => Self::KeepBoth,
        }
    }
}

/// One transfer in flight, and how far it has got.
struct Job {
    /// When it started: a transfer the person would barely see is not worth a row that flashes
    /// and leaves, so the window shows one only once it has run [`SHOW_AFTER`].
    started: std::time::Instant,
    finished: AtomicBool,
    /// Asked to stop, and whether it stopped before it put every entry in place.
    stopped: AtomicBool,
    cancelled: AtomicBool,
    /// Bytes written, and bytes the whole transfer writes.
    done: AtomicU64,
    total: AtomicU64,
    /// Entries put in place, of how many.
    items: AtomicUsize,
    count: usize,
    /// The name of the entry it is on.
    current: Mutex<String>,
    /// Each entry it put in place, by where it came from and where it landed, in the order it
    /// did them: what an undo of the transfer moves back or takes away.
    placed: Mutex<Vec<(String, String)>>,
    error: Mutex<Option<String>>,
}

fn jobs() -> &'static Mutex<BTreeMap<String, Arc<Job>>> {
    static JOBS: OnceLock<Mutex<BTreeMap<String, Arc<Job>>>> = OnceLock::new();
    JOBS.get_or_init(|| Mutex::new(BTreeMap::new()))
}

/// How often a transfer tells how far it got while it writes.
const TELL_EVERY: std::time::Duration = std::time::Duration::from_millis(200);

/// How long a transfer runs before the window shows a row for it: a copy that finishes quicker
/// than this is done before a row could say anything, so it never flashes one.
const SHOW_AFTER: std::time::Duration = std::time::Duration::from_millis(600);

/// Starts the transfer `id` on a thread of its own, telling `moved` how far it got as it writes
/// and how it ended.
fn transfer(id: &str, ask: Ask, moved: JobSink) -> Result<(), String> {
    if ask.paths.is_empty() {
        return Err("there is nothing to put there".to_owned());
    }
    let folder = local(&ask.folder);
    if !folder.is_dir() {
        return Err(format!("{} is not a folder", folder.display()));
    }
    let id = id.to_owned();
    let job = Arc::new(Job {
        started: std::time::Instant::now(),
        finished: AtomicBool::new(false),
        stopped: AtomicBool::new(false),
        cancelled: AtomicBool::new(false),
        done: AtomicU64::new(0),
        total: AtomicU64::new(0),
        items: AtomicUsize::new(0),
        count: ask.paths.len(),
        current: Mutex::new(String::new()),
        placed: Mutex::new(Vec::new()),
        error: Mutex::new(None),
    });
    jobs()
        .lock()
        .map_err(|_| "the job table is unreadable".to_owned())?
        .insert(id, Arc::clone(&job));
    std::thread::Builder::new()
        .name("files-transfer".to_owned())
        .spawn(move || {
            let sources: Vec<PathBuf> = ask.paths.iter().map(|path| local(path)).collect();
            let clash = Clash::of(&ask.clash);
            job.total.store(
                sources.iter().map(|path| size_of(path)).sum(),
                Ordering::Relaxed,
            );
            let told = std::cell::Cell::new(std::time::Instant::now());
            // Whether a report has already said the transfer has run long enough to show: the
            // first one that crosses [`SHOW_AFTER`] goes at once, not up to a cadence later.
            let showing = std::cell::Cell::new(false);
            let tell = || {
                let visible = job.started.elapsed() >= SHOW_AFTER;
                if told.get().elapsed() >= TELL_EVERY || (visible && !showing.get()) {
                    showing.set(visible);
                    told.set(std::time::Instant::now());
                    moved.moved(State::Running, said(&job).1);
                }
            };
            moved.moved(State::Running, said(&job).1);
            for from in &sources {
                if job.stopped.load(Ordering::Relaxed) {
                    job.cancelled.store(true, Ordering::Relaxed);
                    break;
                }
                match put(&job, from, &folder, ask.moving, clash, &tell) {
                    Ok(Some(to)) => {
                        if let Ok(mut placed) = job.placed.lock() {
                            placed.push((
                                from.to_string_lossy().into_owned(),
                                to.to_string_lossy().into_owned(),
                            ));
                        }
                        job.items.fetch_add(1, Ordering::Relaxed);
                    }
                    Ok(None) => {}
                    Err(error) => {
                        if error == STOPPED {
                            job.cancelled.store(true, Ordering::Relaxed);
                        } else if let Ok(mut slot) = job.error.lock() {
                            *slot = Some(error);
                        }
                        break;
                    }
                }
            }
            job.finished.store(true, Ordering::Relaxed);
            let (state, detail) = said(&job);
            moved.moved(state, detail);
        })
        .map_err(|error| format!("the transfer did not start: {error}"))?;
    Ok(())
}

/// Puts one entry into `folder`, answering `clash` for a name the folder already holds: where it
/// landed, or `None` when the answer skipped it.
fn put(
    job: &Job,
    from: &Path,
    folder: &Path,
    moving: bool,
    clash: Clash,
    tell: &dyn Fn(),
) -> Result<Option<PathBuf>, String> {
    let name = from
        .file_name()
        .ok_or_else(|| format!("{} has no name", from.display()))?;
    if let Ok(mut current) = job.current.lock() {
        *current = name.to_string_lossy().into_owned();
    }
    if from.is_dir() && folder.starts_with(from) {
        return Err(format!("{} cannot go into itself", from.display()));
    }
    let held = folder.join(name);
    if held.symlink_metadata().is_ok() && moving && from == held {
        // A move of an entry onto itself changes nothing, and is no clash to answer.
        return Ok(None);
    }
    let to = if held.symlink_metadata().is_ok() {
        match clash {
            Clash::Skip => return Ok(None),
            Clash::Replace => {
                replace_held(&held)?;
                held
            }
            Clash::KeepBoth => free_path(folder, &name.to_string_lossy()),
        }
    } else {
        held
    };
    // A move on one disk is a rename, at once whatever it holds.
    if moving && std::fs::rename(from, &to).is_ok() {
        job.done.fetch_add(size_of(&to), Ordering::Relaxed);
        return Ok(Some(to));
    }
    let copied = copy_tree_told(from, &to, &mut |bytes| {
        job.done.fetch_add(bytes, Ordering::Relaxed);
        tell();
        !job.stopped.load(Ordering::Relaxed)
    });
    if let Err(error) = copied {
        // What a stopped or failed copy wrote is taken away: the folder holds the entry whole
        // or not at all.
        if to.symlink_metadata().is_ok() {
            let _ = remove_tree(&to);
        }
        return Err(error);
    }
    if moving {
        // Across disks a move is a copy, and the original goes once the copy is whole.
        remove_tree(from)?;
    }
    Ok(Some(to))
}

/// Takes away the entry `held`, which an arriving one replaces: into this device's trash where it
/// keeps one, and removed where it keeps none.
fn replace_held(held: &Path) -> Result<(), String> {
    match crate::files::trash(&held.to_string_lossy()) {
        Ok(_) => Ok(()),
        Err(_) if held.symlink_metadata().is_err() => Ok(()),
        Err(why) if why == "this device has no data folder" => remove_tree(held),
        Err(why) => Err(format!("{} cannot be replaced: {why}", held.display())),
    }
}

/// `name` in `folder`, or the first of "name (2).ext", "name (3).ext"… the folder does not hold.
fn free_path(folder: &Path, name: &str) -> PathBuf {
    let taken = |path: &Path| path.symlink_metadata().is_ok();
    let first = folder.join(name);
    if !taken(&first) {
        return first;
    }
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, format!(".{extension}")),
        _ => (name, String::new()),
    };
    (2..u32::MAX)
        .map(|n| folder.join(format!("{stem} ({n}){extension}")))
        .find(|path| !taken(path))
        .unwrap_or(first)
}

/// How many bytes the entry at `path` holds, folders and all; links count as nothing.
fn size_of(path: &Path) -> u64 {
    let Ok(meta) = path.symlink_metadata() else {
        return 0;
    };
    if meta.is_dir() {
        std::fs::read_dir(path).map_or(0, |items| {
            items
                .filter_map(Result::ok)
                .map(|item| size_of(&item.path()))
                .sum()
        })
    } else if meta.is_file() {
        meta.len()
    } else {
        0
    }
}

/// How far a transfer has got: its state, and as its fields the bytes and entries done of how
/// many, the entry it is on, whether the window should show its row yet, and what failed.
fn said(job: &Job) -> (State, serde_json::Value) {
    let error = job.error.lock().ok().and_then(|error| error.clone());
    let finished = job.finished.load(Ordering::Relaxed);
    let (state, error) = if let Some(error) = error {
        (State::Failed, error)
    } else if finished && job.cancelled.load(Ordering::Relaxed) {
        (State::Cancelled, String::new())
    } else if finished {
        (State::Done, String::new())
    } else {
        (State::Running, String::new())
    };
    let current = job
        .current
        .lock()
        .map(|current| current.clone())
        .unwrap_or_default();
    let placed: Vec<serde_json::Value> = job
        .placed
        .lock()
        .map(|placed| {
            placed
                .iter()
                .map(|(from, to)| serde_json::json!({ "from": from, "to": to }))
                .collect()
        })
        .unwrap_or_default();
    (
        state,
        serde_json::json!({
            "done": job.done.load(Ordering::Relaxed),
            "total": job.total.load(Ordering::Relaxed),
            "items": job.items.load(Ordering::Relaxed),
            "count": job.count,
            "current": current,
            "placed": placed,
            "visible": job.started.elapsed() >= SHOW_AFTER,
            "why": error,
        }),
    )
}

/// Stops a transfer between chunks: the entry it was on is taken away. False when it is not
/// this device's or it had finished.
pub fn cancel(job: &str) -> bool {
    if let Ok(known) = jobs().lock()
        && let Some(state) = known.get(job)
    {
        if state.finished.load(Ordering::Relaxed) {
            return false;
        }
        state.stopped.store(true, Ordering::Relaxed);
        return true;
    }
    // A cloud import stops the same way, between the entries it writes.
    if let Ok(known) = cloud_jobs().lock()
        && let Some(stop) = known.get(job)
    {
        stop.store(true, Ordering::Relaxed);
        return true;
    }
    false
}

/// `path` as a path on this computer, as the window names it: `~` and `~/...` are the person's home
/// folder.
fn local(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix('~')
        && let Some(home) = tilo_paths::home()
    {
        let rest = rest.trim_start_matches('/');
        return if rest.is_empty() {
            home
        } else {
            home.join(rest)
        };
    }
    PathBuf::from(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A transfer started, and what it tells as it moves: its job, and its last move once it
    /// ended.
    struct Started {
        job: String,
        ended: std::sync::mpsc::Receiver<serde_json::Value>,
    }

    /// Waits for the transfer to end, answering its last move: its state beside its fields.
    fn finished(started: &Started) -> serde_json::Value {
        started
            .ended
            .recv_timeout(std::time::Duration::from_secs(20))
            .expect("the transfer finishes")
    }

    #[test]
    fn a_documents_pages_are_what_its_header_states() {
        let dir = tempfile::tempdir().expect("a folder");
        let pdf = dir.path().join("plan.pdf");
        std::fs::write(
            &pdf,
            b"%PDF-1.7 /Type /Pages /Type /Page /Type /Page /Type /Page\n",
        )
        .expect("a file");
        let said: serde_json::Value =
            serde_json::from_str(&facts(&pdf).expect("it reads")).expect("json");
        assert_eq!(said["pages"], 3);
        assert_eq!(said["container"], "pdf");
        let plain = dir.path().join("notes.txt");
        std::fs::write(&plain, "notes").expect("a file");
        let said: serde_json::Value =
            serde_json::from_str(&facts(&plain).expect("it reads")).expect("json");
        assert_eq!(
            (said["pages"].clone(), said["codec"].clone()),
            (0.into(), "".into())
        );
    }

    fn started(paths: &[&Path], folder: &Path, moving: bool) -> Started {
        started_answering(paths, folder, moving, "")
    }

    fn started_answering(paths: &[&Path], folder: &Path, moving: bool, clash: &str) -> Started {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let job = format!("transfer-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        let ask = Ask {
            paths: paths
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect(),
            folder: folder.to_string_lossy().into_owned(),
            moving,
            clash: clash.to_owned(),
        };
        let (tell, ended) = std::sync::mpsc::channel();
        let tell = Mutex::new(tell);
        let moved = JobSink::new(move |state, mut detail| {
            if state.ended() {
                detail["state"] = state.word().into();
                let _ = tell.lock().unwrap().send(detail);
            }
        });
        transfer(&job, ask, moved).expect("it starts");
        Started { job, ended }
    }

    #[test]
    fn a_transfer_shows_a_row_only_once_it_has_run_long_enough_to_be_worth_one() {
        let job = |started| Job {
            started,
            finished: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
            cancelled: AtomicBool::new(false),
            done: AtomicU64::new(0),
            total: AtomicU64::new(0),
            items: AtomicUsize::new(0),
            count: 1,
            current: Mutex::new(String::new()),
            placed: Mutex::new(Vec::new()),
            error: Mutex::new(None),
        };
        let just_started = job(std::time::Instant::now());
        assert_eq!(
            said(&just_started).1["visible"],
            false,
            "a copy the person would barely see says nothing yet"
        );
        let long_ago = std::time::Instant::now()
            .checked_sub(SHOW_AFTER + std::time::Duration::from_millis(50))
            .expect("the clock holds");
        assert_eq!(
            said(&job(long_ago)).1["visible"],
            true,
            "one still running after the delay shows its row"
        );
    }

    #[test]
    fn a_copy_says_how_far_it_got_and_keeps_a_taken_name_both() {
        let dir = tempfile::tempdir().expect("a folder");
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        std::fs::create_dir_all(from.join("album")).expect("folders");
        std::fs::create_dir_all(&to).expect("folders");
        std::fs::write(from.join("album/a.jpg"), vec![1_u8; 3 << 20]).expect("a picture");
        std::fs::write(from.join("notes.txt"), b"notes").expect("notes");
        std::fs::write(to.join("notes.txt"), b"older notes").expect("older notes");

        let state = finished(&started(
            &[&from.join("album"), &from.join("notes.txt")],
            &to,
            false,
        ));
        assert_eq!(state["state"], "done", "{state}");
        assert_eq!(state["total"], (3 << 20) + 5);
        assert_eq!(state["done"], state["total"], "every byte is counted");
        assert_eq!(
            (state["items"].clone(), state["count"].clone()),
            (2.into(), 2.into())
        );
        assert_eq!(
            std::fs::read(to.join("album/a.jpg"))
                .expect("the copy")
                .len(),
            3 << 20
        );
        assert_eq!(
            std::fs::read(to.join("notes.txt")).expect("kept"),
            b"older notes"
        );
        assert_eq!(
            std::fs::read(to.join("notes (2).txt")).expect("the copy"),
            b"notes"
        );
        // Each entry it put in place says where it came from and where it landed, which is what
        // an undo of the paste moves back or takes away.
        let placed = state["placed"].as_array().expect("the placed entries");
        assert_eq!(placed.len(), 2, "{state}");
        assert_eq!(
            placed[1]["from"],
            serde_json::json!(from.join("notes.txt").to_string_lossy())
        );
        assert_eq!(
            placed[1]["to"],
            serde_json::json!(to.join("notes (2).txt").to_string_lossy())
        );
        assert!(
            from.join("notes.txt").exists(),
            "a copy leaves the original"
        );
    }

    #[test]
    fn a_clashing_name_is_skipped_when_the_person_chose_skip() {
        let dir = tempfile::tempdir().expect("a folder");
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        std::fs::create_dir_all(&from).expect("folders");
        std::fs::create_dir_all(&to).expect("folders");
        std::fs::write(from.join("notes.txt"), b"new notes").expect("notes");
        std::fs::write(to.join("notes.txt"), b"older notes").expect("older notes");

        let state = finished(&started_answering(
            &[&from.join("notes.txt")],
            &to,
            false,
            "skip",
        ));
        assert_eq!(state["state"], "done", "{state}");
        assert_eq!(
            std::fs::read(to.join("notes.txt")).expect("kept"),
            b"older notes",
            "the entry the folder held stays as it was"
        );
        assert!(
            !to.join("notes (2).txt").exists(),
            "a skipped entry lands nowhere"
        );
        assert!(
            from.join("notes.txt").exists(),
            "a skipped copy leaves its source"
        );
    }

    #[test]
    fn a_clashing_name_is_replaced_when_the_person_chose_replace() {
        let dir = tempfile::tempdir().expect("a folder");
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        std::fs::create_dir_all(&from).expect("folders");
        std::fs::create_dir_all(&to).expect("folders");
        std::fs::write(from.join("notes.txt"), b"new notes").expect("notes");
        std::fs::write(to.join("notes.txt"), b"older notes").expect("older notes");

        let state = finished(&started_answering(
            &[&from.join("notes.txt")],
            &to,
            false,
            "replace",
        ));
        assert_eq!(state["state"], "done", "{state}");
        assert_eq!(
            std::fs::read(to.join("notes.txt")).expect("the new one"),
            b"new notes",
            "the arriving entry takes the name"
        );
        assert!(
            !to.join("notes (2).txt").exists(),
            "replace leaves one entry, not two"
        );
    }

    #[test]
    fn a_move_leaves_nothing_behind() {
        let dir = tempfile::tempdir().expect("a folder");
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        std::fs::create_dir_all(&from).expect("folders");
        std::fs::create_dir_all(&to).expect("folders");
        std::fs::write(from.join("report.pdf"), b"report").expect("a file");

        let state = finished(&started(&[&from.join("report.pdf")], &to, true));
        assert_eq!(state["state"], "done", "{state}");
        assert_eq!(state["done"], 6);
        assert!(to.join("report.pdf").exists() && !from.join("report.pdf").exists());
    }

    #[test]
    fn a_folder_does_not_go_into_itself() {
        let dir = tempfile::tempdir().expect("a folder");
        let album = dir.path().join("album");
        std::fs::create_dir_all(album.join("inner")).expect("folders");

        let state = finished(&started(&[&album], &album.join("inner"), true));
        assert_eq!(state["state"], "failed", "{state}");
        assert!(album.join("inner").is_dir(), "nothing moved");
    }

    #[test]
    fn a_stopped_copy_leaves_no_half_written_file() {
        let dir = tempfile::tempdir().expect("a folder");
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        std::fs::create_dir_all(&from).expect("folders");
        std::fs::create_dir_all(&to).expect("folders");
        std::fs::write(from.join("film.mkv"), vec![7_u8; 64 << 20]).expect("a film");

        let job = started(&[&from.join("film.mkv")], &to, false);
        // Stopped before it wrote the whole film, or after: either way the folder holds the
        // film whole or not at all.
        cancel(&job.job);
        let state = finished(&job);
        if state["state"] == "cancelled" {
            assert!(!to.join("film.mkv").exists(), "the half copy is taken away");
        } else {
            assert_eq!(state["state"], "done", "{state}");
            assert_eq!(
                std::fs::read(to.join("film.mkv")).expect("whole").len(),
                64 << 20
            );
        }
        assert_eq!(
            std::fs::read(from.join("film.mkv")).expect("kept").len(),
            64 << 20
        );
        assert!(!cancel(&job.job), "a finished transfer stops no more");
    }

    #[test]
    fn an_unknown_job_is_refused() {
        assert!(!cancel("transfer-none"));
    }

    #[cfg(unix)]
    mod cloud {
        use super::super::*;
        use std::os::unix::net::UnixListener;
        use tilo_fs_client::cloud::{CLOUD_FRAMING, CloudEntry, CloudRequest, CloudResponse};

        fn entry(id: &str, name: &str, folder: bool, size: Option<u64>) -> CloudEntry {
            CloudEntry {
                id: id.into(),
                name: name.into(),
                folder,
                size,
                modified: None,
                exported_as: None,
            }
        }

        /// A cloud service answering what an account holds: a folder `Trip` with a ticket in it,
        /// and a `notes.txt` beside it, whose bytes are written where a fetch names.
        fn service(path: &Path) -> std::thread::JoinHandle<()> {
            let listener = UnixListener::bind(path).expect("the service's socket");
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    let Ok(mut stream) = stream else { return };
                    while let Ok(Some(request)) =
                        CLOUD_FRAMING.read_value::<_, CloudRequest>(&mut stream)
                    {
                        let response = match request {
                            CloudRequest::Browse { folder, .. } => {
                                CloudResponse::Entries(match folder.as_deref() {
                                    None => vec![
                                        entry("trip", "Trip", true, None),
                                        entry("notes", "notes.txt", false, Some(5)),
                                    ],
                                    Some("trip") => {
                                        vec![entry("ticket", "ticket.pdf", false, Some(8))]
                                    }
                                    Some(_) => Vec::new(),
                                })
                            }
                            CloudRequest::Fetch { item, to, .. } => {
                                let bytes = if item == "ticket" { 8 } else { 5 };
                                std::fs::write(&to, vec![b'x'; bytes]).expect("a fetched file");
                                CloudResponse::Fetched(to)
                            }
                            other => CloudResponse::Error(format!("unexpected {other:?}")),
                        };
                        CLOUD_FRAMING
                            .write_value(&mut stream, &response)
                            .expect("an answer");
                    }
                }
            })
        }

        #[test]
        fn a_cloud_folder_is_browsed_and_its_entries_imported_under_their_names() {
            let dir = tempfile::tempdir().expect("a folder");
            let socket = dir.path().join("cloud.sock");
            let _service = service(&socket);
            let ask = CloudBrowseAsk {
                account: "a".into(),
                folder: None,
            };
            let listed: serde_json::Value =
                serde_json::from_str(&cloud_browse_at(&socket, &ask).expect("it browses"))
                    .expect("json");
            assert_eq!(listed["entries"][0]["name"], "Trip");
            assert_eq!(listed["entries"][0]["folder"], true);
            assert_eq!(listed["entries"][1]["size"], 5);

            let to = dir.path().join("Downloads");
            std::fs::create_dir_all(&to).expect("a folder");
            let ask = CloudAsk {
                account: "a".into(),
                folder: None,
                items: vec!["notes".into(), "trip".into()],
                to: to.display().to_string(),
            };
            let (tell, told) = std::sync::mpsc::channel();
            let tell = Mutex::new(tell);
            let moved = JobSink::new(move |state, mut detail| {
                if state.ended() {
                    detail["state"] = state.word().into();
                    let _ = tell.lock().unwrap().send(detail);
                }
            });
            cloud_import_at("cloud-1", ask, Some(socket), moved).expect("it starts");
            let said = told
                .recv_timeout(std::time::Duration::from_secs(20))
                .expect("the import ends");
            assert_eq!(said["state"], "done", "{said}");
            assert_eq!(
                std::fs::read(to.join("notes.txt")).expect("the imported file"),
                vec![b'x'; 5]
            );
            assert_eq!(
                std::fs::read(to.join("Trip/ticket.pdf"))
                    .expect("the imported document")
                    .len(),
                8
            );
            assert_eq!(
                said["placed"].as_array().expect("placed").len(),
                3,
                "the folder, the file beside it, and the document inside it: {said}"
            );
            assert_eq!(
                said["visible"], false,
                "a quick import is done before a row is worth one"
            );
        }
    }
}
