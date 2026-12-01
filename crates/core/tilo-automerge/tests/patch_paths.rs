//! A patch's path is found by looking up each object's place in its parent
//! instead of listing every entry of the parent (vendor/automerge/TILO-PATCH.md):
//! the patches of changes deep in large maps, lists and texts are what
//! crates.io automerge 0.12.0 makes from the same bytes, while entries move,
//! vanish under a concurrent edit and arrive out of order.

use automerge::transaction::Transactable;
use automerge::{ActorId, AutoCommit, ObjId, ObjType, ROOT, ReadDoc, TextEncoding, Value};
use tilo_automerge::ApplyIncoming;

use crate::upstream::{Replica, Rng, agrees_with_upstream};

const ENTRIES: usize = 2_000;

fn child(doc: &AutoCommit, parent: &ObjId, prop: impl Into<automerge::Prop>) -> Option<ObjId> {
    match doc.get(parent, prop).unwrap() {
        Some((Value::Object(_), id)) => Some(id),
        _ => None,
    }
}

fn root(doc: &AutoCommit, key: &str) -> ObjId {
    child(doc, &ROOT, key).unwrap()
}

/// One edit somewhere deep in the document: a file's metadata set, a file
/// added or removed, a row set, inserted before others or removed, text
/// typed before the blocks, a block split off or rewritten.
fn edit(doc: &mut AutoCommit, rng: &mut Rng, step: i64) {
    let (files, rows, body) = (root(doc, "files"), root(doc, "rows"), root(doc, "body"));
    let file = format!("f{:05}", rng.below(ENTRIES as u64 + 200));
    let rows_len = doc.length(&rows);
    let body_len = doc.length(&body);
    match rng.below(9) {
        0 => {
            if let Some(meta) =
                child(doc, &files, file.as_str()).and_then(|f| child(doc, &f, "meta"))
            {
                doc.put(&meta, "size", step).unwrap();
            }
        }
        1 => {
            if child(doc, &files, file.as_str()).is_some() {
                doc.delete(&files, file.as_str()).unwrap();
            }
        }
        2 => {
            let entry = doc.put_object(&files, file.as_str(), ObjType::Map).unwrap();
            let meta = doc.put_object(&entry, "meta", ObjType::Map).unwrap();
            doc.put(&meta, "size", step).unwrap();
        }
        3 if rows_len > 0 => {
            if let Some(row) = child(doc, &rows, rng.below(rows_len as u64) as usize) {
                doc.put(&row, "seen", step).unwrap();
            }
        }
        4 => {
            let row = doc
                .insert_object(&rows, rng.below(rows_len as u64 + 1) as usize, ObjType::Map)
                .unwrap();
            doc.put(&row, "seen", step).unwrap();
        }
        5 if rows_len > 0 => doc
            .delete(&rows, rng.below(rows_len as u64) as usize)
            .unwrap(),
        6 => doc
            .splice_text(&body, rng.below(body_len as u64 + 1) as usize, 0, "ab")
            .unwrap(),
        7 => {
            let block = doc
                .split_block(&body, rng.below(body_len as u64 + 1) as usize)
                .unwrap();
            doc.put(&block, "level", step).unwrap();
        }
        _ => {
            let blocks: Vec<ObjId> = (0..body_len)
                .filter_map(|at| child(doc, &body, at))
                .collect();
            assert!(!blocks.is_empty(), "the body holds its blocks");
            if let Some(block) = blocks.get(rng.below(blocks.len() as u64) as usize) {
                doc.put(block, "level", step).unwrap();
            }
        }
    }
}

/// A document with large maps, lists and a text with blocks, and the changes
/// three actors make deep in them, merging now and then.
fn history(seed: u64, steps: usize) -> (Vec<u8>, Vec<Vec<u8>>) {
    let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut base = AutoCommit::new().with_actor(ActorId::from(&[0xaa][..]));
    let files = base.put_object(ROOT, "files", ObjType::Map).unwrap();
    let rows = base.put_object(ROOT, "rows", ObjType::List).unwrap();
    let body = base.put_object(ROOT, "body", ObjType::Text).unwrap();
    for i in 0..ENTRIES {
        let entry = base
            .put_object(&files, format!("f{i:05}"), ObjType::Map)
            .unwrap();
        let meta = base.put_object(&entry, "meta", ObjType::Map).unwrap();
        base.put(&meta, "size", i64::try_from(i).unwrap()).unwrap();
        let row = base.insert_object(&rows, i, ObjType::Map).unwrap();
        base.put(&row, "seen", i64::try_from(i).unwrap()).unwrap();
    }
    base.splice_text(&body, 0, 0, "the quick brown fox")
        .unwrap();
    for at in [4, 10, 16] {
        base.split_block(&body, at).unwrap();
    }
    base.commit();
    let base_bytes = base.save();

    let mut actors: Vec<AutoCommit> = (1..=3u8)
        .map(|i| {
            AutoCommit::load(&base_bytes)
                .unwrap()
                .with_actor(ActorId::from(&[i][..]))
        })
        .collect();
    let mut changes = Vec::new();
    for step in 0..steps {
        let a = rng.below(actors.len() as u64) as usize;
        if rng.below(8) == 0 {
            let b = (a + 1 + rng.below(2) as usize) % actors.len();
            let mut other = actors[b].fork();
            actors[a].merge_incoming(&mut other).unwrap();
            continue;
        }
        let heads = actors[a].get_heads();
        for _ in 0..=rng.below(3) {
            edit(&mut actors[a], &mut rng, i64::try_from(step).unwrap());
        }
        actors[a].commit();
        let bytes = actors[a].save_after(&heads);
        if !bytes.is_empty() {
            changes.push(bytes);
        }
    }
    (base_bytes, changes)
}

#[test]
fn patches_deep_in_large_objects_match_upstream() {
    for seed in 1..=3 {
        let (base, changes) = history(seed, 300);
        for encoding in [TextEncoding::UnicodeCodePoint, TextEncoding::Utf16CodeUnit] {
            agrees_with_upstream(
                seed,
                &base,
                &changes,
                Replica {
                    diff: true,
                    encoding,
                },
            );
        }
    }
}
