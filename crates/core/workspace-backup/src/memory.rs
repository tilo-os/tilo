//! A place to keep backups in memory, standing in for a storage account in tests: it holds a
//! tree of folders and objects, counts what it was sent, and can be made hostile (an object
//! altered or taken away) to see that a backup notices.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::ops::Range;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use cloud_source::{
    Capabilities, CloudSource, Download, Error, Item, ItemId, ItemKind, Result, Revision,
    UploadSession, UploadState, UploadTarget,
};

/// What the place holds, by path (`""` is its root, `a/b` an object `b` in the folder `a`).
#[derive(Default)]
struct Tree {
    nodes: BTreeMap<String, Node>,
    revision: u64,
    sent_objects: u64,
    sent_bytes: u64,
}

#[derive(Clone)]
struct Node {
    folder: bool,
    bytes: Vec<u8>,
    revision: u64,
}

/// An in-memory storage account.
#[derive(Clone, Default)]
pub struct Memory(Arc<Mutex<Tree>>);

impl Memory {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn tree(&self) -> MutexGuard<'_, Tree> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The objects it was sent, and their bytes, since it was made.
    #[must_use]
    pub fn sent(&self) -> (u64, u64) {
        let tree = self.tree();
        (tree.sent_objects, tree.sent_bytes)
    }

    /// The paths of the objects under `prefix`.
    #[must_use]
    pub fn objects(&self, prefix: &str) -> Vec<String> {
        self.tree()
            .nodes
            .iter()
            .filter(|(path, node)| !node.folder && path.starts_with(prefix))
            .map(|(path, _)| path.clone())
            .collect()
    }

    /// Flip one byte in the middle of the object at `path`.
    pub fn alter(&self, path: &str) {
        if let Some(node) = self.tree().nodes.get_mut(path) {
            let middle = node.bytes.len() / 2;
            if let Some(byte) = node.bytes.get_mut(middle) {
                *byte ^= 0x5a;
            }
        }
    }

    /// Take the object at `path` away.
    pub fn take(&self, path: &str) {
        self.tree().nodes.remove(path);
    }

    /// Put `bytes` at `path` in place of what is there.
    pub fn replace(&self, path: &str, bytes: Vec<u8>) {
        if let Some(node) = self.tree().nodes.get_mut(path) {
            node.bytes = bytes;
        }
    }

    /// The bytes of the object at `path`.
    #[must_use]
    pub fn bytes(&self, path: &str) -> Option<Vec<u8>> {
        self.tree().nodes.get(path).map(|node| node.bytes.clone())
    }

    /// Make the folder `path` and every folder above it.
    pub fn folder(&self, path: &str) -> ItemId {
        let mut at = String::new();
        let mut tree = self.tree();
        for part in path.split('/').filter(|part| !part.is_empty()) {
            at = join(&at, part);
            tree.nodes.entry(at.clone()).or_insert(Node {
                folder: true,
                bytes: Vec::new(),
                revision: 0,
            });
        }
        drop(tree);
        ItemId::new(at)
    }
}

fn join(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        name.to_owned()
    } else {
        format!("{parent}/{name}")
    }
}

fn parent_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

fn item(path: &str, node: &Node) -> Item {
    Item {
        id: ItemId::new(path),
        parents: vec![ItemId::new(parent_of(path))],
        name: path.rsplit('/').next().unwrap_or(path).to_owned(),
        kind: if node.folder {
            ItemKind::Folder
        } else {
            ItemKind::File
        },
        size: (!node.folder).then_some(node.bytes.len() as u64),
        modified: None,
        revision: Some(Revision::new(node.revision.to_string())),
        hashes: Vec::new(),
        mime: None,
    }
}

impl CloudSource for Memory {
    fn capabilities(&self) -> Capabilities {
        Capabilities::webdav()
    }

    fn root(&self) -> ItemId {
        ItemId::new("")
    }

    fn stat(&self, id: &ItemId) -> Result<Item> {
        let tree = self.tree();
        if id.as_str().is_empty() {
            return Ok(item(
                "",
                &Node {
                    folder: true,
                    bytes: Vec::new(),
                    revision: 0,
                },
            ));
        }
        tree.nodes
            .get(id.as_str())
            .map(|node| item(id.as_str(), node))
            .ok_or(Error::NotFound)
    }

    fn list(&self, folder: &ItemId) -> Result<Vec<Item>> {
        let tree = self.tree();
        if !folder.as_str().is_empty()
            && !tree
                .nodes
                .get(folder.as_str())
                .is_some_and(|node| node.folder)
        {
            return Err(Error::NotFound);
        }
        Ok(tree
            .nodes
            .iter()
            .filter(|(path, _)| parent_of(path) == folder.as_str() && !path.is_empty())
            .map(|(path, node)| item(path, node))
            .collect())
    }

    fn read(
        &self,
        id: &ItemId,
        range: Option<Range<u64>>,
        _expect: Option<&Revision>,
    ) -> Result<Download> {
        let tree = self.tree();
        let node = tree.nodes.get(id.as_str()).ok_or(Error::NotFound)?;
        let len = node.bytes.len() as u64;
        let range = range.unwrap_or(0..len);
        let start = usize::try_from(range.start.min(len)).unwrap_or(0);
        let end = usize::try_from(range.end.min(len)).unwrap_or(0);
        let body = node.bytes.get(start..end).unwrap_or_default().to_vec();
        let revision = node.revision;
        drop(tree);
        Ok(Download {
            body: Box::new(std::io::Cursor::new(body)),
            range,
            total: Some(len),
            revision: Some(Revision::new(revision.to_string())),
        })
    }

    fn begin_upload(&self, target: UploadTarget, size: u64) -> Result<Box<dyn UploadSession>> {
        let path = match target {
            UploadTarget::Create { parent, name } => {
                let path = join(parent.as_str(), &name);
                if self.tree().nodes.contains_key(&path) {
                    return Err(Error::AlreadyExists);
                }
                path
            }
            UploadTarget::Replace { id, .. } => id.0,
        };
        Ok(Box::new(Upload {
            place: self.clone(),
            path,
            size,
            bytes: Vec::new(),
        }))
    }

    fn create_folder(&self, parent: &ItemId, name: &str) -> Result<Item> {
        let path = join(parent.as_str(), name);
        let mut tree = self.tree();
        if tree.nodes.contains_key(&path) {
            return Err(Error::AlreadyExists);
        }
        let node = Node {
            folder: true,
            bytes: Vec::new(),
            revision: 0,
        };
        let made = item(&path, &node);
        tree.nodes.insert(path, node);
        drop(tree);
        Ok(made)
    }

    fn move_item(
        &self,
        _id: &ItemId,
        _new_parent: &ItemId,
        _new_name: &str,
        _expect: Option<&Revision>,
    ) -> Result<Item> {
        Err(Error::Unsupported("moving"))
    }

    fn delete(&self, id: &ItemId, _expect: Option<&Revision>) -> Result<()> {
        let mut tree = self.tree();
        let path = id.as_str().to_owned();
        if tree.nodes.remove(&path).is_none() {
            return Err(Error::NotFound);
        }
        let below = format!("{path}/");
        tree.nodes.retain(|at, _| !at.starts_with(&below));
        drop(tree);
        Ok(())
    }
}

struct Upload {
    place: Memory,
    path: String,
    size: u64,
    bytes: Vec<u8>,
}

impl UploadSession for Upload {
    fn offset(&self) -> u64 {
        self.bytes.len() as u64
    }

    fn state(&self) -> Option<UploadState> {
        None
    }

    fn write_chunk(&mut self, data: Box<dyn std::io::Read + Send>, len: u64) -> Result<()> {
        let mut part = Vec::new();
        data.take(len).read_to_end(&mut part)?;
        self.bytes.extend_from_slice(&part);
        Ok(())
    }

    fn finish(self: Box<Self>) -> Result<Item> {
        if self.bytes.len() as u64 != self.size {
            return Err(Error::InvalidResponse("body cut short"));
        }
        let mut tree = self.place.tree();
        tree.revision = tree.revision.saturating_add(1);
        tree.sent_objects = tree.sent_objects.saturating_add(1);
        tree.sent_bytes = tree.sent_bytes.saturating_add(self.size);
        let node = Node {
            folder: false,
            bytes: self.bytes,
            revision: tree.revision,
        };
        let made = item(&self.path, &node);
        tree.nodes.insert(self.path, node);
        drop(tree);
        Ok(made)
    }

    fn abort(self: Box<Self>) -> Result<()> {
        Ok(())
    }
}
