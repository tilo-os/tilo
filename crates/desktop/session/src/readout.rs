//! The hardware keys' readout over the session's lock: the level a volume or brightness key just
//! set, shown on the display the key was pressed at, as it shows over the desktop.
//!
//! The shell draws the readout while the desktop shows (`apps/tl/shell`'s `osd_readout` view of
//! `device.osd`). A locked session shows nothing of the shell, so the session stands that same
//! view up itself, over the lock, while a readout answers: the pill is the shell's own, drawn
//! from the reading the session publishes, so it says and looks the same on both screens without
//! a second drawing of it.
//!
//! It takes neither the pointer nor the keys, and it offers its words to assistive technology
//! only while it stands. Nothing else of the desktop is drawn or read while the session is
//! locked: this surface draws the readout alone, and goes when it stops answering or the lock
//! lifts.

use std::task::Waker;
use std::time::Instant;

use tilo_device_surfaces::osd::Readout;
use tilo_session_core::desktop::osd;
use tilo_session_core::surface::{
    BackdropImage, BackdropRequest, ShellSurface, SurfaceLayer, SurfaceOutput,
};
use tilo_session_core::surfaces::Published;
use tilo_ui_base::host_operation::ResourceOperationStart;

use crate::displays::Placed;
use crate::shell::part_view::{PartSurface, PartView, Spec};

/// The part's name, as the settings and the overlay stack know it.
const PART: &str = "readout";

/// The view of the shell's package that draws the readout (`apps/tl/shell/osd.tl`).
const VIEW: &str = "osd_readout";

/// The readout over the lock, on the display the key was pressed at: the shell's own view, run by
/// the session while it is locked.
pub(crate) struct ReadoutLayer {
    part: PartView,
    /// The view, or why it could not be prepared.
    spec: Result<Spec, String>,
    person: String,
    /// What wakes the session's loop when the view has something to draw.
    waker: tilolang_tilo::background::Waker,
    /// Whether a readout stands over the lock now: the view draws, offers its words and takes
    /// nothing before that.
    standing: bool,
    /// The reading the view last took, as the session published it.
    reading: String,
    /// The display it stands on, by connector.
    display: Option<String>,
    /// The band it stands in, `(x, y, w, h)` in the desktop's coordinates.
    band: Option<(i32, i32, u32, u32)>,
}

impl ReadoutLayer {
    /// The readout over `person`'s lock, drawing at `scale` in `theme` and waking `waker` when its
    /// view has something to draw. Its package is prepared now, so the lock finds it ready to
    /// open, and the instance's start is paid on the lock's own frames rather than the key's.
    pub(crate) fn new(scale: f64, waker: Waker, person: &str, theme: tilo_ui_base::Theme) -> Self {
        let spec = tilolang_tilo::shell::compile().and_then(|compiled| {
            let last = compiled
                .last()
                .ok_or("this build's shell package did not compile")?;
            let dir = crate::parts::shipped_package(last, PART)
                .ok_or("this build's readout could not be written to run")?;
            Ok(Spec {
                app: tilolang_tilo::shell::SHELL_APP.to_owned(),
                view: VIEW.to_owned(),
                dir,
                // The readout is the shell package's own view, opened as its root over the
                // package's layout root; the state it draws is the readout reading beside it.
                root: Some("layout".to_owned()),
                surface: PartSurface {
                    id: crate::shell::osd::RESOURCE.to_owned(),
                    kind: "osd".to_owned(),
                    app: tilolang_tilo::platform::DEVICE_APP.to_owned(),
                    title: crate::i18n::t("session-osd"),
                    text: String::new(),
                },
            })
        });
        if let Err(why) = &spec {
            tracing::error!(%why, "the readout cannot be prepared");
        }
        let mut part = PartView::new(PART, scale, std::rc::Rc::new(|| false));
        part.set_theme(theme);
        let waker = std::sync::Arc::new(move || waker.wake_by_ref());
        Self {
            part,
            spec,
            person: person.to_owned(),
            waker,
            standing: false,
            reading: String::new(),
            display: None,
            band: None,
        }
    }

    /// Whether the view is prepared to draw: it is opened when the lock comes up, so the first
    /// key's answer is a frame away rather than an instance start.
    fn prepared(&self) -> bool {
        self.part.is_open()
    }

    /// Draw in `theme` : the pill's ground is the theme's floating surface, so a light style is
    /// light, and its words follow the person's settings.
    pub(crate) fn set_theme(&mut self, theme: tilo_ui_base::Theme) {
        self.part.set_theme(theme);
    }

    /// Show `readout` over the lock while the session is `locked` and it answers, on the first
    /// display it names (else the first `placed` shows), at the edge the session placed it, clear
    /// of the line the person types on; take it down once it stops answering or the lock lifts.
    pub(crate) fn follow(&mut self, locked: bool, readout: &Readout, placed: &[Placed]) {
        if !locked {
            if self.prepared() {
                self.part.close();
            }
            self.standing = false;
            self.reading.clear();
            self.display = None;
            return;
        }
        // The view is prepared when the lock comes up, and stands while an answer lasts: the
        // instance's start is paid on the lock's own frames, never on the key's.
        self.standing = readout.visible;
        let Some(display) = readout
            .displays
            .iter()
            .find_map(|connector| placed.iter().find(|shown| &shown.connector == connector))
            .or_else(|| placed.first())
        else {
            return;
        };
        // The band is the edge the session placed the pill at, the same the shell's view aligns
        // it to, so one reading stands at one height over the desktop and over the lock.
        let placement = if readout.placement == osd::Placement::Top.name() {
            osd::Placement::Top
        } else {
            osd::Placement::Bottom
        };
        let (x, y, across, height) = osd::place(display.rect, placement);
        // The readout's words stop at the pill's own width, and the view fills the surface it is
        // given: the band is that width about the middle of the display, never the display's.
        #[allow(
            clippy::cast_possible_truncation,
            reason = "the widest a pill's words are drawn, in whole logical pixels"
        )]
        let widest = (2.0 * osd::READING_HALF_WIDTH) as i32;
        let width = across.min(widest.max(1)).max(1);
        let x = x.saturating_add(across.saturating_sub(width) / 2);
        let band = (
            x,
            y,
            u32::try_from(width).unwrap_or(1),
            u32::try_from(height.max(1)).unwrap_or(1),
        );
        // The view draws at the scale of the display it answers for, in the band the pill's
        // words are drawn in: the surface is that band alone, so what it paints is the pill.
        if self.display.as_deref() != Some(display.connector.as_str()) || self.band != Some(band) {
            self.display = Some(display.connector.clone());
            self.band = Some(band);
            self.part.outputs_changed(&[SurfaceOutput {
                rect: display.rect,
                scale: display.scale,
            }]);
            self.part.dock(Some(band));
        }
        let reading = tilo_service::reading(readout).to_string();
        if !self.prepared() {
            let Ok(spec) = &self.spec else {
                return;
            };
            match self
                .part
                .open(spec, &self.person, self.waker.clone(), &reading)
            {
                Ok(()) => self.reading.clone_from(&reading),
                Err(why) => tracing::error!(%why, "the readout's view did not run"),
            }
        } else if reading != self.reading && self.part.publish(&reading) {
            self.reading = reading;
        }
        // The readout publishes nothing: what its view asks is refused where it was made.
        self.part
            .serve(|asked| Err(format!("the readout has no action `{}`", asked.action)));
    }
}

impl Published for ReadoutLayer {
    /// The readout's state is the session's own (`session:osd`), published by its service.
    fn resources(&mut self) -> Vec<tilo_actions::ResourceSpec> {
        Vec::new()
    }

    fn invoke(
        &mut self,
        address: &tilo_actions::ActionAddress,
        _arguments: &serde_json::Map<String, serde_json::Value>,
        _look: &mut tilo_session_core::surfaces::Look<'_>,
    ) -> Result<ResourceOperationStart, tilo_actions::ApiError> {
        Err(tilo_actions::ApiError::Unknown(address.clone()))
    }

    fn revision(&self) -> Option<u64> {
        Published::revision(&self.part)
    }

    fn accessible_labels(&mut self) -> Vec<String> {
        self.part.labels()
    }

    fn controls(&mut self) -> Vec<ui::window_targets::WindowControl> {
        Published::controls(&mut self.part)
    }

    fn press(&mut self, name: &str) -> Result<(), String> {
        Published::press(&mut self.part, name)
    }

    fn a11y_tree(&mut self) -> Option<ui::accesskit::TreeUpdate> {
        if !self.standing {
            return None;
        }
        Published::a11y_tree(&mut self.part)
    }

    fn a11y_name(&self) -> Option<String> {
        if self.standing {
            Some(crate::i18n::t("session-osd"))
        } else {
            None
        }
    }

    fn a11y_action(
        &mut self,
        target: ui::accesskit::NodeId,
        action: &tilo_ui_base::a11y::Action,
    ) -> bool {
        self.standing && Published::a11y_action(&mut self.part, target, action)
    }

    /// It offers nothing, and reads as nothing, while it does not stand.
    fn offered(&self) -> bool {
        self.standing
    }

    /// A key pressed on the lock screen still answers there: the readout is the session's own
    /// word about what changed, not an app's.
    fn serves_while_locked(&self) -> bool {
        self.standing
    }
}

impl ShellSurface for ReadoutLayer {
    /// The layers it draws while it stands; none while it is only prepared, so a locked session
    /// that shows no readout has nothing of it on screen.
    fn layers(&self) -> Vec<SurfaceLayer> {
        if self.standing {
            self.part.layers()
        } else {
            Vec::new()
        }
    }

    /// It shows over the lock while it stands, and over nothing else: the session draws it only
    /// while the session is locked.
    fn above_lock(&self) -> bool {
        self.standing
    }

    fn accepts_pointer(&self, _x: f64, _y: f64) -> bool {
        false
    }

    fn pointer_motion(&mut self, _x: f64, _y: f64) {}

    fn pointer_button(&mut self, _button: u32, _pressed: bool) {}

    fn prepare_frame(&mut self) -> bool {
        self.part.prepare_frame()
    }

    fn next_deadline(&self) -> Option<Instant> {
        self.part.next_deadline()
    }

    fn set_frame_interval(&mut self, interval: std::time::Duration) {
        self.part.set_frame_interval(interval);
    }

    fn backdrops(&self) -> Vec<BackdropRequest> {
        self.part.backdrops()
    }

    fn set_backdrops(&mut self, images: Vec<Option<BackdropImage>>) {
        self.part.set_backdrops(images);
    }

    fn outputs_changed(&mut self, _outputs: &[SurfaceOutput]) {
        // The band it stands in follows the display it answers for, read with every pass.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shell's readout view, opened the way the lock surface opens it, draws the words the
    /// session publishes: what a key pressed at the lock is answered with, and what a screen
    /// reader hears.
    #[test]
    fn the_readout_view_draws_the_words_the_session_publishes() {
        let layer = ReadoutLayer::new(
            1.0,
            std::task::Waker::noop().clone(),
            "ada",
            tilo_ui_base::Theme::dark(),
        );
        let spec = match &layer.spec {
            Ok(spec) => spec,
            Err(why) => panic!("the readout's view is prepared: {why}"),
        };
        let mut part = PartView::new(PART, 1.0, std::rc::Rc::new(|| false));
        // The reading a muted volume key publishes, made the way the session makes it.
        let readout = crate::shell::osd::readout_of(
            &osd::Osd::from(osd::Level {
                kind: osd::OsdKind::Volume,
                level: 0.5,
                on: false,
                device: Some(osd::Device::new("Speakers", osd::DeviceGlyph::Speaker)),
            }),
            Vec::new(),
        );
        let reading = tilo_service::reading(&readout).to_string();
        part.outputs_changed(&[SurfaceOutput {
            rect: (0, 0, 1280, 800),
            scale: 1.0,
        }]);
        let (x, y, w, h) = osd::place((0, 0, 1280, 800), osd::Placement::Bottom);
        part.dock(Some((
            x,
            y,
            u32::try_from(w).unwrap_or(1),
            u32::try_from(h).unwrap_or(1),
        )));
        part.open(spec, "ada", std::sync::Arc::new(|| {}), &reading)
            .expect("the readout's view opens");
        let labels = Published::accessible_labels(&mut part);
        assert_eq!(
            labels
                .iter()
                .filter(|label| *label == "Speakers, Muted")
                .count(),
            1,
            "the view says whose level it changed, and what it now reads: {labels:?}"
        );
    }
}
