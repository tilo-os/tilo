//! A workspace of thousands: members, grants and logs over twenty servers. What one
//! device pays — admitting a member, checking a grant, opening a document — does not
//! grow with how many others there are.

use std::collections::BTreeMap;
use std::time::Instant;

use crate::common::*;
use resource_log::action::Edit;
use resource_log::id::{DeviceKey, Signer};
use resource_log::log::Invocation;
use resource_log::value::Value;
use resource_log::workspace::{self, Depth, Effect, Grant, Grantee};
use resource_log::{Action, ResourceId};

/// Admits `people` members in one entry, each with one device, in `roles`.
fn admit_many(w: &mut World, people: &[Signer], roles: &[&str]) {
    let mut calls = Vec::new();
    for p in people {
        let device = Signer::named(&format!("{:?}-device", p.member())).device();
        let keys = (w.key(), w.key());
        calls.extend(
            workspace::admit(p, device, WS, roles, keys)
                .into_iter()
                .map(|a| (ws_root(), a)),
        );
    }
    w.net
        .node(w.laptop)
        .invoke(ws_root(), Invocation::new(ws_root(), Action::Group(calls)))
        .unwrap();
    w.net.run();
}

fn grant(w: &mut World, who: Grantee, scope: ResourceId, effect: Effect) -> Action {
    let g = Grant {
        who,
        scope,
        depth: Depth::Subtree,
        resource_type: None,
        action: None,
        effect,
    };
    workspace::grant(&g, w.key())
}

fn run_scale(members: usize, logs: usize) {
    let mut w = World::new(20, 3);
    let teams = 50;
    let started = Instant::now();
    // Members join in batches, as an import does, each in a team role.
    let people: Vec<Signer> = (0..members)
        .map(|i| Signer::named(&format!("member-{i}")))
        .collect();
    for (t, group) in people.chunks(members / teams).enumerate() {
        admit_many(&mut w, group, &[&format!("team-{}", t % teams)]);
    }
    let admitted = started.elapsed();

    // A team folder per team, with its team's grant, and a private document per member
    // with a grant of its own: thousands of grants.
    let started = Instant::now();
    let folders: Vec<ResourceId> = (0..teams)
        .map(|t| w.start(w.laptop, &format!("team-folder-{t}"), doc_type(), vec![]))
        .collect();
    let mut calls = Vec::new();
    for (t, folder) in folders.iter().enumerate() {
        calls.push((
            ws_root(),
            grant(
                &mut w,
                Grantee::Role(format!("team-{t}")),
                *folder,
                Effect::Allow,
            ),
        ));
    }
    w.net
        .node(w.laptop)
        .invoke(ws_root(), Invocation::new(ws_root(), Action::Group(calls)))
        .unwrap();
    for chunk in people.chunks(500) {
        let calls = chunk
            .iter()
            .map(|p| {
                (
                    ws_root(),
                    grant(
                        &mut w,
                        Grantee::Member(p.member()),
                        ResourceId::named(&format!("{:?}", p.member())),
                        Effect::Allow,
                    ),
                )
            })
            .collect();
        w.net
            .node(w.laptop)
            .invoke(ws_root(), Invocation::new(ws_root(), Action::Group(calls)))
            .unwrap();
    }
    w.net.run();
    let documents: Vec<ResourceId> = (0..logs)
        .map(|i| {
            w.start(
                w.laptop,
                &format!("doc-{i}"),
                doc_type(),
                vec![text_field("body")],
            )
        })
        .collect();
    let built = started.elapsed();

    let directory = w.net.get(w.laptop).directory().unwrap();
    assert_eq!(directory.member_count(), members + 1);

    // Logs spread over the servers.
    let mut per_server: BTreeMap<DeviceKey, usize> = BTreeMap::new();
    for d in &documents {
        *per_server.entry(w.origin_of(*d)).or_default() += 1;
    }
    let (least, most) = (
        per_server.values().min().copied().unwrap_or(0),
        per_server.values().max().copied().unwrap_or(0),
    );
    assert_eq!(per_server.len(), 20);
    assert!(
        most <= least * 3 + 10,
        "origins per server from {least} to {most}"
    );

    // A grant check costs the same with thousands of grants: only the chain's are read.
    let started = Instant::now();
    let chain = [ws_root(), folders[7]];
    let member = people[7 * (members / teams)].member();
    let mut allowed = 0;
    for _ in 0..100_000 {
        if directory.decide(member, &chain, &doc_type(), "title.set") == Effect::Allow {
            allowed += 1;
        }
    }
    let per_check = started.elapsed() / 100_000;
    assert_eq!(allowed, 100_000);

    // One more member admitted alone costs every device about what the first did.
    let started = Instant::now();
    let late = Person::new("late");
    let device = w.admit(&late, &["team-3"], 0);
    let late_admission = started.elapsed();

    // A member's new device opens a document: it pays for the workspace's directory once,
    // then the document costs what it holds, whatever else the workspace has.
    let before = w.net.bytes_to(device);
    let doc = documents[logs / 2];
    w.net.node(device).open(doc, resource_log::Want::All);
    w.net.run();
    let opened = w.net.bytes_to(device) - before;
    assert!(opened < 4_000, "opening one document cost {opened} bytes");
    let edit = Edit::Set {
        field: "title".to_owned(),
        value: Value::from("late"),
    };
    w.net
        .node(device)
        .invoke(folders[3], Invocation::edit(folders[3], edit.clone()))
        .ok();
    let in_team = {
        w.net.node(device).open(folders[3], resource_log::Want::All);
        w.net.run();
        w.net
            .node(device)
            .invoke(folders[3], Invocation::edit(folders[3], edit.clone()))
            .is_ok()
    };
    let other_team = {
        w.net.node(device).open(folders[4], resource_log::Want::All);
        w.net.run();
        w.net
            .node(device)
            .invoke(folders[4], Invocation::edit(folders[4], edit))
            .is_ok()
    };
    assert!(
        in_team && !other_team,
        "the team grant reaches its own folder only"
    );
    w.net.run();

    eprintln!(
        "{members} members admitted in {admitted:.2?}; {} grants and {logs} logs over 20 servers in {built:.2?}; \
         origins per server {least}..{most}; a grant check {per_check:?}; one more member {late_admission:.2?}; \
         opening a document {opened} bytes",
        teams + members
    );
}

#[test]
fn a_thousand_members_and_their_grants_cost_one_device_what_a_few_do() {
    run_scale(1_000, 400);
}

#[test]
#[ignore = "a measurement; run in release"]
fn ten_thousand_members() {
    run_scale(10_000, 5_000);
}
