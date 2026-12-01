//! `zwlr_layer_shell_v1`: surfaces an output places itself, on a layer of
//! its own instead of by the window policy.
//!
//! The session's own surfaces are ordinary toolkit apps and ordinary
//! Wayland clients: the shell below the windows, the bar and its panels
//! above them. Each asks for a layer and an edge of an output to hang from;
//! the compositor places it there, draws it with the other clients' buffers
//! and sends it the input that lands on it. Only clients the session
//! connected as trusted may ask: everyone else is not offered the global,
//! as with the session lock.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "layer geometry: logical coordinates of an output and the surfaces on it, far from i32 limits"
)]

use std::time::{Duration, Instant};

use smithay::backend::renderer::element::surface::{
    WaylandSurfaceRenderElement, render_elements_from_surface_tree,
};
use smithay::backend::renderer::element::utils::RescaleRenderElement;
use smithay::backend::renderer::element::{Kind, RenderElementStates};
use smithay::backend::renderer::{ImportAll, ImportMem, Renderer};
use smithay::desktop::WindowSurfaceType;
use smithay::reexports::wayland_protocols::wp::presentation_time::server::wp_presentation_feedback::Kind as FeedbackKind;
use smithay::desktop::utils::{
    OutputPresentationFeedback, send_frames_surface_tree,
    surface_presentation_feedback_flags_from_states, take_presentation_feedback_surface_tree,
    under_from_surface_tree,
};
use smithay::output::Output;
use smithay::reexports::wayland_server::protocol::wl_output::WlOutput;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{Client, DisplayHandle, Resource};
use smithay::utils::{Logical, Physical, Point, Rectangle, SERIAL_COUNTER, Scale, Size};
use smithay::backend::renderer::utils::with_renderer_surface_state;
use smithay::wayland::compositor::{get_parent, with_states};
use smithay::wayland::shell::wlr_layer::{
    Anchor, ExclusiveZone, KeyboardInteractivity, Layer, LayerSurface, LayerSurfaceCachedState,
    LayerSurfaceConfigure, WlrLayerShellHandler, WlrLayerShellState,
};

use crate::render::OutputRenderElement;
use crate::state::{ClientState, State};
use tilo_session_surface::surface::LayerPose;

/// The layer surfaces, in the order their clients made them: of two on one layer, the later one is
/// above.
pub(crate) struct Layers {
    shell: WlrLayerShellState,
    surfaces: Vec<Placed>,
    /// Which layer surfaces the session shows, by the name their client gave them: one whose app
    /// the session keeps running between openings is hidden here instead. A name the session never
    /// named is shown.
    visibility: std::collections::BTreeMap<String, bool>,
    /// How the session draws a surface it is moving, by the same name: one coming or going is posed
    /// here frame by frame until it rests. A name the session never posed is drawn as it stands.
    poses: std::collections::BTreeMap<String, LayerPose>,
    /// Where the session stands a surface it places itself, by the same name: the room it may
    /// take, in the layout's logical coordinates, whatever its anchors and margins say. It is as
    /// big as it asks for inside that room, so a panel that fits its content resizes there, and
    /// moving it costs its app nothing.
    places: std::collections::BTreeMap<String, Place>,
    /// The layer surface the session handed the keyboard to, by name, and where the keyboard was
    /// before: it goes back there when that surface is hidden while it still holds it.
    lent: Option<(String, Option<WlSurface>)>,
    /// The layer surfaces the session has shown that have not yet drawn the size they asked for,
    /// by name, when showing them gives up waiting, and the commit they must follow: the first
    /// frame a person sees is at the size the panel fits, never a room-sized frame its app draws
    /// before it resizes, and never one drawn before the page the session asked it for.
    settling: std::collections::BTreeMap<String, (Instant, u64)>,
}

/// Where the session stands a layer surface it places: the room it may take in the layout's
/// logical coordinates, and the edge of that room its content rests against as it fits inside.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    pub(crate) room: Rectangle<i32, Logical>,
    pub(crate) rests_at_bottom: bool,
}

/// How long showing a surface waits for its app to draw at the size it asked for before it shows
/// the frame it has: a panel that cannot resize must not stay hidden.
const SETTLE: Duration = Duration::from_millis(500);

/// One layer surface and where it is on its output.
struct Placed {
    surface: LayerSurface,
    /// The name its client gave it, as the session asks for it: `tilo-` and the surface's name.
    namespace: String,
    /// The output it asked for, until an output exists to put it on.
    output: Option<Output>,
    layer: Layer,
    /// Its rectangle in the logical layout, from its anchors, margins and size on the output it is
    /// on; empty before it has an output. The size its client is configured to.
    rect: Rectangle<i32, Logical>,
    /// Where the frame its client last committed stands, at that frame's own size: where it would
    /// stand had it asked for the size it drew. While it resizes, the frame on screen is the last
    /// one it drew, at the size it drew it, placed by its anchors and hit where it is drawn, until
    /// a frame of the new size replaces it; never one frame shown at another's size.
    drawn: Rectangle<i32, Logical>,
    /// How many frames its client has committed: what says a frame was drawn after something the
    /// session asked it for.
    frames: u64,
    /// The size its client last asked for and was answered: a client that asks for another size
    /// waits for the configure that answers it before it draws, whether or not the size it gets
    /// changes.
    asked: Size<i32, Logical>,
}

impl Placed {
    /// Whether the client drew it: a layer surface shows nothing before its first buffer.
    fn has_buffer(&self) -> bool {
        with_renderer_surface_state(self.surface.wl_surface(), |state| state.buffer().is_some())
            .unwrap_or(false)
    }

    /// The logical size of the buffer its client last committed: what the person would see if the
    /// session showed it now.
    fn buffer_size(&self) -> Option<Size<i32, Logical>> {
        with_renderer_surface_state(self.surface.wl_surface(), |state| {
            state.surface_size().or_else(|| state.buffer_size())
        })
        .flatten()
    }

    /// What its client asked of it: its anchors, margins and size.
    fn request(&self) -> LayerSurfaceCachedState {
        with_states(self.surface.wl_surface(), |states| {
            *states
                .cached_state
                .get::<LayerSurfaceCachedState>()
                .current()
        })
    }
}

impl Layers {
    /// The global, offered to trusted clients only.
    pub(crate) fn new(display: &DisplayHandle) -> Self {
        let shell = WlrLayerShellState::new_with_filter::<State, _>(display, |client: &Client| {
            client
                .get_data::<ClientState>()
                .is_some_and(ClientState::trusted)
        });
        Self {
            shell,
            surfaces: Vec::new(),
            visibility: std::collections::BTreeMap::new(),
            poses: std::collections::BTreeMap::new(),
            places: std::collections::BTreeMap::new(),
            lent: None,
            settling: std::collections::BTreeMap::new(),
        }
    }

    /// The index of the layer surface whose root surface `surface` is.
    fn index_of(&self, surface: &WlSurface) -> Option<usize> {
        let mut root = surface.clone();
        while let Some(parent) = get_parent(&root) {
            root = parent;
        }
        self.surfaces
            .iter()
            .position(|placed| placed.surface.wl_surface() == &root)
    }

    /// Forget the layer surfaces whose clients are gone.
    pub(crate) fn refresh(&mut self) {
        self.surfaces.retain(|placed| placed.surface.alive());
    }

    /// Whether the session shows `placed` : one its app keeps running between openings stands here
    /// without drawing instead.
    fn shows(&self, placed: &Placed) -> bool {
        self.visibility
            .get(&placed.namespace)
            .copied()
            .unwrap_or(true)
    }

    /// Whether the person sees `placed` and input reaches it: the session shows it, its client
    /// has drawn it, and that frame is the size it asked for rather than one drawn before it
    /// resized.
    fn visible(&self, placed: &Placed) -> bool {
        self.shows(placed) && !self.settling.contains_key(&placed.namespace) && placed.has_buffer()
    }

    /// Whether the session shows the layer surface `namespace` ; `None` when it never said, which
    /// is shown.
    fn shown(&self, namespace: &str) -> Option<bool> {
        self.visibility.get(namespace).copied()
    }

    /// When showing a surface next gives up waiting for its app to draw the size it asked for.
    fn settle_deadline(&self) -> Option<Instant> {
        self.settling.values().map(|(until, _)| *until).min()
    }

    /// Showing surfaces that waited too long for their app take the frame they have: whether any
    /// gave up.
    fn expire_settling(&mut self, now: Instant) -> bool {
        let before = self.settling.len();
        self.settling.retain(|_, (until, _)| *until > now);
        self.settling.len() != before
    }

    /// How many frames the client of the layer surface `namespace` has committed: 0 before it
    /// stands anywhere.
    fn frames(&self, namespace: &str) -> u64 {
        self.surfaces
            .iter()
            .find(|placed| placed.namespace == namespace)
            .map_or(0, |placed| placed.frames)
    }

    /// How `namespace` is posed this frame, or [`LayerPose::SETTLED`].
    fn pose(&self, namespace: &str) -> LayerPose {
        self.poses.get(namespace).copied().unwrap_or_default()
    }

    /// Whether `surface` is (part of) a layer surface's tree.
    pub(crate) fn holds(&self, surface: &WlSurface) -> bool {
        self.index_of(surface).is_some()
    }

    /// Whether `surface` is (part of) a layer surface the session shows now, drawn yet or still
    /// settling into the frame its showing waits for.
    pub(crate) fn shows_surface(&self, surface: &WlSurface) -> bool {
        self.index_of(surface)
            .and_then(|index| self.surfaces.get(index))
            .is_some_and(|placed| self.shows(placed))
    }

    /// The layer surfaces on `output` that `want` takes, bottom first.
    fn on<'a>(
        &'a self,
        output: &'a Output,
        want: impl Fn(Layer) -> bool + 'a,
    ) -> impl DoubleEndedIterator<Item = &'a Placed> + 'a {
        self.surfaces
            .iter()
            .filter(move |placed| placed.output.as_ref() == Some(output))
            .filter(move |placed| want(placed.layer))
    }

    /// The layer surfaces under `point` (logical) on `output` , top first: the ones above the
    /// windows when `above` , else the ones below them.
    fn under(
        &self,
        output: &Output,
        point: Point<f64, Logical>,
        above: bool,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        let want = |layer: Layer| {
            matches!(
                (above, layer),
                (true, Layer::Overlay | Layer::Top) | (false, Layer::Background | Layer::Bottom)
            )
        };
        self.on(output, want)
            .rev()
            .filter(|placed| self.visible(placed))
            .find_map(|placed| {
                let rect = placed.drawn;
                if !rect.to_f64().contains(point) {
                    return None;
                }
                // The tree is walked from where the surface stands, so the point stays in the
                // layout's coordinates: a surface away from the output's corner is hit where it
                // is drawn.
                let (surface, offset) = under_from_surface_tree(
                    placed.surface.wl_surface(),
                    point,
                    rect.loc,
                    WindowSurfaceType::ALL,
                )?;
                Some((surface, offset.to_f64()))
            })
    }
}

impl State {
    /// A layer surface was made: put it on the output it asked for (or the first one there is) and
    /// tell its client the size it gets.
    pub(crate) fn add_layer_surface(
        &mut self,
        surface: LayerSurface,
        namespace: String,
        output: Option<&WlOutput>,
        layer: Layer,
    ) {
        let output = output.and_then(Output::from_resource);
        self.layers.surfaces.push(Placed {
            surface,
            namespace,
            output,
            layer,
            rect: Rectangle::default(),
            drawn: Rectangle::default(),
            frames: 0,
            asked: Size::default(),
        });
        let index = self.layers.surfaces.len().saturating_sub(1);
        self.place_layer(index, true);
        self.mark_redraw_all(tilo_frame_metrics::paint_reason::SESSION);
    }

    /// Put the layer surface at `index` on its output and, with `send` , give its client the size
    /// it gets.
    fn place_layer(&mut self, index: usize, send: bool) {
        let Some(placed) = self.layers.surfaces.get(index) else {
            return;
        };
        let place = self.layers.places.get(&placed.namespace).copied();
        // A surface the session places stands on the output its place is on. One that named no
        // output goes where the session connected its client for — the on-screen keyboard stands
        // on the display the person types on — and on the first output otherwise.
        let output = place
            .and_then(|place| {
                let place = place.room.to_f64();
                self.output_under(Point::from((
                    place.loc.x + place.size.w / 2.0,
                    place.loc.y + place.size.h / 2.0,
                )))
            })
            .or_else(|| placed.output.clone())
            .or_else(|| self.client_output(placed.surface.wl_surface()))
            .or_else(|| self.space.outputs().next().cloned());
        let geometry = output
            .as_ref()
            .and_then(|output| self.space.output_geometry(output));
        let Some(placed) = self.layers.surfaces.get_mut(index) else {
            return;
        };
        placed.output = output;
        let Some(geometry) = geometry else {
            return;
        };
        let request = placed.request();
        let stand = |request: &LayerSurfaceCachedState| {
            place.map_or_else(
                || placement(request, geometry),
                |room| within(request, room),
            )
        };
        let rect = stand(&request);
        placed.rect = rect;
        placed.drawn = placed.buffer_size().map_or(rect, |size| {
            let drew = LayerSurfaceCachedState { size, ..request };
            Rectangle::new(stand(&drew).loc, size)
        });
        if !send {
            return;
        }
        placed.surface.with_pending_state(|state| {
            state.size = Some(rect.size);
        });
        let asked = request.size != placed.asked;
        placed.asked = request.size;
        if placed.surface.has_pending_changes() || asked {
            placed.surface.send_configure();
        }
    }

    /// The output the client of `surface` was connected for, while it is attached: a client the
    /// session placed on a display of its own.
    fn client_output(&self, surface: &WlSurface) -> Option<Output> {
        let name = surface.client().and_then(|client| {
            client
                .get_data::<ClientState>()
                .and_then(|state| state.output().map(str::to_owned))
        })?;
        self.space
            .outputs()
            .find(|output| output.name() == name)
            .cloned()
    }

    /// A layer surface's client committed on it: it may show now, at the size it was given.
    pub(crate) fn layer_committed(&mut self, surface: &WlSurface) {
        let Some(index) = self.layers.index_of(surface) else {
            return;
        };
        if let Some(placed) = self.layers.surfaces.get_mut(index) {
            placed.frames = placed.frames.saturating_add(1);
        }
        self.place_layer(index, true);
        // The frame it committed is at the size its app asks for, and it was drawn after what the
        // session last asked of it: the one the person may see.
        let settled = self.layers.surfaces.get(index).and_then(|placed| {
            let (_, after) = self.layers.settling.get(&placed.namespace)?;
            self.layer_drew_after(&placed.namespace, *after)
                .then(|| placed.namespace.clone())
        });
        if let Some(namespace) = settled {
            self.layers.settling.remove(&namespace);
            self.mark_redraw_all(tilo_frame_metrics::paint_reason::SESSION);
        }
        // Frames of a surface the session hid change nothing on the shell and take no keyboard: it
        // stands there for the opening that shows it.
        if self
            .layers
            .surfaces
            .get(index)
            .is_some_and(|placed| !self.layers.shows(placed))
        {
            return;
        }
        self.layer_keyboard_focus(index);
        self.mark_redraw_all(tilo_frame_metrics::paint_reason::SESSION);
    }

    /// How many frames the client of the layer surface `namespace` has committed.
    pub(crate) fn layer_frames(&self, namespace: &str) -> u64 {
        self.layers.frames(namespace)
    }

    /// Show the session's layer surface `namespace` , or hide it: a surface whose app the session
    /// keeps running between openings stands here without drawing, taking input or keeping room.
    pub(crate) fn set_layer_shown(&mut self, namespace: &str, shown: bool) {
        self.set_layer_shown_after(namespace, shown, None);
    }

    /// Show the session's layer surface `namespace` only once its app has committed a frame after
    /// the `after`th, or if it already has: the frame a person sees is drawn after the page the
    /// session asked the app for, at the size it asked, never the one the app was left on.
    pub(crate) fn set_layer_shown_after(
        &mut self,
        namespace: &str,
        shown: bool,
        after: Option<u64>,
    ) {
        if self.layers.shown(namespace) == Some(shown) {
            return;
        }
        self.layers.visibility.insert(namespace.to_owned(), shown);
        if shown && self.layers.places.contains_key(namespace) {
            // A surface the session places fits itself: the person sees the frame its app draws
            // once it is shown, not one drawn while it was hidden and never answered. Hold it
            // back until that frame is the size it asked for — and, when the show names the commit
            // it waits for, until that frame is drawn after it.
            // A surface that already holds a frame at the size it asks for is shown at once: a
            // panel the session keeps running between openings stops drawing while it is hidden,
            // so waiting for one more commit would keep the person looking at nothing until the
            // wait gave up. A frame drawn before the app resized to its place is not at that size,
            // and still holds the show back.
            let drawn = match after {
                Some(after) => self.layer_drew_after(namespace, after),
                None => self.layer_drew_after(namespace, 0),
            };
            if !drawn {
                let after = after.unwrap_or(0);
                self.layers
                    .settling
                    .insert(namespace.to_owned(), (Instant::now() + SETTLE, after));
            }
        } else if !shown {
            self.layers.settling.remove(namespace);
            self.return_layer_keyboard(namespace);
        }
        self.mark_redraw_all(tilo_frame_metrics::paint_reason::SESSION);
    }

    /// Whether the app of the layer surface `namespace` has committed a frame after its `after`th,
    /// at the size it asked for.
    fn layer_drew_after(&self, namespace: &str, after: u64) -> bool {
        self.layers.surfaces.iter().any(|placed| {
            placed.namespace == namespace
                && placed.frames > after
                && placed.buffer_size().is_some_and(|size| {
                    (size.w - placed.rect.size.w).abs() <= 1
                        && (size.h - placed.rect.size.h).abs() <= 1
                })
        })
    }

    /// Hand the keyboard to the shown layer surface `namespace` , which takes it on demand: a panel
    /// the person opened from the keyboard is worked from it at once. Where the keyboard was goes
    /// back to it when the panel is hidden. False while no such surface stands to take it.
    pub(crate) fn lend_layer_keyboard(&mut self, namespace: &str) -> bool {
        if self.locked() || self.layers.shown(namespace) == Some(false) {
            return false;
        }
        let Some(focus) = self
            .layers
            .surfaces
            .iter()
            .find(|placed| {
                placed.namespace == namespace
                    && placed.request().keyboard_interactivity != KeyboardInteractivity::None
            })
            .map(|placed| placed.surface.wl_surface().clone())
        else {
            return false;
        };
        self.lend_keyboard_to(namespace, focus)
    }

    /// Give the keyboard to the layer surface `focus` of `namespace` , remembering where it was:
    /// whether the panel was opened from the keyboard or pressed, the field the person was typing
    /// in has it back when the panel goes. A surface lent it already keeps where it came from.
    fn lend_keyboard_to(&mut self, namespace: &str, focus: WlSurface) -> bool {
        let before = self.keyboard_focus();
        if before.as_ref() == Some(&focus) {
            return true;
        }
        if self
            .layers
            .lent
            .as_ref()
            .is_none_or(|(lent_to, _)| lent_to != namespace)
        {
            self.layers.lent = Some((namespace.to_owned(), before));
        }
        self.set_keyboard_focus(Some(focus), SERIAL_COUNTER.next_serial());
        true
    }

    /// The layer surface `namespace` is put away: the keyboard it was lent goes back where it was,
    /// when it still holds it and that is still there.
    pub(crate) fn return_layer_keyboard(&mut self, namespace: &str) {
        let Some((lent_to, before)) = self.layers.lent.take() else {
            return;
        };
        if lent_to != namespace {
            self.layers.lent = Some((lent_to, before));
            return;
        }
        let holds = self.keyboard_focus().is_some_and(|focus| {
            self.layers.surfaces.iter().any(|placed| {
                placed.namespace == namespace && *placed.surface.wl_surface() == focus
            })
        });
        if holds {
            let back = before.filter(Resource::is_alive);
            self.set_keyboard_focus(back, SERIAL_COUNTER.next_serial());
        }
    }

    /// Whether the session shows the layer surface `namespace`, or hid it;
    /// `None` when it has not said, which is shown.
    pub(crate) fn layer_shown(&self, namespace: &str) -> Option<bool> {
        self.layers.shown(namespace)
    }

    /// Draw the layer surface `namespace` as `pose` says from the next frame on, or as it stands
    /// again for `None` : a panel the session moves is redrawn every frame it moves, and a settled
    /// one costs none.
    pub(crate) fn set_layer_pose(&mut self, namespace: &str, pose: Option<LayerPose>) {
        let settle = pose.is_none_or(|pose| pose.settled());
        if settle {
            if self.layers.poses.remove(namespace).is_none() {
                return;
            }
        } else {
            let pose = pose.unwrap_or_default();
            if self.layers.poses.get(namespace) == Some(&pose) {
                return;
            }
            self.layers.poses.insert(namespace.to_owned(), pose);
        }
        self.mark_redraw_all(tilo_frame_metrics::paint_reason::SESSION);
    }

    /// Stand the session's layer surface `namespace` in `room` (logical layout coordinates), as big
    /// as it asks for inside it, whatever its own anchors and margins say; `None` gives it back to
    /// them. Moving it, or giving it less room, is a configure, not a new surface.
    pub(crate) fn place_layer_in(&mut self, namespace: &str, room: Option<Place>) {
        let changed = match room {
            Some(room) => self.layers.places.insert(namespace.to_owned(), room) != Some(room),
            None => self.layers.places.remove(namespace).is_some(),
        };
        if !changed {
            return;
        }
        for index in 0..self.layers.surfaces.len() {
            if self
                .layers
                .surfaces
                .get(index)
                .is_some_and(|placed| placed.namespace == namespace)
            {
                self.place_layer(index, true);
            }
        }
        self.mark_redraw_all(tilo_frame_metrics::paint_reason::SESSION);
    }

    /// Where the session's layer surface `namespace` stands now, in logical layout coordinates:
    /// where its client has drawn it, which is where the person sees it and where the pointer
    /// aimed at it lands. A surface whose page asked for another size than it has drawn yet
    /// stands where its last frame is, never where the larger room it will fill begins. `None`
    /// before it stands anywhere.
    pub(crate) fn layer_rect(&self, namespace: &str) -> Option<Rectangle<i32, Logical>> {
        self.layers
            .surfaces
            .iter()
            .find(|placed| placed.namespace == namespace && placed.output.is_some())
            .map(|placed| placed.drawn)
            .filter(|rect| rect.size.w > 0 && rect.size.h > 0)
    }

    /// Whether the person sees the layer surface `namespace` and input reaches it.
    pub(crate) fn layer_visible(&self, namespace: &str) -> bool {
        self.layers
            .surfaces
            .iter()
            .find(|placed| placed.namespace == namespace)
            .is_some_and(|placed| self.layers.visible(placed))
    }

    /// When showing a layer surface next takes the frame its app has, whether or not it resized:
    /// the loop wakes then so a panel that could not resize is still shown.
    pub(crate) fn layer_settle_deadline(&self) -> Option<Instant> {
        self.layers.settle_deadline()
    }

    /// Showing surfaces that waited too long for a frame at the size they asked for take the one
    /// they have.
    pub(crate) fn expire_layer_settling(&mut self, now: Instant) {
        if self.layers.expire_settling(now) {
            self.mark_redraw_all(tilo_frame_metrics::paint_reason::SESSION);
        }
    }

    /// Place every layer surface again: an output came, went or changed.
    pub(crate) fn place_layers(&mut self) {
        for index in 0..self.layers.surfaces.len() {
            self.place_layer(index, true);
        }
    }

    /// The layer surface `surface` acked a configure: it may show now, and a surface that asks for
    /// the keyboard takes it.
    pub(crate) fn layer_configured(
        &mut self,
        surface: &WlSurface,
        _configure: &LayerSurfaceConfigure,
    ) {
        let Some(index) = self.layers.index_of(surface) else {
            return;
        };
        self.place_layer(index, true);
        self.layer_keyboard_focus(index);
        self.mark_redraw_all(tilo_frame_metrics::paint_reason::SESSION);
    }

    /// A layer surface went away: it takes no more input.
    pub(crate) fn remove_layer_surface(&mut self, surface: &WlSurface) {
        let Some(index) = self.layers.index_of(surface) else {
            return;
        };
        // The keyboard it was lent goes back where it was before it goes.
        if let Some(namespace) = self
            .layers
            .surfaces
            .get(index)
            .map(|placed| placed.namespace.clone())
        {
            self.return_layer_keyboard(&namespace);
        }
        let root = self
            .layers
            .surfaces
            .get(index)
            .map(|placed| placed.surface.wl_surface().clone());
        if let Some(namespace) = self
            .layers
            .surfaces
            .get(index)
            .map(|placed| placed.namespace.clone())
        {
            self.layers.settling.remove(&namespace);
        }
        self.layers.surfaces.remove(index);
        if root.is_some() && self.keyboard_focus() == root {
            self.set_keyboard_focus(None, SERIAL_COUNTER.next_serial());
        }
        self.mark_redraw_all(tilo_frame_metrics::paint_reason::SESSION);
    }

    /// Give the keyboard to the layer surface at `index` when it asks for it exclusively, as a lock
    /// screen or a search field does.
    fn layer_keyboard_focus(&mut self, index: usize) {
        let Some(placed) = self.layers.surfaces.get(index) else {
            return;
        };
        if placed.request().keyboard_interactivity != KeyboardInteractivity::Exclusive {
            return;
        }
        if !matches!(placed.layer, Layer::Top | Layer::Overlay)
            || !self.layers.visible(placed)
            || self.locked()
        {
            return;
        }
        let focus = placed.surface.wl_surface().clone();
        self.set_keyboard_focus(Some(focus), SERIAL_COUNTER.next_serial());
    }

    /// A pointer press landed at `point` : a layer surface there that takes the keyboard while
    /// pressed gets it.
    pub(crate) fn layer_focus_on_press(&mut self, point: Point<f64, Logical>) {
        if self.locked() {
            return;
        }
        let Some(output) = self.output_under(point) else {
            return;
        };
        let Some((surface, _)) = self.layers.under(&output, point, true) else {
            return;
        };
        let Some(index) = self.layers.index_of(&surface) else {
            return;
        };
        let Some(placed) = self.layers.surfaces.get(index) else {
            return;
        };
        if placed.request().keyboard_interactivity != KeyboardInteractivity::OnDemand {
            return;
        }
        let (namespace, focus) = (
            placed.namespace.clone(),
            placed.surface.wl_surface().clone(),
        );
        self.lend_keyboard_to(&namespace, focus);
    }

    /// The output whose rectangle holds `point` .
    fn output_under(&self, point: Point<f64, Logical>) -> Option<Output> {
        self.space
            .outputs()
            .find(|output| {
                self.space
                    .output_geometry(output)
                    .is_some_and(|geometry| geometry.to_f64().contains(point))
            })
            .cloned()
    }

    /// The layer surface under `point` and where its surface starts, for the pointer: the ones
    /// above the windows, or the ones below them.
    pub(crate) fn layer_surface_under(
        &self,
        point: Point<f64, Logical>,
        above: bool,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        if self.locked() {
            return None;
        }
        let output = self.output_under(point)?;
        self.layers.under(&output, point, above)
    }

    /// The elements the layer surfaces above or below the windows show on `output` : drawn with the
    /// other buffers of the scene, at the scale the output shows them.
    pub(crate) fn layer_elements<R>(
        &self,
        renderer: &mut R,
        output: &Output,
        above: bool,
        geometry: Rectangle<i32, Logical>,
        scale: f64,
    ) -> Vec<OutputRenderElement<R>>
    where
        R: Renderer + ImportAll + ImportMem,
        R::TextureId: Clone + Send + 'static,
    {
        if self.locked() {
            return Vec::new();
        }
        let want = |layer: Layer| {
            matches!(
                (above, layer),
                (true, Layer::Overlay | Layer::Top) | (false, Layer::Background | Layer::Bottom)
            )
        };
        let mut elements = Vec::new();
        for placed in self.layers.on(output, want) {
            if !self.layers.visible(placed) {
                continue;
            }
            let pose = self.layers.pose(&placed.namespace);
            let placed_at = (placed.drawn.loc - geometry.loc).to_f64();
            let location = placed_at + Point::from(pose.offset);
            if pose.opacity <= 0.0 || pose.scale <= 0.0 {
                continue;
            }
            let drawn: Vec<WaylandSurfaceRenderElement<R>> =
                render_elements_from_surface_tree::<R, _>(
                    renderer,
                    placed.surface.wl_surface(),
                    location.to_physical_precise_round(scale),
                    Scale::from(scale),
                    pose.opacity.min(1.0),
                    Kind::Unspecified,
                );
            if (pose.scale - 1.0).abs() < f64::EPSILON {
                elements.extend(drawn.into_iter().map(OutputRenderElement::Surface));
            } else {
                // Its anchor stays where the session placed it, and the rest of it grows from or
                // shrinks back into there.
                let placed_from: Point<i32, Physical> = location.to_physical_precise_round(scale);
                #[allow(
                    clippy::cast_possible_truncation,
                    reason = "a share of one output's surface, far inside i32"
                )]
                let across =
                    (f64::from(placed.drawn.size.w) * scale * pose.anchor.0).round() as i32;
                #[allow(
                    clippy::cast_possible_truncation,
                    reason = "a share of one output's surface, far inside i32"
                )]
                let down = (f64::from(placed.drawn.size.h) * scale * pose.anchor.1).round() as i32;
                let pivot =
                    Point::<i32, Physical>::new(placed_from.x + across, placed_from.y + down);
                elements.extend(drawn.into_iter().map(|element| {
                    OutputRenderElement::ScaledSurface(RescaleRenderElement::from_element(
                        element, pivot, pose.scale,
                    ))
                }));
            }
        }
        elements
    }

    /// Send the layer surfaces on `output` their frame callbacks and take their presentation
    /// feedback with the other buffers of the frame: a surface the session shows draws on these, so
    /// one it keeps running between openings draws again as soon as it is shown.
    pub(crate) fn layer_frame_drawn(
        &self,
        output: &Output,
        time: std::time::Duration,
        feedback: &mut OutputPresentationFeedback,
        states: Option<&RenderElementStates>,
    ) {
        for placed in self
            .layers
            .surfaces
            .iter()
            .filter(|placed| placed.output.as_ref() == Some(output))
            .filter(|placed| self.layers.shows(placed))
        {
            let surface = placed.surface.wl_surface();
            send_frames_surface_tree(
                surface,
                output,
                time,
                Some(std::time::Duration::ZERO),
                |_, _| Some(output.clone()),
            );
            take_presentation_feedback_surface_tree(
                surface,
                feedback,
                |_, _| Some(output.clone()),
                |surface, _| {
                    states.map_or_else(FeedbackKind::empty, |states| {
                        surface_presentation_feedback_flags_from_states(surface, states)
                    })
                },
            );
        }
    }

    /// What the layer surfaces on `output` keep for themselves at its edges: the areas a desktop
    /// should keep windows out of, from the exclusive zones they asked for.
    pub(crate) fn layer_reserved(&self, output: &Output) -> Vec<Rectangle<i32, Logical>> {
        let Some(geometry) = self.space.output_geometry(output) else {
            return Vec::new();
        };
        self.layers
            .on(output, |_| true)
            .filter(|placed| self.layers.visible(placed))
            .filter_map(|placed| {
                let request = placed.request();
                let ExclusiveZone::Exclusive(zone) = request.exclusive_zone else {
                    return None;
                };
                let zone = i32::try_from(zone).unwrap_or(i32::MAX);
                let anchor = request.anchor;
                // Only a zone along one edge keeps an area: a bar along the top, a rail along a
                // side.
                let top = anchor.contains(Anchor::TOP) && !anchor.contains(Anchor::BOTTOM);
                let bottom = anchor.contains(Anchor::BOTTOM) && !anchor.contains(Anchor::TOP);
                let left = anchor.contains(Anchor::LEFT) && !anchor.contains(Anchor::RIGHT);
                let right = anchor.contains(Anchor::RIGHT) && !anchor.contains(Anchor::LEFT);
                let along_top = zone.saturating_add(request.margin.top);
                let along_bottom = zone.saturating_add(request.margin.bottom);
                let along_left = zone.saturating_add(request.margin.left);
                let along_right = zone.saturating_add(request.margin.right);
                Some(if top {
                    Rectangle::new(geometry.loc, Size::from((geometry.size.w, along_top)))
                } else if bottom {
                    Rectangle::new(
                        Point::from((
                            geometry.loc.x,
                            geometry.loc.y + geometry.size.h - along_bottom,
                        )),
                        Size::from((geometry.size.w, along_bottom)),
                    )
                } else if left {
                    Rectangle::new(geometry.loc, Size::from((along_left, geometry.size.h)))
                } else if right {
                    Rectangle::new(
                        Point::from((
                            geometry.loc.x + geometry.size.w - along_right,
                            geometry.loc.y,
                        )),
                        Size::from((along_right, geometry.size.h)),
                    )
                } else {
                    return None;
                })
            })
            .collect()
    }
}

/// Where a surface asking `request` stands in the `room` the session gave it: against the edge of
/// that room it rests on, as big as it asks for inside it, and the whole of it on an axis it names
/// no size for.
fn within(request: &LayerSurfaceCachedState, room: Place) -> Rectangle<i32, Logical> {
    let side = |asked: i32, room: i32| if asked > 0 { asked.min(room) } else { room };
    let extent = Size::from((
        side(request.size.w, room.room.size.w),
        side(request.size.h, room.room.size.h),
    ));
    // A surface that hangs by the room's bottom edge keeps its own height clear of what it was
    // opened against: a page shorter than the room stands near that edge, not at the far one.
    let y = if room.rests_at_bottom {
        room.room.loc.y + room.room.size.h - extent.h
    } else {
        room.room.loc.y
    };
    Rectangle::new((room.room.loc.x, y).into(), extent)
}

/// Where a surface asking `request` of `output` is put: the edges it is anchored to keep it at the
/// margin, both edges of an axis stretch it between them, and one edge with a size of its own keeps
/// that size there.
fn placement(
    request: &LayerSurfaceCachedState,
    output: Rectangle<i32, Logical>,
) -> Rectangle<i32, Logical> {
    let anchor = request.anchor;
    let margin = request.margin;
    let side = |desired: i32, both: bool, margin: (i32, i32), total: i32| {
        if both {
            total
                .saturating_sub(margin.0)
                .saturating_sub(margin.1)
                .max(1)
        } else if desired > 0 {
            desired.min(total)
        } else {
            total
        }
    };
    let width = side(
        request.size.w,
        anchor.anchored_horizontally(),
        (margin.left, margin.right),
        output.size.w,
    );
    let height = side(
        request.size.h,
        anchor.anchored_vertically(),
        (margin.top, margin.bottom),
        output.size.h,
    );
    let x = if anchor.anchored_horizontally() || anchor.contains(Anchor::LEFT) {
        margin.left
    } else if anchor.contains(Anchor::RIGHT) {
        output.size.w - width - margin.right
    } else {
        (output.size.w - width) / 2
    };
    let y = if anchor.anchored_vertically() || anchor.contains(Anchor::TOP) {
        margin.top
    } else if anchor.contains(Anchor::BOTTOM) {
        output.size.h - height - margin.bottom
    } else {
        (output.size.h - height) / 2
    };
    Rectangle::new(
        Point::from((output.loc.x + x, output.loc.y + y)),
        Size::from((width, height)),
    )
}

impl WlrLayerShellHandler for State {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        &mut self.layers.shell
    }

    fn new_layer_surface(
        &mut self,
        surface: LayerSurface,
        output: Option<WlOutput>,
        layer: Layer,
        namespace: String,
    ) {
        tracing::debug!(%namespace, ?layer, "layer surface");
        self.add_layer_surface(surface, namespace, output.as_ref(), layer);
    }

    fn ack_configure(&mut self, surface: WlSurface, configure: LayerSurfaceConfigure) {
        self.layer_configured(&surface, &configure);
    }

    fn layer_destroyed(&mut self, surface: LayerSurface) {
        let wl_surface = surface.wl_surface().clone();
        self.remove_layer_surface(&wl_surface);
    }
}

smithay::delegate_layer_shell!(State);

#[cfg(test)]
mod tests {
    use super::*;

    fn request(
        anchor: Anchor,
        size: (i32, i32),
        margin: (i32, i32, i32, i32),
    ) -> LayerSurfaceCachedState {
        LayerSurfaceCachedState {
            size: Size::from(size),
            anchor,
            margin: smithay::wayland::shell::wlr_layer::Margins {
                top: margin.0,
                right: margin.1,
                bottom: margin.2,
                left: margin.3,
            },
            ..LayerSurfaceCachedState::default()
        }
    }

    fn output() -> Rectangle<i32, Logical> {
        Rectangle::new(Point::from((0, 0)), Size::from((1000, 800)))
    }

    tilo_test_env::scenario! {
        /// Where a layer surface stands.
        fn a_layer_surface_is_placed_inside_its_room;

        phase a_surface_is_placed_by_its_anchors_its_size_and_its_margins;
        // Where [`placement`] puts a surface on the 1000 by 800 output: what the row shows, the
        // surface's anchors, the size it asks for and its margins (top, right, bottom, left), then
        // its place as x, y, width and height. Each row is placed on that output at the desktop's
        // corner and again on one access elsewhere, where its place is counted from that output's.
        {
            let bar = Anchor::TOP | Anchor::LEFT | Anchor::RIGHT;
            let low_bar = Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT;
            let corner = Anchor::TOP | Anchor::LEFT;
            let none = (0, 0, 0, 0);
            let rows = [
                (
                    "a bar anchored to both sides spans the output",
                    bar,
                    (0, 40),
                    none,
                    (0, 0, 1000, 40),
                ),
                (
                    "a panel hangs from the edges it is anchored to, at its size and margins",
                    Anchor::TOP | Anchor::RIGHT,
                    (380, 500),
                    (34, 8, 0, 0),
                    (1000 - 380 - 8, 34, 380, 500),
                ),
                (
                    "a panel in the corner",
                    corner,
                    (300, 200),
                    none,
                    (0, 0, 300, 200),
                ),
                (
                    // Anchored to the bottom, it keeps its bottom edge at the margin.
                    "a panel anchored to the bottom and the right",
                    Anchor::BOTTOM | Anchor::RIGHT,
                    (300, 200),
                    (0, 10, 20, 0),
                    (1000 - 300 - 10, 800 - 200 - 20, 300, 200),
                ),
                (
                    "a surface anchored to nothing is centred",
                    Anchor::empty(),
                    (400, 300),
                    none,
                    (300, 250, 400, 300),
                ),
                (
                    "a stretched axis keeps the margins",
                    bar,
                    (0, 32),
                    (4, 4, 0, 4),
                    (4, 4, 1000 - 8, 32),
                ),
                (
                    "a size larger than its output is kept inside it",
                    corner,
                    (2000, 4000),
                    none,
                    (0, 0, 1000, 800),
                ),
                (
                    "a bar anchored to the bottom and both sides",
                    low_bar,
                    (0, 40),
                    none,
                    (0, 800 - 40, 1000, 40),
                ),
                (
                    "a surface anchored to every edge fills the output inside its margins",
                    Anchor::all(),
                    (0, 0),
                    (10, 20, 30, 40),
                    (40, 10, 1000 - 40 - 20, 800 - 10 - 30),
                ),
                (
                    "an axis with one anchor and no size takes the whole of it",
                    Anchor::LEFT,
                    (0, 0),
                    none,
                    (0, 0, 1000, 800),
                ),
                (
                    "margins wider than the output leave one pixel",
                    bar,
                    (0, 40),
                    (0, 600, 0, 600),
                    (600, 0, 1, 40),
                ),
            ];
            for (name, anchor, size, margin, (x, y, width, height)) in rows {
                // An output elsewhere in the desktop places the surface the same way, from
                // its own corner.
                for (left, top) in [(0, 0), (1000, -200)] {
                    let mut on = output();
                    on.loc = Point::from((left, top));
                    assert_eq!(
                        placement(&request(anchor, size, margin), on),
                        Rectangle::new(
                            Point::from((left + x, top + y)),
                            Size::from((width, height))
                        ),
                        "{name}, on the output at {left}, {top}"
                    );
                }
            }
        }

        phase a_surface_the_session_places_is_as_big_as_it_asks_inside_its_room;
        // A popover the session places stands at its room's corner whatever its anchors say, as tall
        // as the page it asks for and never past the room.
        {
            let room = Place {
                room: Rectangle::new(Point::from((892, 32)), Size::from((380, 640))),
                rests_at_bottom: false,
            };
            let asked = request(Anchor::TOP | Anchor::LEFT, (380, 412), (0, 0, 0, 0));
            assert_eq!(
                within(&asked, room),
                Rectangle::new(Point::from((892, 32)), Size::from((380, 412)))
            );
            let tall = request(Anchor::TOP | Anchor::LEFT, (380, 900), (0, 0, 0, 0));
            assert_eq!(within(&tall, room).size, Size::from((380, 640)));
            let open = request(Anchor::TOP | Anchor::LEFT, (0, 0), (0, 0, 0, 0));
            assert_eq!(within(&open, room), room.room);
        }

        phase a_surface_resting_on_its_rooms_bottom_edge_clears_the_top_of_the_room;
        // A surface that rests against its room's bottom edge keeps its own bottom there: a page
        // shorter than the room stands clear of what it was opened against, not at the room's far end.
        {
            let room = Place {
                room: Rectangle::new(Point::from((892, 32)), Size::from((380, 640))),
                rests_at_bottom: true,
            };
            let asked = request(Anchor::TOP | Anchor::LEFT, (380, 412), (0, 0, 0, 0));
            assert_eq!(
                within(&asked, room),
                Rectangle::new(Point::from((892, 32 + 640 - 412)), Size::from((380, 412)))
            );
            let tall = request(Anchor::TOP | Anchor::LEFT, (380, 900), (0, 0, 0, 0));
            assert_eq!(within(&tall, room), room.room);
        }
    }
}
