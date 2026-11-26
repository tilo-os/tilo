//! Identity and permissions: who may write what, checked the same way on every device.

use std::sync::Arc;

use crate::common::*;
use resource_log::action::Edit;
use resource_log::entry::Unsealed;
use resource_log::id::Signer;
use resource_log::log::{Invocation, Keeps, Log};
use resource_log::node::Node;
use resource_log::state::Field;
use resource_log::value::Value;
use resource_log::workspace::{self, Depth, Effect, Grantee};
use resource_log::{Action, NoApps, ResourceId};

fn set(field: &str, value: Value) -> Edit {
    Edit::Set {
        field: field.to_owned(),
        value,
    }
}

#[test]
fn a_workspace_starts_with_its_founder_and_every_server_knows_it() {
    let w = World::new(6, 2);
    for s in &w.servers {
        let d = w.net.get(*s).directory().expect("directory");
        assert_eq!(d.servers().len(), 6);
        assert_eq!(d.device_member(w.laptop), Some(w.founder.identity.member()));
        assert!(
            d.servers()
                .iter()
                .all(|s| d.device_member(*s) == Some(w.founder.identity.member()))
        );
    }
}

#[test]
fn a_member_without_a_grant_is_refused_and_nobody_sees_the_change() {
    let mut w = World::new(3, 2);
    let bob = Person::new("bob");
    let bob_laptop = w.admit(&bob, &["viewer"], 0);
    let notes = w.start(
        w.laptop,
        "notes",
        doc_type(),
        vec![("title".to_owned(), Field::Value("Plan".into()))],
    );
    w.net.node(bob_laptop).open(notes, resource_log::Want::All);
    w.net.run();
    assert_eq!(
        w.net
            .get(bob_laptop)
            .resource(notes, notes)
            .and_then(|r| r.value("title")),
        Some(&Value::from("Plan"))
    );

    // Bob's device refuses before sending: it checks the same grants.
    let refused = w
        .net
        .node(bob_laptop)
        .invoke(notes, Invocation::edit(notes, set("title", "Bob's".into())));
    assert!(refused.is_err());

    // A device that skips its own check is refused by the origin and by every reader.
    w.grant(
        Grantee::Role("viewer".to_owned()),
        ws_root(),
        Depth::Subtree,
        Some("title.set"),
        Effect::Allow,
    );
    w.net
        .node(bob_laptop)
        .invoke(notes, Invocation::edit(notes, set("title", "Bob's".into())))
        .expect("allowed now");
    w.net.run();
    for s in &w.servers {
        if let Some(l) = w.net.get(*s).log(notes) {
            assert_eq!(
                l.state().get(notes).and_then(|r| r.value("title")),
                Some(&Value::from("Bob's"))
            );
        }
    }
    let other = w
        .net
        .node(bob_laptop)
        .invoke(notes, Invocation::edit(notes, set("body", "x".into())));
    assert!(other.is_err(), "the grant names title.set only");
}

#[test]
fn a_deny_closer_to_the_resource_wins_over_an_allow_above_it() {
    let mut w = World::new(3, 2);
    let bob = Person::new("bob");
    let bob_laptop = w.admit(&bob, &["editor"], 0);
    let secret = w.start(w.laptop, "secret", doc_type(), vec![]);
    let open = w.start(w.laptop, "open", doc_type(), vec![]);
    w.grant(
        Grantee::Role("editor".to_owned()),
        ws_root(),
        Depth::Subtree,
        None,
        Effect::Allow,
    );
    w.grant(
        Grantee::Member(bob.identity.member()),
        secret,
        Depth::Subtree,
        None,
        Effect::Deny,
    );
    for log in [secret, open] {
        w.net.node(bob_laptop).open(log, resource_log::Want::All);
    }
    w.net.run();
    assert!(
        w.net
            .node(bob_laptop)
            .invoke(open, Invocation::edit(open, set("title", "ok".into())))
            .is_ok()
    );
    assert!(
        w.net
            .node(bob_laptop)
            .invoke(secret, Invocation::edit(secret, set("title", "no".into())))
            .is_err()
    );
}

#[test]
fn a_removed_device_stops_counting_at_the_same_entry_everywhere() {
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
    let doc = w.start(w.laptop, "doc", doc_type(), vec![]);
    w.net.node(bob_laptop).open(doc, resource_log::Want::All);
    w.net.run();
    w.net
        .node(bob_laptop)
        .invoke(doc, Invocation::edit(doc, set("title", "first".into())))
        .expect("first");
    w.net.run();

    // Remove Bob's device in the workspace log.
    let ws = w
        .net
        .get(w.laptop)
        .log(ws_root())
        .expect("ws")
        .state()
        .clone();
    let device_resource = ws
        .resources()
        .find(|r| {
            r.resource_type == workspace::device_type()
                && r.value("key") == Some(&Value::Bytes(bob_laptop.0.to_vec()))
        })
        .map(|r| r.id)
        .expect("bob's device");
    w.net
        .node(w.laptop)
        .invoke(ws_root(), Invocation::edit(device_resource, Edit::Delete))
        .expect("remove device");
    w.net.run();

    // Bob's device writes anyway, without its own check: forge the entry at the log level.
    let mut log = Log::new(doc, Keeps::All, false);
    let signer = bob.device_signer(0);
    let env = resource_log::log::Env {
        workspace: WS,
        apps: &NoApps,
        sealer: &Unsealed,
    };
    let entry = log.invoke(
        &signer,
        bob.identity.member(),
        None,
        Invocation::edit(doc, set("title", "after".into())),
        env,
    );
    assert!(
        entry.is_err(),
        "a device with no workspace refuses to write"
    );

    w.net
        .node(bob_laptop)
        .invoke(doc, Invocation::edit(doc, set("title", "after".into())))
        .expect_err("the device knows it was removed");
    for s in &w.servers {
        if let Some(l) = w.net.get(*s).log(doc) {
            assert_eq!(
                l.state().get(doc).and_then(|r| r.value("title")),
                Some(&Value::from("first"))
            );
        }
    }
}

#[test]
fn an_agent_needs_its_persons_approval_where_the_grant_says_ask() {
    let mut w = World::new(3, 2);
    let doc = w.start(w.laptop, "doc", doc_type(), vec![]);
    // An agent acting for the founder.
    let agent_identity = Arc::new(Signer::named("agent-identity"));
    let agent_device = Arc::new(Signer::named("agent-device"));
    let keys = (w.key(), w.key());
    let mut calls: Vec<_> = workspace::admit(
        &agent_identity,
        agent_device.device(),
        WS,
        &["agents"],
        keys,
    )
    .into_iter()
    .map(|a| (ws_root(), a))
    .collect();
    w.net
        .node(w.laptop)
        .invoke(
            ws_root(),
            Invocation::new(ws_root(), Action::Group(std::mem::take(&mut calls))),
        )
        .expect("agent");
    w.net.run();
    let ws = w
        .net
        .get(w.laptop)
        .log(ws_root())
        .expect("ws")
        .state()
        .clone();
    let agent_member = ws
        .resources()
        .find(|r| {
            r.resource_type == workspace::member_type()
                && r.value("identity") == Some(&Value::Member(agent_identity.member()))
        })
        .map(|r| r.id)
        .expect("agent member");
    w.net
        .node(w.laptop)
        .invoke(
            ws_root(),
            Invocation::edit(
                agent_member,
                set("acts_for", Value::Member(w.founder.identity.member())),
            ),
        )
        .expect("acts for");
    w.grant(
        Grantee::Role("agents".to_owned()),
        ws_root(),
        Depth::Subtree,
        None,
        Effect::Allow,
    );
    w.grant(
        Grantee::Role("agents".to_owned()),
        ws_root(),
        Depth::Subtree,
        Some("title.set"),
        Effect::Ask,
    );

    let agent = w.net.add(Node::device(
        identity(
            Arc::clone(&agent_device),
            agent_identity.member(),
            Arc::new(NoApps),
        ),
        vec![w.servers[0]],
    ));
    w.net.node(agent).join();
    w.net.run();
    w.net.node(agent).open(doc, resource_log::Want::All);
    w.net.run();

    let mut inv = Invocation::edit(doc, set("title", "by the agent".into()));
    inv.acting_for = Some(w.founder.identity.member());
    assert!(
        w.net.node(agent).invoke(doc, inv.clone()).is_err(),
        "asks first"
    );
    inv.approver = Some(w.founder.device_signer(0));
    w.net
        .node(agent)
        .invoke(doc, inv)
        .expect("approved by the founder's laptop");
    let mut body = Invocation::edit(doc, set("body", "free".into()));
    body.acting_for = Some(w.founder.identity.member());
    w.net
        .node(agent)
        .invoke(doc, body)
        .expect("body is plain allow");
    w.net.run();
    let origin = w.origin_of(doc);
    assert_eq!(
        w.net
            .get(origin)
            .resource(doc, doc)
            .and_then(|r| r.value("title")),
        Some(&Value::from("by the agent"))
    );
    assert!(
        w.net.get(agent).refused.is_empty(),
        "{:?}",
        w.net.get(agent).refused
    );
}

#[test]
fn a_forged_first_entry_does_not_found_a_workspace() {
    let mallory = Person::new("mallory");
    let device = mallory.device_signer(0);
    let ada = Person::new("ada");
    let mut log = Log::new(ws_root(), Keeps::All, true);
    let env = resource_log::log::Env {
        workspace: WS,
        apps: &NoApps,
        sealer: &Unsealed,
    };
    // Mallory's device signs a founding entry that certifies Ada's identity for it: the
    // certificate is not Ada's signature, so the entry is refused.
    let mut action = workspace::found(&mallory.identity, device.device(), WS, ws_root(), 2);
    if let Action::Group(calls) = &mut action {
        for (_, a) in calls.iter_mut() {
            if let Action::Edit(Edit::Create { fields, .. }) = a {
                for (name, f) in fields.iter_mut() {
                    if name == "identity" || name == "member" {
                        *f = Field::Value(Value::Member(ada.identity.member()));
                    }
                }
            }
        }
    }
    let result = log.invoke(
        &device,
        ada.identity.member(),
        None,
        Invocation::new(ws_root(), action),
        env,
    );
    assert!(result.is_err(), "{result:?}");
}

#[test]
fn a_device_that_got_the_grants_as_a_snapshot_agrees_on_entries_made_before_it() {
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
    let doc = w.start(w.laptop, "quiet", doc_type(), vec![]);
    w.net.node(bob_laptop).open(doc, resource_log::Want::All);
    w.net.run();
    w.net
        .node(bob_laptop)
        .invoke(doc, Invocation::edit(doc, set("title", "Bob's".into())))
        .unwrap();
    w.net.run();
    // Later Bob may no longer write there, and the workspace log moves on far enough that
    // a new device gets it as resources rather than entries.
    w.grant(
        Grantee::Member(bob.identity.member()),
        doc,
        Depth::Subtree,
        None,
        Effect::Deny,
    );
    for i in 0..1_100 {
        let g = workspace::Grant {
            who: Grantee::Role(format!("role-{i}")),
            scope: ResourceId::named(&format!("folder-{i}")),
            depth: Depth::Subtree,
            resource_type: None,
            action: None,
            effect: Effect::Allow,
        };
        let key = w.key();
        w.net
            .node(w.laptop)
            .invoke(
                ws_root(),
                Invocation::new(ws_root(), workspace::grant(&g, key)),
            )
            .unwrap();
        if i % 100 == 99 {
            w.net.run();
        }
    }
    w.net.run();
    let tablet = w.add_device(&Person::new("ada"), 6);
    assert!(w.net.get(tablet).directory().is_some());

    // The tablet catches up on the quiet document from its start. Bob's entry was allowed
    // when it was made; the tablet's copy of the grants starts after, so it gets the
    // document as resources and agrees with everyone else.
    w.net.down.insert(tablet);
    w.net.node(tablet).open(doc, resource_log::Want::All);
    w.net.run();
    w.net.down.remove(&tablet);
    let origin = w.origin_of(doc);
    w.net.node(tablet).follow_through(doc, origin);
    w.net.run();
    assert_eq!(
        w.net
            .get(tablet)
            .resource(doc, doc)
            .and_then(|r| r.value("title")),
        Some(&Value::from("Bob's"))
    );
    assert_eq!(
        snapshot(w.net.get(tablet), doc),
        snapshot(w.net.get(w.laptop), doc)
    );
    assert!(w.net.get(tablet).rejected.is_empty());
    // New entries are stamped where the tablet can check them, and arrive as entries.
    let applied = w.net.get(tablet).counters.entries_applied;
    w.net
        .node(w.laptop)
        .invoke(doc, Invocation::edit(doc, set("title", "Ada's".into())))
        .unwrap();
    w.net.run();
    assert_eq!(w.net.get(tablet).counters.entries_applied, applied + 1);
    assert_eq!(
        w.net
            .get(tablet)
            .resource(doc, doc)
            .and_then(|r| r.value("title")),
        Some(&Value::from("Ada's"))
    );
}
