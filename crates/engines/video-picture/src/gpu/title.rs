//! Rasterising a title into a picture the compositor treats as any other layer.
//!
//! A text source has no bytes to decode: its picture is drawn from the document,
//! with the toolkit's text stack, into straight-alpha RGBA the size of the project
//! frame. The compositor blends it like a decoded frame, so a title takes part in
//! the layer stack, the grade, the effect chain, transitions and the transform for
//! free — and renders the same in a capture as in the live editor.

use std::collections::HashMap;

use tilo_ui_base::text_render::{TextRenderer, TextStyle};
use vello::Scene;
use vello::kurbo::{Affine, BezPath, Circle, Rect, RoundedRect, Stroke};
use vello::peniko::{Color, Fill};

use video_edit::model::{ShapeSource, TextAlign, TextSource};

/// Rasterising costs a vello render, so a title held under the playhead is drawn
/// once and re-used. The cache is keyed on the text and every style field, so
/// editing a title updates the picture on the next frame.
#[derive(Default)]
pub struct TitleRaster {
    cache: HashMap<String, std::sync::Arc<Vec<u8>>>,
    renderer: Option<tilo_ui_base::offscreen::OffscreenRenderer>,
    size: (u32, u32),
    text: Option<TextRenderer>,
    /// Set once a raster attempt has failed, so a box that cannot render one does
    /// not retry every frame.
    unavailable: bool,
}

const CACHE_LIMIT: usize = 12;

impl TitleRaster {
    /// `None` when this box cannot rasterise at all: the layer then falls back to
    /// its representative fill rather than inventing a title.
    pub fn raster(
        &mut self,
        text: &TextSource,
        width: u32,
        height: u32,
    ) -> Option<std::sync::Arc<Vec<u8>>> {
        if self.unavailable || width == 0 || height == 0 {
            return None;
        }
        let key = format!("{}|{width}x{height}", text.raster_key());
        if let Some(hit) = self.cache.get(&key) {
            return Some(hit.clone());
        }
        let rgba = self.draw(text, width, height)?;
        if self.cache.len() >= CACHE_LIMIT {
            self.cache.clear();
        }
        let rgba = std::sync::Arc::new(rgba);
        self.cache.insert(key, rgba.clone());
        Some(rgba)
    }

    /// Rasterise a geometric motion-graphics shape into straight-alpha RGBA.
    pub fn raster_shape(
        &mut self,
        shape: &ShapeSource,
        width: u32,
        height: u32,
    ) -> Option<std::sync::Arc<Vec<u8>>> {
        if self.unavailable || width == 0 || height == 0 {
            return None;
        }
        let key = format!("{}|{width}x{height}", shape.raster_key());
        if let Some(hit) = self.cache.get(&key) {
            return Some(hit.clone());
        }
        let rgba = self.draw_shape(shape, width, height)?;
        if self.cache.len() >= CACHE_LIMIT {
            self.cache.clear();
        }
        let rgba = std::sync::Arc::new(rgba);
        self.cache.insert(key, rgba.clone());
        Some(rgba)
    }

    #[allow(
        clippy::too_many_lines,
        reason = "dispatches rasterization for each geometric shape kind"
    )]
    fn draw_shape(&mut self, shape: &ShapeSource, width: u32, height: u32) -> Option<Vec<u8>> {
        if self.renderer.is_none() || self.size != (width, height) {
            match tilo_ui_base::offscreen::OffscreenRenderer::try_new(width, height) {
                Ok(r) => {
                    self.renderer = Some(r);
                    self.size = (width, height);
                    self.cache.clear();
                }
                Err(e) => {
                    tracing::warn!(error = %e, "no renderer for shapes");
                    self.unavailable = true;
                    return None;
                }
            }
        }
        let w = f64::from(width);
        let h = f64::from(height);
        let cx = w * 0.5;
        let cy = h * 0.5;
        let side = w.min(h) * 0.55;
        let fill = Color::new([
            shape.fill[0].clamp(0.0, 1.0) as f32,
            shape.fill[1].clamp(0.0, 1.0) as f32,
            shape.fill[2].clamp(0.0, 1.0) as f32,
            shape.fill[3].clamp(0.0, 1.0) as f32,
        ]);
        let stroke_color = Color::new([
            shape.stroke[0].clamp(0.0, 1.0) as f32,
            shape.stroke[1].clamp(0.0, 1.0) as f32,
            shape.stroke[2].clamp(0.0, 1.0) as f32,
            shape.stroke[3].clamp(0.0, 1.0) as f32,
        ]);
        let sw = (shape.stroke_width.max(0.0) * h).clamp(0.0, side * 0.25);

        let mut scene = Scene::new();
        match shape.kind.as_str() {
            "circle" => {
                let geom = Circle::new((cx, cy), side * 0.5);
                scene.fill(Fill::NonZero, Affine::IDENTITY, fill, None, &geom);
                if sw > 0.5 {
                    scene.stroke(
                        &Stroke::new(sw),
                        Affine::IDENTITY,
                        stroke_color,
                        None,
                        &geom,
                    );
                }
            }
            "ring" => {
                let geom = Circle::new((cx, cy), side * 0.45);
                let ring_w = if sw > 0.5 { sw } else { side * 0.12 };
                scene.stroke(&Stroke::new(ring_w), Affine::IDENTITY, fill, None, &geom);
            }
            "triangle" => {
                let mut path = BezPath::new();
                path.move_to((cx, cy - side * 0.48));
                path.line_to((cx + side * 0.52, cy + side * 0.42));
                path.line_to((cx - side * 0.52, cy + side * 0.42));
                path.close_path();
                scene.fill(Fill::NonZero, Affine::IDENTITY, fill, None, &path);
                if sw > 0.5 {
                    scene.stroke(
                        &Stroke::new(sw),
                        Affine::IDENTITY,
                        stroke_color,
                        None,
                        &path,
                    );
                }
            }
            "pill" => {
                let rw = w * 0.56;
                let rh = h * 0.16;
                let geom = RoundedRect::new(
                    cx - rw * 0.5,
                    cy - rh * 0.5,
                    cx + rw * 0.5,
                    cy + rh * 0.5,
                    rh * 0.5,
                );
                scene.fill(Fill::NonZero, Affine::IDENTITY, fill, None, &geom);
                if sw > 0.5 {
                    scene.stroke(
                        &Stroke::new(sw),
                        Affine::IDENTITY,
                        stroke_color,
                        None,
                        &geom,
                    );
                }
            }
            "bar" => {
                let rw = w * 0.78;
                let rh = h * 0.08;
                let r = (shape.corner_radius.clamp(0.0, 0.5) * rh).min(rh * 0.5);
                let geom = RoundedRect::new(
                    cx - rw * 0.5,
                    cy - rh * 0.5,
                    cx + rw * 0.5,
                    cy + rh * 0.5,
                    r,
                );
                scene.fill(Fill::NonZero, Affine::IDENTITY, fill, None, &geom);
                if sw > 0.5 {
                    scene.stroke(
                        &Stroke::new(sw),
                        Affine::IDENTITY,
                        stroke_color,
                        None,
                        &geom,
                    );
                }
            }
            _ => {
                let rw = side * 1.15;
                let rh = side * 0.72;
                let r = (shape.corner_radius.clamp(0.0, 0.5) * rh).min(rh * 0.5);
                let geom = RoundedRect::new(
                    cx - rw * 0.5,
                    cy - rh * 0.5,
                    cx + rw * 0.5,
                    cy + rh * 0.5,
                    r,
                );
                scene.fill(Fill::NonZero, Affine::IDENTITY, fill, None, &geom);
                if sw > 0.5 {
                    scene.stroke(
                        &Stroke::new(sw),
                        Affine::IDENTITY,
                        stroke_color,
                        None,
                        &geom,
                    );
                }
            }
        }
        let renderer = self.renderer.as_mut()?;
        Some(renderer.render_rgba(&scene))
    }

    #[allow(
        clippy::too_many_lines,
        reason = "title rasterizer lays out lines, backdrop, and stroke in one pass"
    )]
    fn draw(&mut self, text: &TextSource, width: u32, height: u32) -> Option<Vec<u8>> {
        if self.renderer.is_none() || self.size != (width, height) {
            match tilo_ui_base::offscreen::OffscreenRenderer::try_new(width, height) {
                Ok(r) => {
                    self.renderer = Some(r);
                    self.size = (width, height);
                    self.cache.clear();
                }
                Err(e) => {
                    tracing::warn!(error = %e, "no renderer for titles");
                    self.unavailable = true;
                    return None;
                }
            }
        }
        let tr = self.text.get_or_insert_with(TextRenderer::new);
        let mut scene = Scene::new();

        let size = (text.size.clamp(0.005, 2.0) * f64::from(height)) as f32;
        let color = Color::new([
            text.color[0].clamp(0.0, 1.0) as f32,
            text.color[1].clamp(0.0, 1.0) as f32,
            text.color[2].clamp(0.0, 1.0) as f32,
            text.color[3].clamp(0.0, 1.0) as f32,
        ]);
        let weight = match text.weight {
            1..=449 => tilo_ui_base::text_render::TextWeight::Regular,
            450..=549 => tilo_ui_base::text_render::TextWeight::Medium,
            550..=649 => tilo_ui_base::text_render::TextWeight::Semibold,
            650.. => tilo_ui_base::text_render::TextWeight::Bold,
            0 => {
                if text.bold {
                    tilo_ui_base::text_render::TextWeight::Bold
                } else {
                    tilo_ui_base::text_render::TextWeight::Regular
                }
            }
        };
        // An empty family name means "whatever this machine calls sans", the only
        // honest default on a box whose fonts we do not know.
        let family = if text.font.trim().is_empty() {
            tilo_ui_base::text_render::FontChoice::SansSerif
        } else {
            tilo_ui_base::text_render::FontChoice::Named(text.font.clone())
        };
        let mut style = TextStyle::new(size)
            .with_weight(weight)
            .with_italic(text.italic)
            .with_family(family);
        if text.tracking.abs() > 1e-6 {
            style = style.with_tracking(text.tracking as f32);
        }

        // Lines are laid out from the block's centre, so a multi-line title stays
        // centred on the frame. Where the block sits on the frame is the clip
        // transform's job.
        //
        // Wrapped to the title-safe width, not just split on newlines: a typed
        // newline is a break the author asked for, but a long sentence used to run
        // off both edges of the frame and out of the exported file. The safe width
        // matches the 8% inset the aligned cases use.
        let safe = f64::from(width) * 0.84;
        let lines: Vec<String> = text
            .content
            .lines()
            .flat_map(|line| wrap_to_style(tr, line, &style, safe, f64::from(width)))
            .collect();
        let line_mult = if text.line_height > 0.1 {
            text.line_height.clamp(0.8, 3.0)
        } else {
            1.25
        };
        let leading = f64::from(size) * line_mult;
        let measured: Vec<(f64, f64, f64)> = lines
            .iter()
            .map(|line| {
                let (w, h) = tr.measure_style(line.as_str(), None, &style);
                let w = f64::from(w);
                let h = f64::from(h).max(f64::from(size));
                let x = match text.align {
                    TextAlign::Left => f64::from(width) * 0.08,
                    TextAlign::Center => (f64::from(width) - w) * 0.5,
                    TextAlign::Right => f64::from(width) * 0.92 - w,
                };
                (x, w, h)
            })
            .collect();
        let last_h = measured
            .last()
            .map_or_else(|| f64::from(size), |(_, _, h)| *h);
        let visual_block = if lines.len() <= 1 {
            last_h
        } else {
            leading * (lines.len() - 1) as f64 + last_h
        };
        let start_y = f64::from(height) * 0.5 - visual_block * 0.5;

        if text.backdrop > 1e-3 {
            let plate_color = Color::new([
                text.backdrop_color[0].clamp(0.0, 1.0) as f32,
                text.backdrop_color[1].clamp(0.0, 1.0) as f32,
                text.backdrop_color[2].clamp(0.0, 1.0) as f32,
                (text.backdrop.clamp(0.0, 1.0) * text.backdrop_color[3].clamp(0.0, 1.0)) as f32,
            ]);
            if text.plate_padding > 1e-4 && !measured.is_empty() {
                let pad_y = text.plate_padding * f64::from(height);
                let pad_x = pad_y * 1.65;
                let min_x = measured
                    .iter()
                    .map(|(x, _, _)| *x)
                    .fold(f64::INFINITY, f64::min);
                let max_x = measured
                    .iter()
                    .map(|(x, w, _)| x + w)
                    .fold(f64::NEG_INFINITY, f64::max);
                if min_x.is_finite() && max_x.is_finite() {
                    let r = (text.plate_radius.max(0.0) * f64::from(height))
                        .min(pad_y + visual_block * 0.5);
                    let plate = RoundedRect::new(
                        (min_x - pad_x).max(0.0),
                        (start_y - pad_y).max(0.0),
                        (max_x + pad_x).min(f64::from(width)),
                        (start_y + visual_block + pad_y).min(f64::from(height)),
                        r,
                    );
                    scene.fill(Fill::NonZero, Affine::IDENTITY, plate_color, None, &plate);
                }
            } else {
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    plate_color,
                    None,
                    &Rect::new(0.0, 0.0, f64::from(width), f64::from(height)),
                );
            }
        }

        let mut y = start_y;
        for (line, (x, _w, _h)) in lines.iter().zip(&measured) {
            tr.draw_style(
                &mut scene,
                line.as_str(),
                color,
                Affine::translate((*x, y)),
                None,
                &style,
            );
            y += leading;
        }

        let renderer = self.renderer.as_mut()?;
        Some(renderer.render_rgba(&scene))
    }
}

/// Greedy on word boundaries, measured through `measure_style` so tracking,
/// weight, and font family agree between wrapping and painting.
fn wrap_to_style(
    tr: &mut tilo_ui_base::text_render::TextRenderer,
    line: &str,
    style: &TextStyle,
    max_w: f64,
    frame_w: f64,
) -> Vec<String> {
    let fits = |tr: &mut tilo_ui_base::text_render::TextRenderer, s: &str| -> bool {
        f64::from(tr.measure_style(s, None, style).0) <= max_w
    };
    let fits_frame = |tr: &mut tilo_ui_base::text_render::TextRenderer, s: &str| -> bool {
        f64::from(tr.measure_style(s, None, style).0) <= frame_w
    };

    if line.trim().is_empty() {
        return vec![String::new()];
    }

    let mut out: Vec<String> = Vec::new();
    let mut current = String::new();
    for word in line.split_whitespace() {
        let candidate = if current.is_empty() {
            word.to_string()
        } else {
            format!("{current} {word}")
        };
        if fits(tr, &candidate) {
            current = candidate;
            continue;
        }
        if !current.is_empty() {
            out.push(std::mem::take(&mut current));
        }
        if fits_frame(tr, word) {
            current = word.to_string();
            continue;
        }
        let mut piece = String::new();
        for ch in word.chars() {
            let mut next = piece.clone();
            next.push(ch);
            if piece.is_empty() || fits_frame(tr, &next) {
                piece = next;
            } else {
                out.push(std::mem::take(&mut piece));
                piece.push(ch);
            }
        }
        current = piece;
    }
    if !current.is_empty() {
        out.push(current);
    }
    if out.is_empty() {
        vec![String::new()]
    } else {
        out
    }
}

#[cfg(test)]
fn wrap_to(
    tr: &mut tilo_ui_base::text_render::TextRenderer,
    line: &str,
    size: f32,
    weight: tilo_ui_base::text_render::TextWeight,
    italic: bool,
    family: &tilo_ui_base::text_render::FontChoice,
    max_w: f64,
    frame_w: f64,
) -> Vec<String> {
    let style = TextStyle::new(size)
        .with_weight(weight)
        .with_italic(italic)
        .with_family(family.clone());
    wrap_to_style(tr, line, &style, max_w, frame_w)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_rasters_straight_alpha_glyphs_within_the_safe_margin() {
        // The layer pass multiplies coverage by the texel's alpha and blends the
        // texel's colour over what is beneath, which is only correct for **straight**
        // alpha: premultiplied bytes would darken every antialiased edge.
        {
            let Ok(mut r) = tilo_ui_base::offscreen::OffscreenRenderer::try_new(8, 8) else {
                panic!("the title raster tests need a wgpu adapter (llvmpipe is enough)");
            };
            let mut scene = Scene::new();
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::new([1.0, 1.0, 1.0, 0.5]),
                None,
                &Rect::new(0.0, 0.0, 8.0, 8.0),
            );
            let rgba = r.render_rgba(&scene);
            let (rr, a) = (rgba[0], rgba[3]);
            assert!((i32::from(a) - 128).abs() <= 2, "half alpha, got {a}");
            assert_eq!(
                rr, 255,
                "straight alpha: a half-transparent white keeps its full colour",
            );
        }
        // A single word wider than the title-safe box is left whole: safe-area is a
        // margin, not a limit.
        {
            let mut tr = tilo_ui_base::text_render::TextRenderer::new();
            let family = tilo_ui_base::text_render::FontChoice::default();
            let weight = tilo_ui_base::text_render::TextWeight::Bold;
            let size = 0.52 * 720.0;
            let safe = 1280.0 * 0.84;
            let frame = 1280.0;
            let w = f64::from(
                tr.measure_font("HELLO", size, None, weight, false, &family)
                    .0,
            );
            assert!(
                w > safe && w < frame,
                "this test is only meaningful for a word between the safe box and \
             the frame; measured {w:.0} against safe {safe:.0}, frame {frame:.0}",
            );

            let lines = wrap_to(&mut tr, "HELLO", size, weight, false, &family, safe, frame);
            assert_eq!(
                lines,
                vec!["HELLO".to_string()],
                "a word that fits the picture stays one word",
            );

            let huge = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
            let broken = wrap_to(&mut tr, huge, size, weight, false, &family, safe, frame);
            assert!(
                broken.len() > 1,
                "a word too wide for the frame is still broken up: {broken:?}",
            );
        }
        {
            let mut raster = TitleRaster::default();
            let text = TextSource {
                content: "HELLO".into(),
                size: 0.4,
                ..TextSource::default()
            };
            let Some(rgba) = raster.raster(&text, 128, 64) else {
                panic!("the title raster tests need a wgpu adapter (llvmpipe is enough)");
            };
            assert_eq!(rgba.len(), 128 * 64 * 4);
            let opaque = rgba.chunks_exact(4).filter(|p| p[3] > 200).count();
            let clear = rgba.chunks_exact(4).filter(|p| p[3] == 0).count();
            assert!(opaque > 100, "the glyphs cover real pixels, got {opaque}");
            assert!(
                clear > 1000,
                "and most of the field stays transparent, got {clear}"
            );
            let dark = rgba
                .chunks_exact(4)
                .filter(|p| p[3] > 200 && p[0] < 180)
                .count();
            assert_eq!(dark, 0, "white glyphs raster white, not grey");
        }
        {
            let mut raster = TitleRaster::default();
            let text = TextSource::new("");
            let Some(rgba) = raster.raster(&text, 32, 32) else {
                panic!("the title raster tests need a wgpu adapter (llvmpipe is enough)");
            };
            assert!(
                rgba.chunks_exact(4).all(|p| p[3] == 0),
                "a title with no text draws nothing at all",
            );
        }
    }

    #[test]
    fn title_alignment_backdrop_and_cache_follow_the_style() {
        {
            let mut raster = TitleRaster::default();
            let centre_of_mass = |rgba: &[u8], w: u32| {
                let (mut sum, mut n) = (0f64, 0f64);
                for (i, p) in rgba.chunks_exact(4).enumerate() {
                    if p[3] > 128 {
                        sum += f64::from(i as u32 % w);
                        n += 1.0;
                    }
                }
                if n == 0.0 { f64::NAN } else { sum / n }
            };
            let mut at = |align| {
                let t = TextSource {
                    content: "AB".into(),
                    size: 0.3,
                    align,
                    ..TextSource::default()
                };
                let rgba = raster.raster(&t, 160, 48).expect("needs a wgpu adapter");
                centre_of_mass(&rgba, 160)
            };
            let left = at(TextAlign::Left);
            let centre = at(TextAlign::Center);
            let right = at(TextAlign::Right);
            assert!(
                left < centre,
                "left-aligned sits left of centred: {left} vs {centre}"
            );
            assert!(
                centre < right,
                "and centred left of right-aligned: {centre} vs {right}"
            );
        }
        {
            let mut raster = TitleRaster::default();
            let t = TextSource {
                content: "x".into(),
                backdrop: 0.8,
                ..TextSource::default()
            };
            let rgba = raster.raster(&t, 32, 32).expect("needs a wgpu adapter");
            let corner = &rgba[0..4];
            assert!(
                corner[3] > 150,
                "the plate covers the whole field, corner alpha was {}",
                corner[3],
            );
        }
        {
            // Fitted backing plate keeps corners transparent while filling behind the text.
            let mut raster = TitleRaster::default();
            let t = TextSource {
                content: "tilo".into(),
                size: 0.25,
                backdrop: 0.9,
                backdrop_color: [0.07, 0.07, 0.06, 1.0],
                plate_padding: 0.04,
                plate_radius: 0.02,
                weight: 600,
                tracking: -0.03,
                line_height: 1.08,
                ..TextSource::default()
            };
            let rgba = raster.raster(&t, 160, 80).expect("needs a wgpu adapter");
            let corner = &rgba[0..4];
            assert_eq!(
                corner[3], 0,
                "fitted plate leaves outer frame corners transparent",
            );
            let center_idx = (40 * 160 + 80) * 4;
            assert!(
                rgba[center_idx + 3] > 200,
                "fitted plate fills behind centred text",
            );
        }
        {
            let mut raster = TitleRaster::default();
            let a = TextSource::new("same");
            assert!(raster.raster(&a, 64, 32).is_some());
            assert_eq!(raster.cache.len(), 1);
            assert!(raster.raster(&a, 64, 32).is_some());
            assert_eq!(raster.cache.len(), 1, "an identical request is a cache hit");
            let b = TextSource {
                content: "different".into(),
                ..a.clone()
            };
            assert!(raster.raster(&b, 64, 32).is_some());
            assert_eq!(raster.cache.len(), 2, "changed text rasters again");
            assert!(raster.raster(&a, 96, 32).is_some());
            assert_eq!(
                raster.cache.len(),
                1,
                "a new frame size rebuilds the renderer"
            );
        }
    }
}
