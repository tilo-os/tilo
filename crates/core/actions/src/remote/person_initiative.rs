//! What a person's assistant finds to do on its own: the look-round, and
//! what it puts in front of its person.
//!
//! An assistant that only answers waits to be asked. One that works on its
//! own looks round on a rhythm (what came in, what changed where its person
//! works, what became due) and, where it finds work it could do, proposes
//! it. Two things bound that: the look-round is one of the person's own
//! events ([`super::person_events`]), with a switch, a rhythm and a day's
//! limit of its own, and a look that finds nothing new asks no model and
//! writes nothing; and what it proposes waits for its person's nod, unless
//! they said always to that kind of work.
//!
//! It learns from what is turned down: a kind of work declined twice is
//! not proposed again until its person says so.
//!
//! These actions are answered as a person's events are: for the person on
//! a device of theirs, and for an agent on a session that person handed
//! it, only in a workspace of the person's own. What widens what the
//! assistant may do alone ([`ACCEPT`], a higher limit) is the person's
//! alone.

use serde::{Deserialize, Serialize};

use super::person_events::SetUp;
use super::{ActionAddress, RemoteActionTarget};

/// The provider the server answers a person's assistant's own initiative
/// under.
pub const PROVIDER: &str = "tilo.initiative";

/// The resource the look-round's actions are of.
pub const LOOK_ROUND: &str = "look-round";
/// The kind of that resource.
pub const LOOK_ROUND_KIND: &str = "initiative.look-round";
/// The look-round as it stands, as a [`LookRound`].
pub const READ: &str = "read";
/// Have the assistant look round ([`TurnOn`]), answering a [`LookRound`].
pub const TURN_ON: &str = "turn-on";
/// Stop it looking round, answering a [`LookRound`]. What it proposed
/// stays.
pub const TURN_OFF: &str = "turn-off";
/// Change its rhythm or its day's limit ([`Settings`]), answering a
/// [`LookRound`].
pub const CHANGE: &str = "change";
/// Look round right now and propose tasks for today, answering a [`LookRound`].
/// The person's alone: an agent is refused.
pub const LOOK_NOW: &str = "look-now";

/// The resource the proposals' actions are of.
pub const PROPOSALS: &str = "proposals";
/// The kind of that resource.
pub const PROPOSALS_KIND: &str = "initiative.proposals";
/// What was proposed and what was declined, as [`Proposals`].
pub const LIST: &str = "list";
/// Put a piece of work in front of the person ([`Propose`]), answering the
/// [`Proposal`].
pub const PROPOSE: &str = "propose";
/// The person's nod ([`Accept`]), answering the [`Proposal`]. The person's
/// alone: an agent is refused.
pub const ACCEPT: &str = "accept";
/// Turn a proposal down ([`Decline`]), answering the [`Proposal`].
pub const DECLINE: &str = "decline";
/// Have a kind of work wait for a nod again ([`OfKind`]), answering
/// [`Proposals`]. The person's alone.
pub const ASK_FIRST: &str = "ask-first";
/// Let a kind that was turned down be proposed again ([`OfKind`]),
/// answering [`Proposals`]. The person's alone.
pub const PROPOSE_AGAIN: &str = "propose-again";
/// Choose whether to suggest work from connected sources and how much time to
/// spend preparing a first draft. This does not schedule scans or outside actions.
/// Takes [`ContextSuggestions`] and answers [`Proposals`].
pub const SET_CONTEXT_SUGGESTIONS: &str = "set-context-suggestions";
/// Where a reviewed assessment would run. No inference or context lookup.
pub const SNAPSHOT_OPTIONS: &str = "snapshot-options";
/// Ask for a few relevant observations to review, by protected `lookup`.
pub const SNAPSHOT_CONTEXT: &str = "snapshot-context";
/// Assess only the evidence the person supplied in the protected `snapshot`.
pub const ASSESS: &str = "assess";
/// Safe to display even when the new destination is private.
pub const SNAPSHOT_ROUTE_CHANGED: &str = "Review the model and destination again.";

/// These calls belong to one live review. Neither the session nor the link may retain
/// their evidence for a retry or send it again after reconnecting.
#[must_use]
pub fn is_snapshot(target: &RemoteActionTarget) -> bool {
    use super::person_device_context as context;

    if target.provider == context::PROVIDER && target.address.resource == context::RESOURCE {
        return matches!(
            target.address.action.as_str(),
            context::ANALYSIS_OFFER | context::ANALYZE_ONCE
        );
    }
    target.provider == PROVIDER
        && target.address.resource == PROPOSALS
        && matches!(
            target.address.action.as_str(),
            SNAPSHOT_OPTIONS | SNAPSHOT_CONTEXT | ASSESS
        )
}

/// A person's ephemeral assessment route. The opaque binding grants no authority.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SnapshotOptions {
    pub route: String,
    pub model: String,
    pub destination: String,
    pub vision: bool,
}

/// A reviewed observation. Ids are local to this assessment. A reference is
/// evidence of provenance only and must never be interpreted as an action.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SnapshotObservation {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub text: String,
    pub partial: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
}

/// One approved region, in native pixels, and the JPEG derived from it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SnapshotImage {
    pub id: String,
    pub jpeg: String,
    pub width: u32,
    pub height: u32,
    pub original_width: u32,
    pub original_height: u32,
    pub x: u32,
    pub y: u32,
    pub crop_width: u32,
    pub crop_height: u32,
}

/// The decoded secret argument of [`SNAPSHOT_CONTEXT`].
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SnapshotLookup {
    pub route: String,
    pub query: String,
    pub limit: usize,
}

/// Follow-ups use the same protected, non-replayable lookup as a search.
/// A check names complete host-issued observations, never a model-generated address.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SnapshotReview {
    pub route: String,
    pub operation: SnapshotOperation,
    pub observations: Vec<SnapshotObservation>,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SnapshotOperation {
    /// Ask explicitly for the person's own recent attempts and open assignments.
    Recent,
    /// Reopen exactly the selected sources, independently of search rankings.
    Verify,
    /// One cancellable wait for a change to an already reviewed record.
    Watch,
    /// Check the sources and the current offer of independent work in Tasks.
    Assignment,
}

/// The decoded secret argument of [`ASSESS`]. The person's request may be empty.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SnapshotRequest {
    pub route: String,
    pub observed_at_ms: i64,
    pub request: String,
    /// One visible question the person is answering. Never evidence or authority.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<String>,
    pub observations: Vec<SnapshotObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<SnapshotImage>,
}

/// An interpretation, separate from what the observations actually establish.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SnapshotGoal {
    pub goal: String,
    pub gap: String,
    pub evidence: Vec<String>,
}

/// No proposed step grants permission or carries executable arguments.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SnapshotStep {
    Read,
    Prepare,
    Ask,
    Wait,
    Done,
}

/// A suggestion for review. Only the client can map a target id back to a source.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SnapshotNextStep {
    pub kind: SnapshotStep,
    pub summary: String,
    pub target: String,
    pub check: String,
    /// A private, editable artifact for a prepare step, empty otherwise.
    #[serde(default)]
    pub draft: String,
}

/// The secret answer to [`ASSESS`]. The host records whether it supplied pixels.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SnapshotAssessment {
    pub state: String,
    pub evidence: Vec<String>,
    pub goals: Vec<SnapshotGoal>,
    pub missing: String,
    pub next: SnapshotNextStep,
    pub used_image: bool,
}

/// How often it looks round when nobody said: every half hour.
pub const DEFAULT_WHEN: &str = "every 1800 seconds";
/// The shortest time between two looks, in seconds.
pub const MIN_PERIOD_SECS: u64 = 300;
/// The most its looking may spend in a day when nobody said, in millionths
/// of the currency. A higher limit is the person's to set.
pub const DEFAULT_DAY_LIMIT_MICROS: u64 = 1_000_000;
/// The looks a [`LookRound`] lists, newest first.
pub const MAX_LOOKS: usize = 20;
/// The most proposals that wait for a person at once. A further one is
/// refused until some are decided.
pub const MAX_WAITING: usize = 20;
/// The times a kind is turned down before it is no longer proposed.
pub const QUIET_AFTER: u32 = 2;
/// The longest a kind's word may be, in bytes.
pub const MAX_KIND_BYTES: usize = 64;
/// The longest a proposal's title may be, in characters.
pub const MAX_TITLE_CHARS: usize = 160;
/// The longest a proposal's one line of why may be, in characters.
pub const MAX_WHY_CHARS: usize = 400;

/// The target of action `action` of `resource`.
#[must_use]
pub fn target(resource: &str, action: &str) -> RemoteActionTarget {
    RemoteActionTarget {
        provider: PROVIDER.to_owned(),
        address: ActionAddress::new(resource, action),
    }
}

/// What turns the look-round on. What is left out is as it was, or the
/// default the first time.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TurnOn {
    /// Its rhythm, as the line a Shortcut opens with: `every 1800 seconds`,
    /// `every day at 09:00`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    /// The most its looking may spend in a day, in millionths of the
    /// currency.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day_limit_micros: Option<u64>,
}

/// A change to the look-round. What is left out stays as it is.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Settings {
    /// Its rhythm, as [`TurnOn::when`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    /// Its day's limit, as [`TurnOn::day_limit_micros`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day_limit_micros: Option<u64>,
}

/// What one look found, in numbers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Found {
    /// What came in for the person since the last look.
    pub came_in: u64,
    /// The documents of the workspace somebody other than the assistant
    /// changed since the last look.
    pub changed: u64,
    /// The tasks that became due: within a day, or overdue.
    pub due: u64,
    /// The open tasks that are the person's or their assistant's.
    pub open: u64,
}

impl Found {
    /// Whether anything is new: something came in, changed or became due.
    /// What is merely still open is not.
    #[must_use]
    pub const fn anything_new(&self) -> bool {
        self.came_in > 0 || self.changed > 0 || self.due > 0
    }
}

/// How a look ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LookEnded {
    /// Nothing was new: no model was asked and nothing was written.
    Quiet,
    /// What was new was handed to the assistant, as one turn.
    Told,
    /// Something was new and its day was spent: nothing was started.
    OverLimit,
    Failed,
    /// The person was in their quiet hours, so the look-round waited without
    /// asking a model or advancing `seen`.
    Resting,
}

/// One look.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Look {
    pub id: String,
    /// When it looked, ms since the Unix epoch.
    pub at_ms: i64,
    pub found: Found,
    pub ended: LookEnded,
    /// Why it failed, in words for its person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// What the turn it started has cost, in millionths of the currency.
    pub cost_micros: u64,
}

/// The look-round, as [`READ`] and every action on it answer it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LookRound {
    /// Whether the assistant looks round now.
    pub on: bool,
    /// Its rhythm, as the line a Shortcut opens with.
    pub when: String,
    /// The next time it looks, ms since the Unix epoch, while it is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_at_ms: Option<i64>,
    /// The id of the event it is among the person's events, once it was
    /// turned on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<String>,
    /// The most its looking may spend in a day, in millionths of the
    /// currency.
    pub day_limit_micros: u64,
    /// What it spent on `day`.
    pub spent_today_micros: u64,
    /// The day counted, `YYYY-MM-DD`.
    pub day: String,
    /// Its last looks, newest first, [`MAX_LOOKS`] at the most.
    pub looks: Vec<Look>,
}

/// A piece of work, or an event, to put in front of the person.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Propose {
    /// The assistant's own short word for this sort of work, the same each
    /// time: lower case, digits and dashes.
    pub kind: String,
    /// What would be done, as a task's title reads.
    pub title: String,
    /// One line of why.
    pub why: String,
    /// The event to set up, when what is proposed is that something that
    /// comes round again is done by itself. Left out, a task is proposed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<SetUp>,
}

/// The person's nod to a proposal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Accept {
    pub proposal: String,
    /// Let this kind of work start without a nod from now on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub always: bool,
}

/// A proposal turned down.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Decline {
    pub proposal: String,
    /// Why, in the person's words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// A kind of work, named by its word.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OfKind {
    pub kind: String,
}

/// Change the suggestion preference for this host, workspace and person.
/// The boolean is required so a partial or malformed request cannot opt in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ContextSuggestions {
    pub enabled: bool,
    /// Omitted by older clients which asked only for suggestions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft_seconds: Option<u32>,
}

/// Where a proposal stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    /// It waits for its person's nod.
    Proposed,
    /// Its person said always to its kind: the work began with no nod.
    Started,
    Accepted,
    Declined,
}

impl State {
    /// Whether the proposal still waits for its person.
    #[must_use]
    pub const fn waits(self) -> bool {
        matches!(self, Self::Proposed)
    }
}

/// The task a proposal stands as in the workspace's tracker.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProposedTask {
    /// The issue, by its address in the tracker.
    pub issue: String,
    /// Its number there, when the tracker said it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u64>,
}

/// One proposal, as [`LIST`] and every action on it answer it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Proposal {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub why: String,
    /// This is an observation from the person's synced context. It always
    /// waits for an explicit decision, even for a normally preapproved kind.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_context: bool,
    /// The task it stands as, for a proposed piece of work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<ProposedTask>,
    /// The event that would be set up, for a proposed event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<SetUp>,
    pub state: State,
    /// When it was proposed, ms since the Unix epoch.
    pub proposed_at_ms: i64,
    /// When its person decided, or it began alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at_ms: Option<i64>,
    /// The look it came from, when a look-round's turn proposed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<String>,
    /// The id of the event set up, once a proposed event was accepted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set_up: Option<String>,
}

/// What a person made of one kind of work.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Kind {
    pub kind: String,
    /// How many times it was turned down.
    pub declined: u32,
    /// It is not proposed again: turned down [`QUIET_AFTER`] times.
    pub quiet: bool,
    /// It starts without a nod.
    pub always: bool,
}

/// What a person's assistant proposed, newest first, and what the person
/// made of each kind.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Proposals {
    pub proposals: Vec<Proposal>,
    pub kinds: Vec<Kind>,
    /// Whether this host has the person's permission for suggestions from
    /// device context. The current assistant, grants and membership still apply.
    #[serde(default)]
    pub context_suggestions: bool,
    /// Zero means suggest only. Existing installations start there.
    #[serde(default)]
    pub draft_seconds: u32,
}

/// `kind` as it is kept: trimmed, lower case, what is neither a letter nor
/// a digit as one dash. None for a word that names nothing or is longer
/// than [`MAX_KIND_BYTES`].
#[must_use]
pub fn kind_word(kind: &str) -> Option<String> {
    let mut word = String::new();
    for c in kind.trim().chars() {
        if c.is_alphanumeric() {
            word.extend(c.to_lowercase());
        } else if !word.is_empty() && !word.ends_with('-') {
            word.push('-');
        }
    }
    let word = word.trim_end_matches('-').to_owned();
    (!word.is_empty() && word.len() <= MAX_KIND_BYTES).then_some(word)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_suggestions_require_an_explicit_boolean_and_default_off_on_old_hosts() {
        let list: Proposals = serde_json::from_value(serde_json::json!({
            "proposals": [{"id":"p", "kind":"review", "title":"Check the plan",
                "why":"Something changed", "state":"proposed", "proposedAtMs":5}],
            "kinds": []
        }))
        .unwrap();
        assert!(!list.context_suggestions && !list.proposals[0].from_context);
        for wrong in [
            serde_json::json!({}),
            serde_json::json!({"enabled":"true"}),
            serde_json::json!({"enabled":true, "always":true}),
        ] {
            assert!(serde_json::from_value::<ContextSuggestions>(wrong).is_err());
        }
        assert_eq!(
            serde_json::to_value(ContextSuggestions {
                enabled: true,
                draft_seconds: None
            })
            .unwrap(),
            serde_json::json!({"enabled":true})
        );
    }

    #[test]
    fn a_kind_is_one_word_however_it_was_written() {
        assert_eq!(
            kind_word("  Reply to unanswered mail! ").as_deref(),
            Some("reply-to-unanswered-mail")
        );
        assert_eq!(
            kind_word("price_page--watch").as_deref(),
            Some("price-page-watch")
        );
        assert_eq!(kind_word("Überblick").as_deref(), Some("überblick"));
        assert_eq!(kind_word(" - "), None, "a word that names nothing");
        assert_eq!(kind_word(&"x".repeat(MAX_KIND_BYTES + 1)), None);
    }

    #[test]
    fn only_what_came_in_changed_or_became_due_is_new() {
        assert!(!Found::default().anything_new());
        assert!(
            !Found {
                open: 7,
                ..Found::default()
            }
            .anything_new(),
            "what is still open is not new"
        );
        for found in [
            Found {
                came_in: 1,
                ..Found::default()
            },
            Found {
                changed: 1,
                ..Found::default()
            },
            Found {
                due: 1,
                ..Found::default()
            },
        ] {
            assert!(found.anything_new(), "{found:?}");
        }
    }

    #[test]
    fn the_shapes_read_as_a_client_writes_them() {
        let on: TurnOn =
            serde_json::from_value(serde_json::json!({"when": "every day at 09:00"})).unwrap();
        assert_eq!(on.when.as_deref(), Some("every day at 09:00"));
        assert_eq!(on.day_limit_micros, None);
        let look = Look {
            id: "l1".into(),
            at_ms: 5,
            found: Found {
                came_in: 2,
                ..Found::default()
            },
            ended: LookEnded::OverLimit,
            why: None,
            cost_micros: 0,
        };
        assert_eq!(
            serde_json::to_value(&look).unwrap(),
            serde_json::json!({
                "id": "l1",
                "atMs": 5,
                "found": {"cameIn": 2, "changed": 0, "due": 0, "open": 0},
                "ended": "over-limit",
                "costMicros": 0,
            })
        );
        let accept: Accept = serde_json::from_value(serde_json::json!({"proposal": "p1"})).unwrap();
        assert!(!accept.always, "a nod is for the one proposal");
        assert!(State::Proposed.waits() && !State::Started.waits());
        let resting = serde_json::to_value(LookEnded::Resting).unwrap();
        assert_eq!(resting, serde_json::json!("resting"));
        assert_eq!(
            serde_json::from_value::<LookEnded>(resting).unwrap(),
            LookEnded::Resting
        );
    }
}
