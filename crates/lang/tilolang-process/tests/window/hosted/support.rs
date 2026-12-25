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
/// The desk whose one press runs a job on the device and, once it ended, paints what it made.
const JOBPRESS: &str = "so.tilo.lang.jobpress";
/// The card with one control over a device the app keeps no resource of: an action of another
/// app, decided where that app publishes the device's catalogue.
const SOUND: &str = "so.tilo.lang.sound";
/// The backup page whose one line carries sizes, as the person reads them.
const SIZES: &str = "so.tilo.lang.sizes";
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
    /// The device's preview cache the windows opened from here on share, as a session runs the
    /// one cache of its host under every instance: what `File.thumbnail` answers, opened on its
    /// first preview. Production hands every instance one; a window here keeps previews too.
    static DEVICE_THUMBNAILS: std::sync::Arc<
        std::sync::OnceLock<std::sync::Arc<thumbnail::ThumbnailService>>,
    > = std::sync::Arc::new(std::sync::OnceLock::new());
}

/// The window the person uses: the display-less driver, or the live `App` a window process
/// runs, fed input as its surface feeds it.
enum Window {
    Harness(Box<Driver>),
    Live(Box<ui::App>),
}

/// Run `act` on the display-less driver with the person's input: each press it hands the window
/// carries the compositor's next serial, as a window process's surface says it, so a call the
/// press makes is theirs and none a program makes inherits it. The harness window is the
/// person's from its start ([`Window::in_harness_sized`]); this says so where the window's
/// methods hand it the person's input.
fn input<R>(window: &mut Driver, act: impl FnOnce(&mut Driver) -> R) -> R {
    window.note_person_input(true);
    act(window)
}

/// Run `act` on the display-less driver as an act no press of the person's proves (a program's, a
/// screen reader's): the driver serials none of it, so a call it makes names no press.
fn as_a_program<R>(window: &mut Driver, act: impl FnOnce(&mut Driver) -> R) -> R {
    window.note_person_input(false);
    let out = act(window);
    window.note_person_input(true);
    out
}

impl Window {
    /// The display-less driver over `hosted`.
    fn in_harness(hosted: HostedWindow) -> Self {
        Self::in_harness_sized(hosted, VIEWPORT)
    }

    /// The display-less driver over `hosted`, in a window `viewport` logical pixels: a phone's width,
    /// where a window is drawn at its narrowest.
    fn in_harness_sized(hosted: HostedWindow, viewport: (u32, u32)) -> Self {
        let mut harness = Driver::new(ui::State::new(), Box::new(hosted), viewport);
        // The window the harness stands in for is the person's: a click or a key it hands the
        // window carries the compositor's serial, so the call the press makes is theirs and the
        // window sends the app the press it was handled with. An act no press of the person's
        // proves runs through [`as_a_program`].
        harness.note_person_input(true);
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
        tilo_ui_base::press::note_event(&event, before);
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
            Self::Harness(window) => input(window, |window| window.click_at(x, y)),
            Self::Live(app) => {
                Self::live_input(app, ui::synthetic_input::cursor_moved(x, y));
                Self::live_input(app, ui::synthetic_input::mouse_press());
                Self::live_input(app, ui::synthetic_input::mouse_release());
            }
        }
    }

    /// Finger `id`'s `phase` at `(x, y)` on the live window at `at`, with the next serial.
    fn touch(
        &mut self,
        (id, phase): (u64, ui::winit::event::TouchPhase),
        (x, y): (f64, f64),
        at: tilo_process_services::time::Instant,
    ) {
        let app = self.app();
        let touch = ui::winit::event::Touch {
            device_id: ui::winit::event::DeviceId::dummy(),
            phase,
            location: ui::winit::dpi::PhysicalPosition::new(x, y),
            force: None,
            id,
        };
        let serial = INPUT.with(|input| input.replace(input.get().wrapping_add(1)));
        tilo_ui_base::press::note_event(&ui::winit::event::WindowEvent::Touch(touch), serial);
        let mut emulator = tilo_ui_base::interaction::TouchPointerEmulator::default();
        let explore = || app.surface_touch(&Region, touch, &mut emulator);
        tilo_process_services::time::testing::with_monotonic_time(at, explore);
        app.input_handled(serial);
    }

    /// A second-button press at `(x, y)`: the move, the press and the release, as a person opens
    /// a menu on what stands there.
    fn right_click_at(&mut self, x: f64, y: f64) {
        match self {
            Self::Harness(window) => input(window, |window| {
                window.send(&ui::synthetic_input::cursor_moved(x, y));
                window.send(&ui::synthetic_input::mouse_input(
                    ui::winit::event::ElementState::Pressed,
                    ui::winit::event::MouseButton::Right,
                ));
                window.send(&ui::synthetic_input::mouse_input(
                    ui::winit::event::ElementState::Released,
                    ui::winit::event::MouseButton::Right,
                ));
            }),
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
            Self::Harness(window) => input(window, |window| window.type_text(text)),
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

    /// The words the text field holding the keyboard shows when it is empty, as the window tells
    /// a reader: which field the person's next key reaches. `None` when no field holds it.
    fn keyboard_field(&mut self) -> Option<String> {
        let update = match self {
            Self::Harness(window) => window.a11y_tree_update(),
            Self::Live(app) => app.build_a11y_tree_update(1.0),
        };
        let focus = update.focus;
        let (_, node) = update.nodes.into_iter().find(|(id, _)| *id == focus)?;
        let words = node.placeholder().or_else(|| node.label())?;
        Some(words.trim().to_owned())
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
            Self::Harness(window) => input(window, |window| window.key(&format!("{key:?}"))),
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
                input(window, |window| window.key(&format!("{key:?}")));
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
            Self::Harness(window) => input(window, |window| window.key(spec)),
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
            Self::Harness(window) => input(window, |window| {
                window.send(&ui::synthetic_input::cursor_moved(x, y));
            }),
            Self::Live(app) => Self::live_input(app, ui::synthetic_input::cursor_moved(x, y)),
        }
    }

    /// The wheel turned by `(dx, dy)` lines where the pointer is, as a person's hand does.
    fn scroll(&mut self, dx: f64, dy: f64) {
        match self {
            Self::Harness(window) => input(window, |window| window.scroll(dx, dy)),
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
                input(window, |window| window.key(key));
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
    /// Who each invocation the test delivered was admitted as: a call it continues is admitted
    /// again for that caller once the person allows it, as the dispatch does.
    callers:
        std::collections::HashMap<ui::tilo_actions::InvocationId, ui::tilo_actions::ActionInvoker>,
    /// How many of the requests the instance sent the dispatch has read.
    dispatched: usize,
    /// The press the window's call now handed back came from, while the app runs it: the
    /// dispatch runs a call as the person whose press it was, as the session's surface says it.
    handed_press: Option<u32>,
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
    let invoker = ui::tilo_actions::ActionInvoker::admitted(&ui::tilo_actions::Acting::person(
        person.to_owned(),
    ));
    delivery_as(invoker, id, call, approval)
}

/// [`delivery`] admitted as `invoker`.
fn delivery_as(
    invoker: ui::tilo_actions::ActionInvoker,
    id: u64,
    call: &ui::tilo_actions::remote::InvokeRequest,
    approval: Option<ui::tilo_actions::remote::asked::Approval>,
) -> collaboration::CollabEvent {
    use ui::tilo_actions::remote::InvokeArgument;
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

    /// [`Self::notes`] over a workspace store slow to answer what the window's views read.
    fn notes_over_slow_store(slow: &Rc<tilolang_process::testing::Slow>) -> Self {
        Self::over_slow_store(NOTES, slow, Window::in_harness)
    }

    /// A person at a window of `app` over a workspace store slow to answer what its views read,
    /// as a loaded device's store is.
    fn over_slow_store(
        app: &str,
        slow: &Rc<tilolang_process::testing::Slow>,
        window: impl FnOnce(HostedWindow) -> Window,
    ) -> Self {
        let route = RouteSpec::app(app, uuid::Uuid::new_v4());
        let spec = Spec::new(app, route.cluster_id.to_string(), 1, "ada").in_language("en-US");
        let bus = Rc::new(tilolang_process::testing::Bus::default());
        let bundle = package(package_of(&spec.app));
        let spec = bus.launched(&route, spec, &bundle);
        let broker = Broker::on(&bus, route.clone(), &spec.person).over_slow_store(Rc::clone(slow));
        let mut session = Self::launch_session(broker, &route, spec, None, window);
        session.settle();
        session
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
        let mut session = Self::launch_session(broker, &route, spec, None, window);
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

    /// `person` at a harness window of the app `app` in a workspace, on a device whose presses
    /// nothing proves (a phone's own): a question its press raises waits as their asked record,
    /// which their computer's shell shows, and the window says where to answer it.
    pub(crate) fn answering_elsewhere(app: &str, person: &str) -> Self {
        let mut session = Self::new(app, person);
        for hosted in session.host.instances_mut() {
            hosted.answer_elsewhere();
        }
        session.settle();
        session
    }

    /// `person` at a harness window of the app `app` on a device with no workspace: its records
    /// in a store of the device's own and its connection to no broker, as a capture or a phone
    /// nobody signed in to runs it.
    pub(crate) fn local(app: &str, person: &str) -> Self {
        let route = RouteSpec::app(app, uuid::Uuid::new_v4());
        let spec = Spec::new(app, route.cluster_id.to_string(), 1, person).in_language("en-US");
        let store = tilolang_tilo::resources::ResourceStore::new(Rc::new(
            tilolang_tilo::resources::LocalPort::in_memory().named(app.to_owned()),
        ));
        let mut session = Self::assemble(
            tilolang_process::connection::Connection::local(route),
            Vec::new(),
            spec,
            (Inbox::default(), Sent::default()),
            Some(store),
            None,
            Window::in_harness,
        );
        session.settle();
        session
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
        Self::opened_on_bus_window(bus, route, spec, None, Window::in_harness)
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
        let mut session = Self::opened_on_bus_window(bus, route, spec, None, window);
        session.settle();
        session
    }

    fn opened_on_bus_window(
        bus: &Rc<tilolang_process::testing::Bus>,
        route: &RouteSpec,
        spec: Spec,
        store: Option<tilolang_tilo::resources::ResourceStore>,
        window: impl FnOnce(HostedWindow) -> Window,
    ) -> Self {
        let bundle = package(package_of(&spec.app));
        let spec = bus.launched(route, spec, &bundle);
        let broker = Broker::on(bus, route.clone(), &spec.person);
        Self::launch_session(broker, route, spec, store, window)
    }

    fn launch_session(
        broker: Broker,
        route: &RouteSpec,
        spec: Spec,
        store: Option<tilolang_tilo::resources::ResourceStore>,
        window: impl FnOnce(HostedWindow) -> Window,
    ) -> Self {
        let presence = Some(broker.presence_line());
        let (sent, inbox) = (broker.sent(), broker.inbox());
        let manager = CollaborationManager::with_peer_transport(broker);
        Self::launch_over(manager, route, spec, (inbox, sent), store, presence, window)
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
        let mut session =
            Self::opened_on_bus_window(&bus, &route, spec, Some(stored_store(dir)), window);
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
            thumbnails: Some(DEVICE_THUMBNAILS.with(std::sync::Arc::clone)),
            presence,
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
            callers: std::collections::HashMap::new(),
            dispatched: 0,
            handed_press: None,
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
        self.settle_inner(true);
    }

    /// The wake the device that holds a job sends when its record moves, as the workspace's own
    /// record read wakes the host: what a test says in place of a device whose job ended, so the
    /// frame that reads the run on runs.
    fn job_moved(&self) {
        (self.woken.waker())();
    }

    fn settle_host(&mut self) {
        self.settle_inner(false);
    }

    fn settle_inner(&mut self, draw_window: bool) {
        loop {
            let press = self.handed_press.take();
            tilo_actions::remote::press_points::handling(press, || {
                settle::settle(&mut self.host, &self.woken, || {
                    tilo_actions::remote::press_points::handling(None, || {
                        let mut owes = draw_window && self.window.frame();
                        for served in &mut self.served {
                            owes |= served.window.frame();
                        }
                        owes
                    })
                });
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
                    message: RemoteActionMessage::Invoke(call),
                    press,
                } if call.target.provider == OWN_PROVIDER => {
                    if press.is_some() {
                        self.handed_press = *press;
                    }
                    let id = self.invoked;
                    self.invoked += 1;
                    handed.push(delivery(&self.person, id, call, None));
                }
                CollabRequest::RemoteAction {
                    message: RemoteActionMessage::Invoke(call),
                    press,
                } if application_provider(&call.target.provider)
                    .is_some_and(|(_, app)| app == self.app)
                    && !self
                        .asks
                        .iter()
                        .any(|kept| kept.request.invocation == call.invocation) =>
                {
                    // The press the window's control reported with the call: the app runs it as
                    // the person's, so what it asks or opens stands where they pressed.
                    if press.is_some() {
                        self.handed_press = *press;
                    }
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
    /// as the dispatch runs an allowed call, admitted for whoever asked it, and its answer goes
    /// on to what waits on it. How many there were.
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
            // The person's yes admits the call again as whoever asked it, never as the person
            // (the device's dispatch sends it again for its original caller): a call that
            // continues an agent's is the agent's still.
            let invoker = kept
                .request
                .on_behalf_of
                .and_then(|asked| self.callers.get(&asked).cloned())
                .unwrap_or_else(|| {
                    ui::tilo_actions::ActionInvoker::admitted(&ui::tilo_actions::Acting::person(
                        self.person.clone(),
                    ))
                });
            delivered.push(delivery_as(
                invoker,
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

/// The person presses New note, where the window offers it now: the bar of a window that lists
/// nothing yet, the columns' header row once it does. What it does is where it stands.
fn press_new_note(session: &mut Session) {
    let plus = session.control(&session.doing("Notebook", "new_note"));
    session.window.click_at(plus.0, plus.1);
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
    // The toolbar also says “Body text”. Read the bound fields of each note.
    assert_eq!(open_note(session), ("Echo".into(), String::new()));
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
    // From that body, as a screen reader presses: the activation carries no press of the
    // person's, so the window asks them first, and their yes runs it.
    let new_note = session.window.node_named("New note").expect("New note").0;
    session
        .window
        .a11y_action(new_note, &ui::a11y::Action::Activate);
    session.settle();
    assert_eq!(
        session.allow_asked(),
        1,
        "an activation no press proves asks the person first"
    );
    session.window.type_text("Lunch");
    session
        .window
        .press_key(ui::winit::keyboard::NamedKey::Enter);
    session.window.type_text("soup");
    session.settle();
    // Their yes opened the note it made, and the keys typed after it went to its title.
    let (title, body) = open_note(&mut session);
    assert_eq!((title.as_str(), body.as_str()), ("Lunch", "soup"));
    let titles = session.titles();
    assert!(
        titles.iter().any(|title| title == "Lunch")
            && titles.iter().any(|title| title == "Trip to Lisbon"),
        "a new note, the one before it kept: {titles:?}"
    );
    // From that body, the window's key for a new note: what is typed next is its title.
    session.window.chord(&["ctrl"], "n");
    session.window.type_text("Dinner");
    session.settle();
    assert_eq!(open_note(&mut session).0, "Dinner");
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

/// Whether the page of the task the window has open, beside its list, shows the task's box
/// checked: the box the window draws, as a person sees it, rather than the key its composed
/// tree names the control by.
fn the_opened_tasks_box_is_checked(session: &mut Session) -> bool {
    let mut found = Vec::new();
    boxes(session.window.root(), &mut found);
    found.iter().any(|(_, marked)| *marked)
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
            "Task page beside",
            "Copy link",
            "Rename…",
            "Status…",
            "Complete",
            "Add subtask…",
            "Today",
            "Tomorrow",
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

    // The second task view moves Next week below the visible rows.
    assert!(
        palette_rows(session, "Next week")
            .iter()
            .any(|(title, ..)| title == "Next week")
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

impl crate::change_marks::Driven for Session {
    fn harness(&mut self) -> &mut ui::headless::Driver {
        self.window.harness()
    }

    fn settle(&mut self) {
        Session::settle(self);
    }
}

impl Session {
    /// Invoke `action` of the published `resource` at the API the broker delivers to, as
    /// `invoker` (the person at the window when `None`), within `ambient`: the task the invoker
    /// carries out, recorded with every change it makes. The broker names the invoker it admitted
    /// in the delivery's context. Answers what the operation answered.
    pub(crate) fn invoke(
        &mut self,
        invoker: Option<ui::tilo_actions::ActionInvoker>,
        ambient: Option<&ui::tilo_actions::ActionContext>,
        resource: &str,
        action: &str,
        arguments: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<ui::tilo_actions::ActionOutput, String> {
        self.invoke_answering(invoker, ambient, resource, action, arguments, false)
    }

    /// [`Self::invoke`] of an action whose run asks the person on the way (a send its code
    /// makes): the API answers that it waits in its asked record, the person allows what it
    /// asks, as they do in the shell's asking view, and the API answers its result.
    pub(crate) fn invoke_allowing(
        &mut self,
        invoker: Option<ui::tilo_actions::ActionInvoker>,
        ambient: Option<&ui::tilo_actions::ActionContext>,
        resource: &str,
        action: &str,
        arguments: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<ui::tilo_actions::ActionOutput, String> {
        self.invoke_answering(invoker, ambient, resource, action, arguments, true)
    }

    fn invoke_answering(
        &mut self,
        invoker: Option<ui::tilo_actions::ActionInvoker>,
        ambient: Option<&ui::tilo_actions::ActionContext>,
        resource: &str,
        action: &str,
        arguments: &serde_json::Map<String, serde_json::Value>,
        allowing: bool,
    ) -> Result<ui::tilo_actions::ActionOutput, String> {
        // The broker always names the invoker it admitted: the person at the window when the
        // call names no one else.
        let invoker = invoker.unwrap_or_else(|| {
            ui::tilo_actions::ActionInvoker::admitted(&ui::tilo_actions::Acting::person(
                self.person.clone(),
            ))
        });
        let acting = invoker.acting.clone();
        let actor = acting.by.clone();
        let context = Some(ambient.cloned().unwrap_or_default().with_invoker(invoker));
        let arguments = format!(
            "{}{}",
            ui::tilo_actions::ARGUMENTS_JSON_PREFIX,
            serde_json::Value::Object(arguments.clone())
        );
        let (id, mut answered) = self.deliver_numbered(
            &actor,
            resource.to_owned(),
            action.to_owned(),
            Some(arguments),
            context,
        );
        while allowing && answered.as_ref().is_some_and(asked) {
            if self.allow_asked() == 0 {
                break;
            }
            answered = self.answer_to(id);
        }
        match answered {
            Some(ui::tilo_actions::InvocationUpdate::Succeeded { output, .. }) => {
                self.show_write(&acting, resource, action, &output);
                Ok(output)
            }
            Some(ui::tilo_actions::InvocationUpdate::Failed { error, .. }) => Err(error.message),
            Some(other) => Err(format!("{other:?}")),
            None => Err(format!("the API answered nothing of `{action}`")),
        }
    }

    /// Show the characters `action`'s answer says it wrote where they landed, as the broker's
    /// step for an agent at work does: the write's colour on the new characters and the writer's
    /// caret at their end, under way.
    fn show_write(
        &mut self,
        acting: &ui::tilo_actions::Acting,
        resource: &str,
        action: &str,
        output: &ui::tilo_actions::ActionOutput,
    ) {
        let Some(mut wrote) = output.wrote() else {
            return;
        };
        // A window names an item's text by the resource it publishes it under
        // (`tl:app:document/item`); the anchor names the item's own id.
        if let ui::tilo_actions::InteractionAnchor::Text { ranges, .. } = &mut wrote {
            for range in ranges {
                if !range.block.is_empty() && resource.ends_with(&range.block) {
                    range.block.clone_from(&resource.to_owned());
                }
            }
        }
        let Window::Harness(window) = &mut self.window else {
            return;
        };
        let resources = window.resources();
        let descriptor = ui::tilo_actions::api::survey(&resources)
            .into_iter()
            .find(|descriptor| {
                descriptor.address.resource == resource && descriptor.address.action == action
            });
        let event = ui::tilo_actions::SemanticInteraction {
            version: ui::tilo_actions::INTERACTION_VERSION,
            invocation: ui::tilo_actions::InvocationId::new(),
            sequence: 1,
            actor: acting.clone(),
            phase: ui::tilo_actions::InteractionPhase::Applying,
            action: ui::tilo_actions::InteractionAction {
                id: action.to_owned(),
                label: descriptor.as_ref().map_or_else(
                    || action.to_owned(),
                    |descriptor| descriptor.action_label.clone(),
                ),
                app: None,
                step: None,
                creates: None,
                did: None,
            },
            resource: ui::tilo_actions::ActionResource {
                id: resource.to_owned(),
                kind: descriptor
                    .as_ref()
                    .map_or_else(String::new, |descriptor| descriptor.resource_kind.clone()),
                label: descriptor.map_or_else(String::new, |descriptor| descriptor.resource_label),
            },
            anchor: wrote,
            group: None,
        };
        let _ =
            window.update_presence(|presence| presence.apply_interaction(event).unwrap_or(false));
    }

    /// Deliver `action` of `resource` at the API the broker delivers to, run by `actor` within
    /// `context`, and let the host answer it: what the API last said of it.
    pub(crate) fn deliver(
        &mut self,
        actor: &ui::tilo_actions::Actor,
        resource: String,
        action: String,
        arguments: Option<String>,
        context: Option<ui::tilo_actions::ActionContext>,
    ) -> Option<ui::tilo_actions::InvocationUpdate> {
        self.deliver_numbered(actor, resource, action, arguments, context)
            .1
    }

    /// [`Self::deliver`], with the id it was delivered under.
    fn deliver_numbered(
        &mut self,
        actor: &ui::tilo_actions::Actor,
        resource: String,
        action: String,
        arguments: Option<String>,
        context: Option<ui::tilo_actions::ActionContext>,
    ) -> (u64, Option<ui::tilo_actions::InvocationUpdate>) {
        let id = self.queue_invocation(actor, resource, action, arguments, context);
        self.settle();
        (id, self.answer_to(id))
    }

    /// Deliver without settling so a test can observe each turn of a running job.
    fn queue_invocation(
        &mut self,
        actor: &ui::tilo_actions::Actor,
        resource: String,
        action: String,
        arguments: Option<String>,
        context: Option<ui::tilo_actions::ActionContext>,
    ) -> u64 {
        let id = self.invoked;
        self.invoked += 1;
        let invocation = ui::tilo_actions::InvocationId::new();
        if let Some(invoker) = context.as_ref().and_then(|context| context.invoker.clone()) {
            self.callers.insert(invocation, invoker);
        }
        self.inbox()
            .borrow_mut()
            .push_back(collaboration::CollabEvent::Invocation {
                role: None,
                id,
                invocation,
                resource,
                action,
                argument: arguments,
                actor: actor.clone(),
                context: context.map(Box::new),
            });
        id
    }

    /// What the API last said of the invocation delivered as `id`.
    fn answer_to(&self, id: u64) -> Option<ui::tilo_actions::InvocationUpdate> {
        self.sent
            .borrow()
            .iter()
            .rev()
            .find_map(|request| match request {
                CollabRequest::UpdateInvocation {
                    id: answered,
                    update,
                } if *answered == id => Some(update.clone()),
                _ => None,
            })
    }
}

/// Whether `update` says the invocation waits in an asked record for a person's yes.
fn asked(update: &ui::tilo_actions::InvocationUpdate) -> bool {
    matches!(
        update,
        ui::tilo_actions::InvocationUpdate::Progress { phase, .. }
            if phase == ui::tilo_actions::remote::asked::ASKED_PHASE
    )
}

impl Session {
    /// The centre of the open note's body.
    pub(crate) fn body(&mut self) -> (f64, f64) {
        self.field("body")
    }

    /// The key in the composed tree of the field that edits `field` of what the window shows: the
    /// title of the note it has open, its body, the title of the task.
    ///
    /// A field is known by what it edits, never by the words it shows when it is empty: those are
    /// the app's, in the reader's language.
    pub(crate) fn field_key(&mut self, field: &str) -> String {
        let field = self.field_id(field);
        let editing = |node: &tilo_app_window::UiNode| {
            node.binding
                .as_ref()
                .and_then(|binding| binding.field())
                .is_some_and(|(_, edited)| edited == field)
        };
        let view = self.hosted().view().expect("the window is connected");
        // A window whose page is another's after it opens the page in the level after its own;
        // one whose page is its own (a tree beside what it shows) draws it in its content.
        if let Some(detail) = view.detail_tree() {
            let key = find(&detail, &editing)
                .unwrap_or_else(|| panic!("the window edits no {field:?}"))
                .key
                .clone();
            return format!("{}{}", tilo_app_window::shell::DETAIL, key);
        }
        let root = view.root_tree().expect("the window's view");
        let mut page = Vec::new();
        content_nodes(&root, &mut page);
        // A window with no shell of its own draws its page in the tree itself.
        let page = if page.is_empty() { vec![&root] } else { page };
        page.iter()
            .find_map(|node| find(node, &editing))
            .unwrap_or_else(|| panic!("the window edits no {field:?}"))
            .key
            .clone()
    }

    /// The centre of the field that edits `field` (`title`, `body`) of what the window shows.
    pub(crate) fn field(&mut self, field: &str) -> (f64, f64) {
        let editing = self.field_id(field);
        let doing = self
            .controls()
            .into_iter()
            .find(|control| {
                control
                    .doing
                    .as_deref()
                    .and_then(ui::tilo_actions::ActionAddress::parse)
                    .is_some_and(|doing| doing.action == editing)
            })
            .unwrap_or_else(|| panic!("no field edits {field}: {:?}", self.controls()));
        (doing.at.0 + doing.at.2 / 2.0, doing.at.1 + doing.at.3 / 2.0)
    }

    /// What the field that edits `field` of what the window shows holds.
    pub(crate) fn field_value(&mut self, field: &str) -> Option<tilo_app_window::Value> {
        let id = self.field_key(field);
        self.hosted().view()?.bound_value(&id)
    }

    /// The centre of the control that does `identity`: the action the app publishes, on the kind
    /// of record it acts on. Where it is the window's business — its bar or an empty state's call
    /// to action while it lists nothing, its columns' header once it does — and so is what the
    /// person's language calls it.
    pub(crate) fn control(&mut self, identity: &(String, String)) -> (f64, f64) {
        let (kind, action) = identity;
        // The addresses the instance publishes the action under on documents of the kind: what an
        // agent reads, and what the control says it does.
        let published: Vec<String> = self
            .instance()
            .published()
            .iter()
            .filter(|descriptor| {
                descriptor.resource_kind == *kind && descriptor.address.action == *action
            })
            .map(|descriptor| descriptor.address.encode())
            .collect();
        let control = self
            .controls()
            .into_iter()
            .find(|control| {
                control
                    .doing
                    .as_ref()
                    .is_some_and(|doing| published.contains(doing))
            })
            .unwrap_or_else(|| {
                panic!(
                    "no control does {action} on {kind}: {:?}",
                    self.controls()
                        .into_iter()
                        .map(|control| (control.doing, control.name))
                        .collect::<Vec<_>>()
                )
            });
        (
            control.at.0 + control.at.2 / 2.0,
            control.at.1 + control.at.3 / 2.0,
        )
    }

    /// The centre of the first control whose words start with `prefix`, where the window shows
    /// the words itself: a field's placeholder, a row's title.
    pub(crate) fn named(&mut self, prefix: &str) -> (f64, f64) {
        let control = self
            .controls()
            .into_iter()
            .find(|control| control.name.starts_with(prefix))
            .unwrap_or_else(|| {
                let named = self
                    .controls()
                    .into_iter()
                    .map(|control| control.name)
                    .collect::<Vec<_>>();
                panic!("no control named {prefix:?}: {named:?}")
            });
        (
            control.at.0 + control.at.2 / 2.0,
            control.at.1 + control.at.3 / 2.0,
        )
    }

    /// The kind the app publishes its documents of `ty` (`Notebook`) under, as the app names it.
    pub(crate) fn kind(&self, ty: &str) -> String {
        format!("tl.{}.{ty}", self.app)
    }

    /// The app's action `action`, as it publishes it (`new_note`), on documents of `ty`: the document
    /// kind and the action, which [`Self::control`] finds the control of by the address the
    /// instance publishes for it.
    pub(crate) fn doing(&self, ty: &str, action: &str) -> (String, String) {
        let bundle = package(package_of(&self.app));
        assert!(
            bundle
                .meta
                .actions
                .iter()
                .any(|declared| declared.name == action),
            "{} declares no action {action}",
            self.app
        );
        (self.kind(ty), action.to_owned())
    }

    /// The address the window's instance publishes for the app's action `action` on documents of
    /// `ty`, as the broker was handed it: what an agent reading the workspace's actions finds.
    pub(crate) fn identity_doing(&self, ty: &str, action: &str) -> String {
        self.published_doing(&self.kind(ty), action)
    }

    /// The address the window's instance publishes for the action `action` on a resource of the
    /// kind `kind`.
    pub(crate) fn published_doing(&self, kind: &str, action: &str) -> String {
        let published = self.instance().published();
        published
            .iter()
            .find(|descriptor| {
                descriptor.resource_kind == kind && descriptor.address.action == action
            })
            .unwrap_or_else(|| {
                panic!(
                    "{} publishes no {action} on a {kind}: {:?}",
                    self.app,
                    published
                        .iter()
                        .map(|descriptor| (&descriptor.resource_kind, descriptor.address.encode()))
                        .collect::<Vec<_>>()
                )
            })
            .address
            .encode()
    }

    /// The id the app gives the field `field`, as it is declared (`title`): what the control that
    /// edits it is known by, in the type that declares it.
    pub(crate) fn field_id(&self, field: &str) -> String {
        let bundle = package(package_of(&self.app));
        let Some(declared) = bundle
            .meta
            .types
            .iter()
            .flat_map(|declared| &declared.fields)
            .find(|declared| declared.name == field)
        else {
            panic!("{} declares no field {field}", self.app);
        };
        declared.id.clone()
    }

    /// Every control the window shows, as its accessibility tree publishes it: what it does,
    /// what it is called, and where it stands.
    pub(crate) fn controls(&mut self) -> Vec<ShownControl> {
        match &mut self.window {
            Window::Harness(harness) => harness
                .a11y_nodes()
                .into_iter()
                .filter_map(|(_, node)| {
                    let at = node.bounds()?;
                    Some(ShownControl {
                        doing: node.author_id().map(str::to_owned),
                        name: node.label().unwrap_or_default().to_owned(),
                        at: (at.x0, at.y0, at.x1 - at.x0, at.y1 - at.y0),
                    })
                })
                .collect(),
            Window::Live(app) => app
                .window_controls()
                .into_iter()
                .map(|control| ShownControl {
                    doing: control.identity,
                    name: control.name,
                    // A paper page can extend past the bottom of its viewport. Aim a
                    // press at the part the person sees, as the shell does.
                    at: control.shown.unwrap_or(control.rect),
                })
                .collect(),
        }
    }
}

/// One control of a window as its accessibility tree publishes it.
#[derive(Debug)]
pub(super) struct ShownControl {
    /// What it does: the identity of the app action it runs, or of the field it edits. `None` for
    /// a control that runs none.
    doing: Option<String>,
    /// What the person's language calls it.
    pub(super) name: String,
    /// Where it stands: its left and top edge, its width and its height.
    at: (f64, f64, f64, f64),
}

impl Session {
    /// Invoke what `identity` says a window's control does, at the action API the broker delivers
    /// to: the kind of resource the action acts on and the id the app declares it by, which is what
    /// the window publishes of the control ([`Session::controls`]).
    pub(crate) fn invoke_doing(
        &mut self,
        identity: &str,
        arguments: &serde_json::Value,
    ) -> ui::tilo_actions::InvocationUpdate {
        self.invoke_as(
            &ui::tilo_actions::MemberId::person("ada").into(),
            identity,
            arguments,
        )
    }

    /// [`Self::invoke_doing`] as `actor` runs it: what another person's press or an agent's call
    /// writes in the workspace, which the window's own person has not seen.
    pub(crate) fn invoke_as(
        &mut self,
        actor: &ui::tilo_actions::Actor,
        identity: &str,
        arguments: &serde_json::Value,
    ) -> ui::tilo_actions::InvocationUpdate {
        let doing = ui::tilo_actions::ActionAddress::parse(identity)
            .unwrap_or_else(|| panic!("{identity} names a resource and an action"));
        let arguments = format!("{}{arguments}", ui::tilo_actions::ARGUMENTS_JSON_PREFIX);
        self.deliver(actor, doing.resource, doing.action, Some(arguments), None)
            .unwrap_or_else(|| panic!("the action API answered nothing of {identity}"))
    }

    /// What the window's control called `name` says it does: the identity every caller names it
    /// by, read off the control the person sees, as a tool or an agent reads it.
    pub(crate) fn identity_named(&mut self, name: &str) -> String {
        self.controls()
            .into_iter()
            .find(|control| control.name == name)
            .unwrap_or_else(|| {
                panic!(
                    "the window shows no control called {name:?}: {:?}",
                    self.controls()
                        .into_iter()
                        .map(|control| (control.name, control.doing))
                        .collect::<Vec<_>>()
                )
            })
            .doing
            .unwrap_or_else(|| panic!("the control called {name:?} says nothing of what it does"))
    }

    pub(crate) fn invoke_doing_ok(&mut self, identity: &str, arguments: &serde_json::Value) {
        let answered = self.invoke_doing(identity, arguments);
        assert_succeeded(&answered, identity);
    }

    pub(crate) fn invoke_as_ok(
        &mut self,
        actor: &ui::tilo_actions::Actor,
        identity: &str,
        arguments: &serde_json::Value,
    ) {
        let answered = self.invoke_as(actor, identity, arguments);
        assert_succeeded(&answered, identity);
    }

    /// Deliver a host message to the window (harness or live).
    pub(crate) fn deliver_host_message(
        &mut self,
        message: ui::floating_surface::FloatingSurfaceHostMessage,
    ) {
        match &mut self.window {
            Window::Harness(window) => window.app_mut().test_deliver_host_message(message),
            Window::Live(app) => app.test_deliver_host_message(message),
        }
    }

    /// Press a button from the shell over the host connection.
    pub(crate) fn press_from_the_shell(&mut self, name: &str) {
        self.press_from_the_shell_role(name, ui::accesskit::Role::Button);
    }

    /// Press a control of `role` from the shell over the host connection.
    pub(crate) fn press_from_the_shell_role(&mut self, name: &str, role: ui::accesskit::Role) {
        self.deliver_host_message(
            ui::floating_surface::FloatingSurfaceHostMessage::PressTarget {
                name: name.to_owned(),
                role: format!("{role:?}"),
                identity: None,
                action: ui::window_targets::TargetAction::Activate,
                after_input: None,
                press: Some(1),
            },
        );
    }

    /// Every trimmed accessibility label currently shown in the window.
    pub(crate) fn a11y_labels(&mut self) -> Vec<String> {
        self.window
            .a11y()
            .into_iter()
            .filter_map(|(_, node)| node.label().map(|label| label.trim().to_owned()))
            .collect()
    }

    /// Whether any accessibility label in the window trims to `text`.
    pub(crate) fn says(&mut self, text: &str) -> bool {
        self.window
            .a11y()
            .into_iter()
            .any(|(_, node)| node.label().is_some_and(|label| label.trim() == text))
    }

    /// Texts shown in the detail tree beside the list, panicking if no detail is open.
    pub(crate) fn detail_texts(&mut self) -> Vec<String> {
        let tree = self
            .hosted()
            .view()
            .expect("the window is connected")
            .detail_tree()
            .expect("a detail view is open");
        let mut out = Vec::new();
        texts(&tree, &mut out);
        out
    }

    /// Undo `steps` steps on the package record for `app` and settle.
    pub(crate) fn undo_steps(&mut self, app: &str, steps: i64) {
        let record = tilolang_tilo::naming::package_resource_id(app);
        self.invoke(
            None,
            None,
            &record,
            "undo",
            &json_map(serde_json::json!({ "steps": steps })),
        )
        .expect("undo runs");
        self.settle();
    }
}

fn json_map(value: serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
    match value {
        serde_json::Value::Object(map) => map,
        other => panic!("expected JSON object for arguments, got {other:?}"),
    }
}

fn assert_succeeded(update: &ui::tilo_actions::InvocationUpdate, context: &str) {
    assert!(
        matches!(update, ui::tilo_actions::InvocationUpdate::Succeeded { .. }),
        "{context}: {update:?}"
    );
}

/// One window's end of a followed platform resource: each reading once.
struct FollowedReading(std::sync::Arc<std::sync::Mutex<Option<String>>>);

impl tilolang_tilo::platform_apps::Reading for FollowedReading {
    fn latest(&self) -> Option<tilolang_tilo::platform_apps::Seen> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
            .map(tilolang_tilo::platform_apps::Seen::Reading)
    }
}

/// Shared stub for the session's tools service over a Unix socket pair.
struct ToolsStub {
    asked: std::sync::Arc<std::sync::Mutex<Vec<runtime_interface::tools::ToolIntent>>>,
}

impl ToolsStub {
    fn serving_with(
        mut respond: impl FnMut(
            &runtime_interface::tools::ToolIntent,
        ) -> runtime_interface::tools::ToolReply
        + Send
        + 'static,
    ) -> (std::sync::Arc<runtime_interface::tools::Service>, Self) {
        let asked: std::sync::Arc<std::sync::Mutex<Vec<runtime_interface::tools::ToolIntent>>> =
            std::sync::Arc::default();
        let kept = std::sync::Arc::clone(&asked);
        let (ours, theirs) = std::os::unix::net::UnixStream::pair().expect("the tools connection");
        std::thread::spawn(move || {
            use std::io::{BufRead as _, BufReader, Write as _};
            let Ok(mut writing) = ours.try_clone() else {
                return;
            };
            for line in BufReader::new(ours).lines() {
                let Ok(line) = line else { return };
                let Ok(request) =
                    serde_json::from_str::<runtime_interface::tools::ToolRequest>(&line)
                else {
                    return;
                };
                let intent = request.intent;
                kept.lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(intent.clone());
                let reply = respond(&intent);
                let Ok(mut encoded) = serde_json::to_vec(&reply) else {
                    return;
                };
                encoded.push(b'\n');
                if writing.write_all(&encoded).is_err() {
                    return;
                }
            }
        });
        let service =
            runtime_interface::tools::Service::connect(theirs, "the window's workspace".to_owned());
        (std::sync::Arc::new(service), Self { asked })
    }

    fn serving_answers(
        answers: Vec<runtime_interface::tools::ToolReply>,
    ) -> (std::sync::Arc<runtime_interface::tools::Service>, Self) {
        let mut queue: Vec<_> = answers.into_iter().rev().collect();
        Self::serving_with(move |_| {
            queue
                .pop()
                .unwrap_or_else(|| runtime_interface::tools::ToolReply {
                    accepted: false,
                    message: "the test service has no more answers".to_owned(),
                    ..runtime_interface::tools::ToolReply::default()
                })
        })
    }

    fn asked(&self) -> Vec<runtime_interface::tools::ToolIntent> {
        self.asked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}
