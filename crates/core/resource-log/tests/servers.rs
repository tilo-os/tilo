//! Many servers: logs spread over them, an origin that fails over, history, and a store
//! that survives a restart.

use std::collections::BTreeMap;

use crate::common::*;
use resource_log::action::Edit;
use resource_log::batch::{Batch, equivocates};
use resource_log::id::Signer;
use resource_log::log::{Invocation, Keeps, Log};
use resource_log::store::{FileStore, MemStore, Store};
use resource_log::value::Value;
use resource_log::{ResourceId, Want};

fn set_title(log: ResourceId, title: &str) -> Invocation {
    Invocation::edit(
        log,
        Edit::Set {
            field: "title".to_owned(),
            value: title.into(),
        },
    )
}

#[test]
fn logs_spread_over_six_servers_each_kept_by_two() {
    let mut w = World::new(6, 2);
    let mut origins: BTreeMap<_, usize> = BTreeMap::new();
    let mut kept: BTreeMap<_, usize> = BTreeMap::new();
    for i in 0..300 {
        let log = w.start(w.laptop, &format!("note-{i}"), doc_type(), vec![]);
        *origins.entry(w.origin_of(log)).or_default() += 1;
        for s in &w.servers {
            if w.net.get(*s).log(log).is_some() {
                *kept.entry(*s).or_default() += 1;
            }
        }
        let placement = w.net.get(w.laptop).placement(log);
        assert_eq!(placement.len(), 2);
        for s in &w.servers {
            assert_eq!(
                w.net.get(*s).log(log).is_some(),
                placement.contains(s),
                "only the placing servers keep a log"
            );
        }
    }
    assert_eq!(origins.len(), 6);
    assert!(
        origins.values().all(|n| (25..=75).contains(n)),
        "{origins:?}"
    );
    assert!(kept.values().all(|n| (60..=140).contains(n)), "{kept:?}");
}

#[test]
fn when_an_origin_is_gone_its_standby_takes_over_with_a_majority_and_nothing_is_lost() {
    let mut w = World::new(6, 2);
    let doc = w.start(w.laptop, "doc", doc_type(), vec![]);
    let placement = w.net.get(w.laptop).placement(doc);
    let (old, standby) = (placement[0], placement[1]);
    w.net
        .node(w.laptop)
        .invoke(doc, set_title(doc, "one"))
        .unwrap();
    w.net.run();
    assert_eq!(
        w.net
            .get(standby)
            .resource(doc, doc)
            .and_then(|r| r.value("title")),
        Some(&Value::from("one"))
    );

    w.net.down.insert(old);
    w.net
        .node(w.laptop)
        .invoke(doc, set_title(doc, "two"))
        .unwrap();
    w.net.run();
    assert_eq!(
        w.net.get(w.laptop).log(doc).unwrap().pending(),
        1,
        "waits while the origin is gone"
    );

    let mut cert = w.net.get(standby).propose_epoch(doc).unwrap();
    for s in w.servers.iter().filter(|s| **s != old).take(3) {
        w.net.get(*s).sign_epoch(&mut cert);
    }
    assert!(
        !w.net.node(standby).take_over(&cert),
        "three of six is not a majority"
    );
    let fourth = *w.servers.iter().filter(|s| **s != old).nth(3).unwrap();
    w.net.get(fourth).sign_epoch(&mut cert);
    assert!(w.net.node(standby).take_over(&cert));
    w.net.node(w.laptop).follow_through(doc, standby);
    w.net.run();

    assert_eq!(w.net.get(w.laptop).log(doc).unwrap().pending(), 0);
    assert_eq!(
        w.net
            .get(standby)
            .resource(doc, doc)
            .and_then(|r| r.value("title")),
        Some(&Value::from("two"))
    );
    assert_eq!(
        snapshot(w.net.get(standby), doc),
        snapshot(w.net.get(w.laptop), doc)
    );
    assert_eq!(
        w.net.get(w.laptop).log(doc).unwrap().head(),
        w.net.get(standby).log(doc).unwrap().head()
    );
    w.net
        .node(w.laptop)
        .invoke(doc, set_title(doc, "three"))
        .unwrap();
    w.net.run();
    assert_eq!(
        w.net
            .get(standby)
            .resource(doc, doc)
            .and_then(|r| r.value("title")),
        Some(&Value::from("three"))
    );
}

#[test]
fn history_comes_from_the_server_and_checks_against_the_chain() {
    let mut w = World::new(3, 2);
    let doc = w.start(w.laptop, "doc", doc_type(), vec![]);
    for i in 0..20 {
        w.net
            .node(w.laptop)
            .invoke(doc, set_title(doc, &format!("v{i}")))
            .unwrap();
        w.net.run();
    }
    let phone = w.add_device(&Person::new("ada"), 3);
    w.net.node(phone).open(doc, Want::Ids(vec![doc]));
    w.net.node(phone).history(doc, 1, 100);
    w.net.run();
    let history = &w.net.get(phone).history[&doc];
    let entries: usize = history.iter().map(|(b, _)| b.header.entries.len()).sum();
    assert_eq!(entries, 21);
    let mut prev = resource_log::Hash::default();
    for (b, es) in history {
        assert!(b.is_signed());
        assert_eq!(b.header.prev, prev);
        prev = b.hash();
        assert!(
            es.iter()
                .zip(&b.header.entries)
                .all(|(e, id)| e.id() == *id && e.is_signed())
        );
    }
    assert_eq!(w.net.get(phone).log(doc).unwrap().head().batch, prev);
}

#[test]
fn a_lying_origin_is_caught_by_two_batches_for_one_place() {
    let origin = Signer::named("liar");
    let header = |n: u8| resource_log::batch::BatchHeader {
        log: ResourceId::named("x"),
        epoch: 0,
        origin: origin.device(),
        first: 5,
        entries: vec![resource_log::Hash([n; 32])],
        grants: 1,
        prev: resource_log::Hash::default(),
    };
    let a = Batch::new(&origin, header(1));
    let b = Batch::new(&origin, header(2));
    assert!(equivocates(&a, &b));
    assert!(!equivocates(&a, &a));
}

#[test]
fn a_file_store_reopens_with_every_batch_and_drops_a_torn_tail() {
    let mut w = World::new(3, 2);
    let doc = w.start(w.laptop, "doc", doc_type(), vec![]);
    for i in 0..50 {
        w.net
            .node(w.laptop)
            .invoke(doc, set_title(doc, &format!("v{i}")))
            .unwrap();
        w.net.run();
    }
    let stored = w.net.get(w.origin_of(doc)).stored(doc);
    let dir = std::env::temp_dir().join(format!("resource-log-store-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    {
        let mut store = FileStore::open_with(&dir, 4096).unwrap();
        for (b, es) in &stored {
            store.append(doc, b, es).unwrap();
        }
        store.sync().unwrap();
    }
    let segments = std::fs::read_dir(&dir)
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .path()
                .extension()
                .is_some_and(|x| x == "seg")
        })
        .count();
    assert!(segments > 1, "small segments rotate");
    let store = FileStore::open(&dir).unwrap();
    assert_eq!(store.batches(doc, 1, u64::MAX).unwrap(), stored);
    assert_eq!(store.batches(doc, 30, 32).unwrap().len(), 3);
    drop(store);

    // A crash mid-record: the last segment ends in half a record.
    let mut last = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "seg"))
        .collect::<Vec<_>>();
    last.sort();
    let path = last.last().unwrap();
    let len = std::fs::metadata(path).unwrap().len();
    let f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    f.set_len(len - 5).unwrap();
    let store = FileStore::open(&dir).unwrap();
    assert_eq!(
        store.batches(doc, 1, u64::MAX).unwrap().len(),
        stored.len() - 1
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_checkpoint_restores_a_log_as_it_was() {
    let mut w = World::new(3, 2);
    let doc = w.start(w.laptop, "doc", doc_type(), vec![text_field("body")]);
    let e = type_at(
        w.net.get(w.laptop),
        doc,
        doc,
        "body",
        0,
        "kept across restarts",
    );
    w.net
        .node(w.laptop)
        .invoke(doc, Invocation::edit(doc, e))
        .unwrap();
    w.net.run();
    let origin = w.origin_of(doc);
    let checkpoint = w.net.get(origin).log(doc).unwrap().checkpoint();
    let bytes = postcard::to_allocvec(&checkpoint).unwrap();
    let back: resource_log::log::Checkpoint = postcard::from_bytes(&bytes).unwrap();
    let restored = Log::from_checkpoint(back, false);
    assert_eq!(restored.head(), w.net.get(origin).log(doc).unwrap().head());
    assert_eq!(
        restored.state().get(doc),
        w.net.get(origin).resource(doc, doc)
    );
    let mut store = MemStore::default();
    store.put_checkpoint(&checkpoint).unwrap();
    assert!(store.checkpoint(doc).unwrap().is_some());
    let _ = Keeps::All;
}
