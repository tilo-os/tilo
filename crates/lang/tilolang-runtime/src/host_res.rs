//! Imports over resources: reads, mutations, collections, record init, references.
//!
//! Reads are typed by the metadata, never by the guest: the stored shape is turned into a
//! value of the field's declared type. Mutations are checked twice: they need an action
//! frame (so a transaction), and the action's module must own the resource's type (the
//! compiler guarantees both; the host does not trust it).

use std::collections::BTreeMap;
use std::rc::Rc;

use serde_json::Value as Json;

use crate::abi::Imp;
use crate::core::{Args, Core, HResult, ret_f64, ret_i32, ret_i64, ret_void, trap};
use crate::engine::Wasm;
use crate::error::RuntimeError;
use crate::handles::FrameKind;
use crate::ids::{AppId, ItemId, ModuleHash, TypeId};
use crate::meta::{FieldKind, Ty};
use crate::num::{counter_to_float, float_to_counter};
use crate::registry::{FieldInfo, TypeInfo};
use crate::store::{Applied, FieldRead, FieldSpec, FieldValue, Lit, Mutation, Scalar, Txn};
use crate::value::{CollRef, RecordInit, RefValue, ResourceRef, Value, from_json, to_json};

/// Where a verb sends an item: the parent it stands under, and the place beside a row.
type Placed = (Option<(ItemId, TypeId)>, PlaceAt);

/// Where `place` sends an item and the branch under it.
enum PlaceAt {
    /// At the end of the collection.
    End,
    /// Just before an item.
    Before(ItemId),
    /// Just after an item and everything under it.
    After(ItemId),
}

/// Everything a mutation import needs to know before it touches the store.
struct MutCtx {
    target: ResourceRef,
    field: FieldInfo,
    txn: Txn,
}

/// The field `field` (by id) of a type.
fn field_in<'a>(info: &'a TypeInfo, field: &str) -> HResult<&'a FieldInfo> {
    match info.field(field) {
        Some(f) => Ok(f),
        None => trap(format!(
            "type `{}` has no field `{field}`; fields are: {}",
            info.name,
            info.field_names()
        )),
    }
}

fn spec(f: &FieldInfo) -> FieldSpec {
    FieldSpec {
        id: f.id.clone(),
        kind: f.kind,
    }
}

/// The scalar to store for `v` in a register of type `ty`.
pub(crate) fn to_scalar(v: &Value, ty: &Ty) -> Result<Scalar, String> {
    match (v, ty) {
        (Value::Int(i), Ty::Bool) => Ok(Scalar::Bool(*i != 0)),
        (Value::Bool(b), Ty::Bool) => Ok(Scalar::Bool(*b)),
        (Value::Int(i), Ty::Int) => Ok(Scalar::Int(*i)),
        (Value::Float(f), Ty::Float) => Ok(Scalar::Float(*f)),
        (Value::Text(s), Ty::Text) => Ok(Scalar::Text(s.clone())),
        (Value::Text(s), Ty::Date | Ty::Time | Ty::Identifier) => {
            check_dated(s, ty)?;
            Ok(Scalar::Text(s.clone()))
        }
        // A control picking a person hands their identity as text; none is an empty text.
        (Value::Text(s), Ty::Actor) => {
            let who = crate::ids::actor_of_text(s).ok_or_else(|| format!("{s} names no one"))?;
            to_json(&Value::Actor(who)).map(Scalar::Json)
        }
        (Value::Text(s), Ty::Option(inner)) if matches!(**inner, Ty::Actor) => {
            if s.is_empty() {
                return to_json(&Value::none()).map(Scalar::Json);
            }
            let who = crate::ids::actor_of_text(s).ok_or_else(|| format!("{s} names no one"))?;
            to_json(&Value::some(Value::Actor(who))).map(Scalar::Json)
        }
        // A control picking an optional day hands its text, empty for none.
        (Value::Text(s), Ty::Option(inner)) if matches!(**inner, Ty::Date | Ty::Time) => {
            if s.is_empty() {
                return to_json(&Value::none()).map(Scalar::Json);
            }
            check_dated(s, inner)?;
            to_json(&Value::some(Value::Text(s.clone()))).map(Scalar::Json)
        }
        (Value::Int(_) | Value::Float(_) | Value::Bool(_) | Value::Text(_), _) => Err(format!(
            "a {} cannot be stored in a field of that type",
            v.kind_name()
        )),
        (other, _) => to_json(other).map(Scalar::Json),
    }
}

/// Why `text` is not a value of `ty`, a Date or a Time.
pub(crate) fn check_dated(text: &str, ty: &Ty) -> Result<(), String> {
    match ty {
        Ty::Date => tilolang::types::check_date(text),
        Ty::Time => tilolang::types::check_time(text),
        Ty::Identifier => tilolang::identifier::normalize(text).and_then(|held| {
            if held == text {
                Ok(())
            } else {
                Err(format!(
                    "`{text}` is not an identifier as it is held; write `{held}`"
                ))
            }
        }),
        _ => Ok(()),
    }
}

/// A scalar the compiler boxed with `some_i` / `some_f` to pass it as a handle, unboxed. Any
/// other value is returned as it is.
pub(crate) fn unboxed(v: Value) -> Value {
    match v {
        Value::Opt(Some(inner))
            if matches!(*inner, Value::Int(_) | Value::Float(_) | Value::Bool(_)) =>
        {
            *inner
        }
        other => other,
    }
}

/// The key under which a set element or map key is stored.
fn key_of(v: &Value) -> Result<String, String> {
    match v {
        Value::Text(s) => Ok(s.clone()),
        Value::Int(i) => Ok(i.to_string()),
        Value::Float(f) => Ok(f.to_string()),
        Value::Ref(r) => Ok(r.target.id_string()),
        Value::Actor(p) => Ok(crate::ids::actor_text(p)),
        // A case is kept by its declaration id, which a rename of the case keeps.
        Value::Enum(e) if e.fields.is_empty() => Ok(e.variant.clone()),
        Value::Enum(_) => {
            Err("a case that carries values cannot be a set element or map key".to_owned())
        }
        other => Err(format!(
            "a {} cannot be a set element or map key",
            other.kind_name()
        )),
    }
}

/// Separates a key of a map of sets from one of its elements in the entry that stores the
/// element: never part of a key or an element ([`MAP_SET_SEPARATOR`]).
///
/// A `Map<Set<T>>` stores each element of each key's set as an entry of its own,
/// `"{key}\u{1f}{element}" = true`, so two people adding to one key's set at once both stay
/// (as `tilo_resource::Reactions` keys reactions); reading it groups them again.
const MAP_SET_SEPARATOR: char = '\u{1f}';

/// The entry that stores `element` in the set of `key`.
fn map_set_entry(key: &str, element: &str) -> String {
    format!("{key}{MAP_SET_SEPARATOR}{element}")
}

pub(crate) fn inner_ty(ty: &Ty) -> Option<&Ty> {
    match ty {
        Ty::Collection(t) | Ty::Set(t) | Ty::Map(t) | Ty::List(t) | Ty::Option(t) => Some(t),
        _ => None,
    }
}

impl Core {
    /// The type of `ty`'s package, and of the type itself.
    ///
    /// # Errors
    ///
    /// A message when no loaded package declares it, and for a resource of another app the
    /// want that loads that app's package ([`Core::missing_type`]).
    pub(crate) fn type_of_ref(
        &self,
        ty: &str,
    ) -> Result<(Rc<crate::registry::Package>, Rc<TypeInfo>), String> {
        let found = {
            let registry = self.registry.borrow();
            // A resource of an app this runtime does not run names its type `app#Type`: the app's
            // description (`load_foreign`) declares it.
            let id = match crate::meta::foreign_type(ty) {
                Some(key) => registry.type_for(&key),
                None => Some(ty.to_owned()),
            };
            id.and_then(|id| registry.type_info(&id))
        };
        found.ok_or_else(|| self.missing_type(ty))
    }

    /// Why a read of a resource of `ty` failed — no loaded package declares it — and, for a
    /// resource of an app whose package this runtime does not hold, the ask that loads that
    /// app's package ([`crate::Runtime::take_wanted_packages`]): the view call renders its
    /// waiting state and runs again when the package arrives ([`crate::foreign::packages_key`]).
    /// A type no app declares (`app#Type` names one) is a read waiting on nothing: a fault.
    pub(crate) fn missing_type(&self, ty: &str) -> String {
        let why = format!("type `{ty}` is not declared by any loaded package");
        // A type of an app whose package this runtime does not hold may come: ask for it, and
        // the call waits rather than faults. One of an app loaded here is a mistake in the
        // view, and stays a fault.
        let may_come = crate::meta::foreign_type(ty)
            .is_some_and(|key| !self.registry.borrow().holds_app(&key.app));
        if may_come && self.wanted_packages.borrow_mut().want(ty) {
            self.foreign.borrow().remember_waiting(&why);
        }
        why
    }

    /// Why a call of the view `view` of `app` failed — no loaded package declares it — and, for
    /// a view of an app whose package this runtime does not hold, the ask that loads that app's
    /// package ([`crate::Runtime::take_wanted_packages`]): the call draws its waiting state
    /// where it stands and runs again when the package arrives
    /// ([`crate::foreign::packages_key`]). A view of an app this runtime runs that declares
    /// none is a fault.
    pub(crate) fn missing_view(&self, app: &str, view: &str) -> RuntimeError {
        let why = format!("view {view} of `{app}` is not declared by any loaded package");
        // A view of an app whose package this runtime does not hold may come: ask for it, and
        // the call waits rather than faults. One of an app loaded here is a mistake in the
        // view, and stays a fault.
        if !self.registry.borrow().holds_app(app) {
            self.wanted_packages.borrow_mut().want_app(app);
            self.foreign.borrow().remember_waiting(&why);
        }
        RuntimeError::NotFound(why)
    }

    pub(crate) fn ref_arg(&self, h: i32) -> HResult<RefValue> {
        self.with_val(h, |v| match v {
            Value::Ref(r) => Ok(r.clone()),
            other => trap(format!(
                "expected a resource reference, got {}",
                other.kind_name()
            )),
        })
    }

    pub(crate) fn lookup_field(
        &self,
        r: &ResourceRef,
        field: &str,
    ) -> HResult<(Rc<TypeInfo>, FieldInfo)> {
        let (_, info) = self.type_of_ref(&r.ty)?;
        let f = field_in(&info, field)?.clone();
        Ok((info, f))
    }

    /// Check a stored or parsed reference against the type stored in the document.
    pub(crate) fn verify_ref(&self, r: &ResourceRef) -> Result<(), String> {
        let stored = self.store.borrow().type_of(r).map_err(|e| e.to_string())?;
        if stored == r.ty {
            Ok(())
        } else {
            Err(format!(
                "reference {} is a `{stored}`, not a `{}`",
                r.id_string(),
                r.ty
            ))
        }
    }

    /// The type a resource is stored as: what an item of a collection of several types is.
    pub(crate) fn stored_type(&self, at: &ResourceRef) -> String {
        self.store.borrow().type_of(at).unwrap_or_default()
    }

    /// Check a reference read from a field. A target that is gone (removed, or not synced yet)
    /// is still a reference: it compares equal and reading its fields fails then. Only a
    /// target of another type than the reference claims is refused.
    pub(crate) fn verify_stored_ref(&self, r: &ResourceRef) -> Result<(), String> {
        match self.store.borrow().type_of(r) {
            Ok(stored) if stored == r.ty => Ok(()),
            Ok(stored) => Err(format!(
                "reference {} is a `{stored}`, not a `{}`",
                r.id_string(),
                r.ty
            )),
            Err(crate::store::StoreError::NotFound(_)) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Re-create the references inside a stored value as the reading module's.
    fn adopt(&self, v: Value, author: Option<&ModuleHash>) -> Result<Value, String> {
        Ok(match v {
            Value::Ref(r) => {
                self.verify_stored_ref(&r.target)?;
                Value::Ref(RefValue {
                    target: r.target,
                    author: author.cloned(),
                })
            }
            Value::List(items) => Value::List(self.adopt_all(items, author)?),
            Value::Tuple(items) => Value::Tuple(self.adopt_all(items, author)?),
            Value::Opt(Some(x)) => Value::some(self.adopt(*x, author)?),
            Value::Enum(mut e) => {
                for v in e.fields.values_mut() {
                    *v = self.adopt(std::mem::replace(v, Value::Unit), author)?;
                }
                Value::Enum(e)
            }
            other => other,
        })
    }

    fn adopt_all(
        &self,
        items: Vec<Value>,
        author: Option<&ModuleHash>,
    ) -> Result<Vec<Value>, String> {
        items.into_iter().map(|x| self.adopt(x, author)).collect()
    }

    fn scalar_value(&self, s: Scalar, author: Option<&ModuleHash>) -> Result<Value, String> {
        Ok(match s {
            Scalar::Bool(b) => Value::Bool(b),
            Scalar::Int(i) => Value::Int(i),
            Scalar::Float(f) => Value::Float(f),
            Scalar::Text(t) => Value::Text(t),
            Scalar::Json(j) => self.adopt(from_json(&j)?, author)?,
        })
    }

    pub(crate) fn item_type(&self, ty: &Ty) -> Result<Rc<TypeInfo>, String> {
        let Some(Ty::Record(key)) = inner_ty(ty) else {
            return Err("the field's element type is not a record".to_owned());
        };
        let reg = self.registry.borrow();
        let id = reg.type_for(key).ok_or_else(|| {
            format!(
                "element type `{}` is not declared by any loaded package",
                key.name
            )
        })?;
        reg.type_info(&id)
            .map(|(_, t)| t)
            .ok_or_else(|| format!("element type `{}` is not loaded", key.name))
    }

    /// Read a field of a resource as a value of its declared type. References in it are
    /// attributed to `author`.
    ///
    /// # Errors
    ///
    /// A message when the store cannot read the field or the stored shape does not fit.
    pub fn read_value(
        &self,
        target: &ResourceRef,
        field: &FieldInfo,
        author: Option<&ModuleHash>,
    ) -> Result<Value, String> {
        // A resource of an app this runtime does not run has no record here: what it shows is
        // its reading, as the session published it.
        if crate::foreign::is_foreign(target) {
            let registry = self.registry.borrow();
            let blobs = self.blobs.borrow();
            return self.foreign.borrow_mut().field(
                target,
                field,
                author,
                &registry,
                blobs.as_deref(),
            );
        }
        let fv = match self.store.borrow().read(target, &spec(field)) {
            Ok(fv) => fv,
            // A root nobody opened yet reads as it would start (`root T` names it anywhere).
            Err(crate::store::StoreError::NotFound(_)) if self.unmade(target) => match field.kind {
                FieldKind::Collection => FieldValue::Items(Vec::new()),
                FieldKind::Set => FieldValue::Keys(Vec::new()),
                FieldKind::Map => FieldValue::Entries(Vec::new()),
                FieldKind::Counter => FieldValue::Counter(0),
                FieldKind::Text => FieldValue::Text(
                    field
                        .default
                        .as_ref()
                        .and_then(Json::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                ),
                FieldKind::RichText => FieldValue::Rich(crate::rich::RichValue::default()),
                FieldKind::Bytes => {
                    FieldValue::Bytes(crate::store::BytesData::Inline(Rc::new(Vec::new())))
                }
                FieldKind::Register => FieldValue::Absent,
            },
            Err(e) => return Err(e.to_string()),
        };
        let value = self.field_value(target, field, fv, author)?;
        // A record of the same type it names (a note's parent) that the one the code reads for
        // may not read is not named: the nearest one above it they may read stands in for it,
        // or none, as if it were never there.
        if let Value::Opt(Some(held)) = &value
            && let Value::Ref(above) = &**held
            && above.target.ty == target.ty
            && let Some(who) = self.reading_for()
            && !self.reads_as(&who, &above.target)
        {
            return self.read_value(&above.target, field, author);
        }
        Ok(value)
    }

    /// The record `r` names as it stood at the version `version` names, as JSON: each field by
    /// name, a collection's items inline, each with its id. It is the store's own read at a
    /// change ([`crate::store::Store::read_at`]), so a reader compares past states without a
    /// copy of the log.
    pub(crate) fn record_at(&self, r: i32, version: i32) -> HResult<Option<Wasm>> {
        let Value::Ref(at) = self.val(r)? else {
            return trap("record_at takes a resource");
        };
        let version = self.text(version)?;
        let json = self.record_json_at(&at.target, &version).or_else(trap)?;
        let text = serde_json::to_string(&json).or_else(|e| trap(e.to_string()))?;
        self.ret_h(Value::text(text))
    }

    /// `target`'s record at `version`, as JSON: its fields by name, its collection items inline.
    fn record_json_at(&self, target: &ResourceRef, version: &str) -> Result<Json, String> {
        let info = self
            .registry
            .borrow()
            .type_info(&target.ty)
            .map(|(_, info)| Rc::clone(&info))
            .ok_or_else(|| format!("`{}` is not a type this workspace knows", target.ty))?;
        let mut fields = serde_json::Map::new();
        for f in &info.fields {
            let fv = self
                .store
                .borrow()
                .read_at(target, &spec(f), version)
                .map_err(|error| error.to_string())?;
            let v = self.field_value(target, f, fv, None)?;
            fields.insert(f.name.clone(), self.plain_json(&v, version)?);
        }
        Ok(serde_json::json!({
            "id": target.id_string(),
            "type": target.ty,
            "fields": fields,
        }))
    }

    /// `v` as a reader of a record reads it: plain JSON, with no tag for a list, an option or a
    /// map, and a collection's items as records of their own.
    fn plain_json(&self, v: &Value, version: &str) -> Result<Json, String> {
        Ok(match v {
            Value::Unit | Value::Opt(None) => Json::Null,
            Value::Opt(Some(inner)) => self.plain_json(inner, version)?,
            Value::List(items) => Json::Array(
                items
                    .iter()
                    .map(|item| match item {
                        Value::Ref(r) => self.record_json_at(&r.target, version),
                        other => self.plain_json(other, version),
                    })
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            Value::Map(entries) => {
                let mut out = serde_json::Map::new();
                for (key, value) in entries {
                    let Value::Text(key) = key else {
                        return to_json(v);
                    };
                    out.insert(key.clone(), self.plain_json(value, version)?);
                }
                Json::Object(out)
            }
            Value::Rec(rec) => {
                let info = self
                    .registry
                    .borrow()
                    .type_info(&rec.ty)
                    .map(|(_, info)| Rc::clone(&info));
                let mut out = serde_json::Map::new();
                for (id, value) in &rec.fields {
                    let name = info
                        .as_ref()
                        .and_then(|info| info.field(id))
                        .map_or_else(|| id.clone(), |f| f.name.clone());
                    out.insert(name, self.plain_json(value, version)?);
                }
                Json::Object(out)
            }
            // An enum, rich text and anything else keep their stored form.
            other => to_json(other)?,
        })
    }

    /// A field of `target` as the store holds it (`fv`), as a value of its declared type:
    /// [`Self::read_value`] of a value read some other way (as a change wrote it).
    ///
    /// # Errors
    ///
    /// A message when the stored shape does not fit the field.
    pub fn field_value(
        &self,
        target: &ResourceRef,
        field: &FieldInfo,
        fv: FieldValue,
        author: Option<&ModuleHash>,
    ) -> Result<Value, String> {
        match (field.kind, fv) {
            (FieldKind::Register, FieldValue::Absent) => {
                if let Some(held) = self.held_ref(target, field) {
                    return Ok(held);
                }
                crate::value::declared_default(&field.ty, field.default.as_ref())
                    .map_err(|why| format!("`{}` of `{}`: {why}", field.name, target.id_string()))
            }
            (FieldKind::Register, FieldValue::Scalar(s)) => self.scalar_value(s, author),
            (FieldKind::Counter, FieldValue::Counter(c)) => Ok(if field.ty == Ty::Float {
                Value::Float(counter_to_float(c))
            } else {
                Value::Int(c)
            }),
            (FieldKind::Text, FieldValue::Text(t)) => Ok(Value::Text(t)),
            (FieldKind::RichText, FieldValue::Rich(r)) => Ok(Value::Rich(r)),
            (FieldKind::Bytes, FieldValue::Bytes(data)) => self.bytes_value(data),
            // A record written before the field held anything reads as bytes of nothing.
            (FieldKind::Bytes, FieldValue::Absent) => Ok(Value::Bytes(Rc::new(Vec::new()))),
            // A store that reads a record's bytes from what its key held (the platform's, at a
            // past version) hands them as the stored form.
            (FieldKind::Bytes, FieldValue::Scalar(Scalar::Json(json))) => {
                crate::store::BytesData::from_json(&json)
                    .and_then(|data| self.bytes_value(data))
                    .map_err(|why| format!("`{}` of `{}`: {why}", field.name, target.id_string()))
            }
            (FieldKind::Collection, FieldValue::Items(ids)) => {
                let one = match inner_ty(&field.ty) {
                    Some(Ty::Union(_)) => None,
                    _ => Some(self.item_type(&field.ty)?.id.clone()),
                };
                Ok(Value::List(
                    ids.iter()
                        .map(|id| {
                            let ty = match &one {
                                Some(ty) => ty.clone(),
                                None => self.stored_type(&target.item(id, String::new())),
                            };
                            Value::Ref(RefValue {
                                target: Rc::new(target.item(id, ty)),
                                author: author.cloned(),
                            })
                        })
                        .collect(),
                ))
            }
            (FieldKind::Set, FieldValue::Keys(keys)) => self.keys_value(field, keys, author),
            (FieldKind::Map, FieldValue::Entries(entries))
                if matches!(inner_ty(&field.ty), Some(Ty::Set(_))) =>
            {
                let element = inner_ty(&field.ty).and_then(inner_ty);
                // Each element is an entry of its own: grouped by key again, in key order.
                let mut sets: BTreeMap<String, Vec<String>> = BTreeMap::new();
                for (entry, _) in entries {
                    if let Some((key, el)) = entry.split_once(MAP_SET_SEPARATOR) {
                        sets.entry(key.to_owned()).or_default().push(el.to_owned());
                    }
                }
                sets.into_iter()
                    .map(|(key, mut elements)| {
                        elements.sort();
                        Ok(Value::Tuple(vec![
                            Value::Text(key),
                            self.elements_value(element, elements, author)?,
                        ]))
                    })
                    .collect::<Result<Vec<_>, String>>()
                    .map(Value::List)
            }
            (FieldKind::Map, FieldValue::Entries(entries)) => entries
                .into_iter()
                .map(|(k, v)| {
                    Ok(Value::Tuple(vec![
                        Value::Text(k),
                        self.scalar_value(v, author)?,
                    ]))
                })
                .collect::<Result<Vec<_>, String>>()
                .map(Value::List),
            // A map or a set the resource was made without holds nothing, as its type's fields
            // start that way: a record written before the field existed reads as it would start.
            (FieldKind::Set, FieldValue::Absent) => Ok(Value::List(Vec::new())),
            (FieldKind::Map, FieldValue::Absent) => Ok(Value::Map(Vec::new())),
            (kind, other) => Err(format!(
                "field `{}` of kind {kind:?} holds {other:?}",
                field.name
            )),
        }
    }

    /// The bytes of `data` as a value: the data itself, or what the device's content store holds
    /// at the address it names.
    pub(crate) fn bytes_value(&self, data: crate::store::BytesData) -> Result<Value, String> {
        match data {
            crate::store::BytesData::Inline(bytes) => Ok(Value::Bytes(bytes)),
            crate::store::BytesData::Kept { hash, .. } => {
                let held = self
                    .blobs
                    .borrow()
                    .as_ref()
                    .and_then(|blobs| blobs.read(&hash));
                match held {
                    Some(bytes) => Ok(Value::Bytes(Rc::new(bytes))),
                    None => Err(format!("its bytes (`{hash}`) are not on this device yet")),
                }
            }
        }
    }

    /// `v` (`Bytes`) as the field stores it: the data itself when it is small, else kept in the
    /// device's content store, named by its hash and length.
    pub(crate) fn bytes_data(&self, v: &Value) -> Result<crate::store::BytesData, String> {
        let Value::Bytes(data) = v else {
            return Err(format!("expected bytes, got {}", v.kind_name()));
        };
        crate::store::BytesData::of(data, || {
            let len = u64::try_from(data.len()).unwrap_or(u64::MAX);
            // Bytes read from a file are the store's already: the record names that content.
            if let Some((address, sealed)) = self.content_of(data) {
                return Some((address, len, sealed));
            }
            let kept = self
                .blobs
                .borrow()
                .as_ref()
                .and_then(|blobs| blobs.keep("bytes", "application/octet-stream", data).ok());
            // In the one spelling a file read back is kept in; what is none is refused below.
            kept.map(|file| {
                let (address, sealed) =
                    crate::host_blob::kept_at(&file.hash).unwrap_or((file.hash, None));
                (address, len, sealed)
            })
        })
    }

    fn keys_value(
        &self,
        field: &FieldInfo,
        keys: Vec<String>,
        author: Option<&ModuleHash>,
    ) -> Result<Value, String> {
        self.elements_value(inner_ty(&field.ty), keys, author)
    }

    /// The elements a set of `element` type stores as `keys`.
    fn elements_value(
        &self,
        element: Option<&Ty>,
        keys: Vec<String>,
        author: Option<&ModuleHash>,
    ) -> Result<Value, String> {
        let items = keys
            .into_iter()
            .map(|k| match element {
                Some(Ty::Actor) => crate::ids::actor_of_text(&k)
                    .map(Value::Actor)
                    .ok_or_else(|| format!("{k} names no one")),
                Some(Ty::Int) => k
                    .parse::<i64>()
                    .map(Value::Int)
                    .map_err(|e| format!("set element `{k}`: {e}")),
                Some(Ty::Float) => k
                    .parse::<f64>()
                    .map(Value::Float)
                    .map_err(|e| format!("set element `{k}`: {e}")),
                Some(Ty::Record(key)) => {
                    let ty = self
                        .registry
                        .borrow()
                        .type_for(key)
                        .ok_or_else(|| format!("element type `{}` is not loaded", key.name))?;
                    let target = ResourceRef::parse_id(&k, ty).ok_or("malformed set element")?;
                    self.verify_stored_ref(&target)?;
                    Ok(Value::Ref(RefValue {
                        target: Rc::new(target),
                        author: author.cloned(),
                    }))
                }
                Some(Ty::Enum(key)) => self.registry.borrow().enum_value(key, &k).map(Value::Enum),
                _ => Ok(Value::Text(k)),
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(Value::List(items))
    }

    fn res_get(&self, rh: i32, fh: i32) -> HResult<Value> {
        // A record value (one `json.decode` read) has its fields where it was built, not in the
        // store: a read of one is that value, or what the type declares for a field text left
        // out. Its id comes when it is put in a collection.
        if self.with_val(rh, |v| Ok(matches!(v, Value::Rec(_))))? {
            return self.record_field(rh, fh);
        }
        if self.frames.borrow().run().is_some_and(|run| run.journaled) {
            return self.journaled_field(rh, fh);
        }
        self.live_field(rh, fh)
    }

    /// A field of a record value built in the run, read where it was built.
    fn record_field(&self, rh: i32, fh: i32) -> HResult<Value> {
        let field = self.text(fh)?;
        self.record_field_named(rh, &field)
    }

    /// The id a record value declares as its field `id`, by the name its type gives it.
    fn record_id(&self, rh: i32) -> HResult<Value> {
        let field = self.with_val(rh, |v| {
            let Value::Rec(rec) = v else {
                return trap("expected a record");
            };
            let registry = self.registry.borrow();
            let info = registry.type_info(&rec.ty).map(|(_, info)| info);
            match info
                .as_ref()
                .and_then(|info| info.fields.iter().find(|f| f.name == "id"))
            {
                Some(f) => Ok(f.id.clone()),
                None => trap(format!(
                    "`{}` declares no id, and is no stored resource",
                    info.as_ref()
                        .map_or(rec.ty.as_str(), |info| info.name.as_str())
                )),
            }
        })?;
        self.record_field_named(rh, &field)
    }

    /// The field `field` (by its id) of a record value built in the run.
    fn record_field_named(&self, rh: i32, field: &str) -> HResult<Value> {
        self.with_val(rh, |v| {
            let Value::Rec(rec) = v else {
                return trap("expected a record");
            };
            let registry = self.registry.borrow();
            let Some((_, info)) = registry.type_info(&rec.ty) else {
                return trap(format!(
                    "`{}` is not declared by any loaded package",
                    rec.ty
                ));
            };
            let f = field_in(&info, field)?.clone();
            match rec.fields.get(&f.id) {
                Some(held) => Ok(whole_map(f.kind, held.clone())),
                None => match crate::value::declared_default(&f.ty, f.default.as_ref()) {
                    Ok(v) => Ok(whole_map(f.kind, v)),
                    Err(why) => trap(why),
                },
            }
        })
    }

    /// The entries a map field of a record value built in the run holds, keyed as the record was
    /// built: `json.decode` reads an object into one, and a record literal names one.
    fn record_map_pairs(&self, rh: i32, fh: i32) -> HResult<Vec<(Value, Value)>> {
        let field = self.text(fh)?;
        let ty = self.with_val(rh, |v| match v {
            Value::Rec(rec) => Ok(rec.ty.clone()),
            other => trap(format!("expected a record, got {}", other.kind_name())),
        })?;
        let (_, info) = self.type_of_ref(&ty)?;
        let f = field_in(&info, &field)?.clone();
        if f.kind != FieldKind::Map {
            return trap(format!("field `{}` is not a map", f.name));
        }
        match self.record_field(rh, fh)? {
            Value::Map(entries) => Ok(entries),
            other => trap(format!(
                "a map field holds {}, not a map",
                other.kind_name()
            )),
        }
    }

    /// A field read in a journaled run: through its journal, which takes the frames to record
    /// the read, and holds it whole, so a replay reads what the run read, not the store.
    fn journaled_field(&self, rh: i32, fh: i32) -> HResult<Value> {
        let target = Rc::unwrap_or_clone(self.ref_arg(rh)?.target);
        let field = self.text(fh)?;
        let (_, f) = self.lookup_field(&target, &field)?;
        let author = self.module_of_frame()?;
        // A collection reads as one, as outside a journaled run: what the journal keeps of it is
        // each read the run makes of its listing ([`Core::coll_listing`]), and a filter the store
        // answers reads only the items it kept, so a stroke among ten thousand marks never lists
        // them all.
        if f.kind == FieldKind::Collection && !crate::foreign::is_foreign(&target) {
            let item = match inner_ty(&f.ty) {
                Some(Ty::Union(_)) => String::new(),
                _ => self.item_type(&f.ty)?.id.clone(),
            };
            return Ok(Value::Coll(Rc::new(CollRef {
                target: Rc::new(target),
                field: f.id,
                item,
                author: Some(author),
                filter: None,
                order: None,
                pinned: crate::value::Pinned(Some(std::cell::OnceCell::new())),
            })));
        }
        let value = self.journaled_read(|| Ok(self.read_value(&target, &f, Some(&author))?))?;
        Ok(whole_map(f.kind, value))
    }

    /// A field read from the store, or from another app's reading, outside a journaled run.
    fn live_field(&self, rh: i32, fh: i32) -> HResult<Value> {
        // The hottest import: a view over a list reads a field of every item. The reference,
        // the field's name and the author are read where they are held, not copied.
        let (value, read, reading) = {
            let frames = self.frames.borrow();
            let target = match frames.get(rh)? {
                Value::Ref(r) => &r.target,
                other => {
                    return trap(format!(
                        "expected a resource reference, got {}",
                        other.kind_name()
                    ));
                }
            };
            let (_, info) = self.type_of_ref(&target.ty)?;
            let f = match frames.get(fh)? {
                Value::Text(field) => field_in(&info, field)?,
                other => return trap(format!("expected text, got {}", other.kind_name())),
            };
            let top = frames.top()?;
            let author = &top.module;
            let in_view = frames.view().is_some();
            // A resource of an app this runtime does not run reads from its reading, which the
            // host sets as it follows the session's watch: the slot it moves is what marks the
            // views that read it.
            if crate::foreign::is_foreign(target) {
                // Marked whether or not the reading holds the field yet: a view that read a
                // record before its reading came runs again when it does.
                let key = crate::foreign::reading_key(target);
                match self.read_value(target, f, Some(author)) {
                    // A map field reads as the map it is, from a reading as from the store: a
                    // view that hands it to a component hands one shape wherever the record is
                    // kept, and `keys()` and `get(key)` are asked of it the same way.
                    Ok(value) => (whole_map(f.kind, value), None, Some(key)),
                    Err(why) => {
                        drop(frames);
                        self.note_reading(key);
                        return trap(why);
                    }
                }
            } else if f.kind == FieldKind::Collection {
                // A collection of a union's types names no one item type: each item's is its own.
                let item = match inner_ty(&f.ty) {
                    Some(Ty::Union(_)) => String::new(),
                    _ => self.item_type(&f.ty)?.id.clone(),
                };
                let coll = Rc::new(CollRef {
                    target: Rc::clone(target),
                    field: f.id.clone(),
                    item,
                    author: Some(author.clone()),
                    filter: None,
                    order: None,
                    pinned: crate::value::Pinned((!in_view).then(std::cell::OnceCell::new)),
                });
                // Outside a view it reads as it is now, whatever the code writes after.
                if !in_view {
                    self.coll_listing(&coll)?;
                }
                (Value::Coll(coll), None, None)
            } else {
                let value = whole_map(f.kind, self.read_value(target, f, Some(author))?);
                (value, Some((target.id_string(), f.id.clone())), None)
            }
        };
        if let Some(key) = reading {
            self.note_reading(key);
        }
        if let Some(read) = read
            && let Some(vs) = self.frames.borrow_mut().view_mut()
        {
            vs.reads.push(read);
        }
        Ok(value)
    }

    /// Mark the reading slot `key` of a resource of another app as read by the view running:
    /// it runs again when the host sets a new reading of it.
    pub(crate) fn note_reading(&self, key: crate::view_state::StateKey) {
        let generation = self.view_states.borrow().generation(&key);
        let seen = i64::try_from(generation).unwrap_or(i64::MAX);
        self.note_state_read(key, generation, &Value::Int(seen));
    }

    fn mut_ctx(&self, rh: i32, fh: i32) -> HResult<MutCtx> {
        let r = self.ref_arg(rh)?;
        let field = self.text(fh)?;
        let (info, f) = self.lookup_field(&r.target, &field)?;
        let (txn, module) = {
            let frames = self.frames.borrow();
            let frame = frames.top()?;
            match &frame.kind {
                FrameKind::Action(a) => (a.txn, frame.module.clone()),
                _ => {
                    return trap(format!(
                        "`{}` is a stored resource, which changes only inside an action; outside one, a field is set only on a record value (one built with its fields or read from text)",
                        info.name
                    ));
                }
            }
        };
        let owner = self.registry.borrow().type_owner(&r.target.ty).cloned();
        if owner.as_ref() != Some(&module) {
            return trap(format!(
                "an action may only change its own module's types; `{}` belongs to another module",
                info.name
            ));
        }
        // A root nobody made yet is made by the first write to it: the record a collection
        // insert puts under it stands in a resource the store holds, and a field written here
        // has a resource to be written. It starts with what its type starts with, in this
        // change, as the host makes it when it first opens it.
        if r.target.item.is_none() && r.target.doc.starts_with("root-") {
            let made = {
                let store = self.store.borrow();
                store.type_of(&r.target).is_ok()
            };
            if !made {
                let Some(new) = self.registry.borrow().new_record(&r.target.ty) else {
                    return trap(format!(
                        "no type `{}` for the root `{}`",
                        r.target.ty, r.target.doc
                    ));
                };
                self.make_in_change(&new, &r.target.doc, txn)
                    .map_err(|error| crate::engine::HostFail::Trap(error.to_string()))?;
                self.touched(r.target.id_string());
            }
        }
        Ok(MutCtx {
            target: Rc::unwrap_or_clone(r.target),
            field: f,
            txn,
        })
    }

    fn apply_mut(&self, ctx: &MutCtx, m: &Mutation) -> HResult<Applied> {
        let applied = self.journaled_apply(ctx.txn, &ctx.target, m)?;
        self.touched(ctx.target.id_string());
        Ok(applied)
    }

    /// Note that the running action changed the resource `id`: a version of it (reflection).
    fn touched(&self, id: String) {
        if let Ok(frame) = self.frames.borrow_mut().top_mut()
            && let FrameKind::Action(state) = &mut frame.kind
        {
            state.touched.insert(id);
        }
    }

    fn res_set(&self, rh: i32, fh: i32, v: &Value) -> HResult<Option<Wasm>> {
        let ctx = self.mut_ctx(rh, fh)?;
        // A field holding a record of its own (one made with its resource, an item of the same
        // document) keeps that record: a record value given to it is written into it field by
        // field, so the record stays the item it is and what reads the field keeps reading a
        // record with an id, whose own fields can be changed in turn.
        if let Value::Rec(rec) = v
            && crate::held::holds(&ctx.field)
        {
            let Some(ty) = self.held_type(&ctx.field) else {
                return trap("the record's type is not loaded");
            };
            let Some(Value::Ref(held)) = self.held_ref(&ctx.target, &ctx.field) else {
                return trap("the field holds no record of its own");
            };
            let target = Rc::unwrap_or_clone(held.target);
            self.init_item(&ctx, &ty, &target, rec)?;
            self.touched(target.id_string());
            let m = Mutation::SetRegister {
                field: ctx.field.id.clone(),
                value: to_scalar(
                    &Value::Ref(RefValue {
                        target: Rc::new(target),
                        author: held.author,
                    }),
                    &ctx.field.ty,
                )?,
            };
            self.apply_mut(&ctx, &m)?;
            return ret_void();
        }
        let id = ctx.field.id.clone();
        let m = match ctx.field.kind {
            FieldKind::Register => Mutation::SetRegister {
                field: id,
                value: to_scalar(v, &ctx.field.ty)?,
            },
            FieldKind::Text => match v {
                Value::Text(t) => Mutation::SetText {
                    field: id,
                    text: t.clone(),
                },
                other => return trap(format!("expected text, got {}", other.kind_name())),
            },
            FieldKind::RichText => match v {
                Value::Rich(r) => Mutation::SetRich {
                    field: id,
                    value: r.clone(),
                },
                other => return trap(format!("expected rich text, got {}", other.kind_name())),
            },
            FieldKind::Bytes => Mutation::SetBytes {
                field: id,
                data: self.bytes_data(v)?,
            },
            FieldKind::Counter => {
                return trap("`=` on a counter field loses concurrent updates; use res_add");
            }
            _ => return trap("container fields change through their methods, not `=`"),
        };
        self.apply_mut(&ctx, &m)?;
        ret_void()
    }

    fn res_add(&self, rh: i32, fh: i32, delta: Result<i64, f64>) -> HResult<Option<Wasm>> {
        let ctx = self.mut_ctx(rh, fh)?;
        if ctx.field.kind != FieldKind::Counter {
            return trap(format!("field `{}` is not a counter", ctx.field.name));
        }
        let units = match (delta, &ctx.field.ty) {
            (Ok(i), Ty::Int) => i,
            (Err(f), Ty::Float) => match float_to_counter(f) {
                Some(u) => u,
                None => return trap("counter delta is not finite or out of range"),
            },
            _ => return trap("counter delta does not match the field's type"),
        };
        let field = ctx.field.id.clone();
        self.apply_mut(
            &ctx,
            &Mutation::AddCounter {
                field,
                delta: units,
            },
        )?;
        ret_void()
    }

    /// The types a collection's items may be: one, or each case of a union.
    fn coll_field(&self, ctx: &MutCtx) -> HResult<Vec<Rc<TypeInfo>>> {
        if ctx.field.kind != FieldKind::Collection {
            return trap(format!("field `{}` is not a collection", ctx.field.name));
        }
        Ok(self.item_types(&ctx.field.ty)?)
    }

    /// The record types the elements of `ty` may be: its element type, or each case of a union.
    pub(crate) fn item_types(&self, ty: &Ty) -> Result<Vec<Rc<TypeInfo>>, String> {
        match inner_ty(ty) {
            Some(Ty::Union(keys)) => keys.iter().map(|key| self.record_info(key)).collect(),
            _ => Ok(vec![self.item_type(ty)?]),
        }
    }

    fn record_info(&self, key: &tilolang::types::TypeKey) -> Result<Rc<TypeInfo>, String> {
        let reg = self.registry.borrow();
        let id = reg
            .type_for(key)
            .ok_or_else(|| format!("type `{}` is not declared by any loaded package", key.name))?;
        reg.type_info(&id)
            .map(|(_, t)| t)
            .ok_or_else(|| format!("type `{}` is not loaded", key.name))
    }

    /// The item `item` names, which must be in this collection.
    fn item_arg(&self, ctx: &MutCtx, item: i32) -> HResult<String> {
        let r = self.ref_arg(item)?;
        let within = self
            .store
            .borrow()
            .container(&r.target)
            .ok()
            .flatten()
            .is_some_and(|(holder, field)| {
                field == ctx.field.id
                    && holder.doc == ctx.target.doc
                    && holder.item == ctx.target.item
            });
        match &r.target.item {
            Some(id) if within => Ok(id.clone()),
            _ => trap("the item does not belong to this collection"),
        }
    }

    /// The item `item` names, to move into this collection: an item of the same document, of a
    /// type the collection holds, and not this collection's holder or an item holding it.
    fn moved_arg(&self, ctx: &MutCtx, item_tys: &[Rc<TypeInfo>], item: i32) -> HResult<String> {
        let r = self.ref_arg(item)?;
        let Some(id) = r.target.item.clone() else {
            return trap("a document is in no collection to move it from");
        };
        if r.target.doc != ctx.target.doc {
            return trap("an item moves within its document; this collection is in another one");
        }
        let store = self.store.borrow();
        let ty = store
            .type_of(&r.target)
            .map_err(|e| crate::engine::HostFail::Trap(e.to_string()))?;
        if !item_tys.iter().any(|t| t.id == ty) {
            let held: Vec<&str> = item_tys.iter().map(|t| t.name.as_str()).collect();
            return trap(format!(
                "the collection holds `{}`, not the item's type",
                held.join(" | ")
            ));
        }
        // Into itself, or into an item inside it, it would hold itself.
        let mut at = Some(ctx.target.clone());
        while let Some(holder) = at {
            if holder.item.as_deref() == Some(id.as_str()) {
                return trap("an item cannot go inside itself");
            }
            at = store
                .container(&holder)
                .map_err(|e| crate::engine::HostFail::Trap(e.to_string()))?
                .map(|(parent, _)| parent);
        }
        Ok(id)
    }

    /// Insert the record under construction into the collection field of the resource the call
    /// names, under the id it gives (`coll_insert_as`: a migration keeping the id an earlier build
    /// gave the item), the one its key names (`coll_insert_keyed`), else under a fresh one.
    ///
    /// A keyed item's id is the collection's and the key's: every device that inserts under that
    /// key inserts the same item, so two that do it apart merge into one, and an insert where the
    /// item already stands is that item, unchanged.
    fn coll_insert(&self, imp: Imp, a: &Args<'_>) -> HResult<Option<Wasm>> {
        let (rh, fh, init) = (a.h(0)?, a.h(1)?, a.h(2)?);
        let ctx = self.mut_ctx(rh, fh)?;
        let kept = match imp {
            Imp::CollInsertAs => Some(self.text(a.h(3)?)?),
            Imp::CollInsertKeyed => {
                Some(keyed_id(&ctx.target, &ctx.field.id, &self.text(a.h(3)?)?))
            }
            _ => None,
        };
        let item_tys = self.coll_field(&ctx)?;
        let Value::Rec(rec) = self.val(init)? else {
            return trap("expected a record under construction");
        };
        let Some(item_ty) = item_tys.iter().find(|t| t.id == rec.ty).cloned() else {
            let held: Vec<&str> = item_tys.iter().map(|t| t.name.as_str()).collect();
            return trap(format!(
                "the collection holds `{}`, not `{}`",
                held.join(" | "),
                rec.ty
            ));
        };
        // The insert is one write of the run: a run that is run again after a call it waited on
        // already made the item, and its journal answers the insert whole (the id it gave, or
        // that a keyed item already stood) without asking the store, which holds the item now.
        let keyed = imp == Imp::CollInsertKeyed;
        let made = self.journaled_write(
            || self.insert_item(&ctx, &item_ty, &rec, (kept.clone(), keyed)),
            Clone::clone,
            Ok,
        )?;
        let Some(id) = made.clone().or(kept) else {
            return trap("the run diverged from its journal: the insert names no item");
        };
        let target = ctx.target.item(&id, item_ty.id.clone());
        let author = Some(self.module_of_frame()?);
        if made.is_none() {
            // A keyed item that already stood is that item, unchanged.
            return self.ret_h(Value::Ref(RefValue {
                target: Rc::new(target),
                author,
            }));
        }
        // What the item starts with is part of inserting it: its type's initial action writes in
        // this same change, when the package whose code this is declares the type.
        let pkg = author
            .as_ref()
            .filter(|module| self.registry.borrow().type_owner(&item_ty.id) == Some(*module))
            .and_then(|module| self.registry.borrow().package(module));
        if let Some(pkg) = pkg
            && let Some(initial) = pkg.meta.initial_of(&item_ty.id)
        {
            self.start_content(&pkg, initial, &target)
                .map_err(|e| crate::engine::HostFail::Trap(e.to_string()))?;
        }
        self.ret_h(Value::Ref(RefValue {
            target: Rc::new(target),
            author,
        }))
    }

    /// The item [`Core::coll_insert`] makes, with its fields and the records it holds: its id,
    /// or `None` for a keyed item (`keyed`) that already stands, which the insert leaves as it is.
    fn insert_item(
        &self,
        ctx: &MutCtx,
        item_ty: &TypeInfo,
        rec: &RecordInit,
        (kept, keyed): (Option<String>, bool),
    ) -> HResult<Option<String>> {
        if keyed
            && let Some(id) = &kept
            && self
                .store
                .borrow()
                .type_of(&ctx.target.item(id, item_ty.id.clone()))
                .is_ok()
        {
            return Ok(None);
        }
        let new = crate::store::NewResource {
            ty: item_ty.id.clone(),
            app: AppId::default(),
            fields: item_ty.specs(),
            text_defaults: item_ty.text_defaults(),
        };
        let id = match kept {
            Some(id) => id,
            None => self
                .seeded_id()
                .unwrap_or_else(|| self.store.borrow_mut().fresh_id("i")),
        };
        let applied = self.apply_mut(
            ctx,
            &Mutation::CollInsert {
                field: ctx.field.id.clone(),
                item: new,
                index: None,
                id: Some(id),
            },
        )?;
        let Applied::Item(id) = applied else {
            return trap("the store did not return the new item");
        };
        let target = ctx.target.item(&id, item_ty.id.clone());
        self.touched(target.id_string());
        self.init_item(ctx, item_ty, &target, rec)?;
        // A record field the new item was not given holds a record of its own, made with it.
        if crate::held::holds_any(item_ty) {
            let held = self.make_held(
                &target,
                item_ty,
                &|field| rec.fields.contains_key(field),
                &|at, m| {
                    self.journaled_apply(ctx.txn, at, m)
                        .map_err(|fail| match fail {
                            crate::engine::HostFail::Trap(why) => why,
                            crate::engine::HostFail::Suspend => {
                                "making a held record cannot wait".to_owned()
                            }
                        })
                },
            )?;
            for id in held {
                self.touched(id);
            }
        }
        Ok(Some(id))
    }

    fn init_item(
        &self,
        ctx: &MutCtx,
        ty: &TypeInfo,
        target: &ResourceRef,
        rec: &RecordInit,
    ) -> HResult<()> {
        self.init_record(ctx, ty, target, rec, 0)
    }

    /// [`init_item`] with how deep into the records it holds it is: a field holding a record of
    /// its own is written into the record made with `target`, never stored beside it as a value,
    /// so the records a record holds stay items of the same document.
    fn init_record(
        &self,
        ctx: &MutCtx,
        ty: &TypeInfo,
        target: &ResourceRef,
        rec: &RecordInit,
        depth: usize,
    ) -> HResult<()> {
        if depth > crate::held::DEPTH {
            return trap("records holding records nest deeper than any package can declare");
        }
        for (fid, v) in &rec.fields {
            let Some(f) = ty.field(fid) else {
                return trap(format!("`{}` has no field `{fid}`", ty.name));
            };
            if let (FieldKind::Register, Value::Rec(inner)) = (f.kind, v)
                && crate::held::holds(f)
            {
                let Some(inner_ty) = self.held_type(f) else {
                    return trap("the record's type is not loaded");
                };
                let Some(Value::Ref(held)) = self.held_ref(target, f) else {
                    return trap("the field holds no record of its own");
                };
                let child = Rc::unwrap_or_clone(held.target);
                self.init_record(ctx, &inner_ty, &child, inner, depth.saturating_add(1))?;
                self.touched(child.id_string());
                let m = Mutation::SetRegister {
                    field: f.id.clone(),
                    value: to_scalar(
                        &Value::Ref(RefValue {
                            target: Rc::new(child),
                            author: held.author,
                        }),
                        &f.ty,
                    )?,
                };
                self.journaled_apply(ctx.txn, target, &m)?;
                continue;
            }
            let m = match (f.kind, v) {
                // A register holding a record, a reference, a list or a set (`to_scalar`'s
                // last arm) is one JSON value in the record: a place's resource, a note's
                // tags. A register is one value, replaced whole.
                (FieldKind::Register, v) => Mutation::SetRegister {
                    field: f.id.clone(),
                    value: to_scalar(v, &f.ty)?,
                },
                (FieldKind::Counter, Value::Int(i)) => Mutation::AddCounter {
                    field: f.id.clone(),
                    delta: *i,
                },
                (FieldKind::Text, Value::Text(t)) => Mutation::SetText {
                    field: f.id.clone(),
                    text: t.clone(),
                },
                (FieldKind::RichText, Value::Rich(r)) => Mutation::SetRich {
                    field: f.id.clone(),
                    value: r.clone(),
                },
                (FieldKind::Bytes, v @ Value::Bytes(_)) => Mutation::SetBytes {
                    field: f.id.clone(),
                    data: self.bytes_data(v)?,
                },
                _ => {
                    return trap(format!(
                        "cannot initialise field `{}` of `{}`",
                        f.name, ty.name
                    ));
                }
            };
            self.journaled_apply(ctx.txn, target, &m)?;
        }
        // A text field the new item was not given starts as the words its type declares: the store
        // reads an unwritten text field as empty, never as its default.
        for f in &ty.fields {
            if f.kind != FieldKind::Text || rec.fields.contains_key(&f.id) {
                continue;
            }
            let Some(text) = f
                .default
                .as_ref()
                .and_then(Json::as_str)
                .filter(|t| !t.is_empty())
            else {
                continue;
            };
            let m = Mutation::SetText {
                field: f.id.clone(),
                text: text.to_owned(),
            };
            self.journaled_apply(ctx.txn, target, &m)?;
        }
        Ok(())
    }

    /// `@app.Type:id` or a root: the reference, checked against the store; a root nobody
    /// opened yet is still the root and reads as it would start.
    fn ref_lit(&self, a: &Args<'_>, device: Option<()>) -> HResult<Option<Wasm>> {
        let (app, ty, id) = (
            self.text(a.h(0)?)?,
            self.text(a.h(1)?)?,
            self.text(a.h(2)?)?,
        );
        // A device root is this device's own: its document stands under the device's resources,
        // so two devices of a person or of a workspace never read each other's readings. A host
        // that is a device of its own (the tests) reads `devices/local`.
        let id = match device {
            Some(()) => format!("devices/{}/{app}/{id}", self.device_name()),
            None => id,
        };
        let (pkg, info) = self.type_of_ref(&ty)?;
        // A task's host reads every app's records through its store while the program runs
        // (`Runtime::set_reader`), an app it runs no code of too: a resource of such an app is
        // the store's, of its declared type, and not one read from a reading the session
        // publishes, which reaches no task.
        let held = pkg.foreign && self.reader.borrow().is_some();
        let ty = if held { info.id.clone() } else { ty };
        // A named root of an app this runtime does not run is the resource the session
        // publishes it as: `device.sound` reads the reading of `sound`. Any other resource of
        // such an app (`resource(id, of: T)`) is the one its id names.
        if pkg.foreign && id == format!("root-{}", info.id) {
            let published = pkg
                .meta
                .named_roots
                .iter()
                .find(|root| root.ty == info.id)
                .and_then(|root| root.published.clone());
            let Some(doc) = published else {
                return trap(format!(
                    "`{}` of `{}` is not published by the session",
                    info.name, pkg.meta.app
                ));
            };
            let author = Some(self.module_of_frame()?);
            return self.ret_h(Value::Ref(RefValue {
                target: Rc::new(ResourceRef {
                    doc,
                    item: None,
                    ty: if held {
                        ty
                    } else {
                        format!("{}#{}", pkg.meta.app, info.name)
                    },
                }),
                author,
            }));
        }
        let target = if device.is_some() {
            // A device root's document is kept under the device, with no item: built here rather
            // than parsed, since a document's id holds steps of its own.
            ResourceRef {
                doc: id,
                item: None,
                ty,
            }
        } else {
            let Some(parsed) = ResourceRef::parse_id(&id, ty) else {
                return trap(format!("`{id}` is not a reference id"));
            };
            parsed
        };
        // Another app's resource is its app's to know (`resource(id, of: T)`); a root nobody
        // opened yet is still the root: it reads as it would start.
        if !crate::foreign::is_foreign(&target)
            && (!target.is_unmade_root() || self.store.borrow().type_of(&target).is_ok())
        {
            self.verify_ref(&target)?;
        }
        let author = Some(self.module_of_frame()?);
        self.ret_h(Value::Ref(RefValue {
            target: Rc::new(target),
            author,
        }))
    }

    pub(crate) fn resource_import(&self, imp: Imp, a: &Args<'_>) -> HResult<Option<Wasm>> {
        // A field set on a record value changes the value a local holds, not the store: no
        // journal records it, as none records building one.
        if matches!(
            imp,
            Imp::ResSetI
                | Imp::ResSetF
                | Imp::ResSetH
                | Imp::ResTextSet
                | Imp::ResAddI
                | Imp::ResAddF
        ) && self.with_val(a.h(0)?, |v| Ok(matches!(v, Value::Rec(_))))?
        {
            return self.rec_edit(imp, a);
        }
        match imp {
            Imp::RecordAt => self.record_at(a.h(0)?, a.h(1)?),
            // A change the code makes is one write of the run, answered whole by its journal when
            // the run is run again after a call: what it checks of the store and what it decides
            // from it (the item a removal takes, the place a move goes to) were checked and
            // decided when it was made, before the store held it.
            Imp::ResSetI
            | Imp::ResSetF
            | Imp::ResSetH
            | Imp::ResTextSet
            | Imp::ResAddI
            | Imp::ResAddF
            | Imp::CollRemove
            | Imp::CollMove
            | Imp::CollMoveTo
            | Imp::CollMoveAmong
            | Imp::CollPlace
            | Imp::SetAdd
            | Imp::SetRemove
            | Imp::MapPut
            | Imp::MapRemove
            | Imp::MapSetAdd
            | Imp::MapSetRemove => {
                self.journaled_write(|| self.resource_access(imp, a), |_| None, |_| ret_void())
            }
            _ => self.resource_access(imp, a),
        }
    }

    /// [`Core::resource_import`]: reading, making and changing resources.
    fn resource_access(&self, imp: Imp, a: &Args<'_>) -> HResult<Option<Wasm>> {
        match imp {
            Imp::ResGetI => {
                let v = self.res_get(a.h(0)?, a.h(1)?)?;
                ret_i64(v.as_int().map_or_else(
                    || trap(format!("field holds {}, not an int", v.kind_name())),
                    Ok,
                )?)
            }
            Imp::ResGetF => match self.res_get(a.h(0)?, a.h(1)?)? {
                Value::Float(f) => ret_f64(f),
                other => trap(format!("field holds {}, not a float", other.kind_name())),
            },
            Imp::ResGetH => {
                let v = self.res_get(a.h(0)?, a.h(1)?)?;
                self.ret_h(v)
            }
            Imp::ResSetI => self.res_set(a.h(0)?, a.h(1)?, &Value::Int(a.long(2)?)),
            Imp::ResSetF => self.res_set(a.h(0)?, a.h(1)?, &Value::Float(a.float(2)?)),
            Imp::ResSetH | Imp::ResTextSet => {
                let v = self.val_whole(a.h(2)?)?;
                self.res_set(a.h(0)?, a.h(1)?, &v)
            }
            Imp::ResAddI => self.res_add(a.h(0)?, a.h(1)?, Ok(a.long(2)?)),
            Imp::ResAddF => self.res_add(a.h(0)?, a.h(1)?, Err(a.float(2)?)),
            Imp::CollInsert
            | Imp::CollInsertAs
            | Imp::CollInsertKeyed
            | Imp::CollRemove
            | Imp::CollMove
            | Imp::CollMoveTo
            | Imp::CollMoveAmong
            | Imp::CollPlace => self.collection_access(imp, a),
            Imp::SetAdd
            | Imp::SetRemove
            | Imp::MapPut
            | Imp::MapRemove
            | Imp::MapSetAdd
            | Imp::MapSetRemove => self.set_map_import(imp, a),
            Imp::MapGetH | Imp::MapKeys => self.map_read_import(imp, a),
            Imp::MapNew
            | Imp::MapPutValue
            | Imp::MapRemoveValue
            | Imp::MapGetValue
            | Imp::MapKeysValue => self.map_value_import(imp, a),
            Imp::RecNew | Imp::RecSetI | Imp::RecSetF | Imp::RecSetH => self.rec_import(imp, a),
            Imp::RecOwn
            | Imp::RefLit
            | Imp::DeviceRefLit
            | Imp::RefEq
            | Imp::RefIs
            | Imp::RefId
            | Imp::RowKey => self.reference_access(imp, a),
            Imp::ResourceRef => self.resource_by_id(a.h(0)?),
            _ => trap("not a resource import"),
        }
    }

    /// [`resource_access`] for the collections: inserting, moving and removing an item, and the
    /// item this runtime read before.
    fn collection_access(&self, imp: Imp, a: &Args<'_>) -> HResult<Option<Wasm>> {
        match imp {
            Imp::CollInsert | Imp::CollInsertAs | Imp::CollInsertKeyed => self.coll_insert(imp, a),
            Imp::CollRemove => {
                let ctx = self.mut_ctx(a.h(0)?, a.h(1)?)?;
                self.coll_field(&ctx)?;
                let item = self.item_arg(&ctx, a.h(2)?)?;
                let field = ctx.field.id.clone();
                self.apply_mut(&ctx, &Mutation::CollRemove { field, item })?;
                ret_void()
            }
            // `move(x, after: y)` or `before: y`: beside an item of this collection, from
            // wherever `x` is in the document; it keeps its id.
            Imp::CollMove => {
                let ctx = self.mut_ctx(a.h(0)?, a.h(1)?)?;
                let item_tys = self.coll_field(&ctx)?;
                let item = self.moved_arg(&ctx, &item_tys, a.h(2)?)?;
                let neighbour = self.item_arg(&ctx, a.h(3)?)?;
                let after = a.h(4)? != 0;
                // Next to itself, it is where it was asked to be.
                if neighbour == item {
                    return ret_void();
                }
                self.coll_move_beside(&ctx, &item, &neighbour, after)
            }
            // `move(x, to: i)`: to the place `i` among the other items, as the invoker sees
            // them now. The store records it beside the item it then comes before, so a move
            // made elsewhere at the same time leaves it where this one meant.
            Imp::CollMoveTo => {
                let ctx = self.mut_ctx(a.h(0)?, a.h(1)?)?;
                let item_tys = self.coll_field(&ctx)?;
                let item = self.moved_arg(&ctx, &item_tys, a.h(2)?)?;
                let Ok(index) = usize::try_from(a.long(3)?) else {
                    return trap("a collection has no place before its first");
                };
                let field = ctx.field.id.clone();
                self.apply_mut(&ctx, &Mutation::CollMove { field, item, index })?;
                ret_void()
            }
            Imp::CollMoveAmong => self.coll_move_among(a),
            Imp::CollPlace => self.coll_place(a),
            _ => trap("not a collection import"),
        }
    }

    /// [`resource_access`] for records and references: what a reference is and names, and how a
    /// list row is called between builds.
    fn reference_access(&self, imp: Imp, a: &Args<'_>) -> HResult<Option<Wasm>> {
        match imp {
            Imp::RecOwn => {
                let h = a.h(0)?;
                let copied = self.with_val(h, |v| match v {
                    Value::Rec(rec) => Ok(Some(rec.clone())),
                    _ => Ok(None),
                })?;
                match copied {
                    Some(rec) => self.ret_h(Value::Rec(rec)),
                    None => ret_i32(h),
                }
            }
            Imp::RefLit => self.ref_lit(a, None),
            Imp::DeviceRefLit => self.ref_lit(a, Some(())),
            Imp::RefEq => {
                let (x, y) = (self.ref_arg(a.h(0)?)?, self.ref_arg(a.h(1)?)?);
                ret_i32(i32::from(x.target == y.target))
            }
            // Whether a resource is of the type `ty` (a case of a union).
            Imp::RefIs => {
                let r = self.ref_arg(a.h(0)?)?;
                let ty = self.text(a.h(1)?)?;
                let stored = if r.target.ty.is_empty() {
                    self.stored_type(&r.target)
                } else {
                    r.target.ty.clone()
                };
                // A resource of another app names its type `app#Type`: it is the type whose id
                // that app's package declares it under.
                let is = stored == ty
                    || crate::meta::foreign_type(&stored).is_some_and(|key| {
                        self.registry
                            .borrow()
                            .type_for(&key)
                            .is_some_and(|id| id == ty)
                    });
                ret_i32(i32::from(is))
            }
            Imp::RefId => {
                // A record value a service answered with (a sign-in's step, an account's row) is
                // no stored resource: its id is the one it declares.
                if self.with_val(a.h(0)?, |v| Ok(matches!(v, Value::Rec(_))))? {
                    return match self.record_id(a.h(0)?)? {
                        Value::Text(id) => self.ret_h(Value::Text(id)),
                        other => trap(format!(
                            "a record's declared id is text, not {}",
                            other.kind_name()
                        )),
                    };
                }
                let r = self.ref_arg(a.h(0)?)?;
                self.ret_h(Value::Text(r.target.id_string()))
            }
            // `row_key(v, index)`: what a list row is called between builds: the id of the
            // resource a reference names, and the row's place for a value the view made
            // itself, which names no stored thing.
            Imp::RowKey => {
                let at = a.long(1)?;
                let key = match self.val(a.h(0)?)? {
                    Value::Ref(r) => r.target.id_string(),
                    _ => at.to_string(),
                };
                self.ret_h(Value::Text(key))
            }
            // `resource(id)`: the resource the store keeps under `id`, read as its own type.
            // A place names what it shows by the id alone (`LayoutPlace.resource`), so a
            // shell reads the place's resource — its actions, its title — without knowing the
            // type ahead; a view that reads it runs again when it changes.
            _ => trap("not a reference import"),
        }
    }

    /// The reference `target` names with its type filled in when it came by its id alone: the
    /// record this runtime holds, else the reading another app published of it
    /// ([`crate::foreign::Foreign::type_of`]). `None` for an address neither knows.
    ///
    /// `resource(id)` and an event a view carries (`drop(resource)`, what a drag other views
    /// put down) read a resource by the address alone; both resolve it here, so one path names
    /// the type however the resource reached this runtime.
    pub(crate) fn resolve_ref(&self, target: &ResourceRef) -> Option<ResourceRef> {
        let mut resolved = ResourceRef::clone(target);
        if resolved.ty.is_empty() {
            // A record this runtime holds, by the id it holds it by; a tilolang app's resource
            // is held elsewhere, by the reading its app published of it, found below under the
            // reference that reading is kept by.
            resolved.ty = self.stored_type(&resolved);
        }
        if resolved.ty.is_empty() {
            return self.foreign.borrow().named(&resolved.id_string());
        }
        Some(resolved)
    }

    /// `resource(id)`: the resource the store keeps under `id`, read as its own type; `.none`
    /// for text naming none this store holds. A place names what it shows by the id alone, so a
    /// shell reads that resource — its actions, its title — without knowing the type ahead, and
    /// a view that reads it runs again when it changes.
    fn resource_by_id(&self, at: i32) -> HResult<Option<Wasm>> {
        let id = self.text(at)?;
        if id.is_empty() {
            return self.ret_h(Value::none());
        }
        let target = ResourceRef::parse_id(&id, String::new())
            .ok_or_else(|| crate::engine::HostFail::Trap(format!("`{id}` is no resource id")))?;
        let Some(target) = self.resolve_ref(&target) else {
            // Another app's resource whose reading has not come in yet: the view runs again
            // when a new one does.
            let key = crate::foreign::known_key();
            let (generation, seen) = {
                let states = self.view_states.borrow();
                (
                    states.generation(&key),
                    states.get(&key).cloned().unwrap_or_else(Value::none),
                )
            };
            self.note_state_read(key, generation, &seen);
            // Gone, or not synced here yet: the place still stands, showing nothing.
            return self.ret_h(Value::none());
        };
        let author = Some(self.module_of_frame()?);
        self.ret_h(Value::some(Value::Ref(RefValue {
            target: Rc::new(target),
            author,
        })))
    }

    /// Puts `item` beside the other item `neighbour` in this collection, before it or after it,
    /// as this change sees the collection's items. The store records it beside that neighbour,
    /// so a move made elsewhere at the same time leaves it where this one meant.
    fn coll_move_beside(
        &self,
        ctx: &MutCtx,
        item: &str,
        neighbour: &str,
        after: bool,
    ) -> HResult<Option<Wasm>> {
        let listing = self
            .store
            .borrow()
            .listing(&ctx.target, &spec(&ctx.field))
            .map_err(|e| crate::engine::HostFail::Trap(e.to_string()))?;
        // Where the neighbour stands among the others: a listing the store pages says where it
        // and the item stand from its index, without reading every item before them.
        let at = match (listing.position(neighbour), listing.position(item)) {
            (Some(None), _) => return trap("the item to go beside is not in this collection"),
            (Some(Some(next)), Some(stands)) => {
                next.saturating_sub(usize::from(stands.is_some_and(|stands| stands < next)))
            }
            _ => {
                let others: Vec<Rc<str>> = listing.iter().filter(|id| **id != *item).collect();
                let Some(at) = others.iter().position(|id| **id == *neighbour) else {
                    return trap("the item to go beside is not in this collection");
                };
                at
            }
        };
        let index = if after { at.saturating_add(1) } else { at };
        let field = ctx.field.id.clone();
        self.apply_mut(
            ctx,
            &Mutation::CollMove {
                field,
                item: item.to_owned(),
                index,
            },
        )?;
        ret_void()
    }

    /// `place(x, .parent, inside: p | before: y | after: y)`: the item and everything under it
    /// to one place of the tree its parent field says — at the end of `p`'s own (`none` for the
    /// end of the top level), just before `y`, or just after `y` and all it holds.
    ///
    /// `inside` names the row a view shows over the item, which may stand deeper than it: the
    /// item goes under the nearest of that row and the rows over it that stands beside the item
    /// (at the same level), so indenting a row moves it under its neighbour's branch and never
    /// out of it. A move takes the item's own branch with it, in its order, so a tree stays one
    /// however deep it is; each item placed names the one placed before it, which is what a
    /// concurrent move made elsewhere merges against.
    fn coll_place(&self, a: &Args<'_>) -> HResult<Option<Wasm>> {
        let ctx = self.mut_ctx(a.h(0)?, a.h(1)?)?;
        let item_tys = self.coll_field(&ctx)?;
        let parent_name = self.text(a.h(2)?)?;
        let item = self.moved_arg(&ctx, &item_tys, a.h(3)?)?;
        let target = self.val(a.h(4)?)?;
        let mode = a.h(5)?;
        let Some(parent) = item_tys
            .iter()
            .find_map(|t| t.field_by_id_or_name(&parent_name).cloned())
        else {
            return trap(format!(
                "the collection's items have no field `{parent_name}` to stand under"
            ));
        };
        let Some(read) =
            FieldRead::of(&parent.id, parent.kind, &parent.ty, parent.default.as_ref())
        else {
            return trap(format!("`{parent_name}` is a map, not a parent field"));
        };
        let listing = self
            .store
            .borrow()
            .listing(&ctx.target, &spec(&ctx.field))
            .map_err(|e| crate::engine::HostFail::Trap(e.to_string()))?;
        if !listing.holds(&item).unwrap_or(false) {
            return trap("the item is not in this collection");
        }
        let item_ty = self.item_ty(&ctx.target, &item)?;
        let branch = self.branch(&ctx, &read, &item, &item_ty)?;
        let ours = self.parent_of(&ctx, &read, &item, &item_ty)?;
        let given = Self::row_named(&target, &listing)?;
        let Some((new_parent, at)) = self.place_where(
            &ctx,
            &read,
            &item,
            &branch,
            &listing,
            ours.as_ref(),
            (mode, given),
        )?
        else {
            return ret_void();
        };
        // The item's parent first, so the rows that follow it read where they stand.
        if new_parent.as_ref().map(|(id, _)| id) != ours.as_ref().map(|(id, _)| id) {
            let value = match &new_parent {
                None => Value::none(),
                Some((id, ty)) => Value::some(Value::Ref(RefValue {
                    target: Rc::new(ctx.target.item(id, ty.clone())),
                    author: Some(self.module_of_frame()?),
                })),
            };
            let scalar = to_scalar(&value, &parent.ty)?;
            // The field is the item's, so the change is addressed to the item.
            let under = MutCtx {
                target: ctx.target.item(&item, item_ty),
                field: parent,
                txn: ctx.txn,
            };
            let write = Mutation::SetRegister {
                field: under.field.id.clone(),
                value: scalar,
            };
            self.apply_mut(&under, &write)?;
        }
        // The item's branch, in its order: each placed just after the one placed before it.
        let mut previous: Option<String> = None;
        for (id, _) in &branch {
            if let Some(before) = &previous {
                self.coll_move_beside(&ctx, id, before, true)?;
            } else {
                match &at {
                    PlaceAt::End => {
                        let field = ctx.field.id.clone();
                        self.apply_mut(
                            &ctx,
                            &Mutation::CollMove {
                                field,
                                item: id.clone(),
                                index: listing.len(),
                            },
                        )?;
                    }
                    PlaceAt::Before(before) => {
                        self.coll_move_beside(&ctx, id, before, false)?;
                    }
                    PlaceAt::After(anchor) => {
                        self.coll_move_beside(&ctx, id, anchor, true)?;
                    }
                }
            }
            previous = Some(id.clone());
        }
        ret_void()
    }

    /// The row a verb names, when the call names one: an item of this collection, as the id and
    /// type it is.
    fn row_named(
        target: &Value,
        listing: &crate::store::Listing,
    ) -> HResult<Option<(ItemId, TypeId)>> {
        let referenced = match target {
            Value::Opt(None) | Value::Unit => return Ok(None),
            Value::Opt(Some(held)) => match &**held {
                Value::Ref(r) => r,
                other => return trap(format!("a row is an item, not {}", other.kind_name())),
            },
            Value::Ref(r) => r,
            other => return trap(format!("a row is an item, not {}", other.kind_name())),
        };
        let Some(id) = referenced.target.item.clone() else {
            return trap("a row is an item, not a document");
        };
        if !listing.holds(&id).unwrap_or(false) {
            return trap("the row an item goes beside is not in this collection");
        }
        Ok(Some((id, referenced.target.ty.clone())))
    }

    /// Where `.place` sends the item `item` of the collection and the branch under it, by the
    /// `mode` the call names: `None` when there is no place to go — a first row has nothing over
    /// it to indent under, or to move over.
    ///
    /// `under` goes under the row above, or the branch of the row above it at this level; `up`
    /// and `down` step the item over the row beside it. Each takes the row the view shows, or —
    /// for a caller with no view, an agent — the item beside it in the tree.
    fn place_where(
        &self,
        ctx: &MutCtx,
        read: &FieldRead,
        item: &str,
        branch: &[(ItemId, TypeId)],
        listing: &crate::store::Listing,
        ours: Option<&(ItemId, TypeId)>,
        (mode, given): (i32, Option<(ItemId, TypeId)>),
    ) -> HResult<Option<Placed>> {
        let holds = |id: &str| branch.iter().any(|(held, _)| held == id);
        // Where a branch goes: after its last item that is not the item moved.
        let after = |row: &(ItemId, TypeId)| -> HResult<PlaceAt> {
            let held = self.branch(ctx, read, &row.0, &row.1)?;
            Ok(PlaceAt::After(
                held.iter()
                    .rev()
                    .find(|(id, _)| !holds(id))
                    .map_or_else(|| row.0.clone(), |(id, _)| id.clone()),
            ))
        };
        Ok(Some(match mode {
            // `inside: p`: at the end of `p`'s own, or of the top level for none.
            0 => match &given {
                None => (None, PlaceAt::End),
                Some(row) => {
                    if holds(&row.0) {
                        return trap("an item cannot go inside itself");
                    }
                    let row = row.clone();
                    let at = after(&row)?;
                    (Some(row), at)
                }
            },
            // `before: y` and `after: y`: beside the row named.
            1 | 2 => {
                let Some(row) = &given else {
                    return trap("`before` and `after` take the row to go beside");
                };
                if holds(&row.0) {
                    return trap("an item cannot go inside itself");
                }
                let parent = self.parent_of(ctx, read, &row.0, &row.1)?;
                let at = if mode == 1 {
                    PlaceAt::Before(row.0.clone())
                } else {
                    after(row)?
                };
                (parent, at)
            }
            // `under: over`: indent, under the row above.
            3 => {
                let Some(row) = &given else {
                    let Some(above) = self.row_above(ctx, read, listing, item, ours)? else {
                        return Ok(None);
                    };
                    if holds(&above.0) {
                        return trap("an item cannot go inside itself");
                    }
                    let chosen = self.beside(ctx, read, &above.0, &above.1, ours)?;
                    let at = after(&chosen)?;
                    return Ok(Some((Some(chosen), at)));
                };
                if holds(&row.0) {
                    return trap("an item cannot go inside itself");
                }
                let chosen = self.beside(ctx, read, &row.0, &row.1, ours)?;
                let at = after(&chosen)?;
                (Some(chosen), at)
            }
            // `up: over`: before the row above; `down: below`: after the row below.
            4 | 5 => {
                let beside = match &given {
                    Some(row) => Some(row.clone()),
                    None if mode == 4 => self.row_above(ctx, read, listing, item, ours)?,
                    None => self.row_below(ctx, read, listing, item, ours, branch)?,
                };
                let Some(row) = beside else {
                    return Ok(None);
                };
                // A row of another branch, as a list that groups its items shows, steps the item
                // over that branch's own at its own level.
                let row = self.beside(ctx, read, &row.0, &row.1, ours)?;
                let parent = self.parent_of(ctx, read, &row.0, &row.1)?;
                let at = if mode == 4 {
                    PlaceAt::Before(row.0)
                } else {
                    after(&row)?
                };
                (parent, at)
            }
            _ => return trap("place: no such place"),
        }))
    }

    /// The items of the tree under `id` in the collection's order, `id` first, each with the
    /// type it is.
    fn branch(
        &self,
        ctx: &MutCtx,
        read: &FieldRead,
        id: &str,
        ty: &str,
    ) -> HResult<Vec<(ItemId, TypeId)>> {
        let mut out = vec![(id.to_owned(), ty.to_owned())];
        let under = self
            .store
            .borrow()
            .relatives(
                &ctx.target,
                &ctx.field.id,
                &read.spec.id,
                &ctx.target.item(id, ty),
                true,
            )
            .map_err(|e| crate::engine::HostFail::Trap(e.to_string()))?;
        if let Some(found) = under {
            out.extend(found);
        } else {
            // A store that keeps no column of the parent field reads the items in their order.
            let listing = self
                .store
                .borrow()
                .listing(&ctx.target, &spec(&ctx.field))
                .map_err(|e| crate::engine::HostFail::Trap(e.to_string()))?;
            for held in listing.iter() {
                if &*held == id {
                    continue;
                }
                let held = held.to_string();
                let held_ty = self.item_ty(&ctx.target, &held)?;
                if self.under(&ctx.target, read, &held, &held_ty, id)? {
                    out.push((held, held_ty));
                }
            }
        }
        Ok(out)
    }

    /// Whether the item `id` stands anywhere under `top`.
    fn under(
        &self,
        at: &ResourceRef,
        read: &FieldRead,
        id: &str,
        ty: &str,
        top: &str,
    ) -> HResult<bool> {
        let mut cursor = Some((id.to_owned(), ty.to_owned()));
        let mut steps = 0usize;
        while let Some((item, ty)) = cursor {
            if item == top {
                return Ok(true);
            }
            steps = steps.saturating_add(1);
            if steps > 1_000_000 {
                return Ok(false);
            }
            cursor = self.parent_of_type(at, read, &item, &ty)?;
        }
        Ok(false)
    }

    /// The item `id` stands under, by the parent field `read`.
    fn parent_of(
        &self,
        ctx: &MutCtx,
        read: &FieldRead,
        id: &str,
        ty: &str,
    ) -> HResult<Option<(ItemId, TypeId)>> {
        self.parent_of_type(&ctx.target, read, id, ty)
    }

    /// [`Self::parent_of`] in `at`'s document.
    fn parent_of_type(
        &self,
        at: &ResourceRef,
        read: &FieldRead,
        id: &str,
        ty: &str,
    ) -> HResult<Option<(ItemId, TypeId)>> {
        let lit = self
            .store
            .borrow()
            .field_lit(&at.item(id, ty), read)
            .map_err(|e| crate::engine::HostFail::Trap(e.to_string()))?;
        match lit {
            Lit::Ref(parent) => {
                let target = ResourceRef::parse_id(&parent, String::new()).ok_or_else(|| {
                    crate::engine::HostFail::Trap(format!("`{parent}` is no item"))
                })?;
                let item = target.item.ok_or_else(|| {
                    crate::engine::HostFail::Trap("a parent names an item".to_owned())
                })?;
                let held = self.item_ty(at, &item)?;
                Ok(Some((item, held)))
            }
            _ => Ok(None),
        }
    }

    /// The row `id` or its nearest ancestor that stands beside the item under `ours`: the item
    /// a move under `id` lands under.
    fn beside(
        &self,
        ctx: &MutCtx,
        read: &FieldRead,
        id: &str,
        ty: &str,
        ours: Option<&(ItemId, TypeId)>,
    ) -> HResult<(ItemId, TypeId)> {
        let mut cursor = Some((id.to_owned(), ty.to_owned()));
        while let Some((at, ty)) = cursor {
            let parent = self.parent_of(ctx, read, &at, &ty)?;
            if parent.as_ref().map(|(id, _)| id.as_str()) == ours.map(|(id, _)| id.as_str()) {
                return Ok((at, ty));
            }
            cursor = parent;
        }
        Ok((id.to_owned(), ty.to_owned()))
    }

    /// The item just before `item` under the same parent in the collection's order, as a verb
    /// called with no row of its own takes it: the row above it.
    fn row_above(
        &self,
        ctx: &MutCtx,
        read: &FieldRead,
        listing: &crate::store::Listing,
        item: &str,
        ours: Option<&(ItemId, TypeId)>,
    ) -> HResult<Option<(ItemId, TypeId)>> {
        let Some(Some(at)) = listing.position(item) else {
            return Ok(None);
        };
        for index in (0..at).rev() {
            let Some(held) = listing.get(index) else {
                break;
            };
            let held = held.to_string();
            let ty = self.item_ty(&ctx.target, &held)?;
            if self.parent_of(ctx, read, &held, &ty)?.map(|(id, _)| id)
                == ours.map(|(id, _)| id.clone())
            {
                return Ok(Some((held, ty)));
            }
        }
        Ok(None)
    }

    /// The item just after `item`'s branch under the same parent in the collection's order: the
    /// row below it.
    fn row_below(
        &self,
        ctx: &MutCtx,
        read: &FieldRead,
        listing: &crate::store::Listing,
        item: &str,
        ours: Option<&(ItemId, TypeId)>,
        branch: &[(ItemId, TypeId)],
    ) -> HResult<Option<(ItemId, TypeId)>> {
        let Some(Some(at)) = listing.position(item) else {
            return Ok(None);
        };
        for index in at.saturating_add(1)..listing.len() {
            let Some(held) = listing.get(index) else {
                break;
            };
            let held = held.to_string();
            if branch.iter().any(|(id, _)| id == &held) {
                continue;
            }
            let ty = self.item_ty(&ctx.target, &held)?;
            if self.parent_of(ctx, read, &held, &ty)?.map(|(id, _)| id)
                == ours.map(|(id, _)| id.clone())
            {
                return Ok(Some((held, ty)));
            }
        }
        Ok(None)
    }

    /// The type the item `id` of `at`'s document is.
    fn item_ty(&self, at: &ResourceRef, id: &str) -> HResult<TypeId> {
        self.store
            .borrow()
            .type_of(&at.item(id, String::new()))
            .map_err(|e| crate::engine::HostFail::Trap(e.to_string()))
    }

    /// `move(x, to: i, among: run)`: to the place `i` among the items of `run` other than `x`,
    /// as the invoker sees them now. A run is any part of the collection in its own order, such
    /// as the items one filter shows: just before the item of the run at that place, or just
    /// after the run's last. Into an empty run it stays where it is.
    fn coll_move_among(&self, a: &Args<'_>) -> HResult<Option<Wasm>> {
        let ctx = self.mut_ctx(a.h(0)?, a.h(1)?)?;
        let item_tys = self.coll_field(&ctx)?;
        let item = self.moved_arg(&ctx, &item_tys, a.h(2)?)?;
        let Ok(at) = usize::try_from(a.long(3)?) else {
            return trap("a run has no place before its first");
        };
        // A run the store lists names the item at the place from its listing, where it knows its
        // length and where the moved item stands: a column of three thousand finished tasks reads
        // the neighbour, not every task in it.
        if let Value::Coll(coll) = self.val(a.h(4)?)? {
            let listing = self.coll_listing(&coll)?;
            if listing.len_is_exact()
                && let Some(stands) = listing.position(&item)
            {
                let len = listing.len();
                let others = len.saturating_sub(usize::from(stands.is_some()));
                let past = |at: usize| match stands {
                    Some(stands) if stands <= at => at.saturating_add(1),
                    _ => at,
                };
                let next = match others.checked_sub(1) {
                    None => None,
                    Some(last) => listing.get(past(at.min(last))),
                };
                return match next {
                    Some(next) => self.coll_move_beside(&ctx, &item, &next, at >= others),
                    None => ret_void(),
                };
            }
        }
        let run = match self.val_whole(a.h(4)?)? {
            Value::List(run) => run,
            other => return trap(format!("expected a list, got {}", other.kind_name())),
        };
        // The run's items without the one moved, in its order.
        let mut others = Vec::with_capacity(run.len());
        for v in &run {
            let Value::Ref(r) = v else {
                return trap(format!("a run holds items, not {}", v.kind_name()));
            };
            match &r.target.item {
                Some(id) if *id != item => others.push(id.clone()),
                Some(_) => {}
                None => return trap("a run holds items of this collection"),
            }
        }
        match others.get(at).or_else(|| others.last()) {
            Some(next) => self.coll_move_beside(&ctx, &item, next, at >= others.len()),
            None => ret_void(),
        }
    }

    fn set_map_import(&self, imp: Imp, a: &Args<'_>) -> HResult<Option<Wasm>> {
        match imp {
            Imp::SetAdd | Imp::SetRemove => {
                let ctx = self.mut_ctx(a.h(0)?, a.h(1)?)?;
                if ctx.field.kind != FieldKind::Set {
                    return trap(format!("field `{}` is not a set", ctx.field.name));
                }
                let key = key_of(&unboxed(self.val_whole(a.h(2)?)?))?;
                let field = ctx.field.id.clone();
                let m = if imp == Imp::SetAdd {
                    Mutation::SetAdd { field, key }
                } else {
                    Mutation::SetRemove { field, key }
                };
                self.apply_mut(&ctx, &m)?;
                ret_void()
            }
            Imp::MapPut | Imp::MapRemove => {
                let ctx = self.mut_ctx(a.h(0)?, a.h(1)?)?;
                if ctx.field.kind != FieldKind::Map {
                    return trap(format!("field `{}` is not a map", ctx.field.name));
                }
                let key = self.text(a.h(2)?)?;
                let field = ctx.field.id.clone();
                let m = if imp == Imp::MapPut {
                    let elem = inner_ty(&ctx.field.ty).cloned().unwrap_or(Ty::Text);
                    let value = to_scalar(&unboxed(self.val_whole(a.h(3)?)?), &elem)?;
                    Mutation::MapPut { field, key, value }
                } else {
                    Mutation::MapRemove { field, key }
                };
                self.apply_mut(&ctx, &m)?;
                ret_void()
            }
            Imp::MapSetAdd | Imp::MapSetRemove => {
                let ctx = self.mut_ctx(a.h(0)?, a.h(1)?)?;
                if ctx.field.kind != FieldKind::Map
                    || !matches!(inner_ty(&ctx.field.ty), Some(Ty::Set(_)))
                {
                    return trap(format!("field `{}` is not a map of sets", ctx.field.name));
                }
                let key = self.text(a.h(2)?)?;
                if key.contains(MAP_SET_SEPARATOR) {
                    return trap("a map key cannot hold the unit separator");
                }
                let element = key_of(&unboxed(self.val_whole(a.h(3)?)?))?;
                let key = map_set_entry(&key, &element);
                let field = ctx.field.id.clone();
                let m = if imp == Imp::MapSetAdd {
                    Mutation::MapPut {
                        field,
                        key,
                        value: Scalar::Bool(true),
                    }
                } else {
                    Mutation::MapRemove { field, key }
                };
                self.apply_mut(&ctx, &m)?;
                ret_void()
            }
            _ => trap("not a set or map import"),
        }
    }

    /// `map_get_h(r, field, key) -> Option<V>` and `map_keys(r, field) -> List<Text>`.
    fn map_read_import(&self, imp: Imp, a: &Args<'_>) -> HResult<Option<Wasm>> {
        let pairs: Vec<(Value, Value)> =
            if self.with_val(a.h(0)?, |v| Ok(matches!(v, Value::Rec(_))))? {
                // A record value (one `json.decode` read, or one built with its fields) holds its
                // fields where it was built: its map is the value it holds, as one of its other
                // fields read is.
                self.record_map_pairs(a.h(0)?, a.h(1)?)?
            } else {
                let res = self.ref_arg(a.h(0)?)?;
                let field = self.text(a.h(1)?)?;
                let (_, info) = self.lookup_field(&res.target, &field)?;
                if info.kind != FieldKind::Map {
                    return trap(format!("field `{}` is not a map", info.name));
                }
                // A map of another app's resource is read from its reading: the view that asked it
                // is drawn again when a newer reading is set, as one that read any other field of
                // it is. Marked before the read, so a view that asked before the reading came is
                // drawn again when it comes.
                if crate::foreign::is_foreign(&res.target) {
                    self.note_reading(crate::foreign::reading_key(&res.target));
                }
                let author = self.module_of_frame()?;
                let read = self
                    .journaled_read(|| Ok(self.read_value(&res.target, &info, Some(&author))?))?;
                // A map's entries, whatever shape the read answers: a store answers a map field as
                // the list of its entries, and a map the record was made without — one a reading
                // leaves out — reads as the empty map a view is handed ([`whole_map`]). Both name
                // the same entries, so `keys()` and `get(key)` answer a map field either way.
                let pairs = match read {
                    Value::List(entries) => entries
                        .into_iter()
                        .filter_map(|entry| match entry {
                            Value::Tuple(mut kv) if kv.len() == 2 => {
                                let val = kv.pop()?;
                                let name = kv.pop()?;
                                Some((name, val))
                            }
                            _ => None,
                        })
                        .collect(),
                    Value::Map(entries) => entries,
                    other => {
                        return trap(format!(
                            "`{}` of `{}` reads as {}, not a map",
                            info.name,
                            res.target.id_string(),
                            other.kind_name()
                        ));
                    }
                };
                if let Some(vs) = self.frames.borrow_mut().view_mut() {
                    vs.reads.push((res.target.id_string(), info.id));
                }
                pairs
            };
        if imp == Imp::MapKeys {
            return self.ret_h(Value::List(pairs.into_iter().map(|(k, _)| k).collect()));
        }
        let key = self.text(a.h(2)?)?;
        let found = pairs
            .into_iter()
            .find(|(k, _)| k.as_text() == Some(key.as_str()))
            .map(|(_, v)| Box::new(v));
        self.ret_h(Value::Opt(found))
    }

    /// `x.f = v` and `x.f += d` where `x` holds a record value: the field of that value changes,
    /// as building it set it. The checker gave `x` a copy of its own first (`rec_own`), so no other
    /// name for the value sees the change.
    fn rec_edit(&self, imp: Imp, a: &Args<'_>) -> HResult<Option<Wasm>> {
        let rec_h = a.h(0)?;
        // A record value an action was handed is one it reads: a change to it would land in the
        // copy the invocation drops, so the write says what the value is instead.
        if self.frames.borrow().handed(rec_h) {
            return trap(
                "a record value an action is handed names no resource to change: insert it first, and change what the insert made".to_owned(),
            );
        }
        let field = self.text(a.h(1)?)?;
        let ty = self.with_val(rec_h, |r| match r {
            Value::Rec(rec) => Ok(rec.ty.clone()),
            other => trap(format!("expected a record, got {}", other.kind_name())),
        })?;
        let (_, info) = self.type_of_ref(&ty)?;
        let declared = field_in(&info, &field)?.clone();
        let v = match imp {
            Imp::ResSetI => Value::Int(a.long(2)?),
            Imp::ResSetF => Value::Float(a.float(2)?),
            Imp::ResAddI | Imp::ResAddF => {
                let held = self.with_val(rec_h, |r| match r {
                    Value::Rec(rec) => Ok(rec.fields.get(&declared.id).cloned()),
                    _ => Ok(None),
                })?;
                let held = match held {
                    Some(held) => held,
                    None => match crate::value::declared_default(
                        &declared.ty,
                        declared.default.as_ref(),
                    ) {
                        Ok(v) => v,
                        Err(why) => return trap(why),
                    },
                };
                match (imp, held) {
                    (Imp::ResAddI, Value::Int(n)) => Value::Int(n.wrapping_add(a.long(2)?)),
                    (Imp::ResAddF, Value::Float(n)) => Value::Float(n + a.float(2)?),
                    (_, other) => {
                        return trap(format!(
                            "field `{}` holds {}, not a number",
                            declared.name,
                            other.kind_name()
                        ));
                    }
                }
            }
            _ => self.val_whole(a.h(2)?)?,
        };
        // A Bool crosses as an int; the record holds it as the Bool it is.
        let v = match (&declared.ty, v) {
            (Ty::Bool, Value::Int(held)) => Value::Bool(held != 0),
            (Ty::Option(inner), Value::Opt(Some(held)))
                if **inner == Ty::Bool && matches!(*held, Value::Int(_)) =>
            {
                Value::Opt(Some(Box::new(Value::Bool(
                    matches!(*held, Value::Int(n) if n != 0),
                ))))
            }
            (_, v) => v,
        };
        if let Value::Rec(rec) = self.frames.borrow_mut().get_mut(rec_h)? {
            rec.fields.insert(declared.id, v);
        }
        ret_void()
    }

    fn rec_import(&self, imp: Imp, a: &Args<'_>) -> HResult<Option<Wasm>> {
        if imp == Imp::RecNew {
            let ty = self.text(a.h(0)?)?;
            self.type_of_ref(&ty)?;
            return self.ret_h(Value::Rec(RecordInit {
                ty,
                fields: BTreeMap::default(),
            }));
        }
        let rec_h = a.h(0)?;
        let field = self.text(a.h(1)?)?;
        let v = match imp {
            Imp::RecSetI => Value::Int(a.long(2)?),
            Imp::RecSetF => Value::Float(a.float(2)?),
            _ => self.val_whole(a.h(2)?)?,
        };
        let ty = self.with_val(rec_h, |r| match r {
            Value::Rec(rec) => Ok(rec.ty.clone()),
            other => trap(format!("expected a record, got {}", other.kind_name())),
        })?;
        let (_, info) = self.type_of_ref(&ty)?;
        let Some(declared) = info.field(&field) else {
            return trap(format!(
                "type `{}` has no field `{field}`; fields are: {}",
                info.name,
                info.field_names()
            ));
        };
        // A Bool crosses as an int; the record holds it as the Bool it is.
        let v = match (&declared.ty, v) {
            (Ty::Bool, Value::Int(held)) => Value::Bool(held != 0),
            (Ty::Option(inner), Value::Opt(Some(held)))
                if **inner == Ty::Bool && matches!(*held, Value::Int(_)) =>
            {
                Value::Opt(Some(Box::new(Value::Bool(
                    matches!(*held, Value::Int(n) if n != 0),
                ))))
            }
            (_, v) => v,
        };
        if let Value::Rec(rec) = self.frames.borrow_mut().get_mut(rec_h)? {
            rec.fields.insert(field, v);
        }
        ret_void()
    }
}

/// A field read whole: a map as its entries ([`Value::Map`]), which the store holds as a list
/// of key and value pairs; any other field as it is.
fn whole_map(kind: FieldKind, value: Value) -> Value {
    match (kind, value) {
        (FieldKind::Map, Value::List(pairs)) => Value::Map(
            pairs
                .into_iter()
                .filter_map(|pair| match pair {
                    Value::Tuple(kv) => {
                        let mut kv = kv.into_iter();
                        Some((kv.next()?, kv.next()?))
                    }
                    _ => None,
                })
                .collect(),
        ),
        (_, value) => value,
    }
}

impl Core {
    /// The id of the next record a resource's initial content inserts, while one is written
    /// ([`Core::seeding`]): the resource's and the count's, the same on every replica.
    fn seeded_id(&self) -> Option<String> {
        let mut seeding = self.seeding.borrow_mut();
        let (holder, inserted) = seeding.as_mut()?;
        *inserted = inserted.saturating_add(1);
        Some(keyed_id(holder, "", &inserted.to_string()))
    }
}

/// The id of the item the key `key` names in the collection `field` of `holder`: the same on
/// every device, and another for every collection and key.
pub(crate) fn keyed_id(holder: &ResourceRef, field: &str, key: &str) -> String {
    let mut hash = blake3::Hasher::new();
    for part in [holder.id_string().as_str(), field, key] {
        hash.update(&(part.len() as u64).to_le_bytes());
        hash.update(part.as_bytes());
    }
    let digest: String = hash.finalize().to_hex().chars().take(26).collect();
    format!("k{digest}")
}
