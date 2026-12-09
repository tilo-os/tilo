//! What an app declares: its resource types, the fields of each, and which types nest in which.
//! Nothing here says how a resource is stored; that is the store's alone.
//!
//! It also declares what each of the app's verbs writes, so a holder checks that a change writes
//! only what the verb it names may write.

use std::collections::{BTreeMap, BTreeSet};

use tilo_actions::CREATE_ACTION;
use tilo_actions::surface::{FieldType, NamedType, RESOURCE_UNIT, ReaderRule, Surface, TypeField};

/// The verb a change that sets a resource's field names: the field edit any editable field
/// takes, which writes only fields that are not read-only.
pub const FIELD_EDIT: &str = "edit";

/// The verbs of history every schema has: name a version (`checkpoint`), say what a step did
/// (`describe`), and tie a step to another resource (`link`). Each is a change with no
/// operations, judged by who may write its document and by its arguments alone
/// ([`MAX_MARK_ARGS`]).
pub const HISTORY_VERBS: [&str; 3] = ["checkpoint", "describe", "link"];

/// The verb that takes a resource from one workspace to another: the destination's founding of it
/// and the source's removal, each judged by whether its caller may write that kind there. Every
/// schema has it, as it has the verbs of history.
pub const MOVE_VERB: &str = "move";

/// The action that copies a resource into another workspace: the destination's founding of it,
/// under the move verb, judged as a move's both sides are, while the source keeps it. A call names
/// it as it names the move; no change does, and no app can declare it.
pub const COPY_ACTION: &str = "$copy";

/// The action that takes back a copy ([`COPY_ACTION`]) nobody has written since it arrived: its
/// removal, under the move verb, judged as the caller's removal there.
pub const WITHDRAW_COPY_ACTION: &str = "$withdraw-copy";

/// The action that asks another workspace to take a resource in, where its caller may not write
/// it there: the resource as it stands goes into that workspace's record of asks, judged as the
/// caller taking it out of its own (a move's source side), and nothing is founded yet.
pub const OFFER_ACTION: &str = "$offer";

/// The action that takes in what an ask offers ([`OFFER_ACTION`]): the resource's founding in the
/// workspace that keeps the ask, under the move verb, judged as the caller's write there.
pub const ACCEPT_OFFER_ACTION: &str = "$accept-offer";

/// The action that takes an answered ask out, as its asker: a move taken in leaves the workspace
/// it came from then, as the asker's removal there.
pub const SETTLE_OFFER_ACTION: &str = "$settle-offer";

/// The verb that founds an empty resource of a declared kind: an app's record its first write
/// names no verb of, which the app opens empty. It writes nothing in it. Every schema has it, as
/// it has the move, and no app declares it.
pub const CREATE_VERB: &str = "create";

/// The verb that founds a record in a branch of its workspace: the fork's founding step onto the
/// history the branch copies. It founds one record, or writes that record's content, and nothing
/// else. Every schema has it, as it has the move, and no app declares it.
pub const BRANCH_VERB: &str = tilo_actions::stamp::Stamp::BRANCH_VERB;

/// The verb of the store's origin write ([`collab_types::Stamp::ORIGIN_VERB`]): data brought in
/// from outside — a service's messages, a device's records — taken into the records of the types
/// that service keeps. It writes what any field or content of an origin kind holds, as the move
/// places one of any kind, and no other kind. The platform's own write alone makes it, and no app
/// action names it: its change names no action, where an app's change names the action that made
/// it. Every schema has it, as it has the move.
pub const ORIGIN_VERB: &str = collab_types::Stamp::ORIGIN_VERB;

/// The verbs the platform writes under, which no app declares
/// ([`collab_types::Stamp::PLATFORM_VERBS`]): a call a device carries out, a block that settles
/// one, and a step taken back or brought back. Each
/// writes what any field or content of a declared kind holds, as the move places one of any kind.
/// Every schema has them, as it has the move, so a store with declared verbs judges the platform's
/// own writes by their kind and not by a verb no app names.
pub const PLATFORM_VERBS: [&str; 5] = collab_types::Stamp::PLATFORM_VERBS;

/// The verbs no surface an app ships may declare ([`collab_types::Stamp::RESERVED_VERBS`]): the
/// platform's own, and the migration, which a store admits by its derived step or by who may write
/// the record.
pub const RESERVED_VERBS: [&str; 6] = collab_types::Stamp::RESERVED_VERBS;

/// The verb that brings a record to a storage version of its type: the step its kind and id
/// derive for that version ([`collab_types::document::founding::migrate`]), and no other change.
/// It writes only the version key. Every schema has it, as it has the move, and no app declares
/// it.
pub const MIGRATE_VERB: &str = tilo_actions::stamp::Stamp::MIGRATE_VERB;

/// What a verb the platform declares for every app's records, and a call may name, is able to
/// do: the move ([`MOVE_VERB`]) and the migration ([`MIGRATE_VERB`]) each change records, as a
/// recorded step of them. `None` for every other verb, which an app declares or no call names.
#[must_use]
pub fn platform_kind(verb: &str) -> Option<tilo_actions::ActionKind> {
    [
        MOVE_VERB,
        MIGRATE_VERB,
        COPY_ACTION,
        WITHDRAW_COPY_ACTION,
        OFFER_ACTION,
        ACCEPT_OFFER_ACTION,
        SETTLE_OFFER_ACTION,
    ]
    .contains(&verb)
    .then_some(tilo_actions::ActionKind::Undoable)
}

/// Whether `action` takes a record of any app's across workspaces, as the store does it and no
/// app declares: its move, a copy, a copy taken back, or an ask to take one in and its answer.
#[must_use]
pub fn moves_record(action: &str) -> bool {
    [
        MOVE_VERB,
        COPY_ACTION,
        WITHDRAW_COPY_ACTION,
        OFFER_ACTION,
        ACCEPT_OFFER_ACTION,
        SETTLE_OFFER_ACTION,
    ]
    .contains(&action)
}

/// The most bytes the arguments of a history verb's change take, as JSON.
pub const MAX_MARK_ARGS: usize = 4096;

static HISTORY: std::sync::LazyLock<Vec<Verb>> = std::sync::LazyLock::new(|| {
    HISTORY_VERBS
        .iter()
        .map(|name| Verb {
            name: (*name).to_owned(),
            marks: true,
            ..Verb::default()
        })
        .chain(PLATFORM_VERBS.iter().map(|name| Verb {
            name: (*name).to_owned(),
            platform: true,
            ..Verb::default()
        }))
        .chain([
            Verb {
                name: MOVE_VERB.to_owned(),
                moves: true,
                ..Verb::default()
            },
            Verb {
                name: CREATE_VERB.to_owned(),
                creates: true,
                ..Verb::default()
            },
            Verb {
                name: BRANCH_VERB.to_owned(),
                branches: true,
                ..Verb::default()
            },
            Verb {
                name: ORIGIN_VERB.to_owned(),
                origins: true,
                ..Verb::default()
            },
            // Admitted by its derived step alone ([`crate::Store`] checks it before any verb's
            // write-set), so as a verb it admits nothing.
            Verb {
                name: MIGRATE_VERB.to_owned(),
                ..Verb::default()
            },
        ])
        .collect()
});

/// The resource types one app declares, and what each of its verbs writes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Schema {
    /// The kind the surface's own record is: the type whose version this schema declares.
    pub kind: String,
    pub types: Vec<Type>,
    /// Each verb's write-set; a schema that declares none checks no change's verb.
    pub verbs: Vec<Verb>,
    /// Who reads a resource of each kind that says, by kind: the store places it by this alone.
    pub readers: BTreeMap<String, ReaderRule>,
    /// The storage units each kind's records queue work outside in, by kind, as its surface
    /// lists them: a verb that queues writes them, as a peer admits it.
    pub queues: BTreeMap<String, Vec<collab_types::claim::UnitPath>>,
    /// The storage patterns of each kind's own record units, by kind, as its surface lists
    /// them: what a change's writes are mapped to, rather than the document's own index.
    pub units: BTreeMap<String, Vec<Vec<String>>>,
    /// The fields each kind's own record stores, by kind, as its surface lists them: what a
    /// direct edit writes is judged field by field against them, a read-only field included.
    pub stored: BTreeMap<String, Vec<tilo_actions::surface::FieldSurface>>,
    /// The apps that declare each kind, by kind: an app writes the kinds it declares and never
    /// another app's, whoever carries the change, and a kind no schema names an owner of is
    /// refused by every holder. [`Schema::of_app`] fills it from the app's surface; a schema a
    /// store builds by hand names no owner, so an app-stamped write of one of its kinds is
    /// refused.
    pub owners: BTreeMap<String, BTreeSet<String>>,
}

/// What one verb writes: each kind it writes resources of, and the kinds it may write that
/// another surface declares.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each says what kind of verb it is, and a verb is one kind or none, or tells a person \
              a notice"
)]
pub struct Verb {
    pub name: String,
    pub writes: BTreeMap<String, Writes>,
    /// The storage units each kind's records the verb may write, by kind, as its surface
    /// lists them: `record` for the record itself, `notices.*` for a unit collection's items.
    /// Empty for a surface that declares no write-set of its own (a tilolang package's code
    /// bounds its verbs).
    pub units: BTreeMap<String, Vec<collab_types::claim::UnitPath>>,
    /// The kinds nested in the verb's own record that this surface does not type — a tilolang
    /// package publishes a surface per type, so a list's items are another surface's kind. The
    /// verb may make, move and remove them, and their own surface declares their fields.
    pub nested: BTreeSet<String>,
    /// A verb of history ([`HISTORY_VERBS`]): its change has no operations.
    pub marks: bool,
    /// The move ([`MOVE_VERB`]): it founds, fills and removes a resource of any declared kind.
    pub moves: bool,
    /// The creation ([`CREATE_VERB`]): it founds an empty resource of any declared kind.
    pub creates: bool,
    /// The branch ([`BRANCH_VERB`]): it founds a record in a branch of its workspace, on the
    /// history the branch copies, or writes that record's content.
    pub branches: bool,
    /// The outside capabilities its code can queue (`smtp.send`), by the kind of the surface it
    /// was declared on (`tl.<app>` or `tl.<app>.<Type>`): a change writing an entry of the
    /// queued-effect kind (`tilolang.effect`) is admitted only for a capability declared by the
    /// surface of the app the entry names.
    pub outside: BTreeMap<String, BTreeSet<String>>,
    /// It tells a person something (`notify(...)`): a change writing a notice of the host's
    /// `Notice` kind is admitted only from such a verb.
    pub notice: bool,
    /// The origin's write ([`ORIGIN_VERB`]): it writes any field and content of an origin kind,
    /// as the move places one of any kind.
    pub origins: bool,
    /// A verb the platform writes under ([`PLATFORM_VERBS`]): it writes any field and content of
    /// a declared kind, as the move places one of any kind.
    pub platform: bool,
    /// What each app whose surface declares it declares it as, by the app's id
    /// ([`Schema::of_app`]): a call of it is judged at the kind it declares. The platform's verbs
    /// are no app's and declare none.
    pub declared: BTreeMap<String, Declared>,
}

/// What one app declares a verb as: the kind of action it is, the one field of its resource it
/// sits under when it declares one, and the name the action API offers it by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declared {
    /// What it is able to do, as its declaration says. Where two of the app's resources declare
    /// it apart, the most it is able to do.
    pub kind: tilo_actions::ActionKind,
    /// The field of its resource it writes, when its declaration names one
    /// ([`tilo_actions::surface::VerbSurface::field`]): a comment verb under the `comments`.
    pub field: Option<String>,
    /// The name a call names it by ([`tilo_actions::surface::VerbSurface::offered`]).
    pub offered: String,
}

/// What a verb writes in a resource of one kind.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Writes {
    /// The fields it may set.
    pub fields: BTreeSet<String>,
    /// It only sets fields: it makes, removes and places none, and edits no content.
    pub sets_only: bool,
}

/// One resource type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Type {
    /// What the store and every query name it by.
    pub name: String,
    /// The fields the index holds: what a filter, a sort or a count reads.
    pub fields: Vec<Field>,
    /// The types of the resources nested in one of this type, each under the field holding them.
    pub nested: Vec<(String, String)>,
    /// When one is live (a track playing, a timer running): filters over its indexed fields,
    /// every one of which holds of a live resource ([`crate::Store::live`]). `None` for a type
    /// that never is.
    pub live: Option<Vec<collab_types::store::Filter>>,
    /// The containers at the root of a resource's content that its fields keep their items in,
    /// by field: what its derived founding makes ([`collab_types::document::founding`]).
    pub founding: Vec<(String, automerge::ObjType)>,
    /// The outside service kind the type declares (`imap.message`), for a type whose records
    /// an origin keeps in step with a service. `None` for a type no origin writes.
    pub origin: Option<String>,
    /// The storage version a resource of it stands at: its chain of derived steps after the
    /// founding reaches it ([`collab_types::document::founding::chain`]), and the migration verb
    /// admits each step up to it and no other.
    pub version: u32,
}

/// One indexed field of a resource type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub kind: FieldKind,
    /// The values it may hold.
    pub value: Expected,
    /// It may hold nothing.
    pub optional: bool,
    /// A text whose concurrent edits merge character by character: the store holds it as text,
    /// and a write of it is the splice that turns what it held into what it says.
    pub merges: bool,
}

/// The values a field may hold, as a holder checks each change it receives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Expected {
    Any,
    Text,
    Int,
    Float,
    Bool,
    /// One of these cases of an enum.
    OneOf(Vec<String>),
}

impl Expected {
    /// The values a field of type `ty` holds, scalar or member of a set, and whether it is
    /// optional.
    fn of(ty: &FieldType, cases: &dyn Fn(&str) -> Option<Vec<String>>) -> (Self, bool) {
        match ty {
            FieldType::Option(inner) | FieldType::Set(inner) => (Self::of(inner, cases).0, true),
            FieldType::Text
            | FieldType::Date
            | FieldType::Time
            | FieldType::Identifier
            | FieldType::Actor
            | FieldType::Resource(_) => (Self::Text, false),
            FieldType::Int => (Self::Int, false),
            FieldType::Float => (Self::Float, false),
            FieldType::Bool => (Self::Bool, false),
            FieldType::Named(name) => (cases(name).map_or(Self::Any, Self::OneOf), false),
            _ => (Self::Any, false),
        }
    }
}

/// How the index holds a field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind {
    /// One value, compared, sorted and ranged.
    Scalar,
    /// Distinct values, filtered by membership.
    Set,
}

impl FieldKind {
    /// How the index holds a field of type `ty`; `None` for one it does not hold: rich text,
    /// lists, maps, nested resources and resources, the platform's reactions and outboxes. Those
    /// are the resource's own content, read from the resource.
    #[must_use]
    pub fn of(ty: &FieldType, enums: &dyn Fn(&str) -> bool) -> Option<Self> {
        match ty {
            FieldType::Option(inner) => Self::of(inner, enums),
            FieldType::Set(inner) => scalar(inner, enums).then_some(Self::Set),
            other => scalar(other, enums).then_some(Self::Scalar),
        }
    }
}

/// Whether a value of `ty` is one scalar: a text, number, flag, date, instant, account, actor,
/// reference to a resource, or a case of an enum without fields.
fn scalar(ty: &FieldType, enums: &dyn Fn(&str) -> bool) -> bool {
    match ty {
        FieldType::Text
        | FieldType::Int
        | FieldType::Float
        | FieldType::Bool
        | FieldType::Date
        | FieldType::Time
        | FieldType::Identifier
        | FieldType::Actor
        | FieldType::Resource(_)
        | FieldType::Duration => true,
        FieldType::Named(name) => enums(name),
        FieldType::Option(inner) => scalar(inner, enums),
        _ => false,
    }
}

/// Whether `surface` declares `name` as an enum whose cases carry nothing: one a field holds as
/// its case's name.
fn plain_enum(surface: &Surface, name: &str) -> bool {
    surface.types.iter().any(|ty| {
        ty.name == name && ty.is_enum() && ty.cases.iter().all(|case| case.fields.is_empty())
    })
}

impl Schema {
    /// The schema of `app`'s `surface`: each resource type it declares, with its fields, the
    /// types nested in it as collections of them, each verb's write-set, the kinds the surface
    /// says are `app`'s, and the reader rule it names. A surface that names no type of its own
    /// kind — a tilolang package describes its record by the fields it lists — declares that
    /// record too, so its own kind and what its verbs write are known to the store. Each verb it
    /// declares is recorded as `app`'s ([`Verb::declared`]): what a call of one of the app's
    /// actions is judged by.
    ///
    /// This is the only way a schema is declared for an app: the store judges an app-stamped
    /// change only for the kinds its app declares.
    #[must_use]
    pub fn of_app(app: &str, surface: &Surface) -> Self {
        let enums = |name: &str| plain_enum(surface, name);
        let cases = |name: &str| {
            surface
                .types
                .iter()
                .find(|ty| ty.name == name && ty.is_enum())
                .map(|ty| ty.cases.iter().map(|case| case.name.clone()).collect())
        };
        let mut declared: Vec<NamedType> = surface.types.clone();
        // The surface's own record: the type named by its kind, else by its label, else the
        // record it describes in its fields (a tilolang package names no type of its own).
        let own_name = if declared.iter().any(|ty| ty.name == surface.kind) {
            surface.kind.clone()
        } else if declared.iter().any(|ty| ty.name == surface.label) {
            surface.label.clone()
        } else {
            declared.push(own_type(surface));
            surface.kind.clone()
        };
        // A surface may name its own record's type after its label; a store still judges a record
        // against the type its kind names, so the record's type is declared under its kind too.
        let mut named_by_label = false;
        if own_name != surface.kind
            && let Some(mut own) = declared.iter().find(|ty| ty.name == own_name).cloned()
        {
            own.name.clone_from(&surface.kind);
            declared.push(own);
            named_by_label = true;
        }
        let own = declared.iter().find(|ty| ty.name == own_name);
        // The outside service kind the surface's origin verb declares, for a record an origin
        // keeps in step with a service.
        let origin = surface
            .verbs
            .iter()
            .find(|verb| verb.id == ORIGIN_VERB)
            .and_then(|verb| verb.origin.clone());
        // What the surface says of when its own record is live. A condition this store cannot
        // read (one a later version wrote) leaves the type never live here rather than wrong.
        let live: Option<Vec<collab_types::store::Filter>> = surface
            .live
            .as_ref()
            .and_then(|live| serde_json::from_value(live.when.clone()).ok());
        let types = declared
            .iter()
            .filter(|ty| !ty.is_enum())
            .map(|ty| {
                let mut ty_of = Type::of(ty, &enums, &cases);
                // A record one of the surface's own fields holds is nested in its record, as an
                // item of a collection is: its type names no `stored`, the surface's field does.
                if ty.name == own_name || (named_by_label && ty.name == surface.kind) {
                    ty_of.nested.extend(held_records(surface));
                    ty_of.live.clone_from(&live);
                    ty_of.founding = collab_types::document::founding::containers(surface);
                    ty_of.origin.clone_from(&origin);
                    ty_of.version = surface.version;
                }
                ty_of
            })
            .collect();
        let verbs = Self::surface_verbs(surface, own);
        let mut schema = Self {
            kind: surface.kind.clone(),
            types,
            verbs,
            readers: surface
                .readers
                .iter()
                .map(|rule| (surface.kind.clone(), rule.clone()))
                .collect(),
            owners: BTreeMap::from([(surface.kind.clone(), BTreeSet::from([app.to_owned()]))]),
            queues: BTreeMap::from([(
                surface.kind.clone(),
                collab_types::surface::queue_units(&surface.fields),
            )]),
            units: BTreeMap::from([(
                surface.kind.clone(),
                collab_types::surface::unit_patterns(&surface.fields),
            )]),
            stored: BTreeMap::from([(surface.kind.clone(), surface.fields.clone())]),
        };
        for verb in &mut schema.verbs {
            if let Some(declared) = surface
                .verbs
                .iter()
                .find(|declared| declared.id == verb.name)
            {
                verb.declared.insert(
                    app.to_owned(),
                    Declared {
                        kind: declared.kind,
                        field: declared.field.clone(),
                        offered: declared.offered().to_owned(),
                    },
                );
            }
        }
        schema
    }

    /// The verbs `surface` declares, each with what it writes: a verb's write-set over the
    /// surface's own record, the kinds it nests and the capabilities it queues.
    fn surface_verbs(surface: &Surface, own: Option<&NamedType>) -> Vec<Verb> {
        surface
            .verbs
            .iter()
            .map(|verb| {
                let mut units: BTreeSet<&str> = verb
                    .writes
                    .iter()
                    .filter(|unit| unit.as_str() != RESOURCE_UNIT)
                    .map(|unit| unit.strip_suffix(".*").unwrap_or(unit))
                    .collect();
                units.extend(verb.field.as_deref());
                let mut nested = nested_kinds(surface);
                // A verb that answers a record it makes (`answer(a: Ask) -> Reply`) makes one
                // of that kind, wherever the app nests it.
                if let Some(FieldType::Resource(kind)) =
                    verb.returns.as_ref().map(|returns| &returns.ty)
                {
                    nested.insert(kind.clone());
                }
                let declared_units =
                    BTreeMap::from([(surface.kind.clone(), surface.footprint(&verb.id, None))]);
                // The framework's direct content edit (`type`) writes what a direct edit may: no
                // read-only field, though it is no field edit and may make a record's content.
                let direct = verb.id == tilo_actions::surface::TYPE_VERB;
                let mut writes = writes_of(
                    surface,
                    own,
                    &|_, field| units.contains(field),
                    false,
                    direct,
                );
                // A tilolang action on no resource is declared on its package's own surface,
                // which holds no fields: its verb names that kind, so the package's code is
                // what bounds it within the package's records, as for a verb of one of its types.
                if writes.is_empty() && surface.kind.starts_with("tl.") {
                    writes.insert(surface.kind.clone(), Writes::default());
                }
                // The outside capabilities its code can queue, by the surface they belong to:
                // what a change writing a queued effect is admitted by (see [`Verb::outside`]).
                let outside = if verb.outside.is_empty() {
                    BTreeMap::new()
                } else {
                    BTreeMap::from([(surface.kind.clone(), verb.outside.iter().cloned().collect())])
                };
                Verb {
                    name: verb.id.clone(),
                    writes,
                    units: declared_units,
                    nested,
                    outside,
                    notice: verb.notice,
                    ..Verb::default()
                }
            })
            .chain(std::iter::once(Verb {
                name: FIELD_EDIT.to_owned(),
                writes: writes_of(surface, own, &|_, _| true, true, false),
                ..Verb::default()
            }))
            .collect()
    }

    /// The kind `app`'s action `action` is declared as, by the name a call offers it by or the
    /// verb's own, or as the platform declares the verbs every app's records take
    /// ([`platform_kind`]): `None` when neither declares such an action.
    #[must_use]
    pub fn declared_kind(&self, app: &str, action: &str) -> Option<tilo_actions::ActionKind> {
        self.declared_need(app, action).map(|need| need.kind)
    }

    /// What a call of `app`'s action `action` needs, as the app declares it: the kind it is
    /// judged at ([`Self::declared_kind`]) and the field of its resource it sits under, where its
    /// declaration names one (a comment verb under `comments`). The platform's verbs declare no
    /// field. `None` when no declaration names such an action.
    #[must_use]
    pub fn declared_need(&self, app: &str, action: &str) -> Option<tilo_actions::ActionNeed> {
        self.verbs
            .iter()
            .filter_map(|verb| {
                let declared = verb.declared.get(app)?;
                (verb.name == action || declared.offered == action).then(|| {
                    tilo_actions::ActionNeed {
                        kind: declared.kind,
                        field: declared.field.clone(),
                        privileged: false,
                    }
                })
            })
            // Two of the app's resources declaring one action apart: the most it is able to do,
            // and the field its declaration places it under.
            .max_by(|left, right| {
                left.kind
                    .cmp(&right.kind)
                    .then_with(|| left.field.is_none().cmp(&right.field.is_none()))
            })
            .or_else(|| platform_kind(action).map(tilo_actions::ActionNeed::of))
    }

    /// What the verb `name` writes, when it is declared.
    #[must_use]
    pub fn verb(&self, name: &str) -> Option<&Verb> {
        self.verbs.iter().find(|verb| verb.name == name)
    }

    /// Every declared verb that names `name`: the verb of that name, and each family of verbs
    /// declared by a prefix ending in `*` (`set-*`, a typed setter per field of a kind whose
    /// fields another table lists) that `name` starts with.
    /// The verbs of history ([`HISTORY_VERBS`]), the verbs the platform writes under
    /// ([`PLATFORM_VERBS`]), the move ([`MOVE_VERB`]), the creation ([`CREATE_VERB`]), the branch
    /// ([`BRANCH_VERB`]), the migration ([`MIGRATE_VERB`]) and the origin's write
    /// ([`ORIGIN_VERB`]) are declared in every schema. The origin's write is the platform's alone:
    /// a surface that names it declares nothing under it, so no app action is admitted by the
    /// name.
    pub fn verbs_naming<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Verb> + 'a {
        self.verbs
            .iter()
            .filter(|verb| verb.name != ORIGIN_VERB)
            .chain(HISTORY.iter())
            .filter(move |verb| {
                verb.name == name
                    || verb
                        .name
                        .strip_suffix('*')
                        .is_some_and(|prefix| name.len() > prefix.len() && name.starts_with(prefix))
            })
    }

    /// The type named `name`.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Type> {
        self.types.iter().find(|ty| ty.name == name)
    }
}

/// The kinds the surface's own record holds records of that no surface here types: each
/// collection of resources and each record a field holds, by its kind.
fn nested_kinds(surface: &Surface) -> BTreeSet<String> {
    let mut kinds = BTreeSet::new();
    for field in surface
        .fields
        .iter()
        .filter(|field| !field.path.contains('.'))
    {
        let mut ty = &field.ty;
        while let FieldType::Option(inner) | FieldType::Set(inner) | FieldType::List(inner) = ty {
            ty = inner;
        }
        if let FieldType::Collection(item) = ty {
            kinds.extend(collected(item).filter_map(|case| match case {
                FieldType::Resource(kind) => Some(kind.clone()),
                _ => None,
            }));
        }
    }
    kinds.extend(held_records(surface).into_iter().map(|(_, kind)| kind));
    kinds
}

/// What a collection of `item` holds: that one type, or each case of a union of them
/// (`Collection<Category | TextChannel>`).
fn collected(item: &FieldType) -> impl Iterator<Item = &FieldType> {
    match item {
        FieldType::Union(cases) => cases.as_slice(),
        item => std::slice::from_ref(item),
    }
    .iter()
}

/// The records the surface's own record holds one of in a field (`stored = "record"`), each by
/// the name its record keeps the field under ([`own_type`]) and the kind it is.
fn held_records(surface: &Surface) -> Vec<(String, String)> {
    let by_title = surface.verbs.iter().any(|verb| verb.id == CREATE_ACTION);
    surface
        .fields
        .iter()
        .filter(|field| !field.path.contains('.') && field.stored == RESOURCE_UNIT)
        .filter_map(|field| {
            let mut ty = &field.ty;
            while let FieldType::Option(inner) = ty {
                ty = inner;
            }
            let FieldType::Resource(kind) = ty else {
                return None;
            };
            let name = if by_title && !field.title.is_empty() {
                field.title.clone()
            } else {
                field.path.clone()
            };
            Some((name, kind.clone()))
        })
        .collect()
}

/// The surface's own record, as a type: the fields it lists at its root (a dotted path names a
/// field of a type nested in it, which declares its own). Its name is the kind its resources are.
///
/// A tilolang package — one whose surface declares `$create`, the host's own verb for a
/// package's root — names a field's path by the id the runtime keeps it under and stores it
/// under its title, so the record's fields are the titles there; any other surface stores the
/// field its path names.
fn own_type(surface: &Surface) -> NamedType {
    let by_title = surface.verbs.iter().any(|verb| verb.id == CREATE_ACTION);
    NamedType {
        tag: None,
        name: surface.kind.clone(),
        doc: String::new(),
        fields: surface
            .fields
            .iter()
            .filter(|field| !field.path.contains('.'))
            .map(|field| TypeField {
                name: if by_title && !field.title.is_empty() {
                    field.title.clone()
                } else {
                    field.path.clone()
                },
                ty: field.ty.clone(),
                title: field.title.clone(),
                merges: field.merges,
            })
            .collect(),
        cases: Vec::new(),
    }
}

/// The kinds and fields a verb of `surface` writes: everything `own`, the surface's type, holds
/// outside a storage unit of its own, and the units `declared` names, wherever they sit. A field
/// edit (`editing`) writes any unit and no read-only field; a direct edit (`direct`) writes the
/// units `declared` names and no read-only field.
fn writes_of(
    surface: &Surface,
    own: Option<&NamedType>,
    declared: &dyn Fn(&str, &str) -> bool,
    editing: bool,
    direct: bool,
) -> BTreeMap<String, Writes> {
    // Each declared field's owner and name, as the surface lists them.
    let flags = |ty: &str, field: &str, flag: fn(&tilo_actions::surface::FieldSurface) -> bool| {
        surface.fields.iter().any(|stored| {
            flag(stored)
                && stored.path.rsplit('.').next() == Some(field)
                && (stored.owner.is_empty() || stored.owner == kebab(ty))
        })
    };
    // Whether the surface says the field is read-only, by the one field-level check a peer also
    // makes of a write inside the record unit.
    let read_only = |ty: &str, field: &str| {
        surface.fields.iter().any(|stored| {
            stored.path.rsplit('.').next() == Some(field)
                && (stored.owner.is_empty() || stored.owner == kebab(ty))
                && !collab_types::surface::field_editable(&surface.fields, stored)
        })
    };
    let declared_types: Vec<&NamedType> = surface.types.iter().filter(|ty| !ty.is_enum()).collect();
    let named = |name: &str| {
        declared_types
            .iter()
            .copied()
            .find(|ty| ty.name == name)
            .or_else(|| own.filter(|own| own.name == name))
    };
    let mut writes: BTreeMap<String, Writes> = BTreeMap::new();
    let mut reached: Vec<&NamedType> = Vec::new();
    // Every type a declared unit nests, and the verb's own: the surface's.
    for ty in &declared_types {
        for field in &ty.fields {
            if declared(&ty.name, &field.name)
                && let FieldType::Collection(item) = &field.ty
                && let FieldType::Named(nested) = item.as_ref()
                && let Some(nested) = named(nested)
            {
                reached.push(nested);
            }
        }
    }
    reached.extend(own.or_else(|| declared_types.first().copied()));
    while let Some(ty) = reached.pop() {
        if writes.contains_key(&ty.name) {
            continue;
        }
        let writing = writes.entry(ty.name.clone()).or_default();
        writing.sets_only = editing;
        for field in &ty.fields {
            let unit = flags(&ty.name, &field.name, |stored| stored.unit);
            if (unit && !editing && !declared(&ty.name, &field.name))
                || ((editing || direct) && read_only(&ty.name, &field.name))
            {
                continue;
            }
            match &field.ty {
                FieldType::Collection(item) => {
                    if let FieldType::Named(nested) = item.as_ref()
                        && let Some(nested) = named(nested)
                    {
                        reached.push(nested);
                    }
                }
                _ => {
                    writing.fields.insert(field.name.clone());
                }
            }
        }
    }
    writes
}

/// `name` in kebab case, as a surface names a field's owner.
fn kebab(name: &str) -> String {
    let mut out = String::with_capacity(name.len().saturating_add(4));
    for (index, character) in name.chars().enumerate() {
        if character.is_ascii_uppercase() {
            if index > 0 {
                out.push('-');
            }
            out.push(character.to_ascii_lowercase());
        } else {
            out.push(character);
        }
    }
    out
}

impl Type {
    fn of(
        declared: &NamedType,
        enums: &dyn Fn(&str) -> bool,
        cases: &dyn Fn(&str) -> Option<Vec<String>>,
    ) -> Self {
        let mut fields = Vec::new();
        let mut nested = Vec::new();
        for field in &declared.fields {
            match &field.ty {
                FieldType::Collection(item) => {
                    // A type names what it nests by name (a Rust resource) or by kind (a
                    // tilolang package, whose records are kinds of their own).
                    for case in collected(item) {
                        if let FieldType::Named(kind) | FieldType::Resource(kind) = case {
                            nested.push((field.name.clone(), kind.clone()));
                        }
                    }
                }
                ty => {
                    if let Some(kind) = FieldKind::of(ty, enums) {
                        let (value, optional) = Expected::of(ty, cases);
                        let merges =
                            field.merges && kind == FieldKind::Scalar && value == Expected::Text;
                        fields.push(Field {
                            name: field.name.clone(),
                            kind,
                            value,
                            optional,
                            merges,
                        });
                    }
                }
            }
        }
        Self {
            name: declared.name.clone(),
            fields,
            nested,
            live: None,
            founding: Vec::new(),
            origin: None,
            version: 1,
        }
    }

    /// The indexed field `name`.
    #[must_use]
    pub fn field(&self, name: &str) -> Option<&Field> {
        self.fields.iter().find(|field| field.name == name)
    }

    /// Whether this declaration of the type only adds to `was`, the one version `was.version`
    /// declared: every field keeps its name and type, and every container its name and kind. A
    /// version that drops, moves, renames or retypes one would leave the records the older
    /// version wrote unreadable, so the store refuses it.
    ///
    /// # Errors
    /// What the declaration drops, moves, renames or retypes.
    pub(crate) fn adds_to(&self, was: &Self) -> Result<(), String> {
        for field in &was.fields {
            match self.field(&field.name) {
                None => {
                    return Err(format!(
                        "`{}` version {} drops the field `{}` that version {} declares",
                        self.name, self.version, field.name, was.version
                    ));
                }
                Some(now)
                    if now.kind != field.kind
                        || (field.optional && !now.optional)
                        || match (&now.value, &field.value) {
                            // A case the enum adds is a value the field newly admits.
                            (Expected::OneOf(now), Expected::OneOf(was)) => {
                                !was.iter().all(|case| now.contains(case))
                            }
                            (now, was) => now != was,
                        } =>
                {
                    return Err(format!(
                        "`{}` version {} retypes the field `{}` that version {} declares",
                        self.name, self.version, field.name, was.version
                    ));
                }
                Some(_) => {}
            }
        }
        if let Some((field, kind)) = was
            .nested
            .iter()
            .find(|nested| !self.nested.contains(nested))
        {
            return Err(format!(
                "`{}` version {} no longer nests `{kind}` in `{field}`, as version {} does",
                self.name, self.version, was.version
            ));
        }
        if let Some((container, kind)) = was
            .founding
            .iter()
            .find(|(name, kind)| !self.founding.contains(&(name.clone(), *kind)))
        {
            return Err(format!(
                "`{}` version {} no longer keeps `{container}` as a {kind:?}, as version {} does",
                self.name, self.version, was.version
            ));
        }
        Ok(())
    }
}
