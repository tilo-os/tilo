//! Files end to end: the window over this device's folders, the verbs it runs on them, and what
//! it shows of the places a device publishes — a mounted workspace, attached drives and the
//! workspace's apps — through the actions and views the package itself publishes.
//!
//! The disk is a real temporary directory, so a rename, a paste and a trash are the file
//! operations the app asks for, and the view is read as a person sees it.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use tilolang::IdsLock;
use tilolang_runtime::blob::{BlobHost, FileRequest, FileValue, SaveRequest, Saved};
use tilolang_runtime::delegate::{Invocation, Invoked, Invoker};
use tilolang_runtime::files::{DocumentApp, Entry, FileTarget, FilesHost, TrashEntry};
use tilolang_runtime::host_work::{EngineHost, JobHandlers};
use tilolang_runtime::{Actor, InvokeOutcome, ResourceRef, UiNode, Value, ViewInstance};
use tilolang_tilo::host::Host;

use crate::fixtures::invoker::{Answered as _, Sent};

const SOURCE: &str = concat!(
    include_str!("../../../../apps/tl/files/app.tl"),
    "\n",
    include_str!("../../../../apps/tl/files/access.tl")
);

use crate::common::ada as me;

/// The device's disk: a temporary home folder the app reads and changes by path, with a trash
/// that keeps what was put in it until it is restored or emptied.
#[derive(Clone)]
struct Disk {
    home: PathBuf,
    trash: Rc<RefCell<BTreeMap<String, String>>>,
    /// The content store the device's preview cache keeps its pictures in; a disk without one
    /// makes no previews, as a device that keeps no previews does.
    previews: Option<Store>,
    /// The folders a terminal was opened in, in the order they were asked for.
    terminals: Rc<RefCell<Vec<String>>>,
}

impl Disk {
    fn new(home: &Path) -> Self {
        Self {
            home: home.to_path_buf(),
            trash: Rc::new(RefCell::new(BTreeMap::new())),
            previews: None,
            terminals: Rc::default(),
        }
    }

    /// The device makes a preview of every picture it is asked about, kept in `store`.
    fn making_previews(mut self, store: Store) -> Self {
        self.previews = Some(store);
        self
    }

    /// Where `path` is on this disk: `~` is the person's home, as the app names it.
    fn resolve(&self, path: &str) -> PathBuf {
        if path == "~" {
            return self.home.clone();
        }
        if let Some(rest) = path.strip_prefix("~/") {
            return self.home.join(rest);
        }
        PathBuf::from(path)
    }

    /// The path the app names this file by.
    fn app_path(&self, path: &Path) -> String {
        path.strip_prefix(&self.home).map_or_else(
            |_| path.display().to_string(),
            |inside| format!("~/{}", inside.display()),
        )
    }

    fn entry(path: &Path, named: &str) -> Option<Entry> {
        let meta = std::fs::symlink_metadata(path).ok()?;
        let name = path.file_name()?.to_string_lossy().into_owned();
        let modified = meta
            .modified()
            .ok()
            .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |since| {
                i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
            });
        Some(Entry {
            hidden: name.starts_with('.'),
            name,
            path: named.to_owned(),
            folder: meta.is_dir(),
            size: i64::try_from(meta.len()).unwrap_or(i64::MAX),
            modified,
        })
    }

    fn path_of(&self, parent: &str, name: &str) -> (PathBuf, String) {
        let named = if parent == "~" {
            format!("~/{name}")
        } else {
            format!("{}/{name}", parent.trim_end_matches('/'))
        };
        (self.resolve(&named), named)
    }
}

impl FilesHost for Disk {
    fn list(&self, path: &str) -> Result<Vec<Entry>, String> {
        let dir = self.resolve(path);
        let mut found = Vec::new();
        for item in std::fs::read_dir(&dir).map_err(|error| error.to_string())? {
            let item = item.map_err(|error| error.to_string())?;
            let name = item.file_name().to_string_lossy().into_owned();
            let named = if path == "~" {
                format!("~/{name}")
            } else {
                format!("{}/{name}", path.trim_end_matches('/'))
            };
            if let Some(entry) = Self::entry(&item.path(), &named) {
                found.push(entry);
            }
        }
        found.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(found)
    }

    fn stat(&self, path: &str) -> Result<Option<Entry>, String> {
        Ok(Self::entry(&self.resolve(path), path))
    }

    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        std::fs::read(self.resolve(path)).map_err(|error| error.to_string())
    }

    fn read_prefix(&self, path: &str, limit: u64) -> Result<Vec<u8>, String> {
        use std::io::Read;
        let mut bytes = Vec::new();
        std::fs::File::open(self.resolve(path))
            .and_then(|file| file.take(limit).read_to_end(&mut bytes))
            .map_err(|error| error.to_string())?;
        Ok(bytes)
    }

    fn watch(&self, _path: &str, run: &str) -> Result<String, String> {
        Ok(format!("watch-{run}"))
    }

    fn preview(&self, path: &str, _size: u32) -> Result<Option<FileValue>, String> {
        let Some(store) = &self.previews else {
            return Ok(None);
        };
        let name = self.resolve(path).file_name().map_or_else(
            || "preview".to_owned(),
            |name| name.to_string_lossy().into_owned(),
        );
        Ok(Some(store.keeping(
            &format!("{name}-preview.png"),
            "image/png",
            b"a preview",
        )))
    }

    fn mkdir(&self, path: &str) -> Result<Entry, String> {
        let dir = self.resolve(path);
        std::fs::create_dir(&dir).map_err(|error| error.to_string())?;
        Self::entry(&dir, path).ok_or_else(|| "the folder did not appear".to_owned())
    }

    fn write(&self, path: &str, bytes: &[u8]) -> Result<Entry, String> {
        let file = self.resolve(path);
        std::fs::write(&file, bytes).map_err(|error| error.to_string())?;
        Self::entry(&file, path).ok_or_else(|| "the file did not appear".to_owned())
    }

    fn rename(&self, path: &str, name: &str) -> Result<Entry, String> {
        let from = self.resolve(path);
        let to = from
            .parent()
            .map(|parent| parent.join(name))
            .ok_or_else(|| "it has no folder".to_owned())?;
        std::fs::rename(&from, &to).map_err(|error| error.to_string())?;
        let named = self.app_path(&to);
        Self::entry(&to, &named).ok_or_else(|| "the entry did not appear".to_owned())
    }

    fn move_entry(&self, path: &str, folder: &str) -> Result<Entry, String> {
        let from = self.resolve(path);
        let name = from
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .ok_or_else(|| "it has no name".to_owned())?;
        let (to, named) = self.path_of(folder, &name);
        std::fs::rename(&from, &to).map_err(|error| error.to_string())?;
        Self::entry(&to, &named).ok_or_else(|| "the entry did not appear".to_owned())
    }

    fn copy(&self, path: &str, folder: &str) -> Result<Entry, String> {
        let from = self.resolve(path);
        let name = from
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .ok_or_else(|| "it has no name".to_owned())?;
        // A copy never replaces: a name the folder already holds is kept both, as the device's
        // own copy does.
        let mut landing = name.clone();
        let (mut to, mut named) = self.path_of(folder, &landing);
        let stem = Path::new(&name)
            .file_stem()
            .map_or_else(|| name.clone(), |stem| stem.to_string_lossy().into_owned());
        let extension = Path::new(&name)
            .extension()
            .map(|ext| format!(".{}", ext.to_string_lossy()))
            .unwrap_or_default();
        let mut number = 2u32;
        while to.exists() {
            landing = format!("{stem} ({number}){extension}");
            (to, named) = self.path_of(folder, &landing);
            number = number.saturating_add(1);
        }
        std::fs::copy(&from, &to).map_err(|error| error.to_string())?;
        Self::entry(&to, &named).ok_or_else(|| "the copy did not appear".to_owned())
    }

    fn copy_to(&self, path: &str, to: &str) -> Result<Entry, String> {
        let from = self.resolve(path);
        let at = self.resolve(to);
        if at.exists() {
            return Err(format!("{} already exists", at.display()));
        }
        std::fs::copy(&from, &at).map_err(|error| error.to_string())?;
        Self::entry(&at, to).ok_or_else(|| "the copy did not appear".to_owned())
    }

    fn remove(&self, path: &str) -> Result<bool, String> {
        let at = self.resolve(path);
        let was_there = at.exists();
        std::fs::remove_file(&at)
            .or_else(|_| std::fs::remove_dir_all(&at))
            .map_err(|error| error.to_string())?;
        Ok(was_there)
    }

    fn trash(&self, path: &str) -> Result<TrashEntry, String> {
        let from = self.resolve(path);
        let name = from
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .ok_or_else(|| "it has no name".to_owned())?;
        let held = self.home.join(".Trash");
        std::fs::create_dir_all(&held).map_err(|error| error.to_string())?;
        let to = held.join(&name);
        std::fs::rename(&from, &to).map_err(|error| error.to_string())?;
        self.trash
            .borrow_mut()
            .insert(name.clone(), path.to_owned());
        Ok(TrashEntry {
            name,
            path: self.app_path(&to),
            original: path.to_owned(),
            deleted: 1_700_000_000,
        })
    }

    fn trash_entries(&self) -> Result<Vec<TrashEntry>, String> {
        let held = self.trash.borrow();
        let mut found: Vec<TrashEntry> = held
            .iter()
            .map(|(name, original)| TrashEntry {
                name: name.clone(),
                path: format!("~/.Trash/{name}"),
                original: original.clone(),
                deleted: 1_700_000_000,
            })
            .collect();
        found.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(found)
    }

    fn restore(&self, name: &str) -> Result<Entry, String> {
        let original = self
            .trash
            .borrow_mut()
            .remove(name)
            .ok_or_else(|| "nothing in the trash has that name".to_owned())?;
        let to = self.resolve(&original);
        std::fs::rename(self.home.join(".Trash").join(name), &to)
            .map_err(|error| error.to_string())?;
        Self::entry(&to, &original).ok_or_else(|| "the entry did not come back".to_owned())
    }

    fn document_apps(&self, _path: &str) -> Result<Vec<DocumentApp>, String> {
        Ok(vec![DocumentApp {
            id: "so.tilo.word-processor".to_owned(),
            name: "Word Processor".to_owned(),
            is_default: true,
            icon: String::new(),
        }])
    }

    fn open(&self, _file: FileTarget<'_>) -> Result<(), String> {
        Ok(())
    }

    fn terminal_at(&self, folder: &str) -> Result<(), String> {
        self.terminals.borrow_mut().push(folder.to_owned());
        Ok(())
    }

    /// The archive `to` holds, as names: this disk packs by writing the entries' paths, and
    /// unpacking reads them back.
    fn compress(&self, paths: &[String], to: &str) -> Result<i64, String> {
        let names = paths
            .iter()
            .filter_map(|path| {
                self.resolve(path)
                    .file_name()
                    .map(std::ffi::OsStr::to_owned)
            })
            .collect::<Vec<_>>();
        let mut body = String::new();
        for name in &names {
            body.push_str(&name.to_string_lossy());
            body.push('\n');
        }
        std::fs::write(self.resolve(to), body).map_err(|error| error.to_string())?;
        Ok(i64::try_from(paths.len()).unwrap_or(i64::MAX))
    }

    fn extract(&self, from: &str, to: &str) -> Result<i64, String> {
        let body =
            std::fs::read_to_string(self.resolve(from)).map_err(|error| error.to_string())?;
        let folder = self.resolve(to);
        std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
        let mut came: i64 = 0;
        for name in body.lines().filter(|line| !line.is_empty()) {
            let source = folder.parent().expect("a folder").join(name);
            std::fs::copy(&source, folder.join(name)).map_err(|error| error.to_string())?;
            came = came.saturating_add(1);
        }
        Ok(came)
    }
}

/// The device's engine for Files: a transfer is carried out at once on the test's disk, under a
/// name the folder does not hold yet; the test moves its record as the device would.
#[derive(Clone)]
struct Transfers {
    disk: Disk,
    asked: Rc<RefCell<Vec<serde_json::Value>>>,
    /// What each started transfer named to run as it moves and once it ends.
    handlers: Rc<RefCell<Vec<JobHandlers>>>,
    stopped: Rc<RefCell<Vec<String>>>,
}

impl Transfers {
    fn new(disk: Disk) -> Self {
        Self {
            disk,
            asked: Rc::default(),
            handlers: Rc::default(),
            stopped: Rc::default(),
        }
    }
}

/// A copy of the file or folder at `from` at `to`.
fn copy_all(from: &Path, to: &Path) {
    if from.is_dir() {
        std::fs::create_dir(to).expect("a folder");
        for item in std::fs::read_dir(from).expect("a folder reads") {
            let item = item.expect("an entry");
            copy_all(&item.path(), &to.join(item.file_name()));
        }
    } else {
        std::fs::copy(from, to).expect("a copy");
    }
}

impl EngineHost for Transfers {
    /// What a file's header states, as the device reads it: a movie plays for a minute and five
    /// seconds, a document has twelve pages, anything else states nothing.
    fn call(&self, app: &str, op: &str, input: &str) -> Result<String, String> {
        if (app, op) == ("so.tilo.file-explorer", "cloud-browse") {
            let ask: serde_json::Value =
                serde_json::from_str(input).map_err(|error| error.to_string())?;
            let folder = ask["folder"].as_str().unwrap_or_default();
            let entries = match folder {
                "" => serde_json::json!([
                    {"key": "trip", "name": "Trip", "folder": true, "size": 0, "exported_as": ""},
                    {"key": "notes", "name": "notes.txt", "folder": false, "size": 5,
                     "exported_as": ""}
                ]),
                "trip" => serde_json::json!([
                    {"key": "ticket", "name": "ticket.pdf", "folder": false, "size": 8,
                     "exported_as": ""}
                ]),
                _ => serde_json::json!([]),
            };
            return Ok(serde_json::json!({ "entries": entries }).to_string());
        }
        if (app, op) == ("so.tilo.file-explorer", "empty-trash") {
            let names: Vec<String> = self.disk.trash.borrow().keys().cloned().collect();
            let mut trash = self.disk.trash.borrow_mut();
            for name in &names {
                trash.remove(name);
            }
            return Ok(serde_json::json!({ "emptied": names.len() }).to_string());
        }
        if (app, op) != ("so.tilo.file-explorer", "facts") {
            return Err(format!("{app}'s {op} is not the file explorer's facts"));
        }
        let extension = Path::new(input)
            .extension()
            .map(|extension| extension.to_string_lossy().into_owned())
            .unwrap_or_default();
        Ok(if extension.eq_ignore_ascii_case("mp4") {
            r#"{"width":0,"height":0,"duration":65000,"pages":0,"codec":"h264","container":"mp4"}"#
        } else if extension.eq_ignore_ascii_case("pdf") {
            r#"{"width":0,"height":0,"duration":0,"pages":12,"codec":"pdf","container":"pdf"}"#
        } else {
            r#"{"width":0,"height":0,"duration":0,"pages":0,"codec":"","container":""}"#
        }
        .to_owned())
    }

    fn start(
        &self,
        app: &str,
        op: &str,
        input: &str,
        handlers: &JobHandlers,
    ) -> Result<String, String> {
        if (app, op) == ("so.tilo.file-explorer", "cloud-import") {
            let ask: serde_json::Value =
                serde_json::from_str(input).map_err(|error| error.to_string())?;
            let to = self.disk.resolve(ask["to"].as_str().expect("a folder"));
            let held = |id: &str| match id {
                "notes" => Some(("notes.txt", 5)),
                "ticket" => Some(("ticket.pdf", 8)),
                _ => None,
            };
            for id in ask["items"].as_array().expect("items") {
                let Some((name, size)) = held(id.as_str().expect("an id")) else {
                    continue;
                };
                let mut to = to.join(name);
                if to.exists() {
                    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
                    let mut number = 2u32;
                    while to.exists() {
                        to = self
                            .disk
                            .resolve(ask["to"].as_str().expect("a folder"))
                            .join(format!("{stem} ({number}).{extension}"));
                        number = number.saturating_add(1);
                    }
                }
                std::fs::write(&to, vec![b'x'; size]).expect("the imported file");
            }
            self.handlers.borrow_mut().push(handlers.clone());
            return Ok(format!(
                "devices/ab/jobs/transfer-{}",
                self.handlers.borrow().len()
            ));
        }
        if (app, op) != ("so.tilo.file-explorer", "transfer") {
            return Err(format!("{app}'s {op} is not the file explorer's transfer"));
        }
        let ask: serde_json::Value = serde_json::from_str(input).expect("the ask is JSON");
        let folder = self.disk.resolve(ask["folder"].as_str().expect("a folder"));
        for path in ask["paths"].as_array().expect("paths") {
            let from = self.disk.resolve(path.as_str().expect("a path"));
            let name = from
                .file_name()
                .expect("a name")
                .to_string_lossy()
                .into_owned();
            let (stem, extension) = name.rsplit_once('.').map_or_else(
                || (name.clone(), String::new()),
                |(stem, extension)| (stem.to_owned(), format!(".{extension}")),
            );
            let mut to = folder.join(&name);
            if to.exists() {
                match ask["clash"].as_str().unwrap_or("") {
                    // The answers the person gives when the folder holds the name already.
                    "skip" => continue,
                    "replace" => {
                        if to.is_dir() {
                            std::fs::remove_dir_all(&to).expect("the replaced folder");
                        } else {
                            std::fs::remove_file(&to).expect("the replaced file");
                        }
                    }
                    _ => {
                        let mut number = 2u32;
                        while to.exists() {
                            to = folder.join(format!("{stem} ({number}){extension}"));
                            number = number.saturating_add(1);
                        }
                    }
                }
            }
            if ask["moving"] == true {
                std::fs::rename(&from, &to).expect("a move");
            } else {
                copy_all(&from, &to);
            }
        }
        self.asked.borrow_mut().push(ask);
        self.handlers.borrow_mut().push(handlers.clone());
        Ok(format!(
            "devices/ab/jobs/transfer-{}",
            self.asked.borrow().len()
        ))
    }

    fn job(&self, _path: &str) -> Result<Option<serde_json::Value>, String> {
        Ok(None)
    }

    fn cancel(&self, job: &str) -> bool {
        self.stopped.borrow_mut().push(job.to_owned());
        true
    }
}

/// The content store a dropped file's bytes are kept in.
#[derive(Clone, Default)]
struct Store {
    content: Rc<RefCell<BTreeMap<String, Vec<u8>>>>,
}

impl Store {
    fn keeping(&self, name: &str, media: &str, bytes: &[u8]) -> FileValue {
        self.keep(name, media, bytes).expect("the bytes are kept")
    }
}

impl BlobHost for Store {
    fn read(&self, hash: &str) -> Option<Vec<u8>> {
        self.content.borrow().get(hash).cloned()
    }

    fn choose(&self, _request: &FileRequest) -> Result<Vec<FileValue>, String> {
        Ok(Vec::new())
    }

    fn save(&self, _request: &SaveRequest, _content: &[u8]) -> Result<Saved, String> {
        Err("this test writes no files out".to_owned())
    }

    fn keep(&self, name: &str, media: &str, bytes: &[u8]) -> Result<FileValue, String> {
        let mut digest = 0xcbf2_9ce4_8422_2325_u64;
        for byte in bytes {
            digest = (digest ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
        let hash = format!("k{digest:x}");
        self.content
            .borrow_mut()
            .insert(hash.clone(), bytes.to_vec());
        Ok(FileValue::new(
            name,
            media,
            i64::try_from(bytes.len()).unwrap_or(i64::MAX),
            hash,
        ))
    }
}

/// Where a device publishes a reading of its own: the resource the session publishes it as, and
/// the type the view reads it by.
fn reading(kind: &str) -> ResourceRef {
    let (published, ty) = match kind {
        "accounts" => ("accounts", "tilo.accounts#Accounts"),
        "drives" => ("drives", "so.tilo.device#Drives"),
        "apps" => ("session:apps", "so.tilo.device#Apps"),
        "folders" => ("session:folders", "so.tilo.device#Folders"),
        "nearby_send" => ("session:nearby-send", "so.tilo.device#NearbySend"),
        "access" => ("workspace/access", "tilo.workspace#Access"),
        "workspace_folder" => ("files/folder~", "tilo.workspace#Folder"),
        _ => panic!("no such device root"),
    };
    ResourceRef::parse_id(published, ty).expect("a resource id")
}

struct Files {
    host: Host,
    root: ResourceRef,
    view: String,
    actions: Vec<(String, String)>,
    disk: Disk,
    store: Store,
    sent: Sent,
    transfers: Transfers,
    _home: tempfile::TempDir,
}

impl Files {
    fn new() -> Self {
        let home = tempfile::tempdir().expect("a home");
        let store = Store::default();
        let disk = Disk::new(home.path()).making_previews(store.clone());
        let host = Host::new(me(), || None).expect("a host");
        let metas =
            tilolang_tilo::platform::platform_packages().expect("the platform's packages read");
        // The host registers the actions catalogue itself, as the package whose calls it answers:
        // loading it as a device's package again would declare its types twice.
        for meta in metas
            .iter()
            .filter(|meta| meta.app != tilolang::ACTIONS_APP)
        {
            host.runtime()
                .load_foreign(meta.clone())
                .expect("the device is loaded");
        }
        let ids = IdsLock::parse(include_str!("../../../../apps/tl/files/app.ids"))
            .expect("the app's ids parse");
        let compiled = tilolang::compile_package(SOURCE, &ids, &metas)
            .unwrap_or_else(|diagnostics| panic!("{diagnostics:#?}"));
        let package = host.load_compiled(&compiled).expect("the app loads");
        let view = package
            .meta
            .views
            .iter()
            .find(|view| view.name == "files")
            .expect("the window view")
            .id
            .clone();
        let actions = package
            .meta
            .actions
            .iter()
            .map(|action| (action.name.clone(), action.id.clone()))
            .collect();
        let root = host.runtime().create_root("Files").expect("the app's root");
        let sent = Sent::default();
        // The app's own actions run here, as its window's do; what it asks of the session is
        // sent, since the session is a package this host only reads.
        host.runtime().set_foreign_invoker(sent.clone());
        host.runtime().set_blobs(store.clone());
        host.runtime().set_device_files(disk.clone());
        let transfers = Transfers::new(disk.clone());
        host.runtime().set_engine(transfers.clone());
        let app = Self {
            host,
            root,
            view,
            actions,
            disk,
            store,
            sent,
            transfers,
            _home: home,
        };
        app.set_readings();
        app
    }

    /// Files answers the calls it sends the session with `invoker`, as the device's dispatch
    /// would.
    fn answering(self, invoker: impl tilolang_runtime::delegate::Invoker + 'static) -> Self {
        self.host.runtime().set_foreign_invoker(invoker);
        self
    }

    /// What a device publishes of a mounted workspace, attached drives and the apps.
    fn set_readings(&self) {
        let folder = self.disk.home.join("Studio");
        self.host
            .runtime()
            .set_reading(
                &reading("folders"),
                &format!(
                    r#"{{"folders": [{{"workspace": "w1", "name": "Studio", "server": "",
                        "path": "{}", "waiting": false, "state": "in-sync", "stuck": "",
                        "refused": "", "files": 2}}]}}"#,
                    folder.display()
                ),
            )
            .expect("the folders reading is set");
        self.host
            .runtime()
            .set_reading(
                &reading("drives"),
                r#"{"serving": true, "read_error": null, "drives": [
                    {"id": "drive-1", "label": "Camera card", "size_bytes": 32000000000,
                     "placement": "external", "hot_added": true, "remembered": null,
                     "needs_consent": false, "preselect": "open",
                     "can_remember": "nothing",
                     "mounted": {"path": "~/Media", "mode": "open", "read_only": null}}
                ], "remembered": [], "pending": [], "problem": null}"#,
            )
            .expect("the drives reading is set");
        self.host
            .runtime()
            .set_reading(
                &reading("apps"),
                r#"{"installed": [
                    {"key": "so.tilo.notes", "name": "Notes", "icon": "file-text",
                     "category": "work", "pending": ""},
                    {"key": "so.tilo.words", "name": "Writer", "icon": "pencil",
                     "category": "work", "pending": ""}
                ]}"#,
            )
            .expect("the apps reading is set");
        // The sidebar offers the devices a file can be handed to, so the device publishes which
        // ones are near: this one hands nothing to anyone.
        self.host
            .runtime()
            .set_reading(
                &reading("nearby_send"),
                r#"{"devices": [], "destinations": [], "transfers": []}"#,
            )
            .expect("the nearby-send reading is set");
    }

    /// The device's record of the transfer it started first moves to `state` with `detail`:
    /// what the start named for it runs, as the device runs it.
    fn transfer_moves(&self, state: &str, detail: serde_json::Value) {
        self.transfer_n_moves(0, state, detail);
    }

    /// The device's record of its `n`th transfer (counting from 0) moves to `state` with
    /// `detail`, as the device runs the handlers its start named.
    fn transfer_n_moves(&self, n: usize, state: &str, detail: serde_json::Value) {
        let id = format!("devices/ab/jobs/transfer-{}", n.saturating_add(1));
        let record = serde_json::json!({
            "id": id, "op": "transfer", "state": state, "detail": detail,
        });
        let handlers = self.transfers.handlers.borrow()[n].clone();
        let handler = if state == "running" {
            handlers.progress
        } else {
            handlers.done
        }
        .expect("the transfer names what runs as it moves and ends");
        let runtime = self.host.runtime();
        runtime.set_job(&id, &record);
        let call = runtime
            .job_call(&handler, &record)
            .expect("the handler names an action");
        let outcome = runtime
            .invoke_action(&me(), call)
            .expect("the handler runs");
        assert!(matches!(outcome, InvokeOutcome::Done(_)), "{outcome:?}");
    }

    fn call(&self, name: &str, args: Vec<Value>) -> Value {
        let id = self
            .actions
            .iter()
            .find(|(asked, _)| asked == name)
            .map_or_else(|| panic!("no action {name}"), |(_, id)| id.clone());
        match crate::fixtures::invoker::invoke_confirmed(&self.host, &me(), (id.as_str(), args))
            .unwrap_or_else(|why| panic!("{name} runs: {why}"))
        {
            InvokeOutcome::Done(value) => value,
            other => panic!("{name} answers {other:?}"),
        }
    }

    /// Whether `name` refuses `args`: the person is told why and nothing runs.
    fn refuses(&self, name: &str, args: Vec<Value>) -> bool {
        let id = self
            .actions
            .iter()
            .find(|(asked, _)| asked == name)
            .map_or_else(|| panic!("no action {name}"), |(_, id)| id.clone());
        self.host
            .runtime()
            .invoke_action(&me(), (id.as_str(), args))
            .is_err()
    }

    fn window(&self) -> ViewInstance {
        let mut window = self
            .host
            .runtime()
            .open_view(&me(), &self.view, vec![Value::resource(&self.root)])
            .expect("the window opens");
        // These tests read the whole window, its cards and its rows alike, where a window on a
        // screen reads the rows it shows: every row and every view inside one stands in the tree.
        window
            .set_lazy_rows(false)
            .expect("the window's rows stand");
        window
    }

    /// The window as a screen reads it: its rows are built as they come into view, so a folder
    /// of ten thousand is one list with ten thousand rows and only the shown ones made.
    fn window_lazy(&self) -> ViewInstance {
        self.host
            .runtime()
            .open_view(&me(), &self.view, vec![Value::resource(&self.root)])
            .expect("the window opens")
    }

    /// The workspace connected Drive to import from rather than mount, so the account stands in
    /// the sidebar and its own folders are browsed.
    fn importing_drive(&self) {
        self.host
            .runtime()
            .set_reading(
                &reading("accounts"),
                r#"{"accounts": [{"id": "acct-1", "kind": "cloud", "name": "Drive",
                    "address": "ada@example.com", "username": "ada@example.com",
                    "provider": "gdrive", "status": "connected", "words": "", "devices": [],
                    "enabled": true, "incoming": "", "outgoing": "", "identities": [],
                    "calendars": [], "services": {"mail": false, "calendar": false, "files": true},
                    "files_mode": "import", "paused": false, "service": "", "scope": ""}],
                    "connected": [], "now_ms": 0}"#,
            )
            .expect("the accounts reading is set");
    }

    fn root_value(&self) -> Value {
        Value::resource(&self.root)
    }

    fn text(path: &str) -> Value {
        Value::Text(path.to_owned())
    }
}

/// Every word a view shows: its texts, row titles, the line under them, place labels and
/// values, in order.
fn words(node: &UiNode, into: &mut Vec<String>) {
    for key in ["value", "title", "secondary", "label"] {
        if let Some(Value::Text(text)) = node.props.get(key) {
            into.push(text.clone());
        }
    }
    for child in &node.children {
        words(child, into);
    }
}

/// Every kind of node a view holds, in order, this one first.
fn kinds_of(node: &UiNode, into: &mut Vec<String>) {
    into.push(node.kind.clone());
    for child in &node.children {
        kinds_of(child, into);
    }
}

/// The keys of every list a view holds, whose rows are built as the window reads them.
fn lists_of(view: &ViewInstance) -> Vec<String> {
    ["ui.VirtualList", "ui.TreeView", "ui.MediaGrid", "list"]
        .into_iter()
        .flat_map(|kind| view.tree().of_kind(kind).into_iter())
        .map(|list| list.key.clone())
        .collect()
}

fn shown(view: &mut ViewInstance) -> Vec<String> {
    let mut out = Vec::new();
    words(view.tree(), &mut out);
    // A list's rows are made as a window reads them: each row's own view draws its texts, and
    // the frame asks for every row it has.
    for list in lists_of(view) {
        for index in 0..view.list_len(&list).unwrap_or(0) {
            if let Ok(Some(row)) = view.row(&list, index) {
                let mut row_words = Vec::new();
                words(row, &mut row_words);
                out.extend(row_words);
            }
        }
    }
    out
}

fn has(view: &mut ViewInstance, wanted: &str) -> bool {
    shown(view).iter().any(|text| text == wanted)
}

/// Every node of `kind` a view shows, the rows of its lists among them: a list builds a row's
/// own view as the window reads it, so what a row stands for is not in the tree itself. A row a
/// window already read stands in both, and is named once.
fn nodes_of(view: &mut ViewInstance, kind: &str) -> Vec<UiNode> {
    let mut found: Vec<UiNode> = view.tree().of_kind(kind).into_iter().cloned().collect();
    for list in lists_of(view) {
        for index in 0..view.list_len(&list).unwrap_or(0) {
            if let Ok(Some(row)) = view.row(&list, index) {
                found.extend(row.of_kind(kind).into_iter().cloned());
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    found.retain(|node| seen.insert(node.key.clone()));
    found
}

fn write(home: &Path, path: &str, body: &str) {
    let file = home.join(path);
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).expect("the folder");
    }
    std::fs::write(file, body).expect("the file");
}

/// Reads `count` rows of `list` from `from`, as a screen asks for the rows it shows, answering
/// how many were built.
fn read_rows(view: &mut ViewInstance, list: &str, from: usize, count: usize) -> usize {
    (from..from.saturating_add(count))
        .filter(|index| view.row(list, *index).ok().flatten().is_some())
        .count()
}

#[test]
fn a_folder_of_ten_thousand_entries_draws_and_scrolls_over_the_rows_on_screen() {
    let app = Files::new();
    let home = app.disk.home.clone();
    let many = home.join("Many");
    std::fs::create_dir_all(&many).expect("a folder");
    for i in 0..10_000 {
        std::fs::File::create(many.join(format!("file-{i:05}.txt"))).expect("a file");
    }
    app.call("arrive", vec![app.root_value()]);
    let reading = std::time::Instant::now();
    app.call("go", vec![app.root_value(), Files::text("~/Many")]);
    let read = reading.elapsed();

    // A screen opens the folder and reads the rows it shows: the window's tree is built (its
    // draw), then the rows on screen on top of it.
    let opening = std::time::Instant::now();
    let mut window = app.window_lazy();
    let draw = opening.elapsed();
    let list = lists_of(&window)
        .first()
        .cloned()
        .expect("the folder stands as a list");
    assert_eq!(
        window.list_len(&list),
        Some(10_000),
        "the folder is all there"
    );
    let screening = std::time::Instant::now();
    assert_eq!(read_rows(&mut window, &list, 0, 30), 30, "the first screen");
    let screen = screening.elapsed();
    assert!(
        window.tree().of_kind("ui.ListItem").len() < 100,
        "only the rows on screen stand: {}",
        window.tree().of_kind("ui.ListItem").len()
    );

    // Scrolling to the middle builds the rows there and nothing else.
    let scrolling = std::time::Instant::now();
    assert_eq!(read_rows(&mut window, &list, 5_000, 30), 30, "the middle");
    let scroll = scrolling.elapsed();

    // Choosing one row draws the window again: a draw reads the order the folder was arranged
    // in, never ordering the ten thousand again.
    app.call(
        "choose",
        vec![
            app.root_value(),
            Value::List(vec![Files::text("~/Many/file-05000.txt")]),
        ],
    );
    let redrawing = std::time::Instant::now();
    let mut window = app.window_lazy();
    let redraw = redrawing.elapsed();
    let list = lists_of(&window)
        .first()
        .cloned()
        .expect("the folder stands as a list");
    assert_eq!(read_rows(&mut window, &list, 0, 30), 30, "after a choice");

    let ms = |d: std::time::Duration| d.as_secs_f64() * 1e3;
    eprintln!(
        "10k folder: read {:.2} ms | draw {:.2} ms | first screen {:.2} ms | scroll {:.2} ms | \
         redraw after a choice {:.2} ms",
        ms(read),
        ms(draw),
        ms(screen),
        ms(scroll),
        ms(redraw)
    );
}

#[test]
fn the_windows_search_is_the_platforms_search_over_this_app() {
    let app = Files::new();
    app.call("arrive", vec![app.root_value()]);
    let mut window = app.window();
    let buttons = nodes_of(&mut window, "ui.SearchButton");
    assert_eq!(
        buttons.len(),
        1,
        "the window's one search affordance is the platform's search over Files: {}",
        {
            let mut kinds = Vec::new();
            kinds_of(window.tree(), &mut kinds);
            kinds.join(", ")
        }
    );
    // The window draws no field that narrows the folder itself: a device folder's search is the
    // system search's, which finds its files and opens one here by its path.
    assert!(
        nodes_of(&mut window, "ui.TextInput").is_empty(),
        "no field of the app's own stands until one is asked for"
    );
}

#[test]
fn the_window_shows_the_places_this_device_holds_and_the_folders_entries() {
    let app = Files::new();
    write(&app.disk.home, "Documents/plan.md", "# Plan");
    std::fs::create_dir_all(app.disk.home.join("Documents/Projects")).expect("a folder");

    app.call("arrive", vec![app.root_value()]);
    app.call("go", vec![app.root_value(), Files::text("~/Documents")]);
    let mut window = app.window();
    let words = shown(&mut window);
    for wanted in ["Documents", "plan.md", "Projects"] {
        assert!(
            words.iter().any(|text| text == wanted),
            "{wanted} shows: {words:?}"
        );
    }
    for wanted in [
        "Home",
        "Recent",
        "Applications",
        "Desktop",
        "Downloads",
        "Trash",
    ] {
        assert!(
            words.iter().any(|text| text == wanted),
            "the sidebar offers {wanted}: {words:?}"
        );
    }
}

#[test]
fn select_all_and_paste_copy_every_chosen_entry_and_a_taken_name_is_kept_both() {
    let app = Files::new();
    let home = app.disk.home.clone();
    write(&home, "Inbox/a.txt", "a");
    write(&home, "Inbox/b.txt", "b");
    std::fs::create_dir_all(home.join("Archive")).expect("a folder");
    write(&home, "Archive/a.txt", "older a");

    app.call("arrive", vec![app.root_value()]);
    app.call("go", vec![app.root_value(), Files::text("~/Inbox")]);
    app.call("select_all", vec![app.root_value()]);
    app.call(
        "carry_selection",
        vec![app.root_value(), Value::Bool(false)],
    );
    app.call("go", vec![app.root_value(), Files::text("~/Archive")]);
    app.call("paste", vec![app.root_value()]);
    // The folder holds a.txt already, so the window asks, and keeping both is the answer.
    app.call(
        "answer_clash",
        vec![app.root_value(), Files::text("keep-both")],
    );

    assert_eq!(
        std::fs::read_to_string(home.join("Archive/a.txt")).expect("the older file"),
        "older a",
        "the file already there stays"
    );
    assert!(home.join("Archive/b.txt").exists(), "b is copied");
    assert!(
        home.join("Archive/a (2).txt").exists(),
        "the taken name is kept both: {:?}",
        std::fs::read_dir(home.join("Archive"))
            .expect("the folder")
            .map(|item| item.expect("an entry").file_name())
            .collect::<Vec<_>>()
    );
    assert!(
        home.join("Inbox/a.txt").exists(),
        "a copy leaves its source"
    );
}

#[test]
fn revealing_hidden_files_updates_the_folder_in_both_views() {
    let app = Files::new();
    write(&app.disk.home, "Projects/.draft", "one");
    app.call("arrive", vec![app.root_value()]);
    app.call("go", vec![app.root_value(), Files::text("~/Projects")]);
    let mut window = app.window();
    let mut canvas = files_view(&app, "folder_contents");
    for view in [&mut window, &mut canvas] {
        assert!(has(view, "All items are hidden"));
        assert!(!has(view, ".draft"));
    }
    let state = canvas
        .tree()
        .of_kind("ui.EmptyState")
        .into_iter()
        .find(|n| n.props.get("action") == Some(&Value::text("Show hidden files")))
        .unwrap();
    let reveal = canvas.event_action_now(&state.key, "act").unwrap();
    canvas.invoke(&reveal).unwrap();
    for view in [&mut window, &mut canvas] {
        view.poll_patches().unwrap();
        assert!(has(view, ".draft"));
        assert!(!has(view, "All items are hidden"));
    }
}

#[test]
fn cancelling_a_move_at_the_destination_keeps_the_named_original() {
    let app = Files::new();
    write(&app.disk.home, "Downloads/report.pdf", "pdf");
    std::fs::create_dir_all(app.disk.home.join("Documents")).unwrap();
    app.call("arrive", vec![app.root_value()]);
    app.call(
        "carry",
        vec![
            app.root_value(),
            Value::List(vec![Files::text("~/Downloads/report.pdf")]),
            Value::Bool(true),
        ],
    );
    app.call("go", vec![app.root_value(), Files::text("~/Documents")]);
    let mut window = app.window();
    assert!(has(&mut window, "report.pdf"));
    assert!(has(&mut window, "Move here"));
    let button = window
        .tree()
        .of_kind("ui.Button")
        .into_iter()
        .find(|n| n.props.get("label") == Some(&Value::text("Cancel")))
        .unwrap();
    let cancel = window.event_action_now(&button.key, "press").unwrap();
    window.invoke(&cancel).unwrap();
    window.poll_patches().unwrap();
    assert!(!has(&mut window, "Move here"));
    assert_eq!(carried(&app)["paths"], serde_json::json!([]));
    assert!(app.disk.home.join("Downloads/report.pdf").exists());
    assert!(!app.disk.home.join("Documents/report.pdf").exists());
}

#[test]
fn an_entry_cut_from_one_folder_moves_to_another_and_keeps_its_name() {
    let app = Files::new();
    let home = app.disk.home.clone();
    write(&home, "Downloads/report.pdf", "pdf");
    std::fs::create_dir_all(home.join("Documents")).expect("a folder");

    app.call("arrive", vec![app.root_value()]);
    app.call("go", vec![app.root_value(), Files::text("~/Downloads")]);
    app.call(
        "choose",
        vec![
            app.root_value(),
            Value::List(vec![Files::text("~/Downloads/report.pdf")]),
        ],
    );
    app.call("carry_selection", vec![app.root_value(), Value::Bool(true)]);
    app.call("go", vec![app.root_value(), Files::text("~/Documents")]);
    app.call("paste", vec![app.root_value()]);

    assert!(home.join("Documents/report.pdf").exists(), "the file moved");
    assert!(
        !home.join("Downloads/report.pdf").exists(),
        "nothing is left behind"
    );
}

#[test]
fn chosen_entries_move_or_copy_into_a_folder_the_menu_names_and_nothing_is_replaced() {
    let app = Files::new();
    let home = app.disk.home.clone();
    write(&home, "Downloads/report.pdf", "report");
    write(&home, "Downloads/photo.jpg", "photo");
    write(&home, "Documents/report.pdf", "the older report");
    std::fs::create_dir_all(home.join("Archive")).expect("a folder");
    app.call("arrive", vec![app.root_value()]);
    app.call("go", vec![app.root_value(), Files::text("~/Downloads")]);
    app.call("select_all", vec![app.root_value()]);

    app.call(
        "copy_into",
        vec![app.root_value(), Files::text("~/Documents")],
    );
    // Documents holds report.pdf already: the window asks, and keeping both is the answer.
    app.call(
        "answer_clash",
        vec![app.root_value(), Files::text("keep-both")],
    );
    assert_eq!(
        std::fs::read_to_string(home.join("Documents/report.pdf")).expect("the older one"),
        "the older report",
        "a copy never replaces what the folder holds"
    );
    assert_eq!(
        std::fs::read_to_string(home.join("Documents/report (2).pdf")).expect("the copy"),
        "report"
    );
    assert!(
        home.join("Documents/photo.jpg").exists(),
        "every chosen entry is copied"
    );
    assert!(
        home.join("Downloads/report.pdf").exists(),
        "a copy leaves the original"
    );

    app.call("select_all", vec![app.root_value()]);
    app.call(
        "move_into",
        vec![app.root_value(), Files::text("~/Archive")],
    );
    assert!(home.join("Archive/report.pdf").exists() && home.join("Archive/photo.jpg").exists());
    assert!(
        !home.join("Downloads/report.pdf").exists() && !home.join("Downloads/photo.jpg").exists(),
        "a move leaves nothing behind"
    );
}

#[test]
fn a_name_with_a_slash_or_one_already_taken_is_refused_in_the_persons_words() {
    let app = Files::new();
    let home = app.disk.home.clone();
    write(&home, "Documents/notes.md", "notes");
    write(&home, "Documents/plan.md", "plan");
    app.call("arrive", vec![app.root_value()]);
    app.call("go", vec![app.root_value(), Files::text("~/Documents")]);

    app.call("new_folder", vec![app.root_value(), Files::text("a/b")]);
    assert!(
        !home.join("Documents/a").exists(),
        "no folder is made under a slash"
    );
    assert!(has(&mut app.window(), "A name cannot hold a slash"));

    app.call(
        "rename_entry",
        vec![
            app.root_value(),
            Files::text("~/Documents/notes.md"),
            Files::text("plan.md"),
        ],
    );
    assert_eq!(
        std::fs::read_to_string(home.join("Documents/plan.md")).expect("plan"),
        "plan",
        "a rename never replaces another entry"
    );
    assert!(home.join("Documents/notes.md").exists());
    assert!(has(&mut app.window(), "“plan.md” is already here"));

    assert!(app.refuses(
        "rename_entry",
        vec![
            app.root_value(),
            Files::text("~/Documents/notes.md"),
            Files::text("  ")
        ],
    ));
    assert!(app.refuses(
        "rename_entry",
        vec![
            app.root_value(),
            Files::text("~/Documents/notes.md"),
            Files::text("x/y.md")
        ],
    ));
    assert!(home.join("Documents/notes.md").exists());
}

#[test]
fn a_file_dropped_on_the_window_lands_in_the_folder_shown() {
    let app = Files::new();
    let home = app.disk.home.clone();
    std::fs::create_dir_all(home.join("Documents")).expect("a folder");
    app.call("arrive", vec![app.root_value()]);
    app.call("go", vec![app.root_value(), Files::text("~/Documents")]);

    let dropped = app.store.keeping("notes.md", "text/markdown", b"# Notes");
    app.call(
        "import_dropped",
        vec![app.root_value(), Value::List(vec![Value::file(dropped)])],
    );

    assert_eq!(
        std::fs::read_to_string(home.join("Documents/notes.md")).expect("the dropped file"),
        "# Notes"
    );
}

#[test]
fn a_mounted_workspace_a_drive_and_the_apps_are_places_the_sidebar_offers() {
    let app = Files::new();
    std::fs::create_dir_all(app.disk.home.join("Studio")).expect("the workspace's folder");
    std::fs::create_dir_all(app.disk.home.join("Media")).expect("the drive's folder");
    app.call("arrive", vec![app.root_value()]);
    let mut window = app.window();
    let words = shown(&mut window);
    // The workspace's mount and the drive the device opened stand in the sidebar as places.
    for wanted in ["Studio", "Camera card"] {
        assert!(
            words.iter().any(|text| text == wanted),
            "{wanted} stands in the window: {words:?}"
        );
    }

    // The workspace's mount and the open drive are places: choosing one shows what it holds.
    app.call("go", vec![app.root_value(), Files::text("~/Media")]);
    assert!(has(&mut app.window(), "Media"));

    // The Applications place lists the workspace's apps, and pressing one opens it. An app no
    // source offered yet stands with the reason it waits.
    let reason = "No app source offers it yet, and this computer has no copy of it.";
    app.host
        .runtime()
        .set_reading(
            &reading("apps"),
            &serde_json::json!({
                "installed": [
                    {"key": "so.tilo.notes", "name": "Notes", "icon": "file-text",
                     "category": "work", "pending": reason},
                    {"key": "so.tilo.words", "name": "Writer", "icon": "pencil",
                     "category": "work", "pending": ""}
                ]
            })
            .to_string(),
        )
        .expect("the apps reading is set");
    app.call("go", vec![app.root_value(), Files::text("applications")]);
    let mut window = app.window();
    assert!(has(&mut window, "Notes"), "the apps stand in the place");
    assert!(has(&mut window, reason), "the waiting app says why");
    let row = window
        .tree()
        .of_kind("ui.ListItem")
        .into_iter()
        .find_map(|item| {
            item.of_kind("ui.ListRow")
                .into_iter()
                .find(|row| row.props.get("title") == Some(&Value::text("Notes")))
        })
        .expect("the Notes row");
    let fired = window
        .event_action(&row.key, "activate")
        .expect("the row opens its app");
    // Opening an app leaves the system, so the person is asked first, and their yes runs it.
    let ran = crate::fixtures::invoker::invoke_confirmed(
        &app.host,
        &me(),
        (fired.action.as_str(), fired.args.clone()),
    )
    .expect("opening the app runs");
    assert!(matches!(ran, InvokeOutcome::Done(_)), "{ran:?}");
    let opened = app.sent.calls();
    assert!(
        opened.iter().any(|(name, args)| name == "open-app"
            && args
                .iter()
                .any(|(_, value)| value == &Value::text("so.tilo.notes"))),
        "the session opens Notes: {opened:?}"
    );
}

#[test]
fn showing_a_file_opens_the_folder_that_holds_it_with_the_file_chosen() {
    let app = Files::new();
    let home = app.disk.home.clone();
    write(&home, "Documents/Projects/plan.md", "# Plan");
    app.call("arrive", vec![app.root_value()]);
    app.call(
        "show",
        vec![
            app.root_value(),
            Files::text("~/Documents/Projects/plan.md"),
        ],
    );

    let mut window = app.window();
    let words = shown(&mut window);
    assert!(
        words.iter().any(|text| text == "plan.md"),
        "the file stands in its folder: {words:?}"
    );
    assert!(
        words.iter().any(|text| text == "~/Documents/Projects"),
        "the inspector says where it stands: {words:?}"
    );
    assert!(
        words.iter().any(|text| text == "Plan"),
        "the inspector renders the Markdown heading: {words:?}"
    );
}

/// The workspace in front, as its governance names it: the same reading a window in a session
/// gets, which names the workspace's own history.
fn workspace_access() -> serde_json::Value {
    serde_json::json!({
        "known": true,
        "workspaces": [],
        "outside": [], "shares": [],
        "governance": {
            "workspace": "w1", "name": "Home", "you": "ada", "owner": "ada",
            "can_govern": true, "can_administer": true, "can_rename": true, "can_invite": true,
            "can_grant": true, "can_transfer": true,
            "roles": [], "custom_roles": [], "people": [], "holders": [],
            "subjects": [], "permissions": [], "expiries": [],
            "sole_member": true, "leavable": false, "deletable": false,
        },
    })
}

/// The workspace's folder `path` as the workspace publishes it, holding `entries`.
fn set_workspace_folder(app: &Files, path: &str, entries: &str) {
    let reading = ResourceRef::parse_id(
        &format!("files/folder~{path}"),
        "tilo.workspace#Folder".to_owned(),
    )
    .expect("the folder's reading");
    app.host
        .runtime()
        .set_reading(
            &reading,
            &format!(
                r#"{{"folder": "{path}", "from": 0, "next": null, "total": 1, "error": "",
                    "entries": [{entries}]}}"#
            ),
        )
        .expect("the workspace's folder is set");
}

/// A device path inside the folder this computer mounts the workspace at is that folder in the
/// workspace's tree: pasted by a person or an agent, it opens there instead of being refused as
/// a file nobody chose.
#[test]
fn a_device_path_in_the_workspaces_mount_opens_that_folder() {
    let app = Files::new();
    let mount = app.disk.home.join("Studio");
    app.host
        .runtime()
        .set_reading(&reading("access"), &workspace_access().to_string())
        .expect("the access reading is set");
    set_workspace_folder(
        &app,
        "Plans",
        r#"{"id": "record:trip", "name": "trip.md", "path": "Plans/trip.md", "kind": "file",
            "size": 3, "changed": "2026-01-01T00:00:00Z"}"#,
    );
    app.call("arrive", vec![app.root_value()]);
    let inside = mount.join("Plans/trip.md");
    app.call(
        "show",
        vec![app.root_value(), Files::text(&inside.display().to_string())],
    );

    let mut window = app.window();
    let words = shown(&mut window);
    assert!(
        words.iter().any(|text| text == "Plans"),
        "the mounted folder opens in the workspace's tree: {words:?}"
    );
    assert!(
        words.iter().any(|text| text == "trip.md"),
        "the file inside it stands in its folder: {words:?}"
    );
    assert!(
        words.iter().any(|text| text == "Markdown"),
        "the inspector shows the file itself, not the folder: {words:?}"
    );
    assert!(
        words
            .iter()
            .any(|text| text == "No app or person was given this file."),
        "the file's own access stands beside it: {words:?}"
    );
    assert!(
        !words.iter().any(|text| text.contains("Couldn’t look at")),
        "nothing was refused: {words:?}"
    );
}

/// A device path under the mount's layout is the workspace's tree even while the folders
/// reading names no folder for it (the tree kept for its records alone): the walk's step pastes
/// `<mount>/.workspaces/<id>/<rest>`, and it opens `<rest>` in the tree, never a device folder
/// nobody chose.
#[test]
fn a_device_path_in_the_mounts_layout_opens_the_tree() {
    let app = Files::new();
    let mount = "/var/workspace";
    app.host
        .runtime()
        .set_reading(
            &reading("folders"),
            r#"{"folders": [{"workspace": "w1", "name": "Studio", "server": "",
                "path": "", "waiting": false, "state": "in-sync", "stuck": "",
                "refused": "", "files": 2}]}"#,
        )
        .expect("the folders reading is set");
    set_workspace_folder(
        &app,
        "Plans",
        r#"{"id": "record:trip", "name": "trip.md", "path": "Plans/trip.md", "kind": "file",
            "size": 3, "changed": "2026-01-01T00:00:00Z"}"#,
    );
    app.call("arrive", vec![app.root_value()]);
    let inside = format!("{mount}/.workspaces/w1/Plans/trip.md");
    app.call("show", vec![app.root_value(), Files::text(&inside)]);

    let mut window = app.window();
    let words = shown(&mut window);
    assert!(
        words.iter().any(|text| text == "Plans"),
        "the mounted folder opens in the workspace's tree: {words:?}"
    );
    assert!(
        words.iter().any(|text| text == "trip.md"),
        "the file inside it stands in its folder: {words:?}"
    );
    assert!(
        !words.iter().any(|text| text.contains("Couldn’t look at")),
        "nothing was refused: {words:?}"
    );
}

/// A grant names its node by the workspace's own path, as the window does: it reaches the file
/// shown beside it, with who gave it and the control that takes it back.
#[test]
fn a_grant_named_by_its_workspace_path_reaches_the_file_the_window_shows() {
    let app = Files::new();
    let mount = "/var/workspace";
    app.host
        .runtime()
        .set_reading(
            &reading("folders"),
            r#"{"folders": [{"workspace": "w1", "name": "Studio", "server": "",
                "path": "", "waiting": false, "state": "in-sync", "stuck": "",
                "refused": "", "files": 2}]}"#,
        )
        .expect("the folders reading is set");
    set_workspace_folder(
        &app,
        "Plans",
        r#"{"id": "record:trip", "name": "trip.md", "path": "Plans/trip.md", "kind": "file",
            "size": 3, "changed": "2026-01-01T00:00:00Z"}"#,
    );
    app.host
        .runtime()
        .set_reading(
            &reading("access"),
            &serde_json::json!({
                "known": true,
                "workspaces": [{
                    "id": "w1", "name": "Home",
                    "grants": [{
                        "id": "grant-1", "section": "apps", "holder": "Notes",
                        "allows": "Read", "expiry": "", "granted_by": "ada",
                        "app": "so.tilo.notes",
                        "path": "Plans/trip.md",
                        "workspace": "w1", "holder_kind": "app",
                        "granted_by_name": "Ada", "granted_by_kind": "you",
                        "granted_by_you": true, "device": false, "can_revoke": true
                    }]
                }],
                "outside": [], "shares": [],
                "governance": {
                    "workspace": "w1", "name": "Home", "you": "ada", "owner": "ada",
                    "can_govern": true, "can_administer": true, "can_rename": true,
                    "can_invite": true, "can_grant": true, "can_transfer": true,
                    "roles": [], "custom_roles": [], "people": [], "holders": [],
                    "subjects": [], "permissions": [], "expiries": [],
                    "sole_member": true, "leavable": false, "deletable": false
                }
            })
            .to_string(),
        )
        .expect("the access reading is set");
    app.call("arrive", vec![app.root_value()]);
    app.call(
        "show",
        vec![
            app.root_value(),
            Files::text(&format!("{mount}/.workspaces/w1/Plans/trip.md")),
        ],
    );

    let mut window = app.window();
    let words = shown(&mut window);
    assert!(
        words.iter().any(|text| text == "Notes"),
        "the app that holds the grant stands beside the file: {words:?}"
    );
    assert!(
        words.iter().any(|text| text == "You gave this"),
        "the person reads that they gave it: {words:?}"
    );
    assert!(
        words.iter().any(|text| text == "Take back"),
        "the grant can be taken back here: {words:?}"
    );
    assert!(
        !words
            .iter()
            .any(|text| text == "No app or person was given this file."),
        "the file is not read as unshared: {words:?}"
    );
}

/// A path under another workspace's mount is still not this workspace's tree; the notice names
/// that workspace as a person knows it, never by the id its folder carries on this device.
#[test]
fn a_refused_path_under_a_mounted_workspace_names_the_workspace() {
    let app = Files::new();
    let elsewhere = app.disk.home.join("Elsewhere");
    app.host
        .runtime()
        .set_reading(
            &reading("folders"),
            &format!(
                r#"{{"folders": [
                    {{"workspace": "w1", "name": "Studio", "server": "",
                      "path": "{}", "waiting": false, "state": "in-sync", "stuck": "",
                      "refused": "", "files": 0}},
                    {{"workspace": "w2", "name": "Elsewhere", "server": "",
                      "path": "{}", "waiting": false, "state": "in-sync", "stuck": "",
                      "refused": "", "files": 0}}]}}"#,
                app.disk.home.join("Studio").display(),
                elsewhere.display()
            ),
        )
        .expect("the folders reading is set");
    app.call("arrive", vec![app.root_value()]);
    let pasted = elsewhere.join("Plans");
    app.call(
        "show",
        vec![app.root_value(), Files::text(&pasted.display().to_string())],
    );

    let mut window = app.window();
    let words = shown(&mut window);
    assert!(
        words.iter().any(|text| text.contains("Elsewhere/Plans")),
        "the notice names the workspace and the place in it: {words:?}"
    );
    assert!(
        !words.iter().any(|text| text.contains("w2")),
        "the workspace's id is never put in front of a person: {words:?}"
    );
}

#[test]
fn the_folder_above_a_place_in_the_home_folder_is_in_the_home_folder() {
    let app = Files::new();
    let home = app.disk.home.clone();
    std::fs::create_dir_all(home.join("Documents/Projects")).expect("a folder");
    app.call("arrive", vec![app.root_value()]);
    app.call(
        "go",
        vec![app.root_value(), Files::text("~/Documents/Projects")],
    );

    app.call("up", vec![app.root_value()]);
    let words = shown(&mut app.window());
    assert!(
        words.iter().any(|text| text == "Projects"),
        "up from a folder in the home folder lands on its parent: {words:?}"
    );
}

#[test]
fn a_picture_shows_the_preview_the_device_made_and_the_entries_draw_larger_or_smaller() {
    let app = Files::new();
    let home = app.disk.home.clone();
    write(&home, "Pictures/beach.png", "the bytes of a picture");
    app.call("arrive", vec![app.root_value()]);
    app.call("go", vec![app.root_value(), Files::text("~/Pictures")]);
    app.call("choose_view", vec![app.root_value(), Value::Int(1)]);

    // Before the device made one, the card shows the kind's glyph.
    assert!(
        nodes_of(&mut app.window(), "ui.Image").is_empty(),
        "no preview stands before the device made one"
    );

    app.call("preview_step", vec![app.root_value()]);
    let mut window = app.window();
    let words = shown(&mut window);
    assert!(
        words.iter().any(|word| word == "beach.png"),
        "the picture stands in the window: {words:?}"
    );
    let cards = nodes_of(&mut window, "ui.Card");
    assert_eq!(
        cards.len(),
        1,
        "the picture stands as the grid's one card: {}",
        {
            let mut kinds = Vec::new();
            kinds_of(window.tree(), &mut kinds);
            kinds.join(", ")
        }
    );
    assert!(
        window.event_action(&cards[0].key, "activate").is_some(),
        "a press on the card opens the picture"
    );
    let pictures = nodes_of(&mut window, "ui.Image");
    assert_eq!(
        pictures.len(),
        1,
        "the picture's card shows its preview: {}",
        {
            let mut kinds = Vec::new();
            kinds_of(window.tree(), &mut kinds);
            kinds.join(", ")
        }
    );
    assert!(
        matches!(
            pictures[0].props.get("src"),
            Some(Value::Text(url)) if url.starts_with("tilo-blob://")
        ),
        "the preview is the file the device kept: {:?}",
        pictures[0].props.get("src")
    );

    // The same preview leads the picture's row in the list, so a folder of photographs reads as
    // photographs whichever way it is drawn.
    app.call("choose_view", vec![app.root_value(), Value::Int(0)]);
    let mut window = app.window();
    let row = nodes_of(&mut window, "ui.ListRow")
        .into_iter()
        .find(|row| row.props.get("title") == Some(&Value::text("beach.png")))
        .expect("the picture's row");
    assert!(
        matches!(
            row.props.get("picture"),
            Some(Value::Picture(url)) if url.starts_with("tilo-blob://")
        ),
        "the row leads with the preview the device made: {:?}",
        row.props.get("picture")
    );

    // Smaller draws a row as one quiet line, and its glyph leads again.
    app.call("zoom_out", vec![app.root_value()]);
    let mut window = app.window();
    let row = nodes_of(&mut window, "ui.ListRow")
        .into_iter()
        .find(|row| row.props.get("title") == Some(&Value::text("beach.png")))
        .expect("the picture's row");
    assert_eq!(row.props.get("dense"), Some(&Value::Bool(true)));
    let nothing = match row.props.get("picture") {
        Some(Value::Picture(url)) => url.is_empty(),
        _ => true,
    };
    assert!(
        nothing,
        "a quiet line keeps its glyph: {:?}",
        row.props.get("picture")
    );

    app.call("zoom_in", vec![app.root_value()]);
    let mut window = app.window();
    let row = nodes_of(&mut window, "ui.ListRow")
        .into_iter()
        .next()
        .expect("the picture's row");
    assert_eq!(row.props.get("dense"), Some(&Value::Bool(false)));
}

#[test]
fn an_entry_is_picked_up_as_the_file_it_is_so_another_app_takes_it() {
    let app = Files::new();
    let home = app.disk.home.clone();
    write(&home, "Pictures/beach.png", "the bytes of a picture");
    app.call("arrive", vec![app.root_value()]);
    app.call("go", vec![app.root_value(), Files::text("~/Pictures")]);

    let mut window = app.window();
    let source = nodes_of(&mut window, "ui.DragSource")
        .into_iter()
        .next()
        .expect("the entry's row is a drag source");
    assert_eq!(
        source.props.get("files"),
        Some(&Value::List(vec![Files::text("~/Pictures/beach.png")])),
        "dragging it carries the entry's own path: {:?}",
        source.props.get("files")
    );
}

/// Lets the entries at `dragged` go on a folder's row, as the window hands that row a drag of
/// this window's own files: the folder's row is the drop target, and what it reports is the
/// dragged files' paths and where they landed.
fn drop_on_folder(app: &Files, folder: &str, dragged: &[&str]) {
    let mut window = app.window();
    let target = nodes_of(&mut window, "ui.DropTarget")
        .into_iter()
        .find(|node| {
            let mut said = Vec::new();
            words(node, &mut said);
            said.iter().any(|word| word == folder)
        })
        .unwrap_or_else(|| panic!("{folder}'s row takes a drop"))
        .key;
    let carried = Value::List(vec![
        Value::List(dragged.iter().map(|path| Files::text(path)).collect()),
        Value::List(vec![Value::Int(12), Value::Int(8)]),
    ]);
    window
        .fire_with(&target, "drop_files", Some(&carried))
        .unwrap_or_else(|why| panic!("the drop on {folder} runs: {why:?}"));
}

#[test]
fn a_drag_that_rests_on_a_folders_row_opens_it() {
    let app = Files::new();
    let home = app.disk.home.clone();
    write(&home, "Downloads/report.pdf", "report");
    write(&home, "Downloads/Archive/old.txt", "old");
    app.call("arrive", vec![app.root_value()]);
    app.call("go", vec![app.root_value(), Files::text("~/Downloads")]);

    let mut window = app.window();
    let target = nodes_of(&mut window, "ui.DropTarget")
        .into_iter()
        .find(|node| {
            let mut said = Vec::new();
            words(node, &mut said);
            said.iter().any(|word| word == "Archive")
        })
        .expect("the folder's row takes a drop")
        .key;
    window
        .fire_with(&target, "hover", None)
        .unwrap_or_else(|why| panic!("the row rested on runs its spring: {why:?}"));

    // The folder opened under the hand: what is inside it is what the window shows now.
    let mut window = app.window();
    let shown: Vec<String> = nodes_of(&mut window, "ui.ListItem")
        .into_iter()
        .filter_map(|node| match node.props.get("value") {
            Some(Value::Text(path)) => Some(path.clone()),
            _ => None,
        })
        .collect();
    assert!(
        shown
            .iter()
            .any(|path| path == "~/Downloads/Archive/old.txt"),
        "the folder's own entries are what the window lists now: {shown:?}"
    );
}

#[test]
fn entries_dragged_onto_a_folders_row_move_into_it() {
    let app = Files::new();
    let home = app.disk.home.clone();
    write(&home, "Downloads/report.pdf", "report");
    write(&home, "Downloads/photo.jpg", "photo");
    write(&home, "Downloads/notes.md", "notes");
    std::fs::create_dir_all(home.join("Downloads/Archive")).expect("a folder");
    app.call("arrive", vec![app.root_value()]);
    app.call("go", vec![app.root_value(), Files::text("~/Downloads")]);

    // Only folders take a drop: a file's row is no target.
    let mut window = app.window();
    assert_eq!(
        nodes_of(&mut window, "ui.DropTarget").len(),
        1,
        "the one folder's row is the one target"
    );

    drop_on_folder(&app, "Archive", &["~/Downloads/report.pdf"]);
    assert!(
        home.join("Downloads/Archive/report.pdf").exists(),
        "it moved in"
    );
    assert!(
        !home.join("Downloads/report.pdf").exists(),
        "and left the folder"
    );

    // A chosen entry's row carries every chosen file, and they all move where it is let go.
    app.call(
        "choose",
        vec![
            app.root_value(),
            Value::List(vec![
                Files::text("~/Downloads/photo.jpg"),
                Files::text("~/Downloads/notes.md"),
            ]),
        ],
    );
    let mut window = app.window();
    assert!(
        nodes_of(&mut window, "ui.DragSource").iter().any(|source| {
            source.props.get("files")
                == Some(&Value::List(vec![
                    Files::text("~/Downloads/photo.jpg"),
                    Files::text("~/Downloads/notes.md"),
                ]))
        }),
        "a chosen row carries every chosen file"
    );
    drop_on_folder(
        &app,
        "Archive",
        &["~/Downloads/photo.jpg", "~/Downloads/notes.md"],
    );
    assert!(home.join("Downloads/Archive/photo.jpg").exists());
    assert!(home.join("Downloads/Archive/notes.md").exists());

    // The device reports the move done: the window's choice follows the entries it moved, so a
    // press of Move to Trash names where they are, not the folder they left.
    app.transfer_n_moves(
        1,
        "done",
        serde_json::json!({
            "done": 2, "total": 2, "current": "", "visible": false,
            "placed": [
                {"from": "~/Downloads/photo.jpg", "to": "~/Downloads/Archive/photo.jpg"},
                {"from": "~/Downloads/notes.md", "to": "~/Downloads/Archive/notes.md"},
            ],
        }),
    );
    assert_eq!(
        chosen_in(&mut app.window()),
        [
            "~/Downloads/Archive/photo.jpg",
            "~/Downloads/Archive/notes.md"
        ],
        "the choice follows the entries the device moved",
    );

    // A folder let go on its own row moves nowhere.
    drop_on_folder(&app, "Archive", &["~/Downloads/Archive"]);
    assert!(
        home.join("Downloads/Archive/report.pdf").exists(),
        "it stays as it was"
    );
}

#[test]
fn a_move_says_how_far_it_got_and_stops_when_asked() {
    let app = Files::new();
    let home = app.disk.home.clone();
    write(&home, "Downloads/report.pdf", "report");
    std::fs::create_dir_all(home.join("Archive")).expect("a folder");
    app.call("arrive", vec![app.root_value()]);
    app.call("go", vec![app.root_value(), Files::text("~/Downloads")]);
    app.call(
        "choose",
        vec![
            app.root_value(),
            Value::List(vec![Files::text("~/Downloads/report.pdf")]),
        ],
    );
    app.call(
        "move_into",
        vec![app.root_value(), Files::text("~/Archive")],
    );

    // The device is asked to do the work. Until it says the move has run long enough to be
    // worth a row, nothing of it shows.
    let asked = app.transfers.asked.borrow().clone();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["moving"], true);
    assert_eq!(asked[0]["folder"], "~/Archive");
    let mut window = app.window();
    assert!(
        nodes_of(&mut window, "ui.ProgressBar").is_empty(),
        "a move that has just started flashes no row: {:?}",
        shown(&mut window)
    );

    // While it runs, it says how far it has got, and a press stops it. The device says it has
    // run long enough for the window to show a row, so one stands.
    app.transfer_moves(
        "running",
        serde_json::json!({"done": 1_048_576, "total": 4_194_304, "current": "report.pdf",
            "visible": true}),
    );
    let mut window = app.window();
    assert!(
        has(&mut window, "Moving “report.pdf” to “Archive”"),
        "the row says what it does: {:?}",
        shown(&mut window)
    );
    assert!(
        !nodes_of(&mut window, "ui.ProgressBar").is_empty(),
        "a bar shows how far it got"
    );
    // The row says how much of how much, as the standard library joins two sizes: a transfer
    // this host formats in the source words, each size rounded down, `1 MB of 4.1 MB`.
    assert!(
        has(&mut window, "1 MB of 4.1 MB"),
        "it says how much of how much: {:?}",
        shown(&mut window)
    );
    let stop = nodes_of(&mut window, "ui.Button")
        .into_iter()
        .find(|button| button.props.get("label") == Some(&Value::Text("Stop".into())))
        .expect("a Stop button")
        .key;
    window
        .fire_answering(&app.host, &me(), &stop, "press")
        .expect("the stop runs");
    assert_eq!(
        *app.transfers.stopped.borrow(),
        vec!["devices/ab/jobs/transfer-1".to_owned()]
    );

    // Once it ended, it leaves the window, and the folder it changed is read again.
    app.transfer_moves(
        "done",
        serde_json::json!({"done": 4_194_304, "total": 4_194_304, "current": "report.pdf"}),
    );
    let mut window = app.window();
    assert!(nodes_of(&mut window, "ui.ProgressBar").is_empty());
    assert!(!has(&mut window, "report.pdf"), "the folder shows it gone");
}

#[test]
fn a_quick_copy_never_flashes_a_transfer_row_but_a_failed_one_says_why() {
    let app = Files::new();
    let home = app.disk.home.clone();
    write(&home, "Inbox/quick.txt", "quick");
    write(&home, "Inbox/second.txt", "second");
    std::fs::create_dir_all(home.join("Archive")).expect("a folder");
    app.call("arrive", vec![app.root_value()]);
    app.call("go", vec![app.root_value(), Files::text("~/Inbox")]);
    app.call(
        "choose",
        vec![
            app.root_value(),
            Value::List(vec![Files::text("~/Inbox/quick.txt")]),
        ],
    );
    app.call(
        "copy_into",
        vec![app.root_value(), Files::text("~/Archive")],
    );

    // The device says the copy has not run long enough to be worth a row: none stands.
    app.transfer_moves(
        "running",
        serde_json::json!({"done": 3, "total": 5, "current": "quick.txt", "visible": false}),
    );
    let mut window = app.window();
    assert!(
        nodes_of(&mut window, "ui.ProgressBar").is_empty(),
        "a copy that has just started flashes no row"
    );
    assert!(
        !has(&mut window, "Copying “quick.txt” to “Archive”"),
        "nothing of the transfer shows yet: {:?}",
        shown(&mut window)
    );

    // It ends before it ever said otherwise: it leaves quietly.
    app.transfer_moves(
        "done",
        serde_json::json!({"done": 5, "total": 5, "current": "quick.txt", "visible": false}),
    );
    assert!(nodes_of(&mut app.window(), "ui.ProgressBar").is_empty());

    // One that fails before it had run long enough still says why, so a failure is never silent.
    app.call(
        "choose",
        vec![
            app.root_value(),
            Value::List(vec![Files::text("~/Inbox/second.txt")]),
        ],
    );
    app.call(
        "copy_into",
        vec![app.root_value(), Files::text("~/Archive")],
    );
    app.transfer_n_moves(
        1,
        "running",
        serde_json::json!({"done": 0, "total": 6, "current": "second.txt", "visible": false}),
    );
    assert!(
        nodes_of(&mut app.window(), "ui.ProgressBar").is_empty(),
        "the second copy has run no longer than the first"
    );
    app.transfer_n_moves(
        1,
        "failed",
        serde_json::json!({"done": 0, "total": 6, "current": "second.txt", "visible": false,
            "why": "the disk is full"}),
    );
    let mut window = app.window();
    assert!(
        has(&mut window, "the disk is full"),
        "a quick failure says why: {:?}",
        shown(&mut window)
    );
}

#[test]
fn inspector_and_canvas_cycle_together_without_changing_the_choice() {
    let app = Files::new();
    let home = &app.disk.home;
    write(home, "Field/a.txt", "Low tide");
    write(home, "Field/b.txt", "Unselected");
    write(home, "Field/c.txt", "High tide");
    write(home, "Field/d.txt", "Slack water");
    app.call("arrive", vec![app.root_value()]);
    app.call("go", vec![app.root_value(), Files::text("~/Field")]);
    let paths = ["~/Field/a.txt", "~/Field/c.txt", "~/Field/d.txt"];
    app.call(
        "choose",
        vec![
            app.root_value(),
            Value::List(paths.into_iter().map(Files::text).collect()),
        ],
    );
    let mut canvas = files_view(&app, "selection_preview");
    let mut list = files_view(&app, "folder_contents");
    let mut window = app.window();
    assert!(has(&mut window, "Slack water"));
    assert!(has(&mut canvas, "Slack water"));
    let control = |view: &mut ViewInstance, label: &str| {
        nodes_of(view, "ui.Button")
            .into_iter()
            .find(|node| node.props.get("label") == Some(&Files::text(label)))
            .expect("the preview has navigation controls")
            .key
    };
    for (label, body, name) in [
        ("Next item", "Low tide", "a.txt"),
        ("Next item", "High tide", "c.txt"),
        ("Previous item", "Low tide", "a.txt"),
        ("Previous item", "Slack water", "d.txt"),
    ] {
        let source = if label == "Next item" {
            &mut window
        } else {
            &mut canvas
        };
        let key = control(source, label);
        source
            .fire_answering(&app.host, &me(), &key, "press")
            .unwrap();
        canvas.poll_patches().unwrap();
        list.poll_patches().unwrap();
        window.poll_patches().unwrap();
        assert!(has(&mut window, body), "{:?}", shown(&mut window));
        assert_eq!(chosen_in(&mut window), paths);
        assert!(has(&mut canvas, body), "{:?}", shown(&mut canvas));
        assert_eq!(chosen_in(&mut list), paths);
        let active: Vec<_> = nodes_of(&mut list, "ui.ListRow")
            .into_iter()
            .filter(|row| row.props.get("emphasized") == Some(&Value::Bool(true)))
            .map(|row| row.props["title"].clone())
            .collect();
        assert_eq!(active, [Files::text(name)]);
        assert!(
            nodes_of(&mut list, "ui.VirtualList")
                .iter()
                .any(|node| node.props.get("reveal")
                    == Some(&Files::text(&format!("~/Field/{name}"))))
        );
    }
    let next = control(&mut canvas, "Next item");
    let held = canvas.event_action_now(&next, "press").unwrap();
    app.call("clear_selection", vec![app.root_value()]);
    canvas.invoke(&held).unwrap();
    canvas.poll_patches().unwrap();
    assert!(has(&mut canvas, "Select an item"));
    assert!(!has(&mut canvas, "Next item"));
    window.poll_patches().unwrap();
    assert!(!has(&mut window, "Slack water"));
    app.call(
        "choose",
        vec![app.root_value(), Value::List(vec![Files::text(paths[1])])],
    );
    app.call("select_all", vec![app.root_value()]);
    window.poll_patches().unwrap();
    assert_eq!(chosen_in(&mut window).len(), 4);
    assert!(has(&mut window, "High tide"));
}

#[test]
fn text_previews_follow_the_selection_in_both_open_views() {
    let app = Files::new();
    let home = &app.disk.home;
    write(home, "Field/survey.toml", "[station]\nactive = true");
    write(home, "Field/notes.md", "# North inlet\r\n\r\nAt low tide.");
    app.call("arrive", vec![app.root_value()]);
    app.call("go", vec![app.root_value(), Files::text("~/Field")]);
    app.call(
        "show",
        vec![app.root_value(), Files::text("~/Field/survey.toml")],
    );
    let mut canvas = files_view(&app, "selection_preview");
    let mut window = app.window();
    for view in [&mut window, &mut canvas] {
        let editors = nodes_of(view, "ui.CodeEditor");
        assert_eq!(editors.len(), 1);
        assert!(matches!(
            editors[0].props.get("read_only"),
            Some(Value::Bool(true))
        ));
    }
    app.call(
        "show",
        vec![app.root_value(), Files::text("~/Field/notes.md")],
    );
    for view in [&mut window, &mut canvas] {
        view.poll_patches().expect("the preview updates");
        assert!(nodes_of(view, "ui.CodeEditor").is_empty());
        assert!(has(view, "North inlet"));
        assert!(has(view, "At low tide."));
    }
}

#[test]
fn a_large_table_previews_complete_records_and_leaves_with_the_selection() {
    let app = Files::new();
    let home = &app.disk.home;
    write(
        home,
        "Field/inlet.csv",
        &format!(
            "Time,Place\r\n12:00,\"Pier, east\"\r\n13:00,{}",
            "x".repeat(1_100_000)
        ),
    );
    write(home, "Field/tide.txt", "High tide");
    app.call("arrive", vec![app.root_value()]);
    app.call("go", vec![app.root_value(), Files::text("~/Field")]);
    app.call(
        "show",
        vec![app.root_value(), Files::text("~/Field/inlet.csv")],
    );
    // Keep the separate canvas preview mounted while the Files selection changes.
    let mut canvas = app
        .host
        .runtime()
        .open_view(&me(), "2iqjwbud", vec![app.root_value()])
        .expect("the selection preview opens");
    let previews = nodes_of(&mut canvas, "ui.Sheet");
    assert_eq!(previews.len(), 1);
    assert!(matches!(
        previews[0].props.get("preview"),
        Some(Value::Bool(true))
    ));
    let grids = nodes_of(&mut app.window(), "ui.Sheet");
    let grid = grids.first().expect("the inspector shows a grid");
    assert!(matches!(grid.props.get("preview"), Some(Value::Bool(true))));
    assert!(matches!(
        grid.props.get("editable"),
        Some(Value::Bool(false))
    ));
    assert!(matches!(grid.props.get("rows"), Some(Value::Int(2))));
    assert!(
        matches!(grid.props.get("cells"), Some(Value::List(cells)) if cells.iter().any(|cell|
        matches!(cell, Value::Enum(c) if c.fields.values().any(|v| matches!(v, Value::Text(t) if t == "Pier, east")))))
    );
    app.call(
        "show",
        vec![app.root_value(), Files::text("~/Field/tide.txt")],
    );
    canvas.poll_patches().expect("the linked preview updates");
    assert!(nodes_of(&mut canvas, "ui.Sheet").is_empty());
    assert!(has(&mut canvas, "High tide"));
    assert!(nodes_of(&mut app.window(), "ui.Sheet").is_empty());
    assert!(has(&mut app.window(), "High tide"));
}

#[test]
fn the_inspector_says_how_long_a_recording_plays_and_how_many_pages_a_document_has() {
    let app = Files::new();
    let home = app.disk.home.clone();
    write(&home, "Videos/holiday.mp4", "movie");
    write(&home, "Videos/plan.pdf", "document");
    write(&home, "Videos/notes.txt", "notes");
    app.call("arrive", vec![app.root_value()]);
    app.call("go", vec![app.root_value(), Files::text("~/Videos")]);

    let properties = |path: &str| {
        app.call("show", vec![app.root_value(), Files::text(path)]);
        shown(&mut app.window())
    };
    let words = properties("~/Videos/holiday.mp4");
    for wanted in ["Duration", "1:05", "Codec", "h264", "Container", "mp4"] {
        assert!(
            words.iter().any(|word| word == wanted),
            "{wanted}: {words:?}"
        );
    }
    let words = properties("~/Videos/plan.pdf");
    assert!(words.iter().any(|word| word == "Pages"), "{words:?}");
    assert!(words.iter().any(|word| word == "12"), "{words:?}");
    assert!(!words.iter().any(|word| word == "Duration"), "{words:?}");
    let words = properties("~/Videos/notes.txt");
    for gone in ["Duration", "Pages", "Codec"] {
        assert!(!words.iter().any(|word| word == gone), "{gone}: {words:?}");
    }
}

#[test]
fn a_cloud_folder_whose_sign_in_lapsed_signs_in_again_from_files() {
    let app = Files::new();
    let home = app.disk.home.clone();
    std::fs::create_dir_all(home.join("Remote/Drive")).expect("the account's folder");
    app.host
        .runtime()
        .set_reading(
            &reading("folders"),
            r#"{"folders": [], "cloud": [{"account": "acct-1", "name": "Drive",
                "path": "~/Remote/Drive", "health": "sign-in", "paused": false}]}"#,
        )
        .expect("the folders reading is set");
    app.call("arrive", vec![app.root_value()]);
    app.call("go", vec![app.root_value(), Files::text("~/Remote/Drive")]);
    let mut window = app.window();
    let words = shown(&mut window);
    assert!(
        words
            .iter()
            .any(|word| word.contains("Drive") && word.contains("Sign in again")),
        "the account says it needs signing in again: {words:?}"
    );
    let button = nodes_of(&mut window, "ui.Button")
        .into_iter()
        .find(|button| button.props.get("label") == Some(&Value::text("Sign in again")))
        .expect("a sign-in button stands over the folder")
        .key;
    window
        .fire_answering(&app.host, &me(), &button, "press")
        .expect("the press runs");
    let calls = app.sent.calls();
    assert!(
        calls.iter().any(|(name, args)| name == "reconnect"
            && args
                .iter()
                .any(|(key, value)| key == "account" && value == &Value::text("acct-1"))),
        "the account is signed in again: {calls:?}"
    );
}

#[test]
fn a_cloud_account_brought_over_by_choice_is_browsed_and_a_file_imported() {
    let app = Files::new();
    let home = app.disk.home.clone();
    std::fs::create_dir_all(home.join("Downloads")).expect("a folder");
    app.importing_drive();
    app.call("arrive", vec![app.root_value()]);

    // The account the workspace connected to import from stands in the sidebar, and pressing it
    // browses what it holds instead of mounting it.
    assert!(
        has(&mut app.window(), "Drive"),
        "{:?}",
        shown(&mut app.window())
    );
    app.call(
        "open_cloud",
        vec![
            app.root_value(),
            Files::text("acct-1"),
            Files::text("Drive"),
        ],
    );
    let mut window = app.window();
    let words = shown(&mut window);
    for wanted in ["Import from “Drive”", "Trip", "notes.txt"] {
        assert!(
            words.iter().any(|word| word == wanted),
            "{wanted} shows: {words:?}"
        );
    }

    // Choosing a file and importing it puts it in the folder the person stands in.
    app.call("go", vec![app.root_value(), Files::text("~/Downloads")]);
    app.call("choose_cloud", vec![app.root_value(), Files::text("notes")]);
    app.call("import_cloud", vec![app.root_value()]);
    let asked = app.transfers.asked.borrow().clone();
    assert!(asked.is_empty(), "a cloud import is no device transfer");
    app.transfer_moves(
        "running",
        serde_json::json!({"done": 0, "total": 5, "current": "notes.txt", "visible": true}),
    );
    assert!(has(
        &mut app.window(),
        "Importing “notes.txt” to “Downloads”"
    ));
    app.transfer_moves(
        "done",
        serde_json::json!({"done": 5, "total": 5, "current": "notes.txt", "visible": true,
            "placed": [{"from": "cloud:acct-1:notes", "to": "~/Downloads/notes.txt"}]}),
    );
    assert_eq!(
        std::fs::read(home.join("Downloads/notes.txt")).expect("the imported file"),
        vec![b'x'; 5]
    );
}

#[test]
fn a_cloud_folder_opens_and_everything_in_it_is_imported() {
    let app = Files::new();
    let home = app.disk.home.clone();
    std::fs::create_dir_all(home.join("Downloads")).expect("a folder");
    app.importing_drive();
    app.call("arrive", vec![app.root_value()]);
    app.call(
        "open_cloud",
        vec![
            app.root_value(),
            Files::text("acct-1"),
            Files::text("Drive"),
        ],
    );

    // A folder opens, and everything in it is brought over when it is chosen.
    let mut window = app.window();
    let trip = nodes_of(&mut window, "ui.ListRow")
        .into_iter()
        .find(|row| row.props.get("title") == Some(&Value::text("Trip")))
        .expect("the folder's row");
    let fired = window
        .event_action(&trip.key, "activate")
        .expect("the folder opens");
    let ran = crate::fixtures::invoker::invoke_confirmed(
        &app.host,
        &me(),
        (fired.action.as_str(), fired.args.clone()),
    )
    .expect("entering the folder runs");
    assert!(matches!(ran, InvokeOutcome::Done(_)), "{ran:?}");
    let mut window = app.window();
    assert!(has(&mut window, "ticket.pdf"), "{:?}", shown(&mut window));
    app.call(
        "choose_cloud",
        vec![app.root_value(), Files::text("ticket")],
    );
    app.call("go", vec![app.root_value(), Files::text("~/Downloads")]);
    app.call("import_cloud", vec![app.root_value()]);
    app.transfer_moves(
        "done",
        serde_json::json!({"done": 8, "total": 8, "current": "ticket.pdf", "visible": true,
            "placed": [{"from": "cloud:acct-1:ticket", "to": "~/Downloads/ticket.pdf"}]}),
    );
    assert_eq!(
        std::fs::read(home.join("Downloads/ticket.pdf"))
            .expect("the imported document")
            .len(),
        8
    );

    // It is put away again.
    app.call("close_cloud", vec![app.root_value()]);
    let mut window = app.window();
    assert!(
        !has(&mut window, "Import from “Drive”"),
        "{:?}",
        shown(&mut window)
    );
}

/// The history is the workspace in front's, as its governance names it, even when the access
/// reading lists another workspace first: it lists only the workspaces holding grants.
#[test]
fn a_files_version_history_asks_the_system_history_for_that_file() {
    let app = Files::new();
    let access = serde_json::json!({
        "known": true,
        "workspaces": [{"id": "w-other", "name": "Elsewhere", "grants": []}],
        "outside": [], "shares": [],
        "governance": {
            "workspace": "w1", "name": "Home", "you": "ada", "owner": "ada",
            "can_govern": true, "can_administer": true, "can_rename": true, "can_invite": true,
            "can_grant": true, "can_transfer": true,
            "roles": [], "custom_roles": [], "people": [], "holders": [],
            "subjects": [], "permissions": [], "expiries": [],
            "sole_member": true, "leavable": false, "deletable": false,
        },
    });
    app.host
        .runtime()
        .set_reading(&reading("access"), &access.to_string())
        .expect("the access reading is set");
    app.host
        .runtime()
        .set_reading(
            &reading("workspace_folder"),
            r#"{"folder": "", "from": 0, "next": null, "total": 1, "error": "", "entries": [
                {"id": "record:notes", "name": "notes.md", "path": "notes.md", "kind": "file",
                 "size": 3, "changed": "2026-01-01T00:00:00Z"}]}"#,
        )
        .expect("the workspace's folder is set");
    app.call("arrive", vec![app.root_value()]);
    app.call(
        "choose",
        vec![app.root_value(), Value::List(vec![Files::text("notes.md")])],
    );
    app.call(
        "show_history",
        vec![app.root_value(), Files::text("notes.md")],
    );
    let calls = app.sent.calls();
    assert!(
        calls.iter().any(|(name, args)| name == "activity"
            && args
                .iter()
                .any(|(key, value)| key == "path" && format!("{value:?}").contains("notes.md"))
            && args
                .iter()
                .any(|(key, value)| key == "workspace" && format!("{value:?}").contains("\"w1\""))),
        "the system's history opens on that file, in the workspace in front: {calls:?}"
    );
}

/// A cloud account's folder whose first listing has not landed reads as loading, never as an
/// empty folder; once the account was listed, an empty folder is empty.
#[test]
fn a_cloud_folder_not_listed_yet_reads_as_loading_never_as_empty() {
    let app = Files::new();
    let home = app.disk.home.clone();
    std::fs::create_dir_all(home.join("Remote/Drive")).expect("the account's folder");
    let health = |health: &str| {
        app.host
            .runtime()
            .set_reading(
                &reading("folders"),
                &format!(
                    r#"{{"folders": [], "cloud_ready": true, "cloud": [{{"account": "acct-1",
                        "name": "Drive", "path": "~/Remote/Drive", "health": "{health}",
                        "paused": false}}]}}"#
                ),
            )
            .expect("the folders reading is set");
    };
    health("syncing");
    app.call("arrive", vec![app.root_value()]);
    app.call("go", vec![app.root_value(), Files::text("~/Remote/Drive")]);
    let words = shown(&mut app.window());
    assert!(
        words.iter().any(|word| word == "Reading “Drive”…"),
        "the folder reads while its account is listed: {words:?}"
    );
    assert!(
        !words.iter().any(|word| word == "This folder is empty"),
        "and is never called empty: {words:?}"
    );

    health("in-sync");
    let words = shown(&mut app.window());
    assert!(
        words.iter().any(|word| word == "This folder is empty"),
        "listed, an empty account's folder is empty: {words:?}"
    );
}

#[test]
fn a_cloud_folder_whose_sign_in_was_refused_says_so_in_the_sidebar() {
    let app = Files::new();
    app.host
        .runtime()
        .set_reading(
            &reading("folders"),
            r#"{"folders": [{"workspace": "drive-1", "name": "Drive", "server": "drive.example",
                "path": "/var/workspace/drive", "waiting": false, "state": "stalled",
                "stuck": "", "refused": "the sign-in expired", "files": 3}]}"#,
        )
        .expect("the folders reading is set");
    app.call("arrive", vec![app.root_value()]);
    let words = shown(&mut app.window());
    assert!(
        words
            .iter()
            .any(|word| word.contains("Drive") && word.contains("Sign in again")),
        "a cloud folder whose sign-in was refused says so: {words:?}"
    );
}

#[test]
fn the_sidebar_starts_with_the_persons_places() {
    let app = Files::new();
    app.call("arrive", vec![app.root_value()]);
    let mut window = app.window();
    let words = shown(&mut window);
    for wanted in [
        "Home",
        "Documents",
        "Downloads",
        "Pictures",
        "Music",
        "Videos",
        "Root",
        "Trash",
    ] {
        assert!(
            words.iter().any(|text| text == wanted),
            "the sidebar offers {wanted}: {words:?}"
        );
    }
}

#[test]
fn emptying_the_trash_removes_what_it_holds_for_good() {
    let app = Files::new();
    let home = app.disk.home.clone();
    write(&home, "Inbox/old.txt", "old");
    app.call("arrive", vec![app.root_value()]);
    app.call("go", vec![app.root_value(), Files::text("~/Inbox")]);
    app.call(
        "trash_entries",
        vec![
            app.root_value(),
            Value::List(vec![Value::Text("~/Inbox/old.txt".into())]),
        ],
    );
    assert_eq!(app.disk.trash.borrow().len(), 1, "the file is in the trash");

    app.call("empty_trash", vec![app.root_value()]);
    assert!(
        app.disk.trash.borrow().is_empty(),
        "nothing stays in the trash once it is emptied"
    );
    assert!(
        !home.join("Inbox/old.txt").exists(),
        "what the trash held is gone for good"
    );
}

#[test]
fn undo_brings_back_what_a_move_to_trash_put_away() {
    let app = Files::new();
    let home = app.disk.home.clone();
    write(&home, "Inbox/keep.txt", "keep me");
    app.call("arrive", vec![app.root_value()]);
    app.call("go", vec![app.root_value(), Files::text("~/Inbox")]);
    app.call(
        "trash_entries",
        vec![
            app.root_value(),
            Value::List(vec![Value::Text("~/Inbox/keep.txt".into())]),
        ],
    );
    assert!(!home.join("Inbox/keep.txt").exists());

    app.call("undo_last", vec![app.root_value()]);
    assert_eq!(
        std::fs::read_to_string(home.join("Inbox/keep.txt")).expect("the file is back"),
        "keep me",
        "the undo brings back what the trash put away"
    );
}

#[test]
fn undo_takes_a_pastes_copies_away_again() {
    let app = Files::new();
    let home = app.disk.home.clone();
    write(&home, "Inbox/copy.txt", "a copy");
    std::fs::create_dir_all(home.join("Archive")).expect("a folder");
    app.call("arrive", vec![app.root_value()]);
    app.call("go", vec![app.root_value(), Files::text("~/Inbox")]);
    app.call("select_all", vec![app.root_value()]);
    app.call(
        "carry_selection",
        vec![app.root_value(), Value::Bool(false)],
    );
    app.call("go", vec![app.root_value(), Files::text("~/Archive")]);
    app.call("paste", vec![app.root_value()]);
    assert!(
        home.join("Archive/copy.txt").exists(),
        "the paste copied it"
    );

    // The device says where the paste put it, which is what an undo takes away.
    app.transfer_moves(
        "done",
        serde_json::json!({
            "done": 6,
            "total": 6,
            "current": "copy.txt",
            "placed": [{"from": "~/Inbox/copy.txt", "to": "~/Archive/copy.txt"}],
        }),
    );
    app.call("undo_last", vec![app.root_value()]);
    assert!(
        !home.join("Archive/copy.txt").exists(),
        "the undo takes the copy away again"
    );
    assert!(
        home.join("Inbox/copy.txt").exists(),
        "the original stays where it was"
    );
}

#[test]
fn a_name_the_folder_holds_is_asked_about_and_answered() {
    let app = Files::new();
    let home = app.disk.home.clone();
    write(&home, "Inbox/a.txt", "new a");
    std::fs::create_dir_all(home.join("Archive")).expect("a folder");
    write(&home, "Archive/a.txt", "older a");
    app.call("arrive", vec![app.root_value()]);
    app.call("go", vec![app.root_value(), Files::text("~/Inbox")]);
    app.call("select_all", vec![app.root_value()]);

    // Copying into a folder that holds the name asks first: it puts nothing in place yet.
    app.call(
        "copy_into",
        vec![app.root_value(), Files::text("~/Archive")],
    );
    let mut window = app.window();
    let words = shown(&mut window);
    for wanted in ["already exists", "Skip", "Keep both", "Replace"] {
        assert!(
            words.iter().any(|word| word.contains(wanted)),
            "the window asks about {wanted}: {words:?}"
        );
    }
    assert_eq!(
        std::fs::read_to_string(home.join("Archive/a.txt")).expect("the older file"),
        "older a"
    );

    // Skip keeps what the folder holds alone.
    app.call("answer_clash", vec![app.root_value(), Files::text("skip")]);
    assert_eq!(
        std::fs::read_to_string(home.join("Archive/a.txt")).expect("the older file"),
        "older a"
    );
    assert!(
        !home.join("Archive/a (2).txt").exists(),
        "a skipped entry lands nowhere"
    );

    // Keep both lands the copy beside it.
    app.call(
        "copy_into",
        vec![app.root_value(), Files::text("~/Archive")],
    );
    app.call(
        "answer_clash",
        vec![app.root_value(), Files::text("keep-both")],
    );
    assert_eq!(
        std::fs::read_to_string(home.join("Archive/a (2).txt")).expect("the copy"),
        "new a"
    );
}

#[test]
fn a_recent_file_that_is_gone_says_so_and_can_be_removed() {
    let app = Files::new();
    let home = app.disk.home.clone();
    write(&home, "Documents/plan.md", "# Plan");
    app.call("arrive", vec![app.root_value()]);
    app.call("go", vec![app.root_value(), Files::text("~/Documents")]);
    app.call(
        "open_entry",
        vec![app.root_value(), Files::text("~/Documents/plan.md")],
    );
    app.call("go", vec![app.root_value(), Files::text("recent")]);
    let mut window = app.window();
    assert!(has(&mut window, "plan.md"), "{:?}", shown(&mut window));

    // The file goes away behind the window: Recent says so rather than opening nothing.
    std::fs::remove_file(home.join("Documents/plan.md")).expect("the file is gone");
    app.call("check_recent", vec![app.root_value()]);
    let mut window = app.window();
    assert!(
        has(
            &mut window,
            "Gone: it was moved, renamed or deleted since you opened it."
        ),
        "the row says why it opens nothing: {:?}",
        shown(&mut window)
    );

    app.call(
        "forget_recent",
        vec![app.root_value(), Files::text("~/Documents/plan.md")],
    );
    let mut window = app.window();
    assert!(!has(&mut window, "plan.md"), "the row is gone");
}

/// The address a saved shortcut's run is called at.
const SHORTCUT_RUN: &str = "so.tilo.shortcuts/shortcuts.shortcut:archive#run";

/// A record of `ty`, its fields by their ids.
fn record(ty: &str, fields: Vec<(&str, Value)>) -> Value {
    Value::Rec(tilolang_runtime::value::RecordInit {
        ty: ty.to_owned(),
        fields: fields
            .into_iter()
            .map(|(id, value)| (id.to_owned(), value))
            .collect(),
    })
}

/// What answers Files' calls of the session's action registry: the catalogue offers a shortcut
/// that runs on a file, which acts on the file it is given, and is refused on a file the person
/// may not write.
struct ShortcutAnswers {
    sent: Sent,
    home: PathBuf,
}

impl Invoker for ShortcutAnswers {
    fn invoke(&self, invocation: &Invocation) -> Invoked {
        let Invocation::Action {
            app, name, args, ..
        } = invocation
        else {
            return Invoked::Refused("this test answers actions alone".to_owned());
        };
        self.sent.0.borrow_mut().push(invocation.clone());
        if app != tilolang::ACTIONS_APP {
            return Invoked::Done(Value::Unit);
        }
        if name.as_str() == "catalogue" {
            let file = record(
                "actions-param",
                vec![
                    ("actions-param-name", Value::text("file")),
                    ("actions-param-ty", Value::text("text")),
                    ("actions-param-required", Value::Bool(true)),
                    ("actions-param-takes", Value::text("file")),
                ],
            );
            let offer = record(
                "actions-action",
                vec![
                    ("actions-address", Value::text(SHORTCUT_RUN)),
                    ("actions-label", Value::text("Run Archive")),
                    ("actions-params", Value::List(vec![file])),
                ],
            );
            return Invoked::Done(record(
                "actions-catalogue",
                vec![
                    ("actions-catalogue-offers", Value::List(vec![offer])),
                    ("actions-catalogue-failure", Value::text("")),
                ],
            ));
        }
        let arguments = args
            .iter()
            .find(|(named, _)| named.as_str() == "arguments")
            .map(|(_, value)| value);
        let Some(Value::Json(arguments)) = arguments else {
            return Invoked::Failed("a call gives its arguments as a document".to_owned());
        };
        let path = arguments
            .get("file")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        if path == "~/Notes/locked.txt" {
            return Invoked::Refused("you may not write that file".to_owned());
        }
        let at = self.home.join(path.trim_start_matches("~/"));
        let mut held = std::fs::read_to_string(&at).unwrap_or_default();
        held.push_str("run\n");
        std::fs::write(&at, held).expect("the shortcut acts on the file");
        Invoked::Done(record(
            "tilo.invocations#Invocation",
            vec![(
                "Invocation.status",
                Value::Enum(tilolang_runtime::EnumValue {
                    ty: "tilo.invocations#Status".to_owned(),
                    variant: "Status.ended".to_owned(),
                    fields: std::collections::BTreeMap::new(),
                }),
            )],
        ))
    }
}

#[test]
fn a_file_is_offered_the_saved_shortcuts_that_run_on_it_and_one_runs_on_it() {
    let app = Files::new();
    let home = app.disk.home.clone();
    write(&home, "Notes/today.txt", "note\n");
    write(&home, "Notes/locked.txt", "kept\n");
    let answers = ShortcutAnswers {
        sent: Sent::new(),
        home: home.clone(),
    };
    let sent = answers.sent.clone();
    let app = app.answering(answers);

    // The catalogue's offer shows on the file's row, and running it acts on that file.
    app.call(
        "find_runners",
        vec![app.root_value(), Files::text("~/Notes/today.txt")],
    );
    let mut window = app.window();
    assert!(
        has(&mut window, "Run “today.txt” with"),
        "{:?}",
        shown(&mut window)
    );
    assert!(has(&mut window, "Run Archive"), "{:?}", shown(&mut window));
    app.call(
        "run_shortcut",
        vec![
            app.root_value(),
            Value::text("Run Archive"),
            Value::text(SHORTCUT_RUN),
            Value::text("file"),
        ],
    );
    assert_eq!(
        sent.called(),
        ("tilo.actions".to_owned(), "call".to_owned())
    );
    assert_eq!(sent.argument("address"), Value::text(SHORTCUT_RUN));
    let Value::Json(arguments) = sent.argument("arguments") else {
        panic!("a call's arguments are a document");
    };
    assert_eq!(
        *arguments,
        serde_json::json!({ "file": "~/Notes/today.txt" })
    );
    assert_eq!(
        std::fs::read_to_string(home.join("Notes/today.txt")).expect("the file"),
        "note\nrun\n",
        "the shortcut ran on the file the person chose"
    );
    let mut window = app.window();
    assert!(
        has(&mut window, "Ran “Run Archive” on “today.txt”"),
        "{:?}",
        shown(&mut window)
    );

    // A file the person may not write is refused, and the window says why rather than claiming
    // the shortcut ran.
    app.call(
        "find_runners",
        vec![app.root_value(), Files::text("~/Notes/locked.txt")],
    );
    app.call(
        "run_shortcut",
        vec![
            app.root_value(),
            Value::text("Run Archive"),
            Value::text(SHORTCUT_RUN),
            Value::text("file"),
        ],
    );
    let mut window = app.window();
    assert!(
        has(
            &mut window,
            "“Run Archive” didn’t run: you may not write that file"
        ),
        "{:?}",
        shown(&mut window)
    );
    assert_eq!(
        std::fs::read_to_string(home.join("Notes/locked.txt")).expect("the file"),
        "kept\n",
        "a refused run changes nothing"
    );
}

/// The workspace's folder as its tree service answers for it: the paths it holds, and the verbs
/// that move an entry into a folder or put it in the trash, answered the way the service answers
/// by path — a path it no longer holds is refused in its words.
struct TreeAnswers {
    /// The paths the workspace's own folder holds.
    held: Rc<RefCell<Vec<String>>>,
    /// Every call made to it, by its address and arguments.
    calls: Rc<RefCell<Vec<(String, serde_json::Value)>>>,
}

impl TreeAnswers {
    fn entries(arguments: &serde_json::Value) -> Vec<String> {
        arguments
            .get("entries")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(serde_json::Value::as_str)
            .map(str::to_owned)
            .collect()
    }
}

impl Invoker for TreeAnswers {
    fn invoke(&self, _invocation: &Invocation) -> Invoked {
        Invoked::Done(Value::Unit)
    }

    fn call(&self, address: &str, arguments: &serde_json::Value) -> Invoked {
        match self.tree_call(address, arguments) {
            Ok(answer) => Invoked::Done(Value::Json(Box::new(answer))),
            Err(refusal) => Invoked::Refused(refusal),
        }
    }
}

impl TreeAnswers {
    /// What the workspace's tree answers the call `address` with `arguments`: its answer, or
    /// the words it refused with.
    fn tree_call(
        &self,
        address: &str,
        arguments: &serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        self.calls
            .borrow_mut()
            .push((address.to_owned(), arguments.clone()));
        let Some(verb) = address.strip_prefix("files#") else {
            return Ok(serde_json::Value::Null);
        };
        let entries = Self::entries(arguments);
        let mut held = self.held.borrow_mut();
        let mut touched = Vec::new();
        match verb {
            "move" => {
                let to = arguments
                    .get("to")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("");
                for entry in &entries {
                    if !held.contains(entry) {
                        return Err(format!("the workspace has no {entry:?}"));
                    }
                    let leaf = entry.rsplit('/').next().unwrap_or(entry);
                    let landed = if to.is_empty() {
                        leaf.to_owned()
                    } else {
                        format!("{to}/{leaf}")
                    };
                    for path in held.iter_mut() {
                        if path == entry {
                            path.clone_from(&landed);
                        }
                    }
                    touched.push(serde_json::json!({
                        "id": "node", "from": entry, "to": landed, "folder": false,
                    }));
                }
            }
            "trash" => {
                for entry in &entries {
                    if !held.contains(entry) {
                        return Err(format!("the workspace has no {entry:?}"));
                    }
                    held.retain(|path| path != entry);
                    touched.push(serde_json::json!({
                        "id": "node", "from": entry, "to": null, "folder": false,
                    }));
                }
            }
            _ => {}
        }
        Ok(serde_json::json!({
            "action": verb, "entries": touched, "made": [], "invocation": "",
        }))
    }
}

/// The path the window's list holds chosen, if any.
fn chosen_in(window: &mut ViewInstance) -> Vec<String> {
    nodes_of(window, "ui.VirtualList")
        .into_iter()
        .find_map(|node| match node.props.get("chosen_values") {
            Some(Value::List(values)) => Some(
                values
                    .iter()
                    .filter_map(|value| match value {
                        Value::Text(path) => Some(path.clone()),
                        _ => None,
                    })
                    .collect(),
            ),
            _ => None,
        })
        .expect("the window's folder holds a list with its choice")
}

/// A file moved into a folder leaves the window's choice with it: the actions menu's Move to
/// Trash then names a path the workspace's folder holds, so the file that is there goes to the
/// trash instead of being refused as one that is not.
#[test]
fn a_file_moved_into_a_folder_leaves_the_windows_choice_where_it_moved() {
    let app = Files::new();
    app.host
        .runtime()
        .set_reading(&reading("access"), &workspace_access().to_string())
        .expect("the access reading is set");
    set_workspace_folder(
        &app,
        "",
        r#"{"id": "n-plans", "name": "Plans", "path": "Plans", "kind": "folder",
            "size": null, "changed": "2026-01-01T00:00:00Z"},
        {"id": "n-budget", "name": "Budget.csv", "path": "Budget.csv", "kind": "file",
            "size": 2, "changed": "2026-01-01T00:00:00Z"},
        {"id": "n-report", "name": "Report.pdf", "path": "Report.pdf", "kind": "file",
            "size": 2, "changed": "2026-01-01T00:00:00Z"}"#,
    );
    let held = Rc::new(RefCell::new(vec![
        "Plans".to_owned(),
        "Budget.csv".to_owned(),
        "Report.pdf".to_owned(),
    ]));
    let calls = Rc::new(RefCell::new(Vec::new()));
    let app = app.answering(TreeAnswers {
        held: Rc::clone(&held),
        calls: Rc::clone(&calls),
    });
    app.call("arrive", vec![app.root_value()]);

    // A press picks the file up, as a drag begins; let go on the folder's row, it moves in.
    app.call(
        "choose",
        vec![
            app.root_value(),
            Value::List(vec![Files::text("Report.pdf")]),
        ],
    );
    drop_on_folder(&app, "Plans", &["Report.pdf"]);
    assert!(
        held.borrow().iter().any(|path| path == "Plans/Report.pdf"),
        "the tree moved the file: {:?}",
        held.borrow()
    );

    // The window's choice is the path the file has now, and the actions menu's Move to Trash
    // takes it from where it stands.
    let mut window = app.window();
    let chosen = chosen_in(&mut window);
    assert_eq!(
        chosen,
        ["Plans/Report.pdf"],
        "the choice follows the file it moved",
    );
    app.call(
        "trash_entries",
        vec![
            app.root_value(),
            Value::List(chosen.into_iter().map(Value::text).collect()),
        ],
    );
    let words = shown(&mut app.window());
    assert!(
        !words.iter().any(|word| word.starts_with("Couldn’t")),
        "the file that is there goes to the trash: {words:?}",
    );
    let trashed = calls.borrow().iter().any(|(address, arguments)| {
        address == "files#trash" && TreeAnswers::entries(arguments) == ["Plans/Report.pdf"]
    });
    assert!(
        trashed,
        "the trash named where the file is: {:?}",
        calls.borrow()
    );
}

/// The phone the walk sends the trip plan to: a reachable device of the person's, as Nearby
/// Send's reading lists it.
fn phone_nearby(app: &Files, transfers: &str) {
    app.host
        .runtime()
        .set_reading(
            &reading("nearby_send"),
            &format!(
                r#"{{"devices": [{{"name": "phone", "kind": "device", "reachable": true,
                    "address": "", "port": 0, "handle": "ph"}}],
                    "destinations": [{{"name": "Downloads", "handle": "dl", "remembered": false}}],
                    "transfers": {transfers}}}"#
            ),
        )
        .expect("the nearby-send reading is set");
}

#[test]
fn a_row_offers_the_nearby_device_and_sends_the_entry_there() {
    let app = Files::new();
    write(&app.disk.home, "trip-plan.txt", "Leave at 7.\n");
    phone_nearby(&app, "[]");
    app.call("arrive", vec![app.root_value()]);
    app.call("go", vec![app.root_value(), Files::text("~")]);
    let window = app.window();
    let send = window
        .tree()
        .of_kind("ui.MenuItem")
        .into_iter()
        .find(|item| item.props.get("label") == Some(&Value::text("Send to phone")))
        .unwrap_or_else(|| panic!("the row offers the phone: {:?}", window.tree()))
        .key
        .clone();
    window.fire(&send, "choose").expect("the row sends it");
    let calls = app.sent.calls();
    assert!(
        calls.iter().any(|(name, args)| name == "send"
            && args.iter().any(|(argument, value)| *argument == "items"
                && value == &Value::List(vec![Value::text("~/trip-plan.txt")]))
            && args
                .iter()
                .any(|(argument, value)| *argument == "device" && value == &Value::text("ph"))),
        "the entry goes to the phone through Nearby Send: {calls:?}"
    );
    // The row's action is the app's own, published on the entry, so an agent or a script sends
    // one it names as the menu does.
    let meta = &app
        .host
        .package("so.tilo.file-explorer")
        .expect("the app")
        .meta;
    assert!(
        meta.actions
            .iter()
            .any(|action| action.name == "send_to" && action.params.len() == 2),
        "the entry publishes `send_to`",
    );
}

#[test]
fn an_incoming_offer_is_saved_where_the_person_chooses() {
    let app = Files::new();
    phone_nearby(
        &app,
        r#"[{"state": "offered", "progress": 0, "peer": "phone", "destination": "",
            "time": 0, "incoming": true, "name": "trip-plan.txt", "handle": "tr1"}]"#,
    );
    app.call("arrive", vec![app.root_value()]);
    app.call("sync_nearby", vec![app.root_value()]);
    let window = app.window();
    let save = window
        .tree()
        .of_kind("ui.Button")
        .into_iter()
        .find(|item| item.props.get("label") == Some(&Value::text("Save to Downloads")))
        .unwrap_or_else(|| panic!("the offer offers the folder: {:?}", window.tree()))
        .key
        .clone();
    window.fire(&save, "press").expect("saving it runs");
    let calls = app.sent.calls();
    assert!(
        calls.iter().any(|(name, args)| name == "accept"
            && args
                .iter()
                .any(|(argument, value)| *argument == "transfer" && value == &Value::text("tr1"))),
        "the offer is accepted at Nearby Send: {calls:?}"
    );
}

#[test]
fn a_folder_of_the_tree_publishes_its_entries_at_the_second_their_times_name() {
    let app = Files::new();
    // The workspace's own folder, as the workspace publishes it: a time to the millisecond, as
    // the tree's records keep it.
    app.host
        .runtime()
        .set_reading(
            &reading("workspace_folder"),
            r#"{"path": "", "error": "", "next": "", "entries": [
                {"name": "trip-plan.txt", "path": "trip-plan.txt", "kind": "file",
                 "size": 20, "changed": "2026-12-01T23:07:36.351Z", "id": "n1"}
            ]}"#,
        )
        .expect("the workspace folder's reading is set");
    app.call("arrive", vec![app.root_value()]);
    // The entries stand as resources of the app, with the time kept where a record keeps it.
    let meta = &app
        .host
        .package("so.tilo.file-explorer")
        .expect("the app")
        .meta;
    let ty = meta
        .types
        .iter()
        .find(|declared| declared.name == "Entry")
        .expect("the entry type")
        .id
        .clone();
    let ids = app
        .host
        .store()
        .resources_of(&ty)
        .expect("the store answers");
    assert!(
        !ids.is_empty(),
        "the tree's folder publishes its entries: the action that read them did not trap",
    );
}

/// The `field` of each item the root keeps in the collection `collection`, in the order it keeps
/// them: what the app holds, read back through its own record rather than the window.
fn collected(app: &Files, collection: &str, field: &str) -> Vec<serde_json::Value> {
    let held = app
        .host
        .runtime()
        .read(&app.root, collection)
        .unwrap_or_else(|why| panic!("{collection}: {why}"));
    let projected = app.host.runtime().project(&held);
    projected["items"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|item| item["fields"][field].clone())
        .collect()
}

/// What the window carries, as its own reading of the clipboard answers it.
fn carried(app: &Files) -> serde_json::Value {
    let Value::Text(encoded) = app.call("clipboard_status", vec![app.root_value()]) else {
        panic!("the clipboard status is text");
    };
    serde_json::from_str(&encoded).expect("the status is JSON")
}

#[test]
fn favorites_keep_the_persons_order_and_leave_by_their_own_action() {
    let app = Files::new();
    app.call("arrive", vec![app.root_value()]);
    app.call(
        "add_favorite",
        vec![app.root_value(), Files::text("~/Documents")],
    );
    app.call(
        "add_favorite",
        vec![app.root_value(), Files::text("~/Pictures")],
    );
    // A favorite put at the top stands above the ones already there.
    app.call(
        "add_favorite",
        vec![app.root_value(), Files::text("~/Music"), Value::Int(0)],
    );
    let places = |app: &Files| collected(app, "favorites", "place");
    assert_eq!(
        places(&app),
        ["~/Music", "~/Documents", "~/Pictures"],
        "a favorite added at a step stands there"
    );

    // Moving Pictures above Documents reorders the sidebar's favorites and nothing else.
    app.call(
        "move_favorite",
        vec![
            app.root_value(),
            Files::text("~/Pictures"),
            Files::text("~/Documents"),
            Value::Bool(true),
        ],
    );
    assert_eq!(places(&app), ["~/Music", "~/Pictures", "~/Documents"]);
    let words = shown(&mut app.window());
    assert!(
        words.iter().any(|word| word == "Pictures") && words.iter().any(|word| word == "Documents"),
        "the sidebar shows both: {words:?}"
    );

    // The folder shown leaves the favorites by the action the sidebar's own button presses.
    app.call("go", vec![app.root_value(), Files::text("~/Documents")]);
    app.call("remove_current_favorite", vec![app.root_value()]);
    assert_eq!(places(&app), ["~/Music", "~/Pictures"]);
}

#[test]
fn the_window_reads_back_what_the_person_chose_and_what_it_carries() {
    let app = Files::new();
    let home = app.disk.home.clone();
    write(&home, "Inbox/a.txt", "a");
    write(&home, "Inbox/b.txt", "b");
    app.call("arrive", vec![app.root_value()]);
    app.call("go", vec![app.root_value(), Files::text("~/Inbox")]);
    app.call(
        "choose",
        vec![
            app.root_value(),
            Value::List(vec![
                Files::text("~/Inbox/a.txt"),
                Files::text("~/Inbox/b.txt"),
            ]),
        ],
    );
    assert_eq!(
        app.call("selected_entries", vec![app.root_value()]),
        Value::List(vec![
            Files::text("~/Inbox/a.txt"),
            Files::text("~/Inbox/b.txt"),
        ]),
        "the app reads back the entries the person chose, in the folder's order"
    );

    app.call("copy", vec![app.root_value()]);
    let copied = carried(&app);
    assert_eq!(
        copied["paths"],
        serde_json::json!(["~/Inbox/a.txt", "~/Inbox/b.txt"])
    );
    assert_eq!(copied["cut"], serde_json::json!(false), "a copy is no cut");

    app.call("cut", vec![app.root_value()]);
    let cut = carried(&app);
    assert_eq!(
        cut["paths"],
        serde_json::json!(["~/Inbox/a.txt", "~/Inbox/b.txt"])
    );
    assert_eq!(cut["cut"], serde_json::json!(true), "a cut is");

    // Paste moves what the cut took, as the two verbs work together.
    std::fs::create_dir_all(home.join("Archive")).expect("a folder");
    app.call("go", vec![app.root_value(), Files::text("~/Archive")]);
    app.call("paste", vec![app.root_value()]);
    assert!(home.join("Archive/a.txt").exists() && home.join("Archive/b.txt").exists());
    assert!(
        !home.join("Inbox/a.txt").exists(),
        "a cut leaves nothing behind"
    );
}

#[test]
fn a_file_written_here_holds_its_text_and_reads_back_from_an_offset() {
    let app = Files::new();
    let home = app.disk.home.clone();
    std::fs::create_dir_all(home.join("Documents")).expect("a folder");
    app.call("arrive", vec![app.root_value()]);
    app.call("go", vec![app.root_value(), Files::text("~/Documents")]);

    app.call(
        "write_file",
        vec![
            app.root_value(),
            Files::text("~/Documents"),
            Files::text("note.txt"),
            Files::text("hello world"),
        ],
    );
    assert_eq!(
        std::fs::read_to_string(home.join("Documents/note.txt")).expect("the file"),
        "hello world",
        "what the action was given is what the disk holds"
    );

    let read = app.call(
        "read_text",
        vec![
            app.root_value(),
            Files::text("~/Documents/note.txt"),
            Value::Int(6),
        ],
    );
    let Value::Enum(answer) = read else {
        panic!("a result: {read:?}");
    };
    assert_eq!(answer.variant, "ok");
    assert_eq!(
        answer.fields.values().next(),
        Some(&Value::text("world")),
        "the read starts where it was asked to"
    );

    // A name the folder holds is kept both, and replacing it puts the older file in the Trash.
    app.call(
        "write_file",
        vec![
            app.root_value(),
            Files::text("~/Documents"),
            Files::text("note.txt"),
            Files::text("again"),
        ],
    );
    assert!(
        home.join("Documents/note (2).txt").exists(),
        "the taken name is kept both"
    );
    app.call(
        "write_file",
        vec![
            app.root_value(),
            Files::text("~/Documents"),
            Files::text("note.txt"),
            Files::text("replaced"),
            Value::Bool(true),
        ],
    );
    assert_eq!(
        std::fs::read_to_string(home.join("Documents/note.txt")).expect("the file"),
        "replaced"
    );
    assert!(
        app.disk
            .trash
            .borrow()
            .values()
            .any(|held| held.ends_with("note.txt")),
        "the older file went to the Trash: {:?}",
        app.disk.trash.borrow()
    );
}

#[test]
fn the_keyboard_reference_is_the_desktops_own_and_actual_size_resets_the_step() {
    let app = Files::new();
    app.call("arrive", vec![app.root_value()]);
    let _ = app.sent.take();
    app.call("keyboard_shortcuts", vec![app.root_value()]);
    assert_eq!(
        app.sent.called(),
        ("so.tilo.session".to_owned(), "shortcut".to_owned()),
        "the window asks the session for the desktop's reference"
    );
    assert_eq!(
        app.sent.argument("action"),
        Value::text("shortcut-help"),
        "the reference is the one every app shares"
    );

    app.call("zoom_in", vec![app.root_value()]);
    app.call("zoom_in", vec![app.root_value()]);
    assert_eq!(
        collected(&app, "sessions", "zoom"),
        [serde_json::json!(2)],
        "two steps larger"
    );
    app.call("zoom_reset", vec![app.root_value()]);
    assert_eq!(
        collected(&app, "sessions", "zoom"),
        [serde_json::json!(1)],
        "actual size is the regular step"
    );
}

#[test]
fn chosen_files_pack_into_an_archive_beside_them_and_it_unpacks_into_a_folder() {
    let app = Files::new();
    let home = app.disk.home.clone();
    write(&home, "Docs/a.txt", "a");
    write(&home, "Docs/b.txt", "b");
    app.call("arrive", vec![app.root_value()]);
    app.call("go", vec![app.root_value(), Files::text("~/Docs")]);
    app.call("select_all", vec![app.root_value()]);
    app.call(
        "compress_selection",
        vec![app.root_value(), Value::Bool(true)],
    );
    assert!(
        home.join("Docs/Docs.zip").exists(),
        "the archive is named after the folder: {:?}",
        std::fs::read_dir(home.join("Docs"))
            .expect("the folder")
            .map(|item| item.expect("an entry").file_name())
            .collect::<Vec<_>>()
    );
    assert!(
        home.join("Docs/a.txt").exists() && home.join("Docs/b.txt").exists(),
        "packing leaves what it packed"
    );

    app.call(
        "extract_entry",
        vec![app.root_value(), Files::text("~/Docs/Docs.zip")],
    );
    assert!(
        home.join("Docs/Docs/a.txt").exists() && home.join("Docs/Docs/b.txt").exists(),
        "the archive unpacks into a folder named after it"
    );
}

#[test]
fn the_folder_shown_opens_a_terminal_in_it() {
    let app = Files::new();
    let home = app.disk.home.clone();
    write(&home, "Docs/a.txt", "a");
    app.call("arrive", vec![app.root_value()]);
    app.call("go", vec![app.root_value(), Files::text("~/Docs")]);
    app.call(
        "open_terminal",
        vec![app.root_value(), Files::text("~/Docs")],
    );
    assert_eq!(
        *app.disk.terminals.borrow(),
        ["~/Docs"],
        "the folder shown is opened in a terminal"
    );
}

/// The title the window's shell wears: the place shown.
fn shell_title(app: &Files) -> String {
    nodes_of(&mut app.window(), "ui.NavShell")
        .into_iter()
        .find_map(|node| match node.props.get("title") {
            Some(Value::Text(title)) => Some(title.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

#[test]
fn the_folder_is_walked_back_forward_and_read_again_and_hidden_names_show_when_asked() {
    let app = Files::new();
    let home = app.disk.home.clone();
    write(&home, "Docs/a.txt", "a");
    write(&home, "Docs/.secret", "s");
    app.call("arrive", vec![app.root_value()]);
    app.call("go", vec![app.root_value(), Files::text("~/Docs")]);
    assert_eq!(
        shell_title(&app),
        "Docs",
        "the folder shown is the one gone to"
    );

    // Hidden names are left out until the person asks for them, and the folder is read again.
    assert!(
        !shown(&mut app.window())
            .iter()
            .any(|word| word == ".secret"),
        "a hidden name is left out"
    );
    app.call("toggle_hidden", vec![app.root_value(), Value::Bool(true)]);
    app.call("refresh", vec![app.root_value()]);
    assert!(
        shown(&mut app.window())
            .iter()
            .any(|word| word == ".secret"),
        "a hidden name shows when asked for"
    );

    // A choice is cleared by the action that clears it.
    app.call("select_all", vec![app.root_value()]);
    app.call("clear_selection", vec![app.root_value()]);
    assert_eq!(
        app.call("selected_entries", vec![app.root_value()]),
        Value::List(Vec::new()),
        "nothing is chosen"
    );

    // Back returns the way the person came, and forward goes on again.
    app.call("go", vec![app.root_value(), Files::text("~")]);
    assert_ne!(shell_title(&app), "Docs");
    app.call("back", vec![app.root_value()]);
    assert_eq!(shell_title(&app), "Docs", "back returns to the folder");
    app.call("forward", vec![app.root_value()]);
    assert_ne!(shell_title(&app), "Docs", "forward goes on again");
}

#[test]
fn a_paste_the_desktop_carried_out_is_recorded_once_and_a_restore_stands_under_recent() {
    let app = Files::new();
    let home = app.disk.home.clone();
    write(&home, "Archive/a.txt", "a");
    app.call("arrive", vec![app.root_value()]);
    // The desktop's clipboard answers a paste it carried out; the same answer twice is one record.
    let receipt = r#"{"operation": "paste-1",
        "placed": [{"from": "~/a.txt", "to": "~/Archive/a.txt"}]}"#;
    for _ in 0..2 {
        app.call(
            "record_clipboard_transfer",
            vec![
                app.root_value(),
                Files::text("device-1"),
                Files::text(receipt),
            ],
        );
    }
    assert_eq!(
        collected(&app, "sessions", "recorded")[0]["items"],
        serde_json::json!(["paste-1"]),
        "the same answer is recorded once"
    );
    // Taking it back puts where it landed in the Trash, as a paste the window made is taken back.
    app.call("undo_last", vec![app.root_value()]);
    assert!(
        !home.join("Archive/a.txt").exists(),
        "the recorded paste is taken back"
    );

    // A restore the desktop carried out stands under Recent, as one the window ran does.
    let restored = r#"{"operation": "restore-1",
        "placed": [{"from": "trash", "to": "~/Archive/b.txt"}]}"#;
    app.call(
        "record_trash_restore",
        vec![
            app.root_value(),
            Files::text("device-1"),
            Files::text(restored),
        ],
    );
    assert!(
        collected(&app, "recent", "name")
            .iter()
            .any(|name| name == "b.txt"),
        "the restored file stands under Recent"
    );

    // A folder read again after an interrupted paste shows what it holds and says nothing went wrong.
    app.call("recover_clipboard_transfers", vec![app.root_value()]);
    let words = shown(&mut app.window());
    assert!(
        !words.iter().any(|word| word.starts_with("Couldn’t")),
        "the folder reads again: {words:?}"
    );
}

fn publish_root_files(host: &Host, names: &[&str]) {
    let entries: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            serde_json::json!({
                "id": format!("n{i}"), "name": name, "path": name, "kind": "file",
                "size": 620, "changed": "2026-12-01T23:07:36.351Z"
            })
        })
        .collect();
    let folder = serde_json::json!({
        "folder": "", "from": 0, "next": null, "total": entries.len(),
        "error": "", "entries": entries
    });
    host.runtime()
        .set_reading(&reading("workspace_folder"), &folder.to_string())
        .unwrap();
}

fn files_view(app: &Files, name: &str) -> ViewInstance {
    let package = app.host.package("so.tilo.file-explorer").unwrap();
    let id = &package
        .meta
        .views
        .iter()
        .find(|v| v.name == name)
        .unwrap()
        .id;
    app.host
        .runtime()
        .open_view(&me(), id, vec![app.root_value()])
        .unwrap()
}

#[test]
fn cancelling_open_with_only_dismisses_the_current_offer_in_this_view() {
    use tilo_action_policy::Level;
    use tilo_actions::shown::{ActionVerdict, Refusal};

    let app = Files::new();
    publish_root_files(&app.host, &["planning.ics"]);
    app.call("arrive", vec![app.root_value()]);
    let mut window = app.window();
    let mut canvas = files_view(&app, "folder_contents");
    let runtime = app.host.runtime();
    let button = |view: &ViewInstance, label: &str| {
        view.tree()
            .of_kind("ui.Button")
            .into_iter()
            .find(|b| b.props.get("label") == Some(&Value::text(label)))
            .unwrap_or_else(|| panic!("missing {label}"))
            .key
            .clone()
    };
    app.call(
        "find_openers",
        vec![app.root_value(), Files::text("planning.ics")],
    );
    let Value::List(sessions) = runtime.read(&app.root, "sessions").unwrap() else {
        panic!("missing sessions")
    };
    let session = crate::fixtures::target(&sessions[0]);
    let before = runtime.versions(&session).unwrap().len();
    for view in [&mut window, &mut canvas] {
        view.poll_patches().unwrap();
        assert!(has(view, "Open “planning.ics” with"), "{:?}", shown(view));
        let result = view.fire(&button(view, "Cancel"), "press").unwrap();
        assert!(matches!(result, InvokeOutcome::Done(_)), "{result:?}");
        view.poll_patches().unwrap();
        assert!(!has(view, "Open “planning.ics” with"));
        assert!(!has(view, "Word Processor"));
        assert!(!has(view, "Cancel"));
        assert_eq!(runtime.versions(&session).unwrap().len(), before);
        assert!(runtime.take_view_writes().is_empty());
    }

    // Asking again from the file's own menu reopens even the same file.
    let menu = nodes_of(&mut window, "ui.MenuItem")
        .into_iter()
        .find(|item| item.props.get("label") == Some(&Value::text("Open with…")))
        .unwrap();
    window.fire(&menu.key, "choose").unwrap();
    window.poll_patches().unwrap();
    assert!(has(&mut window, "Open “planning.ics” with"));

    // A new offer still needs the person's current permission to open the file.
    publish_root_files(&app.host, &["planning.ics", "next.rtf"]);
    app.call(
        "find_openers",
        vec![app.root_value(), Files::text("next.rtf")],
    );
    window.poll_patches().unwrap();
    assert!(has(&mut window, "Open “next.rtf” with"));
    let open = window
        .event_action_now(&button(&window, "Word Processor"), "press")
        .unwrap();
    app.host.as_window(Rc::new(|node, _| {
        Some(match node.id_at(Level::Action) {
            Some("open_with") => ActionVerdict::Refused(Refusal::unnamed("Opening denied")),
            _ => ActionVerdict::Allowed,
        })
    }));
    let result = runtime.invoke_action(&me(), open).unwrap();
    assert!(matches!(result, InvokeOutcome::Denied), "{result:?}");
    window.poll_patches().unwrap();
    assert!(has(&mut window, "Open “next.rtf” with"));
}

fn assert_unavailable_folder(list: &mut ViewInstance, detail: &str) {
    let failed = !detail.is_empty();
    let (title, action) = if failed {
        ("Couldn’t open “Files”", "Try again")
    } else {
        ("Contents of “Files” not yet available", "Refresh")
    };
    list.poll_patches().unwrap();
    let words = shown(list);
    assert!(words.iter().any(|w| w == title), "{words:?}");
    assert!(!words.iter().any(|w| w == "This folder is empty"));
    assert!(
        !words
            .iter()
            .any(|w| w.contains("draft.pdf") || w.contains("private diagnostic"))
    );
    assert!(list.tree().of_kind("ui.VirtualList").is_empty());
    let states = list.tree().of_kind("ui.EmptyState");
    let state = states
        .iter()
        .find(|state| state.props.get("title") == Some(&Value::text(title)))
        .unwrap();
    assert_eq!(state.props.get("action"), Some(&Value::text(action)));
    assert_eq!(state.props.get("message"), Some(&Value::text(detail)));
    assert_eq!(state.props.get("error"), Some(&Value::Bool(failed)));
}

/// Losing a reading withdraws even the selected row, the canvas preview and
/// a late command from that row. A new answer reaches the same open views.
#[test]
fn workspace_folder_loss_and_recovery() {
    let app = Files::new();
    let folder = reading("workspace_folder");
    publish_root_files(&app.host, &["draft.pdf"]);
    app.call("arrive", vec![app.root_value()]);
    app.call(
        "choose",
        vec![
            app.root_value(),
            Value::List(vec![Files::text("draft.pdf")]),
        ],
    );
    let mut window = app.window();
    let mut canvas = files_view(&app, "folder_contents");
    let mut preview = files_view(&app, "selection_preview");
    let publish = |answer: &serde_json::Value| {
        app.host
            .runtime()
            .set_reading(&folder, &answer.to_string())
            .unwrap();
    };
    let stale = serde_json::json!([{"id":"n1","name":"draft.pdf","path":"draft.pdf",
        "kind":"file","size":620,"changed":"2026-12-19T04:52:52Z"}]);
    let clipboard = carried(&app);
    for unavailable in [
        serde_json::json!({tilolang_runtime::store::UNREADABLE: "private diagnostic"}),
        serde_json::json!({"folder":"","error":"Folder temporarily unavailable","entries":stale}),
        serde_json::json!({"folder":"Other","entries":stale}),
    ] {
        for shown in [&mut window, &mut canvas, &mut preview] {
            shown.poll_patches().unwrap();
            assert!(has(shown, "draft.pdf"));
        }
        let detail = unavailable
            .get("error")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        publish(&unavailable);
        for list in [&mut window, &mut canvas] {
            assert_unavailable_folder(list, detail);
        }
        preview.poll_patches().unwrap();
        assert!(!has(&mut preview, "draft.pdf"));
        assert_eq!(
            app.call("selected_entries", vec![app.root_value()]),
            Value::List(vec![])
        );
        app.call(
            "key_on",
            vec![
                app.root_value(),
                Files::text("draft.pdf"),
                Files::text("Ctrl+C"),
            ],
        );
        assert_eq!(carried(&app), clipboard);
        app.call(
            "open_entry",
            vec![app.root_value(), Files::text("draft.pdf")],
        );
        assert!(collected(&app, "recent", "name").is_empty());
        publish_root_files(&app.host, &["draft.pdf"]);
    }
    app.call(
        "open_entry",
        vec![app.root_value(), Files::text("draft.pdf")],
    );
    assert_eq!(
        collected(&app, "recent", "name"),
        [serde_json::json!("draft.pdf")]
    );
    app.call(
        "find_openers",
        vec![app.root_value(), Files::text("draft.pdf")],
    );
    window.poll_patches().unwrap();
    assert!(has(&mut window, "Open “draft.pdf” with"));
    let opener = window
        .tree()
        .of_kind("ui.Button")
        .into_iter()
        .find(|button| button.props.get("label") == Some(&Value::text("Word Processor")))
        .unwrap();
    let held = window.event_action_now(&opener.key, "press").unwrap();
    publish_root_files(&app.host, &[]);
    for list in [&mut window, &mut canvas] {
        list.poll_patches().unwrap();
        assert!(has(list, "This folder is empty"));
        assert!(!has(list, "Couldn’t open “Files”"));
        assert!(!shown(list).iter().any(|w| w.contains("draft.pdf")));
    }
    let previous = collected(&app, "sessions", "notice");
    window.invoke(&held).unwrap();
    assert_eq!(collected(&app, "sessions", "notice"), previous);
    assert_eq!(
        collected(&app, "sessions", "opening"),
        [serde_json::json!("draft.pdf")]
    );
}

/// A recovery press reconciles the watch that drew it. A retained press
/// from the previous folder must leave the current folder's selection alone.
#[test]
fn workspace_recovery_stays_with_its_folder() {
    let app = Files::new();
    app.call("arrive", vec![app.root_value()]);
    let mut window = app.window();
    let mut canvas = files_view(&app, "folder_contents");
    let retry = |view: &mut ViewInstance, path: &str| {
        view.poll_patches().unwrap();
        let state = view
            .tree()
            .of_kind("ui.EmptyState")
            .into_iter()
            .find(|n| n.props.get("action") == Some(&Value::text("Try again")))
            .unwrap();
        let press = view.event_action_now(&state.key, "act").unwrap();
        assert_eq!(press.args, [app.root_value(), Files::text(path)]);
        press
    };
    app.host
        .runtime()
        .set_reading(
            &reading("workspace_folder"),
            r#"{"folder":"","error":"Offline"}"#,
        )
        .unwrap();
    let old = retry(&mut window, "");
    let old_canvas = retry(&mut canvas, "");
    set_workspace_folder(
        &app,
        "Plans",
        r#"{"id":"n1","name":"map.pdf","path":"Plans/map.pdf","kind":"file","size":12,"changed":"2026-12-19T04:54:52Z"}"#,
    );
    app.call("go", vec![app.root_value(), Files::text("Plans")]);
    app.call(
        "choose",
        vec![
            app.root_value(),
            Value::List(vec![Files::text("Plans/map.pdf")]),
        ],
    );
    let plans = ResourceRef::parse_id("files/folder~Plans", "tilo.workspace#Folder").unwrap();
    app.host
        .runtime()
        .set_reading(&plans, r#"{"folder":"Plans","error":"Offline"}"#)
        .unwrap();
    let here = retry(&mut window, "Plans");
    let here_canvas = retry(&mut canvas, "Plans");
    let before = app.sent.calls().len();
    window.invoke(&old).unwrap();
    canvas.invoke(&old_canvas).unwrap();
    assert_eq!(
        collected(&app, "sessions", "selected"),
        [serde_json::json!("Plans/map.pdf")]
    );
    window.invoke(&here).unwrap();
    assert_eq!(
        collected(&app, "sessions", "selected"),
        [serde_json::json!("")]
    );
    canvas.invoke(&here_canvas).unwrap();
    assert_eq!(app.sent.calls().len(), before);
    for view in [&mut window, &mut canvas] {
        view.poll_patches().unwrap();
        assert!(has(view, "Couldn’t open “Plans”"));
    }
}

#[test]
fn workspace_folder_messages_follow_the_language_in_both_layouts() {
    use tilo_ui_base::i18n::I18nManager;
    let german = tilolang::messages::module_catalogue(include_str!(
        "../../../../apps/tl/files/locales/de-DE.ftl"
    ));
    I18nManager::install("en-US", "de-DE", &[("en-US", ""), ("de-DE", &german)]).unwrap();
    let app = Files::new();
    app.host.set_words(crate::common::ToolkitWords);
    app.call("arrive", vec![app.root_value()]);
    let mut window = app.window();
    let mut canvas = files_view(&app, "folder_contents");
    for (answer, title, action) in [
        (None, "noch nicht verfügbar", "Aktualisieren"),
        (
            Some(r#"{"folder":"","error":"Dienst nicht erreichbar"}"#),
            "konnte nicht geöffnet werden",
            "Erneut versuchen",
        ),
        (
            Some(r#"{"folder":"","entries":[]}"#),
            "Dieser Ordner ist leer",
            "",
        ),
    ] {
        if let Some(value) = answer {
            app.host
                .runtime()
                .set_reading(&reading("workspace_folder"), value)
                .unwrap();
        }
        for view in [&mut window, &mut canvas] {
            view.poll_patches().unwrap();
            let states = view.tree().of_kind("ui.EmptyState");
            let state = states.iter().find(|state| matches!(state.props.get("title"),Some(Value::Text(s)) if s.contains(title)))
                .unwrap_or_else(|| panic!("missing {title}: {states:?}"));
            if !action.is_empty() {
                assert_eq!(state.props.get("action"), Some(&Value::text(action)));
            }
        }
    }
}

#[test]
fn workspace_columns_only_open_visible_neighbours() {
    let app = Files::new();
    set_workspace_folder(
        &app,
        "",
        r#"{"id":"n1","name":"Plans","path":"Plans","kind":"folder","changed":"2026-12-19T04:52:52Z"}"#,
    );
    set_workspace_folder(
        &app,
        "Plans",
        r#"{"id":"n2","name":"later.pdf","path":"Plans/later.pdf","kind":"file","size":5,"changed":"2026-12-19T04:52:52Z"}"#,
    );
    app.call("arrive", vec![app.root_value()]);
    app.call("choose_view", vec![app.root_value(), Value::Int(2)]);
    let mut window = app.window();
    let open = |path| app.call("open_entry", vec![app.root_value(), Files::text(path)]);
    let recent = || collected(&app, "recent", "name");
    open("Plans/later.pdf");
    assert!(recent().is_empty());
    app.call(
        "choose",
        vec![app.root_value(), Value::List(vec![Files::text("Plans")])],
    );
    window.poll_patches().unwrap();
    assert!(has(&mut window, "later.pdf"));
    open("Plans/later.pdf");
    assert_eq!(recent(), [serde_json::json!("later.pdf")]);

    app.call("choose_view", vec![app.root_value(), Value::Int(0)]);
    app.call(
        "go",
        vec![app.root_value(), Files::text("Plans"), Value::Bool(false)],
    );
    publish_root_files(&app.host, &["late-root.pdf"]);
    window.poll_patches().unwrap();
    assert!(has(&mut window, "later.pdf"));
    assert!(!has(&mut window, "late-root.pdf"));
    open("late-root.pdf");
    assert_eq!(recent().len(), 1);
    app.call("choose_view", vec![app.root_value(), Value::Int(2)]);
    window.poll_patches().unwrap();
    assert!(has(&mut window, "late-root.pdf"));
    let plans = ResourceRef::parse_id("files/folder~Plans", "tilo.workspace#Folder").unwrap();
    app.host
        .runtime()
        .set_reading(&plans, r#"{"folder":"Plans","error":"Offline"}"#)
        .unwrap();
    window.poll_patches().unwrap();
    assert!(has(&mut window, "Couldn’t open “Plans”"));
    assert!(!has(&mut window, "late-root.pdf"));
    open("late-root.pdf");
    assert_eq!(recent().len(), 1);
    set_workspace_folder(
        &app,
        "Plans",
        r#"{"id":"n3","name":"new.pdf","path":"Plans/new.pdf","kind":"file","size":5,"changed":"2026-12-19T04:54:52Z"}"#,
    );
    window.poll_patches().unwrap();
    assert!(has(&mut window, "new.pdf"));
    assert!(!has(&mut window, "later.pdf"));
    open("late-root.pdf");
    assert_eq!(recent().len(), 2);
}

/// A workspace reading can arrive after Files has published the first entry's actions.
/// The open window follows the folder without a click or another action to refresh it.
#[cfg(target_os = "linux")]
#[test]
fn workspace_rows_follow_the_open_folder_as_its_contents_arrive() {
    use crate::common::{exchange_driver, opened_window};

    let (mut instance, mut window) = opened_window(
        "so.tilo.file-explorer",
        |host| {
            host.load_builtin(SOURCE, include_str!("../../../../apps/tl/files/app.ids"))
                .unwrap();
            publish_root_files(host, &["walk.pdf"]);
            0
        },
        (1280, 800),
    );
    exchange_driver(&mut instance, &mut window, 24);
    assert!(window.a11y_node_named("walk.pdf").is_some());
    let host = instance.host().unwrap();
    publish_root_files(&host, &["walk.pdf", "walk.tapp"]);
    exchange_driver(&mut instance, &mut window, 24);
    assert!(window.a11y_node_named("walk.tapp").is_some());
    publish_root_files(&host, &["guide.pdf", "walk.tapp"]);
    exchange_driver(&mut instance, &mut window, 24);
    assert!(window.a11y_node_named("walk.pdf").is_none());
    assert!(window.a11y_node_named("guide.pdf").is_some());
    assert!(window.a11y_node_named("walk.tapp").is_some());
}

#[test]
fn workspace_selection_follows_the_visible_paths_before_refresh() {
    let app = Files::new();
    publish_root_files(&app.host, &["walk.pdf"]);
    app.call("arrive", vec![app.root_value()]);
    let mut window = app.window();
    app.call(
        "choose",
        vec![app.root_value(), Value::List(vec![Files::text("walk.pdf")])],
    );
    publish_root_files(&app.host, &["walk.pdf", "walk.bin"]);
    window.poll_patches().unwrap();
    assert_eq!(chosen_in(&mut window), ["walk.pdf"]);
    assert!(has(&mut window, "walk.bin"));
    app.call("select_all", vec![app.root_value()]);
    window.poll_patches().unwrap();
    assert_eq!(chosen_in(&mut window), ["walk.bin", "walk.pdf"]);
    app.call("refresh", vec![app.root_value()]);
    window.poll_patches().unwrap();
    assert_eq!(chosen_in(&mut window), ["walk.bin", "walk.pdf"]);
}

#[test]
fn workspace_refresh_keeps_only_live_targets_and_the_path_draft() {
    let app = Files::new();
    publish_root_files(&app.host, &["guide.pdf", "walk.pdf", ".hidden"]);
    app.call("arrive", vec![app.root_value()]);
    let mut window = app.window();
    app.call("select_all", vec![app.root_value()]);
    window.poll_patches().unwrap();
    assert_eq!(chosen_in(&mut window), ["guide.pdf", "walk.pdf"]);
    let edit = window
        .tree()
        .of_kind("ui.Button")
        .into_iter()
        .find(|item| item.props.get("label") == Some(&Value::text("Edit path")))
        .unwrap()
        .key
        .clone();
    window.fire(&edit, "press").unwrap();
    window.poll_patches().unwrap();
    let input = window.tree().of_kind("ui.TextInput")[0].key.clone();
    let draft = Value::text("Plans/next");
    window.edit(&input, &draft).unwrap();

    publish_root_files(&app.host, &["guide.pdf", "new.pdf"]);
    window.poll_patches().unwrap();
    let targets = || app.call("selected_entries", vec![app.root_value()]);
    assert_eq!(targets(), Value::List(vec![Files::text("guide.pdf")]));
    assert_eq!(chosen_in(&mut window), ["guide.pdf"]);
    assert!(has(&mut window, "1 selected"));
    assert!(!has(&mut window, "walk.pdf"));
    assert_eq!(window.bound_value(&input), Some(draft.clone()));
    // Ctrl+C only records paths in this Files session. A late key on a vanished
    // row must leave that choice alone.
    for focused in ["guide.pdf", "walk.pdf"] {
        app.call(
            "key_on",
            vec![
                app.root_value(),
                Files::text(focused),
                Files::text("Ctrl+C"),
            ],
        );
        assert_eq!(carried(&app)["paths"], serde_json::json!(["guide.pdf"]));
    }

    app.call("refresh", vec![app.root_value()]);
    publish_root_files(&app.host, &["guide.pdf", "walk.pdf"]);
    set_workspace_folder(
        &app,
        "Plans",
        r#"{"id":"late","name":"late.pdf","path":"Plans/late.pdf","kind":"file","size":1,"changed":"2026-12-01T23:07:36.351Z"}"#,
    );
    window.poll_patches().unwrap();
    assert_eq!(targets(), Value::List(vec![Files::text("guide.pdf")]));
    assert_eq!(chosen_in(&mut window), ["guide.pdf"]);
    assert!(!has(&mut window, "late.pdf"));
    assert_eq!(window.bound_value(&input), Some(draft));

    publish_root_files(&app.host, &["walk.pdf"]);
    window.poll_patches().unwrap();
    assert_eq!(targets(), Value::List(vec![]));
    assert!(!has(&mut window, "1 selected"));

    publish_root_files(&app.host, &["guide.pdf", "walk.pdf", ".hidden"]);
    app.call(
        "choose",
        vec![
            app.root_value(),
            Value::List(vec![
                Files::text("guide.pdf"),
                Files::text(".hidden"),
                Files::text("walk.pdf"),
            ]),
        ],
    );
    app.call("ascending", vec![app.root_value(), Value::Bool(false)]);
    window.poll_patches().unwrap();
    assert_eq!(chosen_in(&mut window), ["walk.pdf", "guide.pdf"]);
    assert_eq!(
        targets(),
        Value::List(vec![Files::text("walk.pdf"), Files::text("guide.pdf")])
    );
}

#[test]
fn workspace_folder_creation_needs_a_destination() {
    check_creation(
        &Files::new(),
        ["New folder", "New file", "This folder is empty"],
        "No recent files",
    );
}

#[test]
fn workspace_folder_creation_in_german() {
    use tilo_ui_base::i18n::I18nManager;
    let german = tilolang::messages::module_catalogue(include_str!(
        "../../../../apps/tl/files/locales/de-DE.ftl"
    ));
    I18nManager::install("en-US", "de-DE", &[("en-US", ""), ("de-DE", &german)]).unwrap();
    let app = Files::new();
    app.host.set_words(crate::common::ToolkitWords);
    check_creation(
        &app,
        ["Neuer Ordner", "Neue Datei", "Dieser Ordner ist leer"],
        "Keine zuletzt geöffneten Dateien",
    );
}

fn check_creation(app: &Files, labels: [&str; 3], recent: &str) {
    app.call("arrive", vec![app.root_value()]);
    let mut window = app.window();
    for width in [22.5, 80.0] {
        window.set_space("", tilolang_runtime::Space::from_rem(width, 40.0));
        for (answer, ready) in [
            (
                serde_json::json!({tilolang_runtime::store::UNREADABLE: "unavailable"}),
                false,
            ),
            (serde_json::json!({"folder":"Other","entries":[]}), false),
            (
                serde_json::json!({"folder":"","error":"Unavailable"}),
                false,
            ),
            (
                serde_json::json!({"folder":"","total":2,"next":1,"entries":[]}),
                false,
            ),
            (
                serde_json::json!({"folder":"","total":0,"entries":[]}),
                true,
            ),
        ] {
            app.host
                .runtime()
                .set_reading(&reading("workspace_folder"), &answer.to_string())
                .unwrap();
            window.poll_patches().unwrap();
            for label in labels {
                assert_eq!(
                    has(&mut window, label),
                    ready,
                    "{label} at {width} for {answer}"
                );
            }
        }
    }
    app.call("go", vec![app.root_value(), Files::text("recent")]);
    window.poll_patches().unwrap();
    for width in [22.5, 80.0] {
        window.set_space("", tilolang_runtime::Space::from_rem(width, 40.0));
        window.poll_patches().unwrap();
        assert!(has(&mut window, recent));
        for label in labels {
            assert!(!has(&mut window, label));
        }
    }
}

fn check_destination_commands(
    app: &Files,
    calls: &RefCell<Vec<(String, serde_json::Value)>>,
    commands: &[(&str, Vec<Value>, Option<&str>)],
    stage: &str,
    ready: bool,
) {
    let runtime = app.host.runtime();
    for (name, tail, verb) in commands {
        let id = &app.actions.iter().find(|(n, _)| n == name).unwrap().1;
        let mut args = vec![app.root_value()];
        args.extend_from_slice(tail);
        let before = calls.borrow().len();
        let result = runtime.invoke_action(&me(), (id.as_str(), args));
        if ready {
            assert!(
                matches!(result, Ok(InvokeOutcome::Done(_))),
                "{stage} {name}"
            );
        } else {
            assert!(
                result.is_err_and(|e| e.to_string().contains("Open an available folder")),
                "{stage} {name}"
            );
        }
        let log = calls.borrow();
        let sent = &log[before..];
        if let Some(expected) = verb.filter(|_| ready) {
            assert_eq!(sent.len(), 1, "{stage} {name}");
            assert!(sent[0].0 == expected, "{stage} {name}");
        } else {
            assert!(sent.is_empty(), "{stage} {name}");
        }
    }
}

/// Invoke the compiled actions without rendering a menu. `TreeAnswers` records
/// dispatch in memory, not durable storage or the workspace's permission decision.
#[test]
fn workspace_destination_admission() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let app = Files::new().answering(TreeAnswers {
        held: Rc::default(),
        calls: Rc::clone(&calls),
    });
    let dropped = app.store.keeping("proof.md", "text/markdown", b"Proof");
    let commands = [
        (
            "new_folder",
            vec![Files::text("Proofs")],
            Some("files#new-folder"),
        ),
        (
            "new_file",
            vec![Files::text("Proof.txt")],
            Some("files#write-file"),
        ),
        (
            "new_starter_file",
            vec![Files::text("markdown")],
            Some("files#write-file"),
        ),
        ("start_new_file", vec![], None),
        (
            "new_from_template",
            vec![Files::text("Absent"), Files::text("Copy")],
            None,
        ),
        (
            "import_dropped",
            vec![Value::List(vec![Value::file(dropped)])],
            Some("files#write-file"),
        ),
        ("paste", vec![], None),
    ];
    let runtime = app.host.runtime();
    let check = |stage: &str, ready: bool| {
        check_destination_commands(&app, &calls, &commands, stage, ready);
    };
    check("cold", false);
    app.call("arrive", vec![app.root_value()]);
    check("pending", false);
    publish_root_files(&app.host, &[]);
    check("empty", true);
    for (stage, reading_value) in [
        (
            "withdrawn",
            serde_json::json!({tilolang_runtime::store::UNREADABLE:"unavailable"}),
        ),
        ("other", serde_json::json!({"folder":"Other","entries":[]})),
        (
            "failed",
            serde_json::json!({"folder":"","error":"Unavailable","entries":[]}),
        ),
        (
            "partial",
            serde_json::json!({"folder":"","entries":[],"total":1,"next":1}),
        ),
        (
            "later",
            serde_json::json!({"folder":"","from":1,"entries":[]}),
        ),
    ] {
        runtime
            .set_reading(&reading("workspace_folder"), &reading_value.to_string())
            .unwrap();
        check(stage, false);
    }
    publish_root_files(&app.host, &[]);
    check("recovered", true);
    // A populated first page is a destination even when more entries follow.
    runtime
        .set_reading(
            &reading("workspace_folder"),
            &serde_json::json!({
                "folder":"","from":0,"next":1,"total":2,"error":"",
                "entries":[{"id":"n1","name":"Guide","path":"Guide","kind":"file",
                    "size":10,"changed":"2026-12-01T23:07:36.351Z"}]
            })
            .to_string(),
        )
        .unwrap();
    check("first page", true);

    // The fixture's own empty home uses a local listing. Only inspect offers here.
    app.call("go", vec![app.root_value(), Files::text("~")]);
    for (name, _, _) in &commands {
        let id = &app.actions.iter().find(|(n, _)| n == name).unwrap().1;
        assert!(
            runtime
                .applies_reading(id, &app.root, &me())
                .unwrap()
                .0
                .is_none(),
            "local {name}"
        );
    }
}

#[test]
fn workspace_destination_reading_does_not_authorize_a_write() {
    struct RefusingTree(Rc<std::cell::Cell<usize>>);
    impl Invoker for RefusingTree {
        fn invoke(&self, _: &Invocation) -> Invoked {
            Invoked::Done(Value::Unit)
        }
        fn call(&self, address: &str, _: &serde_json::Value) -> Invoked {
            assert_eq!(address, "files#new-folder");
            self.0.set(self.0.get() + 1);
            Invoked::Refused("Folder unavailable".to_owned())
        }
    }
    let count = Rc::new(std::cell::Cell::new(0));
    let app = Files::new().answering(RefusingTree(Rc::clone(&count)));
    publish_root_files(&app.host, &[]);
    app.call("arrive", vec![app.root_value()]);
    let mut window = app.window();
    assert!(has(&mut window, "New folder"));
    app.call("new_folder", vec![app.root_value(), Files::text("Proofs")]);
    window.poll_patches().unwrap();
    assert!(has(
        &mut window,
        "Couldn’t make the folder: Folder unavailable"
    ));
    assert!(!has(&mut window, "Proofs"));
    assert_eq!(count.get(), 1);
}
