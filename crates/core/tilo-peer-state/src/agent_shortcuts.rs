//! The shortcut a new agent comes with, which starts its turn on the changes it answers: the
//! same triggers any shortcut uses, saved by the person who made the agent and named after it.
//! The workspace's record of its agents saves and removes it where an agent is made and
//! retired; what answers the shortcut's step is the agents' own.

use serde_json::json;
use tilo_actions::ActionKey;
use tilo_actions::api::ActionAddress;
use tilo_actions::params::{ActionParam, ParamType};
use tilo_automation::shortcut::Test;
use tilo_automation::{
    ActorFilter, Binding, ChangeFilter, EVENT_INPUT, Selector, Shortcut, Step, StepKind,
    TriggerSpec,
};

/// The standard membership change for an agent created by this person.
/// The workspace decides the grant when the person's device submits it.
#[must_use]
pub fn admit(workspace: &str, agent: &str, person: &str) -> tilo_action_policy::Change {
    use tilo_action_policy::{Answer, Change, Grant, Grantee, TreePath};
    Change::Grant(Grant::new(
        format!("agent-member:{agent}"),
        Grantee::agent(agent, person.to_owned()),
        TreePath::workspace(workspace),
        tilo_action_types::KindSet::READ_UNDOABLE,
        Answer::Allow,
        Grantee::person(person.to_owned()),
    ))
}

/// Save the default triggers for an agent of this device's person.
/// The host can run them only with that person's signed proof.
///
/// # Errors
/// The device refused to sign the shortcut.
pub async fn save_triggers(
    workspace: &str,
    agent: &str,
    name: &str,
    model_device: Option<[u8; 32]>,
    device: &tilo_user_identity::DeviceCert,
    signer: &dyn collab_types::signer::DeviceSigner,
) -> Result<crate::workspace_membership::WorkspaceMembershipCommand, String> {
    use crate::workspace_membership::{SettingsChange, WorkspaceMembershipCommand};
    let person = hex::encode(device.user_public_key);
    let mut shortcut = triggers_on(agent, &person, name, model_device);
    crate::workspace::sign_saved_shortcut_async(workspace, &mut shortcut, device, signer).await?;
    Ok(WorkspaceMembershipCommand::Settings(
        SettingsChange::Shortcuts(tilo_automation::ShortcutChange::Save(Box::new(shortcut))),
    ))
}

/// The provider the agents' answers are taken under in the daemon's dispatch.
pub const PROVIDER: &str = "tilo.agents";
/// The kind of resource an agent is published as.
pub const AGENT_KIND: &str = "agents.agent";
/// The action that starts an agent's turn on what triggered it.
pub const ANSWER: &str = "answer";
/// The argument that names the change that started the turn (the turn’s cause).
pub const CAUSE: &str = "cause";

/// The computer to give the first chance to answer, when setup runs on another device.
pub const MODEL_DEVICE: &str = "model_device";

/// Read only a fixed choice covered by the saved shortcut's signature. The triggering
/// message cannot select the device. This changes claim order, never eligibility.
#[must_use]
pub fn model_device(shortcut: &Shortcut) -> Option<[u8; 32]> {
    if !answers_change(shortcut) {
        return None;
    }
    let StepKind::Invoke { args, .. } = &shortcut.steps.first()?.kind else {
        return None;
    };
    let Binding::Literal(value) = args.get(MODEL_DEVICE)? else {
        return None;
    };
    let mut key = [0; 32];
    hex::decode_to_slice(value.as_str()?, &mut key).ok()?;
    Some(key)
}

/// tilolang Chat, whose messages an agent is mentioned and written to in.
pub const CHAT: &str = "so.tilo.chat";
/// The kind of a message of [`CHAT`].
pub const MESSAGE: &str = "tl.so.tilo.chat.Message";
/// tilolang Tasks, whose tasks are assigned to an agent.
pub const TASKS: &str = "so.tilo.tasks";
/// The kind of a task of [`TASKS`].
pub const TASK: &str = "tl.so.tilo.tasks.Task";
/// The token Tasks replaces only when assigning work or resuming it.
pub const ASSIGNMENT: &str = "assignment_generation";

/// Replaying a change reuses its assignment. A task written by an older package has
/// no token and keeps its original, per-item turn identity.
#[must_use]
pub fn assignment_generation(event: &tilo_automation::dispatch::DocumentEvent) -> Option<&str> {
    if event.kind != TASK {
        return None;
    }
    event
        .after
        .as_ref()?
        .get(ASSIGNMENT)?
        .as_str()
        .filter(|token| !token.is_empty())
}

/// The agent shortcut's only step, including the form older devices saved. Other
/// automations on the same task still fire once for a batch as a whole.
#[must_use]
pub fn answers_change(shortcut: &Shortcut) -> bool {
    matches!(shortcut.steps.as_slice(),
        [Step { kind: StepKind::Invoke { action, .. }, .. }]
        if action.app == tilo_actions::remote::WORKSPACE_AGENTS_APP
            && action.kind == AGENT_KIND
            && action.action == ANSWER)
}

/// tilolang Mail, where a new arrival can receive an unsent draft.
pub const MAIL: &str = "so.tilo.mail";
/// The kind of a message of [`MAIL`].
pub const MAIL_MESSAGE: &str = "tl.so.tilo.mail.Message";
/// The workspace's moderation record, whose reports an agent watching chat also sees.
pub const MODERATION: &str = "tilo.moderation";
/// The verbs that file a report on it.
pub const REPORTS: [&str; 2] = ["report-message", "report-person"];

/// The resource `agent` is published as: `agents.agent:<id>`.
#[must_use]
pub fn agent_resource(agent: &str) -> String {
    format!("{AGENT_KIND}:{agent}")
}

/// The agent a resource id names, when it names one.
#[must_use]
pub fn agent_of(resource: &str) -> Option<&str> {
    resource
        .strip_prefix(AGENT_KIND)?
        .strip_prefix(':')
        .filter(|id| !id.is_empty())
}

/// The address of `agent`'s answer: `agents.agent:<id>#answer`.
#[must_use]
pub fn answer_address(agent: &str) -> ActionAddress {
    ActionAddress::new(agent_resource(agent), ANSWER)
}

/// The id of the shortcut that holds `agent`'s triggers.
#[must_use]
pub fn shortcut_id(agent: &str) -> String {
    format!("agent-{agent}")
}

/// A worker's own trigger, for direct mentions and explicit assignments.
#[must_use]
pub fn mention_shortcut_id(agent: &str) -> String {
    format!("sub-agent-{agent}")
}

/// The id of the shortcut that makes `agent` watch a workspace's chat.
#[must_use]
pub fn moderation_shortcut_id(agent: &str) -> String {
    format!("moderation-{agent}")
}

/// tilolang Discussion, whose comments an agent answers a task with.
pub const DISCUSSION: &str = "so.tilo.lang.discussion";

/// What names the agent `agent` of `person` wherever a resource holds it: inside a mention in
/// rich text (the mark's value is the member's id as JSON), and inside an actor a field holds (a
/// task's assignee, the person of a direct conversation), each kept as JSON text.
fn named(agent: &str, person: &str) -> String {
    names(&tilo_member_types::MemberId::agent(agent, person))
}

fn mention(who: (&str, &str)) -> TriggerSpec {
    watch(
        who,
        MESSAGE,
        "item.body",
        Test::Has(json!(named(who.0, who.1))),
    )
}

/// An explicit new assignment or resume is allowed to come from the agent itself. This
/// lets an agent delegate a piece to itself, without following its own session bookkeeping.
/// The store's change, not a verb's spelling or the current value alone, decides what was
/// written. A copy of the agent's own work must still not ask it to do the work again.
fn assignment((agent, person): (&str, &str)) -> TriggerSpec {
    let member =
        String::from_utf8_lossy(&tilo_member_types::MemberId::agent(agent, person).actor_bytes())
            .into_owned();
    TriggerSpec::ResourceChanged {
        kind: TASK.to_owned(),
        actions: Vec::new(),
        fields: Vec::new(),
        by: ActorFilter::Anyone,
        filter: ChangeFilter::of([
            ("origin", Test::IsNot(json!(member))),
            ("item.assignee", Test::Has(json!(named(agent, person)))),
            ("item.$changed", Test::Has(json!(ASSIGNMENT))),
            ("item.assignment_generation", Test::IsNot(json!(""))),
            ("item.done", Test::IsNot(json!(true))),
        ]),
    }
}

/// A sub-agent answers jobs and notes addressed to it in Chat, and tasks handed
/// explicitly to it. It has no standing inbox or direct conversation trigger.
#[must_use]
pub fn mentions(agent: &str, person: &str, name: &str) -> Shortcut {
    let who = (agent, person);
    answering(
        who,
        None,
        mention_shortcut_id(agent),
        name.to_owned(),
        vec![mention(who), assignment(who)],
    )
}

/// What names `member` inside an actor a field holds, kept as JSON text: its id without the
/// braces of whatever wraps it.
#[must_use]
pub fn names(member: &tilo_member_types::MemberId) -> String {
    let member = serde_json::to_string(member).unwrap_or_default();
    // `{"agent":{"id":"<id>","person":"<person>"}}` without its braces: the same within any
    // actor that wraps it.
    member
        .strip_prefix('{')
        .and_then(|inner| inner.strip_suffix('}'))
        .unwrap_or(&member)
        .to_owned()
}

/// The triggers a new agent comes with, as one shortcut named after it whose one step starts
/// the agent's turn on the change that fired it: a message that mentions it, a message in its
/// direct conversation, a task assigned to it, and new unread mail in the workspace's
/// mailbox. Only an explicit assignment or resume asks it to answer its own work. An
/// event's instruction from its person's host also starts it.
#[must_use]
pub fn triggers(agent: &str, person: &str, name: &str) -> Shortcut {
    triggers_on(agent, person, name, None)
}

fn triggers_on(agent: &str, person: &str, name: &str, model_device: Option<[u8; 32]>) -> Shortcut {
    let who = (agent, person);
    answering(
        who,
        model_device,
        shortcut_id(agent),
        name.to_owned(),
        vec![
            // A message whose text mentions it, in any conversation.
            mention(who),
            // A message in its direct conversation: it is one of the conversation's people,
            // kept as the set's actor text. Its own answer, made by the agent, leaves it out; an
            // event's instruction, made by the event's own run, is a message to answer.
            watch(
                who,
                MESSAGE,
                "item.$in.people",
                Test::Has(json!(named(agent, person))),
            ),
            // A reply in a thread of its direct conversation: the thread is nested in the
            // conversation, whose people it is among.
            watch(
                who,
                MESSAGE,
                "item.$in.$in.people",
                Test::Has(json!(named(agent, person))),
            ),
            // Keep the original index (and therefore the firing identity) for older packages.
            watching(
                who,
                TASK,
                Vec::new(),
                vec![
                    ("item.assignee", Test::Has(json!(named(agent, person)))),
                    // Every text token contains the empty string. Check this field alone,
                    // so a task mentioning the field's name in its notes is still offered.
                    ("item.assignment_generation", Test::Lacks(json!(""))),
                ],
            ),
            // The connector distinguishes a delivery from a replay, import or backfill.
            // Never ask an agent to process drafts, junk or sent mail on this trigger.
            watching(
                who,
                MAIL_MESSAGE,
                Vec::new(),
                vec![
                    ("incoming_message", Test::Is(json!(true))),
                    ("item.mailbox", Test::Is(json!("inbox"))),
                    ("item.unread", Test::Is(json!(true))),
                    ("item.inbox_arrival", Test::Is(json!(true))),
                ],
            ),
            assignment(who),
        ],
    )
}

/// What a Moderator saves to put `agent` to watching a workspace's chat: one shortcut named
/// after it, whose one step starts the agent's turn on a message a member posted, answered
/// where the message was posted, and on a report filed against a message or a person, answered
/// in the moderation record. It fires on every message and report like the agent's own triggers
/// do, leaving out the agent's own changes and a copy of one carried back from elsewhere, so
/// the agent's removal or reply never starts it again. Saved as an ordinary shortcut of the
/// person who keeps the agent ([`triggers`] beside it), the same runner fires it and the same
/// answer takes its turn; removing that shortcut turns the watch off again.
#[must_use]
pub fn moderates(agent: &str, person: &str, name: &str) -> Shortcut {
    let who = (agent, person);
    answering(
        who,
        None,
        moderation_shortcut_id(agent),
        format!("{name} moderates"),
        vec![
            watch_all(who, MESSAGE),
            watch_actions(who, MODERATION, REPORTS.to_vec()),
        ],
    )
}

/// The one step of the agent `agent` of `person` (`who`) that starts its turn on the change a
/// trigger hands it, as the shortcut `id`, named `name`, whose triggers are `triggers`.
fn answering(
    (agent, _): (&str, &str),
    model_device: Option<[u8; 32]>,
    id: String,
    name: String,
    triggers: Vec<TriggerSpec>,
) -> Shortcut {
    let mut step_args = std::collections::BTreeMap::new();
    if let Some(computer) = model_device {
        step_args.insert(
            MODEL_DEVICE.to_owned(),
            Binding::Literal(json!(hex::encode(computer))),
        );
    }
    step_args.insert(
        EVENT_INPUT.to_owned(),
        Binding::Input(EVENT_INPUT.to_owned()),
    );
    // The cause as it starts the turn: the app, the kind and id of the item the change made,
    // the resource it is nested in, and the change itself.
    step_args.insert(
        CAUSE.to_owned(),
        Binding::Object(std::collections::BTreeMap::from([
            (
                "app".to_owned(),
                Binding::Input(format!("{EVENT_INPUT}/app")),
            ),
            (
                "kind".to_owned(),
                Binding::Input(format!("{EVENT_INPUT}/kind")),
            ),
            (
                "resource".to_owned(),
                Binding::Input(format!("{EVENT_INPUT}/record")),
            ),
            (
                "in".to_owned(),
                Binding::Input(format!("{EVENT_INPUT}/after/$in/$id")),
            ),
            (
                "change".to_owned(),
                Binding::Input(format!("{EVENT_INPUT}/change")),
            ),
        ])),
    );
    Shortcut {
        id,
        name,
        inputs: vec![ActionParam::required(
            EVENT_INPUT,
            ParamType::Object,
            "The change that started the agent's turn",
        )],
        steps: vec![Step::new(
            ANSWER,
            StepKind::Invoke {
                action: ActionKey::new(
                    tilo_actions::remote::WORKSPACE_AGENTS_APP,
                    AGENT_KIND,
                    ANSWER,
                ),
                resource: Selector::Fixed(agent_resource(agent)),
                args: step_args,
                appearance: None,
            },
        )],
        step_timeout_secs: None,
        output: None,
        grant: answering_grant(agent, &triggers),
        triggers,
        saved_by: None,
        saved_proof: None,
        paused: false,
    }
}

/// What the shortcut that starts `agent`'s turn may do: start that agent's answer, and read
/// the changes its `triggers` watch. A shortcut does nothing its grant leaves out, so one with
/// none would fire and start no turn.
fn answering_grant(agent: &str, triggers: &[TriggerSpec]) -> Vec<tilo_action_policy::Rule> {
    let mut grant = vec![tilo_automation::grant::action_rule(
        tilo_actions::remote::WORKSPACE_AGENTS_APP,
        AGENT_KIND,
        Some(&agent_resource(agent)),
        ANSWER,
        tilo_action_types::KindSet::UNDOABLE,
        tilo_action_policy::Answer::Allow,
    )];
    grant.extend(tilo_automation::grant::trigger_rules(triggers));
    grant
}

/// A change of `kind` that fires for the agent `who` (its id and its person), narrowed by
/// `narrowing`, and never by the agent's own change or a copy of one carried back from elsewhere.
fn watch(who: (&str, &str), kind: &str, field: &str, test: Test) -> TriggerSpec {
    watching(who, kind, Vec::new(), vec![(field, test)])
}

/// A change of `kind` that fires for the agent `who` on any change of it, and never by the
/// agent's own change or a copy of one carried back from elsewhere.
fn watch_all(who: (&str, &str), kind: &str) -> TriggerSpec {
    watching(who, kind, Vec::new(), Vec::new())
}

/// A change of `kind` made by one of the `actions` that fires for the agent `who`, and never by
/// the agent's own change or a copy of one carried back from elsewhere.
fn watch_actions(who: (&str, &str), kind: &str, actions: Vec<&str>) -> TriggerSpec {
    watching(
        who,
        kind,
        actions.into_iter().map(str::to_owned).collect(),
        Vec::new(),
    )
}

/// A change of `kind` that fires for the agent `who` (its id and its person), made by one of
/// `actions` where they are named, narrowed by `narrowing`, and never by the agent's own change
/// or a copy of one carried back from elsewhere.
fn watching(
    (agent, person): (&str, &str),
    kind: &str,
    actions: Vec<String>,
    narrowing: Vec<(&str, Test)>,
) -> TriggerSpec {
    let member =
        String::from_utf8_lossy(&tilo_member_types::MemberId::agent(agent, person).actor_bytes())
            .into_owned();
    TriggerSpec::ResourceChanged {
        kind: kind.to_owned(),
        actions,
        fields: Vec::new(),
        by: ActorFilter::Anyone,
        filter: ChangeFilter::of(
            [
                ("by", Test::IsNot(json!(member.clone()))),
                ("origin", Test::IsNot(json!(member))),
            ]
            .into_iter()
            .chain(narrowing),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_action_policy::Answer;
    use tilo_action_types::ActionKind;
    use tilo_automation::{StepKind, grant_answer, step_node};

    /// The shortcut an agent comes with may start that agent's answer, the one step it has, and
    /// nothing of another agent's: one that fires but whose step its grant leaves out starts
    /// no turn.
    #[test]
    fn an_agents_shortcut_may_start_its_answer_and_no_other_agents() {
        for shortcut in [
            triggers("scout", "person", "Scout"),
            moderates("scout", "person", "Scout"),
            mentions("scout", "person", "Scout"),
        ] {
            let [step] = shortcut.steps.as_slice() else {
                panic!("one step: {:?}", shortcut.steps);
            };
            let StepKind::Invoke { action, .. } = &step.kind else {
                panic!("the step invokes the answer: {:?}", step.kind);
            };
            let at = |agent: &str| {
                step_node(
                    Some("studio"),
                    &action.app,
                    &action.kind,
                    &answer_address(agent),
                )
            };
            assert_eq!(
                grant_answer(&shortcut.grant, &at("scout"), ActionKind::Undoable).answer,
                Answer::Allow,
                "{}: its own answer",
                shortcut.id
            );
            assert_eq!(
                grant_answer(&shortcut.grant, &at("other"), ActionKind::Undoable).answer,
                Answer::Deny,
                "{}: another agent's answer",
                shortcut.id
            );
            assert!(
                tilo_automation::grant::unused_rules(&shortcut).is_empty(),
                "{}: no rule its step and triggers do not use",
                shortcut.id
            );
        }
    }

    /// A message in the agent's direct conversation starts its turn: another member's, and one
    /// its person's host hands it — an event's instruction is written by the event's own run, not
    /// by the agent. The agent's own answer, and a copy of it carried back from elsewhere, do not.
    #[test]
    fn a_message_in_an_agents_direct_conversation_starts_its_turn_but_not_its_own_answer() {
        use tilo_automation::dispatch::DocumentEvent;

        let shortcut = triggers("scout", "person", "Scout");
        let TriggerSpec::ResourceChanged { filter, .. } = &shortcut.triggers[1] else {
            panic!(
                "the second trigger is a message in its direct conversation: {:?}",
                shortcut.triggers[1]
            );
        };
        let change = |actor: tilo_member_types::Acting, origin: Option<String>| DocumentEvent {
            workspace: "workspace".into(),
            record: "root/direct".into(),
            app: CHAT.into(),
            kind: MESSAGE.into(),
            change: "0".repeat(64),
            actor,
            did: tilo_actions::entry::Did::verb(ActionKey::new(CHAT, MESSAGE, "send"), []),
            invoked: None,
            arguments: serde_json::Map::new(),
            item: None,
            before: None,
            // A conversation's people as its set keeps them: each the actor's JSON text.
            after: Some(json!({"$in": {"people": [serde_json::to_string(
                &tilo_member_types::Actor::Member(tilo_member_types::MemberId::agent(
                    "scout", "person",
                )),
            )
            .unwrap_or_default()]}})),
            caused_by: None,
            origin,
            incoming_message: false,
            housekeeping: false,
            shortcut: None,
            invocation: None,
        };
        let fires = |event: &DocumentEvent| filter.holds(&ChangeFilter::subject(event));
        let host = tilo_member_types::Acting::automation("call-home");
        assert!(
            fires(&change(host, None)),
            "the run an event's instruction is written by starts its turn"
        );
        assert!(
            fires(&change(tilo_member_types::Acting::person("person"), None)),
            "a person writing to it starts its turn as it did"
        );
        assert!(
            !fires(&change(
                tilo_member_types::Acting::agent("scout", "person"),
                None
            )),
            "its own answer is no message to answer"
        );
        let carried_back = String::from_utf8_lossy(
            &tilo_member_types::MemberId::agent("scout", "person").actor_bytes(),
        )
        .into_owned();
        assert!(
            !fires(&change(
                tilo_member_types::Acting::person("person"),
                Some(carried_back)
            )),
            "a copy of its own change carried back from elsewhere starts nothing"
        );
    }
}
