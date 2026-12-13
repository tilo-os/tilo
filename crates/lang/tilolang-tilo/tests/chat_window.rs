//! Chat's window as a person sees it on a desktop with no Tilo session: the window draws its own
//! frame, with its one bar across the top and the window's controls in it. A person who points at
//! what the window draws reaches it there: the Assistant section's empty state, its "Create
//! assistant" under the empty state's words, and a press on it that makes the assistant or says
//! why it could not.

#![cfg(target_os = "linux")]

use std::cell::RefCell;
use std::rc::Rc;

use serde_json::json;
use tilo_app_window::AppWindow;
use tilo_render_protocol::patch::{self, local::pair};
use tilolang_runtime::ResourceRef;
use tilolang_runtime::delegate::Invocation;
use tilolang_tilo::background::Waker;
use tilolang_tilo::host::{Host, RootView};
use tilolang_tilo::instance::{Config, Instance, Mode, Platform};
use tilolang_tilo::names::Installed;
use ui::headless::Driver;

use crate::fixtures::Sent;

/// Where something stands on the window, in logical pixels.
#[derive(Clone, Copy, Debug)]
struct Rect {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
}

impl Rect {
    fn new(x0: f64, y0: f64, x1: f64, y1: f64) -> Self {
        Self { x0, y0, x1, y1 }
    }

    fn center(self) -> (f64, f64) {
        (self.x0.midpoint(self.x1), self.y0.midpoint(self.y1))
    }

    fn meets(self, other: Self) -> bool {
        self.x0 < other.x1 && other.x0 < self.x1 && self.y0 < other.y1 && other.y0 < self.y1
    }
}

const CHAT: &str = "so.tilo.chat";
const SOURCE: &str = include_str!("../../../../apps/tl/chat/app.tl");
const IDS: &str = include_str!("../../../../apps/tl/chat/app.ids");
const SIZE: (u32, u32) = (1280, 800);
/// How many times the window and its instance may answer each other before the frames are taken
/// as they are.
const EXCHANGES: usize = 12;

/// The Chat package beside the workspace's, whose record of its agents the Assistant section reads.
struct Chat;

impl Platform for Chat {
    fn load(&self, host: &Host) -> u64 {
        let workspace = tilolang_tilo::platform::platform_packages()
            .expect("the platform reads")
            .into_iter()
            .find(|meta| meta.app == "tilo.workspace")
            .expect("the workspace's package");
        host.runtime()
            .load_foreign(workspace)
            .expect("the workspace's package loads");
        host.load_builtin(SOURCE, IDS).expect("the Chat package");
        0
    }

    fn phrase(&self, id: &str, _: &[(String, String)]) -> String {
        id.to_owned()
    }

    fn now(&self) -> String {
        "2026-11-28T09:00:00Z".to_owned()
    }

    fn waker(&self) -> Waker {
        std::sync::Arc::new(|| {})
    }
}

/// The workspace's record of its agents, where the session publishes it.
fn roster() -> ResourceRef {
    ResourceRef::parse_id(
        "workspace:tilo.workspace.agent",
        "tilo.workspace#WorkspaceAgent",
    )
    .expect("a resource id")
}

/// A channel made through Chat's own action, as Ada.
fn new_channel(instance: &Instance, name: &str) {
    let host = instance.host().expect("the host");
    let id = host
        .package(CHAT)
        .expect("the package")
        .meta
        .actions
        .iter()
        .find(|declared| declared.name == "new_channel")
        .expect("Chat makes channels")
        .id
        .clone();
    let root = host.root_of(CHAT).expect("the Chat root");
    let ada = tilolang_runtime::Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada"));
    host.runtime()
        .invoke_action(
            &ada,
            (
                id.as_str(),
                vec![
                    tilolang_runtime::Value::resource(&root),
                    tilolang_runtime::Value::text(name),
                ],
            ),
        )
        .expect("the channel is made");
}

/// Chat's window in a workspace that keeps no assistant, framed by itself as a window on a desktop
/// that leaves decorations to the client draws itself, in the dark theme.
fn opened() -> (Instance, Driver) {
    let (app_end, window_end) = pair();
    let mut instance = Instance::new(
        Config {
            app: CHAT.to_owned(),
            me: "ada".into(),
            mode: Mode::Live,
            device: None,
            store: tilolang_tilo::resources::ResourceStore::in_memory(),
            root: RootView::default(),
            sink: None,
            link_home: None,
        },
        Rc::new(Chat),
        Rc::new(Installed),
        Box::new(app_end),
    );
    instance.sync();
    instance
        .host()
        .expect("the host")
        .runtime()
        .set_reading(&roster(), &json!({ "agents": [] }).to_string())
        .expect("the roster reads");
    new_channel(&instance, "general");
    instance.update();
    let window = AppWindow::new(Box::new(window_end), Vec::new());
    let mut theme = tilo_ui_base::Theme::dark();
    theme.reduce_motion = true;
    let mut harness = Driver::new_with_theme(ui::State::new(), Box::new(window), SIZE, theme);
    harness.send(&ui::winit::event::WindowEvent::Focused(true));
    harness.present_in_window_bar();
    harness.host_window_controls();
    let mut off = (instance, harness);
    exchange(&mut off.0, &mut off.1);
    off
}

/// Let the window and its instance answer each other until neither has more to say.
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

/// Where the window draws what reads `name`, as assistive technology and the pointer find it.
fn drawn(harness: &Driver, name: &str) -> Option<Rect> {
    let id = harness.a11y_node_named(name)?;
    harness
        .a11y_nodes()
        .into_iter()
        .find(|(node, _)| *node == id)
        .and_then(|(_, node)| node.bounds())
        .map(|b| Rect::new(b.x0, b.y0, b.x1, b.y1))
}

/// Every place the window draws something by `name`.
fn all_drawn(harness: &Driver, name: &str) -> Vec<Rect> {
    harness
        .a11y_nodes()
        .into_iter()
        .filter(|(_, node)| node.label() == Some(name))
        .filter_map(|(_, node)| node.bounds())
        .map(|b| Rect::new(b.x0, b.y0, b.x1, b.y1))
        .collect()
}

/// Press what reads `name` with the pointer, at the middle of where it is drawn.
fn click(instance: &mut Instance, harness: &mut Driver, name: &str) {
    let Some(at) = drawn(harness, name) else {
        shoot(harness, &format!("missing-{name}"));
        let said: Vec<String> = harness
            .a11y_nodes()
            .into_iter()
            .filter_map(|(_, node)| node.label().map(str::to_owned))
            .collect();
        panic!("the window draws {name}: it reads {said:?}");
    };
    let (x, y) = at.center();
    harness.click_at(x, y);
    exchange(instance, harness);
}

/// The directory a capture is written to: beside the test's built binary, as the other shots are.
fn captures() -> std::path::PathBuf {
    std::env::current_exe()
        .expect("the test's binary")
        .parent()
        .expect("its directory")
        .parent()
        .expect("the profile's directory")
        .parent()
        .expect("the build's directory")
        .join("chat-window-shot")
}

fn shoot(harness: &Driver, name: &str) {
    let out = captures();
    std::fs::create_dir_all(&out).expect("the captures' directory");
    let path = out.join(format!("{name}.png"));
    harness.render_png(&path);
    assert!(
        std::fs::metadata(&path).is_ok_and(|held| held.len() > 0),
        "the capture is written: {}",
        path.display()
    );
}

/// The window frames itself with one bar: one set of the window's controls, standing in the row
/// across the window's top, and nothing of the app's runs into them.
#[test]
fn a_window_that_frames_itself_has_one_bar_with_one_set_of_controls() {
    let (mut instance, mut harness) = opened();
    click(&mut instance, &mut harness, "general");
    shoot(&harness, "channel-open");
    for control in ["Minimize", "Maximize", "Close"] {
        let found = all_drawn(&harness, control);
        assert_eq!(found.len(), 1, "one {control} in the window: {found:?}");
    }
    let close = drawn(&harness, "Close").expect("the window's close");
    let minimize = drawn(&harness, "Minimize").expect("the window's minimize");
    for (_, node) in harness.a11y_nodes() {
        let Some(b) = node.bounds() else { continue };
        let rect = Rect::new(b.x0, b.y0, b.x1, b.y1);
        let label = node.label().unwrap_or_default();
        if ["Minimize", "Maximize", "Close", "Restore"].contains(&label)
            || !node.children().is_empty()
        {
            continue;
        }
        let pill = Rect::new(minimize.x0, close.y0, close.x1, close.y1);
        assert!(
            !rect.meets(pill),
            "{label:?} at {rect:?} runs into the window's controls at {pill:?}"
        );
    }
}

/// Open Chat's `sub_agents` view in the detail pane, as a link or search hit does.
fn open_sub_agents(instance: &mut Instance, harness: &mut Driver) {
    let (root, view_id) = {
        let host = instance.host().expect("the host");
        let root = host.root_of(CHAT).expect("the Chat root");
        let view_id = host
            .package(CHAT)
            .expect("the package")
            .meta
            .views
            .iter()
            .find(|v| v.name == "sub_agents")
            .expect("the sub_agents view")
            .id
            .clone();
        (root, view_id)
    };
    instance.open_with(
        &patch::ResourceRef {
            id: root.id_string(),
            ty: root.ty.clone(),
        },
        &view_id,
    );
    exchange(instance, harness);
}

/// The empty state's one step stands centred under its words, and a pointer press on it, where the
/// window draws it, asks the workspace's record to make the assistant.
#[test]
fn create_assistant_stands_in_the_empty_state_and_a_click_makes_it() {
    let (mut instance, mut harness) = opened();
    open_sub_agents(&mut instance, &mut harness);
    let heading =
        drawn(&harness, "You have no assistant in this workspace").expect("the empty state");
    let button = drawn(&harness, "Create assistant").expect("the button");
    assert!(
        (button.center().0 - heading.center().0).abs() < 2.0
            && button.y0 > heading.y0
            && button.y1 <= heading.y1,
        "the button stands centred in the empty state, under its words: {button:?} in {heading:?}"
    );
    let sent = Rc::new(RefCell::new(Vec::new()));
    instance
        .host()
        .expect("the host")
        .runtime()
        .set_invoker(Sent(Rc::clone(&sent)));
    click(&mut instance, &mut harness, "Create assistant");
    let sent = sent.borrow();
    assert!(
        matches!(
            sent.as_slice(),
            [Invocation::Action { name, .. }] if name == "create-agent"
        ),
        "the click asks the workspace's record to make the assistant: {sent:?}"
    );
}

/// A workspace that refuses the assistant says why under the button, where the person pressed.
#[test]
fn a_refused_assistant_says_why() {
    let (mut instance, mut harness) = opened();
    open_sub_agents(&mut instance, &mut harness);
    click(&mut instance, &mut harness, "Create assistant");
    shoot(&harness, "assistant-refused");
    let said: Vec<String> = harness
        .a11y_nodes()
        .into_iter()
        .flat_map(|(_, node)| {
            [node.label(), node.description(), node.value()]
                .into_iter()
                .flatten()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(
        said.iter()
            .any(|said| said.contains("The assistant could not be created")),
        "{said:?}"
    );
}

/// The colour the window shows at `(x, y)`, in logical pixels of a window drawn at scale 1.
fn pixel(frame: &[u8], (x, y): (f64, f64)) -> [u8; 4] {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a point on the window, in whole pixels"
    )]
    let at = (y as usize)
        .checked_mul(SIZE.0 as usize)
        .and_then(|row| row.checked_add(x as usize))
        .and_then(|index| index.checked_mul(4))
        .expect("a point on the window");
    let mut colour = [0; 4];
    colour.copy_from_slice(frame.get(at..at.saturating_add(4)).expect("on the window"));
    colour
}

/// The row chosen by a click shows its selection and nothing around it; the keyboard brings a
/// focus ring back, on the selection's own edge, never around the row's whole box beside it.
#[test]
fn a_selected_row_shows_selection_and_the_keyboard_rings_its_edge() {
    let (mut instance, mut harness) = opened();
    click(&mut instance, &mut harness, "Unread");
    let row = drawn(&harness, "Unread").expect("the chosen row");
    let other = drawn(&harness, "general").expect("a row not chosen");
    let y = row.center().1;
    // Inside the selection, at its trailing edge and well within it; and the row's box past the
    // selection's edge, beside the same place on a row nobody chose.
    let edge = (row.x1 - 9.0, y);
    let within = (row.x1 - 30.0, y);
    let beside = (row.x1 - 3.0, y);
    let beside_other = (row.x1 - 3.0, other.center().1);

    let clicked = harness.render_rgba();
    assert_eq!(
        pixel(&clicked, edge),
        pixel(&clicked, within),
        "a row chosen by a click shows its selection, with no ring on it"
    );
    assert_eq!(
        pixel(&clicked, beside),
        pixel(&clicked, beside_other),
        "nothing is drawn around the chosen row's box"
    );

    harness.key("Down");
    harness.key("Up");
    exchange(&mut instance, &mut harness);
    shoot(&harness, "keyboard-focus");
    let keyed = harness.render_rgba();
    assert_ne!(
        pixel(&keyed, edge),
        pixel(&keyed, within),
        "the keyboard rings the row it stands on"
    );
    assert_eq!(
        pixel(&keyed, beside),
        pixel(&keyed, beside_other),
        "the ring stands on the selection's edge, not around the row's box"
    );
}
