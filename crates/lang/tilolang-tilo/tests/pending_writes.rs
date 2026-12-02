//! A write the device has not answered is on its way: the origin it came from keeps what it made,
//! and the change is asked again unchanged when it is next flushed, so a slow device writes the
//! same item once.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use collab_types::store::wire::{Command, Reply};
use tilo_resource_store::Port as _;
use tilolang_runtime::Actor;
use tilolang_runtime::origin::OriginWrite;
use tilolang_runtime::value::Value;
use tilolang_tilo::host::Host;
use tilolang_tilo::resources::ResourceStore;
use tilolang_tilo::runtime::ids::MemberId;

/// The app: a board holding its items.
const APP: &str = "test.pending";
const SOURCE: &str = r#"app test.pending "Pending"

type Board {
    items: Collection<Item>
}

type Item {
    name: Text
}

root board: Board

view board(b: Board) {
    text("The board")
}

default view board for Board
"#;

/// A store whose first write it answers as on its way, after taking it: what a workspace's store
/// answers a pass that went on without its device, the write held at the daemon meanwhile.
struct Held {
    inner: Rc<tilo_resource_store::LocalPort>,
    holds: Cell<u32>,
}

impl tilo_resource_store::Port for Held {
    fn command(&self, command: Command) -> Result<Reply, String> {
        if command.writes() && self.holds.get() > 0 {
            self.holds.set(self.holds.get().saturating_sub(1));
            self.inner.command(command)?;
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

/// A store that takes no write until it is let go: each is answered as on its way and kept, and
/// what is read meanwhile is what the store held before them, as a device busy with other work
/// answers. Let go, it takes the kept writes in the order they were sent.
struct Queued {
    inner: Rc<tilo_resource_store::LocalPort>,
    kept: RefCell<Option<Vec<Command>>>,
}

impl Queued {
    fn hold(&self) {
        *self.kept.borrow_mut() = Some(Vec::new());
    }

    fn let_go(&self) {
        for command in self.kept.borrow_mut().take().unwrap_or_default() {
            self.inner
                .command(command)
                .expect("the store takes a kept write");
        }
    }
}

impl tilo_resource_store::Port for Queued {
    fn command(&self, command: Command) -> Result<Reply, String> {
        if command.writes()
            && let Some(kept) = self.kept.borrow_mut().as_mut()
        {
            kept.push(command);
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

/// A host over the held store, running the app, and the store the writes go to.
fn host() -> (Host, Rc<Held>) {
    let (host, held) = store_host();
    host.load_builtin(SOURCE, "")
        .expect("the app loads over the held store");
    (host, held)
}

/// A host over the held store, running no app yet.
fn store_host() -> (Host, Rc<Held>) {
    let held = Rc::new(Held {
        inner: Rc::new(tilo_resource_store::LocalPort::in_memory()),
        holds: Cell::new(0),
    });
    let store = ResourceStore::new(Rc::clone(&held) as Rc<dyn tilo_resource_store::Port>);
    let host = Host::open(store, Actor::from(MemberId::person("ada")), None, || None)
        .expect("a host over the held store");
    (host, held)
}

/// An insert whose answer was on its way names the item it made, and the change after it sends
/// that same item again rather than making a second one.
#[test]
fn a_write_the_device_has_not_answered_is_made_once() {
    let (host, held) = host();
    let package = host.package(APP).expect("the app is loaded");
    let board = package
        .meta
        .types
        .iter()
        .find(|ty| ty.name == "Board")
        .expect("the app declares its board");
    let item = package
        .meta
        .types
        .iter()
        .find(|ty| ty.name == "Item")
        .expect("the app declares its items");
    let items = board
        .fields
        .iter()
        .find(|field| field.name == "items")
        .expect("the board holds its items");
    let root = host
        .root_resource(APP, &board.id)
        .expect("the board is made");
    // From here the device takes every write and answers it when its own pass comes: the origin's
    // insert is on its way, as a slow workspace answers it.
    held.holds.set(1);
    let made = host
        .runtime()
        .apply_origin(
            "test",
            vec![OriginWrite::Insert {
                owner: root,
                field: items.id.clone(),
                ty: item.id.clone(),
                fields: Vec::new(),
            }],
            Some("2026-01-01T00:00:00Z".to_owned()),
        )
        .expect("a write on its way is not refused");
    let at = made
        .into_iter()
        .flatten()
        .next()
        .expect("the insert names the item it made");
    // The change after it flushes what the answer left to send again: the same item, by its id.
    host.runtime()
        .apply_origin(
            "test",
            vec![OriginWrite::Set {
                target: at,
                fields: vec![("name".to_owned(), Value::Text("Ada".to_owned()))],
            }],
            Some("2026-01-01T00:00:01Z".to_owned()),
        )
        .expect("the change after it is written");
    assert_eq!(
        host.store()
            .resources_of(&item.id)
            .expect("the items read")
            .len(),
        1,
        "the item the device was still taking is made once, never again as a second one"
    );
}

/// The shell's layout is written into its root while the device has not answered the root's
/// making: the root is named on its way, and what is written into it is written once the device
/// takes it, never refused for an answer still on its way.
#[test]
fn the_shells_layout_is_written_into_a_root_the_device_has_not_answered() {
    let (host, held) = store_host();
    let called = crate::shell_staged::Called::default();
    crate::shell_staged::load(&host, &called);
    let reading = tilolang_tilo::shell::LayoutReading {
        person: "ada".to_owned(),
        places: vec![tilo_desktop_model::reading::LayoutPlaceReading {
            key: "7".to_owned(),
            strip: "3".to_owned(),
            title: "Groceries".to_owned(),
            name: "Groceries".to_owned(),
            ..tilo_desktop_model::reading::LayoutPlaceReading::default()
        }],
        ..tilolang_tilo::shell::LayoutReading::default()
    };
    let waker: tilolang_tilo::background::Waker = std::sync::Arc::new(|| {});
    let cx = tilolang_tilo::origin::OriginCx {
        host: &host,
        app: crate::shell_staged::SHELL,
        waker: &waker,
        now: "2026-01-01T00:00:00Z".to_owned(),
    };
    let mut writer = tilolang_tilo::shell::LayoutWriter::default();
    // The device takes every write and answers it when its own pass comes: the root's making is
    // on its way.
    held.holds.set(u32::MAX);
    assert!(
        writer.write(&cx, &reading),
        "the layout is written into the root it names while the device has not answered"
    );
    // The device answered: the reading is written again, into the same root, and what it holds is
    // there once.
    held.holds.set(0);
    assert!(
        writer.write(&cx, &reading),
        "the layout is written once the device answers"
    );
    let package = host
        .package(crate::shell_staged::SHELL)
        .expect("the shell runs");
    let place = package
        .meta
        .types
        .iter()
        .find(|ty| ty.name == "LayoutPlace")
        .expect("the shell declares its places");
    assert_eq!(
        host.store()
            .resources_of(&place.id)
            .expect("the places read")
            .len(),
        1,
        "the place the layout names is written once, never again by its name"
    );
}

/// An origin writes into an item it made in a change the device has not taken yet: the item is
/// read from what was sent, never asked of a store that does not hold it yet, and once the device
/// takes both changes in order the item holds what the second wrote. This is a mail server's
/// conversation and the messages written into it on the next step, while the workspace is busy.
#[test]
fn a_change_writes_into_an_item_the_device_has_not_taken_yet() {
    let queued = Rc::new(Queued {
        inner: Rc::new(tilo_resource_store::LocalPort::in_memory()),
        kept: RefCell::new(None),
    });
    let store = ResourceStore::new(Rc::clone(&queued) as Rc<dyn tilo_resource_store::Port>);
    let host = Host::open(store, Actor::from(MemberId::person("ada")), None, || None)
        .expect("a host over the queued store");
    host.load_builtin(SOURCE, "")
        .expect("the app loads over the queued store");
    let package = host.package(APP).expect("the app is loaded");
    let ty = |name: &str| {
        package
            .meta
            .types
            .iter()
            .find(|ty| ty.name == name)
            .expect("the app declares the type")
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
    queued.hold();
    let at = host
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
        .expect("a write on its way is not refused")
        .into_iter()
        .flatten()
        .next()
        .expect("the insert names the item it made");
    host.runtime()
        .apply_origin(
            "test",
            vec![OriginWrite::Set {
                target: at,
                fields: vec![("name".to_owned(), Value::Text("Ada".to_owned()))],
            }],
            Some("2026-01-01T00:00:01Z".to_owned()),
        )
        .expect("the item made on the way is written into before the device took it");
    // The device takes both, in the order they were sent: the write into the item after the
    // item's making, which it would refuse the other way round.
    queued.let_go();
    let device = Host::open(
        ResourceStore::new(Rc::clone(&queued.inner) as Rc<dyn tilo_resource_store::Port>),
        Actor::from(MemberId::person("ada")),
        None,
        || None,
    )
    .expect("a host over what the device took");
    device
        .load_builtin(SOURCE, "")
        .expect("the app loads over what the device took");
    let items = device
        .package(APP)
        .expect("the app is loaded over what the device took")
        .meta
        .types
        .iter()
        .find(|ty| ty.name == "Item")
        .expect("the app declares its items")
        .id
        .clone();
    let held = device
        .store()
        .resources_of(&items)
        .expect("the items the device took read");
    assert_eq!(held.len(), 1, "the device holds the item once: {held:?}");
}
