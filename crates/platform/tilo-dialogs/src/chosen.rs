//! The files a person chose for an app in the system file chooser, outside any workspace.
//!
//! Choosing a file in the session shell's chooser is the person's consent, and it gives the app
//! that asked exactly what was chosen: the file to read for an Open, the file to write (created if
//! it is new) for a Save, the folder and everything under it for a folder. Nothing else.
//!
//! A sandboxed app is handed the descriptor the chooser opened with the person's rights, and a
//! reference that names the choice again (`/run/tilo/chosen/records/<token>/<name>`): an opaque
//! path, never a host path the app could use itself. Reopening resolves the reference through this
//! table, and answers nothing for a choice that is gone.
//!
//! The table is the session's one for everything it keeps of a choice, and it is kept as a record
//! of the device it runs on ([`Store`], bound by the session to the device's own records): read
//! and written through the same settings action as the device's other records, which only its
//! person reaches, rather than living in a private file of this session. A choice inside a
//! workspace is not here: it is a grant on the file's tree node, written through the workspace's
//! own policy.

use std::collections::{BTreeMap, HashMap};
use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

/// Where a chosen item is named from on every device: the app reaches nothing of it but the
/// descriptor the chooser hands, and this path names the choice again later.
pub const CHOSEN_ROOT: &str = "/run/tilo/chosen";

/// The path segment device-record choices live under, below [`CHOSEN_ROOT`].
const RECORDS: &str = "records";

/// The device record the table is kept as, through [`Store`].
pub const RECORD: &str = "chosen.files";

/// One choice, as the device's record keeps it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Kept {
    pub workspace: String,
    pub app: String,
    pub kind: String,
    /// The file or folder on this device's host: what the app's reference resolves to.
    pub host: PathBuf,
    /// The workspace whose tree holds the node, where one does: empty for a file outside any
    /// workspace, which the host path alone names.
    #[serde(default)]
    pub on: String,
    /// The node's address in that tree: its path there. Empty for a file outside any workspace.
    #[serde(default)]
    pub node: String,
}

/// Where the person's workspaces stand on this device, as the session that mounts them names
/// them: each workspace's id with the folder its tree is projected at, and the roots whose
/// `.workspaces/<id>` folders hold the same trees. A choice is a node of a workspace only when the
/// path a person chose is under one of these, exactly: a folder that happens to be called
/// `.workspaces` somewhere else is no tree, and nothing outside a root is a node.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mounts {
    /// The folder each workspace's tree stands at on this device, by workspace id.
    pub projected: Vec<(String, PathBuf)>,
    /// The roots this device mounts workspaces on: `<root>/.workspaces/<id>/<path>` is that
    /// workspace's tree as the mount layout shows it.
    pub layout: Vec<PathBuf>,
}

impl Mounts {
    /// The workspace and tree path `host` names, when it stands exactly under a mount root: the
    /// node's address in its workspace. `host` must be canonical (no `.` or `..` inside): a path
    /// that climbs is not a node, whatever it lands on.
    #[must_use]
    pub fn address(&self, host: &Path) -> Option<(String, String)> {
        if host
            .components()
            .any(|part| !matches!(part, Component::RootDir | Component::Normal(_)))
        {
            return None;
        }
        for (workspace, root) in &self.projected {
            let Ok(rest) = host.strip_prefix(root) else {
                continue;
            };
            // A root that stands at the mount itself names the tree under `.workspaces/<id>`
            // too: the layout the mount shows is the same tree.
            let mut parts = rest.components();
            let tree = match parts.next() {
                Some(Component::Normal(first)) if first == ".workspaces" => match parts.next() {
                    Some(Component::Normal(id)) if id == OsStr::new(workspace) => parts.as_path(),
                    _ => rest,
                },
                _ => rest,
            };
            if let Some(tree) = tree_of(tree) {
                return Some((workspace.clone(), tree));
            }
        }
        for root in &self.layout {
            let at = root.join(".workspaces");
            let Ok(rest) = host.strip_prefix(&at) else {
                continue;
            };
            let mut parts = rest.components();
            let Some(Component::Normal(workspace)) = parts.next() else {
                continue;
            };
            let workspace = workspace.to_string_lossy().into_owned();
            // The layout's id names a workspace only where the mounts list it: a folder under
            // `.workspaces` that is no workspace the person holds is no tree of one.
            if !self.projected.iter().any(|(id, _)| *id == workspace) {
                continue;
            }
            let tree = parts.as_path();
            if let Some(tree) = tree_of(tree) {
                return Some((workspace, tree));
            }
        }
        None
    }
}

/// The path `rest` names in a tree, as the tree's views write it: `Some` for a path of plain names
/// under no root, never empty.
fn tree_of(rest: &Path) -> Option<String> {
    let names: Vec<String> = rest
        .components()
        .map(|part| match part {
            Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Option<_>>()?;
    (!names.is_empty()).then(|| names.join("/"))
}

/// Where the device keeps the table: its own records, read when the session starts and written as
/// each choice is made.
pub trait Store: Send + Sync {
    /// What the record holds now, including this session's latest write.
    fn load(&self) -> Vec<Kept>;
    /// Keep `kept` as the record from now on.
    fn keep(&self, kept: Vec<Kept>);
    /// Notify the table asynchronously when the record changes. The table reads the
    /// current value once any local write has finished. Returns whether it can be followed.
    fn follow(&self, _changed: Arc<dyn Fn() + Send + Sync>) -> bool {
        false
    }
}

/// The key a choice is made under: the workspace the app runs in and its package id, so the same
/// app in another workspace sees none of it and no app reaches another's choices.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AppKey {
    workspace: String,
    app: String,
}

impl AppKey {
    /// The key for `app` running in `workspace`, or `None` when either is not a name the entries
    /// can carry as one path component (a workspace id is letters, digits and `-`; a package id
    /// adds `.` and `_`, and does not start with `.`).
    #[must_use]
    pub fn new(workspace: &str, app: &str) -> Option<Self> {
        (is_workspace(workspace) && is_app(app)).then(|| Self {
            workspace: workspace.to_owned(),
            app: app.to_owned(),
        })
    }

    #[must_use]
    pub fn workspace(&self) -> &str {
        &self.workspace
    }

    #[must_use]
    pub fn app(&self) -> &str {
        &self.app
    }
}

pub(crate) fn is_workspace(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

pub(crate) fn is_app(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

/// What a choice allows the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Read,
    /// One file to read and replace: a document a word processor opens to edit, so its words save
    /// back where they were read. Its save sibling (`.<name>.tilo-save`) may be written and
    /// renamed over it, as a save's is, so the file is replaced whole or not at all.
    Edit,
    /// One file to write, created if it does not exist yet: a Save. Its save sibling
    /// (`.<name>.tilo-save`) may be written and renamed over it, so a save replaces the file whole
    /// or not at all.
    Save,
    Folder {
        write: bool,
    },
}

impl Kind {
    fn of_tag(tag: &str) -> Option<Self> {
        Some(match tag {
            "read" => Self::Read,
            "edit" => Self::Edit,
            "save" => Self::Save,
            "folder" => Self::Folder { write: false },
            "folder-write" => Self::Folder { write: true },
            _ => return None,
        })
    }

    fn tag(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Edit => "edit",
            Self::Save => "save",
            Self::Folder { write: false } => "folder",
            Self::Folder { write: true } => "folder-write",
        }
    }

    /// Whether the app may change what the choice names.
    #[must_use]
    pub fn writes(self) -> bool {
        matches!(self, Self::Edit | Self::Save | Self::Folder { write: true })
    }
}

/// One chosen file or folder of the host, behind a choice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    /// The chosen file or folder on the host, resolved when it was chosen. For a [`Kind::Save`] of
    /// a new file, the resolved folder joined with the chosen name.
    pub host: PathBuf,
    /// The workspace whose tree holds the node, where one does: empty for a file outside any
    /// workspace, which the host path alone names.
    pub on: String,
    /// The node's address in that tree: its path there. Empty for a file outside any workspace.
    pub node: String,
    pub kind: Kind,
}

impl Document {
    #[must_use]
    pub fn name(&self) -> &OsStr {
        self.host
            .file_name()
            .unwrap_or_else(|| OsStr::new("document"))
    }

    /// Where a save writes before its bytes replace the file.
    #[must_use]
    pub fn save_sibling(&self) -> Option<OsString> {
        matches!(self.kind, Kind::Edit | Kind::Save).then(|| {
            let mut sibling = OsString::from(".");
            sibling.push(self.name());
            sibling.push(".tilo-save");
            sibling
        })
    }
}

/// One choice, as a host hands it to the chooser and to the app.
#[derive(Clone, Debug)]
pub struct Chosen {
    /// The path the app reaches it by: what names it again, never a host path.
    pub reference: PathBuf,
    /// Its name there.
    pub name: String,
    /// The host file or folder it is.
    pub host: PathBuf,
    /// The workspace whose tree holds the node, where one does: empty for a file outside any
    /// workspace, which the host path alone names.
    pub on: String,
    /// The node's address in that tree: its path there, which is what every view names it by.
    /// Empty for a file outside any workspace.
    pub node: String,
    /// What the person's choice allows.
    pub kind: Kind,
    /// Where a save writes before its bytes replace the file; `None` for anything but a save.
    pub save_sibling: Option<OsString>,
}

#[derive(Debug)]
pub enum GrantError {
    /// What was chosen is not what the chooser asked for (a folder for a file, a missing file for
    /// an Open, a symbolic link for a Save).
    NotThatKind,
    /// What was chosen could not be resolved on the host.
    Io(std::io::Error),
}

impl std::fmt::Display for GrantError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotThatKind => f.write_str("the chosen item is not what was asked for"),
            Self::Io(error) => write!(f, "the chosen item cannot be reached: {error}"),
        }
    }
}

impl std::error::Error for GrantError {}

/// What one app in one workspace was given, and the order it was chosen in.
#[derive(Default, PartialEq)]
struct View {
    documents: BTreeMap<String, Document>,
    recent: Vec<String>,
}

impl View {
    fn choose(&mut self, token: String, document: Document) -> bool {
        if self.recent.first() == Some(&token) {
            return false;
        }
        self.recent.retain(|kept| *kept != token);
        self.recent.insert(0, token.clone());
        self.documents.insert(token, document);
        true
    }

    /// Add `document` behind those already in the view, as reading a kept table (newest first)
    /// does.
    fn keep_older(&mut self, token: String, document: Document) {
        if let Some(held) = self.documents.get_mut(&token) {
            *held = document;
            return;
        }
        self.documents.insert(token.clone(), document);
        self.recent.push(token);
    }

    fn by_recency(&self) -> impl Iterator<Item = (&String, &Document)> {
        self.recent
            .iter()
            .filter_map(|token| self.documents.get_key_value(token))
    }
}

type Views = HashMap<AppKey, View>;

/// The files people chose for their apps outside any workspace, as this session reaches them.
#[derive(Clone, Default)]
pub struct ChosenTable {
    // Serialize the entire read/replace or edit/keep operation. A notification
    // for the first file of a multi-pick can arrive during the next grant.
    // Readers still use the last published view while the store is busy.
    update: Arc<Mutex<()>>,
    views: Arc<RwLock<Views>>,
    store: Arc<OnceLock<Arc<dyn Store>>>,
    /// How often what the table holds changed: what a reader compares to tell whether any choice
    /// moved since it last read.
    revision: Arc<AtomicU64>,
    /// Where the person's workspaces stand on this device: what a choice's node is read against.
    mounts: Arc<RwLock<Mounts>>,
}

impl ChosenTable {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Where the person's workspaces stand on this device, as the session mounts them: what a
    /// choice's node, and a record kept by its host path, are read against. A reading that moved
    /// reads the record again, so a choice made before its workspace mounted still finds its node
    /// once it has.
    pub fn set_mounts(&self, mounts: Mounts) {
        if self
            .mounts
            .read()
            .map(|held| held.clone())
            .unwrap_or_default()
            == mounts
        {
            return;
        }
        if let Ok(mut held) = self.mounts.write() {
            *held = mounts;
        }
        self.load();
    }

    /// Where the workspaces stand now.
    fn mounts_now(&self) -> Mounts {
        self.mounts
            .read()
            .map(|held| held.clone())
            .unwrap_or_default()
    }

    /// How often what the table holds changed. A number that moves each time a choice is made,
    /// taken back, or read from the device's record.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    fn changed(&self) {
        self.revision.fetch_add(1, Ordering::AcqRel);
    }

    /// Keep the table as the device's record `store` holds, reading what it held now and following
    /// it from then on, so a choice another of the person's tools makes reaches the table as it
    /// lands.
    ///
    /// The read runs on a thread of its own, so a session starts without waiting on its records;
    /// what was chosen earlier is there before any choice needs to know it.
    pub fn bind(&self, store: Arc<dyn Store>) {
        if self.store.set(store).is_err() {
            return;
        }
        let table = self.clone();
        let loaded = std::thread::Builder::new()
            .name("tilo-chosen-load".into())
            .spawn(move || {
                table.follow();
                table.load();
            });
        if let Err(error) = loaded {
            // A loader this device cannot start reads the record here: a choice kept earlier is
            // never lost to a thread the system refused.
            tracing::warn!(%error, "the files people chose earlier are read here instead");
            self.follow();
            self.load();
        }
    }

    /// Follow the record the table is kept as from now on: each reading of it replaces what the
    /// table holds.
    fn follow(&self) {
        let Some(store) = self.store.get().cloned() else {
            return;
        };
        let table = self.clone();
        // A store that cannot follow its record reads it when the table is bound only.
        store.follow(Arc::new(move || table.load()));
    }

    fn load(&self) {
        let Some(store) = self.store.get().cloned() else {
            return;
        };
        let _update = self
            .update
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.replace(store.load());
    }

    /// Hold `kept` as the table from now on, as the device's record keeps it, and say the table
    /// changed where it did.
    fn replace(&self, kept: Vec<Kept>) {
        let mut views: Views = HashMap::new();
        let mut migrated = false;
        for kept in kept {
            let (Some(key), Some(kind)) = (
                AppKey::new(&kept.workspace, &kept.app),
                Kind::of_tag(&kept.kind),
            ) else {
                continue;
            };
            let Ok(host) = resolve_choice(&kept.host, kind) else {
                continue;
            };
            // A record kept before choices named their tree node has only its host path: the
            // node's address is read out of it, and the record is written once with it.
            let mounts = self.mounts_now();
            let (on, node) = if kept.on.is_empty() && kept.node.is_empty() {
                match mounts.address(&host) {
                    Some((on, node)) => {
                        migrated = true;
                        (on, node)
                    }
                    None => (String::new(), String::new()),
                }
            } else {
                (kept.on.clone(), kept.node.clone())
            };
            let document = Document {
                host,
                on,
                node,
                kind,
            };
            let token = token(&key, &document);
            views.entry(key).or_default().keep_older(token, document);
        }
        let changed = self.views.write().is_ok_and(|mut held| {
            if *held == views {
                return false;
            }
            *held = views;
            true
        });
        if changed {
            self.changed();
        }
        if migrated {
            self.keep();
        }
    }

    fn keep(&self) {
        let Some(store) = self.store.get() else {
            return;
        };
        let Some(snapshot) = self.views.read().ok().map(|views| {
            views
                .iter()
                .flat_map(|(key, view)| {
                    view.by_recency().map(|(_, document)| Kept {
                        workspace: key.workspace.clone(),
                        app: key.app.clone(),
                        kind: document.kind.tag().to_owned(),
                        host: document.host.clone(),
                        on: document.on.clone(),
                        node: document.node.clone(),
                    })
                })
                .collect::<Vec<_>>()
        }) else {
            return;
        };
        store.keep(snapshot);
    }

    /// Give `key` the item the person chose at `chosen`, as `kind`, and answer the choice the app
    /// is handed. Choosing the same item again answers the same reference, so a recent file
    /// reopens where it was, and makes it the most recent.
    ///
    /// # Errors
    ///
    /// [`GrantError::NotThatKind`] when `chosen` is not what `kind` needs; [`GrantError::Io`] when
    /// it cannot be resolved.
    pub fn grant(&self, key: &AppKey, chosen: &Path, kind: Kind) -> Result<Chosen, GrantError> {
        let host = resolve_choice(chosen, kind)?;
        // A path that climbs is no node of a workspace, whatever it lands on: the address comes
        // from the canonical path a person reached, never from steps out of a root.
        let (on, node) = if chosen.components().any(|part| part == Component::ParentDir) {
            (String::new(), String::new())
        } else {
            self.mounts_now().address(&host).unwrap_or_default()
        };
        let document = Document {
            host,
            on,
            node,
            kind,
        };
        let token = token(key, &document);
        self.edit(|views| {
            views
                .entry(key.clone())
                .or_default()
                .choose(token.clone(), document.clone())
        });
        Ok(entry(&token, document))
    }

    /// The document `token` names for `key`.
    #[must_use]
    pub fn document(&self, key: &AppKey, token: &str) -> Option<Document> {
        self.views
            .read()
            .ok()?
            .get(key)
            .and_then(|view| view.documents.get(token).cloned())
    }

    /// The choice `reference` names for `key`, if it is one the person gave that app.
    ///
    /// The answer names the choice's own reference whatever `reference` asked for: a caller
    /// checking what it may reach strips the reference from this one, and so refuses anything
    /// that is not a plain name beneath a chosen folder.
    #[must_use]
    pub fn looked_up(&self, key: &AppKey, reference: &Path) -> Option<Chosen> {
        let (token, _) = split_reference(reference)?;
        let document = self.document(key, &token)?;
        Some(entry(&token, document))
    }

    /// What was chosen for `key`, most recent first.
    #[must_use]
    pub fn entries(&self, key: &AppKey) -> Vec<Chosen> {
        self.views
            .read()
            .ok()
            .and_then(|views| {
                views.get(key).map(|view| {
                    view.by_recency()
                        .map(|(token, document)| entry(token, document.clone()))
                        .collect()
                })
            })
            .unwrap_or_default()
    }

    /// What was chosen for `key` on the host, most recent first.
    #[must_use]
    pub fn chosen(&self, key: &AppKey) -> Vec<PathBuf> {
        self.views
            .read()
            .ok()
            .and_then(|views| {
                views
                    .get(key)
                    .map(|view| view.by_recency().map(|(_, d)| d.host.clone()).collect())
            })
            .unwrap_or_default()
    }

    #[must_use]
    pub fn tokens(&self, key: &AppKey) -> Vec<String> {
        self.views
            .read()
            .ok()
            .and_then(|views| {
                views
                    .get(key)
                    .map(|view| view.documents.keys().cloned().collect())
            })
            .unwrap_or_default()
    }

    /// Forget everything chosen for `key`.
    pub fn revoke(&self, key: &AppKey) {
        self.edit(|views| views.remove(key).is_some());
    }

    /// Every choice the table holds, by the app it was made for, most recent first within an app:
    /// what a view lists of the files people chose outside any workspace.
    #[must_use]
    pub fn all(&self) -> Vec<(AppKey, String, Chosen)> {
        self.views
            .read()
            .ok()
            .map(|views| {
                views
                    .iter()
                    .flat_map(|(key, view)| {
                        view.by_recency().map(move |(token, document)| {
                            (key.clone(), token.clone(), entry(token, document.clone()))
                        })
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Forget the one choice `token` of `key`, keeping the rest. Whether it was there: the device's
    /// record is written again without it.
    pub fn forget(&self, key: &AppKey, token: &str) -> bool {
        self.edit(|views| {
            let Some(view) = views.get_mut(key) else {
                return false;
            };
            let removed = view.documents.remove(token).is_some();
            if removed {
                view.recent.retain(|held| held != token);
                if view.documents.is_empty() {
                    views.remove(key);
                }
            }
            removed
        })
    }

    fn edit(&self, edit: impl FnOnce(&mut Views) -> bool) -> bool {
        let _update = self
            .update
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let changed = self.views.write().is_ok_and(|mut views| edit(&mut views));
        if changed {
            self.keep();
            self.changed();
        }
        changed
    }
}

/// One choice, from the token the table keeps it under.
fn entry(token: &str, document: Document) -> Chosen {
    let name = document.name().to_string_lossy().into_owned();
    let reference = Path::new(CHOSEN_ROOT).join(RECORDS).join(token).join(&name);
    Chosen {
        reference,
        name,
        save_sibling: document.save_sibling(),
        host: document.host,
        on: document.on,
        node: document.node,
        kind: document.kind,
    }
}

fn resolve_choice(chosen: &Path, kind: Kind) -> Result<PathBuf, GrantError> {
    match kind {
        Kind::Read | Kind::Edit => {
            let host = chosen.canonicalize().map_err(GrantError::Io)?;
            let meta = std::fs::metadata(&host).map_err(GrantError::Io)?;
            if meta.is_file() {
                Ok(host)
            } else {
                Err(GrantError::NotThatKind)
            }
        }
        Kind::Folder { .. } => {
            let host = chosen.canonicalize().map_err(GrantError::Io)?;
            if std::fs::metadata(&host).map_err(GrantError::Io)?.is_dir() {
                Ok(host)
            } else {
                Err(GrantError::NotThatKind)
            }
        }
        Kind::Save => {
            let name = plain_name(chosen).ok_or(GrantError::NotThatKind)?;
            let parent = chosen
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .ok_or(GrantError::NotThatKind)?
                .canonicalize()
                .map_err(GrantError::Io)?;
            if !std::fs::metadata(&parent).map_err(GrantError::Io)?.is_dir() {
                return Err(GrantError::NotThatKind);
            }
            let host = parent.join(name);
            match std::fs::symlink_metadata(&host) {
                Ok(meta) if meta.is_file() => Ok(host),
                Ok(_) => Err(GrantError::NotThatKind),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(host),
                Err(error) => Err(GrantError::Io(error)),
            }
        }
    }
}

fn plain_name(path: &Path) -> Option<&OsStr> {
    match path.components().next_back()? {
        Component::Normal(name) => Some(name),
        _ => None,
    }
}

/// A choice's token: the same for the same choice by the same app in the same workspace, and
/// unguessable from outside without knowing all three.
fn token(key: &AppKey, document: &Document) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"tilo-chosen/1\0");
    hasher.update(key.workspace.as_bytes());
    hasher.update(b"\0");
    hasher.update(key.app.as_bytes());
    hasher.update(b"\0");
    hasher.update(document.kind.tag().as_bytes());
    hasher.update(b"\0");
    hasher.update(document.host.as_os_str().as_encoded_bytes());
    let hex = hasher.finalize().to_hex();
    hex.chars().take(24).collect()
}

/// The token a reference names and the path beneath it.
#[must_use]
pub fn split_reference(path: &Path) -> Option<(String, PathBuf)> {
    let rest = path.strip_prefix(CHOSEN_ROOT).ok()?;
    let mut components = rest.components();
    let Component::Normal(first) = components.next()? else {
        return None;
    };
    if first != RECORDS {
        return None;
    }
    let Component::Normal(token) = components.next()? else {
        return None;
    };
    let inner: PathBuf = components.collect();
    let token = token.to_str()?.to_owned();
    Some((token, inner))
}

/// The table the session and its portal share: one for every app this session serves, bound to the
/// device's records once the session has them.
#[must_use]
pub fn chosen_table() -> Arc<ChosenTable> {
    static TABLE: OnceLock<Arc<ChosenTable>> = OnceLock::new();
    Arc::clone(TABLE.get_or_init(|| Arc::new(ChosenTable::new())))
}

/// Keep the shared table as the device's record `store` holds.
pub fn bind_store(store: Arc<dyn Store>) {
    chosen_table().bind(store);
}

#[cfg(test)]
mod tests {

    use super::*;

    fn key() -> AppKey {
        AppKey::new("5ba25f73-87c5-447f-a5a6-880dc4249a81", "so.tilo.totp").unwrap()
    }

    /// A store kept in this process, as the device's record keeps it.
    #[derive(Default)]
    struct Held(Mutex<Vec<Kept>>);

    impl Store for Held {
        fn load(&self) -> Vec<Kept> {
            self.0.lock().unwrap().clone()
        }

        fn keep(&self, kept: Vec<Kept>) {
            *self.0.lock().unwrap() = kept;
        }
    }

    fn wait_for(table: &ChosenTable, key: &AppKey, tokens: usize) {
        tilo_test_env::wait_until("the kept table is read", || {
            table.tokens(key).len() == tokens
        });
    }

    #[test]
    fn keys_carry_only_names_one_path_component_can_hold() {
        assert!(AppKey::new("workspace-1", "so.tilo.files").is_some());
        for (workspace, app) in [
            ("", "so.tilo.files"),
            ("../x", "so.tilo.files"),
            ("workspace", ".."),
            ("workspace", "a/b"),
            ("workspace", ".hidden"),
        ] {
            assert!(
                AppKey::new(workspace, app).is_none(),
                "{workspace:?} {app:?}"
            );
        }
    }

    /// The workspace's tree as this device mounts it, for tests: its layout root and its
    /// projection folder.
    fn mounts(dir: &Path) -> Mounts {
        let id = "5ba25f73-87c5-447f-a5a6-880dc4249a81";
        let layout = dir.join("mount");
        let projected = layout.join(".workspaces").join(id);
        Mounts {
            projected: vec![(id.to_owned(), projected)],
            layout: vec![layout],
        }
    }

    /// A choice reached in a workspace's tree is named by its path there — the node's one address
    /// in the workspace — in both forms the mount shows it in, and a file outside any workspace by
    /// its host path.
    #[test]
    fn a_choice_in_a_workspace_tree_is_named_by_its_path_there() {
        let dir = tempfile::tempdir().unwrap();
        let id = "5ba25f73-87c5-447f-a5a6-880dc4249a81";
        let tree = dir.path().join("mount/.workspaces").join(id).join("Plans");
        std::fs::create_dir_all(&tree).unwrap();
        let plan = tree.join("trip.md");
        std::fs::write(&plan, b"# Trip").unwrap();
        let table = ChosenTable::new();
        table.set_mounts(mounts(dir.path()));
        let chosen = table.grant(&key(), &plan, Kind::Read).unwrap();
        assert_eq!(chosen.on, id);
        assert_eq!(chosen.node, "Plans/trip.md");

        // The same node as the mount projects it at the workspace's own folder.
        let projected = dir.path().join("shown/Plans");
        std::fs::create_dir_all(&projected).unwrap();
        let pinned = projected.join("trip.md");
        std::fs::write(&pinned, b"# Trip").unwrap();
        let table = ChosenTable::new();
        table.set_mounts(Mounts {
            projected: vec![(id.to_owned(), dir.path().join("shown"))],
            layout: Vec::new(),
        });
        let shown = table.grant(&key(), &pinned, Kind::Read).unwrap();
        assert_eq!(shown.on, id, "the projection form names the same node");
        assert_eq!(shown.node, "Plans/trip.md");

        // The same tree seen from a root that stands at the mount itself.
        let table = ChosenTable::new();
        table.set_mounts(Mounts {
            projected: vec![(id.to_owned(), dir.path().join("mount"))],
            layout: Vec::new(),
        });
        let mounted = table.grant(&key(), &plan, Kind::Read).unwrap();
        assert_eq!(mounted.node, "Plans/trip.md");

        let outside = dir.path().join("notes.txt");
        std::fs::write(&outside, b"hi").unwrap();
        let beside = table.grant(&key(), &outside, Kind::Read).unwrap();
        assert!(
            beside.on.is_empty(),
            "a file outside any workspace has no tree"
        );
        assert!(beside.node.is_empty());
        assert_eq!(beside.host, outside.canonicalize().unwrap());
    }

    /// A folder that happens to carry a `.workspaces/<id>` in its path, outside every mount root,
    /// is no workspace's tree; neither is a folder under a root whose id names no workspace the
    /// mounts list. Both stay host-only.
    #[test]
    fn a_look_alike_workspaces_folder_outside_the_mounts_is_no_tree() {
        let dir = tempfile::tempdir().unwrap();
        let id = "5ba25f73-87c5-447f-a5a6-880dc4249a81";
        let look_alike = dir.path().join("Documents/.workspaces").join(id);
        std::fs::create_dir_all(&look_alike).unwrap();
        let file = look_alike.join("notes.md");
        std::fs::write(&file, b"mine").unwrap();
        let table = ChosenTable::new();
        table.set_mounts(mounts(dir.path()));
        let chosen = table.grant(&key(), &file, Kind::Read).unwrap();
        assert!(
            chosen.on.is_empty(),
            "a folder the person made is no workspace: {chosen:?}"
        );
        assert!(chosen.node.is_empty());

        // Under a real layout root, but for a workspace these mounts do not list: its id is
        // uuid-shaped and still names no tree.
        let unlisted = dir
            .path()
            .join("mount/.workspaces/00000000-0000-0000-0000-000000000000");
        std::fs::create_dir_all(&unlisted).unwrap();
        let stranger = unlisted.join("notes.md");
        std::fs::write(&stranger, b"not mine").unwrap();
        let chosen = table.grant(&key(), &stranger, Kind::Read).unwrap();
        assert!(
            chosen.on.is_empty(),
            "an id no mount lists is no workspace: {chosen:?}"
        );
        assert!(chosen.node.is_empty());
    }

    /// A path that climbs out of a mount root names no node: the steps are never read out of it.
    #[test]
    fn a_path_that_climbs_is_no_node() {
        let dir = tempfile::tempdir().unwrap();
        let id = "5ba25f73-87c5-447f-a5a6-880dc4249a81";
        let tree = dir.path().join("mount/.workspaces").join(id).join("Plans");
        std::fs::create_dir_all(&tree).unwrap();
        let plan = tree.join("trip.md");
        std::fs::write(&plan, b"# Trip").unwrap();
        let climbing = dir
            .path()
            .join("mount/.workspaces")
            .join(id)
            .join("Plans/../../elsewhere");
        std::fs::create_dir_all(&climbing).unwrap();
        let file = climbing.join("x.md");
        std::fs::write(&file, b"x").unwrap();
        let table = ChosenTable::new();
        table.set_mounts(mounts(dir.path()));
        let chosen = table.grant(&key(), &file, Kind::Read).unwrap();
        assert!(
            chosen.on.is_empty() && chosen.node.is_empty(),
            "climbing out of a root is no node: {chosen:?}"
        );
    }

    /// A record kept before a choice named its node by its workspace path holds only the host
    /// path: the table reads the address out of it once, and keeps the record with it.
    #[test]
    fn a_record_kept_by_its_host_path_reads_its_workspace_address_once() {
        let dir = tempfile::tempdir().unwrap();
        let id = "5ba25f73-87c5-447f-a5a6-880dc4249a81";
        let tree = dir.path().join("mount/.workspaces").join(id);
        std::fs::create_dir_all(&tree).unwrap();
        let plan = tree.join("trip.md");
        std::fs::write(&plan, b"# Trip").unwrap();
        let app = key();
        let store = Arc::new(Held(Mutex::new(vec![Kept {
            workspace: app.workspace().to_owned(),
            app: app.app().to_owned(),
            kind: "read".to_owned(),
            host: plan.canonicalize().unwrap(),
            on: String::new(),
            node: String::new(),
        }])));
        let table = ChosenTable::new();
        table.set_mounts(mounts(dir.path()));
        table.bind(store.clone());
        wait_for(&table, &key(), 1);
        let held = store.0.lock().unwrap().clone();
        assert_eq!(held[0].on, id);
        assert_eq!(
            held[0].node, "trip.md",
            "the record is kept with the address"
        );
        assert_eq!(
            table.entries(&key())[0].node,
            "trip.md",
            "the table names the node by its path in the tree"
        );
    }

    #[test]
    fn a_choice_answers_a_stable_reference_in_the_chosen_root() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("report.pdf");
        std::fs::write(&file, b"pdf").unwrap();
        let table = ChosenTable::new();
        let chosen = table.grant(&key(), &file, Kind::Read).unwrap();
        assert_eq!(
            table.grant(&key(), &file, Kind::Read).unwrap().reference,
            chosen.reference
        );
        assert_eq!(table.entries(&key())[0].reference, chosen.reference);
        assert!(chosen.reference.starts_with(CHOSEN_ROOT));
        assert_eq!(chosen.name, "report.pdf");
        assert_eq!(
            table.looked_up(&key(), &chosen.reference).unwrap().host,
            file.canonicalize().unwrap()
        );
        let other = AppKey::new("other-workspace", "so.tilo.totp").unwrap();
        assert!(table.looked_up(&other, &chosen.reference).is_none());
        assert_ne!(
            table.grant(&other, &file, Kind::Read).unwrap().reference,
            chosen.reference
        );
        assert!(
            table
                .looked_up(
                    &key(),
                    Path::new("/run/tilo/chosen/records/nope/report.pdf")
                )
                .is_none()
        );
    }

    #[test]
    fn an_edited_document_is_kept_to_be_written_back_over_itself() {
        let dir = tempfile::tempdir().unwrap();
        let document = dir.path().join("Letter.docx");
        std::fs::write(&document, b"draft").unwrap();
        let table = ChosenTable::new();
        let chosen = table.grant(&key(), &document, Kind::Edit).unwrap();
        assert_eq!(
            chosen.save_sibling,
            Some(std::ffi::OsString::from(".Letter.docx.tilo-save")),
            "an edited document is replaced whole, as a save writes"
        );
        assert!(Kind::Edit.writes());
        let reopened = table.looked_up(&key(), &chosen.reference).unwrap();
        assert_eq!(reopened.kind, Kind::Edit);
        assert_eq!(reopened.host, document.canonicalize().unwrap());
    }

    #[test]
    fn a_kept_table_reopens_a_choice_where_it_was_and_forgets_what_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        let kept = dir.path().join("kept.pdf");
        let gone = dir.path().join("gone.pdf");
        std::fs::write(&kept, b"kept").unwrap();
        std::fs::write(&gone, b"gone").unwrap();
        let store = Arc::new(Held::default());
        let table = ChosenTable::new();
        table.bind(store.clone());
        let reference = table.grant(&key(), &kept, Kind::Read).unwrap().reference;
        table.grant(&key(), &gone, Kind::Read).unwrap();
        std::fs::remove_file(&gone).unwrap();

        let next = ChosenTable::new();
        next.bind(store);
        wait_for(&next, &key(), 1);
        assert!(
            next.looked_up(&key(), &reference).is_some(),
            "what was kept is served once the record is read"
        );
    }

    #[test]
    fn recent_lists_choices_newest_first_and_keeps_the_order() {
        let dir = tempfile::tempdir().unwrap();
        let [a, b, c] = ["a.txt", "b.txt", "c.txt"].map(|name| {
            let path = dir.path().join(name);
            std::fs::write(&path, name).unwrap();
            path.canonicalize().unwrap()
        });
        let table = ChosenTable::new();
        for path in [&a, &b, &c, &a] {
            table.grant(&key(), path, Kind::Read).unwrap();
        }
        assert_eq!(
            table.chosen(&key()),
            [a, c, b],
            "choosing again makes it the newest"
        );
        let other = AppKey::new("other-workspace", "so.tilo.totp").unwrap();
        assert!(table.chosen(&other).is_empty(), "each app has its own");
    }

    #[test]
    fn a_choice_must_be_what_the_chooser_asked_for() {
        let dir = tempfile::tempdir().unwrap();
        let table = ChosenTable::new();
        assert!(matches!(
            table.grant(&key(), dir.path(), Kind::Read),
            Err(GrantError::NotThatKind)
        ));
        let file = dir.path().join("a.txt");
        std::fs::write(&file, b"a").unwrap();
        assert!(matches!(
            table.grant(&key(), &file, Kind::Folder { write: false }),
            Err(GrantError::NotThatKind)
        ));
        assert!(
            table
                .grant(&key(), &dir.path().join("new.txt"), Kind::Save)
                .is_ok()
        );
        assert!(matches!(
            table.grant(&key(), &dir.path().join("missing.txt"), Kind::Read),
            Err(GrantError::Io(_))
        ));
    }
}
