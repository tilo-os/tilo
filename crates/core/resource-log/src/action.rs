//! Actions and how they apply: built-in field edits, app verbs, and the transaction both
//! write through.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::id::{DeviceKey, Hash, LogId, Position, ResourceId};
use crate::state::{Field, LogState, Placement, Resource, ResourceType};
use crate::text::{CharId, CharSpan, Text};
use crate::value::{OrderKey, Value};

/// A built-in edit. The platform applies these; app code changes resources only through
/// them.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum Edit {
    /// Starts a log with its root. Only the first entry of a log.
    Start {
        resource_type: ResourceType,
        ancestors: Vec<ResourceId>,
        fields: Vec<(String, Field)>,
    },
    /// Makes a child of the target in its children field `field`.
    Create {
        field: String,
        key: OrderKey,
        resource_type: ResourceType,
        fields: Vec<(String, Field)>,
    },
    Set {
        field: String,
        value: Value,
    },
    Add {
        field: String,
        amount: i64,
    },
    Insert {
        field: String,
        value: Value,
    },
    Remove {
        field: String,
        value: Value,
    },
    /// Deletes `delete`, then inserts `text` after `after`.
    Splice {
        field: String,
        after: Option<CharId>,
        text: String,
        delete: Vec<CharSpan>,
    },
    Move {
        parent: ResourceId,
        field: String,
        key: OrderKey,
    },
    Delete,
    Restore,
}

impl Edit {
    /// The action's name for grants: `start`, `move`, `delete`, `restore`, or
    /// `<field>.<edit>`.
    pub fn name(&self) -> String {
        match self {
            Self::Start { .. } => "start".to_owned(),
            Self::Create { field, .. } => format!("{field}.create"),
            Self::Set { field, .. } => format!("{field}.set"),
            Self::Add { field, .. } => format!("{field}.add"),
            Self::Insert { field, .. } => format!("{field}.insert"),
            Self::Remove { field, .. } => format!("{field}.remove"),
            Self::Splice { field, .. } => format!("{field}.splice"),
            Self::Move { .. } => "move".to_owned(),
            Self::Delete => "delete".to_owned(),
            Self::Restore => "restore".to_owned(),
        }
    }

    /// Whether two of these made at the same time give the same result in either order,
    /// so the author's device shows it final at once.
    pub fn combines(&self) -> bool {
        matches!(
            self,
            Self::Add { .. } | Self::Splice { .. } | Self::Create { .. }
        )
    }
}

/// What an entry does.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum Action {
    Edit(Edit),
    /// App code: the verb `name` of `app`, run by the package the body names.
    Verb {
        app: String,
        name: String,
    },
    /// Several actions as one change, each on its own target.
    Group(Vec<(ResourceId, Action)>),
}

impl Action {
    /// Every (target, action name) pair grants are checked for.
    pub fn calls(&self, target: ResourceId) -> Vec<(ResourceId, String)> {
        match self {
            Self::Edit(edit) => {
                let mut out = vec![(target, edit.name())];
                if let Edit::Move { parent, field, .. } = edit {
                    out.push((*parent, format!("{field}.create")));
                }
                out
            }
            Self::Verb { name, .. } => vec![(target, name.clone())],
            Self::Group(calls) => calls.iter().flat_map(|(t, a)| a.calls(*t)).collect(),
        }
    }
}

/// Why an action did not apply.
#[derive(Clone, PartialEq, Eq, Debug, thiserror::Error, Serialize, Deserialize)]
pub enum ApplyError {
    /// Refused, the same way on every device, with the reason its author is told.
    #[error("refused: {0}")]
    Refused(String),
    /// This device does not keep resources the action reads.
    #[error("needs resources this device does not keep")]
    Missing(Vec<ResourceId>),
}

pub fn refuse<T>(reason: impl Into<String>) -> Result<T, ApplyError> {
    Err(ApplyError::Refused(reason.into()))
}

/// A verb being run.
pub struct Verb<'a> {
    pub app: &'a str,
    pub name: &'a str,
    pub package: Option<Hash>,
    pub target: ResourceId,
    pub args: &'a Value,
}

/// Apps' code: their verbs and their types' checks. In Tilo this is each app's model
/// module, run by the device; tests give closures.
pub trait Apps: Send + Sync {
    fn run(&self, tx: &mut Tx<'_>, verb: &Verb<'_>) -> Result<(), ApplyError>;

    /// The type's invariant, run on every resource an action changed.
    fn check(&self, tx: &Tx<'_>, resource: &Resource) -> Result<(), ApplyError> {
        let _ = (tx, resource);
        Ok(())
    }

    /// Whether the type's `check` reads its text fields. When it does not, text splices
    /// from different devices commute, and a device applies another's splices on top of
    /// its own unconfirmed ones instead of taking those back and running them again.
    fn check_reads_text(&self, resource_type: &ResourceType) -> bool {
        let _ = resource_type;
        true
    }
}

/// No app code: only field edits.
pub struct NoApps;

impl Apps for NoApps {
    fn run(&self, _tx: &mut Tx<'_>, verb: &Verb<'_>) -> Result<(), ApplyError> {
        refuse(format!("{}#{} is not installed", verb.app, verb.name))
    }

    fn check_reads_text(&self, _resource_type: &ResourceType) -> bool {
        false
    }
}

/// Who and where an action runs.
#[derive(Clone, Copy, Debug)]
pub struct TxContext {
    pub log: LogId,
    pub position: Position,
    pub device: DeviceKey,
    pub seq: u64,
    pub lamport: u64,
}

/// The changes of one action, applied to the state as it runs and taken back if the
/// action is refused.
pub struct Tx<'a> {
    state: &'a mut LogState,
    ctx: TxContext,
    /// Whether the state holds every resource of the log, so an absent resource does
    /// not exist rather than not being kept.
    complete: bool,
    made: u32,
    next_lamport: u64,
    touched: BTreeSet<ResourceId>,
    /// Resources saved whole this action; changes to them need no other record.
    whole: BTreeSet<ResourceId>,
    saved: Vec<Undo>,
}

/// How to take back one change.
#[derive(Debug)]
pub enum Undo {
    /// The resource as it was, or `None` when it did not exist.
    Whole(ResourceId, Option<Resource>),
    /// A splice into a text field, taken back by its inverse so a long text is never
    /// copied for an edit.
    Splice {
        id: ResourceId,
        field: String,
        inserted: Option<(CharId, u64)>,
        deleted: Vec<CharSpan>,
        /// The field did not exist before the splice.
        new_field: bool,
        changed: Position,
    },
}

impl Undo {
    fn apply(self, state: &mut LogState) {
        match self {
            Self::Whole(_, Some(r)) => state.put(r),
            Self::Whole(id, None) => {
                state.forget(id);
            }
            Self::Splice {
                id,
                field,
                inserted,
                deleted,
                new_field,
                changed,
            } => {
                if let Some(fields) = state.fields_mut(id) {
                    if new_field {
                        fields.remove(&field);
                    } else if let Some(Field::Text(t)) = fields.get_mut(&field) {
                        if let Some((first, len)) = inserted {
                            t.uninsert(first, len);
                        }
                        for span in deleted {
                            t.undelete(span);
                        }
                    }
                }
                state.mark_changed(id, changed);
            }
        }
    }
}

impl<'a> Tx<'a> {
    pub fn new(state: &'a mut LogState, ctx: TxContext, complete: bool) -> Self {
        Self {
            state,
            ctx,
            complete,
            made: 0,
            next_lamport: ctx.lamport,
            touched: BTreeSet::new(),
            whole: BTreeSet::new(),
            saved: Vec::new(),
        }
    }

    pub fn context(&self) -> TxContext {
        self.ctx
    }

    /// A resource, refused when it does not exist.
    pub fn get(&self, id: ResourceId) -> Result<&Resource, ApplyError> {
        match self.state.get(id) {
            Some(r) => Ok(r),
            None if self.complete => refuse(format!("no resource {id:?}")),
            None => Err(ApplyError::Missing(vec![id])),
        }
    }

    /// A resource that is not removed.
    pub fn live(&self, id: ResourceId) -> Result<&Resource, ApplyError> {
        let r = self.get(id)?;
        if self.state.is_removed(id) {
            return refuse(format!("{id:?} is removed"));
        }
        Ok(r)
    }

    /// The children of `parent` in `field`, in order. A device that keeps part of the log
    /// cannot list them.
    pub fn children(&self, parent: ResourceId, field: &str) -> Result<Vec<ResourceId>, ApplyError> {
        if !self.complete {
            return Err(ApplyError::Missing(vec![parent]));
        }
        Ok(self.state.children(parent, field, 0, usize::MAX))
    }

    /// The id the next resource this action makes gets.
    pub fn next_id(&self) -> ResourceId {
        ResourceId::made(self.ctx.log, self.ctx.device, self.ctx.seq, self.made)
    }

    pub fn touched(&self) -> &BTreeSet<ResourceId> {
        &self.touched
    }

    fn save(&mut self, id: ResourceId) {
        self.touched.insert(id);
        if self.whole.insert(id) {
            self.saved
                .push(Undo::Whole(id, self.state.get(id).cloned()));
        }
    }

    fn write(&mut self, resource: Resource) {
        self.save(resource.id);
        self.state.put(resource);
    }

    /// Applies a built-in edit to `target`.
    pub fn edit(&mut self, target: ResourceId, edit: &Edit) -> Result<(), ApplyError> {
        match edit {
            Edit::Start {
                resource_type,
                ancestors,
                fields,
            } => {
                if target != self.ctx.log || !self.state.is_empty() || self.ctx.position > 1 {
                    return refuse("a log starts only once, with its own root");
                }
                self.made = self.made.saturating_add(1);
                self.write(Resource {
                    id: target,
                    resource_type: resource_type.clone(),
                    placement: Placement::Root {
                        ancestors: ancestors.clone(),
                    },
                    fields: fields.iter().cloned().collect(),
                    removed: false,
                    changed: self.ctx.position,
                });
                Ok(())
            }
            Edit::Create {
                field,
                key,
                resource_type,
                fields,
            } => self.create(target, field, key, resource_type, fields),
            Edit::Set { field, value } => self.update(target, |r| {
                match r.fields.get(field) {
                    None | Some(Field::Value(_)) => {}
                    Some(_) => return refuse(format!("{field} is not a value")),
                }
                r.fields.insert(field.clone(), Field::Value(value.clone()));
                Ok(())
            }),
            Edit::Add { field, amount } => self.update(target, |r| {
                let now = match r.fields.get(field) {
                    None => 0,
                    Some(Field::Counter(n)) => *n,
                    Some(_) => return refuse(format!("{field} is not a counter")),
                };
                r.fields
                    .insert(field.clone(), Field::Counter(now.saturating_add(*amount)));
                Ok(())
            }),
            Edit::Insert { field, value } | Edit::Remove { field, value } => {
                let insert = matches!(edit, Edit::Insert { .. });
                self.update(target, |r| {
                    let mut set = match r.fields.remove(field) {
                        None => BTreeSet::new(),
                        Some(Field::Set(s)) => s,
                        Some(other) => {
                            r.fields.insert(field.clone(), other);
                            return refuse(format!("{field} is not a set"));
                        }
                    };
                    if insert {
                        set.insert(value.clone());
                    } else {
                        set.remove(value);
                    }
                    r.fields.insert(field.clone(), Field::Set(set));
                    Ok(())
                })
            }
            Edit::Splice {
                field,
                after,
                text,
                delete,
            } => self.splice(target, field, *after, text, delete),
            Edit::Move { parent, field, key } => self.move_to(target, *parent, field, key),
            Edit::Delete | Edit::Restore => {
                let removed = matches!(edit, Edit::Delete);
                let mut r = self.get(target)?.clone();
                r.removed = removed;
                r.changed = self.ctx.position;
                self.write(r);
                Ok(())
            }
        }
    }

    fn create(
        &mut self,
        parent: ResourceId,
        field: &str,
        key: &OrderKey,
        resource_type: &ResourceType,
        fields: &[(String, Field)],
    ) -> Result<(), ApplyError> {
        self.live(parent)?;
        if !key.is_valid() {
            return refuse("an order key must not be empty or end in zero");
        }
        let id = self.next_id();
        self.made = self.made.saturating_add(1);
        if self.state.contains(id) {
            return refuse("the new resource's id is taken");
        }
        self.save(parent);
        self.write(Resource {
            id,
            resource_type: resource_type.clone(),
            placement: Placement::Child {
                parent,
                field: field.to_owned(),
                key: key.clone(),
            },
            fields: fields.iter().cloned().collect(),
            removed: false,
            changed: self.ctx.position,
        });
        Ok(())
    }

    fn splice(
        &mut self,
        target: ResourceId,
        field: &str,
        after: Option<CharId>,
        text: &str,
        delete: &[CharSpan],
    ) -> Result<(), ApplyError> {
        let first = CharId {
            lamport: self.next_lamport,
            device: self.ctx.device,
        };
        let count = text.chars().count() as u64;
        let changed = self.live(target)?.changed;
        let covered = self.whole.contains(&target);
        let Some(fields) = self.state.fields_mut(target) else {
            return refuse(format!("no resource {target:?}"));
        };
        let new_field = !fields.contains_key(field);
        let Field::Text(t) = fields
            .entry(field.to_owned())
            .or_insert_with(|| Field::Text(Text::default()))
        else {
            return refuse(format!("{field} is not text"));
        };
        // Check the anchor before changing anything, so a refused splice leaves the text.
        if let Some(anchor) = after
            && !t.contains(anchor)
        {
            if new_field {
                fields.remove(field);
            }
            return refuse("the text has no character the edit follows");
        }
        if !text.is_empty() && t.contains(first) {
            return refuse("the edit's characters are already in the text");
        }
        let mut deleted = Vec::new();
        for span in delete {
            deleted.extend(t.delete(*span));
        }
        if t.insert(after, first, text).is_err() {
            // Unreachable after the checks above; take the deletion back to stay whole.
            for span in deleted {
                t.undelete(span);
            }
            return refuse("the text has no character the edit follows");
        }
        self.touched.insert(target);
        if !covered {
            self.saved.push(Undo::Splice {
                id: target,
                field: field.to_owned(),
                inserted: (count > 0).then_some((first, count)),
                deleted,
                new_field,
                changed,
            });
        }
        self.next_lamport = self.next_lamport.saturating_add(count);
        Ok(())
    }

    fn move_to(
        &mut self,
        target: ResourceId,
        parent: ResourceId,
        field: &str,
        key: &OrderKey,
    ) -> Result<(), ApplyError> {
        let old_parent = match &self.live(target)?.placement {
            Placement::Root { .. } => return refuse("a log's root moves through its parent's log"),
            Placement::Child { parent, .. } => *parent,
        };
        self.live(parent)?;
        if !key.is_valid() {
            return refuse("an order key must not be empty or end in zero");
        }
        if self.state.is_within(parent, target) {
            return refuse("a resource cannot move inside itself");
        }
        self.save(old_parent);
        self.save(parent);
        self.update(target, |r| {
            r.placement = Placement::Child {
                parent,
                field: field.to_owned(),
                key: key.clone(),
            };
            Ok(())
        })
    }

    /// Changes one resource that is not removed.
    pub fn update(
        &mut self,
        target: ResourceId,
        change: impl FnOnce(&mut Resource) -> Result<(), ApplyError>,
    ) -> Result<(), ApplyError> {
        let mut r = self.get(target)?.clone();
        if self.state.is_removed(target) {
            return refuse(format!("{target:?} is removed"));
        }
        change(&mut r)?;
        r.changed = self.ctx.position;
        self.write(r);
        Ok(())
    }

    /// Takes back everything this action changed.
    pub fn rollback(self) {
        let Self { state, saved, .. } = self;
        for undo in saved.into_iter().rev() {
            undo.apply(state);
        }
    }

    /// Keeps the changes, with their before images for taking them back later, and the
    /// highest character lamport the action used.
    pub fn commit(self) -> Committed {
        let Self {
            state,
            saved,
            touched,
            next_lamport,
            ctx,
            ..
        } = self;
        for id in &touched {
            state.mark_changed(*id, ctx.position);
        }
        state.lamport = state.lamport.max(next_lamport.saturating_sub(1));
        Committed {
            touched,
            undo: saved,
        }
    }
}

/// What a committed action changed, and how to take it back.
#[derive(Debug, Default)]
pub struct Committed {
    pub touched: BTreeSet<ResourceId>,
    pub undo: Vec<Undo>,
}

impl Committed {
    /// Restores what the action changed.
    pub fn undo(self, state: &mut LogState) {
        for undo in self.undo.into_iter().rev() {
            undo.apply(state);
        }
    }
}

/// Runs an action: edits directly, verbs through the apps, groups in order.
pub fn run(
    tx: &mut Tx<'_>,
    apps: &dyn Apps,
    target: ResourceId,
    action: &Action,
    package: Option<Hash>,
    args: &Value,
) -> Result<(), ApplyError> {
    match action {
        Action::Edit(edit) => tx.edit(target, edit),
        Action::Verb { app, name } => apps.run(
            tx,
            &Verb {
                app,
                name,
                package,
                target,
                args,
            },
        ),
        Action::Group(calls) => {
            for (t, a) in calls {
                run(tx, apps, *t, a, package, args)?;
            }
            Ok(())
        }
    }
}
