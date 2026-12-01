//! Screen capture for trusted tools: screenshots, recorders and the
//! desktop portal's screen and window sharing.
//!
//! Two protocols ask for frames: `zwlr_screencopy_manager_v1` (grim,
//! wf-recorder, older portal backends) and `ext_image_copy_capture_v1` with
//! output and window sources (newer portal backends, which pick windows
//! from `ext_foreign_toplevel_list_v1`). Both become a [`Frame`]: a part of
//! one output (with or without the pointer) or one window, to draw into a
//! client's buffer now or once it changed. Screen contents and window titles
//! are private, so only clients the session trusts see these globals (as
//! with output management).
//!
//! A frame is served after the next [`Compositor::render`](crate::Compositor::render):
//! the backend draws the scene again into the client's buffer (a dma-buf is
//! drawn into directly; shared memory through an offscreen image read
//! back), see [`copy`]. A locked session's outputs show only the lock
//! surface, so output captures do too, and window captures wait. The
//! session's own look at its displays is no copy: it draws them as they are
//! ([`Held::Nothing`]).

#![allow(
    clippy::arithmetic_side_effects,
    reason = "smithay geometry: physical coordinates of outputs and buffers, far from i32 limits"
)]

mod image_copy;
pub mod protect;
mod screencopy;
mod toplevels;

pub use protect::{Held, holds_secrets};

use smithay::backend::allocator::dmabuf::Dmabuf;
use smithay::backend::allocator::{Buffer as _, Format, Fourcc};
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::element::AsRenderElements as _;
use smithay::backend::renderer::element::RenderElement;
use smithay::backend::renderer::element::utils::{
    Relocate, RelocateRenderElement, RescaleRenderElement,
};
use smithay::backend::renderer::{
    Bind, ExportMem, ImportAll, ImportDma, ImportMem, Offscreen, Renderer,
};
use smithay::output::Output;
use smithay::reexports::wayland_server::DisplayHandle;
use smithay::reexports::wayland_server::backend::{ClientId, ObjectId};
use smithay::reexports::wayland_server::protocol::{wl_buffer::WlBuffer, wl_shm};
use smithay::utils::{
    Buffer, Logical, Monotonic, Physical, Point, Rectangle, Scale, Size, Transform,
};

use crate::backend::{BackendError, Screenshot};
use crate::render::{BACKGROUND, OutputRenderElement, output_elements};
use crate::state::State;

/// The shared-memory formats frames are written in: what every capture client reads.
const SHM_FORMATS: [wl_shm::Format; 2] = [wl_shm::Format::Xrgb8888, wl_shm::Format::Argb8888];

/// The dma-buf formats offered, when the backend can draw into dma-bufs.
const DMABUF_CODES: [Fourcc; 2] = [Fourcc::Xrgb8888, Fourcc::Argb8888];

/// Where a frame's answer goes.
pub(crate) enum Reply {
    Screencopy(screencopy::Frame),
    ImageCopy(image_copy::Frame),
}

impl Reply {
    fn alive(&self) -> bool {
        match self {
            Self::Screencopy(frame) => frame.alive(),
            Self::ImageCopy(frame) => frame.alive(),
        }
    }

    fn ready(&self, damage: &[Rectangle<i32, Buffer>], transform: Transform) {
        let time = std::time::Duration::from(smithay::utils::Clock::<Monotonic>::new().now());
        match self {
            Self::Screencopy(frame) => frame.ready(damage, time),
            Self::ImageCopy(frame) => frame.ready(damage, transform, time),
        }
    }

    fn failed(&self, why: Failure) {
        match self {
            Self::Screencopy(frame) => frame.failed(),
            Self::ImageCopy(frame) => frame.failed(why),
        }
    }
}

/// Why a frame was not copied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    /// The buffer no longer fits the output (its mode changed).
    Constraints,
    /// The output is gone.
    Stopped,
    /// The renderer failed.
    Unknown,
}

/// Whose earlier copies a frame's damage is counted from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Watcher {
    /// A screencopy client watching one output (or region of it).
    Client(ClientId, Target),
    /// An image-copy session.
    Session(ObjectId),
}

/// What a frame copies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// A part of an output, by name: the region in its physical pixels as shown (after its
    /// transform); an empty region is the whole output.
    Output {
        name: String,
        region: Rectangle<i32, Physical>,
    },
    /// A window, by its foreign-toplevel identifier.
    Window(String),
    /// The pointer's image, while it is over the target it belongs to (a cursor session's), at that
    /// target's scale.
    Cursor(Box<Target>),
}

impl Target {
    /// A whole output, by name (see [`Target::Output`]: an empty region is the output's whole
    /// frame).
    #[must_use]
    pub fn output(name: impl Into<String>) -> Self {
        Self::Output {
            name: name.into(),
            region: Rectangle::from_size(Size::from((0, 0))),
        }
    }

    /// A window, by its foreign-toplevel identifier.
    #[must_use]
    pub fn window(identifier: impl Into<String>) -> Self {
        Self::Window(identifier.into())
    }
}

/// A target as it is now.
struct View {
    scene: Scene,
    scale: f64,
    transform: Transform,
    /// The size of the buffer it is copied into.
    size: Size<i32, Physical>,
}

enum Scene {
    Output(Output, Rectangle<i32, Physical>),
    /// A window and the top left of its geometry in its own coordinates.
    Window(smithay::desktop::Window, Point<i32, Logical>),
    /// The pointer's image, its hotspot at this point of the buffer; `None` while it is hidden.
    Cursor(Option<Point<i32, Physical>>),
}

/// One requested copy of a part of an output or of a window.
pub struct Frame {
    reply: Reply,
    target: Target,
    buffer: WlBuffer,
    cursor: bool,
    /// Copy only once the target changed since the watcher's last copy.
    wait_for_damage: bool,
    watcher: Watcher,
}

/// The outcome of [`copy`].
pub enum Copied {
    /// Nothing changed since the watcher's last copy: the frame waits.
    Waiting,
    /// The buffer holds the region; these parts of it changed since the watcher's last copy (buffer
    /// coordinates).
    Done(Vec<Rectangle<i32, Buffer>>),
}

/// Why [`copy`] failed.
#[derive(Debug)]
pub enum CaptureError {
    /// The client's buffer does not fit the frame.
    Buffer(String),
    /// The backend or renderer failed.
    Backend(BackendError),
}

impl std::fmt::Display for CaptureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Buffer(why) => write!(f, "capture buffer: {why}"),
            Self::Backend(error) => write!(f, "capture: {error}"),
        }
    }
}

impl From<BackendError> for CaptureError {
    fn from(error: BackendError) -> Self {
        Self::Backend(error)
    }
}

/// What a watcher saw at its last copy.
struct Watch {
    watcher: Watcher,
    size: Size<i32, Physical>,
    scale: f64,
    transform: Transform,
    tracker: OutputDamageTracker,
}

/// The dma-bufs the backend can draw into.
#[derive(Clone, Debug)]
pub(crate) struct DmabufTargets {
    /// The device they are allocated on (`dev_t`).
    pub(crate) device: u64,
    pub(crate) formats: Vec<Format>,
}

/// The dma-buf targets of `formats` capture offers: those of a format frames are drawn in; `None`
/// when there are none.
fn dmabuf_targets(device: u64, formats: impl IntoIterator<Item = Format>) -> Option<DmabufTargets> {
    let formats: Vec<Format> = formats
        .into_iter()
        .filter(|format| DMABUF_CODES.contains(&format.code))
        .collect();
    (!formats.is_empty()).then_some(DmabufTargets { device, formats })
}

/// Capture's state: the globals, frames waiting and what each watcher saw.
pub(crate) struct Capture {
    pending: Vec<Frame>,
    watches: Vec<Watch>,
    dmabuf: Option<DmabufTargets>,
    sessions: Vec<image_copy::Session>,
    cursor_sessions: Vec<smithay::reexports::wayland_protocols::ext::image_copy_capture::v1::server::ext_image_copy_capture_cursor_session_v1::ExtImageCopyCaptureCursorSessionV1>,
    toplevels: toplevels::Toplevels,
    /// The apps whose windows leave as a placeholder.
    pub(crate) protection: protect::Protection,
}

impl Capture {
    pub(crate) fn new(display: &DisplayHandle) -> Self {
        screencopy::create_global(display);
        image_copy::create_globals(display);
        Self {
            pending: Vec::new(),
            watches: Vec::new(),
            dmabuf: None,
            sessions: Vec::new(),
            cursor_sessions: Vec::new(),
            toplevels: toplevels::Toplevels::new(display),
            protection: protect::Protection::default(),
        }
    }

    /// Offer dma-buf targets of `formats` (those the renderer draws into) on `device` , besides
    /// shared memory.
    pub(crate) fn set_dmabuf_targets(
        &mut self,
        device: u64,
        formats: impl IntoIterator<Item = Format>,
    ) {
        self.dmabuf = dmabuf_targets(device, formats);
    }

    /// The window behind a foreign-toplevel identifier.
    pub(crate) fn window(&self, identifier: &str) -> Option<&smithay::desktop::Window> {
        self.toplevels.window(identifier)
    }

    /// The mapped windows an app may capture: their identifiers and what they say.
    pub(crate) fn shareable_windows(&self) -> Vec<(String, crate::policy::WindowInfo)> {
        self.toplevels
            .windows()
            .into_iter()
            .map(|(identifier, info)| (identifier, info.clone()))
            .collect()
    }

    fn queue(&mut self, frame: Frame) {
        self.pending.push(frame);
    }

    /// Frames to try now.
    pub(crate) fn take_pending(&mut self) -> Vec<Frame> {
        std::mem::take(&mut self.pending)
    }

    /// The damage of `elements` since `watcher` 's last copy, in the region's physical pixels; all
    /// of it at a watcher's first copy or when the region's size or the output's scale or transform
    /// changed.
    fn damage_since<E: smithay::backend::renderer::element::Element>(
        &mut self,
        watcher: &Watcher,
        size: Size<i32, Physical>,
        scale: f64,
        transform: Transform,
        elements: &[E],
    ) -> Vec<Rectangle<i32, Physical>> {
        if !self.watches.iter().any(|watch| &watch.watcher == watcher) {
            self.watches.push(Watch {
                watcher: watcher.clone(),
                size,
                scale,
                transform,
                tracker: OutputDamageTracker::new(size, scale, transform),
            });
        }
        let Some(watch) = self
            .watches
            .iter_mut()
            .find(|watch| &watch.watcher == watcher)
        else {
            return Vec::new();
        };
        #[allow(
            clippy::float_cmp,
            reason = "the scale is compared with the one stored from the same output, not computed"
        )]
        let changed = watch.size != size || watch.scale != scale || watch.transform != transform;
        if changed {
            *watch = Watch {
                watcher: watcher.clone(),
                size,
                scale,
                transform,
                tracker: OutputDamageTracker::new(size, scale, transform),
            };
        }
        match watch.tracker.damage_output(1, elements) {
            Ok((Some(damage), _)) => damage.clone(),
            Ok((None, _)) => Vec::new(),
            Err(_) => vec![Rectangle::from_size(
                transform.invert().transform_size(size),
            )],
        }
    }

    /// Forget watchers that are gone: disconnected clients, destroyed sessions.
    fn retain_watchers(&mut self, display: &DisplayHandle) {
        self.watches.retain(|watch| match &watch.watcher {
            Watcher::Client(client, _) => display
                .backend_handle()
                .get_client_data(client.clone())
                .is_ok(),
            Watcher::Session(session) => self
                .sessions
                .iter()
                .any(|live| live.alive() && &live.id() == session),
        });
    }
}

impl State {
    /// Offer capture clients dma-buf targets the renderer can draw into.
    pub(crate) fn enable_dmabuf_capture(
        &mut self,
        device: u64,
        formats: impl IntoIterator<Item = Format>,
    ) {
        self.capture.set_dmabuf_targets(device, formats);
    }

    /// The physical size `output` shows (its mode after its transform).
    fn shown_size(&self, name: &str) -> Option<(Output, Size<i32, Physical>)> {
        let output = self.space.outputs().find(|output| output.name() == name)?;
        let mode = output.current_mode()?;
        let size = output.current_transform().transform_size(mode.size);
        Some((output.clone(), size))
    }

    /// The size of the buffers frames of `target` take; `None` when it is gone.
    fn frame_size(&self, target: &Target) -> Option<Size<i32, Physical>> {
        self.view(target).map(|view| view.size)
    }

    /// What `target` shows now; `None` when it is gone.
    fn view(&self, target: &Target) -> Option<View> {
        match target {
            Target::Output { name, region } => {
                let (output, shown) = self.shown_size(name)?;
                let transform = output.current_transform();
                // An empty region is the whole output: what a share stream of a screen copies.
                let region = if region.size.w <= 0 || region.size.h <= 0 {
                    Rectangle::from_size(shown)
                } else {
                    *region
                };
                Some(View {
                    scale: output.current_scale().fractional_scale(),
                    transform,
                    size: buffer_size(region.size, transform),
                    scene: Scene::Output(output, region),
                })
            }
            Target::Window(identifier) => {
                let window = self.capture.toplevels.window(identifier)?.clone();
                // Drawn at the scale of the output it is on.
                let scale = self
                    .space
                    .outputs_for_element(&window)
                    .first()
                    .map_or(1.0, |output| output.current_scale().fractional_scale());
                let geometry = window.geometry();
                let size = geometry.size.to_physical_precise_round(scale);
                (size.w > 0 && size.h > 0).then_some(View {
                    scale,
                    transform: Transform::Normal,
                    size,
                    scene: Scene::Window(window, geometry.loc),
                })
            }
            Target::Cursor(of) => {
                let scale = self.view(of)?.scale;
                // A hidden pointer is one clear pixel, not the end of the session.
                let (size, hotspot) = match self.cursor_shape(scale) {
                    Some((size, hotspot)) if size.w > 0 && size.h > 0 => (size, Some(hotspot)),
                    _ => (Size::from((1, 1)), None),
                };
                Some(View {
                    scale,
                    transform: Transform::Normal,
                    size,
                    scene: Scene::Cursor(hotspot),
                })
            }
        }
    }

    /// Where the pointer is over `target` , in the physical pixels of its frames; `None` when it is
    /// elsewhere.
    pub(crate) fn pointer_on(&self, target: &Target) -> Option<Point<i32, Physical>> {
        let view = self.view(target)?;
        let at: Point<i32, Physical> = match &view.scene {
            Scene::Output(output, region) => {
                let geometry = self.space.output_geometry(output)?;
                let shown: Point<i32, Physical> =
                    (self.pointer - geometry.loc.to_f64()).to_physical_precise_round(view.scale);
                shown - region.loc
            }
            Scene::Window(window, _) => {
                let geometry = self.space.element_geometry(window)?;
                (self.pointer - geometry.loc.to_f64()).to_physical_precise_round(view.scale)
            }
            Scene::Cursor(_) => return None,
        };
        Rectangle::from_size(view.size).contains(at).then_some(at)
    }
}

impl dyn crate::Backend {
    /// Copy the frames that can be copied now and tell their clients; keep those waiting for
    /// damage.
    pub(crate) fn serve_captures(&mut self, state: &mut State) {
        image_copy::refresh_sessions(state);
        let display = state.display.clone();
        state.capture.retain_watchers(&display);
        for frame in state.capture.take_pending() {
            if !frame.reply.alive() {
                continue;
            }
            let Some(view) = state.view(&frame.target) else {
                frame.reply.failed(Failure::Stopped);
                continue;
            };
            match self.capture(state, &frame) {
                Ok(Copied::Waiting) => state.capture.queue(frame),
                Ok(Copied::Done(damage)) => frame.reply.ready(&damage, view.transform),
                Err(CaptureError::Buffer(why)) => {
                    tracing::debug!(why, target = ?frame.target, "capture buffer refused");
                    frame.reply.failed(Failure::Constraints);
                }
                Err(CaptureError::Backend(error)) => {
                    tracing::warn!(%error, target = ?frame.target, "capture failed");
                    frame.reply.failed(Failure::Unknown);
                }
            }
        }
    }
}

/// The part of an output shown at `region` (logical, relative to the output; all of it when `None`
/// ) in its physical pixels, clipped to the `shown` size; `None` when nothing of it is on the
/// output.
pub(crate) fn region_on_output(
    region: Option<Rectangle<i32, Logical>>,
    scale: f64,
    shown: Size<i32, Physical>,
) -> Option<Rectangle<i32, Physical>> {
    let whole = Rectangle::from_size(shown);
    let region = match region {
        None => whole,
        Some(region) => {
            if region.size.w <= 0 || region.size.h <= 0 {
                return None;
            }
            region.to_f64().to_physical(scale).to_i32_round()
        }
    };
    let clipped = region.intersection(whole)?;
    (clipped.size.w > 0 && clipped.size.h > 0).then_some(clipped)
}

/// The size of the buffer a region of an output with `transform` is copied into (its sides swap for
/// quarter turns).
pub(crate) fn buffer_size(
    region: Size<i32, Physical>,
    transform: Transform,
) -> Size<i32, Physical> {
    transform.invert().transform_size(region)
}

/// Damage in a region's physical pixels as rectangles of its buffer.
fn damage_in_buffer(
    damage: &[Rectangle<i32, Physical>],
    region: Size<i32, Physical>,
    transform: Transform,
) -> Vec<Rectangle<i32, Buffer>> {
    let render = transform.invert();
    damage
        .iter()
        .map(|rect| {
            let rect = render.transform_rect_in(*rect, &region);
            Rectangle::new(
                Point::from((rect.loc.x, rect.loc.y)),
                Size::from((rect.size.w, rect.size.h)),
            )
        })
        .collect()
}

/// A shared-memory buffer's layout, as the client created it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ShmLayout {
    pub(crate) offset: i32,
    pub(crate) width: i32,
    pub(crate) height: i32,
    pub(crate) stride: i32,
    pub(crate) format: wl_shm::Format,
}

impl From<smithay::wayland::shm::BufferData> for ShmLayout {
    fn from(data: smithay::wayland::shm::BufferData) -> Self {
        Self {
            offset: data.offset,
            width: data.width,
            height: data.height,
            stride: data.stride,
            format: data.format,
        }
    }
}

/// Whether a shared-memory buffer can take a frame of `size` from a pool of `pool_len` bytes: an
/// offered format, the frame's size, rows wide enough and all inside the pool.
pub(crate) fn check_shm(
    layout: ShmLayout,
    pool_len: usize,
    size: Size<i32, Physical>,
) -> Result<(), String> {
    if !SHM_FORMATS.contains(&layout.format) {
        return Err(format!("format {:?} is not offered", layout.format));
    }
    if (layout.width, layout.height) != (size.w, size.h) {
        return Err(format!(
            "{}x{} buffer for a {}x{} frame",
            layout.width, layout.height, size.w, size.h
        ));
    }
    let row = usize::try_from(layout.width)
        .ok()
        .and_then(|width| width.checked_mul(4))
        .ok_or("negative width")?;
    let stride = usize::try_from(layout.stride).map_err(|_| "negative stride")?;
    if stride < row {
        return Err(format!("stride {stride} below a row of {row} bytes"));
    }
    let end = usize::try_from(layout.offset)
        .ok()
        .zip(usize::try_from(layout.height).ok())
        .and_then(|(offset, height)| {
            offset.checked_add(
                stride
                    .checked_mul(height.checked_sub(1)?)?
                    .checked_add(row)?,
            )
        })
        .ok_or("buffer extent out of range")?;
    if end > pool_len {
        return Err(format!(
            "buffer ends at {end}, past its pool of {pool_len} bytes"
        ));
    }
    Ok(())
}

/// Whether a dma-buf can take a frame of `size` : an offered format and modifier, the frame's size.
pub(crate) fn check_dmabuf(
    size: (i32, i32),
    format: Format,
    frame: Size<i32, Physical>,
    offered: Option<&DmabufTargets>,
) -> Result<(), String> {
    let offered = offered.ok_or("dma-buf targets are not offered")?;
    if !offered.formats.contains(&format) {
        return Err(format!("dma-buf format {format:?} is not offered"));
    }
    if size != (frame.w, frame.h) {
        return Err(format!(
            "{}x{} dma-buf for a {}x{} frame",
            size.0, size.1, frame.w, frame.h
        ));
    }
    Ok(())
}

/// Write rows of R, G, B, A bytes (`width` pixels each) into a
/// shared-memory buffer laid out as `layout` (XRGB8888 and ARGB8888 are B,
/// G, R, A in memory). `None` when the pixels or the pool are too short.
fn write_pixels(rgba: &[u8], layout: ShmLayout, pool: &mut [u8]) -> Option<()> {
    let width = usize::try_from(layout.width).ok()?;
    let height = usize::try_from(layout.height).ok()?;
    let stride = usize::try_from(layout.stride).ok()?;
    let offset = usize::try_from(layout.offset).ok()?;
    let row = width.checked_mul(4)?;
    for y in 0..height {
        let from = y.checked_mul(row)?;
        let source = rgba.get(from..from.checked_add(row)?)?;
        let start = offset.checked_add(y.checked_mul(stride)?)?;
        let target = pool.get_mut(start..start.checked_add(row)?)?;
        for (pixel, out) in source.chunks_exact(4).zip(target.chunks_exact_mut(4)) {
            if let ([r, g, b, a], [ob, og, or, oa]) = (pixel, out) {
                *ob = *b;
                *og = *g;
                *or = *r;
                *oa = *a;
            }
        }
    }
    Some(())
}

/// Draw what `frame` copies (a region of an output or a window) into its buffer with `renderer` ,
/// through an offscreen image of type `T` for shared memory. Waits (draws nothing) when the frame
/// waits for damage and nothing changed.
pub fn copy<R, T>(
    renderer: &mut R,
    state: &mut State,
    frame: &Frame,
) -> Result<Copied, CaptureError>
where
    R: Renderer + ImportAll + ImportMem + ImportDma + Offscreen<T> + Bind<Dmabuf> + ExportMem,
    R::TextureId: Clone + Send + 'static,
{
    let View {
        scene,
        scale,
        transform,
        size,
    } = state
        .view(&frame.target)
        .ok_or_else(|| BackendError("the captured output or window is gone".into()))?;
    let region = match &scene {
        Scene::Output(_, region) => region.size,
        // A window's frame is its whole buffer.
        Scene::Window(..) | Scene::Cursor(_) => size,
    };
    let Some((elements, clear)) = scene_elements(
        renderer,
        state,
        &scene,
        &frame.target,
        frame.cursor,
        scale,
        Held::Back,
    ) else {
        // A locked session shows no windows: their frames wait for the unlock.
        return Ok(Copied::Waiting);
    };
    let damage = state
        .capture
        .damage_since(&frame.watcher, size, scale, transform, &elements);
    if damage.is_empty() && frame.wait_for_damage {
        return Ok(Copied::Waiting);
    }
    let damage = damage_in_buffer(&damage, region, transform);
    if let Ok(dmabuf) = smithay::wayland::dmabuf::get_dmabuf(&frame.buffer) {
        let dmabuf_size = dmabuf.size();
        check_dmabuf(
            (dmabuf_size.w, dmabuf_size.h),
            dmabuf.format(),
            size,
            state.capture.dmabuf.as_ref(),
        )
        .map_err(CaptureError::Buffer)?;
        let mut dmabuf = dmabuf.clone();
        let mut target = renderer
            .bind(&mut dmabuf)
            .map_err(|error| crate::backend::failed("bind capture dma-buf", error))?;
        draw(
            renderer,
            &mut target,
            size,
            scale,
            transform,
            &elements,
            clear,
        )?;
        return Ok(Copied::Done(damage));
    }
    let rgba = render_to_memory::<R, T, _>(renderer, size, scale, transform, &elements, clear)?;
    smithay::wayland::shm::with_buffer_contents_mut(&frame.buffer, |pointer, len, data| {
        let layout = ShmLayout::from(data);
        check_shm(layout, len, size)?;
        // SAFETY: smithay maps the client's pool for `len` bytes and keeps
        // it mapped for this call; the client may write it concurrently,
        // which can tear the image it reads but not touch our memory.
        let pool = unsafe { std::slice::from_raw_parts_mut(pointer, len) };
        write_pixels(&rgba, layout, pool).ok_or_else(|| "pixels out of range".to_owned())
    })
    .map_err(|error| CaptureError::Buffer(format!("{error:?}")))?
    .map_err(CaptureError::Buffer)?;
    Ok(Copied::Done(damage))
}

/// Draw `elements` over `clear` into a bound target of `size` .
fn draw<R, E>(
    renderer: &mut R,
    target: &mut R::Framebuffer<'_>,
    size: Size<i32, Physical>,
    scale: f64,
    transform: Transform,
    elements: &[E],
    clear: [f32; 4],
) -> Result<(), CaptureError>
where
    R: Renderer,
    E: RenderElement<R>,
{
    let mut tracker = OutputDamageTracker::new(size, scale, transform);
    let drawn = tracker
        .render_output(renderer, target, 0, elements, clear)
        .map_err(|error| crate::backend::failed("render capture", error))?;
    // The client reads the buffer as soon as it is told: the GPU has to be done with it.
    drawn
        .sync
        .wait()
        .map_err(|error| crate::backend::failed("wait for capture", error))?;
    Ok(())
}

/// A scene's drawable elements and the colour cleared behind them.
type SceneElements<R> = (Vec<RelocateRenderElement<OutputRenderElement<R>>>, [f32; 4]);

/// Whether `window` is one a capture may not show (see [`protect`]), and so one a picture of it may
/// not show either.
pub(crate) fn protected(state: &State, window: &smithay::desktop::Window) -> bool {
    crate::state::describe(state, window)
        .is_some_and(|info| state.capture.protection.covers(info.app_id.as_deref()))
}

/// A flat placeholder of `size` at `at` , in physical pixels, drawn at `opacity` : what a protected
/// window leaves behind in a capture and in a picture of it.
pub(crate) fn placeholder<R>(
    at: Point<i32, Physical>,
    size: Size<i32, Physical>,
    opacity: f32,
) -> OutputRenderElement<R>
where
    R: ImportAll + ImportMem,
{
    use smithay::backend::renderer::Color32F;
    use smithay::backend::renderer::element::Kind;
    use smithay::backend::renderer::element::solid::{SolidColorBuffer, SolidColorRenderElement};
    let [red, green, blue, alpha] = protect::PLACEHOLDER;
    let buffer = SolidColorBuffer::new(
        Size::<i32, Logical>::from((size.w, size.h)),
        Color32F::new(red, green, blue, alpha),
    );
    OutputRenderElement::Dim(SolidColorRenderElement::from_buffer(
        &buffer,
        at,
        Scale::from(1.0),
        opacity,
        Kind::Unspecified,
    ))
}

/// The placeholders of what `output` shows a capture may not see, where it stands on it, in
/// physical pixels: the windows of an app the session keeps private (one that closed included,
/// while the desktop still animates it away), and the layers of a surface that shows a
/// secret (see [`protect`] and [`ShellSurface::withholds_captures`](tilo_session_surface::surface::ShellSurface::withholds_captures)), and the lock
/// screen while it is up. A capture draws them over the scene and under the pointer: a protected
/// window or surface hides, one that merely passes behind it is covered along with it, which shows
/// nothing it would not show anyway. A copy that is the session's own look ([`Held::Nothing`])
/// covers nothing.
fn placeholders<R>(
    state: &State,
    output: &Output,
    scale: f64,
    held: Held,
) -> Vec<OutputRenderElement<R>>
where
    R: ImportAll + ImportMem,
{
    if held == Held::Nothing {
        return Vec::new();
    }
    let Some(geometry) = state.space.output_geometry(output) else {
        return Vec::new();
    };
    let mut placeholders: Vec<OutputRenderElement<R>> = state
        .space
        .elements_for_output(output)
        .filter(|window| protected(state, window))
        .filter_map(|window| {
            let at = (state.space.element_location(window)? - geometry.loc).to_f64();
            let size = window.geometry().size.to_physical_precise_round(scale);
            (size.w > 0 && size.h > 0)
                .then(|| placeholder::<R>(at.to_physical_precise_round(scale), size, 1.0))
        })
        .collect();
    // The lock screen asks for the password the whole time it is up: a
    // capture of a locked display is the placeholder over the whole of it,
    // while the person's own display keeps showing their lock screen.
    if state.lock_shows(output) || state.lock_view_shows() {
        let size = geometry.size.to_physical_precise_round(scale);
        placeholders.push(placeholder::<R>(Point::default(), size, 1.0));
    }
    for surface in state
        .surfaces
        .iter()
        .filter(|surface| surface.withholds_captures())
    {
        for layer in surface.layers() {
            // Where the layer's pose draws it.
            let (x, y, width, height) = layer.pose.rect((
                f64::from(layer.location.0),
                f64::from(layer.location.1),
                f64::from(layer.size.0),
                f64::from(layer.size.1),
            ));
            let at = Point::<f64, Logical>::from((x, y)) - geometry.loc.to_f64();
            let size = Size::<f64, Logical>::from((width, height)).to_physical_precise_round(scale);
            if size.w > 0 && size.h > 0 {
                placeholders.push(placeholder::<R>(
                    at.to_physical_precise_round(scale),
                    size,
                    1.0,
                ));
            }
        }
    }
    // A window that closed still stands on the shell while the desktop animates it away, drawn from
    // the last frame it drew: a protected one is covered until the desktop lets it go.
    for closing in &state.closing {
        if !state
            .capture
            .protection
            .covers(closing.info.app_id.as_deref())
        {
            continue;
        }
        let effect = state
            .effects
            .get(&closing.info.id)
            .copied()
            .unwrap_or_default();
        if effect.opacity <= 0.0 || effect.scale <= 0.0 {
            continue;
        }
        // Where its effect draws it: moved, and scaled about its centre.
        let size = closing.rect.size.to_f64();
        let at =
            (closing.rect.loc - geometry.loc).to_f64() + Point::<f64, Logical>::from(effect.offset);
        let centre = at + Point::<f64, Logical>::from((size.w / 2.0, size.h / 2.0));
        let drawn = (size.w * effect.scale, size.h * effect.scale);
        let rect = Rectangle::<f64, Logical>::new(
            centre - Point::<f64, Logical>::from((drawn.0 / 2.0, drawn.1 / 2.0)),
            drawn.into(),
        )
        .to_physical(scale)
        .to_i32_round();
        if rect.size.w > 0 && rect.size.h > 0 {
            placeholders.push(placeholder::<R>(
                rect.loc,
                rect.size,
                effect.opacity.min(1.0),
            ));
        }
    }
    placeholders
}

/// What `scene` shows, drawn with `renderer` : its elements and what is cleared behind them, with
/// what `held` covers. `None` while the session is locked, when no window is shown.
fn scene_elements<R>(
    renderer: &mut R,
    state: &State,
    scene: &Scene,
    target: &Target,
    cursor: bool,
    scale: f64,
    held: Held,
) -> Option<SceneElements<R>>
where
    R: Renderer + ImportAll + ImportMem + ImportDma + Bind<Dmabuf>,
    R::TextureId: Clone + Send + 'static,
{
    let (elements, offset, clear) = match scene {
        Scene::Output(output, region) => {
            let mut elements = if cursor {
                state.cursor_elements(renderer, output)
            } else {
                Vec::new()
            };
            elements.extend(placeholders(state, output, scale, held));
            elements.extend(output_elements(renderer, state, output));
            let offset = Point::<i32, Physical>::from((-region.loc.x, -region.loc.y));
            (elements, offset, BACKGROUND)
        }
        // A locked session shows no window: there is nothing for a window's frame to copy, whoever
        // asks.
        Scene::Window(..) if state.locked() => return None,
        Scene::Window(window, _) if held == Held::Back && protected(state, window) => {
            let size = window.geometry().size.to_physical_precise_round(scale);
            (
                vec![placeholder(Point::default(), size, 1.0)],
                Point::default(),
                protect::PLACEHOLDER,
            )
        }
        Scene::Window(window, origin) => {
            let mut elements = match state.pointer_on(target) {
                Some(at) if cursor => state.cursor_elements_at(renderer, at, scale),
                _ => Vec::new(),
            };
            elements.extend(
                window.render_elements::<OutputRenderElement<R>>(
                    renderer,
                    Point::<i32, Logical>::from((-origin.x, -origin.y))
                        .to_physical_precise_round(scale),
                    Scale::from(scale),
                    1.0,
                ),
            );
            // Around and behind a window is nothing: clear, for formats with alpha.
            (elements, Point::default(), [0.0; 4])
        }
        Scene::Cursor(hotspot) => {
            let elements = match hotspot {
                Some(hotspot) => state.cursor_elements_at(renderer, *hotspot, scale),
                None => Vec::new(),
            };
            (elements, Point::default(), [0.0; 4])
        }
    };
    Some((
        elements
            .into_iter()
            .map(|element| RelocateRenderElement::from_element(element, offset, Relocate::Relative))
            .collect(),
        clear,
    ))
}

/// What `target` shows now, drawn with `renderer` into an offscreen image and read back as rows of
/// R, G, B, A, with what `held` covers: what a share stream pushes, or the session's own look at a
/// display.
pub(crate) fn read_back<R, T>(
    renderer: &mut R,
    state: &State,
    target: &Target,
    held: Held,
) -> Result<Screenshot, CaptureError>
where
    R: Renderer + ImportAll + ImportMem + ImportDma + Offscreen<T> + Bind<Dmabuf> + ExportMem,
    R::TextureId: Clone + Send + 'static,
{
    let View {
        scene,
        scale,
        transform,
        size,
    } = state
        .view(target)
        .ok_or_else(|| BackendError("the captured output or window is gone".into()))?;
    let (elements, clear) = scene_elements(renderer, state, &scene, target, false, scale, held)
        .ok_or_else(|| BackendError("the session is locked".into()))?;
    let rgba = render_to_memory::<R, T, _>(renderer, size, scale, transform, &elements, clear)?;
    Ok(Screenshot {
        width: u32::try_from(size.w).map_err(|error| BackendError(format!("width: {error}")))?,
        height: u32::try_from(size.h).map_err(|error| BackendError(format!("height: {error}")))?,
        rgba,
    })
}

/// What `target` shows now, drawn to fit `max` — at most `max` 's width and height, never larger
/// than the target itself — and read back as rows of R, G, B, A: one frame of the stream a wireless
/// display is sent. The whole target is drawn smaller, so a video of the desktop costs what its
/// profile asks for rather than what the display shows.
pub(crate) fn read_back_scaled<R, T>(
    renderer: &mut R,
    state: &State,
    target: &Target,
    max: (u32, u32),
) -> Result<Screenshot, CaptureError>
where
    R: Renderer + ImportAll + ImportMem + ImportDma + Offscreen<T> + Bind<Dmabuf> + ExportMem,
    R::TextureId: Clone + Send + 'static,
{
    let View {
        scene,
        scale,
        transform,
        size,
    } = state
        .view(target)
        .ok_or_else(|| BackendError("the captured output or window is gone".into()))?;
    let Some((small, factor)) = scaled_size(size, max) else {
        return Err(BackendError("the captured output or window is empty".into()).into());
    };
    let (elements, clear) =
        scene_elements(renderer, state, &scene, target, false, scale, Held::Back)
            .ok_or_else(|| BackendError("the session is locked".into()))?;
    // Every element is drawn into the smaller frame instead of the target's own: a scene scaled by
    // one factor is what a stream at that size shows.
    let scaled: Vec<_> = elements
        .into_iter()
        .map(|element| RescaleRenderElement::from_element(element, Point::default(), factor))
        .collect();
    let rgba = render_to_memory::<R, T, _>(renderer, small, scale, transform, &scaled, clear)?;
    Ok(Screenshot {
        width: u32::try_from(small.w).map_err(|error| BackendError(format!("width: {error}")))?,
        height: u32::try_from(small.h).map_err(|error| BackendError(format!("height: {error}")))?,
        rgba,
    })
}

/// `source` as a frame that fits `max` — scaled down by one factor, never up — and that factor.
/// Each side is even and at least two pixels, which is the smallest an encoder takes.
fn scaled_size(source: Size<i32, Physical>, max: (u32, u32)) -> Option<(Size<i32, Physical>, f64)> {
    let (width, height) = (u32::try_from(source.w).ok()?, u32::try_from(source.h).ok()?);
    if width == 0 || height == 0 {
        return None;
    }
    let factor = (f64::from(max.0) / f64::from(width))
        .min(f64::from(max.1) / f64::from(height))
        .min(1.0);
    let frame = Size::<i32, Physical>::from((
        even(f64::from(width) * factor),
        even(f64::from(height) * factor),
    ));
    // A tiny target keeps its shape: what fits is what the factor gave.
    let factor = if frame.w == source.w && frame.h == source.h {
        1.0
    } else {
        factor
    };
    Some((frame, factor))
}

/// `value` rounded down to an even whole number of pixels, floored at two.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is clamped to the range of an i32 before the cast"
)]
fn even(value: f64) -> i32 {
    ((value.floor().clamp(0.0, f64::from(i32::MAX)) as i32).max(2)) & !1
}

/// Draw `elements` into an offscreen image of `size` and read it back as rows of R, G, B, A.
pub(crate) fn render_to_memory<R, T, E>(
    renderer: &mut R,
    size: Size<i32, Physical>,
    scale: f64,
    transform: Transform,
    elements: &[E],
    clear: [f32; 4],
) -> Result<Vec<u8>, CaptureError>
where
    R: Renderer + Offscreen<T> + ExportMem,
    E: RenderElement<R>,
{
    let buffer_size = Size::<i32, Buffer>::from((size.w, size.h));
    let mut image: T = renderer
        .create_buffer(Fourcc::Abgr8888, buffer_size)
        .map_err(|error| crate::backend::failed("capture image", error))?;
    let mut target = renderer
        .bind(&mut image)
        .map_err(|error| crate::backend::failed("bind capture image", error))?;
    draw(
        renderer,
        &mut target,
        size,
        scale,
        transform,
        elements,
        clear,
    )?;
    // ABGR8888 is R, G, B, A in memory.
    let mapping = renderer
        .copy_framebuffer(&target, Rectangle::from_size(buffer_size), Fourcc::Abgr8888)
        .map_err(|error| crate::backend::failed("read capture back", error))?;
    let bytes = renderer
        .map_texture(&mapping)
        .map_err(|error| crate::backend::failed("map capture", error))?;
    Ok(bytes.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    tilo_test_env::scenario! {
        /// The geometry and buffers of a screen capture.
        fn a_capture_copies_into_a_buffer_that_fits_its_frame;

        phase a_streamed_frame_fits_what_was_asked_for;
        // A frame drawn for a stream fits the size asked for, keeps the desktop's shape and has the
        // even sides an encoder takes.
        {
            let (frame, factor) = scaled_size(Size::from((1920, 1080)), (1280, 720)).expect("a frame");
            assert_eq!((frame.w, frame.h), (1280, 720));
            assert!(
                (factor - 2.0 / 3.0).abs() < 1e-9,
                "the scene is scaled by one factor"
            );

            // The shorter side decides, so nothing is cut off.
            let (frame, _) = scaled_size(Size::from((1920, 1080)), (1280, 500)).expect("a frame");
            assert_eq!((frame.w, frame.h), (888, 500));

            let (frame, _) = scaled_size(Size::from((1365, 768)), (1280, 720)).expect("a frame");
            assert_eq!((frame.w % 2, frame.h % 2), (0, 0));
            assert!(frame.w <= 1280 && frame.h <= 720);

            // A screen smaller than the stream is sent as it is, not stretched.
            let (frame, factor) = scaled_size(Size::from((1920, 1080)), (3840, 2160)).expect("a frame");
            assert_eq!((frame.w, frame.h, factor), (1920, 1080, 1.0));

            assert!(scaled_size(Size::from((0, 1080)), (1280, 720)).is_none());
        }

        phase a_whole_output_is_its_shown_size_and_regions_are_scaled_and_clipped;
        {
            let shown = Size::from((1920, 1080));
            assert_eq!(
                region_on_output(None, 1.0, shown),
                Some(Rectangle::from_size(shown))
            );
            let region = Rectangle::new((100, 50).into(), (200, 100).into());
            assert_eq!(
                region_on_output(Some(region), 2.0, shown),
                Some(Rectangle::new((200, 100).into(), (400, 200).into()))
            );
            let hanging = Rectangle::new((900, 500).into(), (200, 100).into());
            assert_eq!(
                region_on_output(Some(hanging), 2.0, shown),
                Some(Rectangle::new((1800, 1000).into(), (120, 80).into()))
            );
            let outside = Rectangle::new((2000, 0).into(), (10, 10).into());
            assert_eq!(region_on_output(Some(outside), 1.0, shown), None);
            let empty = Rectangle::new((0, 0).into(), (0, 10).into());
            assert_eq!(region_on_output(Some(empty), 1.0, shown), None);
        }

        phase rotated_outputs_copy_into_buffers_of_their_panel_orientation;
        {
            let region = Size::from((1080, 1920));
            assert_eq!(buffer_size(region, Transform::Normal), region);
            assert_eq!(
                buffer_size(region, Transform::_90),
                Size::from((1920, 1080))
            );
            let damage = [Rectangle::new((0, 0).into(), (10, 20).into())];
            let normal = damage_in_buffer(&damage, region, Transform::Normal);
            assert_eq!(normal, vec![Rectangle::new((0, 0).into(), (10, 20).into())]);
            let turned = damage_in_buffer(&damage, region, Transform::_90);
            assert_eq!(
                turned.first().map(|rect| rect.size),
                Some(Size::from((20, 10)))
            );
        }

        phase shm_buffers_must_fit_the_frame;
        {
            let size = Size::from((4, 2));
            assert_eq!(check_shm(layout(4, 2, 16), 32, size), Ok(()));
            // Padded rows, the last one need not be padded.
            assert_eq!(check_shm(layout(4, 2, 20), 36, size), Ok(()));
            assert!(
                check_shm(layout(4, 2, 12), 64, size).is_err(),
                "rows too narrow"
            );
            assert!(check_shm(layout(5, 2, 20), 64, size).is_err(), "wrong size");
            assert!(
                check_shm(layout(4, 2, 16), 31, size).is_err(),
                "past the pool"
            );
            let mut odd = layout(4, 2, 16);
            odd.format = wl_shm::Format::Rgb565;
            assert!(check_shm(odd, 64, size).is_err(), "format not offered");
            let mut shifted = layout(4, 2, 16);
            shifted.offset = 8;
            assert!(
                check_shm(shifted, 32, size).is_err(),
                "offset past the pool"
            );
            assert_eq!(check_shm(shifted, 40, size), Ok(()));
        }

        phase dmabufs_must_be_offered_and_fit_the_frame;
        {
            let format = Format {
                code: Fourcc::Xrgb8888,
                modifier: smithay::backend::allocator::Modifier::Linear,
            };
            let targets = DmabufTargets {
                device: 1,
                formats: vec![format],
            };
            let size = Size::from((8, 8));
            assert_eq!(check_dmabuf((8, 8), format, size, Some(&targets)), Ok(()));
            assert!(check_dmabuf((8, 8), format, size, None).is_err());
            assert!(check_dmabuf((8, 9), format, size, Some(&targets)).is_err());
            let other = Format {
                code: Fourcc::Abgr8888,
                ..format
            };
            assert!(check_dmabuf((8, 8), other, size, Some(&targets)).is_err());
        }

        phase pixels_land_as_bgra_rows_at_the_buffers_stride;
        {
            let rgba = [1, 2, 3, 4, 5, 6, 7, 8];
            let mut pool = [0_u8; 2 + 6 + 4];
            let shm = ShmLayout {
                offset: 2,
                width: 1,
                height: 2,
                stride: 6,
                format: wl_shm::Format::Argb8888,
            };
            assert_eq!(write_pixels(&rgba, shm, &mut pool), Some(()));
            assert_eq!(pool, [0, 0, 3, 2, 1, 4, 0, 0, 7, 6, 5, 8]);
            assert_eq!(write_pixels(&rgba, shm, &mut [0_u8; 8]), None);
        }

        phase only_drawable_formats_are_offered_as_dmabuf_targets;
        {
            let linear = smithay::backend::allocator::Modifier::Linear;
            let targets = dmabuf_targets(
                7,
                [
                    Format {
                        code: Fourcc::Nv12,
                        modifier: linear,
                    },
                    Format {
                        code: Fourcc::Xrgb8888,
                        modifier: linear,
                    },
                ],
            );
            let targets = targets.expect("a drawable format");
            assert_eq!(targets.device, 7);
            assert_eq!(targets.formats.len(), 1);
            assert!(dmabuf_targets(7, []).is_none());
        }
    }

    fn layout(width: i32, height: i32, stride: i32) -> ShmLayout {
        ShmLayout {
            offset: 0,
            width,
            height,
            stride,
            format: wl_shm::Format::Xrgb8888,
        }
    }
}
