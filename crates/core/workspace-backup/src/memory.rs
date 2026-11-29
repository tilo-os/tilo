//! A place to keep backups in memory, standing in for a storage account in tests: it holds a
//! tree of folders and objects, counts what it was sent, and can be made hostile (an object
//! altered or taken away) to see that a backup notices.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::store::{Object, Store, StoreError, StoreResult};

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
    pub fn folder(&self, path: &str) -> String {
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
        at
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

fn object(path: &str, node: &Node) -> Object {
    Object {
        id: path.to_owned(),
        name: path.rsplit('/').next().unwrap_or(path).to_owned(),
        folder: node.folder,
        size: if node.folder {
            0
        } else {
            node.bytes.len() as u64
        },
        revision: node.revision.to_string(),
    }
}

impl Memory {
    fn keep(&self, path: String, bytes: &[u8]) {
        let mut tree = self.tree();
        tree.revision = tree.revision.saturating_add(1);
        tree.sent_objects = tree.sent_objects.saturating_add(1);
        tree.sent_bytes = tree.sent_bytes.saturating_add(bytes.len() as u64);
        let node = Node {
            folder: false,
            bytes: bytes.to_vec(),
            revision: tree.revision,
        };
        tree.nodes.insert(path, node);
    }
}

impl Store for Memory {
    fn root(&self) -> String {
        String::new()
    }

    fn list(&self, folder: &str) -> StoreResult<Vec<Object>> {
        let tree = self.tree();
        if !folder.is_empty() && !tree.nodes.get(folder).is_some_and(|node| node.folder) {
            return Err(StoreError::NotFound);
        }
        Ok(tree
            .nodes
            .iter()
            .filter(|(path, _)| parent_of(path) == folder && !path.is_empty())
            .map(|(path, node)| object(path, node))
            .collect())
    }

    fn make_folder(&self, parent: &str, name: &str) -> StoreResult<Object> {
        let path = join(parent, name);
        let mut tree = self.tree();
        if tree.nodes.contains_key(&path) {
            return Err(StoreError::Exists);
        }
        let node = Node {
            folder: true,
            bytes: Vec::new(),
            revision: 0,
        };
        let made = object(&path, &node);
        tree.nodes.insert(path, node);
        drop(tree);
        Ok(made)
    }

    fn create(&self, parent: &str, name: &str, bytes: &[u8]) -> StoreResult<()> {
        let path = join(parent, name);
        if self.tree().nodes.contains_key(&path) {
            return Err(StoreError::Exists);
        }
        self.keep(path, bytes);
        Ok(())
    }

    fn replace(&self, object: &Object, bytes: &[u8]) -> StoreResult<()> {
        let now = self
            .tree()
            .nodes
            .get(&object.id)
            .map(|node| node.revision.to_string());
        if now.as_deref() != Some(object.revision.as_str()) {
            return Err(StoreError::Changed);
        }
        self.keep(object.id.clone(), bytes);
        Ok(())
    }

    fn read(&self, object: &Object, most: u64) -> StoreResult<Vec<u8>> {
        let end = usize::try_from(most).unwrap_or(usize::MAX);
        self.tree()
            .nodes
            .get(&object.id)
            .map(|node| {
                node.bytes
                    .get(..end.min(node.bytes.len()))
                    .unwrap_or_default()
                    .to_vec()
            })
            .ok_or(StoreError::NotFound)
    }

    fn remove(&self, object: &Object) -> StoreResult<()> {
        let mut tree = self.tree();
        if tree.nodes.remove(&object.id).is_none() {
            return Err(StoreError::NotFound);
        }
        let below = format!("{}/", object.id);
        tree.nodes.retain(|at, _| !at.starts_with(&below));
        drop(tree);
        Ok(())
    }
}
