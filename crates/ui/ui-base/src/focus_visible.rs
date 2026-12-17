//! Focus-visible: the focus ring shows for keyboard focus only (`docs/design-language.md`, "Colour
//! roles"). A click or tap that focuses a control must never ring it; a Tab, an arrow or any other key
//! brings the ring back.

use std::cell::Cell;

use winit::event::{ElementState, WindowEvent};

thread_local! {
    // Moving the mouse transfers hover feedback without hiding the focus ring.
    static NAVIGATING: Cell<bool> = const { Cell::new(false) };
    static POINTER_LAST: Cell<bool> = const { Cell::new(false) };
    /// The built-in screen reader is on: it draws no cursor of its own, so the ring is where a
    /// person who also sees the screen follows it, whatever input moved the focus.
    static READER_ON: Cell<bool> = const { Cell::new(false) };
}

/// Note `event`: a key press makes focus visible, a pointer press or a touch hides it.
pub fn note(event: &WindowEvent) {
    let pointer = match event {
        // A key the window was handed as it took the keyboard (one held while the person switched
        // to it, or took a screenshot) and a modifier pressed alone move no focus: neither is the
        // person moving through the window by keyboard.
        WindowEvent::KeyboardInput {
            event,
            is_synthetic,
            ..
        } if event.state == ElementState::Pressed
            && !is_synthetic
            && !matches!(
                event.logical_key,
                winit::keyboard::Key::Named(
                    winit::keyboard::NamedKey::Shift
                        | winit::keyboard::NamedKey::Control
                        | winit::keyboard::NamedKey::Alt
                        | winit::keyboard::NamedKey::AltGraph
                        | winit::keyboard::NamedKey::Super
                        | winit::keyboard::NamedKey::Meta
                        | winit::keyboard::NamedKey::Hyper
                        | winit::keyboard::NamedKey::PrintScreen
                )
            ) =>
        {
            false
        }
        WindowEvent::MouseInput {
            state: ElementState::Pressed,
            ..
        }
        | WindowEvent::Touch(_) => true,
        WindowEvent::CursorMoved { .. }
        | WindowEvent::MouseWheel { .. }
        | WindowEvent::Focused(false) => {
            NAVIGATING.set(false);
            return;
        }
        _ => return,
    };
    NAVIGATING.set(!pointer);
    POINTER_LAST.with(|last| last.set(pointer));
}

/// Hide the ring until a key brings it back: a window reached by a finger, whose controls take
/// focus from a touch, never rings on the first focus it places itself. Like [`note`], it holds
/// for every window this thread hosts (a shell's embedded parts with it), not one window alone.
pub fn hide() {
    NAVIGATING.set(false);
    POINTER_LAST.with(|last| last.set(true));
}

/// The built-in screen reader is on (`on`) or off: while it is on the ring shows whatever input
/// moved the focus, a reader's double tap on touch included, since the reader draws no cursor of
/// its own. Like [`note`], it holds for every window this thread hosts.
pub fn reader(on: bool) {
    READER_ON.with(|reader| reader.set(on));
}

/// Whether hover effects should follow keyboard focus. Moving the pointer
/// takes them back even while the focused control still shows its ring.
#[must_use]
pub fn navigating() -> bool {
    NAVIGATING.get()
}

/// Whether a focus ring should show now: the screen reader is on, or the last focusing input was
/// the keyboard (or there has been none yet).
#[must_use]
pub fn shown() -> bool {
    READER_ON.with(Cell::get) || !POINTER_LAST.with(Cell::get)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_hides_the_ring_and_a_key_brings_it_back() {
        assert!(shown(), "nothing has happened yet: keyboard");
        note(&crate::synthetic_input::mouse_press());
        assert!(!shown(), "a click never shows the ring");
        note(&crate::synthetic_input::cursor_moved(4.0, 4.0));
        assert!(!shown(), "moving the pointer changes nothing");
        note(&crate::synthetic_input::keyboard_input(
            crate::synthetic_input::key_event(
                winit::keyboard::Key::Named(winit::keyboard::NamedKey::Tab),
                None,
                ElementState::Released,
            ),
        ));
        assert!(!shown(), "a key coming up is not a key press");
        for alone in [
            winit::keyboard::NamedKey::Shift,
            winit::keyboard::NamedKey::Super,
            winit::keyboard::NamedKey::Alt,
        ] {
            note(&crate::synthetic_input::keyboard_input(
                crate::synthetic_input::key_event(
                    winit::keyboard::Key::Named(alone),
                    None,
                    ElementState::Pressed,
                ),
            ));
            assert!(!shown(), "{alone:?} pressed alone moves no focus");
        }
        note(&crate::synthetic_input::keyboard_input(
            crate::synthetic_input::key_event(
                winit::keyboard::Key::Named(winit::keyboard::NamedKey::Tab),
                None,
                ElementState::Pressed,
            ),
        ));
        assert!(shown(), "the keyboard brings the ring back");
        note(&crate::synthetic_input::mouse_release());
        assert!(shown(), "a button coming up is not a click");
        note(&crate::synthetic_input::mouse_press());
        assert!(!shown(), "the next click hides it again");
    }
}
