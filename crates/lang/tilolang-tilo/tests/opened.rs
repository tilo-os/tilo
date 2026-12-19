//! What opening a resource does (`opened action`): a window runs it as the person who opened the
//! resource, wherever they opened it from, here a search hit; one who may not change the resource
//! opens it all the same, unchanged. A window that opens on its root opens that root too.

use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use tilo_action_policy::{MemberAccess, Role, WorkspacePolicy};
use tilo_render_protocol::patch::local::pair;
use tilolang_runtime::value::{ResourceRef, Value};
use tilolang_runtime::{Actor, Meta};
use tilolang_tilo::OpenEffect;
use tilolang_tilo::background::Waker;
use tilolang_tilo::host::{Host, RootView};
use tilolang_tilo::instance::{Config, Instance, Mode, Platform};
use tilolang_tilo::publish::{Planner, Publications};
use tilolang_tilo::runtime::NameHost;
use tilolang_tilo::runtime::ids::MemberId;

use crate::fixtures::action_id;

const APP: &str = "t.opened";

/// An inbox whose conversations are read once someone opens them.
const SOURCE: &str = r#"app t.opened "Opened"

type Thread {
    subject: Text
    unread: Bool = true
}

type Inbox {
    threads: Collection<Thread>
    visits: Int merge counter = 0
}

/// A conversation arrives.
action receive(i: Inbox, subject: Text) { i.threads.insert(Thread(subject: subject)) }

/// Opening a conversation reads it.
opened action read_on_open(t: Thread) { t.unread = false }

/// Opening the inbox counts the visit.
opened action visit(i: Inbox) { i.visits += 1 }

root Inbox

default view inbox for Inbox

view inbox(i: Inbox) {
    page { text("{i.threads.len()}") }
}

default view thread for Thread

view thread(t: Thread) {
    page { text(t.subject) }
}
"#;

fn ids() -> &'static str {
    static IDS: OnceLock<String> = OnceLock::new();
    IDS.get_or_init(|| crate::common::compiled_ids(SOURCE, 11))
}

use crate::common::Alone;

/// Ada's window of the inbox, over a store of its own.
fn window() -> Instance {
    let mut window = inbox();
    window.sync();
    window
}

/// An instance of the inbox with no window, over a store of its own: what `start` runs for a
/// caller of the app's actions.
fn windowless() -> Instance {
    let mut instance = inbox();
    instance.without_window();
    instance.sync();
    instance
}

/// Ada's instance of the inbox, over a store of its own, before it runs a frame.
fn inbox() -> Instance {
    let (app_end, _window) = pair();
    Instance::new(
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
            crate::common::StaticPlatform::with_loader(|host| {
                host.load_builtin(SOURCE, ids()).unwrap();
                0
            })
            .with_now("2026-11-22T12:00:00Z"),
        ),
        Rc::new(Alone),
        Box::new(app_end),
    )
}

/// A conversation about `subject` arrived in the inbox, as sol, who keeps the workspace, wrote it.
fn receive(window: &mut Instance, subject: &str) -> ResourceRef {
    let host = window.host().expect("the window opened");
    let meta: Meta = host.package(APP).unwrap().meta;
    let inbox = host.root_of(APP).unwrap();
    host.runtime()
        .invoke_action(
            &Actor::Member(MemberId::person("sol")),
            (
                action_id(&meta, "receive").as_str(),
                vec![Value::resource(&inbox), Value::text(subject)],
            ),
        )
        .unwrap();
    window.sync();
    let Value::List(threads) = host.runtime().read(&inbox, "threads").unwrap() else {
        panic!("the inbox lists its conversations");
    };
    threads
        .into_iter()
        .find_map(|thread| match thread {
            Value::Ref(r)
                if host.runtime().read(&r.target, "subject").unwrap() == Value::text(subject) =>
            {
                Some((*r.target).clone())
            }
            _ => None,
        })
        .expect("the conversation arrived")
}

/// Open `thread` as a search hit does: the window is asked to show it.
fn open_from_search(window: &mut Instance, thread: &ResourceRef) {
    window.open_requests().borrow_mut().push(OpenEffect::Open {
        anchor: thread.id_string(),
    });
    window.update();
    window.sync();
}

fn unread(window: &Instance, thread: &ResourceRef) -> Value {
    window
        .host()
        .unwrap()
        .runtime()
        .read(thread, "unread")
        .unwrap()
}

fn shows(window: &Instance, subject: &str) -> bool {
    window
        .detail_tree()
        .is_some_and(|tree| format!("{tree:?}").contains(subject))
}

#[test]
fn opening_from_search_runs_what_opening_does_as_the_opener() {
    let mut window = window();
    let lunch = receive(&mut window, "Lunch on Friday");
    assert_eq!(unread(&window, &lunch), Value::Bool(true));
    open_from_search(&mut window, &lunch);
    assert!(shows(&window, "Lunch on Friday"), "search opened it");
    assert_eq!(
        unread(&window, &lunch),
        Value::Bool(false),
        "opening it from search read it"
    );

    // Ada only views the workspace now: she opens the next conversation as before, and it
    // stays as it was, since she may not change it.
    let rota = receive(&mut window, "Rota");
    let mut policy = WorkspacePolicy::new("workspace", "sol");
    policy.members.insert("ada".to_owned(), Role::Viewer.into());
    window.set_access(Rc::new(move || {
        Some(MemberAccess::person(policy.clone(), "ada"))
    }));
    open_from_search(&mut window, &rota);
    assert!(shows(&window, "Rota"), "a viewer is never refused the open");
    assert_eq!(
        unread(&window, &rota),
        Value::Bool(true),
        "a viewer's open changes nothing"
    );
}

#[test]
fn a_window_opening_on_its_root_runs_what_opening_the_root_does() {
    let window = window();
    let host = window.host().expect("the window opened");
    let inbox = host.root_of(APP).unwrap();
    assert_eq!(
        host.runtime().read(&inbox, "visits").unwrap(),
        Value::Int(1),
        "the window opening on the inbox opened it, once"
    );
}

#[test]
fn listing_action_targets_without_a_window_leaves_the_root_for_the_first_write() {
    let instance = windowless();
    let host = instance.host().unwrap();
    let (_, ty) = host.package(APP).unwrap().main().unwrap();
    let address = format!("tl:{APP}:root-{ty}");
    let planner: Arc<dyn Planner> = Arc::new(host.handle());
    let mut publications = Publications::new(&host);
    let offers_receive = |publications: &mut Publications| {
        let trees = publications.own(&host, &planner, APP);
        let mut roots = trees.iter().filter(|tree| tree.id.as_str() == address);
        let root = roots.next().expect("a caller can name the inbox");
        assert!(roots.next().is_none());
        assert!(root.actions.iter().any(|a| a.action_type().id == "receive"));
    };
    for _ in 0..3 {
        offers_receive(&mut publications);
        assert!(instance.shown_resources().contains(&address));
        assert!(!host.root_made(APP, &ty).unwrap());
    }
    let inbox = host.root_of(APP).unwrap();
    offers_receive(&mut publications);
    assert!(host.root_made(APP, &ty).unwrap());
    assert_eq!(inbox.id_string(), format!("root-{ty}"));
    assert!(instance.shown_resources().contains(&address));
}

/// An instance with no window opens no view of its own: nobody opened its root yet, so neither
/// its views nor what opening the root does run. A caller that reads it opens the root for that
/// read, as the person's window would, and what opening the root does runs.
#[test]
fn an_instance_with_no_window_opens_no_view_until_a_caller_reads_it() {
    let mut instance = windowless();
    let host = instance.host().expect("the instance opened its host");
    let inbox = host.root_of(APP).unwrap();
    assert!(
        instance.shown_now().is_empty(),
        "an instance with no window shows no view"
    );
    assert_eq!(
        host.runtime().read(&inbox, "visits").unwrap(),
        Value::Int(0),
        "no view was opened, so what opening the root does did not run"
    );

    // A caller that reads it — an agent reading the window as text — opens its root for that
    // read, and the lines it reads are what the person's window would hold.
    instance.open_to_read();
    assert!(
        !instance.shown_now().is_empty(),
        "the read opened the root it reads"
    );
    assert_eq!(
        host.runtime().read(&inbox, "visits").unwrap(),
        Value::Int(1),
        "the read opened the root as the person's window does"
    );
}

/// What code calls is never what opening does: it opens the resource instead.
#[test]
fn code_never_invokes_what_opening_does() {
    let source = SOURCE.replace(
        "action receive(i: Inbox, subject: Text) { i.threads.insert(Thread(subject: subject)) }",
        "action receive(i: Inbox, subject: Text) { i.threads.insert(Thread(subject: subject)) }\n\naction read_all(i: Inbox) { for t in i.threads { read_on_open(t) } }",
    );
    let Err(refused) = tilolang::compile_package(&source, &tilolang::IdsLock::new(), &[]) else {
        panic!("calling it is refused");
    };
    assert!(refused.iter().any(|d| d.code == "E143"), "{refused:#?}");
}
