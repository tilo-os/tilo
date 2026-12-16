//! Real Wayland clients against a headless compositor: windows are mapped where the policy says,
//! composited with surface layers on top, and input reaches whoever it belongs to.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::arithmetic_side_effects,
    reason = "test fixtures: a failed step is the assertion"
)]

#[path = "headless/assists.rs"]
mod assists;
#[path = "headless/awaited_keys.rs"]
mod awaited_keys;
#[path = "headless/display_cut.rs"]
mod display_cut;
#[path = "headless/framing.rs"]
mod framing;
#[path = "headless/idle_inhibit.rs"]
mod idle_inhibit;
#[path = "headless/ime.rs"]
mod ime;
#[path = "headless/input_latency.rs"]
mod input_latency;
#[path = "headless/liveness.rs"]
mod liveness;
#[path = "headless/lock_keyboard.rs"]
mod lock_keyboard;
#[path = "headless/pacing.rs"]
mod pacing;
#[path = "headless/pictures.rs"]
mod pictures;
#[path = "headless/redraw.rs"]
mod redraw;
#[path = "headless/seats.rs"]
mod seats;
#[path = "headless/session_follow.rs"]
mod session_follow;
#[path = "headless/touch.rs"]
mod touch;
#[path = "headless/typing.rs"]
mod typing;
#[path = "headless/window_icons.rs"]
mod window_icons;
#[path = "headless/window_tags.rs"]
mod window_tags;
#[path = "headless/zero_size.rs"]
mod zero_size;

use crate::harness::{
    HostLog, Seen, Square, TestClient, headless, mapped_client, mapped_client_without_touch, pump,
    shown, shown_with_cursor,
};

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use smithay::utils::{Logical, Point, Rectangle};
use tilo_compositor::presses::PersonPress;
use tilo_compositor::{
    Compositor, GestureEvent, IconArtwork, InputEvent, KeyboardLayout, LayoutPoint, LayoutRect,
    MadeFor, OutputConfig, PadAction, Shadow, StackPolicy, Switch, TabletEvent, TabletPadEvent,
    TabletPhase, TextField, TextFieldRefusal, TextInsertion, WindowEffect, WindowFrame, WindowIcon,
    WindowInfo, WindowPlacement, WindowPolicy,
};
use tilo_session_surface::surface::{
    BackdropImage, BackdropRequest, KeyClaim, PictureSource, SurfaceKey, WindowCover, WindowPicture,
};
use tilo_session_surface::surface::{
    ShellSurface, SurfaceDrag, SurfaceFrame, SurfaceIme, SurfaceLayer, SurfaceTextInput,
};
use wayland_client::Connection;
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_v3::{
    ContentHint, ContentPurpose,
};

const BTN_LEFT: u32 = 0x110;
const KEY_A: u32 = 30;
const KEY_B: u32 = 48;
const KEY_ESCAPE: u32 = 1;
const KEY_LEFTCTRL: u32 = 29;
const KEY_LEFTALT: u32 = 56;
const KEY_LEFTMETA: u32 = 125;
const KEY_X: u32 = 45;
const BACKGROUND: [u8; 4] = [26, 27, 38, 255];

#[test]
fn a_window_is_composited_where_the_policy_places_it() {
    let mut compositor = headless(Box::new(StackPolicy));
    let mut client = mapped_client(&mut compositor, "red", (200, 100), [255, 0, 0, 255]);

    let windows = compositor.windows();
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0].1, (220, 190, 200, 100), "centred on the output");

    compositor.draw_frame().expect("a frame");
    let frame = compositor.screenshot("HEADLESS-1").unwrap();
    assert_eq!((frame.width, frame.height), (640, 480));
    assert_eq!(frame.pixel(320, 240), Some([255, 0, 0, 255]));
    assert_eq!(
        frame.pixel(232, 200),
        Some([255, 0, 0, 255]),
        "inside the top left corner"
    );
    let corner = frame.pixel(221, 191).expect("a corner pixel");
    assert!(
        corner[0] < 90 && corner[1] < 90,
        "the corner is cut round, showing what is behind: {corner:?}"
    );
    assert_eq!(frame.pixel(10, 10), Some(BACKGROUND));

    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.frames_done > 0
    });
}

#[test]
fn a_window_opens_from_its_first_buffer() {
    let mut compositor = headless(Box::new(StackPolicy));
    let mut client = TestClient::connect(&mut compositor);
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.wm_base.is_some() && clients[0].seen.seat.is_some()
    });
    client.open_window("opening");
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.configured
    });
    // Committed without a buffer, it is not on the desktop yet: nothing stands there to be animated
    // open.
    pump(&mut compositor, &mut [&mut client], |_, _| true);
    assert!(compositor.windows().is_empty());
    compositor.draw_frame().expect("a frame");
    let frame = compositor.screenshot("HEADLESS-1").unwrap();
    assert_eq!(frame.pixel(320, 240), Some(BACKGROUND));

    // Its first buffer is what it opens from: the desktop animates the window it can already see.
    client.show(200, 100, [255, 0, 0, 255]);
    pump(&mut compositor, &mut [&mut client], |compositor, _| {
        !compositor.windows().is_empty()
    });
    let (info, rect) = compositor.windows()[0].clone();
    assert_eq!(rect, (220, 190, 200, 100));
    compositor.draw_frame().expect("a frame");
    let frame = compositor.screenshot("HEADLESS-1").unwrap();
    assert_eq!(frame.pixel(320, 240), Some([255, 0, 0, 255]));

    compositor.set_window_effect(
        info.id,
        Some(WindowEffect {
            opacity: 0.5,
            scale: 0.9,
            ..WindowEffect::default()
        }),
    );
    compositor.draw_frame().expect("a frame");
    let frame = compositor.screenshot("HEADLESS-1").unwrap();
    let opening = frame.pixel(320, 240).expect("a pixel");
    assert_ne!(opening, [255, 0, 0, 255], "opening faded");
    assert_ne!(opening, BACKGROUND, "from its first buffer");
}

#[test]
fn a_scaled_output_composites_in_physical_pixels() {
    let mut compositor = Compositor::headless(Box::new(StackPolicy)).unwrap();
    compositor
        .add_output(&OutputConfig::new("HEADLESS-1", 1280, 960).with_scale(2.0))
        .unwrap();
    let _client = mapped_client(&mut compositor, "blue", (200, 100), [0, 0, 255, 255]);
    // A logical 640x480 output: the scale-1 buffer is centred there and drawn at twice its size,
    // physical (440, 380) to (840, 580); edges are filtered, so the checks sit a few pixels inside
    // and outside.
    assert_eq!(compositor.windows()[0].1, (220, 190, 200, 100));
    compositor.draw_frame().expect("a frame");
    let frame = compositor.screenshot("HEADLESS-1").unwrap();
    assert_eq!(frame.pixel(460, 400), Some([0, 0, 255, 255]));
    assert_eq!(frame.pixel(820, 560), Some([0, 0, 255, 255]));
    assert_eq!(frame.pixel(844, 584), Some(BACKGROUND));
}

tilo_test_env::scenario! {
    /// Windows, input focus and the window policy.
    fn the_policy_places_focuses_and_closes_windows;

    phase pointer_and_keys_reach_the_window_under_and_with_focus;
    {
        let mut compositor = headless(Box::new(StackPolicy));
        let mut client = mapped_client(&mut compositor, "input", (200, 100), [0, 255, 0, 255]);
        assert_eq!(
            compositor
                .focused_window()
                .and_then(|info| info.app_id)
                .as_deref(),
            Some("input")
        );

        compositor
            .input(InputEvent::PointerMotion { x: 320.0, y: 240.0 })
            .unwrap();
        compositor
            .input(InputEvent::PointerButton {
                button: BTN_LEFT,
                pressed: true,
            })
            .unwrap();
        compositor
            .input(InputEvent::PointerButton {
                button: BTN_LEFT,
                pressed: false,
            })
            .unwrap();
        compositor
            .input(InputEvent::Key {
                keycode: KEY_A,
                pressed: true,
            })
            .unwrap();
        compositor
            .input(InputEvent::Key {
                keycode: KEY_A,
                pressed: false,
            })
            .unwrap();
        pump(&mut compositor, &mut [&mut client], |_, clients| {
            clients[0].seen.keys.len() == 2
        });

        assert!(client.seen.pointer_inside);
        assert_eq!(
            client.seen.buttons,
            vec![(BTN_LEFT, true), (BTN_LEFT, false)]
        );
        assert!(client.seen.keyboard_focused);
        assert_eq!(client.seen.keys, vec![(KEY_A, true), (KEY_A, false)]);

        // Off the window the client loses the pointer.
        compositor
            .input(InputEvent::PointerMotion { x: 5.0, y: 5.0 })
            .unwrap();
        pump(&mut compositor, &mut [&mut client], |_, clients| {
            !clients[0].seen.pointer_inside
        });
    }

    phase the_policy_places_windows_and_a_click_moves_focus;
    {
        let mut compositor = headless(Box::<Columns>::default());
        let mut left = mapped_client(&mut compositor, "left", (250, 200), [255, 0, 0, 255]);
        let mut right = mapped_client(&mut compositor, "right", (250, 200), [0, 0, 255, 255]);
        let rects: Vec<_> = compositor
            .windows()
            .into_iter()
            .map(|(info, rect)| (info.app_id.unwrap(), rect))
            .collect();
        assert_eq!(
            rects,
            vec![
                ("left".into(), (0, 0, 250, 200)),
                ("right".into(), (300, 0, 250, 200))
            ]
        );
        assert_eq!(
            compositor
                .focused_window()
                .and_then(|info| info.app_id)
                .as_deref(),
            Some("right")
        );

        compositor
            .input(InputEvent::PointerMotion { x: 100.0, y: 100.0 })
            .unwrap();
        compositor
            .input(InputEvent::PointerButton {
                button: BTN_LEFT,
                pressed: true,
            })
            .unwrap();
        compositor
            .input(InputEvent::PointerButton {
                button: BTN_LEFT,
                pressed: false,
            })
            .unwrap();
        pump(
            &mut compositor,
            &mut [&mut left, &mut right],
            |_, clients| clients[0].seen.keyboard_focused && !clients[1].seen.keyboard_focused,
        );
        assert_eq!(
            compositor
                .focused_window()
                .and_then(|info| info.app_id)
                .as_deref(),
            Some("left")
        );
        assert_eq!(left.seen.buttons, vec![(BTN_LEFT, true), (BTN_LEFT, false)]);
        assert!(right.seen.buttons.is_empty());

        // Closing the left window lets the policy close the gap.
        left.toplevel.take().unwrap().destroy();
        left.surface.take().unwrap().destroy();
        pump(
            &mut compositor,
            &mut [&mut left, &mut right],
            |compositor, _| compositor.windows().len() == 1,
        );
        assert_eq!(compositor.windows()[0].1, (0, 0, 250, 200));
    }

    phase a_press_the_person_makes_in_a_window_is_theirs_to_prove_a_call_with;
    // The compositor saw the input, so it is what can say a call followed a press: every press
    // it delivers to a window is recorded with the serial it issued to that window, and the
    // releases are not presses at all.
    {
        let mut compositor = headless(Box::new(StackPolicy));
        let _client = mapped_client(&mut compositor, "pressed", (200, 100), [0, 255, 0, 255]);
        let (window, (left, top, _, _)) = {
            let (info, rect) = &compositor.windows()[0];
            (info.id, *rect)
        };
        // Where in the window the pointer and the finger press: what a question the call raises
        // stands at.
        let inside = Some((320 - left, 240 - top));
        compositor
            .input(InputEvent::PointerMotion { x: 320.0, y: 240.0 })
            .unwrap();
        compositor
            .input(InputEvent::PointerButton {
                button: BTN_LEFT,
                pressed: true,
            })
            .unwrap();
        let pressed = compositor
            .last_input_serial(window)
            .expect("the press reached the window with its serial");
        compositor
            .input(InputEvent::PointerButton {
                button: BTN_LEFT,
                pressed: false,
            })
            .unwrap();
        assert_eq!(
            compositor.person_presses().take(),
            [PersonPress {
                window,
                serial: pressed,
                at: inside,
            }],
            "the press where it was, and not its release"
        );

        compositor
            .input(InputEvent::Key {
                keycode: KEY_A,
                pressed: true,
            })
            .unwrap();
        let typed = compositor
            .last_input_serial(window)
            .expect("the key reached the window with its serial");
        compositor
            .input(InputEvent::Key {
                keycode: KEY_A,
                pressed: false,
            })
            .unwrap();
        assert_eq!(
            compositor.person_presses().take(),
            [PersonPress {
                window,
                serial: typed,
                at: None,
            }],
            "a key is a press at no point"
        );

        // A finger the person puts on the window is a press too; lifting it is not.
        compositor
            .input(InputEvent::TouchDown {
                slot: 0,
                x: 320.0,
                y: 240.0,
            })
            .unwrap();
        compositor.input(InputEvent::TouchUp { slot: 0 }).unwrap();
        let touched = compositor.person_presses().take();
        assert_eq!(
            touched.len(),
            1,
            "the touch counts as one press: {touched:?}"
        );
        assert_eq!(
            touched.first().map(|press| (press.window, press.at)),
            Some((window, inside))
        );

        // A key the session presses for a caller, such as the chord that pastes a copy an agent
        // picked, reaches the window, but nobody pressed it.
        let before = compositor.last_input_serial(window);
        compositor.press_for_caller(KEY_A, true).unwrap();
        assert_ne!(
            compositor.last_input_serial(window),
            before,
            "the key reached the window"
        );
        compositor.press_for_caller(KEY_A, false).unwrap();
        assert!(
            compositor.person_presses().take().is_empty(),
            "a key the session pressed for a caller proves nothing"
        );

        // A key the on-screen keyboard presses for the person's own tap on it is theirs, as one on
        // a keyboard is. What an agent or an app asks of the keyboard the session presses for a
        // caller, as above.
        compositor.press_on_screen_key(KEY_A, true).unwrap();
        let tapped = compositor
            .last_input_serial(window)
            .expect("the tap reached the window with its serial");
        compositor.press_on_screen_key(KEY_A, false).unwrap();
        assert_eq!(
            compositor.person_presses().take(),
            [PersonPress {
                window,
                serial: tapped,
                at: None,
            }],
            "a tap on the on-screen keyboard is the person's press"
        );

        // Another device's input through the shared seat is never the person's own press.
        compositor
            .input_remote(InputEvent::Key {
                keycode: KEY_B,
                pressed: true,
            })
            .unwrap();
        assert!(
            compositor.person_presses().take().is_empty(),
            "a remote key proves nothing"
        );
    }

    phase a_panel_shown_while_its_frame_settles_keeps_the_keyboard_from_the_policys_window;
    // A panel the session places is shown before its app draws the frame the showing waits for,
    // and takes the keyboard then: the window the policy focuses does not take it back meanwhile,
    // so a menu that closes when it loses the keyboard stays up.
    {
        use wayland_protocols_wlr::layer_shell::v1::client::{
            zwlr_layer_shell_v1::Layer, zwlr_layer_surface_v1::Anchor,
            zwlr_layer_surface_v1::KeyboardInteractivity,
        };
        let policy = Steered::default();
        let focus = Rc::clone(&policy.focus);
        let mut compositor = headless(Box::new(policy));
        let mut window = mapped_client(&mut compositor, "notes", (100, 100), [255, 0, 0, 255]);
        *focus.borrow_mut() = compositor.focused_window().map(|info| info.id);
        let mut menu = TestClient::connect_trusted(&mut compositor);
        pump(&mut compositor, &mut [&mut menu], |_, clients| {
            clients[0].seen.layer_shell.is_some() && clients[0].seen.seat.is_some()
        });
        menu.layer_surface(Layer::Overlay, Anchor::all(), (0, 0), 0, KeyboardInteractivity::OnDemand);
        pump(&mut compositor, &mut [&mut menu], |_, clients| clients[0].seen.layer_size.is_some());
        menu.show(640, 480, [255, 255, 0, 255]);
        compositor.show_layer("test", false);
        pump(&mut compositor, &mut [&mut window, &mut menu], |_, _| true);
        compositor.place_layer_in("test", Some((0, 0, 640, 480)), false);
        compositor.show_layer("test", true);
        assert!(compositor.lend_layer_keyboard("test"));
        for _ in 0..3 {
            compositor.draw_frame().expect("a frame");
            pump(&mut compositor, &mut [&mut window, &mut menu], |_, _| true);
        }
        assert!(menu.seen.keyboard_focused, "the panel keeps the keyboard it was lent");
        assert!(!window.seen.keyboard_focused);
    }

    phase the_policy_moves_focus_and_closes_windows_through_its_own_controls;
    {
        let policy = Steered::default();
        let (focus, closes) = (Rc::clone(&policy.focus), Rc::clone(&policy.closes));
        let mut compositor = headless(Box::new(policy));
        let mut first = mapped_client(&mut compositor, "first", (100, 100), [255, 0, 0, 255]);
        let mut second = mapped_client(&mut compositor, "second", (100, 100), [0, 255, 0, 255]);
        let id = |compositor: &Compositor, app: &str| {
            compositor
                .windows()
                .into_iter()
                .find(|(info, _)| info.app_id.as_deref() == Some(app))
                .unwrap()
                .0
                .id
        };
        assert_eq!(
            compositor.focused_window().and_then(|info| info.app_id),
            Some("second".into())
        );

        *focus.borrow_mut() = Some(id(&compositor, "first"));
        compositor.draw_frame().expect("a frame");
        assert_eq!(
            compositor.focused_window().and_then(|info| info.app_id),
            Some("first".into())
        );

        closes.borrow_mut().push(id(&compositor, "second"));
        compositor.draw_frame().expect("a frame");
        pump(
            &mut compositor,
            &mut [&mut first, &mut second],
            |_, clients| clients[1].seen.closed,
        );
        assert!(!first.seen.closed);
    }

    phase the_policy_knows_each_output_by_the_monitor_on_it;
    {
        let told = Rc::new(RefCell::new(Vec::new()));
        let mut compositor = Compositor::headless(Box::new(Monitors(Rc::clone(&told)))).unwrap();
        compositor
            .add_output(&OutputConfig::new("HEADLESS-1", 640, 480).at(0, 0))
            .unwrap();
        compositor
            .add_output(&OutputConfig::new("HEADLESS-2", 320, 240).at(640, 0))
            .unwrap();
        compositor.draw_frame().expect("a frame");
        // Without an EDID a monitor is known by its connector.
        let names: Vec<String> = told.borrow().iter().map(|(_, name)| name.clone()).collect();
        assert_eq!(names, ["HEADLESS-1", "HEADLESS-2"]);
        assert_eq!(
            told.borrow()[1].0,
            Rectangle::new((640, 0).into(), (320, 240).into())
        );
        let outputs = compositor.outputs();
        assert_eq!(outputs[1].monitor, "HEADLESS-2");
        assert_eq!(outputs[1].label, "HEADLESS-2");
    }
}

/// A surface app's answer wakes the session's loop from another thread. When it lands after the
/// session read its answers this pass, and a dispatch that waits for nothing (the one of
/// `catch_up` before a frame) spends the loop's wake-up, the next wait still ends at once:
/// quick settings opened to paste waited ~100 ms, or seconds, for an answer it had.
#[test]
fn a_wake_spent_by_a_catch_up_still_ends_the_next_wait() {
    let mut compositor = headless(Box::new(StackPolicy));
    let waker = compositor.waker();
    compositor.dispatch(Duration::ZERO).unwrap();
    waker.wake_by_ref();
    compositor.catch_up().unwrap();
    let wait = Duration::from_secs(5);
    let started = std::time::Instant::now();
    compositor.dispatch(wait).unwrap();
    assert!(
        started.elapsed() < wait / 2,
        "the wait after a wake ran {:?}",
        started.elapsed()
    );
    // Once read, the wake is spent: the wait after it waits again.
    let started = std::time::Instant::now();
    compositor.dispatch(Duration::from_millis(200)).unwrap();
    assert!(started.elapsed() >= Duration::from_millis(150));
}

#[test]
fn clients_connect_through_the_listening_socket() {
    let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") else {
        eprintln!("no XDG_RUNTIME_DIR: nothing to listen in");
        return;
    };
    let mut compositor = headless(Box::new(StackPolicy));
    let name = compositor.listen().unwrap();
    let socket =
        std::os::unix::net::UnixStream::connect(std::path::Path::new(&runtime).join(&name))
            .unwrap();
    let connection = Connection::from_socket(socket).unwrap();
    let mut queue = connection.new_event_queue();
    connection.display().get_registry(&queue.handle(), ());
    let mut seen = Seen::default();
    for _ in 0..500 {
        connection.flush().unwrap();
        compositor.dispatch(Duration::from_millis(2)).unwrap();
        if let Some(guard) = connection.prepare_read() {
            let _ = guard.read();
        }
        queue.dispatch_pending(&mut seen).unwrap();
        if seen.wm_base.is_some() {
            return;
        }
    }
    panic!("the client never saw xdg_wm_base");
}

#[test]
fn clients_find_the_protocols_they_expect() {
    let mut compositor = headless(Box::new(StackPolicy));
    let mut client = TestClient::connect(&mut compositor);
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.wm_base.is_some()
    });
    for interface in [
        "wl_compositor",
        "wl_shm",
        "wl_seat",
        "wl_output",
        "wl_data_device_manager",
        "xdg_wm_base",
        "zxdg_output_manager_v1",
        "zwp_linux_dmabuf_v1",
        "wp_viewporter",
        "wp_fractional_scale_manager_v1",
        "wp_presentation",
        "zxdg_decoration_manager_v1",
        "xdg_activation_v1",
        "zwp_primary_selection_device_manager_v1",
        "wp_cursor_shape_manager_v1",
        "zwp_relative_pointer_manager_v1",
        "zwp_pointer_constraints_v1",
        "zwp_pointer_gestures_v1",
        "zwp_tablet_manager_v2",
        "zwp_idle_inhibit_manager_v1",
        "zwp_keyboard_shortcuts_inhibit_manager_v1",
        "wp_content_type_manager_v1",
        "zwp_text_input_manager_v3",
        "wp_color_manager_v1",
    ] {
        assert!(
            client.seen.globals.iter().any(|global| global == interface),
            "{interface} is offered"
        );
    }
}

#[test]
fn a_trusted_client_locks_the_session_and_hides_every_window() {
    let mut compositor = headless(Box::new(StackPolicy));
    let mut window = mapped_client(&mut compositor, "private", (200, 100), [255, 0, 0, 255]);
    assert!(
        !window
            .seen
            .globals
            .iter()
            .any(|global| global == "ext_session_lock_manager_v1"),
        "an ordinary client cannot lock the session"
    );

    let socket = compositor.connect_trusted_client().unwrap();
    let connection = Connection::from_socket(socket).unwrap();
    let queue = connection.new_event_queue();
    connection.display().get_registry(&queue.handle(), ());
    let mut locker = TestClient {
        connection,
        queue,
        seen: Seen::default(),
        surface: None,
        toplevel: None,
    };
    pump(&mut compositor, &mut [&mut locker], |_, clients| {
        clients[0].seen.lock_manager.is_some()
    });
    let _lock = locker
        .seen
        .lock_manager
        .as_ref()
        .unwrap()
        .lock(&locker.queue.handle(), ());
    pump(
        &mut compositor,
        &mut [&mut locker, &mut window],
        |compositor, _| compositor.locked(),
    );
    compositor.draw_frame().expect("a frame");
    pump(&mut compositor, &mut [&mut locker], |_, clients| {
        clients[0].seen.locked
    });

    let frame = compositor.screenshot("HEADLESS-1").unwrap();
    assert_eq!(
        frame.pixel(320, 240),
        Some(BACKGROUND),
        "the window is hidden"
    );
    compositor
        .input(InputEvent::Key {
            keycode: KEY_A,
            pressed: true,
        })
        .unwrap();
    pump(&mut compositor, &mut [&mut window], |_, _| true);
    assert!(
        window.seen.keys.is_empty(),
        "keys do not reach windows behind the lock"
    );
}

/// Places windows left to right, 300 logical pixels apart.
#[derive(Default)]
struct Columns {
    placed: i32,
}

impl WindowPolicy for Columns {
    fn initial_size(
        &mut self,
        _: &WindowInfo,
        _: &[Rectangle<i32, Logical>],
    ) -> Option<(i32, i32)> {
        Some((250, 200))
    }

    fn place(
        &mut self,
        _: &WindowInfo,
        _: (i32, i32),
        _: &[Rectangle<i32, Logical>],
    ) -> Point<i32, Logical> {
        let x = self.placed * 300;
        self.placed += 1;
        Point::from((x, 0))
    }

    fn arrange(
        &mut self,
        windows: &[(WindowInfo, Rectangle<i32, Logical>)],
        _: &[Rectangle<i32, Logical>],
    ) -> Option<Vec<WindowPlacement>> {
        // Packed left to right by id, so closing one closes the gap.
        let mut ids: Vec<u64> = windows.iter().map(|(info, _)| info.id).collect();
        ids.sort_unstable();
        self.placed = i32::try_from(ids.len()).unwrap();
        Some(
            ids.into_iter()
                .zip(0..)
                .map(|(id, column)| WindowPlacement {
                    id,
                    location: Point::from((column * 300, 0)),
                    size: None,
                    clip: None,
                    fullscreen: None,
                })
                .collect(),
        )
    }
}

/// An open launcher holds the keyboard; a press into a window that is not the focused one closes
/// it, and that window takes the keyboard and the next key, as a person clicking into a text field
/// expects.
#[test]
fn a_click_into_a_window_takes_the_keyboard_from_an_open_launcher() {
    let mut compositor = headless(Box::<Columns>::default());
    let log = Rc::new(RefCell::new(HostLog {
        wants_keyboard: true,
        closes_on_press_elsewhere: true,
        ..HostLog::default()
    }));
    compositor.add_surface(Rc::new(RefCell::new(Square::new(
        (500, 400, 40, 40),
        [0, 255, 0, 255],
        Rc::clone(&log),
    ))));
    let mut left = mapped_client(&mut compositor, "left", (250, 200), [255, 0, 0, 255]);
    let mut right = mapped_client(&mut compositor, "right", (250, 200), [0, 0, 255, 255]);
    pump(
        &mut compositor,
        &mut [&mut left, &mut right],
        |_, clients| !clients[0].seen.keyboard_focused && !clients[1].seen.keyboard_focused,
    );

    click(&mut compositor, 100.0, 100.0);
    assert!(!log.borrow().wants_keyboard, "the launcher closed");
    press_keys(&mut compositor, &[KEY_A]);
    pump(
        &mut compositor,
        &mut [&mut left, &mut right],
        |_, clients| clients[0].seen.keys.len() == 2,
    );
    assert!(left.seen.keyboard_focused);
    assert!(!right.seen.keyboard_focused);
    assert_eq!(left.seen.keys, vec![(KEY_A, true), (KEY_A, false)]);
    assert!(right.seen.keys.is_empty());
    assert!(
        log.borrow().keys.is_empty(),
        "the closed launcher heard no key"
    );
    assert_eq!(
        compositor
            .focused_window()
            .and_then(|info| info.app_id)
            .as_deref(),
        Some("left")
    );
}

/// The desktop's own key surface, as the session's is: it answers Super+X wherever the keyboard is,
/// unless a client holds the desktop's shortcuts.
struct Chords {
    log: Rc<RefCell<HostLog>>,
}

impl ShellSurface for Chords {
    fn layers(&self) -> Vec<SurfaceLayer> {
        Vec::new()
    }

    fn accepts_pointer(&self, _x: f64, _y: f64) -> bool {
        false
    }

    fn pointer_motion(&mut self, _x: f64, _y: f64) {}

    fn pointer_button(&mut self, _button: u32, _pressed: bool) {}

    fn claim_key(&mut self, key: &SurfaceKey, _locked: bool, inhibited: bool) -> KeyClaim {
        if key.keycode != KEY_X || !key.modifiers.logo {
            return KeyClaim::Pass;
        }
        self.log.borrow_mut().taken.push((key.keycode, inhibited));
        if inhibited {
            KeyClaim::Pass
        } else {
            KeyClaim::Take
        }
    }

    fn key(&mut self, key: &SurfaceKey) {
        self.log.borrow_mut().keys.push(key.clone());
    }
}

#[test]
fn a_surface_that_wants_the_keyboard_takes_keys_from_the_focused_window() {
    let mut compositor = headless(Box::new(StackPolicy));
    let log = Rc::new(RefCell::new(HostLog::default()));
    compositor.add_surface(Rc::new(RefCell::new(Square::new(
        (0, 0, 10, 10),
        [0, 255, 0, 255],
        Rc::clone(&log),
    ))));
    let mut client = mapped_client(&mut compositor, "typing", (200, 100), [255, 0, 0, 255]);

    log.borrow_mut().wants_keyboard = true;
    compositor
        .input(InputEvent::Key {
            keycode: KEY_A,
            pressed: true,
        })
        .unwrap();
    compositor
        .input(InputEvent::Key {
            keycode: KEY_A,
            pressed: false,
        })
        .unwrap();
    // The window is left while the surface holds the keys: it draws no caret and repeats nothing.
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        !clients[0].seen.keyboard_focused
    });
    assert_eq!(
        compositor
            .focused_window()
            .and_then(|info| info.app_id)
            .as_deref(),
        Some("typing"),
        "the window stays the one in front"
    );
    let keys = log.borrow().keys.clone();
    assert_eq!(keys.len(), 2);
    assert_eq!(
        (keys[0].keycode, keys[0].pressed, keys[0].text.as_deref()),
        (KEY_A, true, Some("a"))
    );
    assert_eq!(keys[0].keysym, 0x61, "XK_a");
    assert!(!keys[1].pressed);
    assert!(client.seen.keys.is_empty());

    log.borrow_mut().wants_keyboard = false;
    compositor
        .input(InputEvent::Key {
            keycode: KEY_A,
            pressed: true,
        })
        .unwrap();
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.keys.len() == 1
    });
    assert!(client.seen.keyboard_focused, "the window has the keys back");
    assert_eq!(log.borrow().keys.len(), 2);
}

#[test]
fn a_press_on_the_shells_own_surface_is_the_persons_and_what_it_does_names_it() {
    let mut compositor = headless(Box::new(StackPolicy));
    let log = Rc::new(RefCell::new(HostLog::default()));
    compositor.add_surface(Rc::new(RefCell::new(Square::new(
        (300, 220, 40, 40),
        [0, 255, 0, 255],
        Rc::clone(&log),
    ))));
    compositor.draw_frame().expect("a frame");
    compositor
        .input(InputEvent::PointerMotion { x: 320.0, y: 240.0 })
        .unwrap();
    for pressed in [true, false] {
        compositor
            .input(InputEvent::PointerButton {
                button: BTN_LEFT,
                pressed,
            })
            .unwrap();
    }
    let presses = compositor.person_presses().take();
    let [
        PersonPress {
            window: tilo_compositor::presses::SHELL,
            serial,
            at: None,
        },
    ] = presses[..]
    else {
        panic!("one press on the shell's own surfaces, at no window's point: {presses:?}");
    };
    assert_eq!(
        log.borrow().handled,
        [Some(serial), Some(serial)],
        "a row acts on the press or on the release that completes it: both are that press's"
    );

    // A key the surface takes (the palette's Enter, a shortcut) is the person's press there too.
    log.borrow_mut().wants_keyboard = true;
    log.borrow_mut().handled.clear();
    compositor
        .input(InputEvent::Key {
            keycode: KEY_A,
            pressed: true,
        })
        .unwrap();
    let presses = compositor.person_presses().take();
    let [
        PersonPress {
            window: tilo_compositor::presses::SHELL,
            serial: typed,
            at: None,
        },
    ] = presses[..]
    else {
        panic!("the key is a press on the shell's own surfaces: {presses:?}");
    };
    assert_ne!(typed, serial, "each press has its own serial");
    assert_eq!(log.borrow().handled, [Some(typed)]);
    assert_eq!(
        tilo_session_surface::surface::handled_press(),
        None,
        "nothing after the press acts on it"
    );
}

#[test]
fn surfaces_draw_above_windows_and_take_the_pointer_over_them() {
    let mut compositor = headless(Box::new(StackPolicy));
    let log = Rc::new(RefCell::new(HostLog::default()));
    compositor.add_surface(Rc::new(RefCell::new(Square::new(
        (300, 220, 40, 40),
        [0, 255, 0, 255],
        Rc::clone(&log),
    ))));
    let mut client = mapped_client(&mut compositor, "under", (200, 100), [255, 0, 0, 255]);

    compositor.draw_frame().expect("a frame");
    let frame = compositor.screenshot("HEADLESS-1").unwrap();
    assert_eq!(
        frame.pixel(320, 240),
        Some([0, 255, 0, 255]),
        "surface layer on top"
    );
    assert_eq!(
        frame.pixel(250, 200),
        Some([255, 0, 0, 255]),
        "window beside it"
    );

    compositor
        .input(InputEvent::PointerMotion { x: 320.0, y: 240.0 })
        .unwrap();
    compositor
        .input(InputEvent::PointerButton {
            button: BTN_LEFT,
            pressed: true,
        })
        .unwrap();
    pump(&mut compositor, &mut [&mut client], |_, _| true);
    assert_eq!(log.borrow().motions, vec![(320.0, 240.0)]);
    assert_eq!(log.borrow().buttons, vec![(BTN_LEFT, true)]);
    assert!(!client.seen.pointer_inside);
    assert!(client.seen.buttons.is_empty());

    // While the press lasts the surface keeps the pointer, over the window too, as a window keeps
    // the pointer it was pressed in.
    compositor
        .input(InputEvent::PointerMotion { x: 250.0, y: 200.0 })
        .unwrap();
    assert_eq!(log.borrow().motions.last(), Some(&(250.0, 200.0)));
    compositor
        .input(InputEvent::PointerButton {
            button: BTN_LEFT,
            pressed: false,
        })
        .unwrap();
    assert_eq!(
        log.borrow().buttons,
        vec![(BTN_LEFT, true), (BTN_LEFT, false)]
    );

    // Once it ends, moving onto the window hands the pointer back.
    compositor
        .input(InputEvent::PointerMotion { x: 251.0, y: 200.0 })
        .unwrap();
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.pointer_inside
    });
    assert_eq!(log.borrow().left, 1);
    assert!(client.seen.buttons.is_empty());
}

/// The shell is behind the client. A card and a decorative layer both rise
/// over the client, but only the card can take its local press.
#[test]
fn a_banner_above_a_window_takes_only_its_own_press() {
    struct Desktop(Square, Square);

    impl ShellSurface for Desktop {
        fn layers(&self) -> Vec<SurfaceLayer> {
            let mut layers = self.0.layers();
            layers.extend(self.1.layers());
            for layer in &mut layers {
                layer.over_windows = true;
            }
            layers
        }

        fn below_windows(&self) -> bool {
            true
        }

        fn accepts_pointer(&self, _x: f64, _y: f64) -> bool {
            true
        }

        fn accepts_over_windows(&self, x: f64, y: f64) -> bool {
            self.0.accepts_pointer(x, y)
        }

        fn pointer_motion(&mut self, x: f64, y: f64) {
            self.0.pointer_motion(x, y);
        }

        fn pointer_button(&mut self, button: u32, pressed: bool) {
            self.0.pointer_button(button, pressed);
        }
    }

    let mut compositor = headless(Box::new(StackPolicy));
    let log = Rc::new(RefCell::new(HostLog::default()));
    let card = Square::new((300, 220, 40, 40), [0, 255, 0, 255], Rc::clone(&log));
    let readout = Square::new((240, 220, 40, 40), [0, 0, 255, 255], Rc::clone(&log));
    compositor.add_surface(Rc::new(RefCell::new(Desktop(card, readout))));
    let mut client = mapped_client(&mut compositor, "writing", (200, 100), [255, 0, 0, 255]);

    assert_eq!(shown(&mut compositor, 320, 240), Some([0, 255, 0, 255]));
    assert_eq!(shown(&mut compositor, 260, 240), Some([0, 0, 255, 255]));
    assert_eq!(shown(&mut compositor, 290, 240), Some([255, 0, 0, 255]));
    click(&mut compositor, 320.0, 240.0);
    assert_eq!(log.borrow().buttons, [(BTN_LEFT, true), (BTN_LEFT, false)]);
    click(&mut compositor, 260.0, 240.0);
    click(&mut compositor, 290.0, 240.0);
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.buttons.len() >= 4
    });
    assert_eq!(client.seen.buttons.len(), 4);
    assert_eq!(log.borrow().buttons.len(), 2);

    compositor.lock_now().expect("lock");
    assert_eq!(shown(&mut compositor, 320, 240), Some(BACKGROUND));
    click(&mut compositor, 320.0, 240.0);
    assert_eq!(log.borrow().buttons.len(), 2, "the lock keeps the press");
}

#[test]
fn a_surface_apps_drag_carries_its_icon_under_the_pointer() {
    let mut compositor = headless(Box::new(StackPolicy));
    let log = Rc::new(RefCell::new(HostLog::default()));
    compositor.add_surface(Rc::new(RefCell::new(Square::new(
        (0, 0, 40, 40),
        [0, 255, 0, 255],
        Rc::clone(&log),
    ))));
    assert_eq!(shown(&mut compositor, 10, 10), Some([0, 255, 0, 255]));

    // A 20x20 yellow icon (a frame's pixels are RGBA), its hotspot two pixels in from its top left.
    let icon = SurfaceFrame::from_pixels((20, 20), [255, 255, 0, 255].repeat(20 * 20));
    compositor
        .input(InputEvent::PointerMotion { x: 5.0, y: 5.0 })
        .unwrap();
    assert!(
        compositor
            .start_surface_drag(SurfaceDrag {
                offer: vec![("text/plain".into(), b"dragged".to_vec())],
                icon: Some((icon, (2, 2))),
            })
            .unwrap(),
        "the surface app's drag starts"
    );
    assert_eq!(
        shown(&mut compositor, 10, 10),
        Some([255, 255, 0, 255]),
        "the icon hangs off the pointer at its hotspot"
    );
    assert_eq!(shown(&mut compositor, 2, 2), Some([0, 255, 0, 255]));

    // It follows the pointer.
    compositor
        .input(InputEvent::PointerMotion { x: 100.0, y: 100.0 })
        .unwrap();
    assert_eq!(shown(&mut compositor, 110, 110), Some([255, 255, 0, 255]));
    assert_eq!(shown(&mut compositor, 10, 10), Some([0, 255, 0, 255]));

    // The drop ends it, icon and all.
    compositor
        .input(InputEvent::PointerButton {
            button: BTN_LEFT,
            pressed: false,
        })
        .unwrap();
    assert_eq!(shown(&mut compositor, 110, 110), Some(BACKGROUND));
}

/// Floating windows; takes touchpad gestures when `claims` , and records what reached it.
struct Desktop {
    claims: bool,
    gestures: Rc<RefCell<Vec<GestureEvent>>>,
    switches: Rc<RefCell<Vec<(Switch, bool)>>>,
}

impl WindowPolicy for Desktop {
    fn initial_size(
        &mut self,
        window: &WindowInfo,
        outputs: &[Rectangle<i32, Logical>],
    ) -> Option<(i32, i32)> {
        StackPolicy.initial_size(window, outputs)
    }

    fn place(
        &mut self,
        window: &WindowInfo,
        size: (i32, i32),
        outputs: &[Rectangle<i32, Logical>],
    ) -> Point<i32, Logical> {
        StackPolicy.place(window, size, outputs)
    }

    fn gesture(&mut self, gesture: &GestureEvent) -> bool {
        self.gestures.borrow_mut().push(*gesture);
        self.claims
    }

    fn switch(&mut self, switch: Switch, on: bool) {
        self.switches.borrow_mut().push((switch, on));
    }
}

#[test]
fn gestures_of_three_fingers_are_offered_to_the_desktop() {
    let swipe = |fingers| {
        [
            GestureEvent::SwipeBegin { fingers },
            GestureEvent::SwipeUpdate { dx: 0.0, dy: -40.0 },
            GestureEvent::SwipeEnd { cancelled: false },
        ]
    };
    for claims in [true, false] {
        let gestures = Rc::new(RefCell::new(Vec::new()));
        let switches = Rc::new(RefCell::new(Vec::new()));
        let mut compositor = headless(Box::new(Desktop {
            claims,
            gestures: Rc::clone(&gestures),
            switches: Rc::clone(&switches),
        }));
        for event in swipe(2).into_iter().chain(swipe(3)) {
            compositor.input(InputEvent::Gesture(event)).unwrap();
        }
        let expected: Vec<GestureEvent> = if claims {
            swipe(3).to_vec()
        } else {
            // Asked at the begin; declined, the rest goes to clients.
            vec![GestureEvent::SwipeBegin { fingers: 3 }]
        };
        assert_eq!(
            *gestures.borrow(),
            expected,
            "two fingers stay the client's"
        );

        compositor
            .input(InputEvent::Switch {
                switch: Switch::Lid,
                on: true,
            })
            .unwrap();
        assert_eq!(*switches.borrow(), [(Switch::Lid, true)]);
    }
}

#[test]
fn a_pen_is_a_pointer_to_apps_without_tablet_support() {
    use smithay::backend::input::{TabletToolCapabilities, TabletToolDescriptor, TabletToolType};
    use smithay::wayland::tablet_manager::TabletDescriptor;

    let mut compositor = headless(Box::new(StackPolicy));
    let mut client = mapped_client(&mut compositor, "drawn-on", (200, 100), [255, 0, 0, 255]);
    let pen = |phase| {
        InputEvent::Tablet(TabletEvent {
            tablet: TabletDescriptor {
                name: "Pen tablet".into(),
                usb_id: Some((0x056a, 0x0374)),
                syspath: None,
            },
            tool: TabletToolDescriptor {
                tool_type: TabletToolType::Pen,
                hardware_serial: 7,
                hardware_id_wacom: 0x802,
                capabilities: TabletToolCapabilities::PRESSURE,
            },
            phase,
            x: 300.0,
            y: 240.0,
            pressure: 0.5,
            distance: 0.0,
            tilt: (0.0, 0.0),
            rotation: 0.0,
            slider: 0.0,
            wheel: (0.0, 0),
            as_pointer: false,
            tip_button: Some(BTN_LEFT),
        })
    };
    for phase in [
        TabletPhase::ProximityIn,
        TabletPhase::TipDown,
        TabletPhase::TipUp,
        TabletPhase::Button {
            button: 0x14b,
            pressed: true,
        },
        TabletPhase::ProximityOut,
    ] {
        compositor.input(pen(phase)).unwrap();
    }
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.buttons.len() >= 3
    });
    assert!(client.seen.pointer_inside);
    assert_eq!(
        client.seen.buttons,
        [(BTN_LEFT, true), (BTN_LEFT, false), (0x111, true)],
        "the tip is the primary button, the lower barrel button the secondary"
    );
}

/// `at` as a pixel column, the positions these tests use being whole numbers.
fn pixel(at: f64) -> u32 {
    u32::try_from(at as i64).expect("a whole pixel")
}

/// A pen at `(x, y)` with the tool `serial` identifies, in `phase`.
fn pen_input(phase: TabletPhase, x: f64, y: f64, serial: u64, id_wacom: u64) -> InputEvent {
    use smithay::backend::input::{TabletToolCapabilities, TabletToolDescriptor, TabletToolType};
    use smithay::wayland::tablet_manager::TabletDescriptor;

    InputEvent::Tablet(TabletEvent {
        tablet: TabletDescriptor {
            name: "Pen tablet".into(),
            usb_id: Some((0x056a, 0x0374)),
            syspath: None,
        },
        tool: TabletToolDescriptor {
            tool_type: TabletToolType::Pen,
            hardware_serial: serial,
            hardware_id_wacom: id_wacom,
            capabilities: TabletToolCapabilities::empty(),
        },
        phase,
        x,
        y,
        pressure: 0.0,
        distance: 0.0,
        tilt: (0.0, 0.0),
        rotation: 0.0,
        slider: 0.0,
        wheel: (0.0, 0),
        as_pointer: false,
        tip_button: Some(BTN_LEFT),
    })
}

#[test]
fn a_tools_hardware_identity_reaches_its_client_whole() {
    let mut compositor = headless(Box::new(StackPolicy));
    let mut client = mapped_client(&mut compositor, "painter", (200, 100), [0, 255, 0, 255]);
    let seat = client.seen.seat.clone().expect("wl_seat");
    client
        .seen
        .tablet_manager
        .as_ref()
        .expect("zwp_tablet_manager_v2")
        .get_tablet_seat(&seat, &client.queue.handle(), ());
    pump(&mut compositor, &mut [&mut client], |_, _| true);
    let (_, (x, y, w, h)) = compositor.windows()[0].clone();
    compositor
        .input(pen_input(
            TabletPhase::ProximityIn,
            f64::from(x + w / 2),
            f64::from(y + h / 2),
            0x1_2345_6789,
            0x2_0000_0802,
        ))
        .unwrap();
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.tool_entered
    });
    assert_eq!(
        client.seen.tool_serial,
        Some((0x1, 0x2345_6789)),
        "the tool's hardware serial reaches the client as two words, whole"
    );
    assert_eq!(
        client.seen.tool_wacom_id,
        Some((0x2, 0x0000_0802)),
        "and its Wacom id"
    );
}

#[test]
fn a_pens_cursor_is_drawn_where_the_pen_is_and_hides_when_it_leaves() {
    use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::Shape;

    const GREEN: [u8; 4] = [0, 255, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];
    const RED: [u8; 4] = [255, 0, 0, 255];

    let mut compositor = headless(Box::new(StackPolicy));
    let mut client = mapped_client(&mut compositor, "painter", (200, 100), GREEN);
    let seat = client.seen.seat.clone().expect("wl_seat");
    client
        .seen
        .tablet_manager
        .as_ref()
        .expect("zwp_tablet_manager_v2")
        .get_tablet_seat(&seat, &client.queue.handle(), ());
    pump(&mut compositor, &mut [&mut client], |_, _| true);
    let (_, (x, y, w, h)) = compositor.windows()[0].clone();
    let (x, y) = (f64::from(x + w / 2), f64::from(y + h / 2));

    // The pen enters a window of a client that takes tablets: its tool's cursor is a surface
    // of its own, drawn where the pen is.
    compositor
        .input(pen_input(
            TabletPhase::ProximityIn,
            x,
            y,
            0x1_2345_6789,
            0x2_0000_0802,
        ))
        .unwrap();
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.tool_entered
    });
    let cursor = client.tool_cursor(8, BLUE);
    client.set_tool_cursor(&cursor, (0, 0));
    crate::harness::settle(&mut compositor, &mut client);
    assert_eq!(
        shown_with_cursor(&mut compositor, pixel(x), pixel(y)),
        Some(BLUE),
        "the pen's cursor is drawn at the pen"
    );

    // A named shape replaces it: what the theme draws for the shape is there, not the window.
    client.set_tool_shape(Shape::Crosshair);
    crate::harness::settle(&mut compositor, &mut client);
    assert_ne!(
        shown_with_cursor(&mut compositor, pixel(x), pixel(y)),
        Some(GREEN),
        "the named shape is drawn"
    );

    // A second tool has a cursor of its own, drawn at its own place.
    let (ex, ey) = (x - f64::from(w) / 4.0, y);
    compositor
        .input(pen_input(TabletPhase::ProximityIn, ex, ey, 0x99, 0x803))
        .unwrap();
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.tablet_tools.len() == 2 && clients[0].seen.tool_entered
    });
    let eraser = client.tool_cursor(8, RED);
    client.set_tool_cursor(&eraser, (0, 0));
    crate::harness::settle(&mut compositor, &mut client);
    assert_eq!(
        shown_with_cursor(&mut compositor, pixel(ex), pixel(ey)),
        Some(RED),
        "the second tool draws its own cursor"
    );
    assert_ne!(
        shown_with_cursor(&mut compositor, pixel(x), pixel(y)),
        Some(RED),
        "the first tool's cursor is still its own"
    );

    // The pen leaving takes only its tool's cursor away.
    compositor
        .input(pen_input(TabletPhase::ProximityOut, ex, ey, 0x99, 0x803))
        .unwrap();
    crate::harness::settle(&mut compositor, &mut client);
    assert_eq!(
        shown_with_cursor(&mut compositor, pixel(ex), pixel(ey)),
        Some(GREEN),
        "the tool that left draws nothing"
    );
}

#[test]
fn a_tablet_pad_follows_the_keyboard_focus_to_a_client_that_takes_tablets() {
    use smithay::wayland::tablet_manager::{
        TabletDescriptor, TabletPadDescriptor, TabletPadGroupDescriptor,
    };

    let mut compositor = headless(Box::new(StackPolicy));
    let mut client = mapped_client(&mut compositor, "painter", (200, 100), [255, 0, 0, 255]);
    let seat = client.seen.seat.clone().unwrap();
    client
        .seen
        .tablet_manager
        .as_ref()
        .expect("zwp_tablet_manager_v2")
        .get_tablet_seat(&seat, &client.queue.handle(), ());
    pump(&mut compositor, &mut [&mut client], |_, _| true);

    let pad = |action| {
        InputEvent::TabletPad(TabletPadEvent {
            pad: TabletPadDescriptor {
                name: "Pen tablet Pad".into(),
                syspath: None,
                buttons: 4,
                groups: vec![TabletPadGroupDescriptor {
                    buttons: vec![0, 1, 2, 3],
                    rings: vec![0],
                    strips: Vec::new(),
                    modes: 2,
                }],
            },
            tablet: TabletDescriptor {
                name: "Pen tablet".into(),
                usb_id: Some((0x056a, 0x0374)),
                syspath: None,
            },
            action,
        })
    };
    for action in [
        PadAction::Added,
        PadAction::Mode { group: 0, mode: 1 },
        PadAction::Button {
            button: 2,
            pressed: true,
        },
        PadAction::Ring {
            ring: 0,
            degrees: Some(90.0),
        },
        PadAction::Ring {
            ring: 0,
            degrees: None,
        },
    ] {
        compositor.input(pad(action)).unwrap();
    }
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.pad.last().map(String::as_str) == Some("ring stop")
    });
    assert_eq!(
        client.seen.pad,
        [
            "added",
            "group",
            "buttons 4",
            "done",
            "enter",
            "mode 0",
            "mode 1",
            "button 2 pressed",
            "ring 90",
            "ring stop",
        ],
        "the pad is announced, enters the focused window and its events follow"
    );
    assert_eq!(
        client.seen.pad_surface, client.surface,
        "the pad entered the window with the keyboard focus"
    );

    compositor.input(pad(PadAction::Removed)).unwrap();
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.pad.last().map(String::as_str) == Some("removed")
    });
}

/// An event of a pad whose buttons 0 to 2 and ring switch modes together, two of them, and whose
/// button 3, in no group, switches them.
fn mapped_pad(action: PadAction) -> InputEvent {
    use smithay::wayland::tablet_manager::{
        TabletDescriptor, TabletPadDescriptor, TabletPadGroupDescriptor,
    };
    InputEvent::TabletPad(TabletPadEvent {
        pad: TabletPadDescriptor {
            name: "Pen tablet Pad".into(),
            syspath: None,
            buttons: 4,
            groups: vec![TabletPadGroupDescriptor {
                buttons: vec![0, 1, 2],
                rings: vec![0],
                strips: Vec::new(),
                modes: 2,
            }],
        },
        tablet: TabletDescriptor {
            name: "Pen tablet".into(),
            usb_id: Some((0x056a, 0x0374)),
            syspath: None,
        },
        action,
    })
}

/// While the person holds a pad's map button or one of its mode buttons, the pad's map stands: the
/// mode each group is in and what the focused tablet-aware app says its controls do, a label naming
/// an older serial left out. A mode switch asks the app for new labels, so the old ones go; letting
/// go of the button, or unplugging the pad, takes the map down.
#[test]
fn the_maps_labels_go_when_the_keyboard_leaves_the_app_that_gave_them() {
    use tilo_compositor::TabletPadControl;

    let mut compositor = headless(Box::new(StackPolicy));
    let mut painter = mapped_client(&mut compositor, "painter", (200, 100), [255, 0, 0, 255]);
    let seat = painter.seen.seat.clone().unwrap();
    painter
        .seen
        .tablet_manager
        .as_ref()
        .expect("zwp_tablet_manager_v2")
        .get_tablet_seat(&seat, &painter.queue.handle(), ());
    pump(&mut compositor, &mut [&mut painter], |_, _| true);
    compositor.input(mapped_pad(PadAction::Added)).unwrap();
    pump(&mut compositor, &mut [&mut painter], |_, clients| {
        clients[0].seen.pad_object.is_some() && !clients[0].seen.pad_rings.is_empty()
    });
    compositor
        .input(mapped_pad(PadAction::ShowMap {
            button: 2,
            held: true,
        }))
        .unwrap();
    let object = painter.seen.pad_object.clone().unwrap();
    object.set_feedback(0, "Undo".into(), painter.seen.pad_serial);
    pump(&mut compositor, &mut [&mut painter], |compositor, _| {
        compositor
            .pad_map()
            .is_some_and(|map| map.labels == [(TabletPadControl::Button(0), "Undo".to_owned())])
    });

    // Another window takes the keyboard: the map no longer says what the painter's buttons do.
    let mut other = mapped_client(&mut compositor, "notes", (200, 100), [0, 0, 255, 255]);
    pump(
        &mut compositor,
        &mut [&mut painter, &mut other],
        |_, clients| clients[1].seen.keyboard_focused && !clients[0].seen.keyboard_focused,
    );
    pump(
        &mut compositor,
        &mut [&mut painter, &mut other],
        |compositor, _| {
            compositor
                .pad_map()
                .is_some_and(|map| map.labels.is_empty() && !map.app_focused)
        },
    );

    // Back on the painter, what it said before is for a focus it no longer has.
    // The painter takes the keyboard back when the person clicks it, alone again at the
    // middle of the display.
    drop(other);

    pump(&mut compositor, &mut [&mut painter], |compositor, _| {
        compositor.windows().len() == 1
    });
    compositor
        .input(InputEvent::PointerMotion { x: 320.0, y: 240.0 })
        .unwrap();
    for pressed in [true, false] {
        compositor
            .input(InputEvent::PointerButton {
                button: BTN_LEFT,
                pressed,
            })
            .unwrap();
    }

    pump(&mut compositor, &mut [&mut painter], |_, clients| {
        clients[0].seen.keyboard_focused
    });

    pump(&mut compositor, &mut [&mut painter], |compositor, _| {
        compositor.pad_map().is_some_and(|map| map.app_focused)
    });
    assert!(
        compositor.pad_map().unwrap().labels.is_empty(),
        "the painter names its controls again before the map shows its words"
    );
}

#[test]
fn a_held_map_or_mode_button_shows_the_pad_map_with_the_focused_apps_labels() {
    use tilo_compositor::TabletPadControl;

    let mut compositor = headless(Box::new(StackPolicy));
    let mut client = mapped_client(&mut compositor, "painter", (200, 100), [255, 0, 0, 255]);
    let seat = client.seen.seat.clone().unwrap();
    client
        .seen
        .tablet_manager
        .as_ref()
        .expect("zwp_tablet_manager_v2")
        .get_tablet_seat(&seat, &client.queue.handle(), ());
    pump(&mut compositor, &mut [&mut client], |_, _| true);

    let pad = mapped_pad;
    compositor.input(pad(PadAction::Added)).unwrap();
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.pad_object.is_some() && !clients[0].seen.pad_rings.is_empty()
    });
    assert_eq!(compositor.pad_map(), None, "nothing held, no map");

    compositor
        .input(pad(PadAction::ShowMap {
            button: 2,
            held: true,
        }))
        .unwrap();
    let serial = client.seen.pad_serial;
    let object = client.seen.pad_object.clone().unwrap();
    let ring = client.seen.pad_rings[0].clone();
    object.set_feedback(0, "Undo".into(), serial);
    object.set_feedback(1, "Stale".into(), serial.wrapping_add(100));
    ring.set_feedback("Brush\nsize".into(), serial);
    pump(&mut compositor, &mut [&mut client], |compositor, _| {
        compositor
            .pad_map()
            .is_some_and(|map| map.labels.len() == 2)
    });
    let map = compositor
        .pad_map()
        .expect("the map stands while its button is held");
    assert_eq!(map.pad.name, "Pen tablet Pad");
    assert_eq!(map.modes, [0]);
    assert!(map.app_focused, "the painter takes the pad");
    assert_eq!(
        map.labels,
        [
            (TabletPadControl::Button(0), "Undo".to_owned()),
            (TabletPadControl::Ring(0), "Brushsize".to_owned()),
        ],
        "the app's labels, a stale serial's left out and control characters dropped"
    );
    assert!(
        !client
            .seen
            .pad
            .iter()
            .any(|line| line.starts_with("button 2")),
        "the map button reaches no app: {:?}",
        client.seen.pad
    );

    compositor
        .input(pad(PadAction::Mode { group: 0, mode: 1 }))
        .unwrap();
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.pad.last().map(String::as_str) == Some("mode 1")
    });
    let map = compositor.pad_map().expect("still held");
    assert_eq!(map.modes, [1]);
    assert!(
        map.labels.is_empty(),
        "a mode switch takes the group's labels away"
    );
    object.set_feedback(0, "Redo".into(), client.seen.pad_serial);
    pump(&mut compositor, &mut [&mut client], |compositor, _| {
        compositor
            .pad_map()
            .is_some_and(|map| map.labels == [(TabletPadControl::Button(0), "Redo".to_owned())])
    });

    compositor
        .input(pad(PadAction::ShowMap {
            button: 2,
            held: false,
        }))
        .unwrap();
    assert_eq!(compositor.pad_map(), None, "letting go takes the map down");

    // A mode button holds it up too, and still reaches the app.
    compositor
        .input(pad(PadAction::Button {
            button: 3,
            pressed: true,
        }))
        .unwrap();
    assert!(
        compositor.pad_map().is_some(),
        "a held mode button shows the map"
    );
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.pad.last().map(String::as_str) == Some("button 3 pressed")
    });
    compositor.input(pad(PadAction::Removed)).unwrap();
    assert_eq!(compositor.pad_map(), None, "an unplugged pad has no map");
}

#[test]
fn a_surface_below_the_windows_shows_and_takes_the_pointer_only_around_them() {
    let mut compositor = headless(Box::new(StackPolicy));
    let log = Rc::new(RefCell::new(HostLog::default()));
    compositor.add_surface(Rc::new(RefCell::new(
        Square::new((0, 0, 640, 480), [0, 0, 255, 255], Rc::clone(&log)).below(),
    )));
    let mut client = mapped_client(&mut compositor, "over", (200, 100), [255, 0, 0, 255]);

    compositor.draw_frame().expect("a frame");
    let frame = compositor.screenshot("HEADLESS-1").unwrap();
    assert_eq!(
        frame.pixel(320, 240),
        Some([255, 0, 0, 255]),
        "the window on top"
    );
    assert_eq!(
        frame.pixel(10, 10),
        Some([0, 0, 255, 255]),
        "the desktop around it"
    );

    compositor
        .input(InputEvent::PointerMotion { x: 320.0, y: 240.0 })
        .unwrap();
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.pointer_inside
    });
    assert!(
        log.borrow().motions.is_empty(),
        "over a window the window has it"
    );

    compositor
        .input(InputEvent::PointerMotion { x: 10.0, y: 10.0 })
        .unwrap();
    compositor
        .input(InputEvent::PointerButton {
            button: BTN_LEFT,
            pressed: true,
        })
        .unwrap();
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        !clients[0].seen.pointer_inside
    });
    assert_eq!(log.borrow().motions, vec![(10.0, 10.0)]);
    assert_eq!(log.borrow().buttons, vec![(BTN_LEFT, true)]);
    assert!(client.seen.buttons.is_empty());
}

/// The window behind a floating window's card shows right up to the card, under the shadow the card
/// casts: only the card itself hides it, not the room its shadow takes. So on a display away from
/// the layout's origin too.
#[test]
fn the_window_behind_a_floating_card_shows_under_its_shadow() {
    let mut compositor = Compositor::headless(Box::new(StackPolicy)).expect("compositor");
    let output = OutputConfig::new("HEADLESS-1", 640, 480).at(640, 0);
    compositor.add_output(&output).expect("output");
    // The layout starts at its top left corner, so a display away from it has one beside it.
    let left = OutputConfig::new("HEADLESS-2", 640, 480);
    compositor.add_output(&left).expect("output");
    // The shell draws the windows' own cards, as the session's does.
    compositor.set_window_frame(WindowFrame::corners(0.0));
    let log = Rc::new(RefCell::new(HostLog::default()));
    let square = Square::new((640, 0, 640, 480), [0, 0, 255, 255], Rc::clone(&log));
    compositor.add_surface(Rc::new(RefCell::new(square.below())));
    let _under = mapped_client(&mut compositor, "under", (400, 300), [255, 0, 0, 255]);
    let _float = mapped_client(&mut compositor, "float", (200, 100), [0, 255, 0, 255]);
    let mut windows = compositor.windows();
    let (info, (x, y, w, h)) = windows.pop().expect("the floating window");
    let (_, under) = windows.pop().expect("the window behind");
    // The card stands 10 px round the window and casts a soft shadow.
    let card = (x - 10, y - 10, w + 20, h + 20);
    log.borrow_mut().covers.push(WindowCover {
        window: info.id,
        rect: card,
        shadows: vec![WindowFrame {
            radius: 0.0,
            shadow: Some(Shadow {
                offset_y: 0.0,
                blur: 16.0,
                rgba: [0, 0, 0, 128],
            }),
            edge: None,
        }],
    });
    compositor.draw_frame().expect("a frame");
    let frame = compositor.screenshot("HEADLESS-1").unwrap();
    let pixel = |px: i32, py: i32| {
        frame
            .pixel((px - 640).unsigned_abs(), py.unsigned_abs())
            .expect("on the output")
    };
    let (px, py) = (card.0 - 3, y + h / 2);
    assert!(
        px > under.0 + 16 && py > under.1 + 16 && py < under.1 + under.3 - 16,
        "the point beside the card is on the window behind: {under:?} {card:?}"
    );
    let beside = pixel(px, py);
    assert!(
        beside[1] == 0 && beside[2] == 0 && beside[0] > 100 && beside[0] < 240,
        "beside the card the window behind shows, darkened by the shadow: {beside:?}"
    );
    assert_eq!(
        pixel(card.0 + 3, py),
        [0, 0, 255, 255],
        "the card over the window behind"
    );
    let far = pixel(under.0 + 20, under.1 + under.3 - 20);
    assert_eq!(
        far,
        [255, 0, 0, 255],
        "away from the card it stands as it is"
    );
}

/// Floating windows stand in the order the shell stacks their cards, whatever order they opened in:
/// the card the shell draws on top is the one whose window shows.
#[test]
fn floating_windows_stand_as_the_shell_stacks_their_cards() {
    let mut compositor = Compositor::headless(Box::new(StackPolicy)).expect("compositor");
    compositor
        .add_output(&OutputConfig::new("HEADLESS-1", 640, 480))
        .expect("output");
    compositor.set_window_frame(WindowFrame::corners(0.0));
    let log = Rc::new(RefCell::new(HostLog::default()));
    let square = Square::new((0, 0, 640, 480), [0, 0, 255, 255], Rc::clone(&log));
    compositor.add_surface(Rc::new(RefCell::new(square.below())));
    let _first = mapped_client(&mut compositor, "first", (200, 100), [0, 255, 0, 255]);
    let _second = mapped_client(&mut compositor, "second", (200, 100), [255, 255, 0, 255]);
    let windows = compositor.windows();
    let card = |(id, (x, y, w, h)): &(WindowInfo, (i32, i32, i32, i32))| WindowCover {
        window: id.id,
        rect: (*x, *y, *w, *h),
        shadows: Vec::new(),
    };
    // The shell draws the second window's card first and the first's over it.
    log.borrow_mut().covers = vec![card(&windows[1]), card(&windows[0])];
    compositor.draw_frame().expect("a frame");
    let frame = compositor.screenshot("HEADLESS-1").unwrap();
    let (_, (x, y, w, h)) = windows[0];
    assert_eq!(
        frame.pixel((x + w / 2).unsigned_abs(), (y + h / 2).unsigned_abs()),
        Some([0, 255, 0, 255]),
        "the first window, whose card is on top, shows: {windows:?}"
    );
}

/// A floating stack whose focus and closes a test sets, as a desktop's own controls would.
#[derive(Default)]
struct Steered {
    focus: Rc<RefCell<Option<u64>>>,
    closes: Rc<RefCell<Vec<u64>>>,
}

impl WindowPolicy for Steered {
    fn initial_size(
        &mut self,
        window: &WindowInfo,
        outputs: &[Rectangle<i32, Logical>],
    ) -> Option<(i32, i32)> {
        StackPolicy.initial_size(window, outputs)
    }

    fn place(
        &mut self,
        window: &WindowInfo,
        size: (i32, i32),
        outputs: &[Rectangle<i32, Logical>],
    ) -> Point<i32, Logical> {
        StackPolicy.place(window, size, outputs)
    }

    fn focused(&mut self) -> Option<u64> {
        *self.focus.borrow()
    }

    fn take_close_requests(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.closes.borrow_mut())
    }
}

/// How bright a pixel is to the eye, roughly.
fn luma(pixel: [u8; 4]) -> u32 {
    u32::from(pixel[0]) * 3 + u32::from(pixel[1]) * 6 + u32::from(pixel[2])
}

#[test]
fn a_window_is_drawn_with_rounded_corners_and_a_shadow_below_it() {
    let mut compositor = headless(Box::new(StackPolicy));
    let _client = mapped_client(&mut compositor, "red", (200, 100), [255, 0, 0, 255]);
    compositor.draw_frame().expect("a frame");
    let frame = compositor.screenshot("HEADLESS-1").unwrap();
    let pixel = |x, y| frame.pixel(x, y).expect("on the output");
    let red = [255, 0, 0, 255];
    // The window stands at (220, 190) to (420, 290) and the window tile rounds its corners by 14:
    // the corner pixels are not the window's.
    assert_eq!(pixel(320, 240), red, "the middle is the window");
    assert_eq!(pixel(232, 200), red, "just inside the corner");
    assert_ne!(pixel(221, 191), red, "the corner itself is cut");
    assert_eq!(pixel(420 - 12, 290 - 20), red, "inside the far corner");
    // Its shadow falls below it, and the hairline that marks its edge runs just outside it.
    assert!(
        luma(pixel(320, 292)) < luma(BACKGROUND),
        "the shadow darkens the ground below: {:?}",
        pixel(320, 292)
    );
    assert!(
        luma(pixel(219, 240)) > luma(BACKGROUND),
        "the edge is a light hairline: {:?}",
        pixel(219, 240)
    );
    assert!(
        luma(pixel(320, 380)) == luma(BACKGROUND),
        "the shadow does not reach the far side of the output"
    );
}

#[test]
fn a_window_keeps_its_corners_and_shadow_when_its_effect_scales_it() {
    let mut compositor = headless(Box::new(StackPolicy));
    let _client = mapped_client(&mut compositor, "red", (200, 100), [255, 0, 0, 255]);
    let (info, _) = compositor.windows()[0].clone();
    // Twice the size about its centre: (120, 140) to (520, 340).
    compositor.set_window_effect(
        info.id,
        Some(WindowEffect {
            scale: 2.0,
            ..WindowEffect::default()
        }),
    );
    compositor.draw_frame().expect("a frame");
    let frame = compositor.screenshot("HEADLESS-1").unwrap();
    let pixel = |x, y| frame.pixel(x, y).expect("on the output");
    let red = [255, 0, 0, 255];
    assert_eq!(pixel(320, 240), red, "the middle is the window");
    assert_ne!(
        pixel(126, 146),
        red,
        "the corner grows with the window: it is cut 28 px in, not 14"
    );
    assert_eq!(pixel(146, 166), red, "past the cut it is the window");
    assert!(
        luma(pixel(320, 344)) < luma(BACKGROUND),
        "the shadow is twice as far below the grown window: {:?}",
        pixel(320, 344)
    );
}

tilo_test_env::scenario! {
    /// What the desktop asks of how windows are drawn.
    fn the_desktop_draws_windows_with_its_effects_over_a_blurred_backdrop;

    phase the_desktop_moves_scales_and_fades_a_window_without_moving_it;
    {
        let mut compositor = headless(Box::new(StackPolicy));
        let _client = mapped_client(&mut compositor, "red", (200, 100), [255, 0, 0, 255]);
        let (info, rect) = compositor.windows()[0].clone();
        assert_eq!(rect, (220, 190, 200, 100));
        let red = Some([255, 0, 0, 255]);

        compositor.set_window_effect(
            info.id,
            Some(WindowEffect {
                offset: (-200.0, 0.0),
                ..WindowEffect::default()
            }),
        );
        assert_eq!(shown(&mut compositor, 30, 200), red, "drawn moved left");
        assert_eq!(shown(&mut compositor, 400, 200), Some(BACKGROUND));
        assert_eq!(
            compositor.windows()[0].1,
            rect,
            "it still stands where it was"
        );

        compositor.set_window_effect(
            info.id,
            Some(WindowEffect {
                scale: 0.5,
                ..WindowEffect::default()
            }),
        );
        assert_eq!(shown(&mut compositor, 320, 240), red, "the centre stays");
        assert_eq!(
            shown(&mut compositor, 225, 195),
            Some(BACKGROUND),
            "corners shrink in"
        );
        assert_eq!(shown(&mut compositor, 275, 220), red);

        compositor.set_window_effect(
            info.id,
            Some(WindowEffect {
                opacity: 0.5,
                ..WindowEffect::default()
            }),
        );
        let faded = shown(&mut compositor, 320, 240).unwrap();
        assert!(
            faded[0] > 120 && faded[0] < 160,
            "half red over the background: {faded:?}"
        );

        compositor.set_window_effect(info.id, None);
        assert_eq!(shown(&mut compositor, 320, 240), red);
    }

    phase translucent_chrome_is_handed_a_blur_of_what_lies_below_it_when_that_changes;
    {
        let mut compositor = headless(Box::new(StackPolicy));
        let mut client = mapped_client(&mut compositor, "red", (200, 100), [255, 0, 0, 255]);
        // The window covers 220..420 x 190..290: the region's right and lower part is red, the rest
        // background.
        let handed = Rc::new(RefCell::new(Vec::new()));
        compositor.add_surface(Rc::new(RefCell::new(Frosted(Rc::clone(&handed), false))));
        compositor.draw_frame().expect("a frame");
        let first = handed.borrow_mut().pop().flatten().expect("a backdrop");
        assert_eq!(first.texels, (40, 20));
        assert_eq!(first.rgba.len(), 40 * 20 * 4);
        let at = |image: &BackdropImage, x: usize, y: usize| {
            let i = (y * 40 + x) * 4;
            [
                image.rgba[i],
                image.rgba[i + 1],
                image.rgba[i + 2],
                image.rgba[i + 3],
            ]
        };
        let window_texel = at(&first, 35, 15);
        let background_corner = at(&first, 0, 0);
        assert!(
            window_texel[0] > 200 && window_texel[1] < 60,
            "{window_texel:?}"
        );
        assert!(background_corner[0] < 60, "{background_corner:?}");
        let edge = at(&first, 10, 15);
        assert!(
            edge[0] > background_corner[0] + 20 && edge[0] < window_texel[0] - 20,
            "the window's edge is blurred: {edge:?}"
        );

        compositor.draw_frame().expect("a frame");
        assert!(
            handed.borrow().iter().all(Option::is_none),
            "nothing below changed, nothing is drawn again"
        );
        handed.borrow_mut().clear();

        client.show(200, 100, [0, 0, 255, 255]);
        pump(&mut compositor, &mut [&mut client], |_, _| true);
        compositor.draw_frame().expect("a frame");
        let again = handed.borrow_mut().pop().flatten().expect("a new backdrop");
        assert!(at(&again, 35, 15)[2] > 200, "now blue");
    }
}

#[test]
fn a_window_that_closed_is_still_drawn_until_the_desktop_lets_it_go() {
    let mut compositor = headless(Box::new(StackPolicy));
    let mut client = mapped_client(&mut compositor, "red", (200, 100), [255, 0, 0, 255]);
    let (info, rect) = compositor.windows()[0].clone();
    assert_eq!(rect, (220, 190, 200, 100));
    assert_eq!(shown(&mut compositor, 320, 240), Some([255, 0, 0, 255]));

    // The frame kept is the one the window drew last.
    client.show(200, 100, [0, 255, 0, 255]);
    pump(&mut compositor, &mut [&mut client], |_, _| true);
    assert_eq!(shown(&mut compositor, 320, 240), Some([0, 255, 0, 255]));

    client.toplevel.as_ref().unwrap().destroy();
    client.surface.as_ref().unwrap().destroy();
    pump(&mut compositor, &mut [&mut client], |compositor, _| {
        compositor.windows().is_empty()
    });

    // The window left the desktop's windows, and its last frame stays where it stood, kept as an
    // element the desktop animates away.
    let closing = compositor.closing_windows();
    assert_eq!(closing.len(), 1, "one snapshot: {closing:?}");
    assert_eq!(closing[0].0.id, info.id);
    assert_eq!(closing[0].1, rect, "where it stood");
    assert_eq!(
        shown(&mut compositor, 320, 240),
        Some([0, 255, 0, 255]),
        "its last buffer is still drawn"
    );
    assert_ne!(
        shown(&mut compositor, 221, 191).unwrap(),
        [0, 255, 0, 255],
        "and still framed"
    );

    // The close runs like any other window effect.
    compositor.set_window_effect(
        info.id,
        Some(WindowEffect {
            scale: 0.5,
            ..WindowEffect::default()
        }),
    );
    assert_eq!(
        shown(&mut compositor, 320, 240),
        Some([0, 255, 0, 255]),
        "the centre stays"
    );
    assert_ne!(
        shown(&mut compositor, 221, 191).unwrap(),
        [0, 255, 0, 255],
        "it shrinks in"
    );
    compositor.set_window_effect(
        info.id,
        Some(WindowEffect {
            opacity: 0.0,
            ..WindowEffect::default()
        }),
    );
    assert_eq!(
        shown(&mut compositor, 320, 240),
        Some(BACKGROUND),
        "faded out, it is gone"
    );

    // The desktop is done with it.
    compositor.release_snapshot(info.id);
    assert!(compositor.closing_windows().is_empty());
    assert_eq!(shown(&mut compositor, 320, 240), Some(BACKGROUND));
    assert_eq!(shown(&mut compositor, 220, 190), Some(BACKGROUND));
}

#[test]
fn a_closed_window_is_drawn_where_and_as_big_as_it_stood() {
    let mut compositor = Compositor::headless(Box::new(StackPolicy)).unwrap();
    compositor
        .add_output(&OutputConfig::new("HEADLESS-1", 1280, 960).with_scale(2.0))
        .unwrap();
    let mut client = mapped_client(&mut compositor, "blue", (200, 100), [0, 0, 255, 255]);
    let (info, _) = compositor.windows()[0].clone();
    assert_eq!(shown(&mut compositor, 640, 480), Some([0, 0, 255, 255]));

    client.toplevel.as_ref().unwrap().destroy();
    client.surface.as_ref().unwrap().destroy();
    pump(&mut compositor, &mut [&mut client], |compositor, _| {
        compositor.windows().is_empty()
    });
    assert_eq!(compositor.closing_windows().len(), 1);
    assert_eq!(shown(&mut compositor, 640, 480), Some([0, 0, 255, 255]));
    assert_eq!(shown(&mut compositor, 460, 400), Some([0, 0, 255, 255]));
    assert_eq!(shown(&mut compositor, 820, 560), Some([0, 0, 255, 255]));
    assert_eq!(
        shown(&mut compositor, 844, 584),
        Some(BACKGROUND),
        "it is no bigger than it stood"
    );
    compositor.release_snapshot(info.id);
    assert_eq!(shown(&mut compositor, 640, 480), Some(BACKGROUND));
}

/// A surface of translucent material over (200, 180, 80, 40),
/// keeping the backdrops it is handed; under the windows when its flag says so.
struct Frosted(Rc<RefCell<Vec<Option<BackdropImage>>>>, bool);

impl ShellSurface for Frosted {
    fn layers(&self) -> Vec<SurfaceLayer> {
        Vec::new()
    }

    fn below_windows(&self) -> bool {
        self.1
    }

    fn accepts_pointer(&self, _x: f64, _y: f64) -> bool {
        false
    }

    fn pointer_motion(&mut self, _x: f64, _y: f64) {}

    fn pointer_button(&mut self, _button: u32, _pressed: bool) {}

    fn backdrops(&self) -> Vec<BackdropRequest> {
        vec![BackdropRequest {
            rect: (200.0, 180.0, 80.0, 40.0),
            texels: (40, 20),
            blur: 3.0,
        }]
    }

    fn set_backdrops(&mut self, images: Vec<Option<BackdropImage>>) {
        self.0.borrow_mut().extend(images);
    }
}

#[test]
fn a_backdrop_follows_the_effects_the_windows_are_drawn_with() {
    let mut compositor = headless(Box::new(StackPolicy));
    let _client = mapped_client(&mut compositor, "red", (200, 100), [255, 0, 0, 255]);
    let handed = Rc::new(RefCell::new(Vec::new()));
    compositor.add_surface(Rc::new(RefCell::new(Frosted(Rc::clone(&handed), false))));
    compositor.draw_frame().expect("a frame");
    handed.borrow_mut().clear();

    // The desktop slides the window 200 px left: it now covers the left of the surface's
    // region, where nothing stood before.
    let (info, _) = compositor.windows()[0].clone();
    compositor.set_window_effect(
        info.id,
        Some(WindowEffect {
            offset: (-200.0, 0.0),
            ..WindowEffect::default()
        }),
    );
    compositor.draw_frame().expect("a frame");
    let moved = handed
        .borrow_mut()
        .pop()
        .flatten()
        .expect("a backdrop drawn again");
    let at = |x: usize, y: usize| {
        let i = (y * 40 + x) * 4;
        [moved.rgba[i], moved.rgba[i + 1], moved.rgba[i + 2]]
    };
    let inside = at(2, 10);
    let outside = at(35, 10);
    assert!(
        inside[0] > 200 && inside[1] < 60,
        "the moved window lies below the left of it: {inside:?}"
    );
    assert!(outside[0] < 60, "and it left the right of it: {outside:?}");
}

/// A surface under the windows (the shell's screen, whose window frames and bars bend what lies
/// behind them) takes a backdrop of what is under it: the window standing over its region is not
/// in it, as it is in the backdrop of a surface over the windows.
#[test]
fn a_surface_under_the_windows_takes_no_window_into_its_backdrop() {
    for (under, shows_the_window) in [(true, false), (false, true)] {
        let mut compositor = headless(Box::new(StackPolicy));
        let _client = mapped_client(&mut compositor, "red", (200, 100), [255, 0, 0, 255]);
        let handed = Rc::new(RefCell::new(Vec::new()));
        compositor.add_surface(Rc::new(RefCell::new(Frosted(Rc::clone(&handed), under))));
        compositor.draw_frame().expect("a frame");
        let image = handed
            .borrow_mut()
            .pop()
            .flatten()
            .expect("a backdrop drawn");
        // Texel (30, 10) is (260, 200) of the layout, inside the window at (220, 190).
        let i = (10 * 40 + 30) * 4;
        let red = image.rgba[i] > 200 && image.rgba[i + 1] < 60;
        assert_eq!(
            red,
            shows_the_window,
            "under the windows: {under}, texel {:?}",
            &image.rgba[i..i + 4]
        );
    }
}

#[test]
fn a_window_that_asks_to_be_maximized_covers_its_output_and_comes_back() {
    let mut compositor = headless(Box::new(StackPolicy));
    let mut client = mapped_client(&mut compositor, "max", (200, 100), [0, 255, 0, 255]);
    assert_eq!(compositor.windows()[0].1, (220, 190, 200, 100));
    client.toplevel.as_ref().expect("toplevel").set_maximized();
    pump(&mut compositor, &mut [&mut client], |compositor, _| {
        compositor.windows()[0].1.0 == 0
    });
    assert_eq!(compositor.windows()[0].1.1, 0, "at the output's corner");
    client
        .toplevel
        .as_ref()
        .expect("toplevel")
        .unset_maximized();
    pump(&mut compositor, &mut [&mut client], |compositor, _| {
        compositor.windows()[0].1.0 == 220
    });
}

#[test]
fn a_policy_that_declines_fullscreen_keeps_the_window_where_it_is() {
    struct Strips;
    impl WindowPolicy for Strips {
        fn initial_size(
            &mut self,
            _window: &WindowInfo,
            _outputs: &[Rectangle<i32, Logical>],
        ) -> Option<(i32, i32)> {
            None
        }
        fn place(
            &mut self,
            _window: &WindowInfo,
            _size: (i32, i32),
            _outputs: &[Rectangle<i32, Logical>],
        ) -> Point<i32, Logical> {
            Point::from((10, 10))
        }
        fn request(
            &mut self,
            _window: &WindowInfo,
            _request: &tilo_compositor::WindowRequest,
        ) -> bool {
            false
        }
    }
    let mut compositor = headless(Box::new(Strips));
    let mut client = mapped_client(&mut compositor, "full", (200, 100), [0, 255, 0, 255]);
    client
        .toplevel
        .as_ref()
        .expect("toplevel")
        .set_fullscreen(None);
    for _ in 0..20 {
        client.exchange();
        compositor
            .dispatch(Duration::from_millis(2))
            .expect("dispatch");
    }
    assert_eq!(compositor.windows()[0].1, (10, 10, 200, 100));
}

#[test]
fn a_surface_apps_copy_is_offered_under_every_text_name_and_read_back() {
    use std::io::Read as _;
    let mut compositor = headless(Box::new(StackPolicy));
    compositor
        .set_selection(
            tilo_compositor::Selection::Clipboard,
            vec![("text/plain".into(), b"copied".to_vec())],
        )
        .expect("offer");
    let formats = compositor.selection_formats(tilo_compositor::Selection::Clipboard);
    assert_eq!(
        formats.first().map(String::as_str),
        Some("text/plain;charset=utf-8")
    );
    assert!(formats.iter().any(|mime| mime == "UTF8_STRING"));
    let mut reader = compositor
        .receive_selection(tilo_compositor::Selection::Clipboard, "UTF8_STRING")
        .expect("read");
    let mut text = String::new();
    reader.read_to_string(&mut text).expect("bytes");
    assert_eq!(text, "copied");
    assert!(
        compositor
            .receive_selection(tilo_compositor::Selection::Primary, "text/plain")
            .is_err(),
        "nothing owns the primary selection"
    );
}

/// Each output and the monitor on it.
type Told = Vec<(Rectangle<i32, Logical>, String)>;

/// A policy that keeps the monitors it is told of.
struct Monitors(Rc<RefCell<Told>>);

impl WindowPolicy for Monitors {
    fn initial_size(
        &mut self,
        _window: &WindowInfo,
        _outputs: &[Rectangle<i32, Logical>],
    ) -> Option<(i32, i32)> {
        None
    }

    fn place(
        &mut self,
        _window: &WindowInfo,
        _size: (i32, i32),
        _outputs: &[Rectangle<i32, Logical>],
    ) -> Point<i32, Logical> {
        Point::from((0, 0))
    }

    fn monitors(&mut self, monitors: &[(Rectangle<i32, Logical>, String)], _primary: Option<&str>) {
        *self.0.borrow_mut() = monitors.to_vec();
    }
}

#[test]
fn a_text_field_waiting_for_typing_is_told_apart_from_the_way_it_is_typed() {
    let mut compositor = headless(Box::new(StackPolicy));
    let mut client = mapped_client(&mut compositor, "form", (200, 100), [0, 255, 0, 255]);
    // The window takes the keyboard with a click on it.
    click(&mut compositor, 320.0, 240.0);
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.keyboard_focused
    });
    let entry = compositor.text_entry();
    assert!(!entry.wants_typing, "nothing is being typed into yet");
    assert!(!entry.on_the_glass, "no touch has happened at all");

    // A hardware key first, then a touch on the screen: the glass is what they type on.
    compositor
        .input(InputEvent::Key {
            keycode: KEY_A,
            pressed: true,
        })
        .unwrap();
    compositor
        .input(InputEvent::TouchDown {
            slot: 0,
            x: 320.0,
            y: 240.0,
        })
        .unwrap();
    assert!(compositor.text_entry().on_the_glass);
    compositor
        .input(InputEvent::Key {
            keycode: KEY_A,
            pressed: true,
        })
        .unwrap();
    assert!(
        !compositor.text_entry().on_the_glass,
        "a key hands typing back to the keyboard they hold"
    );

    // The on-screen keyboard is up, as a client the session trusts, and the window holds a field
    // that asks for typing.
    let mut keyboard = TestClient::connect_trusted(&mut compositor);
    pump(
        &mut compositor,
        &mut [&mut client, &mut keyboard],
        |_, clients| {
            clients[1].seen.input_method_manager.is_some() && clients[1].seen.seat.is_some()
        },
    );
    keyboard.own_input_method();
    pump(
        &mut compositor,
        &mut [&mut client, &mut keyboard],
        |_, clients| clients[1].seen.input_method.is_some(),
    );
    client.own_text_field();
    pump(
        &mut compositor,
        &mut [&mut client, &mut keyboard],
        |compositor, clients| {
            compositor.text_entry().wants_typing
                && clients[0].seen.field_entered
                && clients[1].seen.ime_activated
        },
    );
    assert!(
        !compositor.text_entry().on_the_glass,
        "they are typing on the keyboard they hold"
    );

    // What the keyboard types lands in the field.
    keyboard.type_with_input_method("hello");
    pump(
        &mut compositor,
        &mut [&mut client, &mut keyboard],
        |_, clients| !clients[0].seen.committed.is_empty(),
    );
    assert_eq!(client.seen.committed, vec!["hello".to_owned()]);

    // Reaching for the screen brings the keyboard over it back.
    compositor
        .input(InputEvent::TouchDown {
            slot: 0,
            x: 320.0,
            y: 240.0,
        })
        .unwrap();
    assert!(compositor.text_entry().on_the_glass);

    // And it stops asking when it lets go of the focus.
    client.release_text_field();
    pump(
        &mut compositor,
        &mut [&mut client, &mut keyboard],
        |compositor, _| !compositor.text_entry().wants_typing,
    );
}

/// A focused window that has no text field yet, and the on-screen keyboard serving the seat.
fn window_and_keyboard() -> (Compositor, TestClient, TestClient) {
    let mut compositor = headless(Box::new(StackPolicy));
    let mut client = mapped_client(&mut compositor, "form", (200, 100), [0, 255, 0, 255]);
    // The window takes the keyboard with a click on it.
    click(&mut compositor, 320.0, 240.0);
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.keyboard_focused
    });
    let mut keyboard = TestClient::connect_trusted(&mut compositor);
    pump(
        &mut compositor,
        &mut [&mut client, &mut keyboard],
        |_, clients| {
            clients[1].seen.input_method_manager.is_some() && clients[1].seen.seat.is_some()
        },
    );
    keyboard.own_input_method();
    pump(
        &mut compositor,
        &mut [&mut client, &mut keyboard],
        |_, clients| clients[1].seen.input_method.is_some(),
    );
    (compositor, client, keyboard)
}

/// Let both sides catch up on what was just sent.
fn settle(compositor: &mut Compositor, client: &mut TestClient, keyboard: &mut TestClient) {
    pump(compositor, &mut [client, keyboard], |_, _| true);
}

/// Wait until the compositor has taken the field's last commit: it tells the input method so.
fn committed(
    compositor: &mut Compositor,
    client: &mut TestClient,
    keyboard: &mut TestClient,
    since: u32,
) {
    pump(compositor, &mut [client, keyboard], move |_, clients| {
        clients[1].seen.ime_done > since
    });
}

#[test]
fn a_field_that_commits_again_is_no_longer_the_one_dictation_bound() {
    let (mut compositor, mut client, mut keyboard) = window_and_keyboard();
    assert_eq!(
        compositor.dictation_field(),
        Err(TextFieldRefusal::NoField),
        "no field has the focus"
    );

    client.own_text_field();
    pump(
        &mut compositor,
        &mut [&mut client, &mut keyboard],
        |compositor, clients| {
            clients[0].seen.field_entered
                && clients[1].seen.ime_activated
                && compositor.dictation_field().is_ok()
        },
    );
    let field = compositor
        .dictation_field()
        .expect("a field to dictate into");
    assert!(!field.multiline, "an ordinary text box takes one line");

    // The caret moves: still the same field, but another revision of what its client committed.
    let done = keyboard.seen.ime_done;
    client.move_caret(3);
    committed(&mut compositor, &mut client, &mut keyboard, done);
    assert!(
        compositor
            .dictation_field()
            .is_ok_and(|now| now.revision != field.revision),
        "a commit moves the field's revision"
    );
    assert_eq!(
        compositor.insert_dictation(field, "spoken words"),
        TextInsertion::Changed
    );
    settle(&mut compositor, &mut client, &mut keyboard);
    assert!(
        client.seen.committed.is_empty(),
        "a field that moved takes nothing"
    );

    // Another field of the same window enables the object again: the same object on the same
    // surface, so the same identity, and a new revision.
    let field = compositor
        .dictation_field()
        .expect("a field to dictate into");
    client.focus_another_field(ContentHint::empty(), ContentPurpose::Normal);
    pump(
        &mut compositor,
        &mut [&mut client, &mut keyboard],
        |compositor, _| compositor.dictation_field().is_ok_and(|now| now != field),
    );
    assert_eq!(
        compositor.dictation_field().map(|now| now.id),
        Ok(field.id),
        "one text-input object on one surface names one field"
    );
    assert_eq!(
        compositor.insert_dictation(field, "spoken words"),
        TextInsertion::Changed
    );

    settle(&mut compositor, &mut client, &mut keyboard);
    assert!(
        client.seen.committed.is_empty(),
        "neither field took anything dictation bound before it"
    );
}

#[test]
fn a_field_that_stops_asking_for_typing_takes_no_dictated_text() {
    let (mut compositor, mut client, mut keyboard) = window_and_keyboard();
    client.own_text_field();
    pump(
        &mut compositor,
        &mut [&mut client, &mut keyboard],
        |compositor, clients| {
            clients[0].seen.field_entered
                && clients[1].seen.ime_activated
                && compositor.dictation_field().is_ok()
        },
    );
    let field = compositor
        .dictation_field()
        .expect("a field to dictate into");

    client.release_text_field();
    pump(
        &mut compositor,
        &mut [&mut client, &mut keyboard],
        |compositor, _| compositor.dictation_field().is_err(),
    );
    assert_eq!(
        compositor.dictation_field(),
        Err(TextFieldRefusal::NoField),
        "the field stopped asking for typing"
    );
    assert_eq!(
        compositor.insert_dictation(field, "spoken words"),
        TextInsertion::Refused(TextFieldRefusal::NoField)
    );

    settle(&mut compositor, &mut client, &mut keyboard);
    assert!(
        client.seen.committed.is_empty(),
        "a released field takes nothing"
    );
}

#[test]
fn dictation_keeps_out_of_secret_and_terminal_fields() {
    let (mut compositor, mut client, mut keyboard) = window_and_keyboard();
    client.own_text_field_as(
        ContentHint::HiddenText | ContentHint::SensitiveData,
        ContentPurpose::Password,
    );
    pump(
        &mut compositor,
        &mut [&mut client, &mut keyboard],
        |compositor, clients| {
            clients[0].seen.field_entered
                && clients[1].seen.ime_activated
                && compositor.dictation_field().is_err()
        },
    );
    assert_eq!(compositor.dictation_field(), Err(TextFieldRefusal::Secret));

    // A password field takes no dictated text, and nothing reaches it.
    let no_field = TextField {
        id: 0,
        revision: 0,
        multiline: false,
    };
    assert_eq!(
        compositor.insert_dictation(no_field, "spoken words"),
        TextInsertion::Refused(TextFieldRefusal::Secret)
    );
    settle(&mut compositor, &mut client, &mut keyboard);
    assert!(
        client.seen.committed.is_empty(),
        "a password field takes nothing"
    );

    // Digits are a PIN pad: the on-screen keyboard treats them as secret too.
    let done = keyboard.seen.ime_done;
    client.set_content_type(ContentHint::empty(), ContentPurpose::Digits);
    committed(&mut compositor, &mut client, &mut keyboard, done);
    assert_eq!(compositor.dictation_field(), Err(TextFieldRefusal::Secret));

    // A terminal's text is commands.
    let done = keyboard.seen.ime_done;
    client.set_content_type(ContentHint::empty(), ContentPurpose::Terminal);
    committed(&mut compositor, &mut client, &mut keyboard, done);
    assert_eq!(
        compositor.dictation_field(),
        Err(TextFieldRefusal::Unsupported)
    );
}

tilo_test_env::scenario! {
    /// Dictation into a text field.
    fn dictation_writes_into_the_field_it_bound;

    phase dictation_tells_a_multiline_field_from_a_one_line_one;
    {
        let (mut compositor, mut client, mut keyboard) = window_and_keyboard();
        client.own_text_field_as(ContentHint::Multiline, ContentPurpose::Normal);
        pump(
            &mut compositor,
            &mut [&mut client, &mut keyboard],
            |compositor, clients| {
                clients[0].seen.field_entered
                    && clients[1].seen.ime_activated
                    && compositor.dictation_field().is_ok()
            },
        );
        assert!(
            compositor
                .dictation_field()
                .expect("a field to dictate into")
                .multiline,
            "the field takes more than one line"
        );

        let done = keyboard.seen.ime_done;
        client.set_content_type(ContentHint::empty(), ContentPurpose::Normal);
        committed(&mut compositor, &mut client, &mut keyboard, done);
        assert!(
            !compositor
                .dictation_field()
                .expect("a field to dictate into")
                .multiline,
            "a one-line field is not multiline"
        );
    }

    phase dictation_writes_once_into_the_field_it_bound;
    {
        let (mut compositor, mut client, mut keyboard) = window_and_keyboard();
        client.own_text_field();
        pump(
            &mut compositor,
            &mut [&mut client, &mut keyboard],
            |compositor, clients| {
                clients[0].seen.field_entered
                    && clients[1].seen.ime_activated
                    && compositor.dictation_field().is_ok()
            },
        );
        let field = compositor
            .dictation_field()
            .expect("a field to dictate into");

        let done = client.seen.field_done;
        assert_eq!(
            compositor.insert_dictation(field, "spoken words"),
            TextInsertion::Inserted
        );
        pump(
            &mut compositor,
            &mut [&mut client, &mut keyboard],
            |_, clients| clients[0].seen.field_done > done,
        );
        assert_eq!(
            client.seen.committed,
            vec!["spoken words".to_owned()],
            "the field took exactly the committed text"
        );
    }
}

/// A field reports its caret on a machine with no input method running: the compositor enters it
/// on the keyboard's focus alone, so what opens at the caret finds it.
#[test]
fn a_field_reports_its_caret_without_an_input_method() {
    let mut compositor = headless(Box::new(StackPolicy));
    let mut client = mapped_client(&mut compositor, "form", (200, 100), [0, 255, 0, 255]);
    click(&mut compositor, 320.0, 240.0);
    client.own_text_field();
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.keyboard_focused && clients[0].seen.field_entered
    });
    client.move_caret(7);
    pump(&mut compositor, &mut [&mut client], |compositor, _| {
        compositor.text_caret().is_some()
    });
    let (_, (x, y, ..)) = compositor.windows()[0];
    let caret = compositor.text_caret().expect("a caret");
    assert_eq!(
        (caret.x, caret.y, caret.width, caret.height),
        (f64::from(x + 7), f64::from(y), 1.0, 20.0)
    );
}

/// The emoji picker goes where the person types: the caret its card opens at is the one the field
/// reports on the window it is in, and a pick reaches the field even when the field keeps its
/// content secret — it is only not remembered then.
#[test]
fn a_pick_opens_at_the_caret_and_reaches_even_a_secret_field() {
    let (mut compositor, mut client, mut keyboard) = window_and_keyboard();
    assert_eq!(
        compositor.text_caret(),
        None,
        "no field takes text: there is no caret"
    );

    client.own_text_field();
    pump(
        &mut compositor,
        &mut [&mut client, &mut keyboard],
        |compositor, clients| {
            clients[0].seen.field_entered
                && clients[1].seen.ime_activated
                && compositor.dictation_field().is_ok()
        },
    );
    assert_eq!(
        compositor.text_caret(),
        None,
        "a field that never reported its caret leaves the card centred"
    );

    client.move_caret(7);
    pump(
        &mut compositor,
        &mut [&mut client, &mut keyboard],
        |compositor, _| compositor.text_caret().is_some(),
    );
    let (_, (x, y, ..)) = compositor.windows()[0];
    let caret = compositor.text_caret().expect("a caret");
    assert_eq!(
        (caret.x, caret.y, caret.width, caret.height),
        (f64::from(x + 7), f64::from(y), 1.0, 20.0),
        "the caret stands inside its window as the field reported it"
    );

    let done = client.seen.field_done;
    assert_eq!(
        compositor.insert_active_text("🎉"),
        Some(false),
        "an ordinary field takes the emoji and is remembered"
    );
    pump(
        &mut compositor,
        &mut [&mut client, &mut keyboard],
        |_, clients| clients[0].seen.field_done > done,
    );
    assert_eq!(client.seen.committed, vec!["🎉".to_owned()]);

    // A password field takes it too, and says so: what it holds is never remembered.
    let done = keyboard.seen.ime_done;
    client.focus_another_field(ContentHint::empty(), ContentPurpose::Password);
    committed(&mut compositor, &mut client, &mut keyboard, done);
    assert_eq!(compositor.dictation_field(), Err(TextFieldRefusal::Secret));
    assert_eq!(
        compositor.insert_active_text("👍"),
        Some(true),
        "a secret field takes the emoji without being remembered"
    );
    let done = client.seen.field_done;
    pump(
        &mut compositor,
        &mut [&mut client, &mut keyboard],
        |_, clients| clients[0].seen.field_done > done,
    );
    assert_eq!(
        client.seen.committed,
        vec!["🎉".to_owned(), "👍".to_owned()],
        "the secret field took the second emoji"
    );
}

/// Click the left button at `(x, y)` .
fn click(compositor: &mut Compositor, x: f64, y: f64) {
    compositor
        .input(InputEvent::PointerMotion { x, y })
        .unwrap();
    for pressed in [true, false] {
        compositor
            .input(InputEvent::PointerButton {
                button: BTN_LEFT,
                pressed,
            })
            .unwrap();
    }
}

#[test]
fn a_modal_dialog_keeps_the_keyboard_from_the_window_it_belongs_to() {
    let mut compositor = headless(Box::new(StackPolicy));
    let mut client = mapped_client(&mut compositor, "editor", (400, 300), [255, 0, 0, 255]);
    let parent = client.toplevel.take().unwrap();
    let parent_surface = client.surface.take().unwrap();
    client.seen.configured = false;
    client.open_window("save");
    let dialog = client.toplevel.clone().unwrap();
    dialog.set_parent(Some(&parent));
    let qh = client.queue.handle();
    let hint = client
        .seen
        .wm_dialog
        .as_ref()
        .expect("xdg_wm_dialog_v1")
        .get_xdg_dialog(&dialog, &qh, ());
    hint.set_modal();
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.configured
    });
    client.show(100, 60, [0, 0, 255, 255]);
    pump(&mut compositor, &mut [&mut client], |compositor, _| {
        compositor.windows().len() == 2
    });
    let focused =
        |compositor: &Compositor| compositor.focused_window().and_then(|info| info.app_id);
    assert_eq!(focused(&compositor).as_deref(), Some("save"));

    // A click on the window it belongs to leaves the keyboard with it.
    click(&mut compositor, 130.0, 100.0);
    assert_eq!(focused(&compositor).as_deref(), Some("save"));

    // Not modal any more, the window takes the keyboard back.
    hint.unset_modal();
    pump(&mut compositor, &mut [&mut client], |_, _| true);
    click(&mut compositor, 130.0, 100.0);
    assert_eq!(focused(&compositor).as_deref(), Some("editor"));
    drop(parent_surface);
}

/// The accessibility settings with `change` applied to the compositor's own.
fn with_a11y(compositor: &mut Compositor, change: impl FnOnce(&mut tilo_compositor::A11y)) {
    let mut a11y = compositor.a11y().clone();
    change(&mut a11y);
    compositor.set_a11y(a11y).expect("accessibility settings");
}

/// Every pixel of `frame` that is `wanted` .
fn count(frame: &tilo_compositor::Screenshot, wanted: [u8; 4]) -> usize {
    (0..frame.height)
        .flat_map(|y| (0..frame.width).map(move |x| (x, y)))
        .filter(|&(x, y)| frame.pixel(x, y) == Some(wanted))
        .count()
}

tilo_test_env::scenario! {
    /// Accessibility on a running display.
    fn accessibility_assists_show_on_the_display;

    phase slow_keys_wait_for_a_key_to_be_held_long_enough;
    {
        let mut compositor = headless(Box::new(StackPolicy));
        let mut client = mapped_client(&mut compositor, "slow", (200, 100), [0, 255, 0, 255]);
        with_a11y(&mut compositor, |a11y| {
            a11y.assists.slow_keys = Some(Duration::from_millis(300));
        });

        compositor
            .input(InputEvent::Key {
                keycode: KEY_A,
                pressed: true,
            })
            .expect("input");
        compositor.dispatch(Duration::ZERO).expect("dispatch");
        client.exchange();
        assert!(
            client.seen.keys.is_empty(),
            "a brush past a key types nothing"
        );

        pump(&mut compositor, &mut [&mut client], |_, clients| {
            !clients[0].seen.keys.is_empty()
        });
        assert_eq!(client.seen.keys, vec![(KEY_A, true)], "held, so it counts");

        compositor
            .input(InputEvent::Key {
                keycode: KEY_A,
                pressed: false,
            })
            .expect("input");
        pump(&mut compositor, &mut [&mut client], |_, clients| {
            clients[0].seen.keys.len() == 2
        });
        assert_eq!(client.seen.keys, vec![(KEY_A, true), (KEY_A, false)]);
    }

    phase the_crosshair_guides_follow_the_pointer;
    {
        let mut compositor = headless(Box::new(StackPolicy));
        compositor
            .input(InputEvent::PointerMotion { x: 320.0, y: 240.0 })
            .expect("input");
        compositor.draw_frame().expect("a frame");
        let plain = compositor.screenshot("HEADLESS-1").expect("screenshot");
        assert_eq!(plain.pixel(10, 240), Some(BACKGROUND));

        with_a11y(&mut compositor, |a11y| a11y.cursor.crosshair = true);
        compositor.draw_frame().expect("a frame");
        let guided = compositor.screenshot("HEADLESS-1").expect("screenshot");
        assert_ne!(
            guided.pixel(10, 240),
            Some(BACKGROUND),
            "a guide runs across at the pointer's height"
        );
        assert_ne!(
            guided.pixel(320, 10),
            Some(BACKGROUND),
            "and down at its width"
        );
        assert_eq!(
            guided.pixel(10, 232),
            Some(BACKGROUND),
            "the guides are thin"
        );

        with_a11y(&mut compositor, |a11y| a11y.cursor.crosshair = false);
        compositor.draw_frame().expect("a frame");
        let plain_again = compositor.screenshot("HEADLESS-1").expect("screenshot");
        assert_eq!(plain_again.pixel(10, 240), Some(BACKGROUND));
    }

    phase the_visual_alert_lights_the_display_edge_and_fades;
    {
        let mut compositor = headless(Box::new(StackPolicy));
        compositor.draw_frame().expect("a frame");
        let before = compositor.screenshot("HEADLESS-1").expect("screenshot");
        assert_eq!(before.pixel(320, 240), Some(BACKGROUND));

        compositor.flash();
        compositor.draw_frame().expect("a frame");
        let lit = compositor.screenshot("HEADLESS-1").expect("screenshot");
        let edge = lit.pixel(320, 1).expect("pixel");
        assert!(
            edge[2] > 120 && edge[0] < edge[2],
            "the display's edge lights up in the accent: {edge:?}"
        );
        assert_eq!(
            lit.pixel(320, 240),
            Some(BACKGROUND),
            "the middle of the screen is left as it was"
        );
        assert_eq!(
            lit.pixel(320, 8),
            Some(BACKGROUND),
            "the alert is an edge, not a wash over the screen"
        );

        // It fades out as time passes: once its run is over the frame is the desktop again.
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        let mut faded = false;
        while std::time::Instant::now() < deadline {
            compositor
                .dispatch(Duration::from_millis(16))
                .expect("dispatch");
            compositor.draw_frame().expect("a frame");
            let frame = compositor.screenshot("HEADLESS-1").expect("screenshot");
            if frame.pixel(320, 1) == Some(BACKGROUND) {
                faded = true;
                break;
            }
        }
        assert!(faded, "and it fades out");
    }

    phase the_lens_magnifies_the_scene_around_the_pointer;
    {
        const GREEN: [u8; 4] = [0, 255, 0, 255];
        let mut compositor = headless(Box::new(StackPolicy));
        let _client = mapped_client(&mut compositor, "lens", (300, 200), GREEN);
        compositor
            .input(InputEvent::PointerMotion { x: 320.0, y: 240.0 })
            .expect("input");
        compositor.draw_frame().expect("a frame");
        let plain = compositor.screenshot("HEADLESS-1").expect("screenshot");
        let plain_green = count(&plain, GREEN);
        assert!(plain_green > 0, "the window is drawn");

        with_a11y(&mut compositor, |a11y| {
            a11y.magnifier = tilo_compositor::Magnifier {
                zoom: 2,
                view: tilo_compositor::MagnifierView::Lens,
            };
        });
        compositor.draw_frame().expect("a frame");
        let lensed = compositor.screenshot("HEADLESS-1").expect("screenshot");
        let lensed_green = count(&lensed, GREEN);
        assert!(
            lensed_green > plain_green * 3 / 2,
            "the lens shows the window twice as big: {plain_green} then {lensed_green}"
        );

        // Full screen magnifies the whole scene instead.
        with_a11y(&mut compositor, |a11y| {
            a11y.magnifier.view = tilo_compositor::MagnifierView::FullScreen;
        });
        compositor.draw_frame().expect("a frame");
        let full = compositor.screenshot("HEADLESS-1").expect("screenshot");
        let full_green = count(&full, GREEN);
        assert!(
            full_green > lensed_green,
            "the whole screen is magnified, past the lens's edges: {lensed_green} then {full_green}"
        );
    }
}

#[test]
fn a_frame_after_the_alerts_run_puts_the_visual_alert_away() {
    let mut compositor = headless(Box::new(StackPolicy));
    compositor.draw_frame().expect("a frame");
    compositor.flash();
    compositor.draw_frame().expect("a frame");
    let lit = compositor.screenshot("HEADLESS-1").expect("screenshot");
    let edge = lit.pixel(320, 1).expect("pixel");
    assert!(edge[2] > 120, "the alert is on screen: {edge:?}");
    // No frame is drawn while the alert runs: the next one comes after it,
    // as a busy machine's would.
    std::thread::sleep(Duration::from_millis(600));
    compositor.draw_frame().expect("a frame");
    let frame = compositor.screenshot("HEADLESS-1").expect("screenshot");
    assert_eq!(
        frame.pixel(320, 1),
        Some(BACKGROUND),
        "the alert is not left on screen"
    );
}

fn press_button(compositor: &mut Compositor, button: u32) {
    for pressed in [true, false] {
        compositor
            .input(InputEvent::PointerButton { button, pressed })
            .expect("input");
    }
}

/// A press and its release of `keys` , in order, as fingers type a chord.
fn press_keys(compositor: &mut Compositor, keys: &[u32]) {
    for &keycode in keys {
        compositor
            .input(InputEvent::Key {
                keycode,
                pressed: true,
            })
            .expect("input");
    }
    for &keycode in keys.iter().rev() {
        compositor
            .input(InputEvent::Key {
                keycode,
                pressed: false,
            })
            .expect("input");
    }
}

#[test]
fn a_locked_pointer_only_moves_its_client_by_deltas_and_follows_focus() {
    let mut compositor = headless(Box::<Columns>::default());
    let mut game = mapped_client(&mut compositor, "game", (250, 200), [255, 0, 0, 255]);
    let mut other = mapped_client(&mut compositor, "other", (250, 200), [0, 0, 255, 255]);
    game.lock_pointer();
    game.own_relative_pointer();
    pump(&mut compositor, &mut [&mut game, &mut other], |_, _| true);
    assert!(
        !game.seen.pointer_locked,
        "the window mapped last has the keyboard, not this one"
    );

    // Under the pointer is not enough: the lock takes hold with the keyboard focus, and only then.
    compositor
        .input(InputEvent::PointerMotion { x: 100.0, y: 100.0 })
        .expect("input");
    pump(&mut compositor, &mut [&mut game, &mut other], |_, _| true);
    assert!(!game.seen.pointer_locked, "under the pointer, not focused");
    press_button(&mut compositor, BTN_LEFT);
    pump(
        &mut compositor,
        &mut [&mut game, &mut other],
        |_, clients| clients[0].seen.pointer_locked,
    );

    // Absolute motion is dropped; the deltas still reach the game.
    compositor
        .input(InputEvent::PointerMotion { x: 400.0, y: 100.0 })
        .expect("input");
    compositor
        .input(InputEvent::PointerMotionRelative { dx: 6.0, dy: -4.0 })
        .expect("input");
    pump(
        &mut compositor,
        &mut [&mut game, &mut other],
        |_, clients| !clients[0].seen.relative.is_empty(),
    );
    assert_eq!(compositor.pointer_location(), (100.0, 100.0));
    assert_eq!(game.seen.relative, vec![(6.0, -4.0)]);
    assert!(
        game.seen.pointer_positions.is_empty(),
        "a locked pointer sends no absolute motion: {:?}",
        game.seen.pointer_positions
    );

    // Losing the keyboard releases it: the person is looking at a new window.
    let mut newest = mapped_client(&mut compositor, "newest", (40, 40), [0, 255, 0, 255]);
    pump(
        &mut compositor,
        &mut [&mut game, &mut other, &mut newest],
        |_, clients| !clients[0].seen.pointer_locked,
    );
    // Coming back grants it again: the client asked for it for good.
    click(&mut compositor, 100.0, 100.0);
    pump(
        &mut compositor,
        &mut [&mut game, &mut other, &mut newest],
        |_, clients| clients[0].seen.pointer_locked,
    );

    // Ctrl+Alt+Escape gives the pointer back, and keeps it back while the game keeps the focus.
    press_keys(&mut compositor, &[KEY_LEFTCTRL, KEY_LEFTALT, KEY_ESCAPE]);
    pump(
        &mut compositor,
        &mut [&mut game, &mut other, &mut newest],
        |_, clients| !clients[0].seen.pointer_locked,
    );
    assert_eq!(
        compositor.pointer_location(),
        (100.0, 100.0),
        "the release moves no pointer of its own"
    );
    for _ in 0..3 {
        pump(&mut compositor, &mut [&mut game, &mut other], |_, _| true);
    }
    assert!(
        !game.seen.pointer_locked,
        "the released lock does not come back by itself"
    );
    // Focus moving on and back is what makes it the game's again.
    click(&mut compositor, 400.0, 100.0);
    pump(&mut compositor, &mut [&mut game, &mut other], |_, _| true);
    click(&mut compositor, 100.0, 100.0);
    pump(
        &mut compositor,
        &mut [&mut game, &mut other],
        |_, clients| clients[0].seen.pointer_locked,
    );
}

#[test]
fn a_confined_pointer_stops_at_the_edge_of_its_region() {
    let mut compositor = headless(Box::<Columns>::default());
    let mut client = mapped_client(&mut compositor, "editor", (250, 200), [255, 0, 0, 255]);
    compositor
        .input(InputEvent::PointerMotion { x: 20.0, y: 20.0 })
        .expect("input");
    pump(&mut compositor, &mut [&mut client], |_, _| true);
    client.confine_pointer((0, 0, 40, 40));
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.pointer_confined
    });

    // Past the region the pointer stops at its edge, on the client's own surface coordinates.
    compositor
        .input(InputEvent::PointerMotion { x: 200.0, y: 150.0 })
        .expect("input");
    pump(&mut compositor, &mut [&mut client], |_, _| true);
    assert_eq!(compositor.pointer_location(), (39.0, 39.0));
    assert_eq!(client.seen.pointer_positions.last(), Some(&(39.0, 39.0)));
    // Inside it moves as it always does.
    compositor
        .input(InputEvent::PointerMotion { x: 10.0, y: 30.0 })
        .expect("input");
    pump(&mut compositor, &mut [&mut client], |_, _| true);
    assert_eq!(compositor.pointer_location(), (10.0, 30.0));
}

#[test]
fn an_inhibiting_client_keeps_the_desktops_chords_until_focus_or_the_release_chord() {
    let log = Rc::new(RefCell::new(HostLog::default()));
    let mut compositor = headless(Box::<Columns>::default());
    compositor.add_surface(Rc::new(RefCell::new(Chords {
        log: Rc::clone(&log),
    })));
    let mut vm = mapped_client(&mut compositor, "vm", (250, 200), [255, 0, 0, 255]);

    // The desktop's own key surface answers Super+X wherever the keyboard is.
    press_keys(&mut compositor, &[KEY_LEFTMETA, KEY_X]);
    pump(&mut compositor, &mut [&mut vm], |_, _| true);
    assert_eq!(log.borrow().taken, vec![(KEY_X, false)]);
    assert!(
        !vm.seen.keys.iter().any(|(key, _)| *key == KEY_X),
        "the desktop took the chord: {:?}",
        vm.seen.keys
    );

    vm.inhibit_shortcuts();
    pump(&mut compositor, &mut [&mut vm], |_, clients| {
        clients[0].seen.shortcuts_inhibited
    });
    press_keys(&mut compositor, &[KEY_LEFTMETA, KEY_X]);
    pump(&mut compositor, &mut [&mut vm], |_, clients| {
        clients[0].seen.keys.iter().any(|(key, _)| *key == KEY_X)
    });
    assert_eq!(
        log.borrow().taken,
        vec![(KEY_X, false), (KEY_X, true)],
        "the second press was offered with the client's hold on the shortcuts"
    );

    // Losing the focus hands them back, and taking it again takes them.
    let mut other = mapped_client(&mut compositor, "other", (250, 200), [0, 0, 255, 255]);
    pump(&mut compositor, &mut [&mut vm, &mut other], |_, clients| {
        !clients[0].seen.shortcuts_inhibited
    });
    click(&mut compositor, 100.0, 100.0);
    pump(&mut compositor, &mut [&mut vm, &mut other], |_, clients| {
        clients[0].seen.shortcuts_inhibited
    });

    // A locked session hands them back too: the lock screen is the desktop's.
    compositor.lock_now().expect("lock");
    pump(&mut compositor, &mut [&mut vm, &mut other], |_, clients| {
        !clients[0].seen.shortcuts_inhibited
    });
    compositor.unlock().expect("unlock");
    pump(&mut compositor, &mut [&mut vm, &mut other], |_, clients| {
        clients[0].seen.shortcuts_inhibited
    });

    // The release chord hands them back until focus moves on.
    press_keys(&mut compositor, &[KEY_LEFTCTRL, KEY_LEFTALT, KEY_ESCAPE]);
    pump(&mut compositor, &mut [&mut vm, &mut other], |_, clients| {
        !clients[0].seen.shortcuts_inhibited
    });
    press_keys(&mut compositor, &[KEY_LEFTMETA, KEY_X]);
    pump(&mut compositor, &mut [&mut vm, &mut other], |_, _| true);
    assert_eq!(
        log.borrow().taken.last(),
        Some(&(KEY_X, false)),
        "the desktop answers its own chord again"
    );
}

/// A surface that only records how long the display holds a frame.
struct Paced {
    heard: Rc<RefCell<Vec<Duration>>>,
}

impl ShellSurface for Paced {
    fn layers(&self) -> Vec<SurfaceLayer> {
        Vec::new()
    }

    fn accepts_pointer(&self, _x: f64, _y: f64) -> bool {
        false
    }

    fn pointer_motion(&mut self, _x: f64, _y: f64) {}

    fn pointer_button(&mut self, _button: u32, _pressed: bool) {}

    fn set_frame_interval(&mut self, interval: Duration) {
        self.heard.borrow_mut().push(interval);
    }
}

#[test]
fn a_surface_hears_how_long_the_display_holds_a_frame() {
    let heard = Rc::new(RefCell::new(Vec::new()));
    let mut compositor = Compositor::headless(Box::new(StackPolicy)).unwrap();
    compositor
        .add_output(&OutputConfig {
            refresh_mhz: 144_000,
            ..OutputConfig::new("HEADLESS-1", 640, 480)
        })
        .unwrap();
    compositor.add_surface(Rc::new(RefCell::new(Paced {
        heard: Rc::clone(&heard),
    })));
    compositor.render().unwrap();
    assert_eq!(
        heard.borrow().last().copied(),
        Some(Duration::from_nanos(1_000_000_000_000 / 144_000)),
        "the surface draws on the display's grid"
    );
    // The fastest display sets the grid: a frame kept for the slow one shows on the fast one later
    // than it runs.
    compositor
        .add_output(&OutputConfig::new("HEADLESS-2", 640, 480))
        .unwrap();
    compositor.render().unwrap();
    assert_eq!(
        heard.borrow().last().copied(),
        Some(Duration::from_nanos(1_000_000_000_000 / 144_000)),
        "the shortest interval is the one the screens are shown at"
    );
}

/// The login's first presented frame reaches the flight record with the system's monotonic
/// clock, so a boot or sign-in measurement outside the compositor can place the moment the
/// desktop first showed. The compositor program is the one run here, and what it wrote is
/// exactly the stream the flight recorder relays into `latest.log`. It parks once the frame
/// is out, so it is stopped as soon as the line arrives rather than waited on.
#[test]
fn the_first_presented_frame_is_logged_on_the_monotonic_clock() {
    use std::io::BufRead as _;
    use std::sync::mpsc;
    use std::time::Duration;

    use tilo_test_env::SpawnUnderEnvLock as _;

    let _home = tilo_test_env::TestHome::new().unwrap();
    let mut compositor = std::process::Command::new(env!("CARGO_BIN_EXE_tilo-compositor"))
        .args(["--backend", "headless", "--", "/bin/sh", "-c", "sleep 5"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn_locked()
        .expect("run the compositor");
    let stderr = compositor.stderr.take().expect("the compositor's stderr");
    let (lines, heard) = mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::BufReader::new(stderr)
            .lines()
            .map_while(Result::ok)
        {
            if lines.send(line).is_err() {
                return;
            }
        }
    });
    let line = loop {
        match heard.recv_timeout(Duration::from_secs(20)) {
            Ok(line) if line.starts_with("FRAME-LIFECYCLE serial=") => break line,
            Ok(_) => {}
            Err(error) => {
                let _ = compositor.kill();
                panic!("no first presented frame was logged ({error})");
            }
        }
    };
    let _ = compositor.kill();
    let _ = compositor.wait();
    assert!(line.contains("event=render-retired"), "{line}");
    let reading = line
        .split("monotonic_us=")
        .nth(1)
        .unwrap_or_else(|| panic!("no monotonic time in {line}"));
    assert!(
        reading.parse::<u64>().is_ok_and(|us| us > 0),
        "the clock's reading: {line}"
    );
}
