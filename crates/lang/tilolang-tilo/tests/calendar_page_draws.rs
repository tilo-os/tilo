//! A new event's page, and what a window shows of the event when it goes: an event nothing was
//! put in asks no origin and no history for its page, and the page a window shows of a deleted
//! event closes as the deletion reaches it.

use std::cell::RefCell;
use std::rc::Rc;

use tilo_render_protocol::patch::local::{End, pair};
use tilo_render_protocol::patch::{self, Level, ToUi, Transport as _};
use tilolang_runtime::value::{ResourceRef, Value};
use tilolang_runtime::{Actor, InvokeOutcome};
use tilolang_tilo::background::Waker;
use tilolang_tilo::host::{Host, RootView};
use tilolang_tilo::instance::{Config, Instance, Mode, Platform};
use tilolang_tilo::resources::ResourceStore;
use tilolang_tilo::runtime::ids::MemberId;

use crate::fixtures::{CALENDAR_SET, action_id};

const APP: &str = "so.tilo.calendar";

/// The calendar's store, keeping the name of every command it was asked: what the page's drawing
/// read of it.
struct Watched {
    inner: Rc<tilo_resource_store::LocalPort>,
    asked: Rc<RefCell<Vec<String>>>,
    /// Whether the store answers reads only when it gets to them: what a workspace's store under
    /// a load does, its answers on their way.
    stalled: Rc<std::cell::Cell<bool>>,
}

impl tilo_resource_store::Port for Watched {
    fn command(
        &self,
        command: collab_types::store::wire::Command,
    ) -> Result<collab_types::store::wire::Reply, String> {
        use collab_types::store::wire::Reply;
        self.asked.borrow_mut().push(format!("{command:?}"));
        if self.stalled.get() && !command.writes() {
            return Ok(Reply::Pending);
        }
        tilo_resource_store::Port::command(&*self.inner, command)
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

/// A device running Contacts, Mail and Calendar, as a workspace's laptop does.
struct Device;

impl Platform for Device {
    fn load(&self, host: &Host) -> u64 {
        for (source, ids) in CALENDAR_SET {
            crate::fixtures::load_source(host, source, ids);
        }
        0
    }

    fn phrase(&self, id: &str, _args: &[(String, String)]) -> String {
        id.to_owned()
    }

    fn now(&self) -> String {
        "2026-11-24T09:00:00Z".to_owned()
    }

    fn waker(&self) -> Waker {
        std::sync::Arc::new(|| {})
    }
}

/// What the store was asked, in the order it was asked.
type Asked = Rc<RefCell<Vec<String>>>;
/// Whether the store answers only as it gets to reads.
type Stalled = Rc<std::cell::Cell<bool>>;
/// Ada's window of the calendar: its instance, the far end it is sent to, what its store was
/// asked, and whether that store answers reads.
type Window = (Instance, End, Asked, Stalled);

/// Ada's window of the calendar, over a store that says what it was asked, and the far end the
/// window is sent to.
fn window() -> Window {
    let (app_end, far) = pair();
    let asked = Rc::new(RefCell::new(Vec::new()));
    let stalled = Rc::new(std::cell::Cell::new(false));
    let store = ResourceStore::new(Rc::new(Watched {
        inner: Rc::new(tilo_resource_store::LocalPort::in_memory()),
        asked: Rc::clone(&asked),
        stalled: Rc::clone(&stalled),
    }));
    let mut instance = Instance::new(
        Config {
            app: APP.to_owned(),
            me: "ada".into(),
            mode: Mode::Live,
            device: None,
            store,
            root: RootView::default(),
            sink: Some(Box::new(tilolang_tilo::runtime::MemorySink::new())),
            link_home: None,
        },
        Rc::new(Device),
        Rc::new(tilolang_tilo::names::Installed),
        Box::new(app_end),
    );
    instance.sync();
    (instance, far, asked, stalled)
}

/// What the window was sent since the last call.
fn sent(far: &mut End) -> Vec<ToUi> {
    let mut messages = Vec::new();
    while let Ok(Some(batch)) = far.recv() {
        messages.extend(patch::decode_batch::<ToUi>(&batch).expect("the window is sent batches"));
    }
    messages
}

/// The event a press of New event makes, as the host runs it.
fn make_an_event(instance: &Instance) -> (ResourceRef, tilolang_runtime::Meta) {
    let host = instance.host().expect("the window opened");
    let meta = host.package(APP).expect("the calendar").meta;
    let root = host.root_of(APP).expect("the calendar's root");
    let made = match host
        .runtime()
        .invoke_action(
            &Actor::from(MemberId::person("ada")),
            (
                action_id(&meta, "new_event").as_str(),
                vec![Value::resource(&root)],
            ),
        )
        .unwrap_or_else(|error| panic!("new_event: {error}"))
    {
        InvokeOutcome::Done(Value::Ref(made)) => ResourceRef::clone(&made.target),
        other => panic!("new_event makes an event: {other:?}"),
    };
    (made, meta)
}

/// Deleting the event a page shows closes the page: the list stands where it did, never a page
/// drawing what the store no longer holds.
#[test]
fn deleting_the_event_closes_its_page_in_one_update() {
    let (mut instance, mut far, _asked, _stalled) = window();
    let (made, meta) = make_an_event(&instance);
    instance.opens_what_it_made(tilolang_tilo::naming::resource_id(APP, &made.id_string()));
    instance.show_ran();
    instance.sync();
    let _ = opened_page(&mut far);

    let host = instance.host().expect("the window opened");
    let removed = host
        .runtime()
        .invoke_action(
            &Actor::from(MemberId::person("ada")),
            (
                action_id(&meta, "remove").as_str(),
                vec![Value::resource(&made)],
            ),
        )
        .unwrap_or_else(|error| panic!("remove: {error}"));
    assert!(
        matches!(removed, InvokeOutcome::Done(_)),
        "the event is deleted: {removed:?}"
    );
    // The change itself wakes the frame that follows: the removal arrives, and the page sees
    // its target is gone. No other frame is pumped to find it.
    instance.store_moved();
    instance.sync();
    let messages = sent(&mut far);
    assert!(
        messages
            .iter()
            .any(|message| matches!(message, ToUi::Close)),
        "the page of the event closes as it is deleted: {messages:?}"
    );
}

/// The tree the event's page was opened with, from the window the press opened it in.
fn opened_page(far: &mut End) -> patch::Node {
    sent(far)
        .iter()
        .find_map(|message| match message {
            ToUi::Open {
                level: Level::Detail,
                tree,
                ..
            } => Some(tree.clone()),
            _ => None,
        })
        .expect("the event's page opened")
}

/// The page of an event its collection no longer holds closes as that change arrives, as one
/// removed by another window does: the change's delta says what left, and the page closes on the
/// frame it wakes, with no read of the store made for it.
#[test]
fn a_member_removed_from_its_collection_closes_its_page() {
    let (mut instance, mut far, _asked, _stalled) = window();
    let (made, meta) = make_an_event(&instance);
    instance.opens_what_it_made(tilolang_tilo::naming::resource_id(APP, &made.id_string()));
    instance.show_ran();
    instance.sync();
    let _ = opened_page(&mut far);

    let host = instance.host().expect("the window opened");
    let removed = host
        .runtime()
        .invoke_action(
            &Actor::from(MemberId::person("ada")),
            (
                action_id(&meta, "remove").as_str(),
                vec![Value::resource(&made)],
            ),
        )
        .unwrap_or_else(|error| panic!("remove: {error}"));
    assert!(
        matches!(removed, InvokeOutcome::Done(_)),
        "removed: {removed:?}"
    );
    let id = made.id_string();
    let moved = collab_types::store::MovedRecord {
        record: tilo_resource_store::doc_of(&id).to_owned(),
        items: Some(vec![collab_types::store::MovedItem {
            id: id.clone(),
            kind: Some(format!("tl.{APP}.Event")),
        }]),
    };
    instance.records_moved(&[moved]);
    instance.sync();
    let messages = sent(&mut far);
    assert!(
        messages
            .iter()
            .any(|message| matches!(message, ToUi::Close)),
        "the page of the event closes as its collection's change names it: {messages:?}"
    );
}
