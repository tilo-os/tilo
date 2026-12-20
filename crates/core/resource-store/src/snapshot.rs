//! What the index holds of one document, saved: what a start reads instead of the document.

use automerge::ChangeHash;
use serde::{Deserialize, Serialize};

use crate::index::{Change, Index};
use collab_types::store::Cell;

/// The layout of a snapshot: one of another is never read, and the document is loaded instead.
/// 2 kept what a content document names, and 3 how many places in it name each address.
/// 4 keeps the creation sources that select this document for reverse lookups.
const FORMAT: u32 = 4;

#[derive(Serialize, Deserialize)]
struct Saved {
    format: u32,
    readers: String,
    heads: Vec<[u8; 32]>,
    resources: Vec<SavedResource>,
    /// The content addresses a content document names, and how many places name each
    /// ([`Index::names_in`]).
    names: Vec<(String, usize)>,
    sources: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct SavedResource {
    kind: String,
    id: String,
    parent: Option<String>,
    order: Option<String>,
    fields: Vec<(String, Cell)>,
}

/// A snapshot read back: whose document it is, the heads it was taken at, and its resources.
pub struct Restored {
    pub sources: Vec<String>,
    pub readers: String,
    pub heads: Vec<ChangeHash>,
    pub changes: Vec<Change>,
    /// The content addresses the document names, and how many places name each, for a content
    /// document.
    pub names: Vec<(String, usize)>,
}

/// `doc` as `index` holds it, saved; `None` for a document it has not seen.
pub fn save(index: &Index, doc: &str, sources: Vec<String>) -> Option<Vec<u8>> {
    let resources = index
        .held(doc)
        .filter_map(|(kind, id)| {
            let held = index.get(kind, id)?;
            Some(SavedResource {
                kind: kind.to_owned(),
                id: id.to_owned(),
                parent: held.parent.clone(),
                order: held.order.clone(),
                fields: held
                    .fields
                    .iter()
                    .map(|(name, cell)| (name.clone(), cell.clone()))
                    .collect(),
            })
        })
        .collect();
    let saved = Saved {
        format: FORMAT,
        sources,
        readers: index.readers(doc)?.to_owned(),
        heads: index.heads(doc)?.iter().map(|head| head.0).collect(),
        resources,
        names: index.names_in(doc).into_iter().collect(),
    };
    postcard::to_allocvec(&saved).ok()
}

/// The snapshot `bytes` holds; `None` for bytes of another layout or none at all.
pub fn read(bytes: &[u8]) -> Option<Restored> {
    let saved: Saved = postcard::from_bytes(bytes).ok()?;
    (saved.format == FORMAT).then(|| Restored {
        sources: saved.sources,
        readers: saved.readers,
        heads: saved.heads.into_iter().map(ChangeHash).collect(),
        changes: saved
            .resources
            .into_iter()
            .map(|resource| Change::Put {
                kind: resource.kind,
                id: resource.id,
                parent: resource.parent,
                order: resource.order,
                fields: resource.fields.into_iter().collect(),
            })
            .collect(),
        names: saved.names,
    })
}
