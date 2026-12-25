//! Inert discovery index, built only from a normal validated publication.
//! It never retains `ResourceSpec`/`ActionSpec` values or executable callbacks.
use super::effective;
use runtime_collab::ActionDirectoryRow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tilo_actions::{ActionAddress, ActionDescriptor, OperationKind, ResourceSpec};

/// One resource's directory level: its actions' rows, then its children's. An action's row is
/// the one [`ActionDirectorySnapshot::actions`] holds, shared: a directory of thousands of items
/// is built, and let go, with one copy of each action's descriptor, not one per place it is read.
#[derive(Debug, PartialEq, Eq)]
pub struct DirectoryNode {
    pub rows: Vec<Arc<ActionDirectoryRow>>,
    /// How far below a top-level resource the resource is.
    pub depth: usize,
}

/// The directory of one publication: its top level, each resource's level,
/// and each action's row by address, in the tree order the publication
/// declares them.
#[derive(Default, Debug)]
pub struct ActionDirectorySnapshot {
    // Estimated once, when a pin for local input first needs it: every
    // publication builds a snapshot, and most are never pinned (an agent's
    // reads, a sync, a save), while the estimate serializes every action.
    // An input pins right after the publication that built its snapshot, so
    // computing it there costs that input what building it did before.
    retained_bytes: std::cell::OnceCell<usize>,
    /// Digest of the invocations the published actions encode, when every
    /// one of them is covered; see `effective`.
    pub effective_invocations: Option<[u8; 32]>,
    pub roots: Vec<Arc<ActionDirectoryRow>>,
    pub nodes: HashMap<String, DirectoryNode>,
    pub actions: HashMap<ActionAddress, Arc<ActionDirectoryRow>>,
    /// Every action's address, in tree order: what a search walks.
    pub order: Vec<ActionAddress>,
}

impl PartialEq for ActionDirectorySnapshot {
    fn eq(&self, other: &Self) -> bool {
        self.effective_invocations == other.effective_invocations
            && self.roots == other.roots
            && self.nodes == other.nodes
            && self.actions == other.actions
            && self.order == other.order
    }
}
impl Eq for ActionDirectorySnapshot {}

/// The descriptor a directory row carries for an action of the resource the
/// directory names `resource`: the resource's own id, or its alias where that
/// id is shared. Directory pages have never carried a resource view: the
/// broker proves a view's mount and range bindings against the actions on the
/// same page, which a bounded page cannot promise, so views reach the shell
/// through the published surface instead.
#[must_use]
pub fn exported_directory_action(
    descriptor: &ActionDescriptor,
    resource: &str,
) -> runtime_collab::ActionDescriptor {
    let mut exported = descriptor.clone();
    exported.address.resource.clear();
    exported.address.resource.push_str(resource);
    exported.view = None;
    exported
}

/// The own ids more than one resource of `resources` carries, at any depth: a
/// window that shows two components publishing the same resource id (two
/// views of one record, or two records of the same name) publishes each under
/// its own transport alias, and the own id names neither of them.
#[must_use]
fn shared_names(resources: &[ResourceSpec]) -> HashSet<String> {
    fn visit<'a>(
        resources: &'a [ResourceSpec],
        seen: &mut HashMap<&'a str, &'a str>,
        shared: &mut HashSet<String>,
    ) {
        for resource in resources {
            let name = resource.domain_name();
            match seen.get(name) {
                Some(id) if *id != resource.id.as_str() => {
                    shared.insert(name.to_owned());
                }
                Some(_) => {}
                None => {
                    seen.insert(name, resource.id.as_str());
                }
            }
            visit(&resource.children, seen, shared);
        }
    }
    let mut shared = HashSet::new();
    visit(resources, &mut HashMap::new(), &mut shared);
    shared
}

/// The name a directory offers `resource` at: its own id, not the transport
/// alias a window published it under, so a caller addresses what it finds as
/// the app and the broker do; but the alias where another resource of the
/// same publication carries the same own id (`shared`, [`shared_names`]),
/// since the own id then names more than one, and the broker resolves it to
/// none of them.
#[must_use]
fn directory_name<'r>(shared: &HashSet<String>, resource: &'r ResourceSpec) -> &'r str {
    let name = resource.domain_name();
    if shared.contains(name) {
        resource.id.as_str()
    } else {
        name
    }
}

type Address<'a> = (&'a str, &'a str);

struct Builder<'a, F> {
    effective: effective::Builder,
    snapshot: ActionDirectorySnapshot,
    descriptors: &'a [ActionDescriptor],
    /// Each descriptor by the address it was published at.
    by_address: HashMap<Address<'a>, usize>,
    /// Each descriptor by its resource's own id: what an explicit
    /// disclosure names, one of several where that id is shared.
    by_own_id: Option<HashMap<Address<'a>, Vec<usize>>>,
    /// [`shared_names`] of the publication.
    shared: HashSet<String>,
    /// Unique ids without aliases, and a first action marking each root in search order.
    distinct: bool,
    offset: usize,
    visibility: F,
}
impl<F: Fn(&ResourceSpec) -> Option<ActionAddress>> Builder<'_, F> {
    fn node(
        &mut self,
        resource: &ResourceSpec,
        parent: &str,
        depth: usize,
    ) -> (Vec<Arc<ActionDirectoryRow>>, Option<usize>) {
        self.effective.resource(resource);
        self.distinct &= resource.id.as_str() == resource.domain_name()
            && (depth != 0 || !resource.actions.is_empty());
        let name = directory_name(&self.shared, resource);
        let start = self.offset;
        let mut actions = Vec::with_capacity(resource.actions.len());
        let mut first_view: Option<usize> = None;
        for action in &resource.actions {
            if let Some(index) = self
                .by_address
                .get(&(resource.id.as_str(), action.id.as_str()))
                .copied()
                && let Some(descriptor) = self.descriptors.get(index)
            {
                if descriptor.kind == OperationKind::View
                    && first_view.is_none_or(|old| {
                        descriptor.contract.disclosure_rank()
                            < self.descriptors[old].contract.disclosure_rank()
                    })
                {
                    // Prefer document disclosure, then another read of the
                    // record, over the first private UI view, as the bounded
                    // provider path does too.
                    first_view = Some(index);
                }
                self.effective.action(name, action);
                let exported = exported_directory_action(descriptor, name);
                let row = Arc::new(ActionDirectoryRow {
                    parent_resource: name.to_owned(),
                    resource: name.to_owned(),
                    resource_kind: descriptor.resource_kind.clone(),
                    resource_label: descriptor.resource_label.clone(),
                    presentation: resource
                        .presentation
                        .clone()
                        .filter(tilo_actions::ResourcePresentation::is_valid),
                    action: Some(descriptor.address.action.clone()),
                    has_children: false,
                    visibility: Some(tilo_actions::remote::RowVisibility {
                        action: descriptor.address.action.clone(),
                        contract: exported.contract.clone(),
                        governing_kind: Some(descriptor.kind),
                    }),
                    descriptor: Some(exported),
                });
                let address = ActionAddress::new(name, &action.id);
                self.snapshot.order.push(address.clone());
                self.snapshot.actions.insert(address, Arc::clone(&row));
                actions.push(row);
            }
            self.offset = self.offset.saturating_add(1);
        }
        let mut children = Vec::new();
        for child in &resource.children {
            let (exposed, view) = self.node(child, name, depth.saturating_add(1));
            first_view = first_view.or(view);
            children.extend(exposed);
        }
        let explicit = (self.visibility)(resource);
        let visible = match explicit {
            // The disclosure names the resource by its own id: the one action of
            // this subtree it names.
            Some(address) => {
                // A publication using only view contracts never needs this second
                // index. Build it on the first explicit disclosure, in survey order.
                let by_own_id = self.by_own_id.get_or_insert_with(|| {
                    let mut index = HashMap::new();
                    for (at, descriptor) in self.descriptors.iter().enumerate() {
                        index
                            .entry((
                                descriptor.domain_resource(),
                                descriptor.address.action.as_str(),
                            ))
                            .or_insert_with(Vec::new)
                            .push(at);
                    }
                    index
                });
                by_own_id
                    .get(&(address.resource.as_str(), address.action.as_str()))
                    .and_then(|indices| {
                        indices
                            .iter()
                            .copied()
                            .find(|index| *index >= start && *index < self.offset)
                    })
            }
            None => first_view,
        };
        let exposed =
            if let Some(descriptor) = visible.and_then(|index| self.descriptors.get(index)) {
                vec![Arc::new(ActionDirectoryRow {
                    parent_resource: parent.to_owned(),
                    resource: name.to_owned(),
                    resource_kind: resource.kind.clone(),
                    resource_label: resource.label.clone(),
                    presentation: resource
                        .presentation
                        .clone()
                        .filter(tilo_actions::ResourcePresentation::is_valid),
                    action: None,
                    descriptor: None,
                    has_children: !actions.is_empty() || !children.is_empty(),
                    visibility: Some(tilo_actions::remote::RowVisibility {
                        action: descriptor.address.action.clone(),
                        contract: descriptor.contract.clone(),
                        governing_kind: Some(descriptor.kind),
                    }),
                })]
            } else {
                // Mutating/effect contracts disclose only their typed actions,
                // never a container label using an invented read policy.
                let mut exposed = actions.clone();
                exposed.extend(children.clone());
                for row in &mut exposed {
                    // Shown at its container's place: a row of its own there.
                    parent.clone_into(&mut Arc::make_mut(row).parent_resource);
                }
                exposed
            };
        actions.extend(children);
        let previous = self.snapshot.nodes.insert(
            name.to_owned(),
            DirectoryNode {
                rows: actions,
                depth,
            },
        );
        self.distinct &= previous.is_none();
        (exposed, first_view)
    }
}

impl ActionDirectorySnapshot {
    /// Merge the very rows a full survey would add, preserving their depth
    /// and their place in search order before the next top-level resource.
    pub(super) fn append(&mut self, prefix: usize, tree: &ResourceSpec, mut extra: Self) -> bool {
        let parent = tree.id.as_str();
        let Some(node) = self.nodes.get(parent) else {
            return false;
        };
        let Some(mut added) = extra.nodes.remove(parent) else {
            return false;
        };
        let actions = tree.actions.len();
        let [root] = extra.roots.as_slice() else {
            return false;
        };
        let Some(children) = node.rows.get(actions..) else {
            return false;
        };
        if node.depth != 0
            || root.action.is_some()
            || !self.roots.contains(root)
            || extra.nodes.keys().any(|name| self.nodes.contains_key(name))
            || node.rows.get(..actions) != added.rows.get(..actions)
            || children.len() != prefix
            || children.iter().any(|row| row.action.is_some())
        {
            return false;
        }
        // Every root has its own actions, followed by its descendants. No
        // earlier address changes, including in a search spanning several roots.
        let Some(start) = self.order.iter().position(|a| a.resource == parent) else {
            return false;
        };
        let end = self
            .order
            .iter()
            .enumerate()
            .skip(start.saturating_add(actions))
            .find(|(_, a)| {
                self.nodes
                    .get(&a.resource)
                    .is_some_and(|node| node.depth == 0)
            })
            .map_or(self.order.len(), |(index, _)| index);
        let Some(node) = self.nodes.get_mut(parent) else {
            return false;
        };
        node.rows.extend(added.rows.drain(actions..));
        self.order.splice(end..end, extra.order.drain(actions..));
        self.actions.extend(
            extra
                .actions
                .into_iter()
                .filter(|(at, _)| at.resource != parent),
        );
        self.nodes.extend(extra.nodes);
        self.retained_bytes.take();
        true
    }

    /// What the snapshot is estimated to hold, estimated the first time it
    /// is asked.
    #[must_use]
    pub fn retained_bytes(&self) -> usize {
        *self
            .retained_bytes
            .get_or_init(|| self.estimate_retained_bytes())
    }

    fn estimate_retained_bytes(&self) -> usize {
        // An action's row is held twice (by its resource's node and by the
        // action index), each a clone of the same descriptor: its wire
        // length is measured once and counted for each.
        fn rows<'a>(
            rows: &'a [Arc<ActionDirectoryRow>],
            measured: &mut HashMap<(&'a str, &'a str), usize>,
        ) -> usize {
            rows.iter().fold(0usize, |bytes, row| {
                let strings = row
                    .parent_resource
                    .capacity()
                    .saturating_add(row.resource.capacity())
                    .saturating_add(row.resource_kind.capacity())
                    .saturating_add(row.resource_label.capacity())
                    .saturating_add(row.action.as_ref().map_or(0, String::capacity));
                // Count into a sink, not a temporary JSON buffer. The typed
                // descriptor, presentation and contract hold their nested
                // Vec/enum/map slots, allocator headers and small owned values
                // beside the row slots and strings counted here; measured
                // against the allocator they take under their wire length, so
                // twice it bounds them. These are cloned wire data, not
                // arbitrary application caches.
                let measure = || {
                    runtime_collab::wire_json_len(&row.descriptor)
                        .saturating_add(runtime_collab::wire_json_len(&row.presentation))
                        .saturating_add(row.visibility.as_ref().map_or(0, |visibility| {
                            visibility
                                .action
                                .capacity()
                                .saturating_add(runtime_collab::wire_json_len(&visibility.contract))
                        }))
                        .saturating_mul(2)
                };
                let nested = match row.action.as_deref() {
                    Some(action) => *measured
                        .entry((row.resource.as_str(), action))
                        .or_insert_with(measure),
                    None => measure(),
                };
                bytes.saturating_add(strings).saturating_add(nested)
            })
        }
        let mut measured = HashMap::new();
        fn row_slots(capacity: usize) -> usize {
            capacity.saturating_mul(std::mem::size_of::<ActionDirectoryRow>())
        }
        // HashMap capacity is usable entries, not buckets. Doubling covers
        // spare buckets/control bytes, including the small-table case.
        let mut bytes = std::mem::size_of::<Self>()
            .saturating_add(64)
            .saturating_add(row_slots(self.roots.capacity()))
            .saturating_add(rows(&self.roots, &mut measured))
            .saturating_add(
                self.nodes
                    .capacity()
                    .saturating_mul(2 * (std::mem::size_of::<(String, DirectoryNode)>() + 16)),
            )
            .saturating_add(self.actions.capacity().saturating_mul(
                2 * (std::mem::size_of::<(ActionAddress, ActionDirectoryRow)>() + 16),
            ));
        for (key, node) in &self.nodes {
            bytes = bytes
                .saturating_add(key.capacity())
                .saturating_add(row_slots(node.rows.capacity()))
                .saturating_add(rows(&node.rows, &mut measured));
        }
        for (address, row) in &self.actions {
            bytes = bytes
                .saturating_add(address.resource.capacity())
                .saturating_add(address.action.capacity())
                .saturating_add(rows(std::slice::from_ref(row), &mut measured));
        }
        for address in &self.order {
            bytes = bytes
                .saturating_add(std::mem::size_of::<ActionAddress>())
                .saturating_add(address.resource.capacity())
                .saturating_add(address.action.capacity());
        }
        bytes
    }

    /// The directory of `resources`, whose actions `descriptors` describe
    /// (the publication's [`tilo_actions::api::survey`]). A resource is
    /// disclosed through the action `visibility` names for it, or else its
    /// first view, preferring one that reads the document, then another read
    /// of the record ([`tilo_actions::ActionContract::disclosure_rank`]); one
    /// disclosed by neither is flattened into its actions and children.
    #[must_use]
    pub fn build(
        resources: &[ResourceSpec],
        descriptors: &[ActionDescriptor],
        visibility: impl Fn(&ResourceSpec) -> Option<ActionAddress>,
    ) -> Self {
        Self::surveyed(resources, descriptors, visibility).0
    }

    /// Build the snapshot and note whether its ids let a publisher extend
    /// one root without having to rename or move other resources.
    pub(super) fn surveyed(
        resources: &[ResourceSpec],
        descriptors: &[ActionDescriptor],
        visibility: impl Fn(&ResourceSpec) -> Option<ActionAddress>,
    ) -> (Self, bool) {
        let mut builder = Builder {
            effective: effective::Builder::new(),
            snapshot: Self {
                actions: HashMap::with_capacity(descriptors.len()),
                order: Vec::with_capacity(descriptors.len()),
                ..Self::default()
            },
            descriptors,
            by_address: descriptors
                .iter()
                .enumerate()
                .map(|(index, descriptor)| {
                    let address = &descriptor.address;
                    ((address.resource.as_str(), address.action.as_str()), index)
                })
                .collect(),
            by_own_id: None,
            shared: shared_names(resources),
            distinct: true,
            offset: 0,
            visibility,
        };
        for resource in resources {
            let (rows, _) = builder.node(resource, "", 0);
            builder.snapshot.roots.extend(rows);
        }
        builder.snapshot.effective_invocations =
            builder.effective.finish(builder.snapshot.actions.len());
        let distinct = builder.distinct && builder.snapshot.actions.len() == builder.offset;
        (builder.snapshot, distinct)
    }
}
