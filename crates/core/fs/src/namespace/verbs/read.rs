//! What a workspace's tree holds, read by a path in the workspace: a folder's entries a page at
//! a time, what its trash holds, and where one file's content is kept.
//!
//! Whoever holds the tree's documents answers these with no folder mounted and no window open:
//! a workspace's server while every device of its people is off. A path is read as the verbs
//! read one ([`super`]): it starts at the workspace's folder and stays in it.

use crate::node::FileType;

use super::{join, names, no_entry, no_folder};
use crate::namespace::{Namespace, NodeKind, ROOT_ID, TRASH_ID};

/// The most entries one page of a folder, or of the trash, lists.
pub const MOST_LISTED: usize = 200;

/// One entry of a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// The node's key in the tree.
    pub id: String,
    /// Its name in the folder.
    pub name: String,
    /// Where it is, as a path in the workspace.
    pub path: String,
    /// Whether it is a folder.
    pub folder: bool,
    /// A file's length in bytes.
    pub size: u64,
    /// When it last changed, in milliseconds since 1970.
    pub changed: u64,
}

/// One entry of the trash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trashed {
    /// The node's key in the tree: what brings it back out of the trash.
    pub id: String,
    /// The name it had.
    pub name: String,
    /// Where it was, as a path in the workspace.
    pub was: String,
    /// The folders it was deleted from, by their keys in the tree, nearest first
    /// ([`Namespace::deleted_from`]).
    pub within: Vec<String>,
    /// Whether it is a folder.
    pub folder: bool,
    /// When it last changed, in milliseconds since 1970.
    pub changed: u64,
}

/// One page of what a folder, or the trash, holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page<T> {
    /// The entries of this page, by name for a folder.
    pub entries: Vec<T>,
    /// The place of the first of them among all it holds.
    pub from: usize,
    /// Where the next page starts, when there is more.
    pub next: Option<usize>,
    /// How many entries it holds in all.
    pub total: usize,
}

/// A file of the tree, and what its content is read from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileAt {
    /// The node's key in the tree.
    pub id: String,
    /// The node, as this reading of the tree numbers it.
    pub ino: u64,
    /// Where it is, as a path in the workspace.
    pub path: String,
    /// Its length in bytes.
    pub size: u64,
    /// When it last changed, in milliseconds since 1970.
    pub changed: u64,
    /// The address its content manifest is kept under in the workspace's store; `None` for an
    /// empty file.
    pub content: Option<String>,
}

/// Where a page asked from `from` with at most `limit` entries starts and ends among `total`.
fn bounds(total: usize, from: usize, limit: usize) -> (usize, usize) {
    let from = from.min(total);
    let to = from.saturating_add(limit.clamp(1, MOST_LISTED)).min(total);
    (from, to)
}

impl Namespace {
    /// The entries of the folder at `folder`, by name: at most `limit` of them (and never more
    /// than [`MOST_LISTED`]) starting at the place `from`.
    ///
    /// # Errors
    /// A path that is none of the workspace, a folder that is not there, or a file named as one.
    pub fn list_folder(
        &mut self,
        folder: &str,
        from: usize,
        limit: usize,
    ) -> Result<Page<Row>, String> {
        let base = names(folder)?.join("/");
        let ino = self.folder_at(&base)?;
        let parent = self.id_for_ino(ino).ok_or_else(|| no_folder(&base))?;
        // Count visible names in order. Only the requested rows need metadata and display
        // names, and a Files page needs no kernel inode for any of the children.
        let mut held = self.listed_children(parent).filter(|(id, name)| {
            !self.hidden.contains(id.as_ref()) && !matches!(name.as_bytes(), b"." | b"..")
        });
        let from = held.by_ref().take(from).count();
        let mut to = from;
        let mut entries = Vec::new();
        for (id, name) in held.by_ref().take(limit.clamp(1, MOST_LISTED)) {
            to = to.saturating_add(1);
            let Some(entry) = self.node_meta(id) else {
                continue;
            };
            let name = name.display_lossy();
            entries.push(Row {
                id: id.to_string(),
                path: join(&base, &name),
                name,
                folder: entry.kind == NodeKind::Dir,
                size: entry.size,
                changed: entry.mtime,
            });
        }
        let total = to.saturating_add(held.count());
        Ok(Page {
            entries,
            from,
            next: (to < total).then_some(to),
            total,
        })
    }

    /// What the workspace's trash holds, each entry with the key that brings it back
    /// ([`Self::restore_entries`]) and where it was: at most `limit` of them starting at the
    /// place `from`.
    #[must_use]
    pub fn list_trash(&self, from: usize, limit: usize) -> Page<Trashed> {
        let trashed = self.directly_trashed();
        let total = trashed.len();
        let (from, to) = bounds(total, from, limit);
        let entries = trashed
            .into_iter()
            .skip(from)
            .take(to.saturating_sub(from))
            .filter_map(|id| {
                let name = self.node_parent_name(&id)?.1.display_lossy();
                // The folder it was deleted from, while that folder is still there.
                let within = self
                    .prev_parent(&id)
                    .filter(|parent| parent == ROOT_ID || self.is_visible(parent))
                    .and_then(|parent| self.path_for_id(&parent))
                    .unwrap_or_default();
                Some(Trashed {
                    was: join(within.trim_matches('/'), &name),
                    within: self.deleted_from(&id),
                    folder: self.node_is_dir(&id).unwrap_or(false),
                    changed: self.entry(&id).map_or(0, |entry| entry.mtime),
                    name,
                    id,
                })
            })
            .collect();
        Page {
            entries,
            from,
            next: (to < total).then_some(to),
            total,
        }
    }

    /// The folders the entry `id` of the trash was deleted from, by their keys in the tree,
    /// nearest first: its folder, then the folder above that, on up to the workspace's own. A
    /// folder that went to the trash itself is followed to where it was deleted from, so an
    /// entry of a trashed folder is still known by every folder it was in.
    #[must_use]
    pub fn deleted_from(&self, id: &str) -> Vec<String> {
        let mut folders: Vec<String> = Vec::new();
        let mut at = self.prev_parent(id);
        while let Some(folder) = at.filter(|folder| {
            folder != ROOT_ID && folder != TRASH_ID && folder != id && !folders.contains(folder)
        }) {
            at = match self.node_parent_name(&folder) {
                Some((parent, _)) if parent == TRASH_ID => self.prev_parent(&folder),
                above => above.map(|(parent, _)| parent),
            };
            folders.push(folder);
        }
        folders
    }

    /// The file at `path`, and what its content is read from.
    ///
    /// # Errors
    /// A path that is none of the workspace, a file that is not there, or a folder named as one.
    pub fn file_at(&mut self, path: &str) -> Result<FileAt, String> {
        let parts = names(path)?;
        let Some((name, folders)) = parts.split_last() else {
            return Err("a file is named by its path in the workspace".to_owned());
        };
        let holder = folders.join("/");
        let parent = self.folder_at(&holder)?;
        let at = join(&holder, name);
        let attr = self.seen(parent, name).ok_or_else(|| no_entry(&at))?;
        if attr.kind == FileType::Directory {
            return Err(format!("{at:?} is a folder: `list` answers what it holds"));
        }
        let ino: u64 = attr.ino.into();
        // The lookup just read this node. Its revision-checked metadata already includes
        // the file's current content address.
        let id = self
            .id_for_ino(ino)
            .filter(|id| self.reaches_root(id))
            .ok_or_else(|| no_entry(&at))?;
        let entry = self.node_meta(id).ok_or_else(|| no_entry(&at))?;
        Ok(FileAt {
            id: id.to_owned(),
            ino,
            path: at,
            size: entry.size,
            changed: entry.mtime,
            content: entry.hash.map(|hash| hex::encode(hash.as_bytes())),
        })
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    fn hash(fill: u8) -> String {
        hex::encode([fill; 32])
    }

    fn named(page: &Page<Row>) -> Vec<&str> {
        page.entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect()
    }

    /// Put one file into `tree`, as a mount copying it in does.
    fn put(tree: &mut Namespace, to: &str, name: &str, hash: &str, size: u64, mtime: u64) {
        tree.put_files(&[super::super::FileToPut {
            to,
            name,
            hash,
            size,
            mtime,
        }])
        .unwrap();
    }

    #[test]
    fn a_folder_lists_a_page_at_a_time_and_a_file_is_found_by_its_path() {
        let mut tree = Namespace::new("server").unwrap();
        tree.make_folder("Tasks/12 Plan", "sources", 3).unwrap();
        put(&mut tree, "Tasks/12 Plan", "notes.md", &hash(1), 11, 4);
        put(&mut tree, "Tasks/12 Plan", "budget.csv", &hash(2), 22, 5);

        // By name, two at a time, and the second page says there is no third.
        let first = tree.list_folder("Tasks/12 Plan", 0, 2).unwrap();
        assert_eq!(named(&first), ["budget.csv", "notes.md"]);
        assert_eq!((first.from, first.next, first.total), (0, Some(2), 3));
        let budget = first.entries.first().unwrap();
        assert_eq!(budget.path, "Tasks/12 Plan/budget.csv");
        assert!(!budget.folder);
        assert_eq!(budget.size, 22);
        let rest = tree.list_folder("Tasks/12 Plan/", 2, 2).unwrap();
        assert_eq!(named(&rest), ["sources"]);
        assert_eq!((rest.from, rest.next, rest.total), (2, None, 3));
        assert!(rest.entries.first().unwrap().folder);
        // The workspace's own folder is the empty path, and a place past the end lists nothing.
        let root = tree.list_folder("", 0, MOST_LISTED).unwrap();
        assert_eq!(named(&root), ["Tasks"]);
        let past = tree.list_folder("", 9, 5).unwrap();
        assert!(past.entries.is_empty());
        assert_eq!((past.from, past.next, past.total), (1, None, 1));

        // A file is found by its path, with what its content is kept under.
        let notes = tree.file_at("Tasks/12 Plan/notes.md").unwrap();
        assert_eq!(notes.path, "Tasks/12 Plan/notes.md");
        assert_eq!(notes.size, 11);
        assert_eq!(notes.content, Some(hash(1)));
        assert_eq!(
            notes.id,
            first.entries.get(1).unwrap().id,
            "the same node the folder listed"
        );

        // A path stays in the workspace, a folder is no file and a file no folder.
        for outside in ["/etc/passwd", "Tasks/../Tasks", "..", "./Tasks", "Tasks/."] {
            assert!(tree.list_folder(outside, 0, 10).is_err(), "{outside:?}");
            assert!(tree.file_at(outside).is_err(), "{outside:?}");
        }
        assert!(tree.file_at("").is_err(), "no file is named");
        assert!(tree.file_at("Tasks/12 Plan").is_err(), "a folder");
        assert!(tree.file_at("Tasks/12 Plan/never.md").is_err());
        assert!(tree.list_folder("Tasks/12 Plan/notes.md", 0, 10).is_err());
        assert!(tree.list_folder("Nowhere", 0, 10).is_err());
    }

    #[test]
    fn pages_count_only_visible_names_and_need_no_inodes_for_children() {
        let mut tree = Namespace::new("editor").unwrap();
        put(&mut tree, "Release", "agenda.md", &hash(1), 12, 1);
        put(&mut tree, "Release", "budget.csv", &hash(2), 20, 2);
        tree.make_folder("Release", "images", 3).unwrap();
        put(&mut tree, "Release", "notes.md", &hash(3), 40, 4);
        let budget = tree.file_at("Release/budget.csv").unwrap().id;

        let mut tree = Namespace::from_bytes("reader", &tree.save()).unwrap();
        let heads = tree.heads();
        {
            let mut visible = tree.hiding([budget.clone()].into());
            let page = visible.list_folder("Release", 1, 1).unwrap();
            assert_eq!(named(&page), ["images"]);
            assert!(page.entries.first().unwrap().folder);
            assert_eq!((page.from, page.next, page.total), (1, Some(2), 3));
            let beyond = visible.list_folder("Release", usize::MAX, 1).unwrap();
            assert_eq!((beyond.from, beyond.next, beyond.total), (3, None, 3));
            assert!(beyond.entries.is_empty());
            assert_eq!(visible.id_to_ino.len(), 2, "only the root and Release");
            assert!(visible.file_at("Release/budget.csv").is_err());
        }
        let page = tree.list_folder("Release", 1, 0).unwrap();
        assert_eq!(page.entries.first().unwrap().id, budget);
        assert_eq!((page.from, page.next, page.total), (1, Some(2), 4));

        assert_eq!(tree.heads(), heads);

        tree.rename_entry("", "Release", "Published", 5).unwrap();
        tree.write_file("Published", "budget.csv", (&hash(4), 90), true, 6)
            .unwrap();
        assert!(tree.list_folder("Release", 0, 1).is_err());
        assert!(tree.file_at("Release/budget.csv").is_err());
        let page = tree.list_folder("Published", 1, 1).unwrap();
        let row = page.entries.first().unwrap();
        assert_eq!(row.path, "Published/budget.csv");
        assert_eq!((row.size, row.changed), (90, 6));
        assert_eq!(tree.file_at(&row.path).unwrap().content, Some(hash(4)));
        let parent = tree.entry_at("Published").unwrap().id;
        {
            let mut visible = tree.hiding([parent].into());
            assert_eq!(visible.list_folder("", 0, 1).unwrap().total, 0);
            assert!(visible.list_folder("Published", 0, 1).is_err());
            assert!(visible.file_at(&row.path).is_err());
        }
        tree.trash_entries("Published", &["budget.csv".to_owned()])
            .unwrap();
        let mut reopened = Namespace::from_bytes("reader", &tree.save()).unwrap();
        assert!(reopened.file_at("Published/budget.csv").is_err());
        assert_eq!(
            named(&reopened.list_folder("Published", 1, 1).unwrap()),
            ["images"]
        );
    }

    #[tokio::test]
    async fn a_listing_keeps_the_rename_accepted_before_a_later_record_failed() {
        use std::sync::Arc;

        use crate::namespace::{ROOT_INO, hash_from_hex};

        let store = Arc::new(crate::ContentStore::memory());
        let files = crate::Hydrator::new(Arc::clone(&store));
        let draft = store.write_content(b"draft").await.unwrap().unwrap();
        let revised = store.write_content(b"ready").await.unwrap().unwrap();
        let mut writer = Namespace::new("desk").unwrap();
        let folder = writer.create_dir(ROOT_INO, "Review", 1).unwrap();
        let archive = writer.create_dir(ROOT_INO, "Archive", 1).unwrap();
        let file = writer
            .create_file(folder, "draft.md", Some(&draft), 5, 1)
            .unwrap();
        let chunk = writer.document_id_for(file).unwrap().chunk();
        let mut reader = Namespace::from_bytes("reader", &writer.save()).unwrap();
        let first = reader.file_at("Review/draft.md").unwrap();
        assert_eq!(first.content, Some(hex::encode(draft.as_bytes())));
        assert_eq!(files.read(draft, 0, u64::MAX).await.unwrap(), b"draft");

        let mut other = writer.clone();
        // Two copies of the same writer gave its next change different contents.
        assert!(writer.rename(folder, "draft.md", folder, "final.md", 2));
        assert!(writer.rename(ROOT_INO, "Review", archive, "Review", 3));
        assert!(writer.set_content(file, Some(&revised), 5, 4));
        assert!(other.rename(folder, "draft.md", folder, "copy.md", 3));
        let accepted = writer.save_document(chunk).unwrap();
        let refused = other.save_document(chunk).unwrap();
        assert!(matches!(
            reader.take_documents(vec![(chunk, accepted), (chunk, refused)]),
            Err(automerge::AutomergeError::DuplicateSeqNumber(..))
        ));

        let path = "Archive/Review/final.md";
        assert!(reader.list_folder("Review", 0, 1).is_err());
        assert!(reader.file_at("Review/draft.md").is_err());
        let page = reader.list_folder("Archive/Review", 0, 1).unwrap();
        assert_eq!(named(&page), ["final.md"]);
        assert_eq!(page.total, 1);
        let current = reader.file_at(path).unwrap();
        assert_eq!(current.id, first.id);
        assert_eq!(current.changed, 4);
        let address = current.content.as_deref().and_then(hash_from_hex).unwrap();
        assert_eq!(files.read(address, 0, u64::MAX).await.unwrap(), b"ready");
        let row = page.entries.first().unwrap();
        assert_eq!(row.path, path);
        assert_eq!(row.id, current.id);
        assert_eq!(row.changed, current.changed);
        let parent = reader.entry_at("Archive").unwrap().id;
        {
            let mut hidden = reader.hiding([parent].into());
            assert!(hidden.list_folder("Archive/Review", 0, 1).is_err());
            assert!(hidden.file_at(path).is_err());
        }
        assert_eq!(reader.file_at(path).unwrap(), current);
        let mut reopened = Namespace::from_bytes("reader", &reader.save()).unwrap();
        assert_eq!(reopened.list_folder("Archive/Review", 0, 1).unwrap(), page);
        assert_eq!(reopened.file_at(path).unwrap().content, current.content);

        assert!(writer.remove(file));
        reader.merge_doc(&mut writer).unwrap();
        assert_eq!(reader.list_folder("Archive/Review", 0, 1).unwrap().total, 0);
        assert!(reader.file_at(path).is_err());
    }

    #[test]
    fn a_shared_name_across_a_page_boundary_keeps_both_nodes() {
        use crate::namespace::ROOT_INO;

        let mut tree = Namespace::new("desk").unwrap();
        for n in (0..MOST_LISTED).rev() {
            tree.create_file(ROOT_INO, format!("plan-{n:03}"), None, 0, 1)
                .unwrap();
        }
        let mut peer = Namespace::from_bytes("peer", &tree.save()).unwrap();
        let file = tree.create_file(ROOT_INO, "summary", None, 0, 2).unwrap();
        let folder = peer.create_dir(ROOT_INO, "summary", 3).unwrap();
        let file = tree.id_for_ino(file).unwrap().to_owned();
        let folder = peer.id_for_ino(folder).unwrap().to_owned();
        tree.merge_doc(&mut peer).unwrap();
        let hidden = tree.file_at("plan-003").unwrap().id;
        let mut visible = tree.hiding([hidden].into());
        let first = visible.list_folder("", 0, usize::MAX).unwrap();
        assert_eq!(first.entries.len(), 200);
        assert_eq!((first.from, first.next, first.total), (0, Some(200), 201));
        assert_eq!(first.entries.get(3).unwrap().name, "plan-004");
        let last = visible.list_folder("", first.next.unwrap(), 10).unwrap();
        assert_eq!((last.from, last.next, last.total), (200, None, 201));
        assert_eq!(named(&last), ["summary"]);
        let a = first.entries.last().unwrap();
        let b = last.entries.first().unwrap();
        assert_eq!(a.name, "summary");
        assert!(a.id < b.id);
        let (dir, item) = if a.folder { (a, b) } else { (b, a) };
        assert!(dir.folder && !item.folder);
        assert_eq!(dir.id, folder);
        assert_eq!(item.id, file);
    }

    #[test]
    fn names_with_the_same_display_text_keep_their_byte_order_and_identity() {
        use crate::namespace::ROOT_INO;

        let mut tree = Namespace::new("editor").unwrap();
        let later = tree
            .create_file(ROOT_INO, b"scan-\xff", None, 0, 1)
            .unwrap();
        let earlier = tree.create_dir(ROOT_INO, b"scan-\xfe", 2).unwrap();
        let file = tree.id_for_ino(later).unwrap().to_owned();
        let folder = tree.id_for_ino(earlier).unwrap().to_owned();
        let mut tree = Namespace::from_bytes("reader", &tree.save()).unwrap();
        let listing = tree.readdir(ROOT_INO).unwrap();
        let mut children = listing.iter().skip(2);
        let (_, kind, name) = children.next().unwrap();
        assert_eq!(
            (*kind, name.as_bytes()),
            (FileType::Directory, b"scan-\xfe".as_slice())
        );
        let (file_ino, kind, name) = children.next().unwrap();
        assert_eq!(
            (*kind, name.as_bytes()),
            (FileType::RegularFile, b"scan-\xff".as_slice())
        );
        assert!(children.next().is_none());
        let page = tree.list_folder("", 0, 2).unwrap();
        assert_eq!(named(&page), ["scan-\u{fffd}", "scan-\u{fffd}"]);
        assert_eq!(page.entries.first().unwrap().id, folder);
        assert_eq!(page.entries.last().unwrap().id, file);

        assert!(tree.rename(ROOT_INO, b"scan-\xfe", ROOT_INO, "photos", 3));
        assert!(tree.remove(*file_ino));
        let entries = tree.readdir(ROOT_INO).unwrap();
        assert_eq!(entries.len(), 3);
        let (_, kind, name) = entries.last().unwrap();
        assert_eq!(
            (*kind, name.as_bytes()),
            (FileType::Directory, b"photos".as_slice())
        );
    }

    #[test]
    fn the_trash_lists_what_it_holds_with_the_key_that_brings_it_back() {
        let mut tree = Namespace::new("server").unwrap();
        put(&mut tree, "Tasks/7", "notes.md", &hash(3), 4, 1);
        put(&mut tree, "Tasks/7", "plan.md", &hash(4), 4, 1);
        assert_eq!(tree.list_trash(0, 10).total, 0);
        let gone = tree
            .trash_entries("Tasks/7", &["notes.md".to_owned()])
            .unwrap();
        let trash = tree.list_trash(0, 10);
        assert_eq!((trash.from, trash.next, trash.total), (0, None, 1));
        let held = trash.entries.first().unwrap();
        assert_eq!(held.id, gone.entries.first().unwrap().id);
        assert_eq!(held.name, "notes.md");
        assert_eq!(held.was, "Tasks/7/notes.md");
        assert!(!held.folder);
        // What is in the trash is in no folder, and comes back by the key the trash lists.
        assert_eq!(
            named(&tree.list_folder("Tasks/7", 0, 10).unwrap()),
            ["plan.md"]
        );
        tree.restore_entries(std::slice::from_ref(&held.id))
            .unwrap();
        assert_eq!(tree.list_trash(0, 10).total, 0);
        assert_eq!(
            named(&tree.list_folder("Tasks/7", 0, 10).unwrap()),
            ["notes.md", "plan.md"]
        );
    }
}
