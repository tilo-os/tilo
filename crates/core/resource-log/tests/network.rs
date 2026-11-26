//! The same workspace on real sockets: every device and server on its own thread,
//! talking TCP on localhost. File bytes and typing move between them as they do on the
//! simulated network, and every copy ends the same.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::common::tcp::{self, wait_until};
use crate::common::*;
use resource_log::Want;
use resource_log::blobs::BlobStore;
use resource_log::id::DeviceKey;
use resource_log::log::Invocation;
use resource_log::state::Field;
use resource_log::value::Value;

/// Stores on disk under the test target's scratch directory, removed when the test ends.
struct Dirs(PathBuf);

impl Dirs {
    fn new(name: &str) -> Self {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("resource-log-net-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Self(dir)
    }
}

impl Drop for Dirs {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn bytes(len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| (i.wrapping_mul(31) ^ (i >> 10)) as u8)
        .collect()
}

fn run_over_tcp(blob_len: usize, typed: usize) {
    let dirs = Dirs::new(&format!("{blob_len}"));
    let mut w = World::new(3, 2);
    let doc = w.start(
        w.laptop,
        "film",
        doc_type(),
        vec![
            ("title".to_owned(), Field::Value("Film".into())),
            text_field("body"),
        ],
    );
    let phone = w.add_device(&Person::new("ada"), 1);
    w.net.node(phone).open(doc, Want::All);
    w.net.run();
    let keys: Vec<DeviceKey> = w.net.nodes.keys().copied().collect();
    for k in &keys {
        w.net.node(*k).blobs = Some(BlobStore::open(&dirs.0.join(format!("{k:?}"))).unwrap());
    }
    let placement = w.net.get(w.laptop).placement(doc);
    let laptop = w.laptop;

    // From here on, nothing goes through the simulated network.
    let peers = tcp::start(std::mem::take(&mut w.net.nodes));
    let at = |k: DeviceKey| &peers[&k];

    // The laptop adds a file and names it; the log's servers take the bytes.
    let data = bytes(blob_len);
    let started = Instant::now();
    let blob = at(laptop).with(move |n| {
        let blob = n.add_blob(&data[..], data.len() as u64).unwrap();
        let edit = resource_log::action::Edit::Set {
            field: "picture".to_owned(),
            value: Value::Blob(blob),
        };
        n.invoke(doc, Invocation::edit(doc, edit)).unwrap();
        blob
    });
    let added = started.elapsed();
    let limit = Duration::from_secs(120);
    let to_servers = wait_until(limit, || {
        placement
            .iter()
            .all(|s| at(*s).with(move |n| n.blobs.as_ref().is_some_and(|b| b.has_all(blob.hash))))
    });

    // The phone sees the name, then fetches the whole file from the servers.
    wait_until(limit, || {
        at(phone).with(move |n| {
            n.resource(doc, doc)
                .and_then(|r| r.value("picture").cloned())
                == Some(Value::Blob(blob))
        })
    });
    let started = Instant::now();
    at(phone).with(move |n| n.fetch_blob(doc, blob, 0..blob.len));
    let to_phone = wait_until(limit, || {
        at(phone).with(move |n| n.blobs.as_ref().is_some_and(|b| b.has_all(blob.hash)))
    });
    let fetched = started.elapsed();
    let read = at(phone).with(move |n| n.blobs.as_ref().unwrap().read(blob, 0..blob.len).unwrap());
    assert!(
        read == bytes(blob_len),
        "the phone's copy is the laptop's bytes"
    );

    // The laptop and the phone type into the same text at once, one entry per key.
    let started = Instant::now();
    for i in 0..typed {
        for (k, c) in [(laptop, "a"), (phone, "b")] {
            at(k).with(move |n| {
                let len = text_of(n, doc, doc, "body").chars().count();
                let edit = type_at(n, doc, doc, "body", if i % 2 == 0 { 0 } else { len }, c);
                n.invoke(doc, Invocation::edit(doc, edit)).unwrap();
            });
        }
    }
    let typed_in = started.elapsed();
    let mut copies = vec![laptop, phone];
    copies.extend(&placement);
    let settled = wait_until(limit, || {
        let texts: Vec<String> = copies
            .iter()
            .map(|k| at(*k).with(move |n| text_of(n, doc, doc, "body")))
            .collect();
        texts[0].chars().count() == 2 * typed && texts.iter().all(|t| *t == texts[0])
    });
    let ends: Vec<_> = copies
        .iter()
        .map(|k| at(*k).with(move |n| snapshot(n, doc)))
        .collect();
    assert!(
        ends.iter().all(|e| *e == ends[0]),
        "every copy of the document is the same"
    );
    let text = at(laptop).with(move |n| text_of(n, doc, doc, "body"));
    assert_eq!(text.matches('a').count(), typed);
    assert_eq!(text.matches('b').count(), typed);

    let mb = blob_len as f64 / 1e6;
    eprintln!(
        "over TCP: {mb:.0} MB added in {added:.2?}, at both servers after {to_servers:.2?}, \
         fetched by the phone in {fetched:.2?} ({:.0} MB/s, {to_phone:.2?} waiting); \
         {} keys typed on two devices in {typed_in:.2?} ({:.0}/s), all four copies equal {settled:.2?} later",
        mb / fetched.as_secs_f64(),
        2 * typed,
        (2 * typed) as f64 / (typed_in + settled).as_secs_f64(),
    );
}

#[test]
fn a_workspace_on_real_sockets_moves_files_and_typing_and_ends_the_same() {
    run_over_tcp(8 * 1024 * 1024, 300);
}

#[test]
#[ignore = "a measurement; run in release"]
fn speed_over_sockets() {
    run_over_tcp(1024 * 1024 * 1024, 5_000);
}
