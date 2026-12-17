//! Interactive image viewer with pan + zoom semantics, unlike the static
//! [`tilo_ui::widget::Image`] widget: scroll-wheel zoom, click-drag pan, and a deterministic
//! "fit to viewport" reset. Interaction state (zoom, pan, drag origin) lives on the widget
//! directly; CRDT reflection is out of scope.

use std::collections::HashMap;
use tilo_ui_base::motion::{self, Animatable, Channels, Direction, MotionValue, Reading, Timing};
use tilo_ui_base::num::f32_of_f64;
use tilo_ui_base::tokens::{EffectiveMotion, MotionSource};

use taffy::{NodeId, Size, Style, TaffyTree};
use vello::Scene;
use vello::kurbo::{Affine, Point, Rect, Vec2};
use vello::peniko::{self, BlendMode, Fill};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};

use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::TaffyTreeExt;
use tilo_ui_base::widget::Widget;

const ZOOM_MIN: f32 = 0.1;
const ZOOM_MAX: f32 = 10.0;
const ZOOM_STEP: f32 = 1.1;

#[allow(
    clippy::arithmetic_side_effects,
    reason = "kurbo::Affine composition is f64 matrix math; it never panics \
              or overflows, unlike integer +/-/*"
)]
fn translated_and_scaled(transform: Affine, x: f64, y: f64, scale: f64) -> Affine {
    transform * Affine::translate((x, y)) * Affine::scale_non_uniform(scale, scale)
}

/// Pure photo viewport geometry shared by live widgets and immutable History.
#[derive(Clone, Copy, Debug)]
pub struct ImageViewport {
    pub rect: Rect,
    pub zoom: f64,
    pub pan: Vec2,
}
impl ImageViewport {
    pub fn base_scale(self, width: u32, height: u32) -> f64 {
        if width == 0 || height == 0 || self.rect.width() <= 0. || self.rect.height() <= 0. {
            return 0.;
        }
        (self.rect.width() / f64::from(width)).min(self.rect.height() / f64::from(height))
    }
    pub fn screen_to_image(self, width: u32, height: u32, screen: Vec2) -> Option<Vec2> {
        let scale = self.base_scale(width, height) * self.zoom;
        if !scale.is_finite() || scale <= 0. {
            return None;
        }
        Some(Vec2::new(
            (screen.x - self.rect.center().x) / scale - self.pan.x,
            (screen.y - self.rect.center().y) / scale - self.pan.y,
        ))
    }
    pub fn image_transform(self, width: u32, height: u32) -> Option<Affine> {
        let scale = self.base_scale(width, height) * self.zoom;
        if !scale.is_finite() || scale <= 0. || !self.pan.x.is_finite() || !self.pan.y.is_finite() {
            return None;
        }
        let x = self.rect.center().x - f64::from(width) * scale * 0.5 + self.pan.x * scale;
        let y = self.rect.center().y - f64::from(height) * scale * 0.5 + self.pan.y * scale;
        Some(translated_and_scaled(Affine::IDENTITY, x, y, scale))
    }
    /// Paint only supplied pixels. No widget, event routing, or live service.
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "Affine composition is floating-point geometry"
    )]
    pub fn draw(
        self,
        image: &peniko::ImageData,
        scene: &mut Scene,
        transform: Affine,
        theme: &Theme,
    ) {
        let Some(image_transform) = self.image_transform(image.width, image.height) else {
            return;
        };
        // Paint the matte behind transparent pixels only. Leave the rest
        // of the fitted viewport on the surrounding page's own material.
        let pixels = image_transform
            .transform_rect_bbox(Rect::new(
                0.0,
                0.0,
                f64::from(image.width),
                f64::from(image.height),
            ))
            .intersect(self.rect);
        if pixels.is_zero_area() {
            return;
        }
        scene.fill(
            Fill::NonZero,
            transform,
            theme.tokens.colors.media.letterbox,
            None,
            &pixels,
        );
        scene.push_layer(
            Fill::NonZero,
            BlendMode::default(),
            1.,
            transform,
            &self.rect,
        );
        scene.draw_image(image, transform * image_transform);
        scene.pop_layer();
    }
}

/// Move scale and translation on the same spring. Interpolating the
/// image-space pan directly would make the point under the cursor drift
/// between frames because its screen displacement is pan times scale.
#[derive(Clone, Copy, Debug)]
struct Camera {
    zoom: f64,
    pan: Vec2,
}

impl Camera {
    const FIT: Self = Self {
        zoom: 1.0,
        pan: Vec2::ZERO,
    };
}

impl Animatable for Camera {
    const TOLERANCE: f64 = 0.0001;

    fn to_channels(self) -> Channels {
        [
            self.zoom,
            self.pan.x * self.zoom,
            self.pan.y * self.zoom,
            0.,
        ]
    }

    fn from_channels([zoom, x, y, _]: Channels) -> Self {
        let zoom = zoom.clamp(f64::from(ZOOM_MIN), f64::from(ZOOM_MAX));
        Self {
            zoom,
            pan: Vec2::new(x / zoom, y / zoom),
        }
    }
}

#[tilo_ui_base::component::not_a_component(
    part,
    "the pan-and-zoom surface `ui.ImageViewer` shows its picture in"
)]
pub struct ImageViewer {
    image: peniko::ImageData,
    camera: MotionValue<Camera>,
    motion: Option<EffectiveMotion>,
    drag_origin: Option<Vec2>,
    cursor: Option<Vec2>,
    pub(crate) rect: Rect,

    dirty: bool,
}

impl ImageViewer {
    /// The image is `Arc`-backed, so cloning the inner `peniko::ImageData`
    /// is cheap — the caller may share the same source with other widgets.
    pub fn new(image: peniko::ImageData) -> Self {
        Self {
            dirty: true,
            image,
            camera: MotionValue::new(Camera::FIT),
            motion: None,
            drag_origin: None,
            cursor: None,
            rect: Rect::ZERO,
        }
    }

    pub fn fit_to_viewport(&mut self) {
        self.move_to(Camera::FIT, false);
    }

    pub fn zoom(&self) -> f32 {
        f32_of_f64(self.camera.target().zoom)
    }

    /// Image-space pixels relative to the centre of the picture.
    pub fn pan(&self) -> Vec2 {
        self.camera.target().pan
    }

    pub fn set_zoom(&mut self, z: f32) {
        if z.is_finite() {
            self.move_to(
                Camera {
                    zoom: f64::from(z.clamp(ZOOM_MIN, ZOOM_MAX)),
                    pan: self.pan(),
                },
                false,
            );
        }
    }

    #[cfg(test)]
    pub fn set_pan(&mut self, pan: Vec2) {
        self.move_to(
            Camera {
                pan,
                ..self.camera.target()
            },
            true,
        );
    }

    fn move_to(&mut self, target: Camera, direct: bool) {
        let now = motion::frame_now();
        let timing = match self.motion {
            Some(policy) if !direct && self.drag_origin.is_none() => Reading::CHANGE.timing(
                Direction::Enter,
                policy,
                motion::recent_input(now).unwrap_or(MotionSource::Pointer),
            ),
            _ => Timing::Instant,
        };
        self.camera.set(target, timing, now);
        self.dirty = true;
    }

    fn viewport(&self) -> ImageViewport {
        let camera = self.camera.get(motion::frame_now());
        ImageViewport {
            rect: self.rect,
            zoom: camera.zoom,
            pan: camera.pan,
        }
    }

    /// Accumulate wheel steps at the destination, but anchor each new
    /// gesture to the pixels visible under the pointer right now.
    fn zoom_at(&mut self, cursor: Vec2, factor: f64, direct: bool) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let view = self.viewport();
        let zoom =
            (self.camera.target().zoom * factor).clamp(f64::from(ZOOM_MIN), f64::from(ZOOM_MAX));
        let (w, h) = (self.image.width, self.image.height);
        let Some(anchor) = view.screen_to_image(w, h, cursor) else {
            return;
        };
        let dest = ImageViewport {
            zoom,
            pan: Vec2::ZERO,
            ..view
        };
        if let Some(at) = dest.screen_to_image(w, h, cursor) {
            self.move_to(
                Camera {
                    zoom,
                    pan: Vec2::new(at.x - anchor.x, at.y - anchor.y),
                },
                direct,
            );
        }
    }
}

impl Widget for ImageViewer {
    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        _theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        let style = Style {
            size: Size::from_percent(1.0, 1.0),
            flex_shrink: 1.0,
            ..Default::default()
        };
        let style = tilo_ui_base::widget::layout::filling(style, 1.0);
        taffy.widget_leaf(style, node_map, self)
    }

    tilo_ui_base::rect_geometry!();

    /// It fills its slot from its style alone, and the picture's zoom and pan are drawn inside
    /// it: it asks for a layout only until it has one.
    fn is_layout_dirty(&self) -> bool {
        self.rect == Rect::ZERO
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, _text_renderer, theme, mut env) = ctx.parts();
        self.motion = Some(theme.motion());
        if theme.motion().reduced() && self.needs_animation_frame() {
            self.camera.snap(self.camera.target());
        }
        self.viewport().draw(&self.image, scene, transform, theme);
    }

    #[allow(
        clippy::arithmetic_side_effects,
        reason = "kurbo::Vec2 arithmetic is f64 component-wise math; it never panics or overflows, unlike integer +/-/*"
    )]
    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                let logical =
                    Vec2::new(position.x / ctx.scale_factor, position.y / ctx.scale_factor);
                let prev = self.cursor;
                self.cursor = Some(logical);
                if let (Some(_), Some(prev_pos)) = (self.drag_origin, prev) {
                    let view = self.viewport();
                    let total_scale =
                        view.base_scale(self.image.width, self.image.height) * view.zoom;
                    if total_scale > 0.0 {
                        let delta = logical - prev_pos;
                        self.move_to(
                            Camera {
                                pan: view.pan
                                    + Vec2::new(delta.x / total_scale, delta.y / total_scale),
                                zoom: view.zoom,
                            },
                            true,
                        );
                        *ctx.handled = true;
                    }
                }
            }
            WindowEvent::MouseInput {
                state: element_state,
                button: MouseButton::Left,
                ..
            } => match element_state {
                ElementState::Pressed => {
                    if let Some(c) = self.cursor {
                        let p = Point::new(c.x, c.y);
                        if self.rect.contains(p) {
                            self.camera.snap(self.camera.get(motion::frame_now()));
                            self.drag_origin = Some(c);
                            *ctx.handled = true;
                        }
                    }
                }
                ElementState::Released => {
                    if self.drag_origin.is_some() {
                        self.drag_origin = None;
                        *ctx.handled = true;
                    }
                }
            },
            WindowEvent::MouseWheel { delta, .. } => {
                let Some(cursor) = self.cursor else {
                    return;
                };
                if !self.rect.contains(Point::new(cursor.x, cursor.y)) {
                    return;
                }
                let scroll_y = match delta {
                    MouseScrollDelta::LineDelta(_, y) => *y,
                    MouseScrollDelta::PixelDelta(pp) => f32_of_f64(pp.y) / 100.0,
                };
                if scroll_y == 0.0 {
                    return;
                }

                self.zoom_at(
                    cursor,
                    f64::from(ZOOM_STEP.powf(scroll_y)),
                    matches!(delta, MouseScrollDelta::PixelDelta(_)),
                );
                *ctx.handled = true;
            }
            WindowEvent::PinchGesture { delta, .. } if *delta != 0.0 => {
                let cursor = self.cursor.unwrap_or_else(|| self.rect.center().to_vec2());
                if self.rect.contains(cursor.to_point()) {
                    self.zoom_at(cursor, 1.0 + *delta, true);
                    *ctx.handled = true;
                }
            }
            WindowEvent::Focused(false) => {
                self.drag_origin = None;
                self.cursor = None;
            }
            WindowEvent::CursorLeft { .. } if self.drag_origin.is_none() => self.cursor = None,
            _ => {}
        }
    }

    fn wants_pointer_capture(&self) -> bool {
        self.drag_origin.is_some()
    }

    fn needs_animation_frame(&self) -> bool {
        self.camera.is_moving(motion::frame_now())
    }

    fn needs_redraw(&self) -> bool {
        tilo_ui_base::widget::redraw_or_children(self.dirty, self)
    }
    fn mark_drawn(&mut self) {
        self.dirty = false;
        tilo_ui_base::widget::Widget::mark_children_drawn(self);
    }

    fn name(&self) -> &'static str {
        "ImageViewer"
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::Role};
        Some(AccessNode::new(Role::Image))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use tilo_ui_controls::testing::dispatch;
    use vello::peniko::{Blob, ImageData as Image};
    use winit::dpi::PhysicalPosition;
    use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};

    fn make_image() -> Image {
        let pixels = vec![255u8; 4 * 16 * 16];
        let blob = Blob::new(Arc::new(pixels));
        tilo_ui::raster::rgba8(blob, 16, 16)
    }

    #[test]
    fn zoom_keeps_the_point_under_the_pointer_and_stops_at_rest() {
        let mut viewer = ImageViewer::new(make_image());
        viewer.rect = Rect::new(100., 10., 420., 250.);
        viewer.motion = Some(Theme::light().with_reduce_motion(false).motion());
        let cursor = Vec2::new(323., 80.);
        let before = viewer.viewport().screen_to_image(16, 16, cursor).unwrap();
        viewer.zoom_at(cursor, 2., false);
        assert!(viewer.needs_animation_frame());
        let (partway, _) = viewer
            .camera
            .sampled_after(tilo_clock::time::Duration::from_millis(32));
        assert!(partway.zoom > 1. && partway.zoom < 2.);
        let frame = ImageViewport {
            rect: viewer.rect,
            zoom: partway.zoom,
            pan: partway.pan,
        };
        let at = frame.screen_to_image(16, 16, cursor).unwrap();
        assert!((before.x - at.x).abs() < 1e-6 && (before.y - at.y).abs() < 1e-6);
        viewer.motion = Some(Theme::light().with_reduce_motion(true).motion());
        viewer.fit_to_viewport();
        assert!(!viewer.needs_animation_frame());
        assert_eq!(viewer.viewport().pan, Vec2::ZERO);
        viewer.mark_drawn();
        dispatch(
            &mut viewer,
            &WindowEvent::CursorMoved {
                device_id: winit::event::DeviceId::dummy(),
                position: PhysicalPosition::new(320., 50.),
            },
        );
        assert!(
            !viewer.needs_redraw(),
            "idle pointer travel leaves the picture alone"
        );
    }

    #[test]
    fn image_viewer_zooms_pans_fits_and_reports_role() {
        fn image_viewer_scroll_up_zooms_in() {
            let mut iv = ImageViewer::new(make_image());
            iv.rect = Rect::new(0.0, 0.0, 100.0, 100.0);

            let dev = winit::event::DeviceId::dummy();

            let mut handled = dispatch(
                &mut iv,
                &WindowEvent::CursorMoved {
                    device_id: dev,
                    position: PhysicalPosition::new(50.0, 50.0),
                },
            );

            handled |= dispatch(
                &mut iv,
                &WindowEvent::MouseWheel {
                    device_id: dev,
                    delta: MouseScrollDelta::LineDelta(0.0, 1.0),
                    phase: winit::event::TouchPhase::Moved,
                },
            );

            assert!(
                iv.zoom() > 1.0,
                "positive scroll y must increase zoom; got {}",
                iv.zoom()
            );
            assert!(handled, "wheel event over the viewer must be claimed");
        }

        fn image_viewer_drag_pans() {
            let mut iv = ImageViewer::new(make_image());
            iv.rect = Rect::new(0.0, 0.0, 200.0, 200.0);

            let dev = winit::event::DeviceId::dummy();

            dispatch(
                &mut iv,
                &WindowEvent::CursorMoved {
                    device_id: dev,
                    position: PhysicalPosition::new(50.0, 50.0),
                },
            );

            dispatch(
                &mut iv,
                &WindowEvent::MouseInput {
                    device_id: dev,
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                },
            );
            assert!(
                iv.drag_origin.is_some(),
                "Pressed inside rect must start a drag"
            );

            dispatch(
                &mut iv,
                &WindowEvent::CursorMoved {
                    device_id: dev,
                    position: PhysicalPosition::new(80.0, 70.0),
                },
            );

            dispatch(
                &mut iv,
                &WindowEvent::MouseInput {
                    device_id: dev,
                    state: ElementState::Released,
                    button: MouseButton::Left,
                },
            );

            assert!(iv.drag_origin.is_none(), "Release must clear drag origin");
            let pan = iv.pan();
            assert_ne!(pan, Vec2::ZERO, "drag must produce a non-zero pan");
            assert!(
                pan.x > 0.0,
                "rightward drag must increase pan.x; got {}",
                pan.x
            );
            assert!(
                pan.y > 0.0,
                "downward drag must increase pan.y; got {}",
                pan.y
            );
        }

        fn image_viewer_fit_resets_zoom_and_pan() {
            let mut iv = ImageViewer::new(make_image());
            iv.set_zoom(2.0);
            iv.set_pan(Vec2::new(10.0, 10.0));
            iv.fit_to_viewport();
            assert_eq!(iv.zoom(), 1.0);
            assert_eq!(iv.pan(), Vec2::ZERO);
        }

        image_viewer_scroll_up_zooms_in();
        image_viewer_drag_pans();
        image_viewer_fit_resets_zoom_and_pan();
    }
}
