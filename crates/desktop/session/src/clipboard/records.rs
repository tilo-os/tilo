//! The clipboard history as records of the person's own workspace: one record per copy, its bytes
//! content of the record named by their hash ([`settings_store::clipboard_history`]).
//!
//! The person's workspace is one every device of theirs takes part in, so the records reach their
//! other devices as any record of theirs does, and the bytes follow on the record's route when a
//! device that lacks them asks. Nothing carries the history whole: a copy written is its own
//! record and its own bytes, and a device reads the records' descriptions, then each copy's bytes
//! by its address.
//!
//! The records are written and read on a thread of their own, never the session's loop: the
//! daemon answers when it gets round to it. A write the workspace refused is said to the person
//! ([`Records::take_refused`]).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use collab_types::store::Resource;
use collab_types::store::wire::{Command, Edit, Reply};
use serde_json::Value;
use settings_store::clipboard_history::{
    CopyRecord, FORGET, KEEP, KIND, MAX_COPIES, MAX_COPY_BYTES, PIN, WITHIN, key_of, over_bounds,
    record_id,
};
use tilo_compositor::clipboard_history::Copy;
use tilo_lock::MutexRecover as _;
use tilo_resource_store::Stamp;
use tilo_session_client::daemon_documents::DaemonShell;

use crate::record_content::RecordContent;
use ui::format::{Units, sized};

/// How often the records are read again when nothing was written here.
const LOOK_EVERY: Duration = Duration::from_millis(400);
/// The most records one read lists: far past the bounds, so removed copies do not hide kept ones.
const LISTED: usize = 4096;
/// How many looks may miss a copy written here before the log says so: about ten seconds.
const UNLISTED_LOOKS: u32 = 25;

/// The person's workspace as the records reach it: its store, and the content of its records.
pub(crate) trait Store: Send + Sync {
    /// Answer `command` in the person's workspace.
    ///
    /// # Errors
    /// The workspace is not reachable, or refused the command.
    fn command(&self, command: Command) -> Result<Reply, String>;

    /// Keep `bytes` as content of the person's records: what a record names them by, which the
    /// workspace reads as content the record names, so the person's other devices are handed it.
    ///
    /// # Errors
    /// The content shelf refused the bytes.
    fn keep(&self, bytes: &[u8]) -> Result<String, String>;

    /// The bytes `reference` names, when this device has them; when it does not, they are asked
    /// of the person's other devices, for a later read to find.
    fn read(&self, reference: &str) -> Option<Vec<u8>>;
}

/// The person's workspace as the device's daemon holds it, and its records' content: sealed on
/// the device's content shelf under a key the record carries, as any record's pictures are.
pub(crate) struct DaemonStore {
    daemon: DaemonShell,
    workspace: String,
    content: tilo_content::ContentStore,
}

impl DaemonStore {
    pub(crate) fn new(
        daemon: &DaemonShell,
        person: &[u8; 32],
        content: &Arc<RecordContent>,
    ) -> Self {
        let workspace = crate::session_settings::persons_workspace(person);
        Self {
            daemon: daemon.clone(),
            content: content.store(&workspace, settings_store::workspace::SURFACE_APP),
            workspace,
        }
    }
}

impl Store for DaemonStore {
    fn command(&self, command: Command) -> Result<Reply, String> {
        crate::broker_services::daemon_resource_command_waiting(
            &self.daemon,
            self.workspace.clone(),
            settings_store::workspace::SURFACE_APP.to_owned(),
            &command,
        )
    }

    /// The bytes' stored form, as any record's data kept outside it is named: their hash, size
    /// and the sealed reference they are kept under.
    fn keep(&self, bytes: &[u8]) -> Result<String, String> {
        let reference = self.content.put(bytes).map_err(|error| error.to_string())?;
        match serde_json::to_value(tilo_resource::Bytes::kept_as(bytes, &reference)) {
            Ok(Value::String(stored)) => Ok(stored),
            other => Err(format!(
                "the copy's bytes are not named by a reference: {other:?}"
            )),
        }
    }

    /// The bytes `stored` names, checked against their hash.
    fn read(&self, stored: &str) -> Option<Vec<u8>> {
        serde_json::from_value::<tilo_resource::Bytes>(Value::String(stored.to_owned()))
            .ok()?
            .read(&self.content)
    }
}

/// One change of the history, as the session asks for it.
enum Write {
    /// Keep a copy made here, or copied here once more.
    Keep(Copy),
    /// Pin or unpin the copy a key names.
    Pin { key: String, pinned: bool },
    /// Forget the copy a key names.
    Forget(String),
}

/// The copies the records hold, as the thread last read them, and how many of the session's
/// writes they show.
pub(crate) struct Snapshot {
    /// Newest first, each with the device it was copied on when another one made it.
    pub(crate) copies: Vec<Copy>,
    applied: u64,
}

/// What the session's loop and the records' thread share.
#[derive(Default)]
struct Shared {
    /// How many writes the session asked for.
    sent: AtomicU64,
    latest: Mutex<Option<Snapshot>>,
    /// What the workspace refused, in words, until the session tells the person.
    refused: Mutex<Vec<String>>,
}

/// The records of the person's clipboard history, as this session writes and reads them.
pub(crate) struct Records {
    writes: mpsc::Sender<Write>,
    shared: Arc<Shared>,
}

impl Records {
    /// Write and read the records in `store` on a thread of its own. `device` is this device and
    /// `readers` the person, both in lower-case hex; `wake` is called when the copies moved.
    pub(crate) fn start(
        store: Arc<dyn Store>,
        device: String,
        readers: String,
        wake: tilo_service::Wake,
    ) -> Self {
        let (writes, taken) = mpsc::channel();
        let shared = Arc::new(Shared::default());
        let worker = Worker {
            store,
            device,
            readers,
            shared: Arc::clone(&shared),
            wake,
            seen: BTreeMap::new(),
            records: BTreeMap::new(),
            bytes: HashMap::new(),
            published: None,
            unkept: Vec::new(),
            landing: BTreeMap::new(),
            leaving: BTreeSet::new(),
            applied: 0,
        };
        let started = std::thread::Builder::new()
            .name("tilo-clipboard-records".into())
            .spawn(move || worker.run(&taken));
        if let Err(error) = started {
            shared
                .refused
                .lock_recover()
                .push(format!("The clipboard history could not start: {error}"));
        }
        Self { writes, shared }
    }

    fn send(&self, write: Write) {
        self.shared.sent.fetch_add(1, Ordering::SeqCst);
        if self.writes.send(write).is_err() {
            self.shared
                .refused
                .lock_recover()
                .push("The clipboard history stopped, so this copy was not kept.".to_owned());
        }
    }

    /// Keep `copy`, made here or copied here again.
    pub(crate) fn keep(&self, copy: Copy) {
        self.send(Write::Keep(copy));
    }

    /// Pin or unpin the copy `key` names.
    pub(crate) fn pin(&self, key: &str, pinned: bool) {
        self.send(Write::Pin {
            key: key.to_owned(),
            pinned,
        });
    }

    /// Forget the copy `key` names.
    pub(crate) fn forget(&self, key: &str) {
        self.send(Write::Forget(key.to_owned()));
    }

    /// The copies the records hold, when they moved since the last take and show every write
    /// asked for so far: a reading that predates a write would take back what the session shows.
    pub(crate) fn take(&self) -> Option<Vec<Copy>> {
        let sent = self.shared.sent.load(Ordering::SeqCst);
        let mut latest = self.shared.latest.lock_recover();
        let taken = if latest
            .as_ref()
            .is_some_and(|snapshot| snapshot.applied == sent)
        {
            latest.take()
        } else {
            None
        };
        drop(latest);
        taken.map(|snapshot| snapshot.copies)
    }

    /// What the workspace refused since the last take, in words for the person.
    pub(crate) fn take_refused(&self) -> Vec<String> {
        std::mem::take(&mut *self.shared.refused.lock_recover())
    }
}

/// The records' thread: what it last read of them, and the bytes of each copy it holds.
struct Worker {
    store: Arc<dyn Store>,
    device: String,
    readers: String,
    shared: Arc<Shared>,
    wake: tilo_service::Wake,
    /// The change each record was last read at.
    seen: BTreeMap<String, String>,
    /// Each copy's record, by its id.
    records: BTreeMap<String, CopyRecord>,
    /// Each copy's bytes, by their address.
    bytes: HashMap<String, Vec<u8>>,
    /// The copies last handed to the session.
    published: Option<Vec<Copy>>,
    /// Copies made here that the workspace refused to keep: still this device's to paste until
    /// the session ends, and said to the person.
    unkept: Vec<Copy>,
    /// Records this device wrote that the workspace does not list yet, with how many looks
    /// missed them: a write reaches the listing after it is made, and until then the copy is
    /// still the person's.
    landing: BTreeMap<String, u32>,
    /// Records this device forgot that the workspace still lists: they are not read back.
    leaving: BTreeSet<String>,
    /// How many of the session's writes were made.
    applied: u64,
}

impl Worker {
    fn run(mut self, taken: &mpsc::Receiver<Write>) {
        loop {
            let first = match taken.recv_timeout(LOOK_EVERY) {
                Ok(write) => Some(write),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            let mut wrote = false;
            for write in first.into_iter().chain(taken.try_iter()) {
                wrote = true;
                if let Err(refused) = self.write(write) {
                    tracing::warn!(%refused, "the clipboard history was not written");
                    self.shared.refused.lock_recover().push(refused);
                }
                self.applied = self.applied.wrapping_add(1);
            }
            if let Err(error) = self.read() {
                tilo_failure::ignored!(
                    "the records are read again on the next look",
                    tracing::warn!(%error, "the clipboard history was not read")
                );
            }
            self.forget_over_bounds();
            self.publish(wrote);
        }
    }

    /// Make `write` in the person's workspace.
    fn write(&mut self, write: Write) -> Result<(), String> {
        match write {
            Write::Keep(copy) => {
                self.unkept.retain(|unkept| unkept.id != copy.id);
                let kept = self.keep(&copy);
                if kept.is_err() {
                    self.unkept.insert(0, copy);
                    self.unkept.truncate(MAX_COPIES);
                }
                kept
            }
            Write::Pin { key, pinned } => {
                for unkept in &mut self.unkept {
                    if unkept.key() == key {
                        unkept.pinned = pinned;
                    }
                }
                let id = record_id(&key);
                let Some(record) = self.records.get_mut(&id) else {
                    return Ok(());
                };
                record.pinned = pinned;
                self.store
                    .command(Command::Edit {
                        kind: KIND.to_owned(),
                        id,
                        edits: vec![Edit::Set {
                            field: "pinned".to_owned(),
                            value: Value::Bool(pinned),
                        }],
                        stamp: stamp(PIN),
                    })
                    .map(drop)
                    .map_err(|error| format!("The copy was not pinned: {error}"))
            }
            Write::Forget(key) => {
                self.unkept.retain(|unkept| unkept.key() != key);
                self.forget(&record_id(&key))
            }
        }
    }

    /// Keep `copy`: its bytes on the content shelf, then its record naming them.
    fn keep(&mut self, copy: &Copy) -> Result<(), String> {
        if copy.bytes.len() > MAX_COPY_BYTES {
            return Err(format!(
                "A copy of {} is past the {} the clipboard history keeps.",
                sized(
                    u64::try_from(copy.bytes.len()).unwrap_or(u64::MAX),
                    Units::Mebibytes,
                ),
                sized(
                    u64::try_from(MAX_COPY_BYTES).unwrap_or(u64::MAX),
                    Units::Mebibytes,
                )
            ));
        }
        let content = self
            .store
            .keep(&copy.bytes)
            .map_err(|error| format!("The copy's bytes were not kept: {error}"))?;
        let id = record_id(&copy.key());
        let held = self.records.get(&id);
        let record = CopyRecord {
            mime: copy.mime.clone(),
            content: content.clone(),
            size: u64::try_from(copy.bytes.len()).unwrap_or(u64::MAX),
            created_ms: copy.created_ms,
            // Copied once more, a copy keeps what the person made of it.
            pinned: copy.pinned || held.is_some_and(|held| held.pinned),
            device: copy.from.clone().unwrap_or_else(|| self.device.clone()),
        };
        let mut steps = Vec::new();
        if held.is_none() {
            steps.push(Command::Put {
                kind: KIND.to_owned(),
                id: id.clone(),
                resource: Resource {
                    readers: self.readers.clone(),
                    ..Resource::default()
                },
                stamp: stamp(KEEP),
            });
        }
        steps.push(Command::Edit {
            kind: KIND.to_owned(),
            id: id.clone(),
            edits: fields(&record),
            stamp: stamp(KEEP),
        });
        self.store
            .command(Command::Batch(steps))
            .map_err(|error| format!("The copy was not kept: {error}"))?;
        self.bytes.insert(content, copy.bytes.clone());
        self.leaving.remove(&id);
        self.landing.entry(id.clone()).or_insert(0);
        self.records.insert(id, record);
        Ok(())
    }

    /// Forget the copy whose record is `id`.
    fn forget(&mut self, id: &str) -> Result<(), String> {
        if self.records.remove(id).is_none() {
            return Ok(());
        }
        self.landing.remove(id);
        self.leaving.insert(id.to_owned());
        self.store
            .command(Command::Remove {
                kind: KIND.to_owned(),
                id: id.to_owned(),
                stamp: stamp(FORGET),
            })
            .map(drop)
            .map_err(|error| format!("The copy was not forgotten: {error}"))
    }

    /// Forget the oldest unpinned copies past the history's bounds.
    fn forget_over_bounds(&mut self) {
        let records: Vec<(String, CopyRecord)> = self
            .records
            .iter()
            .map(|(id, record)| (id.clone(), record.clone()))
            .collect();
        for id in over_bounds(&records) {
            if let Err(refused) = self.forget(&id) {
                self.shared.refused.lock_recover().push(refused);
            }
        }
    }

    /// Read the records that changed since the last read.
    fn read(&mut self) -> Result<(), String> {
        let newest = match self.store.command(Command::Newest {
            within: WITHIN.to_owned(),
            limit: LISTED,
        })? {
            Reply::Newest { versions, .. } => versions,
            other => return Err(format!("the store answered {other:?}")),
        };
        let mut listed: BTreeMap<String, String> = newest
            .into_iter()
            .filter(|(kind, id, _)| kind == KIND && key_of(id).is_some())
            .map(|(_, id, version)| (id, version.change))
            .collect();
        // A forgotten copy is gone here once forgotten, however long the listing still names it.
        self.leaving.retain(|id| listed.contains_key(id));
        listed.retain(|id, _| !self.leaving.contains(id));
        // A copy written here stays until the listing names it.
        self.landing.retain(|id, missed| {
            if listed.contains_key(id) {
                return false;
            }
            *missed = missed.saturating_add(1);
            if *missed == UNLISTED_LOOKS {
                tracing::warn!(
                    record = %id,
                    "a copy kept in the person's workspace is not listed there yet"
                );
            }
            true
        });
        let changed: Vec<String> = listed
            .iter()
            .filter(|(id, change)| self.seen.get(*id) != Some(*change))
            .map(|(id, _)| id.clone())
            .collect();
        let landing = &self.landing;
        self.records
            .retain(|id, _| listed.contains_key(id) || landing.contains_key(id));
        if !changed.is_empty() {
            let contents = match self.store.command(Command::Contents {
                kind: KIND.to_owned(),
                ids: changed.clone(),
            })? {
                Reply::Contents(contents) => contents,
                other => return Err(format!("the store answered {other:?}")),
            };
            for (id, content) in changed.iter().zip(contents) {
                // A forgotten copy has no content; one whose content is no copy's is left out.
                let record = content.and_then(|content| {
                    serde_json::from_value::<CopyRecord>(content)
                        .inspect_err(|error| {
                            tracing::warn!(%error, record = %id, "a clipboard record is no copy");
                        })
                        .ok()
                });
                match record {
                    Some(record) => {
                        self.records.insert(id.clone(), record);
                    }
                    None => {
                        self.records.remove(id);
                    }
                }
            }
        }
        self.seen = listed;
        Ok(())
    }

    /// Hand the session the copies whose bytes are here, newest first, when they moved or
    /// `wrote` made a write it waits to see.
    fn publish(&mut self, wrote: bool) {
        let mut copies = Vec::with_capacity(self.records.len());
        for record in self.records.values() {
            let bytes = if let Some(bytes) = self.bytes.get(&record.content) {
                bytes.clone()
            } else {
                // Asked of the person's other devices when this one lacks them: a later look
                // finds them.
                let Some(bytes) = self.store.read(&record.content) else {
                    continue;
                };
                self.bytes.insert(record.content.clone(), bytes.clone());
                bytes
            };
            let mut copy = Copy::new(&record.mime, bytes, record.created_ms);
            copy.pinned = record.pinned;
            copy.from = (record.device != self.device).then(|| record.device.clone());
            copies.push(copy);
        }
        for unkept in &self.unkept {
            if !copies.iter().any(|copy| copy.id == unkept.id) {
                copies.push(unkept.clone());
            }
        }
        copies.sort_by_key(|copy| std::cmp::Reverse((copy.created_ms, copy.id)));
        let kept: std::collections::HashSet<&str> = self
            .records
            .values()
            .map(|record| record.content.as_str())
            .collect();
        self.bytes
            .retain(|address, _| kept.contains(address.as_str()));
        if !wrote && self.published.as_ref() == Some(&copies) {
            return;
        }
        self.published = Some(copies.clone());
        *self.shared.latest.lock_recover() = Some(Snapshot {
            copies,
            applied: self.applied,
        });
        (self.wake)();
    }
}

/// The edits that write `record` whole into its record's content.
fn fields(record: &CopyRecord) -> Vec<Edit> {
    let Ok(Value::Object(fields)) = serde_json::to_value(record) else {
        return Vec::new();
    };
    fields
        .into_iter()
        .map(|(field, value)| Edit::Set { field, value })
        .collect()
}

/// The stamp of a write by the clipboard's `verb`.
fn stamp(verb: &str) -> Stamp {
    Stamp {
        verb: verb.to_owned(),
        invocation: uuid::Uuid::new_v4().to_string(),
        moment: tilo_clock::try_unix_now_ns().unwrap_or_default(),
        ..Stamp::default()
    }
}

#[cfg(test)]
#[path = "records_tests.rs"]
pub(super) mod tests;
