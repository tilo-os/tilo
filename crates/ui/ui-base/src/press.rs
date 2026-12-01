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

pub use tilo_actions::remote::press_points::current;
use tilo_actions::remote::press_points::pressing;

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
        pressing(Some(serial));
    }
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
/// routing: a request a program, an agent or a timer makes inherits nothing.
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
        press
    })
}

pub fn forget() {
    pressing(None);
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
        forget();
        assert_eq!(current(), None);
    }
}
