//! What a window looks like on the desktop: rounded corners, the soft
//! shadow it lifts off the ground with and the hairline along its edge.
//!
//! A client buffer is square, so the shape around it is the compositor's.
//! Two pieces make it, both of them plain data the session sets
//! ([`crate::Compositor::set_window_frame`]):
//!
//! - The shadow and the edge are one image, drawn on the CPU once per
//!   window size: a rounded rect blurred with a Gaussian and a stroke just
//!   outside its outline, premultiplied and antialiased. It never changes
//!   while the window keeps its size, so it costs one upload and is then an
//!   ordinary buffer in front of the window's own.
//! - The corners are where the window's buffer is not drawn at all
//!   ([`bands`]): the rows of the corner strips, each cut to the arc. The
//!   rows are computed in the output's pixels after the window's effect is
//!   applied, so a window that is moved, scaled or faded by its effect keeps
//!   its corners — and a window pictured small gets few, small rows.
//!
//! All of it is measured in logical pixels and scaled by the output, as the
//! design language's tokens are: [`WindowFrame::default`] is the dark
//! theme's window tile (radius 14, a 28 % black shadow 2 below it blurred by
//! 16, a 1 px white hairline at 14 %), which is what the shell drew around
//! every app.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "smithay geometry: logical and physical coordinates of outputs and windows, far from i32 limits"
)]

use std::cell::RefCell;
use std::collections::HashMap;

use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::memory::MemoryRenderBuffer;
use smithay::utils::{Physical, Rectangle, Transform};
pub use tilo_session_surface::surface::{Edge, Shadow, WindowFrame};

/// The shadow reaches this many standard deviations before it is cut, where the toolkit's blur
/// stops painting it too.
const REACH: f64 = 2.5;

/// The most rows a corner is cut into, however large it is drawn: past this the rows grow rather
/// than multiply, so a huge scaled window stays a few dozen elements.
const MOST_ROWS: i32 = 32;

/// One window's shadow and edge, drawn once and drawn again every frame.
pub(crate) struct FrameImage {
    pub(crate) buffer: MemoryRenderBuffer,
    /// Where its top left sits relative to the window's, physical pixels.
    pub(crate) origin: (f64, f64),
    /// Its size, physical pixels.
    pub(crate) size: (f64, f64),
}

/// The frame images drawn so far, by what they were drawn from.
#[derive(Default)]
pub(crate) struct FrameImages {
    images: RefCell<Images>,
}

/// The images, and how many bytes of window frame they hold.
#[derive(Default)]
struct Images {
    by_signature: HashMap<Signature, (std::rc::Rc<FrameImage>, usize, u64)>,
    bytes: usize,
    tick: u64,
}

/// The most memory a desktop's window frames may hold on to: a handful of window sizes, and a start
/// over when a session keeps resizing.
const BUDGET: usize = 64 * 1024 * 1024;

/// What a frame image was drawn from: the same numbers always give the same image.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Signature {
    /// Window size and corner radius in 1/64 pixels.
    size: (u32, u32),
    radius: u32,
    shadow: Option<(u32, u32, [u8; 4])>,
    edge: Option<(u32, [u8; 4])>,
}

/// `value` in 1/64 pixels, never negative.
fn sixtyfourths(value: f64) -> u32 {
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a length on a screen, clamped positive and quantized to 1/64 px"
    )]
    let quantized = (value.max(0.0) * 64.0).round() as u32;
    quantized
}

impl FrameImages {
    /// The shadow and edge of a window `size` (logical) with `frame` , on an output of `scale` ;
    /// `None` when the frame draws nothing.
    pub(crate) fn image(
        &self,
        frame: &WindowFrame,
        size: (f64, f64),
        scale: f64,
    ) -> Option<std::rc::Rc<FrameImage>> {
        // A frame that draws nothing around the window (the shell paints the card whole) has no
        // image at all: only its corners are drawn, from `bands` .
        let shadow = frame.shadow.filter(|shadow| shadow.rgba[3] > 0);
        let edge = frame
            .edge
            .filter(|edge| edge.rgba[3] > 0 && edge.width > 0.0);
        if frame.is_square()
            || (shadow.is_none() && edge.is_none())
            || size.0 <= 0.0
            || size.1 <= 0.0
            || scale <= 0.0
        {
            return None;
        }
        // The image is drawn in the output's pixels: the signature says so.
        let signature = Signature {
            size: (sixtyfourths(size.0 * scale), sixtyfourths(size.1 * scale)),
            radius: sixtyfourths(frame.radius * scale),
            shadow: shadow.map(|shadow| {
                (
                    sixtyfourths(shadow.offset_y * scale),
                    sixtyfourths(shadow.blur * scale),
                    shadow.rgba,
                )
            }),
            edge: edge.map(|edge| (sixtyfourths(edge.width * scale), edge.rgba)),
        };
        {
            let mut images = self.images.borrow_mut();
            let tick = images.tick.wrapping_add(1);
            if let Some(entry) = images.by_signature.get_mut(&signature) {
                entry.2 = tick;
                let hit = std::rc::Rc::clone(&entry.0);
                images.tick = tick;
                return Some(hit);
            }
        }
        let raster = Raster::of(&signature)?;
        let bytes = raster.rgba.len();
        let image = std::rc::Rc::new(FrameImage {
            // RGBA bytes are ABGR8888 in DRM's little-endian naming.
            buffer: MemoryRenderBuffer::from_slice(
                &raster.rgba,
                Fourcc::Abgr8888,
                (i32_from(raster.texels.0), i32_from(raster.texels.1)),
                1,
                Transform::Normal,
                None,
            ),
            origin: raster.origin,
            size: raster.size,
        });
        let mut images = self.images.borrow_mut();
        while images.bytes.saturating_add(bytes) > BUDGET {
            let Some(&oldest) = images
                .by_signature
                .iter()
                .min_by_key(|(_, entry)| entry.2)
                .map(|(key, _)| key)
            else {
                break;
            };
            if let Some((_, removed_bytes, _)) = images.by_signature.remove(&oldest) {
                images.bytes = images.bytes.saturating_sub(removed_bytes);
            }
        }
        if bytes <= BUDGET {
            images.tick = images.tick.wrapping_add(1);
            let used = images.tick;
            images.bytes = images.bytes.saturating_add(bytes);
            images
                .by_signature
                .insert(signature, (std::rc::Rc::clone(&image), bytes, used));
        }
        Some(image)
    }
}

/// The premultiplied pixels of a frame, before they are a buffer.
struct Raster {
    rgba: Vec<u8>,
    texels: (u32, u32),
    /// Where its top left sits relative to the window's, physical pixels.
    origin: (f64, f64),
    /// Its size, physical pixels.
    size: (f64, f64),
}

impl Raster {
    /// Paint the shadow and edge a [`Signature`] describes.
    #[allow(
        clippy::too_many_lines,
        clippy::similar_names,
        reason = "one paint pass over a card's texels: its skip edges are the same arithmetic on x and y"
    )]
    fn of(signature: &Signature) -> Option<Self> {
        let to_px = |quantized: u32| f64::from(quantized) / 64.0;
        let width = to_px(signature.size.0);
        let height = to_px(signature.size.1);
        if width < 1.0 || height < 1.0 {
            return None;
        }
        let radius = to_px(signature.radius).clamp(0.0, width.min(height) / 2.0);
        let shadow = signature
            .shadow
            .map(|(offset, blur, rgba)| (to_px(offset), to_px(blur) / 2.0, rgba));
        let edge = signature.edge.map(|(width, rgba)| (to_px(width), rgba));
        let offset = shadow.map_or(0.0, |(offset, _, _)| offset);
        let sigma = shadow.map_or(0.0, |(_, sigma, _)| sigma);
        let stroke = edge.map_or(0.0, |(width, _)| width);
        let reach = (REACH * sigma).max(stroke).ceil() + 1.0;
        let left = reach;
        let top = reach + (-offset).max(0.0);
        let right = reach;
        let bottom = reach + offset.max(0.0);
        let texels = (
            u32_from(width + left + right),
            u32_from(height + top + bottom),
        );
        if texels.0 == 0 || texels.1 == 0 {
            return None;
        }
        let mut rgba = vec![0_u8; texels.0 as usize * texels.1 as usize * 4];
        let shadow_colour =
            shadow.map(|(_, _, rgba)| rgba.map(|channel| f64::from(channel) / 255.0));
        let edge_colour = edge.map(|(_, rgba)| rgba.map(|channel| f64::from(channel) / 255.0));
        // The Gaussian's spread: a deviation of `sigma` over a half-turn.
        let spread = sigma * std::f64::consts::SQRT_2;
        let inset = radius + 1.5;
        let interior_left = u32_from((left + inset).ceil()).min(texels.0);
        let interior_right = u32_from((left + width - inset).floor()).min(texels.0);
        let interior_top = u32_from((top + inset).ceil()).min(texels.1);
        let interior_bottom = u32_from((top + height - inset).floor()).min(texels.1);
        for row in 0..texels.1 {
            let skip_interior =
                row >= interior_top && row < interior_bottom && interior_left < interior_right;
            let mut next_col = 0_u32;
            while next_col < texels.0 {
                if skip_interior && next_col == interior_left {
                    next_col = interior_right;
                    continue;
                }
                let column = next_col;
                next_col += 1;
                let x = f64::from(column) + 0.5 - left;
                let y = f64::from(row) + 0.5 - top;
                // Behind the window is the shadow's silhouette, offset down and
                // blurred as the toolkit blurs it, so a card the shell lifts casts
                // the same shadow on a window as on the shell; the edge follows the
                // window's own. Never inside it: the window's own buffer is drawn
                // there.
                let inside = distance(x, y, width, height, radius);
                let shadow_alpha = match (shadow_colour, shadow) {
                    (Some(colour), Some(_)) if inside > -1.0 => {
                        let below = distance(x, y - offset, width, height, radius);
                        let covered = if spread > 0.0 {
                            0.5 * erfc(below / spread)
                        } else if below <= 0.0 {
                            1.0
                        } else {
                            0.0
                        };
                        covered * colour[3]
                    }
                    _ => 0.0,
                };
                let edge_alpha = match (edge_colour, edge) {
                    (Some(colour), Some((thickness, _))) => {
                        // The stroke lies outside the outline, never over the window's own pixels:
                        // the band from the outline out to `thickness` , as much of a pixel as it
                        // covers.
                        let covered =
                            (inside + 0.5).min(thickness).max(0.0) - (inside - 0.5).max(0.0);
                        covered.clamp(0.0, 1.0) * colour[3]
                    }
                    _ => 0.0,
                };
                if shadow_alpha <= 0.0 && edge_alpha <= 0.0 {
                    continue;
                }
                let at = ((row * texels.0 + column) * 4) as usize;
                if let Some(pixel) = rgba.get_mut(at..at + 4) {
                    paint(
                        pixel,
                        (shadow_colour, shadow_alpha),
                        (edge_colour, edge_alpha),
                    );
                }
            }
        }
        Some(Self {
            rgba,
            texels,
            // Physical pixels: the callers scale them for their own output.
            origin: (-left, -top),
            size: (f64::from(texels.0), f64::from(texels.1)),
        })
    }
}

/// Write into `pixel` the edge over the shadow, both over nothing, premultiplied: each a colour
/// and how much of the pixel it covers.
fn paint(pixel: &mut [u8], shadow: (Option<[f64; 4]>, f64), edge: (Option<[f64; 4]>, f64)) {
    let (shadow_colour, shadow_alpha) = shadow;
    let (edge_colour, edge_alpha) = edge;
    let mut out = [0.0_f64; 3];
    if let Some(colour) = shadow_colour {
        for (channel, value) in out.iter_mut().zip(colour) {
            *channel = value * shadow_alpha;
        }
    }
    if let Some(colour) = edge_colour {
        for (channel, value) in out.iter_mut().zip(colour) {
            *channel = value * edge_alpha + *channel * (1.0 - edge_alpha);
        }
    }
    let alpha = edge_alpha + shadow_alpha * (1.0 - edge_alpha);
    for (slot, value) in pixel.iter_mut().zip(out) {
        *slot = u8_from(value.clamp(0.0, 1.0) * 255.0);
    }
    if let Some(slot) = pixel.get_mut(3) {
        *slot = u8_from(alpha.clamp(0.0, 1.0) * 255.0);
    }
}

/// `value` rounded, saturated to `u32` .
fn u32_from(value: f64) -> u32 {
    if !value.is_finite() {
        return 0;
    }
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a pixel count on a screen, clamped positive"
    )]
    let rounded = value.round().clamp(0.0, f64::from(u32::MAX)) as u32;
    rounded
}

/// `value` rounded, saturated to `i32` .
fn i32_from(value: u32) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
}

/// `value` rounded to whole pixels, saturated.
pub(crate) fn pixels(value: f64) -> i32 {
    i32_from(u32_from(value))
}

/// `value` rounded, saturated to `u8` .
fn u8_from(value: f64) -> u8 {
    if !value.is_finite() {
        return 0;
    }
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a colour channel, clamped to 0..=255 just here"
    )]
    let rounded = value.round().clamp(0.0, 255.0) as u8;
    rounded
}

/// How far `(x, y)` is from the outside of a rounded rect of `width` by `height` whose top left is
/// the origin: negative inside, positive outside.
fn distance(x: f64, y: f64, width: f64, height: f64, radius: f64) -> f64 {
    let dx = (x - width / 2.0).abs() - (width / 2.0 - radius);
    let dy = (y - height / 2.0).abs() - (height / 2.0 - radius);
    let outside = dx.max(0.0).hypot(dy.max(0.0));
    outside + dx.max(dy).min(0.0) - radius
}

/// The complementary error function, to 1e-7 (Abramowitz and Stegun 7.1.26): the coverage of a
/// Gaussian blur past a distance.
fn erfc(x: f64) -> f64 {
    let z = x.abs();
    let t = 1.0 / (1.0 + 0.5 * z);
    let poly = t
        * (-z * z - 1.265_512_23
            + t * (1.000_023_68
                + t * (0.374_091_96
                    + t * (0.096_784_18
                        + t * (-0.186_288_06
                            + t * (0.278_868_07
                                + t * (-1.135_203_98
                                    + t * (1.488_515_87
                                        + t * (-0.822_152_23 + t * 0.170_872_77)))))))))
            .exp();
    if x >= 0.0 { poly } else { 2.0 - poly }
}

/// Sides where the shell's tile meets a display boundary.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Flush {
    pub(crate) left: bool,
    pub(crate) right: bool,
}

/// The rows a window's buffer is drawn in so its corners are round: the two corner strips cut to
/// the arc, and the rows between them whole. Front to back along `rect` (output pixels); one row
/// when nothing is cut.
/// A row's width is the arc where the row *ends* towards the window's middle, so the buffer never
/// shows outside the corner — the sliver the rounding leaves is what the shadow and the edge show
/// through.
#[must_use]
pub(crate) fn bands(
    rect: Rectangle<i32, Physical>,
    radius: f64,
    flush: Flush,
) -> Vec<Rectangle<i32, Physical>> {
    let half = f64::from(rect.size.w.min(rect.size.h)) / 2.0;
    let radius = radius.clamp(0.0, half);
    let rows = i32_from(u32_from(radius.min(radius.floor() + 1.0)));
    if rows < 1 || rect.size.w <= 0 || rect.size.h <= 0 {
        return vec![rect];
    }
    // A corner is at most `MOST_ROWS` rows high, however many pixels it is.
    let step = ((rows + MOST_ROWS - 1) / MOST_ROWS).max(1);
    let expected = usize::try_from(2 * rows / step + 1).unwrap_or(0);
    let mut bands = Vec::with_capacity(expected);
    let mut y = 0;
    while y < rows {
        let next = (y + step).min(rows);
        let inset = inset_at(radius, f64::midpoint(f64::from(y), f64::from(next)));
        bands.push(row(rect, y, next, inset, flush));
        y = next;
    }
    let mut y = rect.size.h - rows;
    while y < rect.size.h {
        let next = (y + step).min(rect.size.h);
        let inset = inset_at(
            radius,
            f64::from(rect.size.h) - f64::midpoint(f64::from(y), f64::from(next)),
        );
        bands.push(row(rect, y, next, inset, flush));
        y = next;
    }
    let middle = rect.size.h - 2 * rows;
    if middle > 0 {
        let mut whole = rect;
        whole.loc.y += rows;
        whole.size.h = middle;
        bands.push(whole);
    }
    bands
}

/// The row of `rect` from `from` to `to` pixels below its top, `inset` pixels in from each rounded side.
fn row(
    rect: Rectangle<i32, Physical>,
    from: i32,
    to: i32,
    inset: i32,
    flush: Flush,
) -> Rectangle<i32, Physical> {
    let inset = inset.clamp(0, rect.size.w / 2);
    let left = if flush.left { 0 } else { inset };
    let right = if flush.right { 0 } else { inset };
    Rectangle::new(
        (rect.loc.x + left, rect.loc.y + from).into(),
        ((rect.size.w - left - right).max(0), to - from).into(),
    )
}

/// How far a corner row `depth` pixels from the window's edge is cut in,
/// rounded towards the middle so nothing pokes out of the arc.
fn inset_at(radius: f64, depth: f64) -> i32 {
    let along = (radius - depth).max(0.0);
    let half_chord = (radius * radius - along * along).max(0.0).sqrt();
    i32_from(u32_from(radius - half_chord))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Physical> {
        Rectangle::new((x, y).into(), (w, h).into())
    }

    tilo_test_env::scenario! {
        /// The frame drawn round a window: its corners, its shadow and its edge.
        fn a_window_frame_is_shaped_and_shaded_as_the_design_language_draws_it;

        phase the_distance_is_negative_inside_and_positive_outside;
        {
            // A 100 x 50 rect with 10 px corners.
            assert!(distance(50.0, 25.0, 100.0, 50.0, 10.0) < -20.0, "inside");
            assert!(distance(-1.0, 25.0, 100.0, 50.0, 10.0) > 0.0, "left");
            assert!(distance(101.0, 25.0, 100.0, 50.0, 10.0) > 0.0, "right");
            // The corner's arc: the diagonal is outside, the middle of the side is not.
            assert!(distance(0.5, 0.5, 100.0, 50.0, 10.0) > 0.0, "the corner");
            assert!(distance(0.5, 25.0, 100.0, 50.0, 10.0) < 0.0, "the side");
            // Square corners: the corner pixel is inside.
            assert!(distance(0.5, 0.5, 100.0, 50.0, 0.0) < 0.0);
        }

        phase the_blur_covers_what_the_rect_covers;
        {
            assert!((erfc(-6.0) - 2.0).abs() < 1e-6, "deep inside the shape");
            assert!(erfc(0.0) - 1.0 < 1e-6, "on the outline, half");
            assert!(erfc(6.0) < 1e-6, "far outside");
            assert!(erfc(1.0) > erfc(2.0), "falling");
        }

        phase a_rounded_rect_is_cut_into_rows_that_never_leave_it;
        {
            let bands = bands(rect(10, 20, 100, 60), 10.0, Flush::default());
            assert_eq!(bands.len(), 21, "ten rows a corner and the middle");
            let first = bands.first().expect("a first row");
            assert_eq!(first.loc.y, 20, "rows start at the window's top");
            assert!(
                first.loc.x > 10 && first.size.w < 90,
                "the top row is cut in on both sides: {first:?}"
            );
            let middle = bands.last().expect("a middle row");
            assert_eq!(middle.size.w, 100, "the middle is whole");
            assert_eq!(middle.size.h, 40);
            for band in &bands {
                assert!(band.size.w > 0 && band.size.h > 0);
                assert!(band.loc.x >= 10 && band.loc.x + band.size.w <= 110);
                assert!(band.loc.y >= 20 && band.loc.y + band.size.h <= 80);
            }
            // Rows from the top and from the bottom together cover every row of the window exactly
            // once.
            let mut rows: Vec<i32> = bands
                .iter()
                .flat_map(|band| (band.loc.y..band.loc.y + band.size.h).collect::<Vec<_>>())
                .collect();
            rows.sort_unstable();
            assert_eq!(rows, (20..80).collect::<Vec<_>>());
        }

        phase a_square_window_is_one_row_and_a_small_one_is_clamped;
        {
            assert_eq!(bands(rect(0, 0, 40, 40), 0.0, Flush::default()), vec![rect(0, 0, 40, 40)]);
            // A radius larger than half the window is a pill: no row is negative.
            let bands = bands(rect(0, 0, 20, 10), 40.0, Flush::default());
            assert!(bands.iter().all(|band| band.size.w > 0));
            let mut rows: Vec<i32> = bands
                .iter()
                .flat_map(|band| (band.loc.y..band.loc.y + band.size.h).collect::<Vec<_>>())
                .collect();
            rows.sort_unstable();
            assert_eq!(rows, (0..10).collect::<Vec<_>>());
        }

        phase a_huge_corner_stays_a_few_dozen_rows;
        {
            let bands = bands(rect(0, 0, 4000, 3000), 500.0, Flush::default());
            assert!(bands.len() <= 2 * MOST_ROWS as usize + 1, "{}", bands.len());
            let mut rows: Vec<i32> = bands
                .iter()
                .flat_map(|band| (band.loc.y..band.loc.y + band.size.h).collect::<Vec<_>>())
                .collect();
            rows.sort_unstable();
            assert_eq!(rows.len(), 3000, "every row is drawn once");
        }

        phase the_default_frame_is_the_window_tile_the_design_language_draws;
        {
            let frame = WindowFrame::default();
            assert!((frame.radius - 14.0).abs() < f64::EPSILON);
            let shadow = frame.shadow.expect("a shadow");
            assert_eq!(shadow.rgba, [0, 0, 0, 71]);
            assert!((shadow.offset_y - 2.0).abs() < f64::EPSILON);
            assert!((shadow.blur - 16.0).abs() < f64::EPSILON);
            let edge = frame.edge.expect("an edge");
            assert_eq!(edge.rgba, [255, 255, 255, 36]);
            assert!((edge.width - 1.0).abs() < f64::EPSILON);
            assert!(!frame.is_square());
            assert!(WindowFrame::square().is_square());
        }

        phase a_window_its_host_paints_whole_only_has_its_corners_shaped;
        {
            let frame = WindowFrame::corners(14.0);
            assert!((frame.radius - 14.0).abs() < f64::EPSILON, "corners stay");
            assert!(frame.shadow.is_none(), "the shell draws the lift");
            assert!(frame.edge.is_none(), "and the edge");
            assert!(
                !frame.is_square(),
                "the corners are still the compositor's to cut"
            );
        }

        phase the_shadow_falls_below_the_window_and_the_edge_runs_round_it;
        {
            let frame = WindowFrame {
                radius: 8.0,
                shadow: Some(Shadow {
                    offset_y: 0.0,
                    blur: 4.0,
                    rgba: [0, 0, 0, 255],
                }),
                edge: Some(Edge {
                    width: 1.0,
                    rgba: [255, 255, 255, 255],
                }),
            };
            let size = (100.0, 60.0);
            let signature = Signature {
                size: (6400, 3840),
                radius: sixtyfourths(frame.radius),
                shadow: Some((0, sixtyfourths(4.0), [0, 0, 0, 255])),
                edge: Some((sixtyfourths(1.0), [255, 255, 255, 255])),
            };
            let image = Raster::of(&signature).expect("an image");
            let (width, height) = image.texels;
            let pixel = |x: u32, y: u32| -> [u8; 4] {
                let at = ((y * width + x) * 4) as usize;
                let slice = image.rgba.get(at..at + 4).expect("a pixel");
                [slice[0], slice[1], slice[2], slice[3]]
            };
            // The image starts above and left of the window by its blur's reach.
            assert!(image.origin.0 < 0.0 && image.origin.1 < 0.0);
            assert!(image.size.0 > size.0 && image.size.1 > size.1);
            let left = u32_from(-image.origin.0);
            let top = u32_from(-image.origin.1);
            let middle = pixel(left + 50, top + 30);
            assert_eq!(middle[3], 0, "the window's own pixels are not drawn");
            let above = pixel(left + 50, top - 1);
            assert!(above[3] > 0, "the edge above the window: {above:?}");
            assert!(above[0] > 0, "and it is the light one");
            let below = pixel(left + 50, top + 60 + 3);
            assert!(below[3] > 0 && below[0] == 0, "the shadow below: {below:?}");
            assert!(
                left + 50 < width && top + 60 + 1 < height,
                "the image reaches below the window"
            );
        }

        phase an_image_is_drawn_once_per_size_and_frame;
        {
            let images = FrameImages::default();
            let frame = WindowFrame::default();
            let first = images.image(&frame, (200.0, 100.0), 1.0).expect("one");
            let again = images.image(&frame, (200.0, 100.0), 1.0).expect("the same");
            assert!(std::rc::Rc::ptr_eq(&first, &again));
            assert!(
                images.image(&frame, (200.0, 100.0), 2.0).is_some(),
                "another output scale is another image"
            );
            assert!(
                images
                    .image(&WindowFrame::square(), (200.0, 100.0), 1.0)
                    .is_none()
            );
            assert!(images.image(&frame, (0.0, 100.0), 1.0).is_none());
        }

        phase the_default_frame_falls_off_as_a_gaussian_and_strokes_one_pixel_outside;
        {
            // A 200 x 100 window with the window tile's frame: the numbers below
            // are that tile's, worked out by hand from the design tokens — a
            // shadow of black at 71 / 255 offset 2 down and blurred by 16 (a
            // Gaussian of 8 as its deviation), and a 1 px white hairline at
            // 36 / 255 from the outline out.
            let frame = WindowFrame::default();
            let signature = Signature {
                size: (sixtyfourths(200.0), sixtyfourths(100.0)),
                radius: sixtyfourths(frame.radius),
                shadow: Some((sixtyfourths(2.0), sixtyfourths(16.0), [0, 0, 0, 71])),
                edge: Some((sixtyfourths(1.0), [255, 255, 255, 36])),
            };
            let image = Raster::of(&signature).expect("an image");
            let pixel = |image: &Raster, x: u32, y: u32| -> [u8; 4] {
                let at = ((y * image.texels.0 + x) * 4) as usize;
                let slice = image.rgba.get(at..at + 4).expect("a pixel");
                [slice[0], slice[1], slice[2], slice[3]]
            };
            let left = u32_from(-image.origin.0);
            let top = u32_from(-image.origin.1);
            // The hairline, on its own: full strength on the first pixel outside the window, nothing
            // one pixel further out, and nothing over the window.
            let hairline = Raster::of(&Signature {
                edge: signature.edge,
                shadow: None,
                ..signature
            })
            .expect("an image");
            let (edge_left, edge_top) = (u32_from(-hairline.origin.0), u32_from(-hairline.origin.1));
            let edge = pixel(&hairline, edge_left - 1, edge_top + 50);
            assert_eq!(edge, [36, 36, 36, 36], "the hairline: {edge:?}");
            assert_eq!(
                pixel(&hairline, edge_left - 2, edge_top + 50)[3],
                0,
                "one pixel wide"
            );
            assert_eq!(
                pixel(&hairline, edge_left + 50, edge_top + 50)[3],
                0,
                "not over the window"
            );
            // The shadow below: half its strength where it meets the window's own silhouette (2 px
            // down), and 0.5 · erfc(d / (8√2)) of it at `d` px below that, times the token's 71.
            for (below, alpha) in [(0.5, 34), (4.5, 20), (8.5, 10), (12.5, 4), (16.5, 1)] {
                #[allow(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "a row of this image, counted up from the window's top"
                )]
                let row = top + 102 + (below - 0.5) as u32;
                let shadow = pixel(&image, left + 100, row);
                assert_eq!(shadow[0], 0, "black: {shadow:?}");
                assert!(
                    shadow[3].abs_diff(alpha) <= 1,
                    "{below} px below the silhouette: {} is not {alpha}",
                    shadow[3]
                );
            }
        }
    }
}
