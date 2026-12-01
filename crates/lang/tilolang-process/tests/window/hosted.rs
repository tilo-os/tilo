//! A hosted tilolang app as a person uses it: the window process's own window (the app window's
//! half, `HostedWindow`) driven by pointer and key events, over a real patch connection to a
//! tilolang host running the app's instance on a broker the test plays: in the headless frame
//! harness, and in the live `App` a window process runs, fed input as its surface feeds it.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::arithmetic_side_effects,
    reason = "pixels of a small frame: coordinates and counts are tiny, and the arithmetic is the \
              comparison itself"
)]

use std::rc::Rc;
use std::sync::Arc;

use collaboration::{CollabRequest, CollaborationManager, RouteSpec};
use tilo_render_protocol::channel::Channel;
use tilo_render_protocol::patch::unix::ChannelTransport;
use tilolang_process::TilolangProcess;
use tilolang_process::hosted::{Hosted, Spec};
use tilolang_process::phrases::Phrases;
use tilolang_process::testing::{Broker, Inbox, Sent};
use tilolang_process::window::hosted::HostedWindow;
use tilolang_tilo::runtime::store::Store as _;
use ui::headless::Driver;
use ui::widget::Widget;

use crate::settle::{self, Woken};

#[path = "hosted/facts.rs"]
mod facts;

#[path = "hosted/cost.rs"]
mod cost;
#[path = "hosted/delivered_call.rs"]
mod delivered_call;

#[path = "hosted/find.rs"]
mod find;

#[path = "hosted/readings.rs"]
mod readings;

#[path = "hosted/language.rs"]
mod language;

#[path = "hosted/menus.rs"]
mod menus;

#[path = "hosted/app_prefs.rs"]
mod app_prefs;
#[path = "hosted/assistant.rs"]
mod assistant;

#[path = "hosted/availability.rs"]
mod availability;

#[path = "hosted/blank.rs"]
mod blank;
#[path = "hosted/clipboard.rs"]
mod clipboard;
#[path = "hosted/contacts_rows.rs"]
mod contacts_rows;
#[path = "hosted/form_answers.rs"]
mod form_answers;
#[path = "hosted/packages.rs"]
mod packages;
#[path = "hosted/place_switch.rs"]
mod place_switch;
#[path = "hosted/remote_form.rs"]
mod remote_form;

use packages::{package, package_of};

#[path = "hosted/offers.rs"]
mod offers;
#[path = "hosted/on_page.rs"]
mod on_page;

#[path = "hosted/typing.rs"]
mod typing;

#[path = "hosted/undo.rs"]
mod undo;

#[path = "hosted/writing.rs"]
mod writing;

#[path = "hosted/capture.rs"]
mod capture;

#[path = "hosted/secret_focus.rs"]
mod secret_focus;

#[path = "hosted/controls.rs"]
mod controls;

#[path = "hosted/refusal_shots.rs"]
mod refusal_shots;

#[path = "hosted/row_press.rs"]
mod row_press;

#[path = "hosted/passwords.rs"]
mod passwords;

#[path = "hosted/chat.rs"]
mod chat;
#[path = "hosted/emoji.rs"]
mod emoji;

#[path = "hosted/api.rs"]
mod api;
#[path = "hosted/books.rs"]
mod books;
#[path = "hosted/calculator.rs"]
mod calculator;
#[path = "hosted/calendar.rs"]
mod calendar;
#[path = "hosted/code_editor.rs"]
mod code_editor;
#[path = "hosted/counter.rs"]
mod counter;
#[path = "hosted/history.rs"]
mod history;
#[path = "hosted/history_undo.rs"]
mod history_undo;
#[path = "hosted/later_builds.rs"]
mod later_builds;
#[path = "hosted/mail.rs"]
mod mail;
#[path = "hosted/marks.rs"]
mod marks;
#[path = "hosted/members.rs"]
mod members;
#[path = "hosted/narrow.rs"]
mod narrow;
#[path = "hosted/notes_edit.rs"]
mod notes_edit;
#[path = "hosted/personal.rs"]
mod personal;
#[path = "hosted/places.rs"]
mod places;
#[path = "hosted/presence.rs"]
mod presence;
#[path = "hosted/selection.rs"]
mod selection;
#[path = "hosted/shortcuts.rs"]
mod shortcuts;
#[path = "hosted/slides_words.rs"]
mod slides_words;
#[path = "hosted/tasks_board.rs"]
mod tasks_board;
#[cfg(target_os = "linux")]
#[path = "hosted/terminal_shell.rs"]
mod terminal_shell;
#[path = "hosted/ticking.rs"]
mod ticking;
#[path = "hosted/two_windows.rs"]
mod two_windows;
#[path = "hosted/typst.rs"]
mod typst;
#[path = "hosted/window.rs"]
mod window;
#[path = "hosted/workspaces.rs"]
mod workspaces;

const NOTES: &str = "so.tilo.notes";
/// The library whose shelf a scenario fills.
const BOOKS: &str = "so.tilo.ebook";
/// The test's own notebook, whose notes' bodies are rich text.
const RICHBODY: &str = "so.tilo.lang.richbody";
/// The task list the person keeps.
const TASKS: &str = "so.tilo.tasks";
/// The widget gallery, whose sidebar picks one page of many.
const GALLERY: &str = "so.tilo.lang.gallery";
/// The calculator, whose expression is a field over the window's own state.
const CALCULATOR: &str = "so.tilo.calculator";
/// The conversations the workspace has.
const CHAT: &str = "so.tilo.chat";
/// What people said about the workspace's resources.
const DISCUSSION: &str = "so.tilo.lang.discussion";
/// The day at a glance, over Tasks', Notes' and Chat's own places.
const TODAY: &str = "so.tilo.lang.today";
/// The notebook whose notes are signed: what a workspace of a person's own looks like.
const SIGNED: &str = "so.tilo.lang.signed";
/// The page whose one box edits a field and runs no action of its own.
const FIELDBOX: &str = "so.tilo.lang.fieldbox";
/// A page whose view says so of a code written in it: a code editor typed into and what reads it.
const DIRTYBOX: &str = "so.tilo.lang.dirtybox";
/// A shelf whose rows open a book beside the list: a detail page that reads the field it edits.
const DETAILBOX: &str = "so.tilo.lang.detailbox";
/// A page whose head is a template given view state, reading the title typed below it.
const STATEBOX: &str = "so.tilo.lang.statebox";
/// The typesetter whose document a person writes in, its headings read from its syntax.
const TYPST: &str = "so.tilo.typst-editor";
/// The shelf whose rows open a type the app gives a view of, and one it does not.
const OPENBY: &str = "so.tilo.lang.openby";
/// The shelf, whose window its own view composes of the toolkit's components.
const HANDMADE: &str = "so.tilo.lang.handmade";
/// The card with one control over a device the app keeps no resource of: an action of another
/// app, decided where that app publishes the device's catalogue.
const SOUND: &str = "so.tilo.lang.sound";
/// The authenticator whose view shows a rotating code: a capture or a stream leaves it out.
const SECRET: &str = "t.totp";
const VIEWPORT: (u32, u32) = (1280, 800);

/// The resources a window keeps on this device alone, in `dir`: what a window without a session
/// runs over, with what an earlier window of it left there.
fn stored_store(dir: &std::path::Path) -> tilolang_tilo::resources::ResourceStore {
    let port = tilolang_tilo::resources::LocalPort::at(dir.join("resources"))
        .expect("the workspace opens");
    tilolang_tilo::resources::ResourceStore::new(Rc::new(port))
}

/// A window-sized region of a host's scene, as a window process's surface is.
struct Region;

impl ui::app::AppSurface for Region {
    fn scale_factor(&self) -> f64 {
        1.0
    }
    fn inner_size(&self) -> ui::winit::dpi::PhysicalSize<u32> {
        ui::winit::dpi::PhysicalSize::new(VIEWPORT.0, VIEWPORT.1)
    }
    fn request_redraw(&self) {}
    fn set_cursor(&self, _: ui::winit::window::CursorIcon) {}
}

thread_local! {
    /// The serial of the last input event the live window was handed.
    static INPUT: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// The device's content store the windows opened from here on keep their files in, as the
    /// session opens one for an app's instance: none unless a test hands one
    /// ([`Session::keeping_files_in`]).
    static DEVICE_CONTENT: std::cell::RefCell<Option<tilo_content::ContentStore>> =
        const { std::cell::RefCell::new(None) };
    /// The person's chooser the windows opened from here on are given, as the session opens one
    /// for an app's instance: none unless a test stands one in
    /// ([`Session::choosing_files_with`]).
    static DEVICE_CHOOSER: std::cell::RefCell<Option<std::sync::Arc<dyn tilo_dialogs::FilePicker>>> =
        const { std::cell::RefCell::new(None) };
    /// The session's tools the windows opened from here on ask which app opens a file, as the
    /// shell answers an app's `File.open`: none unless a test serves one
    /// ([`Session::opening_files_through`]).
    static DEVICE_TOOLS: std::cell::RefCell<
        Option<std::sync::Arc<runtime_interface::tools::Service>>,
    > = const { std::cell::RefCell::new(None) };
    /// The person's clipboard the windows opened from here on are handed, as the session opens
    /// its clipboard for an app's instance: none unless a test serves one
    /// ([`Session::keeping_a_clipboard`]).
    /// The device's engine work the windows opened from here on are handed, as the device's own
    /// engines answer an app's `engine.*` asks: none unless a test stands one in
    /// ([`Session::running_engines_with`]).
    static DEVICE_ENGINE: std::cell::RefCell<
        Option<std::sync::Arc<dyn tilolang_runtime::host_work::EngineHost>>,
    > = const { std::cell::RefCell::new(None) };
    static DEVICE_CLIPBOARD: std::cell::RefCell<
        Option<std::sync::Arc<tilo_clipboard::service::Connected>>,
    > = const { std::cell::RefCell::new(None) };
}

/// The window the person uses: the display-less driver, or the live `App` a window process
/// runs, fed input as its surface feeds it.
enum Window {
    Harness(Box<Driver>),
    Live(Box<ui::App>),
}

impl Window {
    /// The display-less driver over `hosted`.
    fn in_harness(hosted: HostedWindow) -> Self {
        Self::in_harness_sized(hosted, VIEWPORT)
    }

    /// The display-less driver over `hosted`, in a window `viewport` logical pixels: a phone's width,
    /// where a window is drawn at its narrowest.
    fn in_harness_sized(hosted: HostedWindow, viewport: (u32, u32)) -> Self {
        let harness = Driver::new(ui::State::new(), Box::new(hosted), viewport);
        Self::Harness(Box::new(harness))
    }

    /// The live `App` a window process runs over `hosted`.
    fn live(hosted: HostedWindow) -> Self {
        let mut app = ui::App::new(ui::State::new(), Box::new(hosted));
        app.init_layout();
        Self::Live(Box::new(app))
    }

    /// The live window's frames, as its surface runs them, until it is at rest; whether it owes
    /// another.
    fn live_frame(app: &mut ui::App) -> bool {
        // The wake's input is all handled, as the window's event loop says once it is.
        app.input_handled(INPUT.with(std::cell::Cell::get));
        for _ in 0..3 {
            let mut scene = ui::advanced::Scene::new();
            if !app.surface_frame(&Region, &mut scene) || !app.unsettled() {
                break;
            }
        }
        app.unsettled()
    }

    /// `event` as the live window's surface delivers it. A quick hand's events (and
    /// tilo-control's) come faster than the window's frames: none runs between them, only once
    /// the session settles.
    /// Each carries the next input serial, as the compositor's do: the window has handled the
    /// input before it when it gets it.
    fn live_input(app: &mut ui::App, event: ui::winit::event::WindowEvent) {
        let before = INPUT.with(|input| input.replace(input.get().wrapping_add(1)));
        app.input_handled(before);
        app.surface_input(&Region, event, false);
    }

    /// The window's frame, and whether it owes another.
    fn frame(&mut self) -> bool {
        match self {
            Self::Harness(window) => settle::framed(window),
            Self::Live(app) => Self::live_frame(app),
        }
    }

    /// A click at `(x, y)`: the move, the press and the release.
    fn click_at(&mut self, x: f64, y: f64) {
        match self {
            Self::Harness(window) => window.click_at(x, y),
            Self::Live(app) => {
                Self::live_input(app, ui::synthetic_input::cursor_moved(x, y));
                Self::live_input(app, ui::synthetic_input::mouse_press());
                Self::live_input(app, ui::synthetic_input::mouse_release());
            }
        }
    }

    /// A second-button press at `(x, y)`: the move, the press and the release, as a person opens
    /// a menu on what stands there.
    fn right_click_at(&mut self, x: f64, y: f64) {
        match self {
            Self::Harness(window) => {
                window.send(&ui::synthetic_input::cursor_moved(x, y));
                window.send(&ui::synthetic_input::mouse_input(
                    ui::winit::event::ElementState::Pressed,
                    ui::winit::event::MouseButton::Right,
                ));
                window.send(&ui::synthetic_input::mouse_input(
                    ui::winit::event::ElementState::Released,
                    ui::winit::event::MouseButton::Right,
                ));
            }
            Self::Live(app) => {
                Self::live_input(app, ui::synthetic_input::cursor_moved(x, y));
                Self::live_input(
                    app,
                    ui::synthetic_input::mouse_input(
                        ui::winit::event::ElementState::Pressed,
                        ui::winit::event::MouseButton::Right,
                    ),
                );
                Self::live_input(
                    app,
                    ui::synthetic_input::mouse_input(
                        ui::winit::event::ElementState::Released,
                        ui::winit::event::MouseButton::Right,
                    ),
                );
            }
        }
    }

    /// The window gained (`true`) or lost (`false`) the person's focus, as its surface reports it.
    fn focus(&mut self, focused: bool) {
        match self {
            Self::Harness(window) => window.send(&ui::winit::event::WindowEvent::Focused(focused)),
            Self::Live(app) => {
                Self::live_input(app, ui::winit::event::WindowEvent::Focused(focused));
            }
        }
    }

    /// `text` typed key by key, each key down and up.
    fn type_text(&mut self, text: &str) {
        use ui::winit::event::ElementState;
        use ui::winit::keyboard::{Key, NamedKey};
        match self {
            Self::Harness(window) => window.type_text(text),
            Self::Live(app) => {
                for ch in text.chars() {
                    let typed = ch.to_string();
                    let key = match ch {
                        ' ' => Key::Named(NamedKey::Space),
                        _ => Key::Character(typed.as_str().into()),
                    };
                    Self::live_input(
                        app,
                        ui::synthetic_input::key_press(key.clone(), Some(&typed)),
                    );
                    Self::live_input(
                        app,
                        ui::synthetic_input::key_input(&key, ElementState::Released),
                    );
                }
            }
        }
    }

    /// Opens the window's own command palette on `request`, as its search key does.
    fn open_search(&mut self, request: ui::widget::search_request::SearchRequest) {
        match self {
            Self::Harness(window) => window.open_search(&request).expect("the palette opens"),
            Self::Live(app) => app.open_search(request),
        }
    }

    /// Every accessibility node the window publishes, each with the widget that draws it: what a
    /// tool and a screen reader reach of it.
    fn a11y(&mut self) -> Vec<(ui::accesskit::NodeId, ui::accesskit::Node)> {
        match self {
            Self::Harness(window) => window.a11y_nodes(),
            Self::Live(app) => app.build_a11y_tree_update(1.0).nodes,
        }
    }

    /// The node the window shows named `name`, the menu's own row first: a page behind a menu
    /// may say the same word.
    fn menu_item(&mut self, name: &str) -> Option<(ui::accesskit::NodeId, ui::accesskit::Node)> {
        self.a11y().into_iter().find(|(_, node)| {
            node.role() == ui::accesskit::Role::MenuItem
                && node.label().map(str::trim) == Some(name)
        })
    }

    /// The first node the window shows named `name`.
    fn node_named(&mut self, name: &str) -> Option<(ui::accesskit::NodeId, ui::accesskit::Node)> {
        self.a11y()
            .into_iter()
            .find(|(_, node)| node.label().map(str::trim) == Some(name))
    }

    /// Open the menu of the row or control named `name`, where it stands, as a tool or a screen
    /// reader asks for it: the window's own accessibility action, pressed where the node is
    /// drawn.
    fn show_context_menu(&mut self, name: &str) {
        let node = self
            .a11y()
            .into_iter()
            .find(|(_, node)| {
                node.label().map(str::trim) == Some(name)
                    && node.supports_action(ui::accesskit::Action::ShowContextMenu)
            })
            .unwrap_or_else(|| panic!("the window shows no {name:?} with a menu"))
            .0;
        self.a11y_action(node, &ui::a11y::Action::ShowContextMenu);
    }

    /// The accessibility action `action` on `node`, as a tool or a screen reader asks for it.
    fn a11y_action(&mut self, node: ui::accesskit::NodeId, action: &ui::a11y::Action) {
        match self {
            Self::Harness(window) => window
                .perform_a11y_action(node, action)
                .expect("the window acts where the node stands"),
            Self::Live(app) => {
                app.dispatch_a11y_action(node, action);
            }
        }
    }

    /// Press the menu command or control named `name` where it stands, as a tool or a screen
    /// reader does: a press at the place the window draws it, a menu's own row first.
    fn press_named(&mut self, name: &str) {
        // A menu's item is pressed where the open menu draws it: a shut menu's row, or one the
        // view placed, names the same words and stands nowhere.
        let drawn = self.a11y().into_iter().find(|(_, node)| {
            node.label().map(str::trim) == Some(name)
                && node.role() == ui::accesskit::Role::MenuItem
                && node.bounds().is_some()
        });
        let node = drawn
            .or_else(|| self.menu_item(name))
            .or_else(|| self.node_named(name))
            .unwrap_or_else(|| panic!("the window draws no control named {name:?}"))
            .1;
        let rect = node
            .bounds()
            .unwrap_or_else(|| panic!("the window draws {name:?} nowhere"));
        self.click_at(
            f64::midpoint(rect.x0, rect.x1),
            f64::midpoint(rect.y0, rect.y1),
        );
    }

    /// Press the control named `name` with Shift held: the person's yes to what undo takes
    /// back, said on the press itself.
    fn press_named_shifted(&mut self, name: &str) {
        self.hold_shift(true);
        self.press_named(name);
        self.hold_shift(false);
    }

    /// Hold Shift (`true`), or let it go, for the presses after: what the window says it held.
    fn hold_shift(&mut self, held: bool) {
        use ui::winit::keyboard::ModifiersState;
        let names = if held {
            vec!["shift".to_owned()]
        } else {
            Vec::new()
        };
        match self {
            Self::Harness(window) => window.set_modifiers(&names),
            Self::Live(app) => app.set_surface_modifiers(
                if held {
                    ModifiersState::SHIFT
                } else {
                    ModifiersState::empty()
                }
                .into(),
            ),
        }
        ui::widget::note_shift(held);
    }

    /// The named key `key` pressed and released.
    fn press_key(&mut self, key: ui::winit::keyboard::NamedKey) {
        use ui::winit::event::ElementState;
        use ui::winit::keyboard::Key;
        match self {
            Self::Harness(window) => window.key(&format!("{key:?}")),
            Self::Live(app) => {
                Self::live_input(app, ui::synthetic_input::named_key(key));
                Self::live_input(
                    app,
                    ui::synthetic_input::key_input(&Key::Named(key), ElementState::Released),
                );
            }
        }
    }

    /// The named key `key` pressed and released with Shift held: what a person holds to skip
    /// the confirmation of what undo takes back.
    fn press_key_shifted(&mut self, key: ui::winit::keyboard::NamedKey) {
        use ui::winit::event::ElementState;
        use ui::winit::keyboard::{Key, ModifiersState};
        match self {
            Self::Harness(window) => {
                window.set_modifiers(&["shift".to_owned()]);
                window.key(&format!("{key:?}"));
                window.set_modifiers(&[]);
            }
            Self::Live(app) => {
                app.set_surface_modifiers(ModifiersState::SHIFT.into());
                ui::widget::note_shift(true);
                Self::live_input(app, ui::synthetic_input::named_key(key));
                Self::live_input(
                    app,
                    ui::synthetic_input::key_input(&Key::Named(key), ElementState::Released),
                );
                ui::widget::note_shift(false);
                app.set_surface_modifiers(ModifiersState::empty().into());
            }
        }
    }

    /// The key chord `spec` pressed and released: `"ctrl+Enter"`, or a character such as `"r"`.
    fn key(&mut self, spec: &str) {
        use ui::winit::event::ElementState;
        use ui::winit::keyboard::{Key, ModifiersState, NamedKey};
        match self {
            Self::Harness(window) => window.key(spec),
            Self::Live(app) => {
                let mut held = ModifiersState::empty();
                let mut rest = spec;
                while let Some((name, after)) = rest.split_once('+') {
                    let modifier = match name.to_ascii_lowercase().as_str() {
                        "ctrl" | "control" => ModifiersState::CONTROL,
                        "shift" => ModifiersState::SHIFT,
                        "alt" => ModifiersState::ALT,
                        "logo" | "super" | "meta" | "command" => ModifiersState::SUPER,
                        _ => break,
                    };
                    held |= modifier;
                    rest = after;
                }
                let key = match rest {
                    "Enter" => Key::Named(NamedKey::Enter),
                    "Tab" => Key::Named(NamedKey::Tab),
                    "Escape" => Key::Named(NamedKey::Escape),
                    other => Key::Character(other.into()),
                };
                app.set_surface_modifiers(held.into());
                Self::live_input(app, ui::synthetic_input::key_press(key.clone(), None));
                Self::live_input(
                    app,
                    ui::synthetic_input::key_input(&key, ElementState::Released),
                );
                app.set_surface_modifiers(ModifiersState::empty().into());
            }
        }
    }

    /// The pointer moved to `(x, y)` without pressing anything: where a person hovers.
    fn move_to(&mut self, x: f64, y: f64) {
        match self {
            Self::Harness(window) => window.send(&ui::synthetic_input::cursor_moved(x, y)),
            Self::Live(app) => Self::live_input(app, ui::synthetic_input::cursor_moved(x, y)),
        }
    }

    /// The wheel turned by `(dx, dy)` lines where the pointer is, as a person's hand does.
    fn scroll(&mut self, dx: f64, dy: f64) {
        match self {
            Self::Harness(window) => window.scroll(dx, dy),
            Self::Live(app) => {
                let (dx, dy) = (dx as f32, dy as f32);
                Self::live_input(app, ui::synthetic_input::mouse_wheel(dx, dy));
            }
        }
    }

    /// The character key `key` pressed and released with `modifiers` held (`ctrl`, `shift`),
    /// as a keyboard sends it: the modifiers first, then the key, then the modifiers let go.
    fn chord(&mut self, modifiers: &[&str], key: &str) {
        use ui::winit::event::ElementState;
        use ui::winit::keyboard::{Key, ModifiersState};
        match self {
            Self::Harness(window) => {
                let names: Vec<String> = modifiers.iter().map(|name| (*name).to_owned()).collect();
                window.set_modifiers(&names);
                window.key(key);
                window.set_modifiers(&[]);
            }
            Self::Live(app) => {
                let mut held = ModifiersState::empty();
                for name in modifiers {
                    held |= match *name {
                        "ctrl" => ModifiersState::CONTROL,
                        "shift" => ModifiersState::SHIFT,
                        "alt" => ModifiersState::ALT,
                        other => panic!("no modifier {other}"),
                    };
                }
                // The surface reports the modifiers held beside the key events.
                app.set_surface_modifiers(held.into());
                let key = Key::Character(key.into());
                Self::live_input(app, ui::synthetic_input::key_press(key.clone(), None));
                Self::live_input(
                    app,
                    ui::synthetic_input::key_input(&key, ElementState::Released),
                );
                app.set_surface_modifiers(ModifiersState::empty().into());
            }
        }
    }

    fn root(&mut self) -> &mut dyn Widget {
        match self {
            Self::Harness(window) => window.root_widget_mut(),
            Self::Live(app) => app.root_widget_mut(),
        }
    }

    fn harness(&mut self) -> &mut Driver {
        match self {
            Self::Harness(window) => window,
            Self::Live(_) => panic!("the window is the live one"),
        }
    }

    fn app(&mut self) -> &mut ui::App {
        match self {
            Self::Live(app) => app,
            Self::Harness(_) => panic!("the window is the harness"),
        }
    }
}

/// An agent session acting for `ada`: the invoker it was admitted as and the group its changes
/// belong to.
fn agent_session() -> (
    ui::tilo_actions::ActionInvoker,
    ui::tilo_actions::ActionContext,
) {
    (
        ui::tilo_actions::ActionInvoker::agent("helper", "ada").acting_for("ada"),
        ui::tilo_actions::ActionContext::default().with_group(
            "agent-session:7",
            "Tidy the notes",
            ui::tilo_actions::context::AGENT_SESSION_GROUP,
        ),
    )
}

/// A person at a window whose instance a tilolang host runs.
pub(crate) struct Session {
    /// The app whose window it is: what its actions' identities name before the operation.
    app: String,
    /// The person at the window.
    person: String,
    host: TilolangProcess,
    window: Window,
    /// The requests the instance's connection sent.
    sent: Sent,
    /// What wakes the host when its work off the frame is ready to be taken in.
    woken: Arc<Woken>,
    /// The broker's end of the instance's connection.
    broker: Inbox,
    /// The invocations the test has delivered, numbered: each is answered by its own id.
    invoked: u64,
    /// The calls of the app's own actions its runs and presses sent the dispatch, kept as the
    /// dispatch keeps them.
    asks: Vec<Asked>,
    /// How many of the requests the instance sent the dispatch has read.
    dispatched: usize,
    /// The other apps installed in the workspace that the host runs beside the window's: the
    /// dispatch delivers the window's calls of their actions to them, and their answers back.
    served: Vec<Served>,
}

/// Another installed app's instance in the session's host, on a connection of its own to the
/// window's workspace, as the dispatch reaches it with a call of its action.
struct Served {
    app: String,
    /// Its window, drawn as the host's other windows are: what its instance shows goes somewhere.
    window: Window,
    sent: Sent,
    inbox: Inbox,
    /// How many of the requests it sent the dispatch has read.
    dispatched: usize,
    /// The calls delivered to it, by the id it answers each under: the invocation its caller
    /// waits on.
    calls: std::collections::BTreeMap<u64, ui::tilo_actions::InvocationId>,
}

/// A call of the window's own app's action that its code sent through the dispatch: one the
/// authority asks the person about first, as the runtime runs every other of its own actions in
/// place. The test's broker keeps it asked, as the dispatch keeps it in its asked record, until
/// the test answers it for the person ([`Session::allow_asked`]).
struct Asked {
    request: ui::tilo_actions::remote::InvokeRequest,
    /// The id the allowed call was delivered to the instance under.
    delivered: Option<u64>,
    /// Whether its answer reached the run that waits on it.
    answered: bool,
    /// Whether the person declined it: it ended there, and nothing ran.
    declined: bool,
}

/// The call `call` delivered to the instance under `id`, admitted as `person`, as the dispatch
/// delivers a call it runs. `approval` is the person's yes on the system's confirm, which the
/// dispatch sends the call again with when they allowed it ([`Session::allow_asked`]): the run
/// is the one they answered.
fn delivery(
    person: &str,
    id: u64,
    call: &ui::tilo_actions::remote::InvokeRequest,
    approval: Option<ui::tilo_actions::remote::asked::Approval>,
) -> collaboration::CollabEvent {
    use ui::tilo_actions::remote::InvokeArgument;
    let invoker = ui::tilo_actions::ActionInvoker::admitted(&ui::tilo_actions::Acting::person(
        person.to_owned(),
    ));
    let argument = match &call.argument {
        InvokeArgument::None => None,
        InvokeArgument::Json(arguments) => Some(format!(
            "{}{}",
            ui::tilo_actions::ARGUMENTS_JSON_PREFIX,
            serde_json::Value::Object(arguments.clone())
        )),
        InvokeArgument::Text(text) => {
            panic!("a call of the app's own action carries JSON or nothing, not {text:?}")
        }
    };
    collaboration::CollabEvent::Invocation {
        role: None,
        id,
        invocation: call.invocation,
        resource: call.target.address.resource.clone(),
        action: call.target.address.action.clone(),
        argument,
        actor: invoker.acting.by.clone(),
        context: Some(Box::new(ui::tilo_actions::ActionContext {
            approval,
            ..ui::tilo_actions::ActionContext::default().with_invoker(invoker)
        })),
    }
}

/// The person's yes on the system's confirm to `call`, as the dispatch sends it again: the
/// approval of the asked record it was kept as.
fn approval_of(
    call: &ui::tilo_actions::remote::InvokeRequest,
) -> ui::tilo_actions::remote::asked::Approval {
    ui::tilo_actions::remote::asked::Approval::new(
        ui::tilo_actions::remote::asked::RecordRef {
            workspace: tilo_actions::verdicts::LOCAL_WORKSPACE.to_owned(),
            record: format!("tilo.invocations/{}", call.invocation.0),
            device: None,
        },
        None,
    )
}

/// `person`'s instance of the app of `route`, at a desktop that speaks English.
fn spec_of(route: &RouteSpec, person: &str) -> Spec {
    Spec::new(&route.app_id, route.cluster_id.to_string(), 1, person).in_language("en-US")
}

impl Session {
    /// A person at a Tasks window in the display-less driver.
    fn tasks() -> Self {
        Self::new(TASKS, "ada")
    }

    /// A person at a Notes window in the display-less driver.
    fn notes() -> Self {
        Self::new(NOTES, "ada")
    }

    /// `person` at a harness window of the app `app` drawn `viewport` logical pixels wide and
    /// tall, settled: a window at the width a phone gives it.
    fn in_window(app: &str, person: &str, viewport: (u32, u32)) -> Self {
        let mut session = Self::opened_in_language(app, person, "en-US", |hosted| {
            Window::in_harness_sized(hosted, viewport)
        });
        session.settle();
        session
    }

    /// A person at a Tasks window the live `App` runs.
    fn live_tasks() -> Self {
        Self::open(TASKS, "ada", Window::live)
    }

    /// A person at a Notes window the live `App` runs.
    fn live_notes() -> Self {
        Self::open(NOTES, "ada", Window::live)
    }

    /// A person at a Today window the live `App` runs, the workspace having Tasks and Notes
    /// installed as the apps of their own resources it reads: the host runs them too, and the
    /// dispatch delivers what Today calls of their actions to them.
    fn today(window: impl FnOnce(HostedWindow) -> Window) -> Self {
        let route = RouteSpec::app(TODAY, uuid::Uuid::new_v4());
        let mut spec =
            Spec::new(TODAY, route.cluster_id.to_string(), 1, "ada").in_language("en-US");
        for app in [TASKS, NOTES] {
            spec.installed.insert(app.to_owned(), app.to_owned());
        }
        let bus = Rc::new(tilolang_process::testing::Bus::default());
        let broker = Broker::on(&bus, route.clone(), &spec.person);
        let presence = Some(broker.presence_line());
        let (sent, inbox) = (broker.sent(), broker.inbox());
        let manager = CollaborationManager::with_peer_transport(broker);
        let wire = (inbox, sent);
        let mut session = Self::launch(manager, &route, spec, wire, presence, window);
        for app in [TASKS, NOTES] {
            session.serve(&bus, &RouteSpec::app(app, route.cluster_id));
        }
        session.settle();
        session
    }

    /// Run the app of `route` in the session's host for its person, on a connection of its own on
    /// `bus`: an installed app the dispatch delivers the window's calls of its actions to.
    fn serve(&mut self, bus: &Rc<tilolang_process::testing::Bus>, route: &RouteSpec) {
        let spec = spec_of(route, &self.person);
        let app = spec.app.clone();
        let broker = Broker::on(bus, route.clone(), &spec.person);
        let (sent, inbox) = (broker.sent(), broker.inbox());
        let mut manager = CollaborationManager::with_peer_transport(broker);
        assert!(manager.send(CollabRequest::Hello {
            app_id: route.app_id.clone(),
            cluster_id: route.cluster_id,
            record: None,
            resource_type: None,
            handle: Some(spec.person.clone()),
        }));
        let early = manager.poll();
        let connection = tilolang_process::connection::Connection::new(manager)
            .expect("the connection joins its route");
        let store = tilolang_tilo::resources::ResourceStore::new(Rc::new(connection.port(None)));
        let (ours, theirs) = Channel::pair().expect("a patch connection");
        let watched = std::os::fd::AsFd::as_fd(&ours)
            .try_clone_to_owned()
            .expect("the window's connection is watched");
        let mut hosted = Hosted::new(
            spec,
            connection,
            (store, tilolang_process::hosted::memory_content()),
            package(package_of(&app)),
            &tilolang_process::hosted::Kept::default(),
            Box::new(ChannelTransport::new(ours).expect("the window's transport")),
            (&Rc::new(Phrases::new("en-US")), self.host.formats()),
            self.woken.waker(),
        );
        hosted.arrived_early(early);
        self.host.add(hosted, Some(watched));
        self.served.push(Served {
            app,
            window: Window::in_harness(HostedWindow::over(theirs)),
            sent,
            inbox,
            dispatched: 0,
            calls: std::collections::BTreeMap::new(),
        });
    }

    /// A person at a Notebook window whose notes' bodies are rich text (`tests/richbody`), the
    /// display-less driver making it.
    fn rich() -> Self {
        Self::new(RICHBODY, "ada")
    }

    /// A person at a Notebook window whose notes' bodies are rich text (`tests/richbody`), the
    /// live `App` running it: the same bar, fields and list as Notes, with a rich body.
    fn live_rich() -> Self {
        Self::open(RICHBODY, "ada", Window::live)
    }

    /// `person` at a harness window of the app `app`.
    pub(crate) fn new(app: &str, person: &str) -> Self {
        Self::open(app, person, Window::in_harness)
    }

    /// `person` at a harness window of the app `app`, at a desktop that speaks `language`
    /// (`de-DE`): the language their session names for every window.
    fn in_language(app: &str, person: &str, language: &'static str) -> Self {
        let mut session = Self::opened_in_language(app, person, language, Window::in_harness);
        session.settle();
        session
    }

    /// `person` at the window `window` makes of the hosted window of the app `app`, whose
    /// package [`package_of`] names.
    fn open(app: &str, person: &str, window: impl FnOnce(HostedWindow) -> Window) -> Self {
        let mut session = Self::opened(app, person, window);
        session.settle();
        session
    }

    /// The windows this thread opens from here on keep their files in `content`, the device's
    /// content store: the one an app's other processes (its origin's connector) keep files in.
    fn keeping_files_in(content: &tilo_content::ContentStore) {
        DEVICE_CONTENT.with(|kept| *kept.borrow_mut() = Some(content.clone()));
    }

    /// The windows this thread opens from here on ask `chooser` for the files a person picks, as
    /// the session answers an app's `file.choose` with the person's own chooser.
    fn choosing_files_with(chooser: &Arc<dyn tilo_dialogs::FilePicker>) {
        DEVICE_CHOOSER.with(|chosen| *chosen.borrow_mut() = Some(Arc::clone(chooser)));
    }

    /// The windows this thread opens from here on ask `engine` for the work an app's
    /// `engine.call` names, as the device's own engines answer it.
    fn running_engines_with(engine: &Arc<dyn tilolang_runtime::host_work::EngineHost>) {
        DEVICE_ENGINE.with(|kept| *kept.borrow_mut() = Some(Arc::clone(engine)));
    }

    /// The windows this thread opens from here on ask `tools` which app opens a file and open it
    /// there, as the session answers an app's `File.open`.
    fn opening_files_through(tools: &Arc<runtime_interface::tools::Service>) {
        DEVICE_TOOLS.with(|served| *served.borrow_mut() = Some(Arc::clone(tools)));
    }

    /// The windows this thread opens from here on copy and paste through `clipboard`, the
    /// connection the session opens for an app's instance on the person's own clipboard.
    fn keeping_a_clipboard(clipboard: &Arc<tilo_clipboard::service::Connected>) {
        DEVICE_CLIPBOARD.with(|kept| *kept.borrow_mut() = Some(Arc::clone(clipboard)));
    }

    /// [`Self::open`], before the window had a frame.
    fn opened(app: &str, person: &str, window: impl FnOnce(HostedWindow) -> Window) -> Self {
        Self::opened_in_language(app, person, "en-US", window)
    }

    /// [`Self::opened`] at a desktop that speaks `language`.
    fn opened_in_language(
        app: &str,
        person: &str,
        language: &'static str,
        window: impl FnOnce(HostedWindow) -> Window,
    ) -> Self {
        let route = RouteSpec::app(app, uuid::Uuid::new_v4());
        Self::brokered(&route, app, person, language, window)
    }

    /// [`Self::launch`] on a connection whose other end is the test's broker, the window over
    /// its own workspace.
    fn brokered(
        route: &RouteSpec,
        app: &str,
        person: &str,
        language: &'static str,
        window: impl FnOnce(HostedWindow) -> Window,
    ) -> Self {
        let spec = Spec::new(app, route.cluster_id.to_string(), 1, person).in_language(language);
        let bus = Rc::new(tilolang_process::testing::Bus::default());
        Self::on_bus_window(&bus, route, spec, window)
    }

    /// Bo at a window of `app` in Ada's workspace, made its editor: an editor asks before what
    /// leaves the workspace.
    fn bo_editing(app: &str, window: impl FnOnce(HostedWindow) -> Window) -> Self {
        use tilo_action_policy::MemberAccess;
        use tilo_action_policy::Role;
        use tilo_action_policy::WorkspacePolicy;
        let route = RouteSpec::app(app, uuid::Uuid::new_v4());
        let mut policy = WorkspacePolicy::new(route.cluster_id.to_string(), "ada");
        policy.members.insert("bo".to_owned(), Role::Editor.into());
        let bus = Rc::new(tilolang_process::testing::Bus::default());
        bus.grants_changed(&route, "bo", MemberAccess::person(policy, "bo"));
        let spec = Spec::new(app, route.cluster_id.to_string(), 1, "bo").in_language("en-US");
        Self::on_bus_window(&bus, &route, spec, window)
    }

    /// `person` at a harness window of `app` in a workspace whose members it knows, alone in it:
    /// what an app tells them reaches them as a notice, on every device of theirs.
    fn member(app: &str, person: &str) -> Self {
        let bus = Rc::new(tilolang_process::testing::Bus::default());
        // The workspace has its person as a member, as a workspace the person signed in to
        // does: who an app's announcement reaches is the members' resource the bus answers.
        bus.member(ui::tilo_actions::MemberId::person(person), person);
        Self::member_on(&bus, app, person)
    }

    /// [`Self::member`] on `bus`, which says when the workspace's members' record arrives.
    fn member_on(bus: &Rc<tilolang_process::testing::Bus>, app: &str, person: &str) -> Self {
        use tilo_action_policy::MemberAccess;
        use tilo_action_policy::WorkspacePolicy;
        let route = RouteSpec::app(app, uuid::Uuid::new_v4());
        let policy = WorkspacePolicy::new(route.cluster_id.to_string(), person);
        bus.grants_changed(&route, person, MemberAccess::person(policy, person));
        let spec = Spec::new(app, route.cluster_id.to_string(), 1, person).in_language("en-US");
        Self::on_bus_window(bus, &route, spec, Window::in_harness)
    }

    /// [`Self::brokered`] of the instance `spec` names: a workspace of its own.
    fn brokered_as(
        route: &RouteSpec,
        spec: Spec,
        window: impl FnOnce(HostedWindow) -> Window,
    ) -> Self {
        let bus = Rc::new(tilolang_process::testing::Bus::default());
        Self::on_bus_window(&bus, route, spec, window)
    }

    /// [`Self::on_bus`], before the window had a frame.
    pub(crate) fn opened_on_bus(
        bus: &Rc<tilolang_process::testing::Bus>,
        route: &RouteSpec,
        spec: Spec,
    ) -> Self {
        let bundle = package(package_of(&spec.app));
        let spec = bus.launched(route, spec, &bundle);
        let broker = Broker::on(bus, route.clone(), &spec.person);
        let presence = Some(broker.presence_line());
        let (sent, inbox) = (broker.sent(), broker.inbox());
        let manager = CollaborationManager::with_peer_transport(broker);
        let wire = (inbox, sent);
        Self::launch(manager, route, spec, wire, presence, Window::in_harness)
    }

    /// A person at a harness window of the instance `spec` names, of the app of `route`, on a
    /// connection of `bus`: the workspace's resources, what they say of themselves and the
    /// member list are the bus's. Settled.
    pub(crate) fn on_bus(
        bus: &Rc<tilolang_process::testing::Bus>,
        route: &RouteSpec,
        spec: Spec,
    ) -> Self {
        Self::on_bus_window(bus, route, spec, Window::in_harness)
    }

    /// [`Self::on_bus`], the window `window` makes, settled.
    fn on_bus_window(
        bus: &Rc<tilolang_process::testing::Bus>,
        route: &RouteSpec,
        spec: Spec,
        window: impl FnOnce(HostedWindow) -> Window,
    ) -> Self {
        let bundle = package(package_of(&spec.app));
        let spec = bus.launched(route, spec, &bundle);
        let broker = Broker::on(bus, route.clone(), &spec.person);
        let presence = Some(broker.presence_line());
        let (sent, inbox) = (broker.sent(), broker.inbox());
        let manager = CollaborationManager::with_peer_transport(broker);
        let wire = (inbox, sent);
        let mut session = Self::launch(manager, route, spec, wire, presence, window);
        session.settle();
        session
    }

    /// A person at the window `window` makes of the app `app`, its resources in the store kept
    /// under `dir`, on a connection of a workspace's broker of its own: a window over what an
    /// earlier window of it left there, whose actions a tool or an agent calls at its API as at
    /// any other window's.
    fn in_store(
        app: &str,
        person: &str,
        dir: &std::path::Path,
        window: impl FnOnce(HostedWindow) -> Window,
    ) -> Self {
        Self::in_store_at(app, person, dir, 1, window)
    }

    /// [`Self::in_store`] for the window that takes the shell's tab `tab`.
    fn in_store_at(
        app: &str,
        person: &str,
        dir: &std::path::Path,
        tab: u64,
        window: impl FnOnce(HostedWindow) -> Window,
    ) -> Self {
        let route = RouteSpec::app(app, uuid::Uuid::new_v4());
        let spec = Spec::new(app, route.cluster_id.to_string(), tab, person).in_language("en-US");
        let bus = Rc::new(tilolang_process::testing::Bus::default());
        let bundle = package(package_of(&spec.app));
        let spec = bus.launched(&route, spec, &bundle);
        let broker = Broker::on(&bus, route.clone(), &spec.person);
        let presence = Some(broker.presence_line());
        let (sent, inbox) = (broker.sent(), broker.inbox());
        let manager = CollaborationManager::with_peer_transport(broker);
        let wire = (inbox, sent);
        let mut session = Self::launch_over(
            manager,
            &route,
            spec,
            wire,
            Some(stored_store(dir)),
            presence,
            window,
        );
        session.settle();
        session
    }

    /// The window `window` makes of the hosted window of the instance `spec`, whose package
    /// [`package_of`] names, whose instance's connection is `manager`, on `route`; `wire` is what
    /// the broker's end holds and what the instance sends it, before the window had a frame. The
    /// host's own process speaks the source language throughout: the language the window reads in
    /// is the one the session handed over with `spec`, never this one.
    fn launch(
        manager: CollaborationManager,
        route: &RouteSpec,
        spec: Spec,
        wire: (Inbox, Sent),
        presence: Option<Rc<dyn tilolang_process::presence::Line>>,
        window: impl FnOnce(HostedWindow) -> Window,
    ) -> Self {
        Self::launch_over(manager, route, spec, wire, None, presence, window)
    }

    /// [`Self::launch`], the instance's resources in `store` when given, else in the workspace
    /// the connection reaches.
    fn launch_over(
        mut manager: CollaborationManager,
        route: &RouteSpec,
        spec: Spec,
        wire: (Inbox, Sent),
        store: Option<tilolang_tilo::resources::ResourceStore>,
        presence: Option<Rc<dyn tilolang_process::presence::Line>>,
        window: impl FnOnce(HostedWindow) -> Window,
    ) -> Self {
        assert!(manager.send(CollabRequest::Hello {
            app_id: route.app_id.clone(),
            cluster_id: route.cluster_id,
            record: None,
            resource_type: None,
            handle: Some(spec.person.clone()),
        }));
        // What arrives while the route joins, the member list among it, the host takes once the
        // instance runs.
        let early = manager.poll();
        let connection = tilolang_process::connection::Connection::new(manager)
            .expect("the connection joins its route");
        let store = store.unwrap_or_else(|| {
            tilolang_tilo::resources::ResourceStore::new(Rc::new(connection.port(None)))
        });
        Self::assemble(connection, early, spec, wire, Some(store), presence, window)
    }

    /// The window `window` makes of the instance `spec` of `route` over `connection`, its
    /// resources in `store`, taking `early` on its first frame.
    fn assemble(
        connection: tilolang_process::connection::Connection,
        early: Vec<collaboration::CollabEvent>,
        spec: Spec,
        (broker, sent): (Inbox, Sent),
        store: Option<tilolang_tilo::resources::ResourceStore>,
        presence: Option<Rc<dyn tilolang_process::presence::Line>>,
        window: impl FnOnce(HostedWindow) -> Window,
    ) -> Self {
        let store = store.unwrap_or_else(|| {
            tilolang_tilo::resources::ResourceStore::new(Rc::new(connection.port(None)))
        });
        let woken = Arc::new(Woken::default());
        let app = spec.app.clone();
        let person = spec.person.clone();
        let bundle = package(package_of(&spec.app));
        // The files a person chooses are kept in the device's content store and read back by the
        // instance's own, as the session opens both on one store: a window whose test handed it
        // none keeps its own, and reads it back from the same one.
        let content = DEVICE_CONTENT
            .with(|content| content.borrow().clone())
            .unwrap_or_else(tilolang_process::hosted::memory_content);
        let kept = tilolang_process::hosted::Kept {
            content: Some(content.clone()),
            chooser: DEVICE_CHOOSER.with(|chooser| chooser.borrow().clone()),
            tools: DEVICE_TOOLS.with(|tools| tools.borrow().clone()),
            engine: DEVICE_ENGINE.with(|engine| engine.borrow().clone()),
            clipboard: DEVICE_CLIPBOARD.with(|kept| kept.borrow().clone()),
            presence,
            ..tilolang_process::hosted::Kept::default()
        };
        let mut host = TilolangProcess::new(woken.waker());
        // The window's instance takes over the later builds `tilolang dev` publishes, as the
        // app's own host does ([`tilolang_process::window::hosted::start`]).
        host.follow_builds(&app, tilolang_process::window::updates::builds());
        let (ours, theirs) = Channel::pair().expect("the instance's patch connection");
        let watched = ours.as_fd().try_clone_to_owned().ok();
        let transport = ChannelTransport::new(ours).expect("the instance's transport");
        let mut hosted = Hosted::new(
            spec,
            connection,
            (store, content),
            bundle,
            &kept,
            Box::new(transport),
            (&Rc::new(Phrases::new("en-US")), host.formats()),
            woken.waker(),
        );
        hosted.arrived_early(early);
        host.add(hosted, watched);
        Self {
            app,
            person,
            host,
            window: window(HostedWindow::over(theirs)),
            sent,
            woken,
            broker,
            invoked: 1,
            asks: Vec::new(),
            dispatched: 0,
            served: Vec::new(),
        }
    }

    /// What the broker delivers to the instance's connection next.
    fn inbox(&self) -> &Inbox {
        &self.broker
    }

    /// Forget the requests the instance sent so far.
    fn forget_sent(&self) {
        self.sent.borrow_mut().clear();
    }

    /// Assert the instance published nothing to the session's search index: the device's daemon
    /// owns a tilolang app's entries, read from the workspace's store one document at a time, so
    /// a window sends none, however much its app's resources change.
    fn assert_no_index_delta(&self) {
        let sent = self.sent.borrow();
        let published = sent
            .iter()
            .filter(|request| matches!(request, CollabRequest::PublishSearchIndex { .. }))
            .count();
        assert!(
            published == 0,
            "an open window publishes no search entry, and this one sent {published}"
        );
    }

    /// The host's frames and the window's, until the host owes nothing: an instance opening, a
    /// change being applied and a window with a frame coming all leave the window showing what
    /// the workspace held before them. It reports nothing: how many turns the wait took is the
    /// machine's, not the window's. What a test counts of an interaction is the work it did
    /// (`StoreStats`, `ReadStats`), and what it holds is the state it left —
    /// `Driver::frame_schedule` says whether the window came to rest.
    fn settle(&mut self) {
        loop {
            settle::settle(&mut self.host, &self.woken, || {
                let mut owes = self.window.frame();
                for served in &mut self.served {
                    owes |= served.window.frame();
                }
                owes
            });
            if !self.dispatch() {
                return;
            }
        }
    }

    /// The host's frames until it owes nothing, the window not drawn: what its instance answers
    /// before the window's next frame.
    fn settle_host(&mut self) {
        loop {
            settle::settle(&mut self.host, &self.woken, || {
                let mut owes = false;
                for served in &mut self.served {
                    owes |= served.window.frame();
                }
                owes
            });
            if !self.dispatch() {
                return;
            }
        }
    }

    /// Play the dispatch for the calls of the app's own actions the instance sent it, as the
    /// session's does: a press is admitted as the person who pressed and handed back to the
    /// instance, which ran it already, so what it called goes on; a new call is kept asked, and
    /// the caller hears it waits in its asked record; one the test allowed and the instance
    /// answered is answered to its caller. Whether anything was told the instance.
    fn dispatch(&mut self) -> bool {
        use collaboration::CollabEvent;
        use ui::tilo_actions::remote::{
            InvocationState, OWN_PROVIDER, RemoteActionMessage, application_provider,
        };
        let inbox = Rc::clone(&self.broker);
        let mut told = Vec::new();
        let mut handed = Vec::new();
        let mut calls = Vec::new();
        let sent = self.sent.borrow();
        // What the test forgot was read already: the dispatch reads on from what is left.
        let from = if sent.len() < self.dispatched {
            0
        } else {
            self.dispatched
        };
        self.dispatched = sent.len();
        for request in sent.iter().skip(from) {
            match request {
                CollabRequest::RemoteAction {
                    message: RemoteActionMessage::Invoke(press),
                    ..
                } if press.target.provider == OWN_PROVIDER => {
                    let id = self.invoked;
                    self.invoked += 1;
                    handed.push(delivery(&self.person, id, press, None));
                }
                CollabRequest::RemoteAction {
                    message: RemoteActionMessage::Invoke(call),
                    ..
                } if application_provider(&call.target.provider)
                    .is_some_and(|(_, app)| app == self.app)
                    && !self
                        .asks
                        .iter()
                        .any(|kept| kept.request.invocation == call.invocation) =>
                {
                    let waiting = ui::tilo_actions::InvocationUpdate::Progress {
                        invocation: call.invocation,
                        sequence: 1,
                        phase: ui::tilo_actions::remote::asked::ASKED_PHASE.to_owned(),
                        completed: None,
                        total: None,
                        message: Some(format!("asked/{}", call.invocation.0)),
                    };
                    told.push(RemoteActionMessage::Update {
                        invocation: call.invocation,
                        state: Some(InvocationState::new(call.invocation, waiting)),
                        correlation: None,
                    });
                    self.asks.push(Asked {
                        request: call.clone(),
                        delivered: None,
                        answered: false,
                        declined: false,
                    });
                }
                CollabRequest::RemoteAction {
                    message: RemoteActionMessage::Invoke(call),
                    ..
                } if application_provider(&call.target.provider)
                    .is_some_and(|(_, app)| self.served.iter().any(|served| served.app == app)) =>
                {
                    calls.push(call.clone());
                }
                CollabRequest::UpdateInvocation { id, update } if update.is_terminal() => {
                    if let Some(kept) = self
                        .asks
                        .iter_mut()
                        .find(|kept| kept.delivered == Some(*id) && !kept.answered)
                    {
                        kept.answered = true;
                        let invocation = kept.request.invocation;
                        told.push(RemoteActionMessage::Update {
                            invocation,
                            state: Some(InvocationState::new(invocation, update.clone())),
                            correlation: None,
                        });
                    }
                }
                _ => {}
            }
        }
        drop(sent);
        let called = !calls.is_empty();
        self.deliver_to_served(calls);
        told.extend(self.answers_of_served());
        let moved = called || !told.is_empty() || !handed.is_empty();
        let mut inbox = inbox.borrow_mut();
        inbox.extend(handed);
        inbox.extend(
            told.into_iter()
                .map(|message| CollabEvent::RemoteAction { message }),
        );
        moved
    }

    /// Deliver `calls`, of the other installed apps' actions, to those apps' instances, as the
    /// dispatch delivers a call of another app's action: admitted as the person whose window's run
    /// made it.
    fn deliver_to_served(&mut self, calls: Vec<ui::tilo_actions::remote::InvokeRequest>) {
        for call in calls {
            let app = ui::tilo_actions::remote::application_provider(&call.target.provider)
                .map(|(_, app)| app.to_owned())
                .unwrap_or_default();
            let id = self.invoked;
            self.invoked += 1;
            let served = self
                .served
                .iter_mut()
                .find(|served| served.app == app)
                .expect("the app is served");
            served.calls.insert(id, call.invocation);
            served
                .inbox
                .borrow_mut()
                .push_back(delivery(&self.person, id, &call, None));
        }
    }

    /// What the other installed apps answered of the calls delivered to them since the last
    /// call, as the dispatch carries an app's answer on to the caller that waits on it.
    fn answers_of_served(&mut self) -> Vec<ui::tilo_actions::remote::RemoteActionMessage> {
        use ui::tilo_actions::remote::{InvocationState, RemoteActionMessage};
        let mut told = Vec::new();
        for served in &mut self.served {
            let sent = served.sent.borrow();
            for request in sent.iter().skip(served.dispatched) {
                if let CollabRequest::UpdateInvocation { id, update } = request
                    && update.is_terminal()
                    && let Some(invocation) = served.calls.remove(id)
                {
                    told.push(RemoteActionMessage::Update {
                        invocation,
                        state: Some(InvocationState::new(invocation, update.clone())),
                        correlation: None,
                    });
                }
            }
            served.dispatched = sent.len();
        }
        told
    }

    /// The actions of the calls the dispatch keeps asked that nobody answered yet, oldest
    /// first: what the shell's asking view asks the person about.
    fn asked(&self) -> Vec<String> {
        self.asks
            .iter()
            .filter(|kept| kept.delivered.is_none() && !kept.declined)
            .map(|kept| kept.request.target.address.action.clone())
            .collect()
    }

    /// The person allows every call the dispatch keeps asked: each is delivered to the instance
    /// as the dispatch runs an allowed call, admitted for them, and its answer goes on to what
    /// waits on it. How many there were.
    fn allow_asked(&mut self) -> usize {
        let mut delivered = Vec::new();
        for kept in self
            .asks
            .iter_mut()
            .filter(|kept| kept.delivered.is_none() && !kept.declined)
        {
            let id = self.invoked;
            self.invoked += 1;
            kept.delivered = Some(id);
            delivered.push(delivery(
                &self.person,
                id,
                &kept.request,
                Some(approval_of(&kept.request)),
            ));
        }
        let allowed = delivered.len();
        self.inbox().borrow_mut().extend(delivered);
        self.settle();
        allowed
    }

    /// The person declines every call the dispatch keeps asked: nothing of it runs, and its
    /// caller hears it ended declined, as the dispatch ends a declined asked record. How many
    /// there were.
    fn decline_asked(&mut self) -> usize {
        use collaboration::CollabEvent;
        use ui::tilo_actions::remote::{InvocationState, RemoteActionMessage};
        let mut told = Vec::new();
        for kept in self
            .asks
            .iter_mut()
            .filter(|kept| kept.delivered.is_none() && !kept.declined)
        {
            kept.declined = true;
            let invocation = kept.request.invocation;
            let ended = ui::tilo_actions::InvocationUpdate::Cancelled {
                invocation,
                message: Some(ui::tilo_actions::remote::asked::DECLINED.to_owned()),
            };
            told.push(CollabEvent::RemoteAction {
                message: RemoteActionMessage::Update {
                    invocation,
                    state: Some(InvocationState::new(invocation, ended)),
                    correlation: None,
                },
            });
        }
        let declined = told.len();
        self.inbox().borrow_mut().extend(told);
        self.settle();
        declined
    }

    /// Close the window and let the host end its instance, as the session's loop does when a
    /// person closes one: the index the window built reaches the disk, and the workspace's
    /// index is there for the next window to open over.
    fn close(self) {
        let Self {
            mut host,
            window,
            woken,
            ..
        } = self;
        drop(window);
        settle::until(
            &mut host,
            &woken,
            || false,
            "the window's instance ends",
            |host| host.instances().next().is_none().then_some(()),
        );
    }

    /// The window's hosted instance.
    fn instance(&self) -> &tilolang_process::hosted::Hosted {
        self.host.instances().next().expect("the window's instance")
    }

    fn instance_mut(&mut self) -> &mut tilolang_process::hosted::Hosted {
        self.host
            .instances_mut()
            .next()
            .expect("the window's instance")
    }

    /// Stage the app's scenario `scenario` in the window's instance, as a capture stages it: a
    /// scenario that does not run whole fails the test where it stopped, in the words of why.
    fn stage(&mut self, scenario: &str) {
        if let Err(why) = self.instance_mut().stage(scenario) {
            panic!("{why}");
        }
    }

    /// The host of the window's instance: its runtime and its store.
    fn instance_host(&self) -> tilolang_tilo::host::Host {
        self.instance()
            .instance()
            .host()
            .expect("the instance's store")
    }

    fn hosted(&mut self) -> &HostedWindow {
        self.window
            .root()
            .as_any()
            .and_then(|any| any.downcast_ref::<HostedWindow>())
            .expect("the window is the hosted window")
    }

    fn hosted_mut(&mut self) -> &mut HostedWindow {
        self.window
            .root()
            .as_any_mut()
            .and_then(|any| any.downcast_mut::<HostedWindow>())
            .expect("the window is the hosted window")
    }

    /// Press the window bar's History, as the shell's bar hands the press to the window, and let
    /// the window settle.
    fn press_history(&mut self) {
        let history = ui::widget::capability::capability_mut::<dyn ui::widget::WindowHistory>(
            self.window.root(),
        )
        .expect("the window offers its bar's History");
        let control = history
            .window_history_control()
            .expect("the window's History is offered once it shows something");
        history
            .invoke_window_history_control(control)
            .expect("the window's History is pressed");
        self.settle();
    }

    /// The texts the window shows of the history of what it shows, under its bar's History: it
    /// opens it, reads it, and closes it again.
    fn history_shown(&mut self) -> Vec<String> {
        self.press_history();
        let shown = self.shown();
        self.press_history();
        shown
    }

    /// The texts the window's views show: its overview, and the page the content level opens.
    fn shown(&mut self) -> Vec<String> {
        let view = self.hosted().view().expect("the window is connected");
        let mut out = Vec::new();
        for tree in [view.root_tree(), view.detail_tree()].into_iter().flatten() {
            texts(&tree, &mut out);
        }
        out
    }

    /// The titles of the items the window lists, as it shows them: the rows of its lists, each
    /// naming its item — a list's in the row itself, a tree's in its node's label.
    fn titles(&mut self) -> Vec<String> {
        let view = self.hosted().view().expect("the window is connected");
        let mut titles = Vec::new();
        for list in view.lists() {
            if list.starts_with(tilo_app_window::shell::DETAIL) {
                continue;
            }
            let rows = view.rows_of(&list).expect("the list's rows");
            let rows = rows.borrow();
            for key in rows.rendered() {
                let row = rows.row(&key).expect("a rendered row");
                titles.push(title_of(row));
            }
        }
        titles
    }
}

/// The title a window's row shows of its item: a tree's row names it in its node's label, a
/// list's row in the row the item draws.
fn title_of(row: &tilo_app_window::UiNode) -> String {
    if let Some(node) = find(row, &|node| node.kind == "ui.TreeViewNode")
        && let Some(label) = node.props.get("label")
    {
        return tilo_app_window::reconcile::display(label);
    }
    find(row, &|node| node.kind == "ui.ListRow")
        .and_then(|row| match row.props.get("title") {
            Some(tilo_app_window::Value::Text(title)) => Some(title.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("a row shows its item's title: {row:?}"))
}

fn find<'a>(
    node: &'a tilo_app_window::UiNode,
    want: &dyn Fn(&tilo_app_window::UiNode) -> bool,
) -> Option<&'a tilo_app_window::UiNode> {
    if want(node) {
        return Some(node);
    }
    node.children.iter().find_map(|child| find(child, want))
}

/// The nodes of the content part of `tree`, the window shell's page beside its sidebar.
fn content_nodes<'a>(
    tree: &'a tilo_app_window::UiNode,
    out: &mut Vec<&'a tilo_app_window::UiNode>,
) {
    if tree.kind == "part"
        && tree.props.get("name") == Some(&tilo_app_window::Value::text("content"))
    {
        out.extend(tree.children.iter());
        return;
    }
    for child in &tree.children {
        content_nodes(child, out);
    }
}

fn widget_by_id<'a>(widget: &'a dyn Widget, id: &str) -> Option<&'a dyn Widget> {
    if widget.test_id() == Some(id) {
        return Some(widget);
    }
    widget
        .children()
        .into_iter()
        .find_map(|child| widget_by_id(child, id))
}

/// The rects of the laid out widgets whose accessible name is `label`.
fn named(widget: &dyn Widget, label: &str, out: &mut Vec<ui::kurbo::Rect>) {
    if widget
        .accessibility()
        .is_some_and(|access| access.answers_to(label))
        && widget.get_rect().width() > 0.0
    {
        out.push(widget.get_rect());
    }
    for child in widget.children() {
        named(child, label, out);
    }
}

/// Every checkbox the window lays out on screen, with whether it is marked.
fn boxes(widget: &dyn Widget, out: &mut Vec<(ui::kurbo::Rect, bool)>) {
    if let Some(access) = widget.accessibility()
        && access.role == ui::a11y::Role::Checkbox
    {
        let rect = widget.get_rect();
        if rect.width() > 0.0 && rect.height() > 0.0 {
            out.push((rect, access.state.checked == Some(true)));
        }
    }
    for child in widget.children() {
        boxes(child, out);
    }
}

/// The pixels of `rect` in a frame the harness drew, at its scale of one.
fn pixels_of(pixels: &[u8], rect: ui::kurbo::Rect) -> Vec<[u8; 4]> {
    let width = VIEWPORT.0 as usize;
    let x0 = rect.x0.round().max(0.0) as usize;
    let y0 = rect.y0.round().max(0.0) as usize;
    let x1 = (rect.x1.round() as usize).min(width);
    let y1 = rect.y1.round().max(0.0) as usize;
    let rows = pixels.len() / 4 / width.max(1);
    let mut out = Vec::new();
    for row in y0..y1.min(rows) {
        for col in x0..x1 {
            let at = (row * width + col) * 4;
            out.push([pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]]);
        }
    }
    out
}

/// How far apart two pictures of the same space are, from 0 to 1.
fn apart(one: &[[u8; 4]], other: &[[u8; 4]]) -> f64 {
    let common = one.len().min(other.len());
    if common == 0 {
        return 0.0;
    }
    let total: f64 = one
        .iter()
        .zip(other)
        .take(common)
        .map(|(a, b)| {
            (f64::from(a[0].abs_diff(b[0]))
                + f64::from(a[1].abs_diff(b[1]))
                + f64::from(a[2].abs_diff(b[2])))
                / 3.0
                / 255.0
        })
        .sum();
    total / common as f64
}

/// After a first note made and titled as a person does, "+" and at once the next title, every
/// key typed before the host answered, three times over: each new note takes the keyboard in
/// its title.
fn new_notes_take_the_keys_typed_right_after_new_note(mut session: Session) {
    let plus = session.control(&session.doing("Notebook", "new_note"));
    session.window.click_at(plus.0, plus.1);
    session.settle();
    let title = session.field("title");
    session.window.click_at(title.0, title.1);
    session.window.type_text("First ");
    session.settle();
    for _ in 0..3 {
        let plus = session.control(&session.doing("Notebook", "new_note"));
        session.window.click_at(plus.0, plus.1);
        session.window.type_text("Note title");
        session.settle();
    }
    let mut titles = session.titles();
    titles.sort();
    assert_eq!(
        titles,
        [
            // Clicked past its end: typed after it.
            "First ",
            "Note title",
            "Note title",
            "Note title"
        ],
        "every key typed after New note lands in the new note's title, none lost"
    );
}

#[test]
fn keys_typed_right_after_new_note_land_in_the_new_notes_title_whenever_the_host_answers() {
    new_notes_take_the_keys_typed_right_after_new_note(Session::notes());
}

#[test]
fn keys_typed_right_after_new_note_land_in_the_new_notes_title_in_the_live_window() {
    new_notes_take_the_keys_typed_right_after_new_note(Session::live_notes());
}

/// "+" and its title typed at once, several times over before the host answers any: each new
/// note gets the keys typed after its own press, none another note's.
fn keys_typed_after_each_of_several_presses_land_in_the_note_that_press_made(mut session: Session) {
    let names = ["Alpha", "Beta", "Gamma"];
    for name in names {
        let plus = session.control(&session.doing("Notebook", "new_note"));
        session.window.click_at(plus.0, plus.1);
        session.window.type_text(name);
    }
    session.settle();
    let mut titles = session.titles();
    titles.sort();
    assert_eq!(
        titles,
        ["Alpha", "Beta", "Gamma"],
        "each note has the keys typed after its own press"
    );
}

#[test]
fn keys_typed_after_each_of_several_presses_land_in_their_own_note() {
    keys_typed_after_each_of_several_presses_land_in_the_note_that_press_made(Session::notes());
}

#[test]
fn keys_typed_after_each_of_several_presses_land_in_their_own_note_in_the_live_window() {
    keys_typed_after_each_of_several_presses_land_in_the_note_that_press_made(Session::live_notes());
}

#[test]
fn clicking_a_notes_title_takes_the_keyboard_from_its_body_in_the_live_window() {
    let mut session = Session::live_notes();
    let plus = session.control(&session.doing("Notebook", "new_note"));
    session.window.click_at(plus.0, plus.1);
    session.settle();
    for round in 1..=2_u8 {
        // Each round clicks elsewhere in the fields, past their text: two clicks at one place
        // count as a double click, which selects a word.
        let shift = 40.0 * f64::from(round);
        let body = session.body();
        session.window.click_at(body.0 + shift, body.1);
        session.window.type_text("Body");
        session.settle();
        let title = session.field("title");
        session.window.click_at(title.0 + shift, title.1);
        session.window.type_text("XY");
        session.settle();
        let titles = session.titles();
        let wanted = "XY".repeat(usize::from(round));
        assert!(
            titles.len() == 1 && titles[0].contains(&wanted),
            "round {round}: the keys went to the title the person clicked: {titles:?}"
        );
        let body = format!("{:?}", session.field_value("body"));
        assert!(
            body.contains(&"Body".repeat(usize::from(round))) && !body.contains("XY"),
            "round {round}: and none on into the body: {body}"
        );
    }
}

#[test]
fn who_edited_a_page_reads_as_the_name_the_member_list_calls_them_never_their_key() {
    // The person's id is their key, as a real workspace's ids are.
    let ada = "95522b97c3d1e0f4a7b8c9d0e1f2a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4";
    let bus = Rc::new(tilolang_process::testing::Bus::default());
    bus.member(ui::tilo_actions::MemberId::person(ada), "Ada");
    let route = RouteSpec::app("so.tilo.lang.signed", uuid::Uuid::new_v4());
    let mut session = Session::on_bus(&bus, &route, spec_of(&route, ada));
    let root = session
        .hosted()
        .view()
        .and_then(tilo_app_window::AppWindow::root_tree)
        .expect("the page is shown");
    let key = find(&root, &|node| {
        matches!(node.props.get("placeholder"), Some(tilo_app_window::Value::Text(p)) if p == "Title")
    })
    .expect("the page has its title field")
    .key
    .clone();
    let rect = widget_by_id(session.window.root(), &key)
        .expect("the title field is laid out")
        .get_rect();
    session.window.click_at(rect.center().x, rect.center().y);
    // Each letter is a change of the document: the page reads the one that named them the editor.
    session.window.type_text("Plan");
    session.settle();
    // The workspace renames the person: the page follows.
    bus.member(ui::tilo_actions::MemberId::person(ada), "Ada Lovelace");
    session.settle();
    let shown = session.shown();
    assert!(
        shown.iter().any(|text| text == "Edited by Ada Lovelace"),
        "the page names who edited it as the member list does: {shown:?}"
    );
    assert!(
        !shown.iter().any(|text| text.contains("95522b97c3d1")),
        "nothing shows the person's key: {shown:?}"
    );
}

/// The person presses New note, where the window offers it now: the bar of a window that lists
/// nothing yet, the columns' header row once it does. What it does is where it stands.
fn press_new_note(session: &mut Session) {
    let plus = session.control(&session.doing("Notebook", "new_note"));
    session.window.click_at(plus.0, plus.1);
}

/// The person types in a note's body, presses New note in its column's header row and types
/// the new note's title, quicker than the window reads its input: each key lands where it was
/// typed, the ones before the press in the old note and the ones after it in the new note's
/// title.
#[test]
fn a_new_note_press_runs_between_the_keys_before_and_after_it_and_typing_after_it_where_the_keyboard_was_follows_into_what_it_opens()
 {
    ui::window_toolbar::set_hosted(true);
    let mut session = Session::live_notes();
    press_between_the_keys(&mut session);
}

#[test]
fn a_new_note_press_runs_between_the_keys_before_and_after_it_from_a_rich_body_too() {
    ui::window_toolbar::set_hosted(true);
    let mut session = Session::live_rich();
    press_between_the_keys(&mut session);
}

/// The person types in a note's body, presses New note and types the new note's title: the
/// keys typed after the press are the new note's title, wherever the keyboard was.
fn press_between_the_keys(session: &mut Session) {
    press_new_note(session);
    session.settle();
    session.window.type_text("First");
    session.settle();
    let body = session.body();
    session.window.click_at(body.0, body.1);
    session.settle();
    session.window.type_text("Body");
    press_new_note(session);
    session.window.type_text("Echo");
    session.settle();
    let mut titles = session.titles();
    titles.sort();
    assert_eq!(
        titles,
        ["Echo", "First"],
        "the keys typed after the press are the new note's title"
    );
    let shown = session.shown();
    assert!(
        !shown
            .iter()
            .any(|text| text.contains("Body") || text.contains("Echo\n")),
        "the new note's body has none of the other's typing: {shown:?}"
    );
}

/// The texts of the open note's title and body, as the window shows them. The title is a plain
/// field; the body is rich text, read a line per paragraph.
fn open_note(session: &mut Session) -> (String, String) {
    let title = match session.field_value("title") {
        Some(tilo_app_window::Value::Text(text)) => text,
        None => String::new(),
        Some(other) => panic!("a title: {other:?}"),
    };
    (title, body_text(session))
}

/// With the keyboard in a note's body, New note pressed in the header row, run by the host
/// while the next keys reach the window, and the new note's title typed: the keys go to the new
/// note's title, never its body, round after round.
#[test]
fn after_a_new_note_press_from_the_body_typing_goes_to_the_new_notes_title() {
    ui::window_toolbar::set_hosted(true);
    for notebook in 0..4 {
        typing_after_a_press_from_the_body_goes_to_the_new_notes_title(
            Session::live_notes(),
            notebook,
        );
    }
}

#[test]
fn after_a_new_note_press_from_a_rich_body_typing_goes_to_the_new_notes_title() {
    ui::window_toolbar::set_hosted(true);
    for notebook in 0..4 {
        typing_after_a_press_from_the_body_goes_to_the_new_notes_title(
            Session::live_rich(),
            notebook,
        );
    }
}

fn typing_after_a_press_from_the_body_goes_to_the_new_notes_title(
    mut session: Session,
    notebook: usize,
) {
    for round in 0..6 {
        if round % 2 == 1 {
            let body = session.body();
            session.window.click_at(body.0, body.1);
            session.settle();
            session.window.type_text("Text");
            session.settle();
        }
        press_new_note(&mut session);
        // The press reaches the host, which runs it and answers, before the window's next
        // frame: the keys come first.
        if round % 3 == 2 {
            session.settle();
        } else {
            session.settle_host();
        }
        session.window.type_text("Note title");
        session.settle();
        let title = match session.field_value("title") {
            Some(tilo_app_window::Value::Text(text)) => text,
            other => panic!("a title: {other:?}"),
        };
        assert_eq!(
            title, "Note title",
            "notebook {notebook}, round {round}: the typing is the new note's title"
        );
        assert_eq!(
            body_text(&mut session),
            "",
            "notebook {notebook}, round {round}: none of the typing went into the body"
        );
    }
}

/// The text of the open note's body, a line per paragraph, whether it is plain or rich.
fn body_text(session: &mut Session) -> String {
    match session.field_value("body") {
        Some(tilo_app_window::Value::Text(text)) => text,
        Some(tilo_app_window::Value::Rich(rich)) => rich
            .blocks
            .iter()
            .map(|block| block.text.as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        None => String::new(),
        Some(other) => panic!("a body: {other:?}"),
    }
}

/// "+", the title, Enter, the body: Enter in the title, which submits nothing, moves the
/// keyboard to the body, as native Notes does, also when it is all typed straight after "+".
fn enter_in_a_new_notes_title_moves_to_its_body(mut session: Session) {
    let plus = session.control(&session.doing("Notebook", "new_note"));
    session.window.click_at(plus.0, plus.1);
    session.settle();
    session.window.type_text("Groceries");
    session.settle();
    session
        .window
        .press_key(ui::winit::keyboard::NamedKey::Enter);
    session.settle();
    session.window.type_text("Milk");
    session.settle();
    let (title, body) = open_note(&mut session);
    assert_eq!(title, "Groceries");
    assert_eq!(body.trim_end(), "Milk");
    // The next note written at once, before the window reads anything back: Enter still moves on.
    press_new_note(&mut session);
    for line in ["Trip to Lisbon", "## Packing", "- passport"] {
        session.window.type_text(line);
        session
            .window
            .press_key(ui::winit::keyboard::NamedKey::Enter);
    }
    session.settle();
    let (title, body) = open_note(&mut session);
    assert_eq!(title, "Trip to Lisbon", "the body: {body:?}");
    assert!(
        body.contains("Packing") && body.contains("passport"),
        "{body:?}"
    );
    // From that body, as a screen reader presses: the keyboard stays there until it is answered.
    let window = &mut session.window;
    let new_note = window.node_named("New note").expect("New note").0;
    window.a11y_action(new_note, &ui::a11y::Action::Activate);
    window.type_text("Lunch");
    window.press_key(ui::winit::keyboard::NamedKey::Enter);
    window.type_text("soup");
    session.settle();
    let (title, body) = open_note(&mut session);
    assert_eq!((title.as_str(), body.as_str()), ("Lunch", "soup"));
    // From that body, the window's key for a new note: what is typed next is its title.
    session.window.chord(&["ctrl"], "n");
    session.window.type_text("Dinner");
    session.settle();
    assert_eq!(open_note(&mut session).0, "Dinner");
}

#[test]
fn enter_in_a_new_notes_title_moves_the_keyboard_to_its_body() {
    enter_in_a_new_notes_title_moves_to_its_body(Session::notes());
}

#[test]
fn enter_in_a_new_notes_title_moves_the_keyboard_to_its_body_in_the_live_window() {
    enter_in_a_new_notes_title_moves_to_its_body(Session::live_notes());
}

/// The window is made by the component shown before its document and taken over by the one the
/// document opens, which closes the first. What its instance sends from then on (a change another
/// writer made at the document's origin, an undo) wakes the component running the window: the
/// window shows it then, not whenever something else wakes it.
#[test]
fn what_the_instance_sends_wakes_the_component_that_took_the_window_over() {
    use tilo_process_services::wake::WakeScope;
    use tilo_render_protocol::patch::Transport as _;

    fn woken(scope: &mut WakeScope) -> std::sync::mpsc::Receiver<()> {
        let (woke, woken) = std::sync::mpsc::channel();
        scope
            .bind(move |_| {
                let _ = woke.send(());
            })
            .unwrap();
        woken
    }

    let (ours, theirs) = Channel::pair().unwrap();
    // The component shown before the document makes the window, its patch connection at hand.
    let mut opening = WakeScope::new();
    let _opening_woken = woken(&mut opening);
    let mut window = {
        let _entry = opening.enter();
        HostedWindow::over(theirs)
    };
    // The document opened: the component it opens takes the window over and closes the first.
    let mut running = WakeScope::new();
    let running_woken = woken(&mut running);
    drop(opening);
    {
        let _entry = running.enter();
        Widget::update(&mut window, &(), &());
    }
    // The instance sends what changed; the window's component is woken to show it.
    let mut instance = ChannelTransport::new(ours).unwrap();
    let nothing: [tilo_render_protocol::patch::ToUi; 0] = [];
    instance
        .send(tilo_render_protocol::patch::encode_batch(&nothing).unwrap())
        .unwrap();
    assert!(
        running_woken
            .recv_timeout(std::time::Duration::from_secs(10))
            .is_ok(),
        "what the instance sent did not wake the component running the window"
    );
    {
        let _entry = running.enter();
        assert!(
            Widget::update(&mut window, &(), &()),
            "the window took nothing in"
        );
    }
    // Woken again for what it sends next: the watch waits again once the window took it.
    instance
        .send(tilo_render_protocol::patch::encode_batch(&nothing).unwrap())
        .unwrap();
    assert!(
        running_woken
            .recv_timeout(std::time::Duration::from_secs(10))
            .is_ok(),
        "the next thing the instance sent did not wake the window"
    );
}

/// "+", a title typed, Ctrl+Z, Ctrl+Shift+Z: the window's undo takes back what was typed into the
/// bound field, as one step of the person's, and redo brings it back. One undo, the document's: the
/// field keeps no history of its own beside it, and a burst of typing is one step of it.
fn typing_in_a_title_is_undone_and_redone(mut session: Session) {
    let plus = session.control(&session.doing("Notebook", "new_note"));
    session.window.click_at(plus.0, plus.1);
    session.settle();
    session.window.type_text("Groceries");
    session.settle();
    assert_eq!(session.titles(), ["Groceries"]);
    session.window.chord(&["ctrl"], "z");
    session.settle();
    assert_eq!(
        session.titles(),
        ["Untitled"],
        "Ctrl+Z takes back the typing, and the note stays, untitled"
    );
    assert_eq!(
        session.field_value("title"),
        Some(tilo_app_window::Value::Text(String::new())),
        "the field shows it"
    );
    session.window.chord(&["ctrl", "shift"], "Z");
    session.settle();
    assert_eq!(
        session.titles(),
        ["Groceries"],
        "Ctrl+Shift+Z brings it back"
    );
    session.window.type_text("s");
    session.settle();
    session.window.chord(&["ctrl"], "z");
    session.settle();
    assert_eq!(
        session.titles(),
        ["Groceries"],
        "what was typed after the redo is a step of its own"
    );
    // Typed key by key, frames between them and no pause: the burst is one step, as typing into
    // one field is in every other app.
    for key in " for sunday".chars() {
        session.window.type_text(&key.to_string());
        session.settle();
    }
    assert_eq!(session.titles(), ["Groceries for sunday"]);
    session.window.chord(&["ctrl"], "z");
    session.settle();
    assert_eq!(
        session.titles(),
        ["Groceries"],
        "Ctrl+Z takes back the whole burst typed since the redo"
    );
}

#[test]
fn typing_in_a_title_is_undone_and_redone_in_the_frame_harness() {
    typing_in_a_title_is_undone_and_redone(Session::notes());
}

#[test]
fn typing_in_a_title_is_undone_and_redone_in_the_live_window() {
    typing_in_a_title_is_undone_and_redone(Session::live_notes());
}

/// The centre of the notebook's row named `title`.
fn note_row(session: &mut Session, title: &str) -> (f64, f64) {
    let mut found = Vec::new();
    named(session.window.root(), title, &mut found);
    let rect = found
        .last()
        .copied()
        .unwrap_or_else(|| panic!("the notebook offers {title:?}"));
    (rect.center().x, rect.center().y)
}

/// A new note named `title`, its body open for typing.
fn new_note(session: &mut Session, title: &str) {
    let plus = session.control(&session.doing("Notebook", "new_note"));
    session.window.click_at(plus.0, plus.1);
    session.settle();
    session.window.type_text(title);
    session
        .window
        .press_key(ui::winit::keyboard::NamedKey::Enter);
    session.settle();
}

/// A note's body is a document: Markdown typed into it is the structure the moment it closes
/// (`# `, `- `, `[ ] `, `**`), and what the app keeps are the document's paragraphs, with no
/// markers left in the text.
#[test]
fn a_rich_body_is_a_document_and_markdown_typed_into_it_becomes_its_paragraphs() {
    use tilo_render_protocol::patch::rich::{Attr, Mark as RichMark};
    let mut session = Session::live_rich();
    new_note(&mut session, "Groceries");
    let enter = ui::winit::keyboard::NamedKey::Enter;
    session.window.type_text("# Plan");
    session.window.press_key(enter);
    session.settle();
    session.window.type_text("- milk");
    // Enter continues the list; Enter on the empty item after it leaves it.
    for _ in 0..2 {
        session.window.press_key(enter);
        session.settle();
    }
    session.window.type_text("[ ] coffee");
    for _ in 0..2 {
        session.window.press_key(enter);
        session.settle();
    }
    session.window.type_text("**bold**");
    session.settle();
    let blocks = match session.field_value("body") {
        Some(tilo_app_window::Value::Rich(rich)) => rich.blocks,
        other => panic!("a rich body: {other:?}"),
    };
    let written: Vec<(&str, &str)> = blocks
        .iter()
        .map(|block| (block.kind.as_str(), block.text.as_str()))
        .collect();
    assert_eq!(
        written,
        [
            ("heading", "Plan"),
            ("list_item", "milk"),
            ("list_item", "coffee"),
            ("paragraph", "bold"),
        ],
        "each marker is the structure, not text"
    );
    assert_eq!(
        blocks[0].attrs.get("level"),
        Some(&Attr::Int(1)),
        "a first-level heading"
    );
    assert_eq!(
        blocks[2].attrs.get("checked"),
        Some(&Attr::Bool(false)),
        "a checklist with its box empty"
    );
    assert_eq!(
        blocks[3].marks,
        [RichMark {
            start: 0,
            end: 4,
            name: "strong".into(),
            value: Attr::Bool(true),
        }],
        "the closing `**` made the run bold"
    );
}

/// A document typed one marker after another stays on the page's level: a list item, a task or a
/// quote typed after leaving a list does not nest one deeper for each line, and every block
/// paints inside the rect the layout gave it — a stack that ends short of its editor cuts the
/// text it paints.
#[test]
fn a_document_typed_after_a_list_stays_on_the_page_level_and_fills_its_editor() {
    let mut session = Session::rich();
    new_note(&mut session, "Errands");
    let enter = ui::winit::keyboard::NamedKey::Enter;
    for line in [
        "# Errands",
        "- milk",
        "- eggs",
        "[ ] coffee",
        "> Ask whether Tuesday morning works",
        "```rust",
    ] {
        session.window.type_text(line);
        session.settle();
        session.window.press_key(enter);
        session.settle();
        // A list, a checklist and a quote each take the Enter on their empty line after them.
        if matches!(line.chars().next(), Some('-' | '[' | '>')) {
            session.window.press_key(enter);
            session.settle();
        }
    }
    session.window.type_text("fn main() {}");
    session.settle();
    let blocks = match session.field_value("body") {
        Some(tilo_app_window::Value::Rich(rich)) => rich.blocks,
        other => panic!("a rich body: {other:?}"),
    };
    let int_attr = |block: &tilo_render_protocol::patch::rich::Block, name: &str| match block
        .attrs
        .get(name)
    {
        Some(tilo_render_protocol::patch::rich::Attr::Int(value)) => Some(*value),
        _ => None,
    };
    let written: Vec<(&str, Option<i64>)> = blocks
        .iter()
        .map(|block| (block.kind.as_str(), int_attr(block, "level")))
        .collect();
    assert_eq!(
        written,
        [
            ("heading", Some(1)),
            ("list_item", Some(0)),
            ("list_item", Some(0)),
            ("list_item", Some(0)),
            ("quote", None),
            ("paragraph", None),
        ],
        "each marker starts its block on the page, not inside the list above it"
    );
    assert!(
        blocks
            .iter()
            .all(|block| int_attr(block, "nesting").is_none()),
        "no block carries a level from the list before it: {blocks:?}"
    );
    assert!(
        matches!(
            blocks.last().map(|block| block.attrs.get("code")),
            Some(Some(tilo_render_protocol::patch::rich::Attr::Bool(true)))
        ),
        "the fence made a code block: {blocks:?}"
    );
    let (editor, rects) = session
        .window
        .harness()
        .widget_mut::<ui::rich_edit::BlockEditor>()
        .map(|editor| {
            let rects: Vec<ui::kurbo::Rect> = editor
                .blocks()
                .iter()
                .map(|block| block.line.get_rect())
                .collect();
            (editor.get_rect(), rects)
        })
        .expect("the body is the block editor");
    assert_eq!(rects.len(), 6, "one rect per block");
    let list_level = rects[1].x0;
    assert!(
        rects.iter().all(|rect| rect.x0 <= list_level),
        "no block starts right of a top-level list item's line, so a quote or a code block \
         typed after the list sits on the page and not inside it: {rects:?}"
    );
    assert!(
        rects.windows(2).all(|pair| pair[0].y1 <= pair[1].y0 + 0.5),
        "no block is drawn over the one after it: {rects:?}"
    );
    assert!(
        rects
            .iter()
            .all(|rect| rect.y0 >= editor.y0 - 0.5 && rect.y1 <= editor.y1 + 0.5),
        "every block sits inside the editor: {editor:?} {rects:?}"
    );
    assert!(
        (editor.y1 - rects.last().expect("the last block").y1).abs() < 0.5,
        "the blocks fill the editor: the height each block got is the height its text took"
    );
}

/// What a note's body was written as comes back when its note is opened again: the document is
/// the field's value, kept in the document, not a draft the window holds.
#[test]
fn a_rich_body_comes_back_as_its_document_when_its_note_is_opened_again() {
    let mut session = Session::live_rich();
    new_note(&mut session, "Groceries");
    session.window.type_text("# Plan");
    session
        .window
        .press_key(ui::winit::keyboard::NamedKey::Enter);
    session.settle();
    session.window.type_text("- milk");
    session.settle();
    new_note(&mut session, "Other");
    let row = note_row(&mut session, "Groceries");
    session.window.click_at(row.0, row.1);
    session.settle();
    let (title, body) = open_note(&mut session);
    assert_eq!(title, "Groceries");
    assert_eq!(body, "Plan\nmilk", "the document as it was written");
    let kinds: Vec<String> = match session.field_value("body") {
        Some(tilo_app_window::Value::Rich(rich)) => {
            rich.blocks.iter().map(|block| block.kind.clone()).collect()
        }
        other => panic!("a rich body: {other:?}"),
    };
    assert_eq!(kinds, ["heading", "list_item"]);
}

/// The blocks of the open note's body as the window holds them: each paragraph's kind and text.
fn body_blocks(session: &mut Session) -> Vec<(String, String)> {
    match session.field_value("body") {
        Some(tilo_app_window::Value::Rich(rich)) => rich
            .blocks
            .iter()
            .map(|block| (block.kind.clone(), block.text.clone()))
            .collect(),
        other => panic!("a rich body: {other:?}"),
    }
}

/// The level a block of the open note's body carries, when it is a heading.
fn heading_level(session: &mut Session, block: usize) -> Option<i64> {
    match session.field_value("body") {
        Some(tilo_app_window::Value::Rich(rich)) => {
            match rich.blocks.get(block)?.attrs.get("level") {
                Some(tilo_render_protocol::patch::rich::Attr::Int(level)) => Some(*level),
                _ => None,
            }
        }
        other => panic!("a rich body: {other:?}"),
    }
}

/// A heading typed as `## ` at the start of a line is a heading of that level with no marker
/// left, and Ctrl+Z brings the marker back: what the person typed last is one step of theirs,
/// kept in the document.
fn a_typed_heading_prefix_is_a_heading_undo_puts_back() {
    let mut session = Session::live_rich();
    new_note(&mut session, "Groceries");
    session.window.type_text("##");
    session.settle();
    session.window.type_text(" ");
    session.settle();
    assert_eq!(
        body_blocks(&mut session),
        [("heading".to_owned(), String::new())],
        "the marker became the line's kind, and is no text of its own"
    );
    assert_eq!(
        heading_level(&mut session, 0),
        Some(2),
        "two hashes make a second-level heading"
    );
    session.window.chord(&["ctrl"], "z");
    session.settle();
    assert_eq!(
        body_blocks(&mut session),
        [("paragraph".to_owned(), "##".to_owned())],
        "Ctrl+Z takes back the promotion alone: the words typed before it stay"
    );
}

#[test]
fn a_typed_heading_prefix_is_a_heading_undo_puts_back_in_the_live_window() {
    a_typed_heading_prefix_is_a_heading_undo_puts_back();
}

#[test]
fn a_typed_heading_prefix_is_a_heading_undo_puts_back_in_the_frame_harness() {
    let mut session = Session::rich();
    new_note(&mut session, "Groceries");
    session.window.type_text("##");
    session.settle();
    session.window.type_text(" ");
    session.settle();
    assert_eq!(
        body_blocks(&mut session),
        [("heading".to_owned(), String::new())]
    );
    assert_eq!(heading_level(&mut session, 0), Some(2));
    session.window.chord(&["ctrl"], "z");
    session.settle();
    assert_eq!(
        body_blocks(&mut session),
        [("paragraph".to_owned(), "##".to_owned())]
    );
}

/// The format menu's Ctrl+Alt+2 makes the line the person is in a heading, over writing that is
/// already there, and Ctrl+Alt+0 makes it body text again: the document keeps the line's kind,
/// and its words are never moved.
#[test]
fn the_heading_chord_makes_the_line_a_heading_and_body_text_again() {
    let mut session = Session::live_rich();
    new_note(&mut session, "Groceries");
    session.window.type_text("Plan");
    session.settle();
    session.window.chord(&["ctrl", "alt"], "2");
    session.settle();
    assert_eq!(
        body_blocks(&mut session),
        [("heading".to_owned(), "Plan".to_owned())]
    );
    assert_eq!(heading_level(&mut session, 0), Some(2));
    session.window.chord(&["ctrl", "alt"], "0");
    session.settle();
    assert_eq!(
        body_blocks(&mut session),
        [("paragraph".to_owned(), "Plan".to_owned())],
        "Ctrl+Alt+0 is the way back to body text"
    );
}

/// The document editor as captured, when shots are asked for with `TILO_RICHBODY_SHOTS`: a
/// relative directory is under the build's target directory, where a remote builder hands it
/// back.
#[test]
fn shots() {
    let Some(dir) = std::env::var_os("TILO_RICHBODY_SHOTS") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let dir = match std::env::var_os("CARGO_TARGET_DIR") {
        Some(target) if dir.is_relative() => std::path::PathBuf::from(target).join(dir),
        _ => dir,
    };
    std::fs::create_dir_all(&dir).unwrap();
    let _settled = ui::motion::testing::settled();
    for (shade, theme) in [("light", ui::Theme::light()), ("dark", ui::Theme::dark())] {
        let mut session = Session::rich();
        session.window.harness().set_theme(theme);
        new_note(&mut session, "Saturday");
        let enter = ui::winit::keyboard::NamedKey::Enter;
        // Typed as a person types it: Markdown markers become the document's blocks.
        let enter_again = |session: &mut Session| {
            session.window.press_key(enter);
            session.settle();
        };
        for line in [
            "# Errands",
            "- milk",
            "- eggs",
            "[ ] coffee",
            "> Ask whether Tuesday morning works",
            "```rust",
        ] {
            session.window.type_text(line);
            session.settle();
            enter_again(&mut session);
            // A list, a checklist and a quote each need the Enter on their empty line after
            // them to end and start the next block the person wants.
            if matches!(line.chars().next(), Some('-' | '[' | '>')) {
                enter_again(&mut session);
            }
        }
        session.window.type_text("fn main() {}");
        session.settle();
        session
            .window
            .harness()
            .render_png(&dir.join(format!("rich-body-{shade}.png")));
    }
}

/// A task checked off through the host: the mark the window draws fills over frames on its way
/// to marked, and the task ends checked. The frames are the window's own, the click is a
/// person's, and the change comes back through the host's patch connection.
#[test]
fn a_task_checked_off_through_the_host_fills_its_box_over_frames() {
    use tilo_process_services::time::testing::with_monotonic_time;
    use ui::winit::keyboard::NamedKey;

    let mut session = Session::new(TASKS, "ada");
    // A task, added through the entry the window shows.
    let mut entries = Vec::new();
    named(session.window.root(), "New task", &mut entries);
    let entry = *entries.first().expect("the inbox shows its entry");
    session.window.click_at(entry.center().x, entry.center().y);
    session.window.type_text("Water the plants");
    session.window.press_key(NamedKey::Enter);
    session.settle();

    // Opened: the task's own window has the box that stays checked, where a list row's closes
    // the row out of the list.
    let mut rows = Vec::new();
    named(session.window.root(), "Water the plants", &mut rows);
    let row = *rows.last().expect("the inbox shows the task");
    session.window.click_at(row.center().x, row.center().y);
    session.settle();

    let mut found = Vec::new();
    boxes(session.window.root(), &mut found);
    let (boxed, marked) = *found.first().expect("the task's window shows its box");
    assert!(!marked, "the task starts open");

    let start = tilo_process_services::time::Instant::now();
    let rest = session.window.harness().render_rgba();
    let was = pixels_of(&rest, boxed);

    let pressed = start + tilo_process_services::time::Duration::from_millis(100);
    with_monotonic_time(pressed, || {
        session.window.click_at(boxed.center().x, boxed.center().y);
    });
    let mut series = Vec::new();
    for step in 1..=40 {
        let at = pressed + tilo_process_services::time::Duration::from_millis(16 * step);
        let pixels = with_monotonic_time(at, || {
            session.host.turn();
            session.window.frame();
            session.window.harness().render_rgba()
        });
        series.push(apart(&pixels_of(&pixels, boxed), &was));
        let moving = session
            .window
            .harness()
            .frame_schedule()
            .needs_animation_frame;
        if series.len() > 2 && !moving {
            break;
        }
    }

    let mut after = Vec::new();
    boxes(session.window.root(), &mut after);
    assert_eq!(
        after.first().map(|(_, marked)| *marked),
        Some(true),
        "the task is checked"
    );

    let settled = series.last().copied().unwrap_or_default();
    assert!(settled > 0.02, "the box changed: the frames say {series:?}");
    let between = series
        .iter()
        .filter(|at| **at > settled * 0.05 && **at < settled * 0.95)
        .count();
    assert!(
        between >= 2,
        "the mark fills over frames rather than landing at once: the frames say {series:?}"
    );
    assert!(
        series
            .iter()
            .rev()
            .take(3)
            .all(|at| (*at - settled).abs() < settled * 0.05),
        "it settles: the frames say {series:?}"
    );
}

/// The node key of the entry at the end of the window's list: the field a person adds from.
fn entry_key(session: &mut Session) -> String {
    let tree = session
        .hosted()
        .view()
        .and_then(tilo_app_window::AppWindow::root_tree)
        .expect("the window has a tree");
    find(&tree, &|node| {
        node.kind == "ui.TextInput" && node.props.contains_key("entry")
    })
    .unwrap_or_else(|| panic!("the list ends in its entry: {tree:?}"))
    .key
    .clone()
}

/// A task is a row once its title is committed: the window's bar offers one "New task", and
/// pressing it leaves the person in the list's entry rather than making a nameless row.
#[test]
fn a_new_task_is_the_lists_entry_not_a_row_of_its_empty_title() {
    let mut session = Session::tasks();
    let tree = session
        .hosted()
        .view()
        .and_then(tilo_app_window::AppWindow::root_tree)
        .expect("the window has a tree");
    let adds = buttons_named(&tree, "New task");
    assert_eq!(
        adds.len(),
        1,
        "the window's bar holds the one New task: {adds:?}"
    );
    // Pressing it there leaves the person in the list's entry, which is how a task is added.
    let (x, y) = shown_at(&mut session, "New task");
    session.window.click_at(x, y);
    session.settle();
    assert!(
        session.titles().is_empty(),
        "nothing is made for a task nobody has named"
    );

    let mut found = Vec::new();
    named(session.window.root(), "New task", &mut found);
    let field = *found.last().expect("the window ends in its entry");
    session.window.click_at(field.center().x, field.center().y);
    session.settle();
    assert!(
        session.titles().is_empty(),
        "nothing is made for a task nobody has named"
    );
}

/// The keys of the buttons named `label` in `node` and under it.
fn buttons_named(node: &tilo_app_window::UiNode, label: &str) -> Vec<String> {
    let mut found = Vec::new();
    if node.kind == "ui.Button"
        && matches!(node.props.get("label"), Some(tilo_app_window::Value::Text(name)) if name == label)
    {
        found.push(node.key.clone());
    }
    for child in &node.children {
        found.extend(buttons_named(child, label));
    }
    found
}

/// What the list's entry shows: what is typed there, until it commits or is cleared.
fn entry(session: &mut Session) -> String {
    let key = entry_key(session);
    widget_by_id(session.window.root(), &key)
        .expect("the entry is laid out")
        .as_any()
        .and_then(|any| any.downcast_ref::<ui::widget::TextInput>())
        .map_or_else(String::new, |input| input.value().to_owned())
}

/// The invocation the window's store last wrote: what it wrote into the workspace, as the
/// change names it. Unchanged where nothing was written.
fn written(session: &Session) -> Option<String> {
    session.instance_host().store().last_written()
}

/// The store of the window's instance.
fn store(session: &Session) -> tilolang_tilo::resources::ResourceStore {
    session.instance_host().store().clone()
}

/// The id of the app's root resource, as its address names it (`tl:<app>:<id>`).
fn root_id(session: &Session, app: &str) -> String {
    session
        .instance_host()
        .root_of(app)
        .expect("the app's root")
        .id_string()
}

/// The texts a view's tree shows: every text and every person it names.
fn texts(node: &tilo_app_window::UiNode, out: &mut Vec<String>) {
    for value in node.props.values() {
        match value {
            tilo_app_window::Value::Text(text) => out.push(text.clone()),
            tilo_app_window::Value::Actor(who) => out.push(who.name.clone()),
            _ => {}
        }
    }
    for child in &node.children {
        texts(child, out);
    }
}

/// The accessible nodes of the window, each with the widget that draws it.
fn accessible(session: &mut Session) -> Vec<ui::a11y::AccessNode> {
    let snapshot = session.window.harness().inspection();
    (snapshot.root.nodes().into_iter())
        .filter_map(|node| node.semantics.as_ref())
        .flat_map(ui::a11y::AccessNode::nodes)
        .cloned()
        .collect()
}

/// Where a person clicks to go to the sidebar's place `label`: the rail draws its rows itself, so
/// they are found in what the window says to assistive technology rather than as widgets.
fn place_at(session: &mut Session, label: &str) -> (f64, f64) {
    let rect = accessible(session)
        .into_iter()
        .filter(|node| node.role == ui::a11y::Role::TreeItem)
        .filter(|node| node.answers_to(label))
        .find_map(|node| node.bounds)
        .unwrap_or_else(|| panic!("the sidebar shows the place {label:?}"));
    (
        f64::midpoint(rect.x0, rect.x1),
        f64::midpoint(rect.y0, rect.y1),
    )
}

/// Where the window shows `label`, laid out.
fn shown_at(session: &mut Session, label: &str) -> (f64, f64) {
    let mut found = Vec::new();
    named(session.window.root(), label, &mut found);
    let rect = *found
        .last()
        .unwrap_or_else(|| panic!("the window shows {label:?}"));
    (rect.center().x, rect.center().y)
}

/// The list's entry, from a draft to a task and back: the window's primary action takes the
/// person to the entry and makes nothing; a draft nobody commits leaves no row and writes nothing;
/// Enter on Today's list makes one task due today, which stands in that list, and clears the entry;
/// and Undo takes the create back whole.
#[test]
fn the_lists_entry_makes_a_task_only_on_enter_where_it_stands_and_undo_takes_it_back() {
    use ui::winit::keyboard::NamedKey;
    let mut session = Session::tasks();
    let before = written(&session);
    session.window.chord(&["ctrl"], "n");
    session.settle();
    assert!(
        session.titles().is_empty(),
        "the key makes no task on its own"
    );
    assert_eq!(entry(&mut session), "", "the entry starts empty");
    session.window.type_text("Water the plants");
    session.settle();
    assert_eq!(entry(&mut session), "Water the plants");
    assert!(
        session.titles().is_empty(),
        "what is typed is a draft, not a row"
    );
    session.window.press_key(NamedKey::Escape);
    session.settle();
    assert_eq!(entry(&mut session), "", "Escape empties the entry");

    // Leaving it empties it: the click goes to the place the person came from.
    let (x, y) = shown_at(&mut session, "Inbox");
    session.window.click_at(x, y);
    session.settle();
    assert!(session.titles().is_empty(), "no task was made");
    assert_eq!(written(&session), before, "and nothing was written");

    let (x, y) = place_at(&mut session, "Today");
    session.window.click_at(x, y);
    session.settle();
    assert!(session.titles().is_empty(), "Today starts empty");
    session.window.chord(&["ctrl"], "n");
    session.settle();
    session.window.type_text("Call the bank");
    session.window.press_key(NamedKey::Enter);
    session.settle();
    assert_eq!(
        session.titles(),
        ["Call the bank"],
        "a task added on Today is due today, so it stands in that list"
    );
    assert_eq!(entry(&mut session), "", "the entry clears for the next one");

    // The person's Undo: the window's key, which the document answers.
    session.window.chord(&["ctrl"], "z");
    session.settle();
    assert!(
        session.titles().is_empty(),
        "undo removes the task the entry made"
    );
    assert_eq!(entry(&mut session), "", "and leaves the entry empty");
}

/// The actions the tasks app offers the person at this window, as the window's catalogue
/// lists them.
fn offered(session: &mut Session) -> Vec<(String, Option<String>)> {
    session
        .hosted()
        .view()
        .expect("the window is connected")
        .actions()
        .iter()
        .map(|action| (action.action_label.clone(), action.state.shortcut.clone()))
        .collect()
}

/// Opens the window's own command palette on `query` and runs the row it leads with.
fn choose(session: &mut Session, query: &str) {
    session
        .window
        .open_search(ui::widget::search_request::SearchRequest::this_app().with_query(query));
    session.settle();
    session
        .window
        .press_key(ui::winit::keyboard::NamedKey::Enter);
    session.settle();
}

/// The call a person's device signs for `press` in a window of `app` in `workspace`, in the form
/// the device signs it (`tilo_server_protocol::invocation::sign_act_now`): the window carries it to
/// the instance, and the workspace's service checks its signature, which this stand-in leaves
/// blank.
pub(crate) fn signed_press(
    (workspace, app): (&str, &str),
    press: &serde_json::Map<String, serde_json::Value>,
) -> ui::tilo_actions::remote::SignedCall {
    use ui::tilo_actions::remote::signed_invocation::InvocationStatement;
    use ui::tilo_actions::remote::{
        InvokeArgument, InvokeRequest, RemoteActionTarget, SignedCall, SignedInvocation,
    };
    let mut request = InvokeRequest {
        asks: false,
        target: RemoteActionTarget {
            provider: app.to_owned(),
            address: ui::tilo_actions::ActionAddress::new(app, "act"),
        },
        argument: InvokeArgument::Json(press.clone()),
        invocation: ui::tilo_actions::InvocationId::new(),
        context: None,
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    };
    let statement =
        InvocationStatement::of(workspace, &request, tilo_clock::unix_now_ns(), [5; 32]);
    request.signed = Some(Box::new(SignedInvocation::new(
        statement,
        [0; 64],
        Vec::new(),
    )));
    SignedCall::of(&request).expect("a signed request is the call its writes keep")
}

/// The presses of the app's own actions the instance told the dispatch, by the action each ran:
/// each one the person's device signed an act for makes the call that act signs, filled with the
/// texts its fields showed ([`ui::tilo_actions::remote::SignedCall::pressed`]), as the window drew
/// it and the instance built it from one template. A press whose act names no call, or another
/// call, fails the test.
pub(crate) fn presses_make_their_signed_calls(session: &Session) -> Vec<String> {
    use ui::tilo_actions::remote::{OWN_PROVIDER, RemoteActionMessage};
    let mut made = Vec::new();
    for request in session.sent.borrow().iter() {
        let CollabRequest::RemoteAction {
            message: RemoteActionMessage::Invoke(press),
            ..
        } = request
        else {
            continue;
        };
        let Some(act) = press
            .context
            .as_ref()
            .and_then(|context| context.signed.as_deref())
            .filter(|_| press.target.provider == OWN_PROVIDER)
        else {
            continue;
        };
        let (call, texts) = act.pressed().unwrap_or_else(|| {
            panic!(
                "the act signed for the press of {:?} names the call it makes: {:?}",
                press.target.address, act.argument
            )
        });
        assert!(
            call.makes(&texts, &press.target.address, &press.argument),
            "the press of {:?} makes the call its act signs: signed {call:?} showing {texts:?}, \
             made {:?}",
            press.target.address,
            press.argument
        );
        made.push(press.target.address.action.clone());
    }
    made
}

/// An action the person runs from the window's palette, and their undo, are theirs as much as a
/// press of a control: each is carried out, in the frame after the one it came in, under the call
/// their device signed for it, so what it writes is theirs and not the app's shared process's.
#[test]
fn a_palette_action_and_an_undo_run_under_the_call_the_person_signed() {
    use std::cell::RefCell;
    let _settled = ui::motion::testing::settled();
    let bus = Rc::new(tilolang_process::testing::Bus::default());
    bus.workspace().writes_as_process_of(TASKS);
    let route = RouteSpec::app(TASKS, uuid::Uuid::new_v4());
    let workspace = route.cluster_id.to_string();
    // What each signed call was signed for, by its invocation.
    let acts = Rc::new(RefCell::new(Vec::<(
        String,
        serde_json::Map<String, serde_json::Value>,
    )>::new()));
    let signed = Rc::clone(&acts);
    let spec = spec_of(&route, "ada");
    let mut session = Session::on_bus_window(&bus, &route, spec, move |mut hosted| {
        hosted.sign_presses(Box::new(move |press| {
            let call = signed_press((&workspace, TASKS), press);
            signed.borrow_mut().push((
                call.signed.statement().invocation.0.to_string(),
                press.clone(),
            ));
            let ada = ui::tilo_actions::Actor::member(ui::tilo_actions::MemberId::person("ada"));
            Some((
                serde_json::to_vec(&call).ok()?,
                serde_json::to_string(&ada).ok()?,
            ))
        }));
        Window::in_harness(hosted)
    });
    // The writes made under a call the person signed for `what` (the act's key: `invoke` for
    // the palette, `form` for what its form collected, `step` for an undo).
    let signed_for = |from: usize, what: &[&str]| -> usize {
        let acts = acts.borrow();
        bus.workspace().written()[from..]
            .iter()
            .filter(|stamp| {
                stamp.signed.as_deref().is_some_and(|call| {
                    call.signed.statement().invocation.0.to_string() == stamp.invocation
                })
            })
            .filter(|stamp| {
                acts.iter().any(|(invocation, act)| {
                    *invocation == stamp.invocation && what.iter().any(|key| act.contains_key(*key))
                })
            })
            .count()
    };

    let add = |session: &mut Session, title: &str| {
        choose(session, "New task");
        session.window.type_text(title);
        session
            .window
            .press_key(ui::winit::keyboard::NamedKey::Enter);
        session.settle();
    };
    // The window's undo takes back the task just added, in the frame after the one it was asked
    // in.
    add(&mut session, "Call the bank");
    let before = bus.workspace().written().len();
    session.window.chord(&["ctrl"], "z");
    session.settle();
    assert!(
        signed_for(before, &["step"]) > 0,
        "the undo is written under the call the person signed for it: {:?}",
        bus.workspace().written()[before..].to_vec()
    );

    // Complete, run from the palette on the opened task, runs in the frame after the one it was
    // asked in too.
    add(&mut session, "Water the plants");
    let (x, y) = shown_at(&mut session, "Water the plants");
    session.window.click_at(x, y);
    session.settle();
    let before = bus.workspace().written().len();
    choose(&mut session, "Complete");
    assert!(
        signed_for(before, &["invoke"]) > 0,
        "the palette's Complete is written under the call the person signed for it: {:?}",
        bus.workspace().written()[before..].to_vec()
    );
    // Each press made the call its act was signed for: the two tasks the form added, with the
    // titles its field showed, and the palette's Complete with what it was given there.
    let made = presses_make_their_signed_calls(&session);
    assert!(
        made.len() >= 3,
        "the form's two adds and the palette's Complete are presses of the calls signed: {made:?}"
    );
}

/// [`choose`] of what Undo takes back and asks for first: Shift held on the key is the person's
/// yes, said on the press itself.
fn choose_yes(session: &mut Session, query: &str) {
    session
        .window
        .open_search(ui::widget::search_request::SearchRequest::this_app().with_query(query));
    session.settle();
    session
        .window
        .press_key_shifted(ui::winit::keyboard::NamedKey::Enter);
    session.settle();
}

#[test]
fn the_windows_command_palette_offers_the_apps_actions_with_their_keys() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::tasks();
    // A task's own commands are offered where the list shows one: the window's entry makes it,
    // and opening it offers what acts on it.
    choose(&mut session, "New task");
    session.window.type_text("Water the plants");
    session
        .window
        .press_key(ui::winit::keyboard::NamedKey::Enter);
    session.settle();
    let (x, y) = shown_at(&mut session, "Water the plants");
    session.window.click_at(x, y);
    session.settle();
    // What the app publishes for this window is what the window offers: the labels people
    // read, and the keys the app gives its actions. A command the view answers every question
    // of reads plainly: a task is made by one action, which the list's entry fills, and a task
    // the row names is deleted by another, so neither asks for anything with an ellipsis.
    let actions = offered(&mut session);
    let labels: Vec<&str> = actions.iter().map(|(label, _)| label.as_str()).collect();
    assert!(labels.contains(&"New task"), "{labels:?}");
    let key = |label: &str| {
        actions
            .iter()
            .find(|(offered, _)| offered == label)
            .unwrap_or_else(|| panic!("{label} is offered: {labels:?}"))
            .1
            .clone()
    };
    assert_eq!(key("New task").as_deref(), Some("Ctrl+n"));
    assert_eq!(key("Delete").as_deref(), Some("delete"));

    // The window's own palette lists them, as a native app window's does.
    let listed: Vec<(String, Option<String>)> = session
        .window
        .harness()
        .resources()
        .into_iter()
        .filter(|resource| resource.id.0.starts_with("tl:so.tilo.tasks:"))
        .flat_map(|resource| resource.actions)
        .map(|action| (action.label.clone(), action.state.shortcut.clone()))
        .collect();
    assert!(
        listed.contains(&("New task".to_owned(), Some("Ctrl+n".to_owned()))),
        "{listed:?}"
    );
    // A session's palette builds each action row from that same published state, and paints a
    // declared key as the platform's keycaps: the app's keys are caps, not free text.
    let platform = ui::PlatformConventions::new(ui::Platform::Linux);
    let mut row = |label: &str| {
        let resources = session.window.harness().resources();
        let (resource, action) = resources
            .iter()
            .filter(|resource| resource.id.0.starts_with("tl:so.tilo.tasks:"))
            .find_map(|resource| {
                resource
                    .actions
                    .iter()
                    .find(|action| action.label == label)
                    .map(|action| (resource, action))
            })
            .unwrap_or_else(|| panic!("{label} is published"));
        ui::CommandEntry::from_flat_action(&ui::tilo_actions::FlatAction {
            key: format!("{}\u{1f}{}", resource.id.as_str(), action.id),
            resource_id: resource.id.clone(),
            resource_kind: resource.kind.clone(),
            resource_label: resource.label.clone(),
            resource_presentation: None,
            action,
            depth: 0,
        })
    };
    let new_task = row("New task");
    assert_eq!(
        new_task.keybinding_label(platform).as_deref(),
        Some("Ctrl+N")
    );
    assert_eq!(
        row("Delete").keybinding_label(platform).as_deref(),
        Some("Delete")
    );
    session
        .window
        .open_search(ui::widget::search_request::SearchRequest::this_app().with_query("New task"));
    session.settle();
    assert!(
        session.window.harness().palette_shown(),
        "the palette shows"
    );
    let shown: Vec<String> = session
        .window
        .harness()
        .a11y_nodes()
        .into_iter()
        .filter_map(|(_, node)| node.label().map(str::to_owned))
        .collect();
    assert!(
        shown.iter().any(|label| label.contains("New task")),
        "{shown:?}"
    );
}

#[test]
fn a_window_given_the_keyboard_before_its_instance_answered_types_into_its_field() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::opened(FIELDBOX, "ada", Window::live);
    // The shell gives a window the keyboard as it maps it, before what its instance sends has
    // arrived: the field the window starts in once it does takes what the person types. (A
    // list's entry is no such field: the keyboard stays with the window's shortcuts.)
    if let Window::Live(app) = &mut session.window {
        Window::live_input(app, ui::winit::event::WindowEvent::Focused(true));
    }
    session.settle();
    session.window.type_text("Water the plants");
    session.settle();
    assert_eq!(
        session.field_value("title"),
        Some(tilo_app_window::Value::Text("Water the plants".to_owned()))
    );
}

#[test]
fn a_chosen_action_runs_at_the_app_and_the_task_offers_its_own() {
    use ui::winit::keyboard::NamedKey;
    let _settled = ui::motion::testing::settled();
    let mut session = Session::live_tasks();
    // The app's New task is the list's entry: choosing it in the window's palette puts the
    // keyboard there, and what is typed and committed is the task the app makes. Opened, that
    // task offers its own actions with their key.
    choose(&mut session, "New task");
    session.window.type_text("Water the plants");
    session.window.press_key(NamedKey::Enter);
    session.settle();
    let (x, y) = shown_at(&mut session, "Water the plants");
    session.window.click_at(x, y);
    session.settle();
    let actions = offered(&mut session);
    let complete = actions
        .iter()
        .find(|(label, _)| label == "Complete")
        .expect("the opened task offers Complete");
    assert_eq!(complete.1.as_deref(), Some("Ctrl+enter"));

    assert!(
        !the_opened_tasks_box_is_checked(&mut session),
        "the task starts unchecked"
    );
    // Running it there checks the task off at the app: the task's page, opened beside the list
    // and on the same document the palette wrote, shows its box checked. (Today lists what is
    // left to do, so the finished task leaves the list itself.)
    choose(&mut session, "Complete");
    assert!(
        task_in_workspace(&session, "Water the plants", true),
        "Complete marked the task done in the workspace"
    );
    assert!(
        the_opened_tasks_box_is_checked(&mut session),
        "the task the palette ran Complete on shows checked"
    );
    // And what the window offers of the task follows it: a finished task is opened again, never
    // finished a second time, at the same key.
    let actions = offered(&mut session);
    let reopen = actions
        .iter()
        .find(|(label, _)| label == "Reopen")
        .unwrap_or_else(|| panic!("the finished task offers Reopen: {actions:?}"));
    assert_eq!(reopen.1.as_deref(), Some("Ctrl+enter"));
    assert!(
        !actions.iter().any(|(label, _)| label == "Complete"),
        "the finished task is no longer offered Complete: {actions:?}"
    );
}

/// Whether the page of the task the window has open, beside its list, shows the task's box
/// checked: the box the window draws, as a person sees it, rather than the key its composed
/// tree names the control by.
fn the_opened_tasks_box_is_checked(session: &mut Session) -> bool {
    let mut found = Vec::new();
    boxes(session.window.root(), &mut found);
    found.iter().any(|(_, marked)| *marked)
}

/// The window's command palette as captured, when shots are asked for with
/// `TILO_PALETTE_SHOTS`: a relative directory is under the build's target directory, where a
/// remote builder hands it back.
#[test]
fn palette_shots() {
    let Some(dir) = std::env::var_os("TILO_PALETTE_SHOTS") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let dir = match std::env::var_os("CARGO_TARGET_DIR") {
        Some(target) if dir.is_relative() => std::path::PathBuf::from(target).join(dir),
        _ => dir,
    };
    std::fs::create_dir_all(&dir).unwrap();
    let _settled = ui::motion::testing::settled();
    for (shade, theme) in [("light", ui::Theme::light()), ("dark", ui::Theme::dark())] {
        for (what, query) in [("palette", ""), ("palette-search", "new")] {
            let mut session = Session::tasks();
            session.window.harness().set_theme(theme.clone());
            let request = ui::widget::search_request::SearchRequest::this_app();
            let request = if query.is_empty() {
                request
            } else {
                request.with_query(query)
            };
            session.window.open_search(request);
            session.settle();
            session
                .window
                .harness()
                .render_png(&dir.join(format!("{what}-{shade}.png")));
            // What the palette reads row by row, for a check that cannot look at the image.
            let labels: Vec<String> = session
                .window
                .harness()
                .a11y_nodes()
                .into_iter()
                .filter_map(|(_, node)| node.label().map(str::to_owned))
                .collect();
            std::fs::write(dir.join(format!("{what}-{shade}.txt")), labels.join("\n")).unwrap();
        }
    }
}

type Shown = (String, Option<ui::icons::Icon>, Option<Vec<String>>);

/// What the window's own palette reads for `query`, row by row: the title it
/// shows, the picture it paints and the chord it names.
fn palette_rows(session: &mut Session, query: &str) -> Vec<Shown> {
    if session.window.harness().palette_shown() {
        session
            .window
            .press_key(ui::winit::keyboard::NamedKey::Escape);
        session.settle();
    }
    session
        .window
        .open_search(ui::widget::search_request::SearchRequest::this_app().with_query(query));
    session.settle();
    session
        .window
        .harness()
        .palette_results()
        .into_iter()
        .map(|row| {
            let keycaps = match &row.row {
                Some(ui::search::SearchRow::Command(command)) => command.keycaps.clone(),
                _ => None,
            };
            (row.title, row.icon, keycaps)
        })
        .collect()
}

/// The modifier a command chord is written with.
fn command_modifier(conventions: ui::PlatformConventions) -> String {
    ui::HostShortcut::Search
        .shortcut(conventions)
        .keycap_labels(conventions)
        .first()
        .cloned()
        .expect("the command modifier has a name")
}

#[test]
fn the_windows_palette_lists_the_apps_own_resources_and_actions() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::tasks();
    session.settle();
    let conventions = ui::PlatformConventions::default();
    an_empty_windows_palette_lists_what_a_person_can_do_now(&mut session, conventions);
    an_open_tasks_palette_lists_what_the_task_lets_a_person_do(&mut session, conventions);
}

fn an_empty_windows_palette_lists_what_a_person_can_do_now(
    session: &mut Session,
    conventions: ui::PlatformConventions,
) {
    // Unasked, an empty window lists the app itself once and each command a
    // person can take now, drawn from what the action declares. An action that
    // asks for more than a row collects (Open, Remove, Place in board, Move to,
    // Delete project outside a project) is not a row, but every action is
    // offered: the app keeps none back from the lists. The app's own row offers
    // the history verbs its store answers — undo and redo of a change, the
    // versions history lists, and a checkpoint, a version that is no change of
    // its own. The app's root offers the system's copy link to it, as every root
    // with a view does.
    let undo = Some(
        ui::HostShortcut::Undo
            .shortcut(conventions)
            .keycap_labels(conventions),
    );
    let redo = Some(
        ui::HostShortcut::Redo
            .shortcut(conventions)
            .keycap_labels(conventions),
    );
    let command = command_modifier(conventions);
    let empty = palette_rows(session, "");
    assert_eq!(
        empty,
        vec![
            ("Tasks".to_owned(), Some(ui::icons::Icon::Layers), None),
            (
                "Copy link".to_owned(),
                Some(ui::icons::Icon::Settings2),
                None
            ),
            (
                "New task".to_owned(),
                Some(ui::icons::Icon::Plus),
                Some(vec![command, "N".to_owned()]),
            ),
            (
                "New project".to_owned(),
                Some(ui::icons::Icon::FolderPlus),
                None,
            ),
            ("Undo".to_owned(), Some(ui::icons::Icon::Undo2), undo),
            ("Redo".to_owned(), Some(ui::icons::Icon::Redo2), redo),
            (
                "Checkpoint".to_owned(),
                Some(ui::icons::Icon::Bookmark),
                None,
            ),
        ],
        "the empty window's palette"
    );
    let labels: Vec<&str> = empty.iter().map(|(title, ..)| title.as_str()).collect();
    for not_a_row in [
        "tilolang",
        "Submit",
        "Edit a text field",
        "Set a flag field",
        "Commit a planned action",
        "Run a block",
        "Read a resource's fields",
        "List the catalogue",
        "Focus",
        "Go to",
        "Quick add",
        "Add subtask",
        "Move to",
        "Place in board",
    ] {
        assert!(
            !labels.contains(&not_a_row),
            "{not_a_row} asks for more than a row collects: {labels:?}"
        );
    }
    // Typed, only what it names.
    let new: Vec<String> = palette_rows(session, "new")
        .into_iter()
        .map(|(title, ..)| title)
        .collect();
    assert_eq!(
        new,
        ["New task", "New project"],
        "the query narrows the list to what it names"
    );
}

fn an_open_tasks_palette_lists_what_the_task_lets_a_person_do(
    session: &mut Session,
    conventions: ui::PlatformConventions,
) {
    let command = command_modifier(conventions);
    // The window lists the app, the task the entry made and that stands on
    // screen as a resource, and the actions a person can take on it, once each,
    // as many as the palette shows of a group before a word narrows it, each
    // one's Copy link among them; the record's history follows in a group of
    // its own. An action
    // that asks for more than a row collects (Assign to…, Place in board,
    // Move to) stays where it lives, and no row repeats another: the
    // app's row opens its document and the task's row opens the task, so no
    // bare Open stands beside them.
    session
        .window
        .press_key(ui::winit::keyboard::NamedKey::Escape);
    session.settle();
    // A task made by the list's entry: it is a document the window holds. The window opens on
    // Today, so the day it names none of is today, and the day is there to clear.
    session.window.chord(&["ctrl"], "n");
    session.settle();
    session.window.type_text("Water the plants");
    session
        .window
        .press_key(ui::winit::keyboard::NamedKey::Enter);
    session.settle();
    let open = palette_rows(session, "");
    let titles: Vec<&str> = open.iter().map(|(title, ..)| title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "Tasks",
            "Water the plants",
            "Copy link",
            "New task",
            "New project",
            "Task summary",
            "Copy link",
            "Rename…",
            "Status…",
            "Complete",
            "Add subtask…",
            "Today",
            "Tomorrow",
            "Next week",
            "Undo",
            "Redo",
            "Checkpoint",
        ],
        "the window's palette"
    );
    assert!(
        !titles.contains(&"Titled row"),
        "a task is a row once it has a title: {titles:?}"
    );
    let task = open
        .iter()
        .find(|(title, ..)| title == "Water the plants")
        .expect("the task the entry made is a row");
    assert_eq!(
        task.1,
        Some(ui::icons::Icon::Layers),
        "a resource row shows the picture of what it is"
    );
    assert!(
        open.iter().all(|(_, icon, _)| icon.is_some()),
        "no row is a bare line: {open:?}"
    );
    let complete = open
        .iter()
        .find(|(title, ..)| title == "Complete")
        .expect("the task offers Complete");
    assert_eq!(
        complete.2,
        Some(vec![command, "Enter".to_owned()]),
        "and its own chord"
    );

    // What cannot run now is no row: a task in the inbox has nowhere to move out of, the app
    // has nothing done to clear, and a task at the outline's top has nowhere to outdent to.
    // Asked for by name, so the window's height is no part of the answer.
    for not_now in ["Inbox", "Delete finished tasks", "Outdent"] {
        let asked: Vec<String> = palette_rows(session, not_now)
            .into_iter()
            .map(|(title, ..)| title)
            .collect();
        assert!(
            !asked.iter().any(|title| title == not_now),
            "{not_now} cannot run now, so it is no row: {asked:?}"
        );
    }
    // A task is made by an action whose title the list's entry takes, and one more that pins it
    // to today; their rows, and the task's date and reminder picks, fill the room at this height,
    // so none of what the task says of itself below them (its priorities) is in sight.
    // The commands a task opens with run in the task's own window, which the
    // live session covers; this window offers the ones above.
    session
        .window
        .press_key(ui::winit::keyboard::NamedKey::Escape);
    session.settle();
}

/// A header's button for an action that cannot run now stands disabled, and says why: the
/// requirement it does not meet is the reason the person reads, beside the name it announces.
#[test]
fn a_header_button_for_an_action_that_cannot_run_is_disabled_with_its_reason() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::tasks();
    session.settle();
    let view = session.hosted().view().expect("the window is connected");
    let tree = view.root_tree().expect("the window has a tree");
    let buttons = tree.of_kind("ui.Button");
    let button = |label: &str| {
        buttons
            .iter()
            .find(|button| {
                button.props.get("label") == Some(&tilo_app_window::Value::Text(label.to_owned()))
            })
            .unwrap_or_else(|| panic!("the header holds {label}"))
    };
    let clear = button("Delete finished tasks");
    assert_eq!(
        clear.props.get("enabled"),
        Some(&tilo_app_window::Value::Bool(false)),
        "nothing is finished, so Delete finished tasks is disabled"
    );
    assert_eq!(
        clear.props.get("description"),
        Some(&tilo_app_window::Value::Text(
            "Nothing is finished yet".to_owned()
        )),
        "and it says why"
    );
    let new_task = buttons
        .iter()
        .find(|button| {
            button.props.get("label") == Some(&tilo_app_window::Value::Text("New task".to_owned()))
        })
        .expect("the bar holds the window's primary, New task");
    assert_eq!(
        new_task.props.get("role"),
        Some(&tilo_app_window::Value::Text("primary".to_owned())),
        "the window's primary action, drawn once in its bar"
    );
    // Pressed with nothing typed, it leaves the person in the list's entry rather than making
    // a task nobody named.
    let (x, y) = shown_at(&mut session, "New task");
    session.window.click_at(x, y);
    session.settle();
    assert!(
        session.titles().is_empty(),
        "the bar's New task makes no task nobody typed"
    );
}

/// The names of the controls the live window offers a tool, as it hands them to the shell.
fn controls_of(app: &mut ui::App) -> Vec<String> {
    app.window_controls()
        .into_iter()
        .map(|control| control.name)
        .collect()
}

/// A task typed into the live Tasks window's entry, from its palette's New task.
fn live_task(title: &str) -> Session {
    let mut session = Session::live_tasks();
    choose(&mut session, "New task");
    session.window.type_text(title);
    session
        .window
        .press_key(ui::winit::keyboard::NamedKey::Enter);
    session.settle();
    session
}

/// A task's box is a checkbox of its own, named for what pressing it does, and a click where it
/// is drawn marks the task done: a change the workspace takes, decided against the package's
/// surface as a session's workspace decides it.
#[test]
fn a_click_on_a_tasks_box_marks_it_done() {
    let _settled = ui::motion::testing::settled();
    let surface = package(package_of(TASKS))
        .surface()
        .expect("the package has a surface");
    collab_types::app_surface::register_package(TASKS, &surface);
    let mut session = live_task("Water the plants");
    let (_, shown) = session
        .window
        .node_named("Mark Water the plants done")
        .expect("the row's box");
    assert_eq!(shown.role(), ui::accesskit::Role::CheckBox);
    assert_eq!(
        shown.toggled(),
        Some(ui::accesskit::Toggled::False),
        "it starts open"
    );
    let rect = shown.bounds().expect("the box is laid out");
    session.window.click_at(
        f64::midpoint(rect.x0, rect.x1),
        f64::midpoint(rect.y0, rect.y1),
    );
    session.settle();
    assert!(
        task_in_workspace(&session, "Water the plants", true),
        "the click marked the task done in the workspace"
    );
}

/// What a tool and a screen reader reach of a task by name in the window a window process runs,
/// as the shell lists its controls: its row's menu, and its box, which marks it done.
#[test]
fn a_tool_opens_a_tasks_menu_and_marks_it_done_by_its_box() {
    use ui::winit::keyboard::NamedKey;
    let _settled = ui::motion::testing::settled();
    let mut session = live_task("Water the plants");
    let offered_now = controls_of(session.window.app());
    assert!(
        offered_now
            .iter()
            .any(|name| name == "Mark Water the plants done"),
        "the window offers the task's box by name: {offered_now:?}"
    );

    session.window.show_context_menu("Water the plants");
    session.settle();
    let menu = controls_of(session.window.app());
    assert!(
        menu.iter().any(|name| name == "Open as page"),
        "the row's menu opens where the row stands: {menu:?}"
    );
    session.window.press_key(NamedKey::Escape);
    session.settle();

    session.window.press_named("Mark Water the plants done");
    session.settle();
    assert!(
        task_in_workspace(&session, "Water the plants", true),
        "the box marked the task done"
    );
}

/// Whether the workspace's store holds a task titled `title`, done when `done` says so, as the
/// window's instance runs it: the list shows only the rows on screen, so it is read from the
/// store.
fn task_in_workspace(session: &Session, title: &str, done: bool) -> bool {
    use tilolang_tilo::runtime::Value;
    let host = session.instance_host();
    let root = host.root_of(TASKS).expect("the tasks root");
    let Ok(Value::List(items)) = host.runtime().read(&root, "items") else {
        return false;
    };
    items.into_iter().any(|item| {
        let Value::Ref(item) = item else {
            return false;
        };
        matches!(
            host.runtime().read(&item.target, "title"),
            Ok(Value::Text(said)) if said == title
        ) && (!done
            || matches!(
                host.runtime().read(&item.target, "done"),
                Ok(Value::Bool(true))
            ))
    })
}

#[test]
fn a_window_whose_app_connection_ended_settles_on_its_error_state() {
    tilo_app_window::i18n::ensure();
    let (app, window) = Channel::pair().expect("a patch connection");
    drop(app);
    let window = HostedWindow::over(window);
    let mut harness = Driver::new(ui::State::new(), Box::new(window), VIEWPORT);
    harness.relayout();
    assert_eq!(
        harness.take_skip_report(),
        None,
        "the frame after the app's connection ended lays out"
    );
    let words = ui::a11y::texts(harness.root_widget());
    assert!(
        words.iter().any(|text| text.contains("couldn't be shown")),
        "the window says its view could not be shown: {words:?}"
    );
}
