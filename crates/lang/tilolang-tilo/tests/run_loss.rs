//! A run's failure takes back what that run wrote and nothing else. A store that keeps every
//! run's writes in one unsent batch drops what other writers committed after the failed run
//! began: an edit a person made while an opening waited, and a writer that is still running.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a failed expect or panic in a test is its assertion"
)]

use tilolang_runtime::Actor;
use tilolang_runtime::meta::{FieldKind, Meta};
use tilolang_runtime::store::{ChangeNote, FieldSpec, FieldValue, Mutation, Store as _};
use tilolang_tilo::host::Host;
use tilolang_tilo::resources::ResourceStore;
use tilolang_tilo::runtime::ResourceRef;

const APP: &str = "test.tally";

const SOURCE: &str = r#"app test.tally "Tally"

type Tally {
  value: Int merge counter
}

root Tally

default view tally for Tally

view tally(t: Tally) {
  std.page(t) {
    ui.Text("{t.value}")
  }
}

action bump(t: Tally) {
  t.value += 1
}
"#;

/// A host over a store of its own, running `SOURCE`, and the tally it counts.
fn workspace() -> (Host, ResourceRef, Meta) {
    let host = Host::new(
        Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada")),
        || None,
    )
    .expect("a host opens");
    let package = host.load_builtin(SOURCE, "").expect("the app loads");
    let tally = host.root_of(APP).expect("the app has its root");
    (host, tally, package.meta)
}

fn field_id(meta: &Meta, ty: &str, field: &str) -> String {
    meta.types
        .iter()
        .find(|declared| declared.name == ty)
        .and_then(|declared| declared.fields.iter().find(|f| f.name == field))
        .map(|f| f.id.clone())
        .expect("the type declares the field")
}

fn counter(meta: &Meta) -> FieldSpec {
    FieldSpec {
        id: field_id(meta, "Tally", "value"),
        kind: FieldKind::Counter,
    }
}

/// The edit a person makes in a window while something else waits: a view's own change, made
/// outside any run, at the depth of whatever run is open.
fn edit(store: &mut ResourceStore, tally: &ResourceRef, meta: &Meta) {
    let txn = store.begin().expect("a transaction opens");
    store
        .apply(
            txn,
            tally,
            &Mutation::AddCounter {
                field: field_id(meta, "Tally", "value"),
                delta: 1,
            },
        )
        .expect("the edit applies");
    store
        .commit(
            txn,
            &ChangeNote {
                action: "test.edit".to_owned(),
                ..ChangeNote::default()
            },
        )
        .expect("the edit commits");
}

fn value(host: &Host, tally: &ResourceRef, meta: &Meta) -> i64 {
    match host
        .store()
        .read(tally, &counter(meta))
        .expect("the tally reads")
    {
        FieldValue::Counter(value) => value,
        other => panic!("the tally's value is {other:?}"),
    }
}

/// T1: an edit made during the wait is lost when the opening is aborted or closed. The opening
/// waits with its run open (its call unanswered, or its window gone); the person's edit is no
/// part of that run, so ending the opening takes back what it wrote and leaves the edit.
#[test]
fn an_edit_made_while_the_opening_waited_stands_when_it_ends() {
    let (host, tally, meta) = workspace();
    let mut store = host.store().clone();
    // The opening's run is open and waiting: its answer has not come.
    store.begin_run("opening");
    edit(&mut store, &tally, &meta);
    assert_eq!(
        value(&host, &tally, &meta),
        1,
        "the edit is in the store's view while the opening waits"
    );
    // The opening ends without its answer, as a failed call or a closed window does: what it
    // wrote is taken back, and the edit, which is no part of it, stands.
    store.abort_run("opening");
    assert_eq!(
        value(&host, &tally, &meta),
        1,
        "an edit made while the opening waited stands when the opening ends"
    );
}

/// T2: `abort_run` drops other writers' unsent writes. Another writer's run is still running when
/// a different run fails; the failure takes back only the failed run's writes.
#[test]
fn a_failed_run_takes_back_only_its_own_writes() {
    let (host, tally, meta) = workspace();
    let mut store = host.store().clone();
    // One run waits, and another writer's run is open beside it with a change of its own.
    store.begin_run("opening");
    store.begin_run("writer");
    edit(&mut store, &tally, &meta);
    assert_eq!(
        value(&host, &tally, &meta),
        1,
        "the other writer's change is in the store's view"
    );
    // The waiting run fails: the other writer's change is not the failed run's to take back.
    store.abort_run("opening");
    assert_eq!(
        value(&host, &tally, &meta),
        1,
        "another writer's writes stand when a run it is not fails"
    );
    store.end_run("writer").expect("the other writer ends");
}
