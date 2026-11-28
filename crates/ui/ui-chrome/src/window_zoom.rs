//! A window's content zoom: its factor, where it is remembered, and the level the window's bar says
//! after a change ([`crate::content_zoom`] holds the steps and gestures every zoom shares).

use winit::event::{MouseScrollDelta, TouchPhase};

use tilo_process_services::time::Instant;
use tilo_ui_controls::{
    content_zoom::MAX, content_zoom::MIN, content_zoom::ZoomGesture, content_zoom::ZoomStep,
};

const PINCH_STEP: f64 = 0.12;

const SCROLL_STEP_PX: f64 = 60.0;

/// What the window remembers per app: its content zoom on this device.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ZoomPrefs {
    /// The window's content zoom; none is the default size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    content_zoom: Option<f32>,
}

impl settings_model::SettingsSchema for ZoomPrefs {
    const SCOPE: settings_model::Scope = settings_model::Scope::DeviceLocal;
}

/// A window's content zoom: its factor, where it is remembered, the level the window's bar says after a
/// change, and the scroll and pinch it accumulates into steps.
#[derive(Debug)]
pub struct WindowZoom {
    factor: f32,
    settings: Option<tilo_ui_controls::storage::Settings<ZoomPrefs>>,
    /// The level, said in the window's bar for a while after it changed.
    level: tilo_ui::widget::toast::Transient<String>,
    pinch: f64,
    scroll: f64,
}

impl Default for WindowZoom {
    fn default() -> Self {
        Self {
            factor: 1.0,
            settings: None,
            level: tilo_ui::widget::toast::Transient::new(),
            pinch: 0.0,
            scroll: 0.0,
        }
    }
}

impl WindowZoom {
    /// The factor the window's content is scaled by (`1.0`: default).
    #[must_use]
    pub fn factor(&self) -> f32 {
        self.factor
    }

    /// Remember the factor in `app_id`'s settings on this device, and take
    /// up the one stored there. Returns whether the factor changed.
    pub fn restore_for_app(&mut self, app_id: &str) -> bool {
        self.restore_from(tilo_ui_controls::storage::Settings::for_app(app_id))
    }

    /// [`Self::restore_for_app`], with the factor kept in `settings`.
    pub fn restore_from(
        &mut self,
        settings: tilo_ui_controls::storage::Settings<ZoomPrefs>,
    ) -> bool {
        let stored = settings
            .get()
            .content_zoom
            .filter(|factor| factor.is_finite())
            .map_or(1.0, |factor| factor.clamp(MIN, MAX));
        self.settings = Some(settings);
        self.set_factor(stored)
    }

    /// Whether a window a person sees has this zoom: one was opened for an app
    /// ([`Self::restore_for_app`]).
    #[must_use]
    pub fn in_window(&self) -> bool {
        self.settings.is_some()
    }

    fn set_factor(&mut self, factor: f32) -> bool {
        let factor = factor.clamp(MIN, MAX);
        if (factor - self.factor).abs() <= f32::EPSILON {
            return false;
        }
        self.factor = factor;
        true
    }

    /// Take `step` on the window scale: remember it and show the indicator.
    pub fn step(&mut self, step: ZoomStep, now: Instant) -> bool {
        let changed = self.set_factor(step.apply(self.factor));
        if changed && let Some(settings) = &self.settings {
            let stored = ((self.factor - 1.0).abs() > f32::EPSILON).then_some(self.factor);
            if let Err(error) = settings.update(|prefs| prefs.content_zoom = stored) {
                tracing::debug!(%error, "content zoom: could not remember the zoom");
            }
        }
        self.indicate(self.factor, now);
        changed
    }

    /// Say the level `factor` in the window's bar (a widget zoom says its level the same way); the same
    /// level again (a step at a bound) says it once more.
    pub fn indicate(&mut self, factor: f32, _now: Instant) {
        let text = tilo_ui_base::format::percent(f64::from(factor));
        self.level.show(text);
        self.publish();
    }

    /// Whether the window's bar says the level.
    #[must_use]
    pub fn indicator_visible(&self, _now: Instant) -> bool {
        self.level.is_shown()
    }

    /// Keep the window's bar saying the level while it lasts, and let it go once its time is up; the
    /// host calls this on its frames and at [`Self::deadline`].
    pub fn publish(&mut self) {
        self.level.expire();
        self.level.publish(|level| {
            tilo_ui::window_toolbar::ToolbarNotice::new(
                level.clone(),
                tilo_ui::widget::toast::ToastKind::Info,
            )
        });
    }

    /// When the level leaves the window's bar, for the host's wake.
    #[must_use]
    pub fn deadline(&self) -> Option<Instant> {
        self.level.deadline()
    }

    /// The step `gesture` amounts to, if any yet.
    pub fn step_of(&mut self, gesture: ZoomGesture) -> Option<ZoomStep> {
        match gesture {
            ZoomGesture::Step(step) => Some(step),
            ZoomGesture::Scroll(delta) => self.scroll_step(&delta),
            ZoomGesture::Pinch(delta, phase) => self.pinch_step(delta, phase),
        }
    }

    /// A Ctrl+scroll: the step it adds up to, if any.
    pub fn scroll_step(&mut self, delta: &MouseScrollDelta) -> Option<ZoomStep> {
        let y = match delta {
            MouseScrollDelta::LineDelta(_, y) => {
                self.scroll = 0.0;
                return match f64::from(*y) {
                    y if y > 0.0 => Some(ZoomStep::In),
                    y if y < 0.0 => Some(ZoomStep::Out),
                    _ => None,
                };
            }
            MouseScrollDelta::PixelDelta(p) => p.y,
        };
        self.scroll += y;
        Self::take_step(&mut self.scroll, SCROLL_STEP_PX)
    }

    /// A touchpad pinch's change of scale: the step it adds up to, if any.
    pub fn pinch_step(&mut self, delta: f64, phase: TouchPhase) -> Option<ZoomStep> {
        if matches!(phase, TouchPhase::Started) {
            self.pinch = 0.0;
        }
        if delta.is_finite() {
            self.pinch += delta;
        }
        let step = Self::take_step(&mut self.pinch, PINCH_STEP);
        if matches!(phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            self.pinch = 0.0;
        }
        step
    }

    fn take_step(accumulated: &mut f64, per_step: f64) -> Option<ZoomStep> {
        if *accumulated >= per_step {
            *accumulated -= per_step;
            Some(ZoomStep::In)
        } else if *accumulated <= -per_step {
            *accumulated += per_step;
            Some(ZoomStep::Out)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    tilo_test_env::scenario! {
        fn window_zoom_adds_up_gestures_and_shows_its_level;

        phase scroll_and_pinch_add_up_to_steps;
        {
            let mut zoom = WindowZoom::default();
            assert_eq!(
                zoom.scroll_step(&MouseScrollDelta::LineDelta(0.0, 1.0)),
                Some(ZoomStep::In)
            );
            assert_eq!(
                zoom.scroll_step(&MouseScrollDelta::LineDelta(0.0, -1.0)),
                Some(ZoomStep::Out)
            );
            let px = |y| MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(0.0, y));
            assert_eq!(zoom.scroll_step(&px(30.0)), None);
            assert_eq!(zoom.scroll_step(&px(30.0)), Some(ZoomStep::In));
            assert_eq!(zoom.pinch_step(0.05, TouchPhase::Started), None);
            assert_eq!(zoom.pinch_step(0.08, TouchPhase::Moved), Some(ZoomStep::In));
            assert_eq!(
                zoom.pinch_step(-0.2, TouchPhase::Moved),
                Some(ZoomStep::Out)
            );
            assert_eq!(zoom.pinch_step(0.0, TouchPhase::Ended), None);
        }

        phase a_step_changes_the_factor_and_shows_the_indicator;
        {
            let mut zoom = WindowZoom::default();
            let now = tilo_process_services::time::now();
            assert!(zoom.step(ZoomStep::In, now));
            assert!((zoom.factor() - 1.1).abs() < 1e-6);
            assert!(zoom.indicator_visible(now));
            assert!(zoom.step(ZoomStep::Reset, now));
            assert!((zoom.factor() - 1.0).abs() < 1e-6);
            assert!(!zoom.step(ZoomStep::Reset, now), "already the default");
            assert!(
                zoom.indicator_visible(now),
                "a step at a bound still says the level"
            );
        }
    }
}
