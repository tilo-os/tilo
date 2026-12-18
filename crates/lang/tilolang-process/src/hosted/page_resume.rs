//! Drive the shipped Browser over the broker's store and the actual patch wire.
//! Only the window's synchronous engine answers are played here.

use std::collections::VecDeque;

use super::*;
use crate::testing::{Broker, Bus, Sent};
use collab_types::store::wire::{Command, Reply};
use collaboration::{CollaborationManager, RouteSpec};
use tilo_render_protocol::patch::{self, ToApp};
use tilolang_tilo::meta::MetaExt as _;

const ADDRESS: &str = "https://example.test/reading?topic=local#next";
const HISTORY: &[u8] = br#"{
    "ok":true,"muted":true,"zoom":1.25,
    "back":[{"id":7,"url":"https://example.test/earlier","title":"Earlier"}],
    "forward":[{"id":9,"url":"https://example.test/later","title":"Later"}]
}"#;

#[derive(Clone, Default)]
struct Window {
    input: Rc<RefCell<VecDeque<Vec<u8>>>>,
    sent: Sent,
    item: Rc<RefCell<Option<String>>>,
    root: Rc<RefCell<Option<(String, patch::Node)>>>,
    root_opens: Rc<Cell<usize>>,
    patches: Rc<Cell<usize>>,
    opened: Rc<Cell<u32>>,
    proposed: Rc<RefCell<Option<String>>>,
    probes: Rc<Cell<u32>>,
}

impl Window {
    fn tell(&self, message: ToApp) {
        self.input
            .borrow_mut()
            .push_back(patch::encode_batch(&[message]).unwrap());
    }
    fn display(&self, message: ToUi) {
        match message {
            ToUi::ResumePage { item, invoker } => {
                assert!(self.item.borrow().is_none());
                assert!(self.root.borrow().is_none());
                assert!(self.proposed.replace(Some(item)).is_none());
                assert!(invoker.local_owner);
                assert_eq!(
                    invoker.actor,
                    tilo_actions::Actor::Member(MemberId::person("ada"))
                );
                assert_eq!(invoker.access, patch::PageAccess::Operate);
                assert!(invoker.device.is_none());
            }
            ToUi::Open {
                level: patch::Level::Root,
                target,
                tree,
                capture_protected,
                ..
            } => {
                assert!(!capture_protected);
                self.root_opens.set(self.root_opens.get().saturating_add(1));
                *self.root.borrow_mut() = Some((target.id, tree));
            }
            ToUi::Patch {
                level: patch::Level::Root,
                patches,
            } => {
                self.patches.set(self.patches.get().saturating_add(1));
                let mut root = self.root.borrow_mut();
                let (_, tree) = root.as_mut().expect("an open before a patch");
                for change in patches {
                    change.apply(tree).unwrap();
                }
            }
            ToUi::PageFor {
                request_id,
                invoker,
                request,
            } => {
                self.probes.set(self.probes.get().saturating_add(1));
                let asked = serde_json::from_slice::<Json>(&request).unwrap();
                if asked["op"] == "sign_ins" {
                    assert!(invoker.local_owner);
                    assert_eq!(invoker.actor.person_id(), Some("ada"));
                    assert_eq!(invoker.access, patch::PageAccess::Operate);
                    self.opened.set(self.opened.get().saturating_add(1));
                }
                self.tell(ToApp::PageAnswer {
                    request_id,
                    answer: if asked["op"] == "asks" && self.proposed.borrow().is_none() {
                        HISTORY.to_vec()
                    } else {
                        br#"{"ok":true}"#.to_vec()
                    },
                });
            }
            ToUi::Page { .. } => self.probes.set(self.probes.get().saturating_add(1)),
            ToUi::PageItem { item, beside } => {
                assert!(!beside);
                assert!(self.item.replace(Some(item)).is_none());
            }
            _ => {}
        }
    }
}

impl Transport for Window {
    fn send(&mut self, batch: Vec<u8>) -> Result<(), WireError> {
        for message in patch::decode_batch::<ToUi>(&batch)? {
            self.display(message);
        }
        Ok(())
    }

    fn recv(&mut self) -> Result<Option<Vec<u8>>, WireError> {
        Ok(self.input.borrow_mut().pop_front())
    }
}

fn hello(route: &RouteSpec, person: &str) -> CollabRequest {
    CollabRequest::Hello {
        app_id: route.app_id.clone(),
        cluster_id: route.cluster_id,
        record: None,
        resource_type: None,
        handle: Some(person.into()),
    }
}

fn browser(
    bus: &Rc<Bus>,
    bundle: &Arc<Bundle>,
    route: &RouteSpec,
    person: &str,
) -> (Hosted, Window) {
    browser_instance(bus, bundle, route, person, 1)
}

fn browser_instance(
    bus: &Rc<Bus>,
    bundle: &Arc<Bundle>,
    route: &RouteSpec,
    person: &str,
    instance: u64,
) -> (Hosted, Window) {
    with_store(bus, bundle, route, person, instance, |port| Rc::new(port))
}

fn with_store(
    bus: &Rc<Bus>,
    bundle: &Arc<Bundle>,
    route: &RouteSpec,
    person: &str,
    instance: u64,
    store_port: impl FnOnce(crate::connection::CallPort) -> Rc<dyn tilo_resource_store::Port>,
) -> (Hosted, Window) {
    let broker = Broker::on(bus, route.clone(), person);
    let spec = Spec::new(
        &route.app_id,
        route.cluster_id.to_string(),
        instance,
        person,
    );
    let spec = broker.launched(spec, bundle);
    let window = Window {
        sent: broker.sent(),
        ..Window::default()
    };
    let mut manager = CollaborationManager::with_peer_transport(broker);
    assert!(manager.send(hello(route, person)));
    let early = manager.poll();
    let connection = Connection::new(manager).unwrap();
    let store = ResourceStore::new(store_port(connection.port(None)));
    let mut hosted = Hosted::new(
        spec,
        connection,
        (store, memory_content()),
        Arc::clone(bundle),
        &Kept::default(),
        Box::new(window.clone()),
        (&Rc::new(Phrases::new("en-US")), &Formats::default()),
        Arc::new(|| {}),
    );
    hosted.arrived_early(early);
    (hosted, window)
}

fn show(hosted: &mut Hosted, window: &Window) -> String {
    let item = show_page(hosted, window);
    assert_history(hosted, &item);
    item
}

fn show_page(hosted: &mut Hosted, window: &Window) -> String {
    let resuming = hosted.instance().resuming_page();
    hosted.offer();
    for _ in 0..32 {
        hosted.turn();
        if let Some(item) = window.item.borrow().clone() {
            if resuming {
                assert_eq!(window.proposed.borrow().as_ref(), Some(&item));
                assert_eq!(window.probes.get(), 0);
            } else {
                assert_eq!(window.opened.get(), 1);
            }
            let root = window.root.borrow();
            let (target, tree) = root.as_ref().unwrap();
            assert_eq!(item.split_once('/').unwrap().0, target.as_str());
            let pages = tree.of_kind("ui.WebView");
            let [page] = pages.as_slice() else {
                panic!("the window must have one main WebView");
            };
            assert_eq!(
                page.props.get("continuable"),
                Some(&patch::Value::Bool(true))
            );
            assert!(matches!(
                page.props.get("surface"),
                None | Some(patch::Value::Opt(None))
            ));
            let uri = match &page.props["uri"] {
                patch::Value::Opt(Some(value)) => value.as_ref(),
                value => value,
            };
            assert_eq!(uri, &patch::Value::text(ADDRESS));
            assert_address_field(tree, ADDRESS);
            return item;
        }
    }
    panic!(
        "Browser did not bind a page: {:?}",
        hosted.instance().refused()
    );
}

fn page_field(hosted: &Hosted, item: &str, name: &str) -> Value {
    let ty = tilolang_tilo::meta::window_page(&hosted.bundle().meta).unwrap();
    let target = tilolang_tilo::runtime::ResourceRef::parse_id(item, ty.id.clone()).unwrap();
    hosted
        .instance()
        .host()
        .unwrap()
        .runtime()
        .read(&target, name)
        .unwrap()
}

fn assert_history(hosted: &Hosted, item: &str) {
    assert_eq!(page_field(hosted, item, "muted"), Value::Bool(true));
    assert_eq!(page_field(hosted, item, "zoom_level"), Value::Float(1.25));
    for (name, id) in [("back", 7), ("forward", 9)] {
        let Value::List(rows) = page_field(hosted, item, name) else {
            panic!("no history collection");
        };
        let [Value::Ref(entry)] = rows.as_slice() else {
            panic!("history changed during reconnection");
        };
        let host = hosted.instance().host().unwrap();
        assert_eq!(
            host.runtime().read(&entry.target, "entry").unwrap(),
            Value::Int(id)
        );
    }
}

fn acknowledge_and_pause(window: &Window, item: &str) {
    window.tell(ToApp::PageResumed { item: item.into() });
    window.tell(ToApp::Invoke {
        address: ActionAddress::new(
            tilolang_tilo::naming::resource_id(tilo_app_id::apps::BROWSER, item),
            "toggle_pause",
        ),
        argument: None,
        by: InvokedBy::Pressed(1),
    });
}

fn changed_address(
    first: &Hosted,
    bus: &Rc<Bus>,
    bundle: &Arc<Bundle>,
    route: &RouteSpec,
    item: &str,
) {
    let (mut pending, window) = browser(bus, bundle, route, "ada");
    pending.resume_page(item.to_owned()).unwrap();
    assert_eq!(show(&mut pending, &window), item);
    let host = first.instance().host().unwrap();
    let action = bundle
        .meta
        .actions
        .iter()
        .find(|a| a.name == "went_to")
        .unwrap();
    let page = tilolang_tilo::meta::window_page(&bundle.meta).unwrap();
    let target = tilolang_tilo::runtime::ResourceRef::parse_id(item, page.id.clone()).unwrap();
    let navigate = |url: &str| {
        let args = vec![Value::resource(&target), Value::Text(url.into())];
        assert!(matches!(
            host.runtime()
                .invoke_action(host.viewer(), (action.id.as_str(), args)),
            Ok(InvokeOutcome::Done(_))
        ));
        assert_eq!(page_field(first, item, "url"), Value::Text(url.into()));
    };
    navigate("https://example.test/changed");
    window.tell(ToApp::PageResumed { item: item.into() });
    pending.turn();
    assert!(pending.instance().refused().is_some());
    assert!(pending.published().is_empty());
    assert_eq!(window.probes.get(), 0);
    pending.window_closed();
    navigate(ADDRESS);
}

fn refused(mut hosted: Hosted, window: &Window, item: &str) {
    hosted.resume_page(item.to_owned()).unwrap();
    hosted.offer();
    for _ in 0..32 {
        if hosted.instance().refused().is_some() {
            break;
        }
        hosted.turn();
    }
    assert!(hosted.instance().refused().is_some());
    assert!(hosted.published().is_empty());
    assert_eq!(window.probes.get(), 0);
    assert!(window.proposed.borrow().is_none());
    hosted.window_closed();
}

fn lose_page_connection(first: Hosted, bundle: &Arc<Bundle>) {
    let mut process = crate::TilolangProcess::new(Arc::new(|| {}));
    let other = RouteSpec::app(bundle.meta.app.clone(), uuid::Uuid::new_v4());
    let (healthy, _window) = browser_instance(&Rc::default(), bundle, &other, "ada", 2);
    let (old, retained) = runtime_portal::packet::pair().unwrap();
    let (live, other_window) = runtime_portal::packet::pair().unwrap();
    *first.connection().manager() = CollaborationManager::disabled();
    process.add(first, Some(old));
    process.add(healthy, Some(live));
    assert!(!crate::window_closed(&retained));
    process.turn();
    assert_eq!(process.take_ended(), [1]);
    assert!(crate::window_closed(&retained));
    assert!(!crate::window_closed(&other_window));
    assert_eq!(process.instances().next().unwrap().spec().instance, 2);
}

fn shipped_browser() -> Arc<Bundle> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../apps/tl/browser");
    Arc::new(
        tilolang_tilo::bundle::compiled(&path, &[])
            .unwrap()
            .pop()
            .unwrap(),
    )
}

/// A real page root that needs a listing before it can draw even the
/// unselected state. The first render can therefore lose the dependency
/// on the kept selection when the runtime replaces it with a skeleton.
fn listing_reader() -> Arc<Bundle> {
    let source = r#"app test.listingreader "Reader" (
    engine: "tilo-runtime/2026.10.23-chromium",
    document: library.pages,
)
type Library { pages: Collection<Page> }
type Page (title: url, readers: author here) {
    url: Text
    openings: Int merge counter
    paused: Bool = false
}
root library: Library
default view page_window for Library
default view page_view for Page

primary action new_page(b: Library) -> Page {
    b.pages.insert(Page(url: "https://example.test/reading?topic=local#next"))
}
opened action opened_page(p: Page) {
    p.openings += 1
}
action pause(p: Page) {
    p.paused = true
}
view page_window(b: Library) {
    state active: Option<Page> = .none kept
    on show(item: Page): set(active, .some(item))
    if b.pages.is_empty() {
        ui.Text("No pages")
    } else if let p = active {
        show(p)
    } else {
        ui.Text("Select a page")
    }
}
view page_view(p: Page) {
    ui.WebView(title: p.url, uri: p.url, continuable: true) {}
}
"#;
    let compiled = tilolang::compile_package(source, &tilolang::IdsLock::default(), &[]).unwrap();
    Arc::new(Bundle::new(&compiled, []))
}

#[derive(Default)]
struct Listing {
    delayed: Cell<usize>,
    released: Cell<bool>,
}

struct WaitingPort {
    inner: crate::connection::CallPort,
    listing: Rc<Listing>,
}

impl tilo_resource_store::Port for WaitingPort {
    fn observe_rich(&self) -> bool {
        true
    }

    fn command(&self, command: Command) -> Result<Reply, String> {
        if !self.listing.released.get()
            && tilolang_runtime::store::in_render()
            && matches!(&command, Command::Count { .. } | Command::Query(_))
        {
            self.listing
                .delayed
                .set(self.listing.delayed.get().saturating_add(1));
            return Ok(Reply::Pending);
        }
        tilo_resource_store::Port::command(&self.inner, command)
    }
}

#[test]
fn a_delayed_root_read_sends_one_complete_recovery_offer_after_the_store_answers() {
    let bundle = listing_reader();
    let route = RouteSpec::app(bundle.meta.app.clone(), uuid::Uuid::new_v4());
    let bus = Rc::new(Bus::default());
    let (mut first, old) = browser(&bus, &bundle, &route, "ada");
    first.offer();
    for _ in 0..8 {
        first.turn();
    }
    let item = old
        .item
        .borrow()
        .clone()
        .expect("the original window opened");
    assert_eq!(page_field(&first, &item, "openings"), Value::Int(1));
    drop(first);

    let listing = Rc::new(Listing::default());
    let (mut replacement, window) = with_store(&bus, &bundle, &route, "ada", 1, |inner| {
        Rc::new(WaitingPort {
            inner,
            listing: Rc::clone(&listing),
        })
    });
    let written = bus.workspace().written().len();
    replacement.resume_page(item.clone()).unwrap();
    replacement.offer();
    for _ in 0..8 {
        replacement.turn();
        if listing.delayed.get() > 0 {
            break;
        }
    }
    let reads = listing.delayed.get();
    assert!(reads > 0, "the first view actually waited on the store");
    window.tell(ToApp::Invoke {
        address: ActionAddress::new(
            tilolang_tilo::naming::resource_id(&route.app_id, &item),
            "pause",
        ),
        argument: None,
        by: InvokedBy::Pressed(1),
    });
    replacement.turn();
    replacement.turn();
    assert_eq!(
        listing.delayed.get(),
        reads,
        "idle turns must not poll the waiting listing"
    );
    assert!(replacement.instance().resuming_page());
    assert!(replacement.instance().refused().is_none());
    assert!(replacement.published().is_empty());
    assert!(!replacement.takes_invocations());
    assert!(window.proposed.borrow().is_none());
    assert!(window.item.borrow().is_none());
    assert!(window.root.borrow().is_none());
    assert_eq!(window.probes.get(), 0);

    listing.released.set(true);
    replacement.instance.store_answered();
    replacement.turn();
    assert_eq!(window.proposed.borrow().as_ref(), Some(&item));
    assert_eq!(window.item.borrow().as_ref(), Some(&item));
    assert_eq!(window.root_opens.get(), 1);
    assert_eq!(window.patches.get(), 0);
    {
        let root = window.root.borrow();
        let (_, tree) = root.as_ref().unwrap();
        let pages = tree.of_kind("ui.WebView");
        let [page] = pages.as_slice() else {
            panic!("the first frame must show the recovered document");
        };
        let uri = match &page.props["uri"] {
            patch::Value::Opt(Some(value)) => value.as_ref(),
            value => value,
        };
        assert_eq!(uri, &patch::Value::text(ADDRESS));
        assert!(tree.first_of_kind("ui.Skeleton").is_none());
    }
    replacement.turn();
    assert_eq!(window.root_opens.get(), 1);
    assert_eq!(window.patches.get(), 0);
    assert!(replacement.published().is_empty());
    assert_eq!(bus.workspace().written().len(), written);
    window.tell(ToApp::PageResumed { item: item.clone() });
    replacement.turn();
    replacement.turn();
    assert!(replacement.takes_invocations());
    assert!(!replacement.published().is_empty());
    assert_eq!(page_field(&replacement, &item, "openings"), Value::Int(1));
    assert_eq!(
        page_field(&replacement, &item, "paused"),
        Value::Bool(false)
    );
    assert_eq!(window.probes.get(), 0);
}

/// Recovery can carry a local draft only when one editable address identifies
/// the same committed URL, including its path, query and fragment.
fn assert_address_field(tree: &patch::Node, committed: &str) {
    let inputs = tree.of_kind("ui.TextInput");
    let [address] = inputs.as_slice() else {
        panic!("one address field belongs to the page");
    };
    assert!(
        address
            .binding
            .as_ref()
            .is_some_and(|binding| binding.field.is_none())
    );
    assert_eq!(
        address.props.get("web_address"),
        Some(&patch::Value::text(committed))
    );
    assert!(address.events.contains_key("submit"));
}

fn blank_address(hosted: &Hosted, window: &Window) -> String {
    let item = window.item.borrow().clone().expect("a fresh page is bound");
    assert_eq!(window.opened.get(), 1);
    assert!(window.proposed.borrow().is_none());
    assert_eq!(page_field(hosted, &item, "url"), Value::Text(String::new()));
    let root = window.root.borrow();
    let (_, tree) = root.as_ref().unwrap();
    assert!(tree.first_of_kind("ui.WebView").is_none());
    assert_address_field(tree, "");
    item
}

/// Opening the app itself asks for a new document even while a different
/// window awaits recovery. Opening beside a tab explicitly names its page
/// and may inherit only that engine's verified profile.
#[test]
fn a_blank_browser_launch_needs_no_press_and_a_related_tab_waits_for_a_live_source() {
    let bundle = shipped_browser();
    let route = RouteSpec::app(bundle.meta.app.clone(), uuid::Uuid::new_v4());
    let bus = Rc::new(Bus::default());
    let (mut original, window) = browser(&bus, &bundle, &route, "ada");
    original.open_link(ADDRESS.into());
    let source = show(&mut original, &window);
    drop(original);

    let mut process = crate::TilolangProcess::new(Arc::new(|| {}));
    let (mut pending, retained) = browser(&bus, &bundle, &route, "ada");
    pending.resume_page(source.clone()).unwrap();
    assert_eq!(show(&mut pending, &retained), source);
    let (watch, _peer) = runtime_portal::packet::pair().unwrap();
    process.add(pending, Some(watch));

    let reveal = tilolang_tilo::naming::resource_id(&route.app_id, &source);
    let (mut early, denied) = browser_instance(&bus, &bundle, &route, "ada", 2);
    early.reveal(reveal.clone());
    early.offer();
    process.add(early, None);
    let (mut plain, fresh) = browser_instance(&bus, &bundle, &route, "ada", 3);
    plain.offer();
    process.add(plain, None);
    for _ in 0..8 {
        process.turn();
    }
    assert!(denied.item.borrow().is_none());
    assert_eq!(denied.probes.get(), 0);
    assert_eq!(retained.probes.get(), 0);
    let ordinary = blank_address(
        process
            .instances()
            .find(|h| h.spec().instance == 3)
            .unwrap(),
        &fresh,
    );
    assert_ne!(source, ordinary);

    retained.tell(ToApp::PageResumed {
        item: source.clone(),
    });
    process.turn();
    process.turn();
    let (mut sibling, adjacent) = browser_instance(&bus, &bundle, &route, "ada", 4);
    sibling.reveal(reveal);
    sibling.offer();
    process.add(sibling, None);
    for _ in 0..8 {
        process.turn();
    }
    let related = blank_address(
        process
            .instances()
            .find(|h| h.spec().instance == 4)
            .unwrap(),
        &adjacent,
    );
    assert_ne!(related, source);
    assert_ne!(related, ordinary);
    assert!(denied.item.borrow().is_none());
    assert_eq!(retained.probes.get(), 0);
}

/// A new daemon has a fresh in-memory store. The window's item alone is
/// insufficient. A device-admitted copy of the original record must be
/// visible to the correct local reader before the host can bind that item.
#[test]
fn a_replacement_store_must_admit_the_same_local_page_before_its_window_can_bind() {
    use collab_types::Stamp;
    use collab_types::store::Resource;
    use tilo_actions::Actor;

    let bundle = shipped_browser();
    let route = RouteSpec::app(bundle.meta.app.clone(), uuid::Uuid::new_v4());
    let kind = bundle.meta.kind_of("Page");
    let original = Rc::new(Bus::default());
    let (mut first, window) = browser(&original, &bundle, &route, "ada");
    first.open_link(ADDRESS.into());
    let item = show(&mut first, &window);
    let read = Command::Get {
        kind: kind.clone(),
        id: item.clone(),
    };
    let Reply::Resource(Some(mut page)) =
        original.workspace().command(read.clone(), "ada").unwrap()
    else {
        panic!("the original store holds its person's page");
    };
    drop(first);
    drop(window);
    drop(original);

    let fresh = Rc::new(Bus::default());
    // The shared library exists again but its window-local item is gone.
    let (mut library, _) = browser(&fresh, &bundle, &route, "ada");
    library.offer();
    drop(library);
    let (missing, window) = browser(&fresh, &bundle, &route, "ada");
    refused(missing, &window, &item);
    assert!(matches!(
        fresh.workspace().command(read.clone(), "ada"),
        Ok(Reply::Resource(None))
    ));

    // Exercise the binding against the device's stored row using only the
    // ordinary profile and display fields, with no action or engine replay.
    page.fields.retain(|field, _| {
        matches!(
            field.as_str(),
            "private_window"
                | "visitor"
                | "paused"
                | "account"
                | "url"
                | "title"
                | "muted"
                | "zoom_level"
        )
    });
    let put = Command::Put {
        kind,
        id: item.clone(),
        resource: Resource {
            parent: page.parent,
            order: page.order,
            fields: page.fields,
            ..Resource::default()
        },
        stamp: Stamp {
            verb: tilolang_tilo::action::OPENED_ACTION.into(),
            invoker: Stamp::by(&Actor::App(bundle.meta.app.as_str().into())),
            acted_for: Some("ada".into()),
            invocation: uuid::Uuid::new_v4().to_string(),
            ..Stamp::default()
        },
    };
    assert!(matches!(
        fresh.workspace().command(put, "ada").unwrap(),
        Reply::Written
    ));
    assert!(matches!(
        fresh.workspace().command(read.clone(), "grace"),
        Ok(Reply::Resource(None))
    ));
    let written = fresh.workspace().written().len();
    let (other, window) = browser(&fresh, &bundle, &route, "grace");
    refused(other, &window, &item);
    let (mut restored, window) = browser(&fresh, &bundle, &route, "ada");
    restored.resume_page(item.clone()).unwrap();
    assert_eq!(show_page(&mut restored, &window), item);
    assert_eq!(page_field(&restored, &item, "muted"), Value::Bool(true));
    assert_eq!(
        page_field(&restored, &item, "zoom_level"),
        Value::Float(1.25)
    );
    assert_eq!(fresh.workspace().written().len(), written);
    window.tell(ToApp::PageResumed { item });
    restored.turn();
    restored.turn();
    assert!(restored.takes_invocations());
    assert_eq!(window.probes.get(), 0);
    restored.window_closed();
    assert!(matches!(
        fresh.workspace().command(read, "ada"),
        Ok(Reply::Resource(None))
    ));
}

#[test]
fn only_the_confirmed_window_can_publish_and_close_the_retained_browser_page() {
    let bundle = shipped_browser();
    let route = RouteSpec::app(bundle.meta.app.clone(), uuid::Uuid::new_v4());
    let bus = Rc::new(Bus::default());
    let count = || {
        let command = Command::Count {
            kind: bundle.meta.kind_of("Page"),
            filters: vec![],
        };
        let Reply::Count(count) = bus.workspace().command(command, "ada").unwrap() else {
            panic!("the store did not count pages");
        };
        count
    };
    let (mut first, window) = browser(&bus, &bundle, &route, "ada");
    first.open_link(ADDRESS.into());
    let item = show(&mut first, &window);
    changed_address(&first, &bus, &bundle, &route, &item);
    lose_page_connection(first, &bundle);
    assert_eq!(count(), 1);
    let written = bus.workspace().written().len();

    let (other, window) = browser(&bus, &bundle, &route, "grace");
    refused(other, &window, &item);
    let (early, window) = browser(&bus, &bundle, &route, "ada");
    window.tell(ToApp::PageResumed { item: item.clone() });
    refused(early, &window, &item);

    for acknowledgment in [None, Some("root-other/i1"), Some(item.as_str())] {
        let (mut next, window) = browser(&bus, &bundle, &route, "ada");
        next.resume_page(item.clone()).unwrap();
        assert_eq!(show(&mut next, &window), item);
        assert!(next.published().is_empty());
        assert!(!next.takes_invocations());
        if let Some(ack) = acknowledgment {
            if ack == item {
                // The same route was accepted again while the acknowledgment was in flight.
                assert!(next.connection().manager().send(hello(&route, "ada")));
            }
            window.tell(ToApp::PageResumed { item: ack.into() });
            next.turn();
            assert!(next.instance().refused().is_some());
        }
        next.window_closed();
        assert_eq!(count(), 1);
        assert_eq!(bus.workspace().written().len(), written);
    }

    // A queued acknowledgment and press followed by immediate hangup belong
    // to an unconfirmed connection. Neither the press nor the close may run.
    let (mut lost, window) = browser(&bus, &bundle, &route, "ada");
    lost.resume_page(item.clone()).unwrap();
    assert_eq!(show(&mut lost, &window), item);
    acknowledge_and_pause(&window, &item);
    lost.turn();
    assert!(!lost.takes_invocations());
    lost.window_closed();
    assert_eq!(count(), 1);
    assert_eq!(bus.workspace().written().len(), written);

    let (mut next, window) = browser(&bus, &bundle, &route, "ada");
    next.resume_page(item.clone()).unwrap();
    assert_eq!(show(&mut next, &window), item);
    let published = tilolang_tilo::naming::resource_id(&route.app_id, &item);
    next.arrived_early(vec![CollabEvent::Invocation {
        id: 42,
        invocation: tilo_actions::InvocationId::new(),
        resource: published.clone(),
        action: "read_page".into(),
        argument: None,
        actor: MemberId::person("ada").into(),
        context: None,
        role: None,
    }]);
    acknowledge_and_pause(&window, &item);
    next.turn();
    assert_eq!(bus.workspace().written().len(), written);
    assert!(!next.takes_invocations());
    assert!(window.sent.borrow().iter().any(|request| matches!(
        request,
        CollabRequest::UpdateInvocation { id: 42, update: InvocationUpdate::Failed { error, .. } }
            if error.code == "action_unavailable"
    )));
    next.turn();
    assert!(next.takes_invocations());
    assert_eq!(page_field(&next, &item, "paused"), Value::Bool(true));
    assert_history(&next, &item);
    assert_eq!(window.probes.get(), 0);
    assert!(
        next.published()
            .iter()
            .any(|d| { d.address.resource == published && d.address.action == "read_page" })
    );
    assert_eq!(count(), 1);
    next.window_closed();
    assert_eq!(count(), 0);

    let (gone, window) = browser(&bus, &bundle, &route, "ada");
    refused(gone, &window, &item);
    assert_eq!(count(), 0);
}
