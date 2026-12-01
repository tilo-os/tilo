//! A link to one of the workspace's agents (`settings://workspace/agent/<id>`) as a person follows
//! it: Settings is opened at the agent's record, as anything is opened in the app that shows it,
//! and its window shows the agent's entry under People and access. The place is the window's own:
//! the page scrolls to it once, a row built again or the page opened again later stays where the
//! person put it, and a second window keeps its own place.

#![cfg(target_os = "linux")]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "test assertions"
)]

use std::rc::Rc;

use tilo_app_window::AppWindow;
use tilo_render_protocol::patch::local::pair;
use tilolang_runtime::Value;
use tilolang_tilo::background::Waker;
use tilolang_tilo::effects::OpenEffect;
use tilolang_tilo::host::{Host, RootView};
use tilolang_tilo::instance::{Config, Instance, Mode, Platform};
use tilolang_tilo::names::Installed;
use ui::headless::Driver;

/// A phone held upright: the People section fills it, and the agents stand below the fold.
const SIZE: (u32, u32) = (390, 640);
/// How many times the window and its instance may answer each other before the frames are taken
/// as they are.
const EXCHANGES: usize = 16;

/// Settings as it ships, over a workspace of three people and one agent at work.
struct Settings(Rc<tilolang::Compiled>);

impl Platform for Settings {
    fn load(&self, host: &Host) -> u64 {
        host.load_compiled(&self.0).expect("Settings loads");
        tilolang_tilo::platform::load(host.runtime(), &self.0.meta.uses);
        crate::fixtures::settings_sections(host);
        crate::fixtures::set_reading(
            host,
            "workspace/access",
            &serde_json::from_str(crate::settings_workspace::ACCESS).expect("the access reads"),
        );
        agents(host, "Researcher");
        0
    }

    fn phrase(&self, id: &str, _: &[(String, String)]) -> String {
        id.to_owned()
    }

    fn now(&self) -> String {
        "2026-12-01T09:00:00Z".to_owned()
    }

    fn waker(&self) -> Waker {
        std::sync::Arc::new(|| {})
    }
}

/// The workspace's record of its agents, the one at work called `name`.
fn agents(host: &Host, name: &str) {
    let mut agents: serde_json::Value =
        serde_json::from_str(crate::settings_workspace::AGENTS).expect("the agents read");
    agents["agents"][0]["name"] = serde_json::Value::from(name);
    crate::fixtures::set_reading(host, "workspace:tilo.workspace.agent", &agents);
}

/// A Settings window over `store`, drawn as a person's window draws it.
fn window(
    compiled: &Rc<tilolang::Compiled>,
    store: &tilolang_tilo::resources::ResourceStore,
) -> (Instance, Driver) {
    let (app_end, window_end) = pair();
    let mut instance = Instance::new(
        Config {
            app: "so.tilo.settings".to_owned(),
            me: "ada".into(),
            mode: Mode::Live,
            device: None,
            store: store.clone(),
            root: RootView::default(),
            sink: None,
            link_home: None,
        },
        Rc::new(Settings(Rc::clone(compiled))),
        Rc::new(Installed),
        Box::new(app_end),
    );
    instance.sync();
    instance.update();
    let window = AppWindow::new(Box::new(window_end), Vec::new());
    let mut theme = tilo_ui_base::Theme::light();
    theme.reduce_motion = true;
    let harness = Driver::new_with_theme(ui::State::new(), Box::new(window), SIZE, theme);
    let mut opened = (instance, harness);
    exchange(&mut opened.0, &mut opened.1);
    opened
}

/// Let the window and its instance answer each other until neither has more to say.
fn exchange(instance: &mut Instance, harness: &mut Driver) {
    for _ in 0..EXCHANGES {
        instance.sync();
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

/// Follow `settings://workspace/agent/<agent>` into `instance`'s window, through the same open
/// the session runs for it.
fn follow(instance: &mut Instance, harness: &mut Driver, agent: &str) {
    let target = tilo_desktop_search::providers::settings::opening(
        "ws-1",
        &ui::shell::settings_anchor(&format!("settings://workspace/agent/{agent}"))
            .expect("the link names a page"),
    );
    assert_eq!(
        target.address.action, "open",
        "the link opens Settings at the agent"
    );
    let anchor = target
        .arguments
        .values()
        .find_map(serde_json::Value::as_str)
        .expect("the open names what it opens")
        .to_owned();
    instance
        .open_requests()
        .borrow_mut()
        .push(OpenEffect::Open { anchor });
    exchange(instance, harness);
}

/// Show the page `page`, as its row of the sidebar does.
fn show_page(instance: &mut Instance, harness: &mut Driver, page: &str) {
    let host = instance.host().expect("the host");
    crate::settings_panes::invoke(&host, "open_pane", vec![Value::text(page)]);
    instance.store_moved();
    exchange(instance, harness);
}

/// The top of the agent's row `name` in the window, in logical pixels: where the window draws
/// it, past what the page has scrolled.
fn row_top(harness: &Driver, name: &str) -> f64 {
    let inspection = harness.inspection();
    let nodes = inspection.root.nodes();
    let row = nodes
        .iter()
        .find(|node| {
            node.semantics
                .as_ref()
                .is_some_and(|semantics| semantics.name.as_deref() == Some(name))
        })
        .unwrap_or_else(|| panic!("the window draws {name}"));
    row.rect[1]
}

/// The place the window's page keeps in view.
fn kept(instance: &Instance) -> Option<Value> {
    instance
        .root_tree()
        .expect("the window shows Settings")
        .of_kind("ui.Page")
        .first()
        .and_then(|page| page.props.get("keep").cloned())
}

#[test]
fn a_link_to_an_agent_shows_its_entry_once_in_the_window_it_opens() {
    let compiled = Rc::new(crate::settings_panes::settings().1);
    let store = tilolang_tilo::resources::ResourceStore::in_memory();
    let height = f64::from(SIZE.1);

    // The page on its own starts at its top, with the agents below the fold.
    let (mut window, mut drawn) = window(&compiled, &store);
    show_page(&mut window, &mut drawn, "workspace");
    assert!(
        row_top(&drawn, "Researcher") >= height,
        "the agent stands below the fold: {}",
        row_top(&drawn, "Researcher")
    );

    // Following the link on the page it names shows the agent, and leaves nothing in Settings'
    // history: the place is the window's own.
    let host = window.host().expect("the host");
    let root = host.root_of("so.tilo.settings").expect("Settings' root");
    let history = host.runtime().versions(&root).expect("its history").len();
    follow(&mut window, &mut drawn, "a1");
    assert_eq!(
        host.runtime().versions(&root).expect("its history").len(),
        history,
        "following a link adds no step to Settings' history"
    );
    let shown = row_top(&drawn, "Researcher");
    assert!(
        (0.0..height / 2.0).contains(&shown),
        "the link opens the window on the agent, near its top: {shown}"
    );
    assert_eq!(
        kept(&window),
        Some(Value::text("")),
        "once shown, the window lets go of the place"
    );

    // The person scrolls up a line; the agent's row is built again as the workspace renames it,
    // and the page stays where they put it.
    drawn.hover_at(195.0, 320.0);
    drawn.scroll(0.0, 1.0);
    exchange(&mut window, &mut drawn);
    let scrolled = row_top(&drawn, "Researcher");
    assert!(scrolled > shown, "the person scrolled up: {scrolled}");
    agents(&window.host().expect("the host"), "Field researcher");
    exchange(&mut window, &mut drawn);
    assert!(
        (row_top(&drawn, "Field researcher") - scrolled).abs() < 1.0,
        "a row built again leaves the page where the person put it"
    );

    // Another page and back, the page is where the person left it: the place does not come back.
    show_page(&mut window, &mut drawn, "appearance");
    show_page(&mut window, &mut drawn, "workspace");
    assert!(
        (row_top(&drawn, "Field researcher") - scrolled).abs() < 1.0,
        "the page opened again is where the person left it, not at the place: {}",
        row_top(&drawn, "Field researcher")
    );

    // Back at the page's top, the same link followed again on the same page shows the agent
    // again: the window let go of the place once it was shown, so a link can name it anew.
    drawn.hover_at(195.0, 320.0);
    drawn.scroll(0.0, 200.0);
    exchange(&mut window, &mut drawn);
    assert!(
        row_top(&drawn, "Field researcher") >= height,
        "the person scrolled back to the page's top: {}",
        row_top(&drawn, "Field researcher")
    );
    follow(&mut window, &mut drawn, "a1");
    let again = row_top(&drawn, "Field researcher");
    assert!(
        (0.0..height / 2.0).contains(&again),
        "the same link on the same page shows the agent again: {again}"
    );

    // Followed from another page, the link opens People and access as a press in the sidebar
    // does, a step of Settings' history, and shows the agent: the page is the one step, the place
    // none.
    drawn.hover_at(195.0, 320.0);
    drawn.scroll(0.0, 200.0);
    exchange(&mut window, &mut drawn);
    show_page(&mut window, &mut drawn, "appearance");
    let history = host.runtime().versions(&root).expect("its history").len();
    follow(&mut window, &mut drawn, "a1");
    assert_eq!(
        host.runtime().versions(&root).expect("its history").len(),
        history + 1,
        "the page it opens is one step of Settings' history, and the place none"
    );
    let from_elsewhere = row_top(&drawn, "Field researcher");
    assert!(
        (0.0..height / 2.0).contains(&from_elsewhere),
        "followed from another page, the link shows the agent: {from_elsewhere}"
    );
}

#[test]
fn each_window_keeps_its_own_place() {
    let compiled = Rc::new(crate::settings_panes::settings().1);
    // Two windows of the person's Settings, over the one workspace.
    let store = tilolang_tilo::resources::ResourceStore::in_memory();
    let height = f64::from(SIZE.1);
    // One already open on People and access, and one the link comes to as it opens.
    let (mut other, mut other_drawn) = window(&compiled, &store);
    show_page(&mut other, &mut other_drawn, "workspace");
    let (mut fresh, mut fresh_drawn) = window(&compiled, &store);
    follow(&mut fresh, &mut fresh_drawn, "a1");
    exchange(&mut other, &mut other_drawn);
    let top = row_top(&fresh_drawn, "Researcher");
    assert!(
        (0.0..height).contains(&top),
        "the window the link came to shows the agent: {top}, keeping {:?}",
        kept(&fresh)
    );
    assert!(
        row_top(&other_drawn, "Researcher") >= height,
        "the other window stays at its page's top"
    );
    assert_eq!(
        kept(&other),
        Some(Value::text("")),
        "the other window was asked for no place"
    );
}

/// What the window says in its bar, taken down once read so the next is the next said.
fn said() -> Option<String> {
    let notice = ui::window_toolbar::notice()?;
    ui::window_toolbar::withdraw(&notice);
    Some(notice.text)
}

#[test]
fn a_link_to_an_agent_that_is_gone_says_so() {
    let compiled = Rc::new(crate::settings_panes::settings().1);
    let store = tilolang_tilo::resources::ResourceStore::in_memory();
    let (mut window, mut drawn) = window(&compiled, &store);
    drawn.present_in_window_bar();
    show_page(&mut window, &mut drawn, "appearance");
    let host = window.host().expect("the host");
    let root = host.root_of("so.tilo.settings").expect("Settings' root");
    let history = host.runtime().versions(&root).expect("its history").len();
    let gone = Some("This agent is no longer in the workspace".to_owned());
    let _ = said();

    // A link to an agent the workspace never held says so, and the window stays as it was.
    follow(&mut window, &mut drawn, "nobody");
    assert_eq!(said(), gone, "the link says the agent is gone");

    // An agent taken out while the link to it was on its way: the same.
    let mut agents: serde_json::Value =
        serde_json::from_str(crate::settings_workspace::AGENTS).expect("the agents read");
    agents["agents"] = serde_json::Value::Array(Vec::new());
    crate::fixtures::set_reading(&host, "workspace:tilo.workspace.agent", &agents);
    exchange(&mut window, &mut drawn);
    follow(&mut window, &mut drawn, "a1");
    assert_eq!(said(), gone, "the link says the agent is gone");

    assert_eq!(
        host.runtime().versions(&root).expect("its history").len(),
        history,
        "a link to no agent opens no page"
    );
    assert_eq!(
        kept(&window),
        Some(Value::text("")),
        "the window keeps no place for an agent that is gone"
    );
}
