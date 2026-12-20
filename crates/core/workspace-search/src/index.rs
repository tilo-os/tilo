//! The device's persistent search index of what apps hold.
//!
//! A running app publishes its search entries over its certified broker
//! route ([`tilo_resource::search_index`]): per app, workspace and record,
//! keyed by the stable resource id a hit opens. The device's daemon keeps the
//! one index: it applies each change as it arrives, and what the records the
//! device holds say ([`super::records`]), and keeps the entries after the app
//! closes, so the app's content is findable whether or not it runs, by every
//! caller the daemon answers `search#find` for ([`super::IndexSearch`]).
//!
//! It is derived state: every entry is the app's own to publish again, and
//! the files here may be deleted and rebuilt. Nothing here ever changes an
//! app's records or ids.
//!
//! Secret-bearing entries (a vault's logins) are kept as metadata only (a
//! name, a username, a site) and are found only while their app last said
//! its secrets are unlocked. A locked app cannot list what it holds, so a
//! publication made while locked never drops its secret entries: being
//! locked is not deleting.
//!
//! On disk, under the daemon's state, each key (app, workspace, record) is one
//! private file rewritten when that key changes, and the apps' last lock
//! reports are another.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use tilo_lock::MutexRecover as _;
use tilo_resource::search_index::{IndexDelta, IndexEntry, MAX_ENTRIES};

/// Where one app's entries were published from: its app id, the workspace
/// workspace and the record, a window's record for every window of the
/// app playing the same roles ([`record_slot`]).
#[derive(
    Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct IndexKey {
    pub app: String,
    pub workspace: String,
    pub record: String,
}

impl IndexKey {
    /// The key an app's publication from `record` in `workspace` fills.
    pub fn new(app: &str, workspace: &str, record: &str) -> Self {
        Self {
            app: app.to_owned(),
            workspace: workspace.to_owned(),
            record: record_slot(record),
        }
    }
}

/// The key a record's entries are kept under. A window's own record
/// (`tab:<id>`, or one derived from it) names the window, not anything the
/// person keeps: every window of an app in a workspace publishes the same
/// entries, so all of them fill one key (`tab:*`) instead of one per
/// window ever opened.
pub fn record_slot(document_id: &str) -> String {
    let mut rest = document_id;
    while let Some(derived) = rest.strip_prefix("derived:") {
        match derived.split_once('@') {
            Some((_, after)) => rest = after,
            None => return document_id.to_owned(),
        }
    }
    match rest.strip_prefix("tab:") {
        Some(tab) if u64::from_str_radix(tab, 16).is_ok_and(|tab| tab != 0) => {
            let roles = document_id.strip_suffix(rest).unwrap_or_default();
            format!("{roles}tab:*")
        }
        _ => document_id.to_owned(),
    }
}

/// One entry and where it was published from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexedEntry {
    pub key: IndexKey,
    pub entry: IndexEntry,
    /// What each resource its text refers to is called now, by the entry
    /// that opens it in the same workspace: a renamed resource is found
    /// under its new name in every text that refers to it.
    pub referenced: Vec<String>,
}

/// What the index holds at one generation, split by whether a person may
/// find it now.
#[derive(Clone, Debug, Default)]
pub struct Contents {
    /// Entries a search finds.
    pub visible: Vec<IndexedEntry>,
    /// Secret-bearing entries of apps whose secrets are locked (or that
    /// never said they are unlocked): never shown, only matched to offer
    /// unlocking the app.
    pub locked: Vec<IndexedEntry>,
}

#[derive(Default)]
struct Inner {
    // While disk slots are being read, even an empty reset supersedes
    // the old file. Keep that tombstone only until the merge finishes.
    loading: bool,
    // Only during initial load. Group withdrawn resource IDs by publisher,
    // workspace and reader set, since their placement may still be on disk.
    withdrawn: BTreeMap<IndexKey, BTreeSet<String>>,
    sweep_when_loaded: Option<mpsc::Sender<()>>,
    // Placement keys only, grouped once during the existing disk merge.
    previous: BTreeMap<String, Vec<(String, String)>>,
    // A parked store read keeps its complete cache, but cannot answer searches.
    unavailable: BTreeSet<IndexKey>,
    entries_by_key: BTreeMap<IndexKey, BTreeMap<String, IndexEntry>>,
    /// Each app's last word on whether its secrets are unlocked.
    secrets: BTreeMap<String, bool>,
    /// The ids apps had before: a reference written under one names what
    /// the renamed app publishes.
    earlier: tilo_action_policy::EarlierIds,
}

impl Inner {
    fn available(&self) -> impl Iterator<Item = (&IndexKey, &BTreeMap<String, IndexEntry>)> {
        self.entries_by_key
            .iter()
            .filter(|(key, _)| !self.unavailable.contains(*key))
    }

    fn unlocked(&self, app: &str) -> bool {
        self.secrets.get(app).copied() == Some(true)
    }

    /// Each entry of `workspace` a person may find now that opens its
    /// resource, with its app. Asked for no caller, it holds no entry sealed
    /// to its readers ([`IndexEntry::readers`]).
    fn opening<'a>(
        &'a self,
        workspace: &'a str,
    ) -> impl Iterator<Item = (&'a str, &'a IndexEntry)> + 'a {
        self.available()
            .filter(move |(key, _)| key.workspace == workspace)
            .flat_map(move |(key, entries)| {
                let unlocked = self.unlocked(&key.app);
                entries
                    .values()
                    .filter(move |entry| {
                        entry.is_a_hit() && (!entry.secret || unlocked) && entry.readers.is_none()
                    })
                    .map(move |entry| (key.app.as_str(), entry))
            })
    }

    /// What every resource a person may find is called now, by the entry
    /// that opens it. A resource sealed to its readers names nothing here:
    /// another entry found by what it is called would tell its title to
    /// whoever finds that entry.
    fn titles(&self) -> Titles<'_> {
        let mut by_resource: HashMap<(&str, &str), Vec<(&str, &str)>> = HashMap::new();
        for (key, entries) in self.available() {
            let unlocked = self.unlocked(&key.app);
            for entry in entries.values() {
                if entry.is_a_hit() && (!entry.secret || unlocked) && entry.readers.is_none() {
                    by_resource
                        .entry((key.workspace.as_str(), entry.resource.as_str()))
                        .or_default()
                        .push((key.app.as_str(), entry.title.as_str()));
                }
            }
        }
        Titles {
            by_resource,
            earlier: &self.earlier,
        }
    }
}

/// What each resource is called now, by workspace workspace and resource id,
/// with the app that published it.
struct Titles<'a> {
    by_resource: HashMap<(&'a str, &'a str), Vec<(&'a str, &'a str)>>,
    /// The ids apps had before: a reference written under one names what
    /// the renamed app publishes.
    earlier: &'a tilo_action_policy::EarlierIds,
}

impl Titles<'_> {
    /// What the resource `reference` (a reference in rich text) names in
    /// `workspace` is called now.
    fn of(&self, workspace: &str, reference: &str) -> Option<&str> {
        let (app, resource) = referent(reference)?;
        let app = self.earlier.current(&app).to_owned();
        let resource = self.earlier.current_resource(&resource).unwrap_or(resource);
        self.by_resource
            .get(&(workspace, resource.as_str()))?
            .iter()
            .find(|(published_by, _)| names_app(&app, &resource, published_by))
            .map(|(_, title)| *title)
    }
}

/// The app and resource id a reference in rich text names, when it names
/// a resource rather than a person.
fn referent(reference: &str) -> Option<(String, String)> {
    match tilo_reference::Embed::of_mark(reference)? {
        tilo_reference::Embed::Resource(at) => Some((at.app, at.reference.id)),
        tilo_reference::Embed::Member(_) => None,
    }
}

/// Whether a reference to `resource` of `app` names an entry `published_by`
/// published: the same app, or the app a tilolang resource's id names
/// (`tl:<app>:…`), whose entries its runtime publishes.
fn names_app(app: &str, resource: &str, published_by: &str) -> bool {
    app == published_by
        || resource
            .strip_prefix("tl:")
            .and_then(|rest| rest.strip_prefix(app))
            .is_some_and(|rest| rest.starts_with(':'))
}

/// The device's persistent index of apps' search entries. Shared between
/// the broker, which hands it publications, the reader of the device's
/// records, and search, which reads it.
pub struct AppContentIndex {
    inner: Mutex<Inner>,
    /// Moves on every change a search could see.
    generation: AtomicU64,
    store: Option<Store>,
}

impl AppContentIndex {
    /// An index kept in memory only: tests, and hosts with no state
    /// directory.
    pub fn in_memory() -> Self {
        Self {
            inner: Mutex::new(Inner::default()),
            generation: AtomicU64::new(0),
            store: None,
        }
    }

    /// An index kept in `dir`, reading what an earlier session kept there
    /// on a worker thread: entries an app publishes before that read lands
    /// are newer than the files, and win.
    pub fn persistent(dir: PathBuf) -> Arc<Self> {
        let index = Arc::new(Self {
            inner: Mutex::new(Inner {
                loading: true,
                ..Inner::default()
            }),
            generation: AtomicU64::new(0),
            store: Store::open(dir.clone()),
        });
        let loading = Arc::clone(&index);
        let spawned = std::thread::Builder::new()
            .name("tilo-app-content-load".into())
            .spawn(move || loading.load(&dir));
        if let Err(error) = spawned {
            index.finish_load();
            tracing::warn!(%error, "could not read the app content search index");
        }
        index
    }

    /// Which build of the contents a search reads.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    /// The ids installed apps had before, as the catalogue says: what a
    /// reference written under one of them is called is looked up under
    /// the app's id now.
    pub fn set_earlier_ids(&self, ids: tilo_action_policy::EarlierIds) {
        self.inner.lock_recover().earlier = ids;
        self.generation.fetch_add(1, Ordering::AcqRel);
    }

    fn changed(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }

    /// Apply one change `app` published in `workspace` from `record`.
    pub fn publish(
        &self,
        workspace: &str,
        app: &str,
        record: &str,
        delta: &[u8],
    ) -> Result<(), String> {
        let delta = IndexDelta::decode(delta)?;
        self.apply(&IndexKey::new(app, workspace, record), delta);
        Ok(())
    }

    /// An owner read exhausted its retry. Use only the exact identity in
    /// current store publications, never an old placement to read or refill.
    pub(super) fn withdraw_content(
        &self,
        workspace: &str,
        app: &str,
        record: &str,
        published: Option<&BTreeSet<(String, String)>>,
    ) {
        let Some((kind, id)) = tilo_resource_store::content_resource(record) else {
            return;
        };
        let Some(readers) = collab_types::store_document_readers(record) else {
            return;
        };
        if id.is_empty()
            || kind
                .strip_prefix("tl.")
                .and_then(|name| name.rsplit_once('.'))
                .map(|(owner, _)| owner)
                != Some(app)
        {
            return;
        }
        let named = format!("tl:{app}:{id}");
        let mut inner = self.inner.lock_recover();
        if inner.loading {
            inner
                .withdrawn
                .entry(IndexKey::new(app, workspace, readers))
                .or_default()
                .insert(named.clone());
        }
        let mut changed = false;
        let first = IndexKey::new(app, workspace, "");
        for (key, rows) in inner.entries_by_key.range_mut(first..) {
            if key.workspace != workspace || key.app != app {
                break;
            }
            let target = if collab_types::placed_owner(&key.record).is_some() {
                if collab_types::store_document_readers(&key.record) != Some(readers) {
                    continue;
                }
                named.as_str()
            } else if published
                .is_some_and(|slots| slots.contains(&(key.app.clone(), key.record.clone())))
            {
                id
            } else {
                continue;
            };
            if rows.get(target).is_some_and(|row| row.resource == target) {
                rows.remove(target);
                changed = true;
            }
            let prefix = format!("{target}#");
            let anchors: Vec<_> = rows
                .range(prefix.clone()..)
                .take_while(|(key, _)| key.starts_with(&prefix))
                .filter(|(key, row)| **key == row.resource && row.owner.as_deref() == Some(target))
                .map(|(key, _)| key.clone())
                .collect();
            for anchor in anchors {
                rows.remove(&anchor);
                changed = true;
            }
        }
        if changed {
            self.changed();
        }
        drop(inner);
    }

    /// Withdraw a repeatedly unreadable store slot until its next full publication.
    /// A concurrent disk load may still bring that key in after this call.
    pub(super) fn withhold(&self, key: IndexKey) {
        let mut inner = self.inner.lock_recover();
        if (inner.loading || inner.entries_by_key.contains_key(&key))
            && inner.unavailable.insert(key)
        {
            self.changed();
        }
    }

    pub fn apply(&self, key: &IndexKey, delta: IndexDelta) {
        let writes = {
            let mut inner = self.inner.lock_recover();
            let mut secrets_moved = false;
            if let Some(unlocked) = delta.secrets_unlocked {
                secrets_moved = inner.secrets.insert(key.app.clone(), unlocked) != Some(unlocked);
            }
            // A locked app lists none of its secrets; that is not their
            // removal.
            let keeps_secrets = !inner.unlocked(&key.app);
            if delta.reset {
                inner.unavailable.remove(key);
            }
            let indexed = inner.entries_by_key.entry(key.clone()).or_default();
            if delta.reset {
                indexed.retain(|_, entry| keeps_secrets && entry.secret);
            }
            for gone in &delta.remove {
                if keeps_secrets && indexed.get(gone).is_some_and(|entry| entry.secret) {
                    continue;
                }
                indexed.remove(gone);
            }
            for entry in delta.upsert.into_iter().filter_map(IndexEntry::bounded) {
                if indexed.len() >= MAX_ENTRIES && !indexed.contains_key(&entry.key) {
                    continue;
                }
                indexed.insert(entry.key.clone(), entry);
            }
            let entries: Vec<IndexEntry> = indexed.values().cloned().collect();
            if entries.is_empty() && !inner.loading {
                inner.entries_by_key.remove(key);
            }
            let mut writes = vec![Write::key(key, &entries)];
            if secrets_moved {
                writes.push(Write::secrets(&inner.secrets));
            }
            writes
        };
        if let Some(store) = &self.store {
            store.write(writes);
        }
        self.changed();
    }

    /// Everything the index holds now, split by what a person may find.
    pub fn contents(&self) -> Contents {
        let inner = self.inner.lock_recover();
        let titles = inner.titles();
        let mut contents = Contents::default();
        for (key, entries) in inner.available() {
            let unlocked = inner.unlocked(&key.app);
            for entry in entries.values() {
                let indexed = IndexedEntry {
                    key: key.clone(),
                    entry: entry.clone(),
                    referenced: entry
                        .references
                        .iter()
                        .filter_map(|reference| titles.of(&key.workspace, reference))
                        .map(str::to_owned)
                        .collect(),
                };
                if entry.secret && !unlocked {
                    contents.locked.push(indexed);
                } else {
                    contents.visible.push(indexed);
                }
            }
        }
        drop(inner);
        contents
    }

    /// The title `workspace`'s apps published for the resource `resource`: the
    /// entry that opens it, as a search would find it.
    pub fn title(&self, workspace: &str, resource: &str) -> Option<String> {
        let inner = self.inner.lock_recover();
        inner
            .opening(workspace)
            .find(|(_, entry)| entry.resource == resource)
            .map(|(_, entry)| entry.title.clone())
    }

    /// Every resource `workspace`'s apps published an entry opening, with the
    /// app, once each.
    pub fn resources(&self, workspace: &str) -> Vec<(String, String)> {
        let inner = self.inner.lock_recover();
        let mut resources: Vec<(String, String)> = inner
            .opening(workspace)
            .map(|(app, entry)| (app.to_owned(), entry.resource.clone()))
            .collect();
        drop(inner);
        resources.sort();
        resources.dedup();
        resources
    }

    /// Every resource `workspace`'s apps published an entry opening, with the
    /// app and the title that entry gives it, once each: what a person picks
    /// an existing resource from.
    pub fn titled(&self, workspace: &str) -> Vec<(String, String, String)> {
        let inner = self.inner.lock_recover();
        let mut titled: Vec<(String, String, String)> = inner
            .opening(workspace)
            .map(|(app, entry)| (app.to_owned(), entry.resource.clone(), entry.title.clone()))
            .collect();
        drop(inner);
        titled.sort();
        titled.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);
        titled
    }

    /// The entries of `workspace` whose text refers to the resource `resource`
    /// of `app` (its backlinks), in any app: what refers to it, wherever
    /// it was written.
    pub fn backlinks(&self, workspace: &str, app: &str, resource: &str) -> Vec<IndexedEntry> {
        let inner = self.inner.lock_recover();
        let titles = inner.titles();
        let mut out = Vec::new();
        for (key, entries) in inner
            .available()
            .filter(|(key, _)| key.workspace == workspace)
        {
            let unlocked = inner.unlocked(&key.app);
            // Asked for no caller: an entry sealed to its readers is none of these.
            for entry in entries
                .values()
                .filter(|entry| (!entry.secret || unlocked) && entry.readers.is_none())
            {
                let refers = entry.references.iter().any(|reference| {
                    referent(reference).is_some_and(|(to_app, to)| {
                        to == resource && (to_app == app || names_app(&to_app, &to, app))
                    })
                });
                if refers {
                    out.push(IndexedEntry {
                        key: key.clone(),
                        entry: entry.clone(),
                        referenced: entry
                            .references
                            .iter()
                            .filter_map(|reference| titles.of(workspace, reference))
                            .map(str::to_owned)
                            .collect(),
                    });
                }
            }
        }
        drop(titles);
        drop(inner);
        out
    }

    /// Whether `app` last said its secrets are unlocked.
    pub fn secrets_unlocked(&self, app: &str) -> bool {
        self.inner.lock_recover().unlocked(app)
    }

    #[cfg(test)]
    pub(super) fn seed_slot(dir: &Path, key: &IndexKey, entry: IndexEntry) -> PathBuf {
        let write = Write::key(key, &[entry]);
        store_file(dir, &write.file, write.bytes.as_deref()).unwrap();
        dir.join(write.file)
    }

    // The writer coalesces files within a batch in arbitrary order. Once the
    // marker exists, its removal must run in a later batch. This touches no
    // search slot, sends no record notice and cannot wake the index worker.
    #[cfg(test)]
    pub(super) fn drain_test_writes(&self, dir: &Path) {
        let store = self.store.as_ref().expect("persistent fixture");
        let file = "writer-barrier";
        let marker = dir.join(file);
        assert!(!marker.exists());
        for bytes in [Some(Vec::new()), None] {
            let present = bytes.is_some();
            store.write(vec![Write {
                file: file.to_owned(),
                bytes,
            }]);
            tilo_test_env::wait_until("cache writer barrier", || marker.exists() == present);
        }
    }

    /// Subscribe under the merge lock so the worker cannot miss completion.
    /// Writes and foreground queries need not wait for the initial sweep.
    pub(super) fn ready_for_sweep(&self, wake: &mpsc::Sender<()>) -> bool {
        let mut inner = self.inner.lock_recover();
        if inner.loading {
            inner.sweep_when_loaded = Some(wake.clone());
            drop(inner);
            return false;
        }
        true
    }

    pub(super) fn previous_placements(&self, workspace: &str) -> Vec<(String, String)> {
        self.inner
            .lock_recover()
            .previous
            .remove(workspace)
            .unwrap_or_default()
    }

    fn finish_load(&self) {
        let mut inner = self.inner.lock_recover();
        inner.loading = false;
        inner.withdrawn.clear();
        if let Some(wake) = inner.sweep_when_loaded.take() {
            let _ = wake.send(());
        }
        inner.entries_by_key.retain(|_, rows| !rows.is_empty());
        let Inner {
            entries_by_key,
            unavailable,
            ..
        } = &mut *inner;
        unavailable.retain(|key| entries_by_key.contains_key(key));
        drop(inner);
    }

    /// Take in what an earlier session kept in `dir`, under what this one
    /// already holds.
    fn load(&self, dir: &Path) {
        let Ok(files) = std::fs::read_dir(dir) else {
            self.finish_load();
            return;
        };
        let mut entries_by_key = Vec::new();
        let mut secrets = BTreeMap::new();
        for file in files.flatten() {
            let path = file.path();
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            if path.file_name().and_then(|name| name.to_str()) == Some(SECRETS_FILE) {
                match serde_json::from_slice::<BTreeMap<String, bool>>(&bytes) {
                    Ok(read) => secrets = read,
                    Err(error) => tracing::warn!(%error, "unreadable app lock reports"),
                }
                continue;
            }
            if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
                continue;
            }
            // Check the slot form before materialising entries so retired slots (such as per-chunk
            // files.tree duplicates from form 1) are deleted without allocating their entries.
            match serde_json::from_slice::<SlotHeader>(&bytes) {
                Ok(header) if header.form < SLOT_FORM => {
                    let _ = std::fs::remove_file(&path);
                    continue;
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(%error, path = %path.display(), "unreadable app content key");
                    continue;
                }
            }
            match serde_json::from_slice::<StoredSlot>(&bytes) {
                Ok(stored) => entries_by_key.push(stored),
                Err(error) => {
                    tracing::warn!(%error, path = %path.display(), "unreadable app content key");
                }
            }
        }
        {
            let mut inner = self.inner.lock_recover();
            for (app, unlocked) in secrets {
                inner.secrets.entry(app).or_insert(unlocked);
            }
            for stored in entries_by_key {
                let placement = collab_types::placed_owner(&stored.key.record).is_some();
                let mut entries: BTreeMap<String, IndexEntry> = stored
                    .entries
                    .into_iter()
                    // Old store projections included packages imported to read
                    // references. Never revive their copies on restart. Window
                    // publications and explicit cross-app actions are independent.
                    .filter(|entry| !placement || !imported_from(entry, &stored.key.app))
                    .filter_map(IndexEntry::bounded)
                    .take(MAX_ENTRIES)
                    .map(|entry| (entry.key.clone(), entry))
                    .collect();
                if !entries.is_empty() {
                    if placement
                        && !collab_types::stays_on_device(&stored.key.record)
                        && !inner.entries_by_key.contains_key(&stored.key)
                    {
                        let key = &stored.key;
                        inner
                            .previous
                            .entry(key.workspace.clone())
                            .or_default()
                            .push((key.app.clone(), key.record.clone()));
                    }
                    // Keep the placement for authoritative reconciliation even
                    // when its last cached row was withdrawn. Never filter a live reset.
                    if placement
                        && !inner.withdrawn.is_empty()
                        && let Some(readers) =
                            collab_types::store_document_readers(&stored.key.record)
                        && let Some(ids) = inner.withdrawn.get(&IndexKey::new(
                            &stored.key.app,
                            &stored.key.workspace,
                            readers,
                        ))
                    {
                        entries.retain(|key, row| {
                            key != &row.resource
                                || !(ids.contains(key)
                                    || row.owner.as_deref().is_some_and(|owner| {
                                        ids.contains(owner)
                                            && key
                                                .strip_prefix(owner)
                                                .is_some_and(|tail| tail.starts_with('#'))
                                    }))
                        });
                    }
                    inner.entries_by_key.entry(stored.key).or_insert(entries);
                }
            }
        }
        self.finish_load();
        self.changed();
    }
}

fn imported_from(entry: &IndexEntry, publisher: &str) -> bool {
    let Some((owner, _)) = entry
        .resource
        .strip_prefix("tl:")
        .and_then(|s| s.split_once(':'))
    else {
        return false;
    };
    owner != publisher
        && entry.key == entry.resource
        && entry.opens_its_resource()
        && entry.action.as_ref().is_some_and(|action| {
            action.app.is_none()
                && action.arguments.is_empty()
                && action
                    .resource
                    .strip_prefix("tl:")
                    .and_then(|s| s.split_once(':'))
                    .is_some_and(|(app, _)| app == owner)
        })
}

/// The file the apps' lock reports are kept in.
const SECRETS_FILE: &str = "secrets.json";

/// The form `entries_by_key` are kept in:
/// - 1: apps publish the text of rich text as the person reads it.
/// - 2: chunked store documents (such as `files.tree` chunks) collapse into one slot; form-1
///   files are removed on load so per-chunk duplicates do not stay pinned in memory.
const SLOT_FORM: u32 = 2;

/// Only the form version of a [`StoredSlot`], read before deserialising its entries.
#[derive(serde::Deserialize)]
struct SlotHeader {
    #[serde(default)]
    form: u32,
}

/// One key as kept on disk.
#[derive(serde::Serialize, serde::Deserialize)]
struct StoredSlot {
    key: IndexKey,
    entries: Vec<IndexEntry>,
    /// The form it was kept in ([`SLOT_FORM`]); 0 before forms were written.
    #[serde(default)]
    form: u32,
}

/// One file to replace, or to remove (`None`).
struct Write {
    file: String,
    bytes: Option<Vec<u8>>,
}

impl Write {
    fn key(key: &IndexKey, entries: &[IndexEntry]) -> Self {
        let file = format!("{:016x}.json", fnv1a(key));
        let bytes = (!entries.is_empty())
            .then(|| {
                serde_json::to_vec(&StoredSlot {
                    key: key.clone(),
                    entries: entries.to_vec(),
                    form: SLOT_FORM,
                })
                .ok()
            })
            .flatten();
        Self { file, bytes }
    }

    fn secrets(secrets: &BTreeMap<String, bool>) -> Self {
        Self {
            file: SECRETS_FILE.into(),
            bytes: serde_json::to_vec(secrets).ok(),
        }
    }
}

/// A stable name for a key's file: FNV-1a over its key, the same in every
/// build (the standard hasher promises no such thing).
fn fnv1a(key: &IndexKey) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in [&key.app, &key.workspace, &key.record] {
        for byte in part.bytes().chain(std::iter::once(0x1f)) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    hash
}

/// The files, written on a thread of their own: a publication never waits
/// on the disk. Consecutive writes of one file keep only the newest.
struct Store {
    sender: mpsc::Sender<Vec<Write>>,
}

impl Store {
    fn open(dir: PathBuf) -> Option<Self> {
        let (sender, receiver) = mpsc::channel::<Vec<Write>>();
        let spawned = std::thread::Builder::new()
            .name("tilo-app-content-store".into())
            .spawn(move || {
                while let Ok(first) = receiver.recv() {
                    let mut pending: HashMap<String, Option<Vec<u8>>> = HashMap::new();
                    for write in first.into_iter().chain(receiver.try_iter().flatten()) {
                        pending.insert(write.file, write.bytes);
                    }
                    for (file, bytes) in pending {
                        if let Err(error) = store_file(&dir, &file, bytes.as_deref()) {
                            tracing::warn!(%error, file, "could not keep the app content search index");
                        }
                    }
                }
            });
        match spawned {
            Ok(_) => Some(Self { sender }),
            Err(error) => {
                tracing::warn!(%error, "app content search index kept in memory only");
                None
            }
        }
    }

    fn write(&self, writes: Vec<Write>) {
        let _ = self.sender.send(writes);
    }
}

/// Replace `file` in `dir` with `bytes` in one step, private to the person;
/// remove it for `None`.
fn store_file(dir: &Path, file: &str, bytes: Option<&[u8]>) -> std::io::Result<()> {
    use std::io::Write as _;
    let path = dir.join(file);
    let Some(bytes) = bytes else {
        return match std::fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    };
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    // The file is written beside its name, private to its owner from the start, and takes the
    // name in one step: a reader sees the old entries or the new, never half of them.
    let temporary = dir.join(format!(".{file}.{}", std::process::id()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut written = options.open(&temporary)?;
    written.write_all(bytes)?;
    written.sync_all()?;
    std::fs::rename(&temporary, &path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_resource::search_index::{IndexAction, IndexWeight};

    const WORKSPACE: &str = "6f1c3c43-2a59-4d36-9d0e-0b6a3b1f7e21";

    fn entry(key: &str, title: &str) -> IndexEntry {
        IndexEntry {
            key: key.into(),
            resource: key.into(),
            action: None,
            title: title.into(),
            subtitle: None,
            group: None,
            icon: None,
            boost: 0,
            fields: Vec::new(),
            secret: false,
            references: Vec::new(),
            ..IndexEntry::default()
        }
    }

    fn titles(entries: &[IndexedEntry]) -> Vec<&str> {
        entries
            .iter()
            .map(|indexed| indexed.entry.title.as_str())
            .collect()
    }

    #[test]
    fn a_loaded_content_hit_is_withdrawn_only_in_its_original_placement_scope() {
        let index = AppContentIndex::in_memory();
        let app = "so.tilo.notes";
        let slot = IndexKey::new(app, WORKSPACE, "*/root-book#0");
        let target = "tl:so.tilo.notes:7";
        let body = tilo_resource_store::content_id("*", "tl.so.tilo.notes.Note", "7");
        let anchor = IndexEntry {
            owner: Some(target.into()),
            ..entry("tl:so.tilo.notes:7#olsyp3aw.1", "Old paragraph")
        };
        let neighbor = entry("tl:so.tilo.notes:70", "Neighbor");
        let others = [
            IndexKey::new(app, "other", "*/root-book#0"),
            IndexKey::new("so.tilo.tasks", WORKSPACE, "*/root-book#0"),
            IndexKey::new(app, WORKSPACE, "0123456789abcdef/root-book#0"),
            IndexKey::new(app, WORKSPACE, "window"),
        ];
        let reset = |key: &IndexKey, upsert| {
            index.apply(
                key,
                IndexDelta {
                    reset: true,
                    upsert,
                    ..IndexDelta::default()
                },
            );
        };
        for key in &others {
            reset(key, vec![entry(target, "Independent")]);
        }
        reset(&slot, vec![entry(target, "Old"), anchor, neighbor.clone()]);
        // Before the worker has published anything this session.
        index.withdraw_content(WORKSPACE, app, &body, None);
        let generation = index.generation();
        index.withdraw_content(WORKSPACE, app, &body, None);
        assert_eq!(index.generation(), generation);
        {
            let inner = index.inner.lock_recover();
            let rows = &inner.entries_by_key[&slot];
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[&neighbor.key].title, "Neighbor");
            for key in &others {
                assert_eq!(inner.entries_by_key[key][target].title, "Independent");
            }
            drop(inner);
        }
        reset(&slot, vec![entry(target, "Relabelled"), neighbor]);
        assert_eq!(
            index.inner.lock_recover().entries_by_key[&slot][target].title,
            "Relabelled"
        );
        reset(&slot, vec![]);
        assert!(
            !index
                .inner
                .lock_recover()
                .entries_by_key
                .contains_key(&slot)
        );
    }

    #[test]
    fn a_withdrawn_record_stays_out_of_a_late_merge() {
        let dir = tempfile::tempdir().unwrap();
        let app = "so.tilo.notes";
        let key = IndexKey::new(app, WORKSPACE, "*/root-book#0");
        let replacement = IndexKey::new(app, WORKSPACE, "0123456789abcdef/root-book#1");
        let target = "tl:so.tilo.notes:7";
        let body = tilo_resource_store::content_id("*", "tl.so.tilo.notes.Note", "7");
        let neighbor = entry("tl:so.tilo.notes:70", "Neighbor");
        let paragraph = IndexEntry {
            owner: Some(target.into()),
            ..entry("tl:so.tilo.notes:7#olsyp3aw.1", "Retired")
        };
        let old = Write::key(&key, &[paragraph, neighbor.clone()]);
        std::fs::write(dir.path().join(old.file), old.bytes.unwrap()).unwrap();
        for late in [false, true] {
            let index = AppContentIndex::in_memory();
            index.inner.lock_recover().loading = true;
            if !late {
                index.load(dir.path());
            }
            index.withdraw_content(WORKSPACE, app, &body, None);
            let reset = |slot: &IndexKey, upsert| {
                index.apply(
                    slot,
                    IndexDelta {
                        reset: true,
                        upsert,
                        ..IndexDelta::default()
                    },
                );
            };
            reset(&replacement, vec![entry(target, "Replacement")]);
            if late {
                index.load(dir.path());
            }
            let visible = || {
                let mut names = index
                    .contents()
                    .visible
                    .into_iter()
                    .map(|row| row.entry.title)
                    .collect::<Vec<_>>();
                names.sort();
                names
            };
            assert!(index.inner.lock_recover().withdrawn.is_empty());
            assert_eq!(visible(), ["Neighbor", "Replacement"]);
            reset(&replacement, vec![]);
            reset(&key, vec![neighbor.clone(), entry(target, "Current")]);
            assert_eq!(visible(), ["Current", "Neighbor"]);
            reset(&key, vec![neighbor.clone()]);
            assert_eq!(visible(), ["Neighbor"]);
        }
    }

    #[test]
    fn an_empty_reset_during_loading_wins_over_the_queued_file() {
        let dir = tempfile::tempdir().unwrap();
        let key = IndexKey::new("so.tilo.notes", WORKSPACE, "*/root-book#0");
        let old = Write::key(&key, &[entry("first", "Previous")]);
        std::fs::write(dir.path().join(old.file), old.bytes.unwrap()).unwrap();
        let index = AppContentIndex::in_memory();
        index.inner.lock_recover().loading = true;
        index.apply(
            &key,
            IndexDelta {
                reset: true,
                ..IndexDelta::default()
            },
        );
        let other = IndexKey::new("so.tilo.notes", WORKSPACE, "*/root-book#1");
        let old = Write::key(&other, &[entry("second", "Before editing")]);
        std::fs::write(dir.path().join(old.file), old.bytes.unwrap()).unwrap();
        index.apply(
            &other,
            IndexDelta {
                reset: true,
                upsert: vec![entry("second", "After editing")],
                ..IndexDelta::default()
            },
        );
        index.load(dir.path());
        assert_eq!(titles(&index.contents().visible), ["After editing"]);
        assert!(!index.inner.lock_recover().entries_by_key.contains_key(&key));
    }

    #[test]
    fn an_interrupted_slot_stays_unavailable_across_a_late_cache_merge() {
        let dir = tempfile::tempdir().unwrap();
        let app = "so.tilo.notes";
        let key = IndexKey::new(app, WORKSPACE, "*/root-book#0");
        let other = IndexKey::new(app, WORKSPACE, "*/root-book#1");
        let cached = AppContentIndex::seed_slot(dir.path(), &key, entry("first", "Obsolete"));
        AppContentIndex::seed_slot(dir.path(), &other, entry("second", "Neighbour"));
        for late in [true, false] {
            let index = AppContentIndex::in_memory();
            index.inner.lock_recover().loading = true;
            if late {
                index.withhold(key.clone());
            }
            index.load(dir.path());
            if !late {
                index.withhold(key.clone());
            }
            assert!(cached.exists());
            assert_eq!(titles(&index.contents().visible), ["Neighbour"]);
            assert_eq!(index.title(WORKSPACE, "first"), None);
            assert!(index.inner.lock_recover().entries_by_key.contains_key(&key));
            index.apply(
                &key,
                IndexDelta {
                    reset: true,
                    upsert: vec![entry("first", "Corrected")],
                    ..IndexDelta::default()
                },
            );
            assert_eq!(
                titles(&index.contents().visible),
                ["Corrected", "Neighbour"]
            );
        }
    }

    #[test]
    fn a_loaded_store_slot_does_not_revive_an_imported_paragraph() {
        let dir = tempfile::tempdir().unwrap();
        let app = "so.tilo.tasks";
        let old = "tl:so.tilo.notes:root-book/one#olsyp3aw.1";
        let task = entry("tl:so.tilo.tasks:root-list/two", "Collect patterns");
        let mut paragraph = entry(old, "Former width");
        paragraph.owner = Some("tl:so.tilo.notes:root-book/one".into());
        paragraph.action = Some(IndexAction {
            resource: "tl:so.tilo.notes:root-book".into(),
            action: "open".into(),
            ..IndexAction::default()
        });
        let mut current = paragraph.clone();
        current.title = "Current width".into();
        for (publisher, record, entries) in [
            (app, "*/root-book#0", vec![task, paragraph.clone()]),
            ("so.tilo.notes", "*/root-book#0", vec![current]),
            (app, "tab:1", vec![paragraph]),
        ] {
            let slot = StoredSlot {
                key: IndexKey::new(publisher, WORKSPACE, record),
                entries,
                form: 2,
            };
            let file = format!("{:016x}.json", fnv1a(&slot.key));
            std::fs::write(dir.path().join(file), serde_json::to_vec(&slot).unwrap()).unwrap();
        }
        let index = AppContentIndex::in_memory();
        index.load(dir.path());
        let rows = index.contents().visible;
        assert!(
            rows.iter()
                .any(|row| row.key.app == "so.tilo.notes" && row.entry.title == "Current width")
        );
        assert!(rows.iter().any(|row| row.entry.title == "Collect patterns"));
        assert!(
            rows.iter()
                .any(|row| row.key.record == "tab:*" && row.entry.resource == old)
        );
        assert!(!rows.iter().any(|row| row.key.app == app
            && row.key.record == "*/root-book#0"
            && row.entry.resource == old));
    }

    tilo_test_env::scenario! {
        fn the_content_index_keeps_what_apps_publish_and_their_secrets_locked;

        phase a_window_record_stands_for_every_window_of_its_roles;
        {
            assert_eq!(record_slot("tab:002a"), "tab:*");
            assert_eq!(
                record_slot("derived:default@tab:002a"),
                "derived:default@tab:*"
            );
            assert_eq!(record_slot("tab:0"), "tab:0");
            assert_eq!(record_slot("notes:7f3e"), "notes:7f3e");
            assert_eq!(
                IndexKey::new("so.tilo.notes", WORKSPACE, "tab:0001"),
                IndexKey::new("so.tilo.notes", WORKSPACE, "tab:00ff")
            );
        }

        phase a_resource_is_named_by_the_title_its_app_published_in_its_workspace;
        {
            let index = AppContentIndex::in_memory();
            index.apply(
                &IndexKey::new("so.tilo.tasks", WORKSPACE, ""),
                IndexDelta {
                    reset: true,
                    upsert: vec![entry("tasks.tracker/issues/1", "Prepare release notes")],
                    ..IndexDelta::default()
                },
            );
            assert_eq!(
                index.title(WORKSPACE, "tasks.tracker/issues/1").as_deref(),
                Some("Prepare release notes")
            );
            assert_eq!(
                index.title("another-workspace", "tasks.tracker/issues/1"),
                None
            );
            assert_eq!(index.title(WORKSPACE, "tasks.tracker/issues/2"), None);
        }

        phase each_resource_is_listed_once_by_its_title_in_its_workspace;
        {
            let index = AppContentIndex::in_memory();
            index.apply(
                &IndexKey::new("so.tilo.notes", WORKSPACE, ""),
                IndexDelta {
                    reset: true,
                    upsert: vec![
                        entry("notes.notebook/pages/a", "Plan"),
                        IndexEntry {
                            action: Some(IndexAction {
                                resource: "notes.notebook/pages/a".into(),
                                action: "delete".into(),
                                ..IndexAction::default()
                            }),
                            key: "notes.notebook/pages/a\u{1f}delete".into(),
                            ..entry("notes.notebook/pages/a", "Delete Plan")
                        },
                    ],
                    ..IndexDelta::default()
                },
            );
            index.apply(
                &IndexKey::new("so.tilo.notes", "another-workspace", ""),
                IndexDelta {
                    reset: true,
                    upsert: vec![entry("notes.notebook/pages/b", "Elsewhere")],
                    ..IndexDelta::default()
                },
            );
            assert_eq!(
                index.titled(WORKSPACE),
                [(
                    "so.tilo.notes".to_owned(),
                    "notes.notebook/pages/a".to_owned(),
                    "Plan".to_owned()
                )]
            );
        }

        phase publications_update_and_remove_entries_by_key;
        {
            let index = AppContentIndex::in_memory();
            let key = IndexKey::new("so.tilo.notes", WORKSPACE, "tab:0001");
            index.apply(
                &key,
                IndexDelta {
                    reset: true,
                    upsert: vec![entry("n1", "Groceries"), entry("n2", "Trip plan")],
                    ..IndexDelta::default()
                },
            );
            assert_eq!(
                titles(&index.contents().visible),
                ["Groceries", "Trip plan"]
            );

            let before = index.generation();
            index.apply(
                &key,
                IndexDelta {
                    upsert: vec![entry("n1", "Groceries for Sunday")],
                    remove: vec!["n2".into()],
                    ..IndexDelta::default()
                },
            );
            assert!(index.generation() > before, "a change moves the generation");
            assert_eq!(titles(&index.contents().visible), ["Groceries for Sunday"]);

            index.apply(
                &key,
                IndexDelta {
                    reset: true,
                    ..IndexDelta::default()
                },
            );
            assert!(
                index.contents().visible.is_empty(),
                "a reset to nothing empties the key"
            );
        }

        phase secrets_are_found_only_while_unlocked_and_a_locked_publication_keeps_them;
        {
            let index = AppContentIndex::in_memory();
            let key = IndexKey::new("so.tilo.passwords", WORKSPACE, "tab:0001");
            let login = IndexEntry {
                secret: true,
                fields: vec![("github.com".into(), IndexWeight::Identity)],
                ..entry("passwords.item:gh", "Work account")
            };
            index.apply(
                &key,
                IndexDelta {
                    reset: true,
                    upsert: vec![login],
                    secrets_unlocked: Some(true),
                    ..IndexDelta::default()
                },
            );
            assert_eq!(titles(&index.contents().visible), ["Work account"]);
            assert!(index.contents().locked.is_empty());

            // Locked, the vault lists nothing: the entry is hidden, not gone.
            index.apply(
                &key,
                IndexDelta {
                    reset: true,
                    secrets_unlocked: Some(false),
                    ..IndexDelta::default()
                },
            );
            assert!(index.contents().visible.is_empty());
            assert_eq!(titles(&index.contents().locked), ["Work account"]);

            index.apply(
                &key,
                IndexDelta {
                    secrets_unlocked: Some(true),
                    ..IndexDelta::default()
                },
            );
            assert_eq!(titles(&index.contents().visible), ["Work account"]);
        }

        phase an_app_that_never_said_unlocked_keeps_its_secrets_hidden;
        {
            let index = AppContentIndex::in_memory();
            index.apply(
                &IndexKey::new("so.tilo.passwords", WORKSPACE, "tab:0001"),
                IndexDelta {
                    reset: true,
                    upsert: vec![IndexEntry {
                        secret: true,
                        ..entry("passwords.item:gh", "GitHub")
                    }],
                    ..IndexDelta::default()
                },
            );
            assert!(index.contents().visible.is_empty());
            assert_eq!(titles(&index.contents().locked), ["GitHub"]);
        }

        phase the_index_survives_a_restart_from_its_files;
        {
            let dir = tempfile::tempdir().unwrap();
            let key = IndexKey::new("so.tilo.notes", WORKSPACE, "notes:main");
            {
                let index = AppContentIndex::persistent(dir.path().to_path_buf());
                index.apply(
                    &key,
                    IndexDelta {
                        reset: true,
                        upsert: vec![IndexEntry {
                            action: Some(IndexAction {
                                resource: "n1".into(),
                                action: "open".into(),
                                ..IndexAction::default()
                            }),
                            ..entry("n1", "Groceries")
                        }],
                        ..IndexDelta::default()
                    },
                );
            }
            // The writer thread keeps the file; wait for it the way a restart
            // would find it.
            let file = dir.path().join(format!("{:016x}.json", fnv1a(&key)));
            tilo_test_env::wait_until("the key to be kept", || file.exists());
            let reopened = AppContentIndex::in_memory();
            reopened.load(dir.path());
            assert_eq!(titles(&reopened.contents().visible), ["Groceries"]);
        }

        phase slots_kept_before_text_was_read_per_person_wait_for_their_app;
        {
            // An entry an app published before it read references for each person may hold the
            // title a reference was written with, which this person may not be allowed to read.
            let dir = tempfile::tempdir().unwrap();
            let key = IndexKey::new("so.tilo.tilolang", WORKSPACE, "");
            let old = serde_json::json!({
                "key": key,
                "entries": [entry("tl:so.tilo.lang.board:p1", "The notes are in Acquisition plan")],
            });
            let stale = dir.path().join(format!("{:016x}.json", fnv1a(&key)));
            std::fs::write(&stale, serde_json::to_vec(&old).unwrap()).unwrap();
            let form1_key = IndexKey::new(
                "so.tilo.file-explorer",
                WORKSPACE,
                "*/files.tree/derived:chunk.38@derived:files.tree@tab:0000000000000000~0",
            );
            let form1 = dir.path().join(format!("{:016x}.json", fnv1a(&form1_key)));
            std::fs::write(
                &form1,
                serde_json::to_vec(&serde_json::json!({
                    "key": form1_key,
                    "entries": [entry("file:a", "a")],
                    "form": 1,
                }))
                .unwrap(),
            )
            .unwrap();
            let reopened = AppContentIndex::in_memory();
            reopened.load(dir.path());
            assert!(reopened.contents().visible.is_empty());
            assert!(!stale.exists(), "form-0 file is removed on load");
            assert!(!form1.exists(), "form-1 file is removed on load");
            // What the app publishes now is kept and found again.
            reopened.apply(
                &key,
                IndexDelta {
                    reset: true,
                    upsert: vec![entry(
                        "tl:so.tilo.lang.board:p1",
                        "The notes are in Not shared with you",
                    )],
                    ..IndexDelta::default()
                },
            );
            assert_eq!(
                titles(&reopened.contents().visible),
                ["The notes are in Not shared with you"]
            );
        }
    }
}
