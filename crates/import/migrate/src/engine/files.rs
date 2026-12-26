//! Files as a migration: folders on this computer (`home`) and cloud drives, copied into the
//! workspace's files by one engine.
//!
//! A source of files is a [`Tree`]: the folders and files a review lists, each walked to the files
//! under it and copied out whole. Where they go:
//!
//! - **The workspace's folder on this computer** (`~/<workspace>`, `tilo folders`), when it is
//!   mounted: the files are written into it, many at once, as `cp -r` would, and the folder
//!   syncs them. This is the fast path, bound by the disk or the network the folder syncs over.
//!   Each migration notes the files it wrote, so `undo` removes what it brought and nobody
//!   changed since.
//! - **Uploads**, when the workspace has no folder here (a hosted workspace reached with `-w`):
//!   the bytes go up as `tilo files put` sends them, held content skipped and small files sent
//!   together, and the tree takes them in a few `files#open` steps of the migration, which
//!   History undoes.
//!
//! Resuming compares contents. A different file at the same name stays in place and the
//! migration reports the conflict so the person can resolve it before retrying.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context as _, Result, anyhow, bail};
use serde_json::{Value, json};

use super::Lander;
use super::state::{Item, Place, Problem, Review};
use crate::pinned::PinnedDirectory;

pub const HOME: &str = "home";

/// How many files are copied at once.
const COPIES_AT_ONCE: usize = 16;
/// How many files one `files#open` step puts into the tree.
const TREE_STEP_FILES: usize = 2_000;

/// One file under a chosen item.
#[derive(Clone, Debug)]
pub struct Entry {
    /// Its path from the item's parent: `Documents/2026/plan.md`.
    pub path: String,
    pub size: u64,
    pub modified: Option<SystemTime>,
    /// Where the tree finds it again: a path here, a cloud item's id.
    pub id: String,
}

/// A source of files.
pub trait Tree: Sync {
    /// Every file under the reviewed item `key`; what could not be read is answered beside them.
    ///
    /// # Errors
    /// The item could not be read at all.
    fn files(&self, key: &str) -> Result<(Vec<Entry>, Vec<Problem>)>;

    /// Stream `entry` into the caller's writer.
    ///
    /// # Errors
    /// Its bytes could not be read or written.
    fn write_to(&self, entry: &Entry, to: &mut dyn Write) -> Result<()>;

    /// The file here `entry` is, when it is one (a folder on this computer), so an upload reads
    /// it in place rather than from a copy.
    fn local(&self, entry: &Entry) -> Option<PathBuf> {
        let _ = entry;
        None
    }
}

/// Folders on this computer, by the keys a review lists: a name under `home`, or a path.
pub struct Local {
    pub home: PathBuf,
}

impl Local {
    /// The folder `key` names.
    #[must_use]
    pub fn folder(&self, key: &str) -> PathBuf {
        if key.starts_with('/') {
            PathBuf::from(key)
        } else {
            self.home.join(key)
        }
    }

    fn list(&self, key: &str, separate: &BTreeSet<PathBuf>) -> Result<(Vec<Entry>, Vec<Problem>)> {
        let root = self.folder(key);
        // A relative selection keeps its place in the home, even when two
        // redirected folders share a name. Explicit external paths keep the leaf.
        let named = if Path::new(key)
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
        {
            key.to_owned()
        } else {
            root.file_name().map_or_else(
                || key.to_owned(),
                |name| name.to_string_lossy().into_owned(),
            )
        };
        let mut found = Vec::new();
        let mut unread = Vec::new();
        walk_local(&root, &named, separate, &mut found, &mut unread)?;
        Ok((found, unread))
    }
}

/// Each folder listed separately in a disk review has its own consent.
/// Stop at its boundary even when an enclosing folder is selected.
pub(super) struct DiskFolders {
    pub local: Local,
    pub roots: BTreeSet<PathBuf>,
}

impl Tree for DiskFolders {
    fn files(&self, key: &str) -> Result<(Vec<Entry>, Vec<Problem>)> {
        self.local.list(key, &self.roots)
    }

    fn write_to(&self, entry: &Entry, to: &mut dyn Write) -> Result<()> {
        self.local.write_to(entry, to)
    }

    fn local(&self, entry: &Entry) -> Option<PathBuf> {
        self.local.local(entry)
    }
}

impl Tree for Local {
    fn files(&self, key: &str) -> Result<(Vec<Entry>, Vec<Problem>)> {
        self.list(key, &BTreeSet::new())
    }

    fn write_to(&self, entry: &Entry, to: &mut dyn Write) -> Result<()> {
        let mut file = open_regular(Path::new(&entry.id))?;
        let copied = io::copy(&mut file, to).with_context(|| format!("copying {}", entry.id))?;
        if copied != entry.size {
            bail!("{} changed size during import", entry.path);
        }
        Ok(())
    }

    fn local(&self, entry: &Entry) -> Option<PathBuf> {
        Some(PathBuf::from(&entry.id))
    }
}

/// Every file under `dir`, named from `named` down; a link is left alone, as `cp -r` copies what
/// is in the folder and not what a link points at.
fn walk_local(
    dir: &Path,
    named: &str,
    separate: &BTreeSet<PathBuf>,
    found: &mut Vec<Entry>,
    unread: &mut Vec<Problem>,
) -> Result<()> {
    let meta =
        std::fs::symlink_metadata(dir).with_context(|| format!("reading {}", dir.display()))?;
    if meta.is_file() {
        found.push(Entry {
            path: named.to_owned(),
            size: meta.len(),
            modified: meta.modified().ok(),
            id: dir.to_string_lossy().into_owned(),
        });
        return Ok(());
    }
    if !meta.is_dir() {
        bail!("{} is not a folder or a file", dir.display());
    }
    let mut walking = vec![(dir.to_path_buf(), named.to_owned())];
    while let Some((dir, named)) = walking.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) => {
                unread.push(Problem {
                    key: dir.to_string_lossy().into_owned(),
                    name: named.clone(),
                    why: error.to_string(),
                });
                continue;
            }
        };
        for result in entries {
            let entry = match result {
                Ok(entry) => entry,
                Err(error) => {
                    unread.push(Problem {
                        key: dir.display().to_string(),
                        name: named.clone(),
                        why: error.to_string(),
                    });
                    continue;
                }
            };
            // A lossy conversion could address another file whose name literally contains U+FFFD.
            let Ok(name) = entry.file_name().into_string() else {
                unread.push(Problem {
                    key: dir.display().to_string(),
                    name: format!(
                        "{named}/{}",
                        entry.file_name().as_encoded_bytes().escape_ascii()
                    ),
                    why: "The file name isn't valid UTF-8. Rename it before importing.".into(),
                });
                continue;
            };
            if !separate.is_empty() && separate.contains(&entry.path()) {
                continue;
            }
            let path = format!("{named}/{name}");
            let meta = match entry.metadata() {
                Ok(meta) => meta,
                Err(error) => {
                    unread.push(Problem {
                        key: entry.path().display().to_string(),
                        name: path,
                        why: error.to_string(),
                    });
                    continue;
                }
            };
            if meta.is_dir() {
                walking.push((entry.path(), path));
            } else if meta.is_file() {
                found.push(Entry {
                    path,
                    size: meta.len(),
                    modified: meta.modified().ok(),
                    id: entry.path().to_string_lossy().into_owned(),
                });
            }
        }
    }
    Ok(())
}

/// `tilo migrate review home`: the familiar folders and the other visible folders of `home`, and
/// any folder chosen by its path before. The familiar ones are chosen until the person chooses.
pub fn review(home: &Path, kept: Option<&Review>, folders: &BTreeMap<String, PathBuf>) -> Review {
    let mut items = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for folder in crate::known_folders::discover() {
        let Some(path) = folder.path else { continue };
        let key = key_of(home, &path);
        if seen.insert(key.clone()) {
            items.push(item(home, &key, folder.kind.label(), true));
        }
    }
    let workspaces: Vec<&PathBuf> = folders.values().collect();
    if let Ok(entries) = std::fs::read_dir(home) {
        let mut others: Vec<String> = entries
            .filter_map(std::result::Result::ok)
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| !name.starts_with('.'))
            .filter(|name| !workspaces.contains(&&home.join(name)))
            .collect();
        others.sort();
        for name in others {
            if seen.insert(name.clone()) {
                items.push(item(home, &name, &name, false));
            }
        }
    }
    // A folder the person chose by its path stays listed.
    if let Some(kept) = kept {
        for old in &kept.items {
            if old.key.starts_with('/') && seen.insert(old.key.clone()) {
                items.push(item(home, &old.key, &old.title, old.chosen));
            }
        }
        for item in &mut items {
            if let Some(old) = kept.items.iter().find(|old| old.key == item.key) {
                item.chosen = old.chosen;
            }
        }
    }
    Review {
        source: HOME.to_owned(),
        title: format!("Folders in {}", home.display()),
        handle: home.display().to_string(),
        items,
        unreadable: Vec::new(),
        live: Vec::new(),
    }
}

/// The key a review lists the folder `path` under: its name in `home`, or its whole path.
fn key_of(home: &Path, path: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if rest.components().count() == 1 => rest.to_string_lossy().into_owned(),
        _ => path.to_string_lossy().into_owned(),
    }
}

/// The review's item for the folder `key`, counted.
pub(crate) fn item(home: &Path, key: &str, title: &str, chosen: bool) -> Item {
    let local = Local {
        home: home.to_path_buf(),
    };
    folder_item(&local, key, title, chosen)
}

pub(super) fn folder_item(tree: &dyn Tree, key: &str, title: &str, chosen: bool) -> Item {
    let (files, bytes) = tree.files(key).map_or((0, 0), |(found, _)| {
        (found.len(), found.iter().map(|entry| entry.size).sum())
    });
    Item {
        key: key.to_owned(),
        kind: "folder".to_owned(),
        title: title.to_owned(),
        count: files,
        counts: format!(
            "files, {}",
            tilo_formats::sized_source(bytes, tilo_formats::Units::Decimal)
        ),
        within: None,
        chosen,
        note: None,
    }
}

/// Folders `choose` names by their path (`~/code/site`, `/data/photos`) join the review.
///
/// # Errors
/// A path names no folder.
pub fn add_paths(home: &Path, review: &mut Review, keys: &mut [String]) -> Result<()> {
    for key in keys.iter_mut() {
        let path = if let Some(rest) = key.strip_prefix("~/") {
            home.join(rest)
        } else if key.starts_with('/') || key.starts_with("./") || key.starts_with("../") {
            std::fs::canonicalize(&*key).with_context(|| format!("{key} is not a folder here"))?
        } else {
            continue;
        };
        if !path.is_dir() {
            bail!("{} is not a folder", path.display());
        }
        let named = key_of(home, &path);
        if !review.items.iter().any(|item| item.key == named) {
            let title = path
                .file_name()
                .map_or_else(|| named.clone(), |name| name.to_string_lossy().into_owned());
            review.items.push(item(home, &named, &title, false));
        }
        *key = named;
    }
    Ok(())
}

/// What bringing `review` over brings, in a few words.
#[must_use]
pub fn summary(review: &Review, of: &str) -> String {
    let chosen = review.chosen();
    let files: usize = chosen.iter().map(|item| item.count).sum();
    let names: Vec<&str> = chosen.iter().map(|item| item.title.as_str()).collect();
    format!(
        "Bring {} from {of}: {}",
        super::services::counted(files, "files"),
        names.join(", ")
    )
}

/// Where a migration's files go.
pub enum Sink {
    /// The workspace's mounted folder on this computer, and the folder in it they go under.
    Folder(PathBuf),
    /// Uploads into the workspace's tree, under this folder of it.
    Upload(String),
}

impl Sink {
    /// The same place, a folder `name` further down.
    #[must_use]
    pub fn under(&self, name: &str) -> Self {
        match self {
            Self::Folder(folder) => Self::Folder(folder.join(name)),
            Self::Upload(under) if under.is_empty() => Self::Upload(name.to_owned()),
            Self::Upload(under) => Self::Upload(format!("{under}/{name}")),
        }
    }
}

/// The folder the workspace `id` has on this computer, among `folders`, when it is mounted.
#[must_use]
pub fn mounted_folder(folders: &BTreeMap<String, PathBuf>, id: &str) -> Option<PathBuf> {
    let folder = folders.get(id)?;
    is_mounted(folder).then(|| folder.clone())
}

/// Folders on this computer.
pub struct Folders;

impl super::Source for Folders {
    fn here(&self, _: &super::Cx<'_>, row: &'static super::registry::Row) -> super::Here {
        super::Here {
            next: Some(format!("tilo migrate review {}", row.key)),
            ..super::Here::default()
        }
    }

    fn review(
        &self,
        cx: &super::Cx<'_>,
        row: &'static super::registry::Row,
        _: Option<&str>,
    ) -> Result<Review> {
        Ok(review(
            cx.home,
            cx.place.review(row.key)?.as_ref(),
            cx.folders,
        ))
    }

    fn summary(&self, row: &'static super::registry::Row, review: &Review) -> String {
        summary(review, row.title)
    }

    fn files_under(&self, _: &'static super::registry::Row, _: &Review) -> Option<&'static str> {
        Some("")
    }

    fn land(
        &self,
        cx: &super::Cx<'_>,
        _: &'static super::registry::Row,
        review: &Review,
        sink: Option<&Sink>,
        lander: &mut Lander<'_>,
    ) -> Result<()> {
        let sink = sink.ok_or_else(|| anyhow!("files have nowhere to go"))?;
        land(
            &Local {
                home: cx.home.to_path_buf(),
            },
            review,
            sink,
            cx.place,
            lander,
        )
    }

    fn landed(
        &self,
        _: &super::Cx<'_>,
        _: &'static super::registry::Row,
        journal: &super::state::Journal,
    ) -> Result<usize> {
        // Files are counted as the last run found them: brought, or there already.
        Ok(journal
            .brought
            .values()
            .sum::<usize>()
            .saturating_add(journal.already_there))
    }
}

/// Whether `path` is a mount point: its device differs from its parent's.
fn is_mounted(path: &Path) -> bool {
    let volume = |path: &Path| {
        tilo_files::native::FileStamp::of(path)
            .ok()
            .flatten()
            .map(|stamp| stamp.id().0)
    };
    match (volume(path), path.parent().and_then(volume)) {
        (Some(here), Some(parent)) => here != parent,
        _ => false,
    }
}

/// How a migration's copying stands, shared by the threads that copy.
#[derive(Default)]
struct Counts {
    copied: AtomicUsize,
    already: AtomicUsize,
    bytes: AtomicU64,
    failed: Mutex<Vec<Problem>>,
}

impl Counts {
    /// `entry` did not come over, for `error`.
    fn fail(&self, entry: &Entry, error: &anyhow::Error) {
        self.failed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(Problem {
                key: entry.id.clone(),
                name: entry.path.clone(),
                why: format!("{error:#}"),
            });
    }
}

/// Bring the chosen items of `review` from `tree` into `sink`, as the lander's invocation.
///
/// # Errors
/// The migration was stopped, the workspace refused, or files could not be copied.
pub fn land(
    tree: &dyn Tree,
    review: &Review,
    sink: &Sink,
    place: &Place,
    lander: &mut Lander<'_>,
) -> Result<()> {
    let started = Instant::now();
    let mut copies = None;
    let mut total_bytes = 0_u64;
    let mut total_files = 0_usize;
    let mut failed = Vec::new();
    let mut left_out = Vec::new();
    for item in review
        .chosen()
        .into_iter()
        .filter(|item| item.within.is_none())
    {
        if lander.stopping() {
            return Err(super::Stopped.into());
        }
        // An item that cannot be read at all fails alone: the others still come over.
        let (entries, unread) = match tree.files(&item.key) {
            Ok(found) => found,
            Err(error) => {
                failed.push(Problem {
                    key: item.key.clone(),
                    name: item.title.clone(),
                    why: format!("{error:#}"),
                });
                continue;
            }
        };
        for problem in &unread {
            lander.say(&format!("left out: {}: {}", problem.name, problem.why));
        }
        left_out.extend(unread);
        let counts = match sink {
            Sink::Folder(root) => {
                let log = match &copies {
                    Some(log) => log,
                    None => copies.insert(CopyLog::load(place, lander, root)?),
                };
                copy_into(tree, &entries, root, place, lander, log)?
            }
            Sink::Upload(under) => upload(tree, &entries, under, lander)?,
        };
        let failed_here = std::mem::take(
            &mut *counts
                .failed
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        total_bytes = total_bytes.saturating_add(counts.bytes.load(Ordering::Relaxed));
        total_files = total_files.saturating_add(counts.copied.load(Ordering::Relaxed));
        if failed_here.is_empty() {
            lander.note([format!("folder:{}", item.key)])?;
        }
        failed.extend(failed_here);
    }
    let said = failed
        .iter()
        .take(20)
        .map(|problem| format!("{}: {}", problem.name, problem.why))
        .collect::<Vec<_>>()
        .join("\n  ");
    let count = failed.len();
    lander.journal.left_out = left_out;
    lander.journal.failed = failed;
    if count > 0 {
        bail!("{count} did not come over (start again to retry only them):\n  {said}");
    }
    let elapsed = started.elapsed();
    let seconds = elapsed.as_secs_f64();
    // The transfer rate, read by the toolkit's one rate formatter: the bytes over the seconds
    // they took.
    #[allow(
        clippy::cast_precision_loss,
        reason = "a transfer rate shown to a person keeps a fraction of a byte per second"
    )]
    let per_second = total_bytes as f64 / seconds.max(0.001);
    lander.say(&format!(
        "{total_files} files, {} in {seconds:.1} s ({})",
        tilo_formats::sized_source(total_bytes, tilo_formats::Units::Decimal),
        tilo_formats::rate_source(per_second, tilo_formats::Units::Decimal)
    ));
    Ok(())
}

/// Older journals recorded only the size. They still protect a later migration's ownership,
/// but cannot prove that a file has not been edited.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
enum Proof {
    Digest(String),
    SizeOnly(u64),
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Written {
    root: PathBuf,
    files: Vec<(Proof, PathBuf)>,
}

/// The field an invocation notes what it wrote in.
fn written_field(invocation: &str) -> String {
    format!("{WRITTEN}{invocation}")
}

const WRITTEN: &str = "written-";

/// The files every other invocation of `source` wrote, which undoing one leaves alone.
fn written_by_others(place: &Place, source: &str, invocation: &str) -> Result<BTreeSet<PathBuf>> {
    let own = written_field(invocation);
    let mut paths = BTreeSet::new();
    for field in place.fields(source) {
        if field == own || !field.starts_with(WRITTEN) {
            continue;
        }
        if let Some(written) = place.field::<Written>(source, &field)? {
            paths.extend(written.files.into_iter().map(|(_, path)| path));
        }
    }
    Ok(paths)
}

/// Read the run's undo record once for all the selected folders. Only a
/// matching path and digest can credit an existing file to this run.
struct CopyLog {
    field: String,
    previous: BTreeMap<PathBuf, String>,
    written: Mutex<Written>,
}

impl CopyLog {
    fn load(place: &Place, lander: &Lander<'_>, root: &Path) -> Result<Self> {
        let field = written_field(&lander.invocation().id);
        let written = place
            .field::<Written>(lander.source(), &field)?
            .unwrap_or_else(|| Written {
                root: root.to_path_buf(),
                files: Vec::new(),
            });
        let previous = written
            .files
            .iter()
            .filter_map(|(proof, path)| match proof {
                Proof::Digest(hash) => Some((path.clone(), hash.clone())),
                Proof::SizeOnly(_) => None,
            })
            .collect();
        Ok(Self {
            field,
            previous,
            written: Mutex::new(written),
        })
    }
}

/// Copy `entries` into the mounted folder `root`, many at once.
fn copy_into(
    tree: &dyn Tree,
    entries: &[Entry],
    root: &Path,
    place: &Place,
    lander: &mut Lander<'_>,
    log: &CopyLog,
) -> Result<Counts> {
    let counts = Counts::default();
    let next = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let mut reported = (0_usize, 0_usize);
    let mut report = |lander: &mut Lander<'_>| -> Result<()> {
        let now = (
            counts.copied.load(Ordering::Relaxed),
            counts.already.load(Ordering::Relaxed),
        );
        if now != reported {
            lander.count(
                "files",
                now.0.saturating_sub(reported.0),
                now.1.saturating_sub(reported.1),
            )?;
            reported = now;
        }
        Ok(())
    };
    let progress = std::thread::scope(|scope| -> Result<()> {
        // The last worker closes the channel. Claiming the last entry says
        // nothing about how long its contents will still take to arrive.
        let (running, finished) = std::sync::mpsc::channel::<()>();
        let (stop, next, counts) = (&stop, &next, &counts);
        for _ in 0..COPIES_AT_ONCE.min(entries.len()) {
            let worker = running.clone();
            scope.spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let at = next.fetch_add(1, Ordering::Relaxed);
                    let Some(entry) = entries.get(at) else { break };
                    copy_one(tree, entry, root, counts, log, stop);
                }
                drop(worker);
            });
        }
        drop(running);
        while finished.recv_timeout(Duration::from_millis(100))
            == Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        {
            if lander.stopping() {
                stop.store(true, Ordering::Relaxed);
                break;
            }
            if let Err(error) = report(lander) {
                stop.store(true, Ordering::Relaxed);
                return Err(error);
            }
        }
        Ok(())
    });
    // Always keep the undo record for files already published, even when
    // reporting progress failed while the workers were finishing.
    place.keep_field(
        lander.source(),
        &log.field,
        &*log
            .written
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    )?;
    progress?;
    report(lander)?;
    if stop.load(Ordering::Relaxed) {
        return Err(super::Stopped.into());
    }
    Ok(counts)
}

fn open_regular(path: &Path) -> Result<std::fs::File> {
    let parent = path.parent().context("missing parent folder")?;
    let name = path.file_name().context("missing file name")?;
    let dir = PinnedDirectory::open_absolute(parent)?;
    Ok(dir.open_regular(name, false, false)?)
}

fn fingerprint(file: &std::fs::File) -> Result<blake3::Hash> {
    let mut hash = blake3::Hasher::new();
    hash.update_reader(file)?;
    Ok(hash.finalize())
}

/// Hash each chunk as it is compared or copied. When writing a new file,
/// hash only the bytes it accepted. Reading it back would race a workspace edit.
struct HashingWriter<'a> {
    file: Option<&'a mut std::fs::File>,
    stop: &'a AtomicBool,
    hash: &'a mut blake3::Hasher,
}

impl Write for HashingWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        check_stop(self.stop)?;
        if let Some(file) = &mut self.file {
            file.write_all(bytes)?;
        }
        self.hash.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.as_mut().map_or(Ok(()), Write::flush)
    }
}

fn check_stop(stop: &AtomicBool) -> io::Result<()> {
    // Interrupted would make io::copy retry the same write.
    if stop.load(Ordering::Relaxed) {
        return Err(io::Error::other(super::Stopped));
    }
    Ok(())
}

fn copy_one(
    tree: &dyn Tree,
    entry: &Entry,
    root: &Path,
    counts: &Counts,
    log: &CopyLog,
    stop: &AtomicBool,
) {
    match copy_new(tree, entry, root, stop) {
        Ok(CopyOutcome::Created(path, hash, bytes)) => {
            log.written
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .files
                .push((Proof::Digest(hash.to_string()), path));
            counts.copied.fetch_add(1, Ordering::Relaxed);
            counts.bytes.fetch_add(bytes, Ordering::Relaxed);
        }
        Ok(CopyOutcome::Existing(path, hash)) => {
            if log
                .previous
                .get(&path)
                .is_some_and(|digest| digest == hash.to_hex().as_str())
            {
                counts.copied.fetch_add(1, Ordering::Relaxed);
            } else {
                counts.already.fetch_add(1, Ordering::Relaxed);
            }
        }
        Err(error) => counts.fail(entry, &error),
    }
}

/// Create only missing components, starting from a directory opened without following links.
/// A sibling being copied in parallel can win the race to create each directory.
fn destination_parent(path: &Path) -> Result<std::sync::Arc<PinnedDirectory>> {
    let mut missing = Vec::new();
    let mut here = path;
    let mut dir = loop {
        match PinnedDirectory::open_absolute(here) {
            Ok(dir) => break dir,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                missing.push(here.file_name().context("missing folder name")?);
                here = here.parent().context("missing parent")?;
            }
            Err(e) => return Err(e.into()),
        }
    };
    for name in missing.into_iter().rev() {
        let child = Path::new(name);
        if let Err(e) =
            cap_primitives::fs::create_dir(&dir.file, child, &cap_primitives::fs::DirOptions::new())
            && e.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(e.into());
        }
        let meta = crate::pinned::nofollow::metadata_nofollow(&dir.file, child)?;
        dir = dir.open_child(name, &meta)?;
    }
    Ok(dir)
}

enum CopyOutcome {
    Created(PathBuf, blake3::Hash, u64),
    Existing(PathBuf, blake3::Hash),
}

/// Publish a whole file once. A name taken during the copy gets the same content check as
/// one present from the start, without reading the source a second time.
fn copy_new(tree: &dyn Tree, entry: &Entry, root: &Path, stop: &AtomicBool) -> Result<CopyOutcome> {
    let relative = Path::new(&entry.path);
    if !relative
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)))
    {
        bail!("invalid destination path");
    }
    let to = root.join(relative);
    let parent = to.parent().context("missing destination folder")?;
    let dir = destination_parent(parent)?;
    let name = to.file_name().context("missing file name")?;
    let existing = || -> Result<blake3::Hash> {
        let mut file = dir.open_regular(name, false, false)?;
        let mut hash = blake3::Hasher::new();
        io::copy(
            &mut file,
            &mut HashingWriter {
                file: None,
                stop,
                hash: &mut hash,
            },
        )?;
        Ok(hash.finalize())
    };
    let mut hash = blake3::Hasher::new();
    if to.try_exists()? {
        let existing = existing()?;
        tree.write_to(
            entry,
            &mut HashingWriter {
                file: None,
                stop,
                hash: &mut hash,
            },
        )?;
        if hash.finalize() == existing {
            return Ok(CopyOutcome::Existing(to, existing));
        }
    } else {
        let result = tilo_files::native::atomic::create_private_streaming(&to, |file| {
            tree.write_to(
                entry,
                &mut HashingWriter {
                    file: Some(file),
                    stop,
                    hash: &mut hash,
                },
            )
            .map_err(io::Error::other)?;
            check_stop(stop)?;
            if let Some(modified) = entry.modified {
                let _ = file.set_modified(modified);
            }
            dir.validate()
        });
        match result {
            Ok(()) => return Ok(CopyOutcome::Created(to, hash.finalize(), hash.count())),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                let existing = existing()?;
                if existing == hash.finalize() {
                    return Ok(CopyOutcome::Existing(to, existing));
                }
            }
            Err(e) => return Err(e.into()),
        }
    }
    bail!("A different file already exists here. Rename one of the files and try again.")
}

/// Upload `entries` into the workspace's tree under `under`: bytes first, then the tree takes
/// them in steps of the invocation.
fn upload(
    tree: &dyn Tree,
    entries: &[Entry],
    under: &str,
    lander: &mut Lander<'_>,
) -> Result<Counts> {
    let counts = Counts::default();
    // A file that is not on this computer is fetched into a staging folder first, which goes
    // once the workspace took its files.
    let mut staging = Vec::new();
    let scratch = lander.scratch().join(lander.source());
    let mut files = Vec::with_capacity(entries.len());
    for entry in entries {
        if lander.stopping() {
            return Err(super::Stopped.into());
        }
        let path = if let Some(path) = tree.local(entry) {
            path
        } else {
            if staging.is_empty() {
                std::fs::create_dir_all(&scratch)?;
            }
            let mut temp = tempfile::NamedTempFile::new_in(&scratch)?;
            if let Err(error) = tree.write_to(entry, temp.as_file_mut()) {
                counts.fail(entry, &error);
                continue;
            }
            let path = temp.into_temp_path();
            let to = path.to_path_buf();
            staging.push(path);
            to
        };
        files.push((path, entry.path.clone()));
    }
    for step in files.chunks(TREE_STEP_FILES) {
        if lander.stopping() {
            return Err(super::Stopped.into());
        }
        let (workspace, invocation) = lander.workspace()?;
        let contents = workspace.put_files(step)?;
        let listed: Vec<Value> = step
            .iter()
            .zip(&contents)
            .map(|((_, name), content)| {
                let (dir, base) = name.rsplit_once('/').unwrap_or(("", name));
                let dir = [under, dir]
                    .iter()
                    .filter(|part| !part.is_empty())
                    .copied()
                    .collect::<Vec<_>>()
                    .join("/");
                json!({"content": content, "name": base, "dir": dir})
            })
            .collect();
        let list = workspace.put(&serde_json::to_vec(&listed)?)?;
        let answer = workspace.act(invocation, "files#open", json!({"files": list}))?;
        let put = answer
            .result()
            .and_then(|result| result.get("count"))
            .and_then(Value::as_u64)
            .map_or(step.len(), |count| usize::try_from(count).unwrap_or(0));
        let bytes: u64 = step
            .iter()
            .filter_map(|(path, _)| std::fs::metadata(path).ok())
            .map(|meta| meta.len())
            .sum();
        counts.copied.fetch_add(put, Ordering::Relaxed);
        counts.bytes.fetch_add(bytes, Ordering::Relaxed);
        lander.count("files", put, 0)?;
    }
    Ok(counts)
}

/// Only remove the same regular file that was inspected, through its held directory.
fn remove_unchanged(path: &Path, digest: &str) -> Result<bool> {
    let dir = PinnedDirectory::open_absolute(path.parent().context("missing parent")?)?;
    let name = path.file_name().context("missing file name")?;
    let file = dir.open_regular(name, false, false)?;
    let before = cap_primitives::fs::Metadata::from_file(&file)?;
    if fingerprint(&file)?.to_hex().as_str() != digest {
        return Ok(false);
    }
    dir.validate()?;
    let now = crate::pinned::nofollow::metadata_nofollow(&dir.file, Path::new(name))?;
    if !crate::pinned::same_snapshot(&before, &now) {
        return Ok(false);
    }
    cap_primitives::fs::remove_file(&dir.file, Path::new(name))?;
    Ok(true)
}

/// Take back what `invocation` wrote into a mounted folder: each file it wrote that still has
/// the contents it wrote, then the folders that left empty. How many files went, or `None` when it
/// wrote into no folder here.
///
/// # Errors
/// Its list could not be read.
pub fn undo_written(place: &Place, source: &str, invocation: &str) -> Result<Option<usize>> {
    let field = written_field(invocation);
    let Some(written) = place.field::<Written>(source, &field)? else {
        return Ok(None);
    };
    let others = written_by_others(place, source, invocation)?;
    let root = written.root;
    let mut removed = 0_usize;
    let mut folders = BTreeSet::new();
    for (proof, path) in written.files {
        let Proof::Digest(digest) = proof else {
            continue;
        };
        // A later migration wrote it again: it is that one's now.
        if others.contains(&path) {
            continue;
        }
        if path.starts_with(&root) && remove_unchanged(&path, &digest).unwrap_or(false) {
            removed = removed.saturating_add(1);
            let mut dir = path.parent().map(Path::to_path_buf);
            while let Some(at) = dir {
                if !at.starts_with(&root) || at == root {
                    break;
                }
                folders.insert((
                    usize::MAX.saturating_sub(at.components().count()),
                    at.clone(),
                ));
                dir = at.parent().map(Path::to_path_buf);
            }
        }
    }
    // Deepest first, so a folder whose folders emptied goes too; a folder that holds anything
    // else stays.
    for (_, dir) in folders {
        let _ = std::fs::remove_dir(&dir);
    }
    place.forget_field(source, &field)?;
    Ok(Some(removed))
}

/// Where a migration of `source` lands: the workspace's folder here when it is mounted, uploads
/// otherwise, or what to do when neither reaches it.
///
/// # Errors
/// It lands in this computer's workspace, which has no folder mounted here.
pub fn sink(
    folders: &BTreeMap<String, PathBuf>,
    workspace: &str,
    hosted: bool,
    under: &str,
) -> Result<Sink> {
    if let Some(folder) = mounted_folder(folders, workspace) {
        return Ok(Sink::Folder(if under.is_empty() {
            folder
        } else {
            folder.join(under)
        }));
    }
    if hosted {
        return Ok(Sink::Upload(under.to_owned()));
    }
    Err(anyhow!(
        "the workspace's folder isn't on this computer, so there is nowhere to copy the files to. \
         See it with `tilo folders`, give it one with `tilo folders add <workspace>`, then start again"
    ))
}
