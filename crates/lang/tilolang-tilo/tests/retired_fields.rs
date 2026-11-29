//! A retired field's values are dropped once the workspace runs the version that retired it.

use crate::fixtures::{Replica, Workspace, action_id, person, target};
use collab_types::store::wire::{Command, Reply};
use collab_types::store::{Cell, Value as StoreValue};
use tilolang_runtime::ResourceRef;
use tilolang_runtime::value::Value;
use tilolang_tilo::host::Package;

const APP: &str = "so.tilo.letters";

const V1: &str = r#"app so.tilo.letters "Letters"

type Stamp {
  text: Text = ""
}

type Letter {
  title: Text = ""
  code: Text (secret) = ""
  stamps: Collection<Stamp>
}

type Desk {
  name: Text = "Desk"
  letters: Collection<Letter>
}

action add(d: Desk, title: Text) -> Letter {
  d.letters.insert(Letter(title: title))
}

action mark(l: Letter, code: Text) {
  l.code = code
}

action paste(l: Letter, text: Text) {
  l.stamps.insert(Stamp(text: text))
}

root Desk

default view board for Desk
view board(d: Desk) {
  page { text(d.name) }
}
"#;

const V2: &str = r#"app so.tilo.letters "Letters"

type Stamp {
  text: Text = ""
}

type Letter {
  note: Text = ""
}

type Desk {
  name: Text = "Desk"
  letters: Collection<Letter>
}

root Desk

default view board for Desk
view board(d: Desk) {
  page { text(d.name) }
}
"#;

fn id_of(at: &ResourceRef) -> String {
    at.id_string()
}

fn indexed(replica: &Replica, at: &ResourceRef) -> collab_types::store::Indexed {
    let kind = match replica.doc.command(Command::KindOf { id: id_of(at) }) {
        Reply::Kind(Some(kind)) => kind,
        other => panic!("the resource's kind did not read: {other:?}"),
    };
    match replica.doc.command(Command::Get {
        kind,
        id: id_of(at),
    }) {
        Reply::Resource(Some(indexed)) => indexed,
        other => panic!("the resource did not read: {other:?}"),
    }
}

fn furnished() -> (Replica, Vec<Package>, ResourceRef) {
    let (replica, packages) = Replica::new("ada", Workspace::new(), &[(V1, "")]);
    let desk = replica.host.root_of(APP).unwrap();
    replica.commit();
    let letter = target(&replica.call(
        APP,
        "add",
        vec![Value::resource(&desk), Value::Text("Dear".into())],
    ));
    replica.call(
        APP,
        "mark",
        vec![Value::resource(&letter), Value::Text("sesame".into())],
    );
    replica.call(
        APP,
        "paste",
        vec![Value::resource(&letter), Value::Text("Hello".into())],
    );
    replica.commit();
    let held = indexed(&replica, &letter);
    assert_eq!(
        held.fields.get("code").cloned(),
        Some(Cell::One(StoreValue::Text("sesame".into())))
    );
    (replica, packages, letter)
}

fn invocation_of(replica: &Replica, at: &ResourceRef, action: &str) -> String {
    replica
        .host
        .runtime()
        .versions(at)
        .unwrap()
        .into_iter()
        .find(|version| version.action == action)
        .and_then(|version| version.invocation)
        .expect("the step's invocation")
}

#[test]
fn a_retired_fields_values_are_dropped_once_the_workspace_runs_the_version() {
    let (earlier, packages, letter) = furnished();
    let ids = packages[0].ids.clone();
    let package = earlier.host.package(APP).unwrap();
    let upgraded = earlier.fork("ada", &[(V2, ids.as_str())]);
    let invocation = invocation_of(&upgraded, &letter, &action_id(&package.meta, "mark"));

    // A store with no workspace to ask — a phone's before sign-in — has no version to agree
    // with, so it waits too and records no platform change a carry could take into a workspace.
    upgraded.doc.set_running_surface(APP, None);
    assert_eq!(upgraded.host.migrate(), 0);
    assert!(upgraded.host.migrations_wait());
    assert_eq!(
        indexed(&upgraded, &letter).fields.get("title").cloned(),
        Some(Cell::One(StoreValue::Text("Dear".into())))
    );

    upgraded.doc.set_running_surface(APP, Some([0x5a; 32]));
    assert_eq!(upgraded.host.migrate(), 0);
    assert!(upgraded.host.migrations_wait());
    assert_eq!(
        indexed(&upgraded, &letter).fields.get("title").cloned(),
        Some(Cell::One(StoreValue::Text("Dear".into())))
    );

    upgraded
        .doc
        .set_running_surface(APP, collab_types::app_surface::hash_of(APP));
    assert_eq!(upgraded.host.migrate(), 1);

    let held = indexed(&upgraded, &letter);
    assert!(!held.fields.contains_key("title") && !held.fields.contains_key("code"));
    let stamps = crate::fixtures::type_id(&upgraded.host.package(APP).unwrap().meta, "Stamp");
    assert_eq!(
        upgraded.host.store().resources_of(&stamps).unwrap(),
        Vec::<String>::new(),
        "a retired collection's items go with it"
    );
    assert!(upgraded.host.runtime().read(&letter, "title").is_err());

    upgraded.host.store().moved();
    let known = [
        action_id(&package.meta, "add"),
        action_id(&package.meta, "mark"),
        action_id(&package.meta, "paste"),
    ];
    let steps: std::collections::BTreeSet<String> = upgraded
        .host
        .runtime()
        .versions(&letter)
        .unwrap()
        .into_iter()
        .filter(|version| !known.contains(&version.action))
        .filter_map(|version| version.invocation)
        .collect();
    assert_eq!(steps.len(), 1);

    upgraded
        .host
        .store()
        .undo(&invocation, Some(&person("ada")))
        .expect("the undo works");
    assert!(!indexed(&upgraded, &letter).fields.contains_key("code"));
    assert_eq!(upgraded.host.migrate(), 0, "the drop runs once");
}

#[test]
fn two_devices_converge_with_the_field_gone_once_the_workspace_agrees() {
    let (earlier, packages, letter) = furnished();
    let ids = packages[0].ids.clone();
    let ada = earlier.fork("ada", &[(V2, ids.as_str())]);
    ada.doc.set_running_surface(APP, Some([0x5a; 32]));
    assert_eq!(ada.host.migrate(), 0);
    let bob = earlier.fork("bob", &[(V1, ids.as_str())]);
    assert_eq!(
        bob.host.runtime().read(&letter, "title").unwrap(),
        Value::Text("Dear".into()),
        "a device on the earlier version keeps its values"
    );

    ada.doc
        .set_running_surface(APP, collab_types::app_surface::hash_of(APP));
    assert_eq!(ada.host.migrate(), 1);
    ada.sync_with(&bob);

    let bob = bob.fork("bob", &[(V2, ids.as_str())]);
    bob.doc
        .set_running_surface(APP, collab_types::app_surface::hash_of(APP));
    assert_eq!(bob.host.migrate(), 0, "the workspace's one change");
    assert!(bob.host.runtime().read(&letter, "title").is_err());
    assert!(!indexed(&bob, &letter).fields.contains_key("title"));
}

/// A kind the drop left with none of the retired fields is not read again on the next open, but
/// a record of it that arrives holding one, written by a device still on the earlier version, is
/// dropped from by the next pass.
#[test]
fn a_dropped_kind_is_looked_at_again_only_for_a_record_that_holds_a_retired_field() {
    let (earlier, packages, letter) = furnished();
    let ids = packages[0].ids.clone();
    let bob = earlier.fork("bob", &[(V1, ids.as_str())]);
    let ada = earlier.fork("ada", &[(V2, ids.as_str())]);
    ada.doc
        .set_running_surface(APP, collab_types::app_surface::hash_of(APP));
    assert_eq!(ada.host.migrate(), 1);
    assert_eq!(
        ada.host.migrate(),
        0,
        "a kind left clean is not dropped from again"
    );

    let desk = bob.host.root_of(APP).unwrap();
    let late = target(&bob.call(
        APP,
        "add",
        vec![Value::resource(&desk), Value::Text("Late".into())],
    ));
    bob.commit();
    ada.sync_with(&bob);
    assert!(indexed(&ada, &late).fields.contains_key("title"));
    assert_eq!(
        ada.host.migrate(),
        1,
        "the late record's retired field is dropped"
    );
    assert!(!indexed(&ada, &late).fields.contains_key("title"));
    assert!(!indexed(&ada, &letter).fields.contains_key("title"));
}
