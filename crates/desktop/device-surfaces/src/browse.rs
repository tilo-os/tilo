//! A file question's folder as its card reads it (`device.browse`): the folder the question
//! opened in, the entries it holds, and the places a person may reach from it, navigable by the
//! question's own verbs. The session fills it from the question it is asked and for as long as
//! that question waits; declaring it here lets the shell's card draw the entries without reaching
//! the disk through its own connection.

use serde::{Deserialize, Serialize};
use tilo_resource::{Effect, FieldType, JsonSchema, TypeSet};

/// One entry of a folder a file question shows: its name, the path that reaches it, and what its
/// folder says of it. The host's own `FileEntry` value, which a view reads and the system's file
/// picker lists: the surface names the type, it does not declare it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    /// What it is called, as its folder shows it.
    pub name: String,
    /// The path that reaches it.
    pub path: String,
    /// Whether it is a folder.
    pub folder: bool,
    /// Its size in bytes; 0 for a folder.
    pub size: i64,
    /// When its content last changed, as its ISO-8601 text.
    pub modified: Instant,
    /// Whether its name starts with a dot.
    pub hidden: bool,
}

/// An instant, held as its ISO-8601 text: what `host.FileEntry` holds a time as.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Instant(pub String);

impl JsonSchema for FileEntry {
    fn json_schema() -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "name": {"type": "string"},
                "path": {"type": "string"},
                "folder": {"type": "boolean"},
                "size": {"type": "integer"},
                "modified": {"type": "string", "format": "date-time"},
                "hidden": {"type": "boolean"},
            },
            "required": ["name", "path", "folder", "size", "modified", "hidden"],
            "additionalProperties": false,
        })
    }

    /// The host's own `FileEntry`, which the language declares: a surface that shows one names
    /// it, and declares nothing of its own.
    fn field_type(_: &mut TypeSet) -> FieldType {
        FieldType::Named("FileEntry".to_owned())
    }
}

/// The folder a file question shows, as the session reads it for the question's card: what is
/// asked (`question`: the asked record's address, `<workspace>/<record>`), the folder shown and
/// the folder the question opened in (which bounds how far the person may go), the entries, the
/// places offered beside the list, and what went wrong at the last step.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct Browse {
    /// The open question this reading is of, as the asked record's address; empty when no
    /// question asks for files.
    pub question: String,
    /// The folder shown, by its path; empty while no question asks for files.
    pub folder: String,
    /// The folder the question opened in: the deepest a person may go up to.
    pub root: String,
    /// The person's home folder, which the picker names Home.
    pub home: String,
    /// What the folder holds, as it was read.
    pub entries: Vec<FileEntry>,
    /// The places offered beside the list: removable media, where a drive plugged in now is
    /// mounted.
    pub places: Vec<FileEntry>,
    /// Why the folder shown could not be opened, in the person's words; empty when nothing went
    /// wrong.
    pub notice: String,
}

/// What a person does in a file question's folder.
#[derive(Clone, Debug, PartialEq, Effect)]
#[effect(operation = "so.tilo.session.browse")]
pub enum BrowseEffect {
    /// Show the folder `folder` in the file question that asks for files.
    #[effect(kind = "outside")]
    #[effect(label = "session-browse-to")]
    BrowseTo {
        /// The folder to show
        #[param("The folder to show")]
        folder: String,
    },
}

/// The file question's folder as a view of another language reads it (`device.browse`).
#[must_use]
pub(crate) fn surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::reading_surface::<Browse, BrowseEffect>("browse", "Browse")
}
