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
use vello::kurbo::{Affine, BezPath, Circle, Line, Rect, RoundedRect, Stroke};
use vello::peniko::{Color, Fill, Gradient};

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
        if shape.kind == "dither_bauhaus" {
            return Some(raster_dither_bauhaus(shape, width, height));
        }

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
            "backdrop_gradient" => {
                let end_color = if shape.stroke[3] > 0.01 {
                    stroke_color
                } else {
                    Color::new([
                        (shape.fill[0] * 0.65).clamp(0.0, 1.0) as f32,
                        (shape.fill[1] * 0.68).clamp(0.0, 1.0) as f32,
                        (shape.fill[2] * 0.78).clamp(0.0, 1.0) as f32,
                        shape.fill[3].clamp(0.0, 1.0) as f32,
                    ])
                };
                let grad = Gradient::new_linear((0.0_f32, 0.0_f32), (w as f32, h as f32))
                    .with_stops([(0.0_f32, fill), (1.0_f32, end_color)]);
                let bounds = Rect::new(0.0, 0.0, w, h);
                scene.fill(Fill::NonZero, Affine::IDENTITY, &grad, None, &bounds);
            }
            "backdrop_grid" => {
                let end_color = if shape.stroke[3] > 0.01 {
                    stroke_color
                } else {
                    Color::new([
                        (shape.fill[0] * 0.75).clamp(0.0, 1.0) as f32,
                        (shape.fill[1] * 0.77).clamp(0.0, 1.0) as f32,
                        (shape.fill[2] * 0.84).clamp(0.0, 1.0) as f32,
                        shape.fill[3].clamp(0.0, 1.0) as f32,
                    ])
                };
                let grad = Gradient::new_linear((0.0_f32, 0.0_f32), (w as f32, h as f32))
                    .with_stops([(0.0_f32, fill), (1.0_f32, end_color)]);
                let bounds = Rect::new(0.0, 0.0, w, h);
                scene.fill(Fill::NonZero, Affine::IDENTITY, &grad, None, &bounds);

                // Crisp architectural poster grid whose ink contrasts with the backdrop luminance.
                let luma = 0.2126 * shape.fill[0] + 0.7152 * shape.fill[1] + 0.0722 * shape.fill[2];
                let line_col = if luma > 0.5 {
                    Color::new([0.08, 0.08, 0.10, 0.08])
                } else {
                    Color::new([0.94, 0.95, 0.98, 0.07])
                };
                let step = (h / 12.0).max(24.0);
                let line_stroke = Stroke::new((h / 720.0).clamp(1.0, 2.0));
                let cols = (w / step).floor() as u32;
                for col in 1..=cols {
                    let gx = f64::from(col) * step;
                    scene.stroke(
                        &line_stroke,
                        Affine::IDENTITY,
                        line_col,
                        None,
                        &Line::new((gx, 0.0), (gx, h)),
                    );
                }
                let rows = (h / step).floor() as u32;
                for row in 1..=rows {
                    let gy = f64::from(row) * step;
                    scene.stroke(
                        &line_stroke,
                        Affine::IDENTITY,
                        line_col,
                        None,
                        &Line::new((0.0, gy), (w, gy)),
                    );
                }
            }
            "glow" => {
                let radius = (w.min(h) * 0.48) as f32;
                let gr = shape.fill[0].clamp(0.0, 1.0) as f32;
                let gg = shape.fill[1].clamp(0.0, 1.0) as f32;
                let gb = shape.fill[2].clamp(0.0, 1.0) as f32;
                let ga = shape.fill[3].clamp(0.0, 1.0) as f32;
                let grad = Gradient::new_radial((cx as f32, cy as f32), radius).with_stops([
                    (0.0_f32, Color::new([gr, gg, gb, ga])),
                    (0.42_f32, Color::new([gr, gg, gb, ga * 0.36])),
                    (1.0_f32, Color::new([gr, gg, gb, 0.0])),
                ]);
                let geom = Circle::new((cx, cy), f64::from(radius));
                scene.fill(Fill::NonZero, Affine::IDENTITY, &grad, None, &geom);
            }
            "frame" => {
                let rw = w * 0.86;
                let rh = h * 0.86;
                let r = (shape.corner_radius.clamp(0.0, 0.25) * rh).min(rh * 0.25);
                let geom = RoundedRect::new(
                    cx - rw * 0.5,
                    cy - rh * 0.5,
                    cx + rw * 0.5,
                    cy + rh * 0.5,
                    r,
                );
                if shape.fill[3] > 0.01 {
                    scene.fill(Fill::NonZero, Affine::IDENTITY, fill, None, &geom);
                }
                let frame_w = if sw > 0.5 { sw } else { (h * 0.004).max(2.0) };
                let border_col = if shape.stroke[3] > 0.01 {
                    stroke_color
                } else {
                    Color::new([1.0, 1.0, 1.0, 0.28])
                };
                scene.stroke(
                    &Stroke::new(frame_w),
                    Affine::IDENTITY,
                    border_col,
                    None,
                    &geom,
                );
            }
            "cursor" | "cursor_click" => {
                // Crisp modern vector pointer centred at its tip (cx, cy) with white halo + click ripple.
                let s = (h * 0.055).max(18.0);
                if shape.kind == "cursor_click" {
                    let ring_col = Color::new([
                        shape.fill[0].clamp(0.0, 1.0) as f32,
                        shape.fill[1].clamp(0.0, 1.0) as f32,
                        shape.fill[2].clamp(0.0, 1.0) as f32,
                        0.42,
                    ]);
                    let inner_col = Color::new([
                        shape.fill[0].clamp(0.0, 1.0) as f32,
                        shape.fill[1].clamp(0.0, 1.0) as f32,
                        shape.fill[2].clamp(0.0, 1.0) as f32,
                        0.18,
                    ]);
                    scene.fill(
                        Fill::NonZero,
                        Affine::IDENTITY,
                        inner_col,
                        None,
                        &Circle::new((cx, cy), s * 1.35),
                    );
                    scene.stroke(
                        &Stroke::new((s * 0.14).max(2.0)),
                        Affine::IDENTITY,
                        ring_col,
                        None,
                        &Circle::new((cx, cy), s * 1.35),
                    );
                }
                let mut arrow = BezPath::new();
                arrow.move_to((cx, cy));
                arrow.line_to((cx, cy + s * 1.02));
                arrow.line_to((cx + s * 0.28, cy + s * 0.78));
                arrow.line_to((cx + s * 0.46, cy + s * 1.16));
                arrow.line_to((cx + s * 0.62, cy + s * 1.08));
                arrow.line_to((cx + s * 0.44, cy + s * 0.72));
                arrow.line_to((cx + s * 0.76, cy + s * 0.70));
                arrow.close_path();
                // Subtle drop shadow behind pointer.
                scene.fill(
                    Fill::NonZero,
                    Affine::translate((s * 0.06, s * 0.09)),
                    Color::new([0.0, 0.0, 0.0, 0.35]),
                    None,
                    &arrow,
                );
                // Crisp dark pointer body + bright white outline.
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    Color::new([0.07, 0.08, 0.11, 1.0]),
                    None,
                    &arrow,
                );
                scene.stroke(
                    &Stroke::new((s * 0.10).max(2.0)),
                    Affine::IDENTITY,
                    Color::new([1.0, 1.0, 1.0, 0.96]),
                    None,
                    &arrow,
                );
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

/// 8x8 Bayer ordered-dithered Bauhaus surface matching the `tilo.sh` editorial hero style.
/// Interpolates diagonally between `shape.fill` and `shape.stroke` (or a tonal shift when
/// `stroke` is transparent) and quantises through a 2x2-pixel Bayer matrix so the pattern
/// stays crisp at 1080p and compresses cleanly.
fn raster_dither_bauhaus(shape: &ShapeSource, width: u32, height: u32) -> Vec<u8> {
    const BAYER8: [[u8; 8]; 8] = [
        [0, 32, 8, 40, 2, 34, 10, 42],
        [48, 16, 56, 24, 50, 18, 58, 26],
        [12, 44, 4, 36, 14, 46, 6, 38],
        [60, 28, 52, 20, 62, 30, 54, 22],
        [3, 35, 11, 43, 1, 33, 9, 41],
        [51, 19, 59, 27, 49, 17, 57, 25],
        [15, 47, 7, 39, 13, 45, 5, 37],
        [63, 31, 55, 23, 61, 29, 53, 21],
    ];
    let c0 = [
        (shape.fill[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (shape.fill[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (shape.fill[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        (shape.fill[3].clamp(0.0, 1.0) * 255.0).round() as u8,
    ];
    let c1 = if shape.stroke[3] > 0.01 {
        [
            (shape.stroke[0].clamp(0.0, 1.0) * 255.0).round() as u8,
            (shape.stroke[1].clamp(0.0, 1.0) * 255.0).round() as u8,
            (shape.stroke[2].clamp(0.0, 1.0) * 255.0).round() as u8,
            (shape.stroke[3].clamp(0.0, 1.0) * 255.0).round() as u8,
        ]
    } else {
        [
            (shape.fill[0] * 0.72 * 255.0).clamp(0.0, 255.0).round() as u8,
            (shape.fill[1] * 0.74 * 255.0).clamp(0.0, 255.0).round() as u8,
            (shape.fill[2] * 0.80 * 255.0).clamp(0.0, 255.0).round() as u8,
            c0[3],
        ]
    };

    let width_usize = width as usize;
    let height_usize = height as usize;
    let mut out = vec![0u8; width_usize.saturating_mul(height_usize).saturating_mul(4)];
    let inv_w = 1.0 / f64::from(width.max(1));
    let inv_h = 1.0 / f64::from(height.max(1));
    for (y_idx, row_bytes) in out
        .chunks_exact_mut(width_usize.saturating_mul(4))
        .enumerate()
    {
        let ny = (y_idx as f64) * inv_h;
        let by = (y_idx >> 1) & 7;
        let bayer_row = BAYER8.get(by).copied().unwrap_or([0; 8]);
        for (x_idx, dst_px) in row_bytes.chunks_exact_mut(4).enumerate() {
            let nx = (x_idx as f64) * inv_w;
            // Subtle diagonal sweep + gentle radial vignette for editorial depth.
            let dx = nx - 0.5;
            let dy = ny - 0.5;
            let blend = (0.35 * nx + 0.65 * ny + 0.18 * (dx * dx + dy * dy)).clamp(0.0, 1.0);
            let bayer_val = bayer_row.get((x_idx >> 1) & 7).copied().unwrap_or(0);
            let threshold = (f64::from(bayer_val) + 0.5) / 64.0;
            let px = if blend > threshold { c1 } else { c0 };
            dst_px.copy_from_slice(&px);
        }
    }
    out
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

    #[test]
    fn motion_graphics_shapes_raster_cleanly() {
        let mut raster = TitleRaster::default();
        for kind in [
            "backdrop_gradient",
            "backdrop_grid",
            "glow",
            "frame",
            "dither_bauhaus",
        ] {
            let shape = ShapeSource {
                kind: kind.into(),
                fill: [0.06, 0.07, 0.10, 1.0],
                stroke: [0.14, 0.16, 0.24, 1.0],
                stroke_width: 0.008,
                corner_radius: 0.04,
                shader_wgsl: String::new(),
            };
            let rgba = raster
                .raster_shape(&shape, 128, 72)
                .unwrap_or_else(|| panic!("shape `{kind}` should rasterize"));
            assert_eq!(rgba.len(), 128 * 72 * 4);
            let visible = rgba.chunks_exact(4).filter(|p| p[3] > 16).count();
            assert!(
                visible > 100,
                "shape `{kind}` should draw visible pixels, got {visible}"
            );
        }
    }
}
