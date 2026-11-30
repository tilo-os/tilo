//! Catalogue rows for `so.tilo.assistant / assistant.imessage`.

use tilo_actions::ActionKind::{Read, Undoable};
use tilo_actions::ParamType::Text;
use tilo_actions::remote::{CatalogueRow, person_imessage};
use tilo_workspace_service::workspaces::actions::Publisher;

use super::follows::{VerbSpec, opt, verb_rows};

pub(super) const IMESSAGE: Publisher = Publisher {
    provider: person_imessage::PROVIDER,
    kind: person_imessage::RESOURCE,
};

const READS: [VerbSpec; 1] = [(
    person_imessage::STATUS,
    "Read iMessage connection status, assistant number, and any active pairing code",
    Read,
    &[],
)];
const CHANGES: [VerbSpec; 2] = [
    (
        person_imessage::BEGIN_LINK,
        "Start connecting iMessage by minting a single-use pairing code and sms: link for the person to send from their phone",
        Undoable,
        &[opt(
            "workspace",
            Text,
            "Optional workspace id to bind; defaults to the person's personal workspace.",
        )],
    ),
    (
        person_imessage::CANCEL_LINK,
        "Cancel an active unfinished iMessage pairing code",
        Undoable,
        &[],
    ),
];

pub(crate) fn agent_rows(own: bool) -> Vec<CatalogueRow> {
    let mut rows = verb_rows(&READS, IMESSAGE, person_imessage::RESOURCE, "iMessage");
    if own {
        rows.extend(verb_rows(
            &CHANGES,
            IMESSAGE,
            person_imessage::RESOURCE,
            "iMessage",
        ));
    }
    rows
}
