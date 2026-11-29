//! The capture studio's layer over the desktop: the bar, its receipts and its
//! markup editor, drawn by the session itself.
//!
//! The studio is no app of the framework's: its views are the session's own
//! ([`StudioSurface`]), on a layer of its own over the display the person works on,
//! as the shell's chrome is. The layer takes the pointer and the keys while the studio is
//! drawn — a press beside the bar is the bar's, as it was on a sheet — and it
//! answers the studio's actions while it is down, so the key that takes a
//! screenshot works with nothing of the studio on screen.
//!
//! What the person chose reaches the session as the studio's asks
//! ([`crate::captures::link::Ask`]), and what came of a capture reaches the
//! studio as its scene, so the layer holds no capture of its own.

use std::cell::RefCell;
use std::rc::Rc;

use tilo_session_core::surface::{
    Scroll, ShellSurface, SurfaceIme, SurfaceKey, SurfaceLayer, SurfaceTextInput,
};
use tilo_session_core::surfaces::{Look, Published};
use tilo_ui_base::host_operation::ResourceOperationStart;
use ui::tilo_actions::{ActionAddress, ApiError, ResourceSpec};

use crate::captures::link::Studio;
use crate::captures::presentation::Phase;
use crate::captures::resource::CaptureEffect;
use crate::captures::surface::StudioSurface;
use tilo_session_core::surface::SurfaceOutput;

use crate::platform::surfaces::{Placement, WidgetSurface};

/// The capture studio on its layer: the surface that draws it, and the state
/// the session and its services keep of it.
pub(crate) struct Layer {
    widgets: WidgetSurface,
    state: Studio,
    /// The displays as the compositor last said they are.
    outputs: Vec<SurfaceOutput>,
    /// Where the layer stands now, so a display that did not move is not
    /// placed again.
    placed: Option<Placement>,
    /// Something of the studio changed: the bar was put up or taken down, or a
    /// scene arrived. A studio nobody sees and nothing changed for costs the
    /// loop no frame.
    dirty: Rc<std::cell::Cell<bool>>,
    /// The compositor is reading a frame of the desktop: the studio is not drawn
    /// for it, so nothing of the bar, its receipts or the outline of what a
    /// recording takes is in a capture or a stream. The person's own eye never
    /// sees the difference: the read happens between two frames.
    hidden: std::cell::Cell<bool>,
}

std::thread_local! {
    /// The studio's layer on this thread's session, to be drawn in the theme the
    /// person chooses: a bar that comes up in it as the shell around it does.
    static MOUNTED: std::cell::RefCell<Vec<std::rc::Weak<std::cell::RefCell<Layer>>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Draw the studio's bar in `theme`: the person changed their appearance.
pub(crate) fn set_theme(theme: &tilo_ui_base::Theme) {
    MOUNTED.with_borrow_mut(|mounted| {
        mounted.retain(|layer| {
            layer.upgrade().is_some_and(|layer| {
                layer.borrow_mut().widgets.set_theme(theme.clone());
                true
            })
        });
    });
}

impl Layer {
    /// The studio's layer over the desktop, lent `state` and drawn at `scale`.
    #[must_use]
    pub(crate) fn new(state: Studio, scale: f64) -> Self {
        let mut widgets = WidgetSurface::new(
            Box::new(StudioSurface::new(Some(state.clone()))),
            Placement {
                origin: (0, 0),
                size: (1, 1),
                scale,
            },
            false,
        )
        .named("Captures");
        // What the session changes of the studio — a scene, the bar put up or
        // taken down — wakes the surface for the frame that shows it.
        widgets.set_theme(ui::Theme::dark());
        let dirty = Rc::new(std::cell::Cell::new(true));
        state.marked(Rc::clone(&dirty));
        Self {
            widgets,
            state,
            outputs: Vec::new(),
            placed: None,
            dirty,
            hidden: std::cell::Cell::new(false),
        }
    }

    /// The bar is up, or on its way out: something of the studio is drawn.
    fn drawn(&self) -> bool {
        self.state.presentation().is_drawn()
    }

    /// Stand the layer on the display the person works on, as the sheet stood:
    /// the one the presentation names while it is still there, else the first
    /// in reading order, left to right and top to bottom. A display unplugged
    /// from under the bar takes it to the one the person's eye starts at rather
    /// than leaving it on nothing.
    fn follow_place(&mut self) {
        let shown = || {
            self.outputs
                .iter()
                .map(|output| output.rect)
                .filter(|(_, _, w, h)| *w > 0 && *h > 0)
        };
        let named = self.state.presentation().place();
        let Some((x, y, width, height)) = named
            .filter(|place| self.outputs.iter().any(|output| output.rect == *place))
            .or_else(|| shown().min_by_key(|(x, y, _, _)| (*x, *y)))
        else {
            return;
        };
        let scale = SurfaceOutput::scale_at(
            &self.outputs,
            (
                f64::from(x) + f64::from(width) / 2.0,
                f64::from(y) + f64::from(height) / 2.0,
            ),
        );
        let placement = Placement {
            origin: (x, y),
            size: (
                u32::try_from(width.max(1)).unwrap_or(1),
                u32::try_from(height.max(1)).unwrap_or(1),
            ),
            scale,
        };
        if self.placed == Some(placement) {
            return;
        }
        self.placed = Some(placement);
        self.widgets.set_placement(placement);
    }

    /// Put the bar's screenshot receipt away once it has been read long enough.
    /// Whether it went.
    pub(crate) fn expire_receipt(&mut self) -> bool {
        self.widgets
            .host_mut()
            .widget_mut::<StudioSurface>()
            .is_some_and(StudioSurface::expire_receipt)
    }

    /// Draw nothing of the studio until [`Self::shown`]: the compositor is
    /// reading a frame of the desktop, and nothing of the studio is in it.
    pub(crate) fn hide(&self) {
        self.hidden.set(true);
    }

    /// Draw the studio again: the frame the compositor read is taken.
    pub(crate) fn shown(&self) {
        self.hidden.set(false);
    }

    /// Carry out `effect` on the studio, as the bar's own controls do.
    ///
    /// # Errors
    /// Why it could not be done, in the caller's words.
    pub(crate) fn effect(&mut self, effect: CaptureEffect) -> Result<(), String> {
        self.widgets
            .host_mut()
            .with_widget_mut::<StudioSurface, _>(|surface| surface.effect(effect))
            .unwrap_or_else(|| Err("the studio's bar is not on its layer".to_owned()))
    }
}

impl Published for Layer {
    /// The studio's resource is its service's ([`crate::captures::service`]):
    /// the layer draws it and carries out what the service queues, and
    /// publishes no actions of its own.
    fn resources(&mut self) -> Vec<ResourceSpec> {
        Vec::new()
    }

    fn revision(&self) -> Option<u64> {
        Published::revision(&self.widgets)
    }

    fn invoke(
        &mut self,
        address: &ActionAddress,
        _arguments: &serde_json::Map<String, serde_json::Value>,
        _look: &mut Look<'_>,
    ) -> Result<ResourceOperationStart, ApiError> {
        Err(ApiError::Unknown(address.clone()))
    }

    fn accessible_labels(&mut self) -> Vec<String> {
        if !self.drawn() {
            return Vec::new();
        }
        Published::accessible_labels(&mut self.widgets)
    }

    fn offered(&self) -> bool {
        // The studio's actions stay offered with the bar down: the key that
        // takes a screenshot works with nothing of the studio on screen.
        true
    }

    fn a11y_tree(&mut self) -> Option<ui::accesskit::TreeUpdate> {
        self.drawn()
            .then(|| Published::a11y_tree(&mut self.widgets))
            .flatten()
    }

    fn a11y_name(&self) -> Option<String> {
        Some(crate::i18n::t("session-resource-captures"))
    }

    fn a11y_action(
        &mut self,
        target: ui::accesskit::NodeId,
        action: &tilo_ui_base::a11y::Action,
    ) -> bool {
        self.drawn() && Published::a11y_action(&mut self.widgets, target, action)
    }

    fn controls(&mut self) -> Vec<ui::window_targets::WindowControl> {
        if !self.drawn() {
            return Vec::new();
        }
        Published::controls(&mut self.widgets)
    }

    fn press(&mut self, name: &str) -> Result<(), String> {
        self.press_action(name, ui::window_targets::TargetAction::Activate)
    }

    fn press_action(
        &mut self,
        name: &str,
        action: ui::window_targets::TargetAction,
    ) -> Result<(), String> {
        if !self.drawn() {
            return Err(format!("no control named {name}"));
        }
        Published::press_action(&mut self.widgets, name, action)
    }

    fn wants_keyboard(&self) -> bool {
        ShellSurface::wants_keyboard(self)
    }
}

impl ShellSurface for Layer {
    fn layers(&self) -> Vec<SurfaceLayer> {
        if !self.drawn() || self.hidden.get() {
            return Vec::new();
        }
        self.widgets.layers()
    }

    fn accepts_pointer(&self, _x: f64, _y: f64) -> bool {
        // The studio is modal on every display while it is drawn: a press
        // beside the bar is the bar's, which takes it as one outside, as a
        // press beside a sheet's card was the sheet's.
        self.drawn()
    }

    fn pointer_motion(&mut self, x: f64, y: f64) {
        self.widgets.pointer_motion(x, y);
    }

    fn pointer_leave(&mut self) {
        self.widgets.pointer_leave();
    }

    fn pointer_button(&mut self, button: u32, pressed: bool) {
        self.widgets.pointer_button(button, pressed);
    }

    fn pointer_axis(&mut self, scroll: Scroll) {
        self.widgets.pointer_axis(scroll);
    }

    fn pointer_modifiers(&mut self, held: tilo_session_core::surface::KeyModifiers) {
        self.widgets.pointer_modifiers(held);
    }

    fn wants_keyboard(&self) -> bool {
        // A studio in sight takes the keys: its chords put it away, whatever
        // window has the focus behind it.
        self.drawn()
    }

    fn claim_key(
        &mut self,
        key: &SurfaceKey,
        _locked: bool,
        _inhibited: bool,
    ) -> tilo_session_core::surface::KeyClaim {
        // Escape while the studio stands is the studio's: it puts the bar away
        // rather than reaching what lies under it, as a press beside the bar
        // is the bar's. Every other key is the session's to route.
        if key.pressed && self.drawn() && key.keysym == xkeysym::key::Escape {
            tilo_session_core::surface::KeyClaim::Take
        } else {
            tilo_session_core::surface::KeyClaim::Pass
        }
    }

    fn key(&mut self, key: &SurfaceKey) {
        // A press that began before the studio was shown is not the person's
        // answer to it.
        let already_pressing = key.pressed
            && self
                .state
                .presentation()
                .opened_at()
                .is_some_and(|shown| key.at < shown);
        if !already_pressing {
            self.widgets.key(key);
        }
    }

    fn text_input(&self) -> Option<SurfaceTextInput> {
        self.widgets.text_input()
    }

    fn ime(&mut self, event: SurfaceIme) {
        self.widgets.ime(event);
    }

    fn prepare_frame(&mut self) -> bool {
        // The bar on its way out has drawn its leave: only then is nothing of
        // the studio on screen.
        let presentation = self.state.presentation();
        if presentation.phase() == Phase::Leaving
            && !self.widgets.host().frame_schedule().needs_animation_frame
        {
            presentation.gone();
        }
        // The surface is driven whether or not it draws: with the bar down it
        // still takes what the session published, so the next opening shows it.
        self.follow_place();
        let changed = self.dirty.replace(false);
        if !self.drawn() && !changed {
            return false;
        }
        self.widgets.prepare_frame()
    }

    fn next_deadline(&self) -> Option<std::time::Instant> {
        self.drawn().then(|| self.widgets.next_deadline()).flatten()
    }

    fn set_frame_interval(&mut self, interval: std::time::Duration) {
        self.widgets.set_frame_interval(interval);
    }

    fn cursor(&self) -> tilo_session_core::surface::CursorIcon {
        self.widgets.cursor()
    }

    fn backdrops(&self) -> Vec<tilo_session_core::surface::BackdropRequest> {
        self.widgets.backdrops()
    }

    fn set_backdrops(&mut self, images: Vec<Option<tilo_session_core::surface::BackdropImage>>) {
        self.widgets.set_backdrops(images);
    }

    fn outputs_changed(&mut self, outputs: &[tilo_session_core::surface::SurfaceOutput]) {
        self.outputs = outputs.to_vec();
        self.follow_place();
    }
}

/// The studio's layer as the session keeps it, registered for the theme the
/// person chooses.
pub(crate) fn layer(state: Studio, scale: f64) -> Rc<RefCell<Layer>> {
    let layer = Rc::new(RefCell::new(Layer::new(state, scale)));
    MOUNTED.with_borrow_mut(|mounted| mounted.push(Rc::downgrade(&layer)));
    layer
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A layer whose presentation stands, over one 1280×800 display.
    fn layer() -> Layer {
        let mut layer = Layer::new(Studio::default(), 1.0);
        layer.outputs_changed(&[SurfaceOutput {
            rect: (0, 0, 1280, 800),
            scale: 1.0,
        }]);
        layer
    }

    /// The studio's layer costs the loop no frame while it is closed: nothing
    /// draws, and a pass that changed nothing draws nothing. The bar put up owes
    /// the one frame that shows it, and none after that one.
    #[test]
    fn the_layer_draws_only_when_the_studio_shows_or_something_changed() {
        let mut layer = layer();
        assert!(
            !layer.drawn(),
            "nothing of the studio is up until the session puts it up"
        );
        // The first pass shows what stands (nothing), and every pass after it
        // costs nothing while the bar is down.
        let _ = layer.prepare_frame();
        assert!(
            !layer.prepare_frame(),
            "an idle closed studio draws no frame"
        );

        // The bar comes up: that is a change, so the pass that follows draws
        // it; and only its own animation owes frames after that, as the sheet's
        // did.
        layer.state.presentation().open(false);
        assert!(layer.drawn(), "the bar is up once the session put it up");
        assert!(
            layer.prepare_frame(),
            "the frame that shows the bar it was put up for"
        );
        assert!(layer.drawn(), "the studio stays up");
        // A scene published while it stands is a change too.
        assert!(
            !layer.prepare_frame() || layer.drawn(),
            "a pass that changed nothing draws something only while the bar animates"
        );
    }
}
