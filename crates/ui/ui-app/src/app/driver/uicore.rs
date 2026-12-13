//! What a caller of the driver needs besides the app's own frames: History's held-back
//! controls, what a hosted component publishes, the pointers a host placed over the surface,
//! and the check that the layout it keeps is the layout a fresh frame builds.
//!
//! Every method here reads or drives the app's real state — its History host, its bound
//! publication, its presence — so a caller sees what a window would.

use super::Driver;

/// What the driver keeps of what is shown over its app: the pointers a host placed on the
/// surface, in the surface's logical pixels, and how often it checks its retained layout.
#[derive(Default)]
pub(super) struct Overlay {
    pointers: Vec<tilo_ui_base::presence::PeerCursor>,
    /// Check the retained layout against a fresh rebuild every this many frames that kept
    /// their tree; zero, the check is off.
    retained_geometry_check_every: u32,
    verifying_geometry: bool,
    retained_frames: u64,
}

impl Driver {
    // ---- other people's pointers a host placed on the surface ----

    /// Place `pointers` over the app, in the surface's logical pixels: each is drawn with the
    /// arrow, name tag and colour the app's own presence gives that person. A pointer outside
    /// the surface is dropped. Whether anything changed.
    pub fn set_placed_pointers(
        &mut self,
        pointers: Vec<tilo_ui_base::presence::PeerCursor>,
    ) -> bool {
        let (width, height) = self.viewport();
        let (width, height) = (f64::from(width), f64::from(height));
        let pointers: Vec<_> = pointers
            .into_iter()
            .filter(|pointer| {
                (0.0..width).contains(&pointer.pos.0) && (0.0..height).contains(&pointer.pos.1)
            })
            .collect();
        if pointers.is_empty() && self.overlay.pointers.is_empty() {
            return false;
        }
        self.overlay.pointers = pointers;
        self.surface.redraw.set(true);
        true
    }

    /// The pointers [`Self::set_placed_pointers`] last kept.
    #[must_use]
    pub fn placed_pointers(&self) -> &[tilo_ui_base::presence::PeerCursor] {
        &self.overlay.pointers
    }

    /// The placed pointers as the last frame drew them: without the name of one whose tag would
    /// meet the caret tag of the same person.
    pub fn drawn_placed_pointers(&mut self) -> Vec<tilo_ui_base::presence::PeerCursor> {
        self.pointers_beside_caret_tags(vello::kurbo::Affine::scale(self.surface.scale.get()))
    }

    fn pointers_beside_caret_tags(
        &mut self,
        transform: vello::kurbo::Affine,
    ) -> Vec<tilo_ui_base::presence::PeerCursor> {
        let mut pointers = self.overlay.pointers.clone();
        if pointers.is_empty() {
            return pointers;
        }
        let to_surface = transform.inverse();
        let tags: Vec<_> = self
            .app
            .presence_ctx
            .caret_tags()
            .into_iter()
            .map(|tag| tilo_ui_base::presence::CaretTag {
                rect: to_surface.transform_rect_bbox(tag.rect),
                ..tag
            })
            .collect();
        let (width, height) = self.viewport();
        let viewport = vello::kurbo::Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
        tilo_ui_base::presence::hide_names_beside_caret_tags(
            &mut pointers,
            &tags,
            viewport,
            &mut self.app.text_renderer,
            &self.app.theme,
        );
        pointers
    }

    /// Draw the placed pointers over the frame just painted.
    pub(super) fn paint_placed_pointers(&mut self) {
        if self.overlay.pointers.is_empty() {
            return;
        }
        let transform = vello::kurbo::Affine::scale(self.surface.scale.get());
        let pointers = self.pointers_beside_caret_tags(transform);
        let (width, height) = self.viewport();
        tilo_ui_base::presence::draw_peer_cursors(
            &mut self.scene,
            transform,
            vello::kurbo::Rect::new(0.0, 0.0, f64::from(width), f64::from(height)),
            &mut self.app.text_renderer,
            &self.app.theme,
            &pointers,
        );
    }

    // ---- the retained layout ----

    /// Check the retained layout against a fresh rebuild every `every` frames that kept their
    /// tree, and report a divergence where it is found. Off in a build without debug assertions.
    pub fn set_retained_geometry_check(&mut self, every: u32) {
        self.overlay.retained_geometry_check_every = if cfg!(debug_assertions) { every } else { 0 };
    }

    /// Count a frame that kept its layout tree, as the retained-geometry check's clock.
    pub(super) fn note_retained_frame(&mut self) {
        if self.overlay.verifying_geometry || self.app.layout.last_pass.rebuilt {
            return;
        }
        self.overlay.retained_frames = self.overlay.retained_frames.wrapping_add(1);
    }

    /// Compare the retained layout with a fresh rebuild when the check
    /// ([`Self::set_retained_geometry_check`]) is due, and report a divergence.
    pub(super) fn check_retained_geometry_if_due(&mut self) {
        let every = self.overlay.retained_geometry_check_every;
        if every == 0
            || self.overlay.verifying_geometry
            || self.overlay.retained_frames == 0
            || !self
                .overlay
                .retained_frames
                .is_multiple_of(u64::from(every))
        {
            return;
        }
        self.overlay.verifying_geometry = true;
        if let Err(mismatch) = self.verify_retained_geometry() {
            tracing::error!(%mismatch, "display-less driver: retained layout diverged from a fresh rebuild");
            debug_assert!(
                false,
                "retained layout diverged from a fresh rebuild: {mismatch}"
            );
        }
        self.overlay.verifying_geometry = false;
    }

    // ---- profiling ----

    /// Stop timing the app's frames.
    pub fn end_profiling(&mut self) {
        self.app.profiler = None;
    }
}
