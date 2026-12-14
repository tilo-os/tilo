//! What starts a saved shortcut without anyone invoking it, run by the device's one daemon on
//! every device of the person, a laptop, a phone and a server alike.
//!
//! The runner arms the shortcuts with triggers that the person this device acts for saved in a
//! workspace it keeps, by the proof of a device of theirs ([`armed`]). It turns what it watches
//! into events of the one dispatcher every automation fires through
//! ([`tilo_automation::dispatch`]): a schedule's fire time, a change to a record, an app's event.
//! A shared folder changing and a workspace joined it watches here too. Each firing is a turn of
//! work ([`Turn::Once`]), and [`takes_turn`] decides which of the person's devices starts it:
//! the one that saved the shortcut when it is up, otherwise an always-on server, otherwise any
//! other. Nothing about a firing is kept in a device's own files: a schedule's progress is kept in
//! the workspace ([`tilo_peer_state::trigger_mark`]), and a firing that started is kept done
//! there ([`keep_done`]), so a device that takes over carries on from what was written.
//!
//! A source that changed outside the workspace and a time a resource holds are two more kinds of
//! [`Event`] it hands the dispatcher, placed the same way. So are the events a connector on this
//! device reports ([`ConnectorEvents`]): each is a firing of every armed shortcut whose connector
//! trigger names its app, source and matching fields.
//!
//! The same look keeps the apps' long-lived connections this device may run
//! ([`Turn::Connection`]): it takes each one whose turn is this device's, runs the app's process
//! with no window while it renews the claim, and stops the process when it may no longer.

mod connections;
pub mod folders;
#[cfg(feature = "agents")]
pub(crate) mod mail;
#[cfg(feature = "agents")]
mod outside;
#[cfg(all(test, feature = "agents"))]
mod records_tests;
#[cfg(feature = "agents")]
mod times;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use automerge::{AutoCommit, ChangeHash};
use serde_json::{Map, Value};
use tilo_actions::ActionContext;
use tilo_actions::remote::{ActionCallError, Caller};
use tilo_automation::dispatch::retry;
use tilo_automation::dispatch::{
    self, AppEvent, ConnectorEvent, DocumentEvent, Event, Firer, InvocationEvent, PresenceEvent,
    ScheduleEvent, TriggerContext, event_of,
};
use tilo_automation::schedule::{SchedulePlan, Timed, plan};
#[cfg(feature = "agents")]
use tilo_automation::source_change;
use tilo_automation::{AutomationInvocationId, InvocationReport, Shortcut, TriggerSpec};

use folders::{FolderChange, FolderWatch};
use tilo_action_services::workspace_invocations::WaitingReason;
#[cfg(feature = "agents")]
use tilo_workspace_service::agent_shortcuts::{self, ASSIGNMENT, TASK, TASKS};
use tilo_workspace_service::work::{
    Actor, Claim, Ineligible, NotTaken, Order, Turn, keep_done, takes_turn_in,
};
use tilo_workspace_service::workspaces::Workspaces;

/// How often the runner looks again with nothing written meanwhile: a schedule's fire time, a
/// firing waiting for its turn and a folder's settled file are seen within it.
const TICK: Duration = Duration::from_secs(1);

/// How long a firing's claim goes between renewals while its run goes or waits to go again.
const RENEW: Duration = Duration::from_secs(20);

/// The input a shortcut declares to be handed which firing started it: the same on every
/// device and every attempt, so a step can name it.
pub const FIRING_INPUT: &str = "firing";

/// The input a shortcut declares to be handed the workspace it runs in: its members, each with
/// the role they hold here and, where this host serves a site, the public address of their
/// picture.
pub const WORKSPACE_INPUT: &str = "workspace";

/// The input a shortcut declares to be handed the workspace's own emoji: each name with the
/// content address of its picture.
pub const EMOJI_INPUT: &str = "emoji";

/// The input a shortcut declares to be handed what fired it: the trigger's kind, and who made
/// the change and what they did where the event names them.
pub const CONTEXT_INPUT: &str = "context";

/// Where a firing's run starts: the device's action broker, which checks again that the
/// shortcut still exists and that its saver may still run it.
pub trait StartRun: Send + Sync {
    /// Start `firing`'s run as its saver, as the invocation `run`: the broker job it reports on,
    /// or why it did not start.
    ///
    /// # Errors
    /// Why the run did not start: the shortcut is gone, lost the trigger, or reaches past what
    /// its saver may do now.
    fn start(&self, firing: &Firing, run: AutomationInvocationId) -> Result<u64, ActionCallError>;

    /// How the run `run` of `firing` ended, once it has.
    fn ended(&self, firing: &Firing, run: AutomationInvocationId) -> Option<InvocationReport>;

    /// Stop the run `run` of `firing` before its next step, as its person asks from its record:
    /// whether it was going. What it already did stands.
    fn stop(&self, firing: &Firing, run: AutomationInvocationId) -> bool {
        let _ = (firing, run);
        false
    }
}

impl StartRun for crate::collab_broker::AppActionBroker {
    fn start(&self, firing: &Firing, run: AutomationInvocationId) -> Result<u64, ActionCallError> {
        let caller = firing.caller();
        self.start_triggered_shortcut_run(
            &caller,
            &firing.workspace,
            &firing.shortcut,
            &firing.trigger,
            run,
            firing.inputs.clone(),
        )
    }

    fn ended(&self, firing: &Firing, run: AutomationInvocationId) -> Option<InvocationReport> {
        self.shortcut_run_report(run, &firing.shortcut)
    }

    fn stop(&self, firing: &Firing, run: AutomationInvocationId) -> bool {
        !self
            .stop_shortcut_runs(
                &firing.workspace,
                &crate::automation::StopRequest::Invocation(run),
                "its person stopped it",
            )
            .is_empty()
    }
}

/// A shortcut armed in a workspace this device keeps: one its person saved, or, on a device that
/// runs every member's shortcuts, one any member saved.
#[derive(Clone, Debug)]
pub struct Armed {
    pub workspace: String,
    pub shortcut: Shortcut,
    /// Who saved it, by their device's proof: its triggers fire on their behalf only, bounded by
    /// its grant.
    pub saver: String,
    /// The agent of theirs that saved it with its own key, and that key: its runs act as that
    /// agent's shortcut for its person, held to the agent's grants as well as its own.
    pub agent: Option<(String, [u8; 32])>,
    /// The device that saved it: the one its firings start on. On the device that made an
    /// agent's key ([`tilo_workspace_service::work::AgentEngine::key_here`]) this is that device,
    /// which runs the agent, so the firings start there at once; every other device waits the
    /// grace, for when it is away.
    pub starter: [u8; 32],
    /// The workspace as its own document describes it.
    pub described: tilo_desktop_model::Workspace,
}

/// Every shortcut with triggers in `workspaces` saved by the proof of a member's device
/// ([`tilo_peer_state::workspace::proven_saver`]) that is valid at `now_ns` against the
/// revocations the workspace records, whose saver this device runs the shortcuts of in that
/// workspace (`runs`, by the workspace's id and the saver's root:
/// [`tilo_peer_state::StatePeer::runs_shortcuts_of`]).
#[must_use]
pub fn armed(
    workspaces: &[tilo_desktop_model::Workspace],
    revocations: impl Fn(&str) -> Option<tilo_user_identity::RevocationList>,
    runs: impl Fn(&str, &str) -> bool,
    now_ns: u64,
) -> Vec<Armed> {
    let mut armed = Vec::new();
    for workspace in workspaces {
        let id = workspace.id().to_string();
        let mut triggered = workspace
            .shortcuts
            .iter()
            .filter_map(|saved| {
                saved
                    .decode()
                    .inspect_err(|error| {
                        tracing::warn!(%error, "a saved shortcut does not read back; it arms no trigger");
                    })
                    .ok()
            })
            .filter(|shortcut| !shortcut.triggers.is_empty())
            .peekable();
        if triggered.peek().is_none() {
            continue;
        }
        let Some(revocations) = revocations(&id) else {
            continue;
        };
        for shortcut in triggered {
            let Some(proven) =
                tilo_peer_state::workspace::proven(&id, &shortcut, &revocations, now_ns)
                    .filter(|saver| runs(&id, &saver.person))
            else {
                continue;
            };
            let Some(starter) = saving_device(&shortcut) else {
                continue;
            };
            armed.push(Armed {
                workspace: id.clone(),
                shortcut,
                agent: proven.agent.map(|agent| (agent, proven.key)),
                saver: proven.person,
                starter,
                described: workspace.clone(),
            });
        }
    }
    armed
}

/// What a device kept in the workspace of `trigger` of `armed`, marked `mark`, at its last
/// look, read back as the progress its runner holds; `None` where none was kept, or none that
/// reads.
#[cfg(feature = "agents")]
async fn kept_progress<T: serde::de::DeserializeOwned>(
    workspaces: &Workspaces,
    armed: &Armed,
    trigger: usize,
    mark: &str,
) -> Option<T> {
    let kept = workspaces
        .trigger_progress(&armed.workspace, &armed.shortcut.id, trigger, mark)
        .await
        .inspect_err(|error| {
            tracing::warn!(shortcut = %armed.shortcut.id, %error, "a trigger's kept progress could not be read; it starts over");
        })
        .ok()??;
    tilo_failure::ignored!(
        "progress another build kept that this one cannot read starts over",
        serde_json::from_value(kept).ok()
    )
}

/// Keep `progress` in the workspace as what this device made of `trigger` of `armed`, marked
/// `mark`: whichever device looks next, this one after a restart too, carries on from it.
#[cfg(feature = "agents")]
async fn keep_progress(
    workspaces: &Workspaces,
    armed: &Armed,
    trigger: usize,
    mark: &str,
    progress: &(impl serde::Serialize + Sync),
) {
    let kept = match serde_json::to_value(progress) {
        Ok(progress) => {
            workspaces
                .keep_trigger_progress(
                    &armed.workspace,
                    &armed.shortcut.id,
                    trigger,
                    mark,
                    progress,
                )
                .await
        }
        Err(error) => Err(error.to_string()),
    };
    if let Err(error) = kept {
        tracing::warn!(shortcut = %armed.shortcut.id, %error, "a trigger's progress was not kept");
    }
}

/// A person's root, from its hex.
fn person_key(person: &str) -> Option<[u8; 32]> {
    hex::decode(person).ok()?.try_into().ok()
}

/// The device whose proof says it saved `shortcut`.
fn saving_device(shortcut: &Shortcut) -> Option<[u8; 32]> {
    let proof = shortcut.saved_proof.as_ref()?;
    let device: tilo_user_identity::DeviceCert = serde_json::from_value(proof.device_cert.clone())
        .or_else(|_| {
            serde_json::from_value(proof.device_cert.get("grant").cloned().unwrap_or_default())
        })
        .ok()?;
    Some(device.device_public_key)
}

/// One trigger that fired: run `shortcut` in `workspace` as `invocation`, for `saver`.
#[derive(Clone, Debug, PartialEq)]
pub struct Firing {
    pub workspace: String,
    pub shortcut: String,
    pub trigger: TriggerSpec,
    pub invocation: AutomationInvocationId,
    /// The trigger's payload, as values for the shortcut's inputs.
    pub inputs: Map<String, Value>,
    /// What fired it, for a shortcut that declares the [`CONTEXT_INPUT`] input: the trigger's
    /// kind, and who made the change and what they did where the event names them.
    pub context: TriggerContext,
    pub saver: String,
    /// The agent of the saver's it acts as, by its id and its grant's key, where one saved it.
    pub agent: Option<(String, [u8; 32])>,
    /// For a schedule's fire time: the progress kept once it ran.
    pub answers: Option<Answer>,
}

/// How far a schedule was answered once its fire time ran.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub trigger: usize,
    pub mark: String,
    pub answered_ms: i64,
}

impl Firing {
    /// Who its run is started as: its saver, or the agent of theirs that saved it, holding what
    /// the certificate that made its key delegates in the workspace: the same grants its turn
    /// acts with, so the run reaches what it saved there.
    #[must_use]
    pub fn caller(&self) -> Caller {
        let caller = match (&self.agent, person_key(&self.saver)) {
            (Some((agent, key)), Some(person)) => {
                Caller::delegated_agent(agent.clone(), person, *key).granting(
                    tilo_action_policy::roles::certified_agent(
                        &self.workspace,
                        (agent, &self.saver),
                        &self.saver,
                    ),
                )
            }
            _ => Caller::local_person(self.saver.clone()),
        };
        caller.in_workspace(&self.workspace)
    }

    /// The turn of work this firing is, started on `starter` at `came_up_ms`.
    #[must_use]
    pub fn turn(&self, starter: [u8; 32], came_up_ms: i64) -> Turn {
        Turn::once(
            crate::automation::run_address(&self.shortcut),
            serde_json::json!({ "invocation": self.invocation.0.to_string() }),
        )
        .acting_as(Actor::Person(self.saver.clone()))
        .started(starter, came_up_ms)
    }
}

/// A firing waiting for its turn here.
#[derive(Clone, Debug)]
struct Waiting {
    firing: Firing,
    turn: Turn,
}

/// A firing this device took: its claim is kept until its run ends for good.
struct Going {
    firing: Firing,
    turn: Turn,
    claim: Claim,
    /// The attempt running or next, 1 for the first.
    attempt: u32,
    /// The run going, or `None` while the next attempt waits for `again_at_ms`.
    run: Option<AutomationInvocationId>,
    again_at_ms: i64,
    renewed_ms: i64,
}

/// One event a connector on this device reported: what fired it and what it carried.
#[derive(Clone, Debug, PartialEq)]
pub struct ReportedEvent {
    /// Its place in the connector's log, so the next look asks for what follows it.
    pub seq: u64,
    /// The source the connector declared it under (`message-created`).
    pub source: String,
    /// The service's id for it, which tells it from a replay of itself.
    pub id: String,
    /// When the service said it happened, ms since the epoch.
    pub at_ms: i64,
    /// What it carried, which a trigger's filter narrows and its run reads.
    pub payload: Map<String, Value>,
}

/// What the connectors this device runs reported, as the trigger runner reads them.
pub trait ConnectorEvents: Send + Sync {
    /// The events the connector `app` reported after `cursor`, oldest first.
    fn since(&self, app: &str, cursor: u64) -> Vec<ReportedEvent>;
}

/// The assignment notification addresses the work. Its frozen input is returned only
/// by Tasks when the intended worker takes it. Do not copy that input or other workers'
/// receipts into the agent invocation, its history or a retry. Other automations still
/// receive the original event under their own grants.
#[cfg(feature = "agents")]
fn assignment_inputs(mut inputs: Map<String, Value>) -> Map<String, Value> {
    if let Some(event) = inputs
        .get_mut(tilo_automation::EVENT_INPUT)
        .and_then(Value::as_object_mut)
    {
        event.remove("before");
        if let Some(args) = event.get_mut("arguments").and_then(Value::as_object_mut) {
            args.retain(|key, _| key == "cause");
        }
        if let Some(held) = event.get_mut("after").and_then(Value::as_object_mut) {
            for field in ["handoff", "attempts", "$held"] {
                held.remove(field);
            }
            if let Some(parent) = held.get_mut("$in").and_then(Value::as_object_mut) {
                parent.retain(|field, _| matches!(field.as_str(), "$id" | "$kind"));
            }
        }
    }
    inputs
}

/// The firings `event` causes among `armed`, through the dispatcher every automation fires
/// through.
fn dispatched(armed: &[Armed], event: Event<'_>, came_up_ms: i64) -> Vec<Waiting> {
    let mut firings = Vec::new();
    // A trigger sees only its own workspace's changes. A connection on the device has
    // no workspace, and a paused shortcut answers nothing.
    for armed in armed.iter().filter(|armed| {
        !armed.shortcut.paused
            && event
                .workspace()
                .is_none_or(|workspace| workspace == armed.workspace)
    }) {
        #[cfg(feature = "agents")]
        let assignment = if let Event::Record(record) = event
            && record.kind == TASK
            && agent_shortcuts::answers_change(&armed.shortcut)
        {
            if !crate::agents::triggered::offers_work(record) {
                continue;
            }
            agent_shortcuts::assignment_generation(record).map(|_| record.record.as_str())
        } else {
            None
        };
        let fired = dispatch::dispatch(
            &[dispatch::Armed {
                firer: Firer {
                    shortcut: &armed.shortcut.id,
                    saver: &armed.saver,
                },
                shortcut: &armed.shortcut,
            }],
            event,
        );
        firings.extend(fired.firings.into_iter().map(|fired| {
            let context = event.context(fired.trigger.kind());
            // One assignment action can give the same agent several tasks in the same
            // store document. Keep each one's firing distinct even before its turn starts.
            #[cfg(feature = "agents")]
            let invocation =
                assignment.map_or(fired.invocation, |item| fired.invocation_for_item(item));
            #[cfg(feature = "agents")]
            let inputs = if assignment.is_some() {
                assignment_inputs(fired.inputs)
            } else {
                fired.inputs
            };
            #[cfg(not(feature = "agents"))]
            let (invocation, inputs) = (fired.invocation, fired.inputs);
            let firing = Firing {
                workspace: armed.workspace.clone(),
                shortcut: armed.shortcut.id.clone(),
                trigger: fired.trigger,
                invocation,
                inputs,
                context,
                saver: armed.saver.clone(),
                agent: armed.agent.clone(),
                answers: None,
            };
            Waiting {
                turn: firing.turn(armed.starter, came_up_ms),
                firing,
            }
        }));
    }
    firings
}

/// `trigger` of `armed` firing where it was seen, with `payload` as the shortcut's inputs where
/// it declares inputs of the same name and type.
#[must_use]
pub fn seen_here(armed: &Armed, trigger: &TriggerSpec, payload: &[(&str, Value)]) -> Firing {
    use tilo_actions::params::ParamType;
    let inputs = payload
        .iter()
        .filter(|(name, value)| {
            armed.shortcut.inputs.iter().any(|input| {
                input.name == *name
                    && match input.ty {
                        ParamType::Boolean => value.is_boolean(),
                        ParamType::Text => value.is_string(),
                        ParamType::Object => value.is_object(),
                        _ => false,
                    }
            })
        })
        .map(|(name, value)| ((*name).to_owned(), value.clone()))
        .collect();
    Firing {
        workspace: armed.workspace.clone(),
        shortcut: armed.shortcut.id.clone(),
        trigger: trigger.clone(),
        invocation: AutomationInvocationId::new(),
        inputs,
        // A look at a source outside names neither a person nor a change: the trigger's kind
        // and the workspace are all it knows.
        context: TriggerContext {
            workspace: armed.workspace.clone(),
            trigger: trigger.kind().to_owned(),
            who: None,
            what: None,
            caused_by: None,
        },
        saver: armed.saver.clone(),
        agent: armed.agent.clone(),
        answers: None,
    }
}

/// The changes of `doc` after `since`, in causal order, as events, each with the item it
/// changed as it left it; on a record's first look (`since` is `None`) only the changes made
/// from `from_s`, seconds since the epoch, on.
#[must_use]
pub fn record_events(
    (workspace, record, kind): (&str, &str, &str),
    doc: &AutoCommit,
    since: Option<&[ChangeHash]>,
    from_s: i64,
) -> Vec<DocumentEvent> {
    let committed = doc.committed_document();
    if since.is_some_and(|since| committed.get_heads() == since) {
        return Vec::new();
    }
    committed
        .get_changes(since.unwrap_or_default())
        .into_iter()
        .filter(|change| since.is_some() || change.timestamp() >= from_s)
        .filter_map(|change| {
            let context = ActionContext::from_change_message(change.message()?)?;
            let mut event = event_of(
                workspace,
                record,
                kind,
                &change.hash().to_string(),
                &context,
            );
            // What a trigger's filter reads of the changed item: its fields as the change left
            // them.
            event.after = event.item.as_ref().and_then(|item| {
                tilo_automerge::items::item_json(committed, &[change.hash()], &item.id)
            });
            Some(event)
        })
        .collect()
}

/// One resource a change of the resource store touched ([`store_events`]): its event, the
/// change, and the write it is part of, the same in every document the write changed.
pub struct StoreEvent {
    pub event: DocumentEvent,
    pub change: ChangeHash,
    pub write: (String, u64),
    /// Indexed fields actually written on this resource by this change.
    pub fields: BTreeSet<String>,
}

/// One item of a store write, even when it also has a separate content document.
type WrittenItem = (String, (String, u64), String, String);

fn written_item(event: &DocumentEvent, write: (String, u64)) -> WrittenItem {
    (
        event.workspace.clone(),
        write,
        event.kind.clone(),
        event.record.clone(),
    )
}

impl StoreEvent {
    /// A content document can arrive first. Collect the fields touched in every part,
    /// and emit the item only on the first encounter.
    fn collect_fields(&mut self, changed: &mut BTreeMap<WrittenItem, BTreeSet<String>>) -> bool {
        use std::collections::btree_map::Entry;

        match changed.entry(written_item(&self.event, self.write.clone())) {
            Entry::Occupied(mut prior) => {
                prior.get_mut().append(&mut self.fields);
                false
            }
            Entry::Vacant(slot) => {
                slot.insert(std::mem::take(&mut self.fields));
                true
            }
        }
    }
}

/// The events of the changes to the resources the store document `record` of `app` keeps,
/// committed since `since`: one for each resource a stamped change touched, named by its id and
/// kind, by whoever invoked the verb, and with `incoming_message` set for a resource an outside
/// origin made or wrote a body into. The store keeps no time in its changes, so a document's
/// first look (no `since`) reports only the changes at its heads: the write that woke the runner,
/// never what the document held before. What the resource holds after the change is the
/// runner's to read from the store ([`Workspaces::store_wrote`]).
#[must_use]
pub fn store_events(
    (workspace, app, record): (&str, &str, &str),
    doc: &AutoCommit,
    since: Option<&[ChangeHash]>,
) -> Vec<StoreEvent> {
    use automerge::ReadDoc as _;

    let committed = doc.committed_document();
    let heads = committed.get_heads();
    if since.is_some_and(|since| heads == since) {
        return Vec::new();
    }
    let changes = match since {
        Some(since) => committed.get_changes(since),
        None => heads
            .iter()
            .filter_map(|hash| committed.get_change_by_hash(hash))
            .collect(),
    };
    store_changes((workspace, app, record), committed, changes)
}

/// Both live delivery and a recovered assignment replay the same admitted changes,
/// including their original hash, actor, verb and the fields actually written.
fn store_changes(
    (workspace, app, record): (&str, &str, &str),
    committed: &automerge::Automerge,
    changes: impl IntoIterator<Item = automerge::Change>,
) -> Vec<StoreEvent> {
    let mut events = Vec::new();
    for change in changes {
        let (Some(stamp), Some(touched)) = (
            collab_types::Stamp::of(&change),
            collab_types::touch::touches(committed, record, &change),
        ) else {
            continue;
        };
        let mut actor = tilo_actions::Acting::person(String::new());
        if let Some(by) = stamp.invoked_by() {
            actor.by = by;
        }
        if !actor.is_person()
            && let Some(person) = stamp.acted_for.as_deref()
            && let Ok(person) = tilo_member_types::PersonId::parse(person)
        {
            actor = actor.acting_for(tilo_actions::Acting::person(person));
        }
        for (id, touch) in touched.resources {
            let Some(kind) = touch.kind else {
                continue;
            };
            // A store keeps no facets beside its changes. A resource an outside origin wrote a
            // body into or made is what the workspace received from outside, so a trigger on a
            // kind of messages reads the change as an incoming message; an origin's write of a
            // flag on a message it already held is not one.
            let incoming_message =
                stamp.verb == collab_types::Stamp::ORIGIN_VERB && (touch.made || touch.content);
            events.push(StoreEvent {
                change: change.hash(),
                write: (stamp.invocation.clone(), stamp.moment),
                fields: touch.fields,
                event: DocumentEvent {
                    workspace: workspace.to_owned(),
                    app: app.to_owned(),
                    record: id,
                    did: tilo_actions::Did::verb(
                        tilo_actions::ActionKey::new(app, &kind, &stamp.verb),
                        [],
                    ),
                    // What the invocation was, where this change is a step of it.
                    invoked: (!stamp.invoked.is_empty()).then(|| stamp.invoked.clone()),
                    kind,
                    change: change.hash().to_string(),
                    actor: actor.clone(),
                    arguments: Map::new(),
                    item: None,
                    before: None,
                    after: None,
                    origin: None,
                    caused_by: None,
                    incoming_message,
                    housekeeping: false,
                    shortcut: None,
                    invocation: None,
                },
            });
        }
    }
    events
}

/// `event`, of one resource a store write touched, with what the write left it holding
/// ([`Workspaces::store_wrote`]): its fields and content, under `$in` the resource it is nested
/// in (its kind as `$kind`, its id as `$id`, and its fields), and the item it names.
/// `$changed` names its indexed fields written in this action. In particular a trigger can
/// distinguish giving an agent a task from a later edit of the same, still-assigned task.
fn with_what_it_holds(
    event: &mut DocumentEvent,
    wrote: tilo_resource_store::Wrote,
    held: Vec<tilo_resource_store::Wrote>,
    fields: BTreeSet<String>,
) {
    let tilo_resource_store::Wrote {
        kind,
        id,
        mut holds,
        parents,
    } = wrote;
    if !fields.is_empty() {
        holds.insert(
            "$changed".to_owned(),
            Value::Array(fields.into_iter().map(Value::String).collect()),
        );
    }
    // The nearest parent is the item's `$in`; each one further up is its own parent's `$in`, so
    // the outermost is wrapped first.
    let mut nested = None;
    for (parent_kind, parent_id, mut fields) in parents.into_iter().rev() {
        fields.insert("$kind".to_owned(), Value::String(parent_kind));
        fields.insert("$id".to_owned(), Value::String(parent_id));
        if let Some(inner) = nested.take() {
            fields.insert("$in".to_owned(), inner);
        }
        nested = Some(Value::Object(fields));
    }
    if let Some(nested) = nested {
        holds.insert("$in".to_owned(), nested);
    }
    // What the write nested in it, under its own kind and id: a message's attachments.
    if !held.is_empty() {
        holds.insert(
            "$held".to_owned(),
            Value::Array(
                held.into_iter()
                    .map(|nested| {
                        let mut one = nested.holds;
                        one.insert("$kind".to_owned(), Value::String(nested.kind));
                        one.insert("$id".to_owned(), Value::String(nested.id));
                        Value::Object(one)
                    })
                    .collect(),
            ),
        );
    }
    let label = holds
        .get("title")
        .or_else(|| holds.get("name"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    event.item = Some(tilo_automation::dispatch::ItemRef { kind, id, label });
    event.after = Some(Value::Object(holds));
}

/// The fields of one record as the store's index holds them, as an app's own reader reads them:
/// a set as the list of its members.
#[cfg(feature = "agents")]
pub(super) fn fields_of(held: &collab_types::store::Indexed) -> Map<String, Value> {
    fn value(value: &collab_types::store::Value) -> Value {
        match value {
            collab_types::store::Value::Null => Value::Null,
            collab_types::store::Value::Bool(flag) => Value::Bool(*flag),
            collab_types::store::Value::Int(number) => Value::from(*number),
            collab_types::store::Value::Float(number) => Value::from(*number),
            collab_types::store::Value::Text(text) => Value::String(text.clone()),
        }
    }
    held.fields
        .iter()
        .map(|(name, cell)| {
            let value = match cell {
                collab_types::store::Cell::One(one) => value(one),
                collab_types::store::Cell::Set(members) => {
                    Value::Array(members.iter().map(value).collect())
                }
            };
            (name.clone(), value)
        })
        .collect()
}

/// The records `written` names, each with the documents the same write wrote beside it: one
/// action writes a message and the files it carries to documents of their own, and the events
/// of one are read with the others wherever their notices fall.
fn records_written(
    written: &[tilo_workspace_service::workspaces::ResourceWrite],
) -> Vec<(String, String, String)> {
    let mut beside: BTreeMap<(String, String, String), BTreeSet<String>> = BTreeMap::new();
    for write in written.iter().filter(|write| !write.record.is_empty()) {
        beside
            .entry((
                write.workspace.clone(),
                write.app.clone(),
                write.record.clone(),
            ))
            .or_default()
            .extend(write.together.iter().cloned());
    }
    let mut keys = BTreeSet::new();
    for ((workspace, app, record), together) in &beside {
        keys.insert((workspace.clone(), app.clone(), record.clone()));
        for doc in together {
            keys.insert((workspace.clone(), app.clone(), doc.clone()));
        }
    }
    // Fire an indexed assignment before the same task's content write so
    // live delivery and recovery agree on the original change hash.
    #[cfg(feature = "agents")]
    {
        let mut ordered: Vec<_> = keys.into_iter().collect();
        ordered.sort_by_key(|(_, _, record)| {
            collab_types::store_content_resource(record).is_some_and(|(kind, _)| kind == TASK)
        });
        ordered
    }
    #[cfg(not(feature = "agents"))]
    keys.into_iter().collect()
}

/// A generation is a scalar register in the store. Its winning operation names the
/// original assignment even if a later edit of this or another task is at the heads.
/// Never manufacture an assignment from the last editor or the device doing recovery.
#[cfg(feature = "agents")]
fn assignment_hash(doc: &automerge::Automerge, id: &str, generation: &str) -> Option<ChangeHash> {
    use automerge::ReadDoc as _;

    let key = format!("{}{id}", collab_types::claim::STORE_RECORD);
    let (_, task) = doc.get(automerge::ROOT, key).ok()??;
    let (_, fields) = doc.get(&task, "f").ok()??;
    let (value, op) = doc.get(&fields, ASSIGNMENT).ok()??;
    if value.as_str()? != generation {
        return None;
    }
    doc.hash_for_opid(&op)
}

#[cfg(feature = "agents")]
fn answers_tasks(armed: &Armed) -> bool {
    !armed.shortcut.paused
        && agent_shortcuts::answers_change(&armed.shortcut)
        && armed.shortcut.triggers.iter().any(
            |trigger| matches!(trigger, TriggerSpec::ResourceChanged {kind, ..} if kind == TASK),
        )
}

/// Only assignments without a receipt are outstanding. An interrupted attempt needs
/// an explicit new generation, just like a stopped one: never silently repeat effects.
#[cfg(feature = "agents")]
struct Assignment {
    generation: String,
    worker: tilo_member_types::MemberId,
}

#[cfg(feature = "agents")]
async fn outstanding_tasks(
    workspaces: &Workspaces,
    workspace: &str,
) -> Result<BTreeMap<String, BTreeMap<String, Assignment>>, String> {
    use crate::agents::task_work::ATTEMPT;
    use collab_types::store::Value as Scalar;

    // Join once over a single, immutable index. In particular, avoid one
    // store query per task and copying the text of every previous finding.
    let index = workspaces.store_index(workspace).await?;
    let mut pending = BTreeMap::new();
    for id in index.ids_of(TASK) {
        let Some(held) = index.get(TASK, id) else {
            continue;
        };
        let Scalar::Text(generation) = held.scalar(ASSIGNMENT) else {
            continue;
        };
        if generation.is_empty()
            || held.scalar("done") == Scalar::Bool(true)
            || held
                .scalar("waiting_for")
                .as_text()
                .is_some_and(|text| !text.is_empty())
            || matches!(held.scalar("status").as_text(), Some("done" | "cancelled"))
        {
            continue;
        }
        let Scalar::Text(assignee) = held.scalar("assignee") else {
            continue;
        };
        let Some(worker) = crate::agents::triggered::participant(&Value::String(assignee)) else {
            continue;
        };
        if worker.is_agent() {
            pending.insert(id, (&held.doc, Assignment { generation, worker }));
        }
    }
    if pending.is_empty() {
        return Ok(BTreeMap::new());
    }
    for id in index.ids_of(ATTEMPT) {
        let Some(receipt) = index.get(ATTEMPT, id) else {
            continue;
        };
        if let Some(parent) = receipt.parent.as_deref()
            && let Some((_, offer)) = pending.get(parent)
            && receipt.scalar("generation").as_text() == Some(offer.generation.as_str())
        {
            pending.remove(parent);
            if pending.is_empty() {
                return Ok(BTreeMap::new());
            }
        }
    }
    let mut by_document = BTreeMap::<String, BTreeMap<String, Assignment>>::new();
    for (id, (doc, offer)) in pending {
        by_document
            .entry(doc.clone())
            .or_default()
            .insert(id.to_owned(), offer);
    }
    Ok(by_document)
}

/// Reconstruct only the live assignments, under the same signed triggers and with
/// the same invocation and turn leases as a normal delivery. A budget edit or an
/// unrelated newer change must never become the author of an earlier assignment.
#[cfg(feature = "agents")]
async fn recover_assignments(
    workspaces: &Workspaces,
    workspace: &str,
    armed: &[&Armed],
    now_ms: i64,
) -> Result<Vec<Waiting>, String> {
    use crate::agents::{task_work::Work, triggered};
    use automerge::ReadDoc as _;
    use tilo_workspace_service::work::{Where, turn_done};

    let mut firings = Vec::new();
    for (record, tasks) in outstanding_tasks(workspaces, workspace).await? {
        let Some(bytes) = workspaces
            .resource_document(workspace, TASKS, &record)
            .await
            .map_err(|error| error.to_string())?
        else {
            continue;
        };
        let doc = AutoCommit::load(&bytes).map_err(|error| error.to_string())?;
        let committed = doc.committed_document();
        let hashes: BTreeSet<_> = tasks
            .iter()
            .filter_map(|(id, task)| assignment_hash(committed, id, &task.generation))
            .collect();
        let changes = hashes
            .iter()
            .filter_map(|hash| committed.get_change_by_hash(hash));
        for item in store_changes((workspace, TASKS, &record), committed, changes) {
            let mut event = item.event;
            if event.kind != TASK || !item.fields.contains(ASSIGNMENT) {
                continue;
            }
            let Some(task) = tasks.get(&event.record) else {
                continue;
            };
            let Some((agent, owner)) = task.worker.as_agent() else {
                continue;
            };
            let Some(wrote) = workspaces
                .store_wrote(workspace, &record, item.change)
                .await
                .into_iter()
                .find(|w| w.id == event.record && w.kind == TASK)
            else {
                continue;
            };
            if wrote.holds.get(ASSIGNMENT).and_then(Value::as_str) != Some(task.generation.as_str())
                || wrote
                    .holds
                    .get("assignee")
                    .and_then(triggered::participant)
                    .as_ref()
                    != Some(&task.worker)
                || Work::where_kept(workspaces, workspace, wrote.holds.get("work"))
                    .await
                    .stopped
            {
                continue;
            }
            with_what_it_holds(&mut event, wrote, Vec::new(), item.fields);
            let Some(place) = Where::of(&event) else {
                continue;
            };
            if turn_done(workspaces, workspace, &triggered::answer_at(agent, &place))
                .await
                .is_some()
            {
                continue;
            }
            for &watch in armed.iter().filter(|watch| watch.saver == owner.as_str()) {
                firings.extend(dispatched(
                    std::slice::from_ref(watch),
                    Event::Record(&event),
                    now_ms,
                ));
            }
        }
    }
    Ok(firings)
}

/// The daemon's trigger runner over the workspaces this device keeps.
pub struct Runner {
    workspaces: Workspaces,
    start: Arc<dyn StartRun>,
    order: Order,
    zone: jiff::tz::TimeZone,
    armed: Vec<Armed>,
    /// When each workspace whose records are watched started being watched, seconds since the
    /// epoch: a record's first look reports the changes made from then on.
    watching: BTreeMap<String, i64>,
    /// The heads each record was last read at, by workspace, app and record.
    cursors: BTreeMap<(String, String, String), Vec<ChangeHash>>,
    /// Workspaces whose agent triggers have just begun watching, or missed a notice.
    #[cfg(feature = "agents")]
    recover_tasks: BTreeSet<String>,
    folders: FolderWatch,
    joined: Option<BTreeSet<String>>,
    /// Firings waiting for their turn, by their turn's lease.
    pending: BTreeMap<String, Waiting>,
    /// Firings this device took whose run has not ended for good, by their turn's lease.
    going: BTreeMap<String, Going>,
    /// What this device's connectors report, when it runs any.
    connectors: Option<Arc<dyn ConnectorEvents>>,
    /// How far each connector app's event log was read, by app id.
    reported: BTreeMap<String, u64>,
    /// What each trigger at a time a resource holds has answered, by workspace, shortcut and
    /// trigger (`times`).
    #[cfg(feature = "agents")]
    times: BTreeMap<(String, String, usize), times::Progress>,
    /// What each trigger on mail took in, by workspace, shortcut and trigger (`mail`).
    #[cfg(feature = "agents")]
    heard: BTreeMap<(String, String, usize), mail::MailProgress>,
    /// What the looks at each source outside took in, by workspace, shortcut and trigger
    /// (`outside`).
    #[cfg(feature = "agents")]
    looks: BTreeMap<(String, String, usize), source_change::Seen>,
    /// The client the looks at sources outside go through.
    #[cfg(feature = "agents")]
    outside: outside::Outside,
    /// The device's record of the invocations it was asked for: what it lists to find the ones
    /// this device has not posted a webhook on yet, and where a firing's run is recorded, or that
    /// it waits because no device its person allows runs it.
    invocations: Option<Arc<tilo_invocations::Invocations>>,
    /// The invocations already fired, by workspace: a look that lists them again fires nothing.
    seen_invocations: BTreeMap<String, BTreeSet<String>>,
    /// The fingerprint of who was here each workspace was last seen, by workspace: a webhook
    /// on presence fires when it changes, and the first look only learns it.
    presence: BTreeMap<String, String>,
    /// The apps' long-lived connections this device holds ([`Turn::Connection`]).
    connections: connections::Connections,
    /// Whether the last arming found this device's agent engine: an engine that starts after
    /// the runner arms its shortcuts again, so an agent's firings start on the device that made
    /// its key ([`AgentEngine::key_here`](tilo_workspace_service::work::AgentEngine::key_here)).
    agent_engine: bool,
}

impl Runner {
    /// A runner over `workspaces`, starting runs through `start`, keeping `order`.
    #[must_use]
    pub fn new(workspaces: Workspaces, start: Arc<dyn StartRun>, order: Order) -> Self {
        Self {
            workspaces,
            start,
            order,
            zone: jiff::tz::TimeZone::system(),
            armed: Vec::new(),
            watching: BTreeMap::new(),
            cursors: BTreeMap::new(),
            #[cfg(feature = "agents")]
            recover_tasks: BTreeSet::new(),
            folders: FolderWatch::default(),
            joined: None,
            pending: BTreeMap::new(),
            going: BTreeMap::new(),
            connectors: None,
            reported: BTreeMap::new(),
            #[cfg(feature = "agents")]
            times: BTreeMap::new(),
            #[cfg(feature = "agents")]
            heard: BTreeMap::new(),
            #[cfg(feature = "agents")]
            looks: BTreeMap::new(),
            #[cfg(feature = "agents")]
            outside: outside::Outside::default(),
            invocations: None,
            seen_invocations: BTreeMap::new(),
            presence: BTreeMap::new(),
            connections: connections::Connections::default(),
            agent_engine: false,
        }
    }

    /// Fire the triggers on what the connectors this device runs report, read
    /// through `connectors`.
    #[must_use]
    pub fn watching_connectors(mut self, connectors: Arc<dyn ConnectorEvents>) -> Self {
        self.connectors = Some(connectors);
        self
    }

    /// Fire the webhooks on the invocations this device was asked for, read through
    /// `invocations`.
    #[must_use]
    pub fn watching_invocations(mut self, invocations: Arc<tilo_invocations::Invocations>) -> Self {
        self.invocations = Some(invocations);
        self
    }

    /// Read schedules' fire times in `zone`.
    #[must_use]
    pub fn in_zone(mut self, zone: jiff::tz::TimeZone) -> Self {
        self.zone = zone;
        self
    }

    /// Run until the workspaces' service stops.
    pub async fn run(mut self) {
        use tokio::sync::broadcast::error::{RecvError, TryRecvError};

        let mut writes = self.workspaces.document_writes();
        let mut settled = self.workspaces.governance_changes();
        // Armed at the start, and again whenever a workspace's own document changed: a shortcut
        // is saved there, so it is armed by following its save, not on a clock.
        let mut changed = true;
        let mut written = Vec::new();
        loop {
            // What was written is taken first and the workspaces' changes second. A save is told
            // before anything written after it, so a shortcut saved before a write taken here is
            // armed before that write is read: a message written right after its shortcut is
            // answered.
            loop {
                match writes.try_recv() {
                    Ok(write) => written.push(write),
                    Err(TryRecvError::Lagged(_)) => self.missed_writes(),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Closed) => return,
                }
            }
            loop {
                match settled.try_recv() {
                    Ok(_) | Err(TryRecvError::Lagged(_)) => changed = true,
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Closed) => return,
                }
            }
            if std::mem::take(&mut changed) {
                self.arm().await;
            } else if !self.agent_engine && self.workspaces.agent_keys().is_some() {
                // The agent engine came up after the last arming: an agent's shortcuts fire
                // from the device that made its key, so they are armed again.
                self.arm().await;
            }
            self.pass(std::mem::take(&mut written)).await;
            // A webhook is woken by the invocation recorded for it and by who is here moving,
            // rather than by the second that passes while nothing is written.
            let (wake, woken) = tilo_actions::remote::ResourceWake::new();
            self.wake_on(&wake);
            tokio::select! {
                write = writes.recv() => match write {
                    Ok(write) => written.push(write),
                    Err(RecvError::Lagged(_)) => self.missed_writes(),
                    Err(RecvError::Closed) => return,
                },
                moved = settled.recv() => match moved {
                    Ok(_) | Err(RecvError::Lagged(_)) => changed = true,
                    Err(RecvError::Closed) => return,
                },
                _ = woken => {}
                () = tokio::time::sleep(TICK) => {}
            }
        }
    }

    /// Arm the shortcuts this device's person saved in the workspaces it keeps now, and those of
    /// savers this device runs the shortcuts of there
    /// ([`tilo_peer_state::StatePeer::runs_shortcuts_of`]).
    pub async fn arm(&mut self) {
        #[cfg(feature = "agents")]
        let before = self.task_routes();
        let device = self.workspaces.device_cert().device_public_key;
        let described = self.workspaces.described().await;
        // Whether this device takes other members' work at all is read once for every
        // workspace: the person's servers say it for the device, not for each workspace.
        let offers = tilo_workspace_service::work::offers_compute(&self.workspaces).await;
        let mut kept = BTreeMap::new();
        for workspace in &described {
            let id = workspace.id().to_string();
            if let Some(state) = self.workspaces.state(&id).await
                && let Some(doc) = state.admitted_workspace()
            {
                let revocations = tilo_peer_state::workspace::workspace_revocations(doc);
                // This device's person in the workspace is the one it knows the device as, as
                // every device admitting what it writes reads it.
                let person = state.person_of_device(&device).map(hex::encode);
                let members = offers && self.workspaces.takes_members_work_in(&id);
                kept.insert(id, (revocations, state, person, members));
            }
        }
        self.armed = armed(
            &described,
            |workspace| {
                kept.get(workspace)
                    .map(|(revocations, ..)| revocations.clone())
            },
            // The saver's own devices arm their shortcuts even where the saver excluded them, so
            // a firing no allowed device takes waits in sight; taking it decides again.
            |workspace, saver| {
                kept.get(workspace)
                    .is_some_and(|(_, state, person, members)| {
                        person.as_deref().is_some_and(|person| {
                            saver == person
                                || (*members && state.runs_shortcuts_of(&device, person, saver))
                        })
                    })
            },
            tilo_clock::unix_now_ns(),
        );
        // An agent's key is made by the device that runs the agent, and a shortcut it saved
        // fires at once there: its proof names the agent's key, which no device holds, so every
        // other device would wait out the grace for a turn nobody takes. The one that made it
        // starts its own, and the others keep the grace only for when it is away. An engine
        // that starts after the arming arms again ([`Self::run`]).
        let engine = self.workspaces.agent_keys();
        self.agent_engine = engine.is_some();
        if let Some(engine) = engine {
            for armed in &mut self.armed {
                if let Some((agent, key)) = &armed.agent
                    && engine.key_here(&armed.workspace, agent) == Some(*key)
                {
                    armed.starter = device;
                }
            }
        }
        // A record's first look reports the changes made from when its workspace started being
        // watched. A change's time is a whole second, and what was written right after the save
        // that armed it may carry the second before this one.
        let now_s = tilo_clock::unix_now_i64().saturating_sub(1);
        let watched: BTreeSet<String> = self
            .armed
            .iter()
            .filter(|armed| armed.shortcut.triggers.iter().any(watches_records))
            .map(|armed| armed.workspace.clone())
            .collect();
        self.watching
            .retain(|workspace, _| watched.contains(workspace));
        for workspace in watched {
            self.watching.entry(workspace).or_insert(now_s);
        }
        let watching = &self.watching;
        self.cursors
            .retain(|(workspace, ..), _| watching.contains_key(workspace));
        #[cfg(feature = "agents")]
        self.recover_tasks.extend(
            self.task_routes()
                .difference(&before)
                .map(|(workspace, _, _)| workspace.clone()),
        );
        self.folders.watch(folders::watched_folders(&self.armed));
        let names: BTreeMap<String, String> = described
            .iter()
            .map(|workspace| (workspace.id().to_string(), workspace.name.clone()))
            .collect();
        tracing::debug!(
            armed = self.armed.len(),
            watching = self.watching.len(),
            "triggers armed for the shortcuts saved here"
        );
        self.workspaces_joined(&names);
    }

    /// Look at everything once: `written` the records written since the last look.
    pub async fn pass(&mut self, written: Vec<tilo_workspace_service::workspaces::ResourceWrite>) {
        if !written.is_empty() {
            tracing::debug!(writes = written.len(), "triggers read the records written");
        }
        let now_ms = tilo_clock::unix_now_ms_i64();
        let events = self.read(written).await;
        #[cfg(feature = "agents")]
        self.recover_assignments(now_ms).await;
        for event in events {
            let mut firings = dispatched(&self.armed, Event::Record(&event), now_ms);
            if let Some(declared) = AppEvent::of_change(&event) {
                firings.extend(dispatched(&self.armed, Event::AppEvent(&declared), now_ms));
            }
            self.offer(firings);
        }
        self.schedules(now_ms).await;
        self.invocation_events(now_ms);
        self.presence_events(now_ms);
        #[cfg(feature = "agents")]
        self.moments(now_ms).await;
        #[cfg(feature = "agents")]
        self.mail(now_ms).await;
        #[cfg(feature = "agents")]
        self.outside_changes(now_ms).await;
        self.files(now_ms);
        self.connector_events(now_ms);
        self.take_turns().await;
        self.tend(now_ms).await;
        self.connections
            .tend(&self.workspaces, self.order, now_ms)
            .await;
    }

    /// A lost notification is harmless for a task: the outstanding generation is
    /// still in the store. Do not replay unrelated automations or historical changes.
    fn missed_writes(&mut self) {
        #[cfg(feature = "agents")]
        self.recover_tasks.extend(
            self.armed
                .iter()
                .filter(|armed| answers_tasks(armed))
                .map(|a| a.workspace.clone()),
        );
    }

    #[cfg(feature = "agents")]
    fn task_routes(&self) -> BTreeSet<(String, String, String)> {
        self.armed
            .iter()
            .filter(|armed| self.agent_engine && answers_tasks(armed))
            .map(|a| (a.workspace.clone(), a.shortcut.id.clone(), a.saver.clone()))
            .collect()
    }

    /// A daemon starting offline receives no notice for tasks already held. A newly
    /// arrived document can also contain several edits before its first notice. Look
    /// once on either occasion, then use the normal per-document cursors.
    #[cfg(feature = "agents")]
    async fn recover_assignments(&mut self, now_ms: i64) {
        if !self.agent_engine {
            return;
        }
        for workspace in std::mem::take(&mut self.recover_tasks) {
            let armed: Vec<_> = self
                .armed
                .iter()
                .filter(|armed| armed.workspace == workspace && answers_tasks(armed))
                .collect();
            if armed.is_empty() {
                continue;
            }
            match recover_assignments(&self.workspaces, &workspace, &armed, now_ms).await {
                Ok(firings) => self.offer(firings),
                Err(error) => {
                    tracing::warn!(%workspace, %error, "outstanding assignments could not be read");
                    self.recover_tasks.insert(workspace);
                }
            }
        }
    }

    /// Fire the triggers on every event the connectors this device runs reported
    /// after the last look, each read once: a firing kept done in the workspace
    /// stops a replay of the same event from starting it again.
    fn connector_events(&mut self, now_ms: i64) {
        let Some(connectors) = self.connectors.clone() else {
            return;
        };
        let watched: BTreeSet<String> = self
            .armed
            .iter()
            .flat_map(|armed| armed.shortcut.triggers.iter())
            .filter_map(|trigger| match trigger {
                TriggerSpec::Connector { app_id, .. } => Some(app_id.clone()),
                _ => None,
            })
            .collect();
        self.reported.retain(|app, _| watched.contains(app));
        let mut firings = Vec::new();
        for app in watched {
            let cursor = self.reported.get(&app).copied().unwrap_or(0);
            let mut last = cursor;
            for reported in connectors.since(&app, cursor) {
                last = last.max(reported.seq);
                let event = ConnectorEvent {
                    app_id: app.clone(),
                    source: reported.source,
                    id: reported.id,
                    at_ms: reported.at_ms,
                    payload: reported.payload,
                };
                firings.extend(dispatched(&self.armed, Event::Connector(&event), now_ms));
            }
            self.reported.insert(app, last);
        }
        self.offer(firings);
    }

    /// The events of the records `written`, in the workspaces whose records an armed shortcut
    /// watches.
    async fn read(
        &mut self,
        written: Vec<tilo_workspace_service::workspaces::ResourceWrite>,
    ) -> Vec<DocumentEvent> {
        /// What one written record held: the store's events for the resources its changes
        /// touched, each with what the change left the resources holding, or a record's events.
        enum Read {
            Store(
                Vec<(
                    (String, u64),
                    DocumentEvent,
                    Vec<tilo_resource_store::Wrote>,
                )>,
            ),
            Record(Vec<DocumentEvent>),
        }

        let mut changed = BTreeMap::new();
        let mut read = Vec::new();
        // What each store write left the resources it touched holding, by the write: the one
        // action's resources may stand in several documents, and what it nested in a resource
        // is in the document its children are placed in.
        let mut wrote = Vec::new();
        let records = records_written(&written);
        for key in &records {
            let (workspace, app, record) = key;
            let Some(&from_s) = self.watching.get(workspace) else {
                tracing::debug!(%workspace, %app, %record, "a record written here is watched by no shortcut");
                continue;
            };
            let Ok(Some(bytes)) = self
                .workspaces
                .resource_document(workspace, app, record)
                .await
            else {
                continue;
            };
            let Ok(doc) = AutoCommit::load(&bytes) else {
                tracing::warn!(%workspace, %app, %record, "a written record does not load; it fires nothing");
                continue;
            };
            let heads = doc.committed_heads();
            let since = self.cursors.insert(key.clone(), heads);
            #[cfg(feature = "agents")]
            if since.is_none() && app == TASKS && collab_types::placed_owner(record).is_some() {
                self.recover_tasks.insert(workspace.clone());
            }
            if collab_types::is_store_document(record) {
                let mut found = Vec::new();
                for mut item in store_events((workspace, app, record), &doc, since.as_deref()) {
                    if !item.collect_fields(&mut changed) {
                        continue;
                    }
                    let holds = self
                        .workspaces
                        .store_wrote(workspace, record, item.change)
                        .await;
                    wrote.extend(
                        holds
                            .iter()
                            .cloned()
                            .map(|one| (workspace.as_str(), item.write.clone(), one)),
                    );
                    found.push((item.write, item.event, holds));
                }
                read.push(Read::Store(found));
                continue;
            }
            let kind = collab_types::document::identity::identity(&doc)
                .map(|identity| identity.kind.as_str().to_owned())
                .unwrap_or_default();
            read.push(Read::Record(record_events(
                (workspace, record, &kind),
                &doc,
                since.as_deref(),
                from_s,
            )));
        }
        let mut events = Vec::new();
        for entry in read {
            match entry {
                Read::Record(found) => events.extend(found),
                Read::Store(found) => {
                    for (write, mut event, holds) in found {
                        // What the same write nested in the item, a message's files among them,
                        // wherever the store placed them: the turn reads them with the item it
                        // was started on.
                        let held: Vec<_> = wrote
                            .iter()
                            .filter(|(workspace, at, one)| {
                                *workspace == event.workspace
                                    && *at == write
                                    && one
                                        .parents
                                        .first()
                                        .is_some_and(|(_, parent, _)| parent == &event.record)
                            })
                            .map(|(_, _, one)| one.clone())
                            .collect();
                        if let Some(item) = holds.into_iter().find(|one| one.id == event.record) {
                            let fields = changed
                                .remove(&written_item(&event, write))
                                .unwrap_or_default();
                            with_what_it_holds(&mut event, item, held, fields);
                        }
                        events.push(event);
                    }
                }
            }
        }
        events
    }

    /// Fire every schedule whose time came, as its progress kept in the workspace says.
    async fn schedules(&mut self, now_ms: i64) {
        // What waits of a schedule is planned again from its progress each pass.
        self.pending
            .retain(|_, waiting| waiting.firing.answers.is_none());
        let mut fired = Vec::new();
        for armed in &self.armed {
            for (index, trigger) in armed.shortcut.triggers.iter().enumerate() {
                let Some(timed) = Timed::of(trigger) else {
                    continue;
                };
                let mark = tilo_peer_state::trigger_mark(trigger);
                let Ok(answered) = self
                    .workspaces
                    .schedule_answered(&armed.workspace, &armed.shortcut.id, index, &mark)
                    .await
                else {
                    continue;
                };
                match plan(timed, answered, now_ms, &self.zone) {
                    SchedulePlan::Waiting { answered_ms } => {
                        // A schedule seen first keeps when it was seen, so a fire time before
                        // then is no missed one; a missed time it skips moves its progress past
                        // that time, so it waits for the next.
                        if answered.is_none_or(|answered| answered_ms > answered) {
                            self.answer(
                                &armed.workspace,
                                &armed.shortcut.id,
                                index,
                                &mark,
                                answered_ms,
                            )
                            .await;
                        }
                    }
                    // A paused shortcut's fire time passes unanswered: it is not run later.
                    SchedulePlan::Fire { answered_ms, .. } if armed.shortcut.paused => {
                        self.answer(
                            &armed.workspace,
                            &armed.shortcut.id,
                            index,
                            &mark,
                            answered_ms,
                        )
                        .await;
                    }
                    SchedulePlan::Fire {
                        due_ms,
                        answered_ms,
                        ..
                    } => {
                        let event = ScheduleEvent {
                            workspace: armed.workspace.clone(),
                            trigger: index,
                            due_ms,
                        };
                        fired.extend(
                            dispatched(
                                std::slice::from_ref(armed),
                                Event::Schedule(&event),
                                due_ms,
                            )
                            .into_iter()
                            .filter(|waiting| waiting.firing.trigger == *trigger)
                            .map(|mut waiting| {
                                waiting.firing.answers = Some(Answer {
                                    trigger: index,
                                    mark: mark.clone(),
                                    answered_ms,
                                });
                                waiting
                            }),
                        );
                    }
                }
            }
        }
        self.offer(fired);
    }

    /// Wake `wake` for every workspace an armed webhook watches: the next invocation recorded
    /// there and the next move of who is here.
    fn wake_on(&self, wake: &tilo_actions::remote::ResourceWake) {
        let watched: BTreeSet<&str> = self
            .armed
            .iter()
            .filter(|armed| armed.shortcut.triggers.iter().any(TriggerSpec::is_webhook))
            .map(|armed| armed.workspace.as_str())
            .collect();
        if watched.is_empty() {
            return;
        }
        if let Some(invocations) = &self.invocations {
            for workspace in &watched {
                invocations.watch(workspace, wake);
            }
        }
        tilo_workspace_service::workspaces::on_presence_change(wake);
    }

    /// Fire the webhooks on the invocations this device was asked for and has not posted yet.
    /// Every invocation is listed, and the ones already fired here are passed over; a firing
    /// kept done in the workspace stops a restart from posting one twice.
    fn invocation_events(&mut self, now_ms: i64) {
        let Some(invocations) = self.invocations.clone() else {
            return;
        };
        let waited: BTreeSet<String> = self
            .armed
            .iter()
            .filter(|armed| !armed.shortcut.paused)
            .filter(|armed| {
                armed.shortcut.triggers.iter().any(|trigger| {
                    matches!(
                        trigger,
                        TriggerSpec::Webhook { events, .. }
                            if wants_event(events, "invocation")
                    )
                })
            })
            .map(|armed| armed.workspace.clone())
            .collect();
        self.seen_invocations
            .retain(|workspace, _| waited.contains(workspace));
        let mut firings = Vec::new();
        for workspace in waited {
            let seen = self.seen_invocations.entry(workspace.clone()).or_default();
            for recorded in invocations.listed(&workspace) {
                let id = recorded.request.invocation.0.to_string();
                if !seen.insert(id.clone()) {
                    continue;
                }
                // A delivery is itself an invocation, and an account call is the device's
                // rather than the workspace's: neither is the workspace's invocation.
                if matches!(
                    recorded.request.target.provider.as_str(),
                    tilo_automation::WEBHOOK_PROVIDER | "tilo.account"
                ) {
                    continue;
                }
                let addressed = &recorded.request.target.address;
                let event = InvocationEvent {
                    workspace: workspace.clone(),
                    id,
                    phase: phase_of(&recorded).to_owned(),
                    path: format!(
                        "{}/{}#{}",
                        recorded.request.target.provider, addressed.resource, addressed.action
                    ),
                    by: recorded
                        .asked
                        .acting()
                        .person_id()
                        .or_else(|| recorded.asked.acting().agent_id())
                        .unwrap_or_default()
                        .to_owned(),
                    started_ms: recorded.started_ms,
                    ended_ms: recorded.ended_ms,
                };
                firings.extend(dispatched(&self.armed, Event::Invocation(&event), now_ms));
            }
        }
        self.offer(firings);
    }

    /// Fire the webhooks on who is here, for each workspace whose roster moved since the last
    /// look. The first look only learns it: a webhook posts what changes after it was made.
    fn presence_events(&mut self, now_ms: i64) {
        use tilo_workspace_service::workspaces::PresentDevices as _;
        let watched: BTreeSet<String> = self
            .armed
            .iter()
            .filter(|armed| !armed.shortcut.paused)
            .filter(|armed| {
                armed.shortcut.triggers.iter().any(|trigger| {
                    matches!(
                        trigger,
                        TriggerSpec::Webhook { events, .. } if wants_event(events, "presence")
                    )
                })
            })
            .map(|armed| armed.workspace.clone())
            .collect();
        self.presence
            .retain(|workspace, _| watched.contains(workspace));
        let mut firings = Vec::new();
        for workspace in watched {
            let mut here = Vec::new();
            self.workspaces.attach(&workspace, &mut here);
            let fingerprint = blake3::hash(
                &serde_json::to_vec(&here).unwrap_or_else(|_| workspace.as_bytes().to_vec()),
            )
            .to_hex()
            .to_string();
            let previous = self.presence.insert(workspace.clone(), fingerprint.clone());
            let Some(previous) = previous else {
                continue;
            };
            if previous == fingerprint {
                continue;
            }
            let event = PresenceEvent {
                workspace: workspace.clone(),
                fingerprint,
                here,
            };
            firings.extend(dispatched(&self.armed, Event::Presence(&event), now_ms));
        }
        self.offer(firings);
    }

    /// Fire the file-changed triggers on what settled in the folders they watch.
    fn files(&mut self, now_ms: i64) {
        let device = self.workspaces.device_cert().device_public_key;
        let changes: Vec<FolderChange> = self.folders.changes();
        let mut firings = Vec::new();
        for change in &changes {
            for armed in self
                .armed
                .iter()
                .filter(|armed| armed.workspace == change.workspace && !armed.shortcut.paused)
            {
                for trigger in &armed.shortcut.triggers {
                    if matches!(trigger, TriggerSpec::FileChanged { capability } if *capability == change.capability)
                    {
                        let firing = seen_here(
                            armed,
                            trigger,
                            &[
                                ("file", Value::from(change.file.as_str())),
                                ("change", Value::from(change.change.label())),
                            ],
                        );
                        firings.push(Waiting {
                            turn: firing.turn(device, now_ms),
                            firing,
                        });
                    }
                }
            }
        }
        self.offer(firings);
    }

    /// Fire the workspace-joined triggers on the workspaces this device keeps now and did not at
    /// the last look. The first look only learns them.
    fn workspaces_joined(&mut self, names: &BTreeMap<String, String>) {
        let now: BTreeSet<String> = names.keys().cloned().collect();
        let Some(before) = self.joined.replace(now) else {
            return;
        };
        let device = self.workspaces.device_cert().device_public_key;
        let now_ms = tilo_clock::unix_now_ms_i64();
        let mut firings = Vec::new();
        for (workspace, name) in names.iter().filter(|(id, _)| !before.contains(*id)) {
            for armed in self.armed.iter().filter(|armed| !armed.shortcut.paused) {
                for trigger in &armed.shortcut.triggers {
                    if matches!(trigger, TriggerSpec::WorkspaceJoined { workspace: wanted }
                        if wanted.as_ref().is_none_or(|wanted| wanted == workspace))
                    {
                        let firing = seen_here(
                            armed,
                            trigger,
                            &[
                                ("workspace", Value::from(workspace.as_str())),
                                ("workspace_name", Value::from(name.as_str())),
                            ],
                        );
                        firings.push(Waiting {
                            turn: firing.turn(device, now_ms),
                            firing,
                        });
                    }
                }
            }
        }
        self.offer(firings);
    }

    /// Wait for each of `firings` to be this device's turn.
    fn offer(&mut self, firings: Vec<Waiting>) {
        if !firings.is_empty() {
            tracing::debug!(
                shortcuts = ?firings
                    .iter()
                    .map(|waiting| waiting.firing.shortcut.as_str())
                    .collect::<Vec<_>>(),
                "triggers answered changes"
            );
        }
        for waiting in firings {
            self.pending.entry(waiting.turn.lease()).or_insert(waiting);
        }
    }

    /// A task can have waited for an allowed device or for a retry while the
    /// person changed, removed or paused the shortcut that would deliver it.
    /// A pending item must not outlive the signed trigger that offered it.
    #[cfg(feature = "agents")]
    fn task_trigger_withdrawn(&self, firing: &Firing) -> bool {
        matches!(&firing.trigger, TriggerSpec::ResourceChanged { kind, .. } if kind == TASK)
            && !self.armed.iter().any(|armed| {
                armed.workspace == firing.workspace
                    && armed.shortcut.id == firing.shortcut
                    && armed.saver == firing.saver
                    && armed.agent == firing.agent
                    && !armed.shortcut.paused
                    && armed.shortcut.triggers.contains(&firing.trigger)
            })
    }

    /// Take each waiting firing whose turn is this device's, and start it.
    async fn take_turns(&mut self) {
        let pending = std::mem::take(&mut self.pending);
        let now_ms = tilo_clock::unix_now_ms_i64();
        for (lease, waiting) in pending {
            if self.going.contains_key(&lease) {
                continue;
            }
            let Waiting { firing, turn } = waiting;
            #[cfg(feature = "agents")]
            if self.task_trigger_withdrawn(&firing) {
                self.forget_waiting(&firing);
                continue;
            }
            match takes_turn_in(&self.workspaces, &firing.workspace, &turn, self.order).await {
                Ok(claim) => {
                    if self.answered_elsewhere(&firing, &turn).await {
                        self.forget_waiting(&firing);
                        claim.release().await;
                        continue;
                    }
                    let mut going = Going {
                        firing,
                        turn,
                        claim,
                        attempt: 1,
                        run: None,
                        again_at_ms: now_ms,
                        renewed_ms: now_ms,
                    };
                    if let Some(ended) = self.begin(&mut going).await {
                        self.finish(going, ended).await;
                    } else {
                        self.going.insert(lease, going);
                    }
                }
                // The person runs none of their work here and no device they allow has taken it
                // yet: it waits, and its person reads why beside it.
                Err(NotTaken::Ineligible(Ineligible::Excluded)) => {
                    self.note_waiting(&firing, WaitingReason::NoAllowedDevice);
                    self.pending.insert(lease, Waiting { firing, turn });
                }
                // Another device took it: its person reads which device carries it out.
                Err(NotTaken::TakenBy(device)) => {
                    self.note_elsewhere(&firing, device);
                    self.pending.insert(lease, Waiting { firing, turn });
                }
                // Another device may yet start it, or the one that claimed it may go quiet. It
                // waits here meanwhile, however long no device can start it.
                Err(NotTaken::Waiting { .. } | NotTaken::Unwritten(_)) => {
                    self.pending.insert(lease, Waiting { firing, turn });
                }
                Err(NotTaken::Done(kept)) => self.note_done_elsewhere(&firing, kept),
                Err(NotTaken::Ineligible(why)) => {
                    tracing::info!(shortcut = %firing.shortcut, %why, "a shortcut trigger fired for a device that may not start it");
                }
            }
        }
    }

    /// Record that `firing` waits for `reason` with no device running it: its person reads it
    /// among the workspace's invocations, as a run of its shortcut that waits, and why.
    fn note_waiting(&mut self, firing: &Firing, reason: WaitingReason) {
        let Some(invocations) = self.invocations.clone() else {
            return;
        };
        let request = run_request(firing, firing.invocation);
        self.seen_here(firing, &request);
        invocations.record_waiting(&firing.caller(), &request, Some(&firing.workspace), reason);
    }

    /// Forget that `firing` waited here: another device runs it, or ran it.
    fn forget_waiting(&self, firing: &Firing) {
        if let Some(invocations) = &self.invocations {
            invocations.forget_waiting(&tilo_actions::InvocationId(firing.invocation.0));
        }
    }

    /// Record that `device`, another device than this one, took `firing`: its person reads its
    /// run with the device that carries it out.
    fn note_elsewhere(&mut self, firing: &Firing, device: [u8; 32]) {
        let Some(invocations) = self.invocations.clone() else {
            return;
        };
        let request = run_request(firing, firing.invocation);
        self.seen_here(firing, &request);
        invocations.record_elsewhere(&firing.caller(), &request, Some(&firing.workspace), device);
    }

    /// `firing` was done by another device, which kept how it ended as `kept`: the record of its
    /// run there ends the same way, and one that only waited here is forgotten.
    fn note_done_elsewhere(&self, firing: &Firing, kept: Value) {
        self.forget_waiting(firing);
        let (Some(invocations), Ok(ended)) =
            (&self.invocations, serde_json::from_value::<Ended>(kept))
        else {
            return;
        };
        let invocation = tilo_actions::InvocationId(firing.invocation.0);
        let update = match ended.ended {
            retry::Ended::Ran => tilo_actions::InvocationUpdate::Succeeded {
                invocation,
                output: tilo_actions::ActionOutput::default(),
            },
            retry::Ended::Refused | retry::Ended::Failed => {
                tilo_actions::InvocationUpdate::Failed {
                    invocation,
                    error: tilo_actions::ActionFailure {
                        code: "shortcut_step_failed".into(),
                        message: ended.why.unwrap_or_default(),
                        details: None,
                        retryable: false,
                    },
                }
            }
        };
        invocations.ended_elsewhere(tilo_actions::remote::InvocationState::new(
            invocation, update,
        ));
    }

    /// Record `firing`'s run `run`, started here: one that waited for a device turns into it.
    fn note_run(&mut self, firing: &Firing, run: AutomationInvocationId) {
        let Some(invocations) = self.invocations.clone() else {
            return;
        };
        let request = run_request(firing, run);
        self.seen_here(firing, &request);
        let caller = firing.caller();
        let route: Arc<dyn tilo_actions::remote::ActionProvider + Send + Sync> =
            Arc::new(FiringRun {
                start: Arc::clone(&self.start),
                firing: firing.clone(),
                run,
            });
        invocations.record(
            &caller,
            &caller,
            &request,
            Some(&firing.workspace),
            (route, caller.clone()),
        );
    }

    /// Count `request`, a firing's own run, as one a webhook on invocations already saw: a run a
    /// trigger started is never itself the event that fires a trigger, or a shortcut that posts
    /// on invocations would fire itself without end.
    fn seen_here(&mut self, firing: &Firing, request: &tilo_actions::remote::InvokeRequest) {
        self.seen_invocations
            .entry(firing.workspace.clone())
            .or_default()
            .insert(request.invocation.0.to_string());
    }

    /// Whether another device answered `firing`'s fire time while this one waited its turn.
    async fn answered_elsewhere(&self, firing: &Firing, turn: &Turn) -> bool {
        let (
            Some(answer),
            Turn::Once {
                came_up_ms: Some(came_up_ms),
                ..
            },
        ) = (&firing.answers, turn)
        else {
            return false;
        };
        self.workspaces
            .schedule_answered(
                &firing.workspace,
                &firing.shortcut,
                answer.trigger,
                &answer.mark,
            )
            .await
            .ok()
            .flatten()
            .is_some_and(|answered| answered >= *came_up_ms)
    }

    /// The declared inputs the host fills for a firing, by name: the workspace it runs in, the
    /// workspace's emoji, and what fired it. A shortcut that declares none of them is handed
    /// nothing extra, and each is read from what the workspace publishes, never a splat of
    /// everything this host holds.
    async fn host_inputs(&self, firing: &Firing) -> Map<String, Value> {
        let Some(armed) = self.armed.iter().find(|armed| {
            armed.workspace == firing.workspace && armed.shortcut.id == firing.shortcut
        }) else {
            return Map::new();
        };
        let declared: Vec<String> = armed
            .shortcut
            .inputs
            .iter()
            .filter(|input| input.ty == tilo_actions::params::ParamType::Object)
            .map(|input| input.name.to_string())
            .collect();
        let mut inputs = Map::new();
        for name in declared {
            match name.as_str() {
                WORKSPACE_INPUT => {
                    inputs.insert(name, self.workspace_input(&firing.workspace).await);
                }
                EMOJI_INPUT => {
                    inputs.insert(name, self.emoji_input(&firing.workspace).await);
                }
                CONTEXT_INPUT => {
                    if let Some((name, value)) =
                        crate::automation::context_input(&armed.shortcut, &firing.context)
                    {
                        inputs.insert(name, value);
                    }
                }
                _ => {}
            }
        }
        inputs
    }

    /// Who is in `workspace`, by name and role, as of now:
    /// `{"members": [{"member", "name", "role", "avatar"?}]}`. `role` is `null` for someone the
    /// workspace removed; a person this host serves a picture of carries its public address,
    /// where the host serves a site.
    async fn workspace_input(&self, workspace: &str) -> Value {
        let summary = match self.workspaces.summary(workspace).await {
            Ok(summary) => summary,
            Err(error) => {
                tracing::warn!(%error, %workspace, "a shortcut's workspace input was not read");
                return serde_json::json!({ "members": [] });
            }
        };
        let origin = self.workspaces.public_origin();
        let members: Vec<Value> = summary
            .members
            .iter()
            .map(|member| {
                let role = if member.removed {
                    None
                } else if member.administrator {
                    Some("owner")
                } else {
                    member.role.map(tilo_action_policy::Role::key)
                };
                let mut row = Map::from_iter([
                    (
                        "member".to_owned(),
                        serde_json::to_value(&member.id).unwrap_or(Value::Null),
                    ),
                    ("name".to_owned(), Value::from(member.name.as_str())),
                    ("role".to_owned(), role.map_or(Value::Null, Value::from)),
                ]);
                if let (Some(origin), Some(root)) = (origin.as_deref(), member.root())
                    && let Some(photo) = self.workspaces.person_profile_photo(&root)
                {
                    row.insert(
                        "avatar".to_owned(),
                        Value::from(tilo_server_protocol::public_avatars::url(
                            origin, &root, &photo,
                        )),
                    );
                }
                Value::Object(row)
            })
            .collect();
        serde_json::json!({ "members": members })
    }

    /// `workspace`'s own emoji as it holds them now: `{"emoji": [{"name", "picture"}]}`, each
    /// picture the content address of its bytes.
    async fn emoji_input(&self, workspace: &str) -> Value {
        use tilo_resource::Resource as _;
        let record = collab_types::workspace_document_id(tilo_workspace_emoji::KIND);
        let saved = match self
            .workspaces
            .resource_document(workspace, tilo_workspace_emoji::OWNER, &record)
            .await
        {
            Ok(saved) => saved,
            Err(error) => {
                tracing::warn!(%error, %workspace, "a shortcut's emoji input was not read");
                return serde_json::json!({ "emoji": [] });
            }
        };
        let Some(saved) = saved else {
            return serde_json::json!({ "emoji": [] });
        };
        let emoji = AutoCommit::load(&saved)
            .ok()
            .and_then(|doc| tilo_workspace_emoji::WorkspaceEmoji::read(&doc).ok());
        let Some(emoji) = emoji else {
            tracing::warn!(%workspace, "a shortcut's emoji record did not read");
            return serde_json::json!({ "emoji": [] });
        };
        let listed: Vec<Value> = emoji
            .emoji
            .iter()
            .map(|(name, emoji)| {
                let picture = blake3::hash(emoji.image.bytes()).to_hex().to_string();
                serde_json::json!({ "name": name, "picture": picture })
            })
            .collect();
        serde_json::json!({ "emoji": listed })
    }

    /// Start `going`'s next attempt: `None` while it runs or waits to go again, or how the
    /// firing ended when it did not start and will not.
    async fn begin(&mut self, going: &mut Going) -> Option<Ended> {
        // The first attempt is the firing's own invocation, the same on every device; each one
        // after it is a run of its own.
        let run = if going.attempt == 1 {
            going.firing.invocation
        } else {
            AutomationInvocationId::new()
        };
        let mut firing = going.firing.clone();
        firing.inputs.extend(self.host_inputs(&firing).await);
        firing.inputs = completed(&self.armed, &firing, &going.turn.lease());
        let start = Arc::clone(&self.start);
        let started = tokio::task::spawn_blocking(move || start.start(&firing, run))
            .await
            .unwrap_or_else(|error| {
                Err(ActionCallError::Unavailable {
                    reason: error.to_string(),
                })
            });
        match started {
            Ok(_) => {
                going.run = Some(run);
                self.note_run(&going.firing, run);
                None
            }
            Err(error) => {
                // A shortcut deleted or changed elsewhere, or one whose saver may not run it
                // here, did not start, and will not for this firing; one that could not start
                // for now goes again later.
                tracing::info!(shortcut = %going.firing.shortcut, trigger = going.firing.trigger.kind(), %error, "a shortcut trigger fired but the shortcut did not start");
                let transient = matches!(error, ActionCallError::Unavailable { .. });
                self.after(
                    going,
                    retry::after_failure(
                        transient,
                        error.to_string(),
                        None,
                        going.attempt,
                        tilo_clock::unix_now_ms_i64(),
                    ),
                    None,
                )
            }
        }
    }

    /// Whether `next` ends `going`: how, or `None` when it waits to go again.
    fn after(
        &self,
        going: &mut Going,
        next: retry::Next,
        report: Option<&InvocationReport>,
    ) -> Option<Ended> {
        match next {
            retry::Next::Done { ended, step, why } => Some(Ended {
                run: going.run,
                at_ms: tilo_clock::unix_now_ms_i64(),
                ended,
                step,
                why,
                counted: report.is_some_and(|report| {
                    self.armed
                        .iter()
                        .find(|armed| {
                            armed.workspace == going.firing.workspace
                                && armed.shortcut.id == going.firing.shortcut
                        })
                        .is_some_and(|armed| counted(&armed.shortcut, report))
                }),
            }),
            retry::Next::Again { at_ms } => {
                going.run = None;
                going.again_at_ms = at_ms;
                going.attempt = going.attempt.saturating_add(1);
                None
            }
        }
    }

    /// Look after every firing this device took: keep its claim, read how its run ended, start
    /// its next attempt when its wait is over, and keep it done once it ended for good.
    async fn tend(&mut self, now_ms: i64) {
        let going = std::mem::take(&mut self.going);
        for (lease, mut going) in going {
            #[cfg(feature = "agents")]
            if going.run.is_none() && self.task_trigger_withdrawn(&going.firing) {
                going.claim.release().await;
                continue;
            }
            if now_ms.saturating_sub(going.renewed_ms)
                >= i64::try_from(RENEW.as_millis()).unwrap_or(i64::MAX)
            {
                if !going.claim.renew().await {
                    // Two devices claimed it at once and the other one has it now.
                    tracing::info!(shortcut = %going.firing.shortcut, "another device took a firing this one was running");
                    continue;
                }
                going.renewed_ms = now_ms;
            }
            let ended = match going.run {
                Some(run) => match self.start.ended(&going.firing, run) {
                    Some(report) => {
                        if let Some(invocations) = &self.invocations {
                            invocations.answered(firing_state(run, &report));
                        }
                        let next = retry::after_run(&report, going.attempt, now_ms);
                        self.after(&mut going, next, Some(&report))
                    }
                    None => None,
                },
                None if now_ms >= going.again_at_ms => self.begin(&mut going).await,
                None => None,
            };
            match ended {
                Some(ended) => self.finish(going, ended).await,
                None => {
                    self.going.insert(lease, going);
                }
            }
        }
    }

    /// Keep `going` done as it `ended`, for every device, and let go of it. A run that failed for
    /// good keeps its failed invocation record, which this row names.
    async fn finish(&self, going: Going, ended: Ended) {
        let Going {
            firing,
            turn,
            claim,
            ..
        } = going;
        if let Some(answer) = &firing.answers {
            self.answer(
                &firing.workspace,
                &firing.shortcut,
                answer.trigger,
                &answer.mark,
                answer.answered_ms,
            )
            .await;
        }
        let kept = serde_json::to_value(&ended).unwrap_or_default();
        if let Err(error) = keep_done(&self.workspaces, &firing.workspace, &turn, kept).await {
            tracing::warn!(shortcut = %firing.shortcut, %error, "an ended firing was not kept done");
        }
        claim.release().await;
    }

    /// Keep that the schedule at `trigger` of `shortcut` was answered through `answered_ms`.
    async fn answer(
        &self,
        workspace: &str,
        shortcut: &str,
        trigger: usize,
        mark: &str,
        answered_ms: i64,
    ) {
        if let Err(error) = self
            .workspaces
            .answer_schedule(workspace, shortcut, trigger, mark, answered_ms)
            .await
        {
            tracing::warn!(%shortcut, %error, "a shortcut schedule's progress was not kept");
        }
    }

    /// The firings waiting for their turn here.
    #[must_use]
    pub fn waiting(&self) -> Vec<&Firing> {
        self.pending
            .values()
            .map(|waiting| &waiting.firing)
            .collect()
    }

    /// The firings this device took whose run has not ended for good.
    #[must_use]
    pub fn going(&self) -> Vec<&Firing> {
        self.going.values().map(|going| &going.firing).collect()
    }

    /// The apps' connections this device holds the lease of, each by its workspace and app.
    #[must_use]
    pub fn connections_held(&self) -> Vec<(String, String)> {
        self.connections.held()
    }
}

/// The invocation a firing's run `run` is recorded under: a run of its shortcut, made from the
/// shortcut, so whoever may write the shortcut may follow it, and its app finds it by it.
fn run_request(
    firing: &Firing,
    run: AutomationInvocationId,
) -> tilo_actions::remote::InvokeRequest {
    let resource = tilo_automation::shortcut_resource_id(&firing.shortcut);
    let from = tilo_actions::params::MadeFrom {
        resource: resource.clone(),
        kind: tilo_automation::SHORTCUT_RESOURCE_KIND.to_owned(),
    };
    let mut arguments = Map::new();
    arguments.insert(
        tilo_actions::params::FROM_ARGUMENT.to_owned(),
        from.to_json(),
    );
    tilo_actions::remote::InvokeRequest {
        invocation: tilo_actions::InvocationId(run.0),
        ..tilo_actions::remote::InvokeRequest::plain(
            tilo_actions::remote::RemoteActionTarget {
                provider: tilo_automation::SHORTCUTS_APP_ID.to_owned(),
                address: tilo_actions::ActionAddress::new(resource, "run"),
            },
            arguments,
        )
    }
}

/// How the run `run` stands, as its `report` says once it ended.
fn firing_state(
    run: AutomationInvocationId,
    report: &InvocationReport,
) -> tilo_actions::remote::InvocationState {
    let invocation = tilo_actions::InvocationId(run.0);
    tilo_actions::remote::InvocationState::new(
        invocation,
        crate::automation::completion(invocation, report),
    )
}

/// Where the record of a firing's run asks how it stands: the run engine's report of it, once
/// it ended, and running until then.
struct FiringRun {
    start: Arc<dyn StartRun>,
    firing: Firing,
    run: AutomationInvocationId,
}

impl tilo_actions::remote::ActionProvider for FiringRun {
    fn query(
        &self,
        _caller: &Caller,
        _query: tilo_actions::remote::CatalogueQuery,
    ) -> tilo_actions::remote::Pending<Result<tilo_actions::remote::CataloguePage, ActionCallError>>
    {
        tilo_actions::remote::Pending::ready(Err(ActionCallError::Unavailable {
            reason: "a shortcut's run is no catalogue".to_owned(),
        }))
    }

    fn invoke(
        &self,
        _caller: &Caller,
        _request: tilo_actions::remote::InvokeRequest,
    ) -> tilo_actions::remote::Pending<
        Result<tilo_actions::remote::InvocationReceipt, ActionCallError>,
    > {
        tilo_actions::remote::Pending::ready(Err(ActionCallError::Refused {
            reason: "a shortcut's trigger runs it again, not its record".to_owned(),
        }))
    }

    fn observe(
        &self,
        _caller: &Caller,
        _id: &tilo_actions::InvocationId,
    ) -> Option<tilo_actions::remote::InvocationState> {
        let invocation = tilo_actions::InvocationId(self.run.0);
        Some(match self.start.ended(&self.firing, self.run) {
            Some(report) => firing_state(self.run, &report),
            None => tilo_actions::remote::InvocationState::new(
                invocation,
                tilo_actions::InvocationUpdate::Accepted { invocation },
            ),
        })
    }

    fn cancel(
        &self,
        _caller: &Caller,
        _id: &tilo_actions::InvocationId,
    ) -> tilo_actions::remote::Pending<Result<(), ActionCallError>> {
        let stopped = self.start.stop(&self.firing, self.run)
            || self.start.ended(&self.firing, self.run).is_some();
        tilo_actions::remote::Pending::ready(if stopped {
            Ok(())
        } else {
            Err(ActionCallError::NotCancellable {
                reason: "this device runs that shortcut no more".to_owned(),
            })
        })
    }
}

/// How a firing ended for good, as its done row keeps it: every device reads it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Ended {
    /// The last run it started, whose invocation record says what it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<AutomationInvocationId>,
    /// When it ended, ms since the epoch.
    #[serde(default)]
    pub at_ms: i64,
    pub ended: retry::Ended,
    /// The step it stopped at, when it did not run to its end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// Whether its run took the shortcut's count step ([`crate::automation::COUNT_ACTION`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub counted: bool,
}

/// `firing`'s inputs, with each the shortcut declares and the trigger left out given its
/// default, and the [`FIRING_INPUT`] given the firing's `lease`.
fn completed(armed: &[Armed], firing: &Firing, lease: &str) -> Map<String, Value> {
    let mut inputs = firing.inputs.clone();
    let Some(armed) = armed
        .iter()
        .find(|armed| armed.workspace == firing.workspace && armed.shortcut.id == firing.shortcut)
    else {
        return inputs;
    };
    for input in &armed.shortcut.inputs {
        let name: &str = input.name.as_ref();
        if inputs.contains_key(name) {
            continue;
        }
        if name == FIRING_INPUT && input.ty == tilo_actions::params::ParamType::Text {
            inputs.insert(name.to_owned(), Value::from(lease));
        } else if let Some(default) = input
            .schema
            .as_deref()
            .and_then(|schema| schema.get("default"))
        {
            inputs.insert(name.to_owned(), default.clone());
        }
    }
    inputs
}

/// Whether `report`'s run took `shortcut`'s count step.
fn counted(shortcut: &Shortcut, report: &InvocationReport) -> bool {
    report.steps.iter().any(|entry| {
        matches!(entry.status, tilo_automation::StepStatus::Succeeded { .. })
            && crate::automation::counts(shortcut, &entry.step)
    })
}

/// Whether a webhook whose `events` names these kinds posts `kind`: every kind when it names
/// none.
fn wants_event(events: &[String], kind: &str) -> bool {
    events.is_empty() || events.iter().any(|wanted| wanted == kind)
}

/// How an invocation stands, as a webhook's receiver reads it.
fn phase_of(recorded: &tilo_invocations::Recorded) -> &'static str {
    match recorded.state.as_ref().map(|state| &state.update) {
        Some(tilo_actions::InvocationUpdate::Succeeded { .. }) => "succeeded",
        Some(tilo_actions::InvocationUpdate::Failed { .. }) => "failed",
        Some(tilo_actions::InvocationUpdate::Cancelled { .. }) => "cancelled",
        // A call still under way reads as running, as one the webhook cannot place.
        _ => "running",
    }
}

/// Whether `trigger` fires on changes to records.
const fn watches_records(trigger: &TriggerSpec) -> bool {
    matches!(
        trigger,
        TriggerSpec::ResourceChanged { .. }
            | TriggerSpec::IncomingMessage { .. }
            | TriggerSpec::AppEvent { .. }
            | TriggerSpec::Webhook { .. }
    )
}

/// Run the triggers of the shortcuts this device arms, starting each firing that is this
/// device's turn through `broker`, until the workspaces' service stops.
pub async fn run_on_device(
    workspaces: Workspaces,
    broker: Arc<crate::collab_broker::AppActionBroker>,
) {
    Runner::new(workspaces, broker, Order::WORKSPACE)
        .run()
        .await;
}

/// [`run_on_device`], firing the webhooks on the invocations the device was asked for, read
/// through `invocations`.
pub async fn run_on_device_watching_invocations(
    workspaces: Workspaces,
    broker: Arc<crate::collab_broker::AppActionBroker>,
    invocations: Arc<tilo_invocations::Invocations>,
) {
    Runner::new(workspaces, broker, Order::WORKSPACE)
        .watching_invocations(invocations)
        .run()
        .await;
}

#[cfg(test)]
#[path = "triggers_tests.rs"]
mod tests;
