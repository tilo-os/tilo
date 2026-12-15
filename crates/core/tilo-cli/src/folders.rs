//! `tilo folders`: the workspaces this computer keeps a synced folder of.
//!
//! Each of the person's workspaces has one folder, the same everywhere: on
//! Tilo OS at `/var/workspace`, on any other computer logged in with
//! `tilo login` at `~/<workspace>` by default. The daemon `tilo login` leaves
//! running (`tilo-runtime`) mounts them; this command changes which, where,
//! and whether each syncs ([`tilo_api::daemon::folders`]), and the daemon applies it
//! within seconds.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use clap::Subcommand;
use serde_json::{Value, json};

use tilo_api::daemon::folders::{self, Folders};
use tilo_fs::tree_sync::{Refusal, Waiting};

/// How long a command waits for the peer to apply what it changed.
const APPLYING: Duration = Duration::from_secs(20);

#[derive(Subcommand)]
pub enum FoldersCmd {
    /// Each folder: where it is, whether it is in sync, and how much of it is
    /// on this computer.
    #[command(visible_alias = "ls")]
    List,
    /// Whether the peer runs, and each folder's state.
    Status,
    /// Give a workspace a folder here (again), at `~/<workspace>` unless a
    /// path is given.
    Add {
        /// The workspace, by name or id.
        workspace: String,
        /// Where its folder goes.
        path: Option<PathBuf>,
    },
    /// Remove a workspace's folder from this computer; its files stay in the
    /// workspace and on the person's other devices.
    #[command(visible_alias = "rm")]
    Remove {
        /// The folder, or its workspace by name or id.
        folder: String,
    },
    /// Show a workspace's folder somewhere else.
    #[command(visible_alias = "mv")]
    Move {
        /// The folder, or its workspace by name or id.
        folder: String,
        /// Where it goes.
        to: PathBuf,
    },
    /// Stop syncing a folder: changes made here wait, and none arrive.
    Pause {
        /// The folder, or its workspace; every folder when not given.
        folder: Option<String>,
    },
    /// Sync a paused folder again.
    Resume {
        /// The folder, or its workspace; every folder when not given.
        folder: Option<String>,
    },
    /// Keep files or folders on this computer, to open offline.
    Keep {
        #[arg(required = true)]
        paths: Vec<PathBuf>,
    },
    /// Free the space files take on this computer; they stay in the folder
    /// and come back when opened.
    Free {
        #[arg(required = true)]
        paths: Vec<PathBuf>,
    },
    /// Whether workspaces get a folder here by themselves: one's own
    /// and ones joined (both on unless turned off).
    Auto {
        #[arg(long, value_name = "on|off")]
        own: Option<Switch>,
        #[arg(long, value_name = "on|off")]
        joined: Option<Switch>,
    },
    /// Stop the peer: unmount every folder, and start nothing at the next
    /// login (`tilo folders start` starts it again).
    Stop,
    /// Start the peer, as a user service from now on.
    Start,
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum Switch {
    On,
    Off,
}

/// Run `cmd`, answering in JSON when `json`.
///
/// # Errors
/// This computer is not logged in, or the change could not be kept or applied.
pub fn run(cmd: FoldersCmd, json: bool) -> Result<ExitCode> {
    if !crate::login::logged_in() {
        bail!("{}", crate::login::NOT_LOGGED_IN);
    }
    let place = crate::login::Place::here(crate::identity::paths())?;
    let dir = place.dir();
    let home = tilo_paths::home().context("HOME is missing")?;
    match cmd {
        FoldersCmd::List | FoldersCmd::Status => Ok(list(dir, json)),
        FoldersCmd::Start => {
            start()?;
            if !json {
                println!(
                    "Your folders are kept in sync by Tilo's service, started again at every login."
                );
            }
            Ok(list(dir, json))
        }
        FoldersCmd::Stop => {
            tilo_api::daemon::service::stop();
            say(
                json,
                &json!({"stopped": true}),
                "Stopped: no folder is kept in sync here, and nothing starts at your next login (`tilo folders start` starts it again).",
            );
            Ok(ExitCode::SUCCESS)
        }
        FoldersCmd::Add { workspace, path } => add(dir, &home, &workspace, path, json),
        FoldersCmd::Remove { folder } => change(dir, &folder, json, |folder| {
            folder.removed = true;
            format!(
                "Removed the folder at {} from this computer; its files stay in the workspace.",
                folder.path.display()
            )
        }),
        FoldersCmd::Move { folder, to } => {
            let to = std::path::absolute(&to)?;
            change(dir, &folder, json, |folder| {
                folder.path.clone_from(&to);
                format!("{} is now at {}.", folder.name, to.display())
            })
        }
        FoldersCmd::Pause { folder } => each(dir, folder.as_deref(), json, true),
        FoldersCmd::Resume { folder } => each(dir, folder.as_deref(), json, false),
        FoldersCmd::Keep { paths } => residency(&paths, true, json),
        FoldersCmd::Free { paths } => residency(&paths, false, json),
        FoldersCmd::Auto { own, joined } => {
            let mut folders = Folders::load(dir)?;
            if let Some(own) = own {
                folders.auto_own = matches!(own, Switch::On);
            }
            if let Some(joined) = joined {
                folders.auto_joined = matches!(joined, Switch::On);
            }
            folders.save(dir)?;
            let said = format!(
                "Workspaces of your own get a folder here by themselves: {}. Workspaces you joined: {}.",
                if folders.auto_own { "yes" } else { "no" },
                if folders.auto_joined { "yes" } else { "no" },
            );
            say(
                json,
                &json!({"own": folders.auto_own, "joined": folders.auto_joined}),
                &said,
            );
            Ok(ExitCode::SUCCESS)
        }
    }
}

fn say(json: bool, value: &Value, text: &str) {
    if json {
        println!("{value}");
    } else {
        println!("{text}");
    }
}

/// Enable the service for this login, including at the next login.
fn start() -> Result<()> {
    if !crate::login::logged_in() {
        bail!("{}", crate::login::NOT_LOGGED_IN);
    }
    tilo_api::daemon::service::start().map_err(anyhow::Error::msg)
}

pub(crate) const UNANSWERED: &str =
    "Tilo's background sync is running but didn't answer. Try again in a moment.";

/// The daemon's status, or `None` when a live daemon did not answer in time.
/// Only a missing daemon of this login is started.
///
/// # Errors
/// This computer is not logged in, or no daemon could be started.
pub(crate) fn sync() -> Result<Option<Value>> {
    if let Some(status) = crate::mcp::ask_peer() {
        return Ok(Some(status));
    }
    if !crate::login::logged_in() {
        bail!("{}", crate::login::NOT_LOGGED_IN);
    }
    let place = tilo_api::daemon::this_computer().map_err(anyhow::Error::msg)?;
    if place.start_if_absent().map_err(anyhow::Error::msg)?
        && let Some(status) = crate::mcp::ask_peer()
    {
        return Ok(Some(status));
    }
    if !place.alive() {
        bail!("Tilo's background sync isn't running yet. Try again in a minute.");
    }
    Ok(None)
}

fn list_stopped(folders: &Folders) {
    println!("Your folders aren't in sync on this computer right now.");
    for (id, folder) in folders
        .workspaces
        .iter()
        .filter(|(_, folder)| !folder.removed)
    {
        println!(
            "  {}: {} (not running) [{id}]",
            folder.name,
            folder.path.display()
        );
    }
}

/// The folders, as the peer shows them and as kept here.
fn list(dir: &Path, json: bool) -> ExitCode {
    let folders = Folders::load(dir).unwrap_or_default();
    let peer = match sync() {
        Ok(Some(status)) => Some(status),
        Ok(None) => {
            say(
                json,
                &json!({"running": true, "answering": false, "peer": null, "folders": folders}),
                UNANSWERED,
            );
            return ExitCode::from(1);
        }
        Err(error) => {
            if !json {
                eprintln!("{error:#}");
            }
            None
        }
    };
    if json {
        println!(
            "{}",
            json!({
                "running": peer.is_some(),
                "peer": peer,
                "folders": folders,
            })
        );
        return ExitCode::SUCCESS;
    }
    let Some(peer) = peer else {
        list_stopped(&folders);
        return ExitCode::from(1);
    };
    let mounted = peer
        .get("mounted")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    // The workspaces the person's list still has, when the host answered it:
    // one it no longer has was deleted, and its folder's place goes with it.
    let listed = peer.get("workspaces").and_then(Value::as_array);
    let complete = peer
        .get("workspaces_complete")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let gone = |id: &str| {
        complete
            && listed.is_some_and(|listed| {
                !listed
                    .iter()
                    .any(|entry| entry.get("workspace").and_then(Value::as_str) == Some(id))
            })
    };
    say_answered_late(&peer);
    if mounted.is_empty() && folders.workspaces.is_empty() {
        println!("No workspace has a folder here yet.");
    }
    for folder in &mounted {
        println!("  {}", describe_folder(folder));
    }
    for (id, folder) in &folders.workspaces {
        if gone(id) {
            continue;
        }
        let shown = mounted
            .iter()
            .any(|m| m.get("workspace").and_then(Value::as_str) == Some(id));
        if folder.removed {
            println!(
                "  {}: no folder here (removed; `tilo folders add {}` brings it back)",
                folder.name, folder.name
            );
        } else if !shown {
            println!("  {}: {} (starting)", folder.name, folder.path.display());
        }
    }
    for failed in peer
        .get("failed")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        println!(
            "  {} has no folder here: {}",
            failed
                .get("workspace")
                .and_then(Value::as_str)
                .unwrap_or("?"),
            failed.get("why").and_then(Value::as_str).unwrap_or("?"),
        );
    }
    let auto = |on: bool| if on { "on" } else { "off" };
    println!(
        "New workspaces get a folder by themselves: your own {}, joined {} (`tilo folders auto`).",
        auto(folders.auto_own),
        auto(folders.auto_joined)
    );
    ExitCode::SUCCESS
}

/// The workspace `named` (an id or name) of the person's, from the peer's list.
fn listed(named: &str) -> Option<(String, String)> {
    let peer = crate::mcp::ask_peer()?;
    peer.get("workspaces")?
        .as_array()?
        .iter()
        .find_map(|entry| {
            let id = entry.get("workspace")?.as_str()?;
            let name = entry.get("name")?.as_str()?;
            (id == named || name == named).then(|| (id.to_owned(), name.to_owned()))
        })
}

fn add(
    dir: &Path,
    home: &Path,
    named: &str,
    path: Option<PathBuf>,
    json: bool,
) -> Result<ExitCode> {
    start()?;
    let mut folders = Folders::load(dir)?;
    let id = if let Some(id) = folders.find(named) {
        id
    } else {
        {
            let (id, name) = listed(named).with_context(|| {
                format!("none of your workspaces is called {named}; `tilo folders` lists them")
            })?;
            folders.workspaces.insert(
                id.clone(),
                folders::Folder {
                    path: folders.free_path(home, &name),
                    name,
                    paused: false,
                    removed: false,
                },
            );
            id
        }
    };
    let folder = folders
        .workspaces
        .get_mut(&id)
        .context("the folder just added")?;
    folder.removed = false;
    if let Some(path) = path {
        folder.path = std::path::absolute(path)?;
    }
    let at = folder.path.clone();
    folders.save(dir)?;
    applied(&id, &Expect::At(at.clone(), folder_paused(&folders, &id)));
    say(
        json,
        &json!({"workspace": id, "path": at}),
        &format!(
            "The workspace's files are at {}, kept in sync.",
            at.display()
        ),
    );
    Ok(ExitCode::SUCCESS)
}

fn folder_paused(folders: &Folders, id: &str) -> bool {
    folders
        .workspaces
        .get(id)
        .is_some_and(|folder| folder.paused)
}

/// Change the folder `named` (its path, workspace id or name) with `change`,
/// which says what it did.
fn change(
    dir: &Path,
    named: &str,
    json: bool,
    change: impl FnOnce(&mut folders::Folder) -> String,
) -> Result<ExitCode> {
    let mut folders = Folders::load(dir)?;
    let id = folders
        .find(named)
        .with_context(|| format!("no folder here is {named}; `tilo folders` lists them"))?;
    let folder = folders.workspaces.get_mut(&id).context("the folder")?;
    let said = change(folder);
    let wanted = folder.clone();
    folders.save(dir)?;
    applied(
        &id,
        &if wanted.removed {
            Expect::Gone
        } else {
            Expect::At(wanted.path.clone(), wanted.paused)
        },
    );
    say(json, &json!({"workspace": id, "folder": wanted}), &said);
    Ok(ExitCode::SUCCESS)
}

/// Pause or resume one folder, or all.
fn each(dir: &Path, named: Option<&str>, json: bool, paused: bool) -> Result<ExitCode> {
    let word = if paused { "Paused" } else { "Syncing again" };
    if let Some(named) = named {
        return change(dir, named, json, |folder| {
            folder.paused = paused;
            format!("{word}: {}.", folder.path.display())
        });
    }
    let mut folders = Folders::load(dir)?;
    for folder in folders.workspaces.values_mut() {
        folder.paused = paused;
    }
    folders.save(dir)?;
    for id in folders.workspaces.keys() {
        applied(id, &Expect::Paused(paused));
    }
    say(
        json,
        &json!({"paused": paused}),
        &format!("{word}: every folder."),
    );
    Ok(ExitCode::SUCCESS)
}

/// What a change looks like once the peer applied it.
enum Expect {
    /// Shown at this path, paused or not.
    At(PathBuf, bool),
    /// Shown, paused or not, wherever it is.
    Paused(bool),
    /// Not shown.
    Gone,
}

impl Expect {
    fn met(&self, shown: Option<&Value>) -> bool {
        let paused = |shown: &Value| {
            shown
                .get("paused")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        };
        match (self, shown) {
            (Self::Gone, None) => true,
            (Self::At(at, wanted), Some(shown)) => {
                shown.get("at").and_then(Value::as_str) == Some(&*at.to_string_lossy())
                    && paused(shown) == *wanted
            }
            (Self::Paused(wanted), Some(shown)) => paused(shown) == *wanted,
            _ => false,
        }
    }
}

/// Wait until the peer shows `workspace` as `expect` says, for at most
/// [`APPLYING`].
fn applied(workspace: &str, expect: &Expect) {
    let Some(until) = Instant::now().checked_add(APPLYING) else {
        return;
    };
    while Instant::now() < until {
        let Some(peer) = crate::mcp::ask_peer() else {
            return;
        };
        let mounted = peer
            .get("mounted")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let shown = mounted
            .iter()
            .find(|m| m.get("workspace").and_then(Value::as_str) == Some(workspace));
        if expect.met(shown) {
            return;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Keep `paths` on this computer, or free the space they take: the same
/// residency Tilo OS's folder has, asked of the filesystem itself.
fn residency(paths: &[PathBuf], keep: bool, json: bool) -> Result<ExitCode> {
    use fs_protocol::projection::{AVAILABILITY_CONTROL_XATTR, PIN_XATTR};
    let mut done = Vec::new();
    for path in paths {
        let pin: &[u8] = if keep { b"pinned" } else { b"automatic" };
        rustix::fs::setxattr(path, PIN_XATTR, pin, rustix::fs::XattrFlags::empty())
            .with_context(|| format!("{} is not in a synced folder", path.display()))?;
        if !keep {
            for file in files_in(path) {
                // A file held nowhere else stays: freeing never loses it.
                if let Err(error) = rustix::fs::setxattr(
                    &file,
                    AVAILABILITY_CONTROL_XATTR,
                    b"evict",
                    rustix::fs::XattrFlags::empty(),
                ) {
                    eprintln!("{} stays on this computer: {error}", file.display());
                }
            }
        }
        done.push(path.display().to_string());
    }
    let text = if keep {
        "Kept on this computer, to open offline."
    } else {
        "Freed: the files stay in the folder and come back when opened."
    };
    say(json, &json!({"kept": keep, "paths": done}), text);
    Ok(ExitCode::SUCCESS)
}

/// `path` and every file below it.
fn files_in(path: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut todo = vec![path.to_path_buf()];
    while let Some(at) = todo.pop() {
        match std::fs::read_dir(&at) {
            Ok(entries) => todo.extend(entries.flatten().map(|entry| entry.path())),
            Err(_) => files.push(at),
        }
    }
    files
}

/// What `tilo login` does last: give the workspace it entered a folder here
/// and start the peer that keeps it. The folder's path, for its closing words.
///
/// # Errors
/// The folder could not be kept or the peer could not start.
pub(crate) fn after_login(workspace: &str, name: Option<&str>) -> Result<PathBuf> {
    let place = crate::login::Place::here(crate::identity::paths())?;
    let dir = place.dir();
    let home = tilo_paths::home().context("HOME is missing")?;
    let mut folders = Folders::load(dir)?;
    folders.offer(workspace, name.unwrap_or("Workspace"), true, &home);
    folders.save(dir)?;
    let path = folders
        .workspaces
        .get(workspace)
        .filter(|folder| !folder.removed)
        .map(|folder| folder.path.clone())
        .context(
            "this computer keeps no folder of the workspace (`tilo folders add` gives it one)",
        )?;
    start()?;
    Ok(path)
}

/// Say that the peer's workers did not answer in time, when its answer is what it said last: a
/// peer that stays that way is replaced by a fresh one.
fn say_answered_late(peer: &Value) {
    let Some(ago) = peer.get("answered_ago_s").and_then(Value::as_u64) else {
        return;
    };
    let restarts = peer
        .get("restarts_after_s")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    println!(
        "Tilo's background sync is busy and hasn't answered for {ago}s, so this is how it stood \
         then. If it stays busy for {restarts}s, it starts again by itself."
    );
}

/// What `tilo status` prints of the peer's answer to its status request.
pub(crate) fn describe(status: &serde_json::Value) -> String {
    use std::fmt::Write as _;
    let text = |key: &str| status.get(key).and_then(serde_json::Value::as_str);
    // A computer that is no device of the person's yet says only why: it has no name in Tilo
    // and no server it reaches the person's workspaces through.
    let mut said = String::new();
    if let Some(device) = text("device") {
        let _ = match text("host") {
            Some(host) => writeln!(
                said,
                "This computer is \"{device}\" in Tilo, one of the person's computers, through \
                 {host}."
            ),
            None => writeln!(
                said,
                "This computer is \"{device}\" in Tilo, one of the person's computers."
            ),
        };
    }
    if let Some(why) = text("not_in") {
        let _ = writeln!(said, "{why}");
    }
    if let Some(serving) = status
        .get("endpoint_serving")
        .and_then(serde_json::Value::as_bool)
    {
        match (serving, text("session")) {
            (true, Some("entering")) => {
                let _ = writeln!(
                    said,
                    "Local device endpoint is serving; remote session is still entering."
                );
            }
            (true, Some("starting")) => {
                if let Some(stage) = text("stage") {
                    let _ = writeln!(
                        said,
                        "Local device endpoint is serving; finishing startup ({stage})."
                    );
                } else {
                    let _ = writeln!(said, "Local device endpoint is serving; finishing startup.");
                }
            }
            (false, Some("starting")) => {
                if let Some(stage) = text("stage") {
                    let _ = writeln!(said, "Local device endpoint is not serving yet ({stage}).");
                } else {
                    let _ = writeln!(said, "Local device endpoint is not serving yet.");
                }
            }
            _ => {}
        }
    }
    let mounted = status
        .get("mounted")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    if mounted.is_empty() {
        said.push_str("No workspace has a folder here yet.\n");
    }
    for workspace in &mounted {
        let _ = writeln!(said, "  {}", describe_folder(workspace));
    }
    for failed in status
        .get("failed")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
    {
        let _ = writeln!(
            said,
            "  {} has no folder here: {}",
            failed
                .get("workspace")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("?"),
            failed
                .get("why")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("?"),
        );
    }
    said
}

/// Why a folder's changes wait, in a person's words.
fn waiting(why: &Waiting) -> String {
    match why {
        Waiting::Unsaved => "this computer couldn't confirm your latest changes were saved to \
                             its disk. Restart it so it can check them and save again"
            .to_owned(),
        Waiting::Unopened => {
            "the workspace hasn't said which files it holds yet, so nothing changed here goes out"
                .to_owned()
        }
        Waiting::Unanswered => "the workspace hasn't answered for some of its files yet".to_owned(),
        Waiting::Unarrived => "some of the workspace's file list hasn't arrived on this computer \
                               yet; it's read as soon as it does"
            .to_owned(),
        Waiting::Ordered => "some changes wait for others to reach the workspace first".to_owned(),
        Waiting::Refused(Refusal::HistoryFull) => "the server has no room for more changes to \
                                                    this folder yet; they're kept on this \
                                                    computer until it has"
            .to_owned(),
        Waiting::Refused(Refusal::NotPermitted) => "the workspace's rules don't let you make some \
                                                     of these changes; ask an owner of the \
                                                     workspace"
            .to_owned(),
        Waiting::Refused(Refusal::Unanswered) => {
            "the server isn't answering; changes are sent again shortly".to_owned()
        }
        Waiting::Refused(Refusal::Other(why)) => {
            format!("the server didn't take some changes ({why}); they're sent again shortly")
        }
        Waiting::Unsent => {
            "some changes haven't reached the workspace yet and are sent again".to_owned()
        }
        Waiting::Lacking => {
            "the folder names files whose details neither this computer nor the workspace holds"
                .to_owned()
        }
    }
}

/// One folder in a sentence: where, what state, and how much is here.
pub(crate) fn describe_folder(workspace: &serde_json::Value) -> String {
    let field = |key: &str| {
        workspace
            .get(key)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    };
    let number = |key: &str| {
        workspace
            .get(key)
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
    };
    let at = workspace
        .get("at")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("?");
    let name = workspace
        .get("name")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("?");
    // A peer that does not say is one that answers for its session itself.
    let connected = workspace
        .get("connected")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(true);
    let stuck = workspace
        .get("stuck")
        .and_then(|why| serde_json::from_value::<Vec<Waiting>>(why.clone()).ok())
        .and_then(|why| why.into_iter().next())
        .map(|why| format!("changes made here wait: {}", waiting(&why)));
    // The folder says what it is doing as one state; only whether this computer reaches the
    // workspace at all is the daemon's own word beside it.
    let said = workspace
        .get("state")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("opening");
    let state = match said {
        "paused" => "paused",
        "waiting-for-workspace" => "waiting for the workspace to reach this computer",
        _ if !connected => "not connected to the workspace; changes made here wait to go out",
        "opening" => "waiting for the workspace's files",
        "stuck" => stuck.as_deref().unwrap_or("sending changes"),
        // Files still going out to the server come first, and files that wait for a device
        // holding them are said beside them: both are what a person needs to know.
        "content-going-out" if field("content_waits") => {
            "some files aren't on the workspace's server yet, and some wait for a device that \
             holds them"
        }
        "content-going-out" => "some files aren't on the workspace's server yet",
        "waiting-for-holder" => "some files wait for a device that holds them",
        "in-sync" => "in sync",
        _ => "sending changes",
    };
    let read_only = if field("read_only") {
        ", read-only"
    } else {
        ""
    };
    // The bytes this computer holds cannot be counted when the store's index does not read: the
    // folder says so rather than show a zero it could not count.
    let held = if field("count_failed") {
        "couldn't count".to_owned()
    } else if field("counting") {
        "counting".to_owned()
    } else {
        tilo_formats::sized_source(number("local_bytes"), tilo_formats::Units::Decimal)
    };
    format!(
        "{name}: {at} ({state}{read_only}; {} files, {held} of {} on this computer)",
        number("files"),
        tilo_formats::sized_source(number("bytes"), tilo_formats::Units::Decimal),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder a daemon of a build before this one wrote is read by this one as it was: the
    /// state and the reason a person reads are the same, and the refusal a store cannot get past
    /// is the daemon's own, never in the reading.
    #[test]
    fn a_folders_reading_an_older_daemon_wrote_is_read_unchanged() {
        let said = describe_folder(&serde_json::json!({
            "at": "Studio",
            "name": "Ada's laptop",
            "connected": true,
            "stuck": [{"refused": {"other": "a founding of a tree is not the one its kind derives"}}],
            "state": "stuck",
            "files": 3,
            "local_bytes": 2048,
            "bytes": 4096,
        }));
        assert!(
            said.contains("changes made here wait: the server didn't take some changes"),
            "{said}"
        );
        assert!(said.contains("3 files"), "{said}");
    }

    #[cfg(unix)]
    #[test]
    fn a_signed_in_computer_distinguishes_a_silent_daemon_from_a_stopped_one() {
        use ed25519_dalek::SigningKey;
        use tilo_device_identity::{login, persist};

        let mut home = tilo_test_env::TestHome::new().unwrap();
        let profile = home.root().join("profile");
        let identity = home.root().join("identity");
        home.env()
            .set("TILO_RUNTIME_PROFILE", &profile)
            .set("TILO_IDENTITY_ROOT", &identity);
        let daemon = tilo_api::daemon::this_computer().unwrap();
        let held =
            advisory_lock::FileLock::exclusive(std::fs::File::create(daemon.lock()).unwrap())
                .unwrap();
        assert!(sync().is_err(), "a live daemon is no login");

        let key = SigningKey::from_bytes(&[7; 32]);
        let root = SigningKey::from_bytes(&[3; 32]);
        let cert = crate::login::certified_for_test(&root, &key, "Laptop");
        let place = login::Place::here(crate::identity::paths()).unwrap();
        persist::adopt_device_key(place.keys(), &key.to_bytes()).unwrap();
        let _key = persist::take_device_key(place.keys()).unwrap();
        login::file_certificate(&place, &cert).unwrap();
        assert!(sync().unwrap().is_none(), "the daemon is still running");
        drop(held);
        assert!(sync().is_err(), "only the profile's host can start it");
    }

    /// A folder whose first count is still to run says it is counting, rather than show a
    /// number that is not counted yet.
    #[test]
    fn a_folder_still_counting_says_so_instead_of_a_number() {
        let counting = serde_json::json!({
            "workspace": "w",
            "name": "studio",
            "at": "/home/person/studio",
            "shown": {},
            "read_only": false,
            "local_bytes": 0,
            "bytes": 4096,
            "files": 1,
            "connected": true,
            "counting": true,
            "state": "in-sync",
        });
        let said = describe_folder(&counting);
        assert!(said.contains("counting of 4 kB on this computer"), "{said}");
        let done = serde_json::json!({
            "workspace": "w",
            "name": "studio",
            "at": "/home/person/studio",
            "shown": {},
            "read_only": false,
            "local_bytes": 4096,
            "bytes": 4096,
            "files": 1,
            "connected": true,
            "counting": false,
            "state": "in-sync",
        });
        assert!(
            describe_folder(&done).contains("4 kB of 4 kB on this computer"),
            "{}",
            describe_folder(&done)
        );
    }

    /// A folder whose index could not be read says it could not count, rather than show a zero
    /// it does not know.
    #[test]
    fn a_folder_that_could_not_count_says_so_instead_of_a_zero() {
        let failed = serde_json::json!({
            "workspace": "w",
            "name": "studio",
            "at": "/home/person/studio",
            "shown": {},
            "read_only": false,
            "local_bytes": 0,
            "bytes": 4096,
            "files": 1,
            "connected": true,
            "count_failed": true,
            "state": "in-sync",
        });
        let said = describe_folder(&failed);
        assert!(
            said.contains("couldn't count of 4 kB on this computer"),
            "{said}"
        );
        assert!(!said.contains("0 B of"), "{said}");
    }

    /// `tilo status` on a computer that is no device of the person's says why, and names no
    /// device or server it does not have; one that is says which it is and what it goes through.
    #[test]
    fn status_names_only_the_device_and_server_it_has() {
        let not_in = serde_json::json!({
            "device": null,
            "host": null,
            "not_in": "This computer is not logged in to Tilo.",
            "mounted": [],
        });
        let said = describe(&not_in);
        assert!(!said.contains('?'), "{said}");
        assert!(
            said.starts_with("This computer is not logged in to Tilo.\n"),
            "{said}"
        );
        let device = serde_json::json!({"device": "laptop", "host": "tilo.sh", "mounted": []});
        assert!(
            describe(&device).starts_with(
                "This computer is \"laptop\" in Tilo, one of the person's computers, through \
                 tilo.sh.\n"
            ),
            "{}",
            describe(&device)
        );
        let no_host = serde_json::json!({"device": "laptop", "mounted": []});
        assert!(
            describe(&no_host).starts_with(
                "This computer is \"laptop\" in Tilo, one of the person's computers.\n"
            ),
            "{}",
            describe(&no_host)
        );
    }

    /// `tilo status` distinguishes local device endpoint readiness from remote session entry
    /// so an unreachable cloud host does not look like a dead local daemon.
    #[test]
    fn status_distinguishes_local_endpoint_readiness_from_remote_session() {
        let entering = serde_json::json!({
            "device": "laptop",
            "host": "https://tilo.sh",
            "session": "entering",
            "endpoint_serving": true,
            "mounted": [],
        });
        let said = describe(&entering);
        assert!(
            said.contains("Local device endpoint is serving; remote session is still entering.\n"),
            "{said}"
        );

        let starting = serde_json::json!({
            "session": "starting",
            "endpoint_serving": false,
            "stage": "opening the device's workspaces",
            "not_in": "this device's person's services are not running yet",
            "mounted": [],
        });
        let said = describe(&starting);
        assert!(
            said.contains(
                "Local device endpoint is not serving yet (opening the device's workspaces).\n"
            ),
            "{said}"
        );

        let connected = serde_json::json!({
            "device": "laptop",
            "host": "https://tilo.sh",
            "session": "connected",
            "endpoint_serving": true,
            "mounted": [],
        });
        let said = describe(&connected);
        assert!(!said.contains("Local device endpoint"), "{said}");
    }

    /// What `tilo folders` says of a folder whose sync stands as `status`, on a computer that
    /// reaches the workspace or not.
    fn said(status: tilo_fs::tree_sync::Status, connected: bool) -> String {
        said_beside(status, connected, false)
    }

    /// [`said`] of a folder whose content waits for a device that holds it, as its daemon says.
    fn said_beside(
        mut status: tilo_fs::tree_sync::Status,
        connected: bool,
        content_waits: bool,
    ) -> String {
        status.files = 1;
        status.bytes = 1;
        status.state = status.folder_state_with(content_waits);
        let mut folder = serde_json::to_value(&status).unwrap();
        folder["name"] = serde_json::json!("Tilo");
        folder["at"] = serde_json::json!("/home/ada/Tilo");
        folder["connected"] = serde_json::json!(connected);
        folder["content_waits"] = serde_json::json!(content_waits);
        describe_folder(&folder)
    }

    /// A folder whose every change went out and whose content a holder keeps whole.
    fn whole() -> tilo_fs::tree_sync::Status {
        tilo_fs::tree_sync::Status {
            opened: true,
            sent: true,
            durable: true,
            host_lacks: Some(0),
            ..tilo_fs::tree_sync::Status::default()
        }
    }

    /// A folder whose device has no live session with the workspace is never "in sync": what it
    /// last sent says nothing of what is written there since.
    #[test]
    fn a_folder_without_a_session_is_not_in_sync() {
        assert!(said(whole(), true).contains("(in sync;"));
        let offline = said(whole(), false);
        assert!(!offline.contains("in sync"), "{offline}");
        assert!(offline.contains("not connected"), "{offline}");
    }

    /// A folder whose changes all went out is not "in sync" while the workspace's server still
    /// lacks some of its files' content: wiping this computer then could lose them.
    #[test]
    fn a_folder_the_server_lacks_files_of_is_not_in_sync() {
        let lacking = said(
            tilo_fs::tree_sync::Status {
                host_lacks: Some(3),
                ..whole()
            },
            true,
        );
        assert!(
            lacking.contains("(some files aren't on the workspace's server yet;"),
            "{lacking}"
        );
    }

    /// A folder whose changes all went out is not "in sync" while some files wait for a device
    /// that holds them, and files still going out to the server are said first, with the wait
    /// beside them: both are what a person needs to know.
    #[test]
    fn a_folder_whose_files_wait_for_a_device_says_so() {
        let waiting = said_beside(whole(), true, true);
        assert!(
            waiting.contains("some files wait for a device that holds them"),
            "{waiting}"
        );
        let going_out = said_beside(
            tilo_fs::tree_sync::Status {
                host_lacks: Some(3),
                ..whole()
            },
            true,
            true,
        );
        assert!(
            going_out.contains(
                "some files aren't on the workspace's server yet, and some wait for a device \
                 that holds them"
            ),
            "{going_out}"
        );
    }

    /// A folder whose workspace is not on this computer says it waits for it, rather than
    /// reading as sending changes forever.
    #[test]
    fn a_folder_waiting_for_its_workspace_says_so() {
        let waiting = said(
            tilo_fs::tree_sync::Status {
                opened: false,
                waiting_for_workspace: true,
                ..whole()
            },
            true,
        );
        assert!(
            waiting.contains("(waiting for the workspace to reach this computer;"),
            "{waiting}"
        );
        assert!(said(whole(), true).contains("(in sync;"));
    }

    /// A folder whose changes wait for part of the workspace's file list that has not arrived
    /// says so and why, rather than that it is sending changes for as long as that lasts.
    #[test]
    fn a_folder_whose_changes_wait_says_why() {
        let sending = tilo_fs::tree_sync::Status {
            sent: false,
            ..whole()
        };
        assert!(said(sending.clone(), true).contains("(sending changes;"));
        let waiting = said(
            tilo_fs::tree_sync::Status {
                stuck: vec![tilo_fs::tree_sync::Waiting::Unarrived],
                ..sending
            },
            true,
        );
        assert!(
            waiting.contains(
                "(changes made here wait: some of the workspace's file list hasn't arrived on \
                 this computer yet"
            ),
            "{waiting}"
        );
    }
}
