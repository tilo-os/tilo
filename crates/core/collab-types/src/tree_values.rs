//! The values of a `files.tree` record: what a chunk of it holds at each key, and what a change
//! of one writes, so every device that takes a change reads it as the protocol meant it, and a
//! change that writes another kind of value, a list, a text or an address is refused alike on
//! every device.

use automerge::legacy::{Key, OpType};
use automerge::{Change as AmChange, ObjType, ScalarValue};

/// The kind of value one operation puts in a document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueKind {
    Bytes,
    Text,
    Int,
    Uint,
    Float,
    Counter,
    Timestamp,
    Bool,
    /// A value no reader here knows, or none at all.
    Other,
}

impl ValueKind {
    /// The kind `value` is.
    #[must_use]
    pub fn of(value: &ScalarValue) -> Self {
        match value {
            ScalarValue::Bytes(_) => Self::Bytes,
            ScalarValue::Str(_) => Self::Text,
            ScalarValue::Int(_) => Self::Int,
            ScalarValue::Uint(_) => Self::Uint,
            ScalarValue::F64(_) => Self::Float,
            ScalarValue::Counter(_) => Self::Counter,
            ScalarValue::Timestamp(_) => Self::Timestamp,
            ScalarValue::Boolean(_) => Self::Bool,
            ScalarValue::Unknown { .. } | ScalarValue::Null => Self::Other,
        }
    }
}

/// Whether a tree chunk holds `kind` of value at `key`: a node's name kept as bytes, its parent,
/// kind and hash as text, its size and its time as numbers. A key this table does not name is not
/// one the gate decides, so a newer device's field is not refused by an older device.
///
/// The keys are the tree protocol's, declared by `fs-protocol`, which this crate cannot depend
/// on: `fs-protocol`'s tests read them here.
#[must_use]
pub fn tree_holds(key: &str, kind: ValueKind) -> bool {
    use ValueKind::{Bytes, Text, Uint};
    match key {
        "name" | "placement_name" => kind == Bytes,
        "parent" | "prev_parent" | "kind" | "hash" | "deleted_hash" | "author" | "document_id"
        | "thumb" | "root_document_id" => kind == Text,
        "size" | "mtime" => kind == Uint,
        _ => true,
    }
}

/// Whether what a tree chunk's `change` writes is what the files protocol writes: a map keyed by
/// node id and, under it, the protocol's fields as the kinds it writes, each a scalar or a map.
/// A tree holds no list and no text, and no text names content: a file's bytes are named by its
/// hash, which is no address, so a chunk that names one writes a value the protocol never writes.
///
/// Read from the change alone, borrowing every key and value: judging a change costs its own
/// operations and no other reader of a change reads them.
///
/// # Errors
/// The key, the kind or the shape the change writes, in the words a holder logs it with.
pub fn tree_admits(change: &AmChange) -> Result<(), String> {
    tilo_actions::profiling::measure("store.tree_values", || admits(change))
}

fn admits(change: &AmChange) -> Result<(), String> {
    for op in change.decode().operations {
        let key = match &op.key {
            Key::Map(key) => key.as_str(),
            Key::Seq(_) => {
                return Err("writes into a list or a text, which a tree holds none of".to_owned());
            }
        };
        if names_content(key) {
            return Err(format!("names content as the key `{key}`"));
        }
        match &op.action {
            OpType::Put(value) => {
                if !tree_holds(key, ValueKind::of(value)) {
                    return Err(format!(
                        "writes `{key}` as a kind of value the files protocol never writes"
                    ));
                }
                if let Some(text) = value.as_str()
                    && names_content(text)
                {
                    return Err(format!("names content in `{key}`"));
                }
            }
            // A map is the one object a tree holds, and a delete or an increment takes nothing
            // it names away.
            OpType::Make(ObjType::Map) | OpType::Delete | OpType::Increment(_) => {}
            OpType::Make(_) => {
                return Err(format!("makes `{key}` an object that is no map"));
            }
            OpType::MarkBegin(_) | OpType::MarkEnd(_) => {
                return Err(format!("writes `{key}` as no value a tree chunk holds"));
            }
        }
    }
    Ok(())
}

/// Whether `text` names the content at an address.
fn names_content(text: &str) -> bool {
    tilo_actions::contents_named_in(text).next().is_some()
}
