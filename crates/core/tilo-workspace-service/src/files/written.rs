//! The items of a workspace's tree a change writes and reads, as its caller is asked about them
//! ([`FilesConfirm`](tilo_broker_core::services::FilesConfirm)): each by its node, then each
//! folder's above it, nearest first. The tree's items are no nodes below one another, so a rule
//! on a folder reaches what it holds only through these folders.

use std::collections::HashSet;

use fs_protocol::tree::{ROOT_ID, WRITE_FILE};
use serde_json::{Map, Value};
use tilo_broker_core::services::{FilesConfirm, FilesItems};
use tilo_fs::namespace::{Hiding, Namespace};

use super::archives::joined;
use super::changes::{COMPRESS, EXTRACT, folder, listed, word};

/// The item at `path`, a path in the workspace: the node of each part of it that is there,
/// nearest first. One not there yet is named by the folders it goes into.
pub(in crate::files) fn at_path(tree: &Namespace, path: &str) -> Vec<String> {
    let mut at = ROOT_ID.to_owned();
    let mut chain = Vec::new();
    for name in path.split('/').filter(|name| !name.trim().is_empty()) {
        let Some(child) = tree.child_id_named(&at, name.trim()) else {
            break;
        };
        chain.push(child.clone());
        at = child;
    }
    chain.reverse();
    chain
}

/// The item at `path` and each one below it, as a copy or an archive of it reads them.
fn with_all_below(tree: &Namespace, path: &str) -> Vec<Vec<String>> {
    let chain = at_path(tree, path);
    let mut chains = inside(tree, &chain);
    chains.push(chain);
    chains
}

/// Everything inside the item `chain` names (its node, then each folder's above it), each by its
/// node and then each folder's above it up through `chain`'s: what putting it in the trash or
/// deleting it takes along.
fn inside(tree: &Namespace, chain: &[String]) -> Vec<Vec<String>> {
    let Some(top) = chain.first() else {
        return Vec::new();
    };
    let mut below = tree.chains_below(top);
    for inner in &mut below {
        inner.extend(chain.iter().cloned());
    }
    below
}

/// The item `id` of the trash, then the folders it was deleted from
/// ([`Namespace::deleted_from`]), where it goes back to.
fn from_trash(tree: &Namespace, id: &str) -> Vec<String> {
    let mut chain = vec![id.to_owned()];
    chain.extend(tree.deleted_from(id));
    chain
}

/// The entries of the trash `entries` name, by the key the trash answered or the name they had.
fn in_trash(tree: &Namespace, entries: &[String]) -> Vec<String> {
    let trashed = tree.directly_trashed();
    (entries.iter())
        .flat_map(|entry| {
            trashed.iter().filter(move |id| {
                *id == entry
                    || tree
                        .node_parent_name(id)
                        .is_some_and(|(_, name)| name.as_bytes() == entry.as_bytes())
            })
        })
        .cloned()
        .collect()
}

/// The items of the tree a change writes and reads ([`FilesItems`]).
pub(super) struct Items {
    writes: Option<Vec<Vec<String>>>,
    reads: Vec<Vec<String>>,
    taken: Vec<Vec<String>>,
}

impl Items {
    /// The items as the caller is asked about them.
    fn asked(&self) -> FilesItems<'_> {
        FilesItems {
            writes: self.writes.as_deref(),
            reads: &self.reads,
            taken: &self.taken,
        }
    }

    /// `tree` with what `confirm` answers the caller may not read of these items read as
    /// missing, once `confirm` lets the change go ahead.
    pub(super) fn confirmed<'t>(
        &self,
        tree: &'t mut Namespace,
        confirm: &FilesConfirm<'_>,
    ) -> Result<Hiding<'t>, String> {
        let unread: HashSet<String> = confirm(self.asked())?.into_iter().collect();
        Ok(tree.hiding(unread))
    }
}

/// What the archive `compress` packs of `tree`, or the one `extract` unpacks, reads:
/// `entries` of `folder` with all they hold, or the archive `entry`.
pub(super) fn read_by_archive(
    tree: &Namespace,
    verb: &str,
    arguments: &Map<String, Value>,
) -> Items {
    let named = folder(arguments, "folder").unwrap_or_default();
    let reads = match verb {
        COMPRESS => (listed(arguments, "entries").unwrap_or_default().iter())
            .flat_map(|entry| with_all_below(tree, &joined(&named, entry)))
            .collect(),
        _ => vec![at_path(
            tree,
            &joined(&named, &word(arguments, "entry").unwrap_or_default()),
        )],
    };
    Items {
        writes: Some(Vec::new()),
        reads,
        taken: Vec::new(),
    }
}

/// The items Files' `verb` with `arguments` writes and reads of `tree`; it writes any item, as
/// taking back an earlier change may, for a verb that names none. Arguments the verb refuses
/// name what they name here, and the verb refuses them after.
pub(super) fn by_verb(tree: &Namespace, verb: &str, arguments: &Map<String, Value>) -> Items {
    let named = |key| folder(arguments, key).unwrap_or_default();
    let word = |key| word(arguments, key).unwrap_or_default();
    let listed = |key| listed(arguments, key).unwrap_or_default();
    let at = |folder: &str, name: &str| at_path(tree, &joined(folder, name));
    let mut taken = Vec::new();
    let (writes, reads) = match verb {
        "new-folder" => (vec![at(&named("parent"), &word("name"))], Vec::new()),
        // A renamed or moved entry is read where it was and written at both ends.
        "rename" => {
            let folder = named("folder");
            let entry = at(&folder, &word("entry"));
            (vec![entry.clone(), at(&folder, &word("name"))], vec![entry])
        }
        // A moved entry leaves its folder and goes into another, under the same name.
        "move" => {
            let (from, to, entries) = (named("from"), named("to"), listed("entries"));
            let moved: Vec<Vec<String>> = entries.iter().map(|entry| at(&from, entry)).collect();
            let going = entries.iter().map(|entry| {
                let name = entry.rsplit('/').next().unwrap_or(entry);
                at(&to, name)
            });
            (moved.iter().cloned().chain(going).collect(), moved)
        }
        "copy-into" => {
            let from = named("from");
            let copied = (listed("entries").iter())
                .flat_map(|entry| with_all_below(tree, &joined(&from, entry)))
                .collect();
            (vec![at_path(tree, &named("to"))], copied)
        }
        "trash" => {
            let folder = named("folder");
            let trashed: Vec<Vec<String>> = (listed("entries").iter())
                .map(|entry| at(&folder, entry))
                .collect();
            taken = trashed
                .iter()
                .flat_map(|chain| inside(tree, chain))
                .collect();
            (trashed.clone(), trashed)
        }
        "restore" | "purge" => {
            let ids = match arguments.get("all") {
                Some(Value::Bool(true)) if verb == "purge" => tree.directly_trashed(),
                _ => in_trash(tree, &listed("entries")),
            };
            let chains: Vec<Vec<String>> = ids.iter().map(|id| from_trash(tree, id)).collect();
            if verb == "purge" {
                taken = chains
                    .iter()
                    .flat_map(|chain| inside(tree, chain))
                    .collect();
            }
            (chains.clone(), chains)
        }
        WRITE_FILE => (vec![at(&named("folder"), &word("name"))], Vec::new()),
        COMPRESS => {
            let packed = read_by_archive(tree, verb, arguments).reads;
            (vec![at(&named("folder"), &word("name"))], packed)
        }
        EXTRACT => {
            let archive = read_by_archive(tree, verb, arguments).reads;
            (vec![at_path(tree, &word("to"))], archive)
        }
        _ => {
            return Items {
                writes: None,
                reads: Vec::new(),
                taken: Vec::new(),
            };
        }
    };
    Items {
        writes: Some(writes),
        reads,
        taken,
    }
}
