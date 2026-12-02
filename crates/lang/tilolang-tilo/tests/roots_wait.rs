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

/// An app whose opening writes: each opening of the board's window notes one visit.
const OPENED: &str = "test.opened";
const OPENED_SOURCE: &str = r#"app test.opened "Opened"

type Board {
    visits: Collection<Visit>
}

type Visit {
    note: Text
}

root board: Board

view board(b: Board) {
    text("Board")
}

default view board for Board

/// Opening the board notes the visit.
opened action visit(b: Board) {
    b.visits.insert(Visit(note: "opened"))
}
"#;

/// The app as a window's platform loads it.
struct Loads(&'static str);

impl tilolang_tilo::instance::Platform for Loads {
    fn load(&self, host: &Host) -> u64 {
        host.load_builtin(self.0, "").expect("the app loads");
        0
    }

    fn phrase(&self, id: &str, _args: &[(String, String)]) -> String {
        id.to_owned()
    }

    fn now(&self) -> String {
        "2026-12-01T09:00:00Z".to_owned()
    }

    fn waker(&self) -> tilolang_tilo::background::Waker {
        std::sync::Arc::new(|| {})
    }
}

struct Alone;

impl tilolang_tilo::runtime::NameHost for Alone {
    fn name(&self, who: &Actor) -> Option<String> {
        Some(who.id().to_owned())
    }
}

/// A store that answers reads but has not answered a write yet, as a busy device's daemon
/// answers the making of a root a window opened in a new workspace: writes are pending until
/// `answering`. It keeps the ids of the visits written.
struct Silent {
    inner: tilo_resource_store::LocalPort,
    answering: Cell<bool>,
    items: std::cell::RefCell<std::collections::BTreeSet<String>>,
}

impl Silent {
    fn note(&self, command: &Command) {
        match command {
            Command::Batch(commands) => commands.iter().for_each(|command| self.note(command)),
            Command::Put { kind, id, .. } if kind.ends_with(".Visit") => {
                self.items.borrow_mut().insert(id.clone());
            }
            _ => {}
        }
    }
}

impl tilo_resource_store::Port for Silent {
    fn command(&self, command: Command) -> Result<Reply, String> {
        self.note(&command);
        if !self.answering.get() && command.writes() {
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
}

/// The trees the window was told to open at its root since the last call.
fn opened(far: &mut tilo_render_protocol::patch::local::End) -> Vec<String> {
    use tilo_render_protocol::patch::{Level, ToUi};
    crate::window_reads::told(far)
        .into_iter()
        .filter_map(|message| match message {
            ToUi::Open {
                level: Level::Root,
                tree,
                ..
            } => Some(format!("{tree:?}")),
            _ => None,
        })
        .collect()
}

/// Ada's window of `app` over a store that has answered no write yet, and its end.
fn silent_window(
    app: &str,
    source: &'static str,
) -> (
    tilolang_tilo::instance::Instance,
    tilo_render_protocol::patch::local::End,
    Rc<Silent>,
) {
    use tilolang_tilo::instance::{Config, Instance, Mode};

    let (app_end, far) = tilo_render_protocol::patch::local::pair();
    let held = Rc::new(Silent {
        inner: tilo_resource_store::LocalPort::in_memory(),
        answering: Cell::new(false),
        items: std::cell::RefCell::default(),
    });
    let store = ResourceStore::new(Rc::clone(&held) as Rc<dyn tilo_resource_store::Port>);
    let window = Instance::new(
        Config {
            app: app.to_owned(),
            me: "ada".into(),
            mode: Mode::Live,
            device: None,
            store,
            root: tilolang_tilo::host::RootView::default(),
            sink: Some(Box::new(tilolang_tilo::runtime::MemorySink::new())),
            link_home: None,
        },
        Rc::new(Loads(source)),
        Rc::new(Alone),
        Box::new(app_end),
    );
    (window, far, held)
}

/// A window whose root's making the store has not answered yet waits for the answer, and opens
/// on the root when it comes: a store slower than the window (a busy device's daemon) is never
/// "This app could not be opened."
#[test]
fn a_window_whose_root_is_on_its_way_opens_when_the_store_answers() {
    let (mut window, mut far, held) = silent_window(APP, SOURCE);
    window.sync();
    let waiting = opened(&mut far);
    assert!(
        waiting.is_empty(),
        "the window waits for its root, drawing nothing in its place: {waiting:?}"
    );
    assert_eq!(window.open_failed(), None, "nothing failed");
    // The store answers.
    held.answering.set(true);
    window.store_answered();
    window.sync();
    let shown = opened(&mut far);
    assert!(
        !shown.is_empty()
            && shown
                .iter()
                .all(|tree| !tree.contains("tilolang-open-failed")),
        "the window opens on its root once the store answers: {shown:?}"
    );
}

/// The window opened before the store answered runs its opening once, when it opens: the visit
/// is noted once, however many times the store answered.
#[test]
fn a_window_opened_before_the_store_answered_runs_its_opening_once() {
    let (mut window, mut far, held) = silent_window(OPENED, OPENED_SOURCE);
    window.sync();
    assert!(opened(&mut far).is_empty(), "the window waits for its root");
    held.answering.set(true);
    for _ in 0..3 {
        window.store_answered();
        window.sync();
    }
    assert!(
        !opened(&mut far).is_empty(),
        "the window opened on its board"
    );
    let visits = held.items.borrow().clone();
    assert_eq!(visits.len(), 1, "one visit is noted: {visits:?}");
}
