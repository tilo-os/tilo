//! A `for` over a range of whole numbers runs as code counts: an action adds up a range, a `fn`
//! leaves one part way, a view lays out a short range in place, and a list over a range of a
//! million holds every number while it builds the rows it shows.

use tilolang_runtime::Value;

use crate::fixtures::{Replica, Workspace, texts};

const SOURCE: &str = r#"app so.tilo.test.ranges "Ranges"

type Tally {
    total: Int merge counter
    found: Int
}

root Tally

default view card for Tally

/// The first number from `from` whose square is past `past`: a loop left part way.
fn first_past(from: Int, past: Int) -> Int {
    for i in from..past {
        if i * i > past {
            return i
        }
    }
    past
}

action add_up(t: Tally, from: Int, to: Int) {
    for i in from..to {
        t.total += i
    }
    t.found = first_past(from, 50)
}

view card(t: Tally) {
    row {
        for i in 0..3 {
            text("in place {i}")
        }
    }
    text("total {t.total}")
    ui.VirtualList(name: "Numbers") {
        for i in 0..1000000 {
            ui.ListItem(value: "{i}") {
                text("number {i}")
            }
        }
    }
}
"#;

const APP: &str = "so.tilo.test.ranges";

fn tally() -> Replica {
    let (ada, _) = Replica::new("ada", Workspace::new(), &[(SOURCE, "")]);
    ada.commit();
    ada
}

#[test]
fn an_action_counts_a_range_and_a_fn_leaves_one_part_way() {
    let ada = tally();
    let root = Value::resource(&ada.root(APP));
    ada.call(
        APP,
        "add_up",
        vec![root.clone(), Value::Int(1), Value::Int(101)],
    );
    assert_eq!(
        ada.read(&ada.root(APP), "total"),
        Value::Int(5050),
        "1 to 100"
    );
    assert_eq!(
        ada.read(&ada.root(APP), "found"),
        Value::Int(8),
        "8 * 8 is past 50"
    );
    ada.call(
        APP,
        "add_up",
        vec![root.clone(), Value::Int(5), Value::Int(5)],
    );
    assert_eq!(
        ada.read(&ada.root(APP), "total"),
        Value::Int(5050),
        "an empty range runs nothing"
    );
    ada.call(APP, "add_up", vec![root, Value::Int(-2), Value::Int(1)]);
    assert_eq!(
        ada.read(&ada.root(APP), "total"),
        Value::Int(5047),
        "-2, -1 and 0"
    );
}

#[test]
fn a_view_lays_out_a_short_range_in_place_and_a_long_one_as_it_shows() {
    let ada = tally();
    let mut view = ada.view(APP);
    view.poll_patches().unwrap();
    let shown = texts(&view);
    for i in 0..3 {
        assert!(shown.contains(&format!("in place {i}")), "{shown:?}");
    }
    let list = view
        .tree()
        .first_of_kind("ui.VirtualList")
        .expect("the list")
        .key
        .clone();
    assert_eq!(
        view.list_len(&list),
        Some(1_000_000),
        "the list holds every number"
    );
    assert!(
        !texts(&view).iter().any(|text| text.starts_with("number")),
        "no row is built before the list shows it"
    );
    let row = view
        .row(&list, 999_999)
        .unwrap()
        .expect("the last row builds")
        .clone();
    assert!(crate::fixtures::texts_of(&row).contains(&"number 999999".to_owned()));
    assert_ne!(
        view.row_key(&list, 1),
        view.row_key(&list, 2),
        "each number its own row"
    );
}
