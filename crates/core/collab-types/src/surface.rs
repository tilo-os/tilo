//! An app's public surface as a receiver reads it: the compiled form
//! (`surface.json`) its package ships, kept as content by hash.
//!
//! A signed op names the surface its changes are decided against
//! ([`crate::SignedOp::surface`]). A surface is kept and addressed in one
//! form ([`canonical`]): its JSON with every object's keys in order and no
//! insignificant whitespace, so the same surface always has one address. An
//! author writes `surface.toml`; only the build tools compile it
//! (`tilo-surface-compile`), and everything the system commits, addresses,
//! hashes and sends is the compiled form. A receiver reads those bytes from
//! its content store by that hash (`tilo-content`: they reach a device from
//! the registry or its peers as any content does), parses them once, and
//! decides each change's claim against the resource it names
//! ([`crate::receipt::ReceiptSurface`]). Until the bytes are here the op is
//! held.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

use serde::Deserialize;
use tilo_action_types::ActionKind;
use tilo_actions::surface::{FieldType, NamedType, ParamSurface, Surface, VerbSurface};
use tilo_actions::{
    ActionAddress, ActionContract, ActionDescriptor, ActionParam, ActionState, Collects,
    ExecutionLocus, InputSpec, OperationKind, ParamType, PathStep, RiskLevel,
};
use tilo_lock::MutexRecover;

use crate::claim::{ClaimedAction, UnitPath};
use crate::receipt::{ReceiptSurface, SurfaceSource, WrittenDocument};

/// The item step for any item in a footprint.
pub const ANY_ITEM: &str = "*";

/// The record the host creates for a verb declaring `notify` on its signed surface.
pub const HOST_NOTICE_KIND: &str = "tl.tilo.host.Notice";

/// The key a collection stores each item's value under, inside its entry.
const ITEM_VALUE: &str = "v";

/// The bytes a surface is kept and addressed by: `value` as JSON, every
/// object's keys in order, so the same surface has one address however it was
/// written.
#[must_use]
pub fn canonical(value: &serde_json::Value) -> String {
    tilo_canonical_json::to_string(value)
}

/// [`canonical`] of `json`, when it is JSON.
#[must_use]
pub fn canonical_json(json: &str) -> Option<String> {
    serde_json::from_str(json)
        .ok()
        .map(|value| canonical(&value))
}

/// An app's surface file: every resource kind it publishes.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SurfaceFile {
    pub resources: Vec<Surface>,
    /// The resource kinds of other apps this app reads (`reads = [kind]`):
    /// a declared, read-only, live join to their records. The app changes
    /// them only by invoking their actions.
    #[serde(default)]
    pub reads: Vec<String>,
}

impl SurfaceFile {
    /// Read the compiled form of a surface (`surface.json`, written by
    /// `tilo_resource::committed_surface!` for a built-in app and compiled
    /// by the build tools from an author's `surface.toml`).
    ///
    /// # Errors
    /// Bytes that are not the canonical compiled form of a surface: the
    /// authored TOML included, which has no address the system gave it.
    pub fn compiled(bytes: &[u8]) -> Result<Self, String> {
        let text = std::str::from_utf8(bytes).map_err(|error| error.to_string())?;
        Self::from_json(text)
    }

    /// [`Self::compiled`] over text.
    ///
    /// # Errors
    /// `json` that is not the canonical compiled form of a surface.
    pub fn from_json(json: &str) -> Result<Self, String> {
        let value: serde_json::Value = serde_json::from_str(json).map_err(|error| {
            format!("not the compiled form of a surface (canonical JSON): {error}")
        })?;
        if canonical(&value) != json {
            return Err("not the canonical compiled form of a surface".to_owned());
        }
        serde_json::from_value(value).map_err(|error| error.to_string())
    }

    /// Whether this app declares that it reads a resource kind of the app
    /// whose surface is `other`.
    #[must_use]
    pub fn reads_any_of(&self, other: &Self) -> bool {
        other
            .resources
            .iter()
            .any(|surface| self.reads.contains(&surface.kind))
    }

    /// The resource `kind` names.
    #[must_use]
    pub fn resource(&self, kind: &str) -> Option<&Surface> {
        self.resources.iter().find(|surface| surface.kind == kind)
    }

    /// The app's own resource, the first it declares: the record an app writes whole and a
    /// change names no kind of (a native edit, an undo, a creation). A change to a resource
    /// store's document names the kinds of the records it writes, and is never resolved here.
    #[must_use]
    pub fn own_resource(&self) -> Option<&Surface> {
        self.resources.first()
    }

    /// The actions the package `app` offers with no record in hand: the verbs its surface
    /// declares on its package kind (`tl.<app>`), which the build writes from the actions that
    /// take no target. These are what a catalogue can list before any instance of the app has
    /// run. An action on a record of the app's names a record the instance has and is the
    /// running instance's to publish, with what its code says applies there; this is what the
    /// install already knows. `app_name` labels the rows as the app does.
    #[must_use]
    pub fn package_actions(&self, app: &str, app_name: &str) -> Vec<ActionDescriptor> {
        let package_kind = format!("tl.{app}");
        let Some(package) = self
            .resources
            .iter()
            .find(|surface| surface.kind == package_kind)
        else {
            return Vec::new();
        };
        let mut named = std::collections::BTreeSet::new();
        package
            .verbs
            .iter()
            .filter(|verb| named.insert(verb.offered()))
            .map(|verb| package_action(app, app_name, package, verb))
            .collect()
    }
}

/// One action the package `app` offers with no record in hand, addressed on the package's own
/// resource: what [`SurfaceFile::package_actions`] lists before an instance of the app runs.
fn package_action(
    app: &str,
    app_name: &str,
    package: &Surface,
    verb: &VerbSurface,
) -> ActionDescriptor {
    let label = if verb.label.is_empty() {
        verb.offered().to_owned()
    } else {
        verb.label.clone()
    };
    let params: Vec<ActionParam> = verb
        .params
        .iter()
        .map(|param| owned_param(param, &package.types))
        .collect();
    // The instance's own row is a document action under the contract its class names, which a
    // destructive one settles as the deletion it is; the same here, so publishing changes the
    // row's state and not what the action is.
    let mut contract = ActionContract::for_operation(OperationKind::Document);
    contract.kind = verb.kind;
    if verb.destructive {
        contract.risk = RiskLevel::Destructive;
        contract.kind = contract.deletion_kind();
        contract.settle_confirmation();
    }
    // The tags its declaration carries, as the instance's own contract carries them: among them
    // who it is listed for, so a listing offers this row to the same people and agents.
    contract.tags.clone_from(&verb.tags);
    ActionDescriptor {
        address: ActionAddress::new(format!("tl:{app}"), verb.offered()),
        semantic_identity: None,
        resource_kind: package.kind.clone(),
        resource_label: app_name.to_owned(),
        action_label: label.clone(),
        keywords: Vec::new(),
        did: None,
        icon: None,
        description: verb.description.clone(),
        state: ActionState::default(),
        locus: ExecutionLocus::ClientLocal,
        kind: OperationKind::Document,
        contract,
        input: if params.is_empty() {
            InputSpec::None
        } else {
            InputSpec::Text {
                prompt: label,
                placeholder: String::new(),
                collects: Collects::Words,
            }
        },
        params,
        view: None,
    }
}

/// One parameter of an offered action, typed as its surface declares it.
fn owned_param(param: &ParamSurface, types: &[NamedType]) -> ActionParam {
    let ty = param_type(&param.ty, &param.schema, types);
    let description = param
        .schema
        .get("description")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let mut owned = if param.required {
        ActionParam::required_owned(param.name.clone(), ty, description)
    } else {
        ActionParam::optional_owned(param.name.clone(), ty, description)
    };
    if !param.schema.is_null() {
        owned.schema = Some(Arc::new(param.schema.clone()));
    }
    owned
}

/// The parameter type a surface field type stands for; a value the surface describes no type
/// for is read from its schema.
fn param_type(ty: &FieldType, schema: &serde_json::Value, types: &[NamedType]) -> ParamType {
    match ty {
        FieldType::Any | FieldType::Json => tilo_actions::params::param_type_of(schema),
        FieldType::Secret => ParamType::Secret,
        FieldType::Int => ParamType::Integer,
        FieldType::Float | FieldType::Duration => ParamType::Number,
        FieldType::Bool => ParamType::Boolean,
        FieldType::Resource(_) => ParamType::Resource,
        FieldType::List(_)
        | FieldType::Set(_)
        | FieldType::Collection(_)
        | FieldType::Union(_)
        | FieldType::Reactions
        | FieldType::Outbox(_) => ParamType::Array,
        FieldType::Map(_) => ParamType::Object,
        FieldType::Option(inner) => param_type(inner, schema, types),
        // A named value's shape is its declaration's: an enum is typed in, a record filled.
        FieldType::Named(name) => types
            .iter()
            .find(|named| named.name == *name)
            .filter(|named| !named.is_enum())
            .map_or(ParamType::Text, |_| ParamType::Object),
        FieldType::Text
        | FieldType::RichText
        | FieldType::Date
        | FieldType::Time
        | FieldType::Identifier
        | FieldType::Actor => ParamType::Text,
    }
}

pub use tilo_actions::surface::{field_editable, field_editable_at, record_unit_editable};

/// One resource kind of a surface file, as receipt decides against it.
#[derive(Clone, Debug)]
pub struct KindSurface {
    resource: Arc<Surface>,
    /// Store actions on other resources in the same file that return this kind.
    producers: Vec<String>,
    /// Record actions on a kind that owns this one, by declaration id.
    parent_actions: BTreeMap<String, (ActionKind, String)>,
    record_editable: bool,
}

impl KindSurface {
    /// A single declaration, with no other resources to produce it.
    #[must_use]
    pub fn new(resource: Arc<Surface>) -> Self {
        Self {
            record_editable: record_unit_editable(&resource.fields),
            resource,
            producers: Vec::new(),
            parent_actions: BTreeMap::new(),
        }
    }

    fn from_file(file: &SurfaceFile, resource: &Surface, in_store: bool) -> Self {
        let producers = file
            .resources
            .iter()
            .filter(|owner| owner.kind != resource.kind)
            .flat_map(|owner| &owner.verbs)
            .filter(|verb| {
                verb.kind == ActionKind::Undoable
                    && matches!(verb.returns.as_ref().map(|answer| &answer.ty),
                    Some(FieldType::Resource(kind)) if kind == &resource.kind)
            })
            .map(|verb| verb.id.clone())
            .collect();
        let parent_actions = if in_store && resource.kind == HOST_NOTICE_KIND {
            notice_actions(file)
        } else if in_store {
            parent_actions(file, resource)
        } else {
            BTreeMap::new()
        };
        Self {
            parent_actions,
            record_editable: if in_store {
                store_record_editable(file, resource)
            } else {
                record_unit_editable(&resource.fields)
            },
            resource: Arc::new(resource.clone()),
            producers,
        }
    }
}

fn writes_record(verb: &VerbSurface) -> bool {
    verb.kind != ActionKind::Read
        && verb.field.is_none()
        && !verb.id.starts_with('$')
        && !tilo_actions::surface::direct_edit(&verb.id)
        && verb
            .writes
            .iter()
            .any(|unit| unit == tilo_actions::surface::RESOURCE_UNIT)
}

/// A union target publishes one declaration on each of its types. The declaration
/// must consistently name the same grant and the same effect everywhere it appears.
fn notice_actions(file: &SurfaceFile) -> BTreeMap<String, (ActionKind, String)> {
    let mut actions = BTreeMap::new();
    for verb in file.resources.iter().flat_map(|owner| &owner.verbs) {
        let grant =
            (verb.notice && writes_record(verb)).then(|| (verb.kind, verb.offered().to_owned()));
        actions
            .entry(verb.id.clone())
            .and_modify(|previous| {
                if *previous != grant {
                    *previous = None;
                }
            })
            .or_insert(grant);
    }
    actions
        .into_iter()
        .filter_map(|(id, grant)| Some((id, grant?)))
        .collect()
}

/// Follow writable placements up to their owners. A book holds contacts
/// which in turn hold phone numbers. A merge can move both in one change.
/// Visit each kind once, including when a collection can contain itself.
fn parent_actions(
    file: &SurfaceFile,
    resource: &Surface,
) -> BTreeMap<String, (ActionKind, String)> {
    let mut seen = std::collections::BTreeSet::from([&resource.kind]);
    let mut pending = vec![&resource.kind];
    let mut actions = BTreeMap::new();
    while let Some(child) = pending.pop() {
        for owner in &file.resources {
            if seen.contains(&owner.kind) || !stores_child(owner, child) {
                continue;
            }
            seen.insert(&owner.kind);
            pending.push(&owner.kind);
            for verb in &owner.verbs {
                if writes_record(verb) {
                    // An ambiguous id does not name a grant.
                    actions
                        .entry(verb.id.clone())
                        .and_modify(|found| *found = None)
                        .or_insert_with(|| Some((verb.kind, verb.offered().to_owned())));
                }
            }
        }
    }
    actions
        .into_iter()
        .filter_map(|(id, action)| Some((id, action?)))
        .collect()
}

/// Only direct, writable child slots of a store record. A reference to
/// another resource or a field in a separate unit gives no such access.
fn stores_child(owner: &Surface, kind: &str) -> bool {
    owner.verb(tilo_actions::CREATE_ACTION).is_some()
        && owner.fields.iter().any(|field| {
            if field.path.contains('.') || field.unit || field.readonly {
                return false;
            }
            match (field.stored.as_str(), &field.ty) {
                ("collection", FieldType::Collection(item)) => {
                    matches!(item.as_ref(), FieldType::Resource(child) if child == kind)
                }
                (tilo_actions::surface::RESOURCE_UNIT, FieldType::Resource(child)) => child == kind,
                _ => false,
            }
        })
}

/// A collection of resources places each item as a record of its own kind.
/// Its fields appear under the parent in the package for addressing edits,
/// but neither the parent's placement nor its content stores them. Keep the
/// collection itself and every inline field subject to the parent's checks.
fn store_record_editable(file: &SurfaceFile, resource: &Surface) -> bool {
    // The tilolang host declares its root creation verb. Native records
    // can keep their items inline even when the app also names an item type.
    if resource.verb(tilo_actions::CREATE_ACTION).is_none() {
        return record_unit_editable(&resource.fields);
    }
    let mut fields = resource.fields.clone();
    for field in resource.fields.iter().filter(|f| !f.path.contains('.')) {
        if field.stored == "collection"
            && let FieldType::Collection(item) = &field.ty
            && let FieldType::Resource(kind) = item.as_ref()
            && file.resource(kind).is_some()
        {
            let prefix = format!("{}.*.", field.path);
            fields.retain(|f| !f.path.starts_with(&prefix));
        }
    }
    record_unit_editable(&fields)
}

/// The storage patterns of a surface's unit fields: the keys a write falls under from the
/// record's root, `*` for any item, spelled as `tilo_resource::footprint` indexes them. A unit
/// inside a collection item sits at `<item>/v/<field>`, the value a collection stores each item
/// under, so the two derivations of one kind's patterns agree.
#[must_use]
pub fn unit_patterns(fields: &[tilo_actions::surface::FieldSurface]) -> Vec<Vec<String>> {
    fields
        .iter()
        .filter(|field| field.unit)
        .map(|field| {
            let keys: Vec<&str> = field.path.split('.').collect();
            let mut pattern = Vec::with_capacity(keys.len());
            for (at, key) in keys.iter().enumerate() {
                pattern.push((*key).to_owned());
                if *key != ANY_ITEM {
                    continue;
                }
                // An item of a collection is stored under its value key; an item of a keyed
                // map is the entry itself.
                let owner = keys.get(..at).unwrap_or_default().join(".");
                if fields
                    .iter()
                    .any(|ancestor| ancestor.path == owner && ancestor.stored == "collection")
                {
                    pattern.push(ITEM_VALUE.to_owned());
                }
            }
            if matches!(field.stored.as_str(), "collection" | "keyed") {
                pattern.push(ANY_ITEM.to_owned());
            }
            pattern
        })
        .collect()
}

/// The storage units of a surface's outbox fields: what a write of them queues leaves the
/// record, and a verb that queues may write them.
#[must_use]
pub fn queue_units(fields: &[tilo_actions::surface::FieldSurface]) -> Vec<UnitPath> {
    fields
        .iter()
        .filter(|field| field.unit && field.ty.is_outbox())
        .map(unit_of)
        .collect()
}

/// The unit a unit field is, items as [`ANY_ITEM`].
fn unit_of(field: &tilo_actions::surface::FieldSurface) -> UnitPath {
    let mut unit = Vec::new();
    for key in field.path.split('.') {
        unit.push(if key == ANY_ITEM {
            PathStep::Item(ANY_ITEM.to_owned())
        } else {
            PathStep::Field(key.to_owned())
        });
    }
    if matches!(field.stored.as_str(), "collection" | "keyed") {
        unit.push(PathStep::Item(ANY_ITEM.to_owned()));
    }
    unit
}

impl KindSurface {
    /// Every unit of the resource, items as [`ANY_ITEM`], and the record.
    fn every_unit(&self) -> Vec<UnitPath> {
        let mut units = vec![Vec::new()];
        units.extend(
            self.resource
                .fields
                .iter()
                .filter(|field| field.unit)
                .map(unit_of),
        );
        units
    }
}

impl ReceiptSurface for KindSurface {
    fn kind(&self) -> &str {
        &self.resource.kind
    }

    fn verb(&self, action: &str) -> Option<(ActionKind, Option<String>)> {
        self.resource
            .verbs
            .iter()
            .find(|verb| verb.id == action)
            .map(|verb| (verb.kind, verb.field.clone()))
    }

    fn produced_by(&self, action: &str) -> bool {
        self.producers.iter().any(|id| id == action)
    }

    fn parent_action(&self, action: &str) -> Option<(ActionKind, &str)> {
        self.parent_actions
            .get(action)
            .map(|(kind, name)| (*kind, name.as_str()))
    }

    fn action_name<'a>(&'a self, action: &str) -> Option<&'a str> {
        self.resource
            .verbs
            .iter()
            .find(|verb| verb.id == action)
            .map(tilo_actions::surface::VerbSurface::offered)
    }

    fn editable(&self, path: &[PathStep]) -> bool {
        if path.is_empty() {
            // The record unit offers a whole-record edit only where every field it holds offers
            // an edit: a receiver that read the change judges the fields it wrote instead, and
            // one that could not refuses the edit whenever a read-only field sits anywhere in
            // it. A field kept as its own unit is not in the record unit, and the fields inside
            // such a unit are its own.
            self.record_editable
        } else {
            // An edit inside a field (an outbox entry settled, a map's key) edits the field it
            // reaches, as the app offers it.
            self.resource.editable(path)
        }
    }

    fn names_field(&self, path: &[PathStep]) -> bool {
        // A write of a root key the surface names no field for is judged by nothing it declares,
        // as at the store: only the fields it lists are its type's to guard.
        tilo_actions::surface::field_at(&self.resource.fields, path).is_some()
    }

    fn footprint(&self, action: &ClaimedAction) -> Vec<UnitPath> {
        match action {
            ClaimedAction::Verb { action, item } => {
                self.resource.footprint(&action.action, item.as_deref())
            }
            ClaimedAction::Edit { path, .. } if path.is_empty() => self.every_unit(),
            ClaimedAction::Edit { path, .. } => vec![self.resource.edit_unit(path)],
            ClaimedAction::Group(members) => {
                // A store's change names the verb it was written under, and its whole-record
                // edit bounds itself by the units that verb declares: the verb's own member
                // says them. A window's edit of a whole record may write any unit.
                let store_verb = action.store_verb();
                let declared = members
                    .iter()
                    .find(|member| matches!(member, ClaimedAction::Verb { .. }))
                    .filter(|_| store_verb.is_some())
                    .map(|verb| self.footprint(verb))
                    .unwrap_or_default();
                members
                    .iter()
                    .flat_map(|member| match member {
                        ClaimedAction::Edit { path, .. }
                            if path.is_empty() && store_verb.is_some() =>
                        {
                            declared.clone()
                        }
                        _ => self.footprint(member),
                    })
                    .collect()
            }
            // Taking back or bringing back a step, a record's first content
            // and a migration may touch any unit; what decides them is the
            // grant on their action.
            ClaimedAction::History(_) | ClaimedAction::Framework(_) => self.every_unit(),
        }
    }

    fn outboxes(&self) -> Vec<UnitPath> {
        queue_units(&self.resource.fields)
    }

    fn units(&self) -> Vec<Vec<String>> {
        unit_patterns(&self.resource.fields)
    }
}

/// Reads content by lowercase hex hash, from the record's workspace and app.
type ReadContent = dyn Fn(&WrittenDocument<'_>, &str) -> Option<Vec<u8>> + Send + Sync;

/// A surface file by hash, the kind being judged (its own resource when
/// `None`), and whether the store or the app holds the record.
type JudgedAs = ([u8; 32], Option<String>, bool);

/// Maximum number of parsed [`SurfaceFile`] entries retained per
/// [`ContentSurfaces`] instance; past it the oldest parsed entry is evicted
/// while the backing `read` callback remains the source of truth.
const MAX_PARSED_SURFACES: usize = 256;

#[derive(Default)]
struct ParsedSurfaces {
    entries: BTreeMap<[u8; 32], Arc<SurfaceFile>>,
    order: VecDeque<[u8; 32]>,
    /// Each kind of each file a change was judged against, made once: admitting a history asks
    /// for the same surface for every claim of every change in it.
    judged: BTreeMap<JudgedAs, Arc<KindSurface>>,
}

impl ParsedSurfaces {
    fn get(&self, hash: &[u8; 32]) -> Option<Arc<SurfaceFile>> {
        self.entries.get(hash).cloned()
    }

    fn insert(&mut self, hash: [u8; 32], file: Arc<SurfaceFile>) {
        if self.entries.contains_key(&hash) {
            return;
        }
        while self.entries.len() >= MAX_PARSED_SURFACES {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.entries.remove(&oldest);
            self.judged
                .retain(|(entry_hash, _, _), _| *entry_hash != oldest);
        }
        self.entries.insert(hash, file);
        self.order.push_back(hash);
    }
}

/// Surfaces read from a content store by the hash each op names, parsed
/// once per hash within a bounded in-memory cache.
pub struct ContentSurfaces {
    read: Box<ReadContent>,
    parsed: Mutex<ParsedSurfaces>,
}

impl ContentSurfaces {
    /// Surfaces whose bytes `read` returns by lowercase hex hash, wherever
    /// the record's workspace and app keep content.
    pub fn new(
        read: impl Fn(&WrittenDocument<'_>, &str) -> Option<Vec<u8>> + Send + Sync + 'static,
    ) -> Self {
        Self {
            read: Box::new(read),
            parsed: Mutex::default(),
        }
    }

    fn file(&self, document: &WrittenDocument<'_>, hash: &[u8; 32]) -> Option<Arc<SurfaceFile>> {
        let cached = self.parsed.lock_recover().get(hash);
        if let Some(file) = cached {
            return Some(file);
        }
        let hex = hex::encode(hash);
        let bytes = (self.read)(document, &hex)?;
        // Only the bytes the hash names are the surface.
        if blake3::hash(&bytes).as_bytes() != hash {
            return None;
        }
        let file = Arc::new(SurfaceFile::compiled(&bytes).ok()?);
        self.parsed.lock_recover().insert(*hash, Arc::clone(&file));
        Some(file)
    }
}

impl SurfaceSource for ContentSurfaces {
    fn surface(
        &self,
        document: &WrittenDocument<'_>,
        kind: Option<&str>,
        named: Option<&[u8; 32]>,
    ) -> Option<Arc<dyn ReceiptSurface>> {
        // A record the system keeps for its app is judged by the type the system declares for it,
        // on every device and whatever version of the app the change names: the app's package
        // does not declare it ([`crate::app_surface::Surfaces::register_package`]). No package
        // judges such a kind, so another app's record of it finds no surface here. A change that
        // names no kind is of the record it writes, never of the package's own resource.
        let known = crate::app_surface::Surfaces::process();
        if let Some(kind) = kind.or_else(|| system_kind_of(known, document)) {
            if let Some(kept) = known.system_resource(document.app, kind) {
                return Some(Arc::new(KindSurface::new(kept)));
            }
            if known.keeps_system(kind) {
                return None;
            }
        }
        let named = named?;
        let in_store = crate::is_store_document(document.document);
        let key = (*named, kind.map(str::to_owned), in_store);
        if let Some(judged) = self.parsed.lock_recover().judged.get(&key) {
            return Some(Arc::clone(judged) as Arc<dyn ReceiptSurface>);
        }
        let file = self.file(document, named)?;
        let surface = match kind {
            Some(kind) => file.resource(kind)?,
            None => file.own_resource()?,
        };
        let judged = Arc::new(KindSurface::from_file(&file, surface, in_store));
        self.parsed
            .lock_recover()
            .judged
            .insert(key, Arc::clone(&judged));
        Some(judged)
    }
}

/// The kind of `document` when it is a record the system keeps for its app, as its id names it:
/// a store's document of that kind (`<readers>/<kind>/<id>~<n>`, `<readers>/<kind>#<n>`), or the
/// record whose id is bound to it.
fn system_kind_of<'a>(
    known: &crate::app_surface::Surfaces,
    document: &WrittenDocument<'a>,
) -> Option<&'a str> {
    let record = document.document;
    let named = crate::store_content_resource(record)
        .map(|(kind, _)| kind)
        .or_else(|| crate::placed_owner(record));
    named
        .or_else(|| crate::bound_kind(record))
        .filter(|kind| known.declares_system(document.app, kind))
}

/// Whether the footprint unit `allowed` covers the written unit `unit`:
/// the same steps, an [`ANY_ITEM`] item for any item.
#[must_use]
pub fn covers(allowed: &[PathStep], unit: &[PathStep]) -> bool {
    allowed.len() == unit.len()
        && allowed
            .iter()
            .zip(unit)
            .all(|(allowed, unit)| match (allowed, unit) {
                (PathStep::Item(any), PathStep::Item(_)) if any == ANY_ITEM => true,
                (allowed, unit) => allowed == unit,
            })
}

/// The first of `written` that no unit of `allowed` covers: a write of a unit
/// the action may not write, or `None` when every one lies within it.
#[must_use]
pub fn uncovered<'a>(allowed: &[UnitPath], written: &'a [UnitPath]) -> Option<&'a UnitPath> {
    written
        .iter()
        .find(|unit| !allowed.iter().any(|allowed| covers(allowed, unit)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_actions::ActionKey;

    const FILE: &str = r#"
[[resources]]
kind = "notes.page"
label = "Page"
version = 1

[[resources.fields]]
owner = "page"
path = "body"
stored = "value"
title = "Body"
type = "String"

[[resources.fields]]
owner = "page"
path = "comments"
stored = "collection"
title = "Comments"
type = "Collection<Comment>"
unit = true

[[resources.fields]]
owner = "page"
path = "shares"
title = "Shares"
type = "tilo_resource::Outbox<Share>"
unit = true

[[resources.fields]]
owner = "page"
path = "drafts"
title = "Drafts"
type = "Vec<Outbox>"

[[resources.fields]]
owner = "page"
path = "created"
readonly = true
stored = "value"
title = "Created"
type = "u64"

[[resources.fields]]
owner = "page"
path = "log"
readonly = true
stored = "collection"
title = "Log"
type = "Collection<Entry>"
unit = true

[[resources.fields]]
owner = "entry"
path = "log.*.text"
readonly = true
type = "String"

[[resources.fields]]
owner = "entry"
path = "log.*.reactions"
readonly = true
type = "ui::tilo_resource::Reactions"

[[resources.verbs]]
id = "comment"
kind = "undoable"
label = "Comment"
field = "comments"
params = []
writes = ["document", "comments.*"]
"#;

    #[test]
    fn a_store_record_does_not_include_the_records_in_its_collection() {
        use crate::claim::ChangeClaim;
        use crate::receipt::{Receipt, ReceiptRefusal, check_claims_by_kind};

        let json = canonical(&serde_json::json!({"resources": [
            {"kind":"Inbox","label":"Inbox","version":1,
             "verbs":[{"id":"$create","label":"Create","kind":"undoable"}],
             "fields":[
                {"path":"reports","stored":"collection","type":{"collection":{"resource":"Report"}}},
                {"path":"reports.*.decision","stored":"value","type":"text","readonly":true}
             ]},
            {"kind":"Report","label":"Report","version":1,"fields":[
                {"path":"decision","stored":"value","type":"text","readonly":true}
            ]}
        ]}));
        let hash = *blake3::hash(json.as_bytes()).as_bytes();
        let source = ContentSurfaces::new(move |_, _| Some(json.as_bytes().to_vec()));
        let decide = |kind: &str, document: &str, grant| {
            let doc = WrittenDocument {
                workspace: "w",
                app: "inbox",
                document,
            };
            let claim = ChangeClaim {
                change: [1; 32],
                action: ClaimedAction::whole_resource_edit(kind.to_owned()),
                units: vec![vec![]],
                invoker: None,
                call: None,
            };
            check_claims_by_kind(
                &[claim],
                &doc,
                None,
                false,
                &|kind| source.surface(&doc, kind, Some(&hash)),
                &|_, _, _| grant,
            )
        };
        // The same cached surface judges both kinds of document.
        for document in ["*/Inbox#0", "*/Inbox/id~0"] {
            assert_eq!(decide("Inbox", document, true), Ok(Receipt::Admit));
            assert!(matches!(
                decide("Inbox", document, false),
                Err(ReceiptRefusal::NotGranted { .. })
            ));
        }
        for (kind, document) in [
            ("Report", "*/inbox-id#0"),
            ("Report", "*/Report/id~0"),
            ("Inbox", "inline"),
        ] {
            assert!(matches!(
                decide(kind, document, true),
                Err(ReceiptRefusal::NotPublished(_))
            ));
        }
    }

    #[test]
    fn placing_a_returned_record_requires_its_own_edit_grant() {
        use crate::claim::{ChangeClaim, name_record_kinds};
        use crate::receipt::{Allows, Receipt, ReceiptRefusal, check_claims_by_kind};

        let decide = |verb: &str, document: &str, readonly: bool, allows: &Allows<'_>| {
            let json = canonical(&serde_json::json!({"resources": [
                {"kind":"Notebook","label":"Notebook","version":1,"verbs":[
                    {"id":"create","label":"New note","kind":"undoable","returns":{"type":{"resource":"Note"}}}
                ]},
                {"kind":"Note","label":"Note","version":1,"fields":[
                    {"owner":"Note","path":"title","title":"Title","stored":"value","type":"text","readonly":readonly}
                ]}
            ]}));
            let hash = *blake3::hash(json.as_bytes()).as_bytes();
            let source = Arc::new(ContentSurfaces::new(move |_, _| {
                Some(json.as_bytes().to_vec())
            }));
            let doc = WrittenDocument {
                workspace: "w",
                app: "notes",
                document,
            };
            let mut claims = [ChangeClaim {
                change: [1; 32],
                action: ClaimedAction::store_write(verb),
                units: vec![vec![]],
                invoker: None,
                call: None,
            }];
            name_record_kinds(
                &mut claims,
                &BTreeMap::from([([1; 32], ["Note".to_owned()].into())]),
            );
            if verb == "create" && !readonly && crate::placed_owner(document).is_some() {
                let sender = crate::receipt::Surfaces::from_source(source.clone());
                let sent = sender.with_footprints(&doc, None, Some(&hash), claims.to_vec());
                assert_eq!(sent[0].units, claims[0].units);
            }
            check_claims_by_kind(
                &claims,
                &doc,
                None,
                false,
                &|kind| source.surface(&doc, kind, Some(&hash)),
                allows,
            )
        };
        let allow: &Allows<'_> = &|_, _, _| true;
        let placed = "*/notebook#0";
        assert_eq!(decide("create", placed, false, allow), Ok(Receipt::Admit));
        assert!(matches!(
            decide("create", placed, false, &|_, node, _| !node
                .to_string()
                .contains("field-edit")),
            Err(ReceiptRefusal::NotGranted { .. })
        ));
        for (verb, document, readonly) in [
            ("other", placed, false),
            ("create", placed, true),
            ("create", "*/Note/one~0", false),
        ] {
            assert!(matches!(
                decide(verb, document, readonly, allow),
                Err(ReceiptRefusal::OutsideFootprint { .. })
            ));
        }
    }

    fn book_surface() -> String {
        canonical(&serde_json::json!({"resources": [
            {"kind":"Book","label":"Book","version":1,"fields":[
                {"path":"people","stored":"collection","type":{"collection":{"resource":"Person"}}},
                {"path":"report","stored":"record","type":{"resource":"Report"}},
                {"path":"log","stored":"record","type":{"resource":"Log"}},
                {"path":"link","stored":"value","type":{"resource":"Other"}}
            ],"verbs":[
                {"id":"$create","label":"Create","kind":"undoable"},
                {"id":"import","label":"Import","kind":"undoable"},
                {"id":"m123","name":"merge","label":"Merge","kind":"outside","destructive":true},
                {"id":"list","label":"List","kind":"read"}
            ]},
            {"kind":"Person","label":"Person","version":1,"fields":[
                {"path":"name","stored":"value","type":"text"},
                {"path":"phones","stored":"collection","type":{"collection":{"resource":"Phone"}}}
            ],"verbs":[{"id":"$create","label":"Create","kind":"undoable"}]},
            {"kind":"Phone","label":"Phone","version":1,"fields":[
                {"path":"number","stored":"value","type":"text"}
            ]},
            {"kind":"Report","label":"Report","version":1,"fields":[
                {"path":"summary","stored":"value","type":"text"}
            ]},
            {"kind":"Log","label":"Log","version":1,"fields":[
                {"path":"entry","stored":"value","type":"text","readonly":true}
            ]},
            {"kind":"Other","label":"Other","version":1,"fields":[
                {"path":"name","stored":"value","type":"text"}
            ]}
        ]}))
    }

    #[test]
    fn a_book_action_needs_both_grants_to_edit_a_held_record() {
        use crate::claim::{ChangeClaim, name_record_kinds};
        use crate::receipt::{Allows, Receipt, ReceiptRefusal, Surfaces, check_claims_by_kind};

        let json = book_surface();
        let hash = *blake3::hash(json.as_bytes()).as_bytes();
        let source = Arc::new(ContentSurfaces::new(move |_, _| {
            Some(json.as_bytes().to_vec())
        }));
        let sender = Surfaces::from_source(source.clone());
        let doc = WrittenDocument {
            workspace: "w",
            app: "contacts",
            document: "*/book#0",
        };
        let decide = |action: &str, kind: &str, allows: &Allows<'_>| {
            let mut claims = [ChangeClaim {
                change: [1; 32],
                action: ClaimedAction::store_write(action),
                units: vec![vec![]],
                invoker: None,
                call: None,
            }];
            name_record_kinds(
                &mut claims,
                &BTreeMap::from([([1; 32], [kind.to_owned()].into())]),
            );
            let sent = sender.with_footprints(&doc, None, Some(&hash), claims.to_vec());
            let result = check_claims_by_kind(
                &claims,
                &doc,
                None,
                false,
                &|kind| source.surface(&doc, kind, Some(&hash)),
                allows,
            );
            if result == Ok(Receipt::Admit) {
                assert_eq!(sent[0].units, claims[0].units);
            }
            result
        };
        let all: &Allows<'_> = &|_, _, _| true;
        for child in ["Person", "Report"] {
            assert_eq!(decide("import", child, all), Ok(Receipt::Admit));
            for missing in ["field-edit", "import"] {
                assert!(matches!(
                    decide("import", child, &|_, node, _| !node
                        .to_string()
                        .contains(missing)),
                    Err(ReceiptRefusal::NotGranted { .. })
                ));
            }
        }
        assert_eq!(
            decide("m123", "Phone", &|_, node, kind| match kind {
                ActionKind::Outside => node.to_string().contains("merge"),
                ActionKind::Undoable => node.to_string().contains("field-edit"),
                ActionKind::Read => false,
            }),
            Ok(Receipt::Admit)
        );
        assert!(matches!(
            decide("m123", "Phone", &|_, _, kind| kind != ActionKind::Outside),
            Err(ReceiptRefusal::NotGranted { .. })
        ));
        assert!(matches!(
            decide("list", "Phone", all),
            Err(ReceiptRefusal::OutsideFootprint { .. })
        ));
        for child in ["Log", "Other"] {
            assert!(matches!(
                decide("import", child, all),
                Err(ReceiptRefusal::OutsideFootprint { .. })
            ));
        }
    }

    fn insertion_stamp(verb: &str, kind: &str, id: &str) -> crate::Stamp {
        crate::Stamp {
            verb: verb.into(),
            invoker: crate::Stamp::by(&tilo_member_types::Actor::Member(
                tilo_member_types::MemberId::Person(
                    tilo_member_types::PersonId::parse(&"ab".repeat(32)).unwrap(),
                ),
            )),
            invocation: "send-1".into(),
            context: Some(Box::new(tilo_actions::ActionContext {
                resource: Some(tilo_actions::ActionResource {
                    kind: kind.into(),
                    id: id.into(),
                    label: String::new(),
                }),
                ..Default::default()
            })),
            ..Default::default()
        }
    }

    #[test]
    fn a_declared_notification_can_only_insert_a_new_notice_with_all_grants() {
        use crate::claim::ChangeClaim;
        use crate::receipt::{Allows, Receipt, ReceiptRefusal, check_claims};
        use automerge::{
            AutoCommit, ObjType, ROOT, ReadDoc,
            transaction::{CommitOptions, Transactable},
        };

        // One verb offered on a union, one with no notify effect and one conflicting id.
        let json = canonical(&serde_json::json!({"resources":[
            {"kind":"Conversation","label":"Conversation","version":1,"verbs":[
                {"id":"p1","name":"post","kind":"undoable","notice":true},
                {"id":"quiet","kind":"undoable"},
                {"id":"conflict","kind":"undoable","notice":true}
            ]},
            {"kind":"Thread","label":"Thread","version":1,"verbs":[
                {"id":"p1","name":"post","kind":"undoable","notice":true},
                {"id":"conflict","kind":"undoable"}
            ]},
            {"kind":HOST_NOTICE_KIND,"label":"Notice","version":1,"fields":[
                {"path":"body","stored":"value","type":"text"}
            ],"verbs":[{"id":"$create","kind":"undoable"}]}
        ]}));
        let hash = *blake3::hash(json.as_bytes()).as_bytes();
        let source = ContentSurfaces::new(move |_, _| Some(json.as_bytes().to_vec()));
        let mut held = AutoCommit::new();
        let old = held.put_object(ROOT, "r:notice:old", ObjType::Map).unwrap();
        held.put(&old, "k", HOST_NOTICE_KIND).unwrap();
        let fields = held.put_object(&old, "f", ObjType::Map).unwrap();
        held.put(&fields, "body", "First").unwrap();
        held.commit();
        let decide = |verb: &str, document: &str, id: &str, mixed: bool, allows: &Allows<'_>| {
            let doc = WrittenDocument {
                workspace: "w",
                app: "chat",
                document,
            };
            let surface = source
                .surface(&doc, Some(HOST_NOTICE_KIND), Some(&hash))
                .unwrap();
            let mut next = held.clone();
            let new = next
                .put_object(ROOT, format!("r:{id}"), ObjType::Map)
                .unwrap();
            next.put(&new, "k", HOST_NOTICE_KIND).unwrap();
            let body = next.put_object(&new, "f", ObjType::Map).unwrap();
            next.put(&body, "body", "Second").unwrap();
            if mixed {
                next.put(&fields, "body", "Changed").unwrap();
            }
            let stamp = insertion_stamp(verb, HOST_NOTICE_KIND, id);
            let hash = next
                .commit_with(CommitOptions::default().with_message(stamp.message()))
                .unwrap();
            let change = next.get_change_by_hash(&hash).unwrap();
            let read = crate::units::written(held.clone(), &change, &[]).unwrap();
            let claim =
                ChangeClaim::of_change(hash.0, change.message(), read.units.clone()).unwrap();
            check_claims(
                &[claim],
                &doc,
                Some(&[hash.0]),
                Some(&|_| read.clone()),
                None,
                Some(&*surface),
                allows,
            )
        };
        let all: &Allows<'_> = &|_, _, _| true;
        let notices = "*/tl.tilo.host.Notice#0";
        let new = "notice:new";
        assert_eq!(decide("p1", notices, new, false, all), Ok(Receipt::Admit));
        for missing in ["field-edit", "$create", "post"] {
            assert!(
                matches!(
                    decide("p1", notices, new, false, &|_, node, _| !node
                        .to_string()
                        .contains(missing)),
                    Err(ReceiptRefusal::NotGranted { .. })
                ),
                "{missing}"
            );
        }
        for (verb, document, id, mixed) in [
            ("quiet", notices, new, false),
            ("conflict", notices, new, false),
            ("p1", notices, "notice:old", false),
            ("p1", notices, new, true),
            ("p1", "*/other#0", new, false),
            ("p1", "*/tl.tilo.host.Notice/notice:new~0", new, false),
        ] {
            assert!(
                matches!(
                    decide(verb, document, id, mixed, all),
                    Err(ReceiptRefusal::OutsideFootprint { .. })
                ),
                "{verb} {document} {id} mixed={mixed}"
            );
        }
    }

    #[test]
    fn a_readonly_reply_can_only_be_initialized_by_its_granted_producer() {
        use crate::claim::ChangeClaim;
        use crate::receipt::{Allows, Receipt, ReceiptRefusal, check_claims};
        use automerge::{
            AutoCommit, ObjType, ROOT, ReadDoc,
            transaction::{CommitOptions, Transactable},
        };
        let json = canonical(&serde_json::json!({"resources":[
            {"kind":"Conversation","label":"Conversation","version":1,"verbs":[
                {"id":"post","label":"Send","kind":"undoable","returns":{"type":{"resource":"Message"}}}
            ]},
            {"kind":"Message","label":"Message","version":1,"fields":[
                {"path":"body","stored":"value","type":"text","readonly":true}
            ],"verbs":[{"id":"$create","label":"Create","kind":"undoable","writes":["record"]}]}
        ]}));
        let hash = *blake3::hash(json.as_bytes()).as_bytes();
        let source = ContentSurfaces::new(move |_, _| Some(json.as_bytes().to_vec()));
        let doc = WrittenDocument {
            workspace: "w",
            app: "chat",
            document: "*/root/chat#0",
        };
        let surface = source.surface(&doc, Some("Message"), Some(&hash)).unwrap();
        let mut held = AutoCommit::new();
        let old = held.put_object(ROOT, "r:root/old", ObjType::Map).unwrap();
        held.put(&old, "k", "Message").unwrap();
        held.put(&old, "p", "root/chat").unwrap();
        let fields = held.put_object(&old, "f", ObjType::Map).unwrap();
        held.put(&fields, "body", "The original").unwrap();
        held.commit();
        let decide = |id: &str, parent: &str, verb: &str, mixed: bool, allows: &Allows<'_>| {
            let mut next = held.clone();
            let new = next
                .put_object(ROOT, format!("r:{id}"), ObjType::Map)
                .unwrap();
            next.put(&new, "k", "Message").unwrap();
            next.put(&new, "p", parent).unwrap();
            let body = next.put_object(&new, "f", ObjType::Map).unwrap();
            next.put(&body, "body", "An answer").unwrap();
            if mixed {
                next.put(&fields, "body", "Changed").unwrap();
            }
            let stamp = insertion_stamp(verb, "Message", id);
            let hash = next
                .commit_with(CommitOptions::default().with_message(stamp.message()))
                .unwrap();
            let change = next.get_change_by_hash(&hash).unwrap();
            let read = crate::units::written(held.clone(), &change, &[]).unwrap();
            let claim =
                ChangeClaim::of_change(hash.0, change.message(), read.units.clone()).unwrap();
            check_claims(
                &[claim],
                &doc,
                Some(&[hash.0]),
                Some(&|_| read.clone()),
                None,
                Some(&*surface),
                allows,
            )
        };
        let all: &Allows<'_> = &|_, _, _| true;
        assert_eq!(
            decide("root/new", "root/chat", "post", false, all),
            Ok(Receipt::Admit)
        );
        for missing in ["field-edit", "$create", "post"] {
            assert!(
                matches!(
                    decide("root/new", "root/chat", "post", false, &|_, node, _| !node
                        .to_string()
                        .contains(missing)),
                    Err(ReceiptRefusal::NotGranted { .. })
                ),
                "{missing}"
            );
        }
        for (id, parent, verb, mixed) in [
            ("root/new", "root/chat", "post", true),
            ("root/old", "root/chat", "post", false),
            ("root/new", "root/other", "post", false),
            ("other/new", "root/chat", "post", false),
            ("root/new", "root/chat", "unknown", false),
        ] {
            assert!(matches!(
                decide(id, parent, verb, mixed, all),
                Err(ReceiptRefusal::OutsideFootprint { .. })
            ));
        }
    }

    fn surfaces() -> (ContentSurfaces, [u8; 32]) {
        let kept = tilo_surface_compile::compile(FILE).expect("the fixture is a surface");
        let hash = *blake3::hash(kept.as_bytes()).as_bytes();
        let hex = hex::encode(hash);
        (
            ContentSurfaces::new(move |_, wanted| {
                (wanted == hex).then(|| kept.as_bytes().to_vec())
            }),
            hash,
        )
    }

    /// A surface's unit patterns are the ones a change's writes are mapped by: a unit inside a
    /// collection item sits under the value key a collection stores each item under, one inside a
    /// keyed map's item at the entry itself, and a unit collection's own items under `*`.
    #[test]
    fn unit_patterns_spell_the_units_a_change_is_mapped_by() {
        let surface: Surface = serde_json::from_value(serde_json::json!({
            "kind": "test.nested",
            "label": "Nested",
            "version": 1,
            "fields": [
                {"path": "a", "stored": "collection", "type": {"collection": {"named": "Item"}}},
                {"path": "a.*.b", "stored": "value", "type": "text", "unit": true},
                {"path": "k", "stored": "keyed", "type": {"map": {"named": "Item"}}},
                {"path": "k.*.b", "stored": "value", "type": "text", "unit": true},
                {"path": "rows", "stored": "collection", "type": "text", "unit": true},
            ],
            "types": [],
            "verbs": [],
        }))
        .expect("a surface");
        let pattern = |keys: &[&str]| keys.iter().map(|key| (*key).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            unit_patterns(&surface.fields),
            vec![
                pattern(&["a", "*", "v", "b"]),
                pattern(&["k", "*", "b"]),
                pattern(&["rows", "*"]),
            ]
        );
    }

    tilo_test_env::scenario! {
        /// An app's surface file: the committed ones parse, and one named by hash decides claims.
        fn a_surface_file_parses_and_decides_claims_by_hash;
        phase a_surface_named_by_hash_decides_claims;
        // A surface fetched by its hash decides kinds, editable fields and
        // footprints; other bytes under that hash are not it.
        {
            let (source, hash) = surfaces();
            let document = WrittenDocument {
                workspace: "r",
                app: "notes",
                document: "p1",
            };
            assert!(
                source.surface(&document, None, None).is_none(),
                "named nothing"
            );
            assert!(
                source.surface(&document, None, Some(&[0; 32])).is_none(),
                "not here"
            );
            let surface = source
                .surface(&document, Some("notes.page"), Some(&hash))
                .unwrap();
            assert_eq!(surface.kind(), "notes.page");
            assert_eq!(
                surface.outboxes(),
                vec![vec![PathStep::Field("shares".into())]],
                "its outbox, and no other field"
            );
            assert_eq!(
                surface.verb("comment"),
                Some((ActionKind::Undoable, Some("comments".into())))
            );
            assert_eq!(
                surface.action_name("comment"),
                Some("comment"),
                "a native verb is published to the policy under its own id"
            );
            assert!(surface.editable(&[PathStep::Field("body".into())]));
            assert!(!surface.editable(&[PathStep::Field("created".into())]));
            assert!(
                surface.editable(&[
                    PathStep::Field("comments".into()),
                    PathStep::Item("c1".into()),
                ]),
                "an item of an editable collection is editable"
            );
            assert!(
                !surface.editable(&[PathStep::Field("created".into()), PathStep::Key("x".into()),])
            );
            let entry = |field: &str| {
                [
                    PathStep::Field("log".into()),
                    PathStep::Item("e1".into()),
                    PathStep::Field(field.into()),
                ]
            };
            assert!(
                surface.editable(&entry("reactions")),
                "a read-only item still takes reactions"
            );
            assert!(!surface.editable(&entry("text")));
            let comment = ClaimedAction::Verb {
                action: ActionKey::new("notes", "notes.page", "comment"),
                item: Some("c1".into()),
            };
            let footprint = surface.footprint(&comment);
            let c1 = [
                PathStep::Field("comments".into()),
                PathStep::Item("c1".into()),
            ];
            let c2 = [
                PathStep::Field("comments".into()),
                PathStep::Item("c2".into()),
            ];
            assert!(footprint.iter().any(|unit| covers(unit, &c1)));
            assert!(!footprint.iter().any(|unit| covers(unit, &c2)));
            let whole = surface.footprint(&ClaimedAction::whole_resource_edit(
                "notes.page".to_owned(),
            ));
            assert!(
                whole.iter().any(|unit| covers(unit, &c2)),
                "a whole-document edit writes any unit"
            );

            let forged = ContentSurfaces::new(|_, _| Some(b"[[resources]]".to_vec()));
            assert!(forged.surface(&document, None, Some(&hash)).is_none());

            // Parsed surface cache evicts oldest entries past `MAX_PARSED_SURFACES`.
            let backing: Arc<Mutex<BTreeMap<String, Vec<u8>>>> = Arc::default();
            let backing_read = Arc::clone(&backing);
            let bounded = ContentSurfaces::new(move |_, hex| {
                backing_read.lock_recover().get(hex).cloned()
            });
            let mut first = ([0u8; 32], String::new());
            for index in 0..=MAX_PARSED_SURFACES {
                let toml = format!(
                    "[[resources]]\nkind = \"notes.page\"\nlabel = \"Page {index}\"\nversion = 1\n"
                );
                let bytes = tilo_surface_compile::compile(&toml)
                    .expect("compiled surface")
                    .into_bytes();
                let variant_hash = *blake3::hash(&bytes).as_bytes();
                let variant_hex = hex::encode(variant_hash);
                backing
                    .lock_recover()
                    .insert(variant_hex.clone(), bytes);
                assert!(
                    bounded
                        .surface(&document, Some("notes.page"), Some(&variant_hash))
                        .is_some()
                );
                if index == 0 {
                    first = (variant_hash, variant_hex);
                }
            }
            assert_eq!(bounded.parsed.lock_recover().entries.len(), MAX_PARSED_SURFACES);
            backing.lock_recover().remove(&first.1);
            assert!(
                bounded
                    .surface(&document, Some("notes.page"), Some(&first.0))
                    .is_none(),
                "evicted surface must not stay retained in ContentSurfaces::parsed"
            );
        }

        phase a_surface_in_its_authored_form_is_refused;
        // Only the compiled form is a surface: the `surface.toml` an author
        // writes is compiled by the build tools, and bytes of it at runtime
        // are no surface, whatever hash they came under.
        {
            let hash = *blake3::hash(FILE.as_bytes()).as_bytes();
            assert!(
                SurfaceFile::compiled(FILE.as_bytes()).is_err(),
                "the authored TOML is not the compiled form"
            );
            let hex = hex::encode(hash);
            let source = ContentSurfaces::new(move |_, wanted| {
                (wanted == hex).then(|| FILE.as_bytes().to_vec())
            });
            let document = WrittenDocument {
                workspace: "r",
                app: "notes",
                document: "p1",
            };
            assert!(
                source
                    .surface(&document, Some("notes.page"), Some(&hash))
                    .is_none(),
                "the authored form decides nothing"
            );
        }

        phase every_surface_is_the_compiled_form_of_its_author_file;
        {
            let apps = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../apps");
            let mut parsed = 0;
            for app in std::fs::read_dir(apps).unwrap() {
                let file = app.unwrap().path().join("surface.json");
                if !file.is_file() {
                    continue;
                }
                let bytes = std::fs::read(&file)
                    .unwrap_or_else(|error| panic!("{}: {error}", file.display()));
                let text = std::str::from_utf8(&bytes).expect("a surface file is UTF-8");
                assert_eq!(
                    canonical_json(text).as_deref(),
                    Some(text),
                    "{} is the canonical compiled form",
                    file.display()
                );
                let surface = SurfaceFile::compiled(&bytes)
                    .unwrap_or_else(|error| panic!("{}: {error}", file.display()));
                assert!(surface.own_resource().is_some(), "{}", file.display());
                // It is what the authored file beside it compiles to; a surface a model
                // publishes has no authored file, and is compiled straight from its code.
                let authored = file.with_file_name("surface.toml");
                if authored.is_file() {
                    let compiled = tilo_surface_compile::compile_file(&authored)
                        .unwrap_or_else(|error| panic!("{}: {error}", authored.display()));
                    assert_eq!(
                        compiled,
                        text,
                        "{} is the compiled form of {}",
                        file.display(),
                        authored.display()
                    );
                }
                parsed += 1;
            }
            assert!(parsed > 0, "found the apps' surfaces");
        }
    }

    const CANONICAL_JSON_CORPUS: &[(&str, &str, &[u8])] = &[
        (
            "nested_unsorted",
            r#"{"z":{"b":2,"a":1},"a":{"d":{"y":true,"x":false},"c":[3,2,1]},"m":0}"#,
            br#"{"a":{"c":[3,2,1],"d":{"x":false,"y":true}},"m":0,"z":{"a":1,"b":2}}"#,
        ),
        (
            "utf8_vs_utf16_key_order",
            r#"{"\uD83D\uDE00":4,"\uE000":3,"é":2,"z":1}"#,
            b"{\"z\":1,\"\xc3\xa9\":2,\"\xee\x80\x80\":3,\"\xf0\x9f\x98\x80\":4}",
        ),
        (
            "non_bmp_vs_bmp_high_key_order",
            r#"{"\uD83D\uDE80":1,"\uFFFF":2,"\uE000":3}"#,
            b"{\"\xee\x80\x80\":3,\"\xef\xbf\xbf\":2,\"\xf0\x9f\x9a\x80\":1}",
        ),
        (
            "ascii_empty_prefix_key_order",
            r#"{"b":1,"":2,"a":3,"ab":4,"B":5,"A":6}"#,
            br#"{"":2,"A":6,"B":5,"a":3,"ab":4,"b":1}"#,
        ),
        (
            "nested_ten_keys",
            r#"{"k9":9,"k8":8,"k7":{"j9":9,"j8":8,"j7":7,"j6":6,"j5":5,"j4":4,"j3":3,"j2":2,"j1":1,"j0":0},"k6":6,"k5":5,"k4":4,"k3":3,"k2":2,"k1":1,"k0":0}"#,
            br#"{"k0":0,"k1":1,"k2":2,"k3":3,"k4":4,"k5":5,"k6":6,"k7":{"j0":0,"j1":1,"j2":2,"j3":3,"j4":4,"j5":5,"j6":6,"j7":7,"j8":8,"j9":9},"k8":8,"k9":9}"#,
        ),
        ("empty_object", "{}", b"{}"),
        ("empty_array", "[]", b"[]"),
        ("empty_string", r#""""#, br#""""#),
        (
            "line_seps_fffd_and_solidus",
            r#""\u2028\u2029\ufffd/""#,
            b"\"\xe2\x80\xa8\xe2\x80\xa9\xef\xbf\xbd/\"",
        ),
        (
            "all_32_control_bytes_value",
            r#""\u0000\u0001\u0002\u0003\u0004\u0005\u0006\u0007\u0008\u0009\u000a\u000b\u000c\u000d\u000e\u000f\u0010\u0011\u0012\u0013\u0014\u0015\u0016\u0017\u0018\u0019\u001a\u001b\u001c\u001d\u001e\u001f""#,
            br#""\u0000\u0001\u0002\u0003\u0004\u0005\u0006\u0007\b\t\n\u000b\f\r\u000e\u000f\u0010\u0011\u0012\u0013\u0014\u0015\u0016\u0017\u0018\u0019\u001a\u001b\u001c\u001d\u001e\u001f""#,
        ),
        (
            "all_32_control_bytes_key",
            r#"{"a":2,"\u0000\u0001\u0002\u0003\u0004\u0005\u0006\u0007\u0008\u0009\u000a\u000b\u000c\u000d\u000e\u000f\u0010\u0011\u0012\u0013\u0014\u0015\u0016\u0017\u0018\u0019\u001a\u001b\u001c\u001d\u001e\u001f":1}"#,
            br#"{"\u0000\u0001\u0002\u0003\u0004\u0005\u0006\u0007\b\t\n\u000b\f\r\u000e\u000f\u0010\u0011\u0012\u0013\u0014\u0015\u0016\u0017\u0018\u0019\u001a\u001b\u001c\u001d\u001e\u001f":1,"a":2}"#,
        ),
        (
            "escaped_and_unicode_string",
            r#""q\"b\\c\u0000\u0001\u0007\u0008\u0009\u000a\u000b\u000c\u000d\u000e\u001f\u007f café 日本語 🚀""#,
            b"\"q\\\"b\\\\c\\u0000\\u0001\\u0007\\b\\t\\n\\u000b\\f\\r\\u000e\\u001f\x7f caf\xc3\xa9 \xe6\x97\xa5\xe6\x9c\xac\xe8\xaa\x9e \xf0\x9f\x9a\x80\"",
        ),
        (
            "escaped_keys_object",
            r#"{"q\"b\\c\u0000\b\t\n\f\r\u001f\u007f":2,"a":1}"#,
            b"{\"a\":1,\"q\\\"b\\\\c\\u0000\\b\\t\\n\\f\\r\\u001f\x7f\":2}",
        ),
        ("i64_min", "-9223372036854775808", b"-9223372036854775808"),
        ("i64_max", "9223372036854775807", b"9223372036854775807"),
        (
            "u64_above_i64_max",
            "9223372036854775808",
            b"9223372036854775808",
        ),
        ("u64_max", "18446744073709551615", b"18446744073709551615"),
        ("zero", "0", b"0"),
        ("negative_zero", "-0.0", b"-0.0"),
        ("float_whole", "1.0", b"1.0"),
        ("float_tenth", "0.1", b"0.1"),
        ("float_1e20", "1e20", b"1e+20"),
        ("float_1e21", "1e21", b"1e+21"),
        ("float_1e_neg5", "1e-5", b"0.00001"),
        ("float_1e_neg7", "1e-7", b"1e-7"),
        ("float_min_subnormal", "5e-324", b"5e-324"),
        (
            "float_max_finite",
            "1.7976931348623157e308",
            b"1.7976931348623157e+308",
        ),
        ("float_1e15", "1e15", b"1000000000000000.0"),
        ("float_0_3_ulp", "0.30000000000000004", b"0.30000000000000004"),
        ("bool_true", "true", b"true"),
        ("bool_false", "false", b"false"),
        ("null", "null", b"null"),
        (
            "mixed_array",
            r#"[null,true,false,0,-1,1.0,0.1,-0.0,"a\"b",[],{},{"b":2,"a":1}]"#,
            br#"[null,true,false,0,-1,1.0,0.1,-0.0,"a\"b",[],{},{"a":1,"b":2}]"#,
        ),
    ];

    #[test]
    fn canonical_bytes_are_pinned_for_shared_corpus() {
        const PINNED_NESTED_DIGEST: [u8; 32] = [
            0x94, 0x8c, 0x6e, 0x61, 0xfa, 0x0a, 0xef, 0x3c, 0x6b, 0xf7, 0x26, 0xc5, 0x9a, 0xae,
            0xa9, 0x25, 0xe2, 0x72, 0x8f, 0x60, 0x66, 0xdb, 0xf3, 0x26, 0x2c, 0x35, 0x86, 0x70,
            0x24, 0x53, 0xef, 0x94,
        ];

        for &(name, input, expected) in CANONICAL_JSON_CORPUS {
            let value: serde_json::Value = serde_json::from_str(input).unwrap();
            assert_eq!(canonical(&value).as_bytes(), expected, "row {name}");
            assert_eq!(
                canonical_json(input).as_deref().map(str::as_bytes),
                Some(expected),
                "canonical_json row {name}"
            );
        }
        let nested: serde_json::Value = serde_json::from_str(CANONICAL_JSON_CORPUS[0].1).unwrap();
        assert_eq!(
            *blake3::hash(canonical(&nested).as_bytes()).as_bytes(),
            PINNED_NESTED_DIGEST
        );
    }

    /// A record the system keeps for its app is judged by the system's declaration of it, whatever
    /// surface of the app a change names, the app's package declaring none of it; another app's
    /// record of that kind finds no surface at all, its package's copy included.
    #[test]
    fn a_record_the_system_keeps_is_judged_by_its_declaration_and_only_for_its_app() {
        const VAULT: &str = "passwords.workspace-vault";
        let declared = tilo_surface_compile::compile(&FILE.replace("notes.page", VAULT))
            .expect("the fixture is a surface");
        let declared = SurfaceFile::compiled(declared.as_bytes()).expect("a surface");
        let vault = declared
            .resource(VAULT)
            .expect("the vault's declaration")
            .clone();
        crate::app_surface::Surfaces::process().declare_system("so.tilo.passwords", vault);
        // Both apps' packages are here, and the squatter's names the vault's kind itself.
        let package = tilo_surface_compile::compile(FILE).expect("a surface");
        let squatter =
            tilo_surface_compile::compile(&FILE.replace("notes.page", VAULT)).expect("a surface");
        let (package_hash, squatter_hash) = (
            *blake3::hash(package.as_bytes()).as_bytes(),
            *blake3::hash(squatter.as_bytes()).as_bytes(),
        );
        let source = ContentSurfaces::new(move |_, wanted| {
            [&package, &squatter]
                .into_iter()
                .find(|bytes| blake3::hash(bytes.as_bytes()).to_hex().as_str() == wanted)
                .map(|bytes| bytes.as_bytes().to_vec())
        });
        let record_named = |app, document| WrittenDocument {
            workspace: "w",
            app,
            document,
        };
        let record = |app| record_named(app, "vault");
        assert!(
            source
                .surface(
                    &record("so.tilo.passwords"),
                    Some(VAULT),
                    Some(&package_hash)
                )
                .is_some(),
            "the vault's writes are judged by the system's declaration"
        );
        assert!(
            source
                .surface(&record("so.tilo.passwords"), Some(VAULT), None)
                .is_some(),
            "whatever version of Passwords they name"
        );
        let fixed = crate::workspace_document_of_kind(VAULT)
            .and_then(|kept| kept.fixed)
            .expect("the vault's fixed id");
        for vault in [fixed, "*/passwords.workspace-vault#0"] {
            assert_eq!(
                source
                    .surface(
                        &record_named("so.tilo.passwords", vault),
                        None,
                        Some(&package_hash)
                    )
                    .map(|surface| surface.kind().to_owned()),
                Some(VAULT.to_owned()),
                "a change of {vault} naming no kind is the vault's, not the package's own"
            );
        }
        assert!(
            source
                .surface(&record("test.squatter"), Some(VAULT), Some(&squatter_hash))
                .is_none(),
            "another app's record of the vault's kind is judged by nothing"
        );
    }

    #[test]
    fn a_packages_surface_lists_the_actions_that_take_no_record() {
        let json = canonical(&serde_json::json!({
            "resources": [
                {
                    "kind": "tl.so.tilo.mail",
                    "label": "Mail",
                    "version": 1,
                    "verbs": [
                        {
                            "id": "ejo2352x",
                            "name": "set_signature",
                            "kind": "undoable",
                            "label": "Signature",
                            "params": [{"name": "signature", "required": true, "type": "text"}],
                        },
                        {
                            "id": "hxawl5lh",
                            "name": "empty_trash",
                            "kind": "outside",
                            "label": "Empty trash",
                            "destructive": true,
                        },
                        {
                            "id": "revise",
                            "name": "revise",
                            "kind": "undoable",
                            "label": "Revise",
                            "tags": ["audience:agents"],
                        },
                    ],
                },
                {
                    "kind": "tl.so.tilo.mail.Account",
                    "label": "Account",
                    "version": 1,
                    "verbs": [{"id": "q", "kind": "read", "label": "Read the account"}],
                },
            ],
        }));
        let file = SurfaceFile::from_json(&json).expect("a compiled surface");
        let actions = file.package_actions("so.tilo.mail", "Mail");
        let named = |action: &str| {
            actions
                .iter()
                .find(|found| found.address.action == action)
                .unwrap_or_else(|| panic!("{action} is offered: {actions:?}"))
        };

        let signature = named("set_signature");
        assert_eq!(signature.address.resource, "tl:so.tilo.mail");
        assert_eq!(signature.resource_kind, "tl.so.tilo.mail");
        assert_eq!(signature.resource_label, "Mail");
        assert_eq!(signature.action_label, "Signature");
        assert_eq!(signature.contract.kind, ActionKind::Undoable);
        let param = &signature.params[0];
        assert_eq!(param.name, "signature");
        assert_eq!(param.ty, ParamType::Text);
        assert!(param.required);

        let empty = named("empty_trash");
        assert_eq!(empty.contract.kind, ActionKind::Outside);
        assert_eq!(empty.contract.risk, RiskLevel::Destructive);
        assert_eq!(
            empty.contract.confirmation,
            tilo_actions::ConfirmationPolicy::Confirm
        );

        // The audience the surface carries is the contract's own, so a listing that offers
        // people's rows never shows an agents-only verb before the app runs.
        let revise = named("revise");
        assert_eq!(revise.contract.audience(), tilo_actions::Audience::Agents);
        assert!(!revise.contract.reaches_people() && revise.contract.reaches_agents());
        assert!(!revise.contract.a_person_can_take_now());
        assert!(signature.contract.a_person_can_take_now());

        assert_eq!(
            actions.len(),
            3,
            "an action on a record of the app's is the running instance's to list"
        );
    }
}
