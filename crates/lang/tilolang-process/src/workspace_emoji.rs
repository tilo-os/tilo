//! The workspace's emoji as an instance's window is shown them. The window has no connection of
//! its own, so the instance's host reads the workspace's emoji record on the app's connection,
//! through the one record read every caller reads a resource with, followed past each answer: it
//! sends the window the emoji whenever they change ([`ToUi::Emoji`]), with whether the device lets
//! the person add one. What the person asks of them at the window ([`ToApp::AddEmoji`],
//! [`ToApp::RemoveEmoji`]) goes through the dispatch as the record's own actions, called by the
//! app for the person under the window's press: the workspace's grants and roles decide each one
//! at the gate, and the device that keeps the record makes it.

use std::collections::HashMap;

use collaboration::{CollabEvent, CollabRequest, CollaborationManager};
use tilo_actions::remote::{
    InvokeArgument, InvokeRequest, MAX_REMOTE_WAIT_MS, ReadAnswer, ReceiptStatus,
    RemoteActionMessage, RemoteActionTarget, ResourceReadRequest,
};
use tilo_actions::shown::{ActionDecision, ActionVerdict, ShownAction};
use tilo_actions::{InvocationId, InvocationUpdate};
use tilo_render_protocol::patch::{ShownEmoji, ToApp, ToUi};
use tilo_resource::{Invoke, Resource as _};
use tilo_ui_base::permissions::TreePath;
use tilo_workspace_emoji::{EmojiImage, KIND, OWNER, WorkspaceEmoji as Record, workspace_emoji};

type State = <Record as tilo_resource::Resource>::State;

// What a window is sent is what the record keeps: one limit for both.
const _: () = assert!(tilo_workspace_emoji::MAX_EMOJI == tilo_render_protocol::patch::MAX_EMOJI);
const _: () = assert!(
    tilo_workspace_emoji::MAX_IMAGE_BYTES == tilo_render_protocol::patch::MAX_EMOJI_PICTURE_BYTES
);

/// Where this follower numbers its reads on the app's connection: the instance's own reads count
/// up from one and the shell page's from 2^32, so these start well above both. A reading is taken
/// by the reader whose number it carries.
const FIRST_CORRELATION: u64 = 3 << 32;

/// A call of the record's actions the person made at the window, waiting for its answer.
enum Call {
    /// Adding the emoji named so.
    Add(String),
    /// Removing one.
    Remove,
}

/// The workspace's emoji record, followed for an instance's window.
pub(crate) struct FollowedEmoji {
    workspace: String,
    /// The record's id in the workspace: Chat's one record of the workspace's emoji.
    record: String,
    person: tilo_resource::MemberId,
    next: u64,
    /// The read on its way, and the revision the last answer stood at, which the next read waits
    /// past.
    reading: Option<u64>,
    revision: Option<String>,
    /// The emoji as last read: `None` until the workspace answered, the empty state when it
    /// holds no record yet.
    state: Option<State>,
    /// The ask of the device's verdicts on its way, and the verdicts the last answer stood at.
    asking: Option<u64>,
    decided: Option<String>,
    may_add: bool,
    /// What the window was last shown: the revision and whether it could add.
    shown: Option<(Option<String>, bool)>,
    calls: HashMap<InvocationId, Call>,
    /// What the window is to be told of its calls, and why one did not happen, in words.
    answers: Vec<ToUi>,
    failures: Vec<String>,
}

impl FollowedEmoji {
    /// The record of `workspace`, read for a window at which `person` asks.
    pub(crate) fn new(workspace: &str, person: &str) -> Self {
        Self {
            workspace: workspace.to_owned(),
            record: collab_types::workspace_document_id(KIND),
            person: tilo_resource::MemberId::person(person),
            next: FIRST_CORRELATION,
            reading: None,
            revision: None,
            state: None,
            asking: None,
            decided: None,
            may_add: false,
            shown: None,
            calls: HashMap::new(),
            answers: Vec::new(),
            failures: Vec::new(),
        }
    }

    fn correlation(&mut self) -> u64 {
        let correlation = self.next;
        self.next = self.next.saturating_add(1);
        correlation
    }

    /// Ask what is not on its way: the record read again once it moves past what was last read,
    /// and the device's verdicts once they change.
    pub(crate) fn say(&mut self, manager: &mut CollaborationManager) {
        if self.reading.is_none() {
            let correlation = self.correlation();
            let read = ResourceReadRequest {
                workspace: self.workspace.clone(),
                app: OWNER.to_owned(),
                record: self.record.clone(),
                joined: false,
                wait_ms: self.revision.is_some().then_some(MAX_REMOTE_WAIT_MS),
                after: self.revision.clone(),
                answer: ReadAnswer::Document,
            };
            let message = RemoteActionMessage::ResourceRead {
                correlation,
                on_behalf_of: None,
                read,
            };
            if manager.send(CollabRequest::RemoteAction {
                message,
                press: None,
            }) {
                self.reading = Some(correlation);
            }
        }
        if self.asking.is_none() {
            let correlation = self.correlation();
            let message = RemoteActionMessage::ShownActionsRequest {
                correlation,
                actions: Self::questions(),
                wait_ms: self.decided.is_some().then_some(MAX_REMOTE_WAIT_MS),
                after: self.decided.clone(),
            };
            if manager.send(CollabRequest::RemoteAction {
                message,
                press: None,
            }) {
                self.asking = Some(correlation);
            }
        }
    }

    /// What the device is asked of the record's actions: adding one, the one the picker offers.
    fn questions() -> Vec<ShownAction> {
        question(Record::ADD_EMOJI.id()).into_iter().collect()
    }

    /// Take `event` when it answers this follower: a reading of the record, the device's
    /// verdicts, or how a call went. Whether it did.
    pub(crate) fn take(&mut self, event: &CollabEvent) -> bool {
        let CollabEvent::RemoteAction { message } = event else {
            return false;
        };
        match message {
            RemoteActionMessage::ResourceReading {
                correlation,
                result,
            } if self.reading == Some(*correlation) => {
                self.reading = None;
                match result {
                    Ok(reading) => self.read(reading),
                    Err(error) => tracing::debug!(%error, "the workspace's emoji did not read"),
                }
                true
            }
            RemoteActionMessage::ShownActionsResponse {
                correlation,
                result,
            } if self.asking == Some(*correlation) => {
                self.asking = None;
                if let Ok(decisions) = result {
                    self.decide(decisions);
                }
                true
            }
            RemoteActionMessage::Receipt(receipt)
                if self.calls.contains_key(&receipt.invocation) =>
            {
                let ended = match &receipt.status {
                    ReceiptStatus::Accepted => return true,
                    ReceiptStatus::Completed { .. } => Ok(()),
                    ReceiptStatus::Failed { error } => Err(error.message.clone()),
                    ReceiptStatus::Rejected { error } => Err(error.said()),
                    ReceiptStatus::Cancelled { .. } => Err(cancelled()),
                };
                self.ended(receipt.invocation, ended);
                true
            }
            RemoteActionMessage::Update {
                invocation, state, ..
            } if self.calls.contains_key(invocation) => {
                let ended = match state.as_ref().map(|state| &state.update) {
                    Some(
                        InvocationUpdate::Accepted { .. }
                        | InvocationUpdate::Progress { .. }
                        | InvocationUpdate::Item { .. },
                    ) => return true,
                    Some(InvocationUpdate::Succeeded { .. }) => Ok(()),
                    Some(InvocationUpdate::Failed { error, .. }) => Err(error.message.clone()),
                    Some(InvocationUpdate::Cancelled { .. }) => Err(cancelled()),
                    None => Err(tilo_ui_base::i18n::widget_text(
                        "workspace-emoji-unavailable",
                    )),
                };
                self.ended(*invocation, ended);
                true
            }
            _ => false,
        }
    }

    /// Take the reading `reading` of the record.
    fn read(&mut self, reading: &str) {
        let Ok(reading) = serde_json::from_str::<serde_json::Value>(reading) else {
            tracing::warn!("the workspace's emoji read as no reading");
            return;
        };
        let record = reading
            .get("records")
            .and_then(|records| records.get(0))
            .cloned()
            .unwrap_or_default();
        let state = if record.get("arriving").and_then(serde_json::Value::as_bool) == Some(true) {
            // Still on its way to the device: read again once it moved.
            None
        } else if let Some(document) = record.get("document").and_then(serde_json::Value::as_str) {
            let loaded = hex::decode(document)
                .map_err(|error| error.to_string())
                .and_then(|bytes| {
                    automerge::AutoCommit::load(&bytes).map_err(|error| error.to_string())
                });
            match loaded.as_ref().map(tilo_resource::Reader::<Record>::read) {
                Ok(Ok(reader)) => Some((**reader.state()).clone()),
                Ok(Err(error)) => {
                    tracing::warn!(%error, "the workspace's emoji do not read");
                    None
                }
                Err(error) => {
                    tracing::warn!(%error, "the workspace's emoji are no document");
                    None
                }
            }
        } else {
            // The workspace holds no record yet: no emoji, until the first is added.
            Some(State::default())
        };
        self.revision = reading
            .get("revision")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
        if state.is_some() {
            self.state = state;
        }
    }

    /// Take the device's `decisions` on the record's actions.
    fn decide(&mut self, decisions: &[ActionDecision]) {
        self.decided = Some(tilo_actions::shown::decisions_revision(decisions));
        let asked = Self::questions();
        // One the person confirms first is offered: the call asks them as it runs.
        self.may_add = decisions.iter().any(|decision| {
            asked.contains(&decision.action)
                && !matches!(decision.verdict, ActionVerdict::Refused(_))
        });
    }

    /// The call `invocation` ended as `ended`: an add tells the window, and a failure says why.
    fn ended(&mut self, invocation: InvocationId, ended: Result<(), String>) {
        let Some(call) = self.calls.remove(&invocation) else {
            return;
        };
        match (call, ended) {
            (Call::Add(name), Ok(())) => self.answers.push(ToUi::EmojiAdded(Ok(name))),
            (Call::Add(_), Err(why)) => self.answers.push(ToUi::EmojiAdded(Err(why))),
            (Call::Remove, Ok(())) => {}
            (Call::Remove, Err(why)) => self.failures.push(why),
        }
    }

    /// What the window is to be shown of the emoji, when they or what it may do changed since
    /// it was last shown them: once the workspace answered.
    pub(crate) fn show(&mut self) -> Option<ToUi> {
        let state = self.state.as_ref()?;
        let now = (self.revision.clone(), self.may_add);
        if self.shown.as_ref() == Some(&now) {
            return None;
        }
        let emoji = state
            .emoji
            .iter()
            .map(|(name, emoji)| ShownEmoji {
                name: name.clone(),
                picture: emoji.image.bytes().to_vec(),
            })
            .collect();
        self.shown = Some(now);
        Some(ToUi::Emoji {
            emoji,
            may_add: self.may_add,
        })
    }

    /// What the window is to be told of the calls that ended, and why the ones that failed did.
    pub(crate) fn take_answers(&mut self) -> (Vec<ToUi>, Vec<String>) {
        (
            std::mem::take(&mut self.answers),
            std::mem::take(&mut self.failures),
        )
    }

    /// Call what the person asked at the window ([`ToApp::AddEmoji`], [`ToApp::RemoveEmoji`])
    /// through the dispatch, under the press it was asked with.
    pub(crate) fn ask(&mut self, asked: ToApp, manager: &mut CollaborationManager) {
        match asked {
            ToApp::AddEmoji {
                name,
                after_file,
                picture,
            } => {
                let free = if after_file {
                    self.state.clone().unwrap_or_default().free_name(&name)
                } else {
                    Some(name.clone())
                };
                let Some(name) = free else {
                    self.answers.push(ToUi::EmojiAdded(Err(format!(
                        "{name} cannot name an emoji"
                    ))));
                    return;
                };
                let invoke = Record::ADD_EMOJI.with(workspace_emoji::AddEmoji {
                    name: name.clone(),
                    image: EmojiImage(picture).to_base64(),
                });
                if let Err(why) = self.call(&invoke, Call::Add(name), manager) {
                    self.answers.push(ToUi::EmojiAdded(Err(why)));
                }
            }
            ToApp::RemoveEmoji { name } => {
                let own = self
                    .state
                    .as_ref()
                    .and_then(|state| state.get(&name))
                    .is_some_and(|emoji| emoji.added_by == self.person);
                // One's own goes by the record's own removal, anyone else's as moderation, which
                // the workspace's roles decide.
                let invoke = if own {
                    Record::REMOVE_EMOJI.with(workspace_emoji::RemoveEmoji { name })
                } else {
                    Record::REMOVE_ANY_EMOJI.with(workspace_emoji::RemoveAnyEmoji { name })
                };
                if let Err(why) = self.call(&invoke, Call::Remove, manager) {
                    self.failures.push(why);
                }
            }
            _ => {}
        }
    }

    /// Send `invoke` to the dispatch as the app's call for the person, under the window's press.
    fn call(
        &mut self,
        invoke: &Invoke<Record>,
        call: Call,
        manager: &mut CollaborationManager,
    ) -> Result<(), String> {
        if let Some(refusal) = invoke.refusal() {
            return Err(refusal.to_owned());
        }
        let invocation = InvocationId::new();
        let request = InvokeRequest {
            asks: false,
            invocation,
            target: RemoteActionTarget {
                provider: OWNER.to_owned(),
                address: invoke.address(),
            },
            argument: InvokeArgument::Json(invoke.arguments.clone()),
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        };
        if !manager.send(CollabRequest::RemoteAction {
            message: RemoteActionMessage::Invoke(request),
            press: tilo_ui_base::press::take_for_call(),
        }) {
            return Err(tilo_ui_base::i18n::widget_text(
                "workspace-emoji-unavailable",
            ));
        }
        self.calls.insert(invocation, call);
        Ok(())
    }
}

/// What the device is asked of the record's action `action` (`add-emoji`), as it decides it at
/// the gate: the action's node on the workspace's one emoji record.
pub(crate) fn question(action: &str) -> Option<ShownAction> {
    let declared = Record::declarations()
        .into_iter()
        .find(|declared| declared.id == action)?;
    Some(ShownAction::at(
        tilo_actions::action_node(
            &TreePath::root(),
            OWNER,
            KIND,
            &collab_types::workspace_document_id(KIND),
            declared.field,
            declared.id,
        ),
        declared.kind,
    ))
}

fn cancelled() -> String {
    tilo_ui_base::i18n::widget_text("workspace-emoji-unavailable")
}
