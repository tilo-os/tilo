//! A tilolang app process runs an app's instance without the toolkit: it drives a window in another
//! end of a patch connection, writes what the person did there to the workspace's store on the
//! instance's own connection, takes it back on the person's Undo, publishes the app's actions on
//! that connection and runs what the broker delivers there as its invoker's step. An instance ends
//! when its window closes.
#![allow(
    clippy::needless_borrow,
    reason = "integration test submodules pass &host uniformly to sole_hosted helpers"
)]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use collaboration::action_directory::{
    ActionDirectoryPage, ActionDirectoryQuery, ActionDirectoryResolution,
};
use collaboration::{
    ActionDirectoryRequest, CollabEvent, CollabRequest, CollaborationManager, PeerTransport,
    RouteSpec,
};
use runtime_portal::process_link::Shows;
use tilo_render_protocol::channel::Channel;
use tilo_render_protocol::patch::unix::ChannelTransport;
use tilo_render_protocol::patch::{self, Level, ToApp, ToUi, Transport as _};
use tilolang_process::TilolangProcess;
use tilolang_process::connection::Connection;
use tilolang_process::hosted::{Hosted, Spec};
use tilolang_process::phrases::Phrases;
use tilolang_process::testing::{Broker, Bus, Directory, Inbox, Sent};
use tilolang_tilo::bundle::Bundle;
use tilolang_tilo::host::Host;
use tilolang_tilo::platform_apps::Seen;
use tilolang_tilo::resources::ResourceStore;
use tilolang_tilo::runtime::Value;

/// A check the project's host approved, run for the invocation the broker served.
#[path = "process/approved_checks.rs"]
mod approved_checks;
/// A session's chat, its actions called through the dispatch.
#[path = "process/chat.rs"]
mod chat;
/// An app's calls of another app's action, through the dispatch.
#[path = "process/children.rs"]
mod children;
/// A window closes: its instance leaves the app's invocations to the window that replaces it.
#[path = "process/closed_window.rs"]
mod closed_window;
/// The workspace's emoji in a window whose instance a host runs: read on the app's connection,
/// sent to the window, and changed there through the record's own actions.
#[path = "process/emoji.rs"]
mod emoji;
/// A job outlives its window and its process, and its end reaches the app.
#[path = "process/jobs.rs"]
mod jobs;
/// An agent reads a window as text, calls an action it names, and reads the change.
#[path = "process/outline.rs"]
mod outline;
/// A paste past a mebibyte, kept and undone.
#[path = "process/paste.rs"]
mod paste;
/// A press of Photos' "Remove from library" asks first. Undo brings the picture back.
#[path = "process/photos_remove.rs"]
mod photos_remove;
/// A press in a window an app's instance serves is the app's: it runs it, and asks the person
/// first where the action waits for their yes.
#[path = "process/press_asks.rs"]
mod press_asks;
/// An app's route is its own id, whatever its manifest claimed before.
#[path = "process/previously.rs"]
mod previously;
/// The workspace's action registry, read and called by address.
#[path = "process/provided.rs"]
mod provided;

/// The system Edit actions the instance publishes, and a call of one taking back the caller's
/// step.
#[path = "process/edit_surface.rs"]
mod edit_surface;

#[path = "process/registry.rs"]
mod registry;
/// What an action returns reaches its invoker over its connection.
#[path = "process/results.rs"]
mod results;
/// What a window draws through its view (`show`) is published, and let go when it stops drawing
/// it or closes.
#[path = "process/shown_pages.rs"]
mod shown_pages;
/// Tasks in a hosted window, and Today reading Tasks' resources from the workspace's store.
#[path = "process/tasks.rs"]
mod tasks;
/// A record a view keeps inside the document it shows, edited from the window: the trigger
/// form a draft's editor draws.
#[path = "process/trigger_form.rs"]
mod trigger_form;
#[path = "process/wakes.rs"]
mod wakes;

const APP: &str = "so.tilo.lang.counter";

/// The seed a package's first compile draws its ids from: its text's FNV-1a hash, so every test
/// that compiles the same text draws the same ids. A process names one surface per app, and
/// many tests of one app share it; ids that differed per compile left the last compile's surface
/// standing over the others' writes.
fn seed(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// [`tilolang::compile_package`], its new ids drawn from `source` rather than the system's
/// randomness: the same text compiles to the same ids wherever a test builds it.
fn compile(
    source: &str,
    ids: &tilolang::IdsLock,
    imports: &[tilolang::PackageMeta],
) -> Result<tilolang::Compiled, Vec<tilolang::Diagnostic>> {
    tilolang::compile_package_with(
        source,
        ids,
        imports,
        &mut tilolang::SeededEntropy(seed(source)),
    )
}

fn counter() -> Bundle {
    let lock =
        tilolang::IdsLock::parse(include_str!("../../../../apps/tl/counter/app.ids")).unwrap();
    let compiled = compile(
        include_str!("../../../../apps/tl/counter/app.tl"),
        &lock,
        &[],
    )
    .unwrap_or_else(|_| panic!("the counter compiles"));
    Bundle::new(&compiled, [])
}

/// The window, as the test drives it from the far end of the patch connection.
struct Window {
    transport: ChannelTransport,
    root: Option<patch::Node>,
    /// The resource the root level shows: what an edit of its bound control names.
    root_target: Option<patch::ResourceRef>,
    /// The tree of the level beside the root: the item the window shows, and the resource it is.
    detail: Option<patch::Node>,
    detail_target: Option<patch::ResourceRef>,
    /// The item the window shows beside its list: what a press showed in place, as the
    /// window heard it from the instance.
    in_place: Option<patch::ResourceRef>,
    /// The instance asked the window to come forward.
    activated: bool,
    /// What the instance says each bound control holds, by key: its type is what a window
    /// reads to know how a field takes typing.
    bound: BTreeMap<String, patch::Value>,
    /// How many edits of each bound control the instance said it took, by key.
    acked: BTreeMap<String, u64>,
    /// The form the instance shows for the action waiting for its arguments, as the window
    /// last had it.
    form: Option<Box<patch::Form>>,
    /// The ask bar the instance shows for a press waiting for the person's yes, as the window
    /// last had it.
    ask: Option<patch::Ask>,
    /// The rows the window holds of each virtual list, by the list's key: what the app answered,
    /// with the rows it rendered before kept where it does not answer them again.
    rows: BTreeMap<String, Vec<patch::Node>>,
    /// How many of the window's presses the instance said ran.
    took: u64,
    /// The patches taken in.
    patched: usize,
    watched_row: Option<(String, usize)>,
    /// What the instance told the person, in its words.
    notices: Vec<patch::Words>,
    /// Whether the instance says the window's Undo and Redo would take back or bring back a step
    /// of the person's, as it last said.
    undoable: Option<(bool, bool)>,
    /// The workspace's emoji as the instance last sent them.
    emoji: Option<Vec<patch::ShownEmoji>>,
    /// Whether the instance last said the person may add an emoji.
    may_add_emoji: Option<bool>,
    /// How each add of an emoji went, as the instance answered it.
    emoji_added: Vec<Result<String, String>>,
    /// The operations this window received from the instance for its page engine.
    page_calls: Vec<String>,
    /// Provenance supplied alongside each request by the instance.
    page_invokers: Vec<patch::PageInvoker>,
    /// Items the window was told to open in another tab.
    beside: Vec<String>,
}

impl Window {
    /// A window at the other end of `transport`, shown nothing yet.
    fn over(transport: ChannelTransport) -> Self {
        Self {
            transport,
            root: None,
            root_target: None,
            detail: None,
            detail_target: None,
            in_place: None,
            activated: false,
            bound: BTreeMap::new(),
            acked: BTreeMap::new(),
            form: None,
            ask: None,
            rows: BTreeMap::new(),
            took: 0,
            patched: 0,
            watched_row: None,
            notices: Vec::new(),
            undoable: None,
            emoji: None,
            may_add_emoji: None,
            emoji_added: Vec::new(),
            page_calls: Vec::new(),
            page_invokers: Vec::new(),
            beside: Vec::new(),
        }
    }

    /// Keep a list's answered rows: those the window holds stay, the answered ones take their
    /// place, and an answer from the list's head orders them as the list holds its keys.
    fn take_rows(&mut self, list: String, start: u32, keys: Vec<String>, rows: Vec<patch::Node>) {
        let stored = self.rows.entry(list).or_default();
        let mut held: BTreeMap<String, patch::Node> =
            stored.drain(..).map(|row| (row.key.clone(), row)).collect();
        for row in rows {
            held.insert(row.key.clone(), row);
        }
        let mut ordered: Vec<patch::Node> = Vec::with_capacity(held.len());
        if start == 0 {
            // The answered keys are the list's head, in the order it holds them.
            for key in keys {
                if let Some(row) = held.remove(&key) {
                    ordered.push(row);
                }
            }
        }
        ordered.extend(held.into_values());
        *stored = ordered;
    }

    fn count_change(watched: &mut Option<(String, usize)>, key: &str) {
        if let Some((target, count)) = watched
            && target == key
        {
            *count = count.saturating_add(1);
        }
    }

    /// Take in what the instance sent: the root's tree, kept up to date with its patches.
    fn take(&mut self) {
        while let Some(batch) = self.transport.recv().unwrap() {
            for message in patch::decode_batch::<ToUi>(&batch).unwrap() {
                if let ToUi::PageFor { invoker, .. } = &message {
                    self.page_invokers.push(invoker.clone());
                }
                match message {
                    ToUi::Open {
                        level: Level::Root,
                        target,
                        tree,
                        ..
                    } => {
                        self.root_target = Some(target);
                        self.root = Some(tree);
                    }
                    ToUi::Patch {
                        level: Level::Root,
                        patches,
                    } => {
                        self.patched = self.patched.saturating_add(patches.len());
                        let root = self.root.as_mut().expect("a patch after the open");
                        for change in patches {
                            change.apply(root).expect("the patch applies");
                        }
                    }
                    ToUi::Open {
                        level: Level::Detail,
                        target,
                        tree,
                        ..
                    } => {
                        self.detail_target = Some(target);
                        self.detail = Some(tree);
                    }
                    ToUi::Patch {
                        level: Level::Detail,
                        patches,
                    } => {
                        let detail = self.detail.as_mut().expect("a patch after the open");
                        for change in patches {
                            change.apply(detail).expect("the patch applies");
                        }
                    }
                    ToUi::Front {
                        shows: Some((_, resource)),
                        ..
                    } => self.in_place = Some(resource),
                    ToUi::Activate => self.activated = true,
                    ToUi::Bound {
                        key, value, acked, ..
                    } => {
                        self.bound.insert(key.clone(), value);
                        self.acked.insert(key, acked);
                    }
                    ToUi::Form(form) => self.form = form,
                    ToUi::Ask(ask) => self.ask = ask,
                    // The rows the app answered for a list: an answer names the list's keys from
                    // `start` on and renders those among them the window does not show yet, so
                    // the rows the window holds stay and the answered ones take their place.
                    ToUi::Rows {
                        list,
                        start,
                        keys,
                        rows,
                        ..
                    } => self.take_rows(list, start, keys, rows),
                    // The rows of a list that changed after they were sent: a rendered row
                    // showing something else, or the list read anew.
                    ToUi::RowsChanged { list, changes, .. } => {
                        let stored = self.rows.entry(list).or_default();
                        for change in changes {
                            match change {
                                patch::RowChange::Changed { row } => {
                                    Self::count_change(&mut self.watched_row, &row.key);
                                    match stored.iter_mut().find(|shown| shown.key == row.key) {
                                        Some(shown) => *shown = *row,
                                        None => stored.push(*row),
                                    }
                                }
                                patch::RowChange::Reset => stored.clear(),
                                patch::RowChange::Inserted { .. }
                                | patch::RowChange::Removed { .. }
                                | patch::RowChange::Moved { .. } => {}
                            }
                        }
                    }
                    ToUi::Took { fired } => self.took = fired,
                    ToUi::Notice { words, .. } => self.notices.push(words),
                    ToUi::Undoable { undo, redo } => self.undoable = Some((undo, redo)),
                    ToUi::Emoji { emoji, may_add } => {
                        self.emoji = Some(emoji);
                        self.may_add_emoji = Some(may_add);
                    }
                    ToUi::EmojiAdded(added) => self.emoji_added.push(added),
                    ToUi::Page { request, .. } | ToUi::PageFor { request, .. } => {
                        let asked: serde_json::Value = serde_json::from_slice(&request).unwrap();
                        self.page_calls
                            .push(asked["op"].as_str().unwrap().to_owned());
                    }
                    ToUi::PageItem { item, beside: true } => self.beside.push(item),
                    _ => {}
                }
            }
        }
    }

    fn send(&mut self, messages: &[ToApp]) {
        self.transport
            .send(patch::encode_batch(messages).unwrap())
            .unwrap();
    }

    /// Ask for the rows of the virtual list `list` in `tree` from `start` to `end`, as the list
    /// showing them does: the app answers with them ([`ToUi::Rows`]).
    fn request_rows(&mut self, level: Level, tree: &patch::Node, start: u32, end: u32) {
        let list = tree
            .of_kind("ui.VirtualList")
            .first()
            .expect("the tree shows a list")
            .key
            .clone();
        self.send(&[ToApp::Rows {
            level,
            list,
            start,
            end,
            open: None,
            menu: None,
            store: 1,
        }]);
    }

    /// The rows of the virtual list `list` as the app last sent them.
    fn rows_of(&self, list: &str) -> Vec<patch::Node> {
        self.rows.get(list).cloned().unwrap_or_default()
    }

    /// The key of the counter's last button, its increment, and the event it fires.
    fn increment(&self) -> (String, String) {
        fn buttons<'a>(node: &'a patch::Node, out: &mut Vec<&'a patch::Node>) {
            if node.kind == "ui.Button" {
                out.push(node);
            }
            for child in &node.children {
                buttons(child, out);
            }
        }
        let mut found = Vec::new();
        buttons(self.root.as_ref().expect("the root is shown"), &mut found);
        let plus = found.last().expect("the counter shows its buttons");
        let event = plus.events.keys().next().expect("the button fires").clone();
        (plus.key.clone(), event)
    }

    /// The button on the page itself. The actions menu can offer the same
    /// command, as well as unrelated commands such as Export and Copy link.
    fn page_button(&self, label: &str) -> (String, String) {
        let mut matches = buttons(self).into_iter().filter(|button| {
            matches!(button.props.get("label"), Some(patch::Value::Text(text)) if text == label)
                && button.props.get("in_menu") != Some(&patch::Value::Bool(true))
        });
        let button = matches
            .next()
            .unwrap_or_else(|| panic!("the page shows {label}"));
        assert!(
            matches.next().is_none(),
            "more than one {label} button on the page"
        );
        let event = button
            .events
            .get_key_value("press")
            .unwrap_or_else(|| panic!("{label} has a press event"));
        (button.key.clone(), event.0.clone())
    }

    fn fire(&mut self, key: String, event: String) {
        self.send(&[ToApp::Fire {
            level: Level::Root,
            key,
            event,
            value: None,
            gesture: None,
        }]);
    }

    fn invoke_pressed(&mut self, address: tilo_actions::ActionAddress) {
        self.send(&[ToApp::Invoke {
            address,
            argument: None,
            by: patch::InvokedBy::Pressed(1),
        }]);
    }
}

fn sole_hosted(host: &TilolangProcess) -> &Hosted {
    host.instances().next().expect("the instance runs")
}

fn sole_hosted_mut(host: &mut TilolangProcess) -> &mut Hosted {
    host.instances_mut().next().expect("the instance runs")
}

fn connect_hello(
    broker: impl PeerTransport + 'static,
    route: &RouteSpec,
    handle: &str,
) -> (CollaborationManager, Vec<CollabEvent>) {
    let mut manager = CollaborationManager::with_peer_transport(broker);
    assert!(manager.send(CollabRequest::Hello {
        app_id: route.app_id.clone(),
        cluster_id: route.cluster_id,
        record: route.document.clone(),
        resource_type: None,
        handle: Some(handle.to_owned()),
    }));
    let early = manager.poll();
    (manager, early)
}

fn child_sent(sent: &Sent) -> Option<tilo_actions::remote::InvokeRequest> {
    sent.borrow()
        .iter()
        .rev()
        .find_map(|request| match request {
            CollabRequest::RemoteAction {
                message: tilo_actions::remote::RemoteActionMessage::Invoke(call),
                ..
            } => Some(call.clone()),
            _ => None,
        })
}

fn assert_succeeded(update: &tilo_actions::InvocationUpdate, context: &str) {
    assert!(
        matches!(update, tilo_actions::InvocationUpdate::Succeeded { .. }),
        "{context}: {update:?}"
    );
}

fn value_of(hosted: &Hosted) -> i64 {
    let instance = hosted.instance();
    let host = instance.host().unwrap();
    let root = host.root_of(APP).unwrap();
    match host.runtime().read(&root, "value").unwrap() {
        Value::Int(value) => value,
        other => panic!("the counter's value is {other:?}"),
    }
}

/// Written when a host's wake is: work off the frame has something for its loop.
static WOKEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn wake() -> tilolang_tilo::background::Waker {
    Arc::new(|| WOKEN.store(true, std::sync::atomic::Ordering::SeqCst))
}

/// A host with one counter instance on a broker the test plays, and its window.
fn running(person: &str) -> (TilolangProcess, Window, Sent, Inbox, RouteSpec) {
    running_app(person, APP, counter())
}

/// [`running`] with an instance of `bundle`, the package `app`.
fn running_app(
    person: &str,
    app: &str,
    bundle: Bundle,
) -> (TilolangProcess, Window, Sent, Inbox, RouteSpec) {
    running_with(person, app, bundle, Rc::default())
}

/// [`running_app`], the broker holding the instance's action directory in `directory`.
fn running_with(
    person: &str,
    app: &str,
    bundle: Bundle,
    directory: Rc<RefCell<Directory>>,
) -> (TilolangProcess, Window, Sent, Inbox, RouteSpec) {
    running_on(person, app, bundle, directory, &Rc::default())
}

/// [`running_with`], the workspace `bus` is its store and its members: an instance the test runs
/// beside another's writes the store both read.
fn running_on(
    person: &str,
    app: &str,
    bundle: Bundle,
    directory: Rc<RefCell<Directory>>,
    bus: &Rc<Bus>,
) -> (TilolangProcess, Window, Sent, Inbox, RouteSpec) {
    let route = RouteSpec::app(app, uuid::Uuid::new_v4());
    let mut host = TilolangProcess::new(wake());
    let (window, sent, inbox) = instance_on(
        &mut host,
        spec(1, person, &route),
        bundle,
        &route,
        directory,
        bus,
    );
    (host, window, sent, inbox, route)
}

/// What the instance `number` for `person` on `route` is.
fn spec(number: u64, person: &str, route: &RouteSpec) -> Spec {
    Spec::new(
        route.app_id.clone(),
        route.cluster_id.to_string(),
        number,
        person,
    )
}

/// The instance `attributes` names, of `bundle`, in `host` on `route`, over the workspace `bus` is
/// its store of: its window, what its connection sent and what the broker holds for it. The broker
/// keeps the actions it learns in `directory`.
fn instance_on(
    host: &mut TilolangProcess,
    attributes: Spec,
    bundle: Bundle,
    route: &RouteSpec,
    directory: Rc<RefCell<Directory>>,
    bus: &Rc<Bus>,
) -> (Window, Sent, Inbox) {
    let _ = tracing_subscriber::fmt().with_test_writer().try_init();
    let broker = Broker::on(bus, route.clone(), &attributes.person).with_directory(directory);
    let (sent, inbox) = (broker.sent(), broker.inbox());
    let (manager, _) = connect_hello(broker, route, &attributes.person);
    let connection = Connection::new(manager).expect("the connection joined its route");
    // The store is the workspace's, over the connection: every command waits for the broker's
    // answer (`testing::Workspace`).
    let store = ResourceStore::new(Rc::new(connection.port(None)));
    let (ours, theirs) = Channel::pair().unwrap();
    let watched = ours.as_fd().try_clone_to_owned().unwrap();
    let transport = ChannelTransport::new(ours).unwrap();
    let transport: Box<dyn patch::Transport> = if bundle.meta.engine.is_some() {
        Box::new(shown_pages::Engine::over(transport))
    } else {
        Box::new(transport)
    };
    let hosted = Hosted::new(
        bus.launched(route, attributes, &bundle),
        connection,
        (store, tilolang_process::hosted::memory_content()),
        Arc::new(bundle),
        &tilolang_process::hosted::Kept::default(),
        transport,
        (&Rc::new(Phrases::new("en-US")), host.formats()),
        wake(),
    );
    host.add(hosted, Some(watched));
    let window = Window::over(ChannelTransport::new(theirs).unwrap());
    (window, sent, inbox)
}

/// How long a host may take to be done with what it owes before the test says so: a failure, not
/// a wait — nothing is settled by it.
const SETTLE_LIMIT: std::time::Duration = std::time::Duration::from_secs(120);

/// Run the host's loop without its wait: a frame whenever it owes one, until it owes nothing — no
/// instance being opened, no change being applied, and no window with a frame coming. Every
/// frame's patches are taken in `windows`, as a window that draws them does, and `carry` is what
/// the test's broker does between frames.
///
/// Nothing is awaited by letting time pass: the host says whether it owes work, whether it is
/// opening an instance, and what it reads off the frame wakes it when it is ready.
fn settle_all(
    host: &mut TilolangProcess,
    windows: &mut [&mut Window],
    mut carry: impl FnMut(&mut TilolangProcess) -> bool,
) {
    let began = std::time::Instant::now();
    loop {
        let mut changed = host.turn();
        for window in &mut *windows {
            window.take();
        }
        changed |= carry(host);
        let woken = WOKEN.swap(false, std::sync::atomic::Ordering::SeqCst);
        if !changed && !woken && !host.owes_work() {
            return;
        }
        assert!(
            began.elapsed() < SETTLE_LIMIT,
            "the host owes work after {}s: {} opening, {} running; owed {:?}, changed {changed}, woken {woken}",
            began.elapsed().as_secs(),
            host.opening(),
            host.instances().count(),
            host.owed(),
        );
        if !changed {
            // Nothing moved: what the host owes is work off its frame, which wakes it.
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

/// [`settle_all`] of one window, with no broker of its own.
fn settle(host: &mut TilolangProcess, window: &mut Window) {
    settle_all(host, &mut [window], |_| false);
}

/// The store command a request carries, when it carries one.
fn command_of(request: &CollabRequest) -> Option<collab_types::store::wire::Command> {
    match request {
        CollabRequest::ResourceCommand { command, .. } => serde_json::from_slice(command).ok(),
        _ => None,
    }
}

/// How many writes the instance's connection made of the workspace's store.
fn writes_sent(sent: &Sent) -> usize {
    sent.borrow()
        .iter()
        .filter(|request| command_of(request).is_some_and(|command| command.writes()))
        .count()
}

/// The stamp of the write `command` carries, or of the last write in its batch.
fn stamp_of(
    command: &collab_types::store::wire::Command,
) -> Option<&tilo_resource_store::admit::Stamp> {
    use collab_types::store::wire::Command;
    match command {
        Command::Put { stamp, .. }
        | Command::Remove { stamp, .. }
        | Command::Edit { stamp, .. }
        | Command::Undo { stamp, .. } => Some(stamp),
        Command::Batch(commands) => commands.iter().rev().find_map(stamp_of),
        _ => None,
    }
}

/// Who the last write the instance's connection made names as its invoker, as the store's stamp
/// carries it.
fn last_writer(sent: &Sent) -> Option<String> {
    sent.borrow().iter().rev().find_map(|request| {
        let command = command_of(request).filter(collab_types::store::wire::Command::writes)?;
        Some(stamp_of(&command)?.invoker.clone())
    })
}

/// Who a write of `person`'s own is stamped as, in the store's stamp.
fn writer(person: &str) -> String {
    serde_json::to_string(&tilolang_tilo::runtime::Actor::Member(
        tilolang_tilo::runtime::ids::MemberId::person(person),
    ))
    .expect("an actor writes")
}

tilo_test_env::scenario! {
    fn what_a_window_or_the_broker_asks_runs_as_a_step_that_undo_takes_back;

    phase a_press_in_the_window_is_a_step_on_the_instances_connection_and_undo_takes_it_back;
    {
        let (mut host, mut window, sent, _inbox, _route) = running("ada");
        settle(&mut host, &mut window);
        assert!(window.root.is_some(), "the window shows the counter");
        let hosted = sole_hosted(&host);
        assert_eq!(value_of(hosted), 0);
        assert!(
            hosted
                .published()
                .iter()
                .any(|action| action.address.resource.starts_with("tl:")
                    && action.action_label == "Increment"),
            "the instance publishes the counter's actions: {:?}",
            hosted
                .published()
                .iter()
                .map(|a| (&a.address, &a.action_label))
                .collect::<Vec<_>>()
        );
        assert!(
            sent.borrow()
                .iter()
                .any(|request| matches!(request, CollabRequest::PublishActionSurface { .. })),
            "published on its own connection"
        );

        // The person presses + in the window: its control is bound to the instance's own action, so
        // the window sends the invocation, and the instance runs it and writes it to the workspace's
        // store as their step.
        let before = writes_sent(&sent);
        press_increment(&mut host, &mut window);
        let hosted = sole_hosted(&host);
        assert_eq!(value_of(hosted), 1, "the press reached the runtime");
        assert!(
            writes_sent(&sent) > before,
            "the change went out on the connection"
        );
        assert_eq!(
            last_writer(&sent).as_deref(),
            Some(writer("ada").as_str()),
            "it is ada's step"
        );
        assert!(
            hosted.store().last_written().is_some(),
            "the store holds a step ada can undo"
        );

        // Undo from the window takes it back, as a write of its own sent on the connection.
        let before = writes_sent(&sent);
        window.send(&[ToApp::Undo]);
        settle(&mut host, &mut window);
        let hosted = sole_hosted(&host);
        assert_eq!(value_of(hosted), 0, "undo took the press back");
        assert!(
            writes_sent(&sent) > before,
            "the undo went out on the connection"
        );

        // Redo from the window brings it back, the same way.
        let before = writes_sent(&sent);
        window.send(&[ToApp::Redo]);
        settle(&mut host, &mut window);
        assert_eq!(
            value_of(sole_hosted(&host)),
            1,
            "redo brought the press back"
        );
        assert!(
            writes_sent(&sent) > before,
            "the redo went out on the connection"
        );
    }

    phase the_window_is_told_whether_its_undo_and_redo_would_take_a_step_back;
    // The Edit actions a window offers are only as honest as what the instance tells it: a
    // window just opened has nothing of the person's to take back, a key typed is a step, and an
    // undo of that one step leaves nothing to undo and one redo.
    {
        let (app, bundle) = shipped(&shipped_dir().join("scratchpad"));
        let (mut host, mut window, _sent, _inbox, _route) = running_app("ada", &app, bundle);
        settle(&mut host, &mut window);
        assert_eq!(
            window.undoable,
            Some((false, false)),
            "a window just opened has nothing of ada's to take back"
        );
        let field = node_with(
            window.root.as_ref().expect("the scratchpad is shown"),
            "placeholder",
            "Start writing",
        )
        .expect("the scratchpad's editor is shown")
        .key
        .clone();
        // The field's own value says how it takes typing, as the window reads it.
        let rich = match window.bound.get(&field) {
            Some(patch::Value::Rich(_)) => true,
            Some(_) => false,
            None => panic!("the instance says what the field holds"),
        };
        let target = window
            .root_target
            .clone()
            .expect("the level shows the note");
        window.send(&[
            key_edit(rich, Level::Root, &target, &field, 0, 0, "a", 'a'),
        ]);
        settle(&mut host, &mut window);
        assert_eq!(
            window.undoable,
            Some((true, false)),
            "what ada typed is a step her undo takes back"
        );
        // Nothing of ada's was written after the key: one undo takes back the only step.
        window.send(&[ToApp::Undo]);
        settle(&mut host, &mut window);
        assert_eq!(
            window.undoable,
            Some((false, true)),
            "her only step taken back, nothing is left to undo and one redo stands"
        );
    }

    phase a_chosen_press_shows_and_is_told_in_the_frame_that_ran_it;
    // A press of an action the window chose (its bar, its palette) shows in the frame that ran it:
    // what it changed and that it ran reach the window together, so the window takes them in with
    // one frame rather than one for what it made and another for its having run.
    {
        let (mut host, mut window, _sent, _inbox, _route) = running("ada");
        settle(&mut host, &mut window);
        let address = sole_hosted(&host)
            .published()
            .iter()
            .find(|action| action.action_label == "Increment")
            .expect("the instance publishes the action the button runs")
            .address
            .clone();
        window.invoke_pressed(address);
        let patched = window.patched;
        host.turn();
        window.take();
        assert_eq!(
            value_of(sole_hosted(&host)),
            1,
            "the press ran"
        );
        assert!(window.patched > patched, "what it changed was sent");
        assert_eq!(window.took, 1, "and that it ran, in the same frame");
    }

    phase an_edit_another_device_made_shows_in_a_hosted_window;
    // What grace did in her window on another device is written to the workspace's store; the
    // broker tells ada's connection which records moved, and ada's window shows what grace wrote.
    {
        let bus = Rc::new(Bus::default());
        let (mut host, mut window, _sent, _inbox, _route) =
            running_on("ada", APP, counter(), Rc::default(), &bus);
        settle(&mut host, &mut window);
        assert_eq!(value_of(sole_hosted(&host)), 0);

        // Grace presses + in her window, on the same workspace: her write is the store's.
        let (mut elsewhere, mut graces, _sent, _inbox, _route) =
            running_on("grace", APP, counter(), Rc::default(), &bus);
        settle(&mut elsewhere, &mut graces);
        press_increment(&mut elsewhere, &mut graces);
        assert_eq!(value_of(sole_hosted(&elsewhere)), 1);

        // The broker tells ada's connection which records grace's write moved, as it does when
        // another device wrote them; ada's window reads them again.
        settle(&mut host, &mut window);

        assert_eq!(
            value_of(sole_hosted(&host)),
            1,
            "grace's press shows in ada's window"
        );
    }

    phase what_the_broker_delivers_runs_as_its_invokers_step;
    {
        let (mut host, mut window, sent, inbox, _route) = running("ada");
        settle(&mut host, &mut window);
        let hosted = sole_hosted(&host);
        let increment = hosted
            .published()
            .iter()
            .find(|action| {
                action.address.resource.starts_with("tl:") && action.action_label == "Increment"
            })
            .unwrap_or_else(|| {
                panic!(
                    "increment is published: {:?}",
                    hosted
                        .published()
                        .iter()
                        .map(|a| (&a.address, &a.action_label))
                        .collect::<Vec<_>>()
                )
            })
            .address
            .clone();
        let invocation = tilo_actions::InvocationId::new();
        inbox.borrow_mut().push_back(CollabEvent::Invocation {
            role: None,
            id: 7,
            invocation,
            resource: increment.resource.clone(),
            action: increment.action,
            argument: None,
            actor: tilo_actions::MemberId::person("grace").into(),
            context: None,
        });
        settle(&mut host, &mut window);
        let hosted = sole_hosted(&host);
        assert_eq!(value_of(hosted), 1, "the delivered action ran");
        assert!(
            sent.borrow().iter().any(|request| matches!(
                request,
                CollabRequest::UpdateInvocation {
                    id: 7,
                    update: tilo_actions::InvocationUpdate::Succeeded { .. }
                }
            )),
            "the broker is told it succeeded"
        );
        assert_eq!(
            last_writer(&sent).as_deref(),
            Some(writer("grace").as_str()),
            "the step is grace's, who invoked it"
        );
    }
}

/// The person at `window` presses the counter's +: the instance runs the action it publishes.
fn press_increment(host: &mut TilolangProcess, window: &mut Window) {
    let address = sole_hosted(&host)
        .published()
        .iter()
        .find(|action| action.action_label == "Increment")
        .expect("the instance publishes the action the button runs")
        .address
        .clone();
    window.invoke_pressed(address);
    settle(host, window);
}

/// The answer the broker was told for invocation `id`.
fn answered(sent: &Sent, id: u64) -> Option<tilo_actions::InvocationUpdate> {
    sent.borrow()
        .iter()
        .rev()
        .find_map(|request| match request {
            CollabRequest::UpdateInvocation {
                id: answered,
                update,
            } if *answered == id => Some(update.clone()),
            _ => None,
        })
}

fn deliver(inbox: &Inbox, id: u64, address: &tilo_actions::ActionAddress, actor: &str) {
    inbox.borrow_mut().push_back(CollabEvent::Invocation {
        role: None,
        id,
        invocation: tilo_actions::InvocationId::new(),
        resource: address.resource.clone(),
        action: address.action.clone(),
        argument: None,
        actor: tilo_actions::MemberId::person(actor).into(),
        context: None,
    });
}

tilo_test_env::scenario! {
    fn the_instance_answers_what_every_app_is_asked_on_its_connection;

    phase the_instance_publishes_and_answers_the_history_verbs_every_app_does;
    {
        let (mut process, mut window, sent, inbox, _route) = running("ada");
        settle(&mut process, &mut window);
        let hosted = sole_hosted(&process);
        let find = |label: &str| {
            hosted
                .published()
                .iter()
                .find(|action| {
                    action.address.resource == format!("tl:{APP}") && action.action_label == label
                })
                .unwrap_or_else(|| {
                    panic!(
                        "{label} is published on the app's resource: {:?}",
                        hosted
                            .published()
                            .iter()
                            .map(|a| (&a.address, &a.action_label))
                            .collect::<Vec<_>>()
                    )
                })
                .address
                .clone()
        };
        let (undo, redo) = (find("Undo"), find("Redo"));
        // History is offered with them, as every app's is.
        find("History");
        let increment = hosted
            .published()
            .iter()
            .find(|action| action.action_label == "Increment")
            .unwrap()
            .address
            .clone();

        // Grace increments through the broker, then undoes through the broker: her own step.
        deliver(&inbox, 1, &increment, "grace");
        settle(&mut process, &mut window);
        assert_eq!(value_of(sole_hosted(&process)), 1);
        assert_eq!(
            last_writer(&sent).as_deref(),
            Some(writer("grace").as_str()),
            "the count is grace's, who invoked it"
        );
        deliver(&inbox, 2, &undo, "grace");
        settle(&mut process, &mut window);
        let hosted = sole_hosted(&process);
        assert_eq!(value_of(hosted), 0, "grace's undo took her step back");
        match answered(&sent, 2) {
            Some(tilo_actions::InvocationUpdate::Succeeded { output, .. }) => {
                let value = output.value.expect("undo says what it took back");
                assert_eq!(value["undone"], 1, "{value}");
            }
            other => panic!("undo was answered {other:?}"),
        }

        // A record's making is no one's step: the counter was made when the window opened, as
        // housekeeping about the record. Grace counted in it and took that back, so ada has no
        // step of her own to take back, and her Undo says so. What a person's undo takes back is
        // what they did, never the record the whole workspace reads.
        let root = sole_hosted(&process)
            .instance()
            .host()
            .expect("the runtime")
            .root_of(APP)
            .expect("the counter's root");
        deliver(&inbox, 3, &undo, "ada");
        settle(&mut process, &mut window);
        match answered(&sent, 3) {
            Some(tilo_actions::InvocationUpdate::Failed { error, .. }) => {
                assert!(
                    error.message.contains("nothing to undo"),
                    "ada's undo says there is nothing of hers to take back: {error:?}"
                );
            }
            other => panic!("ada's undo says there is nothing to take back: {other:?}"),
        }
        assert!(
            sole_hosted(&process)
                .store()
                .contains(&root),
            "the counter stays: its making is no one's step"
        );

        // Grace's redo brings back what her undo took back: her count, with the counter standing
        // where it was.
        deliver(&inbox, 4, &redo, "grace");
        settle(&mut process, &mut window);
        assert!(
            sole_hosted(&process)
                .store()
                .contains(&root),
            "the counter is still there"
        );
        assert_eq!(
            value_of(sole_hosted(&process)),
            1,
            "the count grace took back is back, and nothing of ada's went with it"
        );
        match answered(&sent, 4) {
            Some(tilo_actions::InvocationUpdate::Succeeded { output, .. }) => {
                let value = output.value.expect("redo says what it brought back");
                assert_eq!(value["redone"], 1, "{value}");
            }
            other => panic!("grace's redo was answered {other:?}"),
        }
    }

    phase the_instance_answers_read_and_show_this_window_as_every_app_does;
    {
        let (mut host, mut window, sent, inbox, _route) = running("ada");
        settle(&mut host, &mut window);
        let hosted = sole_hosted(&host);
        let find = |id: &str| {
            hosted
                .published()
                .iter()
                .find(|action| {
                    action.address.resource == format!("tl:{APP}") && action.address.action == id
                })
                .unwrap_or_else(|| panic!("{id} is published on the app's resource"))
                .address
                .clone()
        };
        let (read, activate) = (
            find("read"),
            find(collab_types::app_actions::ACTIVATE_WINDOW),
        );

        deliver(&inbox, 1, &read, "grace");
        settle(&mut host, &mut window);
        match answered(&sent, 1) {
            Some(tilo_actions::InvocationUpdate::Succeeded { output, .. }) => {
                let value = output.value.expect("read answers what the document holds");
                assert!(value.get("records").is_some(), "{value}");
            }
            other => panic!("read was answered {other:?}"),
        }

        deliver(&inbox, 2, &activate, "grace");
        settle(&mut host, &mut window);
        assert!(
            matches!(
                answered(&sent, 2),
                Some(tilo_actions::InvocationUpdate::Succeeded { .. })
            ),
            "Show this window is answered"
        );
        assert!(window.activated, "the window was asked to come forward");
    }

    phase a_published_view_opens_through_its_own_action;
    // A view other than its type's default is opened by the action published with it: the
    // counter's `controls`, invoked as the broker delivers it, shows the counter through that
    // view, its two buttons without the count.
    {
        let (mut host, mut window, sent, inbox, _route) = running("ada");
        settle(&mut host, &mut window);
        let hosted = sole_hosted(&host);
        // Each view is published with the action that opens it, under the words the app calls
        // it: a view's label is the app's own word for it, as every label the app publishes is.
        let opens = |label: &str| {
            hosted
                .published()
                .iter()
                .find(|action| action.view.as_ref().is_some_and(|view| view.label == label))
                .unwrap_or_else(|| panic!("the view `{label}` is published with its open action"))
                .clone()
        };
        let (counter, controls) = (opens("Counter"), opens("Controls"));
        assert!(counter.view.as_ref().unwrap().primary);
        assert_eq!(counter.address.action, "open");
        assert_ne!(
            controls.address.action, counter.address.action,
            "each view opens through an action of its own"
        );
        assert!(window.detail.is_none(), "the window shows its root alone");
        deliver(&inbox, 41, &controls.address, "ada");
        settle(&mut host, &mut window);
        assert!(
            matches!(
                answered(&sent, 41),
                Some(tilo_actions::InvocationUpdate::Succeeded { .. })
            ),
            "{:?}",
            answered(&sent, 41)
        );
        let shown = format!("{:?}", window.detail.as_ref().expect("the view opened"));
        assert!(
            shown.contains("plus") && shown.contains("minus") && !shown.contains("Count"),
            "the counter, through its controls: {shown}"
        );
    }

    phase the_instance_answers_every_handoff_step_the_shell_asks;
    {
        use collaboration::handoff::{HandoffReport, HandoffRequest};
        let (mut host, mut window, sent, inbox, _route) = running("ada");
        settle(&mut host, &mut window);
        let reports = |sent: &Sent| -> Vec<HandoffReport> {
            sent.borrow()
                .iter()
                .filter_map(|request| match request {
                    CollabRequest::ReportHandoff { message, .. } => HandoffReport::decode(message),
                    _ => None,
                })
                .collect()
        };
        inbox.borrow_mut().push_back(CollabEvent::Handoff {
            request: HandoffRequest::Checkpoint { token: 7 },
        });
        settle(&mut host, &mut window);
        let reports = reports(&sent);
        assert!(
            reports
                .iter()
                .any(|report| matches!(report, HandoffReport::Done { token: 7, .. })),
            "a checkpoint is done: {reports:?}"
        );
    }
}

tilo_test_env::scenario! {
    fn an_instance_opens_without_holding_up_others_and_ends_with_its_window;

    phase an_instance_ends_when_its_window_closes;
    {
        let (mut host, mut window, sent, _inbox, _route) = running("ada");
        settle(&mut host, &mut window);
        assert!(!host.is_empty());
        drop(window);
        host.turn();
        assert!(host.is_empty(), "the instance ended with its window");
        // Its connection goes with it: the broker lists no provider for an ended instance.
        assert_eq!(Rc::strong_count(&sent), 1, "the ended instance kept its connection");
    }

    phase a_slow_open_does_not_hold_up_another_instances_frame;
    {
        let (mut host, mut window, _sent, _inbox, _route) = running("ada");
        settle(&mut host, &mut window);
        let before = shown(&window);

        // A second instance whose workspace has not answered its join yet.
        let answer = Rc::new(std::cell::Cell::new(false));
        let route = RouteSpec::app(APP, uuid::Uuid::new_v4());
        let mut manager =
            CollaborationManager::with_peer_transport(SlowBroker::new(route.clone(), Rc::clone(&answer)));
        assert!(manager.send(CollabRequest::Hello {
            app_id: route.app_id.clone(),
            cluster_id: route.cluster_id,
            record: None,
            resource_type: None,
            handle: Some("grace".to_owned()),
        }));
        let (ours, theirs) = Channel::pair().unwrap();
        host.open(
            Spec::new(APP, route.cluster_id.to_string(), 2, "grace"),
            Arc::new(counter()),
            manager,
            ours,
        );
        let mut second = Window::over(ChannelTransport::new(theirs).unwrap());

        // The first instance's window presses +: its next frame comes at once, while the second
        // instance still waits for its workspace.
        let (key, event) = window.increment();
        window.fire(key, event);
        let started = std::time::Instant::now();
        while shown(&window) == before {
            assert!(
                started.elapsed() < std::time::Duration::from_secs(5),
                "the first instance's frame waited for the second's open"
            );
            host.turn();
            window.take();
        }
        assert_eq!(host.opening(), 1, "the second instance is still opening");
        assert_eq!(host.instances().count(), 1);
        assert!(second.root.is_none());

        // Its workspace answers: it opens and shows its window.
        answer.set(true);
        let started = std::time::Instant::now();
        while second.root.is_none() {
            assert!(
                started.elapsed() < std::time::Duration::from_secs(10),
                "the second instance never opened"
            );
            host.turn();
            window.take();
            second.take();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(host.opening(), 0);
        assert_eq!(host.instances().count(), 2);
    }
}

/// An instance its workspace refused at join tells its window why before the connection closes:
/// the window has something to say at once instead of a view to wait for.
#[test]
fn an_instance_refused_at_join_tells_its_window_why() {
    const WHY: &str = "collaboration identity rejected: this device does not have that workspace";
    let route = RouteSpec::app(APP, uuid::Uuid::new_v4());
    let mut manager = CollaborationManager::with_peer_transport(RefusingWorkspace(WHY));
    // The workspace refuses the instance's join: the connection carries nothing more.
    assert!(!manager.send(CollabRequest::Hello {
        app_id: route.app_id.clone(),
        cluster_id: route.cluster_id,
        record: None,
        resource_type: None,
        handle: Some("bo".to_owned()),
    }));
    let mut host = TilolangProcess::new(wake());
    let (ours, theirs) = Channel::pair().unwrap();
    host.open(
        Spec::new(APP, route.cluster_id.to_string(), 2, "bo"),
        Arc::new(counter()),
        manager,
        ours,
    );
    host.turn();
    assert_eq!(
        host.opening(),
        0,
        "the refused instance is no longer opening"
    );
    assert_eq!(
        host.instances().count(),
        0,
        "the refused instance never runs"
    );

    let mut window = ChannelTransport::new(theirs).unwrap();
    let batch = window
        .recv()
        .expect("the window's connection reads")
        .expect("the window was told before its connection closed");
    let said: Vec<ToUi> = patch::decode_batch(&batch).unwrap();
    assert!(
        matches!(said.as_slice(), [ToUi::NotStarted(why)] if why.contains(WHY)),
        "the window is told the workspace's refusal: {said:?}"
    );
    assert!(
        matches!(window.recv(), Err(tilo_render_protocol::WireError::Closed)),
        "nothing more arrives: the connection closed"
    );
}

/// A workspace that refuses the join it is asked for, with its reason: one that does not admit
/// the instance.
struct RefusingWorkspace(&'static str);

impl PeerTransport for RefusingWorkspace {
    fn is_connected(&self) -> bool {
        true
    }

    fn send(&mut self, request: CollabRequest) -> Result<(), String> {
        match request {
            CollabRequest::Hello { .. } => Err(self.0.to_owned()),
            _ => Ok(()),
        }
    }

    fn poll(&mut self) -> Vec<CollabEvent> {
        Vec::new()
    }
}

/// A broker that answers the join only once the test lets it: an instance whose workspace is slow
/// to answer. Its store answers the instance's resource commands as the workspace's does once it
/// runs.
struct SlowBroker {
    route: RouteSpec,
    answer: Rc<std::cell::Cell<bool>>,
    asked: bool,
    inbox: Inbox,
    workspace: Rc<tilolang_process::testing::Workspace>,
}

impl SlowBroker {
    /// A connection to `route`, whose join is answered once `answer` is set.
    fn new(route: RouteSpec, answer: Rc<std::cell::Cell<bool>>) -> Self {
        Self {
            route,
            answer,
            asked: false,
            inbox: Inbox::default(),
            workspace: Rc::default(),
        }
    }
}

impl PeerTransport for SlowBroker {
    fn is_connected(&self) -> bool {
        true
    }

    fn send(&mut self, request: CollabRequest) -> Result<(), String> {
        match request {
            CollabRequest::Hello { .. } => self.asked = true,
            CollabRequest::ResourceCommand {
                request_id,
                command,
            } => {
                let result = serde_json::from_slice(&command)
                    .map_err(|error| error.to_string())
                    .and_then(|command| self.workspace.command(command, "ada"))
                    .and_then(|reply| {
                        serde_json::to_vec(&reply).map_err(|error| error.to_string())
                    });
                self.inbox
                    .borrow_mut()
                    .push_back(CollabEvent::ResourceCommandResult { request_id, result });
            }
            _ => {}
        }
        Ok(())
    }

    fn poll(&mut self) -> Vec<CollabEvent> {
        self.inbox.borrow_mut().drain(..).collect()
    }

    fn take_primary_route_result(&mut self) -> Option<Result<RouteSpec, String>> {
        (self.asked && self.answer.get()).then(|| {
            self.asked = false;
            Ok(self.route.clone())
        })
    }

    /// The other documents of the workspace are joined too, so a connection's routes open.
    fn join_route(
        &mut self,
        _: RouteSpec,
        _: collab_types::document::ResourceType,
    ) -> Result<(), String> {
        Ok(())
    }
}

/// The value the counter's window shows, as the root's tree holds it.
fn shown(window: &Window) -> String {
    fn texts(node: &patch::Node, out: &mut Vec<String>) {
        for value in node.props.values() {
            out.push(format!("{value:?}"));
        }
        for child in &node.children {
            texts(child, out);
        }
    }
    let mut out = Vec::new();
    texts(window.root.as_ref().expect("the root is shown"), &mut out);
    out.join(" ")
}

/// Ask the instance's directory `query`, as the broker does, and take its answer.
fn page(
    host: &mut TilolangProcess,
    window: &mut Window,
    directory: &Rc<RefCell<Directory>>,
    query: ActionDirectoryQuery,
) -> ActionDirectoryPage {
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    directory
        .borrow_mut()
        .asked
        .push(ActionDirectoryRequest::Query { query, reply });
    host.turn();
    settle(host, window);
    answer.try_recv().expect("the instance answered the query")
}

fn query() -> ActionDirectoryQuery {
    ActionDirectoryQuery {
        peer_id: 1,
        revision: String::new(),
        cursor: Vec::new(),
        needle: String::new(),
        parent_resource: String::new(),
        max_results: 64,
        max_bytes: 64 * 1024,
        max_work: 512,
        max_depth: 4,
        resource_name: String::new(),
    }
}

fn file_card_batch(
    host: &mut TilolangProcess,
    window: &mut Window,
    sent: &Sent,
    inbox: &Inbox,
    import: &tilo_actions::ActionAddress,
    n: u64,
) {
    use std::fmt::Write as _;

    let mut cards = String::new();
    let first = n.saturating_mul(80);
    for i in first..first.saturating_add(80) {
        write!(
            cards,
            "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:person{i}\r\n\
             FN:Test {i:05}\r\nEMAIL:user{i}@example.test\r\nEND:VCARD\r\n"
        )
        .unwrap();
    }
    let id = n.checked_add(100).unwrap();
    deliver_with(
        inbox,
        id,
        import,
        &serde_json::json!({"cards": cards}),
        "ada",
    );
    settle(host, window);
    assert!(matches!(
        answered(sent, id),
        Some(tilo_actions::InvocationUpdate::Succeeded { .. })
    ));
    // A placed record can arrive without a list of the items it changed.
    let (_, doc) = tilolang_tilo::publish::split_published(&import.resource).unwrap();
    inbox.borrow_mut().push_back(CollabEvent::RecordsMoved {
        records: vec![collab_types::store::MovedRecord::whole(doc.to_owned())],
    });
    settle(host, window);
}

fn resolve_rename(
    host: &mut TilolangProcess,
    directory: &Rc<RefCell<Directory>>,
    card: &str,
    revision: String,
) -> ActionDirectoryResolution {
    let (reply, mut result) = tokio::sync::oneshot::channel();
    directory
        .borrow_mut()
        .asked
        .push(ActionDirectoryRequest::Resolve {
            resource: card.to_owned(),
            action: "rename".into(),
            revision,
            reply,
        });
    host.turn();
    result.try_recv().unwrap()
}

/// A live indexer pages through a book while new cards and their email
/// addresses are recorded. An old continuation must never skip into a new batch.
#[test]
fn a_directory_follows_batches_and_undo_beyond_the_visible_rows() {
    let (app, bundle) = shipped(&shipped_dir().join("contacts"));
    let directory = Rc::new(RefCell::new(Directory::default()));
    let (mut host, mut window, sent, inbox, _route) =
        running_with("ada", &app, bundle, Rc::clone(&directory));
    settle(&mut host, &mut window);
    let import = sole_hosted(&host)
        .published()
        .iter()
        .find(|a| a.address.action == "file_cards")
        .unwrap()
        .address
        .clone();
    file_card_batch(&mut host, &mut window, &sent, &inbox, &import, 0);
    let book = ActionDirectoryQuery {
        parent_resource: import.resource.clone(),
        ..query()
    };
    let first = page(&mut host, &mut window, &directory, book.clone());
    assert!(!first.next_cursor.is_empty());
    file_card_batch(&mut host, &mut window, &sent, &inbox, &import, 1);
    let before = visited(&host);
    let mut continuation = book.clone();
    continuation.cursor = first.next_cursor;
    continuation.revision = first.revision;
    let stale = page(&mut host, &mut window, &directory, continuation);
    assert!(stale.stale_cursor && stale.rows.is_empty());
    assert_eq!(
        visited(&host),
        before,
        "the existing cards need no new action bindings"
    );

    let find = |host: &mut TilolangProcess, window: &mut Window, name: &str| {
        let mut named = book.clone();
        named.resource_name = name.to_owned();
        page(host, window, &directory, named)
    };
    let old = find(&mut host, &mut window, "Test 00000");
    let last = find(&mut host, &mut window, "Test 00159");
    assert_eq!(old.revision, last.revision);
    assert_eq!(old.rows.len(), 1);
    let card = &last.rows.first().unwrap().resource;
    let card_page = page(
        &mut host,
        &mut window,
        &directory,
        ActionDirectoryQuery {
            parent_resource: card.clone(),
            ..query()
        },
    );
    assert!(matches!(
        resolve_rename(&mut host, &directory, card, card_page.revision),
        ActionDirectoryResolution::Found { .. }
    ));
    assert!(
        card_page
            .rows
            .iter()
            .any(|r| r.action.is_none() && r.parent_resource == *card)
    );
    window.send(&[ToApp::Undo]);
    settle(&mut host, &mut window);
    let gone = find(&mut host, &mut window, "Test 00159");
    assert_ne!(gone.revision, last.revision);
    assert!(gone.rows.is_empty());
    assert_eq!(find(&mut host, &mut window, "Test 00000").rows, old.rows);
    assert!(matches!(
        resolve_rename(&mut host, &directory, card, gone.revision),
        ActionDirectoryResolution::NotFound
    ));

    // Growth can also arrive with an edit to a row the caller already saw.
    let original = &old.rows.first().unwrap().resource;
    deliver_with(
        &inbox,
        42,
        &tilo_actions::ActionAddress::new(original, "rename"),
        &serde_json::json!({"name": "Changed"}),
        "ada",
    );
    settle(&mut host, &mut window);
    file_card_batch(&mut host, &mut window, &sent, &inbox, &import, 2);
    let renamed = find(&mut host, &mut window, "Changed");
    assert_eq!(&renamed.rows.first().unwrap().resource, original);
    assert!(find(&mut host, &mut window, "Test 00000").rows.is_empty());
    assert_eq!(find(&mut host, &mut window, "Test 00239").rows.len(), 1);
}

tilo_test_env::scenario! {
    fn the_instances_action_directory_is_browsed_by_the_api_and_agents;

    phase the_instance_offers_an_action_directory_the_api_and_agents_browse;
    {
        let directory = Rc::new(RefCell::new(Directory::default()));
        let (mut host, mut window, _sent, _inbox, _route) =
            running_with("ada", APP, counter(), Rc::clone(&directory));
        settle(&mut host, &mut window);
        assert_eq!(
            directory.borrow().offered,
            [APP],
            "the instance offers its directory on its connection, under its app, once"
        );
        let published = sole_hosted(&host).published().to_vec();

        // The top level names the app's resources: what makes the instance browsable.
        let top = page(&mut host, &mut window, &directory, query());
        assert!(top.exhausted && !top.revision.is_empty(), "{top:?}");
        let app = format!("tl:{APP}");
        let root = top
            .rows
            .iter()
            .find(|row| row.resource == app)
            .unwrap_or_else(|| panic!("the app's resource is at the top: {:?}", top.rows))
            .clone();
        assert!(root.action.is_none() && root.has_children);

        // Its level lists its actions, each as published.
        let level = page(
            &mut host,
            &mut window,
            &directory,
            ActionDirectoryQuery {
                parent_resource: app.clone(),
                ..query()
            },
        );
        let read = level
            .rows
            .iter()
            .find(|row| row.resource == app && row.action.as_deref() == Some("read"))
            .unwrap_or_else(|| panic!("read is on the app's level: {:?}", level.rows));
        assert!(read.descriptor.is_some());

        // A name finds the app's resource by its kind.
        let named = page(
            &mut host,
            &mut window,
            &directory,
            ActionDirectoryQuery {
                resource_name: root.resource_kind,
                ..query()
            },
        );
        assert!(
            named.rows.iter().any(|row| row.resource == app),
            "{named:?}"
        );

        // A search finds the counter's Increment, and it resolves at the page's revision.
        let found = page(
            &mut host,
            &mut window,
            &directory,
            ActionDirectoryQuery {
                needle: "increment".into(),
                ..query()
            },
        );
        let increment = found
            .rows
            .iter()
            .find(|row| {
                row.descriptor
                    .as_ref()
                    .is_some_and(|action| action.action_label == "Increment")
            })
            .unwrap_or_else(|| panic!("the search finds Increment: {:?}", found.rows));
        assert!(published.iter().any(|action| {
            action.address.resource == increment.resource
                && Some(action.address.action.as_str()) == increment.action.as_deref()
        }));
        let (reply, mut answer) = tokio::sync::oneshot::channel();
        directory
            .borrow_mut()
            .asked
            .push(ActionDirectoryRequest::Resolve {
                revision: found.revision.clone(),
                resource: increment.resource.clone(),
                action: increment.action.clone().unwrap(),
                reply,
            });
        host.turn();
        match answer.try_recv().expect("the instance resolved it") {
            ActionDirectoryResolution::Found { row, revision } => {
                assert_eq!(row.action, increment.action);
                assert_eq!(revision.as_deref(), Some(found.revision.as_str()));
            }
            other => panic!("Increment resolves: {other:?}"),
        }
    }

    phase an_agent_lists_the_apps_root_document_and_its_actions;
    // The app's root document is listed at the directory's top level to an agent as to a person: its
    // `open` changes only the caller's own window, so it discloses the document under the caller's
    // policy rather than keeping it, and every action on it, the publisher's alone. Its level lists
    // the actions an agent takes there.
    {
        let directory = Rc::new(RefCell::new(Directory::default()));
        let (mut host, mut window, _sent, _inbox, _route) =
            running_with("ada", APP, counter(), Rc::clone(&directory));
        settle(&mut host, &mut window);
        let top = page(&mut host, &mut window, &directory, query());
        let prefix = format!("tl:{APP}:root-");
        let root = top
            .rows
            .iter()
            .find(|row| row.resource.starts_with(&prefix) && row.action.is_none())
            .unwrap_or_else(|| panic!("the root document is at the top: {:?}", top.rows))
            .clone();
        let visibility = root
            .visibility
            .as_ref()
            .expect("a listed resource names its visibility");
        assert!(
            visibility.contract.discloses_resource(),
            "the root document is disclosed only to its publisher through `{}`",
            visibility.action
        );
        let level = page(
            &mut host,
            &mut window,
            &directory,
            ActionDirectoryQuery {
                parent_resource: root.resource.clone(),
                ..query()
            },
        );
        // The broker refuses a page whose action row names another contract than its descriptor's.
        for row in level.rows.iter().filter(|row| row.action.is_some()) {
            let descriptor = row
                .descriptor
                .as_ref()
                .expect("an action row carries its action");
            let visibility = row
                .visibility
                .as_ref()
                .expect("an action row names its visibility");
            assert_eq!(visibility.contract, descriptor.contract, "{row:?}");
        }
        for action in ["open", "increment", "decrement"] {
            assert!(
                level.rows.iter().any(|row| {
                    row.resource == root.resource && row.action.as_deref() == Some(action)
                }),
                "{action} is on the root's level: {:?}",
                level.rows
            );
        }
    }
}

const NOTES: &str = "so.tilo.notes";

/// Where the shipped tilolang packages are.
fn shipped_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../apps/tl")
}

/// The shipped package in `dir`, built with the packages it uses, and its app id.
fn shipped(dir: &std::path::Path) -> (String, Bundle) {
    // The platform's apps (the device, Settings) and the native apps beside the packages (the
    // session's `so.tilo.session`) are described from their surfaces, not built.
    let published =
        tilolang_tilo::platform::published_packages(&tilolang::source::search_of(dir, &[]))
            .expect("the published surfaces read");
    let built = tilolang::source::compile_package(
        dir,
        &[],
        &published,
        &mut tilolang::SeededEntropy(seed(&dir.to_string_lossy())),
    )
    .unwrap_or_else(|error| panic!("{}: the packages compile: {error}", dir.display()));
    let (package, used) = built.split_last().expect("the package is built last");
    (
        package.compiled.meta.app.clone(),
        Bundle::new(&package.compiled, used.iter().map(|used| &used.compiled)),
    )
}

/// The shipped Notes package, built with the packages it uses.
fn notes() -> Bundle {
    shipped(&shipped_dir().join("notes")).1
}

/// Every package shipped in `apps/tl` publishes what it offers as a valid resource/action surface:
/// hosted as a window opens it, the host refuses none of it and the broker holds it. A resource's
/// views each open through an action of their own, so none shares one.
#[test]
fn every_shipped_package_publishes_a_surface_the_host_does_not_refuse() {
    let mut dirs: Vec<_> = std::fs::read_dir(shipped_dir())
        .expect("the shipped packages")
        .map(|entry| entry.expect("a directory entry").path())
        .filter(|dir| dir.join("app.tl").is_file())
        .collect();
    dirs.sort();
    assert!(dirs.len() >= 2, "{dirs:?}");
    for dir in dirs {
        let (app, bundle) = shipped(&dir);
        let (mut host, mut window, _sent, _inbox, _route) = running_app("ada", &app, bundle);
        settle(&mut host, &mut window);
        let hosted = sole_hosted(&host);
        assert!(
            hosted.refused().is_empty(),
            "{app}: the host refused its surface: {:#?}",
            hosted.refused()
        );
        assert!(
            !hosted.published().is_empty(),
            "{app}: the broker holds nothing it offers"
        );
    }
}

/// The node of `tree` whose prop `name` reads `value`.
fn node_with<'a>(tree: &'a patch::Node, name: &str, value: &str) -> Option<&'a patch::Node> {
    if tree
        .props
        .get(name)
        .is_some_and(|prop| format!("{prop:?}").contains(value))
    {
        return Some(tree);
    }
    tree.children
        .iter()
        .find_map(|child| node_with(child, name, value))
}

/// How often the phase `name` ran.
fn calls(phases: &[tilo_resource::profiling::Sample], name: &str) -> usize {
    phases
        .iter()
        .find(|phase| phase.phase == name)
        .map_or(0, |phase| phase.calls)
}

/// What a rich field holds once `text` was typed into it: one paragraph of it.
fn typed_rich(text: &str) -> patch::rich::RichText {
    patch::rich::RichText {
        blocks: vec![patch::rich::Block {
            kind: "paragraph".to_owned(),
            text: text.to_owned(),
            ..patch::rich::Block::default()
        }],
        embeds: Vec::new(),
        styles: BTreeMap::new(),
    }
}

/// What the instance did while the person typed into a note, and what it publishes then.
struct Typed {
    /// How often it built its whole surface to publish it.
    built: usize,
    /// How often it published only the labels that moved.
    relabeled: usize,
    /// The resource labels it publishes, as it holds them.
    labels: Vec<String>,
    /// The resource labels the broker holds, from every delta the instance sent it.
    broker: Vec<String>,
    /// The resource labels the instance's directory finds for what was typed, asked after.
    found: Vec<String>,
    /// How many documents publication looked at while the keys were typed.
    visited: u64,
    /// How many times it read every document in full while the keys were typed.
    swept: u64,
    /// How many views it ran again while the keys were typed.
    rendered: usize,
    /// How many times it asked the store while the keys were typed.
    asked: usize,
    /// How many times it read the notebook's notes as a list, every note's record in it, while
    /// the keys were typed.
    listed: usize,
    /// The longest a key took, from its edit sent to the window drawn again.
    slowest: std::time::Duration,
    /// How many edits of the field the instance said it took.
    edits_taken: u64,
}

/// How many records the instance's publication has looked at so far.
fn visited(host: &TilolangProcess) -> u64 {
    sole_hosted(&host).instance().visited_documents()
}

/// How many times the instance's publication has read every document in full so far.
fn swept(host: &TilolangProcess) -> u64 {
    sole_hosted(&host).instance().sweeps()
}

/// The resource labels of the surface the broker holds once it applied every delta the
/// instance sent.
fn broker_labels(sent: &Sent) -> Vec<String> {
    let mut table = collaboration::SurfaceTable::default();
    for request in sent.borrow().iter() {
        if let CollabRequest::PublishActionSurface { delta, .. } = request {
            table.apply(delta).expect("the broker takes every delta");
        }
    }
    table
        .actions()
        .into_iter()
        .map(|action| action.resource_label)
        .collect()
}

/// The event that puts `shown` into the field `input` of the page of `level` showing `target`: a
/// rich field is edited whole, as the toolkit sends what the person typed into it, a text field
/// by the splice each key is.
fn key_edit(
    rich: bool,
    level: Level,
    target: &patch::ResourceRef,
    input: &str,
    seq: usize,
    at: u32,
    shown: &str,
    key: char,
) -> ToApp {
    if rich {
        ToApp::EditRich {
            level,
            target: target.clone(),
            key: input.to_owned(),
            edits: patch::rich::RichEdits {
                base: patch::rich::RichText::default(),
                now: typed_rich(shown),
                record: false,
                accepted: false,
            },
            gesture: None,
            taken_at: None,
        }
    } else {
        ToApp::Splice {
            level,
            target: target.clone(),
            key: input.to_owned(),
            seq: (seq as u64).saturating_add(1),
            at,
            delete: 0,
            insert: key.to_string(),
            // What the field showed before the key: `shown` without it.
            shown: shown
                .get(..at as usize)
                .into_iter()
                .chain(shown.get((at as usize).saturating_add(key.len_utf8())..))
                .collect(),
            taken_at: None,
        }
    }
}

/// The window's own "New note": the press that makes a note and shows it beside the list.
fn press_new_note(window: &mut Window) {
    let button = node_with(
        window.root.as_ref().expect("the notebook is shown"),
        "label",
        "New note",
    )
    .expect("the notebook offers a new note")
    .clone();
    let event = button
        .events
        .keys()
        .next()
        .expect("the button fires")
        .clone();
    window.fire(button.key, event);
}

/// A notebook of `held` notes, an instance of `notes`, the first of them open in the window as
/// the person made it; what the instance did while the person typed `typed` into the open note's
/// field whose placeholder is `field`, a key at a time, each followed by the host's frames until
/// it owes none, as its loop runs them.
fn typing(notes: &Bundle, held: usize, field: &str, typed: &str) -> Typed {
    let directory = Rc::new(RefCell::new(Directory::default()));
    let (mut host, mut window, sent, inbox, _route) =
        running_with("ada", NOTES, notes.clone(), Rc::clone(&directory));
    settle(&mut host, &mut window);
    // The person starts a note from the empty notebook: it opens beside the list.
    press_new_note(&mut window);
    settle(&mut host, &mut window);
    // An agent adds the rest, which moves nobody's view.
    let new_note = sole_hosted(&host)
        .published()
        .iter()
        .find(|action| action.action_label == "New note")
        .expect("New note is published")
        .address
        .clone();
    for id in 1..held {
        deliver(&inbox, (id as u64).saturating_add(100), &new_note, "ada");
    }
    settle(&mut host, &mut window);
    // The note the press made shows beside the tree, its page the window's own: the field is
    // in the tree's level, as the window draws it.
    let field_node = node_with(
        window.root.as_ref().expect("the notebook is shown"),
        "placeholder",
        field,
    )
    .unwrap_or_else(|| panic!("the open note has a field `{field}`"));
    let input = field_node.key.clone();
    // The field's own value says how it takes typing, as a window reads it: a rich text is
    // edited whole, a text by the splice each key is.
    let rich = match window.bound.get(&input) {
        Some(patch::Value::Rich(_)) => true,
        Some(_) => false,
        None => panic!("the instance says what the field `{field}` holds"),
    };
    let target = window
        .in_place
        .clone()
        .expect("the press showed the note beside the list");
    let writes = writes_sent(&sent);
    let listed_before = notebook_listed(&sent);
    let (mut built, mut relabeled) = (0, 0);
    let mut seen: u64 = 0;
    let mut sweeps: u64 = 0;
    let (mut rendered, mut asked) = (0, 0);
    let mut slowest = std::time::Duration::ZERO;
    let mut shown = String::new();
    for (seq, key) in typed.chars().enumerate() {
        let at = u32::try_from(shown.len()).unwrap();
        shown.push(key);
        let edit = key_edit(rich, Level::Root, &target, &input, seq, at, &shown, key);
        let (before, before_sweeps) = (visited(&host), swept(&host));
        let started = std::time::Instant::now();
        let ((), phases) = tilo_resource::profiling::observe(|| {
            window.send(&[edit]);
            settle(&mut host, &mut window);
        });
        slowest = slowest.max(started.elapsed());
        rendered = calls(&phases, "tl.view.render").saturating_add(rendered);
        asked = calls(&phases, "store.command").saturating_add(asked);
        seen = seen.saturating_add(visited(&host).saturating_sub(before));
        sweeps = sweeps.saturating_add(swept(&host).saturating_sub(before_sweeps));
        built = calls(&phases, "tl.host.publish").saturating_add(built);
        relabeled = calls(&phases, "tl.host.relabel").saturating_add(relabeled);
    }
    assert!(
        writes_sent(&sent) > writes,
        "the typing went out on the connection"
    );
    // The instance counted every edit it took, as it counts a splice: the window can tell a
    // value it sent after the person's words from one sent before them.
    let edits_taken = window.acked.get(&input).copied().unwrap_or(0);
    // What the keys read: the search below reads the notes to find the words it typed.
    let listed = notebook_listed(&sent).saturating_sub(listed_before);
    let labels = sole_hosted(&host)
        .published()
        .iter()
        .map(|action| action.resource_label.clone())
        .collect();
    let found = found_of(&mut host, &mut window, &directory, typed);
    Typed {
        built,
        relabeled,
        labels,
        broker: broker_labels(&sent),
        found,
        visited: seen,
        swept: sweeps,
        rendered,
        asked,
        listed,
        slowest,
        edits_taken,
    }
}

/// The labels of the rows `directory` finds for the words `typed`, searched as the window's search
/// button asks it: the app's rows matching the words, named as the window names them.
fn found_of(
    host: &mut TilolangProcess,
    window: &mut Window,
    directory: &Rc<RefCell<Directory>>,
    typed: &str,
) -> Vec<String> {
    page(
        host,
        window,
        directory,
        ActionDirectoryQuery {
            needle: typed.to_owned(),
            ..query()
        },
    )
    .rows
    .into_iter()
    .map(|row| row.resource_label)
    .collect()
}

/// How many times the instance's connection read the notebook's notes as a list: a page of
/// the notes the notebook holds, narrowed to none of them (not a note's own sub-notes or its
/// mentions), every note's record in it.
fn notebook_listed(sent: &Sent) -> usize {
    use collab_types::store::{Filter, wire::Command};
    sent.borrow()
        .iter()
        .filter(|request| {
            matches!(command_of(request), Some(Command::Query(query))
            if query.kind == "tl.so.tilo.notes.Note"
                && query.filters.iter().all(|filter| {
                    matches!(filter, Filter::Is(field, _)
                        if field == collab_types::store::PARENT)
                }))
        })
        .count()
}

#[test]
fn typing_a_note_builds_the_surface_only_for_what_it_shows_whatever_the_notebook() {
    // One build of the package, for the four notebooks typed in here.
    let notes = notes();
    // A new note's title is empty, so its body's first text is its label until it has a
    // title: each key of the body publishes that label alone, with one note or with two
    // hundred, never the whole notebook's surface.
    let mut held_by = Vec::new();
    let mut asked = Vec::new();
    for held in [1, 200] {
        let body = typing(&notes, held, "Write something", "draft");
        assert_eq!(
            (body.built, body.relabeled),
            (0, 5),
            "typing a body published the surface (whole, labels) with {held} notes"
        );
        held_by.push((held, body.visited));
        keys_cost_what_they_show(&body, 5, held);
        assert_eq!(
            body.edits_taken, 5,
            "the instance counted every rich edit of the body it took, a key each, with {held} notes"
        );
        // A body's text is no part of where a note stands in the notebook: a key reads the
        // notebook's list of notes no more, however many it holds.
        assert_eq!(
            body.listed, 0,
            "five keys of a body read the notebook's notes {} times with {held} notes",
            body.listed
        );
        asked.push(body.asked);
        assert_eq!(
            body.swept, 0,
            "typing a body read every document in full {} times with {held} notes",
            body.swept
        );
    }
    // A key republishes the note it typed into, and no other document the notebook holds: what a
    // turn costs is the same with one note as with two hundred.
    assert!(
        held_by[0].1 >= 5 && held_by[0].1 <= 10,
        "five keys looked at {} documents",
        held_by[0].1
    );
    assert_eq!(
        held_by[0].1, held_by[1].1,
        "five keys looked at {} documents with one note, {} with 200",
        held_by[0].1, held_by[1].1
    );
    assert_eq!(
        asked[0], asked[1],
        "five keys asked the store {} times with one note, {} with 200",
        asked[0], asked[1]
    );
    // A note's title is its label: each key publishes that label alone, the same work with one
    // note as with two hundred, and never the whole surface.
    let mut held_by = Vec::new();
    for held in [1, 200] {
        let title = typing(&notes, held, "Untitled", "abc");
        held_by.push((held, title.visited));
        keys_cost_what_they_show(&title, 3, held);
        assert_eq!(
            title.swept, 0,
            "typing a title read every document in full {} times with {held} notes",
            title.swept
        );
        assert_eq!(
            title.built, 0,
            "typing a title built the whole surface with {held} notes"
        );
        assert_eq!(
            title.relabeled, 3,
            "typing a title published its label {} times for 3 keys with {held} notes",
            title.relabeled
        );
        assert!(
            title.labels.iter().any(|label| label == "abc"),
            "the instance names the note by its new title with {held} notes: {:?}",
            title.labels
        );
        assert!(
            title.broker.iter().any(|label| label == "abc"),
            "the broker's copy names the note by its new title with {held} notes"
        );
        assert!(
            title.found.iter().any(|label| label == "abc"),
            "the instance's directory finds the note by its new title with {held} notes: {:?}",
            title.found
        );
        assert!(
            !title
                .broker
                .iter()
                .any(|label| label == "a" || label == "ab"),
            "the broker's copy still names the note by an earlier title with {held} notes"
        );
    }
    assert!(
        held_by[0].1 >= 3 && held_by[0].1 <= 6,
        "three keys looked at {} documents",
        held_by[0].1
    );
    assert_eq!(
        held_by[0].1, held_by[1].1,
        "three keys looked at {} documents with one note, {} with 200",
        held_by[0].1, held_by[1].1
    );
}

/// What `keys` keys typed into a note of a notebook of `held` notes cost: each runs again the one
/// view that shows what it changed, never the notebook's own, and none comes near the time a
/// person would notice, even in a debug build on a busy machine. A key that ran the notebook's
/// view again, or read the notebook whole, costs a multiple of this.
fn keys_cost_what_they_show(typed: &Typed, keys: usize, held: usize) {
    assert!(
        typed.rendered <= keys,
        "{keys} keys ran {} views again with {held} notes",
        typed.rendered
    );
    assert!(
        typed.slowest < std::time::Duration::from_millis(250),
        "a key took {:?} with {held} notes",
        typed.slowest
    );
}

/// The title of the note `target` names, as the instance's runtime reads it.
fn title_of(host: &TilolangProcess, target: &patch::ResourceRef) -> String {
    let instance = sole_hosted(&host).instance();
    let resource = tilolang_tilo::instance::wire::runtime_resource(target).unwrap();
    match instance
        .host()
        .unwrap()
        .runtime()
        .read(&resource, "title")
        .unwrap()
    {
        Value::Text(title) => title,
        other => panic!("a note's title is {other:?}"),
    }
}

#[test]
fn an_edit_lands_in_the_note_it_was_typed_into_whatever_the_window_shows_when_it_arrives() {
    // Let the press open its note before the delayed edit arrives. Also keep the opposite
    // ordering: typing already waiting when the press runs keeps the page being edited.
    let package = notes();
    for edit_waiting in [false, true] {
        edit_across_new_note(package.clone(), edit_waiting);
    }
}

fn edit_across_new_note(package: Bundle, edit_waiting: bool) {
    let (mut host, mut window, _sent, _inbox, _route) = running_app("ada", NOTES, package);
    settle(&mut host, &mut window);
    press_new_note(&mut window);
    settle(&mut host, &mut window);
    let first = window
        .in_place
        .clone()
        .expect("the first note shows beside the list");
    let title = node_with(window.root.as_ref().unwrap(), "placeholder", "Untitled")
        .expect("the first note's title")
        .key
        .clone();
    let edit = ToApp::Splice {
        level: Level::Root,
        target: first.clone(),
        key: title,
        seq: 1,
        at: 0,
        delete: 0,
        insert: "Plan ".to_owned(),
        shown: String::new(),
        taken_at: None,
    };
    press_new_note(&mut window);
    if !edit_waiting {
        settle(&mut host, &mut window);
    }
    let front = window
        .in_place
        .clone()
        .expect("a note is shown before the edit");
    window.send(&[edit]);
    settle(&mut host, &mut window);
    assert_eq!(window.took, 2, "the window heard both presses ran");
    let live = sole_hosted(&host).instance().host().unwrap();
    let root = live.root_of(NOTES).unwrap();
    let Value::List(items) = live.runtime().read(&root, "notes").unwrap() else {
        panic!("the notebook lists its notes");
    };
    let [Value::Ref(original), Value::Ref(created)] = items.as_slice() else {
        panic!("the two presses made exactly two notes");
    };
    assert_eq!(
        tilolang_tilo::instance::wire::resource(&original.target),
        first
    );
    let second = tilolang_tilo::instance::wire::resource(&created.target);
    assert_ne!(first, second, "the press made a distinct second note");
    let shown = if edit_waiting { &first } else { &second };
    assert_eq!(&front, shown, "the press showed the expected note");
    assert_eq!(
        window.in_place.as_ref(),
        Some(shown),
        "the edit never switches pages"
    );
    let field = node_with(window.root.as_ref().unwrap(), "placeholder", "Untitled")
        .expect("the open note's title");
    assert_eq!(
        window.bound.get(&field.key),
        Some(&patch::Value::Text(title_of(&host, shown))),
        "the visible title belongs to the open note"
    );
    assert_eq!(
        title_of(&host, &first),
        "Plan ",
        "the typing landed in the note it was typed into"
    );
    assert_eq!(
        title_of(&host, &second),
        "",
        "and none of it in the note shown when it arrived"
    );
}

/// Typing in a title another member changes at the same time: the window sends each key as a
/// splice of the title it shows, and the other member's words reach the store before that
/// splice reaches the app. Both stay, each where it was typed.
#[test]
fn typing_lands_where_it_was_typed_while_another_members_words_arrive() {
    let bus = Rc::new(Bus::default());
    let (mut host, mut window, _sent, inbox, _route) =
        running_on("ada", NOTES, notes(), Rc::default(), &bus);
    settle(&mut host, &mut window);
    press_new_note(&mut window);
    settle(&mut host, &mut window);
    let note = window
        .in_place
        .clone()
        .expect("the note shows beside the list");
    let title = node_with(window.root.as_ref().unwrap(), "placeholder", "Untitled")
        .expect("the note's title")
        .key
        .clone();
    let splice = |seq: u64, at: u32, insert: &str, shown: &str| ToApp::Splice {
        level: Level::Root,
        target: note.clone(),
        key: title.clone(),
        seq,
        at,
        delete: 0,
        insert: insert.to_owned(),
        shown: shown.to_owned(),
        taken_at: None,
    };
    window.send(&[splice(1, 0, "Buy milk and bread", "")]);
    settle(&mut host, &mut window);
    assert_eq!(title_of(&host, &note), "Buy milk and bread");

    // Grace types "Oat " at the title's start on her device; it reaches this one's store, as
    // sync brings it, before ada's next key reaches her app.
    let resource = tilolang_tilo::instance::wire::runtime_resource(&note).unwrap();
    let kind = tilolang_tilo::resources::kinds::kind_of_type(&resource.ty);
    let id = resource.id_string();
    let workspace = bus.workspace();
    let held_note = || {
        let get = collab_types::store::wire::Command::Get {
            kind: kind.clone(),
            id: id.clone(),
        };
        match workspace.command(get, "grace").unwrap() {
            collab_types::store::wire::Reply::Resource(Some(held)) => held,
            other => panic!("the note is held: {other:?}"),
        }
    };
    let held = held_note();
    let mut fields = held.fields.clone();
    assert_eq!(
        fields.get("title"),
        Some(&collab_types::store::Cell::One("Buy milk and bread".into())),
        "the note's title is held as its field: {fields:?}"
    );
    fields.insert(
        "title".to_owned(),
        collab_types::store::Cell::One("Oat Buy milk and bread".into()),
    );
    workspace
        .command(
            collab_types::store::wire::Command::Put {
                kind: kind.clone(),
                id: id.clone(),
                resource: collab_types::store::Resource {
                    readers: collab_types::EVERY_MEMBER.to_owned(),
                    parent: held.parent.clone(),
                    order: held.order.clone(),
                    fields,
                    read: Some(held.fields),
                },
                stamp: tilo_resource_store::Stamp {
                    verb: "edit".to_owned(),
                    invoker: "grace".to_owned(),
                    invocation: uuid::Uuid::new_v4().to_string(),
                    ..tilo_resource_store::Stamp::default()
                },
            },
            "grace",
        )
        .unwrap();

    // The broker tells ada's app the records moved; her window still shows the title without
    // Grace's words when she types on at its end.
    inbox.borrow_mut().push_back(CollabEvent::RecordsMoved {
        records: workspace
            .documents()
            .into_iter()
            .map(collab_types::store::MovedRecord::whole)
            .collect(),
    });
    settle(&mut host, &mut window);
    assert_eq!(title_of(&host, &note), "Oat Buy milk and bread");
    window.send(&[splice(2, 18, " today", "Buy milk and bread")]);
    settle(&mut host, &mut window);
    let stored = held_note().fields.get("title").cloned();
    assert_eq!(
        stored,
        Some(collab_types::store::Cell::One(
            "Oat Buy milk and bread today".into()
        )),
        "the store keeps both members' words"
    );
    assert_eq!(title_of(&host, &note), "Oat Buy milk and bread today");
}

/// A member, by the hex of their user root key: the workspace's owner.
const ADA: &str = "abababababababababababababababababababababababababababababababab";

/// A host running `bundle`'s app `app` with no window for `person` ([`Shows::Nothing`]), on a
/// broker the test plays: what its connection sent, what the broker holds for it, and its route.
fn running_with_no_view(
    person: &str,
    app: &str,
    bundle: Bundle,
) -> (
    TilolangProcess,
    Sent,
    Inbox,
    Rc<tilolang_process::testing::Workspace>,
) {
    let _ = tracing_subscriber::fmt().with_test_writer().try_init();
    let route = RouteSpec::app(app, uuid::Uuid::new_v4());
    // The broker answers the connection's reads as its person, as the session's does.
    let bus = Rc::new(tilolang_process::testing::Bus::default());
    let broker = Broker::on(&bus, route.clone(), person);
    let (sent, inbox, workspace) = (broker.sent(), broker.inbox(), broker.workspace());
    let mut manager = CollaborationManager::with_peer_transport(broker);
    assert!(manager.send(CollabRequest::Hello {
        app_id: route.app_id.clone(),
        cluster_id: route.cluster_id,
        record: None,
        resource_type: None,
        handle: Some(person.to_owned()),
    }));
    let _ = manager.poll();
    let connection = Connection::new(manager).expect("the connection joined its route");
    let store = ResourceStore::new(Rc::new(connection.port(None)));
    let mut host = TilolangProcess::new(wake());
    let spec = bus.launched(
        &route,
        Spec::new(app, route.cluster_id.to_string(), 1, person).showing(Shows::Nothing),
        &bundle,
    );
    let hosted = Hosted::new(
        spec,
        connection,
        (store, tilolang_process::hosted::memory_content()),
        Arc::new(bundle),
        &tilolang_process::hosted::Kept::default(),
        Box::new(tilolang_process::hosted::NoView),
        (&Rc::new(Phrases::new("en-US")), host.formats()),
        wake(),
    );
    host.add(hosted, None);
    (host, sent, inbox, workspace)
}

fn settle_with_no_view(host: &mut TilolangProcess) {
    let mut windows: [&mut Window; 0] = [];
    settle_all(host, &mut windows, |_| false);
}

/// An agent acting for `person`, as the broker admits one: the member the step is delivered as,
/// and the context naming the agent and who it acts for.
fn agent_step(
    agent: &str,
    person: &str,
) -> (
    tilo_actions::Actor,
    Option<Box<tilo_actions::ActionContext>>,
) {
    let invoker = tilo_actions::ActionInvoker::agent(agent, person).acting_for(person);
    let by = invoker
        .acting
        .by
        .member_id()
        .cloned()
        .expect("an agent is a member");
    let context = tilo_actions::ActionContext {
        invoker: Some(invoker),
        ..tilo_actions::ActionContext::default()
    };
    (tilo_actions::Actor::Member(by), Some(Box::new(context)))
}

/// Deliver invocation `id` of `address` to the instance through `inbox`, as the broker does for
/// the invoker `actor` names.
fn deliver_as(
    inbox: &Inbox,
    id: u64,
    invocation: tilo_actions::InvocationId,
    address: &tilo_actions::ActionAddress,
    actor: tilo_actions::Actor,
    context: Option<Box<tilo_actions::ActionContext>>,
) {
    inbox.borrow_mut().push_back(CollabEvent::Invocation {
        role: None,
        id,
        invocation,
        resource: address.resource.clone(),
        action: address.action.clone(),
        argument: None,
        actor,
        context,
    });
}

/// The window the instance asked the system to open on a place: the place's `open`.
fn asked_to_open(sent: &Sent) -> Option<tilo_actions::remote::InvokeRequest> {
    sent.borrow().iter().find_map(|request| match request {
        CollabRequest::RemoteAction {
            message: tilo_actions::remote::RemoteActionMessage::Invoke(invoke),
            ..
        } if invoke.target.address.action == collab_types::app_actions::OPEN => {
            Some(invoke.clone())
        }
        _ => None,
    })
}

/// The `label` action the instance running in `host` publishes.
fn published_as(host: &TilolangProcess, label: &str) -> tilo_actions::ActionAddress {
    sole_hosted(&host)
        .published()
        .iter()
        .find(|action| action.action_label == label)
        .unwrap_or_else(|| panic!("the instance publishes {label:?}"))
        .address
        .clone()
}

tilo_test_env::scenario! {
    fn an_instance_that_shows_nothing_runs_the_apps_actions_for_whoever_invokes_them;

    phase a_tasks_action_with_no_window_is_applied_as_its_invocers_step;
    {
        let (app, bundle) = shipped(&shipped_dir().join("tasks"));
        let (mut host, sent, inbox, workspace) = running_with_no_view("ada", &app, bundle);
        settle_with_no_view(&mut host);
        // An instance that shows nothing has no window to bring forward: it offers no such verb.
        assert!(
            sole_hosted(&host)
                .published()
                .iter()
                .all(|action| action.action_label != "Show this window"),
            "an instance with no window offers no window verb"
        );
        let new_task = published_as(&host, "New task");
        let before = workspace.written().len();
        let (actor, context) = agent_step("scribe", "ada");
        let invocation = tilo_actions::InvocationId::new();
        deliver_as(&inbox, 1, invocation, &new_task, actor, context);
        settle_with_no_view(&mut host);
        let answer = answered(&sent, 1).expect("the broker hears how the step ended");
        assert_succeeded(&answer, "the agent's step ran");
        // What it wrote reached the workspace, and says whose step it is: the agent that
        // invoked it, and the invocation the broker admitted.
        let written = workspace.written();
        let step = written.get(before..).unwrap_or_default();
        assert!(!step.is_empty(), "what the step wrote was handed to the workspace");
        for stamp in step {
            assert!(stamp.invoker.contains("scribe"), "the change is the agent's step: {stamp:?}");
            assert_eq!(stamp.invocation, invocation.0.to_string(), "{stamp:?}");
        }
        // The agent's new task is nobody's press: no window opens on the closed app.
        assert!(asked_to_open(&sent).is_none(), "no window was asked for: {:?}", sent.borrow());
    }

    phase the_persons_press_of_a_closed_apps_new_control_opens_a_window_on_it;
    {
        // The person's own press of New task: the closed app asks the system for a window on it.
        let (app, bundle) = shipped(&shipped_dir().join("tasks"));
        let (mut host, sent, inbox, _) = running_with_no_view("ada", &app, bundle);
        settle_with_no_view(&mut host);
        let new_task = published_as(&host, "New task");
        let pressed = tilo_actions::ActionContext {
            pressed: true,
            ..tilo_actions::ActionContext::default()
        };
        deliver_as(
            &inbox,
            1,
            tilo_actions::InvocationId::new(),
            &new_task,
            tilo_actions::MemberId::person("ada").into(),
            Some(Box::new(pressed)),
        );
        settle_with_no_view(&mut host);
        let answer = answered(&sent, 1).expect("the broker hears how the press ended");
        let tilo_actions::InvocationUpdate::Succeeded { output, .. } = &answer else {
            panic!("the task is made: {answer:?}");
        };
        let task = output.resources.first().expect("the answer names the task");
        let asked = asked_to_open(&sent).expect("the press asks for a window on what it made");
        assert_eq!(&asked.target.address.resource, task, "the window opens on the new task");
    }

    phase what_a_step_makes_is_offered_to_the_next_caller;
    {
        // An instance that shows nothing publishes the app's resources, which is what its
        // callers name: a task one step made is there for the next step to act on, as the
        // Migrations app's record its engine makes is there for a person to start.
        let (app, bundle) = shipped(&shipped_dir().join("tasks"));
        let (mut host, sent, inbox, workspace) = running_with_no_view("ada", &app, bundle);
        settle_with_no_view(&mut host);
        let new_task = published_as(&host, "New task");
        // Opening listed the app's records, asking the store once for each kind it declares.
        let listed: std::collections::BTreeSet<String> = workspace.queried().into_iter().collect();
        let opened = workspace.queried().len();
        for id in 1..=2 {
            let (actor, context) = agent_step("scribe", "ada");
            deliver_as(&inbox, id, tilo_actions::InvocationId::new(), &new_task, actor, context);
            settle_with_no_view(&mut host);
            let answer = answered(&sent, id).expect("the broker hears how the step ended");
            assert_succeeded(&answer, "the agent's step ran");
        }
        let renamed: std::collections::BTreeSet<String> = sole_hosted(&host)
            .published()
            .iter()
            .filter(|action| action.address.action == "retitle")
            .map(|action| action.address.resource.clone())
            .collect();
        assert_eq!(
            renamed.len(),
            2,
            "each task a step made offers its own actions: {renamed:?}"
        );
        // The tasks came as the changes that made them: offering them listed nothing again.
        let stepped: std::collections::BTreeSet<String> =
            workspace.queried().split_off(opened).into_iter().collect();
        // A listing asks about every kind; what the step's own code reads asks about a few.
        let again = listed.intersection(&stepped).count();
        assert!(
            again * 2 < listed.len(),
            "the steps asked again about {again} of the {} kinds opening listed: {stepped:?}",
            listed.len()
        );
    }

    // A member the workspace refuses is refused where the call is admitted, on the device, before
    // it reaches an instance: `tilo-app-host`'s
    // `a_held_record_is_admitted_by_its_workspace_whatever_its_verdict_said`.

    phase a_cancelled_invocation_writes_nothing;
    {
        let (app, bundle) = shipped(&shipped_dir().join("tasks"));
        let (mut host, _, inbox, workspace) = running_with_no_view("ada", &app, bundle);
        settle_with_no_view(&mut host);
        let new_task = published_as(&host, "New task");
        let before = workspace.written().len();
        // The caller stopped waiting before the frame that would run it: both reach the instance
        // at once, and the invocation never runs.
        let (actor, context) = agent_step("scribe", "ada");
        deliver_as(
            &inbox,
            1,
            tilo_actions::InvocationId::new(),
            &new_task,
            actor,
            context,
        );
        inbox
            .borrow_mut()
            .push_back(CollabEvent::InvocationCancellation { id: 1 });
        settle_with_no_view(&mut host);
        assert_eq!(
            workspace.written().len(),
            before,
            "the cancelled step wrote nothing in the workspace"
        );
    }

    phase a_call_that_names_a_place_asks_for_a_window;
    {
        // Setup's hand-off and search's pages run Settings' `open_pane` on a closed app: the
        // instance the call starts shows nothing, so what its answer names — the window's root,
        // holding the pane the action chose — is shown by the window the system opens on it. The
        // call reaches the resource's `open`, the act a search hit's reference runs.
        const SETTINGS: &str = "so.tilo.settings";
        let (app, bundle) = shipped(&shipped_dir().join("settings"));
        assert_eq!(app, SETTINGS);
        let (mut host, sent, inbox, _) = running_with_no_view("ada", &app, bundle);
        settle_with_no_view(&mut host);
        let open_pane = published_as(&host, "Show a settings page");
        inbox.borrow_mut().push_back(CollabEvent::Invocation {
            role: None,
            id: 1,
            invocation: tilo_actions::InvocationId::new(),
            resource: open_pane.resource.clone(),
            action: open_pane.action.clone(),
            argument: Some(format!(
                "{}{}",
                tilo_actions::ARGUMENTS_JSON_PREFIX,
                serde_json::json!({ "page": "external_accounts" })
            )),
            actor: tilo_actions::MemberId::person("ada").into(),
            context: None,
        });
        settle_with_no_view(&mut host);
        let answer = answered(&sent, 1).expect("the broker hears how the call ended");
        let tilo_actions::InvocationUpdate::Succeeded { output, .. } = &answer else {
            panic!("the page is shown: {answer:?}");
        };
        let root = output
            .resources
            .first()
            .unwrap_or_else(|| panic!("the answer names the window's root: {answer:?}"));
        let asked = sent
            .borrow()
            .iter()
            .find_map(|request| match request {
                CollabRequest::RemoteAction {
                    message: tilo_actions::remote::RemoteActionMessage::Invoke(invoke),
                    ..
                } if invoke.target.address.action == collab_types::app_actions::OPEN => {
                    Some(invoke.clone())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("the instance asked for a window: {:?}", sent.borrow()));
        assert_eq!(
            asked.target.address.resource, *root,
            "it asks to open the place the answer named, so the window opens on that pane"
        );
        assert!(
            asked.target.provider.ends_with(SETTINGS),
            "as this app's own call on its connection: {}",
            asked.target.provider
        );
        assert_eq!(
            asked.argument,
            tilo_actions::remote::InvokeArgument::None,
            "a resource's `open` is bound to the resource it opens"
        );
        // The root the window opens holds the pane the call chose: a read of the root says so.
        let read = sole_hosted(&host)
            .published()
            .iter()
            .find(|action| {
                action.address.action == "read"
                    && action.address.resource == open_pane.resource
            })
            .map(|action| action.address.clone())
            .expect("the root reads");
        inbox.borrow_mut().push_back(CollabEvent::Invocation {
            role: None,
            id: 2,
            invocation: tilo_actions::InvocationId::new(),
            resource: read.resource,
            action: read.action,
            argument: Some(format!(
                "{}{}",
                tilo_actions::ARGUMENTS_JSON_PREFIX,
                serde_json::json!({ "item": root })
            )),
            actor: tilo_actions::MemberId::person("ada").into(),
            context: None,
        });
        settle_with_no_view(&mut host);
        let answer = answered(&sent, 2).expect("the broker hears the reading");
        let tilo_actions::InvocationUpdate::Succeeded { output, .. } = &answer else {
            panic!("the root reads: {answer:?}");
        };
        assert_eq!(
            output
                .value
                .as_ref()
                .and_then(|read| read.get("fields"))
                .and_then(|fields| fields.get("pane"))
                .and_then(serde_json::Value::as_str),
            Some("accounts"),
            "the root holds the pane the action chose, so the window opens on it: {:?}",
            output.value
        );
    }
}

/// A package whose window writes when something was fetched, as Mail's does: the clock the
/// person reads, from the moment the app keeps.
const CLOCKED: &str = "so.tilo.lang.clocked";
/// The text of the clocked package: a log whose one moment its window writes as a clock.
const CLOCKED_SOURCE: &str = r#"app so.tilo.lang.clocked "Clocked" (icon: .hash, category: .utility)

/// Something read at a moment.
type Log {
    key: Text merge register
    /// When it was read, as the clock the person read it at.
    at: Time = Time("1970-01-01T00:00:00Z")
}

root Log

default view log for Log

/// The window: when the log was read, as the person reads a clock.
view log(l: Log) {
    std.page(l) {
        section("Fetched") {
            ui.Text("{l.at.clock()}")
        }
    }
}

/// A log read at 10:41.
scenario "fetched" {
    let l = root Log
    l.at = Time("2026-06-30T10:41:00Z")
}
"#;

/// The clocked package, compiled from [`CLOCKED_SOURCE`].
fn clocked() -> Bundle {
    let compiled = compile(CLOCKED_SOURCE, &tilolang::IdsLock::new(), &[])
        .unwrap_or_else(|diagnostics| panic!("the clocked package compiles: {diagnostics:?}"));
    Bundle::new(&compiled, [])
}

const MAIL: &str = "so.tilo.mail";

/// The shipped Mail package, built with the packages it uses.
fn mail() -> Bundle {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../apps/tl/mail");
    let platform = tilolang_tilo::platform::platform_packages().expect("the platform reads");
    let provided = tilolang::source::apps_of(&platform);
    let dirs = tilolang::source::dependency_order_with(&dir, &[], &provided)
        .expect("the packages resolve");
    let built = tilolang::source::compile_dirs(
        &dirs,
        &platform,
        &mut tilolang::SeededEntropy(seed(&dir.to_string_lossy())),
    )
    .expect("the packages compile");
    let (package, used) = built.split_last().expect("the package is built last");
    Bundle::new(&package.compiled, used.iter().map(|used| &used.compiled))
}

/// Publish what search holds of the app the instance runs, read from the workspace's store as
/// the device's daemon reads it ([`tilolang_tilo::search::whole`]): the entries of every resource
/// of the app that holds text, the test's index keeping them under the app's one slot.
fn published_index(index: &tilo_workspace_search::AppContentIndex, host: &Host) {
    let published = tilolang_tilo::search::publish_whole(
        tilo_resource::search_index::Publisher::default(),
        tilo_resource::search_index::IndexState {
            generation: 1,
            secrets_unlocked: None,
        },
        tilolang_tilo::search::whole(host),
    );
    for delta in &published.deltas {
        index
            .publish("workspace", MAIL, "", delta)
            .expect("the session takes every delta");
    }
}

#[test]
fn a_mails_message_is_found_by_a_word_of_its_body_through_the_system_index() {
    use tilo_desktop_search::indexed::IndexedContent;
    use tilo_desktop_search::model::{Source as _, Target};
    use tilo_workspace_search::{AppContentIndex, IndexSearch};

    // A live Mail instance, its room filled by the package's own scenario, runs its frames.
    let (mut host, mut window, sent, _inbox, _route) = running_app("ada", MAIL, mail());
    sole_hosted_mut(&mut host)
        .stage("a busy inbox")
        .unwrap_or_else(|why| panic!("{why}"));
    settle(&mut host, &mut window);

    // The window publishes nothing to search: the device's daemon owns the app's entries.
    assert!(
        !sent
            .borrow()
            .iter()
            .any(|request| matches!(request, CollabRequest::PublishSearchIndex { .. })),
        "an open window sends no search entry"
    );

    // What the daemon reads of the app's store, as the session's one index keeps it.
    let index = std::sync::Arc::new(AppContentIndex::in_memory());
    {
        let running = sole_hosted_mut(&mut host);
        let instance_host = running.instance().host().expect("the instance's store");
        published_index(&index, &instance_host);
    }
    assert!(
        !index.contents().visible.is_empty(),
        "search holds the Mail app's conversations and messages"
    );

    // Search reads that index through its production source: a word a message's body holds
    // finds the message, with no window running a search of its own. Its conversation holds it
    // too, since the conversation's snippet is the start of that body, so the two records the
    // word is in are the two hits.
    let search = IndexSearch::new(
        std::sync::Arc::clone(&index),
        tilo_workspace_search::deciding(|_, _| true),
    );
    let content = IndexedContent::new(
        std::sync::Arc::new(search),
        tilo_actions::remote::Caller::local_person("ada"),
        ToOwned::to_owned,
        "",
        std::sync::Arc::new(|| {}),
    );
    let found = content.query("widths");
    let mut kinds: Vec<&str> = found
        .iter()
        .filter_map(|hit| hit.subtitle.as_deref())
        .collect();
    kinds.sort_unstable();
    assert_eq!(
        kinds,
        ["Message", "Thread"],
        "the word is found in the message that says it, and in its conversation: {found:?}"
    );
    assert_eq!(
        found[0].subtitle.as_deref(),
        Some("Message"),
        "the message leads, by its type"
    );

    // A hit opens Mail at the resource: scoping to Mail keeps it, scoping to another app drops
    // it. `InvokeTarget::app` names the app that published it.
    let app_of = |hit: &tilo_desktop_search::model::Hit| -> Option<String> {
        match &hit.target {
            Target::Invoke(target) => Some(target.app.clone()),
            _ => None,
        }
    };
    assert_eq!(
        app_of(&found[0]).as_deref(),
        Some(MAIL),
        "the hit opens Mail at its message"
    );
    let in_app = |needle: &str, app: &str| {
        content
            .query(needle)
            .into_iter()
            .filter(|hit| app_of(hit).as_deref() == Some(app))
            .count()
    };
    assert_eq!(
        in_app("widths", MAIL),
        2,
        "scoped to Mail: the message and its conversation are there"
    );
    assert_eq!(
        in_app("widths", "so.tilo.notes"),
        0,
        "scoped to another app: it is not"
    );
}

/// The person's formats with the clock `time`.
fn with_clock(time: tilo_formats::TimeStyle) -> tilo_formats::RegionFormats {
    tilo_formats::RegionFormats {
        time,
        ..tilo_formats::RegionFormats::default()
    }
}

tilo_test_env::scenario! {
    fn a_hosted_window_writes_dates_and_times_as_the_person_set_them;

    phase a_hosted_window_writes_the_clock_the_person_reads;
    {
        let (mut host, mut window, _sent, _inbox, _route) = running_app("ada", CLOCKED, clocked());
        assert!(host.set_formats(with_clock(tilo_formats::TimeStyle::H12)));
        sole_hosted_mut(&mut host)
            .stage("fetched")
            .unwrap_or_else(|why| panic!("{why}"));
        settle(&mut host, &mut window);
        let written = shown(&window);
        assert!(
            written.contains("10:41 AM"),
            "a 12-hour clock reads the moment the app wrote: {written}"
        );

        let (mut host, mut window, _sent, _inbox, _route) = running_app("ada", CLOCKED, clocked());
        assert!(host.set_formats(with_clock(tilo_formats::TimeStyle::H24)));
        sole_hosted_mut(&mut host)
            .stage("fetched")
            .unwrap_or_else(|why| panic!("{why}"));
        settle(&mut host, &mut window);
        let written = shown(&window);
        assert!(
            written.contains("10:41") && !written.contains("10:41 AM"),
            "a 24-hour clock reads it without the half of the day: {written}"
        );
    }

    phase a_clock_the_person_changes_is_written_again_in_the_window;
    {
        let (mut host, mut window, _sent, _inbox, _route) = running_app("ada", CLOCKED, clocked());
        assert!(host.set_formats(with_clock(tilo_formats::TimeStyle::H24)));
        sole_hosted_mut(&mut host)
            .stage("fetched")
            .unwrap_or_else(|why| panic!("{why}"));
        settle(&mut host, &mut window);
        let before = shown(&window);
        assert!(
            before.contains("10:41"),
            "the 24-hour clock first: {before}"
        );

        // The person picks the 12-hour clock in Settings: the host hears it on its api, and what
        // the instance already wrote reads in it.
        assert!(
            host.set_formats(with_clock(tilo_formats::TimeStyle::H12)),
            "another clock is a change"
        );
        settle(&mut host, &mut window);
        let after = shown(&window);
        assert!(
            after.contains("10:41 AM"),
            "the notice is written again in the clock the person chose: {after}"
        );
    }

    phase a_week_start_the_person_changes_is_written_again_in_the_window;
    // A person who starts their week on Sunday in Settings sees the week their window shows move
    // with them: the session says so on the host's api, and the instance writes the day again.
    {
        let (mut host, mut window, _sent, _inbox, _route) = running_app("ada", WEEKS, weeks());
        sole_hosted_mut(&mut host)
            .stage("this week")
            .unwrap_or_else(|why| panic!("{why}"));
        settle(&mut host, &mut window);
        let monday = shown(&window);
        assert!(
            monday.contains("Oct 26"),
            "until the person says otherwise, Thursday the 29th stands in the week that began on \
         Monday: {monday}"
        );

        // Sunday in Settings, said on the host's api as the session says it: the same day stands in
        // the week that began the Sunday before it, and the window shows that week.
        let (session, api) = runtime_portal::process_link::pair().expect("an API");
        runtime_portal::process_link::Packet::send(
            &runtime_portal::process_link::ToProcess::Locale(runtime_portal::process_link::Locale {
                formats: with_first_day(tilo_formats::FirstDayOfWeek::Sunday),
                language: String::new(),
                zone: None,
            }),
            &session,
        )
        .expect("the formats cross the API");
        let Some(runtime_portal::process_link::ToProcess::Locale(locale)) =
            <runtime_portal::process_link::ToProcess as runtime_portal::process_link::Packet>::receive(&api)
                .expect("the API carries them")
        else {
            panic!("the API carries the person's formats as formats");
        };
        assert!(host.set_locale(&locale), "another first day is a change");
        settle(&mut host, &mut window);
        let sunday = shown(&window);
        assert!(
            sunday.contains("Oct 25"),
            "the week the person starts on Sunday is the one their window shows: {sunday}"
        );
    }
}

tilo_test_env::scenario! {
    fn the_workspaces_content_a_device_reads_reaches_the_windows_root;

    phase a_refusal_the_device_reads_shows_in_the_window_and_clears_when_the_limit_is_raised;
    // A window reads the workspace's owners' limits and the content a limit refused
    // (`workspace.content`). The device reads them from its workspaces and says them on the API;
    // the window shows them where it stands, and the refusal goes when the limit is raised.
    {
        let (mut host, mut window, _sent, _inbox, route) =
            running_app("ada", CONTENT, contented());
        settle(&mut host, &mut window);
        let empty = shown(&window);
        assert!(
            empty.contains("0 bytes, 0 refused"),
            "a workspace whose content was all kept reads as none refused: {empty}"
        );

        // The device reads a refusal for the file a message carries, and says it on the API as
        // it says it to a process running the workspace's windows.
        let refused = tilolang_tilo::content::WorkspaceContent {
            file_bytes: 1_000,
            member_bytes: 5_000,
            hourly_bytes: 5_000,
            refusals: vec![tilolang_tilo::content::RefusedContent {
                record: "so.tilo.chat/".to_owned(),
                hash: "ab".repeat(32),
                bytes: 1_200,
                limit: "file".to_owned(),
                allowed: 1_000,
                member: "ada".to_owned(),
                at: 7,
                raise: "owners".to_owned(),
            }],
            host_person: None,
        };
        let (session, api) = runtime_portal::process_link::pair().expect("an API");
        // The reading travels sealed beside the message, as the module does: a refusal list has
        // no cap, so it never rides inside the packet.
        let sealed = |reading: &str| {
            runtime_portal::process_link::descriptor_of_buffer(
                tilo_render_protocol::shm::sealed_blob("test-content", reading.as_bytes())
                    .expect("the reading seals"),
            )
            .expect("the sealed reading is a descriptor")
        };
        let refused_reading = serde_json::to_string(&refused).expect("a reading encodes");
        runtime_portal::process_link::Packet::send(
            &runtime_portal::process_link::ToProcess::Content(
                runtime_portal::process_link::WorkspaceContent {
                    workspace: route.cluster_id.to_string(),
                    content_len: refused_reading.len() as u64,
                    reading: Some(sealed(&refused_reading)),
                },
            ),
            &session,
        )
        .expect("the reading crosses the API");
        let packet =
            <runtime_portal::process_link::ToProcess as runtime_portal::process_link::Packet>::receive(
                &api,
            )
            .expect("the API carries it");
        let Some(runtime_portal::process_link::ToProcess::Content(content)) = packet else {
            panic!("the API carries the workspace's content as content");
        };
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(
            &mut std::fs::File::from(content.reading.expect("the reading travels sealed")),
            &mut bytes,
        )
        .expect("the reading reads");
        assert_eq!(
            bytes.len() as u64,
            content.content_len,
            "the reading is the length it was told"
        );
        let reading: tilolang_tilo::content::WorkspaceContent =
            serde_json::from_slice(&bytes).expect("the reading reads");
        assert_eq!(reading, refused, "the reading arrives whole");
        assert!(
            host.set_content(&content.workspace, Some(&reading)),
            "another reading is a change"
        );
        settle(&mut host, &mut window);
        let refused = shown(&window);
        assert!(
            refused.contains("1000 bytes, 1 refused"),
            "the window shows the limit and the refusal: {refused}"
        );

        // The owners raise the limit and the file is kept: the refusal no longer stands.
        let raised = tilolang_tilo::content::WorkspaceContent {
            file_bytes: 5_000,
            ..tilolang_tilo::content::WorkspaceContent::default()
        };
        assert!(host.set_content(&route.cluster_id.to_string(), Some(&raised)));
        settle(&mut host, &mut window);
        let cleared = shown(&window);
        assert!(
            cleared.contains("5000 bytes, 0 refused"),
            "the refusal goes with the limit that made it: {cleared}"
        );

        // The owners' limit refused far more files than a packet holds: the device seals the
        // reading beside the message, so the whole of it still arrives and no warning stands in
        // its place.
        let many = tilolang_tilo::content::WorkspaceContent {
            file_bytes: 1_000,
            refusals: (0..1_500u64)
                .map(|n| tilolang_tilo::content::RefusedContent {
                    record: format!("so.tilo.chat/refused-{n:04}"),
                    hash: "cd".repeat(32),
                    bytes: 1_200,
                    limit: "file".to_owned(),
                    allowed: 1_000,
                    member: "ada".to_owned(),
                    at: 7,
                    raise: "owners".to_owned(),
                })
                .collect(),
            ..tilolang_tilo::content::WorkspaceContent::default()
        };
        let many_reading = serde_json::to_string(&many).expect("a reading encodes");
        assert!(
            many_reading.len() > runtime_portal::packet::MAX_PACKET,
            "the reading is more than a packet holds: {} bytes",
            many_reading.len()
        );
        let (session, api) = runtime_portal::process_link::pair().expect("an API");
        runtime_portal::process_link::Packet::send(
            &runtime_portal::process_link::ToProcess::Content(
                runtime_portal::process_link::WorkspaceContent {
                    workspace: route.cluster_id.to_string(),
                    content_len: many_reading.len() as u64,
                    reading: Some(sealed(&many_reading)),
                },
            ),
            &session,
        )
        .expect("a reading larger than a packet crosses the API");
        let packet =
            <runtime_portal::process_link::ToProcess as runtime_portal::process_link::Packet>::receive(
                &api,
            )
            .expect("the API carries it");
        let Some(runtime_portal::process_link::ToProcess::Content(content)) = packet else {
            panic!("the API carries the workspace's content as content");
        };
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(
            &mut std::fs::File::from(content.reading.expect("the reading travels sealed")),
            &mut bytes,
        )
        .expect("the reading reads");
        assert_eq!(
            bytes.len() as u64,
            content.content_len,
            "the reading is the length it was told"
        );
        let arrived: tilolang_tilo::content::WorkspaceContent =
            serde_json::from_slice(&bytes).expect("the reading reads");
        assert_eq!(arrived, many, "the whole reading arrives");
        assert!(
            host.set_content(&content.workspace, Some(&arrived)),
            "another reading is a change"
        );
        settle(&mut host, &mut window);
        let many_shown = shown(&window);
        assert!(
            many_shown.contains("1000 bytes, 1500 refused"),
            "the window shows every refusal: {many_shown}"
        );
    }
}

/// The package whose window reads the workspace's content root.
const CONTENT: &str = "so.tilo.lang.content";

/// The text of the content package: a note's window says the limits on what members post in the
/// workspace and how much of it a limit refused.
const CONTENT_SOURCE: &str = r#"app so.tilo.lang.content "Content" (icon: .hash, category: .utility)

use tilo.workspace as workspace

/// Something the person reads the workspace's content limits beside.
type Note {
    key: Text merge register
    read: Text = ""
}

root Note

default view note for Note

/// The window: the largest file the workspace's owners let a host keep, and how many refusals
/// stand for the person at this window.
view note(n: Note) {
    std.page(n) {
        section("Kept") {
            ui.Text("{workspace.content.file_bytes} bytes, {workspace.content.refusals.count()} refused")
        }
    }
}

/// A note read before anything was typed.
scenario "empty" {
    let n = root Note
    n.read = "nothing yet"
}
"#;

/// The content package, compiled against the workspace package it reads.
fn contented() -> Bundle {
    let used = tilolang_tilo::platform::platform_packages_of(["tilo.workspace"])
        .expect("the workspace package reads");
    let compiled = compile(CONTENT_SOURCE, &tilolang::IdsLock::new(), &used)
        .unwrap_or_else(|diagnostics| panic!("the content package compiles: {diagnostics:#?}"));
    Bundle::new(&compiled, [])
}

/// A package whose window writes the day the week it shows began on, as the person's region
/// starts its week: the "this week" a view reads.
const WEEKS: &str = "so.tilo.lang.week";

/// The text of the week package: a log whose window writes the day this week began on.
const WEEKS_SOURCE: &str = r#"app so.tilo.lang.week "Week" (icon: .hash, category: .utility)

/// Something the person looks at this week.
type Log {
    key: Text merge register
    /// When it was read.
    at: Date = Date("2026-10-29")
}

root Log

default view log for Log

/// The window: the day this week began on, as the person's region starts a week.
view log(l: Log) {
    std.page(l) {
        section("This week") {
            ui.Text("{l.at.start_of_week()}")
        }
    }
}

/// A log read on the 29th of October.
scenario "this week" {
    let l = root Log
    l.at = Date("2026-10-29")
}
"#;

/// The week package, compiled from [`WEEKS_SOURCE`].
fn weeks() -> Bundle {
    let compiled = compile(WEEKS_SOURCE, &tilolang::IdsLock::new(), &[])
        .unwrap_or_else(|diagnostics| panic!("the week package compiles: {diagnostics:?}"));
    Bundle::new(&compiled, [])
}

/// The person's formats with the week starting on `first_day`.
fn with_first_day(first_day: tilo_formats::FirstDayOfWeek) -> tilo_formats::RegionFormats {
    tilo_formats::RegionFormats {
        first_day,
        ..tilo_formats::RegionFormats::default()
    }
}

/// The text the form the window shows holds for the field `key`, or none while no form is open
/// or the form has no such field.
fn form_text(window: &Window, key: &str) -> Option<String> {
    let form = window.form.as_ref()?;
    form.fields
        .iter()
        .find(|(field, _)| field == key)
        .map(|(_, text)| text.clone())
}

/// The person typed `text` into the field `field` of the form the window shows.
fn type_into(window: &mut Window, field: &str, text: &str) {
    let form = window
        .form
        .as_ref()
        .expect("a form is open to type into")
        .id;
    window.send(&[ToApp::FormEdit {
        form,
        field: field.to_owned(),
        text: text.to_owned(),
    }]);
}

/// The person submitted the form the window shows.
fn submit_form(window: &mut Window) {
    let form = window.form.as_ref().expect("a form is open to submit").id;
    window.send(&[ToApp::FormSubmit { form }]);
}

/// The tasks in the root `hosted` runs, as the runtime reads them.
fn tasks_of(hosted: &Hosted) -> Vec<Value> {
    let instance = hosted.instance();
    let host = instance.host().expect("the runtime");
    let root = host.root_of(TASKS).expect("the tasks root");
    match host.runtime().read(&root, "items").expect("the items") {
        Value::List(items) => items,
        other => panic!("a list: {other:?}"),
    }
}

/// When the task `task` is reminded of, as its reminder reads.
fn reminder_of(hosted: &Hosted, task: &Value) -> String {
    let Value::Ref(task) = task else {
        panic!("a task is a resource: {task:?}")
    };
    let instance = hosted.instance();
    let host = instance.host().expect("the runtime");
    match host
        .runtime()
        .read(&task.target, "remind")
        .expect("its reminder")
    {
        Value::Opt(Some(at)) => match *at {
            Value::Text(at) => at,
            other => panic!("a moment: {other:?}"),
        },
        other => panic!("a reminder: {other:?}"),
    }
}

const TASKS: &str = "so.tilo.tasks";

/// A window a German person reads names another app's change by that app's own name: the names of
/// the apps installed here arrive on the instance's connection with the workspace's people's
/// names, and are what its history reads. The language the names are read in is the process's, so
/// this test reads them in a process of its own.
#[test]
fn a_hosted_window_names_another_app_as_the_names_it_was_sent() {
    tilo_test_env::in_own_process(
        module_path!(),
        "a_hosted_window_names_another_app_as_the_names_it_was_sent",
        || {
            use tilolang_tilo::names::Installed;
            use tilolang_tilo::runtime::{Actor, NameHost as _};

            let today = Actor::App("so.tilo.lang.today".into());
            let (mut host, mut window, _sent, inbox, _route) = running("ada");
            settle(&mut host, &mut window);
            assert_eq!(
                Installed.name(&today).as_deref(),
                Some("Today"),
                "the words its id makes, before the session named it"
            );
            collab_types::history::authors::set_names_language("de-DE");
            inbox.borrow_mut().push_back(CollabEvent::Context {
                permissions: Vec::new(),
                apps: vec![collab_types::history::NamedApp {
                    id: "so.tilo.lang.today".to_owned(),
                    name: "Today".to_owned(),
                    names: [("de-DE".to_owned(), "Heute".to_owned())]
                        .into_iter()
                        .collect(),
                }],
            });
            settle(&mut host, &mut window);
            assert_eq!(
                Installed.name(&today).as_deref(),
                Some("Heute"),
                "the app's own name in the window's language"
            );
            assert_eq!(
                Installed
                    .name(&Actor::App("org.example.Editor".into()))
                    .as_deref(),
                Some("Editor"),
                "an app installed nowhere near this device reads as the words its id makes"
            );
        },
    );
}

/// The Notes app, and Discussion it is made with: the app a Markdown file opens in.
fn notes_bundle() -> Bundle {
    let discussion_source = include_str!("../../../../apps/tl/discussion/app.tl");
    let discussion = compile(
        discussion_source,
        &tilolang::IdsLock::new(),
        &tilolang_tilo::platform::named_platform_packages(discussion_source)
            .expect("the platform's packages read"),
    )
    .unwrap_or_else(|diagnostics| panic!("the discussion app compiles: {diagnostics:?}"));
    let lock = tilolang::IdsLock::parse(include_str!("../../../../apps/tl/notes/app.ids")).unwrap();
    let notes_source = include_str!("../../../../apps/tl/notes/app.tl");
    let mut imports = tilolang_tilo::platform::named_platform_packages(notes_source)
        .expect("the platform's packages read");
    imports.push(discussion.meta);
    let compiled = compile(notes_source, &lock, &imports)
        .unwrap_or_else(|diagnostics| panic!("the notes app compiles: {diagnostics:?}"));
    Bundle::new(&compiled, [])
}

/// The notes the app's notebook holds, as the titles and the files they came from.
fn notes_made(host: &TilolangProcess) -> Vec<(String, String)> {
    fn text(
        host: &tilolang_tilo::host::Host,
        at: &tilolang_tilo::runtime::ResourceRef,
        field: &str,
    ) -> String {
        match host.runtime().read(at, field).unwrap() {
            Value::Text(text) => text,
            other => panic!("a note's {field} reads as {other:?}"),
        }
    }
    let hosted = sole_hosted(&host);
    let live = hosted.instance().host().expect("the instance's host");
    let root = live.root_of(NOTES).unwrap();
    let notes = match live.runtime().read(&root, "notes").unwrap() {
        Value::List(items) => items,
        other => panic!("the notebook's notes read as {other:?}"),
    };
    notes
        .iter()
        .map(|note| {
            let Value::Ref(note) = note else {
                panic!("a note is a reference")
            };
            (
                text(&live, &note.target, "title"),
                text(&live, &note.target, "origin"),
            )
        })
        .collect()
}

/// A window opened with a file runs the action its package declares for that kind of file: the
/// app's process reads the bytes from the content store and hands the action the same `File` a
/// chooser gives it, and what it made opens in the window. A Markdown file opened in Notes becomes
/// the note its first heading names, and keeps the file it came from.
#[test]
fn a_window_opened_with_a_markdown_file_imports_it_into_notes() {
    let _ = tracing_subscriber::fmt().with_test_writer().try_init();
    let route = RouteSpec::app(NOTES, uuid::Uuid::new_v4());
    // The broker answers the connection's reads as its person, as the session's does.
    let bus: Rc<Bus> = Rc::default();
    let broker = Broker::on(&bus, route.clone(), "ada");
    let sent = broker.sent();
    let mut manager = CollaborationManager::with_peer_transport(broker);
    assert!(manager.send(CollabRequest::Hello {
        app_id: route.app_id.clone(),
        cluster_id: route.cluster_id,
        record: None,
        resource_type: None,
        handle: Some("ada".to_owned()),
    }));
    let _ = manager.poll();
    let content = tilo_content::ContentStore::memory();
    let hash = content.put(b"# Plan\n\n- one\n").unwrap();
    // The content store the session opens for the app in its workspace: what the file the window
    // was opened with is read from, and what its own `file.text()` reads.
    let kept = tilolang_process::hosted::Kept {
        content: Some(content.clone()),
        chooser: None,
        clipboard: None,
        thumbnails: None,
        tools: None,
        engine: None,
        presence: None,
    };
    let connection = Connection::new(manager).expect("the connection joined its route");
    let store = ResourceStore::new(Rc::new(connection.port(None)));
    let mut host = TilolangProcess::new(wake());
    let (ours, theirs) = Channel::pair().unwrap();
    let watched = ours.as_fd().try_clone_to_owned().unwrap();
    let notes = notes_bundle();
    let mut hosted = Hosted::new(
        bus.launched(
            &route,
            Spec::new(NOTES, route.cluster_id.to_string(), 1, "ada"),
            &notes,
        ),
        connection,
        (store, content),
        Arc::new(notes),
        &kept,
        Box::new(ChannelTransport::new(ours).unwrap()),
        (&Rc::new(Phrases::new("en-US")), host.formats()),
        wake(),
    );
    hosted.open_file(runtime_portal::process_link::OpenedFile {
        hash,
        name: Some("plan.md".into()),
    });
    host.add(hosted, Some(watched));
    let mut window = Window::over(ChannelTransport::new(theirs).unwrap());
    settle(&mut host, &mut window);
    assert_eq!(
        notes_made(&host),
        [("Plan".to_owned(), "plan.md".to_owned())],
        "the file became the note its heading names, keeping the file it came from"
    );
    drop(sent);
}

/// A window opened with a `tube:` link runs the app's `open-link`: the video the link names
/// shows in the window, as a press of its row shows one.
#[test]
fn a_window_opened_with_a_tube_link_shows_the_video_it_names() {
    let (_, tube) = shipped(&shipped_dir().join("tube"));
    let (mut host, mut window, _sent, _inbox, _route) = running_app("ada", "so.tilo.tube", tube);
    sole_hosted_mut(&mut host)
        .stage("a subscriptions feed")
        .unwrap_or_else(|why| panic!("{why}"));
    settle(&mut host, &mut window);
    // The root offers the system's `open-link`, which is what a shell delivers a link through
    // when it hands one to the app rather than to a window.
    let open_link = sole_hosted(&host)
        .published()
        .iter()
        .find(|action| action.address.action == "open-link")
        .expect("the root offers the link it opens");
    assert_eq!(
        open_link.address.resource, "tl:so.tilo.tube:root-thwdswkk",
        "the action a shell delivers a link through is on the root"
    );
    sole_hosted_mut(&mut host).open_link("tube:watch?v=v-phone".into());
    settle(&mut host, &mut window);
    let shown = window
        .detail_target
        .clone()
        .expect("the window shows the video the link names");
    let at = tilolang_tilo::instance::wire::runtime_resource(&shown).expect("a resource");
    let instance = sole_hosted(&host).instance();
    let live = instance.host().expect("the instance's host");
    match live
        .runtime()
        .read(&at, "title")
        .expect("the video's title")
    {
        Value::Text(title) => assert_eq!(title, "The phone that finally lasts a week"),
        other => panic!("a video's title reads as {other:?}"),
    }
}

/// Open Video with a real file handoff on a device that has Playback installed.
fn video_opened_with_a_clip() -> (TilolangProcess, Window, Sent) {
    let _ = tracing_subscriber::fmt().with_test_writer().try_init();
    let (app, video) = shipped(&shipped_dir().join("video"));
    assert_eq!(app, "so.tilo.video");
    let route = RouteSpec::app(&app, uuid::Uuid::new_v4());
    let bus: Rc<Bus> = Rc::default();
    let broker = Broker::on(&bus, route.clone(), "ada");
    let sent = broker.sent();
    let mut manager = CollaborationManager::with_peer_transport(broker);
    assert!(manager.send(CollabRequest::Hello {
        app_id: route.app_id.clone(),
        cluster_id: route.cluster_id,
        record: None,
        resource_type: None,
        handle: Some("ada".to_owned()),
    }));
    let _ = manager.poll();
    let content = tilo_content::ContentStore::memory();
    let hash = content.put(b"a walked clip").unwrap();
    let kept = tilolang_process::hosted::Kept {
        content: Some(content.clone()),
        chooser: None,
        clipboard: None,
        thumbnails: None,
        tools: None,
        engine: None,
        presence: None,
    };
    let connection = Connection::new(manager).expect("the connection joined its route");
    let store = ResourceStore::new(Rc::new(connection.port(None)));
    let mut host = TilolangProcess::new(wake());
    let (ours, theirs) = Channel::pair().unwrap();
    let watched = ours.as_fd().try_clone_to_owned().unwrap();
    let video = Arc::new(video);
    let mut attributes = Spec::new(&app, route.cluster_id.to_string(), 1, "ada");
    attributes
        .installed
        .insert("so.tilo.playback".to_owned(), String::new());
    let mut hosted = Hosted::new(
        bus.launched(&route, attributes, &video),
        connection,
        (store, content),
        Arc::clone(&video),
        &kept,
        Box::new(ChannelTransport::new(ours).unwrap()),
        (&Rc::new(Phrases::new("en-US")), host.formats()),
        wake(),
    );
    hosted.open_file(runtime_portal::process_link::OpenedFile {
        hash,
        name: Some("walk.mp4".into()),
    });
    host.add(hosted, Some(watched));
    let window = Window::over(ChannelTransport::new(theirs).unwrap());
    (host, window, sent)
}

/// Playback operates on the library's session. No other app can answer for that item.
#[test]
fn a_window_of_video_opened_with_a_clip_makes_and_shows_its_clip() {
    let (mut host, mut window, sent) = video_opened_with_a_clip();
    settle(&mut host, &mut window);
    assert!(child_sent(&sent).is_none(), "the session is local to Video");
    let instance = sole_hosted(&host).instance();
    let live = instance.host().expect("the instance's host");
    let root = live.root_of("so.tilo.video").expect("the library");
    let clips = match live.runtime().read(&root, "clips").unwrap() {
        Value::List(items) => items,
        other => panic!("the library's clips read as {other:?}"),
    };
    assert_eq!(clips.len(), 1, "the file became the library's clip");
    let Value::Ref(clip) = &clips[0] else {
        panic!("a clip is a reference")
    };
    match live.runtime().read(&clip.target, "title").unwrap() {
        Value::Text(title) => assert_eq!(title, "walk.mp4"),
        other => panic!("the clip's title reads as {other:?}"),
    }
    let shown = window
        .detail_target
        .clone()
        .expect("the window shows the clip its file made");
    let at = tilolang_tilo::instance::wire::runtime_resource(&shown).expect("a resource");
    match live.runtime().read(&at, "title").unwrap() {
        Value::Text(title) => assert_eq!(title, "walk.mp4", "the window shows the file's clip"),
        other => panic!("the shown clip's title reads as {other:?}"),
    }
    let Value::Opt(Some(playing)) = live.runtime().read(&root, "playing").unwrap() else {
        panic!("the library has a playback session");
    };
    let Value::Ref(session) = *playing else {
        panic!("the session is a resource");
    };
    assert!(matches!(
        live.runtime().read(&session.target, "queue").unwrap(),
        Value::List(items) if items.len() == 1
    ));
    assert!(matches!(
        live.runtime().read(&session.target, "track").unwrap(),
        Value::Text(track) if track.as_str() == clip.target.id_string()
    ));
}

/// A package whose action opens the file its window was opened with, in the app that opens its
/// kind.
const OPENER: &str = "so.tilo.lang.opener";

/// The opener's source: an action that takes the file it was opened with and opens it again.
const OPENER_SOURCE: &str = r#"app so.tilo.lang.opener "Opener" (icon: .hash, category: .utility)

type Panel {
    said: Text = ""
}

root Panel

default view panel for Panel

view panel(p: Panel) {
    text(p.said)
}

action opened(p: Panel, file: File) uses files (opens: ["text/markdown", .md]) {
    p.said = match File.open(file) {
        .ok => "opened",
        .err(why) => why,
    }
}
"#;

/// The opener's package, compiled from [`OPENER_SOURCE`].
fn opener() -> Bundle {
    let compiled = compile(OPENER_SOURCE, &tilolang::IdsLock::new(), &[])
        .unwrap_or_else(|diagnostics| panic!("the opener compiles: {diagnostics:?}"));
    Bundle::new(&compiled, [])
}

/// The session's tools service, answered here over a connection: each request is answered from
/// `answers` in turn and kept in `asked`, as the session answers one for an app.
struct ToolsStub {
    asked: std::sync::Arc<std::sync::Mutex<Vec<runtime_interface::tools::ToolIntent>>>,
    answers: std::sync::Arc<std::sync::Mutex<Vec<runtime_interface::tools::ToolReply>>>,
}

impl ToolsStub {
    /// A stub answering each request with the next of `answers`, in the order given.
    fn new(answers: Vec<runtime_interface::tools::ToolReply>) -> Self {
        Self {
            asked: std::sync::Arc::default(),
            answers: std::sync::Arc::new(std::sync::Mutex::new(
                answers.into_iter().rev().collect(),
            )),
        }
    }

    /// Answer `stream`'s requests until it closes, on a thread of its own: what the session's end
    /// of an app's connection does.
    fn serve(&self, stream: std::os::unix::net::UnixStream) {
        let asked = std::sync::Arc::clone(&self.asked);
        let answers = std::sync::Arc::clone(&self.answers);
        std::thread::spawn(move || {
            use std::io::{BufRead as _, BufReader, Write as _};
            let Ok(mut writing) = stream.try_clone() else {
                return;
            };
            for line in BufReader::new(stream).lines() {
                let Ok(line) = line else { return };
                let Ok(request) =
                    serde_json::from_str::<runtime_interface::tools::ToolRequest>(&line)
                else {
                    return;
                };
                asked
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(request.intent);
                let reply = answers
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .pop()
                    .unwrap_or_else(|| runtime_interface::tools::ToolReply {
                        accepted: false,
                        message: "the test service has no more answers".into(),
                        ..runtime_interface::tools::ToolReply::default()
                    });
                let Ok(mut encoded) = serde_json::to_vec(&reply) else {
                    return;
                };
                encoded.push(b'\n');
                if writing.write_all(&encoded).is_err() {
                    return;
                }
            }
        });
    }

    /// What it was asked, oldest first.
    fn asked(&self) -> Vec<runtime_interface::tools::ToolIntent> {
        self.asked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

/// A listing that offers `app` for a file of the kind asked, or none when `app` is none.
fn listing(app: Option<&str>) -> runtime_interface::tools::ToolReply {
    runtime_interface::tools::ToolReply {
        accepted: true,
        message: "listed".into(),
        documents: app
            .map(|id| runtime_interface::tools::DocumentApp {
                id: id.to_owned(),
                name: id.to_owned(),
                is_default: true,
                icon: None,
                source: Some(runtime_interface::tools::AppKind::Tilo),
                artwork: None,
            })
            .into_iter()
            .collect(),
        ..runtime_interface::tools::ToolReply::default()
    }
}

/// The opener instance, its window opened with `bytes` as `name`, over a tools connection answered
/// by `stub`: the host, its window, and the stub.
fn opening_with(stub: &ToolsStub, bytes: &[u8], name: &str) -> (TilolangProcess, Window) {
    let route = RouteSpec::app(OPENER, uuid::Uuid::new_v4());
    // The broker answers the connection's reads as its person, as the session's does.
    let bus: Rc<Bus> = Rc::default();
    let broker = Broker::on(&bus, route.clone(), "ada");
    let sent = broker.sent();
    let mut manager = CollaborationManager::with_peer_transport(broker);
    assert!(manager.send(CollabRequest::Hello {
        app_id: route.app_id.clone(),
        cluster_id: route.cluster_id,
        record: None,
        resource_type: None,
        handle: Some("ada".to_owned()),
    }));
    let _ = manager.poll();
    let content = tilo_content::ContentStore::memory();
    let hash = content.put(bytes).unwrap();
    let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
    stub.serve(ours);
    let tools = runtime_interface::tools::Service::connect(theirs, route.cluster_id.to_string());
    let kept = tilolang_process::hosted::Kept {
        content: Some(content.clone()),
        chooser: None,
        clipboard: None,
        thumbnails: None,
        tools: Some(std::sync::Arc::new(tools)),
        engine: None,
        presence: None,
    };
    let connection = Connection::new(manager).expect("the connection joined its route");
    let store = ResourceStore::new(Rc::new(connection.port(None)));
    let mut host = TilolangProcess::new(wake());
    let (window, patches) = Channel::pair().unwrap();
    let watched = window.as_fd().try_clone_to_owned().unwrap();
    let opener = opener();
    let mut hosted = Hosted::new(
        bus.launched(
            &route,
            Spec::new(OPENER, route.cluster_id.to_string(), 1, "ada"),
            &opener,
        ),
        connection,
        (store, content),
        Arc::new(opener),
        &kept,
        Box::new(ChannelTransport::new(window).unwrap()),
        (&Rc::new(Phrases::new("en-US")), host.formats()),
        wake(),
    );
    hosted.open_file(runtime_portal::process_link::OpenedFile {
        hash,
        name: Some(name.to_owned()),
    });
    host.add(hosted, Some(watched));
    let window = Window::over(ChannelTransport::new(patches).unwrap());
    drop(sent);
    (host, window)
}

/// What the opener's panel says after its action ran.
fn opener_said(host: &TilolangProcess) -> String {
    let instance = sole_hosted(&host);
    let live = instance.instance().host().expect("the instance's host");
    let root = live.root_of(OPENER).expect("the opener's root");
    match live.runtime().read(&root, "said").unwrap() {
        Value::Text(said) => said,
        other => panic!("the panel's said reads as {other:?}"),
    }
}

/// `File.open(file)` in an action the window was opened with asks the session which app opens the
/// file's kind, by the content's bytes and its name, and opens it there: the address travels, as
/// it does for a file a window hands another app.
#[test]
fn a_file_an_action_holds_opens_in_the_app_that_opens_its_kind() {
    let stub = ToolsStub::new(vec![
        listing(Some("so.tilo.lang.reader")),
        runtime_interface::tools::ToolReply {
            accepted: true,
            message: "opened".into(),
            ..runtime_interface::tools::ToolReply::default()
        },
    ]);
    let (mut host, mut window) = opening_with(&stub, b"# Plan\n", "plan.md");
    settle(&mut host, &mut window);
    assert_eq!(opener_said(&host), "opened");
    let asked = stub.asked();
    assert_eq!(
        asked.len(),
        2,
        "the kind is asked, then the open: {asked:?}"
    );
    assert!(
        matches!(
            &asked[0],
            runtime_interface::tools::ToolIntent::DocumentApps { path } if path == "file.md"
        ),
        "the kind a Markdown file is, asked by its name: {:?}",
        asked[0]
    );
    match &asked[1] {
        runtime_interface::tools::ToolIntent::OpenContent { name, hash, app } => {
            assert_eq!(name, "plan.md");
            assert_eq!(app, "so.tilo.lang.reader");
            assert_eq!(hash.len(), 64, "the address of the bytes: {hash}");
        }
        other => panic!("the file opens as content in the app that opens its kind: {other:?}"),
    }
}

/// A file no app here opens is a failure the action sees, with what to do about it.
#[test]
fn a_file_no_app_opens_says_so() {
    let stub = ToolsStub::new(vec![listing(None)]);
    let (mut host, mut window) = opening_with(&stub, b"# Plan\n", "plan.md");
    settle(&mut host, &mut window);
    assert_eq!(
        opener_said(&host),
        "nothing on this computer opens `plan.md`",
        "the person reads which file nothing opens"
    );
    assert_eq!(
        stub.asked().len(),
        1,
        "nothing is opened once nothing opens it"
    );
}

/// A session that refuses the open — the app's package did not declare `files.open` — is a failure
/// the action sees, in the session's own words.
#[test]
fn an_open_the_session_refuses_says_why() {
    let refused = "a file is opened by Files, or by an app that declares files.open";
    let stub = ToolsStub::new(vec![
        listing(Some("so.tilo.lang.reader")),
        runtime_interface::tools::ToolReply {
            accepted: false,
            message: refused.into(),
            ..runtime_interface::tools::ToolReply::default()
        },
    ]);
    let (mut host, mut window) = opening_with(&stub, b"# Plan\n", "plan.md");
    settle(&mut host, &mut window);
    assert_eq!(opener_said(&host), refused);
}

/// The note `target` names stands under, as the instance's runtime reads it.
fn parent_of(host: &TilolangProcess, target: &patch::ResourceRef) -> Option<String> {
    let instance = sole_hosted(&host).instance();
    let resource = tilolang_tilo::instance::wire::runtime_resource(target).unwrap();
    match instance
        .host()
        .unwrap()
        .runtime()
        .read(&resource, "parent")
        .unwrap()
    {
        Value::Opt(Some(held)) => match *held {
            Value::Ref(note) => Some(note.target.id_string()),
            other => panic!("a parent is a note, not {other:?}"),
        },
        Value::Opt(None) => None,
        other => panic!("a note's parent is {other:?}"),
    }
}

/// A note an action the person chose makes opens where the window shows it: the window's own
/// "New sub-note" makes a note under the one open, and the window turns to the note it made — its
/// page beside the tree — as a press of the action that made it.
#[test]
fn a_note_an_action_made_opens_where_the_window_shows_it() {
    let (mut host, mut window, _sent, _inbox, _route) = running_app("ada", NOTES, notes());
    settle(&mut host, &mut window);
    press_new_note(&mut window);
    settle(&mut host, &mut window);
    let above = window
        .in_place
        .clone()
        .expect("the first note shows beside the tree");
    // The action the window's bar and palette offer: a note under the note the window shows.
    let address = sole_hosted(&host)
        .published()
        .iter()
        .find(|action| action.action_label == "New sub-note")
        .expect("New sub-note is published")
        .address
        .clone();
    window.invoke_pressed(address);
    settle(&mut host, &mut window);
    let made = window
        .in_place
        .clone()
        .expect("the note the action made shows beside the tree");
    assert_ne!(
        made.id, above.id,
        "the window turns to the note the action made"
    );
    assert_eq!(
        parent_of(&host, &made).as_deref(),
        Some(above.id.as_str()),
        "the note made stands under the note that was open"
    );
}

/// The tags the note `note` carries, as the runtime reads them.
fn tags_of(host: &TilolangProcess, note: &patch::ResourceRef) -> Vec<String> {
    let notes = sole_hosted(&host).instance();
    let live = notes.host().expect("the runtime");
    let resource = tilolang_tilo::instance::wire::runtime_resource(note).unwrap();
    match live
        .runtime()
        .read(&resource, "tags")
        .expect("the note's tags")
    {
        Value::List(tags) => tags
            .iter()
            .filter_map(|tag| tag.as_text().map(str::to_owned))
            .collect(),
        other => panic!("a note's tags read as {other:?}"),
    }
}

/// A form asking for a required text does not read whole while it is empty: pressing its
/// button before the person typed files nothing, and the words typed after it are the answer.
#[test]
fn a_form_asking_for_a_required_text_takes_it_before_it_answers() {
    let (mut host, mut window, _sent, _inbox, _route) = running_app("ada", NOTES, notes());
    settle(&mut host, &mut window);
    press_new_note(&mut window);
    settle(&mut host, &mut window);
    let note = window
        .in_place
        .clone()
        .expect("the press showed the note beside the list");
    let address = sole_hosted(&host)
        .published()
        .iter()
        .find(|action| action.action_label == "Tag…")
        .expect("Tag… is published")
        .address
        .clone();
    window.invoke_pressed(address);
    settle(&mut host, &mut window);
    let form = window.form.as_ref().expect("the action asks for a tag");
    assert!(
        !form.ready,
        "a form asking a required text is not whole yet"
    );
    submit_form(&mut window);
    settle(&mut host, &mut window);
    assert!(
        tags_of(&host, &note).is_empty(),
        "submitting nothing files nothing"
    );
    type_into(&mut window, "form~tag", "travel");
    settle(&mut host, &mut window);
    assert!(
        window.form.as_ref().is_some_and(|form| form.ready),
        "the form reads whole once the words are in it"
    );
    submit_form(&mut window);
    settle(&mut host, &mut window);
    assert_eq!(
        tags_of(&host, &note),
        ["travel"],
        "the words the person typed are the tag"
    );
}

struct HostedAgreementHost {
    host: TilolangProcess,
    window: Window,
}

impl tilolang_tilo::instance::testing::AgreementHost for HostedAgreementHost {
    fn name(&self) -> &'static str {
        "HostPlatform"
    }

    fn set_formats(&mut self, formats: tilo_formats::RegionFormats) {
        let _ = self.host.set_formats(formats);
    }

    fn set_person_language(&mut self, locale: &str) {
        let _ = self
            .host
            .instances_mut()
            .next()
            .expect("the probe runs")
            .speak(locale);
    }

    fn invoke(
        &mut self,
        actor: &tilolang_tilo::runtime::Actor,
        action_id: &str,
        mut args: Vec<Value>,
    ) {
        let hosted = self.host.instances().next().expect("the probe runs");
        let live = hosted.instance().host().expect("the runtime");
        let entry = live
            .root_of(tilolang_tilo::instance::testing::PROBE_APP)
            .expect("the probe root");
        args.insert(0, Value::resource(&entry));
        live.runtime()
            .invoke_action(actor, (action_id, args))
            .expect("the probe action runs");
    }

    fn sync_and_read(&mut self) -> patch::Node {
        settle(&mut self.host, &mut self.window);
        self.window.root.clone().expect("the hosted root is shown")
    }
}

/// A hosted window agrees with every other host on the shared table of dates, times, clocks,
/// week starts and German typed dates.
#[test]
fn a_hosted_window_agrees_with_every_other_host_on_the_shared_table() {
    use tilolang_tilo::instance::testing::{PROBE_APP, assert_platform_agrees, compile_probe};

    let (compiled, actions) = compile_probe();
    let probe_bundle = Bundle::new(&compiled, []);
    tilo_clock::testing::with_wall(tilolang_tilo::instance::testing::pinned_wall(), || {
        let (host, window, _sent, _inbox, _route) = running_app("ada", PROBE_APP, probe_bundle);
        let mut harness = HostedAgreementHost { host, window };
        settle(&mut harness.host, &mut harness.window);
        assert_platform_agrees(&mut harness, &actions);
    });
}

/// A German person launching an English-only hosted app (`Spec::language = "de-DE"`): the window
/// speaks English ("Today"), and a date typed in German words ("Freitag") is read.
#[test]
fn a_german_person_in_an_english_only_hosted_app_sees_english_and_parses_german_dates() {
    use tilolang_tilo::instance::testing::{
        PROBE_APP, change_mark_said, compile_probe, pinned_wall, tree_text, utc_zone,
    };
    use tilolang_tilo::runtime::Actor;
    use tilolang_tilo::runtime::ids::MemberId;

    struct ZoneGuard;
    impl Drop for ZoneGuard {
        fn drop(&mut self) {
            tilo_local_time::install(None);
        }
    }

    let (compiled, actions) = compile_probe();
    let probe_bundle = Bundle::new(&compiled, []);
    tilo_clock::testing::with_wall(pinned_wall(), || {
        tilo_local_time::install(Some(utc_zone()));
        let _zone = ZoneGuard;

        let route = RouteSpec::app(PROBE_APP, uuid::Uuid::new_v4());
        let mut host = TilolangProcess::new(wake());
        let attributes = spec(1, "ada", &route).in_language("de-DE");
        let (mut german_window, _sent, _inbox) = instance_on(
            &mut host,
            attributes,
            probe_bundle,
            &route,
            Rc::default(),
            &Rc::default(),
        );
        settle(&mut host, &mut german_window);
        {
            let hosted = sole_hosted(&host);
            let live = hosted.instance().host().expect("runtime");
            let entry = live.root_of(PROBE_APP).expect("root");
            let grace = Actor::Member(MemberId::person("grace"));
            let ada = Actor::Member(MemberId::person("ada"));
            // Ada invokes `read_day` before Grace's `set_day` so Grace's write remains the
            // unseen change shown by `ui.ChangeMark(e)`.
            live.runtime()
                .invoke_action(
                    &ada,
                    (
                        actions.read_day.as_str(),
                        vec![Value::resource(&entry), Value::text("Freitag")],
                    ),
                )
                .expect("ada parses Freitag");
            live.runtime()
                .invoke_action(
                    &grace,
                    (
                        actions.set_day.as_str(),
                        vec![Value::resource(&entry), Value::text("2026-06-30")],
                    ),
                )
                .expect("grace sets today");
        }
        settle(&mut host, &mut german_window);
        let root = german_window.root.as_ref().expect("root shown");
        let said = change_mark_said(root).unwrap_or_default();
        assert_eq!(
            said, "moved it to Today",
            "English-only hosted app speaks English for a German person"
        );
        let rendered = tree_text(root);
        assert!(
            rendered.contains("parsed:2026-10-30"),
            "German 'Freitag' is parsed in an English-only hosted app: `{rendered}`"
        );
    });
}

/// Switching language on a translated hosted package moves `words_revision` and republishes
/// action labels in the new language.
#[test]
fn a_hosted_window_advances_words_revision_and_republishes_translated_labels() {
    let (mut notes_host, mut notes_window, _sent, _inbox, _route) =
        running_app("ada", NOTES, notes());
    settle(&mut notes_host, &mut notes_window);
    let rev_en = {
        let hosted = sole_hosted(&notes_host);
        assert!(
            hosted
                .published()
                .iter()
                .any(|action| action.action_label == "New note"),
            "notes publishes English labels initially"
        );
        hosted
            .instance()
            .host()
            .expect("notes runtime")
            .runtime()
            .words()
            .revision()
    };
    assert!(
        sole_hosted_mut(&mut notes_host).speak("de-DE"),
        "notes ships German, so speaking de-DE switches its language"
    );
    settle(&mut notes_host, &mut notes_window);
    let hosted = sole_hosted(&notes_host);
    let rev_de = hosted
        .instance()
        .host()
        .expect("notes runtime")
        .runtime()
        .words()
        .revision();
    assert_ne!(
        rev_de, rev_en,
        "speaking another language advances words_revision"
    );
    let labels: Vec<&str> = hosted
        .published()
        .iter()
        .map(|action| action.action_label.as_str())
        .collect();
    assert!(
        labels.contains(&"Neue Notiz") && !labels.contains(&"New note"),
        "published action labels update to German when words_revision moves: {labels:?}"
    );
}

const SOUNDCHECK: &str = "so.tilo.lang.soundcheck";

/// A package that reads a field of the device's sound and asks the device to mute it: the
/// session publishes both, so the app holds neither.
const SOUNDCHECK_SOURCE: &str = r#"app so.tilo.lang.soundcheck "Sound check" (icon: .hash, category: .utility)

use so.tilo.device as device

type Panel {
    /// How many times the person asked for more.
    presses: Int merge counter
}

root Panel

default view panel for Panel

view panel(p: Panel) {
    std.page(p) {
        ui.Text(if device.sound.muted { "Muted" } else { "On" }, role: .title)
        ui.Button("Mute") {
            on press: device.toggle_muted(device.sound)
        }
        ui.Text("Pressed {p.presses}", numeric: true)
    }
}
"#;

/// The session's published resources as a test plays them: the readings a test hands in, and the
/// changes it was asked for.
#[derive(Default)]
struct Published {
    queued: std::sync::Mutex<BTreeMap<String, std::collections::VecDeque<Seen>>>,
    wakes: std::sync::Mutex<BTreeMap<String, tilo_wake::WakeHandle>>,
    invoked: std::sync::Mutex<Vec<(String, String)>>,
}

impl Published {
    /// Install this stand-in as where the platform's roots are read, once, and hand it back.
    fn install() -> Arc<Self> {
        static INSTALLED: std::sync::OnceLock<Arc<Published>> = std::sync::OnceLock::new();
        INSTALLED
            .get_or_init(|| {
                let published = Arc::new(Published::default());
                tilolang_tilo::platform_apps::install(Box::new(TestSession(Arc::clone(
                    &published,
                ))));
                published
            })
            .clone()
    }

    /// The session publishes `reading` of `resource`, waking the views that read it.
    fn publish(&self, resource: &str, reading: &str) {
        self.deliver(resource, Seen::Reading(reading.to_owned()));
    }

    /// No service is up for `resource` yet: what the watch answers before anything publishes it,
    /// and it stays on for the reading that comes.
    fn pending(&self, resource: &str) {
        self.deliver(resource, Seen::Pending);
    }

    /// The session cannot read `resource`, and says why: what the watch of a service that does
    /// not publish it answers.
    fn fail(&self, resource: &str, why: &str) {
        self.deliver(resource, Seen::Unreadable(why.to_owned()));
    }

    fn deliver(&self, resource: &str, reading: Seen) {
        self.queued
            .lock()
            .unwrap()
            .entry(resource.to_owned())
            .or_default()
            .push_back(reading);
        if let Some(wake) = self.wakes.lock().unwrap().get(resource) {
            wake.wake();
        }
    }

    /// The resources the app's views asked the session to follow, by the address it was asked
    /// with.
    fn followed(&self) -> Vec<String> {
        self.wakes.lock().unwrap().keys().cloned().collect()
    }

    /// The changes asked of the session, as `(resource, action)`.
    fn invoked(&self) -> Vec<(String, String)> {
        self.invoked.lock().unwrap().clone()
    }
}

/// [`Published`] as the source the process reads the platform's roots through.
struct TestSession(Arc<Published>);

impl tilolang_tilo::platform_apps::PublishedSource for TestSession {
    fn follow(
        &self,
        resource: &str,
        wake: tilo_wake::WakeHandle,
    ) -> Result<Box<dyn tilolang_tilo::platform_apps::Reading>, String> {
        self.0
            .wakes
            .lock()
            .unwrap()
            .insert(resource.to_owned(), wake);
        Ok(Box::new(Followed {
            published: Arc::clone(&self.0),
            resource: resource.to_owned(),
        }))
    }

    fn invoke(
        &self,
        resource: &str,
        action: &str,
        _arguments: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<(), String> {
        self.0
            .invoked
            .lock()
            .unwrap()
            .push((resource.to_owned(), action.to_owned()));
        Ok(())
    }
}

/// One followed resource: the readings [`Published`] queued for it.
struct Followed {
    published: Arc<Published>,
    resource: String,
}

impl tilolang_tilo::platform_apps::Reading for Followed {
    fn latest(&self) -> Option<Seen> {
        self.published
            .queued
            .lock()
            .unwrap()
            .get_mut(&self.resource)?
            .pop_front()
    }
}

/// The button `label` words, as the key it fires from and the event it fires.
fn button_labelled(window: &Window, label: &str) -> (String, String) {
    let button = buttons(window)
        .into_iter()
        .find(|button| {
            button
                .props
                .values()
                .any(|value| format!("{value:?}").contains(label))
        })
        .unwrap_or_else(|| panic!("the window shows a `{label}` button: {}", shown(window)));
    let event = button
        .events
        .keys()
        .next()
        .expect("the button fires")
        .clone();
    (button.key.clone(), event)
}

fn buttons(window: &Window) -> Vec<&patch::Node> {
    fn walk<'a>(node: &'a patch::Node, out: &mut Vec<&'a patch::Node>) {
        if node.kind == "ui.Button" {
            out.push(node);
        }
        for child in &node.children {
            walk(child, out);
        }
    }
    let mut found = Vec::new();
    walk(window.root.as_ref().expect("the root is shown"), &mut found);
    found
}

/// A package that reads the device's published sound and whose press is the device's own verb:
/// the session's readings reach its views, a new one runs them again, and the press is asked of
/// the session, not recorded here.
#[test]
fn a_platform_packages_reading_reaches_the_app_and_its_verb_goes_to_the_session() {
    let published = Published::install();
    let platform = tilolang_tilo::platform::platform_packages().unwrap();
    let compiled = compile(SOUNDCHECK_SOURCE, &tilolang::IdsLock::new(), &platform)
        .unwrap_or_else(|diagnostics| panic!("the sound check compiles: {diagnostics:#?}"));
    let (mut host, mut window, _sent, _inbox, _route) =
        running_app("ada", SOUNDCHECK, Bundle::new(&compiled, []));

    // The session publishes the sound muted, and the window that opens reads it.
    published.publish("sound", r#"{"muted":true}"#);
    settle(&mut host, &mut window);
    assert!(
        shown(&window).contains("Muted"),
        "the session's reading renders: {}",
        shown(&window)
    );

    // A second reading runs the view again without the person pressing anything.
    published.publish("sound", r#"{"muted":false}"#);
    settle(&mut host, &mut window);
    assert!(
        shown(&window).contains("On") && !shown(&window).contains("Muted"),
        "the new reading renders: {}",
        shown(&window)
    );

    // The press is the device's verb, asked of the session.
    let (key, event) = button_labelled(&window, "Mute");
    window.fire(key, event);
    settle(&mut host, &mut window);
    tilo_test_env::wait_until("the mute reached the session", || {
        published.invoked() == [("sound".to_owned(), "toggle-muted".to_owned())]
    });
}

const HISTORY: &str = "so.tilo.lang.history";

/// A package that reads the workspace's activity and marks a change seen: the session publishes
/// both, as it does the device's sound.
const HISTORY_SOURCE: &str = r#"app so.tilo.lang.history "History" (icon: .hash, category: .utility)

use so.tilo.history as activity

type Panel {
    /// What the person marked.
    seen: Int merge counter
}

root Panel

default view panel for Panel

view panel(p: Panel) {
    std.page(p) {
        if let feed = activity.history.feed {
            if let newest = feed.entries.first() {
                ui.Text(newest.summary, role: .title)
            }
        }
        ui.Button("Seen") {
            on press: activity.mark_viewed(activity.history, entries: ["00112233445566778899aabbccddeeff"], later: false)
        }
        ui.Text("Seen {p.seen}", numeric: true)
    }
}
"#;

/// A workspace's activity is a platform package too: its feed reaches the app that reads it, and
/// the app's press is the activity's own verb, asked of the session.
#[test]
fn the_workspaces_activity_reaches_the_app_that_reads_it() {
    let published = Published::install();
    let platform = tilolang_tilo::platform::platform_packages().unwrap();
    let compiled = compile(HISTORY_SOURCE, &tilolang::IdsLock::new(), &platform)
        .unwrap_or_else(|diagnostics| panic!("the history package compiles: {diagnostics:#?}"));
    let (mut host, mut window, _sent, _inbox, _route) =
        running_app("ada", HISTORY, Bundle::new(&compiled, []));

    published.publish(
        "workspace.activity",
        r#"{"feed":{"workspace":"Home","scope":"this-workspace","total":1,"entries":[{"id":"00112233445566778899aabbccddeeff","author":{"name":"Ada","rgb":[200,120,90],"identity":"ada","relation":"reader","on_behalf_of":null,"for_reader":true,"task":null},"kind":"text","at_ms":1700000000000,"summary":"Renamed a note","app":"Notes","resource":null,"group":null,"redacted":false,"refused":[]}],"groups":[],"people":["Ada"],"lenses":[],"pending":false,"mutations":true,"unread":[],"capped":0}}"#,
    );
    settle(&mut host, &mut window);
    assert!(
        shown(&window).contains("Renamed a note"),
        "the activity's reading renders: {}",
        shown(&window)
    );

    let (key, event) = button_labelled(&window, "Seen");
    window.fire(key, event);
    settle(&mut host, &mut window);
    tilo_test_env::wait_until("marking it seen reached the session", || {
        published
            .invoked()
            .contains(&("workspace.activity".to_owned(), "mark-viewed".to_owned()))
    });
}

const ACTIVITY: &str = "so.tilo.activity";

/// The Activity app itself marks what it showed as seen: a person's press on its own control is
/// the activity's verb, asked of the session with the changes the briefs named.
#[test]
fn the_activity_app_marks_what_it_showed_as_seen() {
    let published = Published::install();
    let platform = tilolang_tilo::platform::platform_packages().unwrap();
    let lock =
        tilolang::IdsLock::parse(include_str!("../../../../apps/tl/activity/app.ids")).unwrap();
    let compiled = compile(
        include_str!("../../../../apps/tl/activity/app.tl"),
        &lock,
        &platform,
    )
    .unwrap_or_else(|diagnostics| panic!("the activity app compiles: {diagnostics:#?}"));
    let (mut host, mut window, _sent, _inbox, _route) =
        running_app("ada", ACTIVITY, Bundle::new(&compiled, []));
    published.publish(
        "workspace.activity",
        r#"{"summary":{"workspace":"Home","away":true,"pending":false,"sources_available":false,"briefs":[{"title":"Tidied the notes","detail":"Renamed three notes.","authors":[],"apps":["Notes"],"resources":[],"changes":3,"actions":[],"first_ms":1700000000000,"last_ms":1700000060000,"entries":["00112233445566778899aabbccddeeff"]}]}}"#,
    );
    settle(&mut host, &mut window);
    assert!(
        shown(&window).contains("Tidied the notes"),
        "the summary renders: {}",
        shown(&window)
    );

    let (key, event) = button_labelled(&window, "Mark as viewed");
    window.fire(key, event);
    settle(&mut host, &mut window);
    tilo_test_env::wait_until("the briefs' changes are marked seen", || {
        published
            .invoked()
            .contains(&("workspace.activity".to_owned(), "mark-viewed".to_owned()))
    });
}

const INVOKED: &str = "so.tilo.lang.invoked";

/// A package that lists a workspace's invocations with a query: the app that answers them
/// publishes the listing, and this window follows it from the session.
const INVOKED_SOURCE: &str = r#"app so.tilo.lang.invoked "Invoked" (icon: .hash, category: .utility)

use tilo.invocations as invocations

type Panel {
    /// How many times the person asked for the list again.
    presses: Int merge counter
}

root Panel

default view panel for Panel

view panel(p: Panel) {
    std.page(p) {
        if let why = unreadable(query(invocations.Invocation)) {
            std.unreadable_row("The invocations could not be read", why)
        } else {
            for call in query(invocations.Invocation) {
                ui.Text(call.title ?? "Untitled")
            }
        }
    }
}
"#;

/// The reading of the invocations listing, holding one invocation titled `title`.
fn invocation(title: &str) -> String {
    serde_json::json!({
        "items": [{
            "id": "i-1",
            "calls": ["c-1"],
            "title": title,
            "status": "ended",
            "started_ms": 1_700_000_000_000_i64,
            "changes": 1,
            "undone": 0,
            "records": [],
            "undoable": true,
            "recorded": true,
            "remembered": true,
            "by": {"name": "Ada", "kind": "person", "id": null},
        }]
    })
    .to_string()
}

/// Another app's published listing is followed where that app publishes it, and its records reach
/// the view that queries them: the watch names the app, never the `*` its records are named by.
#[test]
fn another_apps_published_listing_reaches_the_view_that_queries_it() {
    let published = Published::install();
    let platform = tilolang_tilo::platform::platform_packages().unwrap();
    let compiled = compile(INVOKED_SOURCE, &tilolang::IdsLock::new(), &platform)
        .unwrap_or_else(|diagnostics| panic!("the invocations reader compiles: {diagnostics:#?}"));
    let (mut host, mut window, _sent, _inbox, _route) =
        running_app("ada", INVOKED, Bundle::new(&compiled, []));
    settle(&mut host, &mut window);
    assert_eq!(
        published.followed(),
        vec!["tilo.invocations".to_owned()],
        "the listing is followed at the app that publishes it"
    );
    published.publish("tilo.invocations", &invocation("Tidy the inbox"));
    settle(&mut host, &mut window);
    assert!(
        shown(&window).contains("Tidy the inbox"),
        "the listing's records render: {}",
        shown(&window)
    );
}

/// An app the session cannot reach publishes no listing: the view says why where its records would
/// stand, and the window that showed it is not a window that failed to open.
#[test]
fn a_listing_no_service_publishes_reads_unreadable_in_the_view_and_opens() {
    let published = Published::install();
    let platform = tilolang_tilo::platform::platform_packages().unwrap();
    let compiled = compile(INVOKED_SOURCE, &tilolang::IdsLock::new(), &platform)
        .unwrap_or_else(|diagnostics| panic!("the invocations reader compiles: {diagnostics:#?}"));
    let (mut host, mut window, _sent, _inbox, _route) =
        running_app("ada", INVOKED, Bundle::new(&compiled, []));
    published.fail("tilo.invocations", "No service publishes tilo.invocations.");
    settle(&mut host, &mut window);
    let rendered = shown(&window);
    assert!(
        rendered.contains("The invocations could not be read"),
        "the view says what could not be read: {rendered}"
    );
    assert!(
        rendered.contains("No service publishes tilo.invocations."),
        "the view says why: {rendered}"
    );
    assert!(
        sole_hosted(&host).instance().open_failed().is_none(),
        "an unreadable listing is no app that failed to open"
    );
}

/// A listing whose first reading is still on its way is no failure: the watch answers that no
/// service is up for it yet, the view draws nothing where the records would be rather than
/// saying it could not be read, and the reading that comes fills the list.
#[test]
fn a_listings_first_reading_held_back_shows_no_unreadable_row() {
    let published = Published::install();
    // The watch's first answer, before its app published anything: pending, not failed.
    published.pending("tilo.invocations");
    let platform = tilolang_tilo::platform::platform_packages().unwrap();
    let compiled = compile(INVOKED_SOURCE, &tilolang::IdsLock::new(), &platform)
        .unwrap_or_else(|diagnostics| panic!("the invocations reader compiles: {diagnostics:#?}"));
    let (mut host, mut window, _sent, _inbox, _route) =
        running_app("ada", INVOKED, Bundle::new(&compiled, []));
    settle(&mut host, &mut window);
    let held = shown(&window);
    assert!(
        !held.contains("The invocations could not be read"),
        "nothing is known of the listing yet, so the view says nothing of it: {held}"
    );
    assert!(
        !held.contains("No service publishes"),
        "a reading still on its way is no failure: {held}"
    );
    assert!(
        sole_hosted(&host).instance().open_failed().is_none(),
        "the window opened while its listing was pending"
    );
    published.publish("tilo.invocations", &invocation("Tidy the inbox"));
    settle(&mut host, &mut window);
    assert!(
        shown(&window).contains("Tidy the inbox"),
        "the reading that came fills the list: {}",
        shown(&window)
    );
}

/// A component's contributed find, answered by the app's own process: it answers its matches
/// with no window showing the document, and refuses a step or a close it has none to keep.
#[test]
fn a_contributed_find_answers_without_a_window_and_refuses_a_step_it_has_none_for() {
    let (app, bundle) = shipped(&shipped_dir().join("notes"));
    let (mut host, sent, inbox, _workspace) = running_with_no_view("ada", &app, bundle);
    settle_with_no_view(&mut host);
    let new_note = published_as(&host, "New note");
    // The notebook's one action, given a note whose body holds the words the find looks for.
    let made = {
        let arguments = serde_json::json!({
            "title": "Cargo",
            "body": "Ship the boat. Ship the crew.",
        });
        deliver_with(&inbox, 1, &new_note, &arguments, "ada");
        settle_with_no_view(&mut host);
        answered(&sent, 1).expect("the note was made")
    };
    let tilo_actions::InvocationUpdate::Succeeded { output, .. } = made else {
        panic!("the note was made: {made:?}");
    };
    let value = output.value.expect("the note as data");
    let id = value
        .get("id")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_else(|| panic!("the note's id: {value}"));
    let note = tilo_actions::ActionAddress::new(format!("tl:{app}:{id}"), "find");

    // Find with no window: what it found, how many, and the first of them current.
    deliver_with(
        &inbox,
        2,
        &note,
        &serde_json::json!({ "query": "Ship" }),
        "ada",
    );
    settle_with_no_view(&mut host);
    let found = answered(&sent, 2).expect("the find answered");
    let tilo_actions::InvocationUpdate::Succeeded { output, .. } = found else {
        panic!("the find answered: {found:?}");
    };
    let state: serde_json::Value = serde_json::from_str(
        output
            .value
            .as_ref()
            .and_then(|v| v.as_str())
            .unwrap_or_default(),
    )
    .unwrap_or_else(|error| panic!("the find's answer reads: {error}"));
    assert_eq!(state["total"], 2, "the note holds the words twice: {state}");
    assert_eq!(
        state["current"], 1,
        "the first match is the one it stands on"
    );
    assert_eq!(
        state["acts_on"], "document",
        "a document's matches are stepped"
    );
    assert_eq!(
        state["matches"][1]["block"], 0,
        "both matches stand in the note's one paragraph: {state}"
    );

    // Step and close belong to a window, and this app runs none: each is refused with a reason a
    // person reads.
    for (id, action, arguments) in [
        (3, "find_step", serde_json::json!({ "forward": true })),
        (4, "find_close", serde_json::json!({})),
        (5, "replace_all", serde_json::json!({ "with": "Launch" })),
    ] {
        let address = tilo_actions::ActionAddress::new(note.resource.clone(), action);
        deliver_with(&inbox, id, &address, &arguments, "ada");
        settle_with_no_view(&mut host);
        let answer = answered(&sent, id).unwrap_or_else(|| panic!("{action} answered"));
        let said = format!("{answer:?}");
        assert!(
            matches!(answer, tilo_actions::InvocationUpdate::Failed { .. }),
            "{action} is refused: {said}"
        );
        assert!(
            said.contains("action_unavailable")
                || said.contains("nothing is found")
                || said.contains("no window"),
            "{action} names why: {said}"
        );
    }
}

/// Deliver the call of `address` with `arguments` to the instance, as the broker does.
fn deliver_with(
    inbox: &Inbox,
    id: u64,
    address: &tilo_actions::ActionAddress,
    arguments: &serde_json::Value,
    person: &str,
) {
    inbox.borrow_mut().push_back(CollabEvent::Invocation {
        role: None,
        id,
        invocation: tilo_actions::InvocationId::new(),
        resource: address.resource.clone(),
        action: address.action.clone(),
        argument: Some(format!(
            "{}{arguments}",
            tilo_actions::ARGUMENTS_JSON_PREFIX
        )),
        actor: tilo_actions::MemberId::person(person).into(),
        context: None,
    });
}

/// A composer view whose `on submit` invokes a foreign action followed by
/// `.then(set(draft, RichText("")))` (as `std.composer` in Assistant does):
/// - `ReceiptStatus::Accepted` must trigger `Observe` so the view hears the foreign call finish.
/// - A failed foreign call must keep the unsent draft intact.
/// - A succeeded foreign call must run `.then(set(draft, RichText("")))` and send an empty
///   `ToUi::Bound` to clear the composer.
/// - A repeated submit afterwards sends only the fresh text.
#[test]
#[allow(
    clippy::too_many_lines,
    reason = "end-to-end composer foreign send, failure retention, and clear sequence"
)]
fn a_composer_foreign_send_observes_completion_keeps_draft_on_failure_and_clears_on_success() {
    let _ = tracing_subscriber::fmt().with_test_writer().try_init();
    let chat_source = r#"
app so.tilo.chat_stub "Chat Stub"

type Conversations {
    title: Text = "Chat"
}

root conversations: Conversations

action write_to(all: Conversations, body: RichText) {
    all.title = "sent"
}

view window(all: Conversations) {
    ui.Text(all.title)
}

default view window for Conversations
"#;
    let chat = compile(chat_source, &tilolang::IdsLock::default(), &[])
        .unwrap_or_else(|e| panic!("chat stub compiles: {e:?}"));

    let app_source = r#"
app so.tilo.composer_stub "Composer Stub"
use so.tilo.chat_stub as chat

type Desk {
    name: Text = "Desk"
}

root desk: Desk

view window(d: Desk) {
    state typed: RichText = RichText("")
    stack {
        ui.RichInput(bind: typed, placeholder: "Ask your assistant") {
            on submit: chat.write_to(chat.conversations, typed).then(set(typed, RichText("")))
        }
    }
}

default view window for Desk
"#;
    let compiled = compile(
        app_source,
        &tilolang::IdsLock::default(),
        std::slice::from_ref(&chat.meta),
    )
    .unwrap_or_else(|e| panic!("composer stub compiles: {e:?}"));
    let bundle = Arc::new(Bundle::new(&compiled, [&chat]));

    let app = "so.tilo.composer_stub".to_owned();
    let route = RouteSpec::app(&app, uuid::Uuid::new_v4());
    let bus: Rc<Bus> = Rc::default();
    let broker = Broker::on(&bus, route.clone(), "ada");
    let (sent, inbox) = (broker.sent(), broker.inbox());
    let (manager, _) = connect_hello(broker, &route, "ada");
    let content = tilo_content::ContentStore::memory();
    let kept = tilolang_process::hosted::Kept {
        content: Some(content.clone()),
        chooser: None,
        clipboard: None,
        thumbnails: None,
        tools: None,
        engine: None,
        presence: None,
    };
    let connection = Connection::new(manager).expect("the connection joined its route");
    let store = ResourceStore::new(Rc::new(connection.port(None)));
    let mut host = TilolangProcess::new(wake());
    let (ours, theirs) = Channel::pair().unwrap();
    let watched = ours.as_fd().try_clone_to_owned().unwrap();
    let mut spec = Spec::new(&app, route.cluster_id.to_string(), 1, "ada");
    spec.installed
        .insert("so.tilo.chat_stub".to_owned(), String::new());
    let hosted = Hosted::new(
        bus.launched(&route, spec, &bundle),
        connection,
        (store, content),
        Arc::clone(&bundle),
        &kept,
        Box::new(ChannelTransport::new(ours).unwrap()),
        (&Rc::new(Phrases::new("en-US")), host.formats()),
        wake(),
    );
    host.add(hosted, Some(watched));
    let mut window = Window::over(ChannelTransport::new(theirs).unwrap());
    settle(&mut host, &mut window);

    let input_key = window
        .root
        .as_ref()
        .expect("root tree")
        .of_kind("ui.RichInput")
        .first()
        .expect("composer rich input")
        .key
        .clone();
    let target = window.root_target.clone().expect("root target");

    let rich_of = |text: &str| {
        if text.is_empty() {
            patch::rich::RichText::default()
        } else {
            patch::rich::RichText {
                blocks: vec![patch::rich::Block {
                    kind: "paragraph".to_owned(),
                    text: text.to_owned(),
                    ..patch::rich::Block::default()
                }],
                ..patch::rich::RichText::default()
            }
        }
    };
    let bound_text = |window: &Window| -> String {
        match window.bound.get(&input_key) {
            Some(patch::Value::Rich(rich)) => rich
                .blocks
                .iter()
                .map(|b| b.text.as_str())
                .collect::<String>(),
            other => panic!("composer bound value is Rich: {other:?}"),
        }
    };
    let observed = |sent: &Sent, invocation: tilo_actions::InvocationId| {
        sent.borrow().iter().any(|request| {
            matches!(
                request,
                CollabRequest::RemoteAction {
                    message: tilo_actions::remote::RemoteActionMessage::Observe {
                        invocation: seen,
                        ..
                    },
                    ..
                } if *seen == invocation
            )
        })
    };

    // 1. Type first prompt and submit: foreign call goes out, Accepted must trigger Observe,
    //    and a Failed completion must keep the unsent draft intact.
    window.send(&[
        ToApp::EditRich {
            level: Level::Root,
            target: target.clone(),
            key: input_key.clone(),
            edits: patch::rich::RichEdits {
                base: rich_of(""),
                now: rich_of("What can you do?"),
                record: false,
                accepted: false,
            },
            gesture: None,
            taken_at: None,
        },
        ToApp::Fire {
            level: Level::Root,
            key: input_key.clone(),
            event: "submit".to_owned(),
            value: None,
            gesture: None,
        },
    ]);
    settle(&mut host, &mut window);

    let first_call = child_sent(&sent).expect("first foreign write_to sent");
    assert_eq!(first_call.target.address.action, "write_to");
    assert_eq!(bound_text(&window), "What can you do?");

    inbox.borrow_mut().push_back(CollabEvent::RemoteAction {
        message: tilo_actions::remote::RemoteActionMessage::Receipt(
            tilo_actions::remote::InvocationReceipt {
                invocation: first_call.invocation,
                status: tilo_actions::remote::ReceiptStatus::Accepted,
            },
        ),
    });
    settle(&mut host, &mut window);
    assert!(
        observed(&sent, first_call.invocation),
        "Accepted foreign call from view handler must be observed until completion"
    );

    // Send fails -> draft must stay intact so the user does not lose unsent edits.
    inbox.borrow_mut().push_back(CollabEvent::RemoteAction {
        message: tilo_actions::remote::RemoteActionMessage::Receipt(
            tilo_actions::remote::InvocationReceipt {
                invocation: first_call.invocation,
                status: tilo_actions::remote::ReceiptStatus::Failed {
                    error: tilo_actions::ActionFailure {
                        code: "network".to_owned(),
                        message: "network unreachable".to_owned(),
                        details: None,
                        retryable: true,
                    },
                },
            },
        ),
    });
    settle(&mut host, &mut window);
    assert_eq!(
        bound_text(&window),
        "What can you do?",
        "a failed foreign send must preserve the unsent draft"
    );

    // 2. Retry with an edit -> Accepted -> Observe -> Completed -> composer clears.
    window.send(&[
        ToApp::EditRich {
            level: Level::Root,
            target: target.clone(),
            key: input_key.clone(),
            edits: patch::rich::RichEdits {
                base: rich_of("What can you do?"),
                now: rich_of("What can you do? retry"),
                record: false,
                accepted: false,
            },
            gesture: None,
            taken_at: None,
        },
        ToApp::Fire {
            level: Level::Root,
            key: input_key.clone(),
            event: "submit".to_owned(),
            value: None,
            gesture: None,
        },
    ]);
    settle(&mut host, &mut window);
    let second_call = child_sent(&sent).expect("retried foreign write_to sent");
    assert_ne!(second_call.invocation, first_call.invocation);

    inbox.borrow_mut().push_back(CollabEvent::RemoteAction {
        message: tilo_actions::remote::RemoteActionMessage::Receipt(
            tilo_actions::remote::InvocationReceipt {
                invocation: second_call.invocation,
                status: tilo_actions::remote::ReceiptStatus::Accepted,
            },
        ),
    });
    settle(&mut host, &mut window);
    assert!(
        observed(&sent, second_call.invocation),
        "Accepted retry must be observed"
    );

    inbox.borrow_mut().push_back(CollabEvent::RemoteAction {
        message: tilo_actions::remote::RemoteActionMessage::Update {
            correlation: Some(0),
            invocation: second_call.invocation,
            state: Some(tilo_actions::remote::InvocationState {
                update: tilo_actions::InvocationUpdate::Succeeded {
                    invocation: second_call.invocation,
                    output: tilo_actions::ActionOutput::default(),
                },
                untrusted: false,
                left_at: None,
                link: None,
                read_answered: false,
            }),
        },
    });
    settle(&mut host, &mut window);
    assert_eq!(
        bound_text(&window),
        "",
        "completed foreign send must run .then(set(draft, RichText(\"\"))) and clear composer"
    );

    // 3. Subsequent turn sends only the new prompt and clears again on completion.
    window.send(&[
        ToApp::EditRich {
            level: Level::Root,
            target,
            key: input_key.clone(),
            edits: patch::rich::RichEdits {
                base: rich_of(""),
                now: rich_of("do tilo_do {\"path\":\"so.tilo.tasks#new_task\"}"),
                record: false,
                accepted: false,
            },
            gesture: None,
            taken_at: None,
        },
        ToApp::Fire {
            level: Level::Root,
            key: input_key.clone(),
            event: "submit".to_owned(),
            value: None,
            gesture: None,
        },
    ]);
    settle(&mut host, &mut window);
    let third_call = child_sent(&sent).expect("third foreign write_to sent");
    assert_ne!(third_call.invocation, second_call.invocation);
    let arg_json = serde_json::to_string(&third_call.argument).unwrap_or_default();
    assert!(
        arg_json.contains("do tilo_do") && !arg_json.contains("What can you do?"),
        "repeated send carries only the fresh prompt: {arg_json}"
    );
}
