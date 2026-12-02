//! A workspace folder's own history: the changes of the tree its files are, as the rows
//! History lists them.
//!
//! Every change of a file or folder is one of the tree's actions ([`fs_protocol::FileAction`]),
//! written into the document of the chunk the node lives in and named as every resource's
//! change is: what it did, on which node, and who did it (the person, or the agent session
//! that wrote for them). A folder's History reads those changes the way any resource's
//! History reads its document's ([`super::HistorySource`]), one chunk's document at a time,
//! and names each node by the path the whole tree gives it now. A file's History is the
//! changes that touched its node: those whose item is the node, and the changes of a group (a
//! copy's window of files is one change) whose operations wrote it, each listed as that file's
//! own row.

use std::collections::BTreeSet;

use automerge::{AutoCommit, ChangeHash};
use fs_protocol::files::{FileDocumentId, TreeChunk};

use crate::history_source::{AuthorDirectory, HistorySource};
use crate::widget::history::HistoryEntry;

/// How many of a folder's changes [`entries`] lists at most: the newest. A folder can
/// hold more changes than one history pane shows, and the pane is what bounds it.
pub const LIMIT: usize = 500;

/// The documents a folder's changes are read from: the workspace's tree, its own document
/// (chunk 0) and each chunk of it.
pub trait FolderChunks {
    /// The whole tree as its documents hold it, every chunk's nodes together: what names
    /// each file and walks its path. `None` when the tree cannot be read now.
    fn tree(&self) -> Option<fs_protocol::tree::Tree>;

    /// The chunks whose documents hold the nodes of `tree`: each node lives in the chunk its
    /// document id names ([`FileDocumentId::chunk`]).
    fn chunks(&self, tree: &fs_protocol::tree::Tree) -> BTreeSet<TreeChunk> {
        tree.nodes
            .values()
            .filter_map(|node| node.document_id)
            .map(|document| document.chunk())
            .collect()
    }

    /// Read the document of chunk `chunk`. `None` when it cannot be read now.
    fn read_chunk<T>(&self, chunk: TreeChunk, read: impl FnOnce(&AutoCommit) -> T) -> Option<T>;
}

/// One change a folder's History lists, with the document it is kept in: what an undo or a
/// restore of it is applied to.
#[derive(Clone, Debug)]
pub struct FolderChange {
    /// The chunk whose document holds the change.
    pub chunk: TreeChunk,
    /// The change itself.
    pub hash: ChangeHash,
    /// The node it acted on, when it acted on one.
    pub node: Option<String>,
    /// Its row.
    pub entry: HistoryEntry,
}

/// Every change `folder` holds, oldest first, the newest [`LIMIT`] of them: each
/// node named by its path, and authored by whoever the change names.
#[must_use]
pub fn entries<R: FolderChunks>(folder: &R, authors: &AuthorDirectory) -> Vec<HistoryEntry> {
    changes(folder, authors, None)
        .into_iter()
        .map(|change| change.entry)
        .collect()
}

/// The changes `folder` holds, oldest first, the newest [`LIMIT`] of them; only
/// those of the file whose document id is `file`, when one is given.
#[must_use]
pub fn changes<R: FolderChunks>(
    folder: &R,
    authors: &AuthorDirectory,
    file: Option<FileDocumentId>,
) -> Vec<FolderChange> {
    let Some(tree) = folder.tree() else {
        return Vec::new();
    };
    let focus = match file {
        Some(file) => match tree
            .nodes
            .iter()
            .find(|(_, node)| node.document_id == Some(file))
        {
            Some((id, _)) => Some(id.clone()),
            None => return Vec::new(),
        },
        None => None,
    };
    let chunks = match file {
        Some(file) => BTreeSet::from([file.chunk()]),
        None => folder.chunks(&tree),
    };
    let source = HistorySource::new()
        .with_authors(authors.clone())
        .with_max_entries(LIMIT)
        .without_resource_genesis();
    let mut listed = Vec::new();
    for chunk in chunks {
        let Some((rows, touched)) = folder.read_chunk(chunk, |doc| {
            let rows = chunk_changes(&source, doc);
            let touched = focus.as_ref().map(|_| {
                let of_many: Vec<ChangeHash> = rows
                    .iter()
                    .filter(|(_, entry)| {
                        entry
                            .context
                            .as_ref()
                            .is_some_and(|context| context.item.is_none())
                    })
                    .map(|(hash, _)| *hash)
                    .collect();
                touched_nodes(doc, &of_many)
            });
            (rows, touched)
        }) else {
            continue;
        };
        for (hash, mut entry) in rows {
            let item = entry
                .context
                .as_ref()
                .and_then(|context| context.item.as_ref())
                .map(|item| item.id.clone());
            let node = match (&focus, item) {
                (None, item) => item,
                (Some(focus), Some(item)) if item == *focus => Some(item),
                (Some(_), Some(_)) => continue,
                // A change of many nodes, listed in a file's History when it wrote that file: as
                // what it did to the file.
                (Some(focus), None) => {
                    let Some(made) = touched
                        .as_ref()
                        .and_then(|touched| touched.get(&hash))
                        .and_then(|nodes| nodes.get(focus))
                    else {
                        continue;
                    };
                    entry = as_change_of(entry, focus, *made);
                    Some(focus.clone())
                }
            };
            listed.push(FolderChange {
                chunk,
                hash,
                entry: named_by_path(entry, &tree),
                node,
            });
        }
    }
    listed.sort_by_key(|change| (change.entry.timestamp, change.entry.id.0));
    if listed.len() > LIMIT {
        listed.drain(..listed.len().saturating_sub(LIMIT));
    }
    listed
}

/// The nodes each of the changes `hashes` of `doc` wrote, read from its operations, each with
/// whether the change made it: a node put in the chunk's map of nodes, or anything of a node at
/// any depth. What a file's History reads a change of many nodes by, whose entry names none of
/// them.
fn touched_nodes(
    doc: &AutoCommit,
    hashes: &[ChangeHash],
) -> std::collections::HashMap<ChangeHash, std::collections::HashMap<String, bool>> {
    use automerge::ReadDoc as _;
    let mut touched = std::collections::HashMap::new();
    if hashes.is_empty() {
        return touched;
    }
    let Ok(Some((automerge::Value::Object(_), nodes))) =
        doc.get(automerge::ROOT, fs_protocol::tree::NODES_KEY)
    else {
        return touched;
    };
    // Every object of a node, by the operation that made it.
    let mut owner: std::collections::HashMap<(u64, automerge::ActorId), String> =
        std::collections::HashMap::new();
    for item in doc.map_range(&nodes, ..) {
        let node = item.key.to_string();
        let mut objects = vec![item.id()];
        while let Some(object) = objects.pop() {
            if let automerge::ObjId::Id(counter, actor, _) = &object {
                owner.insert((*counter, actor.clone()), node.clone());
            }
            objects.extend(doc.values(&object).filter_map(|(value, id)| {
                matches!(value, automerge::Value::Object(_)).then_some(id)
            }));
        }
    }
    let nodes = match &nodes {
        automerge::ObjId::Id(counter, actor, _) => Some((*counter, actor.clone())),
        automerge::ObjId::Root => None,
    };
    let committed = doc.committed_document();
    for change in hashes
        .iter()
        .filter_map(|hash| committed.get_change_by_hash(hash))
    {
        let mut wrote: std::collections::HashMap<String, bool> = std::collections::HashMap::new();
        for op in change.decode().operations {
            let automerge::legacy::ObjectId::Id(automerge::legacy::OpId(counter, actor)) = op.obj
            else {
                continue;
            };
            let at = (counter, actor);
            if Some(&at) == nodes.as_ref() {
                if let automerge::legacy::Key::Map(node) = op.key {
                    wrote.insert(node.to_string(), true);
                }
            } else if let Some(node) = owner.get(&at) {
                wrote.entry(node.clone()).or_insert(false);
            }
        }
        if !wrote.is_empty() {
            touched.insert(change.hash(), wrote);
        }
    }
    touched
}

/// `entry`, a change of many nodes, as the change of node `node` it was: its item is that node,
/// and what it did to it is what it did to the many, save making it when it did not (`made`).
fn as_change_of(mut entry: HistoryEntry, node: &str, made: bool) -> HistoryEntry {
    let Some(context) = entry.context.as_mut() else {
        return entry;
    };
    context.item = Some(tilo_actions::ActionItem {
        id: node.to_owned(),
        label: node.to_owned(),
    });
    if !made && let Some(tilo_actions::Did::Group(group)) = context.what.as_mut() {
        use fs_protocol::file_action::verbs;
        group.distinct.retain(|did| {
            !matches!(did, tilo_actions::Did::Verb(verb)
                if [verbs::NEW_FILE, verbs::NEW_FOLDER].contains(&verb.action.action.as_str()))
        });
    }
    entry
}

/// The rows of one chunk's document, each with the change it is.
fn chunk_changes(source: &HistorySource, doc: &AutoCommit) -> Vec<(ChangeHash, HistoryEntry)> {
    let mut doc = doc.clone();
    let rows = source.entries(&mut doc);
    let hashes: std::collections::HashMap<tilo_ui_base::HistoryEntryId, ChangeHash> = doc
        .get_changes_meta(&[])
        .into_iter()
        .map(|change| {
            (
                super::entry_id_from_hash(&change.hash.to_string()),
                change.hash,
            )
        })
        .collect();
    rows.into_iter()
        .filter_map(|row| Some((*hashes.get(&row.id)?, row)))
        .collect()
}

/// `entry`, the node it acted on named by the path `tree` gives it now rather than by its key.
fn named_by_path(mut entry: HistoryEntry, tree: &fs_protocol::tree::Tree) -> HistoryEntry {
    let Some(context) = entry.context.as_mut() else {
        return entry;
    };
    let Some(item) = context.item.as_mut() else {
        return entry;
    };
    if tree.node(&item.id).is_none() {
        return entry;
    }
    let path = fs_protocol::tree::path_of(tree, &item.id);
    item.label.clone_from(&path);
    let summary = file_sentence(context, &path).or_else(|| super::sentence::step_summary(context));
    if let Some(summary) = summary {
        entry.target = super::sentence::step_target(context, &summary);
        entry.summary = summary;
    }
    entry
}

/// What a change of one file did, as History says it ("Edited docs/plan.md"): the verb the
/// change's file actions share, or the one that says the most of a file made, deleted or put
/// back in the same change. `None` for a change that is not of the tree.
fn file_sentence(context: &tilo_actions::ActionContext, path: &str) -> Option<String> {
    let tree_verb = |did: &tilo_actions::Did| match did {
        tilo_actions::Did::Verb(verb) if verb.action.kind == fs_protocol::tree::TREE_KIND => {
            Some(verb.action.action.clone())
        }
        _ => None,
    };
    let verbs: Vec<String> = match context.what.as_ref()? {
        tilo_actions::Did::Group(group) => group.distinct.iter().filter_map(tree_verb).collect(),
        did => tree_verb(did).into_iter().collect(),
    };
    use fs_protocol::file_action::verbs;
    let verb = [
        verbs::NEW_FOLDER,
        verbs::NEW_FILE,
        verbs::TRASH,
        verbs::RESTORE,
        verbs::MOVE,
        verbs::WRITE,
    ]
    .into_iter()
    .find(|verb| verbs.iter().any(|did| did == verb))?;
    Some(tilo_ui_base::i18n::widget_format(
        &format!("history-folder-did-{verb}"),
        &[("file", path.into())],
    ))
}

/// Who last changed each node whose changes `doc` holds: the changing actor (hex) and the
/// entry the change was written with, which names its invoker. What a folder's row shows as
/// the node's author, read in one pass over the document's changes.
#[must_use]
pub fn last_change_by_node(
    doc: &AutoCommit,
) -> std::collections::HashMap<String, (String, tilo_actions::ActionContext)> {
    let committed = doc.committed_document();
    let mut changes: Vec<(i64, String, tilo_actions::ActionContext)> = committed
        .get_changes_meta(&[])
        .into_iter()
        .filter_map(|change| {
            let context = tilo_resource::history::context_of(
                committed,
                change.hash,
                change.message.as_deref(),
            )?;
            Some((change.timestamp, change.actor.to_hex_string(), context))
        })
        .collect();
    changes.sort_by_key(|(time, _, _)| *time);
    let mut last = std::collections::HashMap::new();
    for (_, actor, context) in changes {
        if let Some(item) = context.item.as_ref() {
            last.insert(item.id.clone(), (actor, context));
        }
    }
    last
}

/// Every change one document's folder holds, oldest first: a tree whose nodes are in that
/// one document, as a tree was before it was chunked.
#[must_use]
pub fn entries_in(doc: &AutoCommit, authors: &AuthorDirectory) -> Vec<HistoryEntry> {
    entries(&OneDocument(doc), authors)
}

/// Every change a folder kept in chunks holds, oldest first: `index` is the tree's own document
/// and `chunks` the documents of the chunks this device holds, each read on its own. Chunk
/// documents are never merged into one: one writer's changes to two chunks share its
/// actor, and one document cannot hold both.
#[must_use]
pub fn entries_in_chunks(
    index: &AutoCommit,
    chunks: &[(TreeChunk, AutoCommit)],
    authors: &AuthorDirectory,
) -> Vec<HistoryEntry> {
    entries(&Chunked { index, chunks }, authors)
}

/// A folder held as the tree's own record and the chunk documents beside it.
struct Chunked<'a> {
    index: &'a AutoCommit,
    chunks: &'a [(TreeChunk, AutoCommit)],
}

impl FolderChunks for Chunked<'_> {
    fn tree(&self) -> Option<fs_protocol::tree::Tree> {
        let mut tree = fs_protocol::tree::TreeChunks::default();
        tree.read_index(self.index);
        for (chunk, doc) in self.chunks {
            tree.read_chunk(*chunk, doc);
        }
        Some(tree.tree())
    }

    fn read_chunk<T>(&self, chunk: TreeChunk, read: impl FnOnce(&AutoCommit) -> T) -> Option<T> {
        self.chunks
            .iter()
            .find(|(held, _)| *held == chunk)
            .map(|(_, doc)| read(doc))
    }
}

/// A folder held in one document: every node together, as a tree was before it was chunked.
struct OneDocument<'a>(&'a AutoCommit);

impl FolderChunks for OneDocument<'_> {
    fn tree(&self) -> Option<fs_protocol::tree::Tree> {
        <fs_protocol::tree::FilesTree as tilo_resource::Resource>::read(self.0).ok()
    }

    /// The one document, whichever chunk a node's document id names.
    fn chunks(&self, _: &fs_protocol::tree::Tree) -> BTreeSet<TreeChunk> {
        BTreeSet::from([0])
    }

    fn read_chunk<T>(&self, _chunk: TreeChunk, read: impl FnOnce(&AutoCommit) -> T) -> Option<T> {
        Some(read(self.0))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use automerge::AutoCommit;
    use fs_protocol::FileAction;
    use fs_protocol::files::TreeChunk;
    use fs_protocol::tree::{Placing, ROOT_ID, Tree};
    use tilo_actions::ActionInvoker;

    use super::FolderChunks;

    use super::changes;

    use super::entries;
    use crate::history_source::AuthorDirectory;

    /// A tree kept in two chunks, each a document of its own, as a page holds them.
    struct TwoChunks {
        chunks: BTreeMap<TreeChunk, AutoCommit>,
        tree: Tree,
    }

    impl FolderChunks for TwoChunks {
        fn tree(&self) -> Option<Tree> {
            Some(self.tree.clone())
        }

        fn read_chunk<T>(
            &self,
            chunk: TreeChunk,
            read: impl FnOnce(&AutoCommit) -> T,
        ) -> Option<T> {
            self.chunks.get(&chunk).map(read)
        }
    }

    /// Write `action` into `doc` as the executor does for the call of agent `agent`: one
    /// change, named.
    fn apply_as_agent(doc: &mut AutoCommit, action: &FileAction, agent: &str) {
        let invoker = ActionInvoker::agent(agent, "ada");
        let context = fs_protocol::file_action::change_context("tree", action.described(), None)
            .with_invoker(invoker);
        let encoded = tilo_actions::EncodedAction {
            type_id: fs_protocol::file_action::FILE_ACTION_TYPE.to_owned(),
            payload: serde_json::to_vec(action).unwrap(),
        };
        tilo_actions::apply_local_with_context(doc, action, encoded, None, context).unwrap();
    }

    /// A folder in the first chunk holding a file, and a file at the root of the second,
    /// each written once by an agent after it was placed.
    fn two_chunks() -> (TwoChunks, String) {
        let mut first = AutoCommit::new();
        let mut second = AutoCommit::new();
        let mut tree = Tree::default();
        let docs = fs_protocol::tree::place(
            (&mut first, 1),
            &mut tree,
            ROOT_ID,
            "docs",
            Placing::Folder,
            (1, "ada"),
        )
        .unwrap();
        first.commit();
        let hash = "a".repeat(64);
        let file = Placing::File {
            hash: &hash,
            size: 1,
        };
        let plan = fs_protocol::tree::place(
            (&mut second, 2),
            &mut tree,
            &docs.id,
            "plan.md",
            file,
            (2, "ada"),
        )
        .unwrap();
        let notes = fs_protocol::tree::place(
            (&mut second, 2),
            &mut tree,
            ROOT_ID,
            "notes.txt",
            file,
            (3, "ada"),
        )
        .unwrap();
        second.commit();
        // Two agents, so History keeps each change a row of its own.
        for (node, agent) in [(&plan.id, "helper"), (&notes.id, "helper-2")] {
            apply_as_agent(
                &mut second,
                &FileAction::Write {
                    node: node.clone(),
                    hash: Some("b".repeat(64)),
                    size: 2,
                    mtime: 9,
                    author: "ada".into(),
                },
                agent,
            );
        }
        (
            TwoChunks {
                chunks: [(1, first), (2, second)].into_iter().collect(),
                tree,
            },
            plan.id,
        )
    }

    /// A tree spread over two chunks lists every change of a node, each named by the path
    /// the whole tree gives it, and authored by the agent that made it.
    #[test]
    fn a_folder_names_each_change_by_its_path_and_its_author() {
        let (two, _) = two_chunks();
        let rows = entries(&two, &AuthorDirectory::new());
        let mut labels: Vec<String> = rows
            .iter()
            .filter_map(|row| row.target.as_ref().map(|target| target.label.clone()))
            .collect();
        labels.sort();
        assert_eq!(labels, ["docs/plan.md", "notes.txt"], "{rows:#?}");
        assert!(
            rows.iter().any(|row| row.summary == "Edited docs/plan.md"),
            "a change says what it did to the file: {rows:#?}"
        );
        assert!(
            rows.iter().filter(|row| row.target.is_some()).all(|row| row
                .context
                .as_ref()
                .and_then(|context| context.invoker.as_ref())
                .is_some_and(|invoker| format!("{:?}", invoker.acting).contains("helper"))),
            "the agent is each change's author: {rows:#?}"
        );
    }

    /// One writer copies 50 files in one change, as a mount commits a window of closes, while
    /// another saves a file: the folder shows the copy as one row, each copied file's History its
    /// own row by the copier, and Undo takes the copy back as one step and keeps the save.
    #[test]
    fn a_copy_is_one_step_and_a_row_in_each_files_history() {
        use tilo_actions::{Described, Did, GroupOf};

        let mut doc = AutoCommit::new();
        let mut tree = Tree::default();
        let hash = "a".repeat(64);
        let file = Placing::File {
            hash: &hash,
            size: 1,
        };
        let notes = fs_protocol::tree::place(
            (&mut doc, 1),
            &mut tree,
            ROOT_ID,
            "notes.txt",
            file,
            (1, "ada"),
        )
        .unwrap();
        doc.commit();
        let mut copied = Vec::new();
        let mut members = Vec::new();
        for n in 0..50 {
            let (create, placed) = fs_protocol::tree::placement(
                1,
                &mut tree,
                ROOT_ID,
                &format!("copy-{n}.txt"),
                file,
                (2, "ada"),
            )
            .unwrap();
            create.write(&mut doc).unwrap();
            members.push(create.described().what);
            copied.push(placed.id);
        }
        let distinct = vec![members[0].clone()];
        members.truncate(tilo_actions::entry::MAX_GROUP_MEMBERS);
        let copier = ActionInvoker::agent("copier", "ada");
        let copy = fs_protocol::file_action::change_context(
            "tree",
            Described::new(Did::Group(GroupOf {
                members,
                count: 50,
                distinct,
            })),
            Some(copier.clone()),
        );
        let message = copy.entry_in(&doc).unwrap();
        let copy_hash = doc
            .commit_with(automerge::transaction::CommitOptions::default().with_message(message))
            .unwrap();
        apply_as_agent(
            &mut doc,
            &FileAction::Write {
                node: notes.id.clone(),
                hash: Some("b".repeat(64)),
                size: 2,
                mtime: 3,
                author: "ada".into(),
            },
            "editor",
        );
        let folder = TwoChunks {
            chunks: [(1, doc.clone())].into_iter().collect(),
            tree: tree.clone(),
        };

        let rows = entries(&folder, &AuthorDirectory::new());
        let roll_ups: Vec<_> = rows
            .iter()
            .filter(|row| {
                row.context
                    .as_ref()
                    .is_some_and(|context| matches!(context.what, Some(Did::Group(_))))
            })
            .collect();
        assert_eq!(roll_ups.len(), 1, "the copy is one row: {rows:#?}");

        let by = |row: &super::FolderChange| {
            row.entry
                .context
                .as_ref()
                .and_then(|context| context.invoker.as_ref())
                .map(|invoker| format!("{:?}", invoker.acting))
                .unwrap_or_default()
        };
        let seventh = tree.node(&copied[7]).unwrap().document_id.unwrap();
        let listed = changes(&folder, &AuthorDirectory::new(), Some(seventh));
        assert_eq!(listed.len(), 1, "{listed:#?}");
        assert_eq!(listed[0].node.as_deref(), Some(copied[7].as_str()));
        assert_eq!(listed[0].hash, copy_hash);
        assert!(by(&listed[0]).contains("copier"), "{listed:#?}");
        let saved = tree.node(&notes.id).unwrap().document_id.unwrap();
        let listed = changes(&folder, &AuthorDirectory::new(), Some(saved));
        assert!(
            listed.iter().all(|row| row.hash != copy_hash),
            "the copy did not write the saved file: {listed:#?}"
        );
        assert!(
            listed.iter().any(|row| by(row).contains("editor")),
            "{listed:#?}"
        );

        // The copier takes its step back.
        let undo = crate::history_source::DocumentHistoryEdit::decoded_with(
            crate::history_source::verbs::HistoryEdit::Undo {
                steps: None,
                invocation: None,
                by: None,
                to: None,
                step: Some(copy_hash.to_string()),
                chosen: None,
            },
            tilo_resource::group::register::<fs_protocol::FilesTree>,
        );
        let context = tilo_actions::ActionContext::for_resource(
            "tree",
            fs_protocol::tree::TREE_KIND,
            "Files",
        )
        .with_invoker(copier);
        tilo_actions::apply_local_with_context(&mut doc, &undo, undo.encoded(), None, context)
            .unwrap();
        let mut after = fs_protocol::tree::TreeChunks::default();
        after.read_chunk(1, &doc);
        let after = after.tree();
        for id in &copied {
            assert!(
                after.node(id).is_none_or(|_| after.trashed(id)),
                "{id} is taken back with the copy"
            );
        }
        let kept = after.node(&notes.id).expect("the save stays");
        assert_eq!(kept.hash.as_deref(), Some("b".repeat(64).as_str()));
    }

    /// A file's History is the changes whose item is its node.
    #[test]
    fn a_files_history_is_the_changes_of_its_node() {
        let (two, plan) = two_chunks();
        let document = two.tree.node(&plan).unwrap().document_id.unwrap();
        let listed = changes(&two, &AuthorDirectory::new(), Some(document));
        assert_eq!(listed.len(), 1, "{listed:#?}");
        assert_eq!(listed[0].node.as_deref(), Some(plan.as_str()));
        assert_eq!(listed[0].chunk, 2);
    }
}
