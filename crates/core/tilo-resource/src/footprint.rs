//! What an action may write, and which storage units a change wrote.
//!
//! A record is divided into storage units: the record itself, each
//! `#[model(unit)]` field, and each item of a `#[model(unit)]` collection
//! ([`Shape::unit_of`]). Who may write a unit is decided per unit, so every
//! action declares the units it writes — its footprint:
//!
//! * a field edit writes the unit of its path;
//! * an item verb (`#[action(item = …)]`, or one whose first parameter
//!   names an item) writes its item's unit, and the record unit;
//! * any other verb writes the record unit;
//! * a verb that writes another unit declares it: `#[action(writes = field)]`.
//!
//! The origin checks what a verb produced against its footprint and refuses
//! it otherwise, so a mistake surfaces where it is made; the surface lists
//! each verb's footprint ([`VerbSurface::writes`](crate::surface::VerbSurface)).
//! The storage patterns of a kind's units are derived once, from its surface
//! ([`tilo_actions::surface::unit_patterns`] re-exported by
//! `collab_types::surface`), never from the record's shape: a change's writes
//! are mapped to units by the kind's declared patterns on every holder.

use crate::action::Refusal;
use crate::collection::Id;
use crate::model::Model;
use crate::path::Segment;
use crate::shape::Shape;

pub const RESOURCE_UNIT: &str = tilo_actions::surface::RESOURCE_UNIT;

/// The units one verb invocation may write beside the record unit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Writes {
    /// The item an item verb acts on: its unit.
    pub item: Option<Id>,
    /// Fields whose units the verb declares (`#[action(writes = field)]`).
    pub fields: &'static [&'static str],
}

impl Writes {
    /// The record unit only.
    #[must_use]
    pub const fn record() -> Self {
        Self {
            item: None,
            fields: &[],
        }
    }

    fn allows(&self, unit: &[Segment]) -> bool {
        if unit.is_empty() {
            return true;
        }
        // A declared field's units, wherever the field sits (a sheet's
        // comments).
        if unit.iter().any(
            |segment| matches!(segment, Segment::Field(key) if self.fields.contains(&key.as_str())),
        ) {
            return true;
        }
        // The item the verb acts on, and units inside it.
        unit.iter()
            .any(|segment| matches!(segment, Segment::Item(id) if self.item.as_ref() == Some(id)))
    }
}

/// The units a run of several verbs of one record may write: every unit any of them declares.
/// What a group writes into a record it holds in memory is checked against it once, on the
/// group's result, rather than member by member against the whole record.
#[derive(Clone, Debug, Default)]
pub(crate) struct Footprints {
    fields: std::collections::BTreeSet<&'static str>,
    items: std::collections::BTreeSet<Id>,
}

impl Footprints {
    /// Add what one verb declares.
    pub(crate) fn add(&mut self, writes: &Writes) {
        self.fields.extend(writes.fields.iter().copied());
        self.items.extend(writes.item.iter().cloned());
    }

    fn allows(&self, unit: &[Segment]) -> bool {
        unit.is_empty()
            || unit.iter().any(|segment| match segment {
                Segment::Field(key) => self.fields.contains(key.as_str()),
                Segment::Item(id) => self.items.contains(id),
                _ => false,
            })
    }
}

/// Whether `shape` has units beside the record.
#[must_use]
pub fn has_units(shape: Shape) -> bool {
    match shape {
        Shape::Record(fields) => fields
            .iter()
            .any(|field| field.unit || has_units(field.shape)),
        Shape::Collection(item) | Shape::Keyed(item) => has_units(*item),
        // A map's entries are written with it.
        Shape::Value | Shape::Map(_) => false,
    }
}

fn unit_name(unit: &[Segment]) -> String {
    if unit.is_empty() {
        return RESOURCE_UNIT.to_owned();
    }
    unit.iter()
        .map(|segment| match segment {
            Segment::Field(key) | Segment::Key(key) => key.clone(),
            Segment::Item(id) => id.as_str().to_owned(),
            Segment::Cell { row, column } => format!("{row}:{column}"),
        })
        .collect::<Vec<_>>()
        .join(".")
}

/// Refuse a verb that changed `before` into `after` outside `writes`.
pub fn check<R: Model>(before: &R, after: &R, writes: &Writes) -> Result<(), Refusal> {
    let mut edits: Vec<crate::Edit<()>> = Vec::new();
    before.diff(after, &[], &mut edits);
    check_edits(R::SHAPE, &edits, writes)
}

/// [`check`] of the edits `edits` of a record stored as `shape`.
pub(crate) fn check_edits(
    shape: Shape,
    edits: &[crate::Edit<()>],
    writes: &Writes,
) -> Result<(), Refusal> {
    check_edits_within(shape, edits, &|unit| writes.allows(unit))
}

/// [`check_edits`] against every unit `footprints` declares.
pub(crate) fn check_edits_of(
    shape: Shape,
    edits: &[crate::Edit<()>],
    footprints: &Footprints,
) -> Result<(), Refusal> {
    check_edits_within(shape, edits, &|unit| footprints.allows(unit))
}

fn check_edits_within(
    shape: Shape,
    edits: &[crate::Edit<()>],
    allows: &dyn Fn(&[Segment]) -> bool,
) -> Result<(), Refusal> {
    use crate::path::EditOp;
    for edit in edits {
        // Adding, removing or moving an item writes the item itself.
        let mut path = edit.path().to_vec();
        match edit.op() {
            EditOp::InsertItem { id: Some(id), .. }
            | EditOp::UpsertItem { id: Some(id), .. }
            | EditOp::RemoveItem { id }
            | EditOp::MoveTo { id, .. } => path.push(Segment::Item(id.clone())),
            _ => {}
        }
        let unit = shape.unit_of(&path);
        // What a change queues in an outbox is judged as reaching outside
        // wherever it is written, so no footprint needs to declare it.
        if !allows(&unit) && !is_outbox(shape, &unit) {
            return Err(Refusal::new(format!(
                "the action wrote `{}`, outside the units it declares; add \
                 `#[action(writes = field)]`",
                unit_name(&unit)
            )));
        }
    }
    Ok(())
}

/// Whether `unit` of a record stored as `shape` is one of its outboxes.
fn is_outbox(shape: Shape, unit: &[Segment]) -> bool {
    let [Segment::Field(key)] = unit else {
        return false;
    };
    shape.fields().iter().any(|field| {
        field.key == key && tilo_actions::surface::FieldType::from_rust_text(field.ty).is_outbox()
    })
}

/// The footprint a verb declares, as the surface lists it: `record`, its
/// item's unit (`comments.*`) and the units of the fields it declares.
#[must_use]
pub fn declared(shape: Shape, item: Option<&str>, fields: &[&str]) -> Vec<String> {
    let mut units = vec![RESOURCE_UNIT.to_owned()];
    let field_of = |key: &str| shape.fields().iter().find(|field| field.key == key);
    if let Some(collection) = item.and_then(field_of)
        && collection.unit
        && matches!(collection.shape, Shape::Collection(_) | Shape::Keyed(_))
    {
        units.push(format!("{}.*", collection.key));
    }
    for key in fields {
        let Some(field) = field_of(key) else { continue };
        let unit = if matches!(field.shape, Shape::Collection(_) | Shape::Keyed(_)) {
            format!("{}.*", field.key)
        } else {
            field.key.to_owned()
        };
        if !units.contains(&unit) {
            units.push(unit);
        }
    }
    units
}
