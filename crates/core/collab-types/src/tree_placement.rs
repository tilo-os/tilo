//! Where a node of a workspace's files tree lives, and who reads each chunk of it.
//!
//! A node lives in the chunk its record id names, chosen when it is made, unless the tree's own
//! record places it elsewhere ([`FILES_TREE_PLACEMENTS`]): a node whose readers changed after it
//! was made moves to a chunk sealed to its new readers and keeps its id, so its history, undo,
//! open windows, links and the references agents hold to it stay its own. Every read of a node,
//! and every decision on a write of one, looks its placement up first.
//!
//! A chunk's readers ride in its entry of the tree's list of chunks: `true` for every member,
//! or the text of a reader set ([`Readers`]). A chunk of a reader set travels as the record the
//! workspace's store keeps for that set (`<set>/files.tree/<chunk's record>~0`), so it is sealed
//! under that set's key group and sent only to its readers' devices.
//!
//! A sealed chunk's number comes from its set ([`sealed_chunk`]), past every number a chunk every
//! member reads takes: two devices moving files to the same readers at once list the same chunk
//! for them, and no member can list ahead of time, for readers of their choosing, the chunk a
//! file is moved to.

use automerge::{ObjType, ROOT, ReadDoc, ScalarValue, Value};

use crate::Readers;
use crate::receipt::FILES_TREE_CHUNKS;

/// The map of the tree's own record that places a node in a chunk other than the one its id
/// names, by the node's id: the chunk's number.
pub const FILES_TREE_PLACEMENTS: &str = "placements";

/// The first number of a chunk sealed to a reader set: every chunk before it is one every member
/// reads, numbered from 1 as the tree grows.
pub const SEALED_FROM: u32 = 1 << 31;

/// How many chunks one reader set's files fill before a move to that set is refused.
pub const SEALED_SPAN: u32 = 64;

/// The number of the `nth` chunk sealed to the reader set `readers` (its text): where moved
/// files of that set go, `nth` counting the chunks they filled before.
#[must_use]
pub fn sealed_chunk(readers: &str, nth: u32) -> u32 {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"tilo files tree sealed chunk\0");
    hasher.update(readers.as_bytes());
    hasher.update(&nth.to_be_bytes());
    let [a, b, c, d, ..] = *hasher.finalize().as_bytes();
    SEALED_FROM | (u32::from_be_bytes([a, b, c, d]) & !SEALED_FROM)
}

/// Whether chunk `chunk` may hold what `readers` read: a chunk every member reads is numbered
/// before [`SEALED_FROM`], and a chunk of a set is one of that set's own ([`sealed_chunk`]).
#[must_use]
pub fn listable(chunk: u32, readers: &ChunkReaders) -> bool {
    match readers {
        ChunkReaders::Every => chunk < SEALED_FROM,
        ChunkReaders::Set(set) => (0..SEALED_SPAN).any(|nth| sealed_chunk(set, nth) == chunk),
        ChunkReaders::Unlisted | ChunkReaders::Unreadable => false,
    }
}

/// The record chunk `chunk` of a workspace's tree is when every member reads it: the tree's own
/// record for chunk 0, else `derived:chunk.<n>@<tree record>`.
#[must_use]
pub fn tree_chunk_record(chunk: u32) -> String {
    let tree = crate::person_document_id(crate::FILES_TREE_KIND);
    if chunk == 0 {
        return tree;
    }
    format!("derived:chunk.{chunk}@{tree}")
}

/// The record chunk `chunk` travels as, read by `readers` ([`chunk_readers`]): its plain record
/// for every member, else the record the store keeps for that set, which names the set.
#[must_use]
pub fn chunk_record(chunk: u32, readers: Option<&str>) -> String {
    match readers {
        None => tree_chunk_record(chunk),
        Some(readers) => format!(
            "{}/{}/{}~0",
            crate::reader_set_name(readers),
            crate::FILES_TREE_KIND,
            tree_chunk_record(chunk)
        ),
    }
}

/// The chunk of the tree `record` is, in either form ([`chunk_record`]), and the name of the
/// reader set it is sealed to when it is the store's record of one; `None` for a record that is
/// no part of the tree.
#[must_use]
pub fn chunk_of_record(record: &str) -> Option<(u32, Option<&str>)> {
    let (named, plain) = match crate::store_content_resource(record) {
        Some((kind, plain)) if kind == crate::FILES_TREE_KIND => {
            let name = crate::store_document_readers(record)?;
            (Some(name), plain)
        }
        Some(_) => return None,
        None => (None, record),
    };
    let tree = crate::person_document_id(crate::FILES_TREE_KIND);
    let chunk = if plain == tree {
        0
    } else {
        let number = plain
            .strip_prefix("derived:chunk.")?
            .strip_suffix(tree.as_str())?
            .strip_suffix('@')?;
        if number.is_empty()
            || !number.bytes().all(|b| b.is_ascii_digit())
            || number.starts_with('0')
        {
            return None;
        }
        number.parse().ok()?
    };
    // The tree's own record is every member's: no set seals it.
    let named = named.filter(|name| *name != crate::EVERY_MEMBER);
    (chunk != 0 || named.is_none()).then_some((chunk, named))
}

/// The maps of placements the tree's own record `index` holds, the one it reads first last: two
/// devices that founded it at once each made one, and both place what they hold.
fn placement_maps<D: ReadDoc>(index: &D) -> Vec<automerge::ObjId> {
    index
        .get_all(ROOT, FILES_TREE_PLACEMENTS)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(value, map)| matches!(value, Value::Object(ObjType::Map)).then_some(map))
        .collect()
}

/// The chunk the tree's own record `index` places node `node` in, when its readers moved it from
/// the chunk its id names.
#[must_use]
pub fn placed_chunk<D: ReadDoc>(index: &D, node: &str) -> Option<u32> {
    placement_maps(index)
        .iter()
        .rev()
        .find_map(|map| chunk_number(&index.get(map, node).ok()??.0))
}

/// Every placement the tree's own record `index` holds: each moved node's chunk, by its id.
#[must_use]
pub fn placements<D: ReadDoc>(index: &D) -> std::collections::BTreeMap<String, u32> {
    let mut placed = std::collections::BTreeMap::new();
    for map in placement_maps(index) {
        for node in index.keys(&map) {
            if let Some(chunk) = index
                .get(&map, node.as_str())
                .ok()
                .flatten()
                .and_then(|(value, _)| chunk_number(&value))
            {
                placed.insert(node, chunk);
            }
        }
    }
    placed
}

/// The chunk a placement's value names.
#[must_use]
pub fn chunk_number(value: &Value<'_>) -> Option<u32> {
    match value {
        Value::Scalar(scalar) => match scalar.as_ref() {
            ScalarValue::Uint(chunk) => u32::try_from(*chunk).ok(),
            ScalarValue::Int(chunk) => u32::try_from(*chunk).ok(),
            _ => None,
        },
        Value::Object(_) => None,
    }
    .filter(|chunk| *chunk > 0)
}

/// Who reads a chunk, as its entry in the tree's list of chunks says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChunkReaders {
    /// The list does not name the chunk.
    Unlisted,
    /// Every member: an entry of `true`, or any other value that is no set's text.
    Every,
    /// The reader set the text names ([`tree_readers`]), written as that set writes itself.
    Set(String),
    /// An entry that names no set a chunk may be read by, or names one in other words than the
    /// set's own: the chunk is read by no one.
    Unreadable,
}

impl ChunkReaders {
    /// What the entry `value` says.
    #[must_use]
    pub fn of(value: &Value<'_>) -> Self {
        match value {
            // Any value but a set's text lists a chunk every member reads: that is all a chunk's
            // entry said before readers moved nodes.
            Value::Scalar(scalar) => match scalar.as_ref() {
                ScalarValue::Str(text) => match tree_readers(text) {
                    Some(Readers::EveryMember) => Self::Every,
                    Some(readers) if readers.text() == text.as_str() => Self::Set(text.to_string()),
                    _ => Self::Unreadable,
                },
                _ => Self::Every,
            },
            Value::Object(_) => Self::Unreadable,
        }
    }

    /// The set's text, when it is not every member's.
    #[must_use]
    pub fn set(&self) -> Option<&str> {
        match self {
            Self::Set(text) => Some(text),
            _ => None,
        }
    }
}

/// Who reads chunk `chunk`, as the tree's own record `index` lists it.
#[must_use]
pub fn chunk_readers<D: ReadDoc>(index: &D, chunk: u32) -> ChunkReaders {
    let Ok(Some((Value::Object(ObjType::Map), chunks))) = index.get(ROOT, FILES_TREE_CHUNKS) else {
        return ChunkReaders::Unlisted;
    };
    match index.get(&chunks, chunk.to_string()) {
        Ok(Some((value, _))) => ChunkReaders::of(&value),
        _ => ChunkReaders::Unlisted,
    }
}

/// The reader set `text` names, when a chunk of the tree may be sealed to it: every member, some
/// people, or everyone but some people. A set naming a role or staying on one device is none:
/// a role's holders change without the set's text changing, and the tree is never one device's.
#[must_use]
pub fn tree_readers(text: &str) -> Option<Readers> {
    Readers::parse(text).filter(|readers| {
        matches!(
            readers,
            Readers::EveryMember | Readers::People(_) | Readers::EveryoneBut(_)
        )
    })
}

/// Whether the member of root key `person` reads `readers` ([`tree_readers`]). A tree's sets
/// name no role, so any role a member holds reads one as every other does.
#[must_use]
pub fn tree_readers_include(readers: &Readers, person: &[u8; 32]) -> bool {
    readers
        .named()
        .is_none_or(|named| named.includes(person, Some(tilo_action_policy::Role::Viewer)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use automerge::transaction::Transactable as _;

    /// A chunk of a reader set is the store's record of that set, and reads back as its chunk
    /// with the set's name; a chunk every member reads keeps its plain record.
    #[test]
    fn a_sealed_chunk_record_names_its_chunk_and_its_set() {
        let set = Readers::EveryoneBut([[7; 32]].into()).text();
        let sealed = chunk_record(4, Some(&set));
        let name = crate::reader_set_name(&set);
        assert_eq!(chunk_of_record(&sealed), Some((4, Some(name.as_str()))));
        assert_eq!(chunk_of_record(&chunk_record(4, None)), Some((4, None)));
        assert_eq!(chunk_of_record(&tree_chunk_record(0)), Some((0, None)));
        assert!(crate::is_tree_record(&sealed));
        assert_eq!(
            chunk_of_record(&format!("*/files.tree/{}~0", tree_chunk_record(4))),
            Some((4, None)),
            "the store's record of every member is the plain chunk"
        );
        assert_eq!(chunk_of_record(&chunk_record(0, Some(&set))), None);
        assert_eq!(chunk_of_record("*/tasks.issue#0"), None);
    }

    /// A placement is read off the tree's record, and a chunk's readers off its entry.
    #[test]
    fn a_placement_and_a_chunks_readers_read_off_the_trees_record() {
        let set = Readers::EveryoneBut([[7; 32]].into()).text();
        let mut index = automerge::AutoCommit::new();
        let chunks = index
            .put_object(ROOT, FILES_TREE_CHUNKS, ObjType::Map)
            .unwrap();
        index.put(&chunks, "1", true).unwrap();
        index.put(&chunks, "2", set.as_str()).unwrap();
        index.put(&chunks, "3", "@role:moderator").unwrap();
        let placed = index
            .put_object(ROOT, FILES_TREE_PLACEMENTS, ObjType::Map)
            .unwrap();
        index.put(&placed, "node", 2_u64).unwrap();
        assert_eq!(placed_chunk(&index, "node"), Some(2));
        assert_eq!(placed_chunk(&index, "other"), None);
        assert_eq!(chunk_readers(&index, 1), ChunkReaders::Every);
        assert_eq!(chunk_readers(&index, 2), ChunkReaders::Set(set));
        assert_eq!(chunk_readers(&index, 3), ChunkReaders::Unreadable);
        assert_eq!(chunk_readers(&index, 4), ChunkReaders::Unlisted);
    }
}
