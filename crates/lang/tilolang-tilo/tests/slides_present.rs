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
