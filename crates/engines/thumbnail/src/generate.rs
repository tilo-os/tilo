//! Producing a small RGBA preview for a file, by category.
//!
//! Rich decoders (PDF, video) live in sibling modules behind feature flags;
//! this module owns the always-on, pure-Rust paths (raster images and EPUB
//! covers) plus shared encode/decode helpers.

use std::io::{Cursor, Read};
use std::path::Path;

use crate::category::FileCategory;

/// A decoded, downscaled preview: 8-bit RGBA, row-major, `width * height * 4` bytes,
/// deliberately free of the GPU toolkit, which the UI layer wraps it in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaThumb {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

impl RgbaThumb {
    pub fn is_valid(&self) -> bool {
        self.width > 0
            && self.height > 0
            && self.rgba.len()
                == (self.width as usize)
                    .saturating_mul(self.height as usize)
                    .saturating_mul(4)
    }

    pub fn max_edge(&self) -> u32 {
        self.width.max(self.height)
    }
}

/// The box a thumbnail must fit inside. The longest-edge form
/// (`ThumbSize::from(256)`) is a square box; a filmstrip cell or a photo tile
/// asks for a 16:9 one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ThumbSize {
    pub width: u32,
    pub height: u32,
}

impl ThumbSize {
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }

    pub const fn edge(edge: u32) -> Self {
        Self::new(edge, edge)
    }

    pub fn max_edge(self) -> u32 {
        self.width.max(self.height)
    }

    /// Never a zero-sized box, whatever a caller asked for.
    fn at_least_one(self) -> Self {
        Self::new(self.width.max(1), self.height.max(1))
    }
}

impl From<u32> for ThumbSize {
    fn from(edge: u32) -> Self {
        Self::edge(edge)
    }
}

/// The bytes to generate a thumbnail from: either already in memory (the FUSE
/// host has the content, or an app decoded it) or a file to read.
pub enum Source<'a> {
    Bytes(&'a [u8]),
    Path(&'a Path),
}

impl Source<'_> {
    /// Materialise the source bytes, reading the file if necessary. A source
    /// past [`MAX_SOURCE_BYTES`] is refused rather than read whole.
    fn read(&self) -> Option<Vec<u8>> {
        match self {
            Source::Bytes(b) => (b.len() <= MAX_SOURCE_BYTES).then(|| b.to_vec()),
            Source::Path(p) => tilo_files::native::bounded::read(p, MAX_SOURCE_BYTES).ok(),
        }
    }

    fn as_path(&self) -> Option<&Path> {
        match self {
            Source::Path(p) => Some(p),
            Source::Bytes(_) => None,
        }
    }
}

/// The default longest-edge target for generated thumbnails: crisp on a 2x grid tile,
/// small enough to fit an xattr.
pub const DEFAULT_EDGE: u32 = 256;

// No source is read whole past this to make a thumbnail: a pathological file must not
// stall a worker or exhaust memory.
pub const MAX_SOURCE_BYTES: usize = 96 * 1024 * 1024;

pub const MAX_IMAGE_BYTES: usize = 64 * 1024 * 1024;

/// Raster images whose header declares more pixels than this are refused
/// before any pixel is allocated. 32 Mpx covers phones and most cameras.
pub const MAX_DECODE_PIXELS: u64 = 32 * 1024 * 1024;

const MAX_DECODE_ALLOC: u64 = MAX_DECODE_PIXELS * 4 + 64 * 1024 * 1024;

/// Read at most `limit` bytes. `None` when the reader holds more (one sentinel
/// byte tells an exact-limit input from an oversized one) or fails.
pub fn read_bounded(reader: impl Read, limit: usize) -> Option<Vec<u8>> {
    tilo_files::read_from(reader, limit).ok()
}

pub type PdfRasteriser = fn(pdf: &[u8], width: u32, height: u32) -> Option<(Vec<u8>, u32, u32)>;

static PDF_RASTERISER: std::sync::OnceLock<PdfRasteriser> = std::sync::OnceLock::new();

/// Give PDF files a first-page preview from now on. An app that links Tilo's
/// PDF engine (`tilo-pdf`) hands its rasteriser over once at start; until
/// then, and in every other app, a PDF gets a type badge. The first call
/// wins.
pub fn set_pdf_rasteriser(rasterise: PdfRasteriser) {
    let _ = PDF_RASTERISER.set(rasterise);
}

pub fn pdf_previews() -> bool {
    PDF_RASTERISER.get().is_some()
}

/// One open video: a filmstrip asks it for many frames without opening the
/// source again for each.
pub trait VideoFrames {
    fn path(&self) -> &Path;
    fn duration_ms(&self) -> Option<u64>;
    /// The frame at `at_ms`, fitted to `size`. `None` when the source has no
    /// picture near that time.
    fn frame_at(&mut self, at_ms: u64, size: ThumbSize) -> Option<RgbaThumb>;
}

/// Opens a video for its frames; `None` when it cannot be decoded.
pub type VideoOpener = fn(&Path) -> Option<Box<dyn VideoFrames>>;

static VIDEO_OPENER: std::sync::OnceLock<VideoOpener> = std::sync::OnceLock::new();

/// Give videos frame previews from now on. An app that links a video decoder
/// (`tilo-video-thumbnail`) hands its opener over once at start; until then,
/// and in every other program, a video gets a type badge. The first call wins.
pub fn set_video_opener(open: VideoOpener) {
    let _ = VIDEO_OPENER.set(open);
}

/// `path` opened for its frames, when a decoder was handed over.
pub fn open_video(path: &Path) -> Option<Box<dyn VideoFrames>> {
    VIDEO_OPENER.get()?(path)
}

/// Where a video's preview frame is taken: a second in, past a fade from black,
/// when the video is long enough.
const REPRESENTATIVE_MS: u64 = 1_000;

/// A preview of the video at `path`: its frame at [`REPRESENTATIVE_MS`].
pub fn video_thumb(path: &Path, size: impl Into<ThumbSize>) -> Option<RgbaThumb> {
    let mut frames = open_video(path)?;
    let at = match frames.duration_ms() {
        Some(d) if d > REPRESENTATIVE_MS * 2 => REPRESENTATIVE_MS,
        _ => 0,
    };
    frames.frame_at(at, size.into())
}

/// Generate a preview for `source`, dispatching on `category`. Returns `None`
/// for a badge-only category, an unreadable source, or a decode failure — the
/// caller then falls back to a type badge.
pub fn generate(
    source: &Source,
    category: FileCategory,
    size: impl Into<ThumbSize>,
) -> Option<RgbaThumb> {
    let size = size.into();
    match category {
        FileCategory::Image => image_thumb(&source.read()?, size),
        FileCategory::Ebook => epub_cover_thumb(&source.read()?, size),
        FileCategory::Pdf => {
            let rasterise = PDF_RASTERISER.get()?;
            let (rgba, width, height) = rasterise(&source.read()?, size.width, size.height)?;
            rgba_to_thumb(rgba, width, height, size)
        }
        FileCategory::Video => video_thumb(source.as_path()?, size),
        _ => None,
    }
}

/// Decode raster image bytes into an upright preview that fits `size`.
///
/// See [`decode_image`] for the bounds applied before any pixel is allocated.
/// Handles every format the `image` crate is compiled for (PNG/JPEG/WebP/GIF/
/// BMP/…). `None` on any decode failure.
pub fn image_thumb(bytes: &[u8], size: impl Into<ThumbSize>) -> Option<RgbaThumb> {
    image_thumb_with(bytes, size, DecodeLimits::default())
}

pub fn image_thumb_with(
    bytes: &[u8],
    size: impl Into<ThumbSize>,
    limits: DecodeLimits,
) -> Option<RgbaThumb> {
    let size = size.into();
    match decode_image_with(bytes, limits) {
        Some(image) => downscale_to_rgba(image, size),
        None => svg_thumb(bytes, size),
    }
}

/// Render SVG bytes to fill `size` (a vector has no size to keep, so a small
/// icon is drawn at the box, not scaled up from pixels). `None` for bytes
/// that are not an SVG document, or one that does not render.
pub fn svg_thumb(bytes: &[u8], size: impl Into<ThumbSize>) -> Option<RgbaThumb> {
    use resvg::{tiny_skia, usvg};
    if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES || !looks_like_svg(bytes) {
        return None;
    }
    let tree = usvg::Tree::from_data(bytes, &usvg::Options::default()).ok()?;
    let natural = tree.size();
    let (w, h) = (natural.width(), natural.height());
    if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
        return None;
    }
    let size = size.into().at_least_one();
    let scale = (f64::from(size.width) / f64::from(w)).min(f64::from(size.height) / f64::from(h));
    let width = edge_px(f64::from(w) * scale)?;
    let height = edge_px(f64::from(h) * scale)?;
    let mut pixmap = tiny_skia::Pixmap::new(width, height)?;
    #[allow(
        clippy::cast_possible_truncation,
        reason = "the scale fits a thumbnail box of at most u32 pixels into f32 range"
    )]
    let scale = scale as f32;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let rgba = pixmap
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let color = pixel.demultiply();
            [color.red(), color.green(), color.blue(), color.alpha()]
        })
        .collect();
    let out = RgbaThumb {
        rgba,
        width,
        height,
    };
    out.is_valid().then_some(out)
}

/// Whether `bytes` open as an SVG document: an `<svg` element near the top,
/// after any XML declaration, doctype or comment.
fn looks_like_svg(bytes: &[u8]) -> bool {
    let head = bytes.get(..bytes.len().min(4096)).unwrap_or(bytes);
    head.windows(4)
        .any(|window| window.eq_ignore_ascii_case(b"<svg"))
}

fn edge_px(value: f64) -> Option<u32> {
    let rounded = value.round().max(1.0);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "checked finite, positive and below the 16k edge first"
    )]
    (rounded.is_finite() && rounded <= 16_384.0).then_some(rounded as u32)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecodeLimits {
    pub max_pixels: u64,
    pub max_dimension: u32,
}

impl Default for DecodeLimits {
    fn default() -> Self {
        Self {
            max_pixels: MAX_DECODE_PIXELS,
            max_dimension: u32::MAX,
        }
    }
}

/// Decode raster image bytes at full size, upright.
///
/// The header is read first, and bytes past [`MAX_IMAGE_BYTES`] or an image
/// declaring more than [`MAX_DECODE_PIXELS`] are refused before any pixel is
/// allocated, so an untrusted file cannot turn a preview into an unbounded
/// allocation. The EXIF orientation is applied, so a portrait phone photo
/// comes out upright.
pub fn decode_image(bytes: &[u8]) -> Option<image::DynamicImage> {
    decode_image_with(bytes, DecodeLimits::default())
}

/// [`decode_image`] under explicit source bounds. The default pixel budget
/// still caps the decoder's own allocation, whatever `limits` allows.
pub fn decode_image_with(bytes: &[u8], limits: DecodeLimits) -> Option<image::DynamicImage> {
    if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
        return None;
    }
    let (w, h) = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()?;
    let pixels = u64::from(w).saturating_mul(u64::from(h));
    if w == 0
        || h == 0
        || w.max(h) > limits.max_dimension
        || pixels > limits.max_pixels.min(MAX_DECODE_PIXELS)
    {
        return None;
    }
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut alloc = image::Limits::default();
    alloc.max_alloc = Some(MAX_DECODE_ALLOC);
    reader.limits(alloc);
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = image::ImageDecoder::orientation(&mut decoder).ok();
    let mut img = image::DynamicImage::from_decoder(decoder).ok()?;
    if let Some(orientation) = orientation {
        img.apply_orientation(orientation);
    }
    Some(img)
}

/// Extract and downscale the embedded cover of an EPUB. Reads the ZIP
/// container, resolves the cover href from the OPF manifest (the same
/// resolution order the ebook reader uses), decodes it, and downscales. `None`
/// when the book declares no cover or it fails to decode.
pub fn epub_cover_thumb(bytes: &[u8], size: impl Into<ThumbSize>) -> Option<RgbaThumb> {
    let cover = crate::epub::cover_bytes(bytes)?;
    image_thumb(&cover, size)
}

/// The dimensions a `w`×`h` image takes to fit inside `size`, preserving the
/// aspect ratio and never enlarging.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the scaled dimensions are at most the source dimensions, which fit u32"
)]
pub fn fit_within(w: u32, h: u32, size: impl Into<ThumbSize>) -> (u32, u32) {
    let size = size.into().at_least_one();
    if w <= size.width && h <= size.height {
        return (w, h);
    }
    let scale = (f64::from(size.width) / f64::from(w)).min(f64::from(size.height) / f64::from(h));
    let nw = (f64::from(w) * scale).round().max(1.0) as u32;
    let nh = (f64::from(h) * scale).round().max(1.0) as u32;
    (nw.min(w), nh.min(h))
}

// Common tail: fit the box (only ever shrinking) and flatten to RGBA.
fn downscale_to_rgba(img: image::DynamicImage, size: ThumbSize) -> Option<RgbaThumb> {
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 {
        return None;
    }
    let (nw, nh) = fit_within(w, h, size);
    let scaled = if (nw, nh) == (w, h) {
        img
    } else {
        img.resize_exact(nw, nh, image::imageops::FilterType::Triangle)
    };
    let rgba = scaled.to_rgba8();
    let (width, height) = (rgba.width(), rgba.height());
    let out = RgbaThumb {
        rgba: rgba.into_raw(),
        width,
        height,
    };
    out.is_valid().then_some(out)
}

pub fn rgba_to_thumb(
    rgba: Vec<u8>,
    w: u32,
    h: u32,
    size: impl Into<ThumbSize>,
) -> Option<RgbaThumb> {
    if w == 0 || h == 0 || rgba.len() != (w as usize).saturating_mul(h as usize).saturating_mul(4) {
        return None;
    }
    let buf = image::RgbaImage::from_raw(w, h, rgba)?;
    downscale_to_rgba(image::DynamicImage::ImageRgba8(buf), size.into())
}

/// Encode a thumbnail as PNG — the on-disk cache, xattr and replicated form.
/// `None`
/// on an encode failure (never happens for a valid buffer).
pub fn encode_png(thumb: &RgbaThumb) -> Option<Vec<u8>> {
    if !thumb.is_valid() {
        return None;
    }
    let buf = image::RgbaImage::from_raw(thumb.width, thumb.height, thumb.rgba.clone())?;
    let mut out = Vec::new();
    // The encoder is named, not looked up by format: a lookup keeps every
    // encoder the image crate has in the binary.
    buf.write_with_encoder(image::codecs::png::PngEncoder::new(&mut out))
        .ok()?;
    Some(out)
}

pub fn decode_png(bytes: &[u8]) -> Option<RgbaThumb> {
    use image::ImageDecoder;

    // The cache and the compositor ask specifically for PNG. Keep ImageReader's
    // allocation checks without linking its dispatch to every enabled codec.
    let mut limits = image::Limits::default();
    let mut decoder =
        image::codecs::png::PngDecoder::with_limits(Cursor::new(bytes), limits.clone()).ok()?;
    limits.reserve(decoder.total_bytes()).ok()?;
    decoder.set_limits(limits).ok()?;
    let rgba = image::DynamicImage::from_decoder(decoder)
        .ok()?
        .into_rgba8();
    let (width, height) = (rgba.width(), rgba.height());
    let out = RgbaThumb {
        rgba: rgba.into_raw(),
        width,
        height,
    };
    out.is_valid().then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::solid_png;

    #[test]
    fn png_cache_preserves_palette_transparency_and_rejects_damaged_frames() {
        // Two one-bit palette indices with tRNS alpha, including hidden RGB.
        let png = [
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 2, 0, 0, 0, 1,
            1, 3, 0, 0, 0, 206, 236, 237, 201, 0, 0, 0, 6, 80, 76, 84, 69, 240, 10, 20, 30, 40, 50,
            166, 12, 9, 239, 0, 0, 0, 2, 116, 82, 78, 83, 0, 128, 155, 43, 78, 24, 0, 0, 0, 10, 73,
            68, 65, 84, 120, 156, 99, 112, 0, 0, 0, 66, 0, 65, 41, 55, 244, 239, 0, 0, 0, 0, 73,
            69, 78, 68, 174, 66, 96, 130,
        ];
        let thumb = decode_png(&png).unwrap();
        assert_eq!((thumb.width, thumb.height), (2, 1));
        assert_eq!(thumb.rgba, [240, 10, 20, 0, 30, 40, 50, 128]);
        assert!(decode_png(&png[..png.len() - 20]).is_none());
        let mut corrupt = png;
        corrupt[16] ^= 1;
        assert!(decode_png(&corrupt).is_none());
        assert_eq!(decode_png(&png), Some(thumb));
    }

    #[test]
    fn png_cache_converts_sixteen_bit_gray_and_alpha_to_straight_rgba() {
        let gray = image::ImageBuffer::from_pixel(1, 1, image::LumaA([0x8080u16, 0x4040]));
        let mut png = Vec::new();
        gray.write_with_encoder(image::codecs::png::PngEncoder::new(&mut png))
            .unwrap();
        assert_eq!(decode_png(&png).unwrap().rgba, [128, 128, 128, 64]);
    }

    #[test]
    fn a_box_fits_both_axes() {
        let png = solid_png(400, 400, [1, 2, 3]);
        let t = image_thumb(&png, ThumbSize::new(160, 90)).expect("decodes");
        assert_eq!(
            (t.width, t.height),
            (90, 90),
            "a square fits the short axis"
        );
        let wide = image_thumb(&solid_png(1920, 1080, [1, 2, 3]), ThumbSize::new(160, 90))
            .expect("decodes");
        assert_eq!((wide.width, wide.height), (160, 90));
    }

    #[test]
    fn an_oversized_header_is_refused_before_decoding() {
        let mut png = solid_png(1, 1, [0, 0, 0]);
        // IHDR width/height live at bytes 16..24; declare 65535 × 65535.
        png[16..24].copy_from_slice(&[0, 0, 0xFF, 0xFF, 0, 0, 0xFF, 0xFF]);
        assert!(decode_image(&png).is_none());
    }

    #[test]
    fn exif_orientation_is_applied() {
        let mut jpeg = Vec::new();
        image::DynamicImage::ImageRgb8(image::RgbImage::new(40, 20))
            .write_to(&mut Cursor::new(&mut jpeg), image::ImageFormat::Jpeg)
            .unwrap();
        // An APP1 EXIF segment right after SOI: big-endian TIFF, one IFD entry,
        // Orientation (0x0112) = 6 ("rotate 90° clockwise").
        let tiff: &[u8] = &[
            b'M', b'M', 0, 42, 0, 0, 0, 8, // header, IFD at offset 8
            0, 1, // one entry
            0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, // Orientation SHORT 6
            0, 0, 0, 0, // no next IFD
        ];
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend_from_slice(tiff);
        let len = u16::try_from(app1.len() + 2).unwrap().to_be_bytes();
        let mut tagged = jpeg[..2].to_vec();
        tagged.extend_from_slice(&[0xFF, 0xE1, len[0], len[1]]);
        tagged.extend_from_slice(&app1);
        tagged.extend_from_slice(&jpeg[2..]);
        let t = image_thumb(&tagged, 256).expect("decodes");
        assert_eq!((t.width, t.height), (20, 40), "rotated upright");
    }

    #[test]
    fn read_bounded_refuses_one_byte_past_the_limit() {
        assert_eq!(read_bounded(&b"abcd"[..], 4).as_deref(), Some(&b"abcd"[..]));
        assert!(read_bounded(&b"abcde"[..], 4).is_none());
        assert!(read_bounded(std::io::repeat(b'x'), 16).is_none());
    }

    #[test]
    fn image_thumbnails_decode_cap_and_encode_or_decline() {
        {
            let png = solid_png(800, 400, [12, 180, 90]);
            let t = image_thumb(&png, 256).expect("decodes");
            assert!(t.is_valid());
            assert_eq!(t.max_edge(), 256, "long edge capped to the target");
            assert_eq!((t.width, t.height), (256, 128), "aspect ratio preserved");
            assert_eq!(&t.rgba[0..3], &[12, 180, 90]);
        }
        {
            let png = solid_png(40, 30, [255, 0, 0]);
            let t = image_thumb(&png, 256).expect("decodes");
            assert_eq!(
                (t.width, t.height),
                (40, 30),
                "never enlarged past the source"
            );
        }
        {
            let png = solid_png(64, 48, [10, 20, 200]);
            let t = image_thumb(&png, 256).unwrap();
            let encoded = encode_png(&t).expect("encodes");
            let back = decode_png(&encoded).expect("decodes");
            assert_eq!((back.width, back.height), (t.width, t.height));
            assert_eq!(back.rgba, t.rgba, "PNG is lossless: exact round-trip");
        }
        {
            let svg = br##"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg" width="16" height="8" viewBox="0 0 16 8"><rect width="16" height="8" fill="#ff0000"/></svg>"##;
            let t = image_thumb(svg, 64).expect("renders");
            assert_eq!((t.width, t.height), (64, 32), "a vector fills the box");
            assert_eq!(&t.rgba[0..4], &[255, 0, 0, 255]);
            assert!(image_thumb(b"<svg broken", 64).is_none());
        }
        {
            assert!(image_thumb(&[0xDE, 0xAD, 0xBE, 0xEF], 256).is_none());
            assert!(decode_png(b"not a png").is_none());
        }
        {
            let png = solid_png(100, 100, [1, 2, 3]);
            assert!(generate(&Source::Bytes(&png), FileCategory::Image, 64).is_some());
            // A badge category never attempts a decode.
            assert!(generate(&Source::Bytes(&png), FileCategory::Archive, 64).is_none());
        }
    }
}
