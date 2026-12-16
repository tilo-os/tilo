//! The values a `files.tree` chunk holds, by the key it holds them at: what every device that
//! takes a change of a chunk reads a node's field as, so admission refuses a change that puts
//! another kind of value there, alike on every device.

use automerge::ObjType;

use crate::touch::{ContentWhat, ContentWrite, ValueKind};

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

/// Whether what a content change writes is what a `files.tree` chunk holds: a map keyed by node
/// id and, under it, the protocol's fields as the kinds it writes, each a scalar or a map. A
/// tree holds no list and no text, and no text names content: a file's bytes are named by its
/// hash, which is no address, so a chunk that names one is a value the protocol never writes.
///
/// # Errors
/// The key, the kind or the shape the change writes, in the words a holder logs it with.
pub fn tree_admits(writes: &[ContentWrite]) -> Result<(), String> {
    for write in writes {
        let Some(key) = &write.key else {
            return Err("writes into a list or a text, which a tree holds none of".to_owned());
        };
        if names_content(key) {
            return Err(format!("names content as the key `{key}`"));
        }
        match &write.what {
            ContentWhat::Value(kind, text) => {
                if !tree_holds(key, *kind) {
                    return Err(format!(
                        "writes `{key}` as a kind of value the files protocol never writes"
                    ));
                }
                if let Some(text) = text
                    && names_content(text)
                {
                    return Err(format!("names content in `{key}`"));
                }
            }
            ContentWhat::Object(ObjType::Map) => {}
            ContentWhat::Object(_) => {
                return Err(format!("makes `{key}` an object that is no map"));
            }
            ContentWhat::Other => {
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
