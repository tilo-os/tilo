//! A resource kind's public surface as data: its verbs with their
//! parameters, kinds and the value each answers with, and its fields with
//! their schema. An app's `surface.toml` holds it (written by `tilolang
//! surface` from the code), and it is what a receiver without the app knows
//! about the app's changes, and what another language compiles its actions
//! and types against.
//!
//! The file keeps what receipt and the storage check need. The labels,
//! descriptions, field titles and owners the code reports are for people and
//! history; `tilolang surface` leaves them out of the file, so they read as
//! empty here.

use serde::{Deserialize, Serialize};

use crate::PathStep;
pub use crate::field_type::{FieldType, NamedType, TypeCase, TypeField, TypeSet};
use tilo_action_types::ActionKind;

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes the field by reference"
)]
const fn is_false(value: &bool) -> bool {
    !*value
}

/// The record unit, as footprints and unit indexes name it.
pub const RESOURCE_UNIT: &str = "record";

/// The verb of a change that writes a record's content directly, with no finer action: typing
/// in a cell, a list splice made from the window. The framework stamps such a change with it.
pub const TYPE_VERB: &str = "type";

/// The verbs the framework writes under on every record kind, which no app's action publishes:
/// a direct content edit ([`TYPE_VERB`]). A storage migration is the store's own verb
/// ([`crate::stamp::Stamp::MIGRATE_VERB`]), which no surface declares.
pub const CONTENT_VERBS: [&str; 1] = [TYPE_VERB];

/// Whether `verb` is one of the direct edits, which write a field or a paragraph with no
/// action of the app's running: a bound control's edit of a field (`edit-text`, `edit-flag`),
/// a paragraph edit (`edit-block`, `insert-block`, `delete-block`), and the framework's content
/// edit ([`TYPE_VERB`]). A change under one of them changes only the fields that offer an edit.
#[must_use]
pub fn direct_edit(verb: &str) -> bool {
    matches!(
        verb,
        TYPE_VERB | "edit-text" | "edit-flag" | "edit-block" | "insert-block" | "delete-block"
    )
}

/// The resource kinds the platform publishes on every app's surface rather than the app itself:
/// the tilolang host, the person's place in an app, and the record an outside effect waits in.
/// A program reaches them through the host, never as the app's own records, so they are neither
/// types of the generated SDK nor resources of the API's description.
pub const PLATFORM_KINDS: [&str; 3] = ["tl.host", "tilolang.personal", "tilolang.effect"];

/// Whether `kind` is one the platform publishes rather than the app ([`PLATFORM_KINDS`]).
#[must_use]
pub fn platform_kind(kind: &str) -> bool {
    PLATFORM_KINDS.contains(&kind)
}

/// The key under which a record of a reading that is a resource of its own (a Wi-Fi network in
/// the network's reading) carries its address. Its type declares it as a field of that name,
/// typed [`FieldType::Resource`] of the record's kind, and the kind's own surface lists the
/// actions offered on it: a caller of another language calls them on that address, the way any
/// caller does, so a row's `join` is its own action and never a root action taking its name.
pub const ADDRESS_KEY: &str = "$address";

/// The public surface of one resource kind. See the module docs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Surface {
    pub kind: String,
    pub label: String,
    /// The storage version (`#[resource(version = N)]`).
    pub version: u32,
    /// A record of the person's own, kept in their store rather than the
    /// workspace of the window showing it: one the app declares with itself
    /// (its `ResourceApp::PERSON_RESOURCES`, as `PersonKind::profile`). Only
    /// the kinds an app's surface marks so may it keep in, or read from, the
    /// person's store.
    #[serde(default, skip_serializing_if = "is_false")]
    pub person: bool,
    /// Who reads a record of the kind, when not every member of the workspace (core.md, "One set
    /// of resources per workspace"): each record is sealed to exactly its readers' key group, and
    /// the store works out who they are ([`ReaderRule`]). Absent for a kind every member reads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub readers: Option<ReaderRule>,
    /// Absent from a surface file that lists none.
    #[serde(default)]
    pub verbs: Vec<VerbSurface>,
    /// Every stored field, depth first; empty for a resource without a
    /// model shape.
    #[serde(default)]
    pub fields: Vec<FieldSurface>,
    /// The records and enums its fields' types name ([`FieldType::Named`]),
    /// each declared once, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub types: Vec<NamedType>,
    /// The actions that show something in a window of the app (its view
    /// effects), on whatever resource of it they are invoked: a row the app
    /// publishes for one person or item as much as the app itself. A closed
    /// app asked for one is started with a window.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shows: Vec<String>,
    /// When a resource of the kind is a live activity (a track playing, a timer running), and
    /// the view that shows it then; `None` for a kind that never is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live: Option<LiveSurface>,
    /// Each of its fields is written by its own setter, `set-<field>`, and
    /// by no field edit: the setters follow from the fields
    /// ([`Self::with_setters`]), as a settings section publishes them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub setters: bool,
}

/// When a resource of a kind is live, as the resource index keeps it: what its type says
/// (`live when state == .playing`) as filters over the fields the index holds, every one of
/// which holds of a live resource.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LiveSurface {
    /// The store's filters (`collab_types::store::Filter`) as JSON: this crate does not know the
    /// store's types, and the store reads them back when it declares the kind.
    pub when: serde_json::Value,
    /// The name of the view the shell shows a live resource with.
    pub view: String,
}

pub use tilo_action_policy::ReaderRule;

/// One verb.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VerbSurface {
    pub id: String,
    /// The name the action API offers this action by, where that is not `id`: a tilolang app
    /// offers its actions by the name its code declares (`new_note`), while a change of one
    /// claims the id the declaration keeps (`qymo5lg2`), which is what a receiver holding the
    /// surface decides it by. Empty where the two are the same, as for a native verb.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub kind: ActionKind,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub destructive: bool,
    /// It records a message someone received, so an incoming-message
    /// trigger fires on its changes
    /// ([`INCOMING_MESSAGE_TAG`](crate::INCOMING_MESSAGE_TAG)).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub incoming_message: bool,
    /// Left out of a surface file when it takes none.
    #[serde(default)]
    pub params: Vec<ParamSurface>,
    /// What it answers its caller with, when it answers a value: a read
    /// effect's fields, a verb's record. Absent when it answers nothing or a
    /// job.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub returns: Option<ReturnsSurface>,
    /// The units it writes (`tilo_resource::footprint`), when more than the
    /// record unit.
    #[serde(default = "record_unit", skip_serializing_if = "only_resource")]
    pub writes: Vec<String>,
    /// The field it sits under in the tree (`#[action(field = "...")]`): a
    /// comment verb under the comments it writes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// The tags its declaration carries ([`crate::SECRET_ANSWER_TAG`], the audience's
    /// [`crate::AGENTS_AUDIENCE_TAG`]): what a host reading the surface knows of the action
    /// without running the app.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// The outside capabilities its code can queue (`smtp.send`), as its `outside(...)` calls
    /// name them: a change that writes an entry for one is admitted only from a verb that
    /// declares it (a tilolang app's surface), so what an app may reach beyond the workspace is
    /// known before any of its code runs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outside: Vec<String>,
    /// Whether its code can tell a person something (`notify(...)`): a change that writes a
    /// notice is admitted only from a verb that says so.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub notice: bool,
    /// On the surface's origin verb ([`crate::stamp::Stamp::ORIGIN_VERB`]): the outside
    /// service kind the surface's records are of, as its type declares it (`imap.message`).
    /// `None` for every other verb, and for a surface whose records no service keeps in step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
}

fn stored_value() -> String {
    STORED_VALUE.to_owned()
}

impl VerbSurface {
    /// The name the action API offers this action by: [`Self::name`], or [`Self::id`] where the
    /// two are the same.
    #[must_use]
    pub fn offered(&self) -> &str {
        if self.name.is_empty() {
            &self.id
        } else {
            &self.name
        }
    }

    /// Whether the store writes this verb itself rather than an app declaring it as an action a
    /// caller invokes: the framework's content edit on every kind ([`CONTENT_VERBS`]) and the
    /// store's migration ([`Stamp::MIGRATE_VERB`]).
    #[must_use]
    pub fn is_store_verb(&self) -> bool {
        let action = self.offered();
        CONTENT_VERBS.contains(&action) || action == crate::stamp::Stamp::MIGRATE_VERB
    }

    /// Whether this is the platform's or the framework's own verb rather than an action a
    /// caller invokes: the store's verbs ([`Self::is_store_verb`]), the names the platform
    /// writes with `$` (`$create`, `$send`, `$settle`), and the bound-control edits a host
    /// declares without the prefix (`edit-text`, `edit-flag`). A paragraph edit is a direct edit
    /// ([`direct_edit`]) a caller runs, so it stays a method and a handed-on action.
    #[must_use]
    pub fn is_platform(&self) -> bool {
        let action = self.offered();
        self.is_store_verb()
            || action.starts_with('$')
            || matches!(action, "edit-text" | "edit-flag")
    }
}

/// How a field holding a plain value is stored.
pub const STORED_VALUE: &str = "value";

fn record_unit() -> Vec<String> {
    vec![RESOURCE_UNIT.to_owned()]
}

fn only_resource(units: &[String]) -> bool {
    units == [RESOURCE_UNIT]
}

/// One parameter of a verb.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParamSurface {
    pub name: String,
    pub required: bool,
    /// Its JSON Schema, from its type.
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub schema: serde_json::Value,
    /// Its type ([`FieldType`]), its named records and enums declared in
    /// the surface's types; left out of a file, and absent from one written
    /// before parameters had it, when the schema says all there is.
    #[serde(
        rename = "type",
        default,
        skip_serializing_if = "FieldType::is_any",
        deserialize_with = "crate::field_type::field_type_or_text"
    )]
    pub ty: FieldType,
    /// The parameter this one is a field of on the wire: a parameter that is a plain record
    /// of named fields is published as those fields, and a call's arguments for them travel
    /// nested under its name again ([`nest_arguments`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within: Option<String>,
}

/// What an action answers its caller with: its JSON Schema, and its type
/// ([`FieldType`]) with the records and enums it names declared in the
/// surface's types.
///
/// A surface is what another language compiles against, so the value an
/// action gives back has to be described as precisely as it takes: a script
/// reads the fields of a PDF's form without opening the PDF.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReturnsSurface {
    /// Its JSON Schema, from its type.
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub schema: serde_json::Value,
    /// Its type, left out when the schema says all there is (`any`).
    #[serde(
        rename = "type",
        default,
        skip_serializing_if = "FieldType::is_any",
        deserialize_with = "crate::field_type::field_type_or_text"
    )]
    pub ty: FieldType,
}

/// The type a parameter is published as, from its wire type. A resource is a resource of the
/// kind it names, or of any kind: code passes the value it has, never its id's text. An object
/// or a list says nothing more than its schema does ([`FieldType::Any`]).
#[must_use]
pub fn param_type(param: &crate::ActionParam) -> FieldType {
    use crate::ParamType;
    match param.ty {
        ParamType::Text | ParamType::DateTime => FieldType::Text,
        ParamType::Secret => FieldType::Secret,
        ParamType::Resource => {
            FieldType::Resource(param.resource_kind().unwrap_or_default().to_owned())
        }
        ParamType::Integer => FieldType::Int,
        ParamType::Number => FieldType::Float,
        ParamType::Boolean => FieldType::Bool,
        // A list or object whose schema says what it holds is typed by it, so code can give it
        // (`List<Text>`); one that says nothing is any JSON value.
        ParamType::Object | ParamType::Array => param
            .schema
            .as_deref()
            .map_or(FieldType::Any, FieldType::from_schema),
    }
}

/// `action` as a verb taking `params`: its id and kind, and whether it destroys. The words a
/// person reads of it are the catalogue's, not the surface's.
#[must_use]
pub fn verb_of(action: &crate::ActionSpec, params: Vec<ParamSurface>) -> VerbSurface {
    VerbSurface {
        id: action.id.clone(),
        name: String::new(),
        label: String::new(),
        description: None,
        kind: action.contract.settled_kind(),
        destructive: action.contract.risk == crate::RiskLevel::Destructive,
        incoming_message: false,
        params,
        returns: result_of(&action.contract.result),
        writes: record_unit(),
        field: None,
        tags: Vec::new(),
        outside: Vec::new(),
        notice: false,
        origin: None,
    }
}

/// What an action answers, as its surface says it: a call the surface declares a result for
/// reads it back in tilolang.
fn result_of(result: &crate::ResultSpec) -> Option<ReturnsSurface> {
    match result {
        crate::ResultSpec::Json { schema } => Some(ReturnsSurface {
            schema: schema.clone(),
            ty: crate::field_type::FieldType::from_schema(schema),
        }),
        crate::ResultSpec::None | crate::ResultSpec::Resource { .. } | crate::ResultSpec::Job => {
            None
        }
    }
}

/// The resource `spec` as a surface: its kind and a verb for each of its actions, each
/// parameter typed by its wire type ([`param_type`]). What a provider publishing it at a fixed
/// address is compiled against: it stores no fields, so its verbs are called at that address.
#[must_use]
pub fn of_resource(spec: &crate::ResourceSpec) -> Surface {
    let verbs = spec
        .actions
        .iter()
        .map(|action| {
            let params = action
                .params()
                .iter()
                .map(|param| ParamSurface {
                    name: param.name.to_string(),
                    required: param.required,
                    schema: serde_json::Value::Null,
                    ty: param_type(param),
                    within: None,
                })
                .collect();
            verb_of(action, params)
        })
        .collect();
    Surface {
        kind: spec.kind.clone(),
        label: String::new(),
        version: 0,
        person: false,
        readers: None,
        verbs,
        fields: Vec::new(),
        types: Vec::new(),
        shows: Vec::new(),
        live: None,
        setters: false,
    }
}

/// The arguments of a call of `verb`, as `(name, value)`, with each argument of a parameter
/// published as a field of another ([`ParamSurface::within`]) nested back under that
/// parameter's name: what the action's API reads.
#[must_use]
pub fn nest_arguments(
    verb: &VerbSurface,
    arguments: Vec<(String, serde_json::Value)>,
) -> serde_json::Map<String, serde_json::Value> {
    let mut out = serde_json::Map::new();
    for (name, value) in arguments {
        let within = verb
            .params
            .iter()
            .find(|param| param.name == name)
            .and_then(|param| param.within.clone());
        match within {
            Some(outer) => {
                let nested = out
                    .entry(outer)
                    .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
                if let serde_json::Value::Object(fields) = nested {
                    fields.insert(name, value);
                }
            }
            None => {
                out.insert(name, value);
            }
        }
    }
    out
}

/// One stored field.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is one mark a committed surface file writes for the field, read on its own"
)]
pub struct FieldSurface {
    /// Where it is: stored keys from the root, `*` for every item of a
    /// collection (`snippets.*.title`).
    pub path: String,
    /// The record type it belongs to, kebab case.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub owner: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// How it is stored: `value` (left out of a surface file), `record` or
    /// `collection`.
    #[serde(default = "stored_value")]
    pub stored: String,
    /// Its type ([`FieldType`]); a surface file written before the
    /// vocabulary holds its Rust type's text, read as
    /// [`FieldType::from_rust_text`].
    #[serde(
        rename = "type",
        deserialize_with = "crate::field_type::field_type_or_text"
    )]
    pub ty: FieldType,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub readonly: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unit: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub label: bool,
    /// Set only whole: a change inside it could weaken the person's security,
    /// so its setter takes no edit inside it ([`Surface::with_setters`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole: bool,
    /// A text whose concurrent edits merge character by character: two people typing in it at
    /// once both keep what they typed. Without it a text is one value, and of two concurrent
    /// writes one stands.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub merges: bool,
    /// The schema of the field's own operations, for a type with its own
    /// vocabulary (rich text).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ops: Option<serde_json::Value>,
}

/// A map field of a declared kind, keeping its items under their keys: `path`, the record type
/// `owner` it belongs to, and the `title` a person reads it by.
#[must_use]
pub fn map_field(path: &str, owner: &str, title: &str) -> FieldSurface {
    FieldSurface {
        path: path.to_owned(),
        owner: owner.to_owned(),
        title: title.to_owned(),
        stored: "value".to_owned(),
        ty: FieldType::Map(Box::new(FieldType::Any)),
        readonly: false,
        unit: false,
        label: false,
        whole: false,
        merges: false,
        ops: None,
    }
}

/// Whether `field` offers an edit: it is stored, and neither it nor a field above it read-only.
/// The one field-level check a store's direct-edit verb and a peer make of a write inside the
/// record unit, so neither judges a field the other refuses.
#[must_use]
pub fn field_editable(fields: &[FieldSurface], field: &FieldSurface) -> bool {
    !fields.iter().any(|candidate| {
        candidate.readonly
            && (field.path == candidate.path
                || field.path.starts_with(&format!("{}.", candidate.path)))
    })
}

/// The value a collection or keyed map stores each item under, inside its entry.
const ITEM_VALUE: &str = "v";

/// The stored field the keys of `path` (from the record's root) reach: the deepest one, an item
/// of a collection or keyed map read as the `*` its paths name and the value key it stores each
/// item under left out. `None` for a path no stored field names.
#[must_use]
pub fn field_at<'a>(fields: &'a [FieldSurface], path: &[PathStep]) -> Option<&'a FieldSurface> {
    let mut dotted = String::new();
    let mut found = None;
    let mut collection = false; // the field the last step reached holds items
    let mut item = false; // the last step was one of those items
    for step in path {
        let (part, was_item) = match step {
            PathStep::Field(key) if item && key == ITEM_VALUE => {
                item = false;
                continue;
            }
            PathStep::Item(_) | PathStep::Key(_) | PathStep::Cell(..) => ("*", true),
            PathStep::Field(key) if collection => ("*", true),
            PathStep::Field(key) => (key.as_str(), false),
        };
        if !dotted.is_empty() {
            dotted.push('.');
        }
        dotted.push_str(part);
        let reached = fields.iter().find(|field| field.path == dotted);
        found = reached.or(found);
        collection =
            reached.is_some_and(|field| matches!(field.stored.as_str(), "collection" | "keyed"));
        item = was_item;
    }
    found
}

/// Whether the stored `fields` offer an edit at `path`: [`Surface::editable`] read from them.
/// Reactions are the exception: their only edits record who invoked them, so they forge nothing
/// a read-only field protects.
#[must_use]
pub fn field_editable_at(fields: &[FieldSurface], path: &[PathStep]) -> bool {
    field_at(fields, path)
        .is_some_and(|field| field.ty.is_reactions() || field_editable(fields, field))
}

/// Whether the record unit offers a whole-record edit: it stores a field, and every field it
/// stores outside a storage unit of its own offers an edit. A record unit holding a read-only
/// field changes only by the verbs that write it.
#[must_use]
pub fn record_unit_editable(fields: &[FieldSurface]) -> bool {
    let in_unit = |path: &str| {
        let under = |unit: &FieldSurface| path.starts_with(&format!("{}.", unit.path));
        fields
            .iter()
            .any(|unit| unit.unit && (path == unit.path || under(unit)))
    };
    let mut stored = fields
        .iter()
        .filter(|field| !in_unit(&field.path))
        .peekable();
    stored.peek().is_some() && stored.all(|field| field_editable(fields, field))
}

/// The verb `id`, `label`led, that a change of a record's content names.
#[must_use]
pub fn content_verb(id: &str, label: &str) -> VerbSurface {
    VerbSurface {
        id: id.to_owned(),
        name: String::new(),
        label: label.to_owned(),
        description: None,
        kind: tilo_action_types::ActionKind::Undoable,
        destructive: false,
        incoming_message: false,
        params: Vec::new(),
        returns: None,
        writes: Vec::new(),
        field: None,
        tags: Vec::new(),
        outside: Vec::new(),
        notice: false,
        origin: None,
    }
}

/// The verb that sets the field `key` whole: `set-<key>`, in kebab case.
#[must_use]
pub fn setter_id(key: &str) -> String {
    format!("set-{}", key.replace('_', "-"))
}

/// What a receiver without the app reads from its surface: each verb's kind
/// and tree field, which paths offer field edits, and which storage units
/// an action may write (`*` for any item).
impl Surface {
    /// This surface with a setter of each of its own fields that is not read
    /// only and has no declared verb of the setter's id, as a settings section
    /// publishes them: [`setter_id`], taking the field's whole new `value` (not
    /// for a collection or a keyed map, which change item by item) and, unless
    /// the field is set only [`FieldSurface::whole`], an `edit` inside it.
    #[must_use]
    pub fn with_setters(mut self) -> Self {
        let setters: Vec<VerbSurface> = self
            .fields
            .iter()
            .filter(|field| !field.readonly && !field.path.contains('.'))
            .map(|field| (setter_id(&field.path), field))
            .filter(|(id, _)| !self.verbs.iter().any(|verb| verb.id == *id))
            .map(|(id, field)| {
                let param = |name: &str, ty: FieldType| ParamSurface {
                    name: name.to_owned(),
                    required: false,
                    schema: serde_json::Value::Null,
                    ty,
                    within: None,
                };
                let mut params = Vec::new();
                if !matches!(field.stored.as_str(), "collection" | "keyed") {
                    params.push(param("value", field.ty.clone()));
                }
                if !field.whole {
                    params.push(param("edit", FieldType::Any));
                }
                VerbSurface {
                    id,
                    name: String::new(),
                    label: format!("Set {}", field.path.replace('_', " ")),
                    description: None,
                    kind: ActionKind::Undoable,
                    destructive: false,
                    incoming_message: false,
                    params,
                    returns: None,
                    writes: vec![RESOURCE_UNIT.to_owned()],
                    field: None,
                    tags: Vec::new(),
                    outside: Vec::new(),
                    notice: false,
                    origin: None,
                }
            })
            .collect();
        self.verbs.extend(setters);
        self
    }

    /// The named type `name` of [`Self::types`].
    #[must_use]
    pub fn named(&self, name: &str) -> Option<&NamedType> {
        self.types.iter().find(|ty| ty.name == name)
    }

    /// The kind of the verb `action` and the field it sits under, or `None`
    /// when the app publishes no such verb.
    #[must_use]
    pub fn verb(&self, action: &str) -> Option<(ActionKind, Option<String>)> {
        self.verbs
            .iter()
            .find(|verb| verb.id == action)
            .map(|verb| (verb.kind, verb.field.clone()))
    }

    /// Whether the field at `path` offers edits: stored, and neither it nor
    /// a field above it read-only.
    #[must_use]
    pub fn editable(&self, path: &[PathStep]) -> bool {
        field_editable_at(&self.fields, path)
    }

    /// The storage unit a field edit at `path` writes: the field's unit, an
    /// item of a unit collection, else the record (the empty path).
    #[must_use]
    pub fn edit_unit(&self, path: &[PathStep]) -> Vec<PathStep> {
        let mut dotted = String::new();
        let mut unit = Vec::new();
        for (index, step) in path.iter().enumerate() {
            let PathStep::Field(key) = step else {
                if !dotted.is_empty() {
                    dotted.push('.');
                }
                dotted.push('*');
                continue;
            };
            if !dotted.is_empty() {
                dotted.push('.');
            }
            dotted.push_str(key);
            let Some(field) = self.fields.iter().find(|field| field.path == dotted) else {
                continue;
            };
            if field.unit {
                let through = if matches!(field.stored.as_str(), "collection" | "keyed") {
                    index.saturating_add(2)
                } else {
                    index.saturating_add(1)
                };
                unit = path.iter().take(through).cloned().collect();
            }
        }
        unit
    }

    /// The units the verb `action` may write, on the item `item` when it
    /// acts on one: the record (the empty path), its item's unit, and the
    /// units of the fields it declares, `*` for any item.
    #[must_use]
    pub fn footprint(&self, action: &str, item: Option<&str>) -> Vec<Vec<PathStep>> {
        let Some(verb) = self.verbs.iter().find(|verb| verb.id == action) else {
            return Vec::new();
        };
        verb.writes
            .iter()
            .map(|unit| {
                if unit == RESOURCE_UNIT {
                    return Vec::new();
                }
                match unit.strip_suffix(".*") {
                    Some(field) => vec![
                        PathStep::Field(field.to_owned()),
                        PathStep::Item(item.unwrap_or("*").to_owned()),
                    ],
                    None => vec![PathStep::Field(unit.clone())],
                }
            })
            .collect()
    }
}
