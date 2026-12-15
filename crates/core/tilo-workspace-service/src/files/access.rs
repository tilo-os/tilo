//! Who may read and write a workspace's files: the one place the workspace's people and grants
//! are asked about them. The mount enforces what this decides for every member, and a member's
//! device is handed the files' bytes only when this lets its person read them.
//!
//! A file change is decided at the node a receiver of the change decides it at
//! ([`fs_protocol::file_action::verb_node`]), and reading at the tree's own records' node, so
//! the mount, the service and every receiver answer the same question.

use std::collections::{BTreeMap, HashMap};

use tilo_action_policy::{Answer, Authority, Context, Item, Party, TreePath, WorkspacePolicy};
use tilo_action_types::ActionKind;
use tilo_capabilities::Access;

/// The nodes a member's access to `workspace`'s files is decided at: the tree's records, listing
/// them and writing a file.
#[must_use]
pub fn nodes(workspace: &str) -> [TreePath; 3] {
    let file_action = |verb| {
        TreePath::workspace(workspace).joined(&fs_protocol::file_action::verb_node(None, verb))
    };
    [
        collab_types::document_node(
            workspace,
            fs_protocol::tree::FILES_APP,
            &fs_protocol::tree::document_id(),
        ),
        file_action(fs_protocol::tree::LIST),
        file_action(fs_protocol::file_action::verbs::WRITE),
    ]
}

/// What `member` may do to `workspace`'s files under `policy` at `context`'s time: write them,
/// only read them, or nothing.
#[must_use]
pub fn decide(
    policy: &WorkspacePolicy,
    workspace: &str,
    member: &str,
    context: &Context<'_>,
) -> Option<Access> {
    decide_party(&policy.party(member), workspace, context)
}

/// [`decide`] for `party`, whoever it decides for: a person, or an agent bounded by its person.
#[must_use]
pub fn decide_party(party: &Party<'_>, workspace: &str, context: &Context<'_>) -> Option<Access> {
    let [records, listing, writing] = nodes(workspace);
    let allows = |node: &TreePath, kind| party.decide(node, kind, context).answer == Answer::Allow;
    if !allows(&records, ActionKind::Read) || !allows(&listing, ActionKind::Read) {
        return None;
    }
    Some(
        if allows(&records, ActionKind::Undoable) && allows(&writing, ActionKind::Undoable) {
            Access::Write
        } else {
            Access::Read
        },
    )
}

/// Where a workspace's files appear in the mount: the path a role's access ranges over.
pub const WORKSPACE_FILES: &str = "/var/workspace";

/// One item of a workspace's tree: its node id, its path and whether it is a folder.
type TreeItem = (String, String, bool);

/// A workspace's tree, `(node id, path, folder)` per item, as the decisions over it walk it: the
/// nodes the tree as a whole is decided at, and the items. A decision looks up only the few
/// items it walks (the items a party holds a rule on, the folders above them, the children of a
/// folder split around one), each set in one walk of the tree, so a party with no rule on any
/// item costs nothing per item.
pub struct TreeIndex<'t> {
    workspace: String,
    items: &'t [TreeItem],
    /// The tree's records, listing it and writing a file ([`nodes`]).
    whole: [TreePath; 3],
}

impl<'t> TreeIndex<'t> {
    /// `items` of `workspace`'s tree, as the workspace lists them now.
    #[must_use]
    pub fn new(workspace: &str, items: &'t [TreeItem]) -> Self {
        Self {
            workspace: workspace.to_owned(),
            items,
            whole: nodes(workspace),
        }
    }

    /// The node of the item at `path`, then each folder's above it, nearest first: the chain an
    /// item is decided with ([`tilo_action_policy::item`]).
    #[must_use]
    pub fn chain(&self, path: &str) -> Vec<TreePath> {
        self.chain_in(&self.ids_at(&folders_of(path).into_iter().collect()), path)
    }

    /// [`Self::chain`] of `path`, its items' ids found in `ids_at`.
    fn chain_in(&self, ids_at: &HashMap<&str, &str>, path: &str) -> Vec<TreePath> {
        (folders_of(path).into_iter())
            .filter_map(|at| ids_at.get(at))
            .map(|id| fs_protocol::file_action::node_scope(&self.workspace, id))
            .collect()
    }

    /// The node id of the item at each of `paths` there is one at, in one walk of the tree.
    fn ids_at(&self, paths: &Sought<'_>) -> HashMap<&'t str, &'t str> {
        (self.items.iter())
            .filter(|item| paths.has(&item.1))
            .map(|(id, path, _)| (path.as_str(), id.as_str()))
            .collect()
    }

    /// The items whose node ids are `ids`, in one walk of the tree.
    fn with_ids(&self, ids: &Sought<'_>) -> Vec<&'t TreeItem> {
        if ids.0.is_empty() {
            return Vec::new();
        }
        (self.items.iter())
            .filter(|item| ids.has(&item.0))
            .collect()
    }

    /// The children of each of `folders`, in one walk of the tree.
    fn children_of<'f>(&self, folders: Sought<'f>) -> Children<'f, 't> {
        let mut of = vec![Vec::new(); folders.0.len()];
        if !folders.0.is_empty() {
            for item in self.items {
                let at = folders.0.binary_search(&parent_of(&item.1)).ok();
                if let Some(children) = at.and_then(|at| of.get_mut(at)) {
                    children.push(item);
                }
            }
        }
        Children { folders, of }
    }
}

/// The ids or paths a walk of a tree looks for, sorted: each item is found with a few
/// comparisons rather than a hash of it, which a tree of many items feels.
struct Sought<'a>(Vec<&'a str>);

impl<'a> FromIterator<&'a str> for Sought<'a> {
    fn from_iter<I: IntoIterator<Item = &'a str>>(sought: I) -> Self {
        let mut sought: Vec<&str> = sought.into_iter().collect();
        sought.sort_unstable();
        sought.dedup();
        Self(sought)
    }
}

impl Sought<'_> {
    fn has(&self, key: &str) -> bool {
        self.0.binary_search(&key).is_ok()
    }
}

/// The children of some folders of a tree ([`TreeIndex::children_of`]).
struct Children<'f, 't> {
    folders: Sought<'f>,
    of: Vec<Vec<&'t TreeItem>>,
}

impl<'t> Children<'_, 't> {
    fn get(&self, folder: &str) -> &[&'t TreeItem] {
        (self.folders.0.binary_search(&folder).ok())
            .and_then(|at| self.of.get(at))
            .map_or(&[], Vec::as_slice)
    }
}

/// `path`, then each folder above it, nearest first.
fn folders_of(path: &str) -> Vec<&str> {
    let mut folders = vec![path];
    let mut at = path;
    while let Some((parent, _)) = at.rsplit_once('/') {
        folders.push(parent);
        at = parent;
    }
    folders
}

/// The folder `path` is in, `""` for the top of the tree.
fn parent_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

/// What a party may do to an item: write it, only read it, or nothing, by the one decision on
/// it ([`tilo_action_policy::item`]): reading where reading it and listing the tree allow,
/// writing where the tree's records and writing a file allow too.
fn item_access(
    whole: &[TreePath; 3],
    chain: &[TreePath],
    decide: &dyn Fn(Item<'_>, ActionKind) -> Answer,
) -> Option<Access> {
    let [records, listing, writing] = whole;
    let item = |whole| Item { whole, chain };
    let reading = [records.clone(), listing.clone()];
    let changing = [records.clone(), writing.clone()];
    (decide(item(&reading), ActionKind::Read) == Answer::Allow).then(|| {
        if decide(item(&changing), ActionKind::Undoable) == Answer::Allow {
            Access::Write
        } else {
            Access::Read
        }
    })
}

/// What one party reaches of one workspace's tree, as the one decision on each item answers it.
///
/// The decision only changes at an item the party holds a rule on (a share, a grant naming them,
/// a Deny), so those are decided one by one, the tree as a whole once, and every other item
/// reads as the nearest such item above it, or the whole tree when there is none.
pub struct TreeReach<'t> {
    tree: &'t TreeIndex<'t>,
    whole: Option<Access>,
    /// Each item the party holds a rule on, by its path: whether it is a folder, and what the
    /// party may do to it.
    ruled: HashMap<&'t str, (bool, Option<Access>)>,
}

impl<'t> TreeReach<'t> {
    /// What `party` reaches of `tree` at `context`'s time.
    #[must_use]
    pub fn of_party(party: &Party<'_>, tree: &'t TreeIndex<'t>, context: &Context<'_>) -> Self {
        Self::deciding(tree, party.ruled_nodes(context), &|item, kind| {
            party.decide_item(item, kind, context).answer
        })
    }

    /// What `authority` reaches of `tree` at `context`'s time: a person and every delegation
    /// bounding them.
    #[must_use]
    pub fn of_authority(
        authority: &Authority<'_>,
        tree: &'t TreeIndex<'t>,
        context: &Context<'_>,
    ) -> Self {
        Self::deciding(tree, authority.ruled_nodes(context), &|item, kind| {
            authority.decide_item(item, kind, context)
        })
    }

    /// What `member` of `policy` reaches of `tree` at `context`'s time.
    #[must_use]
    pub fn of_member(
        policy: &WorkspacePolicy,
        member: &str,
        tree: &'t TreeIndex<'t>,
        context: &Context<'_>,
    ) -> Self {
        Self::of_party(&policy.party(member), tree, context)
    }

    fn deciding<'n>(
        tree: &'t TreeIndex<'t>,
        ruled: impl IntoIterator<Item = &'n TreePath>,
        decide: &dyn Fn(Item<'_>, ActionKind) -> Answer,
    ) -> Self {
        let ids = (ruled.into_iter())
            .filter_map(fs_protocol::file_action::node_of_scope)
            .collect();
        let items = tree.with_ids(&ids);
        let above = (items.iter())
            .flat_map(|item| folders_of(&item.1))
            .collect();
        let ids_at = tree.ids_at(&above);
        let ruled = (items.into_iter())
            .map(|(_, path, folder)| {
                let chain = tree.chain_in(&ids_at, path);
                (
                    path.as_str(),
                    (*folder, item_access(&tree.whole, &chain, decide)),
                )
            })
            .collect();
        Self {
            tree,
            whole: item_access(&tree.whole, &[], decide),
            ruled,
        }
    }

    /// What the party may do to the item at `path`, or to what stood there: `None` where it is
    /// refused, which reads exactly as an item that is not there.
    #[must_use]
    pub fn access(&self, path: &str) -> Option<Access> {
        let mut at = path;
        loop {
            if let Some((_, access)) = self.ruled.get(at) {
                return *access;
            }
            match at.rsplit_once('/') {
                Some((parent, _)) => at = parent,
                None => return self.whole,
            }
        }
    }

    /// Whether the item at `path` shows to the party: one it reaches, or a folder on the way to
    /// one, as the mount shows the folders above a place it reaches. Anything else reads exactly
    /// as an item that is not there.
    #[must_use]
    pub fn shows(&self, path: &str) -> bool {
        self.access(path).is_some()
            || (self.ruled.iter()).any(|(item, (_, access))| {
                access.is_some()
                    && (item.strip_prefix(path)).is_some_and(|rest| rest.starts_with('/'))
            })
    }

    /// Whether the party reads anything of the tree.
    #[must_use]
    pub fn reads_any(&self) -> bool {
        self.whole.is_some() || self.ruled.values().any(|(_, access)| access.is_some())
    }

    /// Whether the party reaches the whole tree alike: what it may do to the tree is what it may
    /// do to every item of it.
    #[must_use]
    pub fn whole_alike(&self) -> bool {
        self.ruled.values().all(|(_, access)| *access == self.whole)
    }

    /// `listing`, a list of the tree's folder (`entries`, each with its `path`), with only the
    /// entries that show to the party ([`Self::shows`]).
    pub fn retain_entries(&self, listing: &mut serde_json::Value) {
        if self.whole_alike() && self.whole.is_some() {
            return;
        }
        if let Some(entries) =
            (listing.get_mut("entries")).and_then(serde_json::Value::as_array_mut)
        {
            entries.retain(|entry| {
                (entry.get("path").and_then(serde_json::Value::as_str))
                    .is_some_and(|path| self.shows(path))
            });
        }
    }

    /// The places the party reaches as the mount names them: `(path, folder, access)`, `""` for
    /// the whole tree. A place is a whole subtree, so one with an item below it that gets less is
    /// named child by child around that item, and no place reaches past a narrower rule.
    #[must_use]
    pub fn places(&self) -> Vec<(&'t str, bool, Access)> {
        let below = |item: &str, place: &str| {
            place.is_empty() || (item.strip_prefix(place)).is_some_and(|rest| rest.starts_with('/'))
        };
        let mut open: Vec<(&'t str, bool, Access)> = self
            .whole
            .map(|access| ("", true, access))
            .into_iter()
            .collect();
        for (&path, &(folder, access)) in &self.ruled {
            if let Some(access) = access {
                open.push((path, folder, access));
            }
        }
        // The folders a place may be split at: every folder above an item the party holds a
        // rule on, their children found in one walk of the tree.
        let splits = (self.ruled.keys())
            .flat_map(|path| folders_of(path).into_iter().skip(1).chain([""]))
            .collect();
        let children = self.tree.children_of(splits);
        let mut places = Vec::new();
        while let Some((path, folder, access)) = open.pop() {
            let narrower = (self.ruled.iter()).any(|(item, (_, less))| {
                *less < Some(access) && *item != path && below(item, path)
            });
            if !narrower {
                places.push((path, folder, access));
                continue;
            }
            let children = children.get(path).iter();
            open.extend(
                children
                    .filter(|child| !self.ruled.contains_key(child.1.as_str()))
                    .map(|child| (child.1.as_str(), child.2, access)),
            );
        }
        places
    }
}

/// Whether `member` of `policy` holds a rule on an item of the workspace's tree at `context`'s
/// time: a share, a grant naming them or a Deny. Without one, what they may do to every item is
/// what they may do to the tree as a whole ([`decide`]).
#[must_use]
pub fn rules_on_items(policy: &WorkspacePolicy, member: &str, context: &Context<'_>) -> bool {
    names_items(policy.party(member).ruled_nodes(context))
}

/// Whether one of `nodes` is an item of a workspace's tree.
pub fn names_items<'n>(nodes: impl IntoIterator<Item = &'n TreePath>) -> bool {
    (nodes.into_iter()).any(|node| fs_protocol::file_action::node_of_scope(node).is_some())
}

/// Whether `member` reads the tree item at `path`, by the one decision on it.
#[must_use]
pub fn reads_path(
    policy: &WorkspacePolicy,
    member: &str,
    path: &str,
    tree: &TreeIndex<'_>,
    context: &Context<'_>,
) -> bool {
    TreeReach::of_member(policy, member, tree, context)
        .access(path)
        .is_some()
}

/// Whether the item at `path` reads to `whole`, the party deciding the whole tree, or to `items`,
/// the one the rules on items are decided for. An agent's `items` names the agent alone, so a
/// share made to its person does not reach it. A live Deny either holds on the item, a folder
/// above it or the whole tree is final for both.
#[must_use]
pub fn reads_path_as(
    (whole, items): (&Party<'_>, &Party<'_>),
    (path, tree): (&str, &TreeIndex<'_>),
    context: &Context<'_>,
) -> bool {
    let [records, listing, _] = &tree.whole;
    let reading = [records.clone(), listing.clone()];
    let chain = tree.chain(path);
    let refused = |party: &Party<'_>| {
        party.denied_on(&chain, ActionKind::Read, context).is_some()
            || reading.iter().any(|node| {
                let decision = party.decide(node, ActionKind::Read, context);
                decision.answer == Answer::Deny && decision.grant().is_some()
            })
    };
    if refused(whole) || refused(items) {
        return false;
    }
    let allows = |party: &Party<'_>, chain: &[TreePath]| {
        let item = Item {
            whole: &reading,
            chain,
        };
        party.decide_item(item, ActionKind::Read, context).answer == Answer::Allow
    };
    allows(whole, &[]) || allows(items, &chain)
}

/// The access list the Files mounts enforce, and when it next changes by itself.
pub struct Listed {
    /// Who may read and write which files, in the mounts' terms.
    pub authority: tilo_capabilities::FsAuthority,
    /// The earliest instant (Unix milliseconds) a member's time-limited grant lapses at: the list
    /// is to be made again then.
    pub refresh_at: Option<u64>,
}

/// The file access of `workspaces`, as the Files mounts of this device enforce it: the folders
/// each workspace grants its apps through its own governance, and what each member may do to the
/// workspace's files as its policy decides it ([`decide`]). Role access is scoped to the
/// workspace's own directory within the shared mount.
///
/// A grant to `person` is listed twice: once by the person's key and once by `device`'s, which
/// is the identity the mount itself authenticates as, so translation can never widen a grant and
/// a revoked one takes both away.
#[must_use]
pub fn list<'a>(
    workspaces: impl IntoIterator<Item = &'a tilo_desktop_model::Workspace>,
    person: &str,
    device: Option<[u8; 32]>,
    trees: &BTreeMap<String, Vec<(String, String, bool)>>,
) -> Listed {
    use tilo_action_policy::Grantee;
    use tilo_action_types::Lifetime;
    use tilo_capabilities::CapOverride;
    use tilo_capabilities::Effect;
    use tilo_capabilities::Scope;
    use tilo_member_types::Acting;

    let acting = person_key(person).map(|key| Acting::person(hex::encode(key)));
    let mut capabilities = Vec::new();
    let context = Context::at_time(tilo_clock::wall());
    let mut next_refresh: Option<u64> = None;
    for workspace in workspaces {
        for capability in workspace.sandbox.iter().filter(|capability| {
            capability.is_durable()
                && matches!(capability.scope, Scope::FsPath(_))
                && matches!(capability.effect, Effect::Grant | Effect::Restrict)
        }) {
            push_with_device(
                &mut capabilities,
                capability.clone(),
                acting.as_ref(),
                device,
            );
        }
        let id = workspace.id().to_string();
        let Some(path) = tilo_paths::workspace_tree(std::path::Path::new(WORKSPACE_FILES), &id)
        else {
            continue;
        };
        let [node, listing, writing] = nodes(&id);
        let refresh_at = workspace
            .policy
            .grants
            .iter()
            .filter_map(|grant| match grant.lifetime {
                Lifetime::Until(at)
                    if at > context.now_unix_ms
                        && ([&node, &listing, &writing]
                            .into_iter()
                            .any(|target| context.covers(&grant.node, target))
                            || fs_protocol::file_action::node_of_scope(&grant.node).is_some()) =>
                {
                    Some(at)
                }
                _ => None,
            })
            .min();
        next_refresh = match (next_refresh, refresh_at) {
            (Some(next), Some(at)) => Some(next.min(at)),
            (next, at) => next.or(at),
        };
        let root = path.to_string_lossy().into_owned();
        let scope = Scope::FsPath(root.clone());
        capabilities.push(
            CapOverride::new(
                Grantee::role(tilo_action_policy::Role::Viewer),
                scope.clone(),
                Effect::WorkspaceFileBoundary,
                Access::Read,
            )
            .with_id(format!("workspace-files:{id}"))
            .lasting(Lifetime::UntilRevoked),
        );
        // Each member's reach into the mount, and each other grantee's of an item of the tree,
        // as the one decision on each item answers it: the workspace's own directory for one who
        // reaches the whole tree alike, else each place they reach (a file's path, or a folder's
        // whole subtree), so a person let into one item reads only it and a Deny inside a place
        // they reach splits that place around it.
        let until = refresh_at.map_or(Lifetime::UntilRevoked, Lifetime::Until);
        let items = trees.get(&id);
        let tree = TreeIndex::new(&id, items.map_or(&[][..], Vec::as_slice));
        for (grantee, party) in parties(&workspace.policy) {
            // Where the tree cannot be read, a party a rule on an item of it names reaches
            // nothing of it: what the rule keeps from them could not be kept.
            if items.is_none() && names_items(party.ruled_nodes(&context)) {
                continue;
            }
            let reach = TreeReach::of_party(&party, &tree, &context);
            let shared = format!("file-share:{id}:{grantee}:");
            for (place, _, access) in reach.places() {
                let capability = CapOverride::new(
                    grantee.clone(),
                    Scope::FsPath(if place.is_empty() {
                        root.clone()
                    } else {
                        format!("{root}/{place}")
                    }),
                    Effect::WorkspaceFileAccess,
                    access,
                );
                let id = match (place, &grantee) {
                    ("", Grantee::Member(member)) => format!("role:{id}:{member}"),
                    _ => shared.clone() + place,
                };
                let capability = capability.with_id(id).lasting(until);
                push_with_device(&mut capabilities, capability, acting.as_ref(), device);
            }
        }
    }
    Listed {
        authority: tilo_capabilities::FsAuthority { capabilities },
        refresh_at: next_refresh,
    }
}

/// Everyone `policy` may let into its files: each member, and each other grantee of a grant on
/// an item of its tree, each as the party its decisions are made for.
fn parties(policy: &WorkspacePolicy) -> Vec<(tilo_action_policy::Grantee, Party<'_>)> {
    use tilo_action_policy::Grantee;
    let mut parties: Vec<(Grantee, Party<'_>)> = (policy.people().into_iter())
        .map(|(member, _)| {
            let party = policy.party(&member);
            (Grantee::person(member), party)
        })
        .collect();
    let on_items = (policy.grants.iter())
        .filter(|grant| fs_protocol::file_action::node_of_scope(&grant.node).is_some());
    for grant in on_items {
        if parties.iter().any(|(held, _)| *held == grant.grantee) {
            continue;
        }
        let party = grant.grantee.person_id().map_or_else(
            || policy.party_of(grant.grantee.clone()),
            |person| policy.party(person),
        );
        parties.push((grant.grantee.clone(), party));
    }
    parties
}

fn person_key(person: &str) -> Option<[u8; 32]> {
    hex::decode(person).ok()?.try_into().ok()
}

/// List `capability` as it stands, and again bound to this device's key when it reaches the
/// person sitting here: the mount acts as the device, so the person's grants must reach it
/// without widening anything.
fn push_with_device(
    capabilities: &mut Vec<tilo_capabilities::CapOverride>,
    capability: tilo_capabilities::CapOverride,
    acting: Option<&tilo_member_types::Acting>,
    device: Option<[u8; 32]>,
) {
    let reaches = |_: &[u8; 32]| acting.is_some_and(|acting| capability.reaches(acting));
    let bound = device.filter(reaches).map(|device| {
        let mut bound = capability.clone();
        bound.grantee = tilo_action_policy::Grantee::Member(tilo_member_types::MemberId::person(
            hex::encode(device),
        ));
        bound
    });
    capabilities.push(capability);
    capabilities.extend(bound);
}

impl crate::workspaces::Workspaces {
    /// [`list`] for the workspaces this service holds: each one's policy and the grants its apps
    /// hold in it, both as the workspace's governance keeps them.
    pub async fn files_access(&self, person: &str, device: Option<[u8; 32]>) -> Listed {
        let mut held = Vec::new();
        let mut trees = BTreeMap::new();
        for id in self.held_workspaces() {
            let Some(parsed) = tilo_desktop_model::WorkspaceId::parse(&id) else {
                continue;
            };
            let Some(policy) = self.policy_of(&id).await else {
                continue;
            };
            let mut workspace = tilo_desktop_model::Workspace::new(parsed, "");
            workspace.policy = policy;
            workspace.sandbox = self.sandbox_of(&id).await;
            held.push(workspace);
            if let Some(items) = self.tree_items(parsed).await {
                trees.insert(id.clone(), items);
            }
        }
        list(&held, person, device, &trees)
    }

    /// Every node of `workspace`'s tree as `(id, path, folder)`, the node a share of it is given
    /// at with the path it stands at now, so a grant on the node reaches its place in the mount.
    /// `None` while this device cannot read the tree: nothing a rule on an item of it says can be
    /// placed then. Read on the part's runtime, on a thread of its own: the tree's read waits for
    /// the workspace's records, which that runtime serves meanwhile, and what the read opens ends
    /// with the part.
    pub(crate) async fn tree_items(
        &self,
        workspace: tilo_server_protocol::WorkspaceId,
    ) -> Option<Vec<(String, String, bool)>> {
        // The part and the wait on its end are taken together, so a read asked as the part stops
        // is not made at all, and one made holds the part while it runs and lets go of the tree
        // when the part stops: a stop never waits on it, and never ends with the tree held.
        let (part, ended) = tilo_rt::part_and_its_end().ok()?;
        let puts = self.puts();
        let read = part.spawn_pinned(move || async move {
            let mut items = Vec::new();
            let mut read_tree = |tree: &mut tilo_fs::namespace::Namespace| {
                for node in tree.live_node_ids() {
                    let Some(entry) = tree.entry_for_node(&node) else {
                        continue;
                    };
                    let Some(path) = tree.path_for_id(&node) else {
                        continue;
                    };
                    items.push((
                        node,
                        path.trim_start_matches('/').to_owned(),
                        entry.kind == tilo_fs::namespace::NodeKind::Dir,
                    ));
                }
                Ok(serde_json::Value::Null)
            };
            let read = tokio::select! {
                read = puts.read(workspace, &mut read_tree) => read.is_ok(),
                () = ended => false,
            };
            read.then_some(items)
        });
        read.await.ok().flatten()
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test fixtures: a failed step is the assertion"
)]
mod tests {
    use super::*;
    use tilo_action_policy::{Answer, Grantee, Role};
    use tilo_action_types::Lifetime;
    use tilo_capabilities::Access;
    use tilo_capabilities::CapOverride;
    use tilo_capabilities::Effect;
    use tilo_capabilities::FsAuthority;
    use tilo_capabilities::Scope;
    use tilo_desktop_model::{Layout, Workspace};
    use tilo_member_types::Acting;

    /// A share of one item is the one item: the mount is told its place alone, and a reading asks
    /// for it and denies what stands beside it.
    #[test]
    fn a_shared_item_is_the_only_one_the_mount_and_a_reading_let_in() {
        let mut workspace = Workspace::new(tilo_desktop_model::WorkspaceId::new(), "Home");
        let id = workspace.id().to_string();
        let tree = vec![
            ("record:trip".to_owned(), "Trip".to_owned(), true),
            ("record:notes".to_owned(), "Trip/notes.md".to_owned(), false),
            ("record:other".to_owned(), "Trip/other.md".to_owned(), false),
        ];
        let mut policy = tilo_action_policy::WorkspacePolicy::new(id.clone(), "owner");
        policy.grants.push(tilo_action_policy::Grant::new(
            "share:notes",
            Grantee::person(PERSON),
            fs_protocol::file_action::node_scope(&id, "record:notes"),
            tilo_action_types::KindSet::READ,
            Answer::Allow,
            Grantee::person("owner"),
        ));
        workspace.policy = policy;

        let context =
            Context::at_time(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1));
        let index = TreeIndex::new(&id, &tree);
        let reach = TreeReach::of_member(&workspace.policy, PERSON, &index, &context);
        assert_eq!(
            reach.places(),
            [("Trip/notes.md", false, Access::Read)],
            "one item is shared"
        );
        assert!(reads_path(
            &workspace.policy,
            PERSON,
            "Trip/notes.md",
            &index,
            &context
        ));
        assert!(
            !reads_path(&workspace.policy, PERSON, "Trip/other.md", &index, &context),
            "a file beside the shared one is not shared"
        );

        let mut trees = BTreeMap::new();
        trees.insert(id.clone(), tree);
        let listed = list(std::slice::from_ref(&workspace), PERSON, None, &trees).authority;
        let root = tilo_paths::workspace_tree(std::path::Path::new(WORKSPACE_FILES), &id)
            .expect("the workspace's place in the mount");
        let notes = root.join("Trip/notes.md").to_string_lossy().into_owned();
        let other = root.join("Trip/other.md").to_string_lossy().into_owned();
        let capability = |path: &str| {
            listed.capabilities.iter().find(|cap| {
                matches!(&cap.scope, Scope::FsPath(at) if at == path)
                    && cap.effect == Effect::WorkspaceFileAccess
            })
        };
        let allowed = capability(&notes).expect("the shared file's place is in the list");
        assert_eq!(allowed.access, Access::Read);
        assert!(
            capability(&other).is_none(),
            "the file beside it is nowhere in the list"
        );
    }

    /// A workspace sharing the folder `Trip` with [`PERSON`], with a folder and a file in it,
    /// and `Old` beside it, by the grants `grants` names: `(grant id, item, answer, lapsed)`.
    fn shared_trip(
        grants: &[(&str, &str, Answer, bool)],
    ) -> (Workspace, Vec<(String, String, bool)>) {
        let mut workspace = Workspace::new(tilo_desktop_model::WorkspaceId::new(), "Home");
        let id = workspace.id().to_string();
        let tree = [
            ("record:trip", "Trip", true),
            ("record:notes", "Trip/notes.md", false),
            ("record:private", "Trip/private", true),
            ("record:secret", "Trip/private/secret.md", false),
            ("record:old", "Old", true),
            ("record:kept", "Old/kept.md", false),
        ]
        .map(|(node, path, folder)| (node.to_owned(), path.to_owned(), folder))
        .to_vec();
        let mut policy = tilo_action_policy::WorkspacePolicy::new(id.clone(), "owner");
        for &(grant_id, node, answer, lapsed) in grants {
            let mut grant = tilo_action_policy::Grant::new(
                grant_id,
                Grantee::person(PERSON),
                fs_protocol::file_action::node_scope(&id, node),
                tilo_action_types::KindSet::READ,
                answer,
                Grantee::person("owner"),
            );
            if lapsed {
                grant.lifetime = Lifetime::Until(1_000);
            }
            policy.grants.push(grant);
        }
        workspace.policy = policy;
        (workspace, tree)
    }

    /// Whether [`PERSON`] reads `path` of `workspace`, as the folder reading's filter asks and as
    /// the mount's list lets them open it: both, so they cannot disagree.
    fn person_reads(workspace: &Workspace, tree: &[(String, String, bool)], path: &str) -> bool {
        let id = workspace.id().to_string();
        let acting = Acting::person(PERSON);
        let context = Context::at_time(tilo_clock::wall());
        let filtered = reads_path(
            &workspace.policy,
            PERSON,
            path,
            &TreeIndex::new(&id, tree),
            &context,
        );
        let trees = BTreeMap::from([(id.clone(), tree.to_vec())]);
        let listed = list(std::slice::from_ref(workspace), PERSON, None, &trees).authority;
        let root = tilo_paths::workspace_tree(std::path::Path::new(WORKSPACE_FILES), &id)
            .expect("the workspace's place in the mount");
        let opened = may_read(&listed, &acting, &root.join(path).to_string_lossy());
        assert_eq!(
            filtered, opened,
            "the reading and the mount differ on {path}"
        );
        filtered
    }

    /// Whether [`PERSON`] writes `path` of `workspace`, as the mount's list lets them.
    fn person_writes(workspace: &Workspace, tree: &[(String, String, bool)], path: &str) -> bool {
        let id = workspace.id().to_string();
        let trees = BTreeMap::from([(id.clone(), tree.to_vec())]);
        let listed = list(std::slice::from_ref(workspace), PERSON, None, &trees).authority;
        let root = tilo_paths::workspace_tree(std::path::Path::new(WORKSPACE_FILES), &id)
            .expect("the workspace's place in the mount");
        may_write(
            &listed,
            &Acting::person(PERSON),
            &root.join(path).to_string_lossy(),
        )
    }

    /// [`PERSON`] let into the item `node` of `workspace` as `role`, as the share action does it:
    /// a member whose role is over that item alone.
    fn share_with_role(workspace: &mut Workspace, node: &str, role: Role) {
        let scope = fs_protocol::file_action::node_scope(&workspace.policy.workspace, node);
        let entry = tilo_action_policy::ScopedRole {
            scope,
            role,
            by: "owner".into(),
        };
        let assigned = workspace
            .policy
            .members
            .entry(PERSON.to_owned())
            .or_insert_with(|| tilo_action_policy::RoleAssignment { scopes: Vec::new() });
        assigned.scopes.push(entry);
        workspace.policy = workspace.policy.clone().with_current_roles();
    }

    /// A Deny on a folder inside a folder shared through the share action keeps that folder from
    /// the person it was shared with: the Deny is the most specific rule there.
    #[test]
    fn a_denied_folder_inside_a_real_share_reads_as_missing() {
        let (mut workspace, tree) =
            shared_trip(&[("deny:private", "record:private", Answer::Deny, false)]);
        share_with_role(&mut workspace, "record:trip", Role::Viewer);
        assert!(
            person_reads(&workspace, &tree, "Trip/notes.md"),
            "the share reads"
        );
        assert!(
            !person_reads(&workspace, &tree, "Trip/private"),
            "the denied folder is missing"
        );
        assert!(
            !person_reads(&workspace, &tree, "Trip/private/secret.md"),
            "and so is what it holds"
        );
    }

    /// A folder shared to read inside one shared to edit is only read: the mount lets nobody
    /// write there through the wider share around it.
    #[test]
    fn a_read_share_inside_an_edit_share_is_only_read() {
        let (mut workspace, tree) = shared_trip(&[]);
        share_with_role(&mut workspace, "record:trip", Role::Editor);
        share_with_role(&mut workspace, "record:private", Role::Viewer);
        assert!(
            person_writes(&workspace, &tree, "Trip/notes.md"),
            "the edit share writes"
        );
        assert!(person_reads(&workspace, &tree, "Trip/private/secret.md"));
        assert!(
            !person_writes(&workspace, &tree, "Trip/private/secret.md"),
            "the read share inside it is only read"
        );
    }

    /// A Deny of writing on a folder inside an edit share keeps it readable and unwritten.
    #[test]
    fn a_denied_write_inside_an_edit_share_is_only_read() {
        let (mut workspace, tree) = shared_trip(&[]);
        workspace.policy.grants.push(tilo_action_policy::Grant::new(
            "deny:private-writes",
            Grantee::person(PERSON),
            fs_protocol::file_action::node_scope(&workspace.policy.workspace, "record:private"),
            tilo_action_types::KindSet::UNDOABLE,
            Answer::Deny,
            Grantee::person("owner"),
        ));
        share_with_role(&mut workspace, "record:trip", Role::Editor);
        assert!(person_writes(&workspace, &tree, "Trip/notes.md"));
        assert!(person_reads(&workspace, &tree, "Trip/private/secret.md"));
        assert!(
            !person_writes(&workspace, &tree, "Trip/private/secret.md"),
            "the Deny takes writing away"
        );
    }

    /// A Deny on a folder keeps it, and what it holds, from a member whose role is over the whole
    /// workspace: the mount reaches the rest of the workspace and not the folder.
    #[test]
    fn a_denied_folder_is_missing_to_a_whole_workspace_role() {
        let (mut workspace, tree) =
            shared_trip(&[("deny:private", "record:private", Answer::Deny, false)]);
        workspace
            .policy
            .members
            .insert(PERSON.to_owned(), Role::Viewer.into());
        workspace.policy = workspace.policy.clone().with_current_roles();
        assert!(person_reads(&workspace, &tree, "Trip/notes.md"));
        assert!(person_reads(&workspace, &tree, "Old/kept.md"));
        assert!(!person_reads(&workspace, &tree, "Trip/private"));
        assert!(!person_reads(&workspace, &tree, "Trip/private/secret.md"));
    }

    /// The list the mounts of the device `device` are told for `tree`'s workspaces, as `person`.
    fn listed(tree: &Layout, person: &str, device: Option<[u8; 32]>) -> FsAuthority {
        list(&tree.workspaces, person, device, &BTreeMap::new()).authority
    }

    const PERSON: &str = "1111111111111111111111111111111111111111111111111111111111111111";
    const FOLDER: &str = "/var/workspace/brief";

    fn tree_with(grant: CapOverride) -> Layout {
        let mut workspace = Workspace::new(tilo_desktop_model::WorkspaceId::new(), "Home");
        workspace.sandbox.push(grant);
        Layout {
            workspaces: vec![workspace],
            ..Layout::default()
        }
    }

    fn app_folder_grant() -> CapOverride {
        CapOverride::grant(
            Grantee::person(PERSON),
            Scope::FsPath(FOLDER.into()),
            Access::Read,
        )
        .through("so.tilo.notes")
    }

    /// Does the list the mounts are told let `acting` read `path` ? This is the decision every
    /// Files open asks ([`tilo_capabilities::decide_capability`]), so an answer here is the daemon's
    /// answer.
    fn may_read(list: &FsAuthority, acting: &Acting, path: &str) -> bool {
        tilo_capabilities::decide_capability(
            acting,
            &tilo_capabilities::ResourceRef::FsPath(path.into()),
            Access::Read,
            &list.capabilities,
            Some(0),
        ) == tilo_capabilities::CapDecision::Allow
    }

    /// [`may_read`] for a write.
    fn may_write(list: &FsAuthority, acting: &Acting, path: &str) -> bool {
        tilo_capabilities::decide_capability(
            acting,
            &tilo_capabilities::ResourceRef::FsPath(path.into()),
            Access::Write,
            &list.capabilities,
            Some(0),
        ) == tilo_capabilities::CapDecision::Allow
    }

    tilo_test_env::scenario! {
        fn the_list_the_mounts_are_told_grants_what_the_workspace_grants_now;

        phase a_members_role_decides_whether_they_write_the_workspace_files;
        {
            const MEMBER: &str = "2222222222222222222222222222222222222222222222222222222222222222";
            let member = Acting::person(MEMBER);
            let mut tree = tree_with(app_folder_grant());
            let note = format!("{WORKSPACE_FILES}/{}/{}/brief/plan.md", tilo_paths::WORKSPACE_TREES_DIR, tree.workspaces[0].id());
            tree.workspaces[0].policy.add_member(MEMBER, Role::Viewer);
            let other = Workspace::new(tilo_desktop_model::WorkspaceId::new(), "Other");
            let other_note = format!("{WORKSPACE_FILES}/{}/{}/brief/plan.md", tilo_paths::WORKSPACE_TREES_DIR, other.id());
            tree.workspaces.push(other);
            let read_only = listed(&tree, PERSON, None);
            assert!(
                may_read(&read_only, &member, &note),
                "a member reads the workspace's files"
            );
            assert!(
                !may_write(&read_only, &member, &note),
                "a member with a read-only role cannot write them"
            );

            tree.workspaces[0].policy.add_member(MEMBER, Role::Editor);
            let editing = listed(&tree, PERSON, None);
            assert!(may_write(&editing, &member, &note), "an editor writes them");
            assert_ne!(
                editing.capabilities, read_only.capabilities,
                "a role change is a new list, so the daemon is handed it"
            );

            assert!(!may_read(&editing, &member, &other_note));
            assert!(!may_read(&editing, &member, "/var/workspace/personal.txt"));

            let node = collab_types::document_node(&tree.workspaces[0].id().to_string(), fs_protocol::tree::FILES_APP, &fs_protocol::tree::document_id());
            tree.workspaces[0].policy.grants.push(tilo_action_policy::Grant {
                id: tilo_action_policy::GrantId("files-override".into()),
                grantee: Grantee::person(MEMBER),
                node,
                kinds: tilo_action_types::KindSet::READ,
                answer: Answer::Deny,
                lifetime: Lifetime::UntilRevoked,
                granted_by: Grantee::person(PERSON),
            });
            let explicit_allow = CapOverride::grant(
                Grantee::person(MEMBER),
                Scope::FsPath(WORKSPACE_FILES.into()),
                Access::Write,
            );
            tree.workspaces[0].sandbox.push(explicit_allow);
            let overridden = listed(&tree, PERSON, None);
            assert!(!may_read(&overridden, &member, &note));
            assert!(!may_read(&overridden, &member, &other_note));
            assert!(may_read(&overridden, &member, "/var/workspace/personal.txt"));
            tree.workspaces[0].sandbox.pop();

            tree.workspaces[0].policy.members.remove(MEMBER);
            let removed = listed(&tree, PERSON, None);
            assert!(
                !may_read(&removed, &member, &note),
                "a removed member reads nothing"
            );
            assert!(!may_write(&removed, &member, &note));
        }

        phase a_grant_on_the_files_decides_over_the_role;
        {
            const MEMBER: &str = "3333333333333333333333333333333333333333333333333333333333333333";
            let member = Acting::person(MEMBER);
            let mut tree = tree_with(app_folder_grant());
            tree.workspaces[0].policy.add_member(MEMBER, Role::Editor);
            let workspace = tree.workspaces[0].policy.workspace.clone();
            let note = format!("{WORKSPACE_FILES}/{}/{workspace}/brief/plan.md", tilo_paths::WORKSPACE_TREES_DIR);
            tree.workspaces[0].policy.grants.push(tilo_action_policy::Grant::new(
                "files-read-only",
                Grantee::person(MEMBER),
                tilo_action_policy::TreePath::workspace(workspace)
                    .joined(&fs_protocol::file_action::tree_node()),
                tilo_action_types::KindSet::UNDOABLE,
                Answer::Deny,
                Grantee::person(PERSON),
            ));
            let listed = listed(&tree, PERSON, None);
            assert!(may_read(&listed, &member, &note), "the role still lets them read");
            assert!(
                !may_write(&listed, &member, &note),
                "a Deny on the files' node takes writing away, as every holder decides it"
            );
        }

        phase a_revoked_folder_is_refused_at_the_next_open_and_the_app_keeps_running;
        {
            let device = Some([9u8; 32]);
            let grant = CapOverride::grant(
                Grantee::person(PERSON),
                Scope::FsPath(FOLDER.into()),
                Access::Read,
            )
            .with_id("brief");
            let keeps = CapOverride::grant(
                Grantee::person(PERSON),
                Scope::FsPath("/var/workspace/notes".into()),
                Access::Read,
            )
            .with_id("notes");
            let mut tree = tree_with(grant);
            tree.workspaces[0].sandbox.push(keeps);
            let actor = Acting::person(PERSON);
            let published = listed(&tree, PERSON, device);
            assert!(may_read(&published, &actor, &format!("{FOLDER}/plan.md")));
            // The device key the mount authenticates as holds the same grant.
            assert!(may_read(
                &published,
                &Acting::person(hex::encode([9u8; 32])),
                &format!("{FOLDER}/plan.md")
            ));

            // The person takes the folder back while an app has it open.
            assert!(tilo_capabilities::sandbox::revoke(&mut tree.workspaces[0].sandbox, "brief"));
            let now = listed(&tree, PERSON, device);
            assert!(
                !may_read(&now, &actor, &format!("{FOLDER}/plan.md")),
                "the next open is refused"
            );
            assert!(
                may_read(&now, &actor, "/var/workspace/notes/today.md"),
                "everything else the app reaches still works: it is not restarted"
            );
        }

        phase only_durable_file_capabilities_are_published;
        {
            let transient = CapOverride::grant(
                Grantee::person(PERSON),
                Scope::FsPath("/var/workspace/scratch".into()),
                Access::Read,
            )
            .through("so.tilo.notes")
            .lasting(tilo_action_types::Lifetime::Session);
            let device_only = CapOverride::grant(
                Grantee::person(PERSON),
                Scope::Device(tilo_capabilities::DeviceCap::Camera),
                Access::Read,
            )
            .through("so.tilo.notes");
            let mut tree = tree_with(app_folder_grant());
            tree.workspaces[0].sandbox.push(transient);
            tree.workspaces[0].sandbox.push(device_only);
            let published = listed(&tree, PERSON, None);
            let ordinary: Vec<_> = published.capabilities.iter()
                .filter(|cap| cap.effect != Effect::WorkspaceFileBoundary)
                .collect();
            assert_eq!(ordinary.len(), 1);
            assert!(matches!(ordinary[0].scope, Scope::FsPath(_)));
            assert_eq!(ordinary[0].effect, Effect::Grant);
            assert_eq!(published.capabilities.len(), 2);
        }
    }
}
