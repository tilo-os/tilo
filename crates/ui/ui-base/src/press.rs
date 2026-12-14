//! The input serial of the person's press this window is handling, once it handled one.
//!
//! The compositor issues a serial with every input event it delivers, and the window reads it
//! with the event. An invocation a control makes is that press's: it names the serial, and the
//! host admits it as the person's own when the compositor issued that serial to this window. An
//! app cannot mint one, and the serial names no authority of its own: only the compositor's
//! record of the press it delivered, which the session hands the device's daemon, makes it count.
//!
//! The serial is kept per thread: the window's events, and the controls that answer them, are
//! that thread's.

use tilo_actions::remote::press_points::pressing;
pub use tilo_actions::remote::press_points::{current, take_for, take_for_call};

/// The window is handling a press delivered with `serial`: an invocation made while it handles
/// it names it. Every other event leaves the press it follows where it was.
pub fn note_event(event: &winit::event::WindowEvent, serial: u32) {
    use winit::event::{ElementState, TouchPhase, WindowEvent};
    let press = match event {
        WindowEvent::MouseInput { state, .. } => *state == ElementState::Pressed,
        WindowEvent::KeyboardInput { event, .. } => event.state == ElementState::Pressed,
        WindowEvent::Touch(touch) => touch.phase == TouchPhase::Started,
        _ => false,
    };
    if press {
        // A held key's repeat comes with its press's serial: it is that press, not a new one.
        if matches!(event, WindowEvent::KeyboardInput { event, .. } if event.repeat) {
            pressing(Some(serial));
        } else {
            tilo_actions::remote::press_points::pressed_anew(serial);
        }
        TOUCH.set(match event {
            WindowEvent::Touch(touch) => Some((touch.id, serial)),
            _ => None,
        });
    }
}

/// The window handles `event`, which came with no serial: a finger that lands with none names
/// no press.
pub fn note_unnumbered(event: &winit::event::WindowEvent) {
    if let winit::event::WindowEvent::Touch(touch) = event
        && touch.phase == winit::event::TouchPhase::Started
    {
        TOUCH.set(None);
    }
}

thread_local! {
    static TOUCH: std::cell::Cell<Option<(u64, u32)>> = const { std::cell::Cell::new(None) };
}

/// The serial [`note_event`] noted as finger `id` landed, once, while no other press followed
/// it. `None` for a touch the window noted no serial for.
#[must_use]
pub fn of_touch(id: u64) -> Option<u32> {
    let (finger, serial) = TOUCH.take()?;
    (finger == id).then_some(serial)
}

/// The window is handling the press of `serial`: what the host that delivers the person's input
/// with it says, and what an invocation made now names.
pub fn note(serial: u32) {
    pressing(Some(serial));
}

/// The press this window is handling answered the control standing at `rect` in it (in the
/// window's logical pixels): a call the press makes carries the control's rect, which the
/// person's question stands beside. What a key press says, which has no point of its own.
pub fn note_control(rect: crate::kurbo::Rect) {
    if let Some(serial) = current() {
        tilo_actions::remote::press_points::note(serial, area_of(rect));
    }
}

/// The press the person is making on the shell's own surfaces answered the control standing at
/// `rect` in it: what a call the press makes carries, as [`note_control`] says for a window's own
/// press. These surfaces name their press by the one the session is handling, not by a serial
/// their host issued.
pub fn note_handled_control(rect: crate::kurbo::Rect) {
    tilo_actions::remote::press_points::note_handled(area_of(rect));
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "a control's place in its window is a few thousand pixels at most"
)]
fn area_of(rect: crate::kurbo::Rect) -> tilo_actions::remote::asked::PressRect {
    tilo_actions::remote::asked::PressRect {
        x: rect.x0.round() as i32,
        y: rect.y0.round() as i32,
        w: rect.width().round() as i32,
        h: rect.height().round() as i32,
    }
}

/// The rect of the control the press this thread's window is handling answered, when the window
/// noted one: the button, row or key a panel the press opened stands beside.
#[must_use]
pub fn control() -> Option<crate::kurbo::Rect> {
    let at = tilo_actions::remote::press_points::of(current()?)?;
    Some(crate::kurbo::Rect::new(
        f64::from(at.x),
        f64::from(at.y),
        f64::from(at.x.saturating_add(at.w)),
        f64::from(at.y.saturating_add(at.h)),
    ))
}

/// Forget the newest input, so a test's press does not outlive it on a reused thread.
/// The window is handling no press the compositor delivered: a call it makes now names none.
/// An assistive activation is one such act: no input serial reaches the window with it, so it
/// must not name the last press it handled.
pub fn unhandled() {
    pressing(None);
}

/// What the window's input routing is doing with the press it carries.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Routing {
    /// No input of the person's is being routed.
    None,
    /// The input of the press is being routed to the tree: the press is still to be named by an
    /// invocation of one of the actions the control the input reached is bound to.
    Carrying {
        press: Option<u32>,
        reached: Vec<tilo_action_types::ActionAddress>,
    },
    /// The press is named: a later invocation of this routing names none.
    Named,
}

thread_local! {
    static ROUTING: std::cell::RefCell<Routing> = const { std::cell::RefCell::new(Routing::None) };
}

/// Run `act` as the window routing the person's press of `press` to its tree. The press is named
/// only by an invocation of an action the control the input reached is bound to
/// ([`reached`]), and by the first one only: a sibling's emit, a program's, or one a callback the
/// press runs makes names none.
pub fn routing<R>(press: Option<u32>, act: impl FnOnce() -> R) -> R {
    struct Restore(Routing);
    impl Drop for Restore {
        fn drop(&mut self) {
            ROUTING.with(|routing| {
                *routing.borrow_mut() = std::mem::replace(&mut self.0, Routing::None)
            });
        }
    }
    let _restore = Restore(ROUTING.with(|routing| {
        routing.replace(Routing::Carrying {
            press,
            reached: Vec::new(),
        })
    }));
    act()
}

/// The person's input this window routes reached the control bound to `actions`: the hit test's
/// answer for a pointer, the focused control for a key, the target of an assistive activation.
/// An invocation of one of them names the press; nothing else the routing queues does. Outside
/// a routing, or once the press is named, it changes nothing.
pub fn reached(actions: impl IntoIterator<Item = tilo_action_types::ActionAddress>) {
    ROUTING.with(|routing| {
        if let Routing::Carrying { reached, .. } = &mut *routing.borrow_mut() {
            *reached = actions.into_iter().collect();
        }
    });
}

/// The press an invocation of `address` queued now was made in: while the window routes the
/// person's input, the first invocation of an action the reached control is bound to is the
/// press's, and every other invocation of that routing names none. `None` outside such a
/// routing: a request a program, an agent or a timer makes inherits nothing. A press another
/// call took already ([`take_for_call`]) is named by none.
#[must_use]
pub fn routed(address: &tilo_action_types::ActionAddress) -> Option<u32> {
    ROUTING.with(|routing| {
        let mut routing = routing.borrow_mut();
        let Routing::Carrying { press, reached } = &*routing else {
            return None;
        };
        if !reached.contains(address) {
            return None;
        }
        let press = *press;
        *routing = Routing::Named;
        press.and_then(tilo_actions::remote::press_points::take)
    })
}

pub fn forget() {
    tilo_actions::remote::press_points::forget();
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::event::{ElementState, MouseButton, WindowEvent};

    #[allow(
        unsafe_code,
        reason = "winit's dummy device is how a test names no device"
    )]
    #[test]
    fn a_press_sets_the_serial_and_other_events_leave_it() {
        forget();
        note_event(
            &WindowEvent::MouseInput {
                device_id: winit::event::DeviceId::dummy(),
                state: ElementState::Pressed,
                button: MouseButton::Left,
            },
            7,
        );
        assert_eq!(
            current(),
            Some(7),
            "the press an invocation made now follows"
        );
        note_event(
            &WindowEvent::MouseInput {
                device_id: winit::event::DeviceId::dummy(),
                state: ElementState::Released,
                button: MouseButton::Left,
            },
            9,
        );
        assert_eq!(current(), Some(7), "a release is no press");
        note_event(&WindowEvent::RedrawRequested, 11);
        assert_eq!(current(), Some(7), "a redraw is no press");
        assert_eq!(of_touch(0), None, "a touch noted no serial for");
        forget();
        assert_eq!(current(), None);
    }

    /// An edit an effect submits for the invocation it runs, while the person's click waits:
    /// the edit goes as that invocation's step, and the click's own call still carries the press.
    #[test]
    fn a_call_continuing_an_invocation_leaves_the_press_to_the_persons_call() {
        forget();
        note(9);
        let target = tilo_actions::remote::RemoteActionTarget {
            provider: "app".into(),
            address: tilo_actions::ActionAddress::new("doc", "edit"),
        };
        let mut call = tilo_actions::remote::InvokeRequest::plain(target, Default::default());
        call.on_behalf_of = Some(tilo_actions::InvocationId::new());
        assert_eq!(take_for(&call), None, "the step takes no press");
        call.on_behalf_of = None;
        assert_eq!(take_for(&call), Some(9), "the click's call takes it");
        forget();
    }

    /// One press that reaches two calls: the control's action the window routes it to takes the
    /// press, and a call its code makes after carries none, so it is asked as the app's own, as
    /// any call no press made, never refused as a press used twice. Whichever call comes first
    /// takes it. A new press is the next call's, though it carries the serial the last one did.
    #[allow(
        unsafe_code,
        reason = "winit's dummy device is how a test names no device"
    )]
    #[test]
    fn one_press_goes_on_one_call_however_the_call_reaches_it() {
        let open = tilo_action_types::ActionAddress::new("doc", "open");
        for routed_first in [true, false] {
            forget();
            note(9);
            let (first, second) = routing(Some(9), || {
                reached([open.clone()]);
                if routed_first {
                    (routed(&open), take_for_call())
                } else {
                    (take_for_call(), routed(&open))
                }
            });
            assert_eq!(
                (first, second),
                (Some(9), None),
                "routed first: {routed_first}"
            );
        }
        note_event(
            &WindowEvent::MouseInput {
                device_id: winit::event::DeviceId::dummy(),
                state: ElementState::Pressed,
                button: MouseButton::Left,
            },
            9,
        );
        assert_eq!(
            take_for_call(),
            Some(9),
            "the new press goes on its first call"
        );
        let click = |serial| {
            note_event(
                &WindowEvent::MouseInput {
                    device_id: winit::event::DeviceId::dummy(),
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                },
                serial,
            );
        };
        click(10);
        assert_eq!(take_for_call(), Some(10));
        click(11);
        assert_eq!(take_for_call(), Some(11));
        // The earlier press, held and handed on after the newer one: its call went already.
        note(10);
        assert_eq!(
            take_for_call(),
            None,
            "a press noted again goes on no second call"
        );
        forget();
    }

    /// A held key repeats with the serial of its press: the repeats are that press, already on
    /// its call, so a call a repeat makes carries none and is asked as the app's own, as it is
    /// for any call no press made, never refused as a press used twice.
    #[test]
    fn a_held_keys_repeat_is_its_press_not_a_new_one() {
        use crate::synthetic_input::{key_event, keyboard_input};
        use winit::keyboard::{Key, NamedKey};
        forget();
        let key = |repeat| {
            let mut event = key_event(Key::Named(NamedKey::Enter), None, ElementState::Pressed);
            event.repeat = repeat;
            note_event(&keyboard_input(event), 20);
        };
        key(false);
        assert_eq!(take_for_call(), Some(20), "the press goes on its call");
        key(true);
        assert_eq!(take_for_call(), None, "its repeat goes on no second call");
        assert_eq!(current(), Some(20), "a repeat is still the press");
        forget();
    }

    #[test]
    fn a_touch_names_its_own_serial_once_and_only_until_another_press() {
        use winit::event::TouchPhase::Started;
        let started = winit::event::Touch {
            device_id: winit::event::DeviceId::dummy(),
            phase: Started,
            location: winit::dpi::PhysicalPosition::new(0.0, 0.0),
            force: None,
            id: 0,
        };
        let touch = |id, serial| {
            note_event(
                &WindowEvent::Touch(winit::event::Touch { id, ..started }),
                serial,
            );
        };
        touch(2, 5);
        assert_eq!(of_touch(3), None, "another finger");
        touch(2, 6);
        assert_eq!(of_touch(2), Some(6));
        assert_eq!(of_touch(2), None, "once");
        touch(2, 7);
        note_event(
            &crate::synthetic_input::named_key(winit::keyboard::NamedKey::Enter),
            8,
        );
        assert_eq!(of_touch(2), None, "a key between");
        touch(2, 9);
        note_unnumbered(&WindowEvent::Touch(winit::event::Touch {
            id: 2,
            ..started
        }));
        assert_eq!(of_touch(2), None, "a finger that landed with no serial");
    }
}
