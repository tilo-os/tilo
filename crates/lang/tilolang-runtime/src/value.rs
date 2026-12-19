//! Runtime values: what handles refer to, what actions take and return, what runs journal.

use std::collections::BTreeMap;
use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Number, Value as Json};

use crate::ids::{ActionId, Actor, DocId, FieldId, ItemId, ModuleHash, TypeId};
use crate::meta::Ty;

/// The action of `a.then(b)`: its arguments are `a` and `b`, run in turn.
pub const THEN_ACTION: &str = "$then";

/// A reference to a resource: a document, or an item of one, named by its id alone.
///
/// An item is identified by its id wherever it is: which collection holds it is a fact the store
/// keeps of the item (its placement), so a reference stays valid when the item moves to another
/// collection of its document. The document is where the item is stored; moves stay within it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ResourceRef {
    pub doc: DocId,
    /// The item, `None` for the document itself.
    pub item: Option<ItemId>,
    pub ty: TypeId,
}

impl ResourceRef {
    /// Whether this names a package's per-workspace root (`root-<type id>`), which the host makes
    /// the first time it is opened; until then it reads as it would start.
    #[must_use]
    pub fn is_unmade_root(&self) -> bool {
        self.item.is_none() && is_root_doc(&self.doc)
    }

    pub fn root(doc: impl Into<DocId>, ty: impl Into<TypeId>) -> Self {
        Self {
            doc: doc.into(),
            item: None,
            ty: ty.into(),
        }
    }

    /// The item `item` of this resource's document.
    #[must_use]
    pub fn item(&self, item: &str, ty: impl Into<TypeId>) -> Self {
        Self {
            doc: self.doc.clone(),
            item: Some(item.to_owned()),
            ty: ty.into(),
        }
    }

    /// The reference as text: the document id, then `/item` for an item.
    pub fn id_string(&self) -> String {
        match &self.item {
            Some(item) => format!("{}/{item}", self.doc),
            None => self.doc.clone(),
        }
    }

    /// Another app's resource of any type (the host's `Resource`), named by its published
    /// address (`tl:<app>:<id>`), kept whole: what a call that takes a resource of any app (the
    /// session's `open`) is handed, the app with it.
    #[must_use]
    pub fn published(address: &str) -> Self {
        Self {
            doc: address.to_owned(),
            item: None,
            ty: tilolang::host::RESOURCE_TYPE_ID.to_owned(),
        }
    }

    /// Parse the text produced by [`ResourceRef::id_string`], or the published address an action's
    /// answer names it by (`tl:<app>:<id>`). The caller supplies the type and is responsible for
    /// checking it against the stored one.
    ///
    /// A resource of another app (its type `<app>#<Type>`) is named here by its published
    /// address, which is what its reading is kept and asked for under: a reference to one keeps
    /// the address, so an item listed in a reading is the item that reading's app publishes.
    ///
    /// A reference written before items were stored by id names the path down to the item
    /// (`doc/field:item/field:item`); it reads as the item its last step names.
    pub fn parse_id(text: &str, ty: impl Into<TypeId>) -> Option<Self> {
        let ty = ty.into();
        let (doc, item) = if crate::foreign::is_foreign_type(&ty) {
            // These published addresses are whole roots. Splitting off the last step
            // makes a window ask the session for members it already reads from its store.
            match text {
                "workspace/members" | "workspace/content" | "workspace/access" => (text, None),
                _ => split_path(text)?,
            }
        } else {
            split_id(text)?
        };
        Some(Self {
            doc: doc.to_owned(),
            item: item.map(str::to_owned),
            ty,
        })
    }

    /// Whether this names the same resource as `other`: the document and the item, which is
    /// what a reference is. The type is what the store holds of it, read where the item is, so
    /// two references of one resource written with and without it are the one resource.
    #[must_use]
    pub fn same(&self, other: &Self) -> bool {
        self.doc == other.doc && self.item == other.item
    }
}

/// The document and the item (if any) of a resource written as [`ResourceRef::id_string`], as the
/// published address an action's answer names it by (`tl:<app>:<id>`), or as the path a reference
/// held before items were stored by id (its last step's item).
#[must_use]
pub fn split_id(text: &str) -> Option<(&str, Option<&str>)> {
    // A published address names the id inside it: the app is the address's, never the resource's.
    let text = match text.strip_prefix("tl:") {
        Some(rest) => match rest.split_once(':') {
            Some((app, id)) if !app.is_empty() && !id.is_empty() => id,
            _ => text,
        },
        None => text,
    };
    split_path(text)
}

/// [`split_id`] of `text` as it is written, a published address kept whole as the document.
fn split_path(text: &str) -> Option<(&str, Option<&str>)> {
    // A device's resource is kept under the device (`devices/<device>/<app>/…`), so its document
    // is every step up to its last: an item of it follows that. Any other document is one step.
    if text.starts_with("devices/") {
        return tilo_resource_store::split_device_id(text);
    }
    // An app's preferences are one document per app, `settings/apps/<app>`: the whole path names
    // the document, as a device's resources do. A settings section is one step
    // (`settings/appearance`), which the path below reads as its item.
    if let Some(app) = text.strip_prefix("settings/apps/") {
        return (!app.is_empty() && !app.contains('/')).then_some((text, None));
    }
    // A folder of a workspace's tree is published as one reading however deep its path is
    // (`files/folder~Tasks/12 Plan`): the whole path names the document, so a step of it is
    // never read as an item of another.
    if text.starts_with("files/folder~") {
        return Some((text, None));
    }
    let Some((doc, rest)) = text.split_once('/') else {
        return (!text.is_empty()).then_some((text, None));
    };
    if doc.is_empty() || rest.split('/').any(str::is_empty) {
        return None;
    }
    let last = rest.rsplit('/').next().unwrap_or(rest);
    // A path's step is `field:item`; the field is never part of the item's id. Only a field's
    // name stands before that colon: a step that is a key of its own (a reading's
    // `feed~this~all-time~kind:notes.Note~0`) is the item whole, colons and all.
    let item = match last.split_once(':') {
        Some((field, item)) if is_field_name(field) => item,
        _ => last,
    };
    (!item.is_empty()).then_some((doc, Some(item)))
}

/// Whether `text` is a field, as a path's `field:item` step starts with one: its name, or the id
/// the package's lock gave it, which may start with a digit (`7page3fb`).
fn is_field_name(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Whether `doc` is a package's root document: `root-<type id>`, at the top of the tree or under
/// a device (`devices/<device>/<app>/root-<type id>`, a root each device keeps its own).
#[must_use]
pub fn is_root_doc(doc: &str) -> bool {
    doc.starts_with("root-")
        || doc
            .rsplit('/')
            .next()
            .is_some_and(|last| last.starts_with("root-"))
}

/// A resource written as [`ResourceRef::id_string`], or as an older path to it, in the one form:
/// the document, then `/item`.
#[must_use]
pub fn flat_id(text: &str) -> String {
    match split_id(text) {
        Some((doc, Some(item))) => format!("{doc}/{item}"),
        Some((doc, None)) => doc.to_owned(),
        None => text.to_owned(),
    }
}

/// How a reference is written: its document, item and type. One written before items were
/// stored by id held the path down to the item (`path`); it reads as its last step's item.
#[derive(Serialize, Deserialize)]
struct RefForm {
    doc: DocId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    item: Option<ItemId>,
    #[serde(default, skip_serializing)]
    path: Vec<PathStep>,
    ty: TypeId,
}

/// A step of a path an older reference held: only its item is read.
#[derive(Serialize, Deserialize)]
struct PathStep {
    item: ItemId,
}

impl Serialize for ResourceRef {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        RefForm {
            doc: self.doc.clone(),
            item: self.item.clone(),
            path: Vec::new(),
            ty: self.ty.clone(),
        }
        .serialize(s)
    }
}

impl<'de> Deserialize<'de> for ResourceRef {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let form = RefForm::deserialize(d)?;
        let item = form
            .item
            .or_else(|| form.path.into_iter().last().map(|step| step.item));
        Ok(Self {
            doc: form.doc,
            item,
            ty: form.ty,
        })
    }
}

/// An action applied to arguments, with the module that wrote the application expression.
/// `author` is `None` for a call made straight by an actor, with no code in between.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActionRef {
    pub action: ActionId,
    pub args: Vec<Value>,
    pub author: Option<ModuleHash>,
    /// The resource the invocation is made from, when it is made from one: what the resources
    /// it creates were made from (`created(r)?.from`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<ResourceRef>,
}

impl ActionRef {
    pub fn new(action: impl Into<ActionId>, args: Vec<Value>) -> Self {
        Self {
            action: action.into(),
            args,
            author: None,
            from: None,
        }
    }

    /// The action as invoked from `from`: what the resources it creates were made from.
    #[must_use]
    pub fn made_from(mut self, from: Option<&ResourceRef>) -> Self {
        self.from = from.cloned();
        self
    }

    /// What the reference does, as a control that runs it acts: a `then` runs its first action,
    /// and its second only completes it (clearing the state the first set). So a button that
    /// answers a message and clears its entry acts on the message, whatever else it runs.
    /// Binding the answer to select the created resource also acts on the first
    /// action. The workspace must receive that action before its result can be shown.
    #[must_use]
    pub fn acting(&self) -> &Self {
        match (self.action.as_str(), self.args.first()) {
            (THEN_ACTION | crate::host_ui::ANSWER_ACTION, Some(Value::Action(first))) => {
                first.acting()
            }
            _ => self,
        }
    }
}

impl From<(&str, Vec<Value>)> for ActionRef {
    fn from((action, args): (&str, Vec<Value>)) -> Self {
        Self::new(action, args)
    }
}

impl From<(String, Vec<Value>)> for ActionRef {
    fn from((action, args): (String, Vec<Value>)) -> Self {
        Self::new(action, args)
    }
}

/// A record under construction, the init value of `coll_insert`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RecordInit {
    pub ty: TypeId,
    pub fields: BTreeMap<FieldId, Value>,
}

/// A value of an enum: the enum's type id, the variant's id and its payload fields by id.
/// Declared enums use their declaration ids; the built-in `Result` uses
/// `tilolang::RESULT_TYPE` and its variant and field ids.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EnumValue {
    pub ty: TypeId,
    pub variant: String,
    pub fields: BTreeMap<FieldId, Value>,
}

/// A resource reference together with the module that created the handle.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RefValue {
    /// Shared: a reference is copied wherever a value goes (an item taken out of a list, an
    /// argument, a list built by a filter), and a view over a list copies tens of thousands.
    #[serde(with = "shared")]
    pub target: Rc<ResourceRef>,
    pub author: Option<ModuleHash>,
}

/// Serde for a shared reference: as the reference itself.
mod shared {
    use std::rc::Rc;

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::ResourceRef;

    pub fn serialize<S: Serializer>(target: &Rc<ResourceRef>, s: S) -> Result<S::Ok, S::Error> {
        target.as_ref().serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Rc<ResourceRef>, D::Error> {
        ResourceRef::deserialize(d).map(Rc::new)
    }
}

/// Serde for a collection's filter: as the predicate itself.
mod shared_filter {
    use std::rc::Rc;

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use crate::store::Pred;

    #[expect(
        clippy::ref_option,
        reason = "serde's `with` hands the field by reference"
    )]
    pub fn serialize<S: Serializer>(pred: &Option<Rc<Pred>>, s: S) -> Result<S::Ok, S::Error> {
        pred.as_deref().serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Rc<Pred>>, D::Error> {
        Option::<Pred>::deserialize(d).map(|p| p.map(Rc::new))
    }
}

/// A collection field read: the field, not its items. Code reads what it uses of it (its length,
/// an item, its first or last) through the store's listing, item by item; nothing builds a
/// reference per item. A view's boundary depends on exactly what it read. Two compare equal when
/// they are the same field of the same resource with the same filter, whatever it holds: what a
/// view read of it is tracked as the view's own reads.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CollRef {
    #[serde(with = "shared")]
    pub target: Rc<ResourceRef>,
    pub field: FieldId,
    /// The type of its items.
    pub item: TypeId,
    /// The module whose code read it: the author of the references to its items.
    pub author: Option<ModuleHash>,
    /// Only the items this holds of (`items.filter(x -> ...)`, answered by the store); all of
    /// them when `None`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "shared_filter"
    )]
    pub filter: Option<Rc<crate::store::Pred>>,
    /// The order its items are listed in (`query(T, in: x, sort: .due_oldest)`); the
    /// collection's own when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<crate::query::Order>,
    /// The listing it reads, where code outside a view read it.
    #[serde(skip)]
    pub pinned: Pinned,
}

/// The listing of a collection read outside a view, kept from its first read: what an action
/// reads of it stays what it read, whatever the action writes after, as a list of its items
/// would. `None` for a view's, which reads the store's listing each run. It says nothing of
/// which collection it is, so two collections compare equal whatever each listed.
#[derive(Clone, Debug, Default)]
pub struct Pinned(pub Option<std::cell::OnceCell<Rc<crate::store::Listing>>>);

impl Pinned {
    /// The pin of a collection drawn from one with this pin: kept from its own first read when
    /// that one was read outside a view.
    #[must_use]
    pub fn derived(&self) -> Self {
        Self(self.0.as_ref().map(|_| std::cell::OnceCell::new()))
    }
}

impl PartialEq for Pinned {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl CollRef {
    /// The same collection, only the items `pred` holds of (and the ones it held of before).
    #[must_use]
    pub fn filtered(&self, pred: crate::store::Pred) -> Self {
        let pred = match self.filter.as_deref() {
            Some(before) => crate::store::Pred::And(vec![before.clone(), pred]),
            None => pred,
        };
        Self {
            filter: Some(Rc::new(pred)),
            pinned: self.pinned.derived(),
            ..self.clone()
        }
    }

    /// The same collection, only the items `pred` holds of (and the ones it held of before),
    /// in the order `order` when there is one.
    #[must_use]
    pub fn queried(&self, pred: crate::store::Pred, order: Option<crate::query::Order>) -> Self {
        let mut out = self.filtered(pred);
        if order.is_some() {
            out.order = order;
        }
        out
    }

    /// Whether it lists other items than its collection's, or in another order: which items it
    /// holds, and where, depend on fields of each item.
    #[must_use]
    pub fn derived(&self) -> bool {
        self.filter.is_some() || self.order.is_some()
    }

    /// Whether a change to the item field `field` may change which items it holds or their
    /// order.
    #[must_use]
    pub fn reads_field(&self, field: &str) -> bool {
        field == crate::store::ANY_FIELD
            || self
                .filter
                .as_deref()
                .is_some_and(|pred| pred.fields().iter().any(|read| read.spec.id == field))
            || self.order.as_ref().is_some_and(|order| {
                order.field == field
                    || match crate::store::Reflected::of(&order.field) {
                        // Any change of an item is its last version.
                        Some(crate::store::Reflected::Updated) => true,
                        // In the order of when a field last changed: a change of the field moves it.
                        Some(crate::store::Reflected::Changed(changed)) => changed == field,
                        Some(crate::store::Reflected::Created) | None => false,
                    }
            })
    }

    /// A reference to the item `id` of the collection.
    pub fn item_ref(&self, id: &str) -> Value {
        Value::Ref(RefValue {
            target: Rc::new(self.target.item(id, self.item.clone())),
            author: self.author.clone(),
        })
    }
}

/// A value of the language.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Value {
    Unit,
    Int(i64),
    Float(f64),
    Bool(bool),
    Text(String),
    /// A `RichText` value: tilo-doc's rich text (see [`crate::rich`]).
    Rich(crate::rich::RichValue),
    List(Vec<Value>),
    /// A collection field read, read item by item (see [`CollRef`]). Wherever its
    /// items are needed as values (stored, sorted, put in a list) it is read whole into a
    /// [`Value::List`] first; it never goes into another value.
    Coll(Rc<CollRef>),
    Tuple(Vec<Value>),
    Opt(Option<Box<Value>>),
    /// A value of an enum (declared, or the built-in `Result`).
    Enum(EnumValue),
    Ref(RefValue),
    /// Who did something. Only the host makes one (`invoker`, or read back from a field it
    /// wrote); the language has no way to build one from text.
    Actor(Actor),
    Action(ActionRef),
    /// A UI node under construction in the current view invocation (host-internal).
    Node(usize),
    /// A record under construction (host-internal).
    Rec(RecordInit),
    /// The error a denied or failed invocation returns to the action that invoked it.
    Error(String),
    /// The value an event of a control carries, before the event happens: an action reference
    /// holds its place (`open(x)` on `select(x)`), and the host puts the value there when the
    /// event fires (`ViewInstance::fire_with`).
    Event,
    /// One part of what an event carries when it also says where its value lands (a drop
    /// carries `[card, at]`): 0 the value, 1 the place.
    EventPart(usize),
    /// Where a press's `host.Press` goes: the index the event carries, with the modifier keys
    /// held with it.
    EventPress,
    /// A view state slot an action reference takes as an argument (`send(c, draft)`):
    /// read when the event fires, so the action gets what the person typed up to the press,
    /// whatever the view last drew. `scalar` slots hold their value boxed.
    State {
        key: crate::view_state::StateKey,
        scalar: bool,
    },
    /// A map field read whole: its entries, each key once, in key order. Code reads one to hand
    /// it to a component, a call that writes it (`json.encode`) or a record of its own.
    Map(Vec<(Value, Value)>),
    /// An action offered in a component's prop (`ui.MenuButton(actions: actions(r))`): how
    /// its control shows it, and the event of the node that runs it (host-internal).
    Offered(Rc<tilolang::toolkit::Offered>),
    /// An argument of an action reference computed from view state (`set(open, not open)`,
    /// `send(c, "{draft}!")`): the function `e_<id>` of `module` over `args`, run when the
    /// event fires, after the view state among `args` is read. A `scalar` result is boxed
    /// where a slot takes it.
    AtEvent {
        module: ModuleHash,
        id: String,
        args: Vec<Value>,
        scalar: bool,
    },
    /// A reply's body as the bytes it carried (`response.body`), read as text by `.text()`.
    Bytes(Rc<Vec<u8>>),
    /// What `web.get` and `web.post` answered (see [`crate::run::WebResponse`]).
    Response(Rc<crate::run::WebResponse>),
    /// A JSON document as `json.parse` read it, before code says what its shape is: the six
    /// kinds of `json.Value` are its kinds. `json.decode<T>` builds a `T` from one; a value
    /// `json.encode` writes keeps it as it was read.
    Json(Box<Json>),
    /// A picture in a component's prop (`ui.Image(photo)`): where its bytes are read from
    /// (host-internal).
    Picture(String),
    /// An argument a call leaves out before one it gives (`change(item, title: "x")`): the
    /// parameter it stands for gets its default when the action is invoked
    /// ([`crate::Core::complete_args`]), which happens before anything else reads the action.
    /// It holds no value: nothing makes one but the code of a call that left the parameter out.
    Missing,
    /// A file (`File`): the address of its content in the device's content store, with what it
    /// is called and how large it is ([`crate::blob::FileValue`]). The bytes are never in the
    /// value, so a record, an argument and a history entry carry the file by reference.
    File(Rc<crate::blob::FileValue>),
}

impl Value {
    pub fn text(s: impl Into<String>) -> Self {
        Self::Text(s.into())
    }

    /// A reference value with no authoring module, as handed in by the host.
    pub fn resource(target: &ResourceRef) -> Self {
        Self::Ref(RefValue {
            target: Rc::new(target.clone()),
            author: None,
        })
    }

    pub fn some(v: Self) -> Self {
        Self::Opt(Some(Box::new(v)))
    }

    pub fn none() -> Self {
        Self::Opt(None)
    }

    pub fn as_int(&self) -> Option<i64> {
        match self {
            Self::Int(i) => Some(*i),
            Self::Bool(b) => Some(i64::from(*b)),
            _ => None,
        }
    }

    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(s) => Some(s),
            _ => None,
        }
    }

    /// A short name of the variant, for trap messages.
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Unit => "unit",
            Self::Int(_) => "int",
            Self::Float(_) => "float",
            Self::Bool(_) => "bool",
            Self::Text(_) => "text",
            Self::Rich(_) => "rich text",
            Self::List(_) => "list",
            Self::Coll(_) => "collection",
            Self::Tuple(_) => "tuple",
            Self::Opt(_) => "option",
            Self::Enum(_) => "enum value",
            Self::Ref(_) => "resource reference",
            Self::Actor(_) => "actor",
            Self::Action(_) => "action reference",
            Self::Node(_) => "ui node",
            Self::Rec(_) => "record",
            Self::Error(_) => "error",
            Self::Event | Self::EventPart(_) | Self::EventPress => "event value",
            Self::State { .. } => "view state",
            Self::Map(_) => "map",
            Self::Offered(_) => "offered action",
            Self::Picture(_) => "picture",
            Self::Bytes(_) => "bytes",
            Self::Response(_) => "web response",
            Self::Json(_) => "json value",
            Self::AtEvent { .. } => "argument computed at the event",
            Self::File(_) => "file",
            Self::Missing => "argument left out",
        }
    }
}

/// The fields a reference is stored as: the id it names and the type it points at.
fn ref_fields(target: &ResourceRef) -> Map<String, Json> {
    let mut m = Map::new();
    m.insert("ref".into(), Json::String(target.id_string()));
    m.insert("ty".into(), Json::String(target.ty.clone()));
    m
}

/// The reference [`ref_fields`] wrote, when `json` holds one.
fn ref_from_json(json: &Json) -> Option<ResourceRef> {
    let Json::Object(m) = json else {
        return None;
    };
    let id = m.get("ref")?.as_str()?;
    let ty = m.get("ty")?.as_str()?;
    ResourceRef::parse_id(id, ty)
}

/// Where a job handler holds the job's place among its action's arguments, until the job fills
/// it: an object no encoded value is.
const JOB_SLOT: &str = "$job";

/// A job's `done:` or `progress:` as the device that holds the job keeps it: the action and its
/// arguments, encoded as [`to_json`] encodes an action reference, the job's place among them
/// marked. It is data the starting action computed, never a closure, so it runs after that
/// action answered, on whichever device holds the job.
///
/// # Errors
///
/// An argument cannot be stored: the handler can only be handed values and resources.
pub fn job_handler_to_json(handler: &ActionRef) -> Result<Json, String> {
    let mut slots = Vec::new();
    let mut held = handler.clone();
    for (at, arg) in held.args.iter_mut().enumerate() {
        if matches!(arg, Value::Event) {
            slots.push(at);
            *arg = Value::Unit;
        }
    }
    let mut json = to_json(&Value::Action(held))
        .map_err(|why| format!("what a job runs when it moves is handed {why}"))?;
    if let Some(Json::Array(args)) = json.get_mut("args") {
        for at in slots {
            if let Some(arg) = args.get_mut(at) {
                *arg = serde_json::json!({ JOB_SLOT: null });
            }
        }
    }
    Ok(json)
}

/// The call a job handler ([`job_handler_to_json`]) makes now that its job moved: its action,
/// handed `job` in the place the handler marked.
///
/// # Errors
///
/// `handler` is not one [`job_handler_to_json`] wrote.
pub fn job_handler_call(handler: &Json, job: &Value) -> Result<ActionRef, String> {
    let mut handler = handler.clone();
    let job = to_json(job)?;
    if let Some(Json::Array(args)) = handler.get_mut("args") {
        for arg in args.iter_mut() {
            if arg.get(JOB_SLOT).is_some() {
                *arg = job.clone();
            }
        }
    }
    match from_json(&handler)? {
        Value::Action(call) => Ok(call),
        other => Err(format!(
            "a job's handler is an action, not a {}",
            other.kind_name()
        )),
    }
}

/// Encode a value as JSON, for registers, journals and change messages.
pub fn to_json(v: &Value) -> Result<Json, String> {
    Ok(match v {
        Value::Unit => Json::Null,
        Value::Int(i) => Json::from(*i),
        Value::Bool(b) => Json::Bool(*b),
        Value::Float(f) => Json::Number(
            Number::from_f64(*f).ok_or_else(|| "a non-finite float cannot be stored".to_owned())?,
        ),
        Value::Text(s) => Json::String(s.clone()),
        Value::Rich(r) => tagged(
            "rich",
            serde_json::to_value(&r.blocks).map_err(|e| e.to_string())?,
        ),
        Value::List(items) => tagged("list", items_to_json(items)?),
        Value::Tuple(items) => tagged("tuple", items_to_json(items)?),
        Value::Opt(Some(inner)) => tagged("some", to_json(inner)?),
        Value::Opt(None) => tagged("none", Json::Null),
        Value::Enum(e) => {
            let mut fields = Map::new();
            for (id, v) in &e.fields {
                fields.insert(id.clone(), to_json(v)?);
            }
            let mut m = Map::new();
            m.insert("enum".into(), Json::String(e.ty.clone()));
            m.insert("variant".into(), Json::String(e.variant.clone()));
            m.insert("fields".into(), Json::Object(fields));
            Json::Object(m)
        }
        // A record value, where it stands among other values: the field of one whose type is a
        // `List` of a record type holds the records themselves, as a route holds its steps, not
        // items of a collection.
        Value::Rec(rec) => {
            let mut fields = Map::new();
            for (id, v) in &rec.fields {
                fields.insert(id.clone(), to_json(v)?);
            }
            let mut m = Map::new();
            m.insert("record".into(), Json::String(rec.ty.clone()));
            m.insert("fields".into(), Json::Object(fields));
            Json::Object(m)
        }
        Value::Ref(r) => {
            let mut m = ref_fields(&r.target);
            if let Some(a) = &r.author {
                m.insert("author".into(), Json::String(a.0.clone()));
            }
            Json::Object(m)
        }
        Value::Action(a) => {
            let mut m = Map::new();
            m.insert("action".into(), Json::String(a.action.clone()));
            m.insert("args".into(), items_to_json(&a.args)?);
            if let Some(author) = &a.author {
                m.insert("author".into(), Json::String(author.0.clone()));
            }
            if let Some(from) = &a.from {
                m.insert("from".into(), Json::Object(ref_fields(from)));
            }
            Json::Object(m)
        }
        Value::Actor(p) => tagged("actor", serde_json::to_value(p).map_err(|e| e.to_string())?),
        Value::Error(msg) => tagged("error", Json::String(msg.clone())),
        Value::Picture(src) => tagged("picture", Json::String(src.clone())),
        // A file: its address and what it is, never its bytes.
        Value::File(file) => tagged(
            "file",
            serde_json::to_value(file.as_ref()).map_err(|e| e.to_string())?,
        ),
        // Text read as a document, tagged so it decodes back to itself: raw JSON would be
        // indistinguishable from the runtime's own encoded values ([`from_json`]).
        Value::Json(json) => tagged("json", (**json).clone()),
        // Bytes as the data itself: a value a field keeps or a reading carries, never an address
        // (the record's own store writes the address in [`crate::store::BytesData`]).
        Value::Bytes(bytes) => tagged(
            "inline",
            Json::Array(bytes.iter().map(|b| Json::from(*b)).collect()),
        ),
        Value::Node(_)
        | Value::Coll(_)
        | Value::Event
        | Value::EventPart(_)
        | Value::EventPress
        | Value::State { .. }
        | Value::AtEvent { .. }
        | Value::Map(_)
        | Value::Offered(_)
        | Value::Response(_)
        | Value::Missing => {
            return Err(format!("a {} cannot be stored", v.kind_name()));
        }
    })
}

fn tagged(tag: &str, inner: Json) -> Json {
    let mut m = Map::new();
    m.insert(tag.to_owned(), inner);
    Json::Object(m)
}

fn items_to_json(items: &[Value]) -> Result<Json, String> {
    items
        .iter()
        .map(to_json)
        .collect::<Result<Vec<_>, _>>()
        .map(Json::Array)
}

/// `v` as an action's argument, as any caller (a view, a program, an agent) hands it to an app's
/// action API: plain JSON (a list an array, a map an object, an option its value or `null`, a resource
/// its id), never the runtime's own tagged encoding ([`to_json`]).
///
/// # Errors
/// A value that is no argument (a view's node, a pending event).
pub fn to_argument(v: &Value) -> Result<Json, String> {
    Ok(match v {
        Value::Opt(None) => Json::Null,
        Value::Opt(Some(inner)) => to_argument(inner)?,
        Value::List(items) | Value::Tuple(items) => Json::Array(
            items
                .iter()
                .map(to_argument)
                .collect::<Result<Vec<_>, _>>()?,
        ),
        Value::Map(entries) => Json::Object(
            entries
                .iter()
                .map(|(key, value)| {
                    let key = match key {
                        Value::Text(text) => text.clone(),
                        other => to_argument(other)?.to_string(),
                    };
                    Ok((key, to_argument(value)?))
                })
                .collect::<Result<Map<_, _>, String>>()?,
        ),
        Value::Ref(r) => Json::String(r.target.id_string()),
        // A document read as a value is JSON to a caller as it is kept: the tag
        // [`to_json`] writes is the store's, never an argument's.
        Value::Json(json) => (**json).clone(),
        Value::Actor(Actor::Member(member)) => {
            serde_json::to_value(member).map_err(|e| e.to_string())?
        }
        Value::Actor(p) => serde_json::to_value(p).map_err(|e| e.to_string())?,
        Value::Rich(r) if crate::rich::RichValue::from_text(&r.written_text()) == *r => {
            Json::String(r.written_text())
        }
        other => to_json(other)?,
    })
}

/// Decode what [`to_json`] produced.
pub fn from_json(j: &Json) -> Result<Value, String> {
    Ok(match j {
        Json::Null => Value::Unit,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => match n.as_i64() {
            Some(i) if !n.is_f64() => Value::Int(i),
            _ => Value::Float(n.as_f64().ok_or("number out of range")?),
        },
        Json::String(s) => Value::Text(s.clone()),
        Json::Array(_) => return Err("a bare array is not an encoded value".into()),
        Json::Object(m) => from_json_object(m)?,
    })
}

fn from_json_items(j: &Json) -> Result<Vec<Value>, String> {
    j.as_array()
        .ok_or("expected an array")?
        .iter()
        .map(from_json)
        .collect()
}

/// The resources a value names, as ids ([`ResourceRef::id_string`]): every reference it holds,
/// through options, lists, tuples and enum payloads, and every resource its rich text mentions.
/// What links a resource to another through a field (`linked(r)`,
/// [`crate::store::Store::linked`]).
#[must_use]
pub fn references_in(value: &Value) -> Vec<String> {
    let mut out = Vec::new();
    collect_references(value, &mut out);
    out.sort();
    out.dedup();
    out
}

fn collect_references(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Ref(r) => out.push(r.target.id_string()),
        Value::Opt(Some(inner)) => collect_references(inner, out),
        Value::List(items) | Value::Tuple(items) => {
            for item in items {
                collect_references(item, out);
            }
        }
        Value::Enum(e) => {
            for value in e.fields.values() {
                collect_references(value, out);
            }
        }
        Value::Rec(rec) => {
            for value in rec.fields.values() {
                collect_references(value, out);
            }
        }
        Value::Rich(rich) => {
            for reference in rich.references() {
                if let Some(id) = crate::rich::resource_id(&reference) {
                    out.push(id.to_owned());
                }
            }
        }
        _ => {}
    }
}

fn author_of(m: &Map<String, Json>) -> Option<ModuleHash> {
    m.get("author")
        .and_then(Json::as_str)
        .map(|s| ModuleHash(s.to_owned()))
}

fn from_json_object(m: &Map<String, Json>) -> Result<Value, String> {
    if let Some(items) = m.get("list") {
        return Ok(Value::List(from_json_items(items)?));
    }
    if let Some(blocks) = m.get("rich") {
        let blocks = serde_json::from_value(blocks.clone()).map_err(|e| e.to_string())?;
        return Ok(Value::Rich(crate::rich::RichValue {
            blocks,
            styles: None,
        }));
    }
    if let Some(items) = m.get("tuple") {
        return Ok(Value::Tuple(from_json_items(items)?));
    }
    if let Some(data) = m.get("inline") {
        let bytes: Vec<u8> = serde_json::from_value(data.clone())
            .map_err(|error| format!("inline bytes are not a list of bytes: {error}"))?;
        return Ok(Value::Bytes(Rc::new(bytes)));
    }
    if let Some(inner) = m.get("some") {
        return Ok(Value::some(from_json(inner)?));
    }
    // A value read as a document ([`to_json`]'s `{"json": ...}`): its content is JSON as it
    // stands, never decoded again.
    if let Some(inner) = m.get("json") {
        return Ok(Value::Json(Box::new(inner.clone())));
    }
    // A picture's source, as [`to_json`] writes it.
    if let Some(Json::String(src)) = m.get("picture") {
        return Ok(Value::Picture(src.clone()));
    }
    if let Some(file) = m.get("file") {
        return Ok(Value::File(Rc::new(crate::blob::file_from_json(file)?)));
    }
    if m.contains_key("none") {
        return Ok(Value::none());
    }
    if let (Some(Json::String(ty)), Some(Json::String(variant))) = (m.get("enum"), m.get("variant"))
    {
        let mut fields = BTreeMap::new();
        if let Some(Json::Object(f)) = m.get("fields") {
            for (id, v) in f {
                fields.insert(id.clone(), from_json(v)?);
            }
        }
        return Ok(Value::Enum(EnumValue {
            ty: ty.clone(),
            variant: variant.clone(),
            fields,
        }));
    }
    if let (Some(Json::String(ty)), Some(Json::Object(f))) = (m.get("record"), m.get("fields")) {
        let mut fields = BTreeMap::new();
        for (id, v) in f {
            fields.insert(id.clone(), from_json(v)?);
        }
        return Ok(Value::Rec(RecordInit {
            ty: ty.clone(),
            fields,
        }));
    }
    if let Some(actor) = m.get("actor") {
        return serde_json::from_value(actor.clone())
            .map(Value::Actor)
            .map_err(|e| e.to_string());
    }
    if let Some(Json::String(msg)) = m.get("error") {
        return Ok(Value::Error(msg.clone()));
    }
    if let (Some(Json::String(id)), Some(Json::String(ty))) = (m.get("ref"), m.get("ty")) {
        let target = ResourceRef::parse_id(id, ty.clone()).ok_or("malformed reference")?;
        return Ok(Value::Ref(RefValue {
            target: Rc::new(target),
            author: author_of(m),
        }));
    }
    if let (Some(Json::String(action)), Some(args)) = (m.get("action"), m.get("args")) {
        return Ok(Value::Action(ActionRef {
            action: action.clone(),
            args: from_json_items(args)?,
            author: author_of(m),
            from: m.get("from").and_then(ref_from_json),
        }));
    }
    Err("an object that is not an encoded value".into())
}

/// Whether two values are equal as the language compares them: by value, payloads included,
/// and references by their target alone (not by the module that made the handle).
pub fn same_value(lhs: &Value, rhs: &Value) -> bool {
    let all = |left: &[Value], right: &[Value]| {
        left.len() == right.len()
            && left
                .iter()
                .zip(right)
                .all(|(one, other)| same_value(one, other))
    };
    match (lhs, rhs) {
        // A reference is the resource it names: its type is read from where it is, so two
        // references of one resource are one, whichever of them was read with its type.
        (Value::Ref(left), Value::Ref(right)) => left.target.same(&right.target),
        (Value::List(left), Value::List(right)) | (Value::Tuple(left), Value::Tuple(right)) => {
            all(left, right)
        }
        (Value::Opt(left), Value::Opt(right)) => match (left, right) {
            (Some(one), Some(other)) => same_value(one, other),
            (None, None) => true,
            _ => false,
        },
        (Value::Enum(left), Value::Enum(right)) => {
            left.ty == right.ty
                && left.variant == right.variant
                && left.fields.len() == right.fields.len()
                && left.fields.iter().all(|(id, value)| {
                    right
                        .fields
                        .get(id)
                        .is_some_and(|other| same_value(value, other))
                })
        }
        (Value::Int(int), Value::Bool(flag)) | (Value::Bool(flag), Value::Int(int)) => {
            *int == i64::from(*flag)
        }
        (Value::Action(left), Value::Action(right)) => {
            left.action == right.action && all(&left.args, &right.args)
        }
        _ => lhs == rhs,
    }
}

/// What a field of type `ty` reads as when a record was never given one and it declares no
/// default.
fn type_default(ty: &Ty) -> Result<Value, String> {
    Ok(match ty {
        Ty::Int => Value::Int(0),
        Ty::Float => Value::Float(0.0),
        Ty::Bool => Value::Bool(false),
        // A date, a time or an identifier a record was never given reads as no text, which is
        // what the store compares a field without one as ([`crate::store::FieldRead::of`]): a
        // filter and a view then agree on it.
        Ty::Text | Ty::Date | Ty::Time | Ty::Identifier => Value::text(""),
        Ty::RichText => Value::Rich(crate::rich::RichValue::default()),
        // A record never given bytes reads as bytes of nothing: a view that counts its output
        // before an engine wrote one counts none rather than failing to read.
        Ty::Bytes => Value::Bytes(Rc::new(Vec::new())),
        // A file a record was never given reads as a file of nothing: a view that shows its
        // name before an action put one there shows no name rather than failing to open.
        Ty::File => Value::File(Rc::new(crate::blob::FileValue::new("", "", 0, ""))),
        Ty::Option(_) => Value::none(),
        // A map reads as the map it is, here as where a field's store gives one.
        Ty::Map(_) => Value::Map(Vec::new()),
        Ty::List(_) | Ty::Set(_) | Ty::Collection(_) => Value::List(Vec::new()),
        Ty::Tuple(items) => Value::Tuple(items.iter().map(type_default).collect::<Result<_, _>>()?),
        Ty::Unit => Value::Unit,
        Ty::Actor
        | Ty::Record(_)
        | Ty::Union(_)
        | Ty::Duration
        | Ty::Action
        | Ty::View
        | Ty::Length(_)
        | Ty::Choice(_)
        | Ty::Enum(_)
        | Ty::Filter(_)
        | Ty::Sort(_)
        | Ty::Result(..)
        | Ty::Response
        | Ty::Json
        | Ty::Error => {
            return Err("the field has no value yet and no default".to_owned());
        }
    })
}

/// What a field of type `ty` reads as when a record was never given one: its declared
/// `default`, or the type's own.
pub(crate) fn declared_default(ty: &Ty, default: Option<&Json>) -> Result<Value, String> {
    match (ty, default) {
        (Ty::Int, Some(j)) => j
            .as_i64()
            .map(Value::Int)
            .ok_or_else(|| "default is not an int".into()),
        (Ty::Float, Some(j)) => j
            .as_f64()
            .map(Value::Float)
            .ok_or_else(|| "default is not a float".into()),
        (Ty::Bool, Some(j)) => j
            .as_bool()
            .map(Value::Bool)
            .ok_or_else(|| "default is not a bool".into()),
        (Ty::Text | Ty::Date | Ty::Time | Ty::Identifier, Some(j)) => j
            .as_str()
            .map(Value::text)
            .ok_or_else(|| "default is not text".into()),
        (Ty::Enum(_), Some(j)) => from_json(j),
        _ => type_default(ty),
    }
}

#[cfg(test)]
mod tests {
    use super::split_id;

    /// A path's step names its field before the item; a reading's key that holds a colon of its
    /// own (an Activity page narrowed to one kind or one record) is the item whole, so the
    /// session is asked for the reading the view named.
    #[test]
    fn a_key_with_a_colon_is_one_item_and_a_field_step_names_its_item() {
        assert_eq!(
            split_id("notes/items:n1"),
            Some(("notes", Some("n1"))),
            "a field's step"
        );
        assert_eq!(
            split_id("root-kxi5h2rb/7page3fb:i01a239c1fb31415bacc3a49e924977c9"),
            Some(("root-kxi5h2rb", Some("i01a239c1fb31415bacc3a49e924977c9"))),
            "a field's id may start with a digit"
        );
        assert_eq!(
            split_id("workspace.activity/feed~this~all-time~kind:tl.so.tilo.tally.Tally~0"),
            Some((
                "workspace.activity",
                Some("feed~this~all-time~kind:tl.so.tilo.tally.Tally~0")
            ))
        );
        assert_eq!(
            split_id("workspace.activity/feed~this~all-time~resource:tl:so.tilo.tally:root-x~0"),
            Some((
                "workspace.activity",
                Some("feed~this~all-time~resource:tl:so.tilo.tally:root-x~0")
            ))
        );
        assert_eq!(
            split_id("workspace.activity/feed~this~all-time~-~0").map(|(_, item)| item),
            Some(Some("feed~this~all-time~-~0"))
        );
    }

    use super::*;

    tilo_test_env::scenario! {
        fn values_and_actions_carry_what_they_were_given;

        phase a_then_does_what_its_first_action_does;
        {
            // A control that answers a message and then clears the box it was typed in acts on the
            // message: what it does is the first action, the second only completing it.
            let answer = ActionRef::new("answer", vec![Value::none()]);
            let clear = ActionRef::new("$set", vec![Value::text("box"), Value::text("")]);
            let press = ActionRef::new(
                THEN_ACTION,
                vec![Value::Action(answer.clone()), Value::Action(clear)],
            );
            assert_eq!(press.acting().action, answer.action);
            // An action that runs nothing of its own is itself.
            assert_eq!(answer.acting().action, "answer");
        }

        phase values_round_trip_through_json;
        {
            let target = ResourceRef::root("d1", "T").item("i-1", "U");
            let v = Value::List(vec![
                Value::Int(3),
                Value::Float(2.0),
                Value::Tuple(vec![Value::text("x"), Value::none()]),
                Value::some(Value::Bool(true)),
                Value::Ref(RefValue {
                    target: Rc::new(target),
                    author: Some(ModuleHash("m".into())),
                }),
                Value::Action(ActionRef::new("a", vec![Value::Int(1)])),
                Value::Enum(EnumValue {
                    ty: "e1".into(),
                    variant: "v1".into(),
                    fields: BTreeMap::from([("f1".to_owned(), Value::text("payload"))]),
                }),
                // A picture's source and a document read as a value: the slots a window keeps
                // for a person hold both, so both must come back as they went in.
                Value::Picture("blob:abc".into()),
                Value::Json(Box::new(serde_json::json!({
                    "columns": ["a", "b"],
                    "rows": [[1, 2], [3, 4]],
                }))),
                // A record value holding records: a trip and its steps, which a field typed as a
                // list of a record type stores as values rather than items.
                Value::Rec(RecordInit {
                    ty: "t1".into(),
                    fields: BTreeMap::from([(
                        "steps".to_owned(),
                        Value::List(vec![Value::Rec(RecordInit {
                            ty: "s1".into(),
                            fields: BTreeMap::from([("said".to_owned(), Value::text("go"))]),
                        })]),
                    )]),
                }),
            ]);
            let json = to_json(&v).unwrap();
            let text = serde_json::to_string(&json).unwrap();
            let back = from_json(&serde_json::from_str(&text).unwrap()).unwrap();
            assert_eq!(back, v);
        }

        phase an_argument_is_plain_json_however_deep_its_lists_and_maps;
        {
            let to = Value::List(vec![Value::Map(vec![(
                Value::text("id"),
                Value::some(Value::Int(2)),
            )])]);
            let none = to_argument(&Value::none()).unwrap();
            assert_eq!(
                (to_argument(&to).unwrap(), none),
                (serde_json::json!([{"id": 2}]), Json::Null)
            );
        }
    }

    tilo_test_env::scenario! {
        fn a_reference_names_its_resource_however_it_was_written;

        phase a_reference_is_the_resource_it_names_whichever_type_it_was_read_with;
        {
            // A reference read where its type is known, and the same one read from an id alone (a
            // row's item, a press): they name one resource, so they compare as one.
            let typed = ResourceRef {
                ty: "U".into(),
                ..ResourceRef::root("d1", "T").item("i-1", "U")
            };
            let bare = ResourceRef::parse_id("d1/i-1", "").expect("an id");
            assert_ne!(typed, bare, "the type is what the store holds of it");
            assert!(typed.same(&bare), "and the resource is the one it names");
            assert!(same_value(
                &Value::Ref(RefValue {
                    target: Rc::new(typed.clone()),
                    author: None,
                }),
                &Value::Ref(RefValue {
                    target: Rc::new(bare),
                    author: Some(ModuleHash("m".into())),
                }),
            ));
            let other = ResourceRef::parse_id("d1/i-2", "").expect("an id");
            assert!(!typed.same(&other), "another item is another resource");
        }

        phase reference_ids_parse_back;
        {
            let r = ResourceRef::root("d1", "T").item("i-1", "U");
            assert_eq!(r.id_string(), "d1/i-1");
            assert_eq!(ResourceRef::parse_id(&r.id_string(), "U"), Some(r));
        }

        phase a_path_written_before_items_were_flat_reads_as_its_last_item;
        {
            let r = ResourceRef::root("d1", "T").item("i-2", "U");
            assert_eq!(
                ResourceRef::parse_id("d1/f:i-1/g:i-2", "U"),
                Some(r.clone())
            );
            assert_eq!(flat_id("d1/f:i-1/g:i-2"), "d1/i-2");
            assert_eq!(flat_id("d1"), "d1");
            assert_eq!(ResourceRef::parse_id("/f:i", "U"), None);
            let old = serde_json::json!({
                "doc": "d1",
                "path": [{"field": "f", "item": "i-1"}, {"field": "g", "item": "i-2"}],
                "ty": "U",
            });
            assert_eq!(serde_json::from_value::<ResourceRef>(old).unwrap(), r);
            let json = serde_json::to_value(&r).unwrap();
            assert_eq!(serde_json::from_value::<ResourceRef>(json).unwrap(), r);
        }

        phase an_apps_preferences_are_one_document_under_the_settings;
        {
            // `settings/apps/<app>` names one document, not the item `<app>` of `settings/apps`:
            // an app's preferences are the settings service's own record.
            let prefs = ResourceRef::root("settings/apps/so.tilo.notes", "so.tilo.notes#Preferences");
            assert_eq!(
                ResourceRef::parse_id(&prefs.id_string(), "so.tilo.notes#Preferences"),
                Some(prefs.clone())
            );
            assert_eq!(flat_id(&prefs.id_string()), prefs.id_string());
            // A settings section is one step, as it reads today.
            assert_eq!(
                flat_id("settings/appearance"),
                "settings/appearance"
            );
        }

        phase a_published_address_names_the_resource_inside_it;
        {
            // An action's answer names what it made by its published address
            // (`tl:<app>:<id>`): a caller that parses it reads the resource the address names.
            assert_eq!(
                ResourceRef::parse_id("tl:so.tilo.notes:root-abc/i-1", "U"),
                Some(ResourceRef::root("root-abc", "T").item("i-1", "U"))
            );
            assert_eq!(
                ResourceRef::parse_id("tl:so.tilo.notes:root-abc", "T"),
                Some(ResourceRef::root("root-abc", "T"))
            );
            // Another app's resource is named here by its published address, which its
            // reading is kept under: an item listed in that reading keeps it too.
            let listed = ResourceRef::parse_id("tl:so.tilo.notes:root-abc/i-1", "so.tilo.notes#U")
                .expect("an address");
            assert_eq!(listed.doc, "tl:so.tilo.notes:root-abc");
            assert_eq!(listed.id_string(), "tl:so.tilo.notes:root-abc/i-1");
        }
    }
}
