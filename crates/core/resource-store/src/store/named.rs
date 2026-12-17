//! The content a resource's own content names: every `tilo-blob://` link and `tilo.content:`
//! address in its rich text (its words, its marks and its blocks), its lists and its maps (their
//! keys too), read from its content document as each write leaves it, so whoever reads the
//! resource reads what it names by its address ([`crate::Index::naming_content`]). A files tree
//! chunk names none: its nodes name their files by hash, and what a chunk's readers read by an
//! address they read through the tree.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use automerge::{
    Automerge, ChangeHash, ObjId, ObjType, Patch, PatchAction, ROOT, ReadDoc as _, ScalarValue,
    ScalarValueRef, Span, Value, ValueRef, hydrate,
};

use super::Store;
use crate::index::Names;

impl Store {
    /// Note what the content document `doc_id` names now, when it is the content of a resource
    /// ([`super::content_resource`]) and this store holds it: a write of it, a peer's change or
    /// its load. A document only a snapshot restored is noted from that snapshot.
    ///
    /// `changed` is what the write or the peer's change did to the document, and the heads it
    /// held before they did it, when that is all that happened to it since it was last noted:
    /// what it names is then read from the values the change replaced and the ones it left, not
    /// the whole document, so a write costs what it changed, however much the rest names.
    /// `None` reads the whole document.
    pub(super) fn note_named_content(
        &mut self,
        doc_id: &str,
        changed: Option<(&[Patch], &[ChangeHash])>,
    ) {
        let Some((kind, id)) = super::content_resource(doc_id) else {
            return;
        };
        // A files tree chunk's nodes name their files by hash as the tree protocol writes them,
        // and what its readers read by address they read through the tree: nothing reads a chunk
        // as naming content, so none of it is read here, whole or from a change.
        if kind == collab_types::FILES_TREE_KIND {
            return;
        }
        let Some(doc) = self.docs.get(doc_id) else {
            return;
        };
        let before = self.index.names_in(doc_id);
        let named = changed.map_or_else(
            || {
                let mut named = Names::new();
                // A read of everything the document names, marked so an observation of a write
                // tells it from a write that read only what it changed.
                tilo_actions::profiling::measure("store.named_whole_read", || {
                    object(doc, &ROOT, None, &mut named);
                });
                named
            },
            |(patches, heads)| named_after(doc, before.clone(), heads, patches),
        );
        if named == before {
            return;
        }
        let (kind, id) = (kind.to_owned(), id.to_owned());
        self.index.name_in_content(doc_id, (&kind, &id), named);
    }
}

/// What a document that named `named` names once `patches` changed it, held against what it held
/// at `heads`, the heads before the change: each value the change replaced takes back the names
/// it held then and adds the ones it holds now, so a write costs what it changed, however much
/// the rest of the document names.
fn named_after(
    doc: &Automerge,
    mut named: Names,
    heads: &[ChangeHash],
    patches: &[Patch],
) -> Names {
    let (entries, mut objects, inserted) = written(patches);
    objects_held_by_entries(doc, &entries, heads, &mut objects);
    for ((obj, key), above) in &entries {
        // An entry under an object the change wrote whole is read with that object.
        if objects.contains_key(obj) || above.iter().any(|above| objects.contains_key(above)) {
            continue;
        }
        let before = doc.get_at(obj, key.as_str(), heads).ok().flatten();
        let now = doc.get(obj, key.as_str()).ok().flatten();
        // A key's own text names what it names once, wherever its value came from: a key this
        // change made takes that with it, and one it took away gives it back.
        match (&before, &now) {
            (None, Some(_)) => words(key, &mut named),
            (Some(_), None) => unwords(key, &mut named),
            _ => {}
        }
        if let Some((Value::Scalar(value), _)) = &before {
            take_scalar(value, &mut named);
        }
        if let Some((Value::Scalar(value), _)) = &now {
            scalar(value, &mut named);
        }
    }
    for (obj, written) in &objects {
        // An object under an object the change wrote whole is read with that object.
        if written
            .above
            .iter()
            .any(|above| objects.contains_key(above))
        {
            continue;
        }
        // Nothing named anywhere, nothing this object named before can be taken back.
        if !named.is_empty() {
            let mut then = Names::new();
            object(doc, obj, Some(heads), &mut then);
            for (address, count) in then {
                uncount(&mut named, &address, count);
            }
        }
        // An object the document gave up holds nothing it holds; one it still holds names what
        // it holds now.
        if written.held {
            object(doc, obj, None, &mut named);
        }
    }
    // What a list put in is named as it was put: an insertion replaces nothing, and an object a
    // change put in is read with the entries that filled it or as the object it was written as.
    for (obj, value) in inserted {
        if objects.contains_key(&obj) {
            continue;
        }
        scalar(&value, &mut named);
    }
    named
}

/// The objects above a written value in its document.
type Above = BTreeSet<ObjId>;

/// The map entries a change wrote, each with the objects above it.
type Entries = BTreeMap<(ObjId, String), Above>;

/// An object a change wrote, or one a map entry gave up: the objects above it, and whether the
/// document holds it now.
struct Written {
    above: Above,
    held: bool,
}

/// The objects a change wrote, by id.
type Objects = BTreeMap<ObjId, Written>;

/// What a list put in that names nothing on its own, and no object holds it: a scalar, by the
/// list it went into.
type Inserted = Vec<(ObjId, Cow<'static, ScalarValue>)>;

/// The map entries and the sequence and text objects a change's `patches` wrote, each once with
/// the objects above it, and the scalars it inserted: what the document names is what each entry
/// and object holds at the end of the change, not what every one of its patches left behind on
/// the way, and an insertion takes nothing back, so what it put is added as it was put.
fn written(patches: &[Patch]) -> (Entries, Objects, Inserted) {
    let mut entries = Entries::new();
    let mut objects = Objects::new();
    let mut inserted = Inserted::new();
    for patch in patches {
        let above: BTreeSet<ObjId> = patch.path.iter().map(|(obj, _)| obj.clone()).collect();
        match &patch.action {
            PatchAction::PutMap { key, .. } | PatchAction::DeleteMap { key } => {
                entries
                    .entry((patch.obj.clone(), key.clone()))
                    .or_insert(above);
            }
            PatchAction::Insert { values, .. } => {
                for (value, _, _) in values.iter() {
                    if let Value::Scalar(value) = value {
                        inserted.push((patch.obj.clone(), value.clone()));
                    }
                }
            }
            PatchAction::PutSeq { .. }
            | PatchAction::DeleteSeq { .. }
            | PatchAction::SpliceText { .. }
            | PatchAction::Mark { .. } => {
                objects
                    .entry(patch.obj.clone())
                    .or_insert(Written { above, held: true });
            }
            PatchAction::Increment { .. } | PatchAction::Conflict { .. } => {}
        }
    }
    (entries, objects, inserted)
}

/// The objects the change put in or replaced through a map entry ([`named_after`]): an entry
/// whose value is an object is read whole, so that object is one the change wrote, with the
/// objects above the entry above it.
fn objects_held_by_entries(
    doc: &Automerge,
    entries: &Entries,
    heads: &[ChangeHash],
    objects: &mut Objects,
) {
    for ((obj, key), above) in entries {
        let mut above = above.clone();
        above.insert(obj.clone());
        // What the entry held before the change is named as it stood then, whether or not the
        // document holds it now; what it holds now is named as it stands.
        for (value, held) in [
            (doc.get_at(obj, key.as_str(), heads).ok().flatten(), false),
            (doc.get(obj, key.as_str()).ok().flatten(), true),
        ] {
            let Some((Value::Object(_), id)) = value else {
                continue;
            };
            objects
                .entry(id)
                .and_modify(|written| written.held |= held)
                .or_insert_with(|| Written {
                    above: above.clone(),
                    held,
                });
        }
    }
}

/// What `obj` of `doc` names, and every object in it, as it stands at `heads` (`None` for as it
/// stands now).
fn object(doc: &Automerge, obj: &ObjId, heads: Option<&[ChangeHash]>, named: &mut Names) {
    match doc.object_type(obj) {
        // Read in one pass over the object: a lookup of each key or index seeks it in the whole
        // document again, so a walk of a large one costs its size for each of its values.
        Ok(ObjType::Map | ObjType::Table) => {
            let items: Vec<_> = match heads {
                Some(heads) => doc.map_range_at(obj, .., heads).collect(),
                None => doc.map_range(obj, ..).collect(),
            };
            for item in items {
                words(&item.key, named);
                match &item.value {
                    ValueRef::Object(_) => object(doc, &item.id(), heads, named),
                    ValueRef::Scalar(value) => scalar_ref(value, named),
                }
            }
        }
        Ok(ObjType::List) => {
            let items: Vec<_> = match heads {
                Some(heads) => doc.list_range_at(obj, .., heads).collect(),
                None => doc.list_range(obj, ..).collect(),
            };
            for item in items {
                match &item.value {
                    ValueRef::Object(_) => object(doc, &item.id(), heads, named),
                    ValueRef::Scalar(value) => scalar_ref(value, named),
                }
            }
        }
        Ok(ObjType::Text) => {
            let spans: Vec<Span> = match heads {
                Some(heads) => doc.spans_at(obj, heads).into_iter().flatten().collect(),
                None => doc.spans(obj).into_iter().flatten().collect(),
            };
            for span in spans {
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

/// What a text scalar names, one per place.
fn scalar(value: &ScalarValue, named: &mut Names) {
    if let ScalarValue::Str(text) = value {
        words(text, named);
    }
}

/// What a text scalar read in place names, one per place.
fn scalar_ref(value: &ScalarValueRef<'_>, named: &mut Names) {
    if let ScalarValueRef::Str(text) = value {
        words(text, named);
    }
}

/// Take back what a text scalar named.
fn take_scalar(value: &ScalarValue, named: &mut Names) {
    if let ScalarValue::Str(text) = value {
        unwords(text, named);
    }
}

/// What a block of rich text names: its attributes, whatever they hold.
fn hydrated_map(map: &hydrate::Map, named: &mut Names) {
    for (key, entry) in map.iter() {
        words(key, named);
        hydrated(&entry.value, named);
    }
}

fn hydrated(value: &hydrate::Value, named: &mut Names) {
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

/// What `text` names, once for each place in it.
fn words(text: &str, named: &mut Names) {
    for address in tilo_actions::contents_named_in(text) {
        let places = named.entry(address).or_default();
        *places = places.saturating_add(1);
    }
}

/// Take back what `text` named, once for each place in it.
fn unwords(text: &str, named: &mut Names) {
    for address in tilo_actions::contents_named_in(text) {
        uncount(named, &address, 1);
    }
}

/// Take `count` places of `address` back: what the document still names of it stays, and an
/// address whose last place goes is no longer named.
fn uncount(named: &mut Names, address: &str, count: usize) {
    match named.get_mut(address) {
        Some(held) if *held > count => *held = held.saturating_sub(count),
        Some(_) => {
            named.remove(address);
        }
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use automerge::transaction::Transactable as _;
    use automerge::{ObjType, ROOT, ReadDoc as _, ScalarValue};
    use tilo_actions::profiling::observe;

    use crate::{Schema, Stamp, Store, Type, Written};

    /// The kind a workspace's tree is kept as, each of its chunks the content of one record.
    const TREE: &str = "files.tree";
    /// The nodes one chunk of the tree holds when it is full.
    const CHUNK_NODES: usize = 1024;
    /// The scope a read of everything a document names runs as.
    const WHOLE_READ: &str = "store.named_whole_read";

    fn hash(n: usize) -> String {
        format!("{n:064x}")
    }

    /// The resources the store's index says name the content `address`.
    fn named_by(store: &Store, address: &str) -> Vec<(String, String)> {
        store.naming_content(address, &|_| true)
    }

    /// The resources that name the content `hash(7)`.
    fn naming_the_chunk(store: &Store) -> Vec<(String, String)> {
        named_by(store, &hash(7))
    }

    /// The names the index holds for the chunk's document, each with its places, against what a
    /// read of the whole document says it names.
    fn whole_read_agrees(store: &mut Store, what: &str) {
        let doc = store
            .content_doc(TREE, "chunk.1")
            .expect("the chunk has a content document");
        let written = store.index().names_in(&doc);
        store.note_named_content(&doc, None);
        assert_eq!(
            store.index().names_in(&doc),
            written,
            "{what}: what the writes left is what the whole document names"
        );
    }

    /// A store holding one full chunk of a tree, each node as the mount writes it, its name
    /// as bytes; the node `node-1` is named `odd_name` instead.
    fn chunk(odd_name: &ScalarValue) -> Store {
        chunked(odd_name).0
    }

    /// A store holding one full chunk of a tree, and the writes that make it, for a peer to take.
    fn chunked(odd_name: &ScalarValue) -> (Store, Vec<Written>) {
        let mut store = tree();
        let chunk = store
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
        let nodes = store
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
            .unwrap()
            .1
            .expect("the chunk is a change");
        let mut writes = chunk;
        writes.push(nodes);
        (store, writes)
    }

    /// A store that declares the kind a workspace's tree is kept as, holding nothing.
    fn tree() -> Store {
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
    }

    /// What a write of one change to the chunk reads whole of what the chunk names.
    fn writing(
        store: &mut Store,
        edit: impl FnOnce(
            &mut automerge::transaction::Transaction<'_>,
        ) -> Result<(), automerge::AutomergeError>,
    ) -> usize {
        let (written, samples) = observe(|| {
            store
                .edit_content(TREE, "chunk.1", &Stamp::default(), |tx, _| edit(tx))
                .unwrap()
        });
        assert!(written.1.is_some(), "the write is a change");
        whole_reads_of(&samples)
    }

    /// How many reads of everything a document names `samples` took.
    fn whole_reads_of(samples: &[tilo_actions::profiling::Sample]) -> usize {
        samples
            .iter()
            .filter(|sample| sample.phase == WHOLE_READ)
            .map(|sample| sample.calls)
            .sum()
    }

    /// What overwriting the file `node` of the chunk reads whole of what the chunk names, as the
    /// mount writes a file's new content: its hash, size, time and author.
    fn whole_reads(store: &mut Store, node: &str) -> usize {
        writing(store, |tx| {
            let (_, nodes) = tx.get(ROOT, "nodes")?.unwrap();
            let (_, node) = tx.get(&nodes, node)?.unwrap();
            tx.put(&node, "hash", hash(CHUNK_NODES.saturating_add(1)))?;
            tx.put(&node, "size", 13_u64)?;
            tx.put(&node, "mtime", 2_u64)?;
            tx.put(&node, "author", "bo")?;
            Ok(())
        })
    }

    /// A file's overwrite reads what it wrote, not its chunk, whatever another file of the chunk
    /// holds. A member's device writes the tree's chunks as content, which the store admits by who
    /// may write the tree and not by what each value holds: a name kept as text (as older devices
    /// kept it) that reads as a content address names nothing, and every overwrite reads the node
    /// it wrote, never everything the chunk holds.
    #[test]
    fn a_files_overwrite_reads_one_node_whatever_its_chunk_names() {
        let address = format!("tilo.content:{}", hash(7));
        // Control: the same name kept as bytes, as the mount and Files' verbs keep every name.
        let mut plain = chunk(&ScalarValue::Bytes(address.clone().into_bytes()));
        assert!(
            naming_the_chunk(&plain).is_empty(),
            "a name kept as bytes names no content"
        );
        let whole = whole_reads(&mut plain, "node-500");
        assert_eq!(
            whole, 0,
            "an overwrite in a chunk that names nothing read everything the chunk names"
        );
        for name in [
            address,
            format!("blake3:{}:12", hash(7)),
            format!("see tilo.content:{} here", hash(7)),
        ] {
            let mut holding = chunk(&ScalarValue::Str(name.clone().into()));
            assert!(
                naming_the_chunk(&holding).is_empty(),
                "a file named {name:?} makes its chunk name nothing"
            );
            for node in ["node-500", "node-1"] {
                let whole = whole_reads(&mut holding, node);
                assert_eq!(
                    whole, 0,
                    "overwriting {node} in a chunk with a file named {name:?} read everything \
                     the chunk of {CHUNK_NODES} nodes names, not the node it wrote"
                );
                whole_read_agrees(
                    &mut holding,
                    "an overwrite in a chunk that names an address",
                );
            }
        }
    }

    /// A chunk names nothing, however a node's name is kept or replaced: a name kept as text that
    /// reads as a content address is not noted, and kept as bytes again changes nothing.
    #[test]
    fn a_name_kept_as_text_names_nothing() {
        let address = format!("tilo.content:{}", hash(7));
        let mut store = chunk(&ScalarValue::Str(address.clone().into()));
        assert!(
            naming_the_chunk(&store).is_empty(),
            "a chunk names nothing of the address its name reads as"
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
            naming_the_chunk(&store).is_empty(),
            "a name kept as bytes again names nothing either"
        );
        whole_read_agrees(&mut store, "a name kept as bytes again");
        rename(&mut store, ScalarValue::Str(address.into()));
        assert!(
            naming_the_chunk(&store).is_empty(),
            "the name kept as text again names nothing"
        );
        whole_read_agrees(&mut store, "a name kept as text again");
    }

    /// A name held in many places is named nowhere: a member whose text reads as an address in
    /// many nodes makes no write of any of them read the whole chunk, and replacing one place with
    /// another leaves nothing noted.
    #[test]
    fn a_name_in_many_places_is_named_nowhere() {
        let address = format!("tilo.content:{}", hash(7));
        let mut store = chunk(&ScalarValue::Str(address.clone().into()));
        let whole = writing(&mut store, |tx| {
            let (_, nodes) = tx.get(ROOT, "nodes")?.unwrap();
            let (_, node) = tx.get(&nodes, "node-2")?.unwrap();
            tx.put(&node, "name", ScalarValue::Str(address.clone().into()))?;
            Ok(())
        });
        assert_eq!(
            whole, 0,
            "a name written over one that names nothing read the whole chunk"
        );
        let whole = writing(&mut store, |tx| {
            let (_, nodes) = tx.get(ROOT, "nodes")?.unwrap();
            let (_, node) = tx.get(&nodes, "node-1")?.unwrap();
            tx.put(&node, "name", ScalarValue::Bytes(b"file 1.txt".to_vec()))?;
            Ok(())
        });
        assert_eq!(
            whole, 0,
            "replacing a name another place holds read the whole chunk"
        );
        assert!(
            naming_the_chunk(&store).is_empty(),
            "neither place names the address"
        );
        whole_read_agrees(&mut store, "a name replaced where another place holds it");
        writing(&mut store, |tx| {
            let (_, nodes) = tx.get(ROOT, "nodes")?.unwrap();
            let (_, node) = tx.get(&nodes, "node-2")?.unwrap();
            tx.put(&node, "name", ScalarValue::Bytes(b"file 2.txt".to_vec()))?;
            Ok(())
        });
        assert!(
            naming_the_chunk(&store).is_empty(),
            "the address is named with no place left"
        );
        whole_read_agrees(&mut store, "a name replaced where no other place holds it");
    }

    /// A key's own text names nothing in a chunk: a key that reads as a content address is not
    /// noted while it is held, and deleting it takes nothing back.
    #[test]
    fn a_key_whose_text_names_content_is_named_nowhere() {
        let key = format!("tilo.content:{}", hash(9));
        let mut store = chunk(&ScalarValue::Str(
            format!("tilo.content:{}", hash(7)).into(),
        ));
        let whole = writing(&mut store, |tx| {
            let (_, nodes) = tx.get(ROOT, "nodes")?.unwrap();
            let (_, node) = tx.get(&nodes, "node-3")?.unwrap();
            tx.put(&node, key.as_str(), "kept")?;
            Ok(())
        });
        assert_eq!(
            whole, 0,
            "a key whose text names an address read the whole chunk"
        );
        assert!(
            named_by(&store, &hash(9)).is_empty(),
            "a key's text names nothing"
        );
        whole_read_agrees(&mut store, "a key added whose text names an address");
        let whole = writing(&mut store, |tx| {
            let (_, nodes) = tx.get(ROOT, "nodes")?.unwrap();
            let (_, node) = tx.get(&nodes, "node-3")?.unwrap();
            tx.delete(&node, key.as_str())?;
            Ok(())
        });
        assert_eq!(
            whole, 0,
            "deleting a key whose text names an address read the whole chunk"
        );
        assert!(
            named_by(&store, &hash(9)).is_empty(),
            "a deleted key's name is not noted either"
        );
        whole_read_agrees(&mut store, "a key deleted whose text named an address");
    }

    /// Deleting a file takes the names its node held with it, and reads that node, not its chunk.
    #[test]
    fn a_deleted_nodes_names_go_with_it() {
        let mut store = chunk(&ScalarValue::Str(
            format!("tilo.content:{}", hash(7)).into(),
        ));
        let whole = writing(&mut store, |tx| {
            let (_, nodes) = tx.get(ROOT, "nodes")?.unwrap();
            tx.delete(&nodes, "node-1")?;
            Ok(())
        });
        assert_eq!(whole, 0, "deleting a node read the whole chunk");
        assert!(
            naming_the_chunk(&store).is_empty(),
            "the deleted node's name goes with it"
        );
        whole_read_agrees(&mut store, "a node deleted whose name named an address");
    }

    /// A write that puts a name and takes it back leaves nothing named: what the change leaves,
    /// not what each of its patches wrote on the way, is what the document names.
    #[test]
    fn a_name_put_and_taken_back_names_nothing() {
        let mut store = chunk(&ScalarValue::Str(
            format!("tilo.content:{}", hash(7)).into(),
        ));
        let whole = writing(&mut store, |tx| {
            let (_, nodes) = tx.get(ROOT, "nodes")?.unwrap();
            let (_, node) = tx.get(&nodes, "node-4")?.unwrap();
            tx.put(
                &node,
                "name",
                ScalarValue::Str(format!("tilo.content:{}", hash(8)).into()),
            )?;
            tx.put(&node, "name", ScalarValue::Bytes(b"file 4.txt".to_vec()))?;
            Ok(())
        });
        assert_eq!(
            whole, 0,
            "a name put and taken back in one change read the whole chunk"
        );
        assert!(
            named_by(&store, &hash(8)).is_empty(),
            "a name the change took back is not named"
        );
        whole_read_agrees(&mut store, "a name put and taken back in one change");
    }

    /// A peer's write reads the value it replaced, as this device's does: a change that arrives
    /// whole is noted from the heads it was made on.
    #[test]
    fn a_peers_write_reads_the_value_it_replaced() {
        let (mut local, writes) = chunked(&ScalarValue::Str(
            format!("tilo.content:{}", hash(7)).into(),
        ));
        let mut peer = tree();
        peer.apply_writes(&writes).unwrap();
        let ((), changed) = peer
            .edit_content(TREE, "chunk.1", &Stamp::default(), |tx, _| {
                let (_, nodes) = tx.get(ROOT, "nodes")?.unwrap();
                let (_, node) = tx.get(&nodes, "node-500")?.unwrap();
                tx.put(&node, "hash", hash(3))?;
                Ok(())
            })
            .unwrap();
        let changed = changed.expect("the overwrite is a change");
        let (taken, samples) = observe(|| local.apply_writes(std::slice::from_ref(&changed)));
        taken.unwrap();
        assert_eq!(
            whole_reads_of(&samples),
            0,
            "a peer's write read the whole chunk"
        );
        whole_read_agrees(&mut local, "a peer's write");
    }

    /// A text a chunk holds is read where it was written, and the names it holds are noted as it
    /// leaves them.
    #[test]
    fn a_text_a_chunk_holds_is_read_where_it_was_written() {
        let words = format!("see tilo.content:{} in the note", hash(7));
        let mut store = chunk(&ScalarValue::Bytes(b"file 1.txt".to_vec()));
        let whole = writing(&mut store, |tx| {
            let (_, nodes) = tx.get(ROOT, "nodes")?.unwrap();
            let (_, node) = tx.get(&nodes, "node-6")?.unwrap();
            let prose = tx.put_object(&node, "note", ObjType::Text)?;
            tx.splice_text(&prose, 0, 0, &words)?;
            Ok(())
        });
        assert_eq!(
            whole, 0,
            "a text written into a node read what the chunk names whole"
        );
        assert!(
            named_by(&store, &hash(7)).is_empty(),
            "the text's words name nothing"
        );
        whole_read_agrees(&mut store, "a text written into a node");
        let whole = writing(&mut store, |tx| {
            let (_, nodes) = tx.get(ROOT, "nodes")?.unwrap();
            let (_, node) = tx.get(&nodes, "node-6")?.unwrap();
            let (_, prose) = tx.get(&node, "note")?.unwrap();
            tx.splice_text(&prose, 0, 0, "a ")?;
            Ok(())
        });
        assert_eq!(
            whole, 0,
            "a write to a text a chunk holds read what the chunk names whole"
        );
        assert!(
            named_by(&store, &hash(7)).is_empty(),
            "the text still names nothing"
        );
        whole_read_agrees(&mut store, "a write to a text a chunk holds");
    }

    /// A list a chunk holds is read where it was written: adding to it names what it added, and
    /// taking a link away takes its name with it.
    #[test]
    fn a_list_a_chunk_holds_is_read_where_it_was_written() {
        let link = format!("tilo.content:{}", hash(7));
        let mut store = chunk(&ScalarValue::Bytes(b"file 1.txt".to_vec()));
        let whole = writing(&mut store, |tx| {
            let (_, nodes) = tx.get(ROOT, "nodes")?.unwrap();
            let (_, node) = tx.get(&nodes, "node-5")?.unwrap();
            let listing = tx.put_object(&node, "notes", ObjType::List)?;
            tx.insert(&listing, 0, ScalarValue::Str(link.clone().into()))?;
            Ok(())
        });
        assert_eq!(
            whole, 0,
            "a list written into a node read what the chunk names whole"
        );
        assert!(
            named_by(&store, &hash(7)).is_empty(),
            "the link the list holds names nothing"
        );
        whole_read_agrees(&mut store, "a list written into a node");
        let whole = writing(&mut store, |tx| {
            let (_, nodes) = tx.get(ROOT, "nodes")?.unwrap();
            let (_, node) = tx.get(&nodes, "node-5")?.unwrap();
            let (_, listing) = tx.get(&node, "notes")?.unwrap();
            tx.insert(&listing, 1, "a note")?;
            Ok(())
        });
        assert_eq!(
            whole, 0,
            "adding to a list a chunk holds read what the chunk names whole"
        );
        assert!(
            named_by(&store, &hash(7)).is_empty(),
            "the link the list still holds names nothing"
        );
        whole_read_agrees(&mut store, "a note added to a list");
        let whole = writing(&mut store, |tx| {
            let (_, nodes) = tx.get(ROOT, "nodes")?.unwrap();
            let (_, node) = tx.get(&nodes, "node-5")?.unwrap();
            let (_, listing) = tx.get(&node, "notes")?.unwrap();
            tx.delete(&listing, 0)?;
            Ok(())
        });
        assert_eq!(
            whole, 0,
            "taking an element of a list away read what the chunk names whole"
        );
        assert!(
            naming_the_chunk(&store).is_empty(),
            "the link's name goes with it"
        );
        whole_read_agrees(&mut store, "a link taken out of a list");
    }

    /// A snapshot of a chunk names nothing, and a start from it names nothing: what a chunk's
    /// writes leave no names of, a snapshot and a start leave none of either, whatever its nodes
    /// hold.
    #[test]
    fn a_snapshot_of_a_chunk_names_nothing() {
        let address = format!("tilo.content:{}", hash(7));
        let mut store = chunk(&ScalarValue::Str(address.clone().into()));
        writing(&mut store, |tx| {
            let (_, nodes) = tx.get(ROOT, "nodes")?.unwrap();
            let (_, node) = tx.get(&nodes, "node-2")?.unwrap();
            tx.put(&node, "name", ScalarValue::Str(address.clone().into()))?;
            Ok(())
        });
        let doc = store
            .content_doc(TREE, "chunk.1")
            .expect("the chunk has a content document");
        let held = store
            .index()
            .get(TREE, "chunk.1")
            .expect("the chunk is indexed")
            .doc
            .clone();
        let snapshot = store
            .snapshot(&doc)
            .expect("the content document is indexed");
        let heads = store
            .index()
            .heads(&doc)
            .expect("the content document has heads")
            .to_vec();
        let held_snapshot = store
            .snapshot(&held)
            .expect("the document that holds the chunk is indexed");
        let held_heads = store
            .index()
            .heads(&held)
            .expect("the document that holds the chunk has heads")
            .to_vec();
        let content_bytes = store
            .document(&doc)
            .expect("the content document is in memory")
            .save();
        let held_bytes = store
            .document(&held)
            .expect("the document that holds the chunk is in memory")
            .save();
        let (first, second) = ((doc.clone(), content_bytes), (held.clone(), held_bytes));
        let mut started = Store::with_source(
            "5d2e7c1a-9b3f-4e8d-a6c4-1f0b2e3d4c5a",
            Box::new(move |asked: &str| {
                if asked == first.0 {
                    Some(first.1.clone())
                } else if asked == second.0 {
                    Some(second.1.clone())
                } else {
                    None
                }
            }),
        );
        assert!(
            started.restore(&held, &held_snapshot, &held_heads),
            "the document that holds the chunk starts from its snapshot"
        );
        assert!(
            started.restore(&doc, &snapshot, &heads),
            "the content document starts from its snapshot"
        );
        assert!(
            named_by(&started, &hash(7)).is_empty(),
            "the snapshots name nothing the chunk named"
        );
        // A place of the address replaced, nothing is named of it either.
        let whole = writing(&mut started, |tx| {
            let (_, nodes) = tx.get(ROOT, "nodes")?.unwrap();
            let (_, node) = tx.get(&nodes, "node-1")?.unwrap();
            tx.put(&node, "name", ScalarValue::Bytes(b"file 1.txt".to_vec()))?;
            Ok(())
        });
        assert_eq!(
            whole, 0,
            "a write over a start from snapshots read what the chunk names whole"
        );
        assert!(
            named_by(&started, &hash(7)).is_empty(),
            "the address another place holds is named nowhere over the snapshots"
        );
        whole_read_agrees(&mut started, "a write over a start from snapshots");
        writing(&mut started, |tx| {
            let (_, nodes) = tx.get(ROOT, "nodes")?.unwrap();
            let (_, node) = tx.get(&nodes, "node-2")?.unwrap();
            tx.put(&node, "name", ScalarValue::Bytes(b"file 2.txt".to_vec()))?;
            Ok(())
        });
        assert!(
            naming_the_chunk(&started).is_empty(),
            "the address is named with its last place replaced"
        );
    }

    /// The snapshot layout before the place counts, as a build of it read: the addresses a
    /// content document names, each once. Kept here so a snapshot this build saves is read as
    /// that build reads it, which is what a device rolled back to it does.
    #[derive(serde::Deserialize)]
    #[allow(
        dead_code,
        reason = "a frozen layout is read off the bytes, not by field"
    )]
    struct LayoutBefore {
        format: u32,
        readers: String,
        heads: Vec<[u8; 32]>,
        resources: Vec<LayoutBeforeResource>,
        names: Vec<String>,
    }

    #[derive(serde::Deserialize)]
    #[allow(
        dead_code,
        reason = "a frozen layout is read off the bytes, not by field"
    )]
    struct LayoutBeforeResource {
        kind: String,
        id: String,
        parent: Option<String>,
        order: Option<String>,
        fields: Vec<(String, collab_types::store::Cell)>,
    }

    /// What the build before the place counts reads of `snapshot`: `None` for one it does not
    /// read, which its start answers by reading the document instead.
    fn before_this_build(snapshot: &[u8]) -> Option<LayoutBefore> {
        let before: LayoutBefore = postcard::from_bytes(snapshot).ok()?;
        (before.format == 2).then_some(before)
    }

    /// A device rolled back to the build before the place counts reads no snapshot this build
    /// saves, and starts its document instead: the document names what the snapshot named, so
    /// the discard costs the read of it and no state. A chunk names nothing, so what both hold
    /// is nothing.
    #[test]
    fn a_snapshot_of_this_build_is_discarded_by_the_build_before_it() {
        let address = format!("tilo.content:{}", hash(7));
        let mut store = chunk(&ScalarValue::Str(address.clone().into()));
        // A second place holds the same text, so a chunk that named it would hold counts, not
        // the plain set the layout before this one held.
        writing(&mut store, |tx| {
            let (_, nodes) = tx.get(ROOT, "nodes")?.unwrap();
            let (_, node) = tx.get(&nodes, "node-2")?.unwrap();
            tx.put(&node, "name", ScalarValue::Str(address.clone().into()))?;
            Ok(())
        });
        let doc = store
            .content_doc(TREE, "chunk.1")
            .expect("the chunk has a content document");
        let places = store.index().names_in(&doc);
        assert!(
            !places.contains_key(&hash(7)),
            "a chunk names nothing for the snapshot to count"
        );
        let snapshot = store
            .snapshot(&doc)
            .expect("the content document is indexed");
        assert!(
            before_this_build(&snapshot).is_none(),
            "a build before the place counts reads no snapshot of this layout"
        );
        // What that build starts instead: its document, read whole, names what the snapshot did,
        // which is nothing.
        let bytes = store
            .document(&doc)
            .expect("the content document is in memory")
            .save();
        let mut restarted = tree();
        restarted.load(&doc, &bytes).unwrap();
        assert_eq!(
            restarted.index().names_in(&doc),
            places,
            "the document names what the snapshot named"
        );
    }

    /// The scope a read of a tree change's values runs as.
    const TREE_VALUES: &str = "store.tree_values";

    /// How many reads of a tree change's values `samples` took.
    fn tree_values(samples: &[tilo_actions::profiling::Sample]) -> usize {
        samples
            .iter()
            .filter(|sample| sample.phase == TREE_VALUES)
            .map(|sample| sample.calls)
            .sum()
    }

    /// Starting a store from a tree chunk reads none of its changes' values: the values are what
    /// judging a change reads, and a start judges nothing.
    #[test]
    fn a_load_of_a_tree_chunk_reads_no_values() {
        let (store, _) = chunked(&ScalarValue::Str(
            format!("tilo.content:{}", hash(7)).into(),
        ));
        let doc = store
            .content_doc(TREE, "chunk.1")
            .expect("the chunk has a content document");
        let bytes = store
            .document(&doc)
            .expect("the content document is in memory")
            .save();
        let mut restarted = tree();
        let (loaded, samples) = observe(|| restarted.load(&doc, &bytes));
        loaded.unwrap();
        assert_eq!(
            tree_values(&samples),
            0,
            "a start read the values of the chunk's changes"
        );
    }

    /// Judging a write of a tree chunk reads its values once, and no holder reads them a second
    /// time for the same change.
    #[test]
    fn a_judged_tree_change_reads_its_values_once() {
        let (mut device, writes) = chunked(&ScalarValue::Str(
            format!("tilo.content:{}", hash(7)).into(),
        ));
        let mut peer = tree();
        peer.apply_writes(&writes).unwrap();
        let ((), changed) = device
            .edit_content(TREE, "chunk.1", &Stamp::default(), |tx, _| {
                let (_, nodes) = tx.get(ROOT, "nodes")?.unwrap();
                let (_, node) = tx.get(&nodes, "node-2")?.unwrap();
                tx.put(&node, "hash", hash(1234))?;
                Ok(())
            })
            .unwrap();
        let changed = changed.expect("the write is a change");
        let (judged, samples) = observe(|| peer.check_write(&changed, [7; 32]));
        assert!(judged.is_ok(), "the values the protocol writes are taken");
        assert_eq!(
            tree_values(&samples),
            1,
            "judging a tree change read its values"
        );
    }
}
