//! The panel's brightness follows the light in the room.
//! `display.auto_brightness` records the policy; the session owns the displays, so the session
//! applies it, whether Settings is open or not. While it is on, the sensor is sampled every couple
//! of seconds ([`crate::sensors`] reads it on the runtime) and the panel's own backlight follows,
//! in the steps [`AmbientBrightnessController`] smooths them into. A machine without a sensor or a
//! backlight writes nothing, and while the idle dim holds the backlight the policy waits: the
//! dim's restore is not overruled behind the person's back.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use os_actions::brightness::{BrightnessKind, BrightnessService};

use crate::Session;
use crate::off_loop::Wake;

/// How often the sensor is read while automatic brightness is on.
const SAMPLE: Duration = Duration::from_secs(2);

/// The session's automatic brightness.
pub(crate) struct AutoBrightness {
    controller: os_actions::AmbientBrightnessController,
    /// When the sensor was last sampled.
    last: Option<Instant>,
    /// Whether the person asked for it, as the settings watch last said.
    enabled: Arc<AtomicBool>,
    /// The light in the room, read on the runtime, and what wakes the loop with it.
    light: crate::sensors::Sensor<f32>,
    wake: Wake,
}

impl AutoBrightness {
    /// Automatic brightness following the settings, and the flag the watch keeps current.
    pub(crate) fn watched(wake: &Wake) -> (Self, Arc<AtomicBool>) {
        let enabled = Arc::new(AtomicBool::new(
            settings_store::hardware::AUTO_BRIGHTNESS.get(),
        ));
        let light = crate::sensors::Sensor::default();
        // Asked for at once, so the page offering the switch knows whether there is a sensor even
        // while the policy is off.
        crate::sensors::light(&light, wake);
        let auto = Self {
            controller: os_actions::AmbientBrightnessController::default(),
            last: None,
            enabled: Arc::clone(&enabled),
            light,
            wake: Arc::clone(wake),
        };
        (auto, enabled)
    }

    /// Whether the person asked for it.
    fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    /// The panel's backlight for `lux` , the reading a worker landed this pass: asks the runtime
    /// for another when the pace comes round. `None` when the policy is off, the dim holds the
    /// backlight, or the change is inside the controller's deadband.
    pub(crate) fn follow(&mut self, now: Instant, dimmed: bool, lux: Option<f32>) -> Option<f32> {
        if !self.enabled() {
            self.controller.reset();
            self.last = None;
            return None;
        }
        if self
            .last
            .is_none_or(|last| now.saturating_duration_since(last) >= SAMPLE)
        {
            self.last = Some(now);
            if !dimmed {
                crate::sensors::light(&self.light, &self.wake);
            }
        }
        if dimmed {
            return None;
        }
        self.controller.update(lux?)
    }

    /// How long until the light in the room is read again.
    pub(crate) fn wait(&self) -> Option<Duration> {
        self.enabled().then_some(SAMPLE)
    }
}

/// Take `document` , the settings as they now are, into `enabled` .
pub(crate) fn read(enabled: &AtomicBool, document: &serde_json::Map<String, serde_json::Value>) {
    enabled.store(
        settings_store::hardware::AUTO_BRIGHTNESS.from_document(document),
        Ordering::Relaxed,
    );
}

impl Session {
    /// The panel follows the light in the room while the person asked for
    /// it, and the night light takes what shows now. A dim that holds the
    /// backlight keeps the panel where the person's dimming left it.
    ///
    /// # Errors
    /// The compositor failed.
    pub(crate) fn follow_light(&mut self) -> Result<Option<u32>, tilo_compositor::Error> {
        // The sensor is read on the runtime, never here: the loop only takes what landed, and
        // tells the displays when a reading found a sensor at all.
        let lux = crate::sensors::taken(&self.auto_brightness.light);
        if let Some(percent) =
            self.auto_brightness
                .follow(Instant::now(), self.compositor.dim_holds_backlight(), lux)
        {
            apply(percent);
        }
        if lux.is_some() {
            self.displays_service.ambient(true);
        }
        self.night_light.follow(&mut self.compositor)?;
        Ok(self.night_light.kelvin())
    }
}

/// Move the built-in panel's own backlight to `percent` . A monitor across the shell is not moved:
/// the light in the room says nothing about it, and its DDC/CI level is the person's to set.
pub(crate) fn apply(percent: f32) {
    let service = BrightnessService::global();
    let panel = service.levels().into_iter().find(|level| {
        level.kind == BrightnessKind::Backlight
            && ["eDP", "LVDS", "DSI"]
                .iter()
                .any(|prefix| level.connector.starts_with(prefix))
    });
    let Some(panel) = panel else {
        return;
    };
    if !service.set(&panel.connector, percent) {
        tracing::warn!(
            connector = %panel.connector,
            "the automatic brightness change was not applied"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panel_follows_the_light_at_its_own_pace_and_never_through_the_dim() {
        let enabled = Arc::new(AtomicBool::new(false));
        let mut auto = AutoBrightness {
            controller: os_actions::AmbientBrightnessController::default(),
            last: None,
            enabled: Arc::clone(&enabled),
            light: crate::sensors::Sensor::default(),
            wake: Arc::new(|| {}),
        };
        let start = Instant::now();
        assert_eq!(
            auto.wait(),
            None,
            "nothing is sampled while the policy is off"
        );
        assert_eq!(
            auto.follow(start, false, Some(10.0)),
            None,
            "the policy being off moves nothing"
        );

        enabled.store(true, Ordering::Relaxed);
        assert_eq!(auto.wait(), Some(SAMPLE));
        assert_eq!(
            auto.follow(start, false, None),
            None,
            "the pass that asks for a reading has none yet"
        );
        let inside = auto
            .follow(start + Duration::from_millis(10), false, Some(40.0))
            .expect("the reading it asked for moves the panel");
        assert!((40.0..=50.0).contains(&inside), "{inside}");
        assert_eq!(
            auto.follow(start + SAMPLE, true, Some(30_000.0)),
            None,
            "the idle dim owns the backlight until it lets go"
        );
        let daylight = auto
            .follow(start + 2 * SAMPLE, false, Some(30_000.0))
            .expect("a sustained change reaches the panel");
        assert!(daylight > inside, "{daylight} brighter than {inside}");

        enabled.store(false, Ordering::Relaxed);
        assert_eq!(
            auto.follow(start + 3 * SAMPLE, false, Some(1.0)),
            None,
            "nothing follows once the person turns it off"
        );
    }
}
