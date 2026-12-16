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
    /// Holds only the listings a filter of the view's own narrows, beyond what holds them: the
    /// store answers the collection whole and is slower with the narrowed listing.
    narrowed_only: bool,
    /// Whether a narrowed listing was asked of it.
    asked_narrowed: Cell<bool>,
}

impl tilo_resource_store::Port for Held {
    fn command(&self, command: Command) -> Result<Reply, String> {
        let filters = match &command {
            Command::Query(query) => Some(query.filters.len()),
            Command::Count { filters, .. } => Some(filters.len()),
            _ => None,
        };
        if self.holding.get() && filters.is_some_and(|filters| !self.narrowed_only || filters > 1) {
            self.asked_narrowed
                .set(self.asked_narrowed.get() || filters.is_some_and(|filters| filters > 1));
            return Ok(Reply::Pending);
        }
        self.inner.command(command)
    }

    crate::delegate_port_methods!(*inner);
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
        narrowed_only: false,
        asked_narrowed: Cell::new(false),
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
    // First show the empty collection. The next press should be able
    // to append without waiting on a second query for its last item.
    let empty = host.open_main(APP).expect("an empty board");
    assert!(
        shown(empty.tree())
            .iter()
            .any(|text| text == "Nothing here yet")
    );
    drop(empty);
    held.holding.set(true);
    let made = host
        .runtime()
        .apply_origin(
            "test",
            vec![OriginWrite::Insert {
                owner: root,
                field: items,
                ty: item.id,
                fields: Vec::new(),
            }],
            Some("2026-01-01T00:00:00Z".to_owned()),
        )
        .expect("the item is written")
        .into_iter()
        .flatten()
        .next()
        .expect("the insert names the item it made");
    held.holding.set(false);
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

/// The shell's app in small: a layout whose strips and places stand in collections, and a view
/// that offers its start cards only when no strip of the workspace shows a place, as the shell's
/// own does. Its screen names the layout over that view, as the shell's screen holds the view of
/// its strips beside its bar.
const SHELL_LIKE: &str = r#"app test.strips "Strips"

type Layout {
    title: Text
    strips: Collection<Strip>
    places: Collection<Place>
}

type Strip {
    key: Text
    workspace: Text
}

type Place {
    strip: Text
}

root layout: Layout

fn holds_nothing(a: Layout, workspace: Text) -> Bool {
    for s in a.strips.filter(s -> s.workspace == workspace) {
        if not a.places.filter(p -> p.strip == s.key).is_empty() {
            return false
        }
    }
    return true
}

view layout(a: Layout) {
    if holds_nothing(a, "w1") {
        text("Start something")
    } else {
        text("A window stands")
    }
}

view screen(a: Layout) {
    stack {
        text("Showing {a.title}")
        layout(a)
    }
}

default view screen for Layout
"#;

/// A host over a store that answers listings as on their way while it holds them (only the
/// narrowed ones, with `narrowed_only`), with [`SHELL_LIKE`] loaded and its workspace's strip
/// holding a place.
fn shell_like(narrowed_only: bool) -> (Rc<Held>, Host) {
    let held = Rc::new(Held {
        inner: Rc::new(tilo_resource_store::LocalPort::in_memory()),
        holding: Cell::new(false),
        narrowed_only,
        asked_narrowed: Cell::new(false),
    });
    let store = ResourceStore::new(Rc::clone(&held) as Rc<dyn tilo_resource_store::Port>);
    let host = Host::open(store, Actor::from(MemberId::person("ada")), None, || None)
        .expect("a host over the held store");
    host.load_builtin(SHELL_LIKE, "")
        .expect("the app loads over the held store");
    let package = host.package("test.strips").expect("the app is loaded");
    let ty = |name: &str| {
        package
            .meta
            .types
            .iter()
            .find(|ty| ty.name == name)
            .unwrap_or_else(|| panic!("the app declares {name}"))
            .clone()
    };
    let (layout, strip, place) = (ty("Layout"), ty("Strip"), ty("Place"));
    let field = |owner: &str, name: &str| {
        ty(owner)
            .fields
            .iter()
            .find(|field| field.name == name)
            .unwrap_or_else(|| panic!("{owner} holds {name}"))
            .id
            .clone()
    };
    let root = host
        .root_resource("test.strips", &layout.id)
        .expect("the layout is made");
    let text = |value: &str| Value::Text(value.to_owned());
    host.runtime()
        .apply_origin(
            "test",
            vec![
                OriginWrite::Insert {
                    owner: root.clone(),
                    field: field("Layout", "strips"),
                    ty: strip.id,
                    fields: vec![
                        (field("Strip", "key"), text("s1")),
                        (field("Strip", "workspace"), text("w1")),
                    ],
                },
                OriginWrite::Insert {
                    owner: root,
                    field: field("Layout", "places"),
                    ty: place.id,
                    fields: vec![(field("Place", "strip"), text("s1"))],
                },
            ],
            Some("2026-01-01T00:00:00Z".to_owned()),
        )
        .expect("the strip and its place are written");

    (held, host)
}

/// The workspace's strip holds a place, and the store has not answered the filtered listings the
/// view reads when it first runs: the view waits rather than offering the start cards of an empty
/// workspace, and shows the window once the store answers.
#[test]
fn a_filtered_listing_the_store_has_not_answered_waits_rather_than_reading_empty() {
    let (held, host) = shell_like(true);
    held.holding.set(true);
    let mut view = host
        .open_main("test.strips")
        .expect("the layout's view opens");
    let waiting = shown(view.tree());
    assert!(
        held.asked_narrowed.get(),
        "the view read a narrowed listing"
    );
    assert!(
        !waiting.iter().any(|text| text == "Start something"),
        "listings on their way are not an empty workspace: {waiting:?}"
    );

    // The store answered: the view that waited for it runs again and shows the window.
    held.holding.set(false);
    host.runtime().store_answered();
    view.poll_patches().expect("the view runs again");
    let answered = shown(view.tree());
    assert!(
        answered.iter().any(|text| text == "A window stands"),
        "the workspace's window shows once the store answers: {answered:?}"
    );
}

/// A view that shows the workspace's window and runs again while the store re-reads what it
/// reads (the shell after its own write came back as a move of its record) keeps showing the
/// window until the store answers: what the person sees, and a window bar they are carrying,
/// never flashes to the waiting state and back.
#[test]
fn a_view_that_showed_its_content_keeps_it_while_a_run_again_waits() {
    let (held, host) = shell_like(false);
    let mut view = host
        .open_main("test.strips")
        .expect("the layout's view opens");
    let drawn = view.tree().clone();
    assert!(
        shown(&drawn).iter().any(|text| text == "A window stands"),
        "the window shows: {:?}",
        shown(&drawn)
    );

    held.holding.set(true);
    host.store().moved();
    view.poll_patches().expect("the view runs again");
    assert_eq!(
        view.tree(),
        &drawn,
        "the window stands while the store re-reads the layout"
    );

    held.holding.set(false);
    host.runtime().store_answered();
    view.poll_patches()
        .expect("the view runs again once the store answers");
    assert!(
        shown(view.tree())
            .iter()
            .any(|text| text == "A window stands"),
        "the window shows after the store answers: {:?}",
        shown(view.tree())
    );
}

/// The screen runs again for a change of its own (the layout's new name) while the store re-reads
/// the listings the view of its strips reads: that view, which showed the window, keeps showing it
/// until the store answers, rather than the screen trading the window for the waiting state.
#[test]
fn a_call_that_showed_its_content_keeps_it_while_its_caller_runs_again() {
    let (store, host) = shell_like(false);
    let mut view = host
        .open_main("test.strips")
        .expect("the layout's view opens");
    assert!(
        shown(view.tree())
            .iter()
            .any(|text| text == "A window stands"),
        "the window shows: {:?}",
        shown(view.tree())
    );

    let package = host.package("test.strips").expect("the app is loaded");
    let layout = package
        .meta
        .types
        .iter()
        .find(|ty| ty.name == "Layout")
        .expect("the app declares its layout")
        .clone();
    let title = layout
        .fields
        .iter()
        .find(|field| field.name == "title")
        .expect("the layout has a name")
        .id
        .clone();
    let root = host
        .root_resource("test.strips", &layout.id)
        .expect("the layout is made");
    store.holding.set(true);
    host.runtime()
        .apply_origin(
            "test",
            vec![OriginWrite::Set {
                target: root,
                fields: vec![(title, Value::Text("Work".to_owned()))],
            }],
            Some("2026-01-01T00:00:02Z".to_owned()),
        )
        .expect("the layout's name is written");
    host.store().moved();
    view.poll_patches().expect("the screen runs again");
    let renamed = shown(view.tree());
    assert!(
        renamed.iter().any(|text| text == "Showing Work"),
        "the screen shows its new name: {renamed:?}"
    );
    assert!(
        renamed.iter().any(|text| text == "A window stands"),
        "the window stands while the store re-reads the layout: {renamed:?}"
    );

    store.holding.set(false);
    host.runtime().store_answered();
    view.poll_patches()
        .expect("the view runs again once the store answers");
    let answered = shown(view.tree());
    assert!(
        answered.iter().any(|text| text == "A window stands"),
        "the window shows after the store answers: {answered:?}"
    );
}
