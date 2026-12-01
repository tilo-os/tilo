//! Catalogue rows for `so.tilo.assistant / assistant.day`.

use tilo_actions::remote::{CatalogueRow, person_day};
use tilo_actions::{
    ActionKind::{Read, Undoable},
    ParamType::{Boolean, Integer, Text},
};
use tilo_workspace_service::workspaces::actions::Publisher;

use super::follows::{Param, VerbSpec, opt, req, req_choices, verb_rows};

pub(super) const DAY: Publisher = Publisher {
    provider: person_day::PROVIDER,
    kind: person_day::RESOURCE,
};

const WINDOW_KIND: Param = req_choices(
    "kind",
    Text,
    "Window kind: quiet or focus.",
    &["quiet", "focus"],
);
const WINDOW_ID: Param = req("id", Text, "Window id.");

const READS: [VerbSpec; 2] = [
    (person_day::READ, "Read the person's day", Read, &[]),
    (person_day::WATCH, "Watch the person's day", Read, &[]),
];

const CHANGES: [VerbSpec; 8] = [
    (
        person_day::SET_ZONE,
        "Set the person's time zone",
        Undoable,
        &[req(
            "zone",
            Text,
            "IANA time zone name, such as Europe/Berlin.",
        )],
    ),
    (
        person_day::SET_HOURS,
        "Set the person's work hours",
        Undoable,
        &[
            req(
                "workdays",
                Integer,
                "Workday bitmask (Monday = bit 0 through Sunday = bit 6).",
            ),
            opt(
                "starts",
                Integer,
                "Workday start in minutes after local midnight (0..1439).",
            ),
            opt(
                "ends",
                Integer,
                "Workday end in minutes after local midnight (0..1439).",
            ),
        ],
    ),
    (
        person_day::ADD_WINDOW,
        "Add a quiet or focus window",
        Undoable,
        &[
            WINDOW_KIND,
            req("label", Text, "Short label for the window."),
            req(
                "startMinute",
                Integer,
                "Start minute after local midnight (0..1439).",
            ),
            req(
                "endMinute",
                Integer,
                "End minute after local midnight (0..1439).",
            ),
            opt(
                "weekdays",
                Integer,
                "Weekday bitmask (Monday = bit 0 through Sunday = bit 6; 0 means every day).",
            ),
        ],
    ),
    (
        person_day::CHANGE_WINDOW,
        "Change a quiet or focus window",
        Undoable,
        &[
            WINDOW_KIND,
            WINDOW_ID,
            opt("label", Text, "Updated short label."),
            opt(
                "startMinute",
                Integer,
                "Updated start minute after local midnight (0..1439).",
            ),
            opt(
                "endMinute",
                Integer,
                "Updated end minute after local midnight (0..1439).",
            ),
            opt(
                "weekdays",
                Integer,
                "Updated weekday bitmask (Monday = bit 0 through Sunday = bit 6; 0 means every day).",
            ),
        ],
    ),
    (
        person_day::REMOVE_WINDOW,
        "Remove a quiet or focus window",
        Undoable,
        &[WINDOW_KIND, WINDOW_ID],
    ),
    (
        person_day::START_INTRO,
        "Start the conversational intro",
        Undoable,
        &[],
    ),
    (
        person_day::PAUSE_INTRO,
        "Pause the conversational intro",
        Undoable,
        &[opt(
            "reoffered",
            Boolean,
            "Whether resuming has already been offered once.",
        )],
    ),
    (
        person_day::FINISH_INTRO,
        "Finish the conversational intro",
        Undoable,
        &[],
    ),
];

pub(crate) fn agent_rows(own: bool) -> Vec<CatalogueRow> {
    let mut rows = verb_rows(&READS, DAY, person_day::RESOURCE, "Day");
    if own {
        rows.extend(verb_rows(&CHANGES, DAY, person_day::RESOURCE, "Day"));
    }
    rows
}
