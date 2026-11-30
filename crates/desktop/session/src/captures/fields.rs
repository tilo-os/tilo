//! The capture studio's reading as its package declares it: the fields a view
//! reads of it (`session.captures`), and the kinds of value they hold.
//!
//! The names are the studio's own (`CapturesWindow`, `CapturesKept`, …): the
//! session's package already declares a window, a place and a person, and a view
//! of the studio's window is not a desktop window.

use tilo_actions::field_type::{NamedType, TypeField};
use tilo_actions::surface::{FieldType, TypeSet};

/// The studio's fields as its reading declares them.
#[allow(
    clippy::too_many_lines,
    reason = "one table of fields, read as the table the reading is"
)]
pub(crate) fn fields(types: &mut TypeSet) -> Vec<TypeField> {
    let field = |name: &str, ty: FieldType| TypeField {
        name: name.to_owned(),
        ty,
        title: String::new(),
        merges: false,
    };
    let text = |name: &str| field(name, FieldType::Text);
    let int = |name: &str| field(name, FieldType::Int);
    let flag = |name: &str| field(name, FieldType::Bool);
    let declare = |types: &mut TypeSet, name: &str, doc: &str, fields: Vec<TypeField>| {
        types.named(&format!("so.tilo.session::{name}"), name, |_| NamedType {
            name: String::new(),
            doc: doc.to_owned(),
            fields,
            cases: Vec::new(),
            tag: None,
        });
        FieldType::Named(name.to_owned())
    };
    let window = declare(
        types,
        "CapturesWindow",
        "A window a capture may take.",
        vec![
            text("id"),
            text("title"),
            text("app"),
            field("rect", FieldType::List(Box::new(FieldType::Int))),
            flag("focused"),
        ],
    );
    let device = declare(
        types,
        "CapturesDevice",
        "A device a screenshot may be sent to.",
        vec![text("id"), text("label")],
    );
    let kept = declare(
        types,
        "CapturesKept",
        "The screenshot the studio kept.",
        vec![
            text("path"),
            int("width"),
            int("height"),
            flag("saved"),
            flag("copied"),
        ],
    );
    let sent = declare(
        types,
        "CapturesSent",
        "What became of sending the last screenshot.",
        vec![
            text("kind"),
            text("device"),
            text("name"),
            text("refusal"),
            text("path"),
            text("reason"),
            int("limit"),
            int("bytes"),
        ],
    );
    let failed = declare(
        types,
        "CapturesFailed",
        "Why a capture did not come out.",
        vec![
            text("kind"),
            text("why"),
            text("path"),
            text("error"),
            text("folder"),
            text("cause"),
            int("number"),
        ],
    );
    let recording = declare(
        types,
        "CapturesRecording",
        "The recording that runs.",
        vec![flag("paused"), int("skipped"), int("seconds")],
    );
    let markup = declare(
        types,
        "CapturesMarkup",
        "The picture the markup editor draws on.",
        vec![text("picture"), int("width"), int("height")],
    );
    let finished = declare(
        types,
        "CapturesFinished",
        "The recording that ended.",
        vec![text("path"), flag("whole"), int("skipped"), text("failure")],
    );
    vec![
        flag("open"),
        int("opening"),
        field("display", FieldType::List(Box::new(FieldType::Int))),
        int("foot"),
        text("asking"),
        text("opens_on"),
        field("windows", FieldType::List(Box::new(window))),
        field("scope", FieldType::List(Box::new(FieldType::Int))),
        field("selection", FieldType::List(Box::new(FieldType::Int))),
        flag("system_audio"),
        flag("microphone"),
        field("kept", FieldType::Option(Box::new(kept))),
        field("devices", FieldType::List(Box::new(device))),
        field("sent", FieldType::Option(Box::new(sent))),
        field("failed", FieldType::Option(Box::new(failed))),
        field("markup", FieldType::Option(Box::new(markup))),
        field("recording", FieldType::Option(Box::new(recording))),
        field("finished", FieldType::Option(Box::new(finished))),
        int("replay"),
        text("replay_audio"),
    ]
}
