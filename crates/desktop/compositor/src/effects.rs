//! Windows drawn other than where they stand: animated, faded, pictured,
//! and framed the way the desktop draws windows.
//!
//! The desktop animates foreign windows (opening, closing, moving between
//! strips and workspaces, coming into the overview) by telling the
//! compositor each frame how to draw each one ([`WindowEffect`]: an
//! offset, a scale about the window's centre and an opacity); the curves
//! and clocks are the toolkit's, in the session, not the compositor's.
//! A surface that shows other clients' windows (the overview's
//! thumbnails, a switcher card) names them and the rects they rest at
//! ([`WindowPicture`], from [`ShellSurface::window_pictures`](tilo_session_surface::surface::ShellSurface::window_pictures)); the
//! compositor draws each window's live buffer there, scaled to fit, in
//! front of that surface's layers — and a window a capture may not show
//! ([`crate::capture::protect`]) as the same placeholder a capture draws of
//! it, since a picture stands on the shell every capture and share sees too.
//! Neither changes where input lands: a window takes the pointer where it
//! stands.
//!
//! Every window is also framed ([`crate::WindowFrame`]): its corners are
//! cut to the desktop's rounding, and the shadow and hairline that lift it
//! off the ground are drawn behind it. Both follow the effect, so a window
//! that is moved, scaled or faded keeps its corners and its shadow with it,
//! and a window pictured small is framed small.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "smithay geometry: logical and physical coordinates of outputs and windows, far from i32 limits"
)]

use smithay::backend::renderer::element::AsRenderElements as _;
use smithay::backend::renderer::element::memory::MemoryRenderBufferRenderElement;
use smithay::backend::renderer::element::surface::WaylandSurfaceRenderElement;
use smithay::backend::renderer::element::texture::TextureRenderElement;
use smithay::backend::renderer::element::utils::{CropRenderElement, RescaleRenderElement};
use smithay::backend::renderer::element::{Element, Id, Kind, RenderElement, UnderlyingStorage};
use smithay::backend::renderer::utils::{CommitCounter, DamageSet, OpaqueRegions};
use smithay::backend::renderer::{ImportAll, ImportMem, Renderer};
use smithay::desktop::Window;
use smithay::utils::{Buffer, Logical, Physical, Point, Rectangle, Scale, Size};

use crate::render::OutputRenderElement;
use crate::window_frame::{self, Flush, FrameImages, WindowFrame};
use tilo_session_surface::surface::WindowPicture;

/// How one window is drawn this frame instead of as it stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowEffect {
    /// Moved by this much, logical pixels.
    pub offset: (f64, f64),
    /// Scaled by this much about the window's centre (1: as it is).
    pub scale: f64,
    /// Its opacity, 0 (invisible) to 1.
    pub opacity: f32,
}

impl Default for WindowEffect {
    fn default() -> Self {
        Self {
            offset: (0.0, 0.0),
            scale: 1.0,
            opacity: 1.0,
        }
    }
}

/// How the desktop frames windows, and the shadows and edges drawn so far.
#[derive(Clone, Copy)]
pub(crate) struct Framing<'a> {
    /// What every window of this drawing gets.
    pub(crate) frame: WindowFrame,
    /// Physical tile bounds and the display edges they touch, for live clients only.
    pub(crate) tile: Option<(Rectangle<i32, Physical>, Flush)>,
    /// The frames drawn so far, by window size and output scale.
    pub(crate) images: &'a FrameImages,
    /// The frames the windows last drew, kept for their close.
    pub(crate) snapshots: &'a crate::snapshot::Snapshots,
    /// The HDR planes of the windows that carry one.
    pub(crate) hdr: &'a crate::hdr::HdrSurfaces,
    /// The compositor's state: what a window's id is.
    pub(crate) state: &'a crate::state::State,
}

impl Framing<'_> {
    /// A strip is square where it reaches the display. Match the whole
    /// client to the logical display, never to a damage or occlusion clip.
    pub(crate) fn fit_tile(
        &mut self,
        tile: Rectangle<i32, Logical>,
        shown: Rectangle<i32, Physical>,
    ) {
        if self.frame.radius <= 0.0 || self.frame.edge.is_some() || self.frame.shadow.is_some() {
            return;
        }
        let space = &self.state.space;
        let Some(display) = space
            .outputs()
            .filter_map(|out| space.output_geometry(out))
            .find(|rect| rect.contains_rect(tile))
        else {
            return;
        };
        let flush = Flush {
            left: tile.loc.x == display.loc.x,
            right: tile.loc.x + tile.size.w == display.loc.x + display.size.w,
        };
        if flush.left || flush.right {
            self.tile = Some((shown, flush));
        }
    }
}

/// What a window's effect draws: its live surfaces, or the last frame it drew, kept so it can be
/// animated away after it closed.
#[derive(Clone, Copy)]
pub(crate) enum Content<'a> {
    /// A window as it stands.
    Window(&'a Window),
    /// A closed window's last frame.
    Snapshot(&'a crate::snapshot::Snapshot),
}

impl Content<'_> {
    /// Its logical size.
    fn size(self) -> Size<i32, Logical> {
        match self {
            Self::Window(window) => window.geometry().size,
            Self::Snapshot(snapshot) => snapshot.size(),
        }
    }

    /// The top left of its content, logical, from its own geometry's.
    fn origin(self) -> Point<i32, Logical> {
        match self {
            Self::Window(window) => window.geometry().loc,
            Self::Snapshot(_) => Point::from((0, 0)),
        }
    }
}

smithay::backend::renderer::element::render_elements! {
    /// One drawn piece of a window moved, scaled and clipped, its corners cut to the desktop's
    /// rounding: a surface as usual, or the rendition of a surface that carries an HDR signal.
    pub TransformedElement<R> where R: ImportAll + ImportMem;
    /// A client surface.
    Surface=RoundedElement<RescaleRenderElement<WaylandSurfaceRenderElement<R>>>,
    /// An HDR surface's rendition.
    Hdr=RoundedElement<RescaleRenderElement<MemoryRenderBufferRenderElement<R>>>,
    /// The picture of a window the session draws itself, drawn on the CPU.
    Drawn=RoundedElement<MemoryRenderBufferRenderElement<R>>,
    /// The picture of a window the session draws itself, drawn on the GPU.
    DrawnGpu=RoundedElement<TextureRenderElement<R::TextureId>>,
}

/// A closed window's last frame, drawn where the window stood.
pub type SnapshotElement<T> = RoundedElement<RescaleRenderElement<TextureRenderElement<T>>>;

/// A window's shadow and edge, drawn where the window is drawn.
pub type FrameElement<R> =
    CropRenderElement<RescaleRenderElement<MemoryRenderBufferRenderElement<R>>>;

/// An element with its corners cut to a rounded rect.
/// The cut is made where the element is drawn ([`RenderElement::draw`]), by drawing its rows: the
/// corner strips in as many rows as the arc is deep and the rest once. Every renderer draws a
/// texture into a rows worth of a destination the same way, so this needs nothing of the GPU and
/// nothing of the CPU renderer's shape handling.
///
/// `clip` is what it may cover: the corners it cuts are the element's own, wherever the clip leaves
/// them, and the buffer is cropped to the clip rather than squeezed into it — a window the shell's
/// card takes a bite out of keeps its corners and its scale.
#[derive(Debug)]
pub struct RoundedElement<E> {
    element: E,
    flush: Flush,
    /// The corner radius, physical pixels.
    radius: f64,
    /// What it may cover, physical.
    clip: Rectangle<i32, Physical>,
    /// The element's own geometry where it stands, physical: the rect its corners belong to,
    /// however much of it the clip leaves.
    whole: Rectangle<i32, Physical>,
    /// The part of the buffer `whole` shows, where it stands.
    whole_src: Rectangle<f64, Buffer>,
    /// The part of the buffer `whole` ∩ `clip` draws.
    src: Rectangle<f64, Buffer>,
}

impl<E: Element> RoundedElement<E> {
    /// `element`, drawn with corners rounded by `radius` (physical pixels),
    /// covering no more than `clip`, on an output at `scale`.
    pub fn new(element: E, radius: f64, clip: Rectangle<i32, Physical>, scale: Scale<f64>) -> Self {
        let whole = element.geometry(scale);
        let whole_src = element.src();
        let src = cropped_source(whole_src, whole, whole.intersection(clip));
        Self {
            element,
            flush: Flush::default(),
            radius,
            clip,
            whole,
            whole_src,
            src,
        }
    }

    // A popup or smaller subsurface keeps its own shape.
    fn in_tile(mut self, framing: &Framing<'_>) -> Self {
        if let Some((bounds, flush)) = framing.tile
            && self.whole == bounds
        {
            if flush.left && flush.right {
                self.radius = 0.0;
            } else {
                self.flush = flush;
            }
        }
        self
    }

    /// The rect `whole` stands in as this draw shows it, and the radius its corners are cut by
    /// there.
    ///
    /// `src` is the part of the buffer drawn into `dst`, so where the rest of the buffer would land
    /// follows from the two: a window drawn magnified, moved or scaled by the desktop keeps its
    /// corners on its own rect, and its rounding grows with it, instead of the corners being cut
    /// where the element happened to be built.
    fn whole_as_drawn(
        &self,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
    ) -> (Rectangle<i32, Physical>, f64) {
        let ratio = |drawn: f64, of: f64| if of > 0.0 { drawn / of } else { 1.0 };
        // How much of the output a buffer pixel covers in this draw, and when built.
        let (across, down) = (
            ratio(f64::from(dst.size.w), src.size.w),
            ratio(f64::from(dst.size.h), src.size.h),
        );
        let built_across = ratio(f64::from(self.whole.size.w), self.whole_src.size.w);
        let whole = Rectangle::<f64, Physical>::new(
            Point::from((
                f64::from(dst.loc.x) + (self.whole_src.loc.x - src.loc.x) * across,
                f64::from(dst.loc.y) + (self.whole_src.loc.y - src.loc.y) * down,
            )),
            Size::from((self.whole_src.size.w * across, self.whole_src.size.h * down)),
        )
        .to_i32_round();
        // The rounding is as many pixels of the output as it was built as.
        (whole, self.radius * across / built_across)
    }

    /// The element inside.
    #[must_use]
    pub fn inner(&self) -> &E {
        &self.element
    }
}

/// `src`, the part of the buffer `whole` shows, cropped to what `visible` shows of `whole`: what a
/// destination cut out of it draws.
fn cropped_source(
    src: Rectangle<f64, Buffer>,
    whole: Rectangle<i32, Physical>,
    visible: Option<Rectangle<i32, Physical>>,
) -> Rectangle<f64, Buffer> {
    let Some(visible) = visible.filter(|visible| *visible != whole) else {
        return src;
    };
    let across = |length: i32, whole: i32, of: f64| {
        if whole > 0 {
            of * f64::from(length) / f64::from(whole)
        } else {
            0.0
        }
    };
    let (off_x, off_y) = (visible.loc.x - whole.loc.x, visible.loc.y - whole.loc.y);
    Rectangle::<f64, Buffer>::new(
        src.loc
            + Point::from((
                across(off_x, whole.size.w, src.size.w),
                across(off_y, whole.size.h, src.size.h),
            )),
        Size::from((
            across(visible.size.w, whole.size.w, src.size.w),
            across(visible.size.h, whole.size.h, src.size.h),
        )),
    )
}

impl<E: Element> Element for RoundedElement<E> {
    fn id(&self) -> &Id {
        self.element.id()
    }

    fn current_commit(&self) -> CommitCounter {
        self.element.current_commit()
    }

    fn transform(&self) -> smithay::utils::Transform {
        self.element.transform()
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        self.src
    }

    fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.element
            .geometry(scale)
            .intersection(self.clip)
            .unwrap_or_default()
    }

    fn damage_since(
        &self,
        scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        self.element.damage_since(scale, commit)
    }

    fn opaque_regions(&self, _scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        // The corners let what is behind them show.
        OpaqueRegions::default()
    }

    fn alpha(&self) -> f32 {
        self.element.alpha()
    }

    fn kind(&self) -> Kind {
        self.element.kind()
    }
}

fn clip_regions_to_row(
    dst_loc: Point<i32, Physical>,
    row: Rectangle<i32, Physical>,
    regions: &[Rectangle<i32, Physical>],
    out: &mut Vec<Rectangle<i32, Physical>>,
) {
    out.clear();
    for &rect in regions {
        let absolute = Rectangle::new(rect.loc + dst_loc, rect.size);
        if let Some(part) = absolute.intersection(row) {
            out.push(Rectangle::new(part.loc - row.loc, part.size));
        }
    }
}

impl<R, E> RenderElement<R> for RoundedElement<E>
where
    R: Renderer,
    E: RenderElement<R>,
{
    fn draw(
        &self,
        frame: &mut R::Frame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
    ) -> Result<(), R::Error> {
        // The rows cut the corners of the rect the element stands in, whatever the clip leaves of
        // it: a window a card takes a bite out of keeps the corners it has, and one drawn larger
        // keeps them at the size it is drawn.
        if self.radius <= 0.0 {
            return self.element.draw(frame, src, dst, damage, opaque_regions);
        }
        let (whole, radius) = self.whole_as_drawn(src, dst);
        let bands = window_frame::bands(whole, radius, self.flush);
        if bands.len() <= 1 {
            return self.element.draw(frame, src, dst, damage, opaque_regions);
        }
        if damage.is_empty() {
            return Ok(());
        }
        let mut damage_buf = Vec::with_capacity(damage.len());
        let mut opaque_buf = Vec::with_capacity(opaque_regions.len());
        for row in bands {
            let Some(row) = row.intersection(dst) else {
                continue;
            };
            clip_regions_to_row(dst.loc, row, damage, &mut damage_buf);
            if damage_buf.is_empty() {
                continue;
            }
            clip_regions_to_row(dst.loc, row, opaque_regions, &mut opaque_buf);
            // The row's share of the source, so the buffer is drawn as one.
            let across = |length: i32, whole: i32, of: f64| {
                if whole > 0 {
                    of * f64::from(length) / f64::from(whole)
                } else {
                    0.0
                }
            };
            let left = across(row.loc.x - dst.loc.x, dst.size.w, src.size.w);
            let top = across(row.loc.y - dst.loc.y, dst.size.h, src.size.h);
            let width = across(row.size.w, dst.size.w, src.size.w);
            let height = across(row.size.h, dst.size.h, src.size.h);
            let row_src = Rectangle::<f64, Buffer>::new(
                src.loc + Point::from((left, top)),
                Size::from((width, height)),
            );
            self.element
                .draw(frame, row_src, row, &damage_buf, &opaque_buf)?;
        }
        Ok(())
    }

    fn underlying_storage(&self, _renderer: &mut R) -> Option<UnderlyingStorage<'_>> {
        None
    }
}

/// How a window's content is placed on an output.
struct Placement {
    /// Its geometry's top left, output-local logical.
    at: Point<f64, Logical>,
    /// What it is scaled about, physical.
    pivot: Point<i32, Physical>,
    /// By how much, about `pivot` .
    scale: f64,
    /// Its opacity, 0 to 1.
    opacity: f32,
    /// What it may cover, physical.
    clip: Rectangle<i32, Physical>,
    /// Its corner radius before the effect, logical.
    radius: f64,
}

/// `window` as `placement` draws it: its surfaces, with a surface that carries an HDR signal drawn
/// as its rendition and given to the output as a layer of its own.
fn draw_window<R>(
    renderer: &mut R,
    framing: Framing<'_>,
    window: &Window,
    origin: Point<i32, Physical>,
    output_scale: f64,
    placement: &Placement,
    radius: f64,
) -> Vec<OutputRenderElement<R>>
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    let id = crate::state::window_id(framing.state, window);
    let elements = match crate::hdr::pieces(
        renderer,
        framing.state,
        window,
        origin,
        output_scale,
        placement.opacity,
    ) {
        None => window
            .render_elements::<WaylandSurfaceRenderElement<R>>(
                renderer,
                origin,
                Scale::from(output_scale),
                placement.opacity,
            )
            .into_iter()
            .map(|element| {
                let scaled =
                    RescaleRenderElement::from_element(element, placement.pivot, placement.scale);
                OutputRenderElement::Transformed(TransformedElement::Surface(
                    RoundedElement::new(scaled, radius, placement.clip, Scale::from(output_scale))
                        .in_tile(&framing),
                ))
            })
            .collect(),
        Some(pieces) => pieces
            .into_iter()
            .map(|piece| {
                let scaled = match piece {
                    crate::hdr::Piece::Surface(element) => TransformedElement::Surface(
                        RoundedElement::new(
                            RescaleRenderElement::from_element(
                                element,
                                placement.pivot,
                                placement.scale,
                            ),
                            radius,
                            placement.clip,
                            Scale::from(output_scale),
                        )
                        .in_tile(&framing),
                    ),
                    crate::hdr::Piece::Rendered(element) => TransformedElement::Hdr(
                        RoundedElement::new(
                            RescaleRenderElement::from_element(
                                element,
                                placement.pivot,
                                placement.scale,
                            ),
                            radius,
                            placement.clip,
                            Scale::from(output_scale),
                        )
                        .in_tile(&framing),
                    ),
                };
                OutputRenderElement::Transformed(scaled)
            })
            .collect(),
    };
    // What the window drew is kept while it stands, so its close has a frame to animate even once
    // its surface is gone: its texture, or, for a window drawn as its HDR rendition, that
    // rendition.
    if let Some(id) = id {
        framing
            .snapshots
            .record_shown(id, framing.hdr, renderer, window);
    }
    elements
}

/// `content` and its frame placed as `placement` says on an output of `output_scale` , front first.
fn placed<R>(
    renderer: &mut R,
    framing: Framing<'_>,
    content: Content<'_>,
    output_scale: f64,
    placement: &Placement,
) -> Vec<OutputRenderElement<R>>
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    let size = content.size();
    // A window placed across a pixel or two is a line of its colour, not a picture: what a renderer
    // can fit of a whole buffer there is nothing to sample. The view that placed it draws it again
    // once it gives it room.
    let placed_pixels = size.to_f64() * (placement.scale * output_scale);
    if placed_pixels.w < 2.0 || placed_pixels.h < 2.0 {
        return Vec::new();
    }
    let origin = (placement.at - content.origin().to_f64()).to_physical_precise_round(output_scale);
    let unscaled = Rectangle::<i32, Physical>::new(
        placement.at.to_physical_precise_round(output_scale),
        size.to_physical_precise_round(output_scale),
    );
    let radius = placement.radius * placement.scale * output_scale;
    let mut elements: Vec<OutputRenderElement<R>> = match content {
        Content::Window(window) => draw_window(
            renderer,
            framing,
            window,
            origin,
            output_scale,
            placement,
            radius,
        ),
        Content::Snapshot(snapshot) => {
            match snapshot.element(renderer, unscaled.loc.to_f64(), placement.opacity) {
                Some(element) => {
                    let scaled = RescaleRenderElement::from_element(
                        element,
                        placement.pivot,
                        placement.scale,
                    );
                    vec![OutputRenderElement::Snapshot(RoundedElement::new(
                        scaled,
                        radius,
                        placement.clip,
                        Scale::from(output_scale),
                    ))]
                }
                // A window that showed an HDR rendition animates that.
                None => snapshot
                    .rendition(renderer, unscaled.loc.to_f64(), placement.opacity)
                    .map(|element| {
                        let scaled = RescaleRenderElement::from_element(
                            element,
                            placement.pivot,
                            placement.scale,
                        );
                        OutputRenderElement::Transformed(TransformedElement::Hdr(
                            RoundedElement::new(
                                scaled,
                                radius,
                                placement.clip,
                                Scale::from(output_scale),
                            ),
                        ))
                    })
                    .into_iter()
                    .collect(),
            }
        }
    };
    // The shadow and the edge sit under the window, so they come after it.
    let unscaled_size = size.to_f64();
    elements.extend(frame_element(
        renderer,
        framing.images,
        &framing.frame,
        (unscaled_size.w, unscaled_size.h),
        unscaled.loc.to_f64(),
        output_scale,
        placement,
    ));
    elements
}

/// The shadow and edge `frame` draws round a window or card of `size` (logical) whose top left is
/// at `at` (physical) on an output of `output_scale` , moved, scaled, faded and clipped as
/// `placement` says.
fn frame_element<R>(
    renderer: &mut R,
    images: &FrameImages,
    frame: &WindowFrame,
    size: (f64, f64),
    at: Point<f64, Physical>,
    output_scale: f64,
    placement: &Placement,
) -> Option<OutputRenderElement<R>>
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    let image = images.image(frame, size, output_scale)?;
    let logical = Size::<i32, Logical>::from((
        window_frame::pixels(image.size.0 / output_scale),
        window_frame::pixels(image.size.1 / output_scale),
    ));
    let element = MemoryRenderBufferRenderElement::from_buffer(
        renderer,
        at + Point::<f64, Physical>::from(image.origin),
        &image.buffer,
        Some(placement.opacity),
        None,
        Some(logical),
        Kind::Unspecified,
    )
    .inspect_err(|error| tracing::warn!(?error, "window frame: buffer not imported"))
    .ok()?;
    let scaled = RescaleRenderElement::from_element(element, placement.pivot, placement.scale);
    CropRenderElement::from_element(scaled, output_scale, placement.clip)
        .map(OutputRenderElement::Frame)
}

#[allow(
    clippy::many_single_char_names,
    reason = "a card's width and height stand as w and h through the arithmetic of its bounds"
)]
pub(crate) fn frame_bounds(
    card: Rectangle<f64, Logical>,
    frame: &WindowFrame,
    output_scale: f64,
) -> Option<Rectangle<i32, Physical>> {
    let shadow = frame.shadow.filter(|s| s.rgba[3] > 0);
    let edge = frame.edge.filter(|e| e.rgba[3] > 0 && e.width > 0.0);
    let (wide, tall) = (card.size.w * output_scale, card.size.h * output_scale);
    let ok = [
        card.loc.x,
        card.loc.y,
        card.size.w,
        card.size.h,
        output_scale,
    ]
    .into_iter()
    .all(f64::is_finite);
    if (shadow.is_none() && edge.is_none())
        || !ok
        || card.size.w <= 0.0
        || card.size.h <= 0.0
        || output_scale <= 0.0
        || wide < 0.5
        || tall < 0.5
    {
        return None;
    }
    let offset = shadow.map_or(0.0, |s| s.offset_y * output_scale);
    let sigma = shadow.map_or(0.0, |s| s.blur.max(0.0) * output_scale / 2.0);
    let reach = (2.5 * sigma)
        .max(edge.map_or(0.0, |e| e.width.max(0.0) * output_scale))
        .ceil()
        + 2.0;
    let slack = output_scale.ceil().max(1.0);
    let at: Point<i32, Physical> = card.loc.to_physical_precise_round(output_scale);
    let px = window_frame::pixels;
    let (left, top, right, bottom) = (
        px(reach + 1.0),
        px(reach + (-offset).max(0.0) + 1.0),
        px(reach + slack + 1.0),
        px(reach + offset.max(0.0) + slack + 1.0),
    );
    Some(Rectangle::new(
        Point::from((at.x.saturating_sub(left), at.y.saturating_sub(top))),
        Size::from((px(wide) + left + right, px(tall) + top + bottom)),
    ))
}

pub(crate) fn lift_bounds(
    card: Rectangle<f64, Logical>,
    shadows: &[WindowFrame],
    output_scale: f64,
) -> Option<Rectangle<i32, Physical>> {
    shadows
        .iter()
        .filter_map(|f| frame_bounds(card, f, output_scale))
        .reduce(Rectangle::merge)
}

/// The shadows a floating window's card (`card` , output-local logical) casts, each a frame round
/// it, clipped to `clip` : what they darken of a window behind it.
pub(crate) fn lift<R>(
    renderer: &mut R,
    images: &FrameImages,
    (card, shadows): (Rectangle<f64, Logical>, &[WindowFrame]),
    output_scale: f64,
    clip: Rectangle<i32, Physical>,
) -> Vec<OutputRenderElement<R>>
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    let at = card.loc.to_physical_precise_round(output_scale);
    let placement = Placement {
        at: card.loc,
        pivot: at,
        scale: 1.0,
        opacity: 1.0,
        clip,
        radius: 0.0,
    };
    // Bottom first, as they are listed, so the last is in front.
    shadows
        .iter()
        .rev()
        .filter(|frame| {
            frame_bounds(card, frame, output_scale).is_some_and(|bounds| bounds.overlaps(clip))
        })
        .filter_map(|frame| {
            frame_element(
                renderer,
                images,
                frame,
                (card.size.w, card.size.h),
                at.to_f64(),
                output_scale,
                &placement,
            )
        })
        .collect()
}

/// `content`, at `location` (its geometry's top left, output-local
/// logical) drawn with `effect` on an output of `output` (physical size,
/// scale).
pub(crate) fn with_effect<R>(
    renderer: &mut R,
    framing: Framing<'_>,
    content: Content<'_>,
    location: Point<f64, Logical>,
    effect: &WindowEffect,
    output: (Rectangle<i32, Physical>, f64),
) -> Vec<OutputRenderElement<R>>
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    let (bounds, output_scale) = output;
    if effect.opacity <= 0.0 || effect.scale <= 0.0 {
        return Vec::new();
    }
    let size = content.size().to_f64();
    let at = location + Point::from(effect.offset);
    let centre = at + Point::from((size.w / 2.0, size.h / 2.0));
    placed(
        renderer,
        framing,
        content,
        output_scale,
        &Placement {
            at,
            pivot: centre.to_physical_precise_round(output_scale),
            scale: effect.scale,
            opacity: effect.opacity.min(1.0),
            clip: bounds,
            radius: framing.frame.radius,
        },
    )
}

/// The scale and top left (logical) that fit a window of `size` into `rect` , centred, its aspect
/// kept; `None` for an empty window or rect.
pub(crate) fn fit(
    size: (f64, f64),
    rect: (f64, f64, f64, f64),
) -> Option<(f64, Point<f64, Logical>)> {
    let (x, y, width, height) = rect;
    if size.0 <= 0.0 || size.1 <= 0.0 || width <= 0.0 || height <= 0.0 {
        return None;
    }
    let scale = (width / size.0).min(height / size.1);
    let left = x + (width - size.0 * scale) / 2.0;
    let top = y + (height - size.1 * scale) / 2.0;
    Some((scale, Point::from((left, top))))
}

/// `window` pictured as `picture` says, on an output whose top left in the logical layout is
/// `output_origin` ; a `withheld` window as the placeholder a capture of it shows, carrying nothing
/// of it.
pub(crate) fn pictured<R>(
    renderer: &mut R,
    framing: Framing<'_>,
    window: &Window,
    picture: &WindowPicture,
    withheld: bool,
    output_origin: Point<f64, Logical>,
    output: (Rectangle<i32, Physical>, f64),
) -> Vec<OutputRenderElement<R>>
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Clone + Send + 'static,
{
    let (bounds, output_scale) = output;
    let size = window.geometry().size.to_f64();
    let Some((scale, top_left)) = fit((size.w, size.h), picture.rect) else {
        return Vec::new();
    };
    if picture.opacity <= 0.0 {
        return Vec::new();
    }
    let at = top_left - output_origin;
    let clip = picture.clip.map_or(Some(bounds), |(x, y, width, height)| {
        let logical = Rectangle::<f64, Logical>::new(
            Point::from((x, y)) - output_origin,
            (width, height).into(),
        );
        logical
            .to_physical(output_scale)
            .to_i32_round()
            .intersection(bounds)
    });
    let Some(clip) = clip else {
        return Vec::new();
    };
    if withheld {
        // What the window holds is not shown here either: the picture is the placeholder its
        // captures are, in the rect it fits.
        let rect = Rectangle::<f64, Logical>::new(at, (size.w * scale, size.h * scale).into())
            .to_physical(output_scale)
            .to_i32_round();
        return rect
            .intersection(clip)
            .map(|rect| {
                vec![crate::capture::placeholder(
                    rect.loc,
                    rect.size,
                    picture.opacity.min(1.0),
                )]
            })
            .unwrap_or_default();
    }
    // Drawn at its own size with its top left on the picture's, then scaled about that corner. The
    // shadow is scaled with it, so a thumbnail carries the window's own lift.
    placed(
        renderer,
        framing,
        Content::Window(window),
        output_scale,
        &Placement {
            at,
            pivot: at.to_physical_precise_round(output_scale),
            scale,
            opacity: picture.opacity.min(1.0),
            clip,
            radius: framing.frame.radius,
        },
    )
}

/// The picture of a window the session draws itself: `frame`, the window's pixels at `size`
/// (logical) or larger, scaled to fit `picture`'s rect as a client's buffer would be, its corners
/// cut by `radius` (logical, at the window's own size), on an output whose top left in the
/// logical layout is `output_origin`. Nothing while the frame holds no pixels yet.
pub(crate) fn drawn<R>(
    renderer: &mut R,
    uploads: &crate::uploads::Uploads,
    (frame, size): (&tilo_session_surface::surface::SurfaceFrame, (f64, f64)),
    picture: &WindowPicture,
    radius: f64,
    output_origin: Point<f64, Logical>,
    output: (Rectangle<i32, Physical>, f64),
) -> Option<OutputRenderElement<R>>
where
    R: Renderer + ImportAll + ImportMem + smithay::backend::renderer::ImportDma,
    R::TextureId: Clone + Send + 'static,
{
    let (bounds, output_scale) = output;
    if picture.opacity <= 0.0 {
        return None;
    }
    let (scale, top_left) = fit(size, picture.rect)?;
    let clip = match picture.clip {
        None => bounds,
        Some((x, y, width, height)) => Rectangle::<f64, Logical>::new(
            Point::from((x, y)) - output_origin,
            (width, height).into(),
        )
        .to_physical(output_scale)
        .to_i32_round()
        .intersection(bounds)?,
    };
    let placed = Rectangle::<f64, Logical>::new(
        top_left - output_origin,
        (size.0 * scale, size.1 * scale).into(),
    );
    let at = placed.loc.to_physical(output_scale);
    let drawn = placed.size.to_i32_round::<i32>();
    if drawn.w < 1 || drawn.h < 1 {
        return None;
    }
    let (width, height) = frame.size();
    let element = uploads
        .element(
            renderer,
            frame,
            crate::uploads::Placed {
                at,
                src: Some(Rectangle::new(
                    Point::from((0.0, 0.0)),
                    Size::from((f64::from(width), f64::from(height))),
                )),
                size: Some(drawn),
                alpha: (picture.opacity < 1.0).then_some(picture.opacity),
            },
        )
        .inspect_err(|error| tracing::warn!(?error, "window picture: frame not imported"))
        .ok()??;
    let radius = radius * scale * output_scale;
    let scale = Scale::from(output_scale);
    match element {
        OutputRenderElement::Memory(element) => Some(OutputRenderElement::Transformed(
            TransformedElement::Drawn(RoundedElement::new(element, radius, clip, scale)),
        )),
        OutputRenderElement::Hosted(element) => Some(OutputRenderElement::Transformed(
            TransformedElement::DrawnGpu(RoundedElement::new(element, radius, clip, scale)),
        )),
        other => Some(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window_frame::{Edge, Shadow};

    #[test]
    fn a_window_fits_its_picture_centred_with_its_aspect_kept() {
        let (scale, at) = fit((400.0, 200.0), (10.0, 20.0, 100.0, 100.0)).unwrap();
        assert!((scale - 0.25).abs() < 1e-9);
        assert_eq!((at.x, at.y), (10.0, 45.0));
        let (scale, at) = fit((100.0, 400.0), (0.0, 0.0, 100.0, 100.0)).unwrap();
        assert!((scale - 0.25).abs() < 1e-9);
        assert_eq!((at.x, at.y), (37.5, 0.0));
        assert!(fit((0.0, 10.0), (0.0, 0.0, 10.0, 10.0)).is_none());
        assert!(fit((10.0, 10.0), (0.0, 0.0, 0.0, 10.0)).is_none());
    }

    #[test]
    fn clip_regions_and_frame_bounds() {
        let r = |x, y, w, h| Rectangle::new(Point::from((x, y)), Size::from((w, h)));
        let regions = [r(0, 0, 50, 20), r(40, 15, 60, 30)];
        let mut scratch = Vec::with_capacity(regions.len());
        let ptr = scratch.as_ptr();
        clip_regions_to_row(
            Point::from((100, 200)),
            r(100, 215, 100, 5),
            &regions,
            &mut scratch,
        );
        assert_eq!((scratch.len(), scratch.as_ptr()), (2, ptr));
        let images = FrameImages::default();
        let card =
            Rectangle::<f64, Logical>::new(Point::from((120.5, 80.25)), Size::from((200.0, 100.0)));
        let custom = WindowFrame {
            radius: 0.0,
            shadow: Some(Shadow {
                offset_y: 8.0,
                blur: 24.0,
                rgba: [0, 0, 0, 128],
            }),
            edge: Some(Edge {
                width: 2.0,
                rgba: [255, 255, 255, 90],
            }),
        };
        let frames = [WindowFrame::default(), custom];
        for scale in [1.0, 1.5, 2.0] {
            let at: Point<i32, Physical> = card.loc.to_physical_precise_round(scale);
            for f in &frames {
                let bounds = frame_bounds(card, f, scale).unwrap();
                let img = images.image(f, (card.size.w, card.size.h), scale).unwrap();
                let px = window_frame::pixels;
                let log =
                    Size::<i32, Logical>::from((px(img.size.0 / scale), px(img.size.1 / scale)));
                let actual = Rectangle::new(
                    (at.to_f64() + Point::<f64, Physical>::from(img.origin)).to_i32_round(),
                    log.to_physical_precise_round(scale),
                );
                assert!(bounds.contains_rect(actual));
            }
        }
        assert!(frame_bounds(card, &WindowFrame::square(), 1.0).is_none());
        let f0 = frame_bounds(card, &frames[0], 1.0).unwrap();
        assert!(lift_bounds(card, &frames, 1.0).unwrap().contains_rect(f0));
    }
}
