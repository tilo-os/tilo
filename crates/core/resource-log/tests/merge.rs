//! Edits made at the same time: text, moves and invariants come out the same on every
//! device, and what a person typed shows at once and stays.

use std::sync::Arc;

use crate::common::*;
use resource_log::action::Edit;
use resource_log::log::Invocation;
use resource_log::state::{Field, ResourceType};
use resource_log::value::{OrderKey, Value};
use resource_log::workspace::{Depth, Effect, Grantee};
use resource_log::{ResourceId, Want};

#[test]
fn people_typing_into_one_paragraph_at_once_end_with_the_same_text() {
    let mut w = World::new(3, 2);
    let bob = Person::new("bob");
    let bob_laptop = w.admit(&bob, &["editor"], 0);
    w.grant(
        Grantee::Role("editor".to_owned()),
        ws_root(),
        Depth::Subtree,
        None,
        Effect::Allow,
    );
    let doc = w.start(w.laptop, "doc", doc_type(), vec![text_field("body")]);
    w.net.node(bob_laptop).open(doc, Want::All);
    w.net.run();
    let ada = w.laptop;
    let e = type_at(w.net.get(ada), doc, doc, "body", 0, "Hello world");
    w.net
        .node(ada)
        .invoke(doc, Invocation::edit(doc, e))
        .unwrap();
    w.net.run();

    // Both type without hearing from each other.
    for (i, c) in ", dear".chars().enumerate() {
        let e = type_at(w.net.get(ada), doc, doc, "body", 5 + i, &c.to_string());
        w.net
            .node(ada)
            .invoke(doc, Invocation::edit(doc, e))
            .unwrap();
    }
    for (i, c) in " big".chars().enumerate() {
        let e = type_at(
            w.net.get(bob_laptop),
            doc,
            doc,
            "body",
            5 + i,
            &c.to_string(),
        );
        w.net
            .node(bob_laptop)
            .invoke(doc, Invocation::edit(doc, e))
            .unwrap();
    }
    // Each sees their own typing at once.
    assert_eq!(
        text_of(w.net.get(ada), doc, doc, "body"),
        "Hello, dear world"
    );
    assert_eq!(
        text_of(w.net.get(bob_laptop), doc, doc, "body"),
        "Hello big world"
    );
    w.net.run();
    let a = text_of(w.net.get(ada), doc, doc, "body");
    let b = text_of(w.net.get(bob_laptop), doc, doc, "body");
    let s = text_of(w.net.get(w.origin_of(doc)), doc, doc, "body");
    assert_eq!(a, b);
    assert_eq!(a, s);
    // Each person's word stays in one piece.
    assert!(
        a == "Hello big, dear world" || a == "Hello, dear big world",
        "{a}"
    );
    assert_eq!(w.net.get(ada).log(doc).unwrap().pending(), 0);
}

/// The edit that deletes visible characters `range` of a text field, as a device sees it.
fn delete_at(
    node: &resource_log::node::Node,
    doc: ResourceId,
    range: std::ops::Range<usize>,
) -> Edit {
    let text = node
        .resource(doc, doc)
        .and_then(|r| r.text("body"))
        .unwrap();
    Edit::Splice {
        field: "body".to_owned(),
        after: None,
        text: String::new(),
        delete: range
            .map(|i| resource_log::text::CharSpan {
                start: text.id_at(i).unwrap(),
                len: 1,
            })
            .collect(),
    }
}

#[test]
fn splices_from_two_devices_go_on_top_of_each_other_and_end_as_the_order_has_them() {
    let mut w = World::new(3, 2);
    let bob = Person::new("bob");
    let bob_laptop = w.admit(&bob, &["editor"], 0);
    w.grant(
        Grantee::Role("editor".to_owned()),
        ws_root(),
        Depth::Subtree,
        None,
        Effect::Allow,
    );
    let doc = w.start(w.laptop, "doc", doc_type(), vec![text_field("body")]);
    w.net.node(bob_laptop).open(doc, Want::All);
    w.net.run();
    let ada = w.laptop;
    let edit = type_at(w.net.get(ada), doc, doc, "body", 0, "Hello world");
    w.net
        .node(ada)
        .invoke(doc, Invocation::edit(doc, edit))
        .unwrap();
    w.net.run();
    let invoke = |w: &mut World, k, edit| {
        w.net
            .node(k)
            .invoke(doc, Invocation::edit(doc, edit))
            .unwrap();
    };

    // Both type and delete different characters without hearing from each other: neither
    // takes its own typing back when the other's arrives.
    for (i, c) in ", dear".chars().enumerate() {
        let edit = type_at(w.net.get(ada), doc, doc, "body", 5 + i, &c.to_string());
        invoke(&mut w, ada, edit);
    }
    let edit = delete_at(w.net.get(bob_laptop), doc, 0..1);
    invoke(&mut w, bob_laptop, edit);
    for c in ['!', '!'] {
        let len = text_of(w.net.get(bob_laptop), doc, doc, "body")
            .chars()
            .count();
        let edit = type_at(w.net.get(bob_laptop), doc, doc, "body", len, &c.to_string());
        invoke(&mut w, bob_laptop, edit);
    }
    w.net.run();
    let origin = w.origin_of(doc);
    let ordered = snapshot(w.net.get(origin), doc);
    for k in [ada, bob_laptop] {
        assert_eq!(
            snapshot(w.net.get(k), doc),
            ordered,
            "the same as the order"
        );
        assert_eq!(w.net.get(k).log(doc).unwrap().replayed(), 0);
    }
    assert_eq!(
        text_of(w.net.get(ada), doc, doc, "body"),
        "ello, dear world!!"
    );

    // Both delete the same word: the order decides, each takes its own back and runs it
    // again, and they still end the same.
    let edit = delete_at(w.net.get(ada), doc, 10..16);
    invoke(&mut w, ada, edit);
    let edit = delete_at(w.net.get(bob_laptop), doc, 11..16);
    invoke(&mut w, bob_laptop, edit);
    w.net.run();
    let ordered = snapshot(w.net.get(origin), doc);
    for k in [ada, bob_laptop] {
        assert_eq!(snapshot(w.net.get(k), doc), ordered);
    }
    assert_eq!(text_of(w.net.get(ada), doc, doc, "body"), "ello, dear!!");
    assert!(
        w.net.get(ada).log(doc).unwrap().replayed()
            + w.net.get(bob_laptop).log(doc).unwrap().replayed()
            > 0,
        "overlapping deletes go the long way"
    );
}

#[test]
fn two_moves_that_would_nest_each_inside_the_other_leave_one_applied() {
    let mut w = World::new(3, 2);
    let bob = Person::new("bob");
    let bob_laptop = w.admit(&bob, &["editor"], 0);
    w.grant(
        Grantee::Role("editor".to_owned()),
        ws_root(),
        Depth::Subtree,
        None,
        Effect::Allow,
    );
    let outline = w.start(w.laptop, "outline", doc_type(), vec![]);
    let k = OrderKey::after_n(None, 2);
    let create = |key: &OrderKey| Edit::Create {
        field: "items".to_owned(),
        key: key.clone(),
        resource_type: paragraph_type(),
        fields: vec![],
    };
    let a_id = w
        .net
        .node(w.laptop)
        .invoke(outline, Invocation::edit(outline, create(&k[0])))
        .unwrap();
    let _ = a_id;
    w.net
        .node(w.laptop)
        .invoke(outline, Invocation::edit(outline, create(&k[1])))
        .unwrap();
    w.net.run();
    let children = w
        .net
        .get(w.laptop)
        .log(outline)
        .unwrap()
        .state()
        .children(outline, "items", 0, 10);
    let (a, b) = (children[0], children[1]);
    w.net.node(bob_laptop).open(outline, Want::All);
    w.net.run();

    let key = OrderKey::between(None, None).unwrap();
    let into = |parent: ResourceId| Edit::Move {
        parent,
        field: "items".to_owned(),
        key: key.clone(),
    };
    w.net
        .node(w.laptop)
        .invoke(outline, Invocation::edit(a, into(b)))
        .unwrap();
    w.net
        .node(bob_laptop)
        .invoke(outline, Invocation::edit(b, into(a)))
        .unwrap();
    w.net.run();

    let ada = snapshot(w.net.get(w.laptop), outline);
    let bobs = snapshot(w.net.get(bob_laptop), outline);
    assert_eq!(ada, bobs);
    let a_parent = ada[&a].parent().unwrap();
    let b_parent = ada[&b].parent().unwrap();
    assert!(
        (a_parent == b && b_parent == outline) || (b_parent == a && a_parent == outline),
        "{a_parent:?} {b_parent:?}"
    );
    let refused = w.net.get(w.laptop).refused.len() + w.net.get(bob_laptop).refused.len();
    assert_eq!(refused, 1, "the later move is refused and its author told");
}

#[test]
fn the_last_seat_goes_to_one_person() {
    let mut w = World::with_apps(3, 2, Arc::new(Workshops));
    let bob = Person::new("bob");
    let bob_laptop = w.admit(&bob, &["member"], 0);
    w.grant(
        Grantee::Role("member".to_owned()),
        ws_root(),
        Depth::Subtree,
        None,
        Effect::Allow,
    );
    let workshop = w.start(
        w.laptop,
        "workshop",
        ResourceType::new("events", "workshop"),
        vec![("seats".to_owned(), Field::Value(Value::Int(1)))],
    );
    w.net.node(bob_laptop).open(workshop, Want::All);
    w.net.run();
    let attend = |who: &str| {
        Invocation::verb(
            workshop,
            "events",
            "attend",
            Value::map([("who", who.into())]),
        )
    };
    w.net
        .node(w.laptop)
        .invoke(workshop, attend("ada"))
        .unwrap();
    w.net
        .node(bob_laptop)
        .invoke(workshop, attend("bob"))
        .unwrap();
    w.net.run();
    let origin = w.origin_of(workshop);
    let attendees = w
        .net
        .get(origin)
        .resource(workshop, workshop)
        .unwrap()
        .field("attendees")
        .unwrap()
        .set()
        .unwrap()
        .len();
    assert_eq!(attendees, 1);
    assert_eq!(
        snapshot(w.net.get(w.laptop), workshop),
        snapshot(w.net.get(bob_laptop), workshop)
    );
    let told: Vec<_> = w
        .net
        .get(w.laptop)
        .refused
        .iter()
        .chain(&w.net.get(bob_laptop).refused)
        .map(|r| r.2.clone())
        .collect();
    assert_eq!(told, vec!["the workshop is full".to_owned()]);
}

#[test]
fn counters_and_sets_add_up_from_everyone() {
    let mut w = World::new(3, 2);
    let people: Vec<Person> = (0..4).map(|i| Person::new(&format!("p{i}"))).collect();
    let devices: Vec<_> = people.iter().map(|p| w.admit(p, &["editor"], 0)).collect();
    w.grant(
        Grantee::Role("editor".to_owned()),
        ws_root(),
        Depth::Subtree,
        None,
        Effect::Allow,
    );
    let poll = w.start(w.laptop, "poll", doc_type(), vec![]);
    for d in &devices {
        w.net.node(*d).open(poll, Want::All);
    }
    w.net.run();
    for (i, d) in devices.iter().enumerate() {
        for _ in 0..5 {
            w.net
                .node(*d)
                .invoke(
                    poll,
                    Invocation::edit(
                        poll,
                        Edit::Add {
                            field: "votes".to_owned(),
                            amount: 1,
                        },
                    ),
                )
                .unwrap();
        }
        w.net
            .node(*d)
            .invoke(
                poll,
                Invocation::edit(
                    poll,
                    Edit::Insert {
                        field: "voters".to_owned(),
                        value: Value::Int(i as i64),
                    },
                ),
            )
            .unwrap();
    }
    w.net.run();
    for d in &devices {
        let r = w.net.get(*d).resource(poll, poll).unwrap().clone();
        assert_eq!(r.field("votes").unwrap().counter(), Some(20));
        assert_eq!(r.field("voters").unwrap().set().unwrap().len(), 4);
    }
}

#[test]
fn a_removed_section_takes_its_paragraphs_with_it_and_comes_back_whole() {
    let mut w = World::new(3, 2);
    let doc = w.start(w.laptop, "doc", doc_type(), vec![]);
    let keys = OrderKey::after_n(None, 3);
    let create = |key: &OrderKey| Edit::Create {
        field: "items".to_owned(),
        key: key.clone(),
        resource_type: paragraph_type(),
        fields: vec![text_field("body")],
    };
    w.net
        .node(w.laptop)
        .invoke(doc, Invocation::edit(doc, create(&keys[0])))
        .unwrap();
    w.net.run();
    let section = w
        .net
        .get(w.laptop)
        .log(doc)
        .unwrap()
        .state()
        .children(doc, "items", 0, 1)[0];
    for k in &keys[1..] {
        w.net
            .node(w.laptop)
            .invoke(doc, Invocation::edit(section, create(k)))
            .unwrap();
    }
    w.net.run();
    let inside = w
        .net
        .get(w.laptop)
        .log(doc)
        .unwrap()
        .state()
        .children(section, "items", 0, 10);
    assert_eq!(inside.len(), 2);
    w.net
        .node(w.laptop)
        .invoke(doc, Invocation::edit(section, Edit::Delete))
        .unwrap();
    w.net.run();
    let state = w.net.get(w.laptop).log(doc).unwrap().state().clone();
    assert!(inside.iter().all(|p| state.is_removed(*p)));
    let e = type_at(w.net.get(w.laptop), doc, inside[0], "body", 0, "x");
    assert!(
        w.net
            .node(w.laptop)
            .invoke(doc, Invocation::edit(inside[0], e))
            .is_err(),
        "nothing inside a removed section changes"
    );
    w.net
        .node(w.laptop)
        .invoke(doc, Invocation::edit(section, Edit::Restore))
        .unwrap();
    w.net.run();
    let state = w.net.get(w.laptop).log(doc).unwrap().state().clone();
    assert!(inside.iter().all(|p| !state.is_removed(*p)));
    assert_eq!(state.children(section, "items", 0, 10), inside);
}
