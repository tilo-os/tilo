//! A log's state: its resources at a position, derived from its entries.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

use crate::id::{LogId, Position, ResourceId};
use crate::text::Text;
use crate::value::{OrderKey, Value};

/// A resource type: the app that declares it and its name there.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Debug)]
pub struct ResourceType {
    pub app: String,
    pub name: String,
}

impl ResourceType {
    pub fn new(app: &str, name: &str) -> Self {
        Self {
            app: app.to_owned(),
            name: name.to_owned(),
        }
    }
}

/// Where a resource sits.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum Placement {
    /// A log's root: the ids from the workspace's root down to its parent, which is in
    /// another log. Empty for the workspace's root.
    Root { ancestors: Vec<ResourceId> },
    /// A resource inside another of the same log, in one of its children fields.
    Child {
        parent: ResourceId,
        field: String,
        key: OrderKey,
    },
}

/// A field's value.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum Field {
    Value(Value),
    Counter(i64),
    Set(BTreeSet<Value>),
    Text(Text),
}

impl Field {
    pub fn value(&self) -> Option<&Value> {
        match self {
            Self::Value(v) => Some(v),
            _ => None,
        }
    }

    pub fn counter(&self) -> Option<i64> {
        match self {
            Self::Counter(n) => Some(*n),
            _ => None,
        }
    }

    pub fn set(&self) -> Option<&BTreeSet<Value>> {
        match self {
            Self::Set(s) => Some(s),
            _ => None,
        }
    }

    pub fn text(&self) -> Option<&Text> {
        match self {
            Self::Text(t) => Some(t),
            _ => None,
        }
    }
}

/// A resource at a position of its log.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub struct Resource {
    pub id: ResourceId,
    pub resource_type: ResourceType,
    pub placement: Placement,
    pub fields: BTreeMap<String, Field>,
    /// Removed with everything inside it; restoring brings all of it back.
    pub removed: bool,
    /// The position that last changed it.
    pub changed: Position,
}

impl Resource {
    pub fn field(&self, name: &str) -> Option<&Field> {
        self.fields.get(name)
    }

    pub fn value(&self, name: &str) -> Option<&Value> {
        self.fields.get(name).and_then(Field::value)
    }

    pub fn text(&self, name: &str) -> Option<&Text> {
        self.fields.get(name).and_then(Field::text)
    }

    pub fn parent(&self) -> Option<ResourceId> {
        match &self.placement {
            Placement::Child { parent, .. } => Some(*parent),
            Placement::Root { .. } => None,
        }
    }
}

type ChildKey = (ResourceId, String, OrderKey, ResourceId);

/// What a device has of a log: the resources it keeps, at a position.
#[derive(Clone, Debug, Default)]
pub struct LogState {
    pub log: LogId,
    /// The position every kept resource is at.
    pub position: Position,
    /// The highest character lamport seen, so new characters get greater ids.
    pub lamport: u64,
    resources: HashMap<ResourceId, Resource>,
    children: BTreeSet<ChildKey>,
    changed: BTreeSet<(Position, ResourceId)>,
}

impl LogState {
    pub fn new(log: LogId) -> Self {
        Self {
            log,
            ..Self::default()
        }
    }

    pub fn get(&self, id: ResourceId) -> Option<&Resource> {
        self.resources.get(&id)
    }

    pub fn contains(&self, id: ResourceId) -> bool {
        self.resources.contains_key(&id)
    }

    pub fn len(&self) -> usize {
        self.resources.len()
    }

    pub fn is_empty(&self) -> bool {
        self.resources.is_empty()
    }

    pub fn ids(&self) -> impl Iterator<Item = ResourceId> + '_ {
        self.resources.keys().copied()
    }

    pub fn resources(&self) -> impl Iterator<Item = &Resource> {
        self.resources.values()
    }

    /// Replaces or adds a resource, keeping the indexes.
    pub fn put(&mut self, resource: Resource) {
        self.unindex(resource.id);
        if let Placement::Child { parent, field, key } = &resource.placement {
            self.children
                .insert((*parent, field.clone(), key.clone(), resource.id));
        }
        self.changed.insert((resource.changed, resource.id));
        self.lamport = self.lamport.max(text_lamport(&resource));
        self.resources.insert(resource.id, resource);
    }

    /// A resource's fields, to change in place. Fields are not indexed, so this keeps
    /// the indexes; character lamports are the caller's to note.
    pub(crate) fn fields_mut(&mut self, id: ResourceId) -> Option<&mut BTreeMap<String, Field>> {
        self.resources.get_mut(&id).map(|r| &mut r.fields)
    }

    /// Records that a resource changed at `position`, in place.
    pub fn mark_changed(&mut self, id: ResourceId, position: Position) {
        if let Some(r) = self.resources.get_mut(&id) {
            self.changed.remove(&(r.changed, id));
            r.changed = position;
            self.changed.insert((position, id));
        }
    }

    /// Drops a resource from what this device keeps (not a removal: the resource still
    /// exists in the log).
    pub fn forget(&mut self, id: ResourceId) -> Option<Resource> {
        self.unindex(id);
        self.resources.remove(&id)
    }

    fn unindex(&mut self, id: ResourceId) {
        if let Some(old) = self.resources.get(&id) {
            if let Placement::Child { parent, field, key } = &old.placement {
                self.children
                    .remove(&(*parent, field.clone(), key.clone(), id));
            }
            self.changed.remove(&(old.changed, id));
        }
    }

    /// The children of `parent` in `field`, in order, that are not removed, from the
    /// `skip`-th, at most `limit`.
    pub fn children(
        &self,
        parent: ResourceId,
        field: &str,
        skip: usize,
        limit: usize,
    ) -> Vec<ResourceId> {
        let from = (
            parent,
            field.to_owned(),
            OrderKey::default(),
            ResourceId::default(),
        );
        self.children
            .range(from..)
            .take_while(|(p, f, _, _)| *p == parent && f == field)
            .map(|(_, _, _, id)| *id)
            .filter(|id| self.resources.get(id).is_some_and(|r| !r.removed))
            .skip(skip)
            .take(limit)
            .collect()
    }

    /// The siblings just before and after `key` among `parent`'s children in `field`.
    pub fn neighbours(
        &self,
        parent: ResourceId,
        field: &str,
        key: &OrderKey,
    ) -> (Option<OrderKey>, Option<OrderKey>) {
        let at = (parent, field.to_owned(), key.clone(), ResourceId::default());
        let before = self
            .children
            .range(..at.clone())
            .next_back()
            .filter(|(p, f, _, _)| *p == parent && f == field)
            .map(|(_, _, k, _)| k.clone());
        let after = self
            .children
            .range(at..)
            .find(|(p, f, k, _)| *p == parent && f == field && k != key)
            .filter(|(p, f, _, _)| *p == parent && f == field)
            .map(|(_, _, k, _)| k.clone());
        (before, after)
    }

    /// The last key among `parent`'s children in `field`.
    pub fn last_key(&self, parent: ResourceId, field: &str) -> Option<OrderKey> {
        let end = (
            parent,
            format!("{field}\u{0}"),
            OrderKey::default(),
            ResourceId::default(),
        );
        self.children
            .range(..end)
            .next_back()
            .filter(|(p, f, _, _)| *p == parent && f == field)
            .map(|(_, _, k, _)| k.clone())
    }

    /// Kept resources changed after `since`.
    pub fn changed_since(&self, since: Position) -> Vec<ResourceId> {
        self.changed
            .range((since.saturating_add(1), ResourceId::default())..)
            .map(|(_, id)| *id)
            .collect()
    }

    /// Whether `id` or anything above it in this log is removed.
    pub fn is_removed(&self, id: ResourceId) -> bool {
        let mut at = Some(id);
        let mut steps = 0_usize;
        while let Some(cur) = at {
            let Some(resource) = self.resources.get(&cur) else {
                return false;
            };
            if resource.removed {
                return true;
            }
            at = resource.parent();
            steps = steps.saturating_add(1);
            if steps > self.resources.len() {
                return false;
            }
        }
        false
    }

    /// The ids from the workspace's root down to `id`'s parent: its parents in this log,
    /// then its root's ancestors. `None` when a parent in this log is not kept.
    pub fn ancestors(&self, id: ResourceId) -> Option<Vec<ResourceId>> {
        let mut up = Vec::new();
        let mut at = self.resources.get(&id)?;
        loop {
            match &at.placement {
                Placement::Root { ancestors } => {
                    let mut out = ancestors.clone();
                    up.reverse();
                    out.extend(up);
                    return Some(out);
                }
                Placement::Child { parent, .. } => {
                    up.push(*parent);
                    if up.len() > self.resources.len() {
                        return None;
                    }
                    at = self.resources.get(parent)?;
                }
            }
        }
    }

    /// Whether `inner` is `outer` or inside it, within this log.
    pub fn is_within(&self, inner: ResourceId, outer: ResourceId) -> bool {
        let mut at = Some(inner);
        let mut steps = 0_usize;
        while let Some(cur) = at {
            if cur == outer {
                return true;
            }
            at = self.resources.get(&cur).and_then(Resource::parent);
            steps = steps.saturating_add(1);
            if steps > self.resources.len() {
                return true;
            }
        }
        false
    }
}

fn text_lamport(resource: &Resource) -> u64 {
    resource
        .fields
        .values()
        .filter_map(Field::text)
        .map(Text::max_lamport)
        .max()
        .unwrap_or(0)
}
