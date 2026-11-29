//! The Virtual List example (`examples/apps/virtual-list`): a list over a hundred million
//! activities that builds only the rows the host shows, keys each by its number, and opens an
//! activity through the feed's own action from the row's button.

use tilolang_runtime::{InvokeOutcome, UiNode, Value, ViewInstance};

use crate::fixtures::{Replica, Workspace, nodes, texts};

const SOURCE: &str = include_str!("../../../../examples/apps/virtual-list/app.tl");
const IDS: &str = include_str!("../../../../examples/apps/virtual-list/app.ids");
const APP: &str = "so.tilo.example.virtual-list";
const ACTIVITIES: usize = 100_000_000;

fn feed() -> Replica {
    let (ada, _) = Replica::new("ada", Workspace::new(), &[(SOURCE, IDS)]);
    ada.commit();
    ada
}

fn opened(r: &Replica) -> Vec<Value> {
    match r.read(&r.root(APP), "opened") {
        Value::List(ids) => ids,
        other => panic!("the feed's opened reads {other:?}"),
    }
}

fn ints(ids: &[i64]) -> Vec<Value> {
    ids.iter().copied().map(Value::Int).collect()
}

/// The list node of the window, and its key.
fn list(view: &ViewInstance) -> (String, UiNode) {
    let list = view
        .tree()
        .first_of_kind("ui.VirtualList")
        .expect("the window holds a virtual list")
        .clone();
    (list.key.clone(), list)
}

/// Opening moves an activity to the front of a short recent list; ids the source does not have
/// are refused.
#[test]
fn opening_an_activity_is_remembered() {
    let ada = feed();
    let root = Value::resource(&ada.root(APP));
    for id in [1, 2, 3, 4, 5, 6, 2] {
        ada.call(APP, "open_activity", vec![root.clone(), Value::Int(id)]);
    }
    assert_eq!(opened(&ada), ints(&[2, 6, 5, 4, 3]));

    let meta = ada.host.package(APP).expect("the app is loaded").meta;
    let open = crate::fixtures::action_id(&meta, "open_activity");
    for beyond in [i64::try_from(ACTIVITIES).unwrap(), -1] {
        let refused = ada.host.runtime().invoke_action(
            &crate::fixtures::person("ada"),
            (open.as_str(), vec![root.clone(), Value::Int(beyond)]),
        );
        assert!(
            !matches!(refused, Ok(InvokeOutcome::Done(_))),
            "activity {beyond} is none of the source's: {refused:?}"
        );
    }
    assert_eq!(
        opened(&ada),
        ints(&[2, 6, 5, 4, 3]),
        "a refused open changes nothing"
    );
}

/// Only the rows the host shows are built, keys are the activities' own numbers, rows differ in
/// what they hold, each row's button is its own control, and a chosen row stays chosen.
#[test]
fn the_window_builds_only_the_rows_it_shows() {
    let ada = feed();
    let mut view = ada.view(APP);
    view.poll_patches().unwrap();
    let (key, node) = list(&view);
    assert_eq!(node.props.get("name"), Some(&Value::text("Activities")));
    assert_eq!(node.props.get("multi_select"), Some(&Value::Bool(true)));
    assert_eq!(
        view.list_len(&key),
        Some(ACTIVITIES),
        "the list holds every activity of the source"
    );
    assert!(
        node.children.is_empty(),
        "a list nobody looked at yet built no row: {} children",
        node.children.len()
    );

    // The host shows the first screen and a little overscan.
    let shown = 24;
    for i in 0..shown {
        assert!(view.row(&key, i).unwrap().is_some(), "row {i} builds");
    }
    // And far down the source, as a jump to its end does.
    let far = ACTIVITIES - 3;
    let far_row = view
        .row(&key, far)
        .unwrap()
        .expect("the last screen builds")
        .clone();
    assert!(
        texts_of_row(&far_row).contains(&format!("Activity {far}")),
        "a row far down reads its own activity: {:?}",
        texts_of_row(&far_row)
    );
    let (_, node) = list(&view);
    assert_eq!(
        node.children.len(),
        shown + 1,
        "only the rows shown are built, not a hundred million"
    );
    assert!(
        view.row_key(&key, 3).is_some_and(|row| row.ends_with("/3")),
        "a row is keyed by its activity's number: {:?}",
        view.row_key(&key, 3)
    );

    // Rows hold what their activity says: every fifth row says more, and the list measures it.
    let first = view.row(&key, 0).unwrap().unwrap().clone();
    let second = view.row(&key, 1).unwrap().unwrap().clone();
    assert!(texts_of_row(&first).contains(&"Activity 0".to_owned()));
    assert!(
        texts_of_row(&first).len() > texts_of_row(&second).len(),
        "the rows differ in what they hold: {:?} / {:?}",
        texts_of_row(&first),
        texts_of_row(&second)
    );

    // A row's item is the value the list's selection names it by.
    let items: Vec<&UiNode> = nodes(&first)
        .into_iter()
        .filter(|n| n.kind == "ui.ListItem")
        .collect();
    assert_eq!(
        items.first().and_then(|item| item.props.get("value")),
        Some(&Value::text("0"))
    );

    // Choosing row 3 holds it chosen by its key, whatever rows are built.
    view.fire_with(
        &key,
        "selected_values",
        Some(&Value::List(vec![Value::text("3")])),
    )
    .unwrap();
    view.poll_patches().unwrap();
    let (_, node) = list(&view);
    assert_eq!(
        node.props.get("chosen_values"),
        Some(&Value::List(vec![Value::text("3")])),
        "the chosen row reads as chosen"
    );
    view.hide_rows(&key, 10..20);
    let (_, node) = list(&view);
    assert!(
        node.children.len() <= 10,
        "rows scrolled away are forgotten: {}",
        node.children.len()
    );
    assert_eq!(
        node.props.get("chosen_values"),
        Some(&Value::List(vec![Value::text("3")])),
        "a chosen row stays chosen when it scrolls away"
    );

    open_first_row(&ada, &mut view, &key);
}

/// The first row's own button opens its activity through the feed's action, the window follows,
/// the chosen row stays as it was, and the open is undoable.
fn open_first_row(ada: &Replica, view: &mut ViewInstance, key: &str) {
    // The row's own button opens its activity through the feed's action, and the window follows.
    let row = view.row(key, 0).unwrap().unwrap().clone();
    let open = nodes(&row)
        .into_iter()
        .find(|n| n.kind == "ui.Button" && n.props.get("label") == Some(&Value::text("Open")))
        .expect("the row has its own Open")
        .key
        .clone();
    view.press(&open).unwrap();
    assert_eq!(opened(ada), ints(&[0]));
    view.poll_patches().unwrap();
    assert!(
        texts(view).contains(&"Last opened: Activity 0".to_owned()),
        "the view follows the resource: {:?}",
        texts(view)
    );
    let (_, node) = list(view);
    assert_eq!(
        node.props.get("chosen_values"),
        Some(&Value::List(vec![Value::text("3")])),
        "pressing a row's button does not choose its row"
    );
    assert!(ada.undo_last(), "opening an activity is undoable");
    assert!(opened(ada).is_empty());
}

fn texts_of_row(row: &UiNode) -> Vec<String> {
    crate::fixtures::texts_of(row)
        .into_iter()
        .filter(|text| text != "Open")
        .collect()
}
