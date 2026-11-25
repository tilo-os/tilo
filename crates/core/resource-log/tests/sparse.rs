//! Keeping part of a log: opening a large document costs its first screen, entries about
//! the rest never arrive, and catching up costs what changed.

use crate::common::*;
use resource_log::action::Edit;
use resource_log::log::Invocation;
use resource_log::value::{OrderKey, Value};
use resource_log::workspace::{Depth, Effect, Grantee};
use resource_log::{Action, ResourceId, Want};

/// A document with `n` paragraphs, each edited `edits` times, written by the founder.
fn big_document(w: &mut World, n: usize, edits: usize) -> (ResourceId, Vec<ResourceId>) {
    let doc = w.start(w.laptop, "big", doc_type(), vec![]);
    let keys = OrderKey::after_n(None, n);
    for chunk in keys.chunks(200) {
        let calls = chunk
            .iter()
            .map(|k| {
                (
                    doc,
                    Action::Edit(Edit::Create {
                        field: "items".to_owned(),
                        key: k.clone(),
                        resource_type: paragraph_type(),
                        fields: vec![text_field("body")],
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
    let paragraphs =
        w.net
            .get(w.laptop)
            .log(doc)
            .unwrap()
            .state()
            .children(doc, "items", 0, usize::MAX);
    assert_eq!(paragraphs.len(), n);
    for round in 0..edits {
        for p in &paragraphs {
            let e = type_at(w.net.get(w.laptop), doc, *p, "body", round, "x");
            w.net
                .node(w.laptop)
                .invoke(doc, Invocation::edit(*p, e))
                .unwrap();
        }
        w.net.run();
    }
    (doc, paragraphs)
}

#[test]
fn opening_a_long_document_fetches_its_first_screen_and_none_of_its_history() {
    let mut w = World::new(6, 2);
    let bob = Person::new("bob");
    w.admit(&bob, &["editor"], 0);
    w.grant(
        Grantee::Role("editor".to_owned()),
        ws_root(),
        Depth::Subtree,
        None,
        Effect::Allow,
    );
    let (doc, paragraphs) = big_document(&mut w, 2_000, 5);
    let origin = w.origin_of(doc);
    assert!(w.net.get(origin).log(doc).unwrap().head().position > 10_000);

    let phone = w.add_device(&bob, 1);
    let before = w.net.bytes_to(phone);
    w.net.node(phone).open(doc, want_children(doc, "items", 20));
    w.net.run();
    let opened = w.net.bytes_to(phone) - before;
    let log = w.net.get(phone).log(doc).unwrap();
    assert_eq!(
        log.state().len(),
        21,
        "the document and its first 20 paragraphs"
    );
    assert_eq!(
        text_of(w.net.get(phone), doc, paragraphs[0], "body"),
        "xxxxx"
    );
    assert!(opened < 16_000, "opening cost {opened} bytes");

    // An edit far down the document is not sent to the phone; one on screen is.
    let before = w.net.bytes_to(phone);
    let far = paragraphs[1_500];
    let e = type_at(w.net.get(w.laptop), doc, far, "body", 0, "far away");
    w.net
        .node(w.laptop)
        .invoke(doc, Invocation::edit(far, e))
        .unwrap();
    w.net.run();
    let skipped_cost = w.net.bytes_to(phone) - before;
    assert!(w.net.get(phone).resource(doc, far).is_none());
    assert!(
        skipped_cost < 400,
        "an entry about a paragraph the phone does not keep cost it {skipped_cost} bytes"
    );

    let near = paragraphs[3];
    let e = type_at(w.net.get(w.laptop), doc, near, "body", 0, "near ");
    w.net
        .node(w.laptop)
        .invoke(doc, Invocation::edit(near, e))
        .unwrap();
    w.net.run();
    assert_eq!(text_of(w.net.get(phone), doc, near, "body"), "near xxxxx");
    assert_eq!(
        w.net.get(phone).log(doc).unwrap().head(),
        w.net.get(origin).log(doc).unwrap().head()
    );

    // The phone types into what it keeps, and everyone agrees.
    let e = type_at(w.net.get(phone), doc, near, "body", 0, ">");
    w.net
        .node(phone)
        .invoke(doc, Invocation::edit(near, e))
        .unwrap();
    w.net.run();
    assert_eq!(
        text_of(w.net.get(w.laptop), doc, near, "body"),
        ">near xxxxx"
    );

    // A paragraph made at the top while the phone keeps the document's root reaches it.
    let first_key = w
        .net
        .get(w.laptop)
        .log(doc)
        .unwrap()
        .state()
        .get(paragraphs[0])
        .map(|r| match &r.placement {
            resource_log::state::Placement::Child { key, .. } => key.clone(),
            resource_log::state::Placement::Root { .. } => unreachable!(),
        });
    let key = OrderKey::between(None, first_key.as_ref()).unwrap();
    w.net
        .node(w.laptop)
        .invoke(
            doc,
            Invocation::edit(
                doc,
                Edit::Create {
                    field: "items".to_owned(),
                    key,
                    resource_type: paragraph_type(),
                    fields: vec![text_field("body")],
                },
            ),
        )
        .unwrap();
    w.net.run();
    let top = w
        .net
        .get(w.laptop)
        .log(doc)
        .unwrap()
        .state()
        .children(doc, "items", 0, 1)[0];
    assert!(w.net.get(phone).resource(doc, top).is_some());
}

#[test]
fn a_device_back_after_many_changes_gets_the_resources_that_changed_not_the_entries() {
    let mut w = World::new(3, 2);
    let (doc, paragraphs) = big_document(&mut w, 300, 1);
    let tablet = w.add_device(&Person::new("ada"), 5);
    w.net.node(tablet).open(doc, Want::All);
    w.net.run();
    assert_eq!(
        snapshot(w.net.get(tablet), doc),
        snapshot(w.net.get(w.laptop), doc)
    );

    // Short gap: the entries.
    w.net.down.insert(tablet);
    for p in paragraphs.iter().take(10) {
        let e = type_at(w.net.get(w.laptop), doc, *p, "body", 0, "a");
        w.net
            .node(w.laptop)
            .invoke(doc, Invocation::edit(*p, e))
            .unwrap();
    }
    w.net.run();
    w.net.down.remove(&tablet);
    w.net.node(tablet).catch_up();
    w.net.run();
    assert_eq!(
        snapshot(w.net.get(tablet), doc),
        snapshot(w.net.get(w.laptop), doc)
    );
    let applied_short = w.net.get(tablet).counters.entries_applied;

    // Long gap: more entries than the catch-up sends one by one; the tablet gets the
    // changed paragraphs instead.
    w.net.down.insert(tablet);
    for round in 0..5 {
        for p in paragraphs.iter().take(250) {
            let e = type_at(w.net.get(w.laptop), doc, *p, "body", round, "b");
            w.net
                .node(w.laptop)
                .invoke(doc, Invocation::edit(*p, e))
                .unwrap();
        }
    }
    w.net.run();
    w.net.down.remove(&tablet);
    let received_before = w.net.get(tablet).counters.resources_received;
    w.net.node(tablet).catch_up();
    w.net.run();
    assert_eq!(
        snapshot(w.net.get(tablet), doc),
        snapshot(w.net.get(w.laptop), doc)
    );
    assert_eq!(
        w.net.get(tablet).counters.entries_applied,
        applied_short,
        "no entry replayed"
    );
    assert_eq!(
        w.net.get(tablet).counters.resources_received - received_before,
        250
    );
}

#[test]
fn forgetting_paragraphs_stops_their_entries() {
    let mut w = World::new(3, 2);
    let (doc, paragraphs) = big_document(&mut w, 50, 0);
    let phone = w.add_device(&Person::new("ada"), 7);
    w.net.node(phone).open(doc, want_children(doc, "items", 10));
    w.net.run();
    w.net.node(phone).forget(doc, &paragraphs[..5]);
    w.net.run();
    let before = w.net.get(phone).counters.entries_applied;
    for p in &paragraphs[..5] {
        let e = type_at(w.net.get(w.laptop), doc, *p, "body", 0, "z");
        w.net
            .node(w.laptop)
            .invoke(doc, Invocation::edit(*p, e))
            .unwrap();
    }
    w.net.run();
    assert_eq!(w.net.get(phone).counters.entries_applied, before);
    assert!(w.net.get(phone).resource(doc, paragraphs[0]).is_none());
    assert_eq!(
        w.net.get(phone).resource(doc, paragraphs[6]).map(|r| r.id),
        Some(paragraphs[6])
    );
    let _ = Value::Null;
}
