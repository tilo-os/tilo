//! What one change does to the resources of a store document, read from its operations against
//! the document as it stands, without applying it ([`Touched`]): which resources it makes,
//! removes, places and writes the fields or content of, and the reader set it writes.
//!
//! A store document keeps each resource as the key `r:<id>` of its root, holding its kind (`k`),
//! parent (`p`), place (`o`) and fields (`f`); the root's [`READERS`] names who reads it.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use automerge::legacy::{Key, OpType};
use automerge::{
    Automerge, Change as AmChange, ObjId as ExId, ObjType, Prop, ReadDoc, ScalarValue,
};

/// The key at a document's root that names who reads it: fixed when the document is placed.
pub const READERS: &str = "w";

/// The key naming the fields a document held and its type retired, whose values were dropped.
pub const RETIRED: &str = "$retired";

/// The content key naming the migrations that ran on a resource, by migration id.
pub const MIGRATED: &str = "$migrated";

/// The field naming the collection an item stands in.
pub const STANDS_IN: &str = "$in";

/// What one change does to one resource.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is one thing a change may do to a resource, and any of them at once"
)]
pub struct Touch {
    /// Its kind, as the change sets it or the document holds it.
    pub kind: Option<String>,
    /// The kind it had before the change gave it another, as its earlier changes left it.
    pub retyped_from: Option<String>,
    /// It is made by the change.
    pub made: bool,
    /// It is removed by the change.
    pub removed: bool,
    /// Its parent or its place among its parent's resources changes.
    pub placed: bool,
    /// The parent the change nests it in, when it sets one.
    pub parent: Option<String>,
    /// Its fields the change writes.
    pub fields: BTreeSet<String>,
    /// Its content (rich text, lists, maps) changes.
    pub content: bool,
    /// What the change writes into its content, where it lands: what a content document's
    /// content is admitted by, which its own values are. Read for the tree's chunk alone, whose
    /// readers give its values meaning no other app's do.
    pub content_values: Vec<ContentWrite>,
}

/// One thing a content change writes, and where it lands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentWrite {
    /// The key it lands on; `None` for a position in a list or in a text.
    pub key: Option<String>,
    /// What it writes there.
    pub what: ContentWhat,
}

/// What a content change writes in one place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContentWhat {
    /// A scalar of this kind, with its text when it holds one.
    Value(ValueKind, Option<String>),
    /// An object of this type that it makes.
    Object(ObjType),
    /// A mark, or another write that is no value and no object.
    Other,
}

/// The kind of value one operation puts into a document: what a document holds where it lands.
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

/// What one change touches in one document.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Touched {
    /// Each resource touched, by id.
    pub resources: BTreeMap<String, Touch>,
    /// The reader set it writes into the document: only ever the one the document has.
    pub readers: Option<String>,
}

/// What `change` writes into the content of a tree chunk, by the key it lands on: the values a
/// content document holds are the change's own, so admission reads them from it, and it needs no
/// path through a document it has not read. Only the tree's chunks are admitted by their values,
/// so only they decode: every other app's content costs what it did.
fn tree_content(change: &AmChange, touch: &mut Touch) {
    for op in change.decode().operations {
        let what = match &op.action {
            OpType::Put(value) => {
                ContentWhat::Value(ValueKind::of(value), value.as_str().map(str::to_owned))
            }
            OpType::Make(typ) => ContentWhat::Object(*typ),
            OpType::Delete | OpType::Increment(_) => continue,
            OpType::MarkBegin(_) | OpType::MarkEnd(_) => ContentWhat::Other,
        };
        touch.content_values.push(ContentWrite {
            key: match &op.key {
                Key::Map(key) => Some(key.to_string()),
                Key::Seq(_) => None,
            },
            what,
        });
    }
}

/// Where each object of `doc` and of the change being read lies, as the keys leading to it.
struct Paths<'a> {
    doc: &'a Automerge,
    /// Each object's path as read or made so far: one the change makes is in no document yet.
    known: HashMap<String, Vec<String>>,
}

impl Paths<'_> {
    /// The path of `object`, read from the document once per change: a change's operations
    /// mostly write into the same few objects, and finding an object's parents walks the
    /// document.
    fn of(&mut self, object: &str) -> Option<Vec<String>> {
        if object == "_root" {
            return Some(Vec::new());
        }
        if let Some(path) = self.known.get(object) {
            return Some(path.clone());
        }
        let id: ExId = self.doc.import_obj(object).ok()?;
        let parents = self.doc.parents(&id).ok()?;
        let mut path: Vec<String> = parents
            .map(|parent| match parent.prop {
                Prop::Map(key) => key,
                Prop::Seq(_) => SEQ.to_owned(),
            })
            .collect();
        path.reverse();
        self.known.insert(object.to_owned(), path.clone());
        Some(path)
    }
}

/// A position in a list or text, in a path.
const SEQ: &str = "#";

/// One write the change makes to a field: the field and the value, `None` for a removal or a
/// value no scalar holds.
type FieldWrite = (String, String, Option<ScalarValue>);

/// The resources `change` touches in the store document `doc_id`, `doc` with it applied: what a
/// reader of the store's changes (a trigger watching a kind) sees each change do. `None` when it
/// writes where the store writes nothing.
///
/// `doc_id` names what the document holds ([`content_of`]): a content document's id, the id of the
/// record a change feed reads a content document by, or none for a document of records.
#[must_use]
pub fn touches(doc: &Automerge, doc_id: &str, change: &AmChange) -> Option<Touched> {
    touched(doc, doc_id, change).map(|(touched, _)| touched)
}

/// What `change` touches in `doc`, the document it is applied to, and each scalar it writes to a
/// field; `None` when it writes where the store writes nothing. A content document's changes are
/// its content's wherever they land, so they are answered from its id without reading the
/// document; a tree chunk's values are additionally read from the change's own operations.
pub fn touched(
    doc: &Automerge,
    doc_id: &str,
    change: &AmChange,
) -> Option<(Touched, Vec<FieldWrite>)> {
    let mut touched = Touched::default();
    // A content document holds one resource and no keys of the store's: every operation it
    // carries is a write of that content, wherever in the document it lands. Reading each
    // operation's path would walk the document once per operation to learn what the document's
    // own id already says.
    if let Some((kind, id)) = content_of(doc_id) {
        let tree = kind == crate::FILES_TREE_KIND;
        let touch = touched.resources.entry(id).or_default();
        if !kind.is_empty() {
            touch.kind = Some(kind);
        }
        touch.content = true;
        if tree {
            tilo_actions::profiling::measure("store.tree_values", || tree_content(change, touch));
        }
        return Some((touched, Vec::new()));
    }
    let expanded = change.decode();
    let actor = expanded.actor_id.to_hex_string();
    let start = expanded.start_op.get();
    let mut paths = Paths {
        doc,
        known: HashMap::new(),
    };
    let mut writes = Vec::new();
    for (at, op) in (0_u64..).zip(&expanded.operations) {
        let mut path = paths.of(&op.obj.to_string())?;
        path.push(match &op.key {
            Key::Map(key) => key.to_string(),
            Key::Seq(_) => SEQ.to_owned(),
        });
        if let OpType::Make(_) = op.action {
            paths.known.insert(
                format!("{}@{actor}", start.saturating_add(at)),
                path.clone(),
            );
        }
        // A resource is the key `r:<id>` of the root; read as `r`, `<id>`.
        let mut keys: Vec<&str> = Vec::with_capacity(path.len().saturating_add(1));
        for (at, key) in path.iter().enumerate() {
            match key.strip_prefix("r:") {
                Some(id) if at == 0 => keys.extend(["r", id]),
                _ => keys.push(key),
            }
        }
        match keys.as_slice() {
            ["w"] => match &op.action {
                OpType::Put(ScalarValue::Str(readers)) => {
                    touched.readers = Some(readers.to_string());
                }
                _ => return None,
            },
            ["r", id] => {
                let touch = touched.resources.entry((*id).to_owned()).or_default();
                match op.action {
                    OpType::Make(_) => touch.made = true,
                    OpType::Delete => touch.removed = true,
                    _ => return None,
                }
            }
            ["r", id, "k"] => {
                let touch = touched.resources.entry((*id).to_owned()).or_default();
                match &op.action {
                    OpType::Put(ScalarValue::Str(kind)) => touch.kind = Some(kind.to_string()),
                    _ => return None,
                }
            }
            ["r", id, place @ ("p" | "o")] => {
                let touch = touched.resources.entry((*id).to_owned()).or_default();
                touch.placed = true;
                if *place == "p"
                    && let OpType::Put(ScalarValue::Str(parent)) = &op.action
                {
                    touch.parent = Some(parent.to_string());
                }
            }
            ["r", _, "f"] => {}
            ["r", id, "f", field, rest @ ..] => {
                touched
                    .resources
                    .entry((*id).to_owned())
                    .or_default()
                    .fields
                    .insert((*field).to_owned());
                let value = match (&op.action, rest) {
                    (OpType::Put(value), []) => Some(value.clone()),
                    // A set's member, kept as a key of its map.
                    (OpType::Put(_) | OpType::Delete, [_member]) => None,
                    // A removal, or a set made as the map of its members.
                    (OpType::Delete | OpType::Make(_), []) => None,
                    _ => return None,
                };
                writes.push(((*id).to_owned(), (*field).to_owned(), value));
            }
            _ => return None,
        }
    }
    held_kinds(doc, change.deps(), &mut touched);
    Some((touched, writes))
}

/// The kind of each resource of `touched` the change does not name its kind of is the one it has
/// in `doc`; one it names another kind of than its earlier changes, `deps`, left it was retyped.
fn held_kinds(doc: &Automerge, deps: &[automerge::ChangeHash], touched: &mut Touched) {
    for (id, touch) in &mut touched.resources {
        if !touch.made {
            touch.retyped_from = kind_at(doc, id, deps)
                .filter(|was| touch.kind.as_ref().is_some_and(|kind| kind != was));
        }
        if touch.kind.is_none()
            && let Ok(Some((automerge::Value::Object(_), resource))) =
                doc.get(automerge::ROOT, format!("r:{id}"))
            && let Ok(Some((automerge::Value::Scalar(kind), _))) = doc.get(&resource, "k")
            && let ScalarValue::Str(kind) = kind.as_ref()
        {
            touch.kind = Some(kind.to_string());
        }
    }
}

/// The kind the resource `id` has in `doc` as it stood at `heads`.
fn kind_at(doc: &Automerge, id: &str, heads: &[automerge::ChangeHash]) -> Option<String> {
    let (_, resource) = doc
        .get_at(automerge::ROOT, format!("r:{id}"), heads)
        .ok()??;
    match doc.get_at(&resource, "k", heads).ok()?? {
        (automerge::Value::Scalar(kind), _) => kind.as_str().map(str::to_owned),
        _ => None,
    }
}

/// The resource whose content the document `doc_id` holds: a content document's id
/// (`<readers>/<kind>/<id>~<n>`), or the id of the record a change feed names its content
/// document by. `None` for a document of records: no id, or a store document
/// (`<readers>/<owner>#<n>`), whose changes are its resources'.
#[must_use]
pub fn content_of(doc_id: &str) -> Option<(String, String)> {
    if let Some((kind, id)) = content_resource(doc_id) {
        return Some((kind, id));
    }
    if doc_id.is_empty() || crate::is_store_document(doc_id) {
        return None;
    }
    Some((String::new(), doc_id.to_owned()))
}

/// The resource whose content `doc_id` holds, by kind and id; `None` for a document of resources.
pub fn content_resource(doc_id: &str) -> Option<(String, String)> {
    let (placed, number) = doc_id.rsplit_once('~')?;
    number.parse::<u32>().ok()?;
    let mut parts = placed.splitn(3, '/');
    let _readers = parts.next()?;
    let kind = parts.next()?;
    let id = parts.next()?;
    Some((kind.to_owned(), id.to_owned()))
}
