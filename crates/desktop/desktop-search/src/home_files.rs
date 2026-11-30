//! The person's home folder, found by name and, once the content index has read them, by what
//! its files hold ([`crate::files_index`]): what the session answers the device's search with.
//!
//! Only the person's session reads their home folder: the device's daemon runs as an account of
//! its own that is kept out of every home, and keeps what it indexes where every person on the
//! machine shares it. So the session keeps the names and the content index in the person's own
//! cache, and the device's one search asks it ([`HomeFiles::find`]), told what the asking
//! caller's grant reaches of the folder. Nothing past that grant is answered.
//!
//! Names come from a walk of the home folder on a thread of its own ([`FileNames::scan`]), so
//! the session never waits for the disk; until the walk is done, a search finds what it has
//! reached. A watch on the same folders, armed before the walk, keeps the names current after it:
//! a file or folder made, removed or renamed is found (or no longer found) at the next search. The
//! same watch reports writes to the content index, which reads a written file again: what it
//! holds now finds it, what it held before no longer does. A result opens the file where the host
//! opens files, as its `file://` address.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, RwLock, Weak, mpsc};

use tilo_files::ChangeKind;
use tilo_files::native::{ChangeWatch, WatchEvent, Watcher};
use tilo_ui_base::text_match::{FieldWeight, ListIndex};
use tilo_workspace_records::search::{FOUND_HOME_FILE, FOUND_HOME_FOLDER, Found, HomeFind};

use crate::files_index::{FilesIndex, MAX_DEPTH, should_skip};

/// The most names kept.
const MAX_NAMES: usize = 200_000;
/// The most results one query answers by name, and the most by content.
const MAX_ROWS: usize = 64;

/// The rank of a file found by what it holds, not its name: still a match, below any named one
/// (a tenth of a name's best).
fn content_rank() -> i32 {
    ui::search::MatchTier::Prefix.percent() / 10
}

/// The names found, each with whether it is a folder.
type Names = BTreeMap<PathBuf, bool>;

/// The names under the home folder, as far as the walk has come and as the
/// watch has followed them since.
#[derive(Clone, Default)]
pub struct FileNames(Arc<Held>);

#[derive(Default)]
struct Held {
    names: RwLock<Names>,
    /// Ends the thread that keeps the names, and its watch, once the last
    /// handle goes.
    stop: Option<Mutex<mpsc::Sender<Message>>>,
}

impl Drop for Held {
    fn drop(&mut self) {
        if let Some(stop) = &self.stop {
            let _ = stop
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .send(Message::Stop);
        }
    }
}

/// Who else takes each batch of changes the watch delivers: the content index.
type Follower = Box<dyn Fn(&[WatchEvent]) + Send>;

/// What the thread that keeps the names is told.
enum Message {
    /// Changes the watch delivered together, in order.
    Changes(Vec<WatchEvent>),
    /// Every handle is gone.
    Stop,
}

impl FileNames {
    /// Walk `home` on a thread of its own, skipping what the content index
    /// skips (hidden folders, build output, caches), and follow its changes
    /// from then on.
    #[must_use]
    pub fn scan(home: PathBuf) -> Self {
        Self::scan_with(home, None)
    }

    /// [`Self::scan`], handing every change the watch delivers to `follower` as well.
    #[must_use]
    pub fn scan_with(home: PathBuf, follower: Option<Follower>) -> Self {
        let (sender, messages) = mpsc::channel();
        let names = Self(Arc::new(Held {
            names: RwLock::default(),
            stop: Some(Mutex::new(sender.clone())),
        }));
        let kept = Arc::downgrade(&names.0);
        let spawned = std::thread::Builder::new()
            .name("tilo-file-names".into())
            .spawn(move || keep(&home, &kept, &sender, &messages, follower));
        if let Err(error) = spawned {
            tracing::warn!(%error, "the file names are not walked");
        }
        names
    }

    /// Names known up front: `(path, is a folder)`.
    #[must_use]
    pub fn from_paths(paths: impl IntoIterator<Item = (PathBuf, bool)>) -> Self {
        Self(Arc::new(Held {
            names: RwLock::new(paths.into_iter().collect()),
            stop: None,
        }))
    }
}

/// The thread that keeps the names: watch `home`, walk it, then take in
/// each change, until the names are dropped.
///
/// The watch is armed first and its changes wait in `messages` until the
/// walk is done, so nothing made or removed meanwhile is missed. Each
/// change says what its path is when it was delivered, later than the walk
/// saw it, so taking the changes in after the walk leaves each name as it
/// is now.
fn keep(
    home: &Path,
    kept: &Weak<Held>,
    sender: &mpsc::Sender<Message>,
    messages: &mpsc::Receiver<Message>,
    follower: Option<Follower>,
) {
    let _watch = watch(home, sender.clone(), follower);
    let mut batch = Names::new();
    walk(home, home, MAX_NAMES, &mut batch, Some(kept));
    let Some(held) = kept.upgrade() else {
        return;
    };
    held.write().append(&mut batch);
    drop(held);
    while let Ok(Message::Changes(events)) = messages.recv() {
        let Some(held) = kept.upgrade() else {
            return;
        };
        for event in &events {
            if event.kind == ChangeKind::Rescan {
                let mut fresh = Names::new();
                walk(home, home, MAX_NAMES, &mut fresh, None);
                *held.write() = fresh;
            } else {
                take(home, &held, event);
            }
        }
    }
}

/// A watch on every folder the walk reaches, reporting names made, removed
/// and renamed to `sender`, and those and writes to `follower`. Without one
/// the walk's names stay as they were found.
fn watch(
    home: &Path,
    sender: mpsc::Sender<Message>,
    follower: Option<Follower>,
) -> Option<ChangeWatch> {
    let skipped = home.to_path_buf();
    let watcher = Watcher::tree(home)
        // A folder whose entries the walk does not reach is not watched.
        .skip(move |folder| should_skip(folder, &skipped) || depth(folder, &skipped) >= MAX_DEPTH);
    // Writes are reported only to who reads what files hold: names alone are told what is made,
    // removed and renamed.
    let watcher = if follower.is_some() {
        watcher
    } else {
        watcher.presence()
    };
    watcher
        .start(move |events| {
            if let Some(follower) = &follower {
                follower(events);
            }
            let _ = sender.send(Message::Changes(events.to_vec()));
        })
        .map_err(|error| tracing::warn!(%error, "the file names do not follow changes"))
        .ok()
}

/// How far below `home` `path` is: its children are 1.
fn depth(path: &Path, home: &Path) -> usize {
    path.strip_prefix(home)
        .map_or(usize::MAX, |below| below.components().count())
}

/// Whether the walk keeps `path`: within reach and not skipped.
fn reached(path: &Path, home: &Path) -> bool {
    (1..=MAX_DEPTH).contains(&depth(path, home)) && !should_skip(path, home)
}

/// Add at most `room` names below `top` (and `top` itself, unless it is
/// `home`) to `names`, as the content index walks them. With `kept`, every
/// thousand names found are handed to the kept names at once, so search
/// finds them while the walk goes on.
fn walk(home: &Path, top: &Path, room: usize, names: &mut Names, kept: Option<&Weak<Held>>) {
    let min_depth = usize::from(top == home);
    let max_depth = MAX_DEPTH.saturating_sub(depth(top, home).min(MAX_DEPTH));
    for entry in walkdir::WalkDir::new(top)
        .min_depth(min_depth)
        .max_depth(max_depth)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| !should_skip(entry.path(), home))
        .filter_map(Result::ok)
        .take(room)
    {
        names.insert(entry.path().to_path_buf(), entry.file_type().is_dir());
        if let Some(kept) = kept
            && names.len() >= 1024
        {
            let Some(held) = kept.upgrade() else {
                return;
            };
            held.write().append(names);
        }
    }
}

/// Take in one change the watch reported.
fn take(home: &Path, held: &Arc<Held>, event: &WatchEvent) {
    let path = &event.path;
    if event.kind == ChangeKind::Removed {
        held.forget(path);
        return;
    }
    if !reached(path, home) {
        return;
    }
    // A write to a file, or a folder's own attributes changing, brings no name.
    if event.kind == ChangeKind::Changed && held.read().contains_key(path) {
        return;
    }
    // A creation where the platform does not tell one apart arrives as a
    // change: what the path is now decides.
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => {
            // A folder moved in brings its names; the watch reports only
            // the folder.
            let room = MAX_NAMES.saturating_sub(held.read().len());
            let mut found = Names::new();
            walk(home, path, room, &mut found, None);
            held.write().append(&mut found);
        }
        Ok(_) => {
            let mut names = held.write();
            if names.len() < MAX_NAMES || names.contains_key(path) {
                names.insert(path.clone(), false);
            }
        }
        Err(_) => tilo_failure::ignored!(
            "a folder that cannot be walked has no names to offer",
            held.forget(path)
        ),
    }
}

impl Held {
    fn read(&self) -> std::sync::RwLockReadGuard<'_, Names> {
        self.names.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, Names> {
        self.names.write().unwrap_or_else(PoisonError::into_inner)
    }

    /// Forget `path` and everything below it.
    fn forget(&self, path: &Path) {
        let mut names = self.write();
        let below: Vec<PathBuf> = names
            .range::<Path, _>((std::ops::Bound::Included(path), std::ops::Bound::Unbounded))
            .map(|(name, _)| name)
            .take_while(|name| name.starts_with(path))
            .cloned()
            .collect();
        for name in below {
            names.remove(&name);
        }
    }
}

/// The person's home folder as the session searches it: the names under it, and what its files
/// hold through the content index, when the session keeps one.
#[derive(Clone)]
pub struct HomeFiles {
    home: PathBuf,
    names: FileNames,
    content: Option<Arc<FilesIndex>>,
}

impl HomeFiles {
    /// Search `names` under `home`, and what its files hold through `content` when the session
    /// keeps that index.
    #[must_use]
    pub fn new(home: PathBuf, names: FileNames, content: Option<Arc<FilesIndex>>) -> Self {
        Self {
            home,
            names,
            content,
        }
    }

    /// The person's home folder `home`, its names walked and followed and its files' contents
    /// indexed in the person's own cache, each on a thread of its own: what the session answers
    /// the device's search with. Without a content index (its directory could not be opened)
    /// files are still found by name, and the log says why.
    #[must_use]
    pub fn open(home: PathBuf) -> Self {
        let content = FilesIndex::open_or_create(&home);
        Self::with_content(home, content)
    }

    /// [`Self::open`], the content index kept in `index`.
    #[must_use]
    pub fn open_in(home: PathBuf, index: &Path) -> Self {
        let content = FilesIndex::open_in(&home, index);
        Self::with_content(home, content)
    }

    fn with_content(
        home: PathBuf,
        content: Result<FilesIndex, tilo_search::TantivyError>,
    ) -> Self {
        let content = content
            .inspect_err(|error| tracing::warn!(%error, "files are found by name alone"))
            .ok()
            .map(Arc::new);
        let names = FileNames::scan_with(
            home.clone(),
            content
                .as_ref()
                .map(|content| Box::new(content.follow()) as Follower),
        );
        Self::new(home, names, content)
    }

    /// What `find`'s words find in the home folder, within what its grant reaches: the files and
    /// folders named so first, best first, then the files whose contents hold the words. Blocks
    /// on the content index; asked off any loop.
    #[must_use]
    pub fn find(&self, find: &HomeFind) -> Vec<Found> {
        let needle = find.needle.trim();
        if needle.is_empty() || find.grant.is_empty() {
            return Vec::new();
        }
        let granted = |path: &Path| {
            path.strip_prefix(&self.home)
                .is_ok_and(|below| find.grant.reaches(below))
        };
        let ranker = ListIndex::default();
        let mut found: Vec<Found> = self
            .names
            .0
            .read()
            .iter()
            .filter(|(path, _)| granted(path))
            .filter_map(|(path, folder)| {
                let file = path.file_name()?.to_string_lossy();
                let rank = ranker
                    .ranks(needle, [[(file.as_ref(), FieldWeight::TITLE)]])
                    .into_iter()
                    .next()
                    .flatten()?;
                Some(self.found(path, *folder, rank))
            })
            .collect();
        found.sort_by_key(|found| std::cmp::Reverse(found.rank));
        found.truncate(MAX_ROWS);
        if let Some(content) = &self.content {
            for hit in content.query(needle, MAX_ROWS) {
                if !granted(&hit.path) {
                    continue;
                }
                let resource = crate::file_uri(&hit.path);
                if found.iter().any(|found| found.resource == resource) {
                    continue;
                }
                found.push(self.found(&hit.path, false, content_rank()));
            }
        }
        found
    }

    /// The result naming `path`, a folder when `folder` says so, ranked `rank`: by its name,
    /// under the folder it is in, below the home folder.
    fn found(&self, path: &Path, folder: bool, rank: i32) -> Found {
        let label = path
            .file_name()
            .map_or_else(|| path.to_string_lossy(), |name| name.to_string_lossy())
            .into_owned();
        let place = path
            .parent()
            .map(|parent| parent.strip_prefix(&self.home).unwrap_or(parent))
            .map(|parent| parent.to_string_lossy().into_owned())
            .filter(|place| !place.is_empty());
        Found {
            resource: crate::file_uri(path),
            kind: if folder {
                FOUND_HOME_FOLDER
            } else {
                FOUND_HOME_FILE
            }
            .to_owned(),
            label,
            subtitle: place,
            rank: Some(rank),
            ..Found::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use tilo_workspace_records::search::HomeGrant;

    use super::*;

    tilo_test_env::scenario! {
        fn files_are_found_by_name_as_the_walk_and_its_changes_bring_them;

        phase a_file_is_found_by_name_and_opens_by_its_address;
        {
            let home = PathBuf::from("/home/mara");
            let names = FileNames::from_paths([
                (home.join("Documents/Budget 2026.ods"), false),
                (home.join("Documents"), true),
            ]);
            let files = HomeFiles::new(home, names, None);
            let found = files.find(&whole("budget"));
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].subtitle.as_deref(), Some("Documents"));
            assert_eq!(found[0].kind, FOUND_HOME_FILE);
            assert_eq!(
                found[0].resource,
                "file:///home/mara/Documents/Budget%202026.ods"
            );
            assert_eq!(files.find(&whole("documents"))[0].kind, FOUND_HOME_FOLDER);
            assert!(files.find(&whole("")).is_empty());
        }

        phase only_what_the_grant_reaches_is_found;
        {
            let home = PathBuf::from("/home/mara");
            let names = FileNames::from_paths([
                (home.join("Documents/plan.txt"), false),
                (home.join("Private/plan-b.txt"), false),
            ]);
            let files = HomeFiles::new(home, names, None);
            let asked = |folders: &[&str]| -> Vec<String> {
                files
                    .find(&HomeFind {
                        needle: "plan".into(),
                        grant: HomeGrant {
                            folders: folders.iter().map(|folder| (*folder).to_owned()).collect(),
                        },
                    })
                    .into_iter()
                    .map(|found| found.label)
                    .collect()
            };
            assert!(asked(&[]).is_empty(), "no grant reaches nothing");
            assert_eq!(asked(&["Documents"]), ["plan.txt"]);
            assert_eq!(asked(&[""]).len(), 2, "the whole folder reaches both");
        }

        phase the_walk_finds_names_without_hidden_folders;
        {
            let home = tempfile::tempdir().expect("a home");
            std::fs::create_dir_all(home.path().join("Notes")).expect("a folder");
            std::fs::create_dir_all(home.path().join(".cache")).expect("a cache");
            std::fs::write(home.path().join("Notes/plan.txt"), "x").expect("a file");
            std::fs::write(home.path().join(".cache/plan-cache.txt"), "x").expect("a file");
            let names = FileNames::scan(home.path().to_path_buf());
            let files = HomeFiles::new(home.path().to_path_buf(), names, None);
            let titles = found_when(&files, "plan", |titles| !titles.is_empty());
            assert_eq!(titles, ["plan.txt"]);
        }

        phase names_follow_files_made_renamed_and_removed_after_the_walk;
        {
            let home = tempfile::tempdir().expect("a home");
            std::fs::create_dir_all(home.path().join("Notes")).expect("a folder");
            std::fs::write(home.path().join("Notes/plan.txt"), "x").expect("a file");
            let names = FileNames::scan(home.path().to_path_buf());
            let files = HomeFiles::new(home.path().to_path_buf(), names, None);
            assert_eq!(found_when(&files, "plan", |t| !t.is_empty()), ["plan.txt"]);

            std::fs::write(home.path().join("Notes/budget.ods"), "x").expect("a new file");
            assert_eq!(
                found_when(&files, "budget", |t| !t.is_empty()),
                ["budget.ods"]
            );

            // A folder moved in from one search skips brings what it holds;
            // what stays in the skipped one is not kept.
            let staging = home.path().join(".staging");
            std::fs::create_dir_all(staging.join("Trips/2026")).expect("a folder");
            std::fs::write(staging.join("Trips/2026/itinerary.md"), "x").expect("a file");
            std::fs::write(staging.join("itinerary-old.md"), "x").expect("a file");
            std::fs::rename(staging.join("Trips"), home.path().join("Trips")).expect("a move");
            assert_eq!(
                found_when(&files, "itinerary", |t| !t.is_empty()),
                ["itinerary.md"]
            );

            std::fs::rename(
                home.path().join("Notes/plan.txt"),
                home.path().join("Notes/schedule.txt"),
            )
            .expect("a rename");
            assert!(found_when(&files, "plan", |t| t.is_empty()).is_empty());
            assert_eq!(
                found_when(&files, "schedule", |t| !t.is_empty()),
                ["schedule.txt"]
            );

            std::fs::remove_dir_all(home.path().join("Trips")).expect("a folder removed");
            assert!(found_when(&files, "itinerary", |t| t.is_empty()).is_empty());
            assert!(found_when(&files, "2026", |t| t.is_empty()).is_empty());
        }
    }

    /// `needle` asked with the whole home folder in reach, as the person asks it.
    fn whole(needle: &str) -> HomeFind {
        HomeFind {
            needle: needle.to_owned(),
            grant: HomeGrant::whole(),
        }
    }

    /// The labels `files` finds for `needle` once `done` holds of them, at most as long as a
    /// loaded machine takes to report a change.
    fn found_when(files: &HomeFiles, needle: &str, done: impl Fn(&[&str]) -> bool) -> Vec<String> {
        let started = std::time::Instant::now();
        loop {
            let titles: Vec<String> = files
                .find(&whole(needle))
                .into_iter()
                .map(|found| found.label)
                .collect();
            let borrowed: Vec<&str> = titles.iter().map(String::as_str).collect();
            if done(&borrowed) || started.elapsed() > std::time::Duration::from_secs(10) {
                return titles;
            }
            std::thread::park_timeout(std::time::Duration::from_millis(10));
        }
    }
}
