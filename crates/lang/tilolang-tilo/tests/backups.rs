//! Backups as it ships: what the system's History says each change of how many snapshots a
//! backup keeps did, in English and in German.

use tilolang_runtime::{Actor, Value};

use crate::fixtures::Pane;

const SOURCE: &str = include_str!("../../../../apps/tl/backups/app.tl");

fn me() -> Actor {
    Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada"))
}

/// Each step of a retention count says, in the reader's language, how many snapshots of that
/// class the policy now keeps, read from the policy as the change left it, one in the singular.
#[test]
fn history_says_how_many_snapshots_of_each_class_a_change_keeps() {
    let app = Pane::install_with_ids(
        &me(),
        SOURCE,
        include_str!("../../../../apps/tl/backups/app.ids"),
    )
    .rooted("so.tilo.backups.Backups");
    for (action, which) in [
        ("keep_more", "hourly"),
        ("keep_fewer", "daily"),
        ("keep_fewer", "weekly"),
        ("keep_fewer", "weekly"),
        ("keep_fewer", "weekly"),
        ("keep_fewer", "monthly"),
    ] {
        app.call(action, vec![app.root_value(), Value::text(which)]);
    }
    let german = include_str!("../../../../apps/tl/backups/locales/de-DE.ftl");
    let english = [
        "Now keeps 25 hourly snapshots “Policy”",
        "Now keeps 6 daily snapshots “Policy”",
        "Now keeps 3 weekly snapshots “Policy”",
        "Now keeps 2 weekly snapshots “Policy”",
        "Now keeps one weekly snapshot “Policy”",
        "Now keeps 11 monthly snapshots “Policy”",
    ];
    let in_german = [
        "Behält jetzt 25 stündliche Momentaufnahmen: „Aufbewahrung“",
        "Behält jetzt 6 tägliche Momentaufnahmen: „Aufbewahrung“",
        "Behält jetzt 3 wöchentliche Momentaufnahmen: „Aufbewahrung“",
        "Behält jetzt 2 wöchentliche Momentaufnahmen: „Aufbewahrung“",
        "Behält jetzt eine wöchentliche Momentaufnahme: „Aufbewahrung“",
        "Behält jetzt 11 monatliche Momentaufnahmen: „Aufbewahrung“",
    ];
    let policy = match app.host.runtime().read(app.root(), "policy").unwrap() {
        Value::Ref(policy) => (*policy.target).clone(),
        other => panic!("the policy is a record of its own: {other:?}"),
    };
    for (locale, words, wanted) in [("en-US", "", english), ("de-DE", german, in_german)] {
        let mut said = app.history(&policy, locale, words);
        let said = said.split_off(said.len().saturating_sub(wanted.len()));
        assert_eq!(said, wanted, "{locale}");
    }
}
