//! A page engine belongs to the document that opened the window. Creating an item beside it
//! must leave the original engine, the view and every other window on their own item.

use std::rc::Rc;
use std::sync::OnceLock;

use tilo_render_protocol::patch::local::{End, pair};
use tilo_render_protocol::patch::{Level, ToApp, ToUi};
use tilolang_runtime::{ResourceRef, Value};
use tilolang_tilo::OpenEffect;
use tilolang_tilo::host::RootView;
use tilolang_tilo::instance::{Config, Instance, Mode};
use tilolang_tilo::naming::resource_id;

use crate::common::{Alone, StaticPlatform, button_key_opt, compiled_ids, ui_text_values};
use crate::fixtures::Workspace;
use crate::window_reads::{sent, tell};

const APP: &str = "t.reading";
const SOURCE: &str = r#"app t.reading "Reading" (
    engine: "tilo-runtime/2026.10.23-chromium",
    document: desk.sheets,
)

type Sheet (readers: author here) {
    title: Text
    visits: Int merge counter
}

type Desk {
    sheets: Collection<Sheet>
}

root desk: Desk

primary action blank(d: Desk) -> Sheet {
    d.sheets.insert(Sheet(title: "Blank"))
}

action quiet(d: Desk) -> Sheet {
    d.sheets.insert(Sheet(title: "Quiet"))
}

primary action another(s: Sheet) -> Sheet {
    let d = root Desk
    d.sheets.insert(Sheet(title: s.title))
}

opened action begin(s: Sheet) {
    s.visits += 1
}

closed action finish(s: Sheet) {
    let d = root Desk
    d.sheets.remove(s)
}

action inspect(s: Sheet) -> Text uses page {
    page.call(s.title)
}

action inspect_sheet(d: Desk, s: Sheet) -> Text uses page {
    inspect(s)
}

default view reading for Desk
default view content for Sheet

view reading(d: Desk) {
    state current: Option<Sheet> = .none kept
    on show(s: Sheet): set(current, .some(s))
    stack {
        ui.Button("New") { on press: blank(d) }
        ui.Button("Quiet") { on press: quiet(d) }
        if let s = current {
            ui.Button("Details") { on press: open(s, view: details) }
            show(s)
        }
    }
}

view content(s: Sheet) {
    ui.Text(s.title)
}

view details(s: Sheet) {
    ui.Button("Return") { on press: open(s) }
}
"#;

fn window(store: &Workspace) -> (Instance, End) {
    static IDS: OnceLock<String> = OnceLock::new();
    let (app, far) = pair();
    let instance = Instance::new(
        Config {
            app: APP.to_owned(),
            me: "ada".into(),
            mode: Mode::Live,
            device: None,
            store: store.store(),
            root: RootView::default(),
            sink: Some(Box::new(tilolang_runtime::MemorySink::new())),
            link_home: None,
        },
        Rc::new(StaticPlatform::single(
            SOURCE,
            IDS.get_or_init(|| compiled_ids(SOURCE, 57)),
        )),
        Rc::new(Alone),
        Box::new(app),
    );
    (instance, far)
}

fn items(instance: &Instance) -> Vec<ResourceRef> {
    let host = instance.host().unwrap();
    let root = host.root_of(APP).unwrap();
    let Value::List(items) = host.runtime().read(&root, "sheets").unwrap() else {
        panic!("the desk lists its sheets");
    };
    items
        .into_iter()
        .map(|item| {
            let Value::Ref(item) = item else {
                panic!("an item of the collection")
            };
            (*item.target).clone()
        })
        .collect()
}

fn press(instance: &mut Instance, far: &mut End, label: &str) -> String {
    let key = button_key_opt(&instance.root_tree().unwrap(), label).unwrap();
    tell(
        instance,
        far,
        ToApp::Fire {
            level: Level::Root,
            key,
            event: "press".to_owned(),
            value: None,
            gesture: None,
        },
    );
    let asked: Vec<String> = sent(far)
        .into_iter()
        .filter_map(|message| match message {
            ToUi::PageItem { item, beside: true } => Some(resource_id(APP, &item)),
            _ => None,
        })
        .collect();
    assert_eq!(asked.len(), 1, "one press asks for one window");
    asked[0].clone()
}

#[test]
fn a_reader_creates_nothing_and_a_fresh_window_never_selects_another_windows_document() {
    let store = Workspace::new();
    let (mut listing, _) = window(&store);
    listing.without_window();
    listing.sync();
    listing.open_to_read();
    assert!(items(&listing).is_empty());
    let (mut first, _) = window(&store);
    first.sync();
    first.sync();
    assert_eq!(items(&first).len(), 1);
    let (mut second, _) = window(&store);
    second.sync();
    assert_eq!(items(&second).len(), 2);
    assert_ne!(first.page_resource(), second.page_resource());
    let other = store.fork();
    let (mut reader, _) = window(&other);
    reader.without_window();
    reader.sync();
    assert!(
        items(&reader).is_empty(),
        "no page is synced to a second device"
    );
}

#[test]
fn a_detail_view_reuses_the_engine_and_returns_to_the_current_item() {
    let store = Workspace::new();
    let (mut instance, mut client) = window(&store);
    instance.sync();
    let item = instance.page_resource().unwrap();
    for (level, label) in [(Level::Root, "Details"), (Level::Detail, "Return")] {
        let view = instance.view(level).unwrap();
        let key = button_key_opt(view.borrow().tree(), label).unwrap();
        tell(
            &mut instance,
            &mut client,
            ToApp::Fire {
                level,
                key,
                event: "press".to_owned(),
                value: None,
                gesture: None,
            },
        );
        assert_eq!(instance.page_resource().as_ref(), Some(&item));
    }
    assert!(instance.detail_tree().is_none());
    assert!(
        sent(&mut client)
            .iter()
            .all(|message| !matches!(message, ToUi::PageItem { beside: true, .. }))
    );
    let sheet = items(&instance).pop().unwrap();
    assert_eq!(
        instance
            .host()
            .unwrap()
            .runtime()
            .read(&sheet, "visits")
            .unwrap(),
        Value::Int(1)
    );
}

#[test]
fn even_a_nested_call_cannot_operate_on_the_engine_of_another_page() {
    let store = Workspace::new();
    let (mut instance, mut client) = window(&store);
    instance.sync();
    let current = items(&instance).pop().unwrap();
    let other = press(&mut instance, &mut client, "Quiet");
    let other = items(&instance)
        .into_iter()
        .find(|sheet| resource_id(APP, &sheet.id_string()) == other)
        .unwrap();
    let host = instance.host().unwrap();
    let package = host.package(APP).unwrap();
    let root = host.root_of(APP).unwrap();
    let call = |name: &str, args| {
        let action = package.meta.action_named(name).unwrap();
        host.runtime()
            .invoke_action(host.viewer(), (action.id.as_str(), args))
    };
    let asked = |client: &mut End| {
        sent(client)
            .iter()
            .any(|message| matches!(message, ToUi::Page { .. } | ToUi::PageFor { .. }))
    };
    call("inspect", vec![Value::resource(&current)]).unwrap();
    assert!(asked(&mut client), "the engine hears its own page's call");
    assert!(matches!(
        call("inspect", vec![Value::resource(&other)]),
        Err(tilolang_runtime::RuntimeError::NotFound(_))
    ));
    assert!(!asked(&mut client));
    let _answer = call(
        "inspect_sheet",
        vec![Value::resource(&root), Value::resource(&other)],
    );
    assert!(
        !asked(&mut client),
        "a nested step cannot redirect the engine"
    );
    let inspect = &package.meta.action_named("inspect").unwrap().id;
    let batch = [&current, &other]
        .into_iter()
        .map(|sheet| {
            Value::Action(tilolang_runtime::ActionRef::new(
                inspect.clone(),
                vec![Value::resource(sheet)],
            ))
        })
        .collect();
    assert!(matches!(
        host.runtime()
            .invoke_action(host.viewer(), ("$many", vec![Value::List(batch)])),
        Err(tilolang_runtime::RuntimeError::NotFound(_))
    ));
    assert!(
        !asked(&mut client),
        "a mixed batch never reaches the engine"
    );
}

#[test]
fn only_the_receiving_window_opens_and_closes_the_made_document() {
    let store = Workspace::new();
    let (mut first, mut client) = window(&store);
    first.sync();
    let home = first.page_resource().unwrap();
    let quiet = press(&mut first, &mut client, "Quiet");
    assert_ne!(quiet, home);
    assert_eq!(first.front_resource().as_ref(), Some(&home));
    assert!(ui_text_values(&first.root_tree().unwrap()).contains(&"Blank".to_owned()));
    let (mut next, _) = window(&store);
    next.open_requests().borrow_mut().push(OpenEffect::Open {
        anchor: quiet.clone(),
    });
    next.sync();
    next.update();
    assert_eq!(next.front_resource().as_ref(), Some(&quiet));
    assert_eq!(items(&next).len(), 2, "an item launch skips the blank page");
    assert!(ui_text_values(&next.root_tree().unwrap()).contains(&"Quiet".to_owned()));
    next.opens_what_it_made(0, quiet.clone());
    next.show_ran();
    for item in items(&next) {
        assert_eq!(
            next.host()
                .unwrap()
                .runtime()
                .read(&item, "visits")
                .unwrap(),
            Value::Int(1)
        );
    }
    let (mut related, _) = window(&store);
    related.defer_page();
    related.sync();
    related.start_page(Some(&quiet));
    related.show_ran();
    let child = related.page_resource().unwrap();
    assert_ne!(child, quiet);
    assert!(ui_text_values(&related.root_tree().unwrap()).contains(&"Quiet".to_owned()));
    assert_eq!(items(&related).len(), 3);
    related.window_closed();
    next.window_closed();
    let (mut check, _) = window(&store);
    check.without_window();
    check.sync();
    let remaining = items(&check);
    assert_eq!(remaining.len(), 1);
    assert_eq!(resource_id(APP, &remaining[0].id_string()), home);
    let made = press(&mut first, &mut client, "New");
    assert_ne!(made, home);
    assert_eq!(first.front_resource().as_ref(), Some(&home));
}
