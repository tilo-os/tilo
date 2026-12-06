//! The asked records that wait, kept in each workspace as its `tilo.invocations` record
//! ([`RECORD`]), a resource of the workspace's store of the kind [`KIND`]: every call that waits
//! for its person's yes, by its invocation, with what admitting it again needs. The record syncs
//! as every resource of the workspace does, so a call that waits stays suspended in it across the
//! host's restarts, and the host reads the calls back from it when it starts.
//!
//! A call only the person's root signs is kept there by the device that keeps no root, for one
//! that does ([`tilo_actions::remote::asked::AT_ROOT`]): every device follows the record
//! ([`Workspaces::follow_asked_at_root`]), so a root-holding device takes the call up when it
//! comes online, and the device that asked reads how it went once it ran.

use std::sync::{Arc, Weak};
use std::time::Duration;

use automerge::transaction::Transactable as _;
use automerge::{ObjType, ROOT, ReadDoc as _, Value};
use tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER;
use tilo_actions::remote::asked::{
    AT_ROOT, AskedDispatch, AskedFacts, AskedKeeping, KeptAsk, KeptPart, KeptParts, RecordRef,
};
use tilo_actions::remote::{Caller, InvokeRequest};
use tilo_actions::{InvocationId, InvocationUpdate};
use tilo_lock::MutexRecover as _;

use super::{WeakWorkspaces, Workspaces};

/// The record of a workspace's invocations that keeps those waiting for their person's yes:
/// a map from each one's id to the call as it was asked ([`KeptAsk`]).
pub(crate) const RECORD: &str = "asked";
/// The kind the record is, as [`surface`] declares it.
pub(crate) const KIND: &str = "tilo.invocations.asked";
/// Where the record keeps the calls: each one's id to the call as it was asked, as JSON,
/// written once by the device that asks and never replaced.
const CALLS: &str = "calls";
/// The device that keeps the person's root and asks them the call, by its key, once it took the
/// record in: what tells the device that asked the call reached the root.
const SEEN: &str = "seen";
/// The device that takes the call to run it, by its key, written before it runs.
const TAKEN: &str = "taken";
/// How the call ended where it ran, as JSON.
const OUTCOME: &str = "outcome";
/// The arguments its person changed when they answered, as JSON: what runs, and what a device
/// that takes the call again after a restart runs.
const EDITED: &str = "edited";
/// Every part of the record, by the name it keeps them under.
const PARTS: [&str; 5] = [CALLS, SEEN, TAKEN, OUTCOME, EDITED];
/// What [`WORKSPACE_INVOCATIONS_PROVIDER`] declares its records are, so every holder's store keeps them: the
/// surface's compiled form.
pub(crate) fn surface() -> String {
    collab_types::surface::canonical(&serde_json::json!({
        "format": 2,
        "resources": [{
            "kind": KIND,
            "label": "Asked calls",
            "version": 2,
            "fields": PARTS
                .iter()
                .map(|part| serde_json::json!({ "path": part, "type": { "map": "text" } }))
                .collect::<Vec<_>>(),
            "verbs": [{ "id": "type", "kind": "undoable" }],
        }],
    }))
}

/// The code a call ends with whose question could not be kept ([`UNKEPT`]).
pub const UNKEPT_CODE: &str = "unkept";

/// What a call whose question could not be kept for the person ends with.
pub(crate) const UNKEPT: &str = "The question could not be kept where the person's device that \
     keeps their identity reads it, so nothing waits for their answer";

/// Why a call kept for a device that keeps the person's root did not end there, for the device
/// that kept it and waits on it ([`Workspaces::ask_at_root`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotAtRoot {
    /// No device that keeps the root took it in within the time given: none was reached.
    Unreached(Duration),
    /// It reached one, and the person did not answer there within the time given.
    Unanswered(Duration),
    /// Its record could not be written here, for the reason given.
    Unkept(String),
}

/// What keeps nothing beside a call this device kept for the root, and admits nothing: it runs
/// there.
struct RunsThere;

impl AskedDispatch for RunsThere {
    fn context(&self, _: InvocationId) -> serde_json::Value {
        serde_json::Value::Null
    }

    fn readmit(
        &self,
        _: &Caller,
        _: InvokeRequest,
        _: &serde_json::Value,
    ) -> Result<(), tilo_actions::remote::ActionCallError> {
        Err(tilo_actions::remote::ActionCallError::Refused {
            reason: "it is answered on a device that keeps your identity".to_owned(),
        })
    }

    fn declined(
        &self,
        _: &Caller,
        _: InvocationId,
    ) -> Result<(), tilo_actions::remote::ActionCallError> {
        Ok(())
    }
}

/// Forgets, when dropped, that this device waits on the call it kept for the root.
struct Awaited<'a>(&'a Workspaces, InvocationId);

impl Drop for Awaited<'_> {
    fn drop(&mut self) {
        self.0.inner.awaited_at_root.lock_recover().remove(&self.1);
    }
}

/// One change to a workspace's record of the calls that wait.
enum Change {
    /// `parts` of the call, written by the device that says them: the ask itself, once, and each
    /// mark beside it.
    Keep(Box<KeptAsk>, KeptParts),
    Forget(RecordRef),
}

impl Change {
    /// The record this change is kept under, in `at`'s workspace.
    fn record(&self) -> &str {
        match self {
            Self::Keep(ask, _) => &ask.at.record,
            Self::Forget(at) => &at.record,
        }
    }

    fn workspace(&self) -> &str {
        match self {
            Self::Keep(ask, _) => &ask.at.workspace,
            Self::Forget(at) => &at.workspace,
        }
    }
}

/// The calls that wait, written into their workspaces' records in the order they were asked
/// and answered.
struct KeptInRecords {
    changes: tokio::sync::mpsc::UnboundedSender<Change>,
}

impl AskedKeeping for KeptInRecords {
    fn keep(&self, ask: &KeptAsk, parts: KeptParts) {
        if self
            .changes
            .send(Change::Keep(Box::new(ask.clone()), parts))
            .is_err()
        {
            tracing::error!(record = %ask.at.record, "the host's workspaces stopped: an asked call is not kept across a restart");
        }
    }

    fn forget(&self, at: &RecordRef) {
        if self.changes.send(Change::Forget(at.clone())).is_err() {
            tracing::error!(record = %at.record, "the host's workspaces stopped: an answered call stays kept");
        }
    }
}

/// The document that holds a workspace's record of the calls that wait: the one record a site
/// that keeps the workspace for another operator's person is placed for
/// ([`crate::workspaces::asks_placed`]).
pub(crate) fn asked_document() -> String {
    tilo_resource_store::content_id(collab_types::EVERY_MEMBER, KIND, RECORD)
}

/// Found `workspace`'s record of the calls that wait, empty, where it has none: written by a
/// device of the person's, so a site placed for that record alone has a record to write into.
///
/// # Errors
/// The workspace is not held here, or its store refused the record.
pub(crate) async fn found_record(workspaces: &Workspaces, workspace: &str) -> Result<(), String> {
    workspaces
        .author_record(
            workspace,
            (WORKSPACE_INVOCATIONS_PROVIDER, KIND, RECORD),
            |doc| {
                if doc
                    .get(ROOT, CALLS)
                    .map_err(|error| error.to_string())?
                    .is_none()
                {
                    doc.put_object(ROOT, CALLS, ObjType::Map)
                        .map_err(|error| error.to_string())?;
                }
                Ok(())
            },
        )
        .await
}

/// Write `change` into its workspace's record, as this host, or as the device it was placed
/// for that record with where the workspace is another operator's person's.
async fn write(workspaces: &Workspaces, change: Change) -> Result<(), String> {
    let workspace = change.workspace().to_owned();
    let Some(placed) = workspaces.asks_device(&workspace).await else {
        return write_as(workspaces, workspaces.signing_device(), &change).await;
    };
    let device = placed?;
    // The person's device founds the record as it hands the workspace over, and its content comes
    // here with the workspace's first sync: an ask that comes before it waits for it, as long as
    // a sync takes, and no longer.
    let mut writes = workspaces.document_writes();
    let mut within = std::pin::pin!(tokio::time::sleep(CONTENT_WITHIN));
    loop {
        match write_as(workspaces, Arc::clone(&device), &change).await {
            Err(why) if why.ends_with(super::resources::NOT_HELD_YET) => {
                let arrived = async {
                    loop {
                        match writes.recv().await {
                            Ok(write)
                                if write.workspace != workspace
                                    || write.app != WORKSPACE_INVOCATIONS_PROVIDER => {}
                            Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                                return true;
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => return false,
                        }
                    }
                };
                let arrived = tokio::select! {
                    arrived = arrived => arrived,
                    () = within.as_mut() => false,
                };
                if !arrived {
                    return Err(why);
                }
            }
            written => return written,
        }
    }
}

/// How long a site waits for the record of asked calls the person's device founded to reach it.
const CONTENT_WITHIN: std::time::Duration = std::time::Duration::from_secs(180);

/// [`write`] as `device`.
async fn write_as(
    workspaces: &Workspaces,
    device: Arc<super::MemberDevice>,
    change: &Change,
) -> Result<(), String> {
    let workspace = change.workspace().to_owned();
    // The device that writes the call signs it, so a device that keeps the root knows who asks.
    let stamped;
    let change = match change {
        Change::Keep(ask, parts) if ask.written_by.is_none() => {
            let mut ask = ask.clone();
            let signature = device.signer.sign(ask.signed_bytes()).await;
            let signature = signature.map_err(|error| error.to_string())?;
            ask.written_by = Some((hex::encode(device.device()), hex::encode(signature)));
            stamped = Change::Keep(ask, *parts);
            &stamped
        }
        change => change,
    };
    let record_of = (WORKSPACE_INVOCATIONS_PROVIDER, KIND, RECORD);
    workspaces
        .author_record_as(device, &workspace, record_of, |doc| {
            let record = change.record();
            match change {
                Change::Keep(ask, parts) => {
                    if parts.has(KeptPart::Asked) {
                        // The call as its asker wrote it, once: the marks beside it are other
                        // devices' to write, and its own copy of them is none of the record's.
                        let mut asked = ask.as_ref().clone();
                        asked.seen = None;
                        asked.taken = None;
                        asked.outcome = None;
                        asked.edited = None;
                        let text =
                            serde_json::to_string(&asked).map_err(|error| error.to_string())?;
                        let calls = part(doc, CALLS)?;
                        doc.put(&calls, record, text)
                            .map_err(|error| error.to_string())?;
                    }
                    if parts.has(KeptPart::Seen)
                        && let Some(seen) = &ask.seen
                    {
                        let side = part(doc, SEEN)?;
                        doc.put(&side, record, seen.clone())
                            .map_err(|error| error.to_string())?;
                    }
                    if parts.has(KeptPart::Taken)
                        && let Some(taken) = &ask.taken
                    {
                        let side = part(doc, TAKEN)?;
                        doc.put(&side, record, taken.clone())
                            .map_err(|error| error.to_string())?;
                    }
                    if parts.has(KeptPart::Outcome)
                        && let Some(outcome) = &ask.outcome
                    {
                        let text =
                            serde_json::to_string(outcome).map_err(|error| error.to_string())?;
                        let side = part(doc, OUTCOME)?;
                        doc.put(&side, record, text)
                            .map_err(|error| error.to_string())?;
                    }
                    if parts.has(KeptPart::Edited) {
                        match &ask.edited {
                            Some(edited) => {
                                let text = serde_json::to_string(edited)
                                    .map_err(|error| error.to_string())?;
                                let side = part(doc, EDITED)?;
                                doc.put(&side, record, text)
                                    .map_err(|error| error.to_string())?;
                            }
                            None => {
                                // The person's arguments are gone with the call that ended or
                                // was put back: the key goes, and a record that never had one
                                // writes nothing.
                                if let Some(edited) = kept_map(doc, EDITED)?
                                    && doc
                                        .get(&edited, record)
                                        .map_err(|error| error.to_string())?
                                        .is_some()
                                {
                                    doc.delete(&edited, record)
                                        .map_err(|error| error.to_string())?;
                                }
                            }
                        }
                    }
                    Ok(())
                }
                Change::Forget(_) => {
                    for named in PARTS {
                        let Some(side) = kept_map(doc, named)? else {
                            continue;
                        };
                        if doc
                            .get(&side, record)
                            .map_err(|error| error.to_string())?
                            .is_some()
                        {
                            doc.delete(&side, record)
                                .map_err(|error| error.to_string())?;
                        }
                    }
                    Ok(())
                }
            }
        })
        .await
}

/// The map `doc` keeps `part` under, made where it has none.
fn part(doc: &mut automerge::AutoCommit, part: &str) -> Result<automerge::ObjId, String> {
    match doc.get(ROOT, part).map_err(|error| error.to_string())? {
        Some((Value::Object(ObjType::Map), map)) => Ok(map),
        _ => doc
            .put_object(ROOT, part, ObjType::Map)
            .map_err(|error| error.to_string()),
    }
}

/// Every map `doc` keeps `part` under (including concurrent Automerge conflicts).
fn kept_maps(doc: &automerge::AutoCommit, part: &str) -> Result<Vec<automerge::ObjId>, String> {
    let mut maps = Vec::new();
    for (value, id) in doc.get_all(ROOT, part).map_err(|error| error.to_string())? {
        if matches!(value, Value::Object(ObjType::Map)) {
            maps.push(id);
        }
    }
    Ok(maps)
}

/// The map `doc` keeps `part` under, where it has one.
fn kept_map(doc: &automerge::AutoCommit, part: &str) -> Result<Option<automerge::ObjId>, String> {
    Ok(
        match doc.get(ROOT, part).map_err(|error| error.to_string())? {
            Some((Value::Object(ObjType::Map), map)) => Some(map),
            _ => None,
        },
    )
}

/// The text `doc` keeps under `key` of any map in `maps`, where any keeps one.
fn text_of_any(
    doc: &automerge::AutoCommit,
    maps: &[automerge::ObjId],
    key: &str,
) -> Result<Option<String>, String> {
    for map in maps {
        match doc.get(map, key).map_err(|error| error.to_string())? {
            Some((Value::Scalar(value), _)) => match value.as_ref() {
                automerge::ScalarValue::Str(text) => return Ok(Some(text.to_string())),
                _ => return Err(format!("{key} is no kept call")),
            },
            Some(_) => return Err(format!("{key} is no kept call")),
            None => {}
        }
    }
    Ok(None)
}

/// The calls `bytes`, a workspace's record of them, keeps: the call as it was asked, with each
/// mark written beside it by the device that said it.
fn read(bytes: &[u8]) -> Result<Vec<KeptAsk>, String> {
    let doc = automerge::AutoCommit::load(bytes).map_err(|error| error.to_string())?;
    let calls_maps = kept_maps(&doc, CALLS)?;
    if calls_maps.is_empty() {
        return Ok(Vec::new());
    }
    let (seen, taken, outcome, edited) = (
        kept_maps(&doc, SEEN)?,
        kept_maps(&doc, TAKEN)?,
        kept_maps(&doc, OUTCOME)?,
        kept_maps(&doc, EDITED)?,
    );
    let mut seen_keys = std::collections::HashSet::new();
    let mut kept = Vec::new();
    for calls in &calls_maps {
        for key in doc.keys(calls) {
            if !seen_keys.insert(key.clone()) {
                continue;
            }
            let Some(text) = text_of_any(&doc, std::slice::from_ref(calls), key.as_str())? else {
                return Err(format!("{key} is no kept call"));
            };
            let mut ask: KeptAsk =
                serde_json::from_str(&text).map_err(|error| format!("{key}: {error}"))?;
            // The marks are the record's own keys: a call written before them keeps none of what it
            // once carried inside itself.
            ask.seen = None;
            ask.taken = None;
            ask.outcome = None;
            ask.edited = None;
            ask.seen = text_of_any(&doc, &seen, key.as_str())?;
            ask.taken = text_of_any(&doc, &taken, key.as_str())?;
            ask.outcome = text_of_any(&doc, &outcome, key.as_str())?
                .map(|text| serde_json::from_str(&text))
                .transpose()
                .map_err(|error| format!("{key}: {error}"))?;
            ask.edited = text_of_any(&doc, &edited, key.as_str())?
                .map(|text| serde_json::from_str(&text))
                .transpose()
                .map_err(|error| format!("{key}: {error}"))?;
            kept.push(ask);
        }
    }
    Ok(kept)
}

impl Workspaces {
    /// Where this host keeps the asked calls that wait: each workspace's own record of them,
    /// written in order by a task of the runtime this is called on.
    #[must_use]
    pub fn asked_keeping(&self) -> Arc<dyn AskedKeeping> {
        let (changes, mut written) = tokio::sync::mpsc::unbounded_channel::<Change>();
        let workspaces: WeakWorkspaces = self.downgrade();
        tokio::spawn(async move {
            while let Some(change) = written.recv().await {
                let Some(workspaces) = workspaces.upgrade() else {
                    return;
                };
                let record = match &change {
                    Change::Keep(ask, _) => ask.at.record.clone(),
                    Change::Forget(at) => at.record.clone(),
                };
                let kept = match &change {
                    Change::Keep(ask, _) => Some(ask.clone()),
                    Change::Forget(_) => None,
                };
                let summary = match &change {
                    Change::Keep(ask, parts) => Some((
                        ask.at.workspace.clone(),
                        parts.has(KeptPart::Asked),
                        parts.has(KeptPart::Seen),
                        parts.has(KeptPart::Taken),
                        parts.has(KeptPart::Outcome),
                    )),
                    Change::Forget(_) => None,
                };
                if let Err(why) = write(&workspaces, change).await {
                    tracing::error!(%why, %record, "a workspace's record of its asked calls was not written");
                    // A call nobody can be asked about ends now, telling whoever follows it
                    // why, rather than waiting for an answer that cannot come.
                    if let Some(ask) = kept {
                        workspaces.unkept(*ask, &format!("{UNKEPT}: {why}"));
                    }
                } else if let Some((workspace, asked, seen, taken, outcome)) = summary {
                    tracing::info!(
                        %workspace,
                        %record,
                        asked,
                        seen,
                        taken,
                        outcome,
                        "wrote a workspace's record of its asked calls"
                    );
                }
            }
        });
        Arc::new(KeptInRecords { changes })
    }

    /// Every asked call that waits in the records of the workspaces this host keeps, as
    /// they were kept before it started.
    pub async fn asked_kept(&self) -> Vec<KeptAsk> {
        let mut kept = Vec::new();
        for workspace in self.administered_ids().await {
            match self
                .resource_document(&workspace, WORKSPACE_INVOCATIONS_PROVIDER, RECORD)
                .await
            {
                Ok(None) => {}
                Ok(Some(bytes)) => match read(&bytes) {
                    Ok(calls) => kept.extend(calls),
                    Err(why) => {
                        tracing::error!(%why, %workspace, "a workspace's asked calls could not be read: nobody can answer them");
                    }
                },
                Err(why) => {
                    tracing::error!(%why, %workspace, "a workspace's asked calls could not be read: nobody can answer them");
                }
            }
        }
        kept
    }

    /// Hand `seen` the calls kept in the records of every workspace kept here to be answered at
    /// a device that keeps the person's root ([`tilo_actions::remote::asked::AT_ROOT`]): now,
    /// again on each write to one of those records, whenever a workspace's governance moves or
    /// one is held here (the keys that open a record kept in it may have come), and whenever
    /// presence moves (a device of the person's came online), from a task of the runtime this
    /// is called on.
    pub fn follow_asked_at_root(&self, seen: impl Fn(Vec<KeptAsk>) + Send + 'static) {
        use tokio::sync::broadcast::error::RecvError;

        let workspaces = self.downgrade();
        // Subscribed before the first read, so a change between the two is read again.
        let (mut writes, mut governance) = (self.document_writes(), self.governance_changes());
        let mut holds = self.holds_changed();
        tokio::spawn(async move {
            // One presence wake at a time: made again only once presence moved.
            let mut presence = None;
            loop {
                let moved = presence.get_or_insert_with(|| {
                    let (wake, moved) = tilo_actions::remote::ResourceWake::new();
                    super::on_presence_change(&wake);
                    moved
                });
                let Some(held) = workspaces.upgrade() else {
                    return;
                };
                let asked = held.asked_at_root().await;
                seen(asked);
                drop(held);
                // Whether presence moved: its wake is made again for the next read.
                let present = loop {
                    tokio::select! {
                        write = writes.recv() => match write {
                            // The record's id on the wire is the store's, not its name: any
                            // write to the provider's records reads them again.
                            Ok(write) if write.app == WORKSPACE_INVOCATIONS_PROVIDER => break false,
                            Ok(_) => {}
                            Err(RecvError::Lagged(_)) => break false,
                            Err(RecvError::Closed) => return,
                        },
                        changed = governance.recv() => match changed {
                            Ok(_) | Err(RecvError::Lagged(_)) => break false,
                            Err(RecvError::Closed) => return,
                        },
                        held = holds.changed() => {
                            if held.is_err() {
                                return;
                            }
                            break false;
                        }
                        _ = &mut *moved => break true,
                    }
                };
                if present {
                    presence = None;
                }
            }
        });
    }

    /// Keep `request`, which `caller` asks in `workspace` and only a device that keeps the
    /// person's root runs, as its record there, and wait until that device ran it: how it ended.
    /// A device that keeps the root marks the record once it takes it in, within
    /// `reached_within`, and the person answers there within `answered_within`; past either the
    /// call ends here, as the record then says, and runs nowhere.
    ///
    /// # Errors
    /// No device that keeps the root took it in in time, the person did not answer in time, or
    /// its record could not be written here.
    pub async fn ask_at_root(
        &self,
        workspace: &str,
        (caller, request): (&Caller, &InvokeRequest),
        facts: &AskedFacts,
        (reached_within, answered_within): (Duration, Duration),
        context: Option<serde_json::Value>,
    ) -> Result<InvocationUpdate, NotAtRoot> {
        use tokio::sync::broadcast::error::RecvError;

        let store = self
            .asked_store()
            .ok_or_else(|| NotAtRoot::Unkept("this device keeps no asked calls".to_owned()))?;
        let invocation = request.invocation;
        // Subscribed before it is written, so no write of its record is missed.
        let mut writes = self.document_writes();
        self.inner.awaited_at_root.lock_recover().insert(invocation);
        let _awaited = Awaited(self, invocation);
        // What the record keeps beside the call, where the root that answers it reads more than
        // the call itself: the key that asked and where the workspace it makes is placed.
        let beside: Option<Arc<dyn AskedDispatch>> = context
            .map(|context| Arc::new(super::at_root::KeptBeside(context)) as Arc<dyn AskedDispatch>);
        let runs_there: Weak<dyn AskedDispatch> = match beside.as_ref() {
            Some(beside) => Arc::downgrade(beside),
            None => Weak::<RunsThere>::new(),
        };
        let at = store
            .writes_for(AT_ROOT, runs_there)
            .write_asked(workspace, caller, request, facts)
            .map_err(NotAtRoot::Unkept)?;
        let mut reach = std::pin::pin!(tokio::time::sleep(reached_within));
        let mut answer = std::pin::pin!(tokio::time::sleep(answered_within));
        let mut reached = false;
        let ended = loop {
            if let Some(kept) = self.asked_record(workspace, invocation).await {
                if let Some(outcome) = kept.outcome.filter(InvocationUpdate::is_terminal) {
                    store.settled(&at);
                    return Ok(outcome);
                }
                reached |= kept.seen.is_some() || kept.taken.is_some();
            }
            let next = loop {
                tokio::select! {
                    write = writes.recv() => match write {
                        Ok(write)
                            if write.workspace != workspace
                                || write.app != WORKSPACE_INVOCATIONS_PROVIDER => {}
                        Ok(_) | Err(RecvError::Lagged(_)) => break None,
                        Err(RecvError::Closed) => {
                            break Some(NotAtRoot::Unkept("this device stopped".to_owned()));
                        }
                    },
                    () = reach.as_mut(), if !reached => break Some(NotAtRoot::Unreached(reached_within)),
                    () = answer.as_mut() => break Some(NotAtRoot::Unanswered(answered_within)),
                }
            };
            if let Some(ended) = next {
                break ended;
            }
        };
        let final_state = self.asked_record(workspace, invocation).await;
        let member_link_up = tilo_server_protocol::WorkspaceId::parse(workspace)
            .and_then(|id| self.member_link(id).map(|_| id))
            .is_some();
        tracing::warn!(
            %workspace,
            %invocation,
            ?ended,
            reached,
            kept = final_state.is_some(),
            seen = ?final_state.as_ref().and_then(|k| k.seen.as_ref()),
            taken = ?final_state.as_ref().and_then(|k| k.taken.as_ref()),
            has_outcome = final_state.as_ref().is_some_and(|k| k.outcome.is_some()),
            member_link_up,
            "an asked call kept for the root ended without a terminal outcome"
        );
        // Ended here: the record says so, so no device that keeps the root takes it up after.
        store.settle_for(
            invocation,
            InvocationUpdate::Cancelled {
                invocation,
                message: Some(format!("{ended:?}")),
            },
        );
        Err(ended)
    }

    /// Whether a device that keeps the person's root took up the call `invocation` kept in
    /// `workspace`'s record for it within `within`: it marked the record seen or taken, or wrote
    /// how it ended.
    pub async fn reached_at_root(
        &self,
        workspace: &str,
        invocation: tilo_actions::InvocationId,
        within: Duration,
    ) -> bool {
        use tokio::sync::broadcast::error::RecvError;

        let mut writes = self.document_writes();
        let mut within = std::pin::pin!(tokio::time::sleep(within));
        loop {
            let kept = self.asked_record(workspace, invocation).await;
            tracing::info!(
                %workspace,
                %invocation,
                kept = kept.is_some(),
                seen = ?kept.as_ref().and_then(|kept| kept.seen.as_ref()),
                taken = ?kept.as_ref().and_then(|kept| kept.taken.as_ref()),
                ended = kept.as_ref().is_some_and(|kept| kept.outcome.is_some()),
                "a call kept for the root, as its record reads here"
            );
            if kept.is_some_and(|kept| {
                kept.seen.is_some() || kept.taken.is_some() || kept.outcome.is_some()
            }) {
                return true;
            }
            loop {
                tokio::select! {
                    write = writes.recv() => match write {
                        Ok(write)
                            if write.workspace != workspace
                                || write.app != WORKSPACE_INVOCATIONS_PROVIDER => {}
                        Ok(_) | Err(RecvError::Lagged(_)) => break,
                        Err(RecvError::Closed) => return false,
                    },
                    () = within.as_mut() => return false,
                }
            }
        }
    }

    /// Whether this device waits itself on the call `invocation` it kept for a device that keeps
    /// the person's root ([`Self::ask_at_root`]).
    #[must_use]
    pub fn awaits_at_root(&self, invocation: InvocationId) -> bool {
        self.inner
            .awaited_at_root
            .lock_recover()
            .contains(&invocation)
    }

    /// The record `workspace` keeps of the call `invocation` while it waits, as it stands there.
    pub async fn asked_record(
        &self,
        workspace: &str,
        invocation: tilo_actions::InvocationId,
    ) -> Option<KeptAsk> {
        let bytes = match self
            .resource_document(workspace, WORKSPACE_INVOCATIONS_PROVIDER, RECORD)
            .await
        {
            Ok(bytes) => bytes?,
            Err(error) => {
                tracing::warn!(%workspace, %error, "the record of asked calls could not be opened");
                return None;
            }
        };
        match read(&bytes) {
            Ok(calls) => calls
                .into_iter()
                .find(|call| call.request.invocation == invocation),
            Err(error) => {
                tracing::warn!(%workspace, %error, "the record of asked calls does not read");
                None
            }
        }
    }

    /// The calls kept to be answered at a device that keeps the person's root, in the records
    /// of every workspace kept here.
    /// End `ask`, a call this host kept for a device that keeps the person's root whose record
    /// could not be written, with `why`: it waits no more here, and whoever follows it reads it
    /// ended so ([`Self::follow_asked_at_root`]).
    fn unkept(&self, mut ask: KeptAsk, why: &str) {
        if let Some(store) = self.asked_store() {
            store.withdraw(&ask.at, why);
        }
        ask.outcome = Some(tilo_actions::InvocationUpdate::Failed {
            invocation: ask.request.invocation,
            error: tilo_actions::ActionFailure {
                code: UNKEPT_CODE.to_owned(),
                message: why.to_owned(),
                details: None,
                retryable: false,
            },
        });
        let workspace = ask.at.workspace.clone();
        self.inner.unkept_asks.lock_recover().push(ask);
        let _ = self.inner.document_writes.send(super::ResourceWrite {
            workspace,
            app: WORKSPACE_INVOCATIONS_PROVIDER.to_owned(),
            record: RECORD.to_owned(),
            together: Arc::default(),
        });
    }

    async fn asked_at_root(&self) -> Vec<KeptAsk> {
        let mut kept = std::mem::take(&mut *self.inner.unkept_asks.lock_recover());
        for workspace in self.ids().await {
            match self
                .resource_document(
                    &workspace.to_string(),
                    WORKSPACE_INVOCATIONS_PROVIDER,
                    RECORD,
                )
                .await
            {
                Ok(Some(bytes)) => match read(&bytes) {
                    Ok(calls) => {
                        // What this device waits on itself is its own to read and forget.
                        kept.extend(calls.into_iter().filter(|call| {
                            call.dispatch == AT_ROOT
                                && !self.awaits_at_root(call.request.invocation)
                        }));
                    }
                    Err(error) => {
                        tracing::warn!(%workspace, %error, "the record of asked calls for the root does not read");
                    }
                },
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(%workspace, %error, "the record of asked calls for the root could not be opened");
                }
            }
        }
        kept
    }
}
