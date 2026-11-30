//! A collection the store has not answered yet is waiting, not empty: the view that lists it
//! draws its waiting state, never what it says of an empty collection, and lists the items once
//! the store answers.

use std::cell::Cell;
use std::rc::Rc;

use collab_types::store::wire::{Command, Reply};
use tilolang_runtime::Actor;
use tilolang_runtime::origin::OriginWrite;
use tilolang_runtime::value::Value;
use tilolang_tilo::host::Host;
use tilolang_tilo::resources::ResourceStore;
use tilolang_tilo::runtime::UiNode;
use tilolang_tilo::runtime::ids::MemberId;

/// The app: a board that lists its items, and says so when it holds none.
const APP: &str = "test.listing";
const SOURCE: &str = r#"app test.listing "Listing"

type Board {
    items: Collection<Item>
}

type Item {
    name: Text
}

root board: Board

view board(b: Board) {
    if b.items.is_empty() {
        text("Nothing here yet")
    } else {
        for i in b.items {
            text(i.name)
        }
    }
}

default view board for Board
"#;

/// A store that answers the pages of a listing as on their way while it holds them: what a
/// workspace's store answers a view's read it has not answered within the view's pass.
struct Held {
    inner: Rc<tilo_resource_store::LocalPort>,
    holding: Cell<bool>,
}

impl tilo_resource_store::Port for Held {
    fn command(&self, command: Command) -> Result<Reply, String> {
        if self.holding.get() && matches!(command, Command::Query(_)) {
            return Ok(Reply::Pending);
        }
        self.inner.command(command)
    }

    fn declare(&self, schema: tilo_resource_store::Schema) {
        self.inner.declare(schema);
    }

    fn set_record_reader(&self, reader: std::sync::Arc<dyn tilo_resource_store::RecordReader>) {
        self.inner.set_record_reader(reader);
    }

    fn held(&self, document: &str) -> Option<Vec<(String, String)>> {
        self.inner.held(document)
    }

    fn moved(&self) {
        self.inner.moved();
    }
}

/// Every text `node` and the nodes inside it show.
fn texts(node: &UiNode, out: &mut Vec<String>) {
    out.extend(node.props.values().filter_map(|value| match value {
        Value::Text(text) => Some(text.clone()),
        _ => None,
    }));
    for child in &node.children {
        texts(child, out);
    }
}

fn shown(node: &UiNode) -> Vec<String> {
    let mut out = Vec::new();
    texts(node, &mut out);
    out
}

/// The board holds an item, and the store has not answered its listing when the board's view
/// first runs: the view waits for it rather than saying the board is empty, and lists the item
/// once the store answers.
#[test]
fn a_listing_the_store_has_not_answered_waits_rather_than_reading_empty() {
    let held = Rc::new(Held {
        inner: Rc::new(tilo_resource_store::LocalPort::in_memory()),
        holding: Cell::new(false),
    });
    let store = ResourceStore::new(Rc::clone(&held) as Rc<dyn tilo_resource_store::Port>);
    let host = Host::open(store, Actor::from(MemberId::person("ada")), None, || None)
        .expect("a host over the held store");
    host.load_builtin(SOURCE, "")
        .expect("the app loads over the held store");
    let package = host.package(APP).expect("the app is loaded");
    let ty = |name: &str| {
        package
            .meta
            .types
            .iter()
            .find(|ty| ty.name == name)
            .unwrap_or_else(|| panic!("the app declares {name}"))
            .clone()
    };
    let (board, item) = (ty("Board"), ty("Item"));
    let items = board
        .fields
        .iter()
        .find(|field| field.name == "items")
        .expect("the board holds its items")
        .id
        .clone();
    let root = host
        .root_resource(APP, &board.id)
        .expect("the board is made");
    let made = host
        .runtime()
        .apply_origin(
            "test",
            vec![OriginWrite::Insert {
                owner: root,
                field: items,
                ty: item.id.clone(),
                fields: Vec::new(),
            }],
            Some("2026-01-01T00:00:00Z".to_owned()),
        )
        .expect("the item is written")
        .into_iter()
        .flatten()
        .next()
        .expect("the insert names the item it made");
    host.runtime()
        .apply_origin(
            "test",
            vec![OriginWrite::Set {
                target: made,
                fields: vec![("name".to_owned(), Value::Text("Milk".to_owned()))],
            }],
            Some("2026-01-01T00:00:01Z".to_owned()),
        )
        .expect("the item's name is written");

    held.holding.set(true);
    let mut view = host.open_main(APP).expect("the board's view opens");
    let waiting = shown(view.tree());
    assert!(
        !waiting.iter().any(|text| text == "Nothing here yet"),
        "a listing on its way is not an empty board: {waiting:?}"
    );
    assert!(
        !waiting.iter().any(|text| text == "Milk"),
        "nothing is listed before the store answers: {waiting:?}"
    );

    // The store answered: the view that waited for it runs again and lists the item.
    held.holding.set(false);
    host.runtime().store_answered();
    view.poll_patches().expect("the view runs again");
    let answered = shown(view.tree());
    assert!(
        answered.iter().any(|text| text == "Milk"),
        "the board lists its item once the store answers: {answered:?}"
    );
}
