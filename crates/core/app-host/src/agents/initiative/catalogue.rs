//! Catalogue rows for look-round and proposal actions.

use serde_json::json;
use tilo_actions::api::{ActionAddress, ActionDescriptor, InputSpec};
use tilo_actions::contract::{
    ActionContract, ActionKind, ConfirmationPolicy, ExecutionMode, ResultSpec, RetryPolicy,
    RiskLevel,
};
use tilo_actions::params::{ActionParam, ParamType};
use tilo_actions::remote::CatalogueRow;
use tilo_actions::remote::person_initiative::{self as pi};
use tilo_actions::{ExecutionLocus, OperationKind};

use super::{Asker, Initiative, NAME};

#[derive(Clone, Copy)]
enum On {
    LookRound,
    Proposals,
}

impl On {
    const fn meta(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::LookRound => (pi::LOOK_ROUND, pi::LOOK_ROUND_KIND, NAME),
            Self::Proposals => (pi::PROPOSALS, pi::PROPOSALS_KIND, "Proposals"),
        }
    }
}

fn settings() -> Vec<ActionParam> {
    vec![
        ActionParam::optional(
            "when",
            ParamType::Text,
            "Its rhythm: `every 1800 seconds` (>=300), `every day at 09:00`, `every Monday, Thursday at 17:30`.",
        ),
        ActionParam::optional(
            "dayLimitMicros",
            ParamType::Integer,
            "Daily spend cap in millionths of the currency; only the person may raise it.",
        ),
    ]
}

fn proposal_param() -> ActionParam {
    ActionParam::required(
        "proposal",
        ParamType::Text,
        "The proposal's id, as `list` answers it.",
    )
}

fn kind_param() -> ActionParam {
    ActionParam::required(
        "kind",
        ParamType::Text,
        "The kind's word, as `list` answers it.",
    )
}

fn row(
    on: On,
    action: &str,
    label: &str,
    description: &str,
    params: Vec<ActionParam>,
    kind: ActionKind,
) -> CatalogueRow {
    let (res_id, res_kind, res_label) = on.meta();
    let desc = ActionDescriptor {
        did: None,
        state: tilo_actions::ActionState::default(),
        semantic_identity: None,
        address: ActionAddress::new(res_id, action),
        resource_kind: res_kind.to_owned(),
        resource_label: res_label.to_owned(),
        action_label: label.to_owned(),
        keywords: Vec::new(),
        icon: None,
        description: Some(description.to_owned()),
        locus: ExecutionLocus::ServerPreferred,
        kind: OperationKind::Effect,
        contract: ActionContract {
            kind,
            risk: RiskLevel::Low,
            confirmation: ConfirmationPolicy::None,
            retry: RetryPolicy::Idempotent,
            execution: ExecutionMode::Immediate,
            result: ResultSpec::Json {
                schema: json!({"type": "object"}),
            },
            ..ActionContract::default()
        },
        input: InputSpec::None,
        params,
        view: None,
    };
    CatalogueRow::for_action(pi::PROVIDER, pi::PROVIDER, desc)
}

impl Initiative {
    /// Only advertise operations this host can finish. In particular the
    /// manual provider neither creates events nor runs a look-round.
    pub(super) fn rows_for(&self, asker: Asker) -> Vec<CatalogueRow> {
        let events = self.inner.events.get().is_some();
        let mut offered = rows(asker, events);
        if !events || self.inner.steps.is_none() || asker != Asker::Person {
            offered.retain(|row| row.resource.id != pi::LOOK_ROUND);
        }
        offered
    }
}

/// Only the provider on the person's certified device offers these. They
/// never appear as tools in a turn, even in the person's private chat.
pub(super) fn snapshot_rows() -> impl Iterator<Item = CatalogueRow> {
    [
        (
            pi::SNAPSHOT_OPTIONS,
            "Review the model",
            "Show where the assessment would run and whether it can read an image.",
            Vec::new(),
            ActionKind::Read,
        ),
        (
            pi::SNAPSHOT_CONTEXT,
            "Find related evidence",
            "Find a few relevant observations to review before asking the model.",
            vec![ActionParam::required(
                "lookup",
                ParamType::Secret,
                "The reviewed route, search words and result limit as JSON.",
            )],
            ActionKind::Read,
        ),
        (
            pi::ASSESS,
            "Assess my work",
            "Ask the reviewed model what the evidence supports and what would help next.",
            vec![ActionParam::required(
                "snapshot",
                ParamType::Secret,
                "The reviewed route, request and selected evidence as JSON.",
            )],
            ActionKind::Outside,
        ),
    ]
    .into_iter()
    .map(|(action, label, description, params, kind)| {
        let mut offered = row(On::Proposals, action, label, description, params, kind);
        if let Some(desc) = &mut offered.action {
            desc.contract.tags.extend([
                tilo_actions::SECRET_ANSWER_TAG.into(),
                tilo_actions::PERSON_ANSWERS_TAG.into(),
                tilo_actions::PEOPLE_AUDIENCE_TAG.into(),
            ]);
            desc.contract.retry = RetryPolicy::AtMostOnce;
            desc.contract.execution = ExecutionMode::Background { cancellable: true };
            if action == pi::SNAPSHOT_OPTIONS {
                desc.contract.risk = RiskLevel::None;
            } else {
                desc.contract.risk = RiskLevel::Sensitive;
                desc.contract.confirmation = ConfirmationPolicy::Confirm;
                desc.contract
                    .tags
                    .push(tilo_actions::UNTRUSTED_CONTENT_TAG.into());
            }
        }
        offered
    })
}

#[allow(
    clippy::too_many_lines,
    reason = "declarative initiative action catalogue table"
)]
fn rows(asker: Asker, events: bool) -> Vec<CatalogueRow> {
    let mut out = vec![
        row(
            On::LookRound,
            pi::READ,
            "Read the look-round",
            "Status, rhythm, daily spend and limit, and recent looks.",
            Vec::new(),
            ActionKind::Read,
        ),
        row(
            On::LookRound,
            pi::TURN_ON,
            "Look round on your own",
            "Wake on a rhythm to look for new work; quiet looks cost nothing.",
            settings(),
            ActionKind::Undoable,
        ),
        row(
            On::LookRound,
            pi::TURN_OFF,
            "Stop looking round",
            "Pause looking round until turned on again.",
            Vec::new(),
            ActionKind::Undoable,
        ),
        row(
            On::LookRound,
            pi::CHANGE,
            "Change the look-round",
            "Change rhythm or lower daily spend limit; omitted fields stay.",
            settings(),
            ActionKind::Undoable,
        ),
        row(
            On::Proposals,
            pi::LIST,
            "List proposals",
            "Proposed work, current state, and per-kind decisions.",
            Vec::new(),
            ActionKind::Read,
        ),
    ];
    match asker {
        Asker::Assistant => {
            let mut params = vec![
                ActionParam::required(
                    "kind",
                    ParamType::Text,
                    "Short consistent word for this kind of work.",
                ),
                ActionParam::required("title", ParamType::Text, "Task title."),
                ActionParam::required("why", ParamType::Text, "One line of why."),
            ];
            if events {
                params.push(ActionParam::optional(
                    "event",
                    ParamType::Object,
                    "Event to set up (name, when, instruction, optional onlyIf/every/toldAs/purpose/style/guidance).",
                ));
            }
            out.push(row(
                On::Proposals,
                pi::PROPOSE,
                "Propose work",
                "File a task in the workspace for review. It starts only with the person's prior approval for this kind of work.",
                params,
                ActionKind::Undoable,
            ));
        }
        Asker::Person => out.extend([
            row(
                On::Proposals,
                pi::SET_CONTEXT_SUGGESTIONS,
                "Suggest tasks from device context",
                "Let the assistant suggest work from connected sources and optionally prepare one private draft per check. Nothing is sent.",
                vec![
                    ActionParam::required("enabled", ParamType::Boolean, "Allow new suggestions here."),
                    ActionParam::optional("draftSeconds", ParamType::Integer, "Time for a first draft, up to 600 seconds. Omit or use zero to suggest only."),
                ],
                ActionKind::Undoable,
            ),
            row(
                On::Proposals,
                pi::DECLINE,
                "Turn a proposal down",
                "Decline a proposal and cancel its task; two declines silence the kind.",
                vec![
                    proposal_param(),
                    ActionParam::optional("why", ParamType::Text, "Why, in your person's words."),
                ],
                ActionKind::Undoable,
            ),
            row(
                On::LookRound,
                pi::LOOK_NOW,
                "Propose tasks for today",
                "Ask the assistant to look round right now and propose tasks for today.",
                Vec::new(),
                ActionKind::Undoable,
            ),
            row(
                On::Proposals,
                pi::ACCEPT,
                "Accept a proposal",
                "Approve the exact work proposed by your assistant.",
                vec![
                    proposal_param(),
                    ActionParam::optional(
                        "always",
                        ParamType::Boolean,
                        "Let this kind start without asking from now on.",
                    ),
                ],
                ActionKind::Undoable,
            ),
            row(
                On::Proposals,
                pi::ASK_FIRST,
                "Have a kind of work ask first",
                "Require approval again for a kind of work.",
                vec![kind_param()],
                ActionKind::Undoable,
            ),
            row(
                On::Proposals,
                pi::PROPOSE_AGAIN,
                "Let a kind of work be proposed again",
                "Clear declines for a kind of work.",
                vec![kind_param()],
                ActionKind::Undoable,
            ),
        ]),
    }
    out
}
