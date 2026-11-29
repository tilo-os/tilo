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

/// The bounds `harness` draws the control named `name` in.
fn drawn_at(harness: &::ui::headless::Driver, name: &str) -> tilo_ui_base::kurbo::Rect {
    let at = harness
        .a11y_node_named(name)
        .and_then(|id| {
            harness
                .a11y_nodes()
                .into_iter()
                .find(|(node, _)| *node == id)
                .and_then(|(_, node)| node.bounds())
        })
        .unwrap_or_else(|| panic!("the window draws {name}"));
    tilo_ui_base::kurbo::Rect::new(at.x0, at.y0, at.x1, at.y1)
}

/// The speaker's view of a written deck shows the slide coming next as it is: its words, not an
/// empty page.
#[test]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "pixel coordinates inside the rendered frame"
)]
fn the_speaker_sees_the_next_slide_with_its_words() {
    use tilo_ui_base::widget::AudiencePresentationProvider;

    let (mut instance, mut harness) = drawn_window();
    let host = instance.host().expect("the host");
    let deck = host.root_of(APP).expect("the deck");
    call(
        &host,
        "add_slides",
        vec![
            Value::resource(&deck),
            Value::text(
                r#"[{"title": "Quarterly review", "body": "Where the team stands"},
                    {"title": "What we shipped", "body": "Presenting on two screens"}]"#,
            ),
            Value::Opt(None),
        ],
    );
    exchange(&mut instance, &mut harness);
    let present = drawn_at(&harness, "Present");
    harness.click_at(
        present.x0.midpoint(present.x1),
        present.y0.midpoint(present.y1),
    );
    exchange(&mut instance, &mut harness);
    app_window(&mut harness).on_audience_presentation_changed(true);
    exchange(&mut instance, &mut harness);

    let frame = harness.render_rgba();
    if let Some(dir) = std::env::var_os("TL_SHELL_SHOTS") {
        harness.render_png(&std::path::Path::new(&dir).join("speaker-view.png"));
    }
    let next = drawn_at(&harness, "Next slide").inset(-4.0);
    // The slide's place in whole pixels, a few inside its edge.
    let (left, top, right, bottom) = (
        next.x0.ceil() as usize,
        next.y0.ceil() as usize,
        next.x1.floor() as usize,
        next.y1.floor() as usize,
    );
    let at = |x: usize, y: usize| {
        let index = (y * 1440 + x) * 4;
        [frame[index], frame[index + 1], frame[index + 2]]
    };
    let ground = at(left, bottom - 1);
    let written = (top..bottom)
        .flat_map(|y| (left..right).map(move |x| (x, y)))
        .filter(|&(x, y)| at(x, y) != ground)
        .count();
    assert!(
        written > 200,
        "the next slide shows its words: {written} pixels apart from its ground {ground:?} in \
         {next:?}"
    );
}

/// The slide the speaker's view says it shows, as its heading reads: "Slide 3 / 12".
fn shown_slide(harness: &::ui::headless::Driver) -> String {
    harness
        .a11y_nodes()
        .into_iter()
        .find_map(|(_, node)| {
            node.label()
                .filter(|label| label.starts_with("Slide ") && label.contains(" / "))
                .map(str::to_owned)
        })
        .expect("the speaker's view names the slide it shows")
}

/// A presenter types a slide's number to go there, as each digit comes, and Enter ends it; with
/// nothing typed, Enter goes on to the next slide. A digit alone goes to its slide at once.
#[test]
fn a_typed_slide_number_goes_to_that_slide() {
    let (mut instance, mut harness) = drawn_window();
    let host = instance.host().expect("the host");
    let deck = host.root_of(APP).expect("the deck");
    let outline: Vec<String> = (1..=12)
        .map(|n| format!(r#"{{"title": "Point {n}"}}"#))
        .collect();
    call(
        &host,
        "add_slides",
        vec![
            Value::resource(&deck),
            Value::text(format!("[{}]", outline.join(","))),
            Value::Opt(None),
        ],
    );
    exchange(&mut instance, &mut harness);
    let present = drawn_at(&harness, "Present");
    harness.click_at(
        present.x0.midpoint(present.x1),
        present.y0.midpoint(present.y1),
    );
    exchange(&mut instance, &mut harness);
    assert_eq!(shown_slide(&harness), "Slide 1 / 12");

    let mut press = |key: &str| {
        harness.key(key);
        exchange(&mut instance, &mut harness);
        shown_slide(&harness)
    };
    assert_eq!(
        press("3"),
        "Slide 3 / 12",
        "a digit alone goes to its slide"
    );
    assert_eq!(
        press("Enter"),
        "Slide 3 / 12",
        "Enter ends the number typed"
    );
    assert_eq!(press("1"), "Slide 1 / 12", "a new number starts");
    assert_eq!(
        press("2"),
        "Slide 12 / 12",
        "the next digit goes on its end"
    );
    assert_eq!(
        press("Enter"),
        "Slide 12 / 12",
        "Enter keeps the slide typed"
    );
    assert_eq!(
        press("Enter"),
        "Slide 1 / 12",
        "with nothing typed, Enter goes on"
    );
    assert_eq!(press("7"), "Slide 7 / 12");
    assert_eq!(
        press("9"),
        "Slide 9 / 12",
        "a digit that makes a number the deck has no slide of starts a new number"
    );
}
