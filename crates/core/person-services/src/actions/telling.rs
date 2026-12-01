//! What this host offers an agent of a person's on that person's log of
//! what they were told: the actions of `tilo.telling` it may call, as rows
//! of the catalogue it reads. A page asks the host directly and is offered
//! no row.
//!
//! The agent tells its person wherever it works for them, and says whether
//! what it told must not be missed. Reading what they were told, and
//! acknowledging it, is theirs alone, and no row.

use tilo_actions::ActionKind::{Outside, Read};
use tilo_actions::ActionParam;
use tilo_actions::ParamType::{Boolean, Object, Text};
use tilo_actions::remote::{CatalogueRow, person_telling as assistant_telling};
use tilo_resource::Effect as _;
use tilo_workspace_service::workspaces::actions::{DeclaredRow as _, Publisher};

use super::follows::{build_params, opt, req, verb};
use crate::person_telling::{self, ToldAction};

/// A person's log of what they were told, as their host publishes it.
pub(super) const TELLING: Publisher = Publisher {
    provider: person_telling::PROVIDER,
    kind: "tilo.telling",
};

/// A person's importance rules and tellings under `so.tilo.assistant`.
pub(super) const ASSISTANT_TELLING: Publisher = Publisher {
    provider: assistant_telling::PROVIDER,
    kind: assistant_telling::IMPORTANCE,
};

/// The rows an agent of a person's is offered: telling its person and
/// marking what it told as not to be missed.
pub(super) fn agent_rows() -> Vec<CatalogueRow> {
    ToldAction::declarations()
        .into_iter()
        .filter(|decl| person_telling::offered_to_agent(decl.id))
        .map(|decl| decl.row(TELLING, person_telling::TOLD, "Told"))
        .collect()
}

fn say_params() -> Vec<ActionParam> {
    build_params(&[
        req(
            "words",
            Text,
            "What is important, in the person's own words.",
        ),
        opt(
            "onlyWhile",
            Object,
            "Optional { fact, is } situation condition.",
        ),
    ])
}

fn unsay_params() -> Vec<ActionParam> {
    build_params(&[req("line", Text, "The line id to remove.")])
}

fn set_fact_params() -> Vec<ActionParam> {
    build_params(&[
        req("name", Text, "The situation name."),
        req("value", Text, "How the situation stands now."),
        opt("source", Text, "Optional provenance label."),
        opt(
            "expiresAtMs",
            tilo_actions::ParamType::Integer,
            "Optional expiry timestamp in unix ms.",
        ),
    ])
}

fn forget_fact_params() -> Vec<ActionParam> {
    build_params(&[req("name", Text, "The situation name to forget.")])
}

fn tell_params() -> Vec<ActionParam> {
    build_params(&[
        req("words", Text, "What to tell the person."),
        opt("title", Text, "Optional short heading."),
        opt("insists", Boolean, "Whether it must not be missed."),
    ])
}

fn insist_params() -> Vec<ActionParam> {
    build_params(&[
        req("told", Text, "The told item id."),
        req("insists", Boolean, "Whether it must insist."),
    ])
}

/// The `so.tilo.assistant` importance & told rows offered to an agent.
pub(crate) fn assistant_agent_rows(own: bool) -> Vec<CatalogueRow> {
    let mut rows = vec![
        verb(
            assistant_telling::READ,
            "Read importance rule",
            Read,
            Vec::new,
        )
        .row(
            ASSISTANT_TELLING,
            assistant_telling::IMPORTANCE,
            "Importance",
        ),
    ];
    if own {
        for spec in [
            verb(
                assistant_telling::SAY,
                "Add an importance line",
                Outside,
                say_params,
            ),
            verb(
                assistant_telling::UNSAY,
                "Remove an importance line",
                Outside,
                unsay_params,
            ),
            verb(
                assistant_telling::SET_FACT,
                "Set a situation",
                Outside,
                set_fact_params,
            ),
            verb(
                assistant_telling::FORGET_FACT,
                "Forget a situation",
                Outside,
                forget_fact_params,
            ),
        ] {
            rows.push(spec.row(
                ASSISTANT_TELLING,
                assistant_telling::IMPORTANCE,
                "Importance",
            ));
        }
    }
    let told_pub = Publisher {
        provider: assistant_telling::PROVIDER,
        kind: assistant_telling::TOLD,
    };
    for spec in [
        verb(
            assistant_telling::TELL,
            "Tell the person",
            Outside,
            tell_params,
        ),
        verb(
            assistant_telling::INSIST,
            "Toggle insistence",
            Outside,
            insist_params,
        ),
    ] {
        rows.push(spec.row(told_pub, assistant_telling::TOLD, "Told"));
    }
    rows
}
