//! The Data Table example (`examples/apps/data-table`): a table over a hundred million rows that
//! builds only the rows the host shows, reads each text cell by its column, holds a live Open
//! button in each row's control cell, selects a row by the value it stands for, and opens a row
//! through the review's own undoable action.

use tilolang_runtime::{InvokeOutcome, UiNode, Value, ViewInstance};

use crate::fixtures::{Replica, Workspace, action_id, nodes, person, texts};

const SOURCE: &str = include_str!("../../../../examples/apps/data-table/app.tl");
const IDS: &str = include_str!("../../../../examples/apps/data-table/app.ids");
const APP: &str = "so.tilo.example.data-table";
const ROWS: usize = 100_000_000;

fn review() -> Replica {
    let (ada, _) = Replica::new("ada", Workspace::new(), &[(SOURCE, IDS)]);
    ada.commit();
    ada
}

fn opened(r: &Replica) -> Vec<Value> {
    match r.read(&r.root(APP), "opened") {
        Value::List(ids) => ids,
        other => panic!("the review's opened reads {other:?}"),
    }
}

fn ints(ids: &[i64]) -> Vec<Value> {
    ids.iter().copied().map(Value::Int).collect()
}

fn table(view: &ViewInstance) -> UiNode {
    view.tree()
        .first_of_kind("ui.DataTable")
        .expect("the window holds the table")
        .clone()
}

/// What each cell of `row` reads, by its column.
fn cells(row: &UiNode) -> Vec<(String, Option<Value>)> {
    nodes(row)
        .into_iter()
        .filter(|n| n.kind == "ui.DataTableCell")
        .map(|cell| {
            let column = match cell.props.get("column") {
                Some(Value::Text(column)) => column.clone(),
                other => panic!("a cell names its column: {other:?}"),
            };
            (column, cell.props.get("value").cloned())
        })
        .collect()
}

/// Opening moves a row to the front of the five opened last; ids the source does not have are
/// refused.
#[test]
fn opening_rows_keeps_the_most_recent_first() {
    let ada = review();
    let root = Value::resource(&ada.root(APP));
    for id in [3, 7, 3] {
        ada.call(APP, "open_row", vec![root.clone(), Value::Int(id)]);
    }
    assert_eq!(opened(&ada), ints(&[3, 7]));
    let meta = ada.host.package(APP).expect("the app is loaded").meta;
    let open = action_id(&meta, "open_row");
    for beyond in [i64::try_from(ROWS).unwrap(), -1, i64::MAX] {
        let refused = ada.host.runtime().invoke_action(
            &person("ada"),
            (open.as_str(), vec![root.clone(), Value::Int(beyond)]),
        );
        assert!(
            !matches!(refused, Ok(InvokeOutcome::Done(_))),
            "row {beyond} is none of the source's: {refused:?}"
        );
    }
    assert_eq!(
        opened(&ada),
        ints(&[3, 7]),
        "a refused open changes nothing"
    );
}

/// The table holds every row of the source and builds only the ones shown; each text cell reads
/// its row, each row's control cell holds its own Open, a row is selected by its value, and
/// opening a row goes through the review, undoably.
#[test]
fn the_table_builds_only_its_rows_shown_and_rows_open_through_the_review() {
    let ada = review();
    let mut view = ada.view(APP);
    view.poll_patches().unwrap();
    let node = table(&view);
    let key = node.key.clone();
    assert_eq!(node.props.get("name"), Some(&Value::text("Results")));
    let columns: Vec<(Option<&Value>, Option<&Value>)> = nodes(&node)
        .into_iter()
        .filter(|n| n.kind == "ui.DataTableColumn")
        .map(|c| (c.props.get("header"), c.props.get("controls")))
        .collect();
    assert_eq!(
        columns,
        [
            (Some(&Value::text("Name")), None),
            (Some(&Value::text("Status")), None),
            (Some(&Value::text("Actions")), Some(&Value::Bool(true))),
        ],
        "two text columns and a column of controls"
    );
    assert_eq!(
        view.list_len(&key),
        Some(ROWS),
        "the table holds every row of the source"
    );
    assert!(
        !nodes(&node).iter().any(|n| n.kind == "ui.DataTableRow"),
        "a table nobody looked at built no row"
    );

    // The host shows the first screen of rows.
    for i in 0..30 {
        assert!(view.row(&key, i).unwrap().is_some(), "row {i} builds");
    }
    let built = nodes(&table(&view))
        .into_iter()
        .filter(|n| n.kind == "ui.DataTableRow")
        .count();
    assert_eq!(built, 30, "only the rows shown are built");

    let row = view.row(&key, 3).unwrap().expect("row 3 builds").clone();
    let item = row
        .first_of_kind("ui.DataTableRow")
        .expect("a row of the table");
    assert_eq!(
        item.props.get("value"),
        Some(&Value::text("3")),
        "a row stands for its id"
    );
    assert_eq!(
        cells(&row)[..2],
        [
            ("Name".to_owned(), Some(Value::text("Row 3"))),
            ("Status".to_owned(), Some(Value::text("Closed"))),
        ],
        "each text cell reads its row by its column"
    );
    assert_eq!(
        cells(&view.row(&key, 4).unwrap().unwrap().clone())[1].1,
        Some(Value::text("Open")),
        "rows differ in what they say"
    );
    let open = nodes(&row)
        .into_iter()
        .find(|n| n.kind == "ui.Button" && n.props.get("label") == Some(&Value::text("Open")))
        .expect("the row's control cell holds its own Open")
        .key
        .clone();

    // Selecting a row holds it by the value it stands for.
    view.fire_with(&key, "select_value", Some(&Value::text("3")))
        .unwrap();
    view.poll_patches().unwrap();
    assert_eq!(
        table(&view).props.get("chosen_values"),
        Some(&Value::List(vec![Value::text("3")])),
        "the selected row reads as selected"
    );

    view.press(&open).unwrap();
    assert_eq!(opened(&ada), ints(&[3]), "the row's Open opens its own row");
    view.poll_patches().unwrap();
    assert!(
        texts(&view).contains(&"Recently opened: Row 3".to_owned()),
        "the view follows the review: {:?}",
        texts(&view)
    );
    assert_eq!(
        table(&view).props.get("chosen_values"),
        Some(&Value::List(vec![Value::text("3")])),
        "pressing a row's Open does not change which row is selected"
    );
    assert!(ada.undo_last(), "opening a row is undoable");
    assert!(opened(&ada).is_empty());
    view.poll_patches().unwrap();
    assert!(texts(&view).contains(&"No rows opened yet".to_owned()));

    // Far down the source, as a jump to its end does.
    let last = view
        .row(&key, ROWS - 1)
        .unwrap()
        .expect("the last row builds")
        .clone();
    assert_eq!(
        cells(&last)[0].1,
        Some(Value::text(format!("Row {}", ROWS - 1)))
    );
}
