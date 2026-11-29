//! A route's record as the device's store keeps it. The app holds its own copy of the record
//! and nothing else: what it changes goes to the store as its own changes
//! (`collab_types::store::wire::Command::RecordChange`), and when the record changes elsewhere
//! the store says so on the route's context feed and the app asks for the changes it lacks
//! (`Command::RecordChanges`), once per notice. Both travel in pages of at most
//! [`RECORD_PAGE_BYTES`]. The store reads, decides, seals and signs; the app holds no key for
//! its record.

use std::str::FromStr as _;
use std::sync::atomic::AtomicBool;

use automerge::ChangeHash;
use collab_types::DocumentMutation;
use collab_types::store::wire::{
    Bytes, Command, RECORD_PAGE_BYTES, RecordPage, RecordPages, Reply,
};
use tilo_lock::MutexRecover as _;

use super::{BridgeState, CollabEvent, DocumentPublicationError, InboundBridge, RouteSpec};

/// Why a route waits for its record: the store has not opened the workspace it belongs to yet.
const ON_ITS_WAY: &str = "the document has not reached this device yet";
/// Why a route waits for its record: no device of the workspace that is here holds it.
const NOT_HELD: &str = "no device of the workspace that is here holds the document";

/// The heads of everything both the app and the store hold of a route's record: what the app
/// asks past, and what its own accepted changes move on.
#[derive(Clone, Default)]
pub(super) struct Frontier(std::sync::Arc<std::sync::Mutex<Vec<ChangeHash>>>);

impl Frontier {
    fn heads(&self) -> Vec<String> {
        self.0
            .lock_recover()
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    /// The store sent everything up to `heads`.
    fn reached(&self, heads: Vec<ChangeHash>) {
        *self.0.lock_recover() = heads;
    }

    /// The store took `changes`: they, and what they build on, are in both.
    fn took(&self, changes: &[automerge::Change]) {
        let mut heads = self.0.lock_recover();
        heads.extend(changes.iter().map(automerge::Change::hash));
        let built_on: std::collections::HashSet<ChangeHash> = changes
            .iter()
            .flat_map(|change| change.deps().iter().copied())
            .collect();
        heads.retain(|head| !built_on.contains(head));
        heads.sort_unstable();
        heads.dedup();
    }
}

/// What following a route's record holds: the task that reads it, ended with the route.
pub(super) struct Follower {
    task: tokio::task::AbortHandle,
}

impl Drop for Follower {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Ask the store for `spec`'s chain-head record: a name for whichever part of the chain is the
/// newest, which holds nothing of its own and so is neither read nor followed here. The store
/// holds no record under the head's id; the part arrives on the part's own route. Answered with
/// nothing, the chain has no part at all, which the app is told
/// ([`CollabEvent::ResourceUnavailable`]) so that it starts the first.
pub(super) async fn ask_head(
    channel: &runtime_collab::RecordHandle,
    spec: &RouteSpec,
    inbound_tx: &InboundBridge,
) -> Result<(), String> {
    let key = spec.channel_id();
    match read(channel, &Frontier::default()).await {
        // The store holds no such record: the chain has no part here.
        Read::Absent | Read::Done(None) => {
            if !inbound_tx
                .send_durable(CollabEvent::ResourceUnavailable {
                    route: spec.clone(),
                })
                .await
            {
                return Err("record event queue closed".into());
            }
            Ok(())
        }
        // The workspace is still opening, or a store keeps the head whole: the part arrives
        // on its own route, which wakes the app.
        Read::Pending => {
            inbound_tx
                .state
                .document_reads
                .arriving(&key, Some(ON_ITS_WAY));
            Ok(())
        }
        Read::Done(Some(_)) => Ok(()),
        Read::Failed(error) => Err(error),
    }
}

/// Wait until the app took the route's staged read in, or the connection closed.
#[allow(
    clippy::future_not_send,
    reason = "driven only on the shovel thread's LocalSet, whose route state is not Send"
)]
async fn await_taken(inbound: &InboundBridge, key: &str) {
    loop {
        let Some(read) = inbound.state.document_reads.unapplied(key) else {
            return;
        };
        let taken = read.taken_wake();
        tokio::pin!(taken);
        // Enabled before looking, so a merge in between is not missed.
        taken.as_mut().enable();
        if inbound.state.document_reads.unapplied(key).is_none() || !inbound.state.is_healthy() {
            return;
        }
        tokio::select! {
            () = &mut taken => {}
            () = inbound.state.document_reads.reader_wake() => {}
        }
    }
}

/// Publish (or withdraw) the readiness of the route `ready` names, and wake whatever waits on
/// it.
fn set_ready(inbound: &InboundBridge, ready: &AtomicBool, value: bool) {
    if inbound.state.document_reads.set_ready(ready, value) {
        inbound.state.document_reads.progressed();
        inbound.state.notify_events();
    }
}

/// Whether a route's join waits for its first read of the record.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FirstRead {
    /// The join ends with the read: the store's refusal or a lost connection ends it with its
    /// reason.
    Awaited,
    /// The join ends before the read: the read follows on the route's own task, and the route's
    /// readiness, which gates the actions it carries, waits for the app to take it in.
    Followed,
}

/// Read `spec`'s record as its route opens, deliver what the store holds of it, and say whether
/// the app taking it in is what publishes the route's readiness, and whether the store holds no
/// record under the route's id.
#[allow(
    clippy::future_not_send,
    reason = "driven only on the shovel thread's LocalSet, whose route state is not Send"
)]
async fn first_read(
    channel: &runtime_collab::RecordHandle,
    spec: &RouteSpec,
    frontier: &Frontier,
    ready: &std::sync::Arc<AtomicBool>,
    inbound_tx: &InboundBridge,
) -> Result<(bool, bool), String> {
    let key = spec.channel_id();
    // A first read with changes publishes the route's readiness once the app took it in.
    let mut await_first = false;
    let mut absent = false;
    match read(channel, frontier).await {
        Read::Pending => inbound_tx
            .state
            .document_reads
            .arriving(&key, Some(ON_ITS_WAY)),
        Read::Absent => {
            inbound_tx
                .state
                .document_reads
                .arriving(&key, Some(NOT_HELD));
            absent = true;
            set_ready(inbound_tx, ready, true);
            if !inbound_tx
                .send_durable(CollabEvent::ResourceUnavailable {
                    route: spec.clone(),
                })
                .await
            {
                return Err("record event queue closed".into());
            }
        }
        Read::Done(mutation) => {
            inbound_tx.state.document_reads.arriving(&key, None);
            if let Some(mutation) = mutation {
                inbound_tx
                    .state
                    .document_reads
                    .stage_first(&key, ready, mutation.clone())?;
                let event = CollabEvent::Document {
                    route: spec.clone(),
                    mutation,
                };
                if !inbound_tx.send_document(event).await {
                    return Err("record event queue closed".into());
                }
                // The route is ready once the app took the read in, not when it was sent: an
                // action that runs before the window applied its record acts on the old one.
                await_first = true;
            }
            if !await_first {
                set_ready(inbound_tx, ready, true);
            }
        }
        Read::Failed(error) => return Err(error),
    }
    Ok((await_first, absent))
}

/// Read `spec`'s record as its route opens, deliver what the store holds of it, and follow the
/// store's notices from then on. With [`FirstRead::Awaited`] the first read decides whether the
/// route joins; with [`FirstRead::Followed`] the route is joined at once and the read is its
/// first notice.
#[allow(
    clippy::future_not_send,
    reason = "driven only on the shovel thread's LocalSet, whose route state is not Send"
)]
pub(super) async fn join(
    channel: runtime_collab::RecordHandle,
    spec: RouteSpec,
    frontier: Frontier,
    ready: std::sync::Arc<AtomicBool>,
    changed: std::rc::Rc<tokio::sync::Notify>,
    inbound_tx: InboundBridge,
    first: FirstRead,
) -> Result<Follower, String> {
    let key = spec.channel_id();
    let awaited = match first {
        FirstRead::Awaited => {
            Some(first_read(&channel, &spec, &frontier, &ready, &inbound_tx).await?)
        }
        FirstRead::Followed => None,
    };
    let notices = std::rc::Rc::clone(&changed);
    let task = tokio::task::spawn_local(async move {
        let (await_first, mut absent) = match awaited {
            Some(read) => read,
            None => match first_read(&channel, &spec, &frontier, &ready, &inbound_tx).await {
                Ok(read) => read,
                // The route stands and its record cannot be read: whoever waits for the read is
                // told why. A route replaced meanwhile is joined by its own next read.
                Err(error) => {
                    if inbound_tx.state.document_reads.current(&key, &ready) {
                        inbound_tx.state.document_reads.join_failed(&key, error);
                        inbound_tx.state.notify_events();
                    }
                    return;
                }
            },
        };
        if await_first {
            await_taken(&inbound_tx, &key).await;
            set_ready(&inbound_tx, &ready, true);
        }
        loop {
            notices.notified().await;
            match read(&channel, &frontier).await {
                Read::Pending => {
                    inbound_tx
                        .state
                        .document_reads
                        .arriving(&key, Some(ON_ITS_WAY));
                    set_ready(&inbound_tx, &ready, false);
                }
                Read::Absent => {
                    inbound_tx
                        .state
                        .document_reads
                        .arriving(&key, Some(NOT_HELD));
                    set_ready(&inbound_tx, &ready, true);
                    if !std::mem::replace(&mut absent, true)
                        && !inbound_tx
                            .send_durable(CollabEvent::ResourceUnavailable {
                                route: spec.clone(),
                            })
                            .await
                    {
                        return;
                    }
                }
                Read::Done(mutation) => {
                    absent = false;
                    inbound_tx.state.document_reads.arriving(&key, None);
                    if let Some(mutation) = mutation {
                        let _ = inbound_tx.state.document_reads.stage_first(
                            &key,
                            &ready,
                            mutation.clone(),
                        );
                        let event = CollabEvent::Document {
                            route: spec.clone(),
                            mutation,
                        };
                        if !inbound_tx.send_document(event).await {
                            return;
                        }
                    }
                    set_ready(&inbound_tx, &ready, true);
                }
                Read::Failed(error) => {
                    tracing::warn!(
                        app = %spec.app_id,
                        record = spec.document.as_deref().unwrap_or(""),
                        %error,
                        "collab: the record's changes could not be read; read again at its next change"
                    );
                }
            }
        }
    });
    Ok(Follower {
        task: task.abort_handle(),
    })
}

/// Why a read of the record brought nothing.
enum Read {
    /// The workspace that holds it has not opened on this device yet.
    Pending,
    /// The store holds no record under the route's id: the app starts its own, or shows it
    /// unavailable until a notice says it arrived.
    Absent,
    /// The changes past the frontier, or none when the store holds nothing more.
    Done(Option<DocumentMutation>),
    Failed(String),
}

async fn read(channel: &runtime_collab::RecordHandle, frontier: &Frontier) -> Read {
    let after = frontier.heads();
    let (mut pages, mut from) = (RecordPages::default(), 0);
    let (changes, heads) = loop {
        let command = Command::RecordChanges {
            record: None,
            after: after.clone(),
            from,
        };
        let reply = match ask(channel, &command).await {
            Ok(reply) => reply,
            Err(error) => return Read::Failed(error.to_string()),
        };
        match pages.join(reply) {
            Ok(RecordPage::From(next)) => from = next,
            Ok(RecordPage::Pending) => return Read::Pending,
            Ok(RecordPage::Absent) => return Read::Absent,
            Ok(RecordPage::Done { changes, heads }) => break (changes, heads),
            Err(reply) => return Read::Failed(format!("the store answered {reply:?}")),
        }
    };
    let heads = match heads
        .iter()
        .map(|head| ChangeHash::from_str(head))
        .collect::<Result<Vec<_>, _>>()
    {
        Ok(heads) => heads,
        Err(error) => return Read::Failed(error.to_string()),
    };
    frontier.reached(heads);
    Read::Done((!changes.is_empty()).then_some(DocumentMutation::Incremental(changes)))
}

/// Hand the store `mutation`, the app's own changes of `route`'s record, as the changes it
/// carries: a record's first write is every change it holds, from none. They go in runs of at
/// most [`RECORD_PAGE_BYTES`], in order, each but the last with `more`; every run names
/// `commit`, the action they are one part of. Every failure is recorded on the bridge before
/// this returns; a refusal is the store's answer about these changes alone, and the bridge
/// stays open.
#[allow(
    clippy::future_not_send,
    reason = "driven only on the shovel thread's LocalSet, whose route state is not Send"
)]
pub(super) async fn write(
    channel: &runtime_collab::RecordHandle,
    route: &RouteSpec,
    frontier: &Frontier,
    mutation: &DocumentMutation,
    commit: Option<collab_types::WorkspaceCommit>,
    state: &BridgeState,
) -> Result<(), DocumentPublicationError> {
    // The app's own changes, read where it made them. Bytes that are no change are the app's
    // own fault, about this change alone.
    let changes = automerge::Automerge::parse_changes(mutation.data())
        .map_err(|error| state.publication_failed("record change", error, false))?;
    let bytes: Vec<u8> = changes
        .iter()
        .flat_map(|change| change.raw_bytes().iter().copied())
        .collect();
    let runs: Vec<&[u8]> = bytes.chunks(RECORD_PAGE_BYTES).collect();
    for (index, run) in runs.iter().enumerate() {
        let command = Command::RecordChange {
            record: None,
            changes: Bytes(run.to_vec()),
            more: index + 1 < runs.len(),
            commit: commit.clone(),
        };
        match ask(channel, &command).await {
            Ok(Reply::Written) => {}
            Ok(other) => {
                return Err(state.publication_failed(
                    "record change",
                    format!("the store answered {other:?}"),
                    true,
                ));
            }
            Err(Asked::Refused(error)) => {
                state.note_refused_change(route, "record change", &error);
                return Err(DocumentPublicationError::Refused(format!(
                    "record change: {error}"
                )));
            }
            Err(error) => return Err(state.publication_failed("record change", error, true)),
        }
    }
    frontier.took(&changes);
    state.change_sent(route);
    Ok(())
}

/// Why a store command was not answered.
enum Asked {
    /// The store read it and would not take it.
    Refused(String),
    /// No answer, or one that does not read: the outcome is unknown.
    Lost(String),
}

impl std::fmt::Display for Asked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(reason) | Self::Lost(reason) => f.write_str(reason),
        }
    }
}

async fn ask(channel: &runtime_collab::RecordHandle, command: &Command) -> Result<Reply, Asked> {
    let bytes = serde_json::to_vec(command).map_err(|error| Asked::Lost(error.to_string()))?;
    let reply = channel
        .resource_command(&bytes)
        .await
        .map_err(|error| match error {
            runtime_portal::NotAvailable::Refused(reason) => Asked::Refused(reason),
            error => Asked::Lost(error.to_string()),
        })?;
    serde_json::from_slice(&reply).map_err(|error| Asked::Lost(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use automerge::transaction::Transactable as _;

    #[test]
    fn the_frontier_moves_past_what_the_store_took() {
        let mut doc = automerge::AutoCommit::new();
        doc.put(automerge::ROOT, "a", 1).unwrap();
        doc.commit();
        let first = doc.get_heads();
        doc.put(automerge::ROOT, "a", 2).unwrap();
        doc.commit();
        let frontier = Frontier::default();
        frontier.reached(first.clone());
        let taken = automerge::Automerge::parse_changes(&doc.save_after(&first)).unwrap();
        frontier.took(&taken);
        assert_eq!(
            frontier.heads(),
            doc.get_heads()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            "the change the store took replaces the head it built on"
        );
    }
}
