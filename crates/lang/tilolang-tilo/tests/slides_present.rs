//! Pressing Present in a Slides window the host runs starts the presentation, however the window
//! asks for it: the deck's clock starts and the window presents. The button is bound to the action
//! that starts the clock, so the window asks for that action by its address, as the palette does;
//! the view's own part of the press (presenting) runs with it.

use std::rc::Rc;
use std::sync::Arc;

use crate::window_reads::{tell, told};
use tilo_render_protocol::patch::local::{End, pair};
use tilo_render_protocol::patch::{self as ui, Level, ToApp, ToUi};
use tilolang_runtime::value::Value;
use tilolang_runtime::{Actor, InvokeOutcome, UiNode};
use tilolang_tilo::background::Waker;
use tilolang_tilo::host::{Host, RootView};
use tilolang_tilo::instance::{Config, Instance, Mode, Platform};
use tilolang_tilo::runtime::NameHost;
use tilolang_tilo::runtime::ids::MemberId;

const SLIDES: (&str, &str) = (
    include_str!("../../../../apps/tl/slides/app.tl"),
    include_str!("../../../../apps/tl/slides/app.ids"),
);
const APP: &str = "so.tilo.slides";

struct Slides;

impl Platform for Slides {
    fn load(&self, host: &Host) -> u64 {
        host.load_builtin(SLIDES.0, SLIDES.1).unwrap();
        0
    }

    fn phrase(&self, id: &str, _args: &[(String, String)]) -> String {
        id.to_owned()
    }

    fn now(&self) -> String {
        "2026-11-23T09:00:00Z".to_owned()
    }

    fn waker(&self) -> Waker {
        Arc::new(|| {})
    }
}

struct Alone;

impl NameHost for Alone {
    fn name(&self, who: &Actor) -> String {
        who.id().to_owned()
    }
}

/// Ada's Slides window, and the window's end of what it sends.
fn window() -> (Instance, End) {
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
        Rc::new(Slides),
        Rc::new(Alone),
        Box::new(app_end),
    );
    instance.sync();
    (instance, window_end)
}

/// What a slides action answered, run by Ada.
fn call(host: &Host, action: &str, args: Vec<Value>) -> Value {
    let id = host
        .package(APP)
        .expect("the slides package")
        .meta
        .actions
        .iter()
        .find(|held| held.name == action)
        .unwrap_or_else(|| panic!("the action `{action}`"))
        .id
        .clone();
    let ada = Actor::from(MemberId::person("ada"));
    match host.runtime().invoke_action(&ada, (id.as_str(), args)) {
        Ok(InvokeOutcome::Done(value)) => value,
        other => panic!("`{action}` answered {other:?}"),
    }
}

/// The button labelled `label` in `node`'s tree.
fn button<'a>(node: &'a UiNode, label: &str) -> Option<&'a UiNode> {
    if node.kind == "ui.Button" && node.props.get("label").and_then(Value::as_text) == Some(label) {
        return Some(node);
    }
    node.children.iter().find_map(|child| button(child, label))
}

/// Whether `value` is a set flag, as a view's state holds one.
fn set(value: Option<Value>) -> bool {
    match value {
        Some(Value::Bool(on)) => on,
        Some(Value::Int(on)) => on != 0,
        Some(Value::Opt(Some(inner))) => set(Some(*inner)),
        _ => false,
    }
}

#[test]
fn present_asked_for_by_its_action_presents_the_deck() {
    let (mut instance, mut far) = window();
    let host = instance.host().expect("the host");
    let deck = host.root_of(APP).expect("the deck");
    call(&host, "add_slide", vec![Value::resource(&deck)]);
    instance.update();
    instance.sync();
    let view = instance.view(Level::Root).expect("the deck's window");
    assert!(
        button(view.borrow().tree(), "Present").is_some(),
        "the deck offers Present: {:#?}",
        view.borrow().tree()
    );
    told(&mut far);
    tell(
        &mut instance,
        &mut far,
        ToApp::Invoke {
            address: tilo_actions::ActionAddress::new(
                tilolang_tilo::naming::resource_id(APP, &deck.id_string()),
                "begin_presenting",
            ),
            argument: None,
        },
    );
    instance.sync();
    let messages = told(&mut far);
    let kinds: Vec<String> = messages
        .iter()
        .map(|message| format!("{message:?}").chars().take(160).collect())
        .collect();
    assert!(
        !matches!(
            host.runtime().read(&deck, "presenting_since"),
            Ok(Value::Opt(None))
        ),
        "the deck's clock starts: {:?}",
        host.runtime().read(&deck, "presenting_since")
    );
    assert!(
        set(view.borrow().view_state("presenting")),
        "the window presents: {:?}; it was told {kinds:#?}",
        view.borrow().view_state("presenting")
    );
    assert!(
        messages.iter().any(|message| matches!(
            message,
            ToUi::Patch { patches, .. } if patches.iter().any(|patch| matches!(
                patch,
                ui::Patch::SetProp { name, value: Some(ui::Value::Bool(true)), .. }
                    if name == "showing"
            ))
        )),
        "the window is told to show the presentation: {kinds:#?}"
    );
}

/// How many times the window and its instance may answer each other before the frames are taken
/// as they are.
const EXCHANGES: usize = 12;

/// Ada's Slides window as the host draws it on her laptop.
fn drawn_window() -> (Instance, ::ui::headless::Driver) {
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
        Rc::new(Slides),
        Rc::new(Alone),
        Box::new(app_end),
    );
    instance.sync();
    let window = tilo_app_window::AppWindow::new(Box::new(window_end), Vec::new());
    let mut theme = tilo_ui_base::Theme::dark();
    theme.reduce_motion = true;
    let mut harness = ::ui::headless::Driver::new_with_theme(
        ::ui::State::new(),
        Box::new(window),
        (1440, 900),
        theme,
    );
    exchange(&mut instance, &mut harness);
    (instance, harness)
}

/// The window the harness draws.
fn app_window(harness: &mut ::ui::headless::Driver) -> &mut tilo_app_window::AppWindow {
    harness
        .root_widget_mut()
        .as_any_mut()
        .and_then(|widget| widget.downcast_mut::<tilo_app_window::AppWindow>())
        .expect("the app's window")
}

/// Let the window and its instance answer each other until neither has more to say.
fn exchange(instance: &mut Instance, harness: &mut ::ui::headless::Driver) {
    for _ in 0..EXCHANGES {
        instance.settle_pending();
        let (moved, received, owing) = {
            let window = app_window(harness);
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

/// Presented where a television stands beside the laptop, the room's window shows the slide: its
/// own colour fills the television, not an empty window.
#[test]
fn the_rooms_window_shows_the_slide_being_presented() {
    use tilo_ui_base::widget::AudiencePresentationProvider;

    let (mut instance, mut harness) = drawn_window();
    let host = instance.host().expect("the host");
    let deck = host.root_of(APP).expect("the deck");
    call(&host, "add_slide", vec![Value::resource(&deck)]);
    exchange(&mut instance, &mut harness);
    let present = harness
        .a11y_node_named("Present")
        .and_then(|id| {
            harness
                .a11y_nodes()
                .into_iter()
                .find(|(node, _)| *node == id)
                .and_then(|(_, node)| node.bounds())
        })
        .expect("the deck draws Present");
    harness.click_at(
        present.x0.midpoint(present.x1),
        present.y0.midpoint(present.y1),
    );
    exchange(&mut instance, &mut harness);

    // With no second screen, the window itself shows the slide, filling it.
    let frame = harness.render_rgba();
    let (laptop_width, laptop_height) = (1440_u32, 900_u32);
    let index = (((laptop_height / 2) * laptop_width + laptop_width / 2) * 4) as usize;
    let slide = [frame[index], frame[index + 1], frame[index + 2]];
    let ground = tilo_ui_base::Theme::dark()
        .tokens
        .colors
        .surfaces
        .content
        .to_rgba8();
    assert_ne!(
        slide,
        [ground.r, ground.g, ground.b],
        "the slide fills the window presenting it"
    );

    let window = app_window(&mut harness);
    assert!(
        window.audience_presentation_request().is_some(),
        "the presented deck asks for the room's window"
    );
    window.on_audience_presentation_changed(true);
    exchange(&mut instance, &mut harness);

    let theme = tilo_ui_base::Theme::dark();
    let (width, height) = (1920_u32, 1080_u32);
    let rect = tilo_ui_base::kurbo::Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
    let mut scene = tilo_ui_base::widget::Scene::new();
    let window = app_window(&mut harness);
    let drawn = tilo_ui_base::text_render::with_layout_renderer(&theme, |text| {
        window.draw_audience_presentation(
            &mut scene,
            tilo_ui_base::kurbo::Affine::IDENTITY,
            text,
            &theme,
            rect,
        )
    });
    assert!(drawn, "the room's window is drawn");
    let black = tilo_ui_base::peniko::Color::from_rgba8(0, 0, 0, 255);
    let picture = tilo_ui_base::offscreen::render_picture(&scene, width, height, black)
        .expect("the room's window renders");
    let at = |x: u32, y: u32| {
        let index = ((y * width + x) * 4) as usize;
        [picture[index], picture[index + 1], picture[index + 2]]
    };
    assert_eq!(
        at(width / 2, height / 2),
        slide,
        "the slide fills the room's window"
    );
    // The new slide's title box holds no words yet, and the room sees none: no hint to write.
    let written: Vec<(u32, u32)> = (150..900)
        .flat_map(|x| (140..250).map(move |y| (x, y)))
        .filter(|&(x, y)| at(x, y) != slide)
        .take(3)
        .collect();
    assert!(
        written.is_empty(),
        "the room sees an empty text box as the slide's own colour: drawn at {written:?}"
    );
}
