//! Who may read and write a workspace's files: the one place the workspace's people and grants
//! are asked about them. The mount enforces what this decides for every member, and a member's
//! device is handed the files' bytes only when this lets its person read them.
//!
//! A file change is decided at the node a receiver of the change decides it at
//! ([`fs_protocol::file_action::verb_node`]), and reading at the tree's own records' node, so
//! the mount, the service and every receiver answer the same question.

use std::collections::{BTreeMap, HashMap};

use serde_json::Value;
use tilo_action_policy::{Answer, Authority, Context, Item, Party, TreePath, WorkspacePolicy};
use tilo_action_types::ActionKind;
use tilo_capabilities::Access;
use tilo_fs::namespace::MOST_LISTED;

use super::opened::reads::place;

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
pub type TreeItem = (String, String, bool);

/// One entry of a workspace's trash: its node id, and the folders it was deleted from by their
/// node ids, nearest first ([`tilo_fs::namespace::Namespace::deleted_from`]).
pub type TrashItem = (String, Vec<String>);

/// A workspace's tree, `(node id, path, folder)` per item, as the decisions over it walk it: the
/// nodes the tree as a whole is decided at, and the items. A decision looks up only the few
/// items it walks (the items a party holds a rule on, the folders above them, the children of a
/// folder split around one), each set in one walk of the tree, so a party with no rule on any
/// item costs nothing per item.
pub struct TreeIndex<'t> {
    workspace: String,
    items: &'t [TreeItem],
    /// What the trash holds, each decided by the nodes it was deleted from.
    trash: &'t [TrashItem],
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
            trash: &[],
            whole: nodes(workspace),
        }
    }

    /// The index with what the workspace's trash holds ([`trashed`]): a trashed entry is
    /// decided by its node and the folders it was deleted from, never by a path a live item may
    /// stand at now.
    #[must_use]
    pub fn with_trash(mut self, trash: &'t [TrashItem]) -> Self {
        self.trash = trash;
        self
    }

    /// The chain the trashed entry `id`, deleted from `within`, is decided with.
    fn trashed_chain(&self, id: &str, within: &[String]) -> Vec<TreePath> {
        (std::iter::once(id).chain(within.iter().map(String::as_str)))
            .map(|id| fs_protocol::file_action::node_scope(&self.workspace, id))
            .collect()
    }

    /// The node of the item at `path`, then each folder's above it, nearest first: the chain an
    /// item is decided with ([`tilo_action_policy::item`]).
    #[must_use]
    pub fn chain(&self, path: &str) -> Vec<TreePath> {
        let path = canonical(path);
        self.chain_in(
            &self.ids_at(&folders_of(&path).into_iter().collect()),
            &path,
        )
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

/// The arguments of a Files read, as its action takes them.
pub type Arguments = serde_json::Map<String, Value>;

/// The pages of Files' `list` with `arguments`, read through `read` from the place `at`, each
/// handed to `page` in turn for as long as it asks for the next.
fn each_page(
    arguments: &Arguments,
    read: &mut dyn FnMut(&Arguments) -> Result<Value, String>,
    mut at: usize,
    page: &mut dyn FnMut(Value) -> bool,
) -> Result<(), String> {
    let mut asked = arguments.clone();
    asked.insert("limit".to_owned(), MOST_LISTED.into());
    loop {
        asked.insert("from".to_owned(), at.into());
        let read = read(&asked)?;
        let next =
            (read.get("next").and_then(Value::as_u64)).and_then(|next| usize::try_from(next).ok());
        if !page(read) {
            return Ok(());
        }
        match next {
            Some(next) if next > at => at = next,
            _ => return Ok(()),
        }
    }
}

/// What the workspace's trash holds, read through `read`, each by its node and the nodes of the
/// folders it was deleted from: a Deny on a trashed folder, or on one an entry was deleted from,
/// keeps the entry's name out of the trash as it kept it out of the tree
/// ([`TreeIndex::with_trash`]).
///
/// # Errors
/// As `read`.
pub fn trashed(
    read: &mut dyn FnMut(&Arguments) -> Result<Value, String>,
) -> Result<Vec<TrashItem>, String> {
    let mut items = Vec::new();
    let trash = Arguments::from_iter([("trash".to_owned(), true.into())]);
    each_page(&trash, read, 0, &mut |page| {
        let entries = page
            .get("entries")
            .and_then(Value::as_array)
            .into_iter()
            .flatten();
        items.extend(entries.filter_map(|entry| {
            let within = (entry.get("within").and_then(Value::as_array).into_iter())
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            Some((entry.get("id")?.as_str()?.to_owned(), within))
        }));
        true
    })?;
    Ok(items)
}

/// `path` as the tree's reads resolve it: trimmed, and its names alone, so a doubled, leading or
/// trailing `/` names the item it leads to and is decided as that item, never as some folder
/// above it.
fn canonical(path: &str) -> std::borrow::Cow<'_, str> {
    let path = path.trim();
    if path.split('/').any(str::is_empty) && !path.is_empty() {
        let names: Vec<&str> = path.split('/').filter(|name| !name.is_empty()).collect();
        std::borrow::Cow::Owned(names.join("/"))
    } else {
        std::borrow::Cow::Borrowed(path)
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
    /// What the party may do to each entry of the trash, by its node id.
    trashed: HashMap<&'t str, Option<Access>>,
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
        let trashed = (tree.trash.iter())
            .map(|(id, within)| {
                let chain = tree.trashed_chain(id, within);
                (id.as_str(), item_access(&tree.whole, &chain, decide))
            })
            .collect();
        Self {
            tree,
            whole: item_access(&tree.whole, &[], decide),
            ruled,
            trashed,
        }
    }

    /// What the party may do to the item at `path`, or to what stood there: `None` where it is
    /// refused, which reads exactly as an item that is not there.
    #[must_use]
    pub fn access(&self, path: &str) -> Option<Access> {
        let path = canonical(path);
        let mut at = path.as_ref();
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
        let path = canonical(path);
        self.access(&path).is_some()
            || (self.ruled.iter()).any(|(item, (_, access))| {
                access.is_some()
                    && (item.strip_prefix(path.as_ref())).is_some_and(|rest| rest.starts_with('/'))
            })
    }

    /// A reading of the folder at `folder`, refused where it is kept from the party exactly as
    /// the tree refuses one that is not there: the same words, for the path as the tree
    /// resolves it.
    ///
    /// # Errors
    /// A path that is none of the workspace, as the tree refuses it, or a folder that does not
    /// show to the party.
    pub fn reads_folder(&self, folder: &str) -> Result<(), String> {
        let path = tilo_fs::namespace::in_workspace(folder.trim())?;
        if path.is_empty() || self.shows(&path) {
            return Ok(());
        }
        Err(tilo_fs::namespace::no_folder(&path))
    }

    /// A reading of the file at `file`, refused where it is kept from the party exactly as the
    /// tree refuses one that is not there: by its folder when that is kept from them too, as the
    /// tree names the first part of a path it lacks.
    ///
    /// # Errors
    /// A path that is none of the workspace, as the tree refuses it, or a file the party does
    /// not reach.
    pub fn reads_file(&self, file: &str) -> Result<(), String> {
        let path = tilo_fs::namespace::in_workspace(file.trim())?;
        if path.is_empty() || self.access(&path).is_some() {
            return Ok(());
        }
        let folder = parent_of(&path);
        Err(if folder.is_empty() || self.shows(folder) {
            tilo_fs::namespace::no_entry(&path)
        } else {
            tilo_fs::namespace::no_folder(folder)
        })
    }

    /// Files' `read-text` with `arguments`, refused where the file it names is kept from the
    /// party exactly where and as the read refuses a file that is not there: after what it
    /// checks first (a device named, the place a page starts), and never for content read by
    /// its address, which names no file.
    ///
    /// # Errors
    /// What the read refuses before it looks for the file, and a file kept from the party as
    /// one that is not there ([`Self::reads_file`]).
    pub fn reads_text(&self, arguments: &Arguments) -> Result<(), String> {
        if arguments.contains_key("device") || arguments.contains_key("content") {
            return Ok(());
        }
        let Some(file) = arguments.get("file").and_then(Value::as_str) else {
            return Ok(());
        };
        if file.trim().is_empty() {
            return Ok(());
        }
        place(arguments, "from")?;
        self.reads_file(file)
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
            && self.trashed.values().all(|access| *access == self.whole)
    }

    /// What Files' `list` answers with `arguments`, read through `read`, as the party sees it:
    /// only the entries that show to them ([`Self::shows`]), a trashed one by the folders it was
    /// deleted from. Its page, where that starts and ends, and `total` are taken among those
    /// alone, so neither a short page nor a count tells of what is kept from them. A folder kept
    /// from the party is refused as one that is not there ([`Self::reads_folder`]). A folder none
    /// of whose entries is kept from the party is read as asked. One with some is read from its
    /// first page up to the end of the page asked for, and its `total` is the tree's less what a
    /// rule keeps from the party in it, so a first page costs a page or two however many entries
    /// the folder holds.
    ///
    /// # Errors
    /// As `read`, a folder kept from the party as one that is not there, and a `from` or `limit`
    /// that is no place.
    pub fn list(
        &self,
        arguments: &Arguments,
        read: &mut dyn FnMut(&Arguments) -> Result<Value, String>,
    ) -> Result<Value, String> {
        if self.whole_alike() && self.whole.is_some() {
            return read(arguments);
        }
        let from = place(arguments, "from")?.unwrap_or(0);
        let limit =
            place(arguments, "limit")?.map_or(MOST_LISTED, |limit| limit.clamp(1, MOST_LISTED));
        let page = |shown: Vec<Value>, total: usize, mut listing: Value| {
            let to = from.min(total).saturating_add(limit).min(total);
            if let Some(fields) = listing.as_object_mut() {
                fields.insert("entries".to_owned(), shown.into());
                fields.insert("from".to_owned(), from.min(total).into());
                fields.insert("next".to_owned(), (to < total).then_some(to).into());
                fields.insert("total".to_owned(), total.into());
            }
            listing
        };
        if arguments.get("trash") == Some(&Value::Bool(true)) {
            // The trash holds few entries, each decided by the folders it was deleted from: read
            // whole.
            let mut shown = Vec::new();
            let mut listing = Value::Null;
            each_page(arguments, read, 0, &mut |mut read| {
                if let Some(entries) = read.get_mut("entries").and_then(Value::as_array_mut) {
                    shown.extend(entries.drain(..).filter(|entry| self.shows_entry(entry)));
                }
                if listing.is_null() {
                    listing = read;
                }
                true
            })?;
            let total = shown.len();
            let shown = shown.into_iter().skip(from).take(limit).collect();
            return Ok(page(shown, total, listing));
        }
        let folder = (arguments.get("folder").and_then(Value::as_str)).unwrap_or_default();
        // How many of the folder's entries are kept from the party, where the folder is reached
        // itself: those are each an item a rule names, so they are counted without reading the
        // folder. Where it shows only for something further down, all but that is kept, and is
        // counted by reading it.
        let kept = (tilo_fs::namespace::in_workspace(folder.trim()).ok())
            .filter(|path| self.access(path).is_some())
            .map(|path| {
                (self.ruled.keys())
                    .filter(|item| parent_of(item) == path && !self.shows(item))
                    .count()
            });
        if kept == Some(0) {
            return read(arguments);
        }
        // The folder's pages from its first, until they hold the page asked for among what
        // shows. The first is read before the folder is decided: what the tree refuses first
        // (the arguments, the path, a folder that is not there) is refused alike for a folder
        // kept from the party.
        let mut asked = arguments.clone();
        asked.insert("from".to_owned(), 0.into());
        asked.insert("limit".to_owned(), MOST_LISTED.into());
        let mut listing = read(&asked)?;
        self.reads_folder(folder)?;
        let wanted = from..from.saturating_add(limit);
        let (mut shown, mut passed) = (Vec::new(), 0);
        let mut take = |page: &mut Value| {
            let entries = (page.get_mut("entries").and_then(Value::as_array_mut))
                .map(std::mem::take)
                .unwrap_or_default();
            for entry in entries.into_iter().filter(|entry| self.shows_entry(entry)) {
                if wanted.contains(&passed) {
                    shown.push(entry);
                }
                passed = passed.saturating_add(1);
            }
            passed < wanted.end || kept.is_none()
        };
        let next = (listing.get("next").and_then(Value::as_u64))
            .and_then(|next| usize::try_from(next).ok());
        if let (true, Some(next)) = (take(&mut listing), next) {
            each_page(arguments, read, next, &mut |mut page| take(&mut page))?;
        }
        let held = (listing.get("total").and_then(Value::as_u64))
            .and_then(|total| usize::try_from(total).ok())
            .unwrap_or_default();
        let total = kept.map_or(passed, |kept| held.saturating_sub(kept));
        Ok(page(shown, total, listing))
    }

    /// Whether an entry of a list shows to the party: a folder's by its path, a trashed one's by
    /// its node and the folders it was deleted from.
    fn shows_entry(&self, entry: &Value) -> bool {
        if entry.get("was").is_some() {
            let id = entry.get("id").and_then(Value::as_str).unwrap_or_default();
            return self.trashed.get(id).is_some_and(Option::is_some);
        }
        (entry.get("path").and_then(Value::as_str)).is_some_and(|path| self.shows(path))
    }

    /// The places the party reaches as the mount names them: `(path, folder, access)`, `""` for
    /// the whole tree. A place is a whole subtree. An item below it that gets less is held back
    /// inside it ([`Self::held_back`]), so the place stays whole and what is made in it later is
    /// reached at once. Only where an item below such a narrower one gets more again is the place
    /// named child by child around the narrower item, as no hold reaches past the item below it.
    #[must_use]
    pub fn places(&self) -> Vec<(&'t str, bool, Access)> {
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
        // An item that gets less than `access` with one below it that gets more again: a hold on
        // it would take the more from the one below, so the place is split around it instead.
        let widens_again = |path: &str, access: Access| {
            (self.ruled.iter()).any(|(item, (_, less))| {
                *less < Some(access)
                    && below(item, path)
                    && (self.ruled.iter())
                        .any(|(inner, (_, more))| *more > *less && below(inner, item))
            })
        };
        // The folders a place may be split at: every folder above an item the party holds a
        // rule on, their children found in one walk of the tree.
        let splits = (self.ruled.keys())
            .flat_map(|path| folders_of(path).into_iter().skip(1).chain([""]))
            .collect();
        let children = self.tree.children_of(splits);
        let mut places = Vec::new();
        while let Some((path, folder, access)) = open.pop() {
            if !widens_again(path, access) {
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

    /// The items held back inside `places` ([`Self::places`]): each item the party gets less of
    /// than a place around it reaches, with what it gets there, `None` for nothing. The mount
    /// keeps the place's reach off the item and all it holds.
    #[must_use]
    pub fn held_back(&self, places: &[(&'t str, bool, Access)]) -> Vec<(&'t str, Option<Access>)> {
        let mut held: Vec<(&'t str, Option<Access>)> = (self.ruled.iter())
            .filter(|(item, (_, access))| {
                (places.iter()).any(|(place, _, reach)| {
                    place != *item && below(item, place) && *access < Some(*reach)
                })
            })
            .map(|(item, (_, access))| (*item, *access))
            .collect();
        held.sort_unstable();
        held
    }
}

/// Whether `item` lies in the place `place`: below it, or anywhere for the whole tree's `""`.
fn below(item: &str, place: &str) -> bool {
    place.is_empty() || (item.strip_prefix(place)).is_some_and(|rest| rest.starts_with('/'))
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
/// above it or the tree's own records is final for both.
#[must_use]
pub fn reads_path_as(
    (whole, items): (&Party<'_>, &Party<'_>),
    (path, tree): (&str, &TreeIndex<'_>),
    context: &Context<'_>,
) -> bool {
    let [records, listing, _] = &tree.whole;
    let reading = [records.clone(), listing.clone()];
    let chain = tree.chain(path);
    let item = Item {
        whole: &reading,
        chain: &chain,
    };
    let refused = |party: &Party<'_>| party.denied_item(item, ActionKind::Read, context).is_some();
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
    /// Whether a workspace's policy holds a rule on an item of its tree: the list places that
    /// item by the path it stands at, which a write of the tree (a rename, a move, a new item)
    /// changes, so the list is to be made again at each write of a tree.
    pub follows_trees: bool,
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
    workspaces: impl IntoIterator<Item = &'a tilo_desktop_model::Workspace> + Clone,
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
    for workspace in workspaces.clone() {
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
            let places = reach.places();
            for capability in held_back(&reach, &places, (&grantee, &root, &id), until) {
                push_with_device(&mut capabilities, capability, acting.as_ref(), device);
            }
            for (place, _, access) in places {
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
        follows_trees: workspaces.into_iter().any(rules_an_item),
    }
}

/// Whether `workspace`'s policy holds a rule on an item of its tree.
fn rules_an_item(workspace: &tilo_desktop_model::Workspace) -> bool {
    (workspace.policy.grants.iter())
        .any(|grant| fs_protocol::file_action::node_of_scope(&grant.node).is_some())
}

/// What `reach`'s places reach, kept off each item below them that `grantee` gets less of
/// ([`TreeReach::held_back`]): off all of it for one they get nothing of, and down to reading for
/// one they only read. `root` is the workspace `workspace`'s place in the mount.
fn held_back(
    reach: &TreeReach<'_>,
    places: &[(&str, bool, Access)],
    (grantee, root, workspace): (&tilo_action_policy::Grantee, &str, &str),
    until: tilo_action_types::Lifetime,
) -> Vec<tilo_capabilities::CapOverride> {
    use tilo_capabilities::{CapOverride, Effect, Scope};
    (reach.held_back(places).into_iter())
        .map(|(item, access)| {
            let (effect, access) = match access {
                None => (Effect::WorkspaceFileExclusion, Access::Read),
                Some(access) => (Effect::Restrict, access),
            };
            CapOverride::new(
                grantee.clone(),
                Scope::FsPath(format!("{root}/{item}")),
                effect,
                access,
            )
            .with_id(format!("file-held:{workspace}:{grantee}:{item}"))
            .lasting(until)
        })
        .collect()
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

/// What one person sees of one workspace's files: what a files mount serving them shows, read
/// from the access list the mounts enforce ([`list`]) by the rule they apply
/// ([`tilo_fs::acl::WorkspaceAcl::visible`]), at the place this device lays the workspace out
/// at. What is outside the view is absent, as it is on a mount.
///
/// A share is given at a node, and the list names the path it stands at: the view keeps where
/// each shared node stood, and is read again from the tree once one stands elsewhere
/// ([`FilesView::follow`]), so another file taking a shared one's old name is never shown.
#[derive(Clone, Debug)]
pub struct FilesView {
    acl: tilo_fs::acl::WorkspaceAcl,
    person: [u8; 32],
    layout: tilo_fs::fs::layout::Layout,
    /// The workspace the view is read from: its policy and the grants its apps hold.
    workspace: tilo_desktop_model::Workspace,
    /// The person, as the workspace's policy names them.
    member: String,
    /// Each node a grant shares, with the path it stood at when the view was read (`None`: it
    /// was in no place of the tree).
    shared: Vec<(String, Option<String>)>,
    /// The earliest instant (Unix milliseconds) a grant the view was read under lapses at, from
    /// [`list`]: the view is read again once it passes, so a role read then is read as it stands
    /// afterwards. `None` while no grant of the workspace lapses.
    refresh_at: Option<u64>,
}

impl FilesView {
    /// What `member`, whose key is `person`, sees of `workspace`, its tree's nodes being `items`
    /// ([`items_of`]).
    fn read(
        workspace: tilo_desktop_model::Workspace,
        member: String,
        person: [u8; 32],
        layout: tilo_fs::fs::layout::Layout,
        items: &[(String, String, bool)],
    ) -> Self {
        let id = workspace.id().to_string();
        let shared = workspace
            .policy
            .grants
            .iter()
            .filter(|grant| grant.answer == Answer::Allow)
            .filter_map(|grant| fs_protocol::file_action::node_of_scope(&grant.node))
            .map(|node| {
                let path = items
                    .iter()
                    .find(|(id, ..)| id == node)
                    .map(|(_, path, _)| path.clone());
                (node.to_owned(), path)
            })
            .collect();
        let trees = BTreeMap::from([(id, items.to_vec())]);
        let listed = list([&workspace], &member, None, &trees);
        Self {
            acl: tilo_fs::acl::WorkspaceAcl::from_capabilities(
                person,
                &listed.authority.capabilities,
                &[],
                None,
            ),
            refresh_at: listed.refresh_at,
            person,
            layout,
            workspace,
            member,
            shared,
        }
    }

    /// Whether the view holds `path`, a path of the workspace's tree with no leading slash.
    #[must_use]
    pub fn shows(&self, path: &str) -> bool {
        self.acl
            .visible(&self.person, &self.layout.device_path(&format!("/{path}")))
    }

    /// This view as `tree` stands now: itself while every shared node stands where it did and no
    /// grant the view was read under has lapsed, and read again from `tree` once one was renamed,
    /// moved or taken away, or [`Self::refresh_at`] passed.
    #[must_use]
    pub fn follow(&self, tree: &tilo_fs::namespace::Namespace) -> Option<Self> {
        let stands = self
            .shared
            .iter()
            .all(|(node, was)| item_path(tree, node).as_ref() == was.as_ref());
        let lapsed = self
            .refresh_at
            .is_some_and(|at| tilo_clock::unix_now_ms() >= at);
        (lapsed || !stands).then(|| {
            Self::read(
                self.workspace.clone(),
                self.member.clone(),
                self.person,
                self.layout.clone(),
                &items_of(tree),
            )
        })
    }
}

/// Where `node` stands in `tree` now, with no leading slash: `None` when it is in no place.
fn item_path(tree: &tilo_fs::namespace::Namespace, node: &str) -> Option<String> {
    tree.entry_for_node(node)?;
    tree.path_for_id(node)
        .map(|path| path.trim_start_matches('/').to_owned())
}

/// Every node of `tree` as `(id, path, folder)`, the node a share of it is given at with the path
/// it stands at now, so a grant on the node reaches its place in the mount.
fn items_of(tree: &tilo_fs::namespace::Namespace) -> Vec<(String, String, bool)> {
    let mut items = Vec::new();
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
    items
}

/// The path within `workspace`'s tree, with no leading slash, of `path` as the workspace files
/// mount names it, where this device lays each workspace out
/// ([`tilo_fs::fs::layout::Layout`]): the mount's paths the access list grants
/// ([`list`]) are read the same way. `None` for a path that is no plain path below the mount,
/// one of the device's own folders beside the trees, or one in another workspace's tree.
#[must_use]
pub fn tree_path(path: &std::path::Path, workspace: &str) -> Option<String> {
    let below = path.strip_prefix(WORKSPACE_FILES).ok()?;
    let mut device = String::new();
    for component in below.components() {
        let std::path::Component::Normal(name) = component else {
            return None;
        };
        device.push('/');
        device.push_str(name.to_str()?);
    }
    let layout = tilo_fs::fs::layout::Layout::default();
    layout.serve(workspace).ok()?;
    let tree = layout.tree_path(if device.is_empty() { "/" } else { &device })?;
    Some(tree.trim_matches('/').to_owned())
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

    /// What `person` sees of `workspace`'s files now ([`FilesView`]): the view a files mount
    /// serving them would show, decided by the workspace's policy and grants as this device
    /// holds them.
    ///
    /// # Errors
    /// This device does not hold the workspace's policy, or `person` is no person's key.
    pub async fn files_view(
        &self,
        workspace: tilo_server_protocol::WorkspaceId,
        person: &str,
    ) -> Result<FilesView, String> {
        let id = workspace.to_string();
        let key = person_key(person).ok_or_else(|| format!("{person:?} is no person's key"))?;
        let parsed = tilo_desktop_model::WorkspaceId::parse(&id)
            .ok_or_else(|| format!("{id:?} is no workspace's id"))?;
        let policy = self
            .policy_of(&id)
            .await
            .ok_or_else(|| format!("this device does not hold the policy of {id}"))?;
        let mut held = tilo_desktop_model::Workspace::new(parsed, "");
        held.policy = policy;
        held.sandbox = self.sandbox_of(&id).await;
        let layout = tilo_fs::fs::layout::Layout::default();
        layout.serve(&id)?;
        let items = self.tree_items(workspace).await.unwrap_or_default();
        Ok(FilesView::read(
            held,
            person.to_owned(),
            key,
            layout,
            &items,
        ))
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
                items = items_of(tree);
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

    /// A path with a doubled, leading or trailing `/` names the item the tree resolves it to, and
    /// is decided as that item: it never reads past a Deny as some folder above it.
    #[test]
    fn a_path_spelled_with_extra_slashes_is_decided_as_its_item() {
        let (mut workspace, tree) =
            shared_trip(&[("deny:private", "record:private", Answer::Deny, false)]);
        workspace
            .policy
            .members
            .insert(PERSON.to_owned(), Role::Viewer.into());
        workspace.policy = workspace.policy.clone().with_current_roles();
        let id = workspace.id().to_string();
        let context = Context::at_time(tilo_clock::wall());
        let index = TreeIndex::new(&id, &tree);
        let reach = TreeReach::of_member(&workspace.policy, PERSON, &index, &context);
        for path in [
            "Trip//private/secret.md",
            "Trip/private//secret.md",
            "/Trip/private",
            "Trip/private/",
            "Trip//private",
            " Trip/private ",
        ] {
            assert_eq!(reach.access(path), None, "{path} reads past the Deny");
            assert!(!reach.shows(path), "{path} shows past the Deny");
            assert!(
                !reads_path(&workspace.policy, PERSON, path, &index, &context),
                "{path} reads past the Deny"
            );
        }
        assert!(
            reach.shows("Trip//notes.md"),
            "the rest of the folder reads"
        );
    }

    /// A Deny over the tree's records (on the Files app) is final for every way an item is read:
    /// a share of a folder lets the person into it neither for a reading nor for the mount.
    #[test]
    fn a_deny_over_files_outranks_a_share_for_every_reader() {
        let (mut workspace, tree) =
            shared_trip(&[("share:trip", "record:trip", Answer::Allow, false)]);
        let id = workspace.id().to_string();
        workspace.policy.grants.push(tilo_action_policy::Grant::new(
            "deny:files",
            Grantee::person(PERSON),
            tilo_action_policy::TreePath::workspace(&id).app(fs_protocol::tree::FILES_APP),
            tilo_action_types::KindSet::READ,
            Answer::Deny,
            Grantee::person("owner"),
        ));
        let context = Context::at_time(tilo_clock::wall());
        let index = TreeIndex::new(&id, &tree);
        let party = workspace.policy.party(PERSON);
        assert!(!reads_path_as(
            (&party, &party),
            ("Trip/notes.md", &index),
            &context
        ));
        let reach = TreeReach::of_member(&workspace.policy, PERSON, &index, &context);
        assert_eq!(
            reach.access("Trip/notes.md"),
            None,
            "the share reads past it"
        );
        assert!(!person_reads(&workspace, &tree, "Trip/notes.md"));
    }

    /// A Deny on one folder keeps only that folder from a member whose role is over the whole
    /// workspace: they still write at the top of the workspace and beside the folder, what is
    /// made there after the list was made included, and the folder stays kept from them.
    #[test]
    fn a_deny_on_one_folder_leaves_the_rest_of_the_workspace_whole() {
        let (mut workspace, tree) =
            shared_trip(&[("deny:private", "record:private", Answer::Deny, false)]);
        workspace
            .policy
            .members
            .insert(PERSON.to_owned(), Role::Editor.into());
        workspace.policy = workspace.policy.clone().with_current_roles();
        for later in ["made-later.md", "Trip/made-later.md", "Old/made-later.md"] {
            assert!(
                person_writes(&workspace, &tree, later),
                "{later} is not written"
            );
        }
        assert!(!person_reads(&workspace, &tree, "Trip/private"));
        assert!(!person_reads(
            &workspace,
            &tree,
            "Trip/private/made-later.md"
        ));
        assert!(!person_writes(
            &workspace,
            &tree,
            "Trip/private/made-later.md"
        ));
    }

    /// Paging a folder with an entry kept from the reader: every page is full until the last,
    /// the pages together are exactly what shows, once each, and each counts only that.
    #[test]
    fn pages_of_a_folder_hold_exactly_what_shows() {
        let (mut workspace, mut tree) =
            shared_trip(&[("deny:private", "record:private", Answer::Deny, false)]);
        workspace
            .policy
            .members
            .insert(PERSON.to_owned(), Role::Viewer.into());
        workspace.policy = workspace.policy.clone().with_current_roles();
        tree.extend(
            (0..10_000).map(|at| (format!("record:n{at}"), format!("Trip/n{at:05}"), false)),
        );
        let id = workspace.id().to_string();
        let context = Context::at_time(tilo_clock::wall());
        let index = TreeIndex::new(&id, &tree);
        let reach = TreeReach::of_member(&workspace.policy, PERSON, &index, &context);
        let held: Vec<String> = (tree.iter())
            .filter(|(_, path, _)| parent_of(path) == "Trip")
            .map(|(_, path, _)| path.clone())
            .collect();
        let reads = std::cell::Cell::new(0);
        let mut read = |arguments: &Arguments| {
            reads.set(reads.get() + 1);
            let at =
                |key| usize::try_from(arguments.get(key).and_then(Value::as_u64).unwrap()).unwrap();
            let (from, limit) = (at("from").min(held.len()), at("limit").min(MOST_LISTED));
            let to = from.saturating_add(limit).min(held.len());
            let entries: Vec<Value> = held[from..to]
                .iter()
                .map(|path| serde_json::json!({ "path": path }))
                .collect();
            Ok(serde_json::json!({
                "folder": "Trip", "entries": entries, "from": from,
                "next": (to < held.len()).then_some(to), "total": held.len(),
            }))
        };
        let mut seen = Vec::new();
        let mut from = 0;
        loop {
            let asked = Arguments::from_iter([
                ("folder".to_owned(), "Trip".into()),
                ("from".to_owned(), from.into()),
                ("limit".to_owned(), 150.into()),
            ]);
            reads.set(0);
            let page = reach.list(&asked, &mut read).unwrap();
            assert_eq!(page["total"], 10_001);
            if from == 0 {
                assert!(
                    reads.get() <= 2,
                    "the first page read {} pages",
                    reads.get()
                );
            }
            let entries = page["entries"].as_array().unwrap();
            seen.extend(
                entries
                    .iter()
                    .map(|entry| entry["path"].as_str().unwrap().to_owned()),
            );
            match page["next"].as_u64() {
                Some(next) => {
                    assert_eq!(entries.len(), 150, "a page before the last is full");
                    from = usize::try_from(next).unwrap();
                }
                None => break,
            }
        }
        let shown: Vec<String> = held
            .into_iter()
            .filter(|path| path != "Trip/private")
            .collect();
        assert_eq!(seen, shown);
    }

    /// A tree as the workspace keeps it: `Trip` with `notes.md` and the folder `private`, which
    /// holds `secret.md`. A Deny keeps `private` from [`PERSON`], a viewer of the whole workspace.
    struct Kept {
        tree: tilo_fs::namespace::Namespace,
        policy: WorkspacePolicy,
        id: String,
    }

    impl Kept {
        fn new() -> Self {
            let mut tree = tilo_fs::namespace::Namespace::new("server").unwrap();
            tree.make_folder("", "Trip", 1).unwrap();
            tree.make_folder("Trip", "private", 1).unwrap();
            let hash = hex::encode([7_u8; 32]);
            for (to, name) in [("Trip", "notes.md"), ("Trip/private", "secret.md")] {
                tree.put_files(&[tilo_fs::namespace::FileToPut {
                    to,
                    name,
                    hash: &hash,
                    size: 1,
                    mtime: 1,
                }])
                .unwrap();
            }
            let id = tilo_desktop_model::WorkspaceId::new().to_string();
            let mut policy = WorkspacePolicy::new(id.clone(), "owner");
            policy
                .members
                .insert(PERSON.to_owned(), Role::Viewer.into());
            policy = policy.with_current_roles();
            let mut kept = Self { tree, policy, id };
            let private = kept.node("Trip/private");
            kept.policy.grants.push(tilo_action_policy::Grant::new(
                "deny:private",
                Grantee::person(PERSON),
                fs_protocol::file_action::node_scope(&kept.id, &private),
                tilo_action_types::KindSet::ALL,
                Answer::Deny,
                Grantee::person("owner"),
            ));
            kept
        }

        fn node(&mut self, path: &str) -> String {
            let ino = self.tree.resolve_path_ino(path).unwrap();
            self.tree.id_for_ino(ino).unwrap().to_owned()
        }

        /// What Files' `list` answers with `arguments`, as the tree answers it.
        fn read(&mut self, arguments: &Arguments) -> Result<Value, String> {
            super::super::opened::reads::listing(&mut self.tree, arguments)
        }

        /// What [`PERSON`]'s `list` with `arguments` answers: the tree's items and its trash read
        /// as the readings read them, then the list as they see it.
        fn listed(&mut self, arguments: &Value) -> Result<Value, String> {
            let trash = trashed(&mut |asked| self.read(asked)).unwrap();
            let mut items = Vec::new();
            for node in self.tree.live_node_ids() {
                if let (Some(entry), Some(path)) = (
                    self.tree.entry_for_node(&node),
                    self.tree.path_for_id(&node),
                ) {
                    let folder = entry.kind == tilo_fs::namespace::NodeKind::Dir;
                    items.push((node, path.trim_start_matches('/').to_owned(), folder));
                }
            }
            let index = TreeIndex::new(&self.id, &items).with_trash(&trash);
            let context = Context::at_time(tilo_clock::wall());
            let policy = self.policy.clone();
            let reach = TreeReach::of_member(&policy, PERSON, &index, &context);
            let arguments = arguments.as_object().unwrap().clone();
            reach.list(&arguments, &mut |asked| self.read(asked))
        }

        fn trash(&mut self, folder: &str, entry: &str) {
            self.tree
                .trash_entries(folder, &[entry.to_owned()])
                .unwrap();
        }
    }

    /// A folder a Deny keeps from the reader is refused in the very words a missing one is,
    /// however its path is spelled: the tree's own refusal of a path it does not take, or of a
    /// folder that is not there, never one of its own.
    #[test]
    fn a_denied_folder_is_refused_as_a_missing_one_however_it_is_spelled() {
        let mut kept = Kept::new();
        for (denied, missing) in [
            ("Trip/private", "Trip/nowhere"),
            ("/Trip/private", "/Trip/nowhere"),
            ("Trip//private", "Trip//nowhere"),
            ("Trip/private/", "Trip/nowhere/"),
            ("Trip/private/deeper", "Trip/nowhere/deeper"),
            (" Trip/private ", " Trip/nowhere "),
        ] {
            let asked = |folder: &str| serde_json::json!({ "folder": folder, "from": 0 });
            let refused = kept.listed(&asked(denied)).unwrap_err();
            let absent = kept.listed(&asked(missing)).unwrap_err();
            assert_eq!(
                refused,
                absent.replace("nowhere", "private"),
                "{denied:?} answers unlike {missing:?}"
            );
        }
        let page = kept
            .listed(&serde_json::json!({ "folder": "Trip" }))
            .unwrap();
        assert_eq!(page["total"], 1, "{page}");
    }

    /// A file a Deny keeps from the reader is refused as the tree refuses a missing one: by the
    /// folder kept from them, as the tree names the first part of a path it lacks.
    #[test]
    fn a_denied_file_is_refused_as_a_missing_one() {
        let mut kept = Kept::new();
        let trash = Vec::new();
        let items: Vec<TreeItem> = [
            ("Trip", true),
            ("Trip/notes.md", false),
            ("Trip/private", true),
            ("Trip/private/secret.md", false),
        ]
        .into_iter()
        .map(|(path, folder)| (kept.node(path), path.to_owned(), folder))
        .collect();
        let index = TreeIndex::new(&kept.id, &items).with_trash(&trash);
        let context = Context::at_time(tilo_clock::wall());
        let reach = TreeReach::of_member(&kept.policy, PERSON, &index, &context);
        for (denied, missing) in [
            ("Trip/private/secret.md", "Trip/nowhere/secret.md"),
            ("Trip//private/secret.md", "Trip//nowhere/secret.md"),
            ("Trip/private", "Trip/nowhere"),
            ("/Trip/private", "/Trip/nowhere"),
        ] {
            let arguments = |file: &str| {
                Arguments::from_iter([("file".to_owned(), Value::String(file.to_owned()))])
            };
            let refused = reach.reads_text(&arguments(denied)).unwrap_err();
            let absent = kept.tree.file_at(missing).unwrap_err();
            assert_eq!(
                refused,
                absent.replace("nowhere", "private"),
                "{denied:?} answers unlike {missing:?}"
            );
        }
        assert_eq!(
            reach.reads_text(&Arguments::from_iter([(
                "file".to_owned(),
                Value::String("Trip/notes.md".to_owned()),
            )])),
            Ok(())
        );
    }

    /// A trashed entry is decided by its node and the folders it was deleted from: an entry of a
    /// denied folder trashed before the folder was stays out of the trash, and so does a trashed
    /// denied folder with another folder of its name in its old place.
    #[test]
    fn a_trashed_entry_is_decided_by_the_folders_it_was_deleted_from() {
        let mut kept = Kept::new();
        kept.trash("Trip", "notes.md");
        kept.trash("Trip/private", "secret.md");
        kept.trash("Trip", "private");
        kept.tree.make_folder("Trip", "private", 2).unwrap();
        let names = |page: &Value| -> Vec<String> {
            (page["entries"].as_array().unwrap().iter())
                .map(|entry| entry["name"].as_str().unwrap().to_owned())
                .collect()
        };
        let trash = kept.listed(&serde_json::json!({ "trash": true })).unwrap();
        assert_eq!(names(&trash), ["notes.md"], "{trash}");
        assert_eq!(trash["total"], 1);
        let folder = kept
            .listed(&serde_json::json!({ "folder": "Trip" }))
            .unwrap();
        assert_eq!(
            names(&folder),
            ["private"],
            "the new folder of its name reads: {folder}"
        );
    }

    /// A folder whose names are not all UTF-8 pages without a gap or a repeat: the place of
    /// each entry among what shows is its place in the pages the tree lists.
    #[test]
    fn pages_of_names_that_are_not_utf8_hold_each_entry_once() {
        let mut kept = Kept::new();
        let trip = kept.tree.resolve_path_ino("Trip").unwrap();
        for at in 0..300_u32 {
            let name = if at % 3 == 0 {
                [b"\xff".as_slice(), format!("{at:03}").as_bytes()].concat()
            } else {
                format!("n{at:03}").into_bytes()
            };
            kept.tree.create_file(trip, name, None, 0, 1).unwrap();
        }
        let all = kept
            .read(&Arguments::from_iter([(
                "folder".to_owned(),
                "Trip".into(),
            )]))
            .unwrap();
        let held = usize::try_from(all["total"].as_u64().unwrap()).unwrap();
        let mut seen = Vec::new();
        let mut from = 0;
        loop {
            let page = kept
                .listed(&serde_json::json!({ "folder": "Trip", "from": from, "limit": 70 }))
                .unwrap();
            assert_eq!(page["total"], held - 1, "{}", page["total"]);
            seen.extend(
                (page["entries"].as_array().unwrap().iter())
                    .map(|entry| entry["id"].as_str().unwrap().to_owned()),
            );
            match page["next"].as_u64() {
                Some(next) => from = usize::try_from(next).unwrap(),
                None => break,
            }
        }
        let mut once = seen.clone();
        once.sort();
        once.dedup();
        assert_eq!(once.len(), seen.len(), "an entry is listed twice");
        assert_eq!(seen.len(), held - 1, "an entry is skipped");
    }

    /// A path of the files mount is in a workspace's tree only at the place the device lays
    /// that workspace out: the device's own folders beside it, another workspace's tree and a
    /// path that climbs out are in none.
    #[test]
    fn a_mount_path_is_in_a_tree_only_where_the_device_lays_it_out() {
        let workspace = tilo_desktop_model::WorkspaceId::new().to_string();
        let other = tilo_desktop_model::WorkspaceId::new().to_string();
        let at = |path: String| tree_path(std::path::Path::new(&path), &workspace);
        let trees = tilo_paths::WORKSPACE_TREES_DIR;
        assert_eq!(
            at(format!("{WORKSPACE_FILES}/{trees}/{workspace}")),
            Some(String::new())
        );
        assert_eq!(
            at(format!("{WORKSPACE_FILES}/{trees}/{workspace}/Inbox/sub")),
            Some("Inbox/sub".to_owned())
        );
        for outside in [
            WORKSPACE_FILES.to_owned(),
            format!("{WORKSPACE_FILES}/Inbox"),
            format!("{WORKSPACE_FILES}/{trees}"),
            format!("{WORKSPACE_FILES}/{trees}/{other}/Inbox"),
            format!("{WORKSPACE_FILES}/{trees}/{workspace}/../{other}"),
            format!("{WORKSPACE_FILES}x/{trees}/{workspace}"),
        ] {
            assert_eq!(at(outside.clone()), None, "{outside}");
        }
    }

    /// A grant that lapses narrows the list every role in the workspace is read from, so the view
    /// is made again once it does: a member's lasting role is still shown what it may read, where
    /// the list read while the grant was live would have lapsed with it.
    #[test]
    fn a_view_is_read_again_once_a_time_limited_grant_of_the_workspace_lapses() {
        use tilo_clock::testing::with_wall;
        use tilo_clock::time::{Duration, UNIX_EPOCH};

        const MEMBER: &str = "4444444444444444444444444444444444444444444444444444444444444444";
        const VISITOR: &str = "5555555555555555555555555555555555555555555555555555555555555555";
        let at_ms = 1_800_000_000_000;
        let until_ms = at_ms + 60_000;
        let later_ms = at_ms + 120_000;
        let wall = |ms| UNIX_EPOCH + Duration::from_millis(ms);

        let mut workspace = Workspace::new(tilo_desktop_model::WorkspaceId::new(), "Home");
        let id = workspace.id().to_string();
        let mut policy = tilo_action_policy::WorkspacePolicy::new(id.clone(), "owner");
        policy.add_member(MEMBER, Role::Viewer);
        // A visitor let into the workspace until a moment: the list is read again then, and the
        // member's own role lasts past it.
        policy.grants.push(
            tilo_action_policy::Grant::new(
                "visit",
                Grantee::person(VISITOR),
                tilo_action_policy::TreePath::workspace(&id),
                tilo_action_types::KindSet::READ,
                Answer::Allow,
                Grantee::person("owner"),
            )
            .with_lifetime(Lifetime::Until(until_ms)),
        );
        workspace.policy = policy;
        let items = vec![("record:plan".to_owned(), "plan.md".to_owned(), false)];
        let layout = tilo_fs::fs::layout::Layout::default();
        layout.serve(&id).expect("the view serves the workspace");
        let key = person_key(MEMBER).expect("a person's key");

        let view = with_wall(wall(at_ms), || {
            FilesView::read(workspace, MEMBER.to_owned(), key, layout, &items)
        });
        assert!(
            view.shows("plan.md"),
            "the member reads while the grant is live"
        );

        let tree = tilo_fs::namespace::Namespace::new("view-refresh").expect("a tree");
        let again = with_wall(wall(later_ms), || view.follow(&tree));
        let again = again.expect("the view is read again once the grant it was read under lapses");
        assert!(
            again.shows("plan.md"),
            "the member's role lasts, so what it lets them read is still shown"
        );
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
