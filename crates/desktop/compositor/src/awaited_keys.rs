//! Keys typed for a window that has not shown yet. A person who opens an app and types at once
//! (Ctrl+N as Notes opens) types at the place the desktop shows for the window on its way: the
//! client has no surface on screen yet, nothing has the keyboard, and a key routed then reaches no
//! one. So while the policy says the keyboard waits for such a window
//! ([`crate::policy::WindowPolicy::keyboard_awaits_window`]), the person's keys wait, in order,
//! and are routed once it no longer does: to the window, which takes the keyboard as it shows, or
//! wherever keys go once the launch gave up. They wait before the keymap reads them, so each is
//! read in its turn with the keys held around it, as if typed then.
//!
//! A key the person holds while the wait starts goes on as it went: only a press starts the wait,
//! and everything after it queues behind, its release included. The session's lock and a surface
//! holding the keyboard (a launcher, a menu) take keys at once, never behind a window.
//!
//! A window that never shows doesn't keep the keys: after [`LONGEST_WAIT`] the keys that waited
//! go where keys go (the window that has the keyboard, the shell's shortcuts), and the keys after
//! them go there at once for as long as the policy waits for that same window. The lock or a
//! launcher coming and going between doesn't start the wait for it again; the next window waited
//! for, even one straight after, has its keys wait for it.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use smithay::utils::SERIAL_COUNTER;

use crate::policy::KeyboardWait;
use crate::state::{Origin, State};

/// The longest a key waits for a window: longer than an app takes to show, short enough that a
/// person whose window never comes gets their keys back.
pub(crate) const LONGEST_WAIT: Duration = Duration::from_secs(2);

/// The keys waiting for a window, oldest first. Keep each key's origin so a remote key
/// cannot become a press of the person's when the window arrives.
#[derive(Debug, Default)]
pub(crate) struct AwaitedKeys {
    queue: VecDeque<(u32, bool, Instant, Origin)>,
    /// When the oldest key in the queue started waiting.
    since: Option<Instant>,
    /// The window the keys waited for past [`LONGEST_WAIT`]: keys no longer wait for it.
    gave_up: Option<KeyboardWait>,
}

impl AwaitedKeys {
    /// When the keys waiting now stop waiting however the window fares.
    pub(crate) fn next_due(&self) -> Option<Instant> {
        // A time past what an `Instant` holds is past already: the keys stop waiting, never wait on.
        self.since
            .map(|since| since.checked_add(LONGEST_WAIT).unwrap_or(since))
    }
}

impl State {
    /// A shared keyboard can lose its lease before an opening window
    /// arrives. Never put that input behind a launch or a local key.
    pub(crate) fn shared_key_would_wait(&mut self) -> bool {
        !self.awaited_keys.queue.is_empty() || self.keyboard_waits()
    }

    /// Whether the keyboard waits for a window that has not shown: the policy says so, the keys
    /// haven't given up on that window, and nothing else takes keys now.
    fn keyboard_waits(&mut self) -> bool {
        if self.locked() || self.seat_keys_only || self.surface_holds_keys() {
            return false;
        }
        let awaited = self.policy.keyboard_awaits_window();
        self.forget_give_up_unless(awaited);
        awaited.is_some_and(|awaited| self.awaited_keys.gave_up != Some(awaited))
    }

    /// Forget the window the keys gave up on once the policy waits for it no more.
    fn forget_give_up_unless(&mut self, awaited: Option<KeyboardWait>) {
        if self.awaited_keys.gave_up != awaited {
            self.awaited_keys.gave_up = None;
        }
    }

    /// Queue the key `keycode` going down or up at `at` when it is typed for a window on its way, or
    /// behind keys that are. Whether it was queued; one that was not is routed now.
    pub(crate) fn await_window_with_key(
        &mut self,
        keycode: u32,
        pressed: bool,
        at: Instant,
        origin: Origin,
    ) -> bool {
        self.route_awaited_keys();
        let waits = if self.awaited_keys.queue.is_empty() {
            pressed && self.keyboard_waits()
        } else {
            true
        };
        if waits {
            if self.awaited_keys.queue.is_empty() {
                self.awaited_keys.since = Some(Instant::now());
            }
            self.awaited_keys
                .queue
                .push_back((keycode, pressed, at, origin));
        }
        waits
    }

    /// Route the keys that waited for a window, in order, once the keyboard no longer waits for it
    /// or they waited [`LONGEST_WAIT`].
    pub(crate) fn route_awaited_keys(&mut self) {
        if self.awaited_keys.queue.is_empty() {
            // Asked every turn, so a give-up ends with the wait it gave up on, keys typed or not.
            if self.awaited_keys.gave_up.is_some() {
                let awaited = self.policy.keyboard_awaits_window();
                self.forget_give_up_unless(awaited);
            }
            return;
        }
        if self
            .awaited_keys
            .next_due()
            .is_some_and(|due| Instant::now() >= due)
        {
            tracing::warn!(
                keys = self.awaited_keys.queue.len(),
                "the window the keys waited for never showed; they go where keys go"
            );
            self.awaited_keys.gave_up = self.policy.keyboard_awaits_window();
        }
        if self.keyboard_waits() {
            return;
        }
        self.awaited_keys.since = None;
        let keys = std::mem::take(&mut self.awaited_keys.queue);
        tracing::debug!(
            keys = keys.len(),
            "keys typed for a window on its way reach it"
        );
        for (keycode, pressed, at, origin) in keys {
            let time = self.now_ms();
            self.key(
                keycode,
                pressed,
                SERIAL_COUNTER.next_serial(),
                time,
                at,
                origin,
            );
        }
    }
}
