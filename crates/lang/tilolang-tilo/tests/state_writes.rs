//! A view state written by a press lands and reads back on the next frame: a `List` a button
//! sets, and a `Bool` beside it.

use tilolang::IdsLock;
use tilolang_runtime::{Actor, ViewInstance};
use tilolang_tilo::host::Host;

/// A view whose buttons set a list state and a flag, and whose lines show both.
const APP: &str = r#"app test.s "S"

view a_state() {
  state folded: List<Text> = []
  state open: Bool = false
  stack {
    text("{folded.len()}")
    text(if open { "open" } else { "shut" })
    button("Fold", on: set(folded, ["x"])) as fold
    button("More", on: set(folded, folded + ["y"])) as more
    button("Flip", on: set(open, not open)) as flip
  }
}
"#;

/// The host running `APP`, and the id of its view.
fn open() -> (Host, ViewInstance, tilolang_runtime::Meta) {
    let host = Host::new(
        Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada")),
        || None,
    )
    .unwrap();
    let compiled = tilolang::compile_package(APP, &IdsLock::new(), &[])
        .unwrap_or_else(|diagnostics| panic!("{diagnostics:#?}"));
    host.load_compiled(&compiled).unwrap();
    let id = compiled
        .meta
        .views
        .iter()
        .find(|view| view.name == "a_state")
        .map(|view| view.id.clone())
        .expect("the view");
    let instance = host
        .runtime()
        .open_view(
            &Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada")),
            &id,
            Vec::new(),
        )
        .unwrap();
    (host, instance, compiled.meta)
}

/// The words the view shows, in order.
fn words(view: &ViewInstance) -> Vec<String> {
    crate::fixtures::text_words(view.tree())
}

/// A button's key, by the anchor it was written `as`.
fn key(meta: &tilolang_runtime::Meta, name: &str) -> String {
    meta.views
        .iter()
        .flat_map(|view| &view.anchors)
        .find(|anchor| anchor.name == name)
        .unwrap_or_else(|| panic!("the anchor `{name}`"))
        .id
        .clone()
}

#[test]
fn a_press_writes_a_list_state_and_a_flag_and_the_view_reads_them_back() {
    let (_host, mut view, meta) = open();
    assert_eq!(words(&view), vec!["0", "shut"], "{:#?}", view.tree());

    view.press(&key(&meta, "fold")).unwrap();
    view.poll_patches().unwrap();
    assert_eq!(
        words(&view),
        vec!["1", "shut"],
        "a press sets the list state: {:#?}",
        view.tree()
    );

    view.press(&key(&meta, "flip")).unwrap();
    view.poll_patches().unwrap();
    assert_eq!(words(&view), vec!["1", "open"], "the flag keeps its write");

    view.press(&key(&meta, "more")).unwrap();
    view.poll_patches().unwrap();
    assert_eq!(
        words(&view),
        vec!["2", "open"],
        "a list value built from the state keeps its write"
    );
}

/// A view whose disclosure row sets a list state when it is toggled.
const ROW: &str = r#"app test.r "R"

view a_row() {
  state folded: List<Text> = []
  stack {
    text("{folded.len()}")
    ui.DisclosureRow("Fieldwork") {
      on toggle: set(folded, ["Fieldwork"])
    } as row
  }
}
"#;

fn open_row() -> (Host, ViewInstance, tilolang_runtime::Meta) {
    let host = Host::new(
        Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada")),
        || None,
    )
    .unwrap();
    let compiled = tilolang::compile_package(ROW, &IdsLock::new(), &[])
        .unwrap_or_else(|diagnostics| panic!("{diagnostics:#?}"));
    host.load_compiled(&compiled).unwrap();
    let id = compiled
        .meta
        .views
        .iter()
        .find(|view| view.name == "a_row")
        .map(|view| view.id.clone())
        .expect("the view");
    let instance = host
        .runtime()
        .open_view(
            &Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada")),
            &id,
            Vec::new(),
        )
        .unwrap();
    (host, instance, compiled.meta)
}

#[test]
fn a_component_event_writes_a_list_state() {
    let (_host, mut view, meta) = open_row();
    assert_eq!(words(&view), vec!["0"], "{:#?}", view.tree());
    view.fire(&key(&meta, "row"), "toggle").unwrap();
    view.poll_patches().unwrap();
    assert_eq!(
        words(&view),
        vec!["1"],
        "a component's toggle sets the list state: {:#?}",
        view.tree()
    );
}

/// A view whose buttons each set the list state to the item they stand for.
const ITEMS: &str = r#"app test.i "I"

view a_items() {
  state folded: List<Text> = []
  stack {
    text("{folded.join(", ")}")
    for item in ["x", "y"] {
      button(item, on: set(folded, [item]))
    }
  }
}
"#;

fn open_items() -> (Host, ViewInstance, tilolang_runtime::Meta) {
    let host = Host::new(
        Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada")),
        || None,
    )
    .unwrap();
    let compiled = tilolang::compile_package(ITEMS, &IdsLock::new(), &[])
        .unwrap_or_else(|diagnostics| panic!("{diagnostics:#?}"));
    host.load_compiled(&compiled).unwrap();
    let id = compiled
        .meta
        .views
        .iter()
        .find(|view| view.name == "a_items")
        .map(|view| view.id.clone())
        .expect("the view");
    let instance = host
        .runtime()
        .open_view(
            &Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada")),
            &id,
            Vec::new(),
        )
        .unwrap();
    (host, instance, compiled.meta)
}

#[test]
fn a_buttons_action_keeps_the_loop_item_it_stands_for() {
    let (_host, mut view, _meta) = open_items();
    let keys: Vec<String> = view
        .tree()
        .children
        .iter()
        .flat_map(|child| child.children.clone())
        .filter_map(|node| (node.kind == "ui.Button").then_some(node.key))
        .collect();
    let y = keys.get(1).cloned().expect("the button for `y`");
    view.press(&y).unwrap();
    view.poll_patches().unwrap();
    assert_eq!(
        words(&view),
        vec!["y"],
        "the press sets the list to the item its button stands for: {:#?}",
        view.tree()
    );
}
