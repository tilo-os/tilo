//! How fast the parts are. Ignored by default; run in release:
//! `cargo test --release -p resource-log --test it speed -- --ignored --nocapture`.

use std::time::Instant;

use crate::common::*;
use resource_log::action::Edit;
use resource_log::log::Invocation;
use resource_log::store::{FileStore, Store};
use resource_log::value::{OrderKey, Value};
use resource_log::{Action, Want};

fn per_second(n: f64, started: Instant) -> f64 {
    n / started.elapsed().as_secs_f64()
}

#[test]
#[ignore = "a measurement; run in release"]
fn speed_of_writing() {
    let mut w = World::new(3, 2);
    let doc = w.start(w.laptop, "speed", doc_type(), vec![text_field("body")]);
    // Typing: one entry per character, signed, sent, admitted, ordered and applied back.
    let n = 20_000;
    let started = Instant::now();
    for i in 0..n {
        let e = type_at(w.net.get(w.laptop), doc, doc, "body", i, "x");
        w.net
            .node(w.laptop)
            .invoke(doc, Invocation::edit(doc, e))
            .unwrap();
        if i % 500 == 499 {
            w.net.run();
        }
    }
    w.net.run();
    let rate = per_second(n as f64, started);
    let runs = w
        .net
        .get(w.laptop)
        .resource(doc, doc)
        .unwrap()
        .text("body")
        .unwrap()
        .runs();
    eprintln!("typing: {rate:.0} entries/s end to end through 3 servers, the text in {runs} runs");
    assert_eq!(
        text_of(w.net.get(w.origin_of(doc)), doc, doc, "body").len(),
        n
    );

    // Typing into a text of a million characters costs what typing into a short one
    // does: a splice changes the text in place and keeps only how to take it back.
    let book = w.start(w.laptop, "book", doc_type(), vec![text_field("body")]);
    let page = "x".repeat(1_000_000);
    let e = type_at(w.net.get(w.laptop), book, book, "body", 0, &page);
    w.net
        .node(w.laptop)
        .invoke(book, Invocation::edit(book, e))
        .unwrap();
    w.net.run();
    let started = Instant::now();
    for i in 0..2_000 {
        let e = type_at(w.net.get(w.laptop), book, book, "body", 500_000 + i, "y");
        w.net
            .node(w.laptop)
            .invoke(book, Invocation::edit(book, e))
            .unwrap();
        if i % 500 == 499 {
            w.net.run();
        }
    }
    w.net.run();
    eprintln!(
        "typing into a million characters: {:.0} entries/s end to end",
        per_second(2_000.0, started)
    );

    // Field sets on many resources, in groups of 100 per entry.
    let keys = OrderKey::after_n(None, 50_000);
    let started = Instant::now();
    for chunk in keys.chunks(100) {
        let calls = chunk
            .iter()
            .map(|k| {
                let fields = vec![(
                    "n".to_owned(),
                    resource_log::state::Field::Value(Value::Int(1)),
                )];
                (
                    doc,
                    Action::Edit(Edit::Create {
                        field: "rows".to_owned(),
                        key: k.clone(),
                        resource_type: paragraph_type(),
                        fields,
                    }),
                )
            })
            .collect();
        w.net
            .node(w.laptop)
            .invoke(doc, Invocation::new(doc, Action::Group(calls)))
            .unwrap();
    }
    w.net.run();
    eprintln!("creating: {:.0} resources/s", per_second(50_000.0, started));
}

#[test]
#[ignore = "a measurement; run in release"]
fn speed_of_opening() {
    let mut w = World::new(3, 2);
    let doc = w.start(w.laptop, "speed", doc_type(), vec![]);
    let keys = OrderKey::after_n(None, 20_000);
    let line = "a line of text in a paragraph, long enough to be like the real thing. ".repeat(14);
    for chunk in keys.chunks(200) {
        let calls = chunk
            .iter()
            .map(|k| {
                let text = resource_log::text::Text::from_str(
                    resource_log::text::CharId {
                        lamport: 1,
                        device: w.laptop,
                    },
                    &line,
                );
                let fields = vec![("body".to_owned(), resource_log::state::Field::Text(text))];
                (
                    doc,
                    Action::Edit(Edit::Create {
                        field: "items".to_owned(),
                        key: k.clone(),
                        resource_type: paragraph_type(),
                        fields,
                    }),
                )
            })
            .collect();
        w.net
            .node(w.laptop)
            .invoke(doc, Invocation::new(doc, Action::Group(calls)))
            .unwrap();
    }
    w.net.run();
    let tablet = w.add_device(&Person::new("ada"), 9);
    let before = w.net.bytes_to(tablet);
    let started = Instant::now();
    w.net.node(tablet).open(doc, Want::All);
    w.net.run();
    let secs = started.elapsed().as_secs_f64();
    let bytes = (w.net.bytes_to(tablet) - before) as f64;
    eprintln!(
        "opening whole: {:.1} MB in {secs:.2} s, {:.0} MB/s (encode, sign, check, decode, apply)",
        bytes / 1e6,
        bytes / 1e6 / secs
    );
    assert_eq!(w.net.get(tablet).log(doc).unwrap().state().len(), 20_001);
}

#[test]
#[ignore = "a measurement; run in release"]
fn speed_of_the_file_store() {
    let mut w = World::new(1, 1);
    let doc = w.start(w.laptop, "speed", doc_type(), vec![text_field("body")]);
    let chunk = "y".repeat(16 * 1024);
    for i in 0..64 {
        let e = type_at(
            w.net.get(w.laptop),
            doc,
            doc,
            "body",
            i * chunk.len(),
            &chunk,
        );
        w.net
            .node(w.laptop)
            .invoke(doc, Invocation::edit(doc, e))
            .unwrap();
        w.net.run();
    }
    let stored = w.net.get(w.origin_of(doc)).stored(doc);
    let dir = std::env::temp_dir().join(format!("resource-log-speed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut store = FileStore::open(&dir).unwrap();
    let rounds = 40;
    let started = Instant::now();
    for _ in 0..rounds {
        for (b, es) in &stored {
            let mut b = b.clone();
            // Different logs so the appends do not collide.
            b.header.log = resource_log::ResourceId::named(&format!(
                "{:?}{}",
                b.header.first,
                started.elapsed().as_nanos()
            ));
            store.append(b.header.log, &b, es).unwrap();
        }
    }
    store.sync().unwrap();
    let secs = started.elapsed().as_secs_f64();
    let bytes: u64 = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok()?.metadata().ok())
        .filter(std::fs::Metadata::is_file)
        .map(|m| m.len())
        .sum();
    eprintln!(
        "file store append: {:.0} MB/s ({:.1} MB)",
        bytes as f64 / 1e6 / secs,
        bytes as f64 / 1e6
    );
    drop(store);
    let started = Instant::now();
    let store = FileStore::open(&dir).unwrap();
    let mut read = 0_u64;
    for log in store.logs() {
        for (b, es) in store.batches(log, 1, u64::MAX).unwrap() {
            read += b.header.entries.len() as u64 + es.iter().map(|e| e.size() as u64).sum::<u64>();
        }
    }
    eprintln!(
        "file store reopen and read: {:.0} MB/s",
        read as f64 / 1e6 / started.elapsed().as_secs_f64()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Bytes made on the fly, so a large blob needs no memory.
struct Stream {
    left: u64,
    state: u64,
}

impl std::io::Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = buf
            .len()
            .min(usize::try_from(self.left).unwrap_or(usize::MAX));
        for b in &mut buf[..n] {
            self.state = self
                .state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            *b = (self.state >> 56) as u8;
        }
        self.left -= n as u64;
        Ok(n)
    }
}

#[test]
#[ignore = "a measurement; run in release"]
fn speed_of_blobs() {
    use resource_log::blobs::{BlobStore, chunks_of};
    let dir = std::env::temp_dir().join(format!("resource-log-blob-speed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut a = BlobStore::open(&dir.join("a")).unwrap();
    let mut b = BlobStore::open(&dir.join("b")).unwrap();
    let len: u64 = 1 << 30;
    let started = Instant::now();
    let blob = a
        .add(
            Stream {
                left: len,
                state: 7,
            },
            len,
        )
        .unwrap();
    eprintln!(
        "blob add (copy, hash, fsync): {:.0} MB/s",
        len as f64 / 1e6 / started.elapsed().as_secs_f64()
    );
    // Device to device in 4 MiB pieces: encode with checking on the way out, decode
    // with checking on the way in, as the sync messages carry them.
    let piece: u64 = 4 << 20;
    let started = Instant::now();
    let mut wire = 0_u64;
    let mut at = 0;
    while at < len {
        let ranges = chunks_of(at..(at + piece).min(len));
        let mut out = Vec::with_capacity(usize::try_from(piece).unwrap() + 65_536);
        a.encode(blob, &ranges, &mut out).unwrap();
        wire += out.len() as u64;
        b.decode(blob, &ranges, &out[..]).unwrap();
        at += piece;
    }
    let secs = started.elapsed().as_secs_f64();
    assert!(b.has_all(blob.hash));
    eprintln!(
        "blob transfer (encode, check, decode, check, write): {:.0} MB/s, {:.2} % overhead on the wire",
        len as f64 / 1e6 / secs,
        (wire as f64 / len as f64 - 1.0) * 100.0
    );
    let _ = std::fs::remove_dir_all(&dir);
}
