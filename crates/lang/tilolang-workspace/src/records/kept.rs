//! A record's reading kept between asks: the record opened once for the person who reads it, on a
//! thread of its own (what a host holds stays on the thread that made it), and read again only
//! where the workspace's writes moved it since the last ask. A page asked after a write costs
//! about a page, not an open of the record and a page.

use std::collections::hash_map::Entry;
use std::collections::{BTreeSet, HashMap};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use collab_types::store::MovedRecord;
use tilo_action_policy::WorkspacePolicy;
use tilo_workspace_service::workspaces::ResourceWrite;
use tokio::sync::broadcast::{Receiver, error::TryRecvError};

use super::{Opened, Record};

/// How long a reading nobody asked of stays open: a caller listing a record a page at a time asks
/// again within it, and one that went away gives the memory back.
const IDLE: Duration = Duration::from_secs(120);

/// The record of an app in a workspace, as one person reads it.
type Key = (String, String, String);

/// What a reading's thread runs: an ask, which answers its caller itself.
type Ask = Box<dyn FnOnce(&mut Option<Reading>) + Send>;

type Threads = Arc<Mutex<HashMap<Key, mpsc::Sender<Ask>>>>;

/// Two stores can hold the same record for the same person. Each
/// must open its own reading and release it when that store stops.
#[derive(Default)]
pub(crate) struct Kept {
    stores: Mutex<Vec<Store>>,
}

struct Store {
    stopped: tokio::sync::watch::Receiver<bool>,
    threads: Threads,
}

impl Kept {
    fn threads(&self, stopped: tokio::sync::watch::Receiver<bool>) -> Result<Threads, String> {
        let mut stores = self
            .stores
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *stopped.borrow() {
            return Err("the workspace stopped serving this record".to_owned());
        }
        if let Some(store) = stores
            .iter()
            .find(|store| store.stopped.same_channel(&stopped))
        {
            return Ok(Arc::clone(&store.threads));
        }
        let threads = Threads::default();
        stores.push(Store {
            stopped,
            threads: Arc::clone(&threads),
        });
        drop(stores);
        Ok(threads)
    }

    pub(crate) fn release_stopped(&self) {
        self.stores
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|store| !*store.stopped.borrow());
    }
}

/// A record opened for its reader, with the writes the workspace told of since it was read.
struct Reading {
    opened: Opened,
    /// A continuation belongs to this reading, including its reader and policy.
    /// Reopening after eviction or restart cannot reuse a previous reading's mark.
    revision: String,
    /// The policy it was opened under: a reading under another is opened again.
    policy: Option<Arc<WorkspacePolicy>>,
    /// The workspace's writes, subscribed to before the record was opened, so none it missed.
    writes: Receiver<ResourceWrite>,
}

impl Kept {
    /// `read` of `app`'s `record` under `policy`, on the reading kept for it: opened by `open`
    /// when none is kept or the policy moved, else read again where the workspace's writes moved
    /// it since. `None` when the record does not open.
    ///
    /// # Panics
    /// `read` or `open` panicked: the panic goes on in the caller, and the reading is opened
    /// again by the next ask.
    pub(crate) fn read<R: Send + 'static>(
        &self,
        record: Record,
        policy: Option<Arc<WorkspacePolicy>>,
        open: impl FnOnce(Record, Option<Arc<WorkspacePolicy>>) -> Result<Opened, String>
        + Send
        + 'static,
        read: impl FnOnce(&Opened, &str) -> R + Send + 'static,
    ) -> Result<R, String> {
        let key = (
            record.workspace().to_owned(),
            record.app().to_owned(),
            record.reader().to_owned(),
        );
        let readers = self.threads(record.stops_changed())?;
        let (answer, answered) = mpsc::sync_channel(1);
        let ask: Ask = Box::new(move |kept: &mut Option<Reading>| {
            let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let reading = current(kept, record, policy, open)?;
                Ok(read(&reading.opened, &reading.revision))
            }));
            if ran.is_err() {
                *kept = None;
            }
            let _ = answer.send(ran);
        });
        let mut threads = readers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Sent under the lock: a thread that goes idle leaves the map under it, and runs what was
        // sent before it left.
        let sender = match threads.entry(key) {
            Entry::Occupied(kept) => kept.into_mut(),
            Entry::Vacant(none) => {
                let key = none.key().clone();
                none.insert(spawn(&readers, key)?)
            }
        };
        let sent = sender.send(ask).is_ok();
        drop(threads);
        drop(readers);
        if !sent {
            return Err("a record's reading stopped before it was asked".to_owned());
        }
        match answered.recv() {
            Ok(Ok(read)) => read,
            Ok(Err(panic)) => std::panic::resume_unwind(panic),
            Err(_) => Err("a record's reading stopped before it answered".to_owned()),
        }
    }
}

/// The reading `kept` holds, read again where the workspace's writes moved it, or `record` opened
/// by `open` when none is kept, it fell too far behind the writes, or the policy moved.
fn current(
    kept: &mut Option<Reading>,
    record: Record,
    policy: Option<Arc<WorkspacePolicy>>,
    open: impl FnOnce(Record, Option<Arc<WorkspacePolicy>>) -> Result<Opened, String>,
) -> Result<&Reading, String> {
    if kept
        .as_ref()
        .is_some_and(|reading| reading.policy.as_deref() != policy.as_deref())
    {
        *kept = None;
    }
    if let Some(reading) = kept.as_mut() {
        caught_up(reading, record.workspace(), record.app());
    } else {
        // Subscribed first: a write told while the record opens is read again by the next ask.
        let writes = record.writes();
        let opened = open(record, policy.clone())?;
        *kept = Some(Reading {
            opened,
            revision: uuid::Uuid::new_v4().to_string(),
            policy,
            writes,
        });
    }
    kept.as_ref()
        .ok_or_else(|| "the record's reading was not kept".to_owned())
}

/// Whether another app's store write can touch a type this reading loads, including
/// imports and roots it has not listed yet. An opaque parent id tells us no type:
/// keep the notice and let the store invalidate that parent's document.
fn shared_record(kinds: &tilolang_tilo::resources::Kinds, record: &str) -> bool {
    if let Some((kind, _)) = collab_types::store_content_resource(record) {
        return kinds.of_kind(kind).is_some();
    }
    let Some(owner) = collab_types::placed_owner(record) else {
        return false;
    };
    if let Some(ty) = tilolang_tilo::runtime::store::doc_of(owner).strip_prefix("root-") {
        return kinds.get(ty).is_some();
    }
    kinds.of_kind(owner).is_some() || collab_types::app_surface::app_of_kind(owner).is_none()
}

/// Tell `reading`'s store what the workspace's writes to `app`'s record of `workspace` moved
/// since it last read them: those documents are read again, and the rest stands. A reading that
/// fell behind more writes than were kept for it forgets all it read.
fn caught_up(reading: &mut Reading, workspace: &str, app: &str) {
    let store = reading.opened.host().store();
    let mut moved = BTreeSet::new();
    let mut whole = false;
    loop {
        match reading.writes.try_recv() {
            Ok(write) if write.workspace == workspace => {
                let records = std::iter::once(&write.record).chain(write.together.iter());
                for record in records {
                    // Store documents are shared. An action through another app can
                    // change a collection this reading already published.
                    if write.app != app && !shared_record(&store.kinds(), record) {
                        continue;
                    }
                    // The app's own document is no store's: whatever it held may have moved.
                    if record.is_empty() {
                        whole = true;
                    } else {
                        moved.insert(record.clone());
                    }
                }
            }
            Ok(_) => {}
            Err(TryRecvError::Lagged(_)) => whole = true,
            Err(TryRecvError::Empty | TryRecvError::Closed) => break,
        }
    }
    if whole || !moved.is_empty() {
        reading.revision = uuid::Uuid::new_v4().to_string();
    }
    if whole {
        store.moved();
    } else {
        let moved: Vec<MovedRecord> = moved.into_iter().map(MovedRecord::whole).collect();
        store.moved_records(&moved);
    }
}

/// The thread a reading of `key` is kept on, until nobody asks of it for [`IDLE`].
///
/// # Errors
/// The device gives no thread.
fn spawn(threads: &Threads, key: Key) -> Result<mpsc::Sender<Ask>, String> {
    let (sender, asks) = mpsc::channel::<Ask>();
    // The worker must not own the sender it waits on. Dropping the
    // store disconnects the channel once outstanding asks have run.
    let threads = Arc::downgrade(threads);
    std::thread::Builder::new()
        .name("tl-record-reading".to_owned())
        .spawn(move || {
            let mut reading = None;
            loop {
                match asks.recv_timeout(IDLE) {
                    Ok(ask) => ask(&mut reading),
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        if let Some(threads) = threads.upgrade() {
                            threads
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .remove(&key);
                        }
                        // What was sent before it left the map is still answered.
                        while let Ok(ask) = asks.try_recv() {
                            ask(&mut reading);
                        }
                        return;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            }
        })
        .map_err(|error| format!("a record's reading has no thread: {error}"))?;
    Ok(sender)
}

#[cfg(test)]
#[test]
fn record_page_withdrawal_is_not_an_empty_or_stale_listing() {
    use super::provided::provider_page;
    use tilo_actions::remote::{ActionCallError, CataloguePage};
    let kept = Kept::default();
    let (stop, store) = tokio::sync::watch::channel(false);
    let ask = || {
        provider_page(
            "so.tilo.tasks",
            kept.threads(store.clone()).ok().map(|_| CataloguePage {
                exhausted: true,
                ..CataloguePage::default()
            }),
        )
    };
    assert!(ask().is_ok_and(|page| page.exhausted && page.rows.is_empty()));
    let stale = CataloguePage::stale("next".to_owned());
    assert!(provider_page("so.tilo.tasks", Some(stale.clone())).is_ok_and(|page| page == stale));
    stop.send_replace(true);
    kept.release_stopped();
    assert!(matches!(ask(), Err(ActionCallError::Unavailable { .. })));
}
