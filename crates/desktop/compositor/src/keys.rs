//! Keys for surfaces: which surface a key goes to, and its repeat.
//! A key reaches a surface in one of two ways. A surface that wants the keyboard (an open
//! launcher, menu or panel) holds it: the client that had it is left, as it is for any other
//! surface taking the keys, so it stops drawing its caret, repeating keys and composing, and is
//! entered again when the surface gives them back. Any surface may also claim a
//! single press ([`ShellSurface::claim_key`]) whatever has the keyboard: the desktop's chords, the
//! volume and brightness keys. A claimed press's release goes to the same surface, and the window
//! never sees either.
//! Clients repeat held keys themselves from the seat's repeat info; surfaces get their
//! repeats from here, at the same delay and rate, while the key that started it stays held.
//! A client may also ask for the keys the desktop answers itself
//! (`zwp_keyboard_shortcuts_inhibit_manager_v1`): virtual machines, remote desktops and game
//! streaming want the machine they show to behave like the one in front. The inhibitor is granted
//! only to the surface holding keyboard focus while no surface is taking input and the
//! session is unlocked, follows focus, and stays off for the surface Ctrl+Alt+Escape took it from
//! until focus moves on. It suspends only the desktop's own chords: hardware keys, the release
//! chord and locking the session are decided before any client sees a key and stay with the
//! compositor.

use std::time::{Duration, Instant};

use smithay::reexports::wayland_server::Resource as _;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{SERIAL_COUNTER, Serial};
use smithay::wayland::keyboard_shortcuts_inhibit::{
    KeyboardShortcutsInhibitor, KeyboardShortcutsInhibitorSeat,
};

use crate::state::State;
use tilo_session_surface::surface::SurfaceKey;

/// How held keys repeat: after `delay` , `rate` times a second.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyRepeat {
    pub delay: Duration,
    /// Repeats a second; 0 turns repeating off.
    pub rate: u32,
}

impl Default for KeyRepeat {
    fn default() -> Self {
        Self {
            delay: Duration::from_millis(400),
            rate: 30,
        }
    }
}

impl KeyRepeat {
    fn interval(self) -> Option<Duration> {
        Duration::from_secs(1).checked_div(self.rate)
    }
}

/// A key repeating for a surface.
#[derive(Debug)]
struct Repeating {
    surface: usize,
    key: SurfaceKey,
    due: Instant,
}

/// The keys surfaces hold, and the one repeating.
#[derive(Debug, Default)]
pub(crate) struct SurfaceKeys {
    /// Each key whose press went to a surface, by evdev code, and that surface: its release
    /// goes there too.
    held: Vec<(u32, usize)>,
    repeating: Option<Repeating>,
    pub(crate) repeat: KeyRepeat,
    owner: Owner,
}

/// Who has the keyboard ([`State::sync_keyboard_owner`]).
#[derive(Debug, Default)]
enum Owner {
    /// The client with keyboard focus, if any.
    #[default]
    Focus,
    /// A surface, while no client has focus; the client it goes back to.
    Surface(Option<WlSurface>),
}

impl SurfaceKeys {
    /// The surface `keycode` 's press went to, forgetting it: the key was released.
    pub(crate) fn release(&mut self, keycode: u32) -> Option<usize> {
        if self
            .repeating
            .as_ref()
            .is_some_and(|repeating| repeating.key.keycode == keycode)
        {
            self.repeating = None;
        }
        let index = self.held.iter().position(|(held, _)| *held == keycode)?;
        Some(self.held.remove(index).1)
    }

    /// `key` 's press went to surface `index` ; it repeats there when `repeats` . Another key
    /// pressed stops what repeated before, as on every keyboard.
    pub(crate) fn press(&mut self, surface: usize, key: &SurfaceKey, repeats: bool, now: Instant) {
        self.held.retain(|(held, _)| *held != key.keycode);
        self.held.push((key.keycode, surface));
        self.repeating = (repeats && self.repeat.interval().is_some()).then(|| Repeating {
            surface,
            key: SurfaceKey {
                repeat: true,
                ..key.clone()
            },
            due: now.checked_add(self.repeat.delay).unwrap_or(now),
        });
    }

    /// When the next repeat is due.
    pub(crate) fn next_due(&self) -> Option<Instant> {
        self.repeating.as_ref().map(|repeating| repeating.due)
    }

    /// The repeat due by `now` : the surface and the key, or nothing.
    /// A beat the loop came to more than an interval late is gone, not owed: the person's press and
    /// its release may both be behind the stall, and a burst of catch-up repeats would type the key
    /// again for a press they already let go. The next repeat comes an interval from now, so a key
    /// still held carries on repeating once the loop is keeping time.
    pub(crate) fn due(&mut self, now: Instant) -> Vec<(usize, SurfaceKey)> {
        let Some(interval) = self.repeat.interval() else {
            self.repeating = None;
            return Vec::new();
        };
        let Some(repeating) = self.repeating.as_mut() else {
            return Vec::new();
        };
        let Some(late) = now.checked_duration_since(repeating.due) else {
            return Vec::new();
        };
        repeating.due = now.checked_add(interval).unwrap_or(now);
        if late > interval {
            return Vec::new();
        }
        vec![(repeating.surface, repeating.key.clone())]
    }
}

/// Whose shortcuts the desktop is holding back, and whose it took them from with the release chord.
#[derive(Debug, Default)]
pub(crate) struct ShortcutInhibit {
    /// The surface whose inhibitor is active.
    active: Option<WlSurface>,
    /// The surface the person took the shortcuts back from; not granted again until keyboard focus
    /// moves elsewhere.
    suspended: Option<WlSurface>,
}

impl ShortcutInhibit {
    /// Whether some client holds the desktop's own chords.
    pub(crate) fn is_active(&self) -> bool {
        self.active.is_some()
    }
}

impl State {
    /// Follow the session shell's own cell for whether the desktop's focus is its views: the shell
    /// holds it to answer the person's keys, and this keeps it current as the keyboard's owner
    /// moves, rather than on the session's next pass.
    pub(crate) fn follow_shell_seat(&mut self, seat: std::rc::Rc<std::cell::Cell<bool>>) {
        self.shell_seat = Some(seat);
        self.note_shell_seat();
    }

    /// Write whether the desktop's focus is the shell's views to the cell the shell holds: with no
    /// window holding or awaiting the keyboard, the shell's own controls answer the person's keys.
    fn note_shell_seat(&self) {
        if let Some(seat) = &self.shell_seat {
            seat.set(!self.locked() && self.keyboard_focus().is_none());
        }
    }

    /// Whether a surface holds the keyboard now: one that wants it, above the lock while
    /// locked, unless a seat's keys are being delivered.
    pub(crate) fn surface_holds_keys(&self) -> bool {
        let locked = self.locked();
        !self.seat_keys_only
            && self
                .surfaces
                .iter()
                .any(|surface| (!locked || surface.above_lock()) && surface.wants_keyboard())
    }

    /// Keep one owner of the keyboard: while a surface holds it no client has focus, and the
    /// client that had it has it back with the keys.
    pub(crate) fn sync_keyboard_owner(&mut self) {
        self.clear_cancelled_keys();
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let serial = SERIAL_COUNTER.next_serial();
        match (self.surface_holds_keys(), &mut self.surface_keys.owner) {
            (true, owner @ Owner::Focus) => {
                let back = keyboard.current_focus();
                *owner = Owner::Surface(back.clone());
                if back.is_some() {
                    keyboard.set_focus(self, None, serial);
                }
            }
            (false, owner @ Owner::Surface(_)) => {
                if let Owner::Surface(back) = std::mem::take(owner) {
                    let back = self.lock_keeps_keyboard(back.filter(WlSurface::is_alive));
                    keyboard.set_focus(self, back, serial);
                }
            }
            _ => {}
        }
        self.note_shell_seat();
    }

    /// Give `focus` the keyboard among the clients; while a surface holds it, that is
    /// where it goes back to.
    pub(crate) fn set_keyboard_focus(&mut self, focus: Option<WlSurface>, serial: Serial) {
        // While the session is locked the keyboard is the lock screen's: a window that maps, asks
        // to be activated or is focused behind the lock never takes it from what unlocks.
        let focus = self.lock_keeps_keyboard(focus);
        if let Owner::Surface(back) = &mut self.surface_keys.owner {
            *back = focus;
        } else if let Some(keyboard) = self.seat.get_keyboard() {
            keyboard.set_focus(self, focus, serial);
        }
        self.note_shell_seat();
    }

    /// The client surface the keyboard belongs to: the one with keyboard focus, or the one it
    /// goes back to while a surface holds it.
    pub(crate) fn keyboard_focus(&self) -> Option<WlSurface> {
        match &self.surface_keys.owner {
            Owner::Surface(back) => back.clone(),
            Owner::Focus => self.seat.get_keyboard()?.current_focus(),
        }
    }

    /// Grant or withdraw shortcut inhibition for this moment: only the focused surface, and only
    /// while the session is unlocked and no surface is taking input.
    pub(crate) fn sync_shortcut_inhibit(&mut self) {
        let allowed = !self.locked() && matches!(self.surface_keys.owner, Owner::Focus);
        let focus = self.keyboard_focus();
        if self.shortcut_inhibit.suspended.is_some() && self.shortcut_inhibit.suspended != focus {
            self.shortcut_inhibit.suspended = None;
        }
        let target = focus
            .filter(|_| allowed)
            .filter(|surface| self.shortcut_inhibit.suspended.as_ref() != Some(surface))
            .filter(|surface| Self::inhibitor_for(&self.seat, surface).is_some());
        if self.shortcut_inhibit.active == target {
            return;
        }
        if let Some(previous) = self.shortcut_inhibit.active.take()
            && let Some(inhibitor) = Self::inhibitor_for(&self.seat, &previous)
        {
            inhibitor.inactivate();
        }
        if let Some(surface) = target
            && let Some(inhibitor) = Self::inhibitor_for(&self.seat, &surface)
        {
            inhibitor.activate();
            self.shortcut_inhibit.active = Some(surface);
        }
    }

    /// The release chord: give the desktop's shortcuts back now. `false` when no client held them.
    pub(crate) fn suspend_shortcut_inhibit(&mut self) -> bool {
        let Some(surface) = self.shortcut_inhibit.active.take() else {
            return false;
        };
        if let Some(inhibitor) = Self::inhibitor_for(&self.seat, &surface) {
            inhibitor.inactivate();
        }
        self.shortcut_inhibit.suspended = Some(surface);
        true
    }

    /// A client's inhibitor object is gone: whatever it held, it no longer holds.
    pub(crate) fn inhibitor_gone(&mut self, surface: &WlSurface) {
        if self.shortcut_inhibit.active.as_ref() == Some(surface) {
            self.shortcut_inhibit.active = None;
        }
        if self.shortcut_inhibit.suspended.as_ref() == Some(surface) {
            self.shortcut_inhibit.suspended = None;
        }
    }

    /// The client's inhibitor on `surface` , if it asked for one.
    fn inhibitor_for(
        seat: &smithay::input::Seat<Self>,
        surface: &WlSurface,
    ) -> Option<KeyboardShortcutsInhibitor> {
        seat.keyboard_shortcuts_inhibitor_for_surface(surface)
    }
}

#[cfg(test)]
#[allow(
    clippy::arithmetic_side_effects,
    reason = "test clocks: instants a few seconds apart"
)]
mod tests {
    use super::*;
    use tilo_session_surface::surface::KeyModifiers;

    fn key(keycode: u32) -> SurfaceKey {
        SurfaceKey {
            keycode,
            at: Instant::now(),
            pressed: true,
            repeat: false,
            keysym: 0x61,
            unmodified_keysym: 0x61,
            latin_keysym: 0x61,
            text: Some("a".to_owned()),
            modifiers: KeyModifiers::default(),
        }
    }

    tilo_test_env::scenario! {
        /// Key repeat.
        fn a_held_key_repeats_until_released_or_another_is_pressed;

        phase a_held_key_repeats_after_the_delay_at_the_rate_until_released;
        {
            let mut keys = SurfaceKeys {
                repeat: KeyRepeat {
                    delay: Duration::from_millis(100),
                    rate: 10,
                },
                ..SurfaceKeys::default()
            };
            let start = Instant::now();
            keys.press(2, &key(30), true, start);
            assert!(keys.due(start + Duration::from_millis(99)).is_empty());
            let first = keys.due(start + Duration::from_millis(100));
            assert_eq!(first.len(), 1);
            assert_eq!(first[0].0, 2);
            assert!(first[0].1.repeat && first[0].1.pressed);
            // One interval on, the key repeats again; the next one is due a beat after it, not at the
            // beat the first repeat kept.
            assert_eq!(keys.due(start + Duration::from_millis(200)).len(), 1);
            assert_eq!(keys.due(start + Duration::from_millis(300)).len(), 1);
            assert_eq!(keys.release(30), Some(2));
            assert!(keys.next_due().is_none());
            assert!(keys.due(start + Duration::from_secs(1)).is_empty());
        }

        phase another_press_stops_the_repeat_and_keys_that_do_not_repeat_never_start;
        {
            let mut keys = SurfaceKeys::default();
            let now = Instant::now();
            keys.press(0, &key(30), true, now);
            keys.press(0, &key(42), false, now);
            assert!(keys.next_due().is_none());
            assert_eq!(keys.release(42), Some(0));
            assert_eq!(keys.release(30), Some(0));
            assert_eq!(keys.release(30), None);
        }

        phase a_stalled_loop_does_not_type_the_key_again;
        {
            let mut keys = SurfaceKeys::default();
            let now = Instant::now();
            keys.press(0, &key(30), true, now);
            // The press and the release are both behind the stall: nothing of the beat the loop missed
            // is typed, and the key is not left owing a burst of repeats when the loop keeps time
            // again.
            assert!(keys.due(now + Duration::from_secs(1)).is_empty());
            assert!(
                keys.next_due()
                    .is_some_and(|due| due > now + Duration::from_secs(1))
            );
            // Keeping time again, a key still held repeats on the beat.
            assert_eq!(
                keys.due(now + Duration::from_secs(1) + Duration::from_millis(34))
                    .len(),
                1
            );
        }
    }
}
