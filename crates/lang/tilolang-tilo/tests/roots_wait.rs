//! A root the store has not answered for is on its way: `make_roots` writes no root over one the
//! workspace may hold already, and makes it once the store answers.

use std::cell::Cell;
use std::rc::Rc;

use collab_types::store::wire::{Command, Reply};
use tilolang_runtime::Actor;
use tilolang_tilo::host::Host;
use tilolang_tilo::resources::ResourceStore;
use tilolang_tilo::runtime::ids::MemberId;

/// The app: one named root, a type that starts as nothing.
const APP: &str = "test.roots";
const SOURCE: &str = r#"app test.roots "Roots"

type Thing {
    name: Text
}

root thing: Thing

view thing(t: Thing) {
    text(t.name)
}

default view thing for Thing
"#;

/// A store whose first read of a root is held back, as a workspace's store answers a pass that
/// went on without its device: the read is pending, and the same read answers once it comes.
struct Held {
    inner: Rc<tilo_resource_store::LocalPort>,
    holds: Cell<u32>,
}

impl tilo_resource_store::Port for Held {
    fn command(&self, command: Command) -> Result<Reply, String> {
        if self.holds.get() > 0
            && matches!(&command, Command::Get { id, .. } if id.starts_with("root-"))
        {
            self.holds.set(self.holds.get().saturating_sub(1));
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

/// A host over the held store, running the app.
fn host(holds: u32) -> Host {
    let held = Held {
        inner: Rc::new(tilo_resource_store::LocalPort::in_memory()),
        holds: Cell::new(holds),
    };
    let store = ResourceStore::new(Rc::new(held) as Rc<dyn tilo_resource_store::Port>);
    let host = Host::open(store, Actor::from(MemberId::person("ada")), None, || None)
        .expect("a host over the held store");
    host.load_builtin(SOURCE, "")
        .expect("the app loads over the held store");
    host
}

/// The root's presence read is pending: the making says the answer is on its way and writes
/// nothing, and the same call makes the root once the answer comes.
#[test]
fn a_root_on_its_way_is_named_and_made_when_the_store_answers() {
    let host = host(1);
    let ty = host
        .package(APP)
        .expect("the app is loaded")
        .meta
        .named_roots
        .first()
        .expect("the app names a root")
        .ty
        .clone();
    let pending = tilolang_tilo::shell::make_roots(APP, &host)
        .expect_err("a root the store has not answered for is not made");
    assert!(
        tilolang_runtime::store::not_answered(&pending),
        "the refusal says the answer is on its way: {pending}"
    );
    assert!(
        !host.root_made(APP, &ty).unwrap_or(true),
        "the root is not the workspace's yet"
    );
    // The answer came: the root is made once, and holding it again is not a second making.
    assert!(
        tilolang_tilo::shell::make_roots(APP, &host).is_ok(),
        "the root is made once the store answers"
    );
    assert!(
        host.root_made(APP, &ty).expect("the store answers"),
        "the store holds the root the making wrote"
    );
}
