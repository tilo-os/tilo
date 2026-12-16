//! The content a resource's own content names: every `tilo-blob://` link and `tilo.content:`
//! address in its rich text (its words, its marks and its blocks), its lists and its maps (their
//! keys too), read from its content document as each write leaves it, so whoever reads the
//! resource reads what it names by its address ([`crate::Index::naming_content`]).

use std::collections::BTreeSet;

use automerge::{
    Automerge, ObjId, ObjType, Patch, PatchAction, ROOT, ReadDoc as _, ScalarValue, ScalarValueRef,
    Span, Value, ValueRef, hydrate,
};

use super::Store;

impl Store {
    /// Note what the content document `doc_id` names now, when it is the content of a resource
    /// ([`super::content_resource`]) and this store holds it: a write of it, a peer's change or
    /// its load. A document only a snapshot restored is noted from that snapshot.
    ///
    /// `changed` is what the write or the peer's change did to the document, when that is all
    /// that happened to it since it was last noted: what it names is then read from what the
    /// change put, not the whole document, so a write costs what it changed, however large the
    /// document is. `None` reads the whole document.
    pub(super) fn note_named_content(&mut self, doc_id: &str, changed: Option<&[Patch]>) {
        let Some((kind, id)) = super::content_resource(doc_id) else {
            return;
        };
        let Some(doc) = self.docs.get(doc_id) else {
            return;
        };
        let before: BTreeSet<String> = self.index.named_in(doc_id).map(str::to_owned).collect();
        let named = changed
            .and_then(|patches| named_after(doc, before.clone(), patches))
            .unwrap_or_else(|| {
                let mut named = BTreeSet::new();
                // A read of everything the document names, marked so an observation of a write
                // tells it from a write that read only what it changed.
                tilo_actions::profiling::measure("store.named_whole_read", || {
                    object(doc, &ROOT, &mut named)
                });
                named
            });
        if named == before {
            return;
        }
        let (kind, id) = (kind.to_owned(), id.to_owned());
        self.index.name_in_content(doc_id, (&kind, &id), named);
    }
}

/// What a document that named `before` names once `patches` changed it, read from what they put;
/// `None` when they may have taken back something it named, which only the whole document says.
/// A document that named nothing loses nothing, and an insertion into a list never ends a name.
fn named_after(
    doc: &Automerge,
    mut named: BTreeSet<String>,
    patches: &[Patch],
) -> Option<BTreeSet<String>> {
    for patch in patches {
        // Nothing named yet, nothing can be taken back, the change's own earlier patches included.
        let named_nothing = named.is_empty();
        match &patch.action {
            PatchAction::Insert { values, .. } => {
                for (value, id, _) in values.iter() {
                    value_of(doc, value, id, &mut named);
                }
            }
            PatchAction::PutMap {
                key,
                value: (value, id),
                ..
            } if named_nothing => {
                words(key, &mut named);
                value_of(doc, value, id, &mut named);
            }
            PatchAction::PutSeq {
                value: (value, id), ..
            } if named_nothing => value_of(doc, value, id, &mut named),
            // Spliced or marked text can join or split a name across what it held: the text is
            // read again, all of it.
            PatchAction::SpliceText { .. } | PatchAction::Mark { .. } if named_nothing => {
                object(doc, &patch.obj, &mut named);
            }
            PatchAction::DeleteMap { .. } | PatchAction::DeleteSeq { .. } if named_nothing => {}
            PatchAction::Increment { .. } | PatchAction::Conflict { .. } => {}
            _ => return None,
        }
    }
    Some(named)
}

/// What `obj` of `doc` names, and every object in it.
fn object(doc: &Automerge, obj: &ObjId, named: &mut BTreeSet<String>) {
    match doc.object_type(obj) {
        // Read in one pass over the object: a lookup of each key or index seeks it in the whole
        // document again, so a walk of a large one costs its size for each of its values.
        Ok(ObjType::Map | ObjType::Table) => {
            for item in doc.map_range(obj, ..) {
                words(&item.key, named);
                match &item.value {
                    ValueRef::Object(_) => object(doc, &item.id(), named),
                    ValueRef::Scalar(value) => scalar_ref(value, named),
                }
            }
        }
        Ok(ObjType::List) => {
            for item in doc.list_range(obj, ..) {
                match &item.value {
                    ValueRef::Object(_) => object(doc, &item.id(), named),
                    ValueRef::Scalar(value) => scalar_ref(value, named),
                }
            }
        }
        Ok(ObjType::Text) => {
            for span in doc.spans(obj).into_iter().flatten() {
                match span {
                    Span::Text { text, marks } => {
                        words(&text, named);
                        for (_, value) in marks.iter().flat_map(|marks| marks.iter()) {
                            scalar(value, named);
                        }
                    }
                    Span::Block(block) => hydrated_map(&block, named),
                }
            }
        }
        Err(_) => {}
    }
}

/// What `value`, held at `id`, names.
fn value_of(doc: &Automerge, value: &Value<'_>, id: &ObjId, named: &mut BTreeSet<String>) {
    match value {
        Value::Object(_) => object(doc, id, named),
        Value::Scalar(value) => scalar(value, named),
    }
}

/// What a text scalar names.
fn scalar(value: &ScalarValue, named: &mut BTreeSet<String>) {
    if let ScalarValue::Str(text) = value {
        words(text, named);
    }
}

/// What a text scalar read in place names.
fn scalar_ref(value: &ScalarValueRef<'_>, named: &mut BTreeSet<String>) {
    if let ScalarValueRef::Str(text) = value {
        words(text, named);
    }
}

/// What a block of rich text names: its attributes, whatever they hold.
fn hydrated_map(map: &hydrate::Map, named: &mut BTreeSet<String>) {
    for (key, entry) in map.iter() {
        words(key, named);
        hydrated(&entry.value, named);
    }
}

fn hydrated(value: &hydrate::Value, named: &mut BTreeSet<String>) {
    match value {
        hydrate::Value::Scalar(value) => scalar(value, named),
        hydrate::Value::Map(map) => hydrated_map(map, named),
        hydrate::Value::List(list) => {
            for item in list.iter() {
                hydrated(&item.value, named);
            }
        }
        hydrate::Value::Text(text) => words(&text.to_string(), named),
    }
}

/// What `text` names, anywhere in it.
fn words(text: &str, named: &mut BTreeSet<String>) {
    named.extend(tilo_actions::contents_named_in(text));
}

#[cfg(test)]
mod tests {
    use automerge::transaction::Transactable as _;
    use automerge::{ObjType, ROOT, ReadDoc as _, ScalarValue};
    use tilo_actions::profiling::observe;

    use crate::{Schema, Stamp, Store, Type};

    /// The kind a workspace's tree is kept as, each of its chunks the content of one record.
    const TREE: &str = "files.tree";
    /// The nodes one chunk of the tree holds when it is full.
    const CHUNK_NODES: usize = 1024;
    /// The scope a read of everything a document names runs as.
    const WHOLE_READ: &str = "store.named_whole_read";

    fn hash(n: usize) -> String {
        format!("{n:064x}")
    }

    /// What the store's index says names the content `hash(7)`: the resources that name it.
    fn named_by(store: &Store) -> Vec<(String, String)> {
        store.naming_content(&hash(7), &|_| true)
    }

    /// A store holding one full chunk of a tree, each node as the mount writes it, its name
    /// as bytes; the node `odd` is named `odd_name` instead.
    fn chunk(odd_name: ScalarValue) -> Store {
        let mut store = Store::new("5d2e7c1a-9b3f-4e8d-a6c4-1f0b2e3d4c5a");
        store
            .declare(Schema {
                types: vec![Type {
                    name: TREE.to_owned(),
                    fields: Vec::new(),
                    nested: Vec::new(),
                    live: None,
                    founding: Vec::new(),
                    origin: None,
                    version: 1,
                }],
                ..Schema::default()
            })
            .unwrap();
        store
            .put(
                TREE,
                "chunk.1",
                collab_types::store::Resource {
                    readers: "*".to_owned(),
                    parent: None,
                    order: None,
                    fields: std::collections::BTreeMap::new(),
                    read: None,
                },
                &Stamp::default(),
            )
            .unwrap();
        store
            .edit_content(TREE, "chunk.1", &Stamp::default(), |tx, root| {
                let nodes = tx.put_object(root, "nodes", ObjType::Map)?;
                for n in 0..CHUNK_NODES {
                    let node = tx.put_object(&nodes, format!("node-{n}"), ObjType::Map)?;
                    let name = if n == 1 {
                        odd_name.clone()
                    } else {
                        ScalarValue::Bytes(format!("file {n}.txt").into_bytes())
                    };
                    tx.put(&node, "name", name)?;
                    tx.put(&node, "parent", "root")?;
                    tx.put(&node, "kind", "file")?;
                    tx.put(&node, "hash", hash(n))?;
                    tx.put(&node, "size", 12_u64)?;
                    tx.put(&node, "mtime", 1_u64)?;
                    tx.put(&node, "author", "ada")?;
                }
                Ok(())
            })
            .unwrap();
        store
    }

    /// What overwriting the file `node` of the chunk reads whole of what the chunk names, as the
    /// mount writes a file's new content: its hash, size, time and author.
    fn whole_reads(store: &mut Store, node: &str) -> usize {
        let (((), written), samples) = observe(|| {
            store
                .edit_content(TREE, "chunk.1", &Stamp::default(), |tx, _| {
                    let (_, nodes) = tx.get(ROOT, "nodes")?.unwrap();
                    let (_, node) = tx.get(&nodes, node)?.unwrap();
                    tx.put(&node, "hash", hash(CHUNK_NODES.saturating_add(1)))?;
                    tx.put(&node, "size", 13_u64)?;
                    tx.put(&node, "mtime", 2_u64)?;
                    tx.put(&node, "author", "bo")?;
                    Ok(())
                })
                .unwrap()
        });
        assert!(written.is_some(), "the overwrite is a change");
        samples
            .iter()
            .filter(|sample| sample.phase == WHOLE_READ)
            .map(|sample| sample.calls)
            .sum()
    }

    /// A file's overwrite reads what it wrote, not its chunk, whatever another file of the chunk
    /// is named. A member's device writes the tree's chunks as content, which the store admits
    /// by who may write the tree and not by what each value holds, and every reader of the tree
    /// takes a name kept as text (as older devices kept it) as the file's name: a name kept that
    /// way that reads as a content address must not make every later write of the chunk read
    /// everything the chunk names again.
    #[test]
    fn a_files_overwrite_reads_one_node_whatever_its_chunk_names() {
        let address = format!("tilo.content:{}", hash(7));
        // Control: the same name kept as bytes, as the mount and Files' verbs keep every name.
        let mut plain = chunk(ScalarValue::Bytes(address.clone().into_bytes()));
        assert!(
            named_by(&plain).is_empty(),
            "a name kept as bytes names no content"
        );
        let whole = whole_reads(&mut plain, "node-500");
        assert_eq!(
            whole, 0,
            "an overwrite in a chunk that names nothing read everything the chunk names"
        );
        for name in [
            address.clone(),
            format!("blake3:{}:12", hash(7)),
            format!("see tilo.content:{} here", hash(7)),
        ] {
            let mut named = chunk(ScalarValue::Str(name.clone().into()));
            assert_eq!(
                named_by(&named),
                vec![(TREE.to_owned(), "chunk.1".to_owned())],
                "a file named {name:?} makes its chunk name the address"
            );
            for node in ["node-500", "node-1"] {
                let whole = whole_reads(&mut named, node);
                assert_eq!(
                    whole, 0,
                    "overwriting {node} in a chunk with a file named {name:?} read everything \
                     the chunk of {CHUNK_NODES} nodes names, not the node it wrote"
                );
            }
        }
    }

    /// A name written back as bytes takes its address with it, and written as text again names
    /// it: a write that replaces a name puts its names back, read wherever the name was held.
    #[test]
    fn a_name_kept_as_bytes_again_un_names_the_hash() {
        let address = format!("tilo.content:{}", hash(7));
        let mut store = chunk(ScalarValue::Str(address.clone().into()));
        assert_eq!(
            named_by(&store),
            vec![(TREE.to_owned(), "chunk.1".to_owned())],
            "the chunk names the address of the name it holds as text"
        );
        let rename = |store: &mut Store, name: ScalarValue| {
            store
                .edit_content(TREE, "chunk.1", &Stamp::default(), |tx, _| {
                    let (_, nodes) = tx.get(ROOT, "nodes")?.unwrap();
                    let (_, node) = tx.get(&nodes, "node-1")?.unwrap();
                    tx.put(&node, "name", name)?;
                    Ok(())
                })
                .unwrap();
        };
        rename(&mut store, ScalarValue::Bytes(b"file 1.txt".to_vec()));
        assert!(
            named_by(&store).is_empty(),
            "a name kept as bytes again no longer names the hash"
        );
        rename(&mut store, ScalarValue::Str(address.into()));
        assert_eq!(
            named_by(&store),
            vec![(TREE.to_owned(), "chunk.1".to_owned())],
            "the name kept as text again names the hash"
        );
    }
}
