//! What a person does in a window, in any order, against an app that answers when it likes:
//! letters, Enter, Tab, a click's press and release, a key held down that repeats, the wheel, the
//! window bar, the window's own search, a dialog that holds the keyboard (whose OK runs a press or
//! starts a call), the app's answer or its silence, a frame drawn, a call that runs and time going
//! by, the window woken only when it asked to be. After every step the window has kept what it
//! promises: no press runs twice, a release goes with its press and nothing presses after it,
//! input reaches the app in the order it was made, only what waited for the app is kept for what
//! the app shows, nothing waits for something that is over, nothing of the app's goes into the
//! window's search, and what the person did only ever waits up to the ceiling that lets it go
//! with a notice; at the end, the app has heard everything.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use super::*;
use tilo_process_services::time::{Duration, now};
use tilo_ui_base::interaction::HELD_INPUT_CEILING;
use winit::event::{ElementState, Modifiers};
use winit::keyboard::{Key, NamedKey};

struct Window;
impl AppSurface for Window {
    fn scale_factor(&self) -> f64 {
        1.0
    }
    fn inner_size(&self) -> winit::dpi::PhysicalSize<u32> {
        winit::dpi::PhysicalSize::new(400, 200)
    }
    fn request_redraw(&self) {}
    fn set_cursor(&self, _cursor: winit::window::CursorIcon) {}
}

/// What reached the app, in the order it did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Heard {
    /// A letter, by the step that typed it, and whether it waited for what the app was about to
    /// show ([`tilo_ui_base::interaction::input_waited`]).
    Letter(usize, bool),
    Enter,
    Down,
    Up,
    Scroll,
    /// A key held down: its press, a repeat it makes while held, its release.
    Key,
    Repeat,
    KeyUp,
}

/// The app behind the window, as the window sees it: what it heard, whether it owes an answer,
/// and what broke a promise as it heard it.
#[derive(Default)]
struct World {
    /// A press was sent the app has not answered. Nothing bounds how long it may answer: what
    /// waits for it waits until it does, or the window lets it go at the ceiling.
    out: bool,
    /// The dialog's OK was pressed: it runs on the next frame, as a control invocation does.
    owes: bool,
    /// Which dialog the owed press was made in, by how many dialogs had opened by then.
    owes_in: u32,
    /// How many dialogs have opened.
    dialogs: u32,
    /// A press the app has not answered was made in the dialog that holds the keyboard.
    dialog_press_out: bool,
    trap: bool,
    /// A call the dialog's OK started, in the dialog it was made in: Enter in that dialog waits
    /// for it, however long it runs.
    dialog_call: Option<u32>,
    down: bool,
    key_down: bool,
    heard: Vec<Heard>,
    broken: Vec<String>,
}

impl World {
    fn awaits_answer(&self) -> bool {
        self.out
    }

    /// Whether the app's answer is the dialog's own: keys in the dialog wait for it, while a
    /// press made outside the dialog does not hold them.
    fn keeps(&self) -> bool {
        (self.dialog_press_out || !self.trap) && self.out
    }

    fn press(&mut self) {
        let dialog = self.dialogs;
        self.press_in(dialog);
    }

    /// A press made in the dialog `dialog` opened as (or outside any, if none holds the keyboard
    /// now): it is the shown dialog's only if that dialog still holds the keyboard.
    fn press_in(&mut self, dialog: u32) {
        self.out = true;
        if self.trap && dialog == self.dialogs {
            self.dialog_press_out = true;
        }
    }
}

struct App1(Rc<RefCell<World>>);

impl crate::widget::AwaitsContent for App1 {
    fn awaits_content(&self) -> bool {
        false
    }
    fn awaits_answer(&self) -> bool {
        self.0.borrow().awaits_answer()
    }
}

impl tilo_ui_base::widget::controls::ActionControls for App1 {
    fn has_pending_control_invocation(&self) -> bool {
        self.0.borrow().owes
    }
    fn has_pending_pressed_control_invocation(&self) -> bool {
        self.0.borrow().owes
    }
}

impl Widget for App1 {
    crate::testing::inert_widget_methods!(leaf_layout);
    tilo_ui_base::provides!(
        dyn crate::widget::AwaitsContent,
        dyn tilo_ui_base::widget::controls::ActionControls
    );
    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        let mut world = self.0.borrow_mut();
        let heard = match event {
            WindowEvent::KeyboardInput { event: key, .. } if key.state == ElementState::Pressed => {
                match &key.logical_key {
                    Key::Character(text) => {
                        let Ok(step) = text.parse::<usize>() else {
                            world.broken.push(format!("{text:?} names no step"));
                            return;
                        };
                        Heard::Letter(step, tilo_ui_base::interaction::input_waited())
                    }
                    Key::Named(NamedKey::Enter) => {
                        let outside = world.trap && !world.dialog_press_out;
                        let call_runs = world.trap && world.dialog_call == Some(world.dialogs);
                        if world.owes || (world.awaits_answer() && !outside) || call_runs {
                            let said = format!(
                                "Enter pressed again while its press is out (owes {} out {} trap {} dialog press out {}, heard {:?})",
                                world.owes,
                                world.out,
                                world.trap,
                                world.dialog_press_out,
                                world.heard
                            );
                            world.broken.push(said);
                        }
                        if world.trap {
                            world.owes = true;
                            world.owes_in = world.dialogs;
                        } else {
                            world.press();
                        }
                        Heard::Enter
                    }
                    Key::Named(NamedKey::ArrowDown) if key.repeat => {
                        if !world.key_down {
                            world
                                .broken
                                .push("a repeat came with the key let go".to_owned());
                        }
                        Heard::Repeat
                    }
                    Key::Named(NamedKey::ArrowDown) => {
                        if world.key_down {
                            world
                                .broken
                                .push("the key pressed while already down".to_owned());
                        }
                        world.key_down = true;
                        Heard::Key
                    }
                    _ => return,
                }
            }
            WindowEvent::KeyboardInput { event: key, .. }
                if key.logical_key == Key::Named(NamedKey::ArrowDown) =>
            {
                if !world.key_down {
                    world
                        .broken
                        .push("the key let go with nothing pressed".to_owned());
                }
                world.key_down = false;
                Heard::KeyUp
            }
            WindowEvent::MouseInput {
                state,
                button: winit::event::MouseButton::Left,
                ..
            } => match state {
                ElementState::Pressed => {
                    if world.down {
                        world.broken.push("pressed while already down".to_owned());
                    }
                    world.down = true;
                    world.press();
                    Heard::Down
                }
                ElementState::Released => {
                    if !world.down {
                        world
                            .broken
                            .push("released with nothing pressed".to_owned());
                    }
                    world.down = false;
                    Heard::Up
                }
            },
            WindowEvent::MouseWheel { .. } => Heard::Scroll,
            _ => return,
        };
        world.heard.push(heard);
        *ctx.handled = true;
    }
    fn keeps_input(&mut self, _event: &WindowEvent, _modifiers: Modifiers) -> bool {
        self.0.borrow().keeps()
    }
    /// The dialog is the app's own: whatever the window works out from its tree, it holds the
    /// keyboard while it is shown.
    fn traps_focus(&self) -> bool {
        self.0.borrow().trap
    }
    fn name(&self) -> &'static str {
        "app"
    }
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Letter,
    Enter,
    Tab,
    Down,
    Up,
    Scroll,
    Key,
    Repeat,
    KeyUp,
    /// Something done in the window's bar, which the shell sent after the input it sends next,
    /// or (`false`) after input the window handled already.
    Bar(bool),
    /// The person opens the window's search from its bar (it opens once what they did there
    /// runs), or closes it.
    #[cfg(feature = "model")]
    Search,
    Trap,
    Answer,
    Dirty,
    Frame,
    Advance(u64),
    CallStart,
    CallEnd,
    /// The app's connection ended: what it owed ends now, never at the ceiling.
    Drop,
    /// The app's instance stopped: the same end, as a crash the person sees.
    Crash,
}

/// What a heard event is, for the step that made it: one of each kind pairs in order.
fn kind(heard: &Heard) -> &'static str {
    match heard {
        Heard::Letter(..) => "letter",
        Heard::Enter => "enter",
        Heard::Down => "down",
        Heard::Up => "up",
        Heard::Scroll => "scroll",
        Heard::Key => "key",
        Heard::Repeat => "repeat",
        Heard::KeyUp => "key up",
    }
}

/// One person's run: the window, the app, and what the person did, by step.
struct Run {
    app: App,
    world: Rc<RefCell<World>>,
    clock: tilo_process_services::time::testing::MonotonicHold,
    /// What the person made that reaches the app, in order: (what, the step that made it).
    made: Vec<(Heard, usize)>,
    /// The letters not heard yet, and those that waited for an answer at some step.
    unheard: Vec<usize>,
    waited: HashSet<usize>,
    pressed: bool,
    key_down: bool,
    searching: bool,
    serial: u32,
    /// What the person did in the bar that hands the app something, by the serial of the input it
    /// came after, not run yet: the window's own chrome runs ahead and leaves nothing waiting.
    bar: Vec<u32>,
    /// The calls the window started, with the dialog whose OK started them, when one did.
    calls: Vec<(tilo_actions::InvocationId, Option<u32>)>,
    /// The notice last read, and whether anything the person did was let go (the ceiling, the
    /// app ending) instead of handed on.
    last_notice: Option<String>,
    let_go: bool,
}

impl Run {
    fn new() -> Self {
        // A notice a seed before left is no this seed's: each run starts with none.
        crate::window_toolbar::notify(None);
        let clock = tilo_process_services::time::testing::MonotonicHold::hold(now());
        let world = Rc::new(RefCell::new(World::default()));
        let mut app =
            App::new_with_controlled_inputs(crate::State::new(), Box::new(App1(Rc::clone(&world))));
        app.window.title = Some("app".to_owned());
        let mut scene = vello::Scene::new();
        app.surface_frame(&Window, &mut scene);
        drop(crate::window_toolbar::take_events());
        Self {
            app,
            world,
            clock,
            made: Vec::new(),
            unheard: Vec::new(),
            waited: HashSet::new(),
            pressed: false,
            key_down: false,
            searching: false,
            serial: 0,
            bar: Vec::new(),
            calls: Vec::new(),
            last_notice: None,
            let_go: false,
        }
    }

    /// The person's `events`, the input the shell sends with the next serial.
    fn input(&mut self, events: Vec<WindowEvent>) {
        self.serial += 1;
        for event in events {
            self.app.surface_input(&Window, event, false);
        }
        self.app.input_handled(self.serial);
    }

    /// A frame: what a press queued runs (in every other dialog, the OK starts a call of the
    /// window's, else it is a press of the app's), the tree is laid out, and what waits is handed
    /// on.
    fn frame(&mut self) {
        let mut world = self.world.borrow_mut();
        let call = if std::mem::take(&mut world.owes) {
            let dialog = world.owes_in;
            if dialog.is_multiple_of(2) {
                world.dialog_call = Some(dialog);
                Some(dialog)
            } else {
                world.press_in(dialog);
                None
            }
        } else {
            None
        };
        drop(world);
        if call.is_some() {
            self.begin_call(call);
        }
        self.app.layout.structure_dirty = false;
        let _ = self.app.release_held_input(&Window);
    }

    /// A call of the window's begins: one the dialog `dialog`'s OK started, or one of its own.
    fn begin_call(&mut self, dialog: Option<u32>) {
        let id = tilo_actions::InvocationId::new();
        self.app.actions.local_invocations.insert(
            id,
            crate::app::runtime::LocalInvocation {
                address: tilo_actions::ActionAddress::new("bound:probe", "runs-on"),
                kind: tilo_actions::OperationKind::Effect,
                // The person's press made it.
                press: Some(1),
            },
        );
        self.calls.push((id, dialog));
    }

    /// Whether the window would be woken now with nothing else happening: the one deadline it
    /// asks for, the ceiling past which what still waits is let go.
    fn wakes(&self) -> bool {
        self.app
            .held_input_deadline()
            .is_some_and(|due| due <= now())
    }

    /// Whether the app owes anything now: an answer to a press, the dialog's OK, or a call.
    fn awaits(&self) -> bool {
        let world = self.world.borrow();
        world.awaits_answer()
            || world.owes
            || world.dialog_call.is_some()
            || !self.calls.is_empty()
            || self.searching
            || self.app.layout.structure_dirty
    }

    fn key(&mut self, state: ElementState, repeat: bool) {
        let text = None;
        let key = Key::Named(NamedKey::ArrowDown);
        self.input(vec![tilo_ui_base::synthetic_input::keyboard_input(
            winit::event::KeyEvent::synthetic(
                winit::event::RawKeyEvent {
                    physical_key: winit::keyboard::PhysicalKey::Code(
                        winit::keyboard::KeyCode::ArrowDown,
                    ),
                    state,
                },
                key.clone(),
                text.clone(),
                winit::keyboard::KeyLocation::Standard,
                repeat,
                text,
                key,
            ),
        )]);
    }

    fn step(&mut self, at: usize, step: Step) {
        let mut woke = false;
        match step {
            Step::Letter => {
                self.made.push((Heard::Letter(at, false), at));
                self.unheard.push(at);
                // A letter made while the window owes something, or behind input it holds,
                // waits: it is kept for what the app shows.
                if self.awaits() || !self.app.input.held.is_empty() {
                    self.waited.insert(at);
                }
                let key = Key::Character(at.to_string().into());
                self.input(vec![
                    tilo_ui_base::synthetic_input::key_input(&key, ElementState::Pressed),
                    tilo_ui_base::synthetic_input::key_input(&key, ElementState::Released),
                ]);
            }
            Step::Enter => {
                self.made.push((Heard::Enter, at));
                let key = Key::Named(NamedKey::Enter);
                self.input(vec![
                    tilo_ui_base::synthetic_input::key_input(&key, ElementState::Pressed),
                    tilo_ui_base::synthetic_input::key_input(&key, ElementState::Released),
                ]);
            }
            // The host owns Tab (the focus ring), not the app: the person presses it, and
            // what waits goes on when the window can take it, without the app being counted.
            Step::Tab => {
                let key = Key::Named(NamedKey::Tab);
                self.input(vec![
                    tilo_ui_base::synthetic_input::key_input(&key, ElementState::Pressed),
                    tilo_ui_base::synthetic_input::key_input(&key, ElementState::Released),
                ]);
            }
            Step::Down => {
                self.made.push((Heard::Down, at));
                self.pressed = true;
                let y = 10.0 + (at % 15) as f64 * 10.0;
                self.input(vec![
                    tilo_ui_base::synthetic_input::cursor_moved(20.0, y),
                    tilo_ui_base::synthetic_input::mouse_press(),
                ]);
            }
            Step::Up => {
                self.made.push((Heard::Up, at));
                self.pressed = false;
                self.input(vec![tilo_ui_base::synthetic_input::mouse_release()]);
            }
            Step::Scroll => {
                self.made.push((Heard::Scroll, at));
                self.input(vec![WindowEvent::MouseWheel {
                    device_id: winit::event::DeviceId::dummy(),
                    delta: winit::event::MouseScrollDelta::LineDelta(0.0, -1.0),
                    phase: winit::event::TouchPhase::Moved,
                }]);
            }
            Step::Key => {
                self.made.push((Heard::Key, at));
                self.key_down = true;
                self.key(ElementState::Pressed, false);
            }
            Step::Repeat => self.key(ElementState::Pressed, true),
            Step::KeyUp => {
                self.made.push((Heard::KeyUp, at));
                self.key_down = false;
                self.key(ElementState::Released, false);
            }
            Step::Bar(next) => {
                let after = if next { self.serial + 1 } else { self.serial };
                self.bar.push(after);
                // Before any input, the shell names none.
                self.app.receive_bar_event(
                    crate::window_toolbar::ToolbarEvent::Back,
                    Some(after).filter(|after| *after > 0),
                );
            }
            #[cfg(feature = "model")]
            Step::Search => {
                self.searching = !self.searching;
                if self.searching {
                    self.app.receive_bar_event(
                        crate::window_toolbar::ToolbarEvent::Search {
                            query: String::new(),
                        },
                        Some(self.serial).filter(|serial| *serial > 0),
                    );
                } else {
                    self.app
                        .receive_bar_event(crate::window_toolbar::ToolbarEvent::SearchClose, None);
                    // The frame that lays out the window again finds the dialog under the search
                    // holding the keyboard, or none.
                    self.app.accessibility.focus_trap_active = self.world.borrow().trap;
                }
            }
            Step::Trap => {
                let trap = !self.world.borrow().trap;
                let mut world = self.world.borrow_mut();
                world.trap = trap;
                if trap {
                    world.dialogs += 1;
                } else {
                    // The dialog is gone: a press made in it is one made outside any shown now.
                    world.dialog_press_out = false;
                }
                drop(world);
                self.app.accessibility.focus_trap_active = trap;
            }
            Step::Answer => {
                let mut world = self.world.borrow_mut();
                world.out = false;
                world.dialog_press_out = false;
                drop(world);
                self.frame();
            }
            Step::Dirty => self.app.layout.structure_dirty = true,
            Step::Frame => self.frame(),
            Step::Advance(ms) => {
                self.clock.advance(Duration::from_millis(ms));
                if !self.world.borrow().awaits_answer() {
                    self.world.borrow_mut().dialog_press_out = false;
                }
                // Only what the window asked to be woken at wakes it.
                if self.wakes() {
                    woke = true;
                    self.frame();
                }
            }
            Step::CallStart => {
                self.begin_call(None);
                // A call begins on a frame.
                self.frame();
            }
            Step::CallEnd => {
                if !self.calls.is_empty() {
                    let (id, dialog) = self.calls.remove(0);
                    self.app.actions.local_invocations.remove(&id);
                    let mut world = self.world.borrow_mut();
                    if dialog.is_some() && world.dialog_call == dialog {
                        world.dialog_call = None;
                    }
                }
            }
            Step::Drop | Step::Crash => {
                // The app's connection or instance went: what it owed never answers, and the
                // window ends it now rather than holding the person's input until the ceiling.
                let mut world = self.world.borrow_mut();
                world.out = false;
                world.owes = false;
                world.dialog_call = None;
                drop(world);
                for (id, _) in std::mem::take(&mut self.calls) {
                    self.app.actions.local_invocations.remove(&id);
                }
                // What the bar would have handed the app has nobody to take it now.
                self.bar.clear();
                self.app.end_unanswered_work();
                self.frame();
            }
        }
        let heard = self.world.borrow().heard.clone();
        for letter in heard.iter().filter_map(|heard| match heard {
            Heard::Letter(made, _) => Some(*made),
            _ => None,
        }) {
            self.unheard.retain(|unheard| *unheard != letter);
        }
        self.check(step, woke);
    }

    fn check(&mut self, step: Step, woke: bool) {
        // What the person did in the bar ran. What it asked of the app does not run ahead of the
        // typing made before it: by the time it runs, every letter typed before it reached the
        // app. And the app reacts to it as a press it must answer.
        let ran_events = crate::window_toolbar::take_events();
        let app_bar = ran_events.iter().any(|event| {
            matches!(
                event,
                crate::window_toolbar::ToolbarEvent::Back
                    | crate::window_toolbar::ToolbarEvent::Forward
                    | crate::window_toolbar::ToolbarEvent::ToggleSidebar
            )
        });
        let world = self.world.borrow();
        assert!(world.broken.is_empty(), "{:?}", world.broken);
        assert!(
            !world.down || self.pressed,
            "the button is down in the app after the person let it go"
        );
        assert!(
            !world.key_down || self.key_down,
            "the key is down in the app after the person let it go ({step:?}): heard {:?}",
            world.heard
        );
        // A letter the app heard and that was kept for what the window was about to show is a
        // letter that waited: what never waited is never typed as one that did.
        for heard in &world.heard {
            if let Heard::Letter(at, waited) = heard {
                assert!(
                    !waited || self.waited.contains(at),
                    "letter {at} is kept for what the app shows, though it never waited for it"
                );
            }
        }
        drop(world);
        if app_bar {
            // The app acts on what the bar asked of it: a press it has not answered, which the
            // person's next input waits for.
            self.world.borrow_mut().out = true;
        }
        // What the window let go instead of handing on (the ceiling, the app ending) is said in a
        // notice, and nothing waits after it.
        let notice = crate::window_toolbar::notice().map(|notice| notice.text);
        if notice != self.last_notice {
            let let_go = notice
                .as_deref()
                .is_some_and(|said| said.contains("didn't reach") || said.contains("ended"));
            self.last_notice = notice;
            if let_go {
                self.let_go = true;
                // What the bar would have handed the app never ran, and the letters the window
                // let go never reach it: the window said so.
                self.bar.clear();
                self.unheard.clear();
                // What was made and never reached the app was let go: what is heard after it
                // pairs with what was made after it, never with a step the window dropped.
                let heard_counts = self.world.borrow().heard.iter().fold(
                    std::collections::HashMap::<&'static str, usize>::new(),
                    |mut counts, heard| {
                        *counts.entry(kind(heard)).or_default() += 1;
                        counts
                    },
                );
                let mut of_kind = std::collections::HashMap::<&'static str, usize>::new();
                self.made.retain(|(made, _)| {
                    let nth = of_kind.entry(kind(made)).or_default();
                    *nth += 1;
                    heard_counts
                        .get(kind(made))
                        .is_none_or(|heard| *nth <= *heard)
                });
                assert!(
                    !self.app.input.held.holds_more_than_bar_events(),
                    "input waits after the window let it go ({step:?})"
                );
            }
        }
        // The bar waits for the input the shell sent before it, which a frame hands on, and for
        // what was done in the bar before it: nothing of the app's. What ran is taken from what
        // waits, whichever event of the bar it was.
        for event in &ran_events {
            // The window's own search runs without handing the app anything; what it hands the
            // app is the next event the app hears.
            if !matches!(event, crate::window_toolbar::ToolbarEvent::Search { .. })
                && !self.bar.is_empty()
            {
                self.bar.remove(0);
            }
        }
        let framed = matches!(step, Step::Frame | Step::Answer | Step::CallStart);
        let handled = self.serial;
        // The bar waits for the input the shell sent before it: while the app still owes an
        // answer to what came before, what the bar asks of it waits behind it, by the same rule
        // that holds the person's own input.
        assert!(
            !framed || self.awaits() || self.bar.first().is_none_or(|after| *after > handled),
            "what was done in the bar after input the window read waits ({step:?}): bar {:?}, handled {handled}, ran {ran_events:?}",
            self.bar
        );
        // Once a frame looked: nothing waits for what is over, and what does wait has the
        // ceiling to end it.
        if woke || matches!(step, Step::Frame | Step::Answer) {
            let waits = self.app.input.held.holds_more_than_bar_events();
            if !self.awaits() {
                assert!(
                    !waits,
                    "input waits though nothing it waits for is due ({step:?})"
                );
            }
            if waits {
                assert!(
                    self.app.held_input_deadline().is_some(),
                    "input waits with no ceiling to let it go ({step:?})"
                );
            }
            // What the window let go stays gone, checked where the notice was said; what the
            // person does after it is theirs to have waited again.
        }
    }

    /// The person lets go of what they hold and closes the search, the app answers, its calls
    /// end, and time passes: everything the person made for the app has reached it.
    fn finish(&mut self, at: usize) {
        let mut ending = Vec::new();
        #[cfg(feature = "model")]
        if self.searching {
            ending.extend([Step::Frame, Step::Search]);
        }
        if self.pressed {
            ending.push(Step::Up);
        }
        if self.key_down {
            ending.push(Step::KeyUp);
        }
        let mut at = at;
        for step in ending {
            self.step(at, step);
            at += 1;
        }
        // What waited goes on, each Enter perhaps pressing the dialog's OK once more, which the
        // app answers in turn: at most one round for each thing the person made.
        for _ in 0..=self.made.len() {
            if self.app.input.held.is_empty() {
                break;
            }
            let calls = self.calls.len();
            for step in std::iter::once(Step::Answer)
                .chain(std::iter::repeat_n(Step::CallEnd, calls))
                .chain([Step::Advance(6_000), Step::Frame])
            {
                self.step(at, step);
                at += 1;
            }
        }
        if self.let_go {
            // The window let go of what waited (its ceiling, the app ending): what the person did
            // before is never handed on, and nothing of it may still wait.
            assert!(
                !self.app.input.held.holds_more_than_bar_events(),
                "input waits at the end of a run the window let go"
            );
            return;
        }
        let world = self.world.borrow();
        let unheard: Vec<_> = self
            .made
            .iter()
            .filter(|(made, at)| {
                !world.heard.iter().any(|heard| match (heard, made) {
                    (Heard::Letter(heard, _), Heard::Letter(..)) => heard == at,
                    _ => false,
                }) && matches!(made, Heard::Letter(..))
            })
            .collect();
        assert!(
            unheard.is_empty(),
            "letters never reached the app: {unheard:?}"
        );
        for kind in [
            Heard::Enter,
            Heard::Down,
            Heard::Up,
            Heard::Scroll,
            Heard::Key,
            Heard::KeyUp,
        ] {
            let made = self.made.iter().filter(|(made, _)| *made == kind).count();
            let heard = world.heard.iter().filter(|heard| **heard == kind).count();
            assert_eq!(
                made, heard,
                "the app heard {heard} of the {made} {kind:?} made"
            );
        }
    }
}

/// A small generator of steps, the same for a seed on every run.
struct Seq(u64);

impl Seq {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn step(&mut self, run: &Run) -> Step {
        loop {
            let step = match self.next() % 24 {
                0..=2 => Step::Letter,
                3 => Step::Enter,
                4 => Step::Down,
                5 => Step::Up,
                6 => Step::Scroll,
                7 => Step::Bar(!self.next().is_multiple_of(3)),
                // A dialog that traps the keyboard and a press that starts a call open on what
                // the person sees: they open while nothing of theirs waits for the app, so the
                // order of what waits is never the chrome's.
                8 if run.app.input.held.is_empty() && !run.awaits() => Step::Trap,
                9 => Step::Answer,
                10 => Step::Dirty,
                11 | 12 => Step::Frame,
                13 => {
                    Step::Advance([100, 1_000, 2_600, 5_000, 300_000][(self.next() % 5) as usize])
                }
                14 if run.app.input.held.is_empty() && !run.awaits() => Step::CallStart,
                15 => Step::CallEnd,
                16 => Step::Key,
                17 | 18 => Step::Repeat,
                19 => Step::KeyUp,
                20 => Step::Tab,
                21 => Step::Drop,
                22 => Step::Crash,
                #[cfg(feature = "model")]
                _ => Step::Search,
                #[cfg(not(feature = "model"))]
                _ => Step::Frame,
            };
            // The person does in the search only what the search is for: they shut it before
            // working the app again, and open it with nothing held down.
            let app_input = matches!(
                step,
                Step::Letter
                    | Step::Enter
                    | Step::Tab
                    | Step::Down
                    | Step::Up
                    | Step::Scroll
                    | Step::Key
                    | Step::Repeat
                    | Step::KeyUp
                    | Step::Trap
            );
            match step {
                _ if run.searching && app_input => {}
                Step::Down if run.pressed => {}
                Step::Up if !run.pressed => {}
                Step::Key if run.key_down => {}
                Step::Repeat | Step::KeyUp if !run.key_down => {}
                // Search opens with nothing held down and nothing waiting in the bar, and closes
                // once open.
                #[cfg(feature = "model")]
                Step::Search
                    if !run.searching && (run.pressed || run.key_down || !run.bar.is_empty()) => {}
                #[cfg(feature = "model")]
                Step::Search if run.searching && !run.app.window_search_open() => {}
                step => return step,
            }
        }
    }
}

#[test]
fn whatever_a_person_does_in_any_order_the_window_keeps_its_promises() {
    for seed in 1..=150_u64 {
        let mut seq = Seq(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut run = Run::new();
        let mut steps = Vec::new();
        for at in 0..=40 {
            let step = seq.step(&run);
            steps.push(step);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if at == 40 {
                    run.finish(at);
                } else {
                    run.step(at, step);
                }
            }));
            if let Err(cause) = result {
                let said = cause
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| cause.downcast_ref::<&str>().map(|said| (*said).to_owned()))
                    .unwrap_or_default();
                panic!("seed {seed}, after {steps:?}: {said}");
            }
        }
    }
}

/// An app that never answers: what the person did waits for it, and the window asks to be woken
/// only when the ceiling has passed, where it lets the input go with a notice naming the app and
/// hands nothing on.
#[test]
fn at_the_ceiling_what_waits_for_a_silent_app_is_let_go_and_said() {
    let mut clock = tilo_process_services::time::testing::MonotonicHold::hold(now());
    let started = now();
    let world = Rc::new(RefCell::new(World::default()));
    let mut app =
        App::new_with_controlled_inputs(crate::State::new(), Box::new(App1(Rc::clone(&world))));
    app.window.title = Some("app".to_owned());
    let mut scene = vello::Scene::new();
    app.surface_frame(&Window, &mut scene);
    drop(crate::window_toolbar::take_events());
    // A frame the window owes, which never comes, and a letter typed for it: the letter waits.
    app.layout.structure_dirty = true;
    let letter = Key::Character("a".into());
    app.surface_input(
        &Window,
        tilo_ui_base::synthetic_input::key_input(&letter, ElementState::Pressed),
        false,
    );
    app.surface_input(
        &Window,
        tilo_ui_base::synthetic_input::key_input(&letter, ElementState::Released),
        false,
    );
    assert!(
        app.input.held.holds_more_than_bar_events(),
        "the input waits"
    );
    assert_eq!(
        app.held_input_deadline(),
        started.checked_add(HELD_INPUT_CEILING),
        "the window asks to be woken only at the ceiling"
    );
    // Long before it, nothing is handed on and nothing is let go.
    clock.advance(HELD_INPUT_CEILING.saturating_sub(Duration::from_secs(1)));
    assert!(!app.release_held_input(&Window));
    assert!(app.input.held.holds_more_than_bar_events());
    assert!(
        crate::window_toolbar::notice().is_none(),
        "nothing is said while the app may still answer"
    );
    clock.advance(Duration::from_secs(1));
    app.release_held_input(&Window);
    assert!(
        !app.input.held.holds_more_than_bar_events(),
        "at the ceiling the input is let go"
    );
    assert!(
        world.borrow().heard.is_empty(),
        "nothing is handed into a view the person stopped waiting for"
    );
    let said = crate::window_toolbar::notice().expect("the window says what it let go");
    assert!(
        said.text.contains("app") && said.text.contains("didn't reach"),
        "the notice names the app and says what did not reach it: {}",
        said.text
    );
}
