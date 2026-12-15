//! Idle dimming and blanking, and outputs turned off and on.
//! [`crate::idle::SessionManager`] decides; this applies its decisions: the dim lowers the
//! session's backlight or darkens the scene ([`crate::dim`]), a blank switches every panel off
//! through [`crate::output_power`], and locking or suspending is handed to the session
//! ([`crate::Compositor::take_session_events`]), which starts its lock client or asks logind.

use std::time::Instant;

use smithay::output::Output;
use smithay::utils::Point;

use crate::dim::ScreenDimmer;
use crate::idle::{Holds, IdleConfig, LockedBy, SessionManager, SessionTransition};
use crate::state::State;

/// The idle state machine, the dim, and what the session has to act on.
pub(crate) struct Idle {
    pub(crate) session: SessionManager,
    pub(crate) dimmer: ScreenDimmer,
    /// Lock and suspend transitions for the session, oldest first.
    pub(crate) events: Vec<SessionTransition>,
    /// Whose the lock the session has is: the idle timer's, or the person's.
    pub(crate) lock_of: LockedBy,
    /// Something outside the compositor holds the machine awake.
    pub(crate) suspend_held: bool,
    /// Something outside the compositor says the person is there without touching anything: an
    /// app's `Inhibit IDLE` , a presentation.
    pub(crate) held: bool,
}

impl Idle {
    pub(crate) fn new() -> Self {
        Self {
            session: SessionManager::new(IdleConfig::default(), Instant::now()),
            dimmer: ScreenDimmer::default(),
            events: Vec::new(),
            lock_of: LockedBy::Person,
            suspend_held: false,
            held: false,
        }
    }
}

impl State {
    /// The person touched something: wake and undim the displays.
    pub(crate) fn note_input(&mut self) {
        let transitions = self.idle.session.note_activity(Instant::now());
        self.apply_idle(transitions, LockedBy::Person);
    }

    /// Advance the idle timers; an idle-inhibit surface, a hold from outside or a suspend hold
    /// keeps them from firing.
    pub(crate) fn tick_idle(&mut self) {
        let holds = Holds {
            idle: self.idle_inhibited() || self.idle.held,
            suspend: self.idle.suspend_held,
        };
        let transitions = self.idle.session.tick_inhibited(Instant::now(), holds);
        self.apply_idle(transitions, LockedBy::IdleTimer);
    }

    /// Whether the lock the session has is the idle timer's rather than the person's.
    pub(crate) fn lock_by_idle(&self) -> bool {
        self.idle.session.is_locked() && self.idle.lock_of == LockedBy::IdleTimer
    }

    /// Apply what the idle state machine decided, `locked_by` saying whose the lock is when one is
    /// among the transitions.
    pub(crate) fn apply_idle(&mut self, transitions: Vec<SessionTransition>, locked_by: LockedBy) {
        if transitions.is_empty() {
            return;
        }
        for transition in transitions {
            match transition {
                SessionTransition::Dimmed => self.idle.dimmer.dim(),
                SessionTransition::Undimmed => self.idle.dimmer.restore(),
                SessionTransition::Blanked => self.output_power.set_blanked(true),
                SessionTransition::Woke => self.output_power.set_blanked(false),
                SessionTransition::Locked => {
                    self.cancel_shared_input();
                    self.idle.lock_of = locked_by;
                    self.idle.events.push(transition);
                }
                SessionTransition::Unlocked => {
                    self.idle.lock_of = LockedBy::Person;
                    self.idle.events.push(transition);
                }
                SessionTransition::Suspend => self.idle.events.push(transition),
            }
        }
        self.idle
            .dimmer
            .keep_session_truthful(&mut self.idle.session);
    }

    /// A lock client locked the session: idle locking has nothing left to do, and the lock surface
    /// shows at full brightness.
    pub(crate) fn lock_shown(&mut self) {
        self.cancel_shared_input();
        let transitions = self.idle.session.request_lock(Instant::now());
        let display: Vec<SessionTransition> = transitions
            .into_iter()
            .filter(|transition| *transition != SessionTransition::Locked)
            .collect();
        self.apply_idle(display, LockedBy::Person);
    }

    /// The lock client unlocked the session after verifying the person.
    pub(crate) fn lock_lifted(&mut self) {
        let transitions = self.idle.session.request_unlock(Instant::now());
        let display: Vec<SessionTransition> = transitions
            .into_iter()
            .filter(|transition| *transition != SessionTransition::Unlocked)
            .collect();
        self.apply_idle(display, LockedBy::Person);
    }

    /// Every known output's name and whether a configuration keeps it on.
    pub(crate) fn output_states(&self) -> Vec<(String, bool)> {
        self.space
            .outputs()
            .map(|output| (output.name(), true))
            .chain(
                self.disabled_outputs
                    .iter()
                    .map(|output| (output.name(), false)),
            )
            .collect()
    }

    /// Every known output: its connector, whether it is on, its logical rectangle while it is, and
    /// the colour `colour` says it shows.
    pub(crate) fn output_infos(
        &self,
        colour: impl Fn(&Output) -> tilo_color_pipeline::hdr_display::DisplayCapabilities,
    ) -> Vec<crate::output::OutputInfo> {
        let primary = self.primary_monitor();
        self.space
            .outputs()
            .map(|output| crate::output::OutputInfo {
                name: output.name(),
                monitor: crate::output::monitor_of(output).0,
                label: crate::output::monitor_of(output).1,
                enabled: true,
                rect: self
                    .space
                    .output_geometry(output)
                    .map(|rect| (rect.loc.x, rect.loc.y, rect.size.w, rect.size.h)),
                scale: output.current_scale().fractional_scale(),
                transform: output.current_transform(),
                primary: primary.as_deref() == Some(crate::output::monitor_of(output).0.as_str()),
                mode: output
                    .current_mode()
                    .map(|mode| (mode.size.w, mode.size.h, mode.refresh)),
                description: Some(output.description()),
                colour: colour(output),
            })
            .chain(self.disabled_outputs.iter().map(|output| {
                crate::output::OutputInfo {
                    name: output.name(),
                    monitor: crate::output::monitor_of(output).0,
                    label: crate::output::monitor_of(output).1,
                    enabled: false,
                    rect: None,
                    scale: output.current_scale().fractional_scale(),
                    transform: output.current_transform(),
                    primary: false,
                    mode: output
                        .current_mode()
                        .map(|mode| (mode.size.w, mode.size.h, mode.refresh)),
                    description: Some(output.description()),
                    colour: colour(output),
                }
            }))
            .collect()
    }

    /// Turn `name` off: clients no longer see it and windows leave it.
    pub(crate) fn disable_output(&mut self, name: &str) {
        let Some(output) = self
            .space
            .outputs()
            .find(|output| output.name() == name)
            .cloned()
        else {
            return;
        };
        self.space.unmap_output(&output);
        crate::output::withdraw(&output, &self.display);
        self.disabled_outputs.push(output);
    }

    /// Turn `name` on again, at its configured place.
    pub(crate) fn enable_output(&mut self, name: &str) {
        let Some(index) = self
            .disabled_outputs
            .iter()
            .position(|output| output.name() == name)
        else {
            return;
        };
        let output: Output = self.disabled_outputs.remove(index);
        crate::output::advertise(&output, &self.display);
        let location: Point<i32, smithay::utils::Logical> = output.current_location();
        self.space.map_output(&output, location);
    }

    /// The overlay alpha the scene is drawn under while dimmed without a backlight.
    pub(crate) fn dim_alpha(&self) -> Option<f32> {
        self.idle.dimmer.overlay_alpha()
    }
}
