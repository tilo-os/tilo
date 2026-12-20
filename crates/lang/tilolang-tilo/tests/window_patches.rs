//! What a window is sent brings the tree it holds to its app's: a patch names a node the
//! window's tree has, and once the window took a batch its tree stands as the app's. Worth
//! holding when a page's shell showed "This couldn't be shown": one batch named a node the
//! window's tree did not have, so the window stopped taking its app's views.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;

use tilo_render_protocol::WireError;
use tilo_render_protocol::patch::local::{End, pair};
use tilo_render_protocol::patch::{self as ui, Level, Node, ToApp, ToUi, Transport};
use tilolang_runtime::{Actor, Value};
use tilolang_tilo::background::Waker;
use tilolang_tilo::host::{Host, RootView};
use tilolang_tilo::instance::{Config, Instance, Mode, Platform};

const APP: &str = "t.window";

/// The bound value an edit returns is the window's chance to learn the app took that key.
#[test]
fn a_text_splice_is_acknowledged_with_the_value_it_made() {
    use crate::common::{StaticPlatform, open_live_window};
    use crate::window_reads::{sent, tell};

    const FORM: &str = r#"app t.form "Form"
type Form {
    title: Text
}
root Form
default view draft_form for Form
view draft_form(f: Form) {
    state draft: Text = "" kept
    ui.TextInput(bind: draft, placeholder: "Draft")
}
"#;
    let (mut instance, mut window) = open_live_window("t.form", StaticPlatform::single(FORM, ""));
    let opened = sent(&mut window);
    let target = opened
        .iter()
        .find_map(|message| match message {
            ToUi::Open { target, .. } => Some(target.clone()),
            _ => None,
        })
        .unwrap();
    let key = instance.root_tree().unwrap().of_kind("ui.TextInput")[0]
        .key
        .clone();
    // An edit that leaves the text unchanged still advances the sequence.
    for (seq, shown, insert, expected) in
        [(1, "", "A", "A"), (2, "A", "B", "AB"), (3, "AB", "", "AB")]
    {
        tell(
            &mut instance,
            &mut window,
            ui::ToApp::Splice {
                level: Level::Root,
                target: target.clone(),
                key: key.clone(),
                seq,
                at: u32::try_from(shown.len()).unwrap(),
                delete: 0,
                insert: insert.to_owned(),
                shown: shown.to_owned(),
                taken_at: None,
            },
        );
        let reply = sent(&mut window);
        assert!(
            reply.iter().any(|message| matches!(message,
                ToUi::Bound { key: field, value: ui::Value::Text(text), acked, .. }
                    if field == &key && text == expected && *acked == seq
            )),
            "the field and its acknowledgement should agree: {reply:?}"
        );
    }
}

#[test]
fn a_queued_tick_expires_with_its_timer() {
    use crate::common::{StaticPlatform, open_live_window};
    use crate::window_reads::{sent, tell};

    const FORM: &str = r#"app t.form "Form"
type Form {
    title: Text
}
root Form
default view draft_form for Form
view draft_form(f: Form) {
    state drafting: Bool = true
    if drafting {
        ui.Timer(after: 0.15) {
            on tick: set(drafting, false)
        }
    }
    ui.Text("Address")
}
"#;
    let (mut instance, mut window) = open_live_window("t.form", StaticPlatform::single(FORM, ""));
    sent(&mut window);
    let tree = instance.root_tree().unwrap();
    let timer = tree.of_kind("ui.Timer")[0].key.clone();
    let label = tree.of_kind("ui.Text")[0].key.clone();
    let mut tick = |key: &str| {
        tell(
            &mut instance,
            &mut window,
            ToApp::Fire {
                level: Level::Root,
                key: key.to_owned(),
                event: "tick".to_owned(),
                value: None,
                gesture: None,
            },
        );
        let errors = sent(&mut window).iter().any(|message| {
            matches!(
                message,
                ToUi::Notice {
                    kind: ui::NoticeKind::Error,
                    ..
                }
            )
        });
        assert!(instance.root_tree().unwrap().of_kind("ui.Timer").is_empty());
        errors
    };
    assert!(!tick(&timer), "a live timer fires");
    assert!(!tick(&timer), "a late tick is cancelled");
    assert!(
        tick(&label),
        "a live node with no such action still reports an error"
    );
}

/// A window can send input both while the app waits for its page and immediately after
/// answering it. The latter batch is still on the transport when the action resumes.
#[derive(Default)]
struct DuringCall {
    before: Vec<ToApp>,
    after: Vec<ToApp>,
}

struct InterruptedPage {
    link: End,
    next: Rc<RefCell<DuringCall>>,
    incoming: VecDeque<Vec<u8>>,
}

impl Transport for InterruptedPage {
    fn send(&mut self, batch: Vec<u8>) -> Result<(), WireError> {
        for message in ui::decode_batch::<ToUi>(&batch)? {
            if let ToUi::Page { request_id, .. } | ToUi::PageFor { request_id, .. } = message {
                let DuringCall { mut before, after } = self.next.take();
                before.push(ToApp::PageAnswer {
                    request_id,
                    answer: br#"{"ok":true}"#.to_vec(),
                });
                self.incoming.push_back(ui::encode_batch(&before)?);
                if !after.is_empty() {
                    self.incoming.push_back(ui::encode_batch(&after)?);
                }
            }
        }
        self.link.send(batch)
    }

    fn recv(&mut self) -> Result<Option<Vec<u8>>, WireError> {
        if let Some(batch) = self.incoming.pop_front() {
            return Ok(Some(batch));
        }
        self.link.recv()
    }
}

#[test]
fn typing_during_a_page_call_stays_ahead_of_the_next_batch() {
    use crate::common::{Alone, StaticPlatform};
    use crate::window_reads::sent;

    const FORM: &str = r#"app t.form "Form"
type Form {
    title: Text
}
root Form
action inspect(f: Form, typed: Text) -> Text uses page {
    page.call(typed)
}
default view draft_form for Form
view draft_form(f: Form) {
    state draft: Text = "" kept
    ui.TextInput(bind: draft, placeholder: "Address") {
        on changed(typed: Text): inspect(f, typed)
    }
}
"#;
    let (link, mut window) = pair();
    let next = Rc::new(RefCell::new(DuringCall::default()));
    let mut instance = Instance::new(
        Config {
            app: "t.form".to_owned(),
            me: "ada".into(),
            mode: Mode::Live,
            device: None,
            store: tilolang_tilo::resources::ResourceStore::in_memory(),
            root: RootView::default(),
            sink: Some(Box::new(tilolang_runtime::MemorySink::new())),
            link_home: None,
        },
        Rc::new(StaticPlatform::single(FORM, "")),
        Rc::new(Alone),
        Box::new(InterruptedPage {
            link,
            next: Rc::clone(&next),
            incoming: VecDeque::new(),
        }),
    );
    instance.sync();
    let target = sent(&mut window)
        .into_iter()
        .find_map(|message| match message {
            ToUi::Open { target, .. } => Some(target),
            _ => None,
        })
        .unwrap();
    let key = instance.root_tree().unwrap().of_kind("ui.TextInput")[0]
        .key
        .clone();
    let splice = |seq, shown: &str, insert: &str| ToApp::Splice {
        level: Level::Root,
        target: target.clone(),
        key: key.clone(),
        seq,
        at: u32::try_from(shown.len()).unwrap(),
        delete: 0,
        insert: insert.to_owned(),
        shown: shown.to_owned(),
        taken_at: None,
    };
    let prompt = |n| ToApp::PagePrompt { prompt: vec![n] };
    // The first change is itself input a page call received. Its handler asks the page again.
    next.borrow_mut().before = vec![
        splice(1, "", "/cut-"),
        ToApp::Fire {
            level: Level::Root,
            key: key.clone(),
            event: "changed".to_owned(),
            value: Some(ui::Value::Text("/cut-".to_owned())),
            gesture: None,
        },
        prompt(1),
    ];
    instance.ask_page("first").unwrap();
    *next.borrow_mut() = DuringCall {
        before: vec![splice(2, "/cut-", "back-"), prompt(2)],
        after: vec![splice(3, "/cut-back-", "n"), prompt(3)],
    };
    instance.update();
    assert_eq!(
        instance.take_page_prompts(),
        [vec![1]],
        "nested input waits one turn"
    );
    assert!(instance.owes_a_frame());
    window
        .send(ui::encode_batch(&[splice(4, "/cut-back-n", "ormal"), prompt(4)]).unwrap())
        .unwrap();
    instance.update();
    assert_eq!(instance.take_page_prompts(), [vec![2], vec![3], vec![4]]);
    let reply = sent(&mut window);
    assert!(
        reply.iter().any(|message| matches!(message,
            ToUi::Bound { key: field, value: ui::Value::Text(text), acked: 4, .. }
                if field == &key && text == "/cut-back-normal"
        )),
        "the window must hear the final value in typing order: {reply:?}"
    );
}

/// A desk whose view calls another view: in a branch of a field, and as the row of a list. A
/// change to either is a fragment the tree gains or loses where it stood.
const SOURCE: &str = r#"app t.window "Window"

type Card {
    title: Text
}

type Desk {
    open: Bool = false
    count: Int merge counter
    first: Card
    cards: Collection<Card>
}

root Desk

default view desk for Desk

view sheet(c: Card) {
    section(c.title) {
        text(c.title)
    }
}

view desk(d: Desk) {
    page {
        // Read, and drawn the same either way: a change to it runs the view again where the
        // tree it draws stands as it was.
        if d.count < 0 {
            text("counted below")
        }
        if d.open {
            sheet(d.first)
        } else {
            text("closed")
        }
        list(d.cards) { c ->
            sheet(c)
        }
    }
}

action open_it(d: Desk) {
    d.open = true
}

action close_it(d: Desk) {
    d.open = false
}

action count_on(d: Desk) {
    d.count += 1
}

action add(d: Desk, title: Text) -> Card {
    return d.cards.insert(Card(title: title))
}

action retitle(c: Card, title: Text) {
    c.title = title
}

action drop_first(d: Desk) {
    if let first = d.cards.first() {
        d.cards.remove(first)
    }
}
"#;

fn ids() -> String {
    crate::common::compiled_ids(SOURCE, 7)
}

use crate::common::ada;

/// The app's window and the app, connected to each other.
fn opened() -> (Instance, End) {
    let (app_end, window_end) = pair();
    let mut instance = Instance::new(
        Config {
            app: APP.to_owned(),
            me: "ada".into(),
            mode: Mode::Live,
            device: None,
            store: tilolang_tilo::resources::ResourceStore::in_memory(),
            root: RootView::default(),
            sink: Some(Box::new(tilolang_tilo::runtime::MemorySink::new())),
            link_home: None,
        },
        Rc::new(
            crate::common::StaticPlatform::with_loader({
                let ids = ids();
                move |host| {
                    host.load_builtin(SOURCE, &ids).unwrap();
                    0
                }
            })
            .with_now("2026-11-30T12:00:00Z"),
        ),
        Rc::new(tilolang_tilo::names::Installed),
        Box::new(app_end),
    );
    instance.sync();
    (instance, window_end)
}

/// The window's tree as its app's batches change it, and what refused one.
#[derive(Default)]
struct Window {
    root: Option<Node>,
    detail: Option<Node>,
    refused: Vec<String>,
}

impl Window {
    /// Take what the app sent since the last call.
    fn take(&mut self, window: &mut End) {
        let mut messages = Vec::new();
        while let Some(batch) = window.recv().expect("the window reads its batches") {
            messages.extend(ui::decode_batch::<ToUi>(&batch).expect("a batch of the app's"));
        }
        for message in messages {
            match message {
                ToUi::Open { level, tree, .. } => match level {
                    Level::Root => self.root = Some(tree),
                    Level::Detail => self.detail = Some(tree),
                },
                ToUi::Patch { level, patches } => {
                    let tree = match level {
                        Level::Root => self.root.as_mut(),
                        Level::Detail => self.detail.as_mut(),
                    };
                    let Some(tree) = tree else {
                        self.refused
                            .push(format!("a {level:?} patch before its tree"));
                        continue;
                    };
                    for patch in patches {
                        let printed = format!("{patch:?}");
                        if let Err(error) = patch.apply(tree) {
                            self.refused.push(format!("{printed}: {error}"));
                        }
                    }
                }
                ToUi::Close => self.detail = None,
                _ => {}
            }
        }
    }

    /// What the app says its tree stands as, whole.
    fn truth(instance: &Instance) -> Option<Node> {
        instance
            .shown_now()
            .into_iter()
            .find_map(|message| match message {
                ToUi::Open {
                    level: Level::Root,
                    tree,
                    ..
                } => Some(tree),
                _ => None,
            })
    }
}

/// A change the person made, sent to the app, and what the window took of it, checked.
fn changed(instance: &mut Instance, window: &mut End, held: &mut Window, what: &str) {
    instance.sync();
    held.take(window);
    assert!(
        held.refused.is_empty(),
        "{what}: the window refused {:?}",
        held.refused
    );
    assert_eq!(
        held.root,
        Window::truth(instance),
        "{what}: the window's tree stands as the app's, and these differ"
    );
}

/// Whether `name`'s action ran: its id from the package's metadata, on the desk.
fn act(instance: &Instance, name: &str, args: Vec<Value>) {
    let host = instance.host().expect("the window runs a host");
    let id = host
        .package(APP)
        .expect("the app's package")
        .meta
        .action_named(name)
        .expect("the app declares the action")
        .id
        .clone();
    host.runtime()
        .invoke_action(&ada(), (id.as_str(), args))
        .unwrap_or_else(|refusal| panic!("`{name}` runs: {refusal}"));
}

/// The desk's own record: the root resource of the app's root type.
fn desk(instance: &Instance) -> Value {
    let host = instance.host().expect("the window runs a host");
    let meta = &host.package(APP).expect("the app's package").meta;
    let ty = meta
        .types
        .iter()
        .find(|ty| ty.name == "Desk")
        .expect("the desk's type")
        .id
        .clone();
    let root = host.root_resource(APP, &ty).expect("the desk's record");
    Value::resource(&root)
}

#[test]
fn every_change_a_view_makes_stands_in_the_window_as_the_app_draws_it() {
    let (mut instance, mut window) = opened();
    let mut held = Window::default();
    let desk = desk(&instance);
    changed(&mut instance, &mut window, &mut held, "the first tree");

    // A view call in a branch of a field, gained and lost where it stood.
    act(&instance, "open_it", vec![desk.clone()]);
    changed(
        &mut instance,
        &mut window,
        &mut held,
        "the branch's call appears",
    );
    act(&instance, "close_it", vec![desk.clone()]);
    changed(
        &mut instance,
        &mut window,
        &mut held,
        "the branch's call goes",
    );

    // The rows of a list: one added, its title changed, the first taken out.
    act(&instance, "add", vec![desk.clone(), Value::text("one")]);
    changed(&mut instance, &mut window, &mut held, "a row is added");
    act(&instance, "drop_first", vec![desk.clone()]);
    changed(&mut instance, &mut window, &mut held, "a row is removed");
    act(&instance, "add", vec![desk, Value::text("two")]);
    changed(
        &mut instance,
        &mut window,
        &mut held,
        "a row is added again",
    );
}

/// The same view, drawn again from readings that draw it the same, is one tree: a window shows
/// it and rebuilds nothing of it.
#[test]
fn the_same_readings_draw_the_same_tree_twice() {
    let (mut instance, mut window) = opened();
    let mut held = Window::default();
    let desk = desk(&instance);
    changed(&mut instance, &mut window, &mut held, "the first tree");
    let first = held.root.clone().expect("the desk's tree");

    // A field the view reads, whose change draws it the same: the view runs again, and the
    // tree it builds is the tree it built.
    act(&instance, "count_on", vec![desk]);
    changed(
        &mut instance,
        &mut window,
        &mut held,
        "a reading that draws it the same",
    );
    let again = held.root.clone().expect("the desk's tree");
    assert_eq!(
        again, first,
        "the same readings draw the same tree, and this one drew two"
    );
}

struct FailOnce(End, bool);
impl Transport for FailOnce {
    fn send(&mut self, batch: Vec<u8>) -> Result<(), WireError> {
        if !self.1
            && ui::decode_batch::<ToUi>(&batch)?
                .iter()
                .any(|message| matches!(message, ToUi::Rows { start: 2, .. }))
        {
            self.1 = true;
            return Err(WireError::OverLimit("row batch"));
        }
        self.0.send(batch)
    }
    fn recv(&mut self) -> Result<Option<Vec<u8>>, WireError> {
        self.0.recv()
    }
}

#[test]
fn a_failed_row_batch_cannot_supply_the_next_overlap() {
    use crate::common::{Alone, StaticPlatform};
    use crate::window_reads::{sent, tell};

    const LIST: &str = r#"app t.window "Window" ()
type Root {}
root r: Root
default view window for Root
view window(r: Root) {
    ui.VirtualList {
        for i in [1, 2, 3, 4, 5] {
            ui.ListItem { ui.Text("Item {i}") }
        }
    }
}
"#;
    let (link, mut window) = pair();
    let mut instance = Instance::new(
        Config {
            app: APP.to_owned(),
            me: "ada".into(),
            mode: Mode::Live,
            device: None,
            store: tilolang_tilo::resources::ResourceStore::in_memory(),
            root: RootView::default(),
            sink: Some(Box::new(tilolang_runtime::MemorySink::new())),
            link_home: None,
        },
        Rc::new(StaticPlatform::single(LIST, "")),
        Rc::new(Alone),
        Box::new(FailOnce(link, false)),
    );
    instance.sync();
    let (list, order) = sent(&mut window)
        .into_iter()
        .find_map(|msg| match msg {
            ToUi::Rows { list, keys, .. } => Some((list, keys)),
            _ => None,
        })
        .unwrap();
    assert_eq!(order.len(), 5);
    let mut ask = |start: u32, store| {
        tell(
            &mut instance,
            &mut window,
            ToApp::Rows {
                level: Level::Root,
                list: list.clone(),
                start,
                end: start.saturating_add(2),
                open: None,
                menu: None,
                store,
            },
        );
        sent(&mut window).into_iter().find_map(|msg| match msg {
            ToUi::Rows {
                keys,
                rows,
                start: first,
                list: recipient,
                level,
                ..
            } => {
                assert_eq!((level, &recipient, first), (Level::Root, &list, start));
                let expected = order
                    .iter()
                    .skip(start as usize)
                    .take(2)
                    .collect::<Vec<_>>();
                assert_eq!(keys.iter().collect::<Vec<_>>(), expected);
                if rows.len() == keys.len() {
                    assert!(rows.iter().map(|row| &row.key).eq(expected));
                }
                Some((keys.len(), rows.len()))
            }
            _ => None,
        })
    };
    assert_eq!(ask(0, 1), Some((2, 2)));
    assert_eq!(ask(0, 1), Some((2, 0)));
    assert_eq!(ask(2, 1), None);
    assert_eq!(ask(3, 1), Some((2, 2)));
    assert_eq!(ask(3, 1), Some((2, 0)));
    assert_eq!(ask(4, 1), Some((1, 0)));
    assert_eq!(ask(4, 2), Some((1, 1)));
    assert_eq!(ask(5, 2), Some((0, 0)));
    assert_eq!(ask(2, 2), Some((2, 2)));
}
