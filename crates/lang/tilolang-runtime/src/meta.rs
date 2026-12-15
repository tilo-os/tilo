//! The metadata the runtime reads is the compiler's own `tilolang.meta` (`PackageMeta`).
//! This module re-exports it and adds what only the runtime needs: how a field's merge and
//! type become a [`FieldKind`].

pub use tilolang::meta::{
    ActionMeta, AnchorMeta, DefaultMeta, DefaultViewMeta, EnumMeta, FieldMeta, FnMeta,
    NamedRootMeta, PackageMeta, ParamMeta, Reach, ReaderRule, StateMeta, TriggerArgMeta,
    TriggerMeta, TriggerWhenMeta, TypeMeta, VariantMeta, ViewMeta,
};
pub use tilolang::types::{EffectClass, MergeKind, Repr, Ty, TypeKey};

/// Packages are described by the compiler's metadata.
pub type Meta = PackageMeta;

/// The kind a window's page engine serves for its whole lifetime. A device-local document
/// (`readers: author here`) has no item to resume from another device. A window starts one
/// through its root's primary action, or opens the particular one its launch named.
#[must_use]
pub fn window_page(meta: &Meta) -> Option<&TypeMeta> {
    meta.engine.as_ref()?;
    let page = meta.type_named(&meta.document_items.first()?.ty)?;
    matches!(
        page.readers,
        Some(ReaderRule::Author {
            here: true,
            until: None
        })
    )
    .then_some(page)
}

/// How a field merges concurrent edits, and so how a store keeps it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum FieldKind {
    Register,
    Counter,
    Text,
    /// Rich text (`RichText`): tilo-doc's rich text under the field, merged by splices and
    /// marks.
    RichText,
    Collection,
    Set,
    Map,
    /// Binary data (`Bytes`): the bytes themselves when small, else the content store's address
    /// of them, written whole. Last, so the kinds a compact encoding names by their place keep
    /// theirs.
    Bytes,
}

/// Parse a type as written in metadata; unqualified record names belong to `app`.
pub fn parse_ty(text: &str, app: &str) -> Result<Ty, String> {
    Ty::parse_meta(text, app).ok_or_else(|| format!("cannot read the type `{text}`"))
}

/// The merge kind of a field of type `ty`.
pub fn field_kind(field: &FieldMeta, ty: &Ty) -> FieldKind {
    match (ty, field.merge) {
        (Ty::Collection(_), _) => FieldKind::Collection,
        (Ty::Set(_), _) => FieldKind::Set,
        (Ty::Map(_), _) => FieldKind::Map,
        (Ty::RichText, _) => FieldKind::RichText,
        (Ty::Bytes, _) => FieldKind::Bytes,
        (_, MergeKind::Counter) => FieldKind::Counter,
        (_, MergeKind::Text) => FieldKind::Text,
        (_, MergeKind::Register | MergeKind::Structural) => FieldKind::Register,
    }
}

/// The record type a container or option type holds, if its element is a record.
pub fn element_record(ty: &Ty) -> Option<&TypeKey> {
    match ty {
        Ty::Collection(t) | Ty::Set(t) | Ty::Map(t) | Ty::List(t) | Ty::Option(t) => match &**t {
            Ty::Record(key) => Some(key),
            _ => None,
        },
        _ => None,
    }
}

/// The type of a foreign resource as its description names it: the app and the type's name.
#[must_use]
pub fn foreign_type(ty: &str) -> Option<TypeKey> {
    let (app, name) = ty.split_once('#')?;
    Some(TypeKey {
        app: app.to_owned(),
        name: name.to_owned(),
    })
}
