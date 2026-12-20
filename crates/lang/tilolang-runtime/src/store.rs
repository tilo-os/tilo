//! The `Store` trait: where resources live.
//!
//! The runtime knows field ids and merge kinds, never the representation. A store maps the
//! operations below onto its own documents. So that the host can keep the store while guest
//! code runs, a transaction is an owned token ([`Txn`]), the operations are methods of the
//! store, and the store speaks in mutations and field values, not documents. A store also keeps
//! run journals, so a suspended run survives a restart.

use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::ids::{Actor, AppId, DocId, FieldId, ItemId, RunId, TypeId};
use crate::meta::FieldKind;
use crate::registry::TypeInfo;
use crate::run::Journal;
use crate::value::ResourceRef;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("not found: {0}")]
    NotFound(String),
    #[error("invalid operation: {0}")]
    Invalid(String),
    #[error("store failure: {0}")]
    Backend(String),
    /// The app declined the write for a reason a window tells the person in their own language.
    #[error("{0}")]
    Declined(tilo_actions::Declined),
    /// The store has not answered the command yet ([`Reply::Pending`]): its answer is on its
    /// way, and the command is asked again once it comes. A read that meets it is waiting, never
    /// failed, and the view that read it draws its waiting state ([`NOT_ANSWERED`]).
    ///
    /// [`Reply::Pending`]: collab_types::store::wire::Reply::Pending
    #[error("{0}")]
    Pending(String),
}

/// What a store answers a read it has not answered yet: its answer is on its way, and the read
/// is asked again once it comes. A view that read it draws its waiting state, as one reading
/// another app's resource that has not arrived does, and runs again when the store answers.
pub const NOT_ANSWERED: &str = "the workspace's store has not answered yet: its answer is on its way, and is drawn when it comes";

/// Whether `why` is a read whose store has not answered it yet ([`NOT_ANSWERED`]): a read a view
/// waits on, never a fault to draw as one.
#[must_use]
pub fn not_answered(why: &str) -> bool {
    why.contains(NOT_ANSWERED)
}

/// What a store says of a read the device keeping it did not answer in time: a fault of where the
/// data is kept, not of the view. The view that read it draws that, the rest of the screen stands,
/// and it reads again on the next change.
pub const UNANSWERED: &str = "the device keeping this did not answer";

/// Whether `why` is a read the device keeping it did not answer ([`UNANSWERED`]).
#[must_use]
pub fn unanswered(why: &str) -> bool {
    why.contains(UNANSWERED)
}

thread_local! {
    /// How many views this thread is building: a view call inside a render is one render.
    static BUILDING_VIEW: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many trees this thread is drawing: every render, the first and each after it.
    static DRAWING_VIEW: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Mark this thread as building a view's first tree until the guard drops. The store's port
/// answers a record read the store has not answered yet with [`NOT_ANSWERED`] at once while this
/// holds, so the call draws its waiting state and runs again when the store answers, rather than
/// the frame waiting on the store: a store that takes seconds over each answer holds no window's
/// first frame behind the records its view reads. Work outside a view — a root being made before
/// the window that names it opens — waits for its answer.
#[must_use]
pub fn building_view() -> BuildingView {
    BUILDING_VIEW.with(|depth| depth.set(depth.get().saturating_add(1)));
    BuildingView
}

/// Whether this thread is building a view's first tree ([`building_view`]).
#[must_use]
pub fn in_view() -> bool {
    BUILDING_VIEW.with(|depth| depth.get() > 0)
}

/// Mark this thread as drawing a tree of a view until the guard drops: the first tree a window
/// opens with, and each tree drawn after it.
///
/// A tree drawn after the first waits for what it reads as it always did, so what stands on
/// screen is never replaced by a waiting state; but the wait is a render's own, not the
/// connection's whole answer wait: the store's port gives up on a read it has not answered in a
/// render's patience with [`UNANSWERED`], which the call draws while the rest of the screen
/// stands and which is read again on the next change. A store that hangs therefore costs one
/// tree a value, never the window the thirty seconds a connection waits for an answer.
#[must_use]
pub fn drawing_view() -> DrawingView {
    DRAWING_VIEW.with(|depth| depth.set(depth.get().saturating_add(1)));
    DrawingView
}

/// Whether this thread is drawing a tree of a view ([`drawing_view`]).
#[must_use]
pub fn in_render() -> bool {
    DRAWING_VIEW.with(|depth| depth.get() > 0)
}

/// The guard [`drawing_view`] returns: the thread stops drawing a tree of a view when it drops.
pub struct DrawingView;

impl Drop for DrawingView {
    fn drop(&mut self) {
        DRAWING_VIEW.with(|depth| depth.set(depth.get().saturating_sub(1)));
    }
}

/// The guard [`building_view`] returns: the thread stops building a view's first tree when it
/// drops.
pub struct BuildingView;

impl Drop for BuildingView {
    fn drop(&mut self) {
        BUILDING_VIEW.with(|depth| depth.set(depth.get().saturating_sub(1)));
    }
}

/// What `now` reads while the host has set no clock.
pub const EPOCH: &str = "1970-01-01T00:00:00Z";

/// The content of a register field. Composite runtime values travel as `Json`.
#[derive(Clone, Debug, PartialEq)]
pub enum Scalar {
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
    Json(Json),
}

/// A field of a record type: its id and how it merges.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FieldSpec {
    pub id: FieldId,
    pub kind: FieldKind,
}

/// The bytes of a [`FieldValue::Bytes`]: the data itself when it is small, or where the
/// device's content store keeps it.
///
/// A value is inline up to [`BYTES_INLINE_LIMIT`]; larger data is kept once in the content
/// store and the record names it by its hash and length, so a replica keeps the reference and
/// the bytes travel once.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum BytesData {
    /// The data itself, at most [`BYTES_INLINE_LIMIT`] bytes.
    Inline(Rc<Vec<u8>>),
    /// Data kept in the device's content store: its BLAKE3 hash in hex, and how many bytes.
    Kept {
        /// The content's address, as the store's [`BlobHost`](crate::blob::BlobHost) reads it.
        hash: String,
        /// How many bytes the data is.
        len: u64,
        /// The sealed reference the store keeps sealed data under, which carries the key that
        /// opens it: kept as the record names it, so writing the record back keeps it readable.
        sealed: Option<String>,
    },
}

/// Bytes up to this size live inside the record; larger ones are kept by the content store.
pub const BYTES_INLINE_LIMIT: usize = 1024;

impl BytesData {
    /// `data` inside the record when it is small, else [`BytesData::Kept`] of `kept`: the
    /// address the content store keeps it under, its length, and the sealed reference that opens
    /// it when it is sealed, as a writer that kept it already names it.
    ///
    /// # Errors
    ///
    /// When what `kept` names is no stored form the one parser reads back: the record would name
    /// bytes no reader finds.
    pub fn of(
        data: &[u8],
        kept: impl FnOnce() -> Option<(String, u64, Option<String>)>,
    ) -> Result<Self, String> {
        if data.len() <= BYTES_INLINE_LIMIT {
            return Ok(Self::Inline(Rc::new(data.to_vec())));
        }
        let Some((hash, len, sealed)) = kept() else {
            return Ok(Self::Inline(Rc::new(data.to_vec())));
        };
        let kept = Self::Kept { hash, len, sealed };
        match kept.to_json() {
            Json::String(stored) if tilo_content::StoredForm::parse(&stored).is_some() => Ok(kept),
            stored => Err(format!(
                "the bytes are named {stored}, which is no content address a record can keep"
            )),
        }
    }

    /// The bytes as JSON, in the content store's stored form: `null` for none, `{"inline":
    /// [bytes]}` for data inside the record, and `blake3:<hash>:<len>[:<sealed reference>]` for
    /// data kept by the content store. The form `tilo_resource::Bytes` writes and reads.
    #[must_use]
    pub fn to_json(&self) -> Json {
        match self {
            Self::Inline(data) if data.is_empty() => Json::Null,
            Self::Inline(data) => serde_json::json!({ "inline": data }),
            Self::Kept {
                hash,
                len,
                sealed: None,
            } => Json::String(format!("blake3:{hash}:{len}")),
            Self::Kept {
                hash,
                len,
                sealed: Some(sealed),
            } => Json::String(format!("blake3:{hash}:{len}:{sealed}")),
        }
    }

    /// The bytes `json` names, in the stored form [`Self::to_json`] writes.
    ///
    /// # Errors
    ///
    /// A shape that is no bytes.
    pub fn from_json(json: &Json) -> Result<Self, String> {
        match json {
            Json::Null => Ok(Self::Inline(Rc::new(Vec::new()))),
            // The data as the numbers it is, as an outside reader that holds bytes as a list of
            // them writes it.
            Json::Array(_) => {
                let data: Vec<u8> = serde_json::from_value(json.clone())
                    .map_err(|error| format!("bytes are not a list of bytes: {error}"))?;
                Ok(Self::Inline(Rc::new(data)))
            }
            Json::Object(fields) => {
                let Some(data) = fields.get("inline") else {
                    return Err(format!("{json} is no bytes"));
                };
                let data: Vec<u8> = serde_json::from_value(data.clone())
                    .map_err(|error| format!("inline bytes are not a list of bytes: {error}"))?;
                Ok(Self::Inline(Rc::new(data)))
            }
            // The one reading of the stored form every reader of it shares.
            Json::String(text) => tilo_content::StoredForm::parse(text)
                .map(|stored| Self::Kept {
                    hash: stored.hash.to_owned(),
                    len: stored.len,
                    sealed: stored.sealed.map(str::to_owned),
                })
                .ok_or_else(|| format!("`{text}` is no content reference")),
            other => Err(format!("{other} is no bytes")),
        }
    }

    /// How many bytes it is, without reading data the content store holds.
    #[must_use]
    pub fn len(&self) -> u64 {
        match self {
            Self::Inline(data) => u64::try_from(data.len()).unwrap_or(u64::MAX),
            Self::Kept { len, .. } => *len,
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A predicate over the items of a collection, which [`Store::listing_where`] answers (see
/// [`tilolang::pred`]).
pub type Pred = tilolang::pred::Pred<FieldRead>;

pub use tilolang::pred::Lit;

pub use crate::query::{ClockField, NextChange};

/// A field a [`Pred`] reads: a register, a counter or a text of the item, and what it holds
/// when nobody wrote it (the declared default).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FieldRead {
    pub spec: FieldSpec,
    pub absent: Lit,
}

impl FieldRead {
    /// What the field holds, `value` being what the store holds of it.
    ///
    /// # Errors
    ///
    /// `Invalid` for a stored value a predicate does not compare.
    pub fn lit(&self, value: FieldValue) -> Result<Lit, StoreError> {
        lit_of(&self.spec.id, value, &self.absent)
    }
}

/// What `value` is, as the read `read` compares it: a rich text field as the text it is written
/// as, which is what search finds it by (search.md §2), and every other field as [`FieldRead::lit`]
/// reads it.
///
/// # Errors
///
/// As [`lit_of`].
pub fn field_lit_of(read: &FieldRead, value: FieldValue) -> Result<Lit, StoreError> {
    if let FieldValue::Rich(rich) = &value {
        return Ok(Lit::Text(rich.written_text()));
    }
    read.lit(value)
}

/// What the field `id` holds, `value` being what the store holds of it and `absent` what an
/// unwritten one reads as, as a predicate compares it: a set as its members, a collection as
/// how many items it has.
///
/// # Errors
///
/// `Invalid` for a stored value a predicate does not compare.
pub fn lit_of(id: &str, value: FieldValue, absent: &Lit) -> Result<Lit, StoreError> {
    let invalid = |what: &dyn std::fmt::Debug| {
        StoreError::Invalid(format!(
            "field {id} holds {what:?}, which a filter does not compare"
        ))
    };
    match value {
        FieldValue::Absent => Ok(absent.clone()),
        FieldValue::Scalar(Scalar::Bool(b)) => Ok(Lit::Bool(b)),
        FieldValue::Scalar(Scalar::Int(i)) | FieldValue::Counter(i) => Ok(Lit::Int(i)),
        FieldValue::Scalar(Scalar::Float(f)) => Ok(Lit::Float(tilolang::pred::Float(f))),
        FieldValue::Scalar(Scalar::Text(t)) | FieldValue::Text(t) => Ok(Lit::Text(t)),
        // What rich text says depends on who reads it (its references): a filter compares none.
        FieldValue::Rich(_) => Err(invalid(&"rich text")),
        // Bytes are compared by nothing a filter reads.
        FieldValue::Bytes(_) => Err(invalid(&"bytes")),
        FieldValue::Scalar(Scalar::Json(j)) => Lit::of_json(&j).ok_or_else(|| invalid(&j)),
        FieldValue::Keys(keys) => Ok(Lit::Set(keys.into_iter().map(Lit::Text).collect())),
        FieldValue::Items(items) => Ok(Lit::Int(i64::try_from(items.len()).unwrap_or(i64::MAX))),
        FieldValue::Entries(entries) => Err(invalid(&entries)),
    }
}

/// The texts the items of a collection hold in their field `of`, read item by item: what
/// [`Store::values`] answers where no index does.
///
/// # Errors
///
/// As [`Store::listing_query`], and as reading `of`.
pub fn read_values<S: Store + ?Sized>(
    store: &S,
    at: &ResourceRef,
    field: &FieldSpec,
    item: &TypeId,
    pred: Option<&Pred>,
    of: &FieldSpec,
) -> Result<Vec<String>, StoreError> {
    let listing = store.listing_query(at, field, item, pred, None)?;
    let mut values = std::collections::BTreeSet::new();
    for id in listing.iter() {
        match store.read(&at.item(&id, item.clone()), of)? {
            FieldValue::Keys(keys) => values.extend(keys),
            FieldValue::Text(text) | FieldValue::Scalar(Scalar::Text(text)) => {
                values.insert(text);
            }
            _ => {}
        }
    }
    Ok(values.into_iter().collect())
}

/// How two values of the field a query orders by compare: an absent value first, text
/// without regard to case.
#[must_use]
pub fn order_cmp(a: &Lit, b: &Lit) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (a, b) {
        (Lit::Absent, Lit::Absent) => Ordering::Equal,
        (Lit::Absent, _) => Ordering::Less,
        (_, Lit::Absent) => Ordering::Greater,
        (Lit::Text(x), Lit::Text(y)) => x.to_lowercase().cmp(&y.to_lowercase()),
        _ => {
            if a.compare(tilolang::pred::CmpOp::Lt, b) == Some(true) {
                Ordering::Less
            } else if a.compare(tilolang::pred::CmpOp::Gt, b) == Some(true) {
                Ordering::Greater
            } else {
                a.cmp(b)
            }
        }
    }
}

/// How two values of the field one level of `order` names compare: the direction that level
/// asks for, and its items without a value after those with one.
#[must_use]
pub fn level_cmp(order: &crate::query::Order, a: &Lit, b: &Lit) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    if order.absent_last {
        match (a, b) {
            (Lit::Absent, Lit::Absent) => return Ordering::Equal,
            (Lit::Absent, _) => return Ordering::Greater,
            (_, Lit::Absent) => return Ordering::Less,
            _ => {}
        }
    }
    let cmp = order_cmp(a, b);
    if order.descending { cmp.reverse() } else { cmp }
}

/// How the items whose keys are `a` and `b` compare in `order`, level after level, and equal
/// when every level holds them equal: what settles them then is the order they came in, a sort
/// being stable.
#[must_use]
pub fn ordered_cmp(order: &crate::query::Order, a: &[Lit], b: &[Lit]) -> std::cmp::Ordering {
    let (mut level, mut at) = (Some(order), 0usize);
    while let Some(order) = level {
        let (Some(a), Some(b)) = (a.get(at), b.get(at)) else {
            return std::cmp::Ordering::Equal;
        };
        let cmp = level_cmp(order, a, b);
        if cmp.is_ne() {
            return cmp;
        }
        level = order.then.as_deref();
        at = at.saturating_add(1);
    }
    std::cmp::Ordering::Equal
}

impl FieldRead {
    /// The field read as a filter reads it, with what an unwritten one of type `ty` (declared
    /// default `default`) holds: `None` for a field no filter reads (a map).
    #[must_use]
    pub fn of(
        id: &str,
        kind: FieldKind,
        ty: &crate::meta::Ty,
        default: Option<&Json>,
    ) -> Option<Self> {
        use crate::meta::Ty;
        let absent = match kind {
            FieldKind::Counter | FieldKind::Collection => Lit::Int(0),
            FieldKind::Text | FieldKind::RichText => Lit::Text(String::new()),
            // Bytes and maps are no filter's field.
            FieldKind::Bytes | FieldKind::Map => return None,
            FieldKind::Set => Lit::Set(Vec::new()),
            FieldKind::Register => match default {
                Some(json) => Lit::of_json(json)?,
                None => match ty {
                    Ty::Bool => Lit::Bool(false),
                    Ty::Int => Lit::Int(0),
                    Ty::Float => Lit::Float(tilolang::pred::Float(0.0)),
                    Ty::Text | Ty::Date | Ty::Time | Ty::Identifier => Lit::Text(String::new()),
                    _ => Lit::Absent,
                },
            },
        };
        Some(Self {
            spec: FieldSpec {
                id: id.to_owned(),
                kind,
            },
            absent,
        })
    }
}

impl From<String> for StoreError {
    fn from(message: String) -> Self {
        Self::Invalid(message)
    }
}

/// What a new document or item needs to start out with: every structural field exists
/// from the first change, so concurrent first writes merge instead of conflicting.
#[derive(Clone, Debug)]
pub struct NewResource {
    pub ty: TypeId,
    pub app: AppId,
    pub fields: Vec<FieldSpec>,
    /// The text fields whose type declares a default, by field id: the resource starts at them,
    /// as a register field starts at its own.
    pub text_defaults: Vec<(String, String)>,
}

/// An open transaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Txn(pub u64);

/// One mutation, addressed to a resource.
#[derive(Clone, Debug)]
pub enum Mutation {
    SetRegister {
        field: FieldId,
        value: Scalar,
    },
    /// Add to a counter (integer units).
    AddCounter {
        field: FieldId,
        delta: i64,
    },
    /// Replace the text; the store diffs and splices.
    SetText {
        field: FieldId,
        text: String,
    },
    /// Make the rich text read as `value`; the store splices and marks the paragraphs that
    /// differ ([`crate::rich::store_under`]).
    SetRich {
        field: FieldId,
        value: crate::rich::RichValue,
    },
    /// Replace the bytes, written whole: the data itself when small, else the content store's
    /// address of it.
    SetBytes {
        field: FieldId,
        data: BytesData,
    },
    /// Insert a new item; `index` of `None` appends.
    CollInsert {
        field: FieldId,
        item: NewResource,
        index: Option<usize>,
        /// The id the item takes, or `None` for a fresh one. A run that is run again after it
        /// waited names the id it gave before, so the change it makes is the one it was making.
        id: Option<ItemId>,
    },
    /// Remove the item, with every item in it ([`crate::place`]).
    CollRemove {
        field: FieldId,
        item: ItemId,
    },
    /// Put the item at the place `index` of this collection, among its other items: from where
    /// it is in this collection, or from another collection of the same document. It keeps its
    /// id ([`crate::place`]).
    CollMove {
        field: FieldId,
        item: ItemId,
        index: usize,
    },
    SetAdd {
        field: FieldId,
        key: String,
    },
    SetRemove {
        field: FieldId,
        key: String,
    },
    MapPut {
        field: FieldId,
        key: String,
        value: Scalar,
    },
    MapRemove {
        field: FieldId,
        key: String,
    },
    /// Queue an outside effect in the change, on the document of this resource.
    EffectPush {
        /// The app whose package queued it: the writer's stamp, which carry-out checks the
        /// capability's grant for.
        app: String,
        capability: String,
        payload: Json,
        /// Held back until this moment, ISO-8601 UTC text: the device carries it out only once
        /// the clock reaches it. `None` carries it out as soon as the device reads it.
        held_until: Option<String>,
        /// What the entry is known by: queued twice under one key it is one entry. `None` gives
        /// each push an entry of its own.
        key: Option<String>,
    },
    /// Take back the outside effects queued on the document of this resource that were not
    /// settled yet, each as one change, and settle them as withdrawn: what they would have
    /// done never happens.
    EffectWithdraw,
}

/// What a mutation produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Applied {
    Done,
    Item(ItemId),
}

/// A field as stored.
#[derive(Clone, Debug, PartialEq)]
pub enum FieldValue {
    /// A register nobody has written.
    Absent,
    Scalar(Scalar),
    Counter(i64),
    Text(String),
    /// A rich text's paragraphs.
    Rich(crate::rich::RichValue),
    /// Bytes, inside the record or named by the content store.
    Bytes(BytesData),
    /// Collection items in order.
    Items(Vec<ItemId>),
    /// Set elements, sorted.
    Keys(Vec<String>),
    /// Map entries, sorted by key.
    Entries(Vec<(String, Scalar)>),
}

/// What a change records about its cause: history shows it as "you, via Alex's view".
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ChangeNote {
    pub action: String,
    /// The action invoked, where [`Self::action`] ran as a step of it: the action at the top of
    /// the calls the invocation made ([`crate::run::Journal::invoked`]).
    pub invoked: Option<String>,
    pub args: Json,
    /// Who made it; `None` for a change an app's package made that names no one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invoker: Option<Actor>,
    /// The authorship chain, outermost first.
    pub chain: Vec<String>,
    pub module: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_by: Option<Actor>,
    /// When it was made: the invocation's time, recorded like an argument (convergence.md,
    /// "Actions"); a scenario's `invoke(..., at: time)` sets it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// The resources it changed in the document it is a change of, as
    /// [`ResourceRef::id_string`] writes them: what reflection (`created(r)`, `history(r)`)
    /// reads a resource's versions from. The store fills it in when it commits.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub touched: Vec<String>,
    /// The run it was made in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<Run>,
    /// The resource the invocation was made from, when it was made from one (`from` in a
    /// create action's menu, an agent's program): what the resources it created were made from
    /// ([`Version::from`], [`Store::linked`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<ResourceRef>,
    /// What the action read that a replay cannot compute again, in the order it read them: the
    /// moment and zone it ran at, what it fetched and what it drew (convergence.md, "Actions").
    /// Kept with the change, so history says what the change was made of.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<crate::run::JournalEntry>,
    /// How many items the change was made over: one for an action applied to its target, and
    /// for one action applied to many items at once (`many`), as many as the items.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub count: u32,
    /// The run this change was made in, with every action it called
    /// ([`crate::run::Journal::invocation`]): what makes one run's changes one action of the
    /// workspace, and takes them all back when the run fails anywhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invocation: Option<String>,
    /// The gesture the change is one of, when the person's act made more than one change (a
    /// picture pasted into a document, and the app naming it): the changes of one gesture are one
    /// step of theirs, which one undo takes back ([`Version::gesture`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gesture: Option<String>,
    /// Whether the action goes on after this change, because it called another one: a step of
    /// its work, not the action itself. What a migration or a trigger did is kept on the
    /// change its action ends with, never on a step.
    #[serde(skip)]
    pub unfinished: bool,
    /// When the person's keystroke this change is was taken by their window, in milliseconds
    /// since the Unix epoch, as the window sends it with the edit: a run of typing is timed by
    /// it, not by when the store writes each letter, which a busy machine can hold back far
    /// longer than the person waited. Not kept with the change: a version reads as it did
    /// without it.
    #[serde(skip)]
    pub typed_at: Option<u64>,
}

fn one() -> u32 {
    1
}

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "`skip_serializing_if` calls it with the field by reference"
)]
fn is_one(count: &u32) -> bool {
    *count == 1
}

/// The action id of the change that made a resource, when the host made it.
pub const CREATE_ACTION: &str = "$create";

/// The action id of the change an outside origin writes: what its service said, taken into the
/// resources of the types it keeps ([`crate::Runtime::write_origin`]).
pub const ORIGIN_ACTION: &str = "$origin";

/// The verb the writes of a package's scenario are stamped with: the data its shots, tests and
/// demos start from, which no action of the package makes. Every device's store admits it as it
/// does any declared verb, and no catalogue offers it.
pub const SCENARIO_ACTION: &str = "$scenario";

/// The verb the writes of an `opened action` are stamped with: what opening a resource does,
/// which the platform runs as the person who opened it and no caller may invoke. Every device's
/// store admits it on a package's types as it does any declared verb, and no catalogue offers it.
pub const OPENED_ACTION: &str = "$opened";

/// The verb the writes of a `closed action` are stamped with: what closing a window of a resource
/// does, which the platform runs as the person whose window it was and no caller may invoke.
/// Every device's store admits it on a package's types as it does any declared verb, and no
/// catalogue offers it.
pub const CLOSED_ACTION: &str = "$closed";

/// The action id of a change a bound control makes to the text field it shows.
pub const EDIT_TEXT_ACTION: &str = "edit-text";

/// The action id of a change a bound control makes to the flag field it shows.
pub const EDIT_FLAG_ACTION: &str = "edit-flag";

/// The action id of a change that sets one paragraph of a rich-text field to what a Markdown
/// text says, named by the paragraph's address (`tl:<app>:<id>#<field>.<place>`).
pub const EDIT_BLOCK_ACTION: &str = "edit-block";

/// The action id of a change that puts paragraphs before the one a paragraph's address names.
pub const INSERT_BLOCK_ACTION: &str = "insert-block";

/// The action id of a change that removes the paragraph a paragraph's address names.
pub const DELETE_BLOCK_ACTION: &str = "delete-block";

/// One version of a resource, as history keeps it: who made it, when, by which action, in
/// which run, and what it did to the resource.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version {
    pub who: Option<Actor>,
    /// ISO-8601 UTC, `YYYY-MM-DDTHH:MM:SSZ`.
    pub at: String,
    /// The action's id (`$create` for a resource the host made).
    pub action: String,
    /// The arguments the action was invoked with, one per parameter in order, as its change
    /// recorded them: what history reads the words the action declares for what it did with
    /// ([`crate::did::did_args`]). `null` where the change recorded none.
    #[serde(default, skip_serializing_if = "Json::is_null")]
    pub args: Json,
    /// The run that made it; `None` for a change made outside a run.
    #[serde(rename = "task")]
    pub run: Option<Run>,
    /// What it did to the resource.
    pub kind: VersionKind,
    /// The fields it changed, by id; empty for a version that made or removed the resource.
    pub fields: Vec<FieldId>,
    /// The fields it changed, when an undo took the change back: the last change of none of
    /// them, which history still says what it did to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub taken_back: Vec<FieldId>,
    /// The resource it is a version of, as [`ResourceRef::id_string`] writes it.
    pub resource: String,
    /// The change that made it, as its store names changes; empty while provisional. What a
    /// seen mark names ([`crate::seen`]).
    pub change: String,
    /// The counter of the change's first operation: the change's place in the record's causal
    /// order, which every replica agrees on however the change reached it. A change made on
    /// top of another counts past every operation of it, so of two versions recorded in the
    /// same second the later change is the later version; [`u64::MAX`] for an action this
    /// device has not committed yet.
    #[serde(default)]
    pub op: u64,
    /// For an item it removed, where the item stood: what a list that held it shows of it
    /// until the person has seen its removal.
    pub left: Option<Left>,
    /// The items it put into a collection, in the order it put them: an action that inserts
    /// items is a version of the collection that names them, so where a run of new items begins
    /// is known without reading the collection (`first_unseen(r)`). Empty for a version that
    /// put none in, and for a store that does not keep them.
    pub placed: Vec<String>,
    /// The resource this one was made from, for the version that made it: the invocation it
    /// ran in was made from that resource (a message a task was made from). `None` for a change
    /// that made none, and for a resource made from nothing.
    pub from: Option<ResourceRef>,
    /// Who proposed the change its maker made, where the workspace's own change names them (the
    /// member who invited the person a join admits); `None` for a change made on its own.
    pub suggested_by: Option<Actor>,
    /// How many items the change was made over ([`ChangeNote::count`]): more than one for one
    /// action applied to many items at once.
    pub count: u32,
    /// The gesture the change is one of, when several of them are one act of the person's (the
    /// keystrokes of one burst of typing): history lists them as one entry, and undo takes them
    /// back as one step. `None` for a change that is an act of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gesture: Option<String>,
    /// The invocation the change was one of, when it was one: what makes a run's changes one
    /// action, and what an undo takes back as one step
    /// ([`crate::run::Journal::invocation`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invocation: Option<String>,
    /// The invocation the change took back, when it is an undo, or brought back, when it is a
    /// redo: what history says it undid, read from that invocation's own version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undoes: Option<String>,
    /// The person the change was made for, when whoever made it ([`Version::who`]) acted for
    /// someone: an agent's draft for the person it works for, a migration's record for whoever
    /// wrote the item it carries. What the change made is theirs ([`Version::whose`]), while
    /// history still says who did it. `None` where no one acted for anyone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acted_for: Option<String>,
    /// The name a checkpoint gave the version it stands at, for the version that is a
    /// checkpoint: what history calls it, and what a restore can name it by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub named: Option<String>,
}

impl Version {
    /// Whose what this version made is: whoever made it when that is a person, else the person
    /// they acted for, as the store places a record its type says its author reads. `None` when
    /// it is no person's (an app's own change, an agent acting for no one).
    #[must_use]
    pub fn whose(&self) -> Option<Actor> {
        self.who
            .clone()
            .filter(|who| who.member_id().is_some_and(crate::ids::MemberId::is_person))
            .or_else(|| {
                self.acted_for
                    .as_deref()
                    .map(|person| Actor::from(crate::ids::MemberId::person(person)))
            })
    }

    /// What orders two versions, the same on every replica: when it happened, then the
    /// change's causal place for the versions one second holds, then the change itself for two
    /// that are neither before the other.
    #[must_use]
    pub fn order(&self) -> (&str, u64, &str) {
        // Two people changing a resource apart each hold the version they made last until
        // their changes reach each other, and the one made later in the day is the last
        // version both read once they have. The change's place in the log says nothing there,
        // since a replica holds the changes in the order they reached it.
        (&self.at, self.op, &self.change)
    }

    /// Whether this version comes before `other` ([`Self::order`]).
    #[must_use]
    pub fn before(&self, other: &Self) -> bool {
        self.order() < other.order()
    }
}

/// Where a removed item stood ([`Version::left`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Left {
    /// The resource holding the collection, as [`ResourceRef::id_string`] writes it.
    pub holder: String,
    /// The collection's field.
    pub field: FieldId,
    /// The item's type, when the store knows it.
    pub ty: Option<TypeId>,
}

/// One run, as the changes it made are stamped.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Run {
    /// The run's group (`runtime_collab::task_run_group`): `<work>@<run>`.
    pub id: String,
    /// What the run was asked, as it was titled when it ran.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// The id the caller gave the run, when it named it (a migration's run): what it finds the
    /// run's changes by in history, where `id` is the host's group of its whole connection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared: Option<String>,
}

impl Run {
    /// The id of the work it is a run of: its group up to the `@`.
    #[must_use]
    pub fn of(&self) -> &str {
        self.id
            .split_once('@')
            .map_or(self.id.as_str(), |(work, _)| work)
    }
}

/// What a version did to its resource.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VersionKind {
    Created,
    #[default]
    Changed,
    Removed,
}

impl VersionKind {
    /// The word code reads it as: `created`, `changed` or `removed`.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Changed => "changed",
            Self::Removed => "removed",
        }
    }

    /// The kind `word` names.
    #[must_use]
    pub fn of_word(word: &str) -> Option<Self> {
        match word {
            "created" => Some(Self::Created),
            "changed" => Some(Self::Changed),
            "removed" => Some(Self::Removed),
            _ => None,
        }
    }

    /// What the change did to its resource, as a watcher of the resource reads it beside the
    /// change's id.
    #[must_use]
    pub const fn what(self) -> tilo_actions::remote::What {
        match self {
            Self::Created => tilo_actions::remote::What::Created,
            Self::Changed => tilo_actions::remote::What::Edited,
            Self::Removed => tilo_actions::remote::What::Removed,
        }
    }
}

/// A resource linked to another ([`Store::linked`]): made from it, mentioning it in its rich
/// text, or holding a reference to it in one of its fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    /// The linked resource.
    pub of: ResourceRef,
    /// How it is linked to the one the query named.
    pub how: LinkHow,
}

impl Link {
    /// Its place in a list of links: by how, then by the resource's id.
    #[must_use]
    pub fn order(&self) -> (u8, String) {
        (self.how.rank(), self.of.id_string())
    }
}

/// How a resource is linked to another: what [`Store::linked`] answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LinkHow {
    /// An action made it from the resource.
    CreatedFrom,
    /// A reference field of it names the resource.
    Field,
    /// Its rich text mentions the resource.
    Mention,
}

impl LinkHow {
    /// The word code reads it as: `created_from`, `mention` or `field`.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::CreatedFrom => "created_from",
            Self::Mention => "mention",
            Self::Field => "field",
        }
    }

    /// The how `word` names.
    #[must_use]
    pub fn of_word(word: &str) -> Option<Self> {
        match word {
            "created_from" => Some(Self::CreatedFrom),
            "mention" => Some(Self::Mention),
            "field" => Some(Self::Field),
            _ => None,
        }
    }

    /// How it orders against the others: made from, then a field, then a mention.
    #[must_use]
    pub const fn rank(self) -> u8 {
        match self {
            Self::CreatedFrom => 0,
            Self::Field => 1,
            Self::Mention => 2,
        }
    }
}

/// The pseudo-field of a resource holding its links ([`Store::linked`]): what a view that read
/// them is told of, and what a store with an index keeps to answer them from.
pub const LINKS: &str = "$links";

/// The pseudo-field of a reading of another app's resource that says what the person it was
/// read for has not seen of the items it holds: `{"first": <the first unseen item's id, or
/// null>, "count": <how many>}`. The seen marks and versions that answer it are kept where
/// that app runs, so they come in the reading, as [`LINKS`] do.
pub const UNSEEN: &str = "$unseen";

/// The pseudo-field of a reading that says the resource could not be read: why, in words. A
/// resource whose device or service did not answer the last time it was asked reads this way,
/// with none of its fields, so a view shows that it could not be read rather than reading every
/// field as the empty value the type starts with (a battery at no per cent, a network that is
/// off). A reading that answers replaces it, and the fields read as the app writes them again.
pub const UNREADABLE: &str = "$unreadable";

/// What the pseudo-field holding when a field of a resource last changed begins with; the
/// field's id follows, so `$changed.done` holds the version that last changed `done`
/// ([`Store::field_changed`]).
pub const CHANGED: &str = "$changed.";

/// The pseudo-field holding when the field `field` of a resource last changed.
#[must_use]
pub fn changed_field(field: &str) -> String {
    format!("{CHANGED}{field}")
}

/// The action a change is a version by when it is a step on the record rather than a package
/// action's: an undo, or a revert from History. A step takes changes back instead of making
/// one, so it names no field's last change.
pub const STEP_ACTION: &str = "$history";

/// The action a change is a version by when it put a record back at what an earlier version held.
/// A restore writes a version whose verb is this, and History reads the verb back to say
/// "restored" rather than the made words; one constant keeps the two from drifting apart.
pub const RESTORE_ACTION: &str = "restore";

/// The version of a resource an order or a key reads, beside its fields: its first
/// (`created(r)`), its last (`updated(r)`), or the one that last changed one of its fields
/// (`changed(r, .field)`), ordered by their time. Named in an [`Order`] by the pseudo-field
/// ids `$created`, `$updated` and `$changed.<field>`, which no declared field has.
///
/// [`Order`]: crate::query::Order
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reflected {
    Created,
    Updated,
    /// The last change of the field it names.
    Changed(String),
}

impl Reflected {
    pub const CREATED: &'static str = "$created";
    pub const UPDATED: &'static str = "$updated";

    /// The version the pseudo-field `field` names.
    #[must_use]
    pub fn of(field: &str) -> Option<Self> {
        match field {
            Self::CREATED => Some(Self::Created),
            Self::UPDATED => Some(Self::Updated),
            _ => field_of_changed(field).map(|field| Self::Changed(field.to_owned())),
        }
    }
}

/// The field whose last change the pseudo-field `id` names, when it names one.
#[must_use]
pub fn field_of_changed(id: &str) -> Option<&str> {
    id.strip_prefix(CHANGED).filter(|field| !field.is_empty())
}

/// The versions of `at` among a document's changes, oldest first ([`Version::order`]): the
/// changes whose resources include it (named by id, or by the path an older change named it
/// by), whatever order the changes reached this replica in.
#[must_use]
pub fn versions_in<'c>(
    changes: impl IntoIterator<Item = &'c automerge::Change>,
    at: &ResourceRef,
) -> Vec<Version> {
    let id = at.id_string();
    // A change is named by its place in the document's log.
    let mut making = true;
    let mut versions: Vec<Version> = changes
        .into_iter()
        .enumerate()
        .filter_map(|(n, change)| {
            let note: ChangeNote = serde_json::from_str(change.message()?).ok()?;
            note.touched
                .iter()
                .any(|touched| *touched == id || crate::value::flat_id(touched) == id)
                .then_some((n, note, change))
        })
        .map(|(n, note, change)| {
            let kind = if note.action == CREATE_ACTION {
                VersionKind::Created
            } else {
                VersionKind::Changed
            };
            // The first change of a resource in the log is the one that made it.
            let made = std::mem::take(&mut making);
            Version {
                who: note.invoker.clone(),
                at: note.at.clone().unwrap_or_else(|| EPOCH.to_owned()),
                action: note.action.clone(),
                args: note.args.clone(),
                run: note.group.clone(),
                kind,
                fields: Vec::new(),
                resource: id.clone(),
                change: n.to_string(),
                op: change.start_op().get(),
                left: None,
                placed: Vec::new(),
                // What it was made from is a fact of the change that made it.
                from: made.then(|| note.from.clone()).flatten(),
                suggested_by: None,
                count: note.count.max(1),
                gesture: None,
                invocation: note.invocation,
                undoes: None,
                taken_back: Vec::new(),
                acted_for: None,
                named: None,
            }
        })
        .collect();
    versions.sort_by(|one, other| one.order().cmp(&other.order()));
    versions
}

/// The versions of a resource after the one a person's seen mark names: the newest page of
/// them, and how many there are ([`Store::versions_since`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SinceVersions {
    /// The newest `page` of them, oldest first ([`Version::order`]): what a catch-up reads to
    /// say who changed the resource and what they did.
    pub versions: Vec<Version>,
    /// How many the resource has after the mark, those read included: what a catch-up says it
    /// folds, counted without copying the log.
    pub total: usize,
}

impl SinceVersions {
    /// The versions of `all` (oldest first) from `from` on, the newest `page` of them.
    #[must_use]
    pub fn page(all: &[Version], from: usize, page: usize) -> Self {
        let total = all.len().saturating_sub(from);
        let start = all.len().saturating_sub(total.min(page));
        Self {
            versions: all.get(start..).unwrap_or_default().to_vec(),
            total,
        }
    }
}

/// The last version of `versions` (oldest first) that changed the field `field`
/// ([`Store::field_changed`]): the one that made the resource when none after it names the
/// field, since making it set them. `None` for a resource the log holds no version of.
#[must_use]
pub fn last_change_of(versions: Vec<Version>, field: &str) -> Option<Version> {
    let made = versions.first().cloned();
    versions
        .into_iter()
        .rev()
        .find(|version| {
            version.action != STEP_ACTION && version.fields.iter().any(|held| held == field)
        })
        .or(made)
}

/// One field of one resource: the resource as [`ResourceRef::id_string`] writes it (its
/// document, then `/item` for an item), and the field id, or [`ANY_FIELD`] for every field
/// of that resource. Views record what they read as these, and stores report changes as them.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FieldKey {
    pub resource: String,
    pub field: FieldId,
}

/// The field of a [`FieldKey`] that stands for every field of its resource: the resource was
/// created, replaced or removed as a whole.
pub const ANY_FIELD: &str = "*";

impl FieldKey {
    pub fn new(at: &ResourceRef, field: impl Into<FieldId>) -> Self {
        Self {
            resource: at.id_string(),
            field: field.into(),
        }
    }

    /// The document the resource lives in.
    pub fn doc(&self) -> &str {
        doc_of(&self.resource)
    }
}

/// The document a resource written as [`ResourceRef::id_string`] lives in, and its item: the
/// store's own rule ([`tilo_resource_store::doc_of`]).
pub use tilo_resource_store::{doc_of, item_of};

/// The items of a collection, in order: what [`Store::listing`] hands out, shared, so a view
/// reads a collection's length or one item without copying its items.
///
/// Item ids are shared too: what a view read of a listing (the item at an index) is kept to
/// compare with the listing after a change, which costs a count, not a copy.
///
/// A store may hand out the items it holds ([`Listing::from_items`]) or a listing it reads
/// page by page as items are asked for ([`Listing::paged`]): a view that shows the first rows
/// of 100,000 items then reads those rows' page, not the 100,000.
#[derive(Clone, Debug, Default)]
pub struct Listing {
    /// The items, when held.
    held: Vec<Rc<str>>,
    /// Where the items are read from instead, when paged.
    paged: Option<Rc<dyn PagedItems>>,
}

/// Items a store reads as they are asked for: a listing as it was when handed out, which a
/// later change does not alter.
pub trait PagedItems: std::fmt::Debug {
    /// How many items the listing has. A listing that keeps checking its items as it reads
    /// them may know only that this is not the whole of it yet: a count taken before it read
    /// the rest is the most it can have ([`Self::len_is_exact`]).
    fn len(&self) -> usize;

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Whether [`Self::len`] is the listing's length, not a count that may yet come down. A
    /// listing that checks its items one by one as it reads does not know its length until it
    /// has read them all: what shows its length before then says it is up to that many.
    fn len_is_exact(&self) -> bool {
        true
    }

    /// Whether the store answered what [`Self::len`] reads: [`NOT_ANSWERED`] while its answer
    /// is on its way, where [`Self::len`] would read a listing still being answered as one that
    /// holds less, or nothing.
    ///
    /// # Errors
    ///
    /// [`NOT_ANSWERED`], or why the store could not be read.
    fn answered(&self) -> Result<(), String> {
        Ok(())
    }

    /// The item at `index`, `None` past the end.
    fn get(&self, index: usize) -> Option<Rc<str>>;

    /// Where the item `id` is, found by what orders it (a page or two), not by reading the
    /// items one by one: `Some(None)` when it is not in the listing, `None` when this listing
    /// cannot say so.
    fn position(&self, id: &str) -> Option<Option<usize>> {
        let _ = id;
        None
    }

    /// Whether the listing holds the item `id`: `None` when it cannot say. A listing that
    /// checks its items one by one as it reads them answers from the item's own entries, never
    /// by reading the entries before it, so what it holds costs the item, not the listing
    /// ([`Self::position`], which counts the items before it).
    fn holds(&self, id: &str) -> Option<bool> {
        self.position(id).map(|at| at.is_some())
    }
}

impl PartialEq for Listing {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().eq(other.iter())
    }
}

impl Eq for Listing {}

impl Listing {
    pub fn from_ids(ids: impl IntoIterator<Item = ItemId>) -> Self {
        Self::from_items(ids.into_iter().map(Rc::from).collect())
    }

    /// A listing of the items `items`, held.
    pub fn from_items(items: Vec<Rc<str>>) -> Self {
        Self {
            held: items,
            paged: None,
        }
    }

    /// A listing read page by page from `items`.
    pub fn paged(items: Rc<dyn PagedItems>) -> Self {
        Self {
            held: Vec::new(),
            paged: Some(items),
        }
    }

    pub fn len(&self) -> usize {
        self.paged
            .as_ref()
            .map_or(self.held.len(), |paged| paged.len())
    }

    /// Whether every place before [`Self::len`] answers [`Self::get`]: a frozen listing counts
    /// places it cannot show.
    pub fn serves_all(&self) -> bool {
        self.count() == self.len()
    }

    /// Whether [`Self::len`] is the listing's length. A paged listing that checks its items as
    /// it reads them knows only how many it can have at most until it has read them all:
    /// showing that as the length says it is up to that many.
    pub fn len_is_exact(&self) -> bool {
        self.paged.as_ref().is_none_or(|paged| paged.len_is_exact())
    }

    /// Whether the store answered what [`Self::len`] reads ([`PagedItems::answered`]).
    ///
    /// # Errors
    ///
    /// [`NOT_ANSWERED`] while its answer is on its way.
    pub fn answered(&self) -> Result<(), String> {
        self.paged.as_ref().map_or(Ok(()), |paged| paged.answered())
    }

    /// The items it holds: [`Self::len`] where that is its length, a listing that checks its
    /// items as it reads them read to its end, which is what saying how many it holds costs.
    /// [`Self::len`] is the length the store knows without reading it; this is the count.
    pub fn count(&self) -> usize {
        if self.len_is_exact() {
            return self.len();
        }
        self.iter().count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn get(&self, index: usize) -> Option<Rc<str>> {
        match &self.paged {
            Some(paged) => paged.get(index),
            None => self.held.get(index).cloned(),
        }
    }

    pub fn first(&self) -> Option<Rc<str>> {
        self.get(0)
    }

    pub fn last(&self) -> Option<Rc<str>> {
        self.len().checked_sub(1).and_then(|last| self.get(last))
    }

    /// Where the item `id` is: `Some(None)` when it is not in the listing. A listing read page by
    /// page finds it by what orders it, reading a page or two; one that cannot gives `None`
    /// rather than read its pages one by one.
    pub fn position(&self, id: &str) -> Option<Option<usize>> {
        match &self.paged {
            Some(paged) => paged.position(id),
            None => Some(self.held.iter().position(|held| &**held == id)),
        }
    }

    /// Whether the listing holds the item `id`, `None` when it cannot say: [`Self::position`]
    /// where the listing answers that without reading the items before it, as a listing that
    /// checks its items one by one as it reads them does.
    pub fn holds(&self, id: &str) -> Option<bool> {
        match &self.paged {
            Some(paged) => paged.holds(id),
            None => Some(self.held.iter().any(|held| &**held == id)),
        }
    }

    /// The items in order, each read as it is reached.
    pub fn iter(&self) -> impl Iterator<Item = Rc<str>> + '_ {
        (0..self.len()).map_while(|index| self.get(index))
    }

    /// The items, held: read whole when paged.
    pub fn items(&self) -> Vec<Rc<str>> {
        match &self.paged {
            Some(_) => self.iter().collect(),
            None => self.held.clone(),
        }
    }

    /// The items to change in place: read whole, and held from then on, when paged.
    pub fn items_mut(&mut self) -> &mut Vec<Rc<str>> {
        if self.paged.is_some() {
            self.held = self.iter().collect();
            self.paged = None;
        }
        &mut self.held
    }

    /// The item ids, as owned text.
    pub fn ids(&self) -> Vec<ItemId> {
        self.iter().map(|id| id.to_string()).collect()
    }
}

/// One step of a change to a collection's items, at an index of the listing as the steps
/// before it left it. A move is a removal and an insertion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Splice {
    Insert {
        at: usize,
        item: ItemId,
    },
    /// `item` is the one that was at `at`: a reader checks it before applying the step.
    Remove {
        at: usize,
        item: ItemId,
    },
}

impl Splice {
    /// The item the step puts in or takes out.
    #[must_use]
    pub fn item(&self) -> &str {
        match self {
            Self::Insert { item, .. } | Self::Remove { item, .. } => item,
        }
    }
}

/// Where an item stands in a listing, with the item.
pub type Place<'a> = (usize, &'a str);

/// Where an item both listings hold stood and where it stands, with the item.
pub type Stayed<'a> = (usize, usize, &'a str);

/// The steps from `before` to `after`, two listings of one query (a filtered or sorted view of a
/// collection), when only the items `moved` came, went or moved between them and the others
/// kept their order: each is found where it was and where it is ([`Listing::position`]), so the
/// steps cost the items that changed, not the listing's length. The removals come first, from
/// the last, then the insertions in order; an item that stays takes no step of its own — its
/// place follows the items that came and went, and only one that comes to stand among other
/// items than it did is taken out and put back. `None` when a listing cannot say where an item
/// is.
#[must_use]
pub fn moved_steps<'a>(
    before: &Listing,
    after: &Listing,
    moved: impl IntoIterator<Item = &'a str>,
) -> Option<Vec<Splice>> {
    let mut gone: Vec<Place<'_>> = Vec::new();
    let mut come: Vec<Place<'_>> = Vec::new();
    let mut both: Vec<Stayed<'_>> = Vec::new();
    for id in moved {
        match (before.position(id)?, after.position(id)?) {
            (Some(was), Some(now)) => both.push((was, now, id)),
            (was, now) => {
                gone.extend(was.map(|at| (at, id)));
                come.extend(now.map(|at| (at, id)));
            }
        }
    }
    Some(moved_splices(
        before.len(),
        after.len(),
        &gone,
        &come,
        &both,
    ))
}

/// The steps from one listing to another for the items a change touched: `both` holds where
/// each item both listings hold stood and where it stands, `gone` those only the first holds
/// and `come` those only the second. The removals come from the last, then the insertions in
/// order; an item that stays takes no step of its own — its place follows the items that came
/// and went, and only one that comes to stand among others than it did is taken out and put
/// back.
#[must_use]
pub fn moved_splices<'a>(
    before: usize,
    after: usize,
    gone: &[Place<'a>],
    come: &[Place<'a>],
    both: &[Stayed<'a>],
) -> Vec<Splice> {
    // The longest run of the items both listings hold that already stands in its order: those
    // are the items the ones that came and went settle around, and the rest came to stand
    // among others than they did, so each is taken out and put back.
    let kept = in_order(both);
    let moved_one = |at: usize| !kept.get(at).copied().unwrap_or(true);
    let mut moving: Vec<Stayed<'_>> = both
        .iter()
        .enumerate()
        .filter(|&(at, _)| moved_one(at))
        .map(|(_, &(was, now, id))| (was, now, id))
        .collect();
    let (mut removed, mut added) = with_spliced(gone, come, &moving);
    let placed = settling(before, both, &removed, &added).is_some_and(|(len, items)| {
        len == after
            && (!kept.contains(&true) || {
                let mut first_at = std::collections::HashMap::with_capacity(items.len());
                for (at, id) in items {
                    first_at.entry(id).or_insert(at);
                }
                both.iter()
                    .enumerate()
                    .filter(|&(at, _)| !moved_one(at))
                    .all(|(_, &(_, now, id))| first_at.get(id).copied() == Some(now))
            })
    });
    if !placed {
        // The items do not keep an order that settles them: each of the ones both hold is
        // taken out and put back, in its place.
        moving = both.to_vec();
        (removed, added) = with_spliced(gone, come, &moving);
    }
    let mut out = Vec::with_capacity(removed.len().saturating_add(added.len()));
    out.extend(removed.into_iter().map(|(at, id)| Splice::Remove {
        at,
        item: id.to_owned(),
    }));
    out.extend(added.into_iter().map(|(at, id)| Splice::Insert {
        at,
        item: id.to_owned(),
    }));
    out
}

/// The steps of `before` for `gone` and of `after` for `come`, with the items `spliced` taken out
/// of the one and put back into the other: the removals from the last, then the insertions in
/// order, as a reader applies them.
fn with_spliced<'a>(
    gone: &[Place<'a>],
    come: &[Place<'a>],
    spliced: &[Stayed<'a>],
) -> (Vec<Place<'a>>, Vec<Place<'a>>) {
    let mut gone = gone.to_vec();
    let mut come = come.to_vec();
    for &(was, now, id) in spliced {
        gone.push((was, id));
        come.push((now, id));
    }
    gone.sort_unstable_by(|a, b| b.cmp(a));
    come.sort_unstable();
    (gone, come)
}

/// Which of the items both listings hold are already in the order they stand in each, the
/// longest such run: an item of it only shifts with the items that came and went.
fn in_order(both: &[Stayed<'_>]) -> Vec<bool> {
    // The items in the order `before` holds them, by their place in `after`: the longest run of
    // places that grows is the longest run of items that keeps its order.
    let mut places: Vec<(usize, usize, usize)> = both
        .iter()
        .enumerate()
        .map(|(at, &(was, now, _))| (was, now, at))
        .collect();
    places.sort_unstable_by_key(|&(was, ..)| was);
    let now_at = |place: usize| places.get(place).map_or(usize::MAX, |&(_, now, _)| now);
    let mut runs: Vec<usize> = Vec::new();
    let mut from: Vec<Option<usize>> = Vec::with_capacity(places.len());
    for (place, &(_, now, _)) in places.iter().enumerate() {
        let width = runs.partition_point(|&run| now_at(run) < now);
        from.push(
            width
                .checked_sub(1)
                .and_then(|short| runs.get(short).copied()),
        );
        match runs.get_mut(width) {
            Some(run) => *run = place,
            None => runs.push(place),
        }
    }
    let mut kept = vec![false; both.len()];
    let mut walk = runs.last().copied();
    while let Some(place) = walk {
        if let Some(&(.., at)) = places.get(place)
            && let Some(slot) = kept.get_mut(at)
        {
            *slot = true;
        }
        walk = from.get(place).copied().flatten();
    }
    kept
}

struct ClaimedRanges(Vec<(usize, usize)>, usize);

impl ClaimedRanges {
    fn claim(&mut self, rank: usize) -> Option<usize> {
        if rank >= self.1 {
            return None;
        }
        self.1 = self.1.saturating_sub(1);
        if let Some(top) = self.0.last_mut()
            && top.0 == rank
        {
            let idx = top.1;
            let next = idx.saturating_add(1);
            top.1 = next;
            if let Some(prev) = self.0.len().checked_sub(2)
                && self.0.get(prev).is_some_and(|b| b.0 == next)
            {
                let lo = self.0.pop().map_or(rank, |(l, _)| l);
                if let Some(below) = self.0.last_mut() {
                    below.0 = lo;
                }
            }
            return Some(idx);
        }
        let next = rank.saturating_add(1);
        match self.0.last_mut() {
            Some(top) if top.0 == next => top.0 = rank,
            _ => self.0.push((rank, next)),
        }
        Some(rank)
    }
}

fn settling<'a>(
    len: usize,
    both: &[Stayed<'a>],
    gone: &[Place<'a>],
    come: &[Place<'a>],
) -> Option<(usize, Vec<(usize, &'a str)>)> {
    let mut initial: Vec<(usize, usize, &'a str)> = both
        .iter()
        .enumerate()
        .filter_map(|(o, &(was, _, id))| (was < len).then_some((was, o, id)))
        .collect();
    initial.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    initial.dedup_by_key(|x| x.0);
    let mut removed = ClaimedRanges(Vec::with_capacity(gone.len()), len);
    for &(at, _) in gone {
        let _ = removed.claim(at);
    }
    let len_after_remove = removed.1;
    removed.0.reverse();
    let (mut surviving, mut idx, mut shift) = (Vec::with_capacity(initial.len()), 0usize, 0usize);
    for (was, _, id) in initial {
        while let Some(&(lo, hi)) = removed.0.get(idx)
            && hi <= was
        {
            shift = shift.saturating_add(hi.saturating_sub(lo));
            idx = idx.saturating_add(1);
        }
        if removed.0.get(idx).is_none_or(|&(lo, _)| lo > was) {
            surviving.push((was.saturating_sub(shift), id));
        }
    }
    let final_len = len_after_remove.checked_add(come.len())?;
    if come.is_empty() {
        return Some((final_len, surviving));
    }
    let mut inserted = ClaimedRanges(Vec::with_capacity(come.len()), final_len);
    let mut items = Vec::with_capacity(surviving.len().saturating_add(come.len()));
    for (offset, &(at, id)) in come.iter().enumerate().rev() {
        if let Some(pos) = inserted.claim(at.min(len_after_remove.saturating_add(offset))) {
            items.push((pos, id));
        }
    }
    inserted.0.reverse();
    let (mut idx, mut shift) = (0usize, 0usize);
    for (pos, id) in surviving {
        while let Some(&(lo, hi)) = inserted.0.get(idx)
            && lo <= pos.saturating_add(shift)
        {
            shift = shift.saturating_add(hi.saturating_sub(lo));
            idx = idx.saturating_add(1);
        }
        items.push((pos.saturating_add(shift), id));
    }
    items.sort_unstable_by_key(|&(pos, _)| pos);
    Some((final_len, items))
}

/// How a collection's listing changed: the steps, in order, from the listing as the store held
/// it before the change to the listing after it.
///
/// A reader that keeps something per item (the rows of a list, the published children of a
/// resource) applies the steps instead of comparing every item. It checks them as it goes (a
/// removal names the item it removes, an insertion must not find its item already there) and
/// its length against the listing's at the end, and rebuilds from the listing when they do not
/// fit: what it holds was not the listing the steps start from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListingChange {
    /// The collection: its resource and field.
    pub key: FieldKey,
    pub splices: Vec<Splice>,
}

/// Which fields of which document changed. An empty field list means "unknown: every field of
/// every resource of the document may have changed".
///
/// A collection whose items changed is named in `fields` like any field and in `collections`;
/// when the store could say how, `listings` holds the steps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeSummary {
    pub doc: DocId,
    pub fields: Vec<FieldKey>,
    /// The fields of `fields` whose items changed: items joined the collection, left it, or
    /// moved in it. When the store cannot say which ([`Self::unsaid`]), a reader that keeps
    /// something per item reads every resource's again, as one it does not know of may have.
    pub collections: Vec<FieldKey>,
    pub listings: Vec<ListingChange>,
    /// Who made the change, when the store knows: the person whose action it was, as the
    /// change's invoker. `None` for a change read from the record, whose author is not told
    /// per document. A reader showing a live query tells the person's own changes from
    /// others' by it ([`crate::live::Live::absorb`]).
    pub by: Option<Actor>,
}

impl ChangeSummary {
    /// Every field of `doc` may have changed.
    pub fn whole(doc: impl Into<DocId>) -> Self {
        Self {
            doc: doc.into(),
            fields: Vec::new(),
            collections: Vec::new(),
            listings: Vec::new(),
            by: None,
        }
    }

    /// The steps that changed the collection `key`, when the store could say.
    pub fn listing(&self, key: &FieldKey) -> Option<&[Splice]> {
        self.listings
            .iter()
            .find(|change| change.key == *key)
            .map(|change| change.splices.as_slice())
    }

    /// Whether a collection's items changed and the store cannot say how: which items joined,
    /// left or moved is unknown, so a reader that keeps something per item reads every
    /// resource's again.
    pub fn unsaid(&self, key: &FieldKey) -> bool {
        self.collections.contains(key) && self.listing(key).is_none()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SubId(pub u64);

/// An outside effect waiting to be settled.
#[derive(Clone, Debug, PartialEq)]
pub struct EffectEntry {
    pub doc: DocId,
    pub id: String,
    /// The app whose package queued the effect, as the writer stamped it: what carry-out checks
    /// holds the capability's grant.
    pub app: String,
    pub capability: String,
    pub payload: Json,
    /// Held back until this moment, ISO-8601 UTC text, when the action said
    /// (`outside(capability, payload, at: ...)`); `None` carries out as soon as it is read.
    pub held_until: Option<String>,
    pub state: EffectState,
}

/// Where an outside effect that is not settled yet is on its way out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum EffectState {
    /// Queued: nothing was tried yet.
    #[default]
    Queued,
    /// Being handed to the service by the process whose token `by` is. It is marked so before
    /// it is handed over, so one whose process stopped meanwhile reads as outcome unknown and
    /// is never handed over twice.
    Sending { by: String },
    /// Handed over by the process whose token `by` is, and waiting on the service's answer: it
    /// is not handed over again, only asked what became of it, until it settles or the process
    /// that asked stops. One whose process stopped is outcome unknown, as it is for an entry
    /// that was being handed over.
    Awaiting { by: String },
    /// The service could not be reached, for `reason`: it waits to go online.
    Waiting { reason: String },
}

/// How an outside effect ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Settled {
    /// The service took it.
    Done,
    /// The service took it, and said something of it the person should read: why.
    DoneWith(String),
    /// The service refused it, for this reason.
    Rejected(String),
    /// The process handing it over stopped before the service answered: whether it went is
    /// not known, and it is not tried again.
    Unknown,
    /// A person took it back before it was carried out: it never went, and its reason says so.
    Withdrawn(String),
}

impl Settled {
    /// The outcome as the record keeps it: `done`, `rejected`, `unknown` or `withdrawn`.
    #[must_use]
    pub const fn word(&self) -> &'static str {
        match self {
            Self::Done | Self::DoneWith(_) => "done",
            Self::Rejected(_) => "rejected",
            Self::Unknown => "unknown",
            Self::Withdrawn(_) => "withdrawn",
        }
    }

    /// Why, when the service said, or why it was taken back.
    #[must_use]
    pub fn reason(&self) -> &str {
        match self {
            Self::Rejected(reason) | Self::Withdrawn(reason) | Self::DoneWith(reason) => reason,
            Self::Done | Self::Unknown => "",
        }
    }
}

/// This device's own changes of one record that no other device keeping the workspace has taken
/// in yet, and those the workspace refused for good, each by its hash in hex: what `reach(r)`
/// reads ([`Store::reach`]). Any other change of the record has reached another device, or came
/// from one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecordReach {
    pub pending: Vec<String>,
    pub refused: Vec<String>,
}

impl RecordReach {
    /// Where changes named `changes` stand together, as `reach(r)` says it: `refused` when the
    /// workspace refused one, else `pending` when one has not reached another device yet (or is
    /// not committed yet, which names no change), else `reached`.
    #[must_use]
    pub fn state_of<'a>(&self, changes: impl IntoIterator<Item = &'a str>) -> &'static str {
        let mut pending = false;
        for change in changes {
            if self.refused.iter().any(|refused| refused == change) {
                return "refused";
            }
            pending |= change.is_empty() || self.pending.iter().any(|waiting| waiting == change);
        }
        if pending { "pending" } else { "reached" }
    }

    /// Where the whole record stands: `pending` while any change of it is, else `refused` when
    /// one was, else `reached`.
    #[must_use]
    pub fn state(&self) -> &'static str {
        if !self.pending.is_empty() {
            "pending"
        } else if !self.refused.is_empty() {
            "refused"
        } else {
            "reached"
        }
    }
}

/// How the outside effect a resource's actions queued last stands, as `delivery(r)` reads it:
/// `waiting`, `held`, `sending`, `sent`, `rejected`, `withdrawn` or `unknown`, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeliveryState {
    pub state: String,
    pub reason: String,
}

impl DeliveryState {
    /// How an entry stands: settled with `settled`'s outcome word and reason, else by `state`.
    /// An entry not settled that is held back until a moment still reads `held`.
    #[must_use]
    pub fn of(state: &EffectState, settled: Option<(&str, &str)>) -> Self {
        Self::of_entry(state, settled, None)
    }

    /// As [`Self::of`], for an entry held back until `held_until`: while the clock has not
    /// reached it, it reads `held`, and the moment says when.
    #[must_use]
    pub fn of_entry(
        state: &EffectState,
        settled: Option<(&str, &str)>,
        held_until: Option<&str>,
    ) -> Self {
        let (state, reason) = match settled {
            // What a service said of an effect it took stays beside it: a message that left
            // with no copy in Sent reads sent, and says so.
            Some(("done", reason)) => ("sent", reason),
            Some(("unknown", _)) => ("unknown", ""),
            Some(("withdrawn", reason)) => ("withdrawn", reason),
            Some((_, reason)) => ("rejected", reason),
            None => match (state, held_until) {
                (EffectState::Queued, Some(at)) => ("held", at),
                (EffectState::Queued, None) => ("waiting", ""),
                (EffectState::Sending { .. } | EffectState::Awaiting { .. }, _) => ("sending", ""),
                (EffectState::Waiting { reason }, _) => ("waiting", reason.as_str()),
            },
        };
        Self {
            state: state.to_owned(),
            reason: reason.to_owned(),
        }
    }
}

/// What a change made of a key: it wrote a record under it, it removed or re-keyed the record the
/// store's index answers, or it wrote nothing of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyIn {
    /// The record this change wrote under the key.
    Found(ResourceRef),
    /// This change removed or re-keyed the record the index holds under the key: the key answers
    /// none, whatever the index still says.
    Gone,
    /// This change wrote nothing of the key: the store's index answers it.
    Unknown,
}

pub trait Store {
    /// What the store has read so far, counted: work that does not depend on the machine or
    /// its load, which a profile charges to the unit that read it. A store that counts none
    /// reads 0.
    fn reads(&self) -> crate::cost::Reads {
        crate::cost::Reads::default()
    }

    /// Whether the store has read the whole workspace: until it has, the items it lists are the
    /// part it has read, and a count of them is not the workspace's ([`crate::colls`]'
    /// `counted`). A store given everything it holds is.
    fn settled(&self) -> bool {
        true
    }

    /// A fresh id, unique across replicas and restarts.
    fn fresh_id(&mut self, prefix: &str) -> String;

    /// Create a document and commit it as one change.
    ///
    /// # Errors
    ///
    /// A [`StoreError`] when the document cannot be created.
    fn create(&mut self, record: &NewResource) -> Result<ResourceRef, StoreError>;

    /// Create a document under the id `id` and commit it as one change: a package's per-workspace
    /// root, `root-<type id>`, which code names as `root T` or by the root's name.
    ///
    /// # Errors
    ///
    /// A [`StoreError`] when the document exists or cannot be created.
    fn create_with_id(
        &mut self,
        record: &NewResource,
        id: &str,
    ) -> Result<ResourceRef, StoreError> {
        let _ = (record, id);
        Err(StoreError::Invalid(
            "this store makes documents under ids of its own".into(),
        ))
    }

    /// Create the document `id` inside the open transaction `txn`: what the action makes of it
    /// is the action's own change, committed with the rest of what it wrote and taken back with
    /// it when it fails. It is what `notify` writes ([`crate::notify`]): the notice is part of
    /// the change that told the person, not a change of its own.
    ///
    /// # Errors
    ///
    /// `Invalid` when the document exists or the store makes no document inside a transaction.
    fn create_in(
        &mut self,
        txn: Txn,
        record: &NewResource,
        id: &str,
    ) -> Result<ResourceRef, StoreError> {
        let _ = (txn, record, id);
        Err(StoreError::Invalid(
            "this store makes no document inside a transaction".into(),
        ))
    }

    /// Note in the open transaction `txn` that the migration `migration` (its action id) has
    /// nothing to do on the resource `doc`, which this version is making: a migration upgrades what
    /// an earlier version wrote, never what the version that declares it makes. A store that keeps
    /// no marks of migrations has nothing to write.
    ///
    /// # Errors
    ///
    /// A [`StoreError`] when the mark cannot be written.
    fn mark_migrated_in(&mut self, txn: Txn, doc: &str, migration: &str) -> Result<(), StoreError> {
        let _ = (txn, doc, migration);
        Ok(())
    }

    /// Note in the open transaction `txn` that the resource `at`, made in it, is made for the
    /// person `person`: a migration carrying an item a native app kept makes its record as the
    /// person who wrote that item there, so a type read by its author only is read by them. A
    /// store that keeps no authors has nothing to note.
    ///
    /// # Errors
    ///
    /// A [`StoreError`] when it cannot be noted.
    fn made_for(&mut self, txn: Txn, at: &ResourceRef, person: &str) -> Result<(), StoreError> {
        let _ = (txn, at, person);
        Ok(())
    }

    /// The type id stored at this resource.
    ///
    /// # Errors
    ///
    /// `NotFound` when the document or item does not exist.
    fn type_of(&self, at: &ResourceRef) -> Result<TypeId, StoreError>;

    /// Where the item `at` is: the resource whose collection holds it, and the collection's
    /// field. `None` for a document, which no collection holds.
    ///
    /// # Errors
    ///
    /// `NotFound` when the document or item does not exist.
    fn container(&self, at: &ResourceRef) -> Result<Option<(ResourceRef, FieldId)>, StoreError>;
    /// How a reference in rich text reads for the person this store holds resources for: a
    /// resource they hold by what it is called now, one they cannot read as only being there.
    /// A store that cannot tell what its reader holds reads every resource as not shared: a
    /// reference never grants a read.
    fn reading(&self, reference: &crate::rich::Reference) -> crate::rich::Reading {
        if reference.as_member().is_some() {
            crate::rich::Reading::AsWritten
        } else {
            crate::rich::Reading::Unshared
        }
    }

    /// Open a transaction. Documents join it when first mutated.
    ///
    /// # Errors
    ///
    /// A [`StoreError`] when none can be opened.
    fn begin(&mut self) -> Result<Txn, StoreError>;

    /// Apply one mutation inside `txn`.
    ///
    /// # Errors
    ///
    /// `Invalid` for a mutation the field cannot take; `NotFound` for a missing target.
    fn apply(&mut self, txn: Txn, at: &ResourceRef, m: &Mutation) -> Result<Applied, StoreError>;

    /// Commit one change per touched document, each carrying `note`.
    ///
    /// # Errors
    ///
    /// A [`StoreError`] when a document cannot take the change.
    fn commit(&mut self, txn: Txn, note: &ChangeNote) -> Result<(), StoreError>;

    /// Discard everything the transaction did.
    fn rollback(&mut self, txn: Txn);

    /// A run began: from its first change to its end, everything it writes belongs to `run`,
    /// and a run that fails anywhere takes all of it back out ([`Store::abort_run`]). The
    /// changes of one run are kept apart from what is published, so a store that hands what it
    /// commits straight on keeps them until the run ends.
    fn begin_run(&mut self, run: &str) {
        let _ = run;
    }

    /// The run `run` ended: what it wrote stays, and is published as the one action it is.
    ///
    /// # Errors
    ///
    /// A [`StoreError`] when the store refuses what the run wrote: the caller answers the run as
    /// failed rather than as a success whose writes were dropped.
    fn end_run(&mut self, run: &str) -> Result<(), StoreError> {
        let _ = run;
        Ok(())
    }

    /// The run `run` failed somewhere: take everything it wrote back out, in every document it
    /// touched, so nothing of it is published and nothing of it stays.
    fn abort_run(&mut self, run: &str) {
        let _ = run;
    }

    /// The run `run` was a rehearsal: take everything it wrote back out, including what the
    /// calls it made wrote after they finished. A caller that fails after a call it waited on
    /// answered keeps that call's writes ([`Store::abort_run`]); a rehearsal keeps none of them,
    /// because it ran ahead only to learn what the run would tell and tells no one.
    fn discard_run(&mut self, run: &str) {
        self.abort_run(run);
    }

    /// Read a field. Sees the transaction's own uncommitted changes.
    ///
    /// # Errors
    ///
    /// `NotFound` for a missing target; `Invalid` when the stored shape does not fit the kind.
    fn read(&self, at: &ResourceRef, field: &FieldSpec) -> Result<FieldValue, StoreError>;

    /// The field `read` names of `at`, as a predicate compares it: a rich text field as the
    /// text it is written as, which is what search finds it by (search.md §2), and every other
    /// field as [`lit_of`] reads it.
    ///
    /// # Errors
    ///
    /// As [`Self::read`] and [`lit_of`].
    fn field_lit(&self, at: &ResourceRef, read: &FieldRead) -> Result<Lit, StoreError> {
        field_lit_of(read, self.read(at, &read.spec)?)
    }

    /// The types every loaded package declares, as the runtime loads and reloads them: the
    /// fields a record has, which a store that reads a record's links by its type finds in
    /// them. A store that keeps an index is told them when its schema is registered.
    fn loaded_types(&mut self, types: &[Rc<TypeInfo>]) {
        let _ = types;
    }

    /// The package a runtime loads or reloads, as its metadata declares it: the kinds a store
    /// that keeps resources by their kind stores its resources as, and the enums, actions and
    /// scenarios a store that judges a change against them reads. A store that keeps its schema
    /// elsewhere has nothing to take in here.
    fn declare_package(&mut self, meta: &crate::meta::Meta) {
        let _ = meta;
    }

    /// The items of the collection `field` of `at`, in order, shared: a view reads the length
    /// or one item of a large collection through this without copying the others. A store that
    /// keeps what it read hands out what it keeps.
    ///
    /// # Errors
    ///
    /// As [`Store::read`], and `Invalid` for a field that is not a collection.
    fn listing(&self, at: &ResourceRef, field: &FieldSpec) -> Result<Rc<Listing>, StoreError> {
        match self.read(at, field)? {
            FieldValue::Items(items) => Ok(Rc::new(Listing::from_ids(items))),
            other => Err(StoreError::Invalid(format!(
                "field {} is not a collection: {other:?}",
                field.id
            ))),
        }
    }

    /// The items of the collection `field` of `at` under the item `node` (above it, for
    /// `down` false) by the reference field `parent`, those under it in the order the
    /// collection keeps them and those above it from the nearest, each with the type it is.
    /// `None` when the store cannot follow that field, and the caller's own walk runs instead.
    ///
    /// # Errors
    ///
    /// As [`Store::read`].
    fn relatives(
        &self,
        _at: &ResourceRef,
        _field: &FieldId,
        _parent: &FieldId,
        _node: &ResourceRef,
        _down: bool,
    ) -> Result<Option<Vec<(ItemId, TypeId)>>, StoreError> {
        Ok(None)
    }

    /// The texts the items of the collection `field` of `at` (of the type `item`) that `pred`
    /// holds of (all of them for `None`) hold in their field `of`, each once: every member of a
    /// set of texts, and a text field's text. A store with an index answers it from the count it
    /// keeps of each value, without reading an item; this one reads every item.
    ///
    /// # Errors
    ///
    /// As [`Store::listing_query`], and as reading `of`.
    fn values(
        &self,
        at: &ResourceRef,
        field: &FieldSpec,
        item: &TypeId,
        pred: Option<&Pred>,
        of: &FieldSpec,
    ) -> Result<Vec<String>, StoreError> {
        read_values(self, at, field, item, pred, of)
    }

    /// The items of the collection `field` of `at` (whose items are of the type `item`) that
    /// `pred` holds of, in order, shared. A store that keeps what it read keeps this too, and
    /// brings it up to date as the items change rather than evaluating every item again.
    ///
    /// # Errors
    ///
    /// As [`Store::listing`], and as reading a field `pred` reads.
    fn listing_where(
        &self,
        at: &ResourceRef,
        field: &FieldSpec,
        item: &TypeId,
        pred: &Pred,
    ) -> Result<Rc<Listing>, StoreError> {
        let all = self.listing(at, field)?;
        let mut items = Vec::new();
        for id in all.iter() {
            let target = at.item(&id, item.clone());
            let holds = pred.eval(&mut |read: &FieldRead| self.field_lit(&target, read))?;
            if holds {
                items.push(id);
            }
        }
        Ok(Rc::new(Listing::from_items(items)))
    }

    /// The items of the collection `field` of `at` (of the type `item`) that `pred` holds of,
    /// all of them when it is `None`, in the order `order` (the collection's when `None`),
    /// shared. A store with an index answers both from it.
    ///
    /// # Errors
    ///
    /// As [`Store::listing_where`], and as reading the field `order` is by.
    fn listing_query(
        &self,
        at: &ResourceRef,
        field: &FieldSpec,
        item: &TypeId,
        pred: Option<&Pred>,
        order: Option<&crate::query::Order>,
    ) -> Result<Rc<Listing>, StoreError> {
        let base = match pred {
            Some(pred) => self.listing_where(at, field, item, pred)?,
            None => self.listing(at, field)?,
        };
        let Some(order) = order else {
            return Ok(base);
        };
        let levels = order.levels();
        let mut keyed = Vec::with_capacity(base.len());
        for id in base.iter() {
            let target = at.item(&id, item.clone());
            let mut keys = Vec::with_capacity(levels.len());
            for level in &levels {
                let value = match Reflected::of(&level.field) {
                    Some(Reflected::Changed(changed)) => self
                        .field_changed(&target, &changed)?
                        .map_or(Lit::Absent, |version| Lit::Time(version.at)),
                    Some(end) => self
                        .version_end(&target, end == Reflected::Updated)?
                        .map_or(Lit::Absent, |v| Lit::Time(v.at)),
                    None => lit_of(
                        &level.field,
                        self.read(
                            &target,
                            &FieldSpec {
                                id: level.field.clone(),
                                kind: level.kind,
                            },
                        )?,
                        &Lit::Absent,
                    )?,
                };
                keys.push(value);
            }
            keyed.push((keys, id));
        }
        keyed.sort_by(|(a, _), (b, _)| ordered_cmp(order, a, b));
        Ok(Rc::new(Listing::from_items(
            keyed.into_iter().map(|(_, id)| id).collect(),
        )))
    }

    /// The resources of the type `ty` anywhere in the store that `pred` holds of, in the order
    /// `order`: a query that looks inside no one resource (search.md, "A query"). A store
    /// with an index answers it from the index's columns of the type; this one has none.
    ///
    /// # Errors
    ///
    /// A store that cannot answer it.
    fn select(
        &self,
        ty: &TypeId,
        pred: &Pred,
        order: Option<&crate::query::Order>,
    ) -> Result<Vec<ResourceRef>, StoreError> {
        let _ = (pred, order);
        Err(StoreError::Invalid(format!(
            "this store answers no query of every {ty}; look inside a resource (`in:`)"
        )))
    }

    /// The one resource of the type `ty` anywhere in the store that `pred` holds of and comes
    /// first in `order`, or `None` when `pred` holds of none (any of them for no `order`): the
    /// same query as [`Store::select`], asked for its first answer, which a store with an index
    /// finds from its columns without reading the rest.
    ///
    /// # Errors
    ///
    /// As [`Store::select`].
    fn first(
        &self,
        ty: &TypeId,
        pred: &Pred,
        order: Option<&crate::query::Order>,
    ) -> Result<Option<ResourceRef>, StoreError> {
        Ok(self.select(ty, pred, order)?.into_iter().next())
    }

    /// What the open transaction `txn` made of the key `field` = `value` of `ty`: the record it
    /// wrote under it, that it removed or re-keyed the record the store holds under it, or that
    /// it wrote nothing of it and the store's index answers. A store that keeps no such map
    /// answers [`KeyIn::Unknown`].
    fn key_in(&self, txn: Txn, ty: &TypeId, field: &str, value: &str) -> KeyIn {
        let _ = (txn, ty, field, value);
        KeyIn::Unknown
    }

    /// When what a query that read the clock answers next changes, given the fields it compared
    /// with it ([`ClockField`]): the smallest value among them that lies after now, so the view
    /// wakes at the instant the item holding it comes to count and reads again, and does not run
    /// the clock to find it ([`NextChange`]). A store that cannot tell leaves the answer `Unknown`
    /// and the clock's grain wakes the view instead.
    ///
    /// # Errors
    ///
    /// A store that cannot read what it indexed.
    fn next_clock_change(
        &self,
        ty: &TypeId,
        fields: &[ClockField],
    ) -> Result<NextChange, StoreError> {
        let _ = (ty, fields);
        Ok(NextChange::Unknown)
    }

    /// What links to each of `ats`, in their order, of the type `only` names when it names one:
    /// what a list of rows reads to draw what waits on each, asked once for the page. Those are
    /// what an action made from a resource, what its rich text mentions, and what holds a
    /// reference to it in a field, each once per way, ordered by the way and then by the
    /// resource's id. A store with an index answers it from a reverse list it keeps per
    /// resource, so its cost is what is linked to the resources, not what the workspace holds; a
    /// view reading it is told when it changes ([`LINKS`]).
    ///
    /// # Errors
    ///
    /// A store that cannot answer it.
    fn linked_many(
        &self,
        ats: &[ResourceRef],
        only: Option<&str>,
    ) -> Result<Vec<Vec<Link>>, StoreError> {
        let _ = (ats, only);
        Err(StoreError::Invalid(
            "this store answers no query of what links to a resource".into(),
        ))
    }

    /// What links to the resource `at`, each once per way: [`Self::linked_many`] of the one
    /// resource.
    ///
    /// # Errors
    ///
    /// A store that cannot answer it.
    fn linked(&self, at: &ResourceRef) -> Result<Vec<Link>, StoreError> {
        Ok(self
            .linked_many(std::slice::from_ref(at), None)?
            .pop()
            .unwrap_or_default())
    }

    /// Links to a readable source for a creation filter. Stores with a dedicated
    /// creation index can answer without resolving the source's field schema.
    ///
    /// # Errors
    /// The store cannot answer the lookup.
    fn creation_links(&self, at: &ResourceRef) -> Result<Vec<Link>, StoreError> {
        self.linked(at)
    }

    /// What of the type `ty` links to the resource `at`: [`Self::linked_many`] of the one
    /// resource, of that type alone.
    ///
    /// # Errors
    ///
    /// A store that cannot answer it.
    fn linked_by(&self, at: &ResourceRef, ty: &str) -> Result<Vec<Link>, StoreError> {
        Ok(self
            .linked_many(std::slice::from_ref(at), Some(ty))?
            .pop()
            .unwrap_or_default())
    }

    /// The notes of a document's changes, oldest first.
    ///
    /// # Errors
    ///
    /// `NotFound` for a missing document.
    fn history(&self, doc: &DocId) -> Result<Vec<ChangeNote>, StoreError>;
    /// The versions of the resource `at`, oldest first ([`Version::order`]): each change that
    /// changed it, with who made it, when, and which action (reflection: `created(r)`,
    /// `updated(r)`, `history(r)`). A store reads them from its log, which says where each
    /// change stands causally ([`Version::op`]).
    ///
    /// # Errors
    ///
    /// As [`Store::history`].
    fn versions(&self, at: &ResourceRef) -> Result<Vec<Version>, StoreError>;

    /// The versions of the resource `at` after the one the seen mark `mark` names, else from
    /// its making, the newest `page` of them, oldest first, with how many there are: what a
    /// window's catch-up reads of a record someone changed since the person last looked. A
    /// store with an index reads them from the place the mark names in the resource's log, so
    /// what opening the window costs is the page, not the length of the record's history.
    ///
    /// # Errors
    ///
    /// As [`Store::versions`].
    fn versions_since(
        &self,
        at: &ResourceRef,
        mark: Option<&crate::seen::SeenMark>,
        page: usize,
    ) -> Result<SinceVersions, StoreError> {
        let all = self.versions(at)?;
        let from = mark.map_or(0, |mark| crate::seen::after_mark(&all, mark));
        Ok(SinceVersions::page(&all, from, page))
    }

    /// The first version of the resource `at` (`created(r)`), or its last (`updated(r)`,
    /// `last`). A store with an index keeps both per resource, so a view showing them, or a
    /// list sorted by them, reads no history.
    ///
    /// # Errors
    ///
    /// As [`Store::versions`].
    fn version_end(&self, at: &ResourceRef, last: bool) -> Result<Option<Version>, StoreError> {
        let mut versions = self.versions(at)?;
        Ok(if last {
            versions.pop()
        } else {
            versions.into_iter().next()
        })
    }

    /// What restoring the resource `at` to `version` (a change id [`Version::change`], a
    /// checkpoint's change, or a checkpoint's name) would change: the heads of the documents it
    /// reads, which the restore is refused once any moved, and the resources that differ. It
    /// writes nothing, so a person reads it before they confirm.
    ///
    /// # Errors
    ///
    /// The store did not read the version, or a store that keeps no versions says so.
    fn review_restore(
        &self,
        at: &ResourceRef,
        version: &str,
    ) -> Result<tilo_resource_store::Review, StoreError> {
        let _ = (at, version);
        Err(StoreError::Invalid(
            "this store answers no review of a restore".into(),
        ))
    }

    /// The last version of the resource `at` that changed the field `field` (`changed(r,
    /// .field)`), or the version that made it when none after it changed that field; `None`
    /// while the log of `at` is not at hand, and for a store whose versions name no fields.
    /// A store with an index keeps it per field, so a list groups or sorts by when a field
    /// last changed without reading the history of any row.
    ///
    /// # Errors
    ///
    /// As [`Store::versions`].
    fn field_changed(&self, at: &ResourceRef, field: &str) -> Result<Option<Version>, StoreError> {
        Ok(last_change_of(self.versions(at)?, field))
    }

    /// Every resource of the document `doc` (it and its items) with its versions, oldest
    /// first: what a window's mark counts the unseen changes of.
    ///
    /// # Errors
    ///
    /// As [`Store::versions`].
    fn versions_within(
        &self,
        doc: &DocId,
    ) -> Result<std::collections::BTreeMap<String, Vec<Version>>, StoreError> {
        let root = ResourceRef::root(doc.clone(), String::new());
        Ok(std::iter::once((doc.clone(), self.versions(&root)?)).collect())
    }

    /// The newest version of the resource `at`, else `None`: what a mark of it says. A store
    /// with an index keeps it per resource, so a row's mark reads one field, never the log.
    ///
    /// # Errors
    ///
    /// As [`Store::versions`].
    fn newest(&self, at: &ResourceRef) -> Result<Option<Version>, StoreError> {
        self.version_end(at, true)
    }

    /// The newest version of each resource of the document `doc` (it and its items), of at most
    /// `page` of them, most recent first, and whether it holds more: what a window's mark counts
    /// the unseen changes of, and the order a catch-up lists what changed. A store with an index
    /// answers it a page at a time, so a window of a workspace of any size reads no more than
    /// its page.
    ///
    /// # Errors
    ///
    /// As [`Store::versions_within`].
    fn newest_page(
        &self,
        doc: &DocId,
        page: usize,
    ) -> Result<(Vec<(String, Version)>, bool), StoreError> {
        newest_page_of_log(self, doc, page)
    }

    /// The items of the type `item` that left the collection `field` of `holder`, in the order
    /// they left it, each with the version that removed it: what a list shows struck, until
    /// the person has seen them go.
    ///
    /// A store that keeps only the log answers it from [`Self::versions_within`].
    ///
    /// # Errors
    ///
    /// As [`Store::versions_within`].
    fn removed(
        &self,
        holder: &ResourceRef,
        field: &str,
        item: &TypeId,
    ) -> Result<Vec<(String, Version)>, StoreError> {
        removed_of_log(self, holder, field, item)
    }

    /// Every version the run `run` (its group) made, of every resource, oldest first:
    /// what `changes(of: run)` reads.
    ///
    /// # Errors
    ///
    /// A store that keeps no log says so.
    fn run_changes(&self, run: &str) -> Result<Vec<Version>, StoreError> {
        Err(StoreError::Invalid(format!(
            "this store keeps no log to find the changes of the run {run} in"
        )))
    }

    /// The field `field` of `at` as it was before the change `change` (a [`Version::change`]):
    /// what a bound field changed by someone else shows as its previous value, and what a
    /// removed item's row is named by.
    ///
    /// The cost is the field's, never the record's: one field read in place at the change's
    /// dependencies, whatever the workspace holds beside it. A field of rich text is a document
    /// of its own, read at a fork of those dependencies: the cost of the text.
    ///
    /// # Errors
    ///
    /// `NotFound` for a change the store does not hold; a store that keeps no log says so.
    fn read_before(
        &self,
        at: &ResourceRef,
        field: &FieldSpec,
        change: &str,
    ) -> Result<FieldValue, StoreError> {
        let _ = (at, field);
        Err(StoreError::Invalid(format!(
            "this store keeps no log to read before the change {change} in"
        )))
    }

    /// The field `field` of `at` as it stood at the version the change `change` (a
    /// [`Version::change`]) made: what a reader comparing past states reads. The change is
    /// applied, unlike [`Self::read_before`]'s state before it.
    ///
    /// # Errors
    ///
    /// `NotFound` for a change the store does not hold; a store that keeps no log says so.
    fn read_at(
        &self,
        at: &ResourceRef,
        field: &FieldSpec,
        change: &str,
    ) -> Result<FieldValue, StoreError> {
        let _ = (at, field);
        Err(StoreError::Invalid(format!(
            "this store keeps no log to read the state at the change {change} in"
        )))
    }

    /// What the changes from `first` to `last` (each a [`Version::change`], the same one for a
    /// single change) wrote to each of `fields` of `at`: the field's value just before `first`
    /// and just after `last`, read from the changes themselves, for each field they changed, in
    /// the order of `fields`. A field they left holding what it held is left out. One change
    /// reads what it wrote, and a run of them (the keystrokes of one burst of typing) reads
    /// what the run did as a whole.
    ///
    /// # Errors
    ///
    /// `NotFound` for a change the store does not hold; a store that keeps no log says so.
    fn written(
        &self,
        at: &ResourceRef,
        fields: &[FieldSpec],
        (first, last): (&str, &str),
    ) -> Result<Vec<(FieldId, FieldValue, FieldValue)>, StoreError> {
        let _ = (at, fields, first);
        Err(StoreError::Invalid(format!(
            "this store keeps no log to read what the change {last} wrote"
        )))
    }

    fn subscribe(&mut self, doc: &DocId, f: Box<dyn FnMut(&ChangeSummary)>) -> SubId;
    fn unsubscribe(&mut self, sub: SubId);

    /// Outside effects queued and not yet settled, each with the moment it is held until when
    /// the action held it back.
    fn pending_effects(&self) -> Vec<EffectEntry>;

    /// The earliest moment an unsettled outside effect is held until, ISO-8601 UTC text:
    /// nothing carries it out before then.
    fn next_held_effect(&self) -> Option<String>;

    /// Take back the outside effects queued on `doc` that were not settled yet, settling each
    /// as withdrawn for `reason`, each as a change of its own.
    ///
    /// # Errors
    ///
    /// `NotFound` when the document is gone.
    fn withdraw_effects(
        &mut self,
        doc: &DocId,
        reason: &str,
        note: &ChangeNote,
    ) -> Result<usize, StoreError>;

    /// Record where an entry that is not settled is now (handed over, or waiting to go
    /// online), as one change.
    ///
    /// # Errors
    ///
    /// `NotFound` when the entry is gone.
    fn mark_effect(
        &mut self,
        entry: &EffectEntry,
        state: &EffectState,
        note: &ChangeNote,
    ) -> Result<(), StoreError>;

    /// Mark an entry settled with `outcome`, as one change.
    ///
    /// # Errors
    ///
    /// `NotFound` when the entry is gone.
    fn settle_effect(
        &mut self,
        entry: &EffectEntry,
        outcome: &Settled,
        note: &ChangeNote,
    ) -> Result<(), StoreError>;

    /// How the outside effect each resource's actions queued last stands, by document: what
    /// `delivery(r)` reads.
    fn effect_states(&self) -> Vec<(DocId, DeliveryState)>;

    /// This device's changes of the record `doc` that no other device keeping the workspace has
    /// taken in yet, and those the workspace refused: what `reach(r)` reads. The device's sync
    /// keeps them, and the store asks it; a store on this device alone has no other device to
    /// reach, and answers none.
    fn reach(&self, doc: &DocId) -> RecordReach {
        let _ = doc;
        RecordReach::default()
    }

    /// # Errors
    ///
    /// A [`StoreError`] when the journal cannot be saved.
    fn save_journal(&mut self, run: &RunId, journal: &Journal) -> Result<(), StoreError>;

    /// # Errors
    ///
    /// A [`StoreError`] when the journal cannot be read.
    fn load_journal(&mut self, run: &RunId) -> Result<Option<Journal>, StoreError>;
}

/// [`Store::newest_page`] as a store that keeps only the log answers it: the last version of
/// each resource of the document `doc`, the first `page` of them, most recent first, and
/// whether there are more.
///
/// # Errors
///
/// As [`Store::versions_within`].
pub fn newest_page_of_log(
    store: &(impl Store + ?Sized),
    doc: &DocId,
    page: usize,
) -> Result<(Vec<(String, Version)>, bool), StoreError> {
    let mut more = false;
    let out = store
        .versions_within(doc)?
        .into_iter()
        .filter_map(|(resource, versions)| versions.last().map(|last| (resource, last.clone())))
        .enumerate()
        .filter_map(|(i, at)| {
            if i < page {
                Some(at)
            } else {
                more = true;
                None
            }
        })
        .collect::<Vec<_>>();
    // Most recent first: a log records one second and no finer, so versions of the same second
    // keep the order the document holds them in.
    let mut out = out;
    out.sort_by(|a, b| b.1.at.cmp(&a.1.at));
    Ok((out, more))
}

/// [`Store::removed`] as a store that keeps only the log answers it: the items of the type
/// `item` that left the collection `field` of `holder`, each with the version that removed it.
///
/// # Errors
///
/// As [`Store::versions_within`].
pub fn removed_of_log(
    store: &(impl Store + ?Sized),
    holder: &ResourceRef,
    field: &str,
    item: &TypeId,
) -> Result<Vec<(String, Version)>, StoreError> {
    let held = holder.id_string();
    let within = store.versions_within(&holder.doc)?;
    Ok(within
        .into_iter()
        .filter_map(|(resource, versions)| {
            let last = versions.last()?;
            let stood_here = last.left.as_ref().is_some_and(|left| {
                last.kind == VersionKind::Removed
                    && left.holder == held
                    && left.field == field
                    && left.ty.as_ref().is_none_or(|ty| ty == item)
            });
            stood_here.then(|| (resource, last.clone()))
        })
        .collect())
}

// ---- a field as a task's reads carry it ---------------------------------------------------

/// A field as a task's reads carry it between the app's host and the task's: tagged by
/// its kind (`{"bool": true}`), the inverse of [`field_of`].
pub fn field_json(value: &FieldValue) -> Json {
    match value {
        FieldValue::Absent => serde_json::json!({"absent": true}),
        FieldValue::Scalar(Scalar::Bool(flag)) => serde_json::json!({"bool": flag}),
        FieldValue::Scalar(Scalar::Int(int)) => serde_json::json!({"int": int}),
        FieldValue::Scalar(Scalar::Float(float)) => serde_json::json!({"float": float}),
        FieldValue::Scalar(Scalar::Text(text)) => serde_json::json!({"str": text}),
        FieldValue::Scalar(Scalar::Json(value)) => serde_json::json!({"json": value}),
        FieldValue::Counter(count) => serde_json::json!({"counter": count}),
        FieldValue::Text(text) => serde_json::json!({"text": text}),
        FieldValue::Rich(rich) => serde_json::json!({"rich": rich}),
        FieldValue::Bytes(data) => serde_json::json!({"bytes": data.to_json()}),
        FieldValue::Items(items) => serde_json::json!({"items": items}),
        FieldValue::Keys(keys) => serde_json::json!({"keys": keys}),
        FieldValue::Entries(entries) => serde_json::json!({
            "entries": entries
                .iter()
                .map(|(key, value)| serde_json::json!([key, field_json(&FieldValue::Scalar(value.clone()))]))
                .collect::<Vec<_>>()
        }),
    }
}

pub fn field_of(json: &Json) -> Result<FieldValue, String> {
    let bad = || format!("a field read as {json} is no field");
    let (tag, value) = json
        .as_object()
        .and_then(|fields| fields.iter().next())
        .ok_or_else(bad)?;
    Ok(match tag.as_str() {
        "absent" => FieldValue::Absent,
        "bool" => FieldValue::Scalar(Scalar::Bool(value.as_bool().ok_or_else(bad)?)),
        "int" => FieldValue::Scalar(Scalar::Int(value.as_i64().ok_or_else(bad)?)),
        "float" => FieldValue::Scalar(Scalar::Float(value.as_f64().ok_or_else(bad)?)),
        "str" => FieldValue::Scalar(Scalar::Text(value.as_str().ok_or_else(bad)?.to_owned())),
        "json" => FieldValue::Scalar(Scalar::Json(value.clone())),
        "counter" => FieldValue::Counter(value.as_i64().ok_or_else(bad)?),
        "text" => FieldValue::Text(value.as_str().ok_or_else(bad)?.to_owned()),
        "rich" => FieldValue::Rich(
            serde_json::from_value::<crate::rich::RichValue>(value.clone()).map_err(|_| bad())?,
        ),
        "bytes" => FieldValue::Bytes(BytesData::from_json(value)?),
        "items" | "keys" => {
            let texts = value
                .as_array()
                .ok_or_else(bad)?
                .iter()
                .map(|item| item.as_str().map(str::to_owned).ok_or_else(bad))
                .collect::<Result<Vec<_>, _>>()?;
            if tag == "items" {
                FieldValue::Items(texts)
            } else {
                FieldValue::Keys(texts)
            }
        }
        "entries" => FieldValue::Entries(
            value
                .as_array()
                .ok_or_else(bad)?
                .iter()
                .map(|entry| {
                    let key = entry[0].as_str().ok_or_else(bad)?.to_owned();
                    match field_of(&entry[1])? {
                        FieldValue::Scalar(scalar) => Ok((key, scalar)),
                        _ => Err(bad()),
                    }
                })
                .collect::<Result<Vec<_>, _>>()?,
        ),
        _ => return Err(bad()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A render is what the store's port reads a tree's patience by, and a window's first tree
    /// is both a build and a render: the guards nest, and one does not stand for the other.
    #[test]
    fn a_render_is_told_from_a_first_tree() {
        assert!(!in_render(), "nothing is drawn outside a render");
        assert!(!in_view(), "nothing is built outside a view");
        {
            let _drawn = drawing_view();
            assert!(in_render(), "a tree being drawn is a render's");
            assert!(!in_view(), "a tree drawn again is not a view's first build");
            {
                let _first = building_view();
                assert!(in_render(), "the first tree is a render's too");
                assert!(in_view(), "the first tree is a view's build");
            }
            assert!(!in_view(), "the first build ended and the render goes on");
            assert!(in_render(), "the render outlasts the first build");
        }
        assert!(!in_render(), "the render ended");
    }

    tilo_test_env::scenario! {
        /// Bytes read and write the form the platform's content store keeps.
        fn bytes_read_the_stored_form;

        phase small_bytes_are_themselves_inside_the_record;
        {
            let data = BytesData::Inline(std::rc::Rc::new(vec![1u8, 2, 3]));
            assert_eq!(
                BytesData::from_json(&serde_json::json!({"inline": [1, 2, 3]})).unwrap(),
                data,
                "the record's own form"
            );
            assert_eq!(
                BytesData::from_json(&serde_json::json!([1, 2, 3])).unwrap(),
                data,
                "a reader that holds bytes as a list of them"
            );
            assert_eq!(data.to_json(), serde_json::json!({"inline": [1, 2, 3]}));
            assert_eq!(
                BytesData::from_json(&serde_json::Value::Null)
                    .unwrap()
                    .len(),
                0,
                "no bytes is bytes of nothing"
            );
        }

        phase large_bytes_are_named_by_their_address_and_length;
        {
            let hash = "a".repeat(64);
            let json = serde_json::json!(format!("blake3:{hash}:4096"));
            let data = BytesData::from_json(&json).unwrap();
            assert_eq!(
                data,
                BytesData::Kept {
                    hash: hash.clone(),
                    len: 4096,
                    sealed: None,
                }
            );
            assert_eq!(data.to_json(), json);
            // Sealed data is named with the reference that opens it, and written back with it.
            let sealed = format!("{}.{}", "b2".repeat(32), "c".repeat(43));
            let json = serde_json::json!(format!("blake3:{hash}:4096:{sealed}"));
            let data = BytesData::from_json(&json).unwrap();
            assert_eq!(
                data,
                BytesData::Kept {
                    hash: hash.clone(),
                    len: 4096,
                    sealed: Some(sealed),
                }
            );
            assert_eq!(data.to_json(), json, "the sealed reference survives a round trip");
            assert_eq!(data.len(), 4096);
            assert!(!data.is_empty());
            for refused in [
                serde_json::json!("nope"),
                serde_json::json!({"x": 1}),
                serde_json::json!("blake3:short:4096"),
                serde_json::json!(format!("blake3:{}:4096", "g".repeat(64))),
                serde_json::json!(format!("blake3:{hash}:4096:{}", "b2".repeat(32))),
            ] {
                assert!(BytesData::from_json(&refused).is_err(), "{refused}");
            }
        }
    }

    /// `ids` as a listing the store holds whole.
    fn listing(ids: &[&str]) -> Listing {
        Listing::from_ids(ids.iter().map(|id| (*id).to_owned()))
    }

    /// The order the steps leave, applied as a reader applies them: each removal names the item
    /// it takes out, each insertion goes in at its index.
    fn replayed(before: &[&str], steps: &[Splice]) -> Vec<String> {
        let mut order: Vec<String> = before.iter().map(|id| (*id).to_owned()).collect();
        for step in steps {
            match step {
                Splice::Remove { at, item } => {
                    assert_eq!(order.get(*at).map(String::as_str), Some(item.as_str()));
                    order.remove(*at);
                }
                Splice::Insert { at, item } => order.insert(*at, item.clone()),
            }
        }
        order
    }

    tilo_test_env::scenario! {
        fn a_listing_steps_only_the_items_that_moved;

        phase the_items_that_stayed_take_no_step_though_another_one_went;
        {
            let before = ["a", "b", "c", "d"];
            let after = ["a", "b", "d"];
            let steps = moved_steps(&listing(&before), &listing(&after), before).unwrap();
            assert_eq!(
                steps,
                vec![Splice::Remove {
                    at: 2,
                    item: "c".to_owned(),
                }],
                "the three that stayed take no step"
            );
            assert_eq!(replayed(&before, &steps), after);
        }

        phase a_moved_item_is_a_removal_and_an_insertion_and_the_others_take_none;
        {
            let before = ["a", "b", "c", "d"];
            let after = ["c", "a", "b", "d"];
            let steps = moved_steps(&listing(&before), &listing(&after), before).unwrap();
            assert_eq!(replayed(&before, &steps), after);
            assert!(
                !steps
                    .iter()
                    .any(|step| step.item() == "d" && matches!(step, Splice::Remove { .. })),
                "the row that stayed is not taken out and put back: {steps:?}"
            );
            assert_eq!(
                steps,
                vec![
                    Splice::Remove {
                        at: 2,
                        item: "c".to_owned(),
                    },
                    Splice::Insert {
                        at: 0,
                        item: "c".to_owned(),
                    },
                ],
                "only the row that came to stand among others moves, and one step of its own"
            );
        }
    }
}
