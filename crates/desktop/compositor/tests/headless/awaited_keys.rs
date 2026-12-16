//! Keys a person types for a window that has not shown yet wait for it: Ctrl+N pressed as an app
//! opens reaches the app once its window shows, with Ctrl held as it was, and is not lost to a
//! desktop where nothing had the keyboard.

use super::*;

use std::cell::Cell;

use tilo_compositor::KeyboardWait;

const KEY_LEFTCTRL: u32 = 29;
const KEY_N: u32 = 49;
/// Control's bit in the modifiers the default keymap sends.
const CONTROL_MASK: u32 = 1 << 2;

/// A stack whose next window is on its way to the person until it is placed, as the desktop's
/// strips hold the place of a launched app: the keyboard waits for the launch `waits` names.
struct Launching {
    waits: Rc<Cell<Option<u64>>>,
}

impl WindowPolicy for Launching {
    fn local_clipboard(&self, window: &WindowInfo) -> bool {
        window.app_id.as_deref() == Some("local")
    }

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
        self.waits.set(None);
        StackPolicy.place(window, size, outputs)
    }

    fn keyboard_awaits_window(&mut self) -> Option<KeyboardWait> {
        self.waits.get().map(KeyboardWait)
    }
}

fn key(compositor: &mut Compositor, keycode: u32, pressed: bool) {
    compositor
        .input(InputEvent::Key { keycode, pressed })
        .unwrap();
}

fn ctrl_n(compositor: &mut Compositor) {
    key(compositor, KEY_LEFTCTRL, true);
    key(compositor, KEY_N, true);
    key(compositor, KEY_N, false);
    key(compositor, KEY_LEFTCTRL, false);
}

#[test]
fn shared_keys_do_not_wait_for_a_future_window_or_open_the_local_clipboard() {
    let waits = Rc::new(Cell::new(None));
    let mut compositor = headless(Box::new(Launching {
        waits: Rc::clone(&waits),
    }));
    let mut client = mapped_client(&mut compositor, "local", (200, 100), [0, 255, 0, 255]);
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.keyboard_focused
    });
    waits.set(Some(1));
    for pressed in [true, false] {
        assert!(
            !compositor
                .shared_input(InputEvent::Key {
                    keycode: KEY_A,
                    pressed
                })
                .unwrap()
        );
    }
    compositor.cancel_shared_input().unwrap();
    waits.set(None);
    assert!(
        compositor
            .shared_input(InputEvent::Key {
                keycode: KEY_LEFTCTRL,
                pressed: true
            })
            .unwrap()
    );
    for pressed in [true, false] {
        assert!(
            !compositor
                .shared_input(InputEvent::Key {
                    keycode: KEY_X,
                    pressed
                })
                .unwrap()
        );
    }
    compositor.cancel_shared_input().unwrap();
    key(&mut compositor, KEY_N, true);
    key(&mut compositor, KEY_N, false);
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.keys.contains(&(KEY_N, false))
    });
    assert_eq!(
        client.seen.keys,
        [(KEY_LEFTCTRL, true), (KEY_N, true), (KEY_N, false)]
    );
    assert_eq!(client.seen.presses.last(), Some(&(KEY_N, 0)));
}

#[test]
fn shared_input_cancellation_preserves_the_persons_own_modifier() {
    let mut compositor = headless(Box::new(StackPolicy));
    let mut client = mapped_client(&mut compositor, "notes", (200, 100), [0, 255, 0, 255]);
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.keyboard_focused
    });
    let ctrl = |pressed| InputEvent::Key {
        keycode: KEY_LEFTCTRL,
        pressed,
    };
    assert!(compositor.shared_input(ctrl(true)).unwrap());
    assert!(!compositor.shared_input(ctrl(true)).unwrap());
    key(&mut compositor, KEY_LEFTCTRL, true);
    compositor.cancel_shared_input().unwrap();
    assert!(!compositor.shared_input(ctrl(false)).unwrap());
    key(&mut compositor, KEY_N, true);
    key(&mut compositor, KEY_N, false);
    key(&mut compositor, KEY_LEFTCTRL, false);
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.keys.contains(&(KEY_LEFTCTRL, false))
    });
    let chord = client
        .seen
        .presses
        .iter()
        .find(|(key, _)| *key == KEY_N)
        .expect("N arrives");
    assert_ne!(chord.1 & CONTROL_MASK, 0);
}

#[test]
fn shared_input_releases_super_silently_on_lock() {
    let mut compositor = headless(Box::new(StackPolicy));
    let tap = Rc::new(RefCell::new(
        tilo_session_surface::super_tap::SuperTap::default(),
    ));
    compositor.set_super_tap(Rc::clone(&tap));
    let logo = |pressed| InputEvent::Key {
        keycode: KEY_LEFTMETA,
        pressed,
    };
    assert!(compositor.shared_input(logo(true)).unwrap());
    assert!(tap.borrow().deadline().is_some());
    compositor.lock_now().unwrap();
    assert!(tap.borrow().deadline().is_none());
    assert!(!compositor.accepts_shared_input());
    assert!(!compositor.shared_input(logo(false)).unwrap());
    assert!(tap.borrow_mut().take(Instant::now()).is_empty());
}

#[test]
fn shared_input_cancellation_never_finishes_a_super_tap() {
    use tilo_session_surface::super_tap::{Ask, SuperTap};
    let mut compositor = headless(Box::new(StackPolicy));
    let tap = Rc::new(RefCell::new(SuperTap::default()));
    compositor.set_super_tap(Rc::clone(&tap));
    let logo = |pressed| InputEvent::Key {
        keycode: KEY_LEFTMETA,
        pressed,
    };
    assert!(compositor.shared_input(logo(true)).unwrap());
    assert!(tap.borrow().deadline().is_some());
    compositor.cut_remote_input();
    assert!(!compositor.shared_input(logo(false)).unwrap());
    assert!(tap.borrow_mut().take(Instant::now()).is_empty());
    assert!(tap.borrow().deadline().is_none());
    compositor.allow_remote_input();
    assert!(!compositor.shared_input(logo(false)).unwrap());
    assert!(compositor.shared_input(logo(true)).unwrap());
    assert!(compositor.shared_input(logo(false)).unwrap());
    assert_eq!(tap.borrow_mut().take(Instant::now()), [Ask::Search]);
}

#[test]
fn a_chord_typed_before_the_window_shows_reaches_it_once_it_does() {
    let waits = Rc::new(Cell::new(Some(1)));
    let mut compositor = headless(Box::new(Launching {
        waits: Rc::clone(&waits),
    }));
    let mut client = TestClient::connect(&mut compositor);
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.wm_base.is_some() && clients[0].seen.seat.is_some()
    });
    client.open_window("notes");
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.configured
    });

    // The window has drawn nothing yet: the person's Ctrl+N waits for it.
    ctrl_n(&mut compositor);
    pump(&mut compositor, &mut [&mut client], |_, _| true);
    assert!(
        client.seen.keys.is_empty(),
        "no key reaches a window not shown"
    );

    client.show(200, 100, [0, 255, 0, 255]);
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.keys.len() == 4
    });
    assert!(client.seen.keyboard_focused, "the window took the keyboard");
    assert_eq!(
        client.seen.keys,
        [
            (KEY_LEFTCTRL, true),
            (KEY_N, true),
            (KEY_N, false),
            (KEY_LEFTCTRL, false)
        ],
        "the keys reach the window in the order they were typed"
    );
    let n = client
        .seen
        .presses
        .iter()
        .find(|(key, _)| *key == KEY_N)
        .expect("N was pressed");
    assert_ne!(n.1 & CONTROL_MASK, 0, "N went down with Ctrl held: Ctrl+N");

    // Once the window shows, keys go straight to it.
    key(&mut compositor, KEY_N, true);
    key(&mut compositor, KEY_N, false);
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.keys.len() == 6
    });
    assert_eq!(client.seen.presses.last(), Some(&(KEY_N, 0)));
}

/// A queued key from another device reaches the client in order but cannot prove a local press.
#[test]
fn queued_remote_and_local_keys_keep_their_origins() {
    let waits = Rc::new(Cell::new(None));
    let mut compositor = headless(Box::new(Launching {
        waits: Rc::clone(&waits),
    }));
    let mut client = mapped_client(&mut compositor, "notes", (200, 100), [0, 255, 0, 255]);
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.keyboard_focused
    });

    waits.set(Some(1));
    for pressed in [true, false] {
        compositor
            .input_remote(InputEvent::Key {
                keycode: KEY_A,
                pressed,
            })
            .unwrap();
    }
    key(&mut compositor, KEY_N, true);
    pump(&mut compositor, &mut [&mut client], |_, _| true);
    assert!(client.seen.keys.is_empty());

    waits.set(None);
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.keys.len() == 3
    });
    assert_eq!(
        client.seen.keys,
        [(KEY_A, true), (KEY_A, false), (KEY_N, true)]
    );
    let window = compositor.focused_window().unwrap().id;
    let serial = compositor.last_input_serial(window).unwrap();
    assert_eq!(
        compositor.person_presses().take(),
        [PersonPress {
            window,
            serial,
            at: None
        }],
        "only the last key was the person's own"
    );
    key(&mut compositor, KEY_N, false);
}

/// An arriving window can keep its clipboard local without losing remote
/// typing or changing how a second window accepts the same shortcuts.
#[test]
fn only_local_keys_reach_a_local_clipboard() {
    const X: u32 = 45;
    const C: u32 = 46;
    const V: u32 = 47;
    for (app, copied) in [("local", false), ("notes", true)] {
        let waits = Rc::new(Cell::new(None));
        let mut compositor = headless(Box::new(Launching {
            waits: Rc::clone(&waits),
        }));
        let mut client = mapped_client(&mut compositor, app, (200, 100), [0, 255, 0, 255]);
        pump(&mut compositor, &mut [&mut client], |_, clients| {
            clients[0].seen.keyboard_focused
        });
        waits.set(Some(1));
        for keycode in [KEY_LEFTCTRL, C, X, V] {
            compositor
                .input_remote(InputEvent::Key {
                    keycode,
                    pressed: true,
                })
                .unwrap();
            if keycode != KEY_LEFTCTRL {
                compositor
                    .input_remote(InputEvent::Key {
                        keycode,
                        pressed: false,
                    })
                    .unwrap();
            }
        }
        compositor
            .input_remote(InputEvent::Key {
                keycode: KEY_LEFTCTRL,
                pressed: false,
            })
            .unwrap();
        compositor
            .input_remote(InputEvent::Key {
                keycode: C,
                pressed: true,
            })
            .unwrap();
        compositor
            .input_remote(InputEvent::Key {
                keycode: C,
                pressed: false,
            })
            .unwrap();
        waits.set(None);
        pump(&mut compositor, &mut [&mut client], |_, clients| {
            clients[0].seen.keys.last() == Some(&(C, false))
        });
        let mut expected = vec![(KEY_LEFTCTRL, true)];
        if copied {
            for code in [C, X, V] {
                expected.extend([(code, true), (code, false)]);
            }
        }
        expected.extend([(KEY_LEFTCTRL, false), (C, true), (C, false)]);
        assert_eq!(client.seen.keys, expected, "{app}");
        for (code, pressed) in [
            (KEY_LEFTCTRL, true),
            (V, true),
            (V, false),
            (KEY_LEFTCTRL, false),
        ] {
            key(&mut compositor, code, pressed);
        }
        pump(&mut compositor, &mut [&mut client], |_, clients| {
            clients[0].seen.keys.len() == expected.len() + 4
        });
        assert_eq!(client.seen.presses.last(), Some(&(V, CONTROL_MASK)));
        // A paste the session types for a caller is no press of the person's, but it is this
        // device's own: it reaches the local clipboard as the person's keys do.
        let chord = [
            (KEY_LEFTCTRL, true),
            (V, true),
            (V, false),
            (KEY_LEFTCTRL, false),
        ];
        for (code, pressed) in chord {
            compositor.press_for_caller(code, pressed).unwrap();
        }
        pump(&mut compositor, &mut [&mut client], |_, clients| {
            clients[0].seen.keys.len() == expected.len() + 8
        });
        assert_eq!(client.seen.keys[expected.len() + 4..], chord, "{app}");
    }
}

/// With no press a window has not read, a key is routed in the call it arrives in: the shell
/// queues nothing, so a person's typing costs no wait.
#[test]
fn a_key_costs_no_wait_when_no_press_is_in_flight() {
    let waits = Rc::new(Cell::new(None));
    let mut compositor = headless(Box::new(Launching {
        waits: Rc::clone(&waits),
    }));
    let mut client = mapped_client(&mut compositor, "notes", (200, 100), [0, 255, 0, 255]);
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.keyboard_focused
    });
    let before = client.seen.keys.len();
    key(&mut compositor, KEY_N, true);
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.keys.len() == before + 1
    });
    assert_eq!(
        client.seen.presses.last(),
        Some(&(KEY_N, 0)),
        "the key went to the window at once, in the pass it came in"
    );
}

#[test]
fn keys_that_waited_for_a_launch_that_gave_up_go_where_keys_go() {
    let waits = Rc::new(Cell::new(None));
    let mut compositor = headless(Box::new(Launching {
        waits: Rc::clone(&waits),
    }));
    let mut client = mapped_client(&mut compositor, "files", (200, 100), [0, 0, 255, 255]);
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.keyboard_focused
    });

    // A launch in front of the person: their key waits for its window.
    waits.set(Some(1));
    key(&mut compositor, KEY_N, true);
    key(&mut compositor, KEY_N, false);
    pump(&mut compositor, &mut [&mut client], |_, _| true);
    assert!(
        client.seen.keys.is_empty(),
        "the key waits for the window on its way"
    );

    // The launch gave up: the key goes on to what has the keyboard.
    waits.set(None);
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.keys.len() == 2
    });
    assert_eq!(client.seen.keys, [(KEY_N, true), (KEY_N, false)]);
}

/// A window that never shows doesn't keep the person's keys: they wait a short while, then go to
/// what has the keyboard, and the keys after them go there at once.
#[test]
fn keys_stop_waiting_for_a_window_that_never_shows() {
    let waits = Rc::new(Cell::new(None));
    let mut compositor = headless(Box::new(Launching {
        waits: Rc::clone(&waits),
    }));
    let mut client = mapped_client(&mut compositor, "files", (200, 100), [0, 0, 255, 255]);
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.keyboard_focused
    });

    // A launch whose window never comes: the wait never ends on its own.
    waits.set(Some(1));
    let typed = std::time::Instant::now();
    key(&mut compositor, KEY_N, true);
    key(&mut compositor, KEY_N, false);
    pump(&mut compositor, &mut [&mut client], |_, _| true);
    assert!(
        client.seen.keys.is_empty(),
        "the key waits for the window on its way"
    );

    wait_out(&mut compositor, &mut client, 2, typed);
    let waited = typed.elapsed();
    assert!(
        waited >= Duration::from_millis(1500),
        "the keys waited a while for the window first, not {waited:?}"
    );
    assert_eq!(client.seen.keys, [(KEY_N, true), (KEY_N, false)]);
    assert!(waits.get().is_some(), "the launch still says it waits");

    // The wait gave up: the next key goes at once, not behind another wait.
    key(&mut compositor, KEY_N, true);
    key(&mut compositor, KEY_N, false);
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.keys.len() == 4
    });

    // That launch is over, with no key typed as it ended. The next launch's window gets the keys
    // typed for it: they wait again.
    waits.set(None);
    pump(&mut compositor, &mut [&mut client], |_, _| true);
    waits.set(Some(2));
    key(&mut compositor, KEY_N, true);
    pump(&mut compositor, &mut [&mut client], |_, _| true);
    assert_eq!(
        client.seen.keys.len(),
        4,
        "a key typed for the next launch waits for its window"
    );
}

/// Let the compositor run until `client` has heard `keys` keys, which the cap lets go 2 s after
/// `typed`: a key still waiting 10 s on fails.
fn wait_out(compositor: &mut Compositor, client: &mut TestClient, keys: usize, typed: Instant) {
    let deadline = typed
        .checked_add(Duration::from_secs(10))
        .expect("ten seconds on is a time");
    while client.seen.keys.len() < keys {
        assert!(
            Instant::now() < deadline,
            "the keys still wait for a window that never showed, 10 s on"
        );
        client.exchange();
        compositor
            .dispatch(Duration::from_millis(50))
            .expect("dispatch");
        client.exchange();
    }
}

/// Whether `client` hears `keys` keys within `within`, the compositor running all along.
fn heard_within(
    compositor: &mut Compositor,
    client: &mut TestClient,
    keys: usize,
    within: Duration,
) -> bool {
    let since = Instant::now();
    while since.elapsed() < within {
        client.exchange();
        compositor
            .dispatch(Duration::from_millis(5))
            .expect("dispatch");
        client.exchange();
        if client.seen.keys.len() >= keys {
            return true;
        }
    }
    client.seen.keys.len() >= keys
}

/// A compositor waiting for launch 1, which never shows, with a focused window "files" and a
/// launcher surface that takes the keyboard while `wants_keyboard` holds: the keys typed for the
/// launch gave up on it.
fn given_up() -> (Compositor, TestClient, Rc<RefCell<HostLog>>) {
    let waits = Rc::new(Cell::new(None));
    let mut compositor = headless(Box::new(Launching {
        waits: Rc::clone(&waits),
    }));
    let launcher = Rc::new(RefCell::new(HostLog::default()));
    compositor.add_surface(Rc::new(RefCell::new(Square::new(
        (0, 0, 10, 10),
        [0, 255, 0, 255],
        Rc::clone(&launcher),
    ))));
    let mut client = mapped_client(&mut compositor, "files", (200, 100), [0, 0, 255, 255]);
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.keyboard_focused
    });
    waits.set(Some(1));
    let typed = Instant::now();
    key(&mut compositor, KEY_N, true);
    key(&mut compositor, KEY_N, false);
    wait_out(&mut compositor, &mut client, 2, typed);
    (compositor, client, launcher)
}

/// Keys that gave up on a window wait for it no more: the launcher taking the keyboard and
/// letting it go doesn't start the wait for it again.
#[test]
fn a_launcher_after_a_give_up_starts_no_wait_for_that_window() {
    let (mut compositor, mut client, launcher) = given_up();
    launcher.borrow_mut().wants_keyboard = true;
    pump(&mut compositor, &mut [&mut client], |_, _| true);
    launcher.borrow_mut().wants_keyboard = false;
    pump(&mut compositor, &mut [&mut client], |_, _| true);
    key(&mut compositor, KEY_N, true);
    assert!(
        heard_within(&mut compositor, &mut client, 3, Duration::from_millis(500)),
        "a key after the launcher goes at once, not behind the window given up on"
    );
}

/// Keys that gave up on a window wait for it no more: the lock coming and going doesn't start the
/// wait for it again.
#[test]
fn the_lock_after_a_give_up_starts_no_wait_for_that_window() {
    let (mut compositor, mut client, _launcher) = given_up();
    compositor.lock_now().expect("lock");
    pump(&mut compositor, &mut [&mut client], |compositor, _| {
        compositor.locked()
    });
    compositor.unlock().expect("unlock");
    pump(&mut compositor, &mut [&mut client], |compositor, _| {
        !compositor.locked()
    });
    // A press: only a press starts a wait.
    key(&mut compositor, KEY_N, true);
    assert!(
        heard_within(&mut compositor, &mut client, 3, Duration::from_millis(500)),
        "a key after the lock goes at once, not behind the window given up on"
    );
}

/// Keys that gave up on one launch wait for the next, even one that follows straight on with no
/// moment between when nothing was on its way.
#[test]
fn keys_wait_for_a_launch_straight_after_one_they_gave_up_on() {
    let waits = Rc::new(Cell::new(None));
    let mut compositor = headless(Box::new(Launching {
        waits: Rc::clone(&waits),
    }));
    let mut client = mapped_client(&mut compositor, "files", (200, 100), [0, 0, 255, 255]);
    pump(&mut compositor, &mut [&mut client], |_, clients| {
        clients[0].seen.keyboard_focused
    });

    waits.set(Some(1));
    let typed = Instant::now();
    key(&mut compositor, KEY_N, true);
    key(&mut compositor, KEY_N, false);
    wait_out(&mut compositor, &mut client, 2, typed);

    // Another launch takes over from the first in the same turn.
    waits.set(Some(2));
    key(&mut compositor, KEY_N, true);
    assert!(
        !heard_within(&mut compositor, &mut client, 3, Duration::from_millis(500)),
        "the key waits for the next launch's window"
    );
}

/// With nothing focused, keys that gave up on a window reach the shell's own shortcuts: Super+X
/// typed for a window that never comes is the shell's once the wait gives up, and the next one at
/// once.
#[test]
fn the_shells_shortcuts_answer_once_keys_give_up_with_nothing_focused() {
    let waits = Rc::new(Cell::new(Some(1)));
    let mut compositor = headless(Box::new(Launching {
        waits: Rc::clone(&waits),
    }));
    let chords = Rc::new(RefCell::new(HostLog::default()));
    compositor.add_surface(Rc::new(RefCell::new(Chords {
        log: Rc::clone(&chords),
    })));

    let typed = Instant::now();
    press_keys(&mut compositor, &[KEY_LEFTMETA, KEY_X]);
    compositor
        .dispatch(Duration::from_millis(50))
        .expect("dispatch");
    assert!(
        chords.borrow().taken.is_empty(),
        "the chord waits for the window on its way"
    );
    let deadline = typed
        .checked_add(Duration::from_secs(10))
        .expect("ten seconds on is a time");
    while chords.borrow().taken.is_empty() {
        assert!(
            Instant::now() < deadline,
            "the chord still waits for a window that never showed, 10 s on"
        );
        compositor
            .dispatch(Duration::from_millis(50))
            .expect("dispatch");
    }
    assert_eq!(chords.borrow().taken, vec![(KEY_X, false)]);

    press_keys(&mut compositor, &[KEY_LEFTMETA, KEY_X]);
    compositor
        .dispatch(Duration::from_millis(50))
        .expect("dispatch");
    assert_eq!(
        chords.borrow().taken.len(),
        2,
        "the next chord is the shell's at once"
    );
}
