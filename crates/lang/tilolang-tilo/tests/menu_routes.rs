//! A menu row a view binds to a published action (`on choose: unfile(n)`) is that action's
//! control: the open menu publishes the row as the action, an agent's step on it runs the action
//! once through the action API, and a person's press runs it once. The framework's own guard,
//! over a fixture app of its own, so every app's menu rows reach their actions and not only the
//! one a layout check names.

#![cfg(target_os = "linux")]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "test assertions"
)]

use std::path::Path;
use std::rc::Rc;
use std::sync::OnceLock;

use tilo_app_window::AppWindow;
use tilo_render_protocol::patch::ToUi;
use tilolang_runtime::{Actor, Value};
use tilolang_tilo::host::Host;
use tilolang_tilo::instance::{Config, Instance, Mode};
use tilolang_tilo::names::Installed;
use tilolang_tilo::runtime::ids::MemberId;
use ui::headless::Driver;

/// The fixture app's id, as `tests/menu_route/app.tl` declares it.
const APP: &str = "so.tilo.lang.menu_route";

/// How many times the window and its instance may answer each other before the frames are taken
/// as they are.
const EXCHANGES: usize = 8;

/// The person the window opens as.
fn ada() -> Actor {
    Actor::from(MemberId::person("ada"))
}

/// The fixture app and what it uses, compiled from `tests/menu_route` as `tilolang build` compiles
/// an app: the packages it publishes beside it, and the one it is.
fn built() -> &'static (Vec<tilolang::Compiled>, Vec<tilolang::PackageMeta>) {
    static BUILT: OnceLock<(Vec<tilolang::Compiled>, Vec<tilolang::PackageMeta>)> = OnceLock::new();
    BUILT.get_or_init(|| {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/menu_route");
        let (built, published) = tilolang_tilo::platform::compile(
            &dir,
            &[],
            &mut tilolang_tilo::tilolang::OsEntropy::default(),
        )
        .unwrap_or_else(|why| panic!("the fixture compiles: {why}"));
        (
            built.into_iter().map(|package| package.compiled).collect(),
            published,
        )
    })
}

/// The fixture's packages, loaded into `host`.
fn load(host: &Host) {
    let (built, published) = built();
    for meta in published {
        host.runtime()
            .load_foreign(meta.clone())
            .unwrap_or_else(|why| panic!("{}: {why}", meta.app));
    }
    for compiled in built {
        host.load_compiled(compiled)
            .unwrap_or_else(|why| panic!("{}: {why}", compiled.meta.app));
    }
}

/// The fixture's packages, as an instance loads them.
struct Fixture;

impl tilolang_tilo::instance::Platform for Fixture {
    fn load(&self, host: &Host) -> u64 {
        load(host);
        0
    }

    fn phrase(&self, id: &str, _: &[(String, String)]) -> String {
        id.to_owned()
    }

    fn now(&self) -> String {
        "2026-11-28T12:00:00Z".to_owned()
    }

    fn waker(&self) -> tilolang_tilo::background::Waker {
        std::sync::Arc::new(|| {})
    }
}

/// The fixture's note in a window, laid out at 900×600 and at rest.
fn opened() -> (Instance, Driver) {
    let (app_end, window_end) = tilo_render_protocol::patch::local::pair();
    let mut instance = Instance::new(
        Config {
            app: APP.to_owned(),
            me: "ada".into(),
            mode: Mode::Live,
            device: None,
            store: tilolang_tilo::resources::ResourceStore::in_memory(),
            root: tilolang_tilo::host::RootView::default(),
            sink: Some(Box::new(tilolang_tilo::runtime::MemorySink::new())),
            link_home: None,
        },
        Rc::new(Fixture),
        Rc::new(Installed),
        Box::new(app_end),
    );
    instance.sync();
    instance.settle_pending();
    if let Some(why) = instance.take_open_failure() {
        panic!("the note's page did not open: {why}");
    }
    instance.update();
    let window = AppWindow::new(Box::new(window_end), Vec::new());
    let mut harness = Driver::new_with_theme(
        ui::State::new(),
        Box::new(window),
        (900, 600),
        tilo_ui_base::Theme::light(),
    );
    harness.send(&ui::winit::event::WindowEvent::Focused(true));
    let mut off = (instance, harness);
    exchange(&mut off.0, &mut off.1);
    off
}

/// Let the window and its instance answer each other until neither has more to say, laying the
/// window out after each answer.
fn exchange(instance: &mut Instance, harness: &mut Driver) {
    for _ in 0..EXCHANGES {
        instance.settle_pending();
        let (moved, received, owing) = {
            let Some(window) = harness
                .root_widget_mut()
                .as_any_mut()
                .and_then(|widget| widget.downcast_mut::<AppWindow>())
            else {
                break;
            };
            window.flush();
            let received = window.receive();
            let moved = instance.update();
            (moved, received, window.owes() || instance.pending())
        };
        harness.relayout();
        if !moved && !received && !owing {
            break;
        }
    }
    harness.relayout();
}

/// The app's root note, filed into `folder` through the app's own `file` action.
fn filed(instance: &Instance, folder: &str) -> tilolang_runtime::ResourceRef {
    let host = instance.host().expect("the window runs a host");
    let meta = &host.package(APP).expect("the fixture's package").meta;
    let note = meta
        .types
        .iter()
        .find(|ty| ty.name == "Note")
        .expect("the fixture declares a note")
        .id
        .clone();
    let root = host.root_resource(APP, &note).expect("the app's root note");
    let file = meta
        .actions
        .iter()
        .find(|action| action.name == "file")
        .unwrap_or_else(|| {
            panic!(
                "the app files a note: {:?}",
                meta.actions
                    .iter()
                    .map(|action| (action.id.clone(), action.name.clone()))
                    .collect::<Vec<_>>()
            )
        })
        .id
        .clone();
    host.runtime()
        .invoke_action(
            &ada(),
            (
                file.as_str(),
                vec![Value::resource(&root), Value::text(folder)],
            ),
        )
        .expect("the note is filed");
    root
}

/// The actions the app publishes at its window, offered the way its host offers them: the window's
/// palette, action directory and agents read them off it from then on.
fn publish_actions(instance: &mut Instance) -> Vec<tilo_actions::ActionDescriptor> {
    let host = instance.host().expect("a host");
    let planner: std::sync::Arc<dyn tilolang_tilo::publish::Planner> =
        std::sync::Arc::new(host.handle());
    let mut publications = tilolang_tilo::publish::Publications::new(&host);
    // Records are published whole off the frame: a window with no frames waits for them.
    let resources: Vec<tilo_actions::ResourceSpec> = publications
        .everything(&host, &planner)
        .into_iter()
        .map(|tree| (*tree).clone())
        .collect();
    let descriptors = tilo_actions::api::survey(&resources);
    instance.say(ToUi::Actions(tilo_app_window::catalogue::whole(
        &descriptors,
    )));
    instance.flush();
    descriptors
}

/// The rows a view binds to published actions are those actions' places: `file` is one action
/// whose two folder rows are its choices, a press of one runs it with the arguments the view gave,
/// and `unfile`'s row runs it once through the API, as an agent's invocation would.
#[test]
fn a_menu_rows_a_view_binds_are_their_actions_places() {
    tilo_app_window::i18n::ensure();
    let (mut instance, mut harness) = opened();
    filed(&instance, "Work");
    exchange(&mut instance, &mut harness);
    let descriptors = publish_actions(&mut instance);
    exchange(&mut instance, &mut harness);
    let menu = instance
        .root_tree()
        .expect("the note's page")
        .of_kind("ui.MenuButton")
        .first()
        .map(|node| node.key.clone())
        .expect("the note's menu");
    harness.click_named(&menu).expect("the menu opens");
    exchange(&mut instance, &mut harness);
    harness.relayout();
    let file = descriptors
        .iter()
        .find(|descriptor| descriptor.address.action == "file")
        .expect("the app publishes the action the rows run");
    let routes = harness.action_ui_routes(&file.address);
    assert_eq!(
        routes.len(),
        2,
        "the two folder rows are the action's choices: {routes:?}"
    );
    let home = routes
        .iter()
        .map(|route| route.bounds.expect("the row is laid out"))
        .max_by(|left, right| left.y0.total_cmp(&right.y0))
        .expect("a row");
    harness.click_at(home.center().x, home.center().y);
    exchange(&mut instance, &mut harness);
    let shown = instance.root_tree().expect("the note's page");
    let menus = shown.of_kind("ui.MenuButton");
    assert_eq!(
        menus.first().expect("the note's menu").props.get("label"),
        Some(&Value::text("Home")),
        "the press ran the action with the arguments its row gave"
    );
    // The note stands in Home now: its menu files it back into the inbox, once, through the API.
    harness.click_named(&menu).expect("the menu opens");
    exchange(&mut instance, &mut harness);
    harness.relayout();
    let unfile = descriptors
        .iter()
        .find(|descriptor| descriptor.action_label == "Inbox")
        .expect("the app publishes the action the row runs");
    let routes = harness.action_ui_routes(&unfile.address);
    let [route] = routes.as_slice() else {
        panic!("the row is the action's one route: {routes:?}");
    };
    let bounds = route.bounds.expect("the row is laid out");
    harness.click_at(bounds.center().x, bounds.center().y);
    exchange(&mut instance, &mut harness);
    assert_eq!(
        instance.take_chosen().map(|(_, address, _)| address),
        Some(unfile.address.clone()),
        "one press runs the action once, through the API"
    );
    assert!(instance.take_chosen().is_none(), "and not a second action");
}
