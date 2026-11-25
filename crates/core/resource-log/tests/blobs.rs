//! Blobs: file bytes move as verified ranges between any devices that have them, a
//! server takes the bytes an entry names when it orders the entry, and a device reading
//! part of a large file fetches that part.

use std::path::PathBuf;

use crate::common::*;
use resource_log::blobs::{BlobError, BlobStore, all_chunks, chunks_of};
use resource_log::id::DeviceKey;
use resource_log::log::Invocation;
use resource_log::state::Field;
use resource_log::value::{BlobRef, Value};
use resource_log::{ResourceId, Want};

/// A directory for one test's stores, removed when it ends.
struct Dirs(PathBuf);

impl Dirs {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("resource-log-blobs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Self(dir)
    }

    fn store(&self, name: &str) -> BlobStore {
        BlobStore::open(&self.0.join(name)).unwrap()
    }
}

impl Drop for Dirs {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Bytes that differ everywhere, so a range in the wrong place shows.
fn bytes(len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| (i.wrapping_mul(31) ^ (i >> 10)) as u8)
        .collect()
}

#[test]
fn a_blob_moves_as_verified_ranges_and_a_wrong_byte_is_caught() {
    let dirs = Dirs::new("ranges");
    let data = bytes(3_000_000);
    let mut a = dirs.store("a");
    let blob = a.add(&data[..], data.len() as u64).unwrap();
    assert_eq!(
        blob.hash.0,
        *blake3::hash(&data).as_bytes(),
        "a blob's hash is the plain BLAKE3 hash"
    );

    // A middle range only.
    let mut b = dirs.store("b");
    let middle = chunks_of(1_000_000..1_100_000);
    let mut wire = Vec::new();
    a.encode(blob, &middle, &mut wire).unwrap();
    // The range widens to whole 16 KiB groups, plus the hashes that prove them.
    assert!(
        wire.len() < 140_000,
        "a 100 KB range costs {} bytes",
        wire.len()
    );
    b.decode(blob, &middle, &wire[..]).unwrap();
    assert!(b.has(blob, 1_000_000..1_100_000));
    assert!(!b.has(blob, 0..1_000));
    assert_eq!(
        b.read(blob, 1_000_000..1_100_000).unwrap(),
        &data[1_000_000..1_100_000]
    );
    assert!(matches!(b.read(blob, 0..10), Err(BlobError::RangeMissing)));

    // What it holds survives a restart, and it can pass that range on.
    drop(b);
    let b = dirs.store("b");
    assert!(b.has(blob, 1_000_000..1_100_000));
    let mut again = Vec::new();
    b.encode(blob, &middle, &mut again).unwrap();
    assert!(b.encode(blob, &all_chunks(blob), &mut Vec::new()).is_err());

    // A flipped byte is refused and nothing of it counts as held.
    let mut c = dirs.store("c");
    let mut whole = Vec::new();
    a.encode(blob, &all_chunks(blob), &mut whole).unwrap();
    let at = whole.len() / 2;
    whole[at] ^= 1;
    assert!(matches!(
        c.decode(blob, &all_chunks(blob), &whole[..]),
        Err(BlobError::Corrupt)
    ));
    assert!(!c.has_all(blob.hash));
    whole[at] ^= 1;
    c.decode(blob, &all_chunks(blob), &whole[..]).unwrap();
    assert!(c.has_all(blob.hash));
    assert_eq!(c.read(blob, 0..data.len() as u64).unwrap(), data);
}

fn give_blobs(w: &mut World, dirs: &Dirs) {
    let keys: Vec<DeviceKey> = w.net.nodes.keys().copied().collect();
    for k in keys {
        let name = format!("{k:?}");
        w.net.node(k).blobs = Some(dirs.store(&name));
    }
}

fn picture(w: &mut World, doc: ResourceId, blob: BlobRef) {
    let edit = resource_log::action::Edit::Set {
        field: "picture".to_owned(),
        value: Value::Blob(blob),
    };
    w.net
        .node(w.laptop)
        .invoke(doc, Invocation::edit(doc, edit))
        .unwrap();
    w.net.run();
}

#[test]
fn the_servers_take_the_bytes_an_entry_names_and_a_reader_fetches_the_part_it_shows() {
    let dirs = Dirs::new("servers");
    let mut w = World::new(6, 2);
    let doc = w.start(
        w.laptop,
        "film",
        doc_type(),
        vec![("title".to_owned(), Field::Value("Film".into()))],
    );
    give_blobs(&mut w, &dirs);
    let data = bytes(20 * 1024 * 1024);
    let blob = w
        .net
        .node(w.laptop)
        .add_blob(&data[..], data.len() as u64)
        .unwrap();
    picture(&mut w, doc, blob);
    let placement = w.net.get(w.laptop).placement(doc);
    for s in &placement {
        assert!(
            w.net.get(*s).blobs.as_ref().unwrap().has_all(blob.hash),
            "both servers placing the log hold the bytes"
        );
    }
    for s in w.servers.iter().filter(|s| !placement.contains(s)) {
        assert!(
            w.net
                .get(*s)
                .blobs
                .as_ref()
                .unwrap()
                .blobs()
                .next()
                .is_none(),
            "other servers hold nothing"
        );
    }

    // A phone shows a frame from the middle: it fetches one megabyte, not twenty.
    let phone = w.add_device(&Person::new("ada"), 4);
    w.net.node(phone).blobs = Some(dirs.store("phone"));
    w.net.node(phone).open(doc, Want::All);
    w.net.run();
    let named = w
        .net
        .get(phone)
        .resource(doc, doc)
        .unwrap()
        .value("picture")
        .cloned();
    assert_eq!(named, Some(Value::Blob(blob)));
    w.net
        .node(phone)
        .fetch_blob(doc, blob, 8_000_000..9_000_000);
    w.net.run();
    let fetched = w.net.get(phone).counters.blob_bytes_received;
    assert!(
        (1_000_000..1_050_000).contains(&fetched),
        "a 1 MB range cost {fetched} bytes"
    );
    assert_eq!(
        w.net
            .get(phone)
            .blobs
            .as_ref()
            .unwrap()
            .read(blob, 8_000_000..9_000_000)
            .unwrap(),
        &data[8_000_000..9_000_000]
    );

    // With the log's first server gone, the rest comes from the other.
    w.net.down.insert(placement[0]);
    w.net.node(phone).fetch_blob(doc, blob, 0..blob.len);
    w.net.run();
    // The request to the server that is gone times out.
    w.net.node(phone).retry_blobs();
    w.net.run();
    let store = w.net.get(phone).blobs.as_ref().unwrap();
    assert!(store.has_all(blob.hash));
    assert_eq!(store.read(blob, 0..blob.len).unwrap(), data);
    let total = w.net.get(phone).counters.blob_bytes_received;
    assert!(
        total < 21_500_000,
        "the whole file cost {total} bytes, the range already held not again"
    );
    assert!(w.net.get(phone).pinned_blobs().contains(&blob.hash));
}

#[test]
fn a_device_outside_the_workspace_gets_no_bytes() {
    let dirs = Dirs::new("outsider");
    let mut w = World::new(3, 2);
    let doc = w.start(w.laptop, "film", doc_type(), vec![]);
    give_blobs(&mut w, &dirs);
    let data = bytes(100_000);
    let blob = w
        .net
        .node(w.laptop)
        .add_blob(&data[..], data.len() as u64)
        .unwrap();
    picture(&mut w, doc, blob);
    let stranger = w.start_device(&Person::new("mallory"), 0);
    w.net.node(stranger).blobs = Some(dirs.store("stranger"));
    w.net.node(stranger).fetch_blob(doc, blob, 0..blob.len);
    w.net.run();
    assert_eq!(w.net.get(stranger).counters.blob_bytes_received, 0);
}
