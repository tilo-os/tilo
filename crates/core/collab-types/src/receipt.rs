//! Deciding a received document op change by change, before it is merged.
//!
//! Every peer checks every incoming change. This
//! is the check that needs no app code and reads no content, so a server runs
//! it on cleartext and sealed ops alike: each change's [`ChangeClaim`] names
//! an action the record's app publishes, the author is granted that action
//! on the record, and the change writes only the storage units the action
//! may write. What the app publishes (each verb's kind, which fields offer
//! edits, which units an action may write) comes from its signed package
//! surface, never from the claim; a receiver without that surface holds the
//! change rather than trusting it.
//!
//! A change that passes is loaded as it is: no device replays it. So an
//! author granted an action can write anything inside that action's units.
//! The action is run again only before its recorded inverse is used for
//! undo ([`tilo_actions::verify_change`]).

use std::collections::{BTreeMap, BTreeSet};
use tilo_actions::stamp::Label;

use tilo_action_policy::{Answer, Context, Level, MemberAccess, TreePath};
use tilo_action_types::ActionKind;
use tilo_actions::{HistoryOp, PathStep};
use tilo_member_types::Acting;

use crate::claim::{ChangeClaim, ClaimedAction, FrameworkChange, UnitPath};

/// Whether who made a change may take an action of `kind` at `node`: the
/// change's invoker when it names one, as its whole tree bounded by the
/// op's signer ([`MemberAccess::invoked_by`]), else the signer alone. Ask is
/// a refusal on the wire.
pub type Allows<'a> = dyn Fn(Option<&Acting>, &TreePath, ActionKind) -> bool + 'a;

/// Who a received op's changes are decided as: its signer, and the invoker a
/// change names bounded by its signer.
pub trait ChangeAuthor {
    /// The answer for an action of `kind` at `node` by `invoker` (the
    /// signer itself when `None`) at `cx`. A member the signer's device may
    /// not write for ([`MemberAccess::may_write_for`]) is refused.
    fn answer(
        &self,
        invoker: Option<&Acting>,
        node: &TreePath,
        kind: ActionKind,
        cx: &Context<'_>,
    ) -> Answer;
}

impl ChangeAuthor for MemberAccess {
    fn answer(
        &self,
        invoker: Option<&Acting>,
        node: &TreePath,
        kind: ActionKind,
        cx: &Context<'_>,
    ) -> Answer {
        match invoker {
            Some(invoker) => self
                .invoked_by(invoker)
                .map_or(Answer::Deny, |access| access.answer(node, kind, cx)),
            None => Self::answer(self, node, kind, cx),
        }
    }
}

/// An authority alone holds no policy to decide an invoker by: it decides a
/// change naming none, and refuses one that names one.
impl ChangeAuthor for tilo_action_policy::Authority<'_> {
    fn answer(
        &self,
        invoker: Option<&Acting>,
        node: &TreePath,
        kind: ActionKind,
        cx: &Context<'_>,
    ) -> Answer {
        match invoker {
            None => self.decide(node, kind, cx).answer,
            Some(_) => Answer::Deny,
        }
    }
}

/// What a received change writes, as the record's unit index maps its
/// operations, by the change's hash.
pub type WrittenUnits<'a> = &'a dyn Fn(&[u8; 32]) -> crate::units::Written;

/// The nodes a received change writes in the workspace's files tree, by the change's hash: what a
/// change of the tree is decided at, never the file it names ([`TreeWrite`]).
pub type WrittenNodes<'a> = &'a dyn Fn(&[u8; 32]) -> TreeWrite;

/// What a record's app publishes, as a receiver reads it from the app's
/// signed package surface.
pub trait ReceiptSurface {
    /// The resource kind of the record.
    fn kind(&self) -> &str;
    /// The kind of the verb `action` and the field it sits under in the
    /// tree (a comment verb under the comments it writes), or `None` when
    /// the app publishes no such verb.
    fn verb(&self, action: &str) -> Option<(ActionKind, Option<String>)>;
    /// Whether another kind in this package declares an action returning this kind.
    fn produced_by(&self, _action: &str) -> bool {
        false
    }
    /// The kind and policy name of an owning action allowed to edit this
    /// child. This never authorizes initialization of a protected record.
    fn parent_action(&self, _action: &str) -> Option<(ActionKind, &str)> {
        None
    }
    /// The name the app publishes `action` under to the workspace's policy, where a change
    /// records its declaration id instead: a tilolang app keeps an action's id across a rename,
    /// while programs and grants name it as the catalogue publishes it. Its own id where the app
    /// publishes no other (a native app's verb is named what its id is).
    fn action_name<'a>(&'a self, _action: &str) -> Option<&'a str> {
        None
    }
    /// Whether the field at `path` (from the record's root) offers edits: it
    /// is stored and not read-only.
    fn editable(&self, path: &[PathStep]) -> bool;
    /// Whether the surface names a field at `path` (from the record's root): a root key it names
    /// no field for is nothing its type guards, as a store's direct-edit verb judges the same
    /// write ([`Self::editable`] is false for both a read-only field and one nobody names).
    fn names_field(&self, _path: &[PathStep]) -> bool {
        true
    }
    /// The storage units `action` may write.
    fn footprint(&self, action: &ClaimedAction) -> Vec<UnitPath>;
    /// The storage units of the record's outboxes: what a change queues
    /// there is sent outside the document once it is delivered. None for a
    /// record that queues nothing.
    fn outboxes(&self) -> Vec<UnitPath> {
        Vec::new()
    }
    /// The storage patterns of the record's own units, `*` for any item, as its surface lists
    /// them: what a change's writes are mapped to, never an index the record keeps or a change
    /// brings. Empty for a kind that declares no units of its own: it has only the record unit.
    /// Every surface says them, so no wrapper can silently drop them for a fallback to choose.
    fn units(&self) -> Vec<Vec<String>>;
}

/// The document an op writes, as the tree names it.
#[derive(Clone, Copy, Debug)]
pub struct WrittenDocument<'a> {
    pub workspace: &'a str,
    pub app: &'a str,
    pub document: &'a str,
}

/// What a receiver may do with an op whose claims it checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Receipt {
    /// Every change is granted to its author and writes only what its action
    /// may write: merge it.
    Admit,
    /// The app's package surface is not here yet: keep the op, neither merge
    /// nor forward it, and decide it once the surface arrives.
    Hold,
}

/// Whether `by` may take back, or bring back again, a step `of` made: their own step, one taken for
/// them or by an agent of theirs, or one taken by an agent for the person they act for. Anyone
/// else's step is acting on
/// what others made, which is moderation: allowed only where `moderates` says they may moderate
/// the record ([`moderating_undo`]). Whose a step is, is what its stamp names; a step that names
/// nobody is nobody's own.
pub fn may_take_back(
    by: Option<&Acting>,
    of: Option<&Acting>,
    moderates: impl FnOnce() -> bool,
) -> bool {
    let own = by.zip(of).is_some_and(|(by, of)| {
        by.member_id()
            .is_some_and(|member| of.member_id() == Some(member))
            || by.person_id().is_some_and(|person| {
                of.acted_for_person() == Some(person)
                    || of
                        .member_id()
                        .and_then(tilo_member_types::MemberId::agent_person)
                        .is_some_and(|owner| owner.as_str() == person)
            })
            || of
                .person_id()
                .is_some_and(|person| by.acted_for_person() == Some(person))
    });
    own || moderates()
}

/// The node at which taking back someone else's step on the record at `record` is decided: its
/// moderation, which the Moderator and Owner roles allow and an Editor's denies.
#[must_use]
pub fn moderating_undo(record: TreePath) -> TreePath {
    record
        .push(Level::Field, tilo_action_policy::roles::MODERATION_FIELD)
        .action("undo")
}

/// Why a received op is refused.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ReceiptRefusal {
    /// A change shows another name than its author's, and its author is not
    /// the bot allowed to, or the name is not valid.
    #[error("{actor} may not show the appearance it carries: {reason}")]
    Appearance {
        /// The invoker the change names.
        actor: tilo_member_types::Actor,
        /// Why the appearance is refused.
        reason: String,
    },
    /// A change carries no claim, a claim names no change, or one change is
    /// claimed twice.
    #[error("the claims do not name exactly the op's changes")]
    Unclaimed,
    /// A change made for a caller carries no invocation that caller signed, or
    /// one that does not check.
    #[error("{0}")]
    SignedInvocation(String),
    /// A change's history entry names no invoker: no person, agent or caller
    /// it was made as.
    #[error("a change names no invoker")]
    NoInvoker,
    /// The person a change was made for is not granted its action under the
    /// governance the change names.
    #[error("the caller {person} is not granted {kind:?} on {node}")]
    CallerNotGranted {
        person: String,
        node: String,
        kind: ActionKind,
    },
    /// The claimed action is not one the record's app publishes.
    #[error("the document's app publishes no {0}")]
    NotPublished(String),
    /// The author is not granted the claimed action on the record.
    #[error("the author is not granted {kind:?} on {node}")]
    NotGranted { node: String, kind: ActionKind },
    /// A step through history takes back, or brings back again, a step someone else made, and
    /// its author may not moderate the record ([`may_take_back`]).
    #[error("the step it moves is another member's")]
    NotYourStep,
    /// The claim names a unit its action may not write.
    #[error("{action} may not write the unit {unit}")]
    OutsideFootprint { action: String, unit: String },
    /// The op names another app surface than the one its record's identity
    /// names, and is not the change that names a new one.
    #[error("the op names another app surface than its document's")]
    OtherSurface,
    /// A change names no action.
    #[error("a change names no action: {0}")]
    Unnamed(String),
    /// A continuation whose gesture's first entry is nowhere the receiver
    /// holds: who made it cannot be told.
    #[error("a continued change whose first entry is not here")]
    NoFirstEntry,
    /// An opened sealed change does not say what its claim says: another
    /// action, or another invoker.
    #[error("a sealed change says other than its claim: {0}")]
    Misclaimed(String),
    /// The change writes a unit its claim does not name.
    #[error("the change writes the unit {0}, which its claim does not name")]
    UnclaimedUnit(String),
    /// The invocation a change keeps does not show who asked for it: its signature or its
    /// signer's certificate does not check, or an agent acting with its own key asked under
    /// no key of its own. `code` is the identity layer's stable name for why.
    #[error("{code}: {reason}")]
    Invocation { code: &'static str, reason: String },
    /// A change named the record's genesis that is not its first: the record already has, or
    /// the change builds on, what someone made. Only what a record starts with is its genesis;
    /// every later change names the app's action that makes it.
    #[error(
        "a record's genesis is its first change, and this record already has what someone made"
    )]
    GenesisAfterContent,
    /// A claim names the record's storage migration as a history move: the framework's step,
    /// which no build claims, and what bytes of a layout before the step's fields were written
    /// whole read as. Deciding it as the history move it reads as would admit a migration under
    /// a grant for undo.
    #[error(
        "the claim on {app}/{document} names a storage migration as a history move: its bytes \
         are of a layout before the step wrote its fields whole"
    )]
    MigrationAsHistory { app: String, document: String },
}

/// The node of the published tree `action` acts on in `record`, in the tree of `app`: the app
/// that made the change, which a store's document shared by several apps takes from the write
/// rather than from the app its route was first made under.
#[must_use]
pub fn claim_node(
    app: &str,
    document: &WrittenDocument<'_>,
    surface: &dyn ReceiptSurface,
    action: &ClaimedAction,
) -> TreePath {
    let resource = tilo_actions::resource_node(
        &TreePath::workspace(document.workspace),
        app,
        surface.kind(),
        &published_resource(document.document),
    );
    match action {
        ClaimedAction::Verb { action, item } => {
            let node = match item {
                Some(item) => resource.item(item.as_str()),
                None => resource,
            };
            let named = surface
                .action_name(&action.action)
                .or_else(|| {
                    placement_action(document, surface, &action.action).map(|(_, name)| name)
                })
                .unwrap_or(action.action.as_str());
            match surface.verb(&action.action).and_then(|(_, field)| field) {
                Some(field) => node.field(&field),
                None => node,
            }
            .action(named)
        }
        ClaimedAction::Edit { path, .. } => edit_node(resource, path),
        ClaimedAction::History(op) => resource.action(match op {
            HistoryOp::Redo => "redo",
            HistoryOp::Restore => "restore",
            HistoryOp::Checkpoint { .. } => "checkpoint",
            HistoryOp::Undo | HistoryOp::Migrate { .. } => "undo",
        }),
        ClaimedAction::Framework(FrameworkChange::Genesis) => resource.action("create"),
        ClaimedAction::Framework(FrameworkChange::Migrate) => resource.action("migrate"),
        // Every member derives the same empty structure, so whoever may edit
        // the record may make it; a native edit is claimed as an edit of the
        // whole record, never as itself.
        ClaimedAction::Framework(FrameworkChange::Structure | FrameworkChange::Native) => {
            resource.action("field-edit")
        }
        ClaimedAction::Framework(FrameworkChange::Transfer) => resource.action("move"),
        ClaimedAction::Framework(FrameworkChange::Upgrade) => resource.action("upgrade"),
        // A run marker only names steps already decided one by one.
        ClaimedAction::Framework(FrameworkChange::Run) => resource.action("checkpoint"),
        // A group is decided member by member; its own node is the record.
        ClaimedAction::Group(_) => resource,
    }
}

/// `workspace › app › kind › record [› item] › field… › field-edit`, as the API
/// decides a field edit: the collection field holding an item is not a node.
fn edit_node(resource: TreePath, path: &[PathStep]) -> TreePath {
    let mut tree = resource;
    let mut item = false;
    let mut steps = path.iter().peekable();
    while let Some(step) = steps.next() {
        tree = match step {
            PathStep::Field(_) if !item && matches!(steps.peek(), Some(PathStep::Item(_))) => tree,
            PathStep::Item(id) if !item => {
                item = true;
                tree.item(id.as_str())
            }
            PathStep::Field(key) | PathStep::Key(key) | PathStep::Item(key) => {
                tree.push(Level::Field, key.as_str())
            }
            PathStep::Cell(row, column) => tree
                .push(Level::Field, row.as_str())
                .push(Level::Field, column.as_str()),
        };
    }
    tree.action("field-edit")
}

/// The kind of `action` as the app publishes it, or why it is not published. `read` is what the
/// receiver read the change write, when it read it.
fn published_kind(
    document: &WrittenDocument<'_>,
    surface: &dyn ReceiptSurface,
    action: &ClaimedAction,
    read: Option<&crate::units::Written>,
    units: &[UnitPath],
    unread: bool,
) -> Result<ActionKind, ReceiptRefusal> {
    match action {
        ClaimedAction::Verb { action, .. } => {
            // A continuation names its verb alone: the record's app and kind.
            if (!action.app.is_empty() && action.app != document.app)
                || (!action.kind.is_empty() && action.kind != surface.kind())
            {
                return Err(ReceiptRefusal::NotPublished(format!("{action}")));
            }
            // A direct edit writes no read-only field, as the store's does: a receiver that read
            // it judges the fields it wrote, and one that could not decides it by its claim.
            if tilo_actions::surface::direct_edit(&action.action)
                && !unread
                && !record_unit_offers(surface, read, false)
            {
                return Err(ReceiptRefusal::NotPublished(format!("{action}")));
            }
            surface
                .verb(&action.action)
                .map(|(kind, _)| kind)
                .ok_or_else(|| ReceiptRefusal::NotPublished(format!("{action}")))
        }
        ClaimedAction::Edit { kind, path } => {
            // A whole-record edit offers edits of every unit it writes, the record's own when it
            // names none: a unit holding a read-only field is its verbs' alone. A receiver that
            // did not read the change cannot know which units it wrote, and a claim names what
            // its action may write, not the part of that it used: it is judged as writing every
            // unit the action may, so a claim cannot hide a read-only unit by leaving it out.
            let every = (unread && path.is_empty()).then(|| surface.footprint(action));
            let written: &[UnitPath] = if let Some(every) = every.as_deref() {
                every
            } else if path.is_empty() && !units.is_empty() {
                units
            } else {
                std::slice::from_ref(path)
            };
            // A receiver that read the change judges the fields it wrote in the record unit as
            // the store's direct-edit verb does, so a write of a read-only field is refused
            // though another field of the same record offers edits.
            let offers = |unit: &UnitPath| {
                if unit.is_empty() && !unread {
                    record_unit_offers(surface, read, false)
                } else {
                    surface.editable(unit)
                }
            };
            // An edit of one field is judged by the fields it wrote too: naming a field that
            // offers an edit lets it write no read-only one beside it.
            if (!kind.is_empty() && kind != surface.kind())
                || !written.iter().all(offers)
                || !(unread || record_unit_offers(surface, read, false))
            {
                return Err(ReceiptRefusal::NotPublished(format!(
                    "field edit at {}",
                    unit_label(path)
                )));
            }
            Ok(ActionKind::Undoable)
        }
        ClaimedAction::History(_) | ClaimedAction::Framework(_) | ClaimedAction::Group(_) => {
            Ok(ActionKind::Undoable)
        }
    }
}

fn in_outbox(outboxes: &[UnitPath], units: &[UnitPath]) -> bool {
    units.iter().any(|unit| {
        outboxes
            .iter()
            .any(|outbox| crate::surface::covers(outbox, unit))
    })
}

/// Whether a change queues work outside its record, and the outbox units that reaches: what a
/// change put into an outbox reaches outside whatever its action, and one that queued nothing did
/// not, though its action may queue. A receiver that read the change goes by the entries it put
/// into an outbox; one deciding a sealed op goes by its claim, and the devices that open it check
/// what it really queued.
fn queued_outside(
    claim: &ChangeClaim,
    read: Option<&crate::units::Written>,
    outboxes: &[UnitPath],
) -> (bool, Vec<UnitPath>) {
    // A history step or a framework change may touch any unit, and its claim says so rather than
    // naming the entries it queued: what it really queued is left to the devices that open it, as
    // for a sealed op.
    let claims_any_unit = claim.action.members().into_iter().all(|member| {
        matches!(
            member,
            ClaimedAction::History(_) | ClaimedAction::Framework(_)
        )
    });
    // A sealed op's claim names what its action may write, not what it queued. An edit whose path
    // lies inside an entry writes there, and a claim cannot tell that from a push on units alone:
    // any other write of the outbox may have put an entry in it.
    let inside = match &claim.action {
        ClaimedAction::Edit { path, .. } => outboxes.iter().any(|outbox| inside_unit(outbox, path)),
        _ => false,
    };
    let queues = match read {
        Some(read) => in_outbox(outboxes, &read.added),
        None if claims_any_unit || inside => false,
        None => in_outbox(outboxes, &claim.units),
    };
    let footprint = if queues || in_outbox(outboxes, &claim.units) {
        outboxes.to_vec()
    } else {
        Vec::new()
    };
    (queues, footprint)
}

/// Whether a whole-record edit's fields in the record unit offer edits: a receiver that read the
/// change judges each field it wrote that the surface names, as the store's direct-edit verb does,
/// and one that could not refuses whenever the record unit holds a read-only field. A root key the
/// surface names no field for is nothing its type guards, as at the store.
fn record_unit_offers(
    surface: &dyn ReceiptSurface,
    read: Option<&crate::units::Written>,
    unread: bool,
) -> bool {
    if unread {
        return surface.editable(&[]);
    }
    read.is_none_or(|read| {
        read.fields
            .iter()
            .all(|field| !surface.names_field(field) || surface.editable(field))
    })
}

/// Whether `path` lies inside `unit`: a write to what it holds (an entry of
/// an outbox, and what is inside such an entry), never to the unit itself.
fn inside_unit(unit: &[PathStep], path: &[PathStep]) -> bool {
    let matches = |(step, want): (&PathStep, &PathStep)| match (want, step) {
        (PathStep::Item(any), PathStep::Item(_)) if any == crate::surface::ANY_ITEM => true,
        (want, step) => want == step,
    };
    let under = path.len() > unit.len() && unit.iter().zip(path).all(matches);
    let entry = matches!(unit.last(), Some(PathStep::Item(item)) if item == crate::surface::ANY_ITEM)
        && crate::surface::covers(unit, path);
    under || entry
}

/// How a refusal names a storage unit, and `(document)` for the record itself.
#[must_use]
pub fn unit_label(unit: &[PathStep]) -> String {
    if unit.is_empty() {
        return "(document)".into();
    }
    unit.iter()
        .map(|step| match step {
            PathStep::Field(key) | PathStep::Key(key) | PathStep::Item(key) => key.clone(),
            PathStep::Cell(row, column) => format!("{row}:{column}"),
        })
        .collect::<Vec<_>>()
        .join(".")
}

/// How a refusal names `action`.
#[must_use]
pub fn label(action: &ClaimedAction) -> String {
    match action {
        ClaimedAction::Verb { action, .. } => action.to_string(),
        ClaimedAction::Edit { path, .. } => format!("a field edit at {}", unit_label(path)),
        ClaimedAction::Group(_) => action
            .store_verb()
            .map_or_else(|| "a group".into(), str::to_owned),
        ClaimedAction::History(op) => format!("{op:?}"),
        ClaimedAction::Framework(change) => format!("{change:?}"),
    }
}

/// A parent action may place its result or edit a child it holds, even
/// when it returns nothing. Only the editable record in the placement
/// document is in scope, never separate content or units.
fn edits_placement(
    document: &WrittenDocument<'_>,
    surface: &dyn ReceiptSurface,
    verb: &str,
) -> bool {
    surface.kind() != crate::surface::HOST_NOTICE_KIND
        && crate::placed_owner(document.document).is_some()
        && (surface.produced_by(verb) || surface.parent_action(verb).is_some())
        && surface.verb(verb).is_none()
        && surface.editable(&[])
}

/// An action on an owner still needs its own grant on the child. In
/// particular a destructive merge retains its outside classification
/// even though the child's own change queues nothing.
fn placement_action<'a>(
    document: &WrittenDocument<'_>,
    surface: &'a dyn ReceiptSurface,
    verb: &str,
) -> Option<(ActionKind, &'a str)> {
    if surface.kind() == crate::surface::HOST_NOTICE_KIND {
        // A notification is a root record, created by a verb of the package.
        // Its declaration identifies the grant, never permission to edit an old notice.
        return (crate::placed_owner(document.document) == Some(surface.kind())
            && surface.verb(verb).is_none())
        .then(|| surface.parent_action(verb))
        .flatten();
    }
    if !edits_placement(document, surface, verb) {
        return None;
    }
    surface.parent_action(verb)
}

/// A protected result cannot be edited wholesale. Its own creation verb can
/// initialize it only when the receiver witnessed this exact insertion. The
/// caller checks the edit grant as well as the producer's grant in both cases.
fn admit_placement(
    change: (Option<WrittenNodes<'_>>, &ChangeClaim),
    target: (&str, &WrittenDocument<'_>),
    surface: &dyn ReceiptSurface,
    verb: &str,
    read: Option<&crate::units::Written>,
    allows: &Allows<'_>,
) -> Result<bool, ReceiptRefusal> {
    let (app, document) = target;
    if edits_placement(document, surface, verb) {
        return Ok(true);
    }
    let Some(insert) = read.and_then(|r| r.inserted.as_ref()) else {
        return Ok(false);
    };
    let produces = match &insert.parent {
        Some(parent) => {
            crate::placed_owner(document.document) == Some(parent) && surface.produced_by(verb)
        }
        None => {
            surface.kind() == crate::surface::HOST_NOTICE_KIND
                && placement_action(document, surface, verb).is_some()
        }
    };
    if insert.kind != surface.kind()
        || !produces
        || surface.verb(verb).is_some()
        || surface.verb(tilo_actions::CREATE_ACTION) != Some((ActionKind::Undoable, None))
    {
        return Ok(false);
    }
    let create = ClaimedAction::Verb {
        action: tilo_actions::ActionKey::new(app, surface.kind(), tilo_actions::CREATE_ACTION),
        item: None,
    };
    if !surface.footprint(&create).contains(&Vec::new()) {
        return Ok(false);
    }
    claim_allowed(
        change,
        target,
        (surface, &create),
        ActionKind::Undoable,
        allows,
    )?;
    Ok(true)
}

/// Decide the claims of a received op on `record`.
///
/// - `changes`: the hashes of the changes the payload carries, when the
///   receiver can read them (cleartext); `None` for a sealed op, whose
///   changes devices check on opening it.
/// - `written`: the units each change writes, as the record's unit index
///   maps its operations, when the receiver holds the record.
/// - `nodes`: the tree nodes each change writes, when the record is the
///   workspace's files tree: a change of the tree is decided at the nodes it
///   writes, never at the file it names ([`tree_writes`]).
/// - `surface`: the app's package surface; `None` holds the op.
/// - `allows`: whether who made each change is granted an action of `kind`
///   at `node` ([`Allows`]).
///
/// # Errors
/// The first [`ReceiptRefusal`] of any change.
pub fn check_claims(
    claims: &[ChangeClaim],
    document: &WrittenDocument<'_>,
    changes: Option<&[[u8; 32]]>,
    written: Option<WrittenUnits<'_>>,
    nodes: Option<WrittenNodes<'_>>,
    surface: Option<&dyn ReceiptSurface>,
    allows: &Allows<'_>,
) -> Result<Receipt, ReceiptRefusal> {
    check_claimed_changes(claims, changes)?;
    let Some(surface) = surface else {
        return Ok(Receipt::Hold);
    };
    let outboxes = surface.outboxes();
    for claim in claims {
        // What reaches outside a record that queues is what a change queued
        // in its outboxes: one that queued something reaches outside
        // whatever its action, and one that queued nothing did not, though
        // its action may queue. A receiver that read the change goes by the
        // entries it put into an outbox: an outbox made empty, as a new
        // record makes it, or an entry settled by whoever ran it, queues
        // nothing. One deciding a sealed op goes by its claim, and the
        // devices that open it check what it really queued.
        let read = written.map(|written| written(&claim.change));
        let written_units = read.as_ref().map_or(&claim.units, |read| &read.units);
        // A change whose writes the receiver did not read (a sealed op, a record it does not
        // hold) cannot be told apart by them: what it wrote is unknown, and only what its
        // action may write is known.
        let unread = read.as_ref().is_none_or(|read| read.units.is_empty());
        let (queues, mut footprint) = queued_outside(claim, read.as_ref(), &outboxes);
        // A change that queued nothing did not reach outside, though its action may queue.
        let queued_nothing = !queues && !outboxes.is_empty();
        // A store's change is decided as the verb it was written under, which the store judged
        // when it wrote it: its edits of whole records bound what it may write, and grant nothing
        // beside the verb.
        let store_verb = claim.action.store_verb();
        // The app the change is decided in: the one it was made through, which a store's
        // document shared by several apps keeps per change, or the app its route was made under
        // for a write naming none (a device's own edit of the record).
        let app = claim_app(claim, document);
        // A store's change writes what its group's footprint says, the one place that bounds its
        // whole-record edit by the units of the verb it was written under.
        if store_verb.is_some() {
            footprint.extend(surface.footprint(&claim.action));
        }
        let parent = store_verb.and_then(|verb| placement_action(document, surface, verb));
        for member in claim.action.members() {
            let store_member = store_verb.is_some();
            let kind = match member {
                ClaimedAction::Verb { .. } if store_member => ActionKind::Undoable,
                // The whole-record edit beside the verb grants nothing and only bounds what the
                // verb wrote: it is of the record's kind, whether or not the record offers any
                // field to edit directly (a record its verbs alone write, the vault's among
                // them). A direct edit is judged by the fields it wrote in the record unit, as an
                // unstamped one is: a read-only field there is its verbs' alone. The units beside
                // it are bounded by the verb's footprint below.
                ClaimedAction::Edit { kind, path } if store_member && path.is_empty() => {
                    if !kind.is_empty() && kind != surface.kind() {
                        return Err(ReceiptRefusal::NotPublished(format!(
                            "field edit at {}",
                            unit_label(path)
                        )));
                    }
                    // A direct edit this receiver read is judged by the fields it wrote. One it
                    // could not read (a sealed op) is decided by its claim, as every sealed write
                    // is, and the devices that open it judge its fields; `type` alone is judged
                    // as writing its record unit whole, as an unread whole-record edit is.
                    let edited = record_unit_offers(surface, read.as_ref(), unread);
                    let direct = if unread {
                        store_verb == Some(tilo_actions::surface::TYPE_VERB)
                    } else {
                        // A creation stamp alone never authorizes changing a
                        // protected field. Check the opened write as before.
                        store_verb == Some(tilo_actions::CREATE_ACTION)
                            || store_verb.is_some_and(tilo_actions::surface::direct_edit)
                    };
                    if direct && !edited {
                        return Err(ReceiptRefusal::NotPublished(format!(
                            "field edit at {}",
                            unit_label(path)
                        )));
                    }
                    ActionKind::Undoable
                }
                _ => published_kind(
                    document,
                    surface,
                    member,
                    read.as_ref(),
                    written_units,
                    unread,
                )?,
            };
            let kind = match (member, parent) {
                _ if queues => ActionKind::Outside,
                (ClaimedAction::Verb { .. }, Some((declared, _))) => declared,
                _ if queued_nothing && kind == ActionKind::Outside => ActionKind::Undoable,
                _ => kind,
            };
            // An action grant alone must never let its holder overwrite an
            // existing result. Check the edit grant on that record as well.
            match (store_verb, member) {
                // Creating a record requires its edit grant as well. Its
                // units are already bounded by the published creation verb.
                (Some(tilo_actions::CREATE_ACTION), ClaimedAction::Edit { .. }) => {}
                (Some(verb), ClaimedAction::Edit { path, .. }) => {
                    if !path.is_empty()
                        || !admit_placement(
                            (nodes, claim),
                            (app, document),
                            surface,
                            verb,
                            read.as_ref(),
                            allows,
                        )?
                    {
                        continue;
                    }
                    footprint.push(Vec::new());
                }
                _ => footprint.extend(surface.footprint(member)),
            }
            claim_allowed(
                (nodes, claim),
                (app, document),
                (surface, member),
                kind,
                allows,
            )?;
        }
        if let Some(unit) = crate::surface::uncovered(&footprint, &claim.units) {
            return Err(ReceiptRefusal::OutsideFootprint {
                action: label(&claim.action),
                unit: unit_label(unit),
            });
        }
        // An outbox is no unit a claim must name: what a change queued there
        // is judged above, as reaching outside, by what it wrote.
        if let Some(read) = read
            && let Some(unit) = read.units.into_iter().find(|unit| {
                !claim.units.contains(unit) && !in_outbox(&outboxes, std::slice::from_ref(unit))
            })
        {
            return Err(ReceiptRefusal::UnclaimedUnit(unit_label(&unit)));
        }
    }
    Ok(Receipt::Admit)
}

/// Where a receiver finds the package surface of a record's app.
pub trait SurfaceSource: Send + Sync {
    /// The surface `named` (the content hash an op names) for records of
    /// kind `kind` (the app's own resource when `None`), or `None` while it
    /// is not here: the op is held until it is.
    fn surface(
        &self,
        document: &WrittenDocument<'_>,
        kind: Option<&str>,
        named: Option<&[u8; 32]>,
    ) -> Option<std::sync::Arc<dyn ReceiptSurface>>;
}

/// The surfaces a receiver decides claims with, or none: before a receiver
/// has a surface source it decides a change by the record alone (an edit of
/// the record), as it did before changes named their actions.
#[derive(Clone, Default)]
pub struct Surfaces(Option<std::sync::Arc<dyn SurfaceSource>>);

fn process_surfaces() -> &'static std::sync::Mutex<Surfaces> {
    static PROCESS: std::sync::OnceLock<std::sync::Mutex<Surfaces>> = std::sync::OnceLock::new();
    PROCESS.get_or_init(std::sync::Mutex::default)
}

impl Surfaces {
    /// The surfaces every receiver of this process decides with, as its host
    /// set them once at startup ([`Self::set_process`]); none before.
    #[must_use]
    pub fn process() -> Self {
        process_surfaces()
            .lock()
            .map(|surfaces| surfaces.clone())
            .unwrap_or_default()
    }

    /// Decide every change this process receives with `surfaces`.
    pub fn set_process(surfaces: Self) {
        if let Ok(mut current) = process_surfaces().lock() {
            *current = surfaces;
        }
    }

    /// Decide claims with `source`.
    #[must_use]
    pub fn from_source(source: std::sync::Arc<dyn SurfaceSource>) -> Self {
        Self(Some(source))
    }

    /// Whether claims are decided against app surfaces.
    #[must_use]
    pub fn enforced(&self) -> bool {
        self.0.is_some()
    }

    /// Where the surfaces claims are decided against are found, when they are.
    #[must_use]
    pub fn source(&self) -> Option<&std::sync::Arc<dyn SurfaceSource>> {
        self.0.as_ref()
    }

    /// `claims` naming the units each action may write by `record`'s app
    /// surface (`named`, for records of kind `kind`), as a receiver that
    /// cannot read a sealed change checks them: a claim left on the whole
    /// record is refused wherever the action may only write some of its
    /// units (an entry settled in an outbox, a comment). Unchanged while the
    /// surface is not here.
    #[must_use]
    pub fn with_footprints(
        &self,
        document: &WrittenDocument<'_>,
        kind: Option<&str>,
        named: Option<&[u8; 32]>,
        claims: Vec<ChangeClaim>,
    ) -> Vec<ChangeClaim> {
        let Some(source) = &self.0 else {
            return claims;
        };
        // Each claim by the resource it is decided against ([`by_kind`]), in its place.
        // A claim over records of two kinds may write what the surface of each lets it.
        let mut footprints: BTreeMap<[u8; 32], Vec<UnitPath>> = BTreeMap::new();
        for (group_kind, group) in by_kind(kind, claims.clone()) {
            let Some(surface) = source.surface(document, group_kind.as_deref(), named) else {
                continue;
            };
            for member in group {
                let units = footprints.entry(member.change).or_default();
                if member
                    .action
                    .store_verb()
                    .is_some_and(|verb| edits_placement(document, &*surface, verb))
                    && !units.contains(&Vec::new())
                {
                    units.push(Vec::new());
                }
                for unit in surface.footprint(&member.action) {
                    if !units.contains(&unit) {
                        units.push(unit);
                    }
                }
            }
        }
        let mut claims = claims;
        for claim in &mut claims {
            if let Some(units) = footprints.remove(&claim.change) {
                claim.units = units;
            }
        }
        claims
    }
}

impl std::fmt::Debug for Surfaces {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.enforced() {
            "Surfaces(enforced)"
        } else {
            "Surfaces(document only)"
        })
    }
}

/// The published resource of the document `document` (a route's id), as
/// grants name it: a chain's part is its chain (`chain:<chain>`), a chunk is
/// the document it splits, and every other document is itself.
///
/// The answer comes from the id alone, which the receiver parses and
/// validates itself: a writer names no resource, so it cannot attach its
/// change to another chain's or document's grants.
#[must_use]
pub fn published_resource(document: &str) -> String {
    let mut id = crate::document::DocumentId::parse(document);
    while let Some((base, _)) = id.as_ref().and_then(crate::document::DocumentId::chunk_of) {
        id = Some(base);
    }
    match id {
        Some(id) => id.chain_part().map_or_else(
            || id.as_str().to_owned(),
            |(chain, _)| crate::document::chain_resource_id(&chain),
        ),
        None => document.to_owned(),
    }
}

/// The app a change is decided in: the one it was made through, which a store's document shared
/// by several apps keeps per change, or the app its route was made under for a write naming none
/// (a device's own edit of the record).
#[must_use]
pub fn claim_app<'a>(claim: &'a ChangeClaim, document: &'a WrittenDocument<'_>) -> &'a str {
    invoker_app(claim.invoker.as_deref()).unwrap_or(document.app)
}

/// The app `invoker` made a change through, when it names one.
#[must_use]
pub fn invoker_app(invoker: Option<&tilo_member_types::Acting>) -> Option<&str> {
    invoker
        .and_then(|invoker| invoker.app().or_else(|| invoker.by.app()))
        .map(tilo_member_types::AppId::as_str)
}

/// The node of a document, `workspace › app › resource`, as a change is
/// decided without its app's surface: a part or chunk is decided as the
/// resource its tree is published under ([`published_resource`]).
#[must_use]
pub fn written_node(document: &WrittenDocument<'_>) -> TreePath {
    written_node_in(document.app, document)
}

/// [`written_node`] in the tree of `app`: the app the change was made through
/// ([`claim_app`]), which a store's document shared by several apps keeps per change rather than
/// from the app its route was made under.
#[must_use]
pub fn written_node_in(app: &str, document: &WrittenDocument<'_>) -> TreePath {
    let resource = if crate::decided_as_app_record(app, document.document) {
        String::new()
    } else {
        published_resource(document.document)
    };
    let tree = TreePath::workspace(document.workspace).app(app);
    // A sealed record (the vault, the mailbox) is decided at its kind,
    // as every reader of it decides it ([`crate::document_node`]), whether or not an app here
    // publishes a surface for it.
    match crate::workspace_document::sealed_kind(app, &resource) {
        Some(kind) => tree.kind(kind),
        None => tree,
    }
    .resource(resource)
}

/// The key of a workspace's files tree under which its records keep each node, by its id.
pub const FILES_TREE_NODES: &str = "nodes";

/// The key of a tree's own record naming each chunk that keeps nodes, by its number.
pub const FILES_TREE_CHUNKS: &str = "chunks";

/// The key of a tree's own record that answers an older content hash with the re-addressed one a
/// branch's import gave it, by the older hash.
pub const FILES_TREE_ALIASES: &str = "file_version_aliases";

/// The field of a node that names the content it shows.
pub const FILES_TREE_HASH: &str = "hash";

/// The workspace's files tree as a node below the workspace: `files › files.tree › <tree
/// record>`, every chunk decided as the document it splits, as a receiver of a change of it
/// names it.
#[must_use]
pub fn tree_node() -> TreePath {
    TreePath::root()
        .app(tilo_app_id::apps::FILE_EXPLORER)
        .kind(crate::FILES_TREE_KIND)
        .resource(published_resource(&crate::person_document_id(
            crate::FILES_TREE_KIND,
        )))
}

/// [`tree_node`] in `workspace`.
#[must_use]
pub fn tree_node_in(workspace: &str) -> TreePath {
    TreePath::workspace(workspace).joined(&tree_node())
}

/// The scope a share of the tree's node `node` is given at in `workspace`: the tree's own node,
/// per item, so a person let into one file reads it and nothing beside it.
#[must_use]
pub fn node_scope(workspace: &str, node: &str) -> TreePath {
    tree_node_in(workspace).item(node)
}

/// Whether `record` is a record of a workspace's files tree: the tree's own record, which holds
/// its root, or one of the chunks it splits into. A record travels as the route names it and as
/// the workspace's store keeps it (`<readers>/files.tree/<record>~<n>`), and both are one tree.
#[must_use]
pub fn is_tree_record(record: &str) -> bool {
    let record = crate::store_content_resource(record)
        .filter(|(kind, _)| *kind == crate::FILES_TREE_KIND)
        .map_or(record, |(_, record)| record);
    published_resource(record) == crate::person_document_id(crate::FILES_TREE_KIND)
}

/// What one change writes in a record of a workspace's files tree, as a receiver reads it off the
/// change itself: every node it writes, each decided at its own item whether or not this record
/// keeps the node (a chunk holds at most its own thousand, and every chunk's nodes are read as one
/// tree); whether it writes the tree itself — a node this record does not keep, or the tree's own
/// structure — which is decided at the tree too; and whether it writes something only a branch's
/// import may write, or something this receiver can neither place nor tie to the node its claim
/// names, which it refuses.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TreeWrite {
    /// Every node the change writes: the ones the tree keeps and the ones it makes.
    pub nodes: BTreeSet<String>,
    /// Whether the change writes the tree itself: a node this record does not keep, or the
    /// tree's own structure.
    pub tree: bool,
    /// Whether the change writes something this receiver refuses.
    pub refuse: bool,
    /// The nodes the change writes other than by deleting their entry: what a chunk a node was
    /// moved out of may no longer take ([`crate::tree_placement`]), where the deletion is the
    /// move's own.
    pub kept: BTreeSet<String>,
    /// The nodes the change places in a chunk other than the one their id names, each with the
    /// chunk: decided where the file's readers are changed, since a placement moves a node into
    /// a chunk sealed to other readers.
    pub placed: BTreeMap<String, u32>,
    /// The chunks the change lists, each with who reads it.
    pub listed: BTreeMap<u32, crate::tree_placement::ChunkReaders>,
    /// Whether the change founds the map of placements.
    pub founds: bool,
}

impl TreeWrite {
    /// The nodes a change is decided at in `workspace`: each node it writes at its own item, and
    /// the tree's record when it writes the tree itself.
    #[must_use]
    pub fn decided_at(&self, workspace: &str) -> Vec<TreePath> {
        self.nodes
            .iter()
            .map(|node| node_scope(workspace, node))
            .chain(self.tree.then(|| tree_node_in(workspace)))
            .collect()
    }

    /// Whether `invoker` may write what the change places in `workspace`: a placement moves a
    /// node to other readers, a chunk listed for a reader set is where such a node goes, and the
    /// map of placements holds them, which only someone who may grant writes
    /// ([`tilo_action_policy::roles::governance::GRANT`]).
    #[must_use]
    pub fn places_as(
        &self,
        workspace: &str,
        invoker: Option<&Acting>,
        allows: &Allows<'_>,
    ) -> bool {
        use tilo_action_policy::roles;
        let places = !self.placed.is_empty()
            || self.founds
            || self.listed.values().any(|readers| readers.set().is_some());
        !places
            || allows(
                invoker,
                &roles::governance_action(workspace, roles::governance::GRANT),
                roles::GOVERNANCE_KIND,
            )
    }
}

/// The refusal of a change of the workspace's files tree, as `document`'s tree names it: one
/// refusal, at the tree's record, naming no node, so a member kept from a file is told what they
/// are told of a file the tree does not hold.
#[must_use]
pub fn tree_refusal(document: &WrittenDocument<'_>) -> ReceiptRefusal {
    ReceiptRefusal::NotGranted {
        node: tree_node_in(document.workspace).to_string(),
        kind: ActionKind::Undoable,
    }
}

/// What each of `changes` writes in `record`, when `record` is a record of a workspace's files
/// tree ([`is_tree_record`]): the nodes it writes, whether it writes the tree itself, and whether
/// it writes something to refuse. Read from the changes' own operations, so it costs what the
/// changes cost and not what the tree holds. `None` for any other record.
#[must_use]
pub fn tree_writes(
    record: &str,
    held: Option<&automerge::Automerge>,
    changes: &[automerge::Change],
    readdresses: bool,
) -> Option<BTreeMap<[u8; 32], TreeWrite>> {
    tree_writes_with(record, held, changes, readdresses, false)
}

/// [`tree_writes`] when re-checking writes this receiver already applied: keeps `held` to resolve
/// the nodes each change touches, without skipping changes already in `held`.
#[must_use]
pub fn tree_writes_rechecked(
    record: &str,
    held: Option<&automerge::Automerge>,
    changes: &[automerge::Change],
    readdresses: bool,
) -> Option<BTreeMap<[u8; 32], TreeWrite>> {
    tree_writes_with(record, held, changes, readdresses, true)
}

fn tree_writes_with(
    record: &str,
    held: Option<&automerge::Automerge>,
    changes: &[automerge::Change],
    readdresses: bool,
    recheck: bool,
) -> Option<BTreeMap<[u8; 32], TreeWrite>> {
    is_tree_record(record).then(|| {
        use automerge::ReadDoc as _;
        // The objects the op's changes make, kept across them: a change writing inside an object
        // an earlier change of the same op made is read back to the node that holds it.
        let mut made = std::collections::HashMap::new();
        let mut writes = BTreeMap::new();
        for taken in changes {
            // A change this receiver already keeps writes nothing new, unless we are re-checking
            // an already-applied write under a new cut.
            let known = !recheck
                && held.is_some_and(|held| held.get_change_by_hash(&taken.hash()).is_some());
            if known {
                writes.insert(taken.hash().0, TreeWrite::default());
                continue;
            }
            let change = taken.decode();
            write_makes(&change, &mut made);
            writes.insert(
                taken.hash().0,
                tree_write(held, &made, taken, &change, readdresses),
            );
        }
        writes
    })
}

/// The objects `change` makes, each with where it puts it, by the id of the op that makes it.
fn write_makes(
    change: &automerge::legacy::Change,
    made: &mut std::collections::HashMap<
        automerge::legacy::OpId,
        (automerge::legacy::ObjectId, automerge::legacy::Key),
    >,
) {
    use automerge::legacy::OpType;
    for (op, counter) in change.operations.iter().zip(change.start_op.get()..) {
        if let OpType::Make(_) = op.action {
            made.insert(
                automerge::legacy::OpId(counter, change.actor_id.clone()),
                (op.obj.clone(), op.key.clone()),
            );
        }
    }
}

/// The tree nodes `change` writes, whether it writes the tree itself, and whether it writes
/// something to refuse.
fn tree_write(
    held: Option<&automerge::Automerge>,
    made: &std::collections::HashMap<
        automerge::legacy::OpId,
        (automerge::legacy::ObjectId, automerge::legacy::Key),
    >,
    taken: &automerge::Change,
    change: &automerge::legacy::Change,
    readdresses: bool,
) -> TreeWrite {
    use automerge::legacy::Key;
    let mut write = TreeWrite::default();
    for op in &change.operations {
        match key_path(held, made, &op.obj).as_deref() {
            // The record's own keys: its nodes, the chunks it lists, the hashes it re-addressed.
            Some([]) => match &op.key {
                Key::Map(key) if key == FILES_TREE_NODES => write.anywhere(held),
                Key::Map(key) if key == FILES_TREE_CHUNKS => write.listing(held),
                Key::Map(key) if key == crate::tree_placement::FILES_TREE_PLACEMENTS => {
                    write.placements(op);
                }
                Key::Map(key) if key == FILES_TREE_ALIASES => {
                    write.aliases(held, None, None, readdresses);
                }
                _ => write.tree = true,
            },
            // The op writes the node the map of nodes keeps at its own key, or a field of a node
            // it is already inside.
            Some([key]) if key.as_str() == FILES_TREE_NODES => match &op.key {
                Key::Map(node) => {
                    if !matches!(op.action, automerge::legacy::OpType::Delete) {
                        write.kept.insert(node.to_string());
                    }
                    write.node(held, node.to_string());
                }
                Key::Seq(_) => write.anywhere(held),
            },
            Some([key, node, ..]) if key.as_str() == FILES_TREE_NODES => {
                write.kept.insert(node.clone());
                write.node(held, node.clone());
            }
            // An entry of the list of chunks, of the placements, or of the re-addressed hashes.
            Some([key]) if key.as_str() == FILES_TREE_CHUNKS => {
                write.chunk(held, &op.key, &op.action);
            }
            Some([key]) if key.as_str() == crate::tree_placement::FILES_TREE_PLACEMENTS => {
                write.placement(&op.key, &op.action);
            }
            Some([key]) if key.as_str() == FILES_TREE_ALIASES => {
                write.aliases(held, Some(taken), Some(&op.key), readdresses);
            }
            // The tree's own structure, and a write this receiver cannot place.
            Some(_) => write.tree = true,
            None => write.unplaced(held, taken),
        }
    }
    write
}

impl TreeWrite {
    /// Note a write this receiver cannot place, or into the map of nodes itself: it may reach
    /// every node the record keeps, so it is decided at each of them and at the tree.
    fn anywhere(&mut self, held: Option<&automerge::Automerge>) {
        let nodes = held_nodes(held);
        self.kept.extend(nodes.iter().cloned());
        self.nodes.extend(nodes);
        self.tree = true;
    }

    /// Note that `change` writes `node`: at its own item, and — a node this record does not keep,
    /// which may be a node another chunk keeps or a node the change makes — at the tree too.
    fn node(&mut self, held: Option<&automerge::Automerge>, node: String) {
        if !holds(held, &node) {
            self.tree = true;
        }
        self.nodes.insert(node);
    }

    /// Note a write into the map of nodes itself, which `anywhere` covers, or one this receiver
    /// cannot place: with the record held, every node it keeps; with nothing held, the node the
    /// change names, or a refusal when it names none. A write that cannot be placed is never
    /// decided at the tree alone, which would let it reach any node.
    fn unplaced(&mut self, held: Option<&automerge::Automerge>, change: &automerge::Change) {
        if held.is_some() {
            self.anywhere(held);
        } else if let Some(node) = claimed_node(change) {
            self.nodes.insert(node);
        } else {
            self.refuse = true;
        }
    }

    /// Note a write of the list of chunks itself: a listing made is the tree's, and one the
    /// record already keeps is replaced or deleted by nothing a build does, so it is refused —
    /// unlisting a chunk would take the nodes it keeps away from every device that rebuilds the
    /// tree from the list.
    fn listing(&mut self, held: Option<&automerge::Automerge>) {
        if chunks_map(held).is_some() {
            self.refuse = true;
        } else {
            self.tree = true;
        }
    }

    /// Note a write of an entry of the list of chunks: a chunk listed is the tree's, one unlisted
    /// is refused, and so is one listed again under other readers than the record keeps for it
    /// — who reads a chunk is fixed when it is listed, as what is sealed to them is.
    fn chunk(
        &mut self,
        held: Option<&automerge::Automerge>,
        key: &automerge::legacy::Key,
        action: &automerge::legacy::OpType,
    ) {
        use crate::tree_placement::ChunkReaders;
        let automerge::legacy::OpType::Put(value) = action else {
            self.refuse = true;
            return;
        };
        let Ok(chunk) = key_number(key) else {
            self.refuse = true;
            return;
        };
        let readers =
            ChunkReaders::of(&automerge::Value::Scalar(std::borrow::Cow::Borrowed(value)));
        let kept = held.map_or(ChunkReaders::Unlisted, |held| {
            crate::tree_placement::chunk_readers(held, chunk)
        });
        if !crate::tree_placement::listable(chunk, &readers)
            || !(kept == ChunkReaders::Unlisted || kept == readers)
        {
            self.refuse = true;
        } else {
            self.tree = true;
            self.listed.insert(chunk, readers);
        }
    }

    /// Note a write of the map of placements itself: founding it as a map is the tree's, and
    /// anything else is refused — replacing or deleting the one the record keeps would move every
    /// node it places back, and a value that is no map would leave no place for a placement. A
    /// map founded beside the one kept, by a device that did not have it yet, replaces nothing:
    /// both are read.
    fn placements(&mut self, op: &automerge::legacy::Op) {
        let founds = matches!(
            op.action,
            automerge::legacy::OpType::Make(automerge::ObjType::Map)
        ) && op.pred.is_empty();
        if founds {
            self.tree = true;
            self.founds = true;
        } else {
            self.refuse = true;
        }
    }

    /// Note a write of a placement: putting one moves the node, and deleting one is refused —
    /// a node moves on by a placement in another chunk, never by losing the one it has.
    fn placement(&mut self, key: &automerge::legacy::Key, action: &automerge::legacy::OpType) {
        let chunk = match action {
            automerge::legacy::OpType::Put(value) => crate::tree_placement::chunk_number(
                &automerge::Value::Scalar(std::borrow::Cow::Borrowed(value)),
            ),
            _ => None,
        };
        match (key, chunk) {
            (automerge::legacy::Key::Map(node), Some(chunk)) => {
                self.tree = true;
                self.placed.insert(node.to_string(), chunk);
            }
            _ => self.refuse = true,
        }
    }

    /// Note a write of the aliases, as the map itself or as one of its entries: refused once the
    /// record has anything, for a change that does not name a branch's import, and unless the
    /// write `readdresses`: a whole record from one who checkpoints the tree, or the import the
    /// governance names.
    fn aliases(
        &mut self,
        held: Option<&automerge::Automerge>,
        change: Option<&automerge::Change>,
        key: Option<&automerge::legacy::Key>,
        readdresses: bool,
    ) {
        // A record's aliases answer older content hashes, and the nodes that show them live in
        // the tree's chunks, never in the record that writes one: nothing here can be decided at
        // a node. What is decided is that a branch's copied record arrives founded, so only a
        // record with nothing yet may carry aliases, and only the change that names the import
        // may write them. A stamp is the writer's own word, which is why nothing kept is
        // accepted at all.
        let kept = held.is_some_and(|held| !held.get_heads().is_empty());
        let entry = key.is_none_or(|key| matches!(key, automerge::legacy::Key::Map(_)));
        let import = change.is_none_or(is_migration);
        // A route held empty is no founding of a whole record: an alias arriving in one change
        // of a record sent in pieces is refused, whatever the route's heads say, and so is one a
        // member sends whole: the stamp is the writer's word, the sender's standing is not.
        if kept || !entry || !import || !readdresses {
            self.refuse = true;
        } else {
            self.tree = true;
        }
    }
}

/// The chunk an entry of the list of chunks names by its key, in decimal.
fn key_number(key: &automerge::legacy::Key) -> Result<u32, ()> {
    match key {
        automerge::legacy::Key::Map(key)
            if !key.is_empty()
                && key.bytes().all(|byte| byte.is_ascii_digit())
                && !(key.len() > 1 && key.starts_with('0')) =>
        {
            key.parse().map_err(|_| ())
        }
        _ => Err(()),
    }
}

/// Whether `change` is the framework's own storage migration, the change a branch's import
/// re-addresses content under.
fn is_migration(change: &automerge::Change) -> bool {
    change
        .message()
        .and_then(crate::Stamp::read)
        .is_some_and(|(label, _)| matches!(label, Label::Framework(FrameworkChange::Migrate)))
}

/// The node a change's own entry names, when it names one: the item a file action names, or the
/// item a field edit runs through.
fn claimed_node(change: &automerge::Change) -> Option<String> {
    let context = tilo_actions::ActionContext::from_change_message(change.message()?)?;
    let action = ClaimedAction::of(&context).ok()?;
    action
        .members()
        .into_iter()
        .find_map(|member| match member {
            ClaimedAction::Verb {
                item: Some(item), ..
            } => Some(item.clone()),
            ClaimedAction::Edit { path, .. } => path.iter().find_map(|step| match step {
                PathStep::Item(id) | PathStep::Key(id) => Some(id.clone()),
                PathStep::Field(_) | PathStep::Cell(..) => None,
            }),
            _ => None,
        })
}

/// The map of chunks the record `held` keeps, when it keeps one.
fn chunks_map(held: Option<&automerge::Automerge>) -> Option<automerge::ObjId> {
    use automerge::ReadDoc as _;
    let held = held?;
    let (value, at) = held
        .get(automerge::ROOT, FILES_TREE_CHUNKS)
        .ok()
        .flatten()?;
    matches!(value, automerge::Value::Object(automerge::ObjType::Map)).then_some(at)
}

/// Every node the record `held` keeps.
fn held_nodes(held: Option<&automerge::Automerge>) -> BTreeSet<String> {
    use automerge::ReadDoc as _;
    let Some(held) = held else {
        return BTreeSet::new();
    };
    nodes_maps(held)
        .into_iter()
        .flat_map(|map| held.keys(&map).collect::<Vec<_>>())
        .collect()
}

/// Whether the record `held` keeps `node`, in any of the maps of nodes it keeps.
fn holds(held: Option<&automerge::Automerge>, node: &str) -> bool {
    use automerge::ReadDoc as _;
    let Some(held) = held else {
        return false;
    };
    nodes_maps(held)
        .into_iter()
        .any(|map| held.get(&map, node).is_ok_and(|held| held.is_some()))
}

/// Every map of nodes the record `held` keeps, a conflict between two of them included.
fn nodes_maps(held: &automerge::Automerge) -> Vec<automerge::ObjId> {
    use automerge::ReadDoc as _;
    held.get_all(automerge::ROOT, FILES_TREE_NODES)
        .unwrap_or_default()
        .into_iter()
        .filter(|(value, _)| matches!(value, automerge::Value::Object(automerge::ObjType::Map)))
        .map(|(_, map)| map)
        .collect()
}

/// The map keys from the root of `held` down to `obj`, following the objects `made` puts in place
/// too, or `None` when the way runs through a sequence or an object that is not here.
fn key_path(
    held: Option<&automerge::Automerge>,
    made: &std::collections::HashMap<
        automerge::legacy::OpId,
        (automerge::legacy::ObjectId, automerge::legacy::Key),
    >,
    obj: &automerge::legacy::ObjectId,
) -> Option<Vec<String>> {
    use automerge::ReadDoc as _;
    use automerge::legacy::{Key, ObjectId};
    let mut keys = Vec::new();
    let mut at = obj.clone();
    loop {
        match &at {
            ObjectId::Root => break,
            ObjectId::Id(id) => {
                if let Some((parent, key)) = made.get(id) {
                    let Key::Map(key) = key else {
                        return None;
                    };
                    keys.push(key.to_string());
                    at = parent.clone();
                    continue;
                }
                let held = held?;
                let object = held.import_obj(&id.to_string()).ok()?;
                // Only an object has a place to walk up from: an op's id that made a value has
                // none, and asking is what keeps a crafted id from stopping the receiver.
                held.object_type(&object).ok()?;
                for parent in held.parents(&object).ok()? {
                    let automerge::Prop::Map(key) = parent.prop else {
                        return None;
                    };
                    keys.push(key);
                }
                break;
            }
        }
    }
    keys.reverse();
    Some(keys)
}

/// The moderation nodes `action`, a change's claim on the record at `record` ([`written_node`]),
/// edits: one for each field edit of it whose path runs through a
/// [`tilo_action_policy::roles::MODERATION_FIELD`] (renaming a strip of a shared desktop someone
/// else made, say). Acting on what others made is moderation wherever an app keeps it, so such an
/// edit is decided there as well as at the record, which the Moderator and Owner roles allow
/// and an Editor's denies, from the claim alone: a host that cannot read the change decides it
/// as every device that opens it does.
#[must_use]
pub fn moderated_nodes(record: &TreePath, action: &ClaimedAction) -> Vec<TreePath> {
    let moderated = |path: &[PathStep]| {
        path.iter().any(|step| {
            matches!(step, PathStep::Field(field) if field == tilo_action_policy::roles::MODERATION_FIELD)
        })
    };
    match action {
        ClaimedAction::Edit { path, .. } if moderated(path) => {
            vec![edit_node(record.clone(), path)]
        }
        ClaimedAction::Group(members) => members
            .iter()
            .flat_map(|member| moderated_nodes(record, member))
            .collect(),
        _ => Vec::new(),
    }
}

/// Refuse changes whose invoker shows an appearance unless they come from
/// the one bot actor their author device may show other names as
/// (`persona_author`, the bot of a bot device whose installation allows `Personas`), and the appearance is valid as written.
/// The server cannot read a sealed change, so devices run this once they hold
/// the plaintext.
///
/// # Errors
/// [`ReceiptRefusal::Appearance`] for the first change that breaks the rule.
pub fn check_appearances(
    changes: &[automerge::Change],
    persona_author: Option<&tilo_member_types::MemberId>,
) -> Result<(), ReceiptRefusal> {
    for change in changes {
        let Some(invoker) = change
            .message()
            .and_then(tilo_actions::ActionContext::from_change_message)
            .and_then(|context| context.invoker)
        else {
            continue;
        };
        let Some(appearance) = &invoker.appearance else {
            continue;
        };
        let actor = invoker.acting.by.clone();
        if !invoker.acting.is_bot() || persona_author != invoker.acting.member_id() {
            return Err(ReceiptRefusal::Appearance {
                actor,
                reason: "its author is not a bot allowed to post under other names".into(),
            });
        }
        appearance
            .validate()
            .map_err(|error| ReceiptRefusal::Appearance {
                actor: actor.clone(),
                reason: error.to_string(),
            })?;
    }
    Ok(())
}

/// The invoker a continuation names must be its gesture's first entry's:
/// the writer's last whole entry before it, among `changes` or in `held`, the
/// document as the receiver holds it ([`first_entry`]). With `holds` (the
/// receiver holds the document) a continuation whose first entry is found
/// nowhere is refused; without, it is left to the receivers that hold it.
///
/// # Errors
/// [`ReceiptRefusal::NoFirstEntry`] or [`ReceiptRefusal::Misclaimed`].
pub fn check_continuations(
    changes: &[automerge::Change],
    held: Option<&automerge::Automerge>,
    holds: bool,
) -> Result<(), ReceiptRefusal> {
    for change in changes {
        let Some(message) = change
            .message()
            .filter(|message| Label::of(message) == Some(Label::Continuation))
        else {
            continue;
        };
        let Some(first) = first_entry(change, changes, held) else {
            if holds {
                return Err(ReceiptRefusal::NoFirstEntry);
            }
            continue;
        };
        let named = tilo_actions::context::ContinuedAction::invoker_of_message(message);
        if named != first.invoker.map(|invoker| invoker.acting) {
            return Err(ReceiptRefusal::Misclaimed("a continued gesture".into()));
        }
    }
    Ok(())
}

/// How many of its writer's changes back a continuation's first entry may be,
/// as the executor reads it.
const MAX_CONTINUATIONS: u64 = 256;

/// The whole entry the continuation `change` continues: its writer's last
/// whole entry before it, among `changes` or in `held`; `None` when it is in
/// neither, or more than [`MAX_CONTINUATIONS`] back.
fn first_entry(
    change: &automerge::Change,
    changes: &[automerge::Change],
    held: Option<&automerge::Automerge>,
) -> Option<tilo_actions::ActionContext> {
    let actor = change.actor_id();
    for back in 1..=MAX_CONTINUATIONS {
        let seq = change.seq().checked_sub(back)?;
        let message = if let Some(earlier) = changes
            .iter()
            .find(|earlier| earlier.actor_id() == actor && earlier.seq() == seq)
        {
            earlier.message().map(str::to_owned)
        } else {
            let held = held?;
            let hash = held.hash_of_actor_seq(actor, seq)?;
            held.get_change_meta_by_hash(&hash)?
                .message
                .map(|message| message.to_string())
        }?;
        if let Some(entry) = tilo_actions::ActionContext::from_change_message(&message) {
            return Some(entry);
        }
        if Label::of(&message) != Some(Label::Continuation) {
            return None;
        }
    }
    None
}

/// Finds the app surface of a resource kind (the app's own resource for
/// `None`), or `None` while it is not here.
pub type SurfaceFor<'a> = dyn Fn(Option<&str>) -> Option<std::sync::Arc<dyn ReceiptSurface>> + 'a;

/// Decide `claims`, each against the resource of the app's surface it is
/// decided against ([`by_kind`]), as a receiver that reads none of their
/// changes does: a server deciding a sealed op, or its author checking what
/// it is about to send. `surface_for` finds the surface of a resource kind
/// (the app's own resource for `None`); one that is not here holds the op.
/// `replay` for a write admitted when it was made (see `collab_admission::decide_op_replayed`).
///
/// # Errors
/// The first [`ReceiptRefusal`] of any claim.
pub fn check_claims_by_kind(
    claims: &[ChangeClaim],
    document: &WrittenDocument<'_>,
    kind: Option<&str>,
    replay: bool,
    surface_for: &SurfaceFor<'_>,
    allows: &Allows<'_>,
) -> Result<Receipt, ReceiptRefusal> {
    check_claimed_changes(claims, None)?;
    check_store_kinds(claims, document, replay)?;
    // A change of a store's content document that names no kind is of the one resource the
    // document's id names.
    let content = crate::claim::store_content_kind(document.document);
    let kind = kind.or(content);
    let surface_for = |named: Option<&str>| surface_for(named.or(content));
    let surface_for: &SurfaceFor<'_> = &surface_for;
    // What each change may write, before it is split by kind: a change over records of two
    // kinds writes what the surface of each of them lets it. A claim that names no kind is
    // measured by the kind [`by_kind`] decides it under, never by the document id's alone.
    let fallback = kind
        .map(str::to_owned)
        .or_else(|| claimed_kind(claims).map(str::to_owned));
    let mut allowed: BTreeMap<[u8; 32], Vec<UnitPath>> = BTreeMap::new();
    for claim in claims {
        allowed.insert(
            claim.change,
            claim_units(claim, fallback.as_deref(), surface_for),
        );
    }
    let groups = by_kind(kind, claims.to_vec());
    // Every group's surface, before any claim is decided: a change over records of two kinds is
    // decided by each, and one whose surface is not here holds the whole op.
    let mut resolved = Vec::with_capacity(groups.len());
    for (group_kind, group) in groups {
        let Some(surface) = surface_for(group_kind.as_deref()) else {
            return Ok(Receipt::Hold);
        };
        resolved.push((group, surface));
    }
    for (group, surface) in resolved {
        for claim in group {
            let units = allowed.get(&claim.change).cloned().unwrap_or_default();
            let writable = AllowedUnits {
                of: &*surface,
                units: &units,
            };
            check_claims(
                std::slice::from_ref(&claim),
                document,
                None,
                None,
                None,
                Some(&writable),
                allows,
            )?;
        }
    }
    Ok(Receipt::Admit)
}

/// Refuse `claim`'s action of `kind` unless its author is granted it: at each node the workspace's
/// files tree decides it at when the change's writes are read ([`tree_allows`]), and otherwise
/// at the node `claim_node` names. A change of the tree is decided at the nodes it writes, never
/// at the file it names, and is refused in the tree's own words ([`tree_refusal`]), so the
/// refusal says nothing about the file it names.
fn claim_allowed(
    (nodes, claim): (Option<WrittenNodes<'_>>, &ChangeClaim),
    (app, document): (&str, &WrittenDocument<'_>),
    (surface, member): (&dyn ReceiptSurface, &ClaimedAction),
    kind: ActionKind,
    allows: &Allows<'_>,
) -> Result<(), ReceiptRefusal> {
    if let Some(nodes) = nodes {
        return tree_allows(
            &nodes(&claim.change),
            document,
            claim.invoker.as_deref(),
            kind,
            allows,
        );
    }
    let node = claim_node(app, document, surface, member);
    if allows(claim.invoker.as_deref(), &node, kind) {
        Ok(())
    } else {
        Err(ReceiptRefusal::NotGranted {
            node: node.to_string(),
            kind,
        })
    }
}

/// Refuse a change of a record of the workspace's files tree that writes a node its author is
/// not granted in `document`, or the tree it may not write: one refusal at the tree's record,
/// naming no node ([`tree_refusal`]), so a member kept from a file learns what they would learn
/// of a file the tree does not hold.
fn tree_allows(
    write: &TreeWrite,
    document: &WrittenDocument<'_>,
    invoker: Option<&Acting>,
    kind: ActionKind,
    allows: &Allows<'_>,
) -> Result<(), ReceiptRefusal> {
    // A write only a branch's import may make, or one this receiver cannot place, is refused,
    // and so is a placement by someone who may not change who reads the file.
    if write.refuse || !write.places_as(document.workspace, invoker, allows) {
        return Err(tree_refusal(document));
    }
    // A node is decided as undoing the file, whatever the claim's action resolves to, and as
    // that action too when it says more.
    let granted = write
        .decided_at(document.workspace)
        .into_iter()
        .all(|node| {
            std::iter::once(ActionKind::Undoable)
                .chain((kind != ActionKind::Undoable).then_some(kind))
                .all(|kind| allows(invoker, &node, kind))
        });
    if granted {
        return Ok(());
    }
    Err(tree_refusal(document))
}

/// `surface` as `claim` is decided against, writing what the surfaces of every kind the claim
/// names may write: a change over records of two kinds may write what each of them lets it.
struct AllowedUnits<'a> {
    of: &'a dyn ReceiptSurface,
    units: &'a [UnitPath],
}

impl ReceiptSurface for AllowedUnits<'_> {
    fn kind(&self) -> &str {
        self.of.kind()
    }
    fn verb(&self, action: &str) -> Option<(ActionKind, Option<String>)> {
        self.of.verb(action)
    }
    fn produced_by(&self, action: &str) -> bool {
        self.of.produced_by(action)
    }
    fn parent_action(&self, action: &str) -> Option<(ActionKind, &str)> {
        self.of.parent_action(action)
    }
    fn editable(&self, path: &[PathStep]) -> bool {
        self.of.editable(path)
    }
    fn names_field(&self, path: &[PathStep]) -> bool {
        self.of.names_field(path)
    }
    fn footprint(&self, _: &ClaimedAction) -> Vec<UnitPath> {
        self.units.to_vec()
    }
    fn outboxes(&self) -> Vec<UnitPath> {
        self.of.outboxes()
    }
    fn units(&self) -> Vec<Vec<String>> {
        self.of.units()
    }
}

/// What `claim` may write across the surfaces of every kind it names ([`per_kind`]): one for a
/// claim of one kind, each of a group of them; a claim naming no kind is measured by `kind`.
fn claim_units(
    claim: &ChangeClaim,
    kind: Option<&str>,
    surface_for: &SurfaceFor<'_>,
) -> Vec<UnitPath> {
    let mut units: Vec<UnitPath> = Vec::new();
    for piece in per_kind(claim.clone()) {
        let named = claimed_kind(std::slice::from_ref(&piece)).or(kind);
        let Some(surface) = surface_for(named) else {
            continue;
        };
        for unit in surface.footprint(&piece.action) {
            if !units.contains(&unit) {
                units.push(unit);
            }
        }
    }
    units
}

/// Refuse claims that do not name exactly the op's changes: a change with
/// no claim, a claim naming no change (`changes`, when the receiver read
/// them), or one change claimed twice.
///
/// # Errors
/// [`ReceiptRefusal::Unclaimed`].
pub fn check_claimed_changes(
    claims: &[ChangeClaim],
    changes: Option<&[[u8; 32]]>,
) -> Result<(), ReceiptRefusal> {
    let claimed: BTreeSet<&[u8; 32]> = claims.iter().map(|claim| &claim.change).collect();
    if claimed.len() != claims.len()
        || changes.is_some_and(|changes| {
            changes.len() != claims.len() || changes.iter().any(|hash| !claimed.contains(hash))
        })
    {
        return Err(ReceiptRefusal::Unclaimed);
    }
    Ok(())
}

/// `claims` grouped by the resource kind of the app's surface each is decided
/// against, in the order they come: the kind its own action names, as a record
/// that holds resources of several kinds (a tilolang app's record, whose
/// tasks and projects each have their own actions) carries them. A claim that
/// names no kind (a record's creation, an undo) goes with `kind`, the record's
/// own, else with the first kind the op names.
pub fn by_kind(
    kind: Option<&str>,
    claims: Vec<ChangeClaim>,
) -> Vec<(Option<String>, Vec<ChangeClaim>)> {
    let fallback = kind
        .map(str::to_owned)
        .or_else(|| claimed_kind(&claims).map(str::to_owned));
    let mut groups: Vec<(Option<String>, Vec<ChangeClaim>)> = Vec::new();
    for claim in claims.into_iter().flat_map(per_kind) {
        let own = claimed_kind(std::slice::from_ref(&claim))
            .map(str::to_owned)
            .or_else(|| fallback.clone());
        match groups.iter_mut().find(|(group, _)| *group == own) {
            Some((_, members)) => members.push(claim),
            None => groups.push((own, vec![claim])),
        }
    }
    if groups.is_empty() {
        // An op of no change is decided as it was: against the record's resource.
        groups.push((fallback, Vec::new()));
    }
    groups
}

/// `claims` as a receiver that holds no copy of the record to read their
/// changes against (an envelope validator) decides them: it cannot tell
/// what they wrote, so it decides their grants, each change taken as
/// writing what its action may, and a receiver holding the record decides
/// their units. Nor can it tell what they queued: its outboxes are left to
/// that receiver too, which judges a change by what it queued there.
/// `unread` is the surface when the receiver did not read them; the claims
/// stay as read otherwise.
#[must_use]
pub fn unread_claims(
    unread: Option<&dyn ReceiptSurface>,
    claims: Vec<ChangeClaim>,
) -> Vec<ChangeClaim> {
    let Some(surface) = unread else {
        return claims;
    };
    let outboxes = surface.outboxes();
    claims
        .into_iter()
        .map(|claim| ChangeClaim {
            units: surface
                .footprint(&claim.action)
                .into_iter()
                .filter(|unit| {
                    !outboxes
                        .iter()
                        .any(|outbox| crate::surface::covers(outbox, unit))
                })
                .collect(),
            ..claim
        })
        .collect()
}

/// `claim` as one claim for each resource kind its members name, each with the members of that
/// kind and those that name none: a change over records of two kinds is decided against the
/// surface of each.
fn per_kind(claim: ChangeClaim) -> Vec<ChangeClaim> {
    let kind_of = |action: &ClaimedAction| match action {
        ClaimedAction::Verb { action, .. } if !action.kind.is_empty() => Some(action.kind.clone()),
        ClaimedAction::Edit { kind, .. } if !kind.is_empty() => Some(kind.clone()),
        _ => None,
    };
    let ClaimedAction::Group(members) = &claim.action else {
        return vec![claim];
    };
    let kinds: BTreeSet<String> = members.iter().filter_map(kind_of).collect();
    if kinds.len() < 2 {
        return vec![claim];
    }
    kinds
        .into_iter()
        .map(|kind| ChangeClaim {
            action: ClaimedAction::Group(
                members
                    .iter()
                    .filter(|member| kind_of(member).is_none_or(|own| own == kind))
                    .cloned()
                    .collect(),
            ),
            ..claim.clone()
        })
        .collect()
}

/// Refuse a change to a resource store's document of resources that claims no kind of the
/// records it writes: the document has no kind of its own to decide it against, so a claim naming
/// none cannot be resolved without guessing. A content document's id names the kind of the one
/// resource it holds ([`crate::claim::store_content_kind`]), and a change of it that names none
/// (its derived founding, a device's own edit of the record) is decided against that kind.
/// `replay` for a write admitted before changes claimed their kinds, which is decided as it was
/// admitted (`collab_admission::decide_op_replayed`).
///
/// # Errors
/// [`ReceiptRefusal::Misclaimed`].
pub fn check_store_kinds(
    claims: &[ChangeClaim],
    document: &WrittenDocument<'_>,
    replay: bool,
) -> Result<(), ReceiptRefusal> {
    if replay
        || !crate::is_store_document(document.document)
        || crate::claim::store_content_kind(document.document).is_some()
    {
        return Ok(());
    }
    if claims
        .iter()
        .any(|claim| claimed_kind(std::slice::from_ref(claim)).is_none())
    {
        return Err(ReceiptRefusal::Misclaimed(
            "a change to a store's document claims no kind of the records it writes".into(),
        ));
    }
    Ok(())
}

/// The resource kind the claims name, for a receiver that does not know the
/// record's: the kind of the first verb or field edit that names one.
fn claimed_kind(claims: &[ChangeClaim]) -> Option<&str> {
    claims
        .iter()
        .flat_map(|claim| claim.action.members())
        .find_map(|action| match action {
            ClaimedAction::Verb { action, .. } if !action.kind.is_empty() => {
                Some(action.kind.as_str())
            }
            ClaimedAction::Edit { kind, .. } if !kind.is_empty() => Some(kind.as_str()),
            _ => None,
        })
}
