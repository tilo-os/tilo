//! A key typed while the window's content is on its way waits for it, and reaches it once it
//! stands, with the modifiers held when it was pressed: Ctrl+N pressed as an app opens makes the
//! note it asks for.

use std::cell::RefCell;
use std::rc::Rc;

use super::*;
use tilo_ui_base::{arriving::Arrival, arriving::Arriving, arriving::Source};
use winit::event::{ElementState, Modifiers};
use winit::keyboard::{Key, ModifiersState};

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

/// The keys the content took, each with whether Control was held, as the app's own shortcuts
/// read it.
type Took = Rc<RefCell<Vec<(String, bool)>>>;

/// The content of the window once it arrived: it takes every key pressed in it.
struct Content {
    took: Took,
}

impl Widget for Content {
    crate::testing::inert_widget_methods!(leaf_layout);
    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        if let WindowEvent::KeyboardInput { event: key, .. } = event
            && key.state == ElementState::Pressed
            && let Key::Character(text) = &key.logical_key
        {
            self.took
                .borrow_mut()
                .push((text.to_string(), ctx.modifiers.state().control_key()));
            *ctx.handled = true;
        }
    }
    fn name(&self) -> &'static str {
        "content"
    }
}

/// A minimal test wrapper that holds input while `arriving` is pending, then forwards events to
/// its child once `arriving` is ready.
struct PendingShell {
    arriving: Arriving<(), String>,
    child: tilo_ui_base::widget::Element,
}

impl PendingShell {
    fn new(arriving: &Arriving<(), String>, child: tilo_ui_base::widget::Element) -> Self {
        Self {
            arriving: arriving.clone(),
            child,
        }
    }

    fn is_ready(&self) -> bool {
        self.arriving.with(|a| matches!(a, Arrival::Ready(())))
    }
}

impl crate::widget::AwaitsContent for PendingShell {
    fn awaits_content(&self) -> bool {
        !self.is_ready()
    }
}

impl Widget for PendingShell {
    tilo_ui_base::provides!(dyn crate::widget::AwaitsContent);
    crate::testing::inert_widget_methods!(leaf_layout);
    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        if self.is_ready() {
            self.child.handle_event(event, ctx);
        }
    }
    fn name(&self) -> &'static str {
        "pending_shell"
    }
}

/// A window whose content arrives with `arriving`, and what its content took.
fn window(arriving: &Arriving<(), String>) -> (App, Took) {
    let took = Took::default();
    let shown = Rc::clone(&took);
    let view = PendingShell::new(
        arriving,
        Box::new(Content {
            took: Rc::clone(&shown),
        }),
    );
    (
        App::new_with_controlled_inputs(crate::State::new(), Box::new(view)),
        took,
    )
}

fn frame(app: &mut App) {
    let mut scene = vello::Scene::new();
    app.surface_frame(&Window, &mut scene);
}

/// Ctrl+N as a person types it: Control held, N pressed and let go, Control let go.
fn ctrl_n(app: &mut App) {
    let n = Key::Character("n".into());
    app.set_surface_modifiers(Modifiers::from(ModifiersState::CONTROL));
    app.surface_input(
        &Window,
        tilo_ui_base::synthetic_input::key_input(&n, ElementState::Pressed),
        false,
    );
    app.surface_input(
        &Window,
        tilo_ui_base::synthetic_input::key_input(&n, ElementState::Released),
        false,
    );
    app.set_surface_modifiers(Modifiers::default());
}

tilo_test_env::scenario! {
    fn a_key_typed_before_the_content_arrived_reaches_it;

    phase content_that_stands_takes_the_key_at_once;
    {
        let (mut app, took) = window(&Arriving::ready(()));
        frame(&mut app);
        ctrl_n(&mut app);
        assert_eq!(*took.borrow(), [("n".to_owned(), true)]);
    }

    phase a_key_pressed_while_it_is_on_its_way_waits_and_then_reaches_it;
    {
        let arriving = Arriving::<(), String>::pending(Source::Local);
        let (mut app, took) = window(&arriving);
        frame(&mut app);
        ctrl_n(&mut app);
        frame(&mut app);
        assert!(took.borrow().is_empty(), "nothing stands to take the key yet");
        arriving.stand(Arrival::Ready(()));
        frame(&mut app);
        frame(&mut app);
        assert_eq!(
            *took.borrow(),
            [("n".to_owned(), true)],
            "the key reached the content once it stood, with Control held as it was pressed"
        );
        ctrl_n(&mut app);
        assert_eq!(took.borrow().len(), 2, "keys after it go straight to the content");
    }
}

/// What the window's content heard, in order: each letter it took, `click` for each left press,
/// and `go` for each press of its Go.
type Heard = Rc<RefCell<Vec<String>>>;

/// Content that hears letters and left presses wherever they land.
struct Hears {
    heard: Heard,
}

impl Widget for Hears {
    crate::testing::inert_widget_methods!(leaf_layout);
    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        match event {
            WindowEvent::KeyboardInput { event: key, .. }
                if key.state == ElementState::Pressed
                    && let Key::Character(text) = &key.logical_key =>
            {
                self.heard.borrow_mut().push(text.to_string());
                *ctx.handled = true;
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: winit::event::MouseButton::Left,
                ..
            } => {
                self.heard.borrow_mut().push("click".to_owned());
                *ctx.handled = true;
            }
            _ => {}
        }
    }
    fn name(&self) -> &'static str {
        "hears"
    }
}

/// A letter as a person types it.
fn letter(app: &mut App, text: &str) {
    let key = Key::Character(text.into());
    for state in [ElementState::Pressed, ElementState::Released] {
        app.surface_input(
            &Window,
            tilo_ui_base::synthetic_input::key_input(&key, state),
            false,
        );
    }
}

/// A left click at `(x, y)` as a person makes it: the pointer moves there, presses and lets go.
fn click(app: &mut App, (x, y): (f64, f64)) {
    for event in [
        tilo_ui_base::synthetic_input::cursor_moved(x, y),
        tilo_ui_base::synthetic_input::mouse_press(),
        tilo_ui_base::synthetic_input::mouse_release(),
    ] {
        app.surface_input(&Window, event, false);
    }
}

fn frames(app: &mut App) {
    for _ in 0..3 {
        frame(app);
    }
}

/// A press a Rust app runs in its own process changes what the window shows on the frame after
/// it: a letter, a click and a letter made before that frame wait for it, and reach the content
/// in the order they were made.
#[test]
fn a_click_between_keys_after_a_rust_apps_press_keeps_its_place() {
    let heard = Heard::default();
    let mut app = App::new_with_controlled_inputs(
        crate::State::new(),
        Box::new(Hears {
            heard: Rc::clone(&heard),
        }),
    );
    frame(&mut app);
    // The press asked for a frame it has not drawn yet.
    app.layout.structure_dirty = true;
    letter(&mut app, "a");
    click(&mut app, (20.0, 20.0));
    letter(&mut app, "b");
    assert!(
        heard.borrow().is_empty(),
        "nothing goes before the frame the press asked for"
    );
    frames(&mut app);
    assert_eq!(*heard.borrow(), ["a", "click", "b"]);
}

/// A window whose content is on its way holds a letter typed in it, and a click and a letter after
/// that: they reach the content once it stands, in the order they were made.
#[test]
fn a_click_between_keys_before_the_content_arrives_keeps_its_place() {
    let arriving = Arriving::<(), String>::pending(Source::Local);
    let heard = Heard::default();
    let shown = Rc::clone(&heard);
    let view = PendingShell::new(
        &arriving,
        Box::new(Hears {
            heard: Rc::clone(&shown),
        }),
    );
    let mut app = App::new_with_controlled_inputs(crate::State::new(), Box::new(view));
    frame(&mut app);
    letter(&mut app, "a");
    click(&mut app, (20.0, 20.0));
    letter(&mut app, "b");
    frames(&mut app);
    assert!(heard.borrow().is_empty(), "nothing stands to take them yet");
    arriving.stand(Arrival::Ready(()));
    frames(&mut app);
    assert_eq!(*heard.borrow(), ["a", "click", "b"]);
}

/// The window that stood in for an app on its way hands what was done in it to the app's own
/// window, which gives it to the app's content in the order it was made: the click with the
/// letters around it.
#[cfg(feature = "host")]
#[test]
fn a_loading_window_hands_a_click_between_keys_to_the_app_in_its_place() {
    let mut standing = App::new_with_controlled_inputs(
        crate::State::new(),
        Box::new(crate::widget::Text::new("Opening")),
    );
    standing.stand_in_for_arriving_app();
    frame(&mut standing);
    letter(&mut standing, "a");
    click(&mut standing, (20.0, 20.0));
    letter(&mut standing, "b");
    let held = standing.hand_on_held_input();
    let heard = Heard::default();
    let mut app = App::new_with_controlled_inputs(
        crate::State::new(),
        Box::new(Hears {
            heard: Rc::clone(&heard),
        }),
    );
    app.take_over_held_input(held);
    frames(&mut app);
    assert_eq!(*heard.borrow(), ["a", "click", "b"]);
}

/// A press the shell makes in the window behind keys it holds waits behind them: a letter, the
/// shell's press of Go and a letter reach the window in that order.
#[test]
fn a_press_the_shell_makes_behind_held_keys_keeps_its_place() {
    let heard = Heard::default();
    let pressed = Rc::clone(&heard);
    let column = crate::widget::Column::new()
        .push(Box::new(
            crate::widget::Button::new("go", "Go")
                .on_click(move || pressed.borrow_mut().push("go".to_owned())),
        ))
        .push(Box::new(Hears {
            heard: Rc::clone(&heard),
        }));
    let mut app = App::new_with_controlled_inputs(crate::State::new(), Box::new(column));
    frame(&mut app);
    app.layout.structure_dirty = true;
    letter(&mut app, "a");
    app.test_deliver_host_message(
        crate::floating_surface::FloatingSurfaceHostMessage::PressTarget {
            name: "Go".to_owned(),
            role: "Button".to_owned(),
            identity: None,
            action: crate::window_targets::TargetAction::Activate,
            after_input: None,
            press: None,
        },
    );
    letter(&mut app, "b");
    assert!(heard.borrow().is_empty(), "everything waits for the frame");
    frames(&mut app);
    assert_eq!(*heard.borrow(), ["a", "go", "b"]);
}

/// Content that hears each letter, and each left press and release as `down` and `up`.
struct HearsUpAndDown {
    heard: Heard,
}

impl Widget for HearsUpAndDown {
    crate::testing::inert_widget_methods!(leaf_layout);
    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        let heard = match event {
            WindowEvent::KeyboardInput { event: key, .. }
                if key.state == ElementState::Pressed
                    && let Key::Character(text) = &key.logical_key =>
            {
                text.to_string()
            }
            WindowEvent::MouseInput {
                state,
                button: winit::event::MouseButton::Left,
                ..
            } => match state {
                ElementState::Pressed => "down".to_owned(),
                ElementState::Released => "up".to_owned(),
            },
            _ => return,
        };
        self.heard.borrow_mut().push(heard);
        *ctx.handled = true;
    }
    fn name(&self) -> &'static str {
        "hears up and down"
    }
}

/// A press and its release go on together: a release follows a press that went on at once, though
/// something waits by then, and waits with a press that waited, so no drag is left half made.
#[test]
fn a_press_and_its_release_go_on_together() {
    let heard = Heard::default();
    let mut app = App::new_with_controlled_inputs(
        crate::State::new(),
        Box::new(HearsUpAndDown {
            heard: Rc::clone(&heard),
        }),
    );
    frame(&mut app);
    let press = |app: &mut App| {
        for event in [
            tilo_ui_base::synthetic_input::cursor_moved(20.0, 20.0),
            tilo_ui_base::synthetic_input::mouse_press(),
        ] {
            app.surface_input(&Window, event, false);
        }
    };
    let release = |app: &mut App| {
        app.surface_input(
            &Window,
            tilo_ui_base::synthetic_input::mouse_release(),
            false,
        );
    };

    press(&mut app);
    assert_eq!(*heard.borrow(), ["down"], "nothing waits: the press goes");
    app.layout.structure_dirty = true;
    letter(&mut app, "a");
    release(&mut app);
    assert_eq!(
        *heard.borrow(),
        ["down", "up"],
        "the release follows its press, ahead of the letter that waits"
    );
    frames(&mut app);
    assert_eq!(*heard.borrow(), ["down", "up", "a"]);

    app.layout.structure_dirty = true;
    letter(&mut app, "b");
    press(&mut app);
    release(&mut app);
    assert_eq!(
        heard.borrow().len(),
        3,
        "a press behind a letter that waits waits, and its release with it"
    );
    frames(&mut app);
    assert_eq!(*heard.borrow(), ["down", "up", "a", "b", "down", "up"]);
}

/// The window's own chrome takes what the person does in it at once, while keys wait for the
/// app: its search and its History each take a key and a press straight away, and the key that
/// waits still reaches the content.
#[cfg(all(feature = "model", not(target_os = "android")))]
#[test]
fn the_windows_own_chrome_takes_what_is_done_in_it_while_keys_wait() {
    use crate::host_chrome::model::CommandGroup;
    // The content is on its way, so the letter waits through every frame until it stands.
    let arriving = Arriving::<(), String>::pending(Source::Local);
    let heard = Heard::default();
    let shown = Rc::clone(&heard);
    let view = PendingShell::new(
        &arriving,
        Box::new(Hears {
            heard: Rc::clone(&shown),
        }),
    );
    let mut app = super::testing::app_with_root(crate::State::new(), Box::new(view));
    frame(&mut app);
    letter(&mut app, "a");
    assert!(
        heard.borrow().is_empty(),
        "the letter waits for the content"
    );
    let goes_at_once = |app: &mut App, chrome: &str| {
        let key = tilo_ui_base::synthetic_input::key_input(
            &Key::Character("x".into()),
            ElementState::Pressed,
        );
        assert!(
            app.hold_input(key, 1.0, false).is_some(),
            "{chrome} takes a key at once"
        );
        assert!(
            app.hold_input(tilo_ui_base::synthetic_input::mouse_press(), 1.0, false)
                .is_some(),
            "{chrome} takes a press at once"
        );
        assert!(
            app.hold_input(tilo_ui_base::synthetic_input::mouse_release(), 1.0, false)
                .is_some(),
            "{chrome} takes the release with it"
        );
    };

    app.open_action_palette();
    assert!(app.palette_open());
    goes_at_once(&mut app, "search");
    app.close_action_palette();

    let history = |app: &mut App| {
        let toggle = app
            .host_commands(false)
            .into_iter()
            .find(|command| command.group == CommandGroup::History)
            .expect("the window has a History");
        assert!(app.invoke_host_command(&toggle.invocation().expect("it can be run")));
        frame(app);
    };
    history(&mut app);
    assert!(app.history_open());
    goes_at_once(&mut app, "History");
    history(&mut app);
    assert!(!app.history_open());

    arriving.stand(Arrival::Ready(()));
    frames(&mut app);
    assert_eq!(
        *heard.borrow(),
        ["a"],
        "the key that waited reaches the content"
    );
}

/// The view a window shows in place of another, as a phone's window shows the app the person
/// opened in place of the shell.
struct Switches {
    first: Hears,
    second: Hears,
    switched: Rc<std::cell::Cell<bool>>,
}

impl tilo_ui_base::widget::Decorator for Switches {
    type Inner = dyn Widget;
    fn inner(&self) -> &(dyn Widget + 'static) {
        if self.switched.get() {
            &self.second
        } else {
            &self.first
        }
    }
    fn inner_mut(&mut self) -> &mut (dyn Widget + 'static) {
        if self.switched.get() {
            &mut self.second
        } else {
            &mut self.first
        }
    }
    fn name(&self) -> &'static str {
        "switches"
    }
}

/// What waits in a window waits in the window, not in the view it shows: a window that shows
/// another view before what waited goes on gives it to the view it shows then, in its order.
#[test]
fn a_window_that_shows_another_view_keeps_what_waits() {
    let (first, second) = (Heard::default(), Heard::default());
    let switched = Rc::new(std::cell::Cell::new(false));
    let mut app = App::new_with_controlled_inputs(
        crate::State::new(),
        Box::new(Switches {
            first: Hears {
                heard: Rc::clone(&first),
            },
            second: Hears {
                heard: Rc::clone(&second),
            },
            switched: Rc::clone(&switched),
        }),
    );
    frame(&mut app);
    app.layout.structure_dirty = true;
    letter(&mut app, "a");
    click(&mut app, (20.0, 20.0));
    letter(&mut app, "b");
    switched.set(true);
    frames(&mut app);
    assert!(
        first.borrow().is_empty(),
        "the view it no longer shows hears nothing"
    );
    assert_eq!(*second.borrow(), ["a", "click", "b"]);
}

/// What waits on the window's own work waits for it however long it takes: no clock hands a
/// letter on into a view the person did not type for. Only once it waited longer than they can be
/// thought to still mean it is it let go, never handed on, and the window names the app it did not
/// reach.
#[test]
fn what_waits_on_the_windows_own_work_is_let_go_and_said_only_at_the_ceiling() {
    let mut clock = tilo_process_services::time::testing::MonotonicHold::hold(
        tilo_process_services::time::now(),
    );
    let started = tilo_process_services::time::now();
    let heard = Heard::default();
    let mut app = App::new_with_controlled_inputs(
        crate::State::new(),
        Box::new(Hears {
            heard: Rc::clone(&heard),
        }),
    );
    app.window.title = Some("Notes".to_owned());
    frame(&mut app);
    app.layout.structure_dirty = true;
    letter(&mut app, "a");
    let ceiling = started
        .checked_add(tilo_ui_base::interaction::HELD_INPUT_CEILING)
        .expect("the clock reaches it");
    assert_eq!(
        app.held_input_deadline(),
        Some(ceiling),
        "the window asks to be woken only when the letter has waited too long to be meant"
    );
    // A slow app is waited for: long after it would count as not responding, the letter waits.
    clock.advance(tilo_process_services::time::Duration::from_secs(60));
    assert!(!app.give_held(Some(&Window)));
    assert!(heard.borrow().is_empty());
    clock.advance(tilo_ui_base::interaction::HELD_INPUT_CEILING);
    assert!(
        !app.give_held(Some(&Window)),
        "at the ceiling nothing is handed on"
    );
    assert!(
        heard.borrow().is_empty(),
        "the letter is let go, never typed"
    );
    let said = crate::window_toolbar::notice().expect("the window says what it let go");
    assert!(
        said.text.contains("Notes") && said.text.contains("didn't reach"),
        "the notice names the app and says what did not reach it: {}",
        said.text
    );
    assert_eq!(
        app.held_input_deadline(),
        None,
        "nothing is left to wake for"
    );
    // The work ends: what the person does now goes on as they do it.
    app.layout.structure_dirty = false;
    letter(&mut app, "b");
    assert_eq!(*heard.borrow(), ["b"]);
}

/// A press the shell makes on a control the window has not drawn waits for the frame that draws
/// it, with what was done after it behind it, and the window asks to be woken when it stops
/// waiting: then the press is given up and what waited behind it goes on.
#[test]
fn a_press_on_a_control_never_drawn_lets_what_waits_behind_it_go_on() {
    let mut clock = tilo_process_services::time::testing::MonotonicHold::hold(
        tilo_process_services::time::now(),
    );
    let pressed = tilo_process_services::time::now();
    let heard = Heard::default();
    let mut app = App::new_with_controlled_inputs(
        crate::State::new(),
        Box::new(Hears {
            heard: Rc::clone(&heard),
        }),
    );
    frames(&mut app);
    app.test_deliver_host_message(
        crate::floating_surface::FloatingSurfaceHostMessage::PressTarget {
            name: "Never drawn".to_owned(),
            role: "Button".to_owned(),
            identity: None,
            action: crate::window_targets::TargetAction::Activate,
            after_input: None,
            press: None,
        },
    );
    letter(&mut app, "a");
    frames(&mut app);
    assert!(
        heard.borrow().is_empty(),
        "the letter waits behind the press"
    );
    assert_eq!(
        app.held_input_deadline(),
        pressed.checked_add(HeldPress::PATIENCE),
        "the window asks to be woken when the press stops waiting"
    );
    clock.advance(HeldPress::PATIENCE);
    frame(&mut app);
    assert_eq!(*heard.borrow(), ["a"]);
}

/// A control that goes when it is pressed, and says it waits for an answer until `answering` is
/// cleared: what a press that removes what it pressed (a row's Delete) leaves behind it.
struct GoesWhenPressed {
    heard: Heard,
    gone: bool,
    answering: Rc<std::cell::Cell<bool>>,
}

impl crate::widget::AwaitsContent for GoesWhenPressed {
    fn awaits_content(&self) -> bool {
        false
    }
    fn awaits_answer(&self) -> bool {
        self.answering.get()
    }
}

impl Widget for GoesWhenPressed {
    tilo_ui_base::provides!(dyn crate::widget::AwaitsContent);
    crate::testing::inert_widget_methods!(leaf_layout);
    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        (!self.gone).then(|| {
            tilo_ui_base::a11y::AccessNode::new(tilo_ui_base::a11y::Role::Button)
                .with_name("Hold")
                .with_bounds(vello::kurbo::Rect::new(0.0, 0.0, 120.0, 40.0))
        })
    }
    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        let WindowEvent::MouseInput {
            state,
            button: winit::event::MouseButton::Left,
            ..
        } = event
        else {
            return;
        };
        if *state == ElementState::Pressed {
            self.heard.borrow_mut().push("down".to_owned());
            self.gone = true;
            self.answering.set(true);
        } else {
            self.heard.borrow_mut().push("up".to_owned());
        }
        *ctx.handled = true;
    }
    fn name(&self) -> &'static str {
        "goes when pressed"
    }
}

/// Once a press that waited went on, its release goes on with it, though the press removed the
/// control it pressed and asked for an answer: the rest of a press never waits behind what the
/// press started, so nothing is left held down and no drag starts from it.
#[test]
fn a_release_goes_on_after_its_press_removed_what_it_pressed() {
    let heard = Heard::default();
    let answering = Rc::new(std::cell::Cell::new(false));
    let mut app = App::new_with_controlled_inputs(
        crate::State::new(),
        Box::new(GoesWhenPressed {
            heard: Rc::clone(&heard),
            gone: false,
            answering: Rc::clone(&answering),
        }),
    );
    frame(&mut app);
    app.surface_input(
        &Window,
        tilo_ui_base::synthetic_input::cursor_moved(20.0, 20.0),
        false,
    );
    // Widgets no frame has laid out: the click waits for that frame.
    app.layout.structure_dirty = true;
    for event in [
        tilo_ui_base::synthetic_input::mouse_press(),
        tilo_ui_base::synthetic_input::mouse_release(),
    ] {
        app.surface_input(&Window, event, false);
    }
    assert!(heard.borrow().is_empty(), "the click waits for the frame");
    frame(&mut app);
    assert_eq!(
        *heard.borrow(),
        ["down", "up"],
        "the release went on with its press, though the press asked for an answer"
    );
    assert!(answering.get(), "the answer is still awaited");
    assert!(
        app.input.held.is_empty(),
        "nothing of the click is left waiting"
    );
}

/// What the window's content heard, each with the press it was handled as.
type HeardPresses = Rc<RefCell<Vec<(String, Option<u32>)>>>;

/// Content that hears each key and each left press and release, with the press the window
/// handles it as: the serial a control it reaches names.
struct HearsPresses {
    heard: HeardPresses,
}

impl Widget for HearsPresses {
    crate::testing::inert_widget_methods!(leaf_layout);
    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        let heard = match event {
            WindowEvent::KeyboardInput { event: key, .. } => {
                let Key::Character(text) = &key.logical_key else {
                    return;
                };
                let way = if key.state == ElementState::Pressed {
                    "↓"
                } else {
                    "↑"
                };
                format!("{text}{way}")
            }
            WindowEvent::MouseInput {
                state,
                button: winit::event::MouseButton::Left,
                ..
            } => {
                let way = if *state == ElementState::Pressed {
                    "↓"
                } else {
                    "↑"
                };
                format!("click{way}")
            }
            _ => return,
        };
        self.heard
            .borrow_mut()
            .push((heard, tilo_ui_base::press::current()));
        *ctx.handled = true;
    }
    fn name(&self) -> &'static str {
        "hears presses"
    }
}

/// A key or a click that waited goes on as the press the person made: what it reaches, as it is
/// pressed and as it is let go, names the serial it was delivered with, never that of what the
/// person did after it.
#[test]
fn input_that_waited_goes_on_as_the_press_it_was() {
    let heard = HeardPresses::default();
    let mut app = App::new_with_controlled_inputs(
        crate::State::new(),
        Box::new(HearsPresses {
            heard: Rc::clone(&heard),
        }),
    );
    frame(&mut app);
    app.layout.structure_dirty = true;
    tilo_ui_base::press::note(7);
    letter(&mut app, "a");
    app.surface_input(
        &Window,
        tilo_ui_base::synthetic_input::cursor_moved(20.0, 20.0),
        false,
    );
    tilo_ui_base::press::note(8);
    app.surface_input(&Window, tilo_ui_base::synthetic_input::mouse_press(), false);
    app.surface_input(
        &Window,
        tilo_ui_base::synthetic_input::mouse_release(),
        false,
    );
    tilo_ui_base::press::note(9);
    letter(&mut app, "b");
    assert!(heard.borrow().is_empty(), "everything waits for the frame");
    frames(&mut app);
    let pressed = |what: &str, press: u32| (what.to_owned(), Some(press));
    assert_eq!(
        *heard.borrow(),
        [
            pressed("a↓", 7),
            pressed("a↑", 7),
            pressed("click↓", 8),
            pressed("click↑", 8),
            pressed("b↓", 9),
            pressed("b↑", 9),
        ]
    );
    assert_eq!(
        tilo_ui_base::press::current(),
        Some(9),
        "the window handles the newest press again once what waited went on"
    );
    tilo_ui_base::press::forget();
}
