//! Security boundary for person-authority allowlisted action approvals.
//!
//! Certain sensitive workspace/assistant mutations (changing the assistant's own instructions,
//! quiet-hours exceptions, iMessage disconnect, event permits, initiative proposals/limits)
//! must only run under the person's explicit approval in their own main direct thread and
//! never silently gain lasting "Always" grants.

use serde_json::Value;
use tilo_actions::remote::asking::Words;
use tilo_actions::remote::{
    InvokeArgument, InvokeRequest, person_events, person_imessage, person_initiative,
    person_telling,
};
use tilo_actions::{ActionKind, ActionParam, Draft, ParamType};
use tilo_person_services::person_learned::published;

use super::super::{CHAT, resource_parts};

pub const CHAT_AGENT_RESOURCE: &str = tilo_workspace_agent::KIND;
pub const CHAT_AGENT_ITEM_PREFIX: &str = "chat.agent/agents/";
pub const SET_AGENT_INSTRUCTION: &str = "set-agent-instruction";
pub const PERSON_AUTHORITY_REFUSED: &str =
    "That action is not allowed under your authority from this question.";

const LOOK_ROUND_PARAMS: &[(&str, ParamType)] = &[
    ("when", ParamType::Text),
    ("dayLimitMicros", ParamType::Integer),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExtraCheck {
    None,
    AskingAgentOnly,
    RequiresDayLimitMicros,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DispatchTarget {
    Chat,
    TellingStore,
    PersonIMessage,
    PersonEvents,
    PersonInitiative,
}

impl DispatchTarget {
    #[must_use]
    pub const fn app(self) -> &'static str {
        match self {
            Self::Chat => CHAT,
            Self::TellingStore => person_telling::PROVIDER,
            Self::PersonIMessage => person_imessage::PROVIDER,
            Self::PersonEvents => person_events::PROVIDER,
            Self::PersonInitiative => person_initiative::PROVIDER,
        }
    }

    #[must_use]
    pub const fn resource_label(self) -> &'static str {
        match self {
            Self::Chat => "Assistant",
            Self::TellingStore => "Notifications",
            Self::PersonIMessage => "iMessage",
            Self::PersonEvents => "Routines",
            Self::PersonInitiative => "Proactive work",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PersonAuthorityRule {
    pub dispatch: DispatchTarget,
    pub resource: &'static str,
    pub action: &'static str,
    extra: ExtraCheck,
    pub action_label: &'static str,
    pub description: &'static str,
    pub on: &'static str,
    params: &'static [(&'static str, ParamType)],
}

impl PersonAuthorityRule {
    #[must_use]
    pub fn matches_resource(&self, resource: &str) -> bool {
        resource == self.resource
            || (self.extra == ExtraCheck::AskingAgentOnly
                && resource.starts_with(CHAT_AGENT_ITEM_PREFIX))
    }

    #[must_use]
    pub fn requires_day_limit_check(&self) -> bool {
        self.extra == ExtraCheck::RequiresDayLimitMicros
    }

    #[must_use]
    pub fn draft_and_words(&self, request: &InvokeRequest) -> (Draft, Words) {
        let descriptor = published(
            request.target.address.clone(),
            (self.resource, self.dispatch.resource_label()),
            self.action_label,
            self.description,
            ActionKind::Undoable,
            self.params
                .iter()
                .map(|&(name, ty)| ActionParam::optional(name, ty, ""))
                .collect(),
        );
        let draft = Draft::render(&descriptor, request.argument.object_or_empty());
        let words = Words {
            action: descriptor.action_label,
            on: self.on.to_owned(),
            place: String::new(),
        };
        (draft, words)
    }
}

pub const RULES: &[PersonAuthorityRule] = &[
    PersonAuthorityRule {
        dispatch: DispatchTarget::Chat,
        resource: CHAT_AGENT_RESOURCE,
        action: SET_AGENT_INSTRUCTION,
        extra: ExtraCheck::AskingAgentOnly,
        action_label: "Update assistant instructions",
        description: "Change the working instruction your assistant follows.",
        on: "how your assistant works",
        params: &[("agent", ParamType::Text), ("instruction", ParamType::Text)],
    },
    PersonAuthorityRule {
        dispatch: DispatchTarget::TellingStore,
        resource: person_telling::IMPORTANCE,
        action: person_telling::LET_THROUGH,
        extra: ExtraCheck::None,
        action_label: "Allow through quiet hours",
        description: "Choose whether this notification kind may interrupt quiet hours.",
        on: "quiet hours exceptions",
        params: &[("kind", ParamType::Text), ("may", ParamType::Boolean)],
    },
    PersonAuthorityRule {
        dispatch: DispatchTarget::PersonIMessage,
        resource: person_imessage::RESOURCE,
        action: person_imessage::DISCONNECT,
        extra: ExtraCheck::None,
        action_label: "Disconnect iMessage",
        description: "Stop sending and receiving Personal Assistant messages over iMessage.",
        on: "iMessage connection",
        params: &[],
    },
    PersonAuthorityRule {
        dispatch: DispatchTarget::PersonEvents,
        resource: person_events::RESOURCE,
        action: person_events::PERMIT,
        extra: ExtraCheck::None,
        action_label: "Permit routine action",
        description: "Let a scheduled routine take one action without asking first.",
        on: "act without asking",
        params: &[("event", ParamType::Text), ("rule", ParamType::Object)],
    },
    PersonAuthorityRule {
        dispatch: DispatchTarget::PersonInitiative,
        resource: person_initiative::PROPOSALS,
        action: person_initiative::ACCEPT,
        extra: ExtraCheck::None,
        action_label: "Accept proposal",
        description: "Accept a proposed piece of work.",
        on: "proposed work",
        params: &[
            ("proposal", ParamType::Text),
            ("always", ParamType::Boolean),
        ],
    },
    PersonAuthorityRule {
        dispatch: DispatchTarget::PersonInitiative,
        resource: person_initiative::PROPOSALS,
        action: person_initiative::ASK_FIRST,
        extra: ExtraCheck::None,
        action_label: "Require asking first",
        description: "Require approval again for this kind of work.",
        on: "approval rule",
        params: &[("kind", ParamType::Text)],
    },
    PersonAuthorityRule {
        dispatch: DispatchTarget::PersonInitiative,
        resource: person_initiative::LOOK_ROUND,
        action: person_initiative::CHANGE,
        extra: ExtraCheck::RequiresDayLimitMicros,
        action_label: "Change look-round",
        description: "Update background check-in rhythm or daily spend limit.",
        on: "daily spend limit",
        params: LOOK_ROUND_PARAMS,
    },
    PersonAuthorityRule {
        dispatch: DispatchTarget::PersonInitiative,
        resource: person_initiative::LOOK_ROUND,
        action: person_initiative::TURN_ON,
        extra: ExtraCheck::RequiresDayLimitMicros,
        action_label: "Look round on your own",
        description: "Turn on background check-ins with the requested rhythm and daily spend limit.",
        on: "background check-ins",
        params: LOOK_ROUND_PARAMS,
    },
];

fn path_item<'a>(resource: &'a str, prefix: &str) -> Option<&'a str> {
    resource
        .strip_prefix(prefix)
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains('/'))
}

fn instruction_target_agent<'a>(
    resource: &'a str,
    argument: &'a InvokeArgument,
) -> Result<&'a str, &'static str> {
    let from_arg = argument
        .object_or_empty()
        .get("agent")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match (path_item(resource, CHAT_AGENT_ITEM_PREFIX), from_arg) {
        (Some(p), Some(a)) if p == a => Ok(p),
        (Some(_), Some(_)) => Err("mismatched agent id"),
        (Some(id), None) | (None, Some(id)) => Ok(id),
        (None, None) => Err("missing target agent id"),
    }
}

#[must_use]
pub fn day_limit_micros_of(argument: &InvokeArgument) -> Option<u64> {
    argument
        .object_or_empty()
        .get("dayLimitMicros")
        .and_then(Value::as_u64)
}

#[must_use]
pub fn find_rule(request: &InvokeRequest) -> Option<&'static PersonAuthorityRule> {
    let app = resource_parts(&request.target.provider)
        .map_or(request.target.provider.as_str(), |(a, _)| a);
    let (resource, action) = (
        request.target.address.resource.as_str(),
        request.target.address.action.as_str(),
    );
    RULES
        .iter()
        .find(|r| r.dispatch.app() == app && r.action == action && r.matches_resource(resource))
}

#[must_use]
pub fn intercepted_rule(request: &InvokeRequest) -> Option<&'static PersonAuthorityRule> {
    let rule = find_rule(request)?;
    match rule.extra {
        ExtraCheck::None | ExtraCheck::AskingAgentOnly => Some(rule),
        ExtraCheck::RequiresDayLimitMicros => day_limit_micros_of(&request.argument)
            .is_some()
            .then_some(rule),
    }
}

#[allow(
    clippy::struct_excessive_bools,
    reason = "explicit authorization precondition flags"
)]
#[derive(Clone, Copy, Debug)]
pub struct PersonAuthorityContext<'a> {
    pub own_workspace: bool,
    pub own_main_thread: bool,
    pub is_sub_agent: bool,
    pub active: bool,
    pub owner_matches: bool,
    pub asking_agent_id: &'a str,
}

pub fn validate_person_authority(
    ctx: &PersonAuthorityContext<'_>,
    request: &InvokeRequest,
) -> Result<&'static PersonAuthorityRule, &'static str> {
    if !ctx.own_workspace
        || !ctx.own_main_thread
        || ctx.is_sub_agent
        || !ctx.active
        || !ctx.owner_matches
    {
        return Err(PERSON_AUTHORITY_REFUSED);
    }
    let rule = find_rule(request).ok_or(PERSON_AUTHORITY_REFUSED)?;
    match rule.extra {
        ExtraCheck::None => {}
        ExtraCheck::AskingAgentOnly => {
            let target =
                instruction_target_agent(&request.target.address.resource, &request.argument)
                    .map_err(|_| PERSON_AUTHORITY_REFUSED)?;
            if target != ctx.asking_agent_id {
                return Err(PERSON_AUTHORITY_REFUSED);
            }
        }
        ExtraCheck::RequiresDayLimitMicros => {
            if day_limit_micros_of(&request.argument).is_none() {
                return Err(PERSON_AUTHORITY_REFUSED);
            }
        }
    }
    Ok(rule)
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "test assertions"
    )]

    use serde_json::json;
    use tilo_actions::DraftValue;
    use tilo_actions::api::ActionAddress;
    use tilo_actions::draft::MAX_FIELD_CHARS;
    use tilo_actions::remote::{RemoteActionTarget, person_day};

    use super::*;
    use crate::agents::{RESOURCE_PROVIDER, invocation_of};

    fn req(provider: &str, resource: &str, action: &str, args: Value) -> InvokeRequest {
        invocation_of(
            RemoteActionTarget {
                provider: provider.into(),
                address: ActionAddress::new(resource, action),
            },
            InvokeArgument::json(args),
        )
    }

    #[allow(
        clippy::fn_params_excessive_bools,
        reason = "concise test fixture helper for PersonAuthorityContext"
    )]
    fn ctx(
        own_workspace: bool,
        own_main_thread: bool,
        is_sub_agent: bool,
        active: bool,
        owner_matches: bool,
    ) -> PersonAuthorityContext<'static> {
        PersonAuthorityContext {
            own_workspace,
            own_main_thread,
            is_sub_agent,
            active,
            owner_matches,
            asking_agent_id: "assistant-1",
        }
    }

    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "consolidated authority allowlist and draft rendering test"
    )]
    fn allowlist_enforces_rules_contexts_offlist_and_draft_rendering() {
        let own = ctx(true, true, false, true, true);
        for bad in vec![
            req(
                CHAT,
                CHAT_AGENT_RESOURCE,
                SET_AGENT_INSTRUCTION,
                json!({"agent": "a2", "instruction": "x"}),
            ),
            req(
                CHAT,
                "chat.agent/agents/assistant-1",
                SET_AGENT_INSTRUCTION,
                json!({"agent": "a2"}),
            ),
            req(
                CHAT,
                CHAT_AGENT_RESOURCE,
                SET_AGENT_INSTRUCTION,
                json!({"instruction": "x"}),
            ),
            req(
                person_day::PROVIDER,
                person_day::RESOURCE,
                person_day::RESET_INTRO,
                json!({}),
            ),
            req(CHAT, CHAT_AGENT_RESOURCE, "set-agent-bound", json!({})),
            req(
                person_telling::PROVIDER,
                person_telling::IMPORTANCE,
                person_telling::SET_INSISTING,
                json!({}),
            ),
            req(
                person_events::PROVIDER,
                person_events::RESOURCE,
                person_events::WITHDRAW,
                json!({}),
            ),
            req(
                person_initiative::PROVIDER,
                person_initiative::PROPOSALS,
                person_initiative::PROPOSE_AGAIN,
                json!({}),
            ),
            req(
                person_initiative::PROVIDER,
                person_initiative::LOOK_ROUND,
                person_initiative::TURN_ON,
                json!({"when": "every 1800 seconds"}),
            ),
        ] {
            assert!(validate_person_authority(&own, &bad).is_err());
        }

        let valid_inst = req(
            CHAT,
            "chat.agent/agents/assistant-1",
            SET_AGENT_INSTRUCTION,
            json!({"instruction": "Brief"}),
        );
        for bad_ctx in [
            ctx(false, true, false, true, true),
            ctx(true, false, false, true, true),
            ctx(true, true, true, true, true),
            ctx(true, true, false, false, true),
            ctx(true, true, false, true, false),
        ] {
            assert!(validate_person_authority(&bad_ctx, &valid_inst).is_err());
        }

        for rule in RULES {
            let args = match rule.extra {
                ExtraCheck::None => json!({}),
                ExtraCheck::AskingAgentOnly => {
                    json!({"agent": "assistant-1", "instruction": "Brief"})
                }
                ExtraCheck::RequiresDayLimitMicros => json!({"dayLimitMicros": 5_000_000_u64}),
            };
            let ok = req(
                rule.dispatch.app(),
                rule.resource,
                rule.action,
                args.clone(),
            );
            assert_eq!(intercepted_rule(&ok), Some(rule));
            assert_eq!(validate_person_authority(&own, &ok), Ok(rule));
            let (draft, words) = rule.draft_and_words(&ok);
            assert_eq!(
                (draft.action_label.as_str(), words.action.as_str()),
                (rule.action_label, rule.action_label)
            );
            assert!(
                validate_person_authority(
                    &own,
                    &req(rule.dispatch.app(), "bad", rule.action, args)
                )
                .is_err()
            );
        }

        let prefixed = req(
            &format!("{RESOURCE_PROVIDER}:{CHAT}:workspace:chat.agent"),
            CHAT_AGENT_RESOURCE,
            SET_AGENT_INSTRUCTION,
            json!({
                "agent": "assistant-1",
                "instruction": format!("Line 1\n{}", "a".repeat(MAX_FIELD_CHARS + 10))
            }),
        );
        let (draft, _) = find_rule(&prefixed).unwrap().draft_and_words(&prefixed);
        let field = draft
            .fields
            .iter()
            .find(|f| f.path == ["instruction"])
            .unwrap();
        let DraftValue::Text { text } = &field.value else {
            panic!("expected text");
        };
        assert!(field.multiline && text.chars().count() == MAX_FIELD_CHARS);

        let lt = req(
            person_telling::PROVIDER,
            person_telling::IMPORTANCE,
            person_telling::LET_THROUGH,
            json!({"kind": "r", "may": true}),
        );
        let (lt_draft, _) = find_rule(&lt).unwrap().draft_and_words(&lt);
        assert!(
            lt_draft
                .fields
                .iter()
                .any(|f| f.path == ["may"] && matches!(f.value, DraftValue::Flag { on: true }))
        );
    }
}
