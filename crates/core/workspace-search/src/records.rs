//! The content of the workspaces' records, in the device's search index, without an app of theirs
//! running.
//!
//! A resource is what the workspace keeps; a window is one reading of it. What search finds is
//! therefore the resource's to answer: this reads every record a write lands in, asks the app whose
//! record it is what it holds ([`RecordReader`], the app's own binary in its record mode, which
//! links the model types the daemon does not), and publishes the answer to the same
//! [`AppContentIndex`] a running app publishes to. A device that never opened Chat still finds its
//! messages, a conversation or an agent, and one that deletes a message has it gone from search
//! with it.
//!
//! What is read is what this device's store holds ([`StoreReader`]): a workspace it does not
//! keep, a record whose keys are not here, and a record it may not read are all nothing to index
//! — the device's appetite decides, not a list of apps.
//!
//! A tilolang app keeps its resources in the workspace's resource store, which places them in
//! whichever of the app's documents it chooses. A write to one of them has that document's
//! resources read from the store, through the app's package on this device and as the device's
//! person reads them ([`StoreReader`]), and publishes the whole of the document's set in a slot
//! of its own: a document that changed replaces what search held of it rather than adding to
//! it, so a resource or a paragraph it no longer holds goes from search with the write. Notes,
//! Tasks and Chat are found on a device that never opened them, and what is deleted goes from
//! search with no window open either. A slot is a store document, which a caller who may read
//! that document passes, so an entry of a resource the store sealed to its readers (a direct
//! conversation, an unsent draft) names them, and search answers it to them alone
//! ([`IndexEntry::readers`]).
//!
//! Writes are batched per record, and the worker reads each record once per pass on its own
//! thread, so a burst of changes to one conversation costs one reading of it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, Weak};

use tilo_lock::MutexRecover as _;
use tilo_resource::search_index::{IndexEntry, IndexState, Publisher};

use super::{AppContentIndex, IndexKey};

/// The argument an app's binary is started with to read one of its records for search: it reads
/// the record on its input and answers its entries on its output.
pub const INDEX_FLAG: &str = "--index";

/// What an app answers search about one of its records: the app's own model types, read from the
/// document, as its window reads them.
pub trait RecordReader: Send + Sync + 'static {
    /// What `app`'s record `doc`, kept in `workspace`, holds for search.
    ///
    /// # Errors
    /// [`Unread::Stopped`] for a reader that was stopped before it answered, and
    /// [`Unread::Refused`] for a record the app cannot read.
    fn entries(&self, workspace: &str, app: &str, doc: &[u8]) -> Result<Vec<IndexEntry>, Unread>;
}

/// What the workspaces' stores hold, as search reads them: a tilolang app's resources, read
/// through its package as a window of the app publishes them, and an app's own records, whose
/// documents its own reader reads ([`RecordReader`]).
pub trait StoreReader: Send + Sync + 'static {
    /// The workspaces this device holds.
    fn workspaces(&self) -> Vec<String>;

    /// Every record of an app's own kind `workspace`'s store holds, by its app and id.
    ///
    /// # Errors
    /// The workspace is not held here.
    fn records(&self, workspace: &str) -> Result<Vec<(String, String)>, String>;

    /// The document `app`'s record `record` of `workspace` is, `None` while the store holds
    /// nothing of it.
    ///
    /// # Errors
    /// The record cannot be read now.
    fn record(&self, workspace: &str, app: &str, record: &str) -> Result<Option<Vec<u8>>, String>;

    /// Whether `app` keeps its resources in the workspace's store and is read here through a
    /// package of it this device installed or this build carries: a tilolang app.
    fn reads(&self, app: &str) -> bool;

    /// Every entry the store document `record` of `app` in `workspace` publishes now.
    ///
    /// # Errors
    /// The app's package does not load, or the store does not read now.
    fn entries(&self, workspace: &str, app: &str, record: &str) -> Result<Vec<IndexEntry>, String>;

    /// The store document whose search entries include this content, if separate.
    /// Resolved on the index worker, after the write has landed.
    /// An excluded change has no slot. An ordinary document owns itself.
    ///
    /// # Errors
    /// The workspace is unavailable. Keep the notice for a later pass.
    fn content_owner(
        &self,
        _workspace: &str,
        _app: &str,
        record: &str,
    ) -> Result<Option<String>, String> {
        Ok(Some(record.to_owned()))
    }

    /// The record whose reading answers for `app`'s `record`: the record itself, or the one
    /// document a record kept in parts reads whole (a workspace's files tree is one record per
    /// chunk, and its chunks are read as the tree).
    fn slot(&self, _app: &str, record: &str) -> String {
        record.to_owned()
    }
}

/// Why an app's reader did not say what a record of its holds.
#[derive(Debug)]
pub enum Unread {
    /// Whoever read it was stopped before it answered (the daemon stopping, the app closed for
    /// memory), so nothing is known of the record's content: not a record that holds nothing.
    Stopped(String),
    /// The app cannot read the record: it says why.
    Refused(String),
}

/// A record by its workspace, app and route.
type Record = (String, String, String);

/// The records whose content search offers, read from the records themselves.
pub struct RecordIndex {
    reader: Arc<dyn RecordReader>,
    /// What the tilolang apps' resources say, read from the workspace's store.
    stores: Arc<dyn StoreReader>,
    content: Arc<AppContentIndex>,
    /// The records to read, each once however often it changed.
    queued: Mutex<BTreeSet<Record>>,
    /// One more pass for an interrupted store read, even without another write.
    /// Keep only keys. The next pass resolves ownership and permissions afresh.
    retry: Mutex<BTreeSet<Record>>,
    /// The records whose keys were not here when they were read: read again on the next write
    /// to their workspace, which may be the keys arriving.
    sealed: Mutex<BTreeSet<Record>>,
    /// The apps whose entries this index published in one slot per app before it published one
    /// per document: their app-wide slot is emptied once, so search holds nothing twice.
    cleared: Mutex<BTreeSet<(String, String)>>,
    /// The workspaces this device held when they were last read whole ([`RecordIndex::sweep`]).
    swept: Mutex<BTreeSet<String>>,
    /// Store slots still published, including cached placements awaiting a
    /// current read. A document can disappear from the listing before its reset.
    published: Mutex<BTreeMap<String, BTreeSet<(String, String)>>>,
    rescan: Mutex<BTreeSet<String>>,
    /// How many reads of the workspaces' stores failed: what a test checks is none.
    #[cfg(any(test, feature = "test-support"))]
    failed: std::sync::atomic::AtomicU64,
    /// Wakes the worker: a record is waiting.
    wake: std::sync::mpsc::Sender<()>,
}

impl RecordIndex {
    /// Index what `stores` hold, reading each app's record through `reader` (a tilolang app's
    /// resources through `stores`) and publishing to `content`, from a worker of its own: what
    /// this device holds is read at once, and each record [`Self::changed`] names after.
    pub fn start(
        reader: Arc<dyn RecordReader>,
        stores: Arc<dyn StoreReader>,
        content: Arc<AppContentIndex>,
    ) -> Arc<Self> {
        let (wake, woken) = std::sync::mpsc::channel();
        let index = Arc::new(Self {
            reader,
            stores,
            content,
            queued: Mutex::new(BTreeSet::new()),
            retry: Mutex::default(),
            sealed: Mutex::new(BTreeSet::new()),
            cleared: Mutex::new(BTreeSet::new()),
            swept: Mutex::new(BTreeSet::new()),
            published: Mutex::default(),
            rescan: Mutex::default(),
            #[cfg(any(test, feature = "test-support"))]
            failed: std::sync::atomic::AtomicU64::new(0),
            wake,
        });
        // The worker reads the documents and the app's reader, neither of which may hold up the
        // daemon's runtime: it wakes only when a record is waiting, and reads each one once.
        let worker = Arc::downgrade(&index);
        let started = std::thread::Builder::new()
            .name("tilo-record-index".into())
            .spawn(move || {
                while woken.recv().is_ok() {
                    while woken.try_recv().is_ok() {}
                    let Some(index) = Weak::upgrade(&worker) else {
                        break;
                    };
                    if index.sweep() {
                        // A transient listing failure gets one more attempt even
                        // without a write. Further failures wait for a real wake.
                        index.sweep();
                    }
                    index.pass();
                }
            });
        if let Err(error) = started {
            tracing::warn!(%error, "the records are not indexed");
        }
        let _ = index.wake.send(());
        index
    }

    /// A copy was replaced or its write stream lost notifications. Coalesce
    /// these with ordinary writes and resolve all slots on the worker.
    pub fn rescan(&self, workspace: &str) {
        self.rescan.lock_recover().insert(workspace.to_owned());
        let _ = self.wake.send(());
    }

    fn revisit(&self, workspace: &str, held: bool) {
        self.swept.lock_recover().remove(workspace);
        self.cleared
            .lock_recover()
            .retain(|(name, _)| name != workspace);
        let slots = {
            let mut published = self.published.lock_recover();
            if held {
                published.get(workspace).cloned()
            } else {
                published.remove(workspace)
            }
        }
        .unwrap_or_default();
        if held {
            let mut queued = self.queued.lock_recover();
            let mut sealed = self.sealed.lock_recover();
            for (app, slot) in slots {
                let notice = (workspace.to_owned(), app, slot);
                // This rescan is already retrying the parked slot.
                sealed.remove(&notice);
                queued.insert(notice);
            }
            drop((queued, sealed));
        } else {
            for notices in [&self.queued, &self.retry, &self.sealed] {
                notices
                    .lock_recover()
                    .retain(|(name, _, _)| name != workspace);
            }
            for (app, slot) in slots {
                self.publish(&IndexKey::new(&app, workspace, &slot), Vec::new());
            }
        }
    }

    /// Queue every record of each workspace this device holds that was not read whole yet, so
    /// search finds it before anything changes.
    fn sweep(&self) -> bool {
        let mut interrupted = false;
        let revisit = std::mem::take(&mut *self.rescan.lock_recover());
        let held = self.stores.workspaces();
        for workspace in revisit {
            self.revisit(&workspace, held.contains(&workspace));
        }
        if !self.content.ready_for_sweep(&self.wake) {
            return false;
        }
        for workspace in held {
            if self.swept.lock_recover().contains(&workspace) {
                continue;
            }
            match self.stores.records(&workspace) {
                Ok(mut records) => {
                    // The last row may have moved while we were away. Re-read
                    // old placements through the same reader. Only a successful
                    // empty read can retire a slot absent from this listing.
                    let mut previous = self.content.previous_placements(&workspace);
                    previous.retain(|(app, _)| self.stores.reads(app));
                    if !previous.is_empty() {
                        // A rescan may discard the very first reply. Keep these
                        // slots in the normal revisit set until a reset lands.
                        self.published
                            .lock_recover()
                            .entry(workspace.clone())
                            .or_default()
                            .extend(previous.iter().cloned());
                        records.extend(previous);
                    }
                    self.swept.lock_recover().insert(workspace.clone());
                    let mut queued = self.queued.lock_recover();
                    for (app, record) in records {
                        let record = self.stores.slot(&app, &record);
                        queued.insert((workspace.clone(), app, record));
                    }
                }
                Err(error) => {
                    #[cfg(any(test, feature = "test-support"))]
                    self.read_failed();
                    interrupted = true;
                    tracing::warn!(
                        %error,
                        %workspace,
                        "the records search holds are not listed"
                    );
                }
            }
        }
        interrupted
    }

    /// A read of the workspaces' stores failed, where a test asks that none did.
    #[cfg(any(test, feature = "test-support"))]
    fn read_failed(&self) {
        self.failed
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// How many reads of the workspaces' stores failed.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn failed_reads(&self) -> u64 {
        self.failed.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// `record` of `app` changed in `workspace`: read it on the next pass, once however often it
    /// changed, and what of the workspace had no keys here again with it. A tilolang app's
    /// write names the store document it landed in, which is read from the store.
    pub fn changed(&self, workspace: &str, app: &str, record: &str) {
        let record = self.stores.slot(app, record);
        let mut queued = self.queued.lock_recover();
        let mut sealed = self.sealed.lock_recover();
        let unsealed: Vec<Record> = sealed
            .iter()
            .filter(|(held, _, _)| held == workspace)
            .cloned()
            .collect();
        for record in unsealed {
            sealed.remove(&record);
            queued.insert(record);
        }
        queued.insert((workspace.to_owned(), app.to_owned(), record));
        drop((queued, sealed));
        let _ = self.wake.send(());
    }

    /// Read every record queued since the last pass, each once, and publish what it now holds.
    fn pass(&self) {
        let mut queued = std::mem::take(&mut *self.queued.lock_recover());
        let retry = std::mem::take(&mut *self.retry.lock_recover());
        queued.extend(retry.iter().cloned());
        // A tilolang app's resources are read from the store document the change names: the
        // store placed them, and reads that document whole.
        let mut stored = BTreeSet::new();
        for (workspace, app, record) in queued {
            if self.stores.reads(&app) {
                // Editing a rich field writes only its content document. Replace the
                // same whole slot as a row edit, coalescing both notices in this pass.
                match self.stores.content_owner(&workspace, &app, &record) {
                    Ok(Some(slot)) => {
                        stored.insert((workspace, app, slot));
                    }
                    Ok(None) => {}
                    Err(error) => {
                        let notice = (workspace, app, record);
                        if retry.contains(&notice)
                            && !self.rescan.lock_recover().contains(&notice.0)
                        {
                            self.content.withdraw_content(
                                &notice.0,
                                &notice.1,
                                &notice.2,
                                self.published.lock_recover().get(&notice.0),
                            );
                        }
                        self.retry_read(notice, &error, &retry);
                    }
                }
                continue;
            }
            // A write of the store names the document it wrote: an app's record is the content
            // document of its resource, and a document of resources holds none.
            let record = match tilo_resource_store::content_resource(&record) {
                Some((_, id)) => id.to_owned(),
                None if collab_types::is_store_document(&record) => continue,
                None => record,
            };
            if record.is_empty() {
                continue;
            }
            let doc = match self.stores.record(&workspace, &app, &record) {
                Ok(Some(doc)) => doc,
                // Its keys are not here yet: it is read again with the next write there.
                Ok(None) => {
                    self.sealed.lock_recover().insert((workspace, app, record));
                    continue;
                }
                Err(error) => {
                    #[cfg(any(test, feature = "test-support"))]
                    self.read_failed();
                    tracing::warn!(%error, %workspace, %app, %record, "a record is not indexed");
                    continue;
                }
            };
            let entries = match self.reader.entries(&workspace, &app, &doc) {
                Ok(entries) => entries,
                // Stopped before it answered: nothing is known of what the record holds, so it is
                // read again on its next change rather than kept as a record holding nothing.
                Err(Unread::Stopped(reason)) => {
                    tracing::warn!(%reason, %app, %record, "a record's reading was stopped");
                    continue;
                }
                Err(Unread::Refused(error)) => {
                    tracing::warn!(%error, %app, %record, "a record's app reads none of it");
                    continue;
                }
            };
            self.publish(&IndexKey::new(&app, &workspace, &record), entries);
        }
        for (workspace, app, record) in stored {
            match self.stores.entries(&workspace, &app, &record) {
                // Under the key of the owning document: each document's set is
                // published whole, so what it no longer holds goes with it.
                Ok(entries) => {
                    // A remount or lost stream during the read supersedes its reply.
                    // The queued rescan will resolve the current copy independently.
                    if self.rescan.lock_recover().contains(&workspace) {
                        continue;
                    }
                    self.clear_app_slot(&workspace, &app);
                    let slot = (app.clone(), record.clone());
                    let mut published = self.published.lock_recover();
                    let slots = published.entry(workspace.clone()).or_default();
                    if entries.is_empty() {
                        slots.remove(&slot);
                    } else {
                        slots.insert(slot);
                    }
                    drop(published);
                    self.publish(&IndexKey::new(&app, &workspace, &record), entries);
                }
                Err(error) => {
                    let notice = (workspace, app, record);
                    if retry.contains(&notice) {
                        self.content
                            .withhold(IndexKey::new(&notice.1, &notice.0, &notice.2));
                    }
                    self.retry_read(notice, &error, &retry);
                }
            }
        }
    }

    fn retry_read(&self, notice: Record, error: &str, retry: &BTreeSet<Record>) {
        #[cfg(any(test, feature = "test-support"))]
        self.read_failed();
        let (workspace, app, record) = &notice;
        tracing::warn!(%error, %workspace, %app, %record, "an app's resources are not indexed");
        if !retry.contains(&notice) {
            self.retry.lock_recover().insert(notice);
            let _ = self.wake.send(());
            return;
        }
        // Pair with changed's lock order. A write during the retry already sent
        // its wake, but could not yet see this notice in the sealed set.
        let mut queued = self.queued.lock_recover();
        if queued.iter().any(|(held, _, _)| held == workspace) {
            queued.insert(notice);
        } else {
            self.sealed.lock_recover().insert(notice);
        }
        drop(queued);
    }

    /// Empty the one slot per app this index published before it read documents one at a time,
    /// the first time `app`'s resources of `workspace` are published: what search would
    /// otherwise hold twice, once for the app and once for each of its documents.
    fn clear_app_slot(&self, workspace: &str, app: &str) {
        if !self
            .cleared
            .lock_recover()
            .insert((workspace.to_owned(), app.to_owned()))
        {
            return;
        }
        self.publish(&IndexKey::new(app, workspace, ""), Vec::new());
    }

    /// Publish `entries` as the whole of what `slot` holds: what it no longer holds, deleted
    /// messages included, goes with it.
    fn publish(&self, slot: &IndexKey, entries: Vec<IndexEntry>) {
        let deltas = Publisher::default().publish(
            IndexState {
                generation: 0,
                secrets_unlocked: None,
            },
            entries,
        );
        for delta in deltas {
            self.content.apply(slot, delta);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::{Arc, Mutex};

    use tilo_actions::remote::Caller;
    use tilo_lock::MutexRecover as _;
    use tilo_resource::search_index::IndexEntry;

    use tilo_workspace_records::search::Within;

    use super::{RecordIndex, RecordReader, StoreReader, Unread};
    use crate::{AppContentIndex, IndexSearch};

    const WORKSPACE: &str = "w-team";
    const NOTES: &str = "so.tilo.notes";
    /// The documents the device holds, and how many notes each holds.
    const DOCUMENTS: usize = 100;
    const PER_DOCUMENT: usize = 100;

    /// The store document `n`.
    fn document(n: usize) -> String {
        format!("notes/{n}")
    }

    /// The entry of the note `notes/<n>/<i>`, found by the one word `word<n>x<i>`: its numbers
    /// padded, so a word finds its own note alone and no note whose number goes on from it.
    fn note(n: usize, i: usize) -> IndexEntry {
        IndexEntry {
            key: format!("notes/{n}/{i}"),
            resource: format!("notes/{n}/{i}"),
            title: format!("word{n:02}x{i:02}"),
            ..IndexEntry::default()
        }
    }

    /// The app read in its record mode: nothing here is read that way.
    struct Records;

    impl RecordReader for Records {
        fn entries(&self, _: &str, app: &str, _: &[u8]) -> Result<Vec<IndexEntry>, Unread> {
            Err(Unread::Refused(format!("{app} is read from its store")))
        }
    }

    /// The workspace's store, read a document at a time: what each document holds now, and the
    /// documents every read was for.
    struct Store {
        held: Mutex<BTreeMap<String, Vec<IndexEntry>>>,
        read: Mutex<Vec<String>>,
        unavailable_owner: Mutex<Option<String>>,
        interrupt: Mutex<Option<Box<dyn FnOnce() + Send>>>,
        pause: Mutex<Option<PauseRead>>,
        unmounted: Mutex<bool>,
        listings: Mutex<Option<usize>>,
        lifetime: Option<std::sync::mpsc::Sender<()>>,
    }

    impl Store {
        fn of(held: BTreeMap<String, Vec<IndexEntry>>) -> Self {
            Self {
                held: Mutex::new(held),
                read: Mutex::new(Vec::new()),
                unavailable_owner: Mutex::default(),
                interrupt: Mutex::default(),
                pause: Mutex::default(),
                unmounted: Mutex::default(),
                listings: Mutex::default(),
                lifetime: None,
            }
        }

        /// What `document` holds now.
        fn held(&self, document: &str) -> Vec<IndexEntry> {
            self.held
                .lock_recover()
                .get(document)
                .cloned()
                .unwrap_or_default()
        }

        /// What `document` holds from now on.
        fn edit(&self, document: &str, entries: Vec<IndexEntry>) {
            self.held
                .lock_recover()
                .insert(document.to_owned(), entries);
        }

        /// The documents read since the last ask, each once.
        fn count(&self) -> Vec<String> {
            std::mem::take(&mut *self.read.lock_recover())
        }
    }

    /// A device whose workspace holds no record of an app's own: what it holds is its store's
    /// documents.
    impl StoreReader for Store {
        fn workspaces(&self) -> Vec<String> {
            if *self.unmounted.lock_recover() {
                Vec::new()
            } else {
                vec![WORKSPACE.to_owned()]
            }
        }

        fn records(&self, _: &str) -> Result<Vec<(String, String)>, String> {
            let mut count = self.listings.lock_recover();
            if let Some(attempt) = count.as_mut() {
                *attempt = attempt.checked_add(1).unwrap();
                if *attempt == 1 {
                    return Err("reading interrupted".into());
                }
                drop(count);
                return Ok(self
                    .held
                    .lock_recover()
                    .keys()
                    .map(|doc| (NOTES.to_owned(), doc.clone()))
                    .collect());
            }
            Ok(Vec::new())
        }

        fn record(&self, _: &str, _: &str, _: &str) -> Result<Option<Vec<u8>>, String> {
            Ok(None)
        }

        fn reads(&self, app: &str) -> bool {
            app == NOTES
        }

        fn content_owner(
            &self,
            workspace: &str,
            app: &str,
            record: &str,
        ) -> Result<Option<String>, String> {
            if (workspace, app) != (WORKSPACE, NOTES) {
                return Err("unavailable workspace or app".into());
            }
            let Some((kind, id)) = tilo_resource_store::content_resource(record) else {
                return Ok(Some(record.to_owned()));
            };
            if self.unavailable_owner.lock_recover().as_deref() == Some(record) {
                return Err("reading interrupted".into());
            }
            if kind != "tl.so.tilo.notes.Note" {
                return Err("unexpected kind".into());
            }
            Ok(self.held.lock_recover().iter().find_map(|(doc, rows)| {
                rows.iter()
                    .any(|row| row.resource == id)
                    .then(|| doc.clone())
            }))
        }

        fn entries(
            &self,
            _workspace: &str,
            _app: &str,
            record: &str,
        ) -> Result<Vec<IndexEntry>, String> {
            self.read.lock_recover().push(record.to_owned());
            if record == REMOVED || record == document(7) {
                let interrupt = self.interrupt.lock_recover().take();
                if let Some(interrupt) = interrupt {
                    interrupt();
                    return Err("reading interrupted".into());
                }
            }
            let rows = self.held(record);
            let pause = self.pause.lock_recover().take_if(|p| p.slot == record);
            if let Some(pause) = pause {
                pause.entered.send(rows.len()).unwrap();
                pause.resume.recv_timeout(READ_LIMIT).unwrap();
            }
            Ok(rows)
        }
    }

    const READ_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

    struct PauseRead {
        slot: &'static str,
        entered: std::sync::mpsc::Sender<usize>,
        resume: std::sync::mpsc::Receiver<()>,
    }

    const REMOVED: &str = "*/root-book#0";
    const KEPT_SLOT: &str = "*/root-book#1";

    fn loaded(dir: &std::path::Path) -> Arc<AppContentIndex> {
        let content = AppContentIndex::persistent(dir.to_owned());
        // The only other reference is the loader's. Observe the actual disk
        // merge before attaching any worker that could repair the cache.
        tilo_test_env::wait_until("cache loaded", || Arc::strong_count(&content) == 1);
        content
    }

    fn removed_hits(content: &Arc<AppContentIndex>) -> usize {
        let search = IndexSearch::new(content.clone(), crate::deciding(|_, _| true));
        let reader = Caller::local_person("reader");
        let hits = |app| {
            let within = Within {
                app,
                ..Within::default()
            };
            let kept = search.found(&reader, "word03x01", &within);
            assert_eq!(kept.len(), 1);
            assert_eq!(kept[0].resource, note(3, 1).resource);
            search.found(&reader, "word01x01", &within).len()
        };
        let all = hits(None);
        assert_eq!(hits(Some(NOTES.to_owned())), all);
        all
    }

    fn settled(worker: &Arc<RecordIndex>, store: &Store, listings: usize) {
        // The worker holds its strong reference through both sweep and pass.
        // Require the rescan's own listing before observing the idle worker.
        tilo_test_env::wait_until("record passes complete", || {
            *store.listings.lock_recover() >= Some(listings) && Arc::strong_count(worker) == 1
        });
        assert_eq!(worker.failed_reads(), 0);
        assert!(worker.rescan.lock_recover().is_empty());
        assert!(worker.queued.lock_recover().is_empty());
        assert!(worker.retry.lock_recover().is_empty());
        assert!(worker.sealed.lock_recover().is_empty());
    }

    fn previous_placement(rescan_at: Option<&'static str>) {
        let dir = tempfile::tempdir().unwrap();
        let seed = |doc, row| {
            AppContentIndex::seed_slot(
                dir.path(),
                &super::IndexKey::new(NOTES, WORKSPACE, doc),
                row,
            )
        };
        let gone = seed(REMOVED, note(1, 1));
        let kept = seed(KEPT_SLOT, note(3, 1));
        let content = loaded(dir.path());
        assert_eq!(removed_hits(&content), 1);
        let store = Arc::new(Store::of(BTreeMap::from([(
            KEPT_SLOT.to_owned(),
            vec![note(3, 1)],
        )])));
        // Start past the existing fixture's simulated first listing error.
        *store.listings.lock_recover() = Some(1);
        let (entered, observed) = std::sync::mpsc::channel();
        let (release, resume) = std::sync::mpsc::channel();
        let slot = rescan_at.unwrap_or(REMOVED);
        *store.pause.lock_recover() = Some(PauseRead {
            slot,
            entered,
            resume,
        });
        let worker = RecordIndex::start(Arc::new(Records), store.clone(), content.clone());
        let rows = observed.recv_timeout(READ_LIMIT).unwrap();
        assert_eq!(rows, usize::from(slot == KEPT_SLOT));
        // The sibling is read second, after the empty result was applied.
        assert_eq!(removed_hits(&content), usize::from(slot == REMOVED));
        if rescan_at.is_some() {
            worker.rescan(WORKSPACE);
        }
        release.send(()).unwrap();
        let listings = if rescan_at.is_some() { 3 } else { 2 };
        settled(&worker, &store, listings);
        let reads = store.count();
        assert_eq!(reads.first().map(String::as_str), Some(REMOVED));
        let first_reads = reads.iter().filter(|doc| *doc == REMOVED).count();
        let first_listings = store.listings.lock_recover().unwrap();
        let live = removed_hits(&content);
        drop(worker);
        content.drain_test_writes(dir.path());
        let persisted = gone.exists();
        assert!(kept.exists());
        drop(content);

        let reopened = loaded(dir.path());
        let cold = removed_hits(&reopened);
        let next = RecordIndex::start(Arc::new(Records), store.clone(), reopened.clone());
        settled(&next, &store, first_listings.checked_add(1).unwrap());
        let cold_reads = store.count().iter().filter(|doc| *doc == REMOVED).count();
        let repaired = removed_hits(&reopened);
        drop(next);
        reopened.drain_test_writes(dir.path());
        assert!(kept.exists());
        assert_eq!(
            (live, persisted, cold, repaired, gone.exists()),
            (0, false, 0, 0, false),
            "retired row: live, disk, cold before sweep, after sweep, disk after sweep. \
             Empty reads before and after reopening: {first_reads}, {cold_reads}"
        );
    }

    #[test]
    fn cached_deletion_without_rescan() {
        previous_placement(None);
    }

    #[test]
    fn cached_deletion_rescan_after_empty_read() {
        previous_placement(Some(KEPT_SLOT));
    }

    #[test]
    fn cached_deletion_rescan_during_empty_read() {
        previous_placement(Some(REMOVED));
    }

    #[test]
    fn a_parked_previous_placement_retires_after_a_move() {
        let dir = tempfile::tempdir().unwrap();
        let gone = AppContentIndex::seed_slot(
            dir.path(),
            &super::IndexKey::new(NOTES, WORKSPACE, REMOVED),
            note(1, 1),
        );
        let moved = IndexEntry {
            title: "updated".into(),
            ..note(1, 1)
        };
        let store = Arc::new(Store::of(BTreeMap::from([
            (KEPT_SLOT.to_owned(), vec![note(3, 1)]),
            ("*/root-book#2".to_owned(), vec![moved]),
        ])));
        *store.listings.lock_recover() = Some(1);
        let weak = Arc::downgrade(&store);
        *store.interrupt.lock_recover() = Some(Box::new(move || {
            *weak.upgrade().unwrap().interrupt.lock_recover() = Some(Box::new(|| {}));
        }));
        let content = loaded(dir.path());
        let worker = RecordIndex::start(Arc::new(Records), store.clone(), content.clone());
        let notice = (WORKSPACE.to_owned(), NOTES.to_owned(), REMOVED.to_owned());
        tilo_test_env::wait_until("interrupted previous placement parked", || {
            worker.sealed.lock_recover().contains(&notice) && Arc::strong_count(&worker) == 1
        });
        assert_eq!(worker.failed_reads(), 2);
        assert_eq!(store.count().iter().filter(|s| *s == REMOVED).count(), 2);
        assert_eq!(removed_hits(&content), 0);
        content.drain_test_writes(dir.path());
        assert!(gone.exists(), "an unavailable slot is not an empty slot");

        worker.rescan(WORKSPACE);
        tilo_test_env::wait_until("rescan after the move", || {
            *store.listings.lock_recover() == Some(3) && Arc::strong_count(&worker) == 1
        });
        assert_eq!(worker.failed_reads(), 2);
        assert_eq!(store.count().iter().filter(|s| *s == REMOVED).count(), 1);
        assert!(!worker.sealed.lock_recover().contains(&notice));
        drop(worker);
        content.drain_test_writes(dir.path());
        assert!(!gone.exists());
        let reader = Caller::local_person("reader");
        for view in [content, loaded(dir.path())] {
            assert_eq!(removed_hits(&view), 0);
            let search = IndexSearch::new(view, crate::deciding(|_, _| true));
            let hits = search.found(&reader, "updated", &Within::default());
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0].resource, note(1, 1).resource);
        }
    }

    #[test]
    fn a_rescan_of_an_unheld_copy_retires_only_its_pending_placement() {
        let dir = tempfile::tempdir().unwrap();
        let seed = |workspace| {
            AppContentIndex::seed_slot(
                dir.path(),
                &super::IndexKey::new(NOTES, workspace, REMOVED),
                note(1, 1),
            )
        };
        let gone = seed(WORKSPACE);
        let retained = seed("w-other");
        let content = loaded(dir.path());
        assert_eq!(content.contents().visible.len(), 2);
        let store = Arc::new(Store::of(BTreeMap::new()));
        *store.listings.lock_recover() = Some(1);
        let (entered, observed) = std::sync::mpsc::channel();
        let (release, resume) = std::sync::mpsc::channel();
        *store.pause.lock_recover() = Some(PauseRead {
            slot: REMOVED,
            entered,
            resume,
        });
        let worker = RecordIndex::start(Arc::new(Records), store.clone(), content.clone());
        assert_eq!(observed.recv_timeout(READ_LIMIT).unwrap(), 0);
        *store.unmounted.lock_recover() = true;
        worker.rescan(WORKSPACE);
        release.send(()).unwrap();
        tilo_test_env::wait_until("withdrawal swept", || {
            worker.rescan.lock_recover().is_empty() && Arc::strong_count(&worker) == 1
        });
        assert_eq!(worker.failed_reads(), 0);
        assert_eq!(store.count(), [REMOVED]);
        drop(worker);
        content.drain_test_writes(dir.path());
        assert!(!gone.exists() && retained.exists());
        for view in [content, loaded(dir.path())] {
            let rows = view.contents().visible;
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].key.workspace, "w-other");
        }
    }

    #[test]
    fn a_previous_sessions_last_removed_row_is_retired() {
        let dir = tempfile::tempdir().unwrap();
        let seed = |doc, row| {
            AppContentIndex::seed_slot(
                dir.path(),
                &super::IndexKey::new(NOTES, WORKSPACE, doc),
                row,
            )
        };
        let gone = seed("*/root-book#0", note(1, 1));
        let kept = "*/root-book#1";
        let current = seed(kept, note(3, 1));
        let window = seed("tab:1", note(2, 1));
        let ada = Caller::local_person("ada");
        for first in [true, false] {
            let content = AppContentIndex::persistent(dir.path().to_owned());
            let store = Arc::new(Store::of(BTreeMap::from([(
                kept.to_owned(),
                vec![note(3, 1)],
            )])));
            // First open retries an interrupted listing. On the second open
            // the listing omits even the surviving document. Its own read wins.
            if first {
                *store.listings.lock_recover() = Some(0);
            }
            let worker = RecordIndex::start(Arc::new(Records), store.clone(), content.clone());
            tilo_test_env::wait_until("window loaded and current document read", || {
                store.read.lock_recover().iter().any(|doc| doc == kept)
                    && content
                        .contents()
                        .visible
                        .iter()
                        .any(|row| row.key.record == "tab:*")
            });
            let done = Arc::downgrade(&worker);
            drop(worker);
            tilo_test_env::wait_until("initial sweep complete", || done.upgrade().is_none());
            let search = IndexSearch::new(content.clone(), crate::deciding(|_, _| true));
            let hits = |word| search.found(&ada, word, &Within::default()).len();
            assert_eq!(hits("word03x01"), 1);
            assert_eq!(hits("word02x01"), 1);
            assert_eq!(hits("word01x01"), 0, "removed row in ordinary search");
            let restricted = IndexSearch::new(
                content.clone(),
                crate::deciding(move |_, key| key.record != kept),
            );
            assert!(
                restricted
                    .found(&ada, "word03x01", &Within::default())
                    .is_empty()
            );
            assert_eq!(hits("word03x01"), 1);
            assert!(window.exists() && current.exists());
            assert_eq!(store.count().iter().filter(|doc| *doc == kept).count(), 1);
            tilo_test_env::wait_until("removed slot retired on disk", || !gone.exists());
        }
    }

    #[test]
    fn a_parked_document_recovers_on_reopen_without_a_write() {
        let dir = tempfile::tempdir().unwrap();
        let slot = document(7);
        let key = super::IndexKey::new(NOTES, WORKSPACE, &slot);
        let cached = AppContentIndex::seed_slot(dir.path(), &key, note(7, 0));
        let store = Arc::new(Store::of(BTreeMap::from([(
            slot.clone(),
            vec![note(7, 1)],
        )])));
        *store.listings.lock_recover() = Some(1);
        let next = Arc::downgrade(&store);
        *store.interrupt.lock_recover() = Some(Box::new(move || {
            *next.upgrade().unwrap().interrupt.lock_recover() = Some(Box::new(|| {}));
        }));
        let ada = Caller::local_person("ada");
        for interrupted in [true, false] {
            let content = AppContentIndex::persistent(dir.path().to_owned());
            let search = IndexSearch::new(content.clone(), crate::deciding(|_, _| true));
            let worker = RecordIndex::start(Arc::new(Records), store.clone(), content);
            tilo_test_env::wait_until("document parked or read", || {
                if interrupted {
                    worker.sealed.lock_recover().contains(&(
                        WORKSPACE.into(),
                        NOTES.into(),
                        slot.clone(),
                    ))
                } else {
                    !store.read.lock_recover().is_empty()
                }
            });
            let done = Arc::downgrade(&worker);
            drop(worker);
            tilo_test_env::wait_until("pass complete", || done.upgrade().is_none());
            assert_eq!(store.count().len(), if interrupted { 2 } else { 1 });
            assert!(cached.exists());
            for app in [None, Some(NOTES.to_owned())] {
                let within = Within {
                    app,
                    ..Within::default()
                };
                assert!(search.found(&ada, "word07x00", &within).is_empty());
                let hits = search.found(&ada, "word07x01", &within);
                assert_eq!(hits.len(), usize::from(!interrupted));
                if !interrupted {
                    assert_eq!(hits[0].resource, "notes/7/1");
                }
            }
        }
    }

    #[test]
    fn an_interrupted_sweep_recovers_without_another_write() {
        let store = Arc::new(Store::of(BTreeMap::from([(document(3), vec![note(3, 1)])])));
        *store.listings.lock_recover() = Some(0);
        let content = Arc::new(AppContentIndex::in_memory());
        let index = RecordIndex::start(Arc::new(Records), store.clone(), content.clone());
        tilo_test_env::wait_until("retry first listing", || {
            !content.contents().visible.is_empty()
        });
        assert_eq!(index.failed_reads(), 1);
        assert_eq!(*store.listings.lock_recover(), Some(2));
        assert_eq!(store.count(), [document(3)]);
        // A removal lost from the stream is absent from the next listing.
        store.held.lock_recover().clear();
        index.rescan(WORKSPACE);
        tilo_test_env::wait_until("retire removed document", || {
            content.contents().visible.is_empty()
        });
        store.edit(&document(5), vec![note(5, 2)]);
        index.rescan(WORKSPACE);
        tilo_test_env::wait_until("discover replacement", || {
            content
                .contents()
                .visible
                .iter()
                .any(|row| row.entry.resource == "notes/5/2")
        });
    }

    /// One note of one store document edited of ten thousand in a hundred documents: the
    /// document it landed in alone is read, published whole, and search holds the note's new
    /// words in place of the ones it no longer holds.
    #[test]
    fn an_edit_reads_the_document_it_landed_in_and_publishes_it_whole() {
        let mut held = BTreeMap::new();
        for n in 0..DOCUMENTS {
            held.insert(document(n), (0..PER_DOCUMENT).map(|i| note(n, i)).collect());
        }
        let store = Arc::new(Store::of(held));
        let content = Arc::new(AppContentIndex::in_memory());
        // An index no worker drives: the test reads a pass at a time, and counts them.
        let index = RecordIndex {
            reader: Arc::new(Records),
            stores: Arc::clone(&store) as Arc<dyn StoreReader>,
            content: Arc::clone(&content),
            queued: Mutex::new(BTreeSet::new()),
            retry: Mutex::default(),
            sealed: Mutex::new(BTreeSet::new()),
            cleared: Mutex::new(BTreeSet::new()),
            swept: Mutex::new(BTreeSet::new()),
            published: Mutex::default(),
            rescan: Mutex::default(),
            failed: std::sync::atomic::AtomicU64::new(0),
            wake: std::sync::mpsc::channel().0,
        };
        // What the device holds, published first: each document read once.
        for n in 0..DOCUMENTS {
            index.changed(WORKSPACE, NOTES, &document(n));
        }
        index.pass();
        assert_eq!(
            store.count().len(),
            DOCUMENTS,
            "every document the device holds was read once"
        );
        let search = IndexSearch::new(Arc::clone(&content), crate::deciding(|_, _| true));
        let ada = Caller::local_person("ada");
        let found = search.found(&ada, "word07x03", &Within::default());
        assert_eq!(found.len(), 1, "one note holds the word: {found:?}");
        assert_eq!(found[0].workspace.as_deref(), Some(WORKSPACE));
        assert_eq!(found[0].app.as_deref(), Some(NOTES));

        // A paragraph commit names only the content document, not the title row.
        let body = tilo_resource_store::content_id("*", "tl.so.tilo.notes.Note", "notes/7/3");
        let mut entries = store.held(&document(7));
        for word in ["saffron", "juniper"] {
            entries[3].fields = vec![(
                "transient".into(),
                tilo_resource::search_index::IndexWeight::Body,
            )];
            store.edit(&document(7), entries.clone());
            index.changed(WORKSPACE, NOTES, &body);
            if word == "juniper" {
                index.changed(WORKSPACE, NOTES, &document(7));
            }
            entries[3].fields = vec![(
                word.to_owned(),
                tilo_resource::search_index::IndexWeight::Body,
            )];
            store.edit(&document(7), entries.clone());
            index.changed(WORKSPACE, NOTES, &body);
            index.pass();
            assert_eq!(store.count(), [document(7)]);
            assert!(
                search
                    .found(&ada, "transient", &Within::default())
                    .is_empty()
            );
            let hits = search.found(&ada, word, &Within::default());
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0].resource, "notes/7/3");
            assert_eq!(hits[0].label, "word07x03");
        }
        assert!(search.found(&ada, "saffron", &Within::default()).is_empty());

        // The note `notes/7/3` is edited: the document it is in alone is read.
        let edited = document(7);
        let mut entries = store.held(&edited);
        entries[3] = IndexEntry {
            title: "groceries for the weekend".to_owned(),
            ..entries[3].clone()
        };
        store.edit(&edited, entries);
        index.changed(WORKSPACE, NOTES, &edited);
        index.pass();
        assert_eq!(
            store.count(),
            [edited],
            "one edit reads the one document it landed in"
        );

        let found = search.found(&ada, "groceries", &Within::default());
        assert_eq!(found.len(), 1, "the edited note is found: {found:?}");
        assert_eq!(found[0].resource, "notes/7/3");
        let found = search.found(&ada, "word07x03", &Within::default());
        assert!(
            found.is_empty(),
            "the words it no longer holds are gone: {found:?}"
        );
        let found = search.found(&ada, "word08x03", &Within::default());
        assert_eq!(found.len(), 1, "another document's notes stay: {found:?}");

        check_move_and_removal(&index, &store, &search, &ada, &body);
        check_unavailable(&index, &store, &body);
        check_interrupted(&Arc::new(index), &store, &search, &ada);
        check_worker_stop();
    }

    // Hold each read until the worker has been observed. The second must
    // arrive without a write. Drop the index during it and observe shutdown.
    fn check_worker_stop() {
        use std::sync::mpsc;
        use std::time::Duration;

        let (alive, exited) = mpsc::channel();
        let mut fixture = Store::of(BTreeMap::new());
        fixture.lifetime = Some(alive);
        let store = Arc::new(fixture);
        let index = RecordIndex::start(
            Arc::new(Records),
            store.clone(),
            Arc::new(AppContentIndex::in_memory()),
        );
        let (entered, observed) = mpsc::channel();
        let (resume, wait) = mpsc::channel();
        let limit = Duration::from_secs(2);
        let first = entered.clone();
        *store.interrupt.lock_recover() = Some(Box::new(move || {
            first.send(()).expect("worker barrier");
            wait.recv_timeout(limit).expect("worker barrier");
        }));
        index.changed(WORKSPACE, NOTES, &document(7));
        observed.recv_timeout(limit).expect("worker barrier");
        let (finish, held) = mpsc::channel();
        *store.interrupt.lock_recover() = Some(Box::new(move || {
            entered.send(()).expect("worker barrier");
            held.recv_timeout(limit).expect("worker barrier");
        }));
        resume.send(()).expect("worker barrier");
        observed.recv_timeout(limit).expect("worker barrier");
        assert_eq!(store.count(), [document(7), document(7)]);
        drop(store);
        drop(index);
        finish.send(()).expect("release second read");
        assert_eq!(
            exited.recv_timeout(limit),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
    }

    fn check_interrupted(
        index: &Arc<RecordIndex>,
        store: &Store,
        search: &IndexSearch,
        ada: &Caller,
    ) {
        let slot = document(7);
        let hits = |word| search.found(ada, word, &Within::default()).len();
        let mut observed = Vec::new();
        for racing in [false, true] {
            store.edit(&slot, vec![note(7, 0)]);
            index.changed(WORKSPACE, NOTES, &slot);
            index.pass();
            assert_eq!(hits("word07x00"), 1);
            for rows in [vec![note(7, 1)], Vec::new()] {
                store.edit(&slot, rows);
                let worker = Arc::clone(index);
                *store.interrupt.lock_recover() = Some(Box::new(move || {
                    if racing {
                        worker.changed(WORKSPACE, NOTES, &document(8));
                    }
                }));
                index.changed(WORKSPACE, NOTES, &slot);
                index.pass();
                index.pass();
                observed.push((hits("word07x00"), hits("word07x01")));
            }
        }
        assert_eq!(observed, [(0, 1), (0, 0), (0, 1), (0, 0)]);

        // A sibling changed just before the second failure would be parked.
        store.edit(&slot, vec![note(7, 0)]);
        index.changed(WORKSPACE, NOTES, &slot);
        *store.interrupt.lock_recover() = Some(Box::new(|| {}));
        index.pass();
        let worker = Arc::clone(index);
        *store.interrupt.lock_recover() = Some(Box::new(move || {
            worker.changed(WORKSPACE, NOTES, &document(8));
        }));
        index.pass();
        assert_eq!(hits("word07x00"), 0);
        index.pass();
        assert_eq!(hits("word07x00"), 1);
        let denied = IndexSearch::new(Arc::clone(&index.content), crate::deciding(|_, _| false));
        assert!(
            denied
                .found(ada, "word07x00", &Within::default())
                .is_empty()
        );

        // A second interruption parks the document. No later write is guaranteed.
        store.edit(&slot, vec![note(7, 1)]);
        index.changed(WORKSPACE, NOTES, &slot);
        for _ in 0..2 {
            *store.interrupt.lock_recover() = Some(Box::new(|| {}));
            index.pass();
        }
        let failures = index.failed_reads();
        index.pass();
        assert_eq!(index.failed_reads(), failures);
        assert_eq!(hits("word07x00"), 0, "parked stale label");
        assert_eq!(hits("word07x01"), 0, "no speculative replacement");
        index.changed(WORKSPACE, NOTES, &slot);
        index.pass();
        assert_eq!(hits("word07x01"), 1);
        store.edit(&slot, Vec::new());
        index.changed(WORKSPACE, NOTES, &slot);
        index.pass();
        assert_eq!(hits("word07x01"), 0);
    }

    fn check_unavailable(index: &RecordIndex, store: &Store, body: &str) {
        assert_eq!(index.failed_reads(), 0);
        assert_eq!(store.count(), [document(8)]);
        let scope = ("withdrawn".to_owned(), NOTES.to_owned());
        index.changed(&scope.0, &scope.1, body);
        index.pass();
        assert_eq!(index.failed_reads(), 1);
        index.pass();
        assert_eq!(index.failed_reads(), 2);
        index.pass();
        assert_eq!(index.failed_reads(), 2, "persistent failure must park");
        assert!(store.count().is_empty());
        assert!(!index.cleared.lock_recover().contains(&scope));
        assert!(
            index
                .sealed
                .lock_recover()
                .contains(&(scope.0, scope.1, body.to_owned()))
        );
    }

    fn check_move_and_removal(
        index: &RecordIndex,
        store: &Store,
        search: &IndexSearch,
        ada: &Caller,
        body: &str,
    ) {
        // The text notice was queued before a move. Its current placement wins,
        // and removing that placement must leave no second copy in search.
        index.changed(WORKSPACE, NOTES, body);
        let mut source = store.held(&document(7));
        let mut destination = store.held(&document(8));
        destination.push(source.remove(3));
        store.edit(&document(7), source);
        store.edit(&document(8), destination);
        index.changed(WORKSPACE, NOTES, &document(7));
        index.changed(WORKSPACE, NOTES, &document(8));
        index.pass();
        assert_eq!(store.count(), [document(7), document(8)]);
        assert_eq!(search.found(ada, "juniper", &Within::default()).len(), 1);
        store.edit(&document(8), Vec::new());
        index.changed(WORKSPACE, NOTES, &document(8));
        index.changed(WORKSPACE, NOTES, body);
        index.pass();
        assert!(search.found(ada, "juniper", &Within::default()).is_empty());
        assert!(
            search
                .found(ada, "word08x03", &Within::default())
                .is_empty()
        );
    }
    fn notice_index(store: &Arc<Store>, content: &Arc<AppContentIndex>) -> RecordIndex {
        RecordIndex {
            reader: Arc::new(Records),
            stores: Arc::clone(store) as Arc<dyn StoreReader>,
            content: Arc::clone(content),
            queued: Mutex::new(BTreeSet::new()),
            retry: Mutex::default(),
            sealed: Mutex::new(BTreeSet::new()),
            cleared: Mutex::new(BTreeSet::new()),
            swept: Mutex::new(BTreeSet::new()),
            published: Mutex::default(),
            rescan: Mutex::default(),
            failed: std::sync::atomic::AtomicU64::new(0),
            wake: std::sync::mpsc::channel().0,
        }
    }

    const NOTICE_KIND: &str = "tl.so.tilo.notes.Note";
    const NOTICE_ID: &str = "sample";

    fn notice_stamp(call: &str) -> tilo_resource_store::Stamp {
        tilo_resource_store::Stamp {
            verb: "edit".into(),
            invoker: "ada".into(),
            invocation: call.into(),
            membership: vec!["m1".into()],
            ..tilo_resource_store::Stamp::default()
        }
    }

    fn notice_source() -> tilo_resource_store::Store {
        use collab_types::store::{Resource, wire::Command};
        use tilo_resource_store::{Schema, Type, wire::write};

        let mut source = tilo_resource_store::Store::new("5d2e7c1a-9b3f-4e8d-a6c4-1f0b2e3d4c5a");
        source
            .declare(Schema {
                types: vec![Type {
                    name: NOTICE_KIND.into(),
                    fields: vec![],
                    nested: vec![],
                    live: None,
                    founding: vec![],
                    origin: None,
                    version: 1,
                }],
                ..Schema::default()
            })
            .unwrap();
        write(
            &mut source,
            Command::Put {
                kind: NOTICE_KIND.into(),
                id: NOTICE_ID.into(),
                resource: Resource {
                    readers: "*".into(),
                    parent: None,
                    order: None,
                    fields: BTreeMap::new(),
                    read: None,
                },
                stamp: notice_stamp("make"),
            },
        )
        .unwrap();
        source
    }

    fn write_notice_phase(
        source: &mut tilo_resource_store::Store,
        phase: &str,
        estimate: &str,
        line: &str,
    ) -> Vec<tilo_resource_store::Written> {
        use collab_types::store::wire::{Command, Edit, Reply};
        use serde_json::json;
        use tilo_resource_store::wire::{read, write};

        if phase == "undo" {
            source
                .undo(
                    "estimate",
                    &tilo_resource_store::Stamp {
                        undoes: Some("estimate".into()),
                        ..notice_stamp(phase)
                    },
                )
                .unwrap()
        } else {
            let Some(Reply::ObservedRich { heads, .. }) = read(
                source,
                &Command::ObserveRich {
                    kind: NOTICE_KIND.into(),
                    id: NOTICE_ID.into(),
                },
                &|_| true,
            ) else {
                panic!("observation missing")
            };
            let block = |text: &str| json!({"kind":"paragraph","text":text,"marks":[]});
            write(
                source,
                Command::Edit {
                    kind: NOTICE_KIND.into(),
                    id: NOTICE_ID.into(),
                    stamp: notice_stamp(phase),
                    edits: vec![Edit::ObservedRich {
                        field: "body".into(),
                        value: json!({"blocks":[block(estimate),block(line),block("tail")]}),
                        heads,
                        gesture: false,
                    }],
                },
            )
            .unwrap()
        }
    }

    #[test]
    fn body_notices_before_and_after_an_independent_undo() {
        use collab_types::store::wire::{Command, Reply};
        use tilo_resource_store::wire::read;

        let mut source = notice_source();
        let row = source
            .get(NOTICE_KIND, NOTICE_ID, &|_| true)
            .unwrap()
            .doc
            .clone();
        let store = Arc::new(Store::of(BTreeMap::new()));
        let content = Arc::new(AppContentIndex::in_memory());
        let index = notice_index(&store, &content);
        let search = IndexSearch::new(content, crate::deciding(|_, _| true));
        let ada = Caller::local_person("ada");
        let mut checks = Vec::new();
        for (phase, estimate, line) in [
            ("base", "linen", "orchid 24"),
            ("correct", "linen", "marigold 21"),
            ("estimate", "canvas", "marigold 21"),
            ("undo", "linen", "marigold 21"),
        ] {
            let writes = write_notice_phase(&mut source, phase, estimate, line);
            let Some(Reply::Content(Some(value))) = read(
                &source,
                &Command::Content {
                    kind: NOTICE_KIND.into(),
                    id: NOTICE_ID.into(),
                },
                &|_| true,
            ) else {
                panic!("content missing")
            };
            let blocks = &value["body"]["blocks"];
            assert_eq!(blocks[0]["text"], estimate);
            assert_eq!(blocks[1]["text"], line);
            assert_eq!(blocks[2]["text"], "tail");
            // Only the fixture's row projection is synthetic. Forward actual write keys.
            store.edit(
                &row,
                vec![IndexEntry {
                    key: "sample#olsyp3aw.1".into(),
                    resource: NOTICE_ID.into(),
                    title: blocks[1]["text"].as_str().unwrap().into(),
                    ..IndexEntry::default()
                }],
            );
            if phase == "base" {
                index.changed(WORKSPACE, NOTES, &row);
            }
            assert!(!writes.is_empty());
            for change in writes {
                assert_eq!(
                    tilo_resource_store::content_resource(&change.doc),
                    Some((NOTICE_KIND, NOTICE_ID))
                );
                index.changed(WORKSPACE, NOTES, &change.doc);
            }
            index.pass();
            for app in [None, Some(NOTES.to_owned())] {
                let within = Within {
                    app,
                    ..Within::default()
                };
                let check = |term: &str| {
                    let hits = search.found(&ada, term, &within);
                    if line.contains(term) {
                        hits.len() == 1
                            && hits[0].resource == NOTICE_ID
                            && hits[0].label == line
                            && hits[0].workspace.as_deref() == Some(WORKSPACE)
                            && hits[0].app.as_deref() == Some(NOTES)
                    } else {
                        hits.is_empty()
                    }
                };
                checks.push((
                    phase,
                    within.app.is_some(),
                    ["orchid", "24", "marigold", "21"].map(check),
                ));
            }
        }
        assert!(
            checks.iter().all(|(_, _, ok)| *ok == [true; 4]),
            "{checks:?}"
        );
    }

    #[test]
    fn a_failed_content_lookup_must_not_leave_a_retired_hit() {
        let slot = document(7);
        let old = note(7, 0);
        let body = tilo_resource_store::content_id("*", "tl.so.tilo.notes.Note", &old.resource);
        let current = IndexEntry {
            title: "marigold".into(),
            ..old.clone()
        };
        let store = Arc::new(Store::of(BTreeMap::from([
            (slot.clone(), vec![old.clone(), note(7, 1)]),
            (document(8), vec![note(8, 0)]),
        ])));
        let content = Arc::new(AppContentIndex::in_memory());
        let index = notice_index(&store, &content);
        let search = IndexSearch::new(content, crate::deciding(|_, _| true));
        let ada = Caller::local_person("ada");
        let check = |term: &str, id: &str, expected: bool| {
            for app in [None, Some(NOTES.to_owned())] {
                let hits = search.found(
                    &ada,
                    term,
                    &Within {
                        app,
                        ..Within::default()
                    },
                );
                assert_eq!(hits.len(), usize::from(expected));
                if expected {
                    assert_eq!(hits[0].resource, id);
                }
            }
        };
        index.changed(WORKSPACE, NOTES, &slot);
        index.changed(WORKSPACE, NOTES, &document(8));
        index.pass();
        check("word07x00", &old.resource, true);
        store.edit(&slot, vec![current.clone(), note(7, 1)]);
        *store.unavailable_owner.lock_recover() = Some(body.clone());
        index.changed(WORKSPACE, NOTES, &body);
        for _ in 0..3 {
            index.pass();
        }
        assert_eq!(index.failed_reads(), 2);
        check("word07x01", "notes/7/1", true);
        check("word08x00", "notes/8/0", true);
        check("marigold", &old.resource, false);
        let stale = [None, Some(NOTES.to_owned())].map(|app| {
            let hits = search.found(
                &ada,
                "word07x00",
                &Within {
                    app,
                    ..Within::default()
                },
            );
            assert!(hits.iter().all(|h| h.resource == old.resource));
            hits.len()
        });
        *store.unavailable_owner.lock_recover() = None;
        index.changed(WORKSPACE, NOTES, &document(8));
        index.pass();
        check("word07x00", &old.resource, false);
        check("marigold", &old.resource, true);
        store.edit(&slot, vec![note(7, 1)]);
        index.changed(WORKSPACE, NOTES, &body);
        index.changed(WORKSPACE, NOTES, &slot);
        index.pass();
        check("marigold", &old.resource, false);
        check("word07x01", "notes/7/1", true);
        check("word08x00", "notes/8/0", true);
        assert_eq!(index.failed_reads(), 2);
        assert_eq!(
            stale,
            [0, 0],
            "retired hit while owner lookup parked: global, scoped"
        );
        // A replacement notice supersedes a pending reply even at the same address.
        store.edit(&slot, vec![current, note(7, 1)]);
        index.changed(WORKSPACE, NOTES, &slot);
        index.rescan(WORKSPACE);
        index.pass();
        check("marigold", &old.resource, false);
        check("word07x01", "notes/7/1", true);
        store.edit(&slot, vec![old.clone(), note(7, 1)]);
        assert!(!index.sweep());
        index.pass();
        check("word07x00", &old.resource, true);
        check("marigold", &old.resource, false);
        assert!(index.retry.lock_recover().is_empty());
        assert!(index.sealed.lock_recover().is_empty());
        assert!(index.queued.lock_recover().is_empty());
        let reads = store.read.lock_recover().len();
        index.pass();
        assert_eq!(store.read.lock_recover().len(), reads);
    }
}
