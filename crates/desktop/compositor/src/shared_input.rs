//! One driver of the whole desktop. Its presses travel through normal
//! desktop routing, but cancellation must never finish a click or a chord.

use std::collections::BTreeSet;
use std::time::Instant;

use smithay::backend::input::{ButtonState, KeyState};
use smithay::input::keyboard::Keycode;
use smithay::input::pointer::{ButtonEvent, MotionEvent};
use smithay::utils::{SERIAL_COUNTER, Serial};
use tilo_session_surface::super_tap;

use super::{Origin, State};
use crate::input::InputEvent;

#[derive(Default)]
pub(super) struct Holds {
    keys: BTreeSet<u32>,
    buttons: BTreeSet<u32>,
    /// A content drag arrived with its button already down elsewhere.
    carried: Option<(u32, Serial)>,
    /// A client's implicit pointer grab belongs to the press that began it.
    grab: Option<Serial>,
}

impl State {
    pub(crate) fn can_share_input(&self, now: Instant) -> bool {
        self.remote_input.admits(now, self.locked())
            && !self.remote_input.physically_holding_keys()
            && self.seats.desktop_keys().is_subset(&self.shared.keys)
            && self.buttons_down.is_subset(&self.shared.buttons)
            && self.pointer_grab()
                == self
                    .shared
                    .carried
                    .map(|(_, grab)| grab)
                    .or(self.shared.grab)
    }

    fn pointer_grab(&self) -> Option<Serial> {
        self.seat.get_pointer()?.with_grab(|serial, _| serial)
    }

    pub(crate) fn shared_input(&mut self, event: InputEvent) -> bool {
        let now = Instant::now();
        if !self.can_share_input(now) {
            self.cancel_shared_input();
            return false;
        }
        match event {
            InputEvent::Key { keycode, pressed } => {
                if self.seat.get_keyboard().is_none()
                    || pressed == self.shared.keys.contains(&keycode)
                    || (pressed && self.shared_key_would_wait())
                {
                    return false;
                }
                if !self.route_desktop_input(event, now, Origin::Elsewhere, true) {
                    // A clipboard chord may be refused after XKB saw
                    // the press. Its release won't be admitted either.
                    if self.remote_input.forget_withheld(keycode) {
                        self.forget_shared_key(keycode);
                    }
                    if !pressed {
                        self.cancel_shared_input();
                    }
                    return false;
                }
                if pressed {
                    self.shared.keys.insert(keycode);
                } else {
                    self.shared.keys.remove(&keycode);
                }
            }
            InputEvent::PointerButton { button, pressed } => {
                if let Some((owner, grab)) = self.shared.carried {
                    if pressed || owner != button || self.pointer_grab() != Some(grab) {
                        return false;
                    }
                    self.shared.carried = None;
                    return self.drag_button(
                        button,
                        false,
                        SERIAL_COUNTER.next_serial(),
                        self.now_ms(),
                    );
                }
                if pressed == self.shared.buttons.contains(&button) {
                    return false;
                }
                if !self.route_desktop_input(event, now, Origin::Elsewhere, true) {
                    if !pressed {
                        self.cancel_shared_input();
                    }
                    return false;
                }
                if pressed {
                    self.shared.buttons.insert(button);
                    self.shared.grab = self.pointer_grab();
                } else {
                    self.shared.buttons.remove(&button);
                    if self.shared.buttons.is_empty() {
                        self.shared.grab = None;
                    }
                }
            }
            InputEvent::PointerMotion { .. }
            | InputEvent::PointerMotionRelative { .. }
            | InputEvent::PointerAxis(_) => {
                return self.route_desktop_input(event, now, Origin::Elsewhere, true);
            }
            _ => return false,
        }
        true
    }

    pub(crate) fn carry_shared_drag(&mut self, offer: Vec<(String, Vec<u8>)>, button: u32) -> bool {
        if !self.can_share_input(Instant::now())
            || !self.shared.buttons.is_empty()
            || self.shared.carried.is_some()
            || !self.carry_drag_here(offer)
        {
            return false;
        }
        let Some(grab) = self.pointer_grab() else {
            self.cancel_drag();
            return false;
        };
        self.shared.carried = Some((button, grab));
        true
    }

    pub(crate) fn cancel_shared_input(&mut self) {
        let held = std::mem::take(&mut self.shared);
        if let Some((_, grab)) = held.carried
            && self.pointer_grab() == Some(grab)
        {
            self.cancel_drag();
        }
        if !held.keys.is_empty() {
            self.cancel_shared_keys(held.keys);
        }
        if !held.buttons.is_empty() {
            self.cancel_shared_buttons(held.buttons, held.grab);
        }
    }

    fn forget_shared_key(&mut self, keycode: u32) {
        self.seats.hold_person_key(keycode, false);
        if let Some(keyboard) = self.seat.get_keyboard() {
            keyboard.input_intercept(
                self,
                keycode.saturating_add(8).into(),
                KeyState::Released,
                |_, _, _| (),
            );
        }
    }

    fn cancel_shared_keys(&mut self, keys: BTreeSet<u32>) {
        if keys.iter().copied().any(super_tap::is_super_key)
            && let Some(tap) = &self.super_tap
        {
            let mut tap = tap.borrow_mut();
            tap.chord();
            tap.super_key(false, Instant::now(), false);
        }
        for code in keys {
            self.forget_shared_key(code);
            if self.surface_keys.release(code).is_none() {
                self.cancelled_keys.insert(code);
            }
        }
        self.clear_cancelled_keys();
    }

    /// Smithay keeps the keys forwarded to clients separately from XKB.
    /// Clear them off-focus, never through a grab or on a new hold.
    pub(crate) fn clear_cancelled_keys(&mut self) {
        if self.cancelled_keys.is_empty() {
            return;
        }
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        if keyboard.is_grabbed() {
            return;
        }
        let pressed = keyboard.pressed_keys();
        let mut clear = std::mem::take(&mut self.cancelled_keys);
        clear.retain(|code| !pressed.contains(&Keycode::from(code.saturating_add(8))));
        if clear.is_empty() {
            return;
        }
        let focus = keyboard.current_focus();
        keyboard.set_focus(self, None, SERIAL_COUNTER.next_serial());
        let time = self.now_ms();
        for code in clear {
            keyboard.input_forward(
                self,
                code.saturating_add(8).into(),
                KeyState::Released,
                SERIAL_COUNTER.next_serial(),
                time,
                false,
            );
        }
        let focus = self.lock_keeps_keyboard(focus);
        keyboard.set_focus(self, focus, SERIAL_COUNTER.next_serial());
    }

    fn cancel_shared_buttons(&mut self, buttons: BTreeSet<u32>, grab: Option<Serial>) {
        let mut released = Vec::new();
        for button in buttons {
            if self.seats.hold_person_button(button, false) {
                self.buttons_down.remove(&button);
                released.push(button);
            }
        }
        if let Some(index) = self.pressed_surface.take() {
            if let Some(surface) = self.surfaces.get_mut(index) {
                surface.pointer_leave();
            }
            self.refocus_pointer();
            return;
        }
        if released.is_empty() || !self.buttons_down.is_empty() || grab != self.pointer_grab() {
            return;
        }
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        // A click grab keeps its original target until unset. Give it
        // no pending focus, then clear the pointer's held buttons there.
        let serial = SERIAL_COUNTER.next_serial();
        let time = self.now_ms();
        let location = self.pointer;
        pointer.motion(
            self,
            None,
            &MotionEvent {
                location,
                serial,
                time,
            },
        );
        if grab.is_some() {
            pointer.unset_grab(self, serial, time);
        }
        for button in released {
            pointer.button(
                self,
                &ButtonEvent {
                    button,
                    state: ButtonState::Released,
                    serial,
                    time,
                },
            );
        }
        pointer.frame(self);
        self.refocus_pointer();
    }
}
