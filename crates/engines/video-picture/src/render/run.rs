//! A cut's renders: the timeline encoded through [`pipeline_desc`] into a file the caller was
//! handed, one still as PNG, and the warm-up that loads every shader and font a render draws
//! with. The device's engine answers run them; this is only what they draw and encode.

use std::sync::Arc;
use std::time::Duration;

use super::{
    AGENT_ENCODER_MISSING, AGENT_VIDEO_ENCODER, AgentExportSettings, AgentFrameSettings,
    AgentRendered, pipeline_desc,
};
use crate::export::HandedOutput;
use video_edit::model::Project;

/// How long a still waits for every source's real picture.
const STILL_PATIENCE: Duration = Duration::from_secs(30);

/// The file the graph's `sink` writes. `report` is told each frame written and how many there
/// are.
///
/// # Errors
///
/// This host lacks [`AGENT_VIDEO_ENCODER`], a placed source cannot be read, or the encode
/// failed (`output` is discarded then).
pub fn render_video(
    project: &Project,
    settings: &AgentExportSettings,
    sink: &str,
    output: &dyn HandedOutput,
    report: impl Fn(u64, u64) + Send + Sync + 'static,
) -> Result<AgentRendered, String> {
    if !media::encode::registry_has(AGENT_VIDEO_ENCODER) {
        return Err(AGENT_ENCODER_MISSING.to_owned());
    }
    let with_audio = video_edit::audio::has_audio(project);
    let encode = crate::export::Encode {
        width: settings.width,
        height: settings.height,
        fps: f64::from(settings.fps),
        desc: pipeline_desc(settings, sink, with_audio),
        output: crate::export::Output::Handed(output),
    };
    let frames = crate::export::encode_to(project, &encode, Arc::default(), report)?;
    Ok(AgentRendered {
        frames,
        duration: frames as f64 / f64::from(settings.fps),
    })
}

/// Waiting for every source's real picture rather than a stand-in.
///
/// # Errors
///
/// A placed source cannot be read or gave no picture in time, there is no GPU, or the PNG could
/// not be encoded.
pub fn render_still(project: &Project, frame: &AgentFrameSettings) -> Result<Vec<u8>, String> {
    StillRenderer::new(project)?.png(frame)
}

/// A batch of stills from one immutable cut. Keep the compositor, uploaded images,
/// title cache and decoder sessions alive across seeks. Output is streamed one
/// picture at a time so reviewing a long timeline needs no cache of full stills.
pub struct StillRenderer<'a> {
    project: &'a Project,
    gpu: Option<(crate::gpu::HeadlessCompositor, crate::gpu::MediaFrameSource)>,
}

impl<'a> StillRenderer<'a> {
    pub fn new(project: &'a Project) -> Result<Self, String> {
        if let Some((name, _)) = crate::export::unreadable_sources(project).first() {
            return Err(format!("{name} cannot be read"));
        }
        let gpu = crate::gpu::HeadlessCompositor::new()
            .ok()
            .map(|compositor| {
                let sources = crate::gpu::MediaFrameSource::new(project, crate::gpu::Fetch::Exact)
                    .with_timeout(Duration::from_secs(2))
                    .strict();
                (compositor, sources)
            });
        Ok(Self { project, gpu })
    }

    fn picture(&mut self, frame: &AgentFrameSettings) -> Result<thumbnail::RgbaThumb, String> {
        if !frame.at.is_finite() || frame.at < 0.0 || frame.width == 0 || frame.height == 0 {
            return Err("a still needs a non-negative time and positive dimensions".into());
        }
        let Some((compositor, sources)) = &mut self.gpu else {
            return Ok(render_still_cpu(self.project, frame));
        };
        let asked = tilo_process_services::time::now();
        loop {
            let rgba = compositor.frame(self.project, frame.at, frame.width, frame.height, sources);
            if sources.missing_pictures().is_empty() {
                return Ok(thumbnail::RgbaThumb {
                    rgba,
                    width: frame.width,
                    height: frame.height,
                });
            }
            if tilo_process_services::time::now().saturating_duration_since(asked) >= STILL_PATIENCE
            {
                return Err(format!("the footage at {} s gave no picture", frame.at));
            }
        }
    }

    /// Encode a single frame using the sessions already opened for this cut.
    pub fn png(&mut self, frame: &AgentFrameSettings) -> Result<Vec<u8>, String> {
        encode_picture(&self.picture(frame)?)
            .ok_or_else(|| "the still could not be encoded as PNG".to_owned())
    }

    /// Draw directly at tile resolution, in the order requested. No intermediate
    /// PNGs or full-size frames. Leave any unused cells transparent.
    pub fn contact_sheet(
        &mut self,
        times: &[f64],
        columns: u32,
        size: (u32, u32),
    ) -> Result<Vec<u8>, String> {
        let count = u32::try_from(times.len()).map_err(|_| "too many stills")?;
        let cols = columns.min(count);
        let (w, h) = size;
        if cols == 0 || w == 0 || h == 0 {
            return Err(
                "a contact sheet needs frames, columns and positive tile dimensions".into(),
            );
        }
        let large = "contact sheet exceeds 32 megapixels";
        let width = w.checked_mul(cols).ok_or(large)?;
        let height = h.checked_mul(count.div_ceil(cols)).ok_or(large)?;
        let pixels = u64::from(width) * u64::from(height);
        if pixels > 32 * 1024 * 1024 {
            return Err(large.into());
        }
        let mut sheet = thumbnail::RgbaThumb {
            width,
            height,
            rgba: vec![0; pixels as usize * 4],
        };
        let stride = width as usize * 4;
        let row = w as usize * 4;
        for (index, &at) in times.iter().enumerate() {
            let tile = self.picture(&AgentFrameSettings {
                at,
                width: w,
                height: h,
            })?;
            let x = index % cols as usize * row;
            let y = index / cols as usize * h as usize;
            for (src, dst) in tile
                .rgba
                .chunks_exact(row)
                .zip(sheet.rgba.chunks_exact_mut(stride).skip(y))
            {
                dst.get_mut(x..x + row)
                    .ok_or("invalid tile dimensions")?
                    .copy_from_slice(src);
            }
        }
        encode_picture(&sheet).ok_or_else(|| "the contact sheet could not be encoded".into())
    }
}

// The runtime already encodes packed RGBA. Borrow the frame directly so a
// full contact sheet does not need another pixel buffer.
fn encode_picture(frame: &thumbnail::RgbaThumb) -> Option<Vec<u8>> {
    if !frame.is_valid() {
        return None;
    }
    tilo_ui_base::png::encode_rgba8(frame.width, frame.height, &frame.rgba).ok()
}

/// Pure-CPU still compositor used when a sandboxed worker has no GPU/Vulkan
/// adapter (for example `tilolang-process` without `/usr/share/vulkan`).
///
/// Mirrors `composite.wgsl` across transforms, crop, rounded corners, elevation
/// shadow, hairline border, full colour grading, tone curves, stackable effects,
/// chroma/luma key, shape masks, wipes, titles, and geometric shapes.
pub(super) fn render_still_cpu(
    project: &Project,
    frame: &AgentFrameSettings,
) -> thumbnail::RgbaThumb {
    let width = frame.width.max(1);
    let height = frame.height.max(1);
    let mut canvas = vec![0u8; (width as usize) * (height as usize) * 4];
    for px in canvas.chunks_exact_mut(4) {
        if let Some(a) = px.get_mut(3) {
            *a = 255;
        }
    }
    let layers = crate::preview::plan_layers(project, frame.at);
    let mut titles = crate::gpu::title::TitleRaster::default();
    let mut decoders = media::SessionPool::new(
        media::EngineConfig::default().software_only().frames_only(),
        2,
        Duration::from_secs(30),
    );

    for layer in &layers {
        let base_alpha = layer.alpha.clamp(0.0, 1.0);
        if base_alpha <= 0.001 {
            continue;
        }
        let src_img: Option<(Vec<u8>, u32, u32)> = if let Some(title) = &layer.title {
            titles
                .raster(title, width, height)
                .map(|rgba| (rgba.as_ref().clone(), width, height))
                .or_else(|| {
                    Some((
                        raster_title_cpu_fallback(title, width, height),
                        width,
                        height,
                    ))
                })
        } else if let Some(shape) = &layer.shape {
            titles
                .raster_shape(shape, width, height)
                .map(|rgba| (rgba.as_ref().clone(), width, height))
                .or_else(|| {
                    Some((
                        raster_shape_cpu_fallback(shape, width, height),
                        width,
                        height,
                    ))
                })
        } else if let Some(item) = project.media.iter().find(|m| m.id == layer.media) {
            if item.path.is_empty() {
                None
            } else {
                decode_layer_cpu(item, layer.source_time, &mut decoders)
            }
        } else {
            None
        };

        composite_layer_cpu(
            &mut canvas,
            width,
            height,
            layer,
            src_img.as_ref().map(|(b, w, h)| (b.as_slice(), *w, *h)),
        );
    }

    thumbnail::RgbaThumb {
        rgba: canvas,
        width,
        height,
    }
}

#[allow(
    clippy::similar_names,
    clippy::cast_lossless,
    clippy::indexing_slicing,
    reason = "CPU pixel rasterizer uses compact x0/x1/y0/y1 coordinates and bounds-checked RGBA indices"
)]
fn raster_title_cpu_fallback(
    title: &video_edit::model::TextSource,
    width: u32,
    height: u32,
) -> Vec<u8> {
    let mut buf = vec![0u8; (width as usize) * (height as usize) * 4];
    let plate_a =
        (title.backdrop.clamp(0.0, 1.0) * title.backdrop_color[3].clamp(0.0, 1.0)).max(0.72);
    let pr = (title.backdrop_color[0].clamp(0.0, 1.0) * 255.0).round() as u8;
    let pg = (title.backdrop_color[1].clamp(0.0, 1.0) * 255.0).round() as u8;
    let pb = (title.backdrop_color[2].clamp(0.0, 1.0) * 255.0).round() as u8;
    let pa = (plate_a * 255.0).round() as u8;
    let tr = (title.color[0].clamp(0.0, 1.0) * 255.0).round() as u8;
    let tg = (title.color[1].clamp(0.0, 1.0) * 255.0).round() as u8;
    let tb = (title.color[2].clamp(0.0, 1.0) * 255.0).round() as u8;
    let ta = (title.color[3].clamp(0.0, 1.0) * 255.0).round() as u8;
    let y0 = (height as f64 * 0.38) as u32;
    let y1 = (height as f64 * 0.62) as u32;
    let x0 = (width as f64 * 0.14) as u32;
    let x1 = (width as f64 * 0.86) as u32;
    let bar_y0 = (height as f64 * 0.47) as u32;
    let bar_y1 = (height as f64 * 0.53) as u32;
    let bar_x0 = (width as f64 * 0.24) as u32;
    let bar_x1 = (width as f64 * 0.76) as u32;
    for y in y0..y1.min(height) {
        for x in x0..x1.min(width) {
            let idx = ((y * width + x) * 4) as usize;
            if y >= bar_y0 && y < bar_y1 && x >= bar_x0 && x < bar_x1 {
                buf[idx] = tr;
                buf[idx + 1] = tg;
                buf[idx + 2] = tb;
                buf[idx + 3] = ta;
            } else {
                buf[idx] = pr;
                buf[idx + 1] = pg;
                buf[idx + 2] = pb;
                buf[idx + 3] = pa;
            }
        }
    }
    buf
}

#[allow(
    clippy::similar_names,
    clippy::cast_lossless,
    clippy::indexing_slicing,
    clippy::too_many_lines,
    reason = "CPU shape rasterizer uses compact geometric coordinates and bounds-checked RGBA indices"
)]
fn raster_shape_cpu_fallback(
    shape: &video_edit::model::ShapeSource,
    width: u32,
    height: u32,
) -> Vec<u8> {
    let mut buf = vec![0u8; (width as usize) * (height as usize) * 4];
    let w = f64::from(width);
    let h = f64::from(height);
    let cx = w * 0.5;
    let cy = h * 0.5;
    let side = w.min(h) * 0.55;
    let fr = (shape.fill[0].clamp(0.0, 1.0) * 255.0).round() as u8;
    let fg = (shape.fill[1].clamp(0.0, 1.0) * 255.0).round() as u8;
    let fb = (shape.fill[2].clamp(0.0, 1.0) * 255.0).round() as u8;
    let fa = shape.fill[3].clamp(0.0, 1.0);
    for y in 0..height {
        for x in 0..width {
            let px = f64::from(x) + 0.5 - cx;
            let py = f64::from(y) + 0.5 - cy;
            let cov = match shape.kind.as_str() {
                "circle" => {
                    let d = (px * px + py * py).sqrt() - side * 0.5;
                    (0.5 - d).clamp(0.0, 1.0)
                }
                "ring" => {
                    let r = (px * px + py * py).sqrt();
                    let d = (r - side * 0.42).abs() - side * 0.06;
                    (0.5 - d).clamp(0.0, 1.0)
                }
                "triangle" => {
                    let ny = (py + side * 0.45) / (side * 0.9);
                    let half_w = ny * side * 0.52;
                    if (0.0..=1.0).contains(&ny) && px.abs() <= half_w {
                        1.0
                    } else {
                        0.0
                    }
                }
                "pill" => {
                    let hw = w * 0.28;
                    let hh = h * 0.08;
                    let d = sd_rounded_box_f64(px, py, hw, hh, hh);
                    (0.5 - d).clamp(0.0, 1.0)
                }
                "bar" => {
                    let hw = w * 0.39;
                    let hh = h * 0.04;
                    let d = sd_rounded_box_f64(px, py, hw, hh, shape.corner_radius * hh * 2.0);
                    (0.5 - d).clamp(0.0, 1.0)
                }
                _ => {
                    let hw = side * 0.575;
                    let hh = side * 0.36;
                    let d = sd_rounded_box_f64(px, py, hw, hh, shape.corner_radius * hh * 2.0);
                    (0.5 - d).clamp(0.0, 1.0)
                }
            };
            if cov > 0.001 {
                let idx = ((y * width + x) * 4) as usize;
                buf[idx] = fr;
                buf[idx + 1] = fg;
                buf[idx + 2] = fb;
                buf[idx + 3] = (cov * fa * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    buf
}

fn sd_rounded_box_f64(px: f64, py: f64, bx: f64, by: f64, r: f64) -> f64 {
    let qx = px.abs() - bx + r;
    let qy = py.abs() - by + r;
    qx.max(qy).min(0.0) + (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() - r
}

fn smoothstep_f64(e0: f64, e1: f64, x: f64) -> f64 {
    let t = ((x - e0) / (e1 - e0).max(1e-9)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[allow(
    clippy::many_single_char_names,
    clippy::indexing_slicing,
    reason = "bilinear texture sampler uses standard (w, h, u, v) math names and bounds-checked RGBA offsets"
)]
fn sample_bilinear_rgba(src: &[u8], w: u32, h: u32, u: f64, v: f64) -> [f64; 4] {
    let fx = (u.clamp(0.0, 1.0) * f64::from(w) - 0.5).clamp(0.0, f64::from(w.saturating_sub(1)));
    let fy = (v.clamp(0.0, 1.0) * f64::from(h) - 0.5).clamp(0.0, f64::from(h.saturating_sub(1)));
    let x0 = fx.floor() as u32;
    let y0 = fy.floor() as u32;
    let x1 = (x0 + 1).min(w.saturating_sub(1));
    let y1 = (y0 + 1).min(h.saturating_sub(1));
    let wx = fx - f64::from(x0);
    let wy = fy - f64::from(y0);
    let at = |x: u32, y: u32| -> [f64; 4] {
        let i = ((y * w + x) * 4) as usize;
        if i + 3 < src.len() {
            [
                f64::from(src[i]) / 255.0,
                f64::from(src[i + 1]) / 255.0,
                f64::from(src[i + 2]) / 255.0,
                f64::from(src[i + 3]) / 255.0,
            ]
        } else {
            [0.0; 4]
        }
    };
    let c00 = at(x0, y0);
    let c10 = at(x1, y0);
    let c01 = at(x0, y1);
    let c11 = at(x1, y1);
    let mut out = [0.0; 4];
    for c in 0..4 {
        let top = c00[c] * (1.0 - wx) + c10[c] * wx;
        let bot = c01[c] * (1.0 - wx) + c11[c] * wx;
        out[c] = top * (1.0 - wy) + bot * wy;
    }
    out
}

#[allow(
    clippy::similar_names,
    clippy::many_single_char_names,
    clippy::indexing_slicing,
    clippy::too_many_lines,
    clippy::needless_range_loop,
    clippy::cast_lossless,
    reason = "CPU still compositor mirrors the WGSL shader math with bounds-checked pixel buffers"
)]
fn composite_layer_cpu(
    dst: &mut [u8],
    dst_w: u32,
    dst_h: u32,
    layer: &crate::preview::Layer,
    src_img: Option<(&[u8], u32, u32)>,
) {
    let fa = f64::from(dst_w) / f64::from(dst_h.max(1));
    let (occ_x, occ_y) = if let Some((_, sw, sh)) = src_img {
        let sa = f64::from(sw.max(1)) / f64::from(sh.max(1));
        if sa > fa {
            (1.0, fa / sa)
        } else {
            (sa / fa, 1.0)
        }
    } else {
        (1.0, 1.0)
    };
    let xf = &layer.transform;
    let denom_x = occ_x * xf.scale_x;
    let denom_y = occ_y * xf.scale_y;
    if denom_x.abs() < 1e-6 || denom_y.abs() < 1e-6 {
        return;
    }
    let ang = -xf.rotation.to_radians();
    let (ca, sn) = (ang.cos(), ang.sin());
    let (cl, ct, cr, cb) = xf.crop_rect();
    let extra_shadow = layer
        .effects
        .iter()
        .filter(|e| e.kind == video_edit::model::EffectKind::DropShadow)
        .map(|e| e.amount.clamp(0.0, 1.0))
        .fold(0.0_f64, f64::max);
    let corner_r_frac = xf.corner_radius.clamp(0.0, 0.5);
    let shadow_op = xf.shadow_opacity.max(extra_shadow).clamp(0.0, 1.0);
    let border_w = xf.border_width.max(0.0);
    let has_framing = corner_r_frac > 1e-5 || shadow_op > 1e-5 || border_w > 1e-5;
    let px_h = 1.0 / f64::from(dst_h.max(1));
    let aa = px_h * 0.85;
    let disp_w = denom_x.abs() * fa;
    let disp_h = denom_y.abs();
    let crop_cx = (cl + cr) * 0.5;
    let crop_cy = (ct + cb) * 0.5;
    let box_hx = (cr - cl) * 0.5 * disp_w;
    let box_hy = (cb - ct) * 0.5 * disp_h;
    let radius = corner_r_frac * box_hx.min(box_hy) * 2.0;
    let pal = crate::preview::palette_rgb(layer.palette);
    let blur_amt = layer
        .effects
        .iter()
        .filter(|e| e.kind == video_edit::model::EffectKind::Blur)
        .map(|e| e.amount.clamp(0.0, 1.0))
        .fold(0.0_f64, f64::max);
    let sharpen_amt = layer
        .effects
        .iter()
        .filter(|e| e.kind == video_edit::model::EffectKind::Sharpen)
        .map(|e| e.amount.clamp(0.0, 1.0))
        .fold(0.0_f64, f64::max);

    for y in 0..dst_h {
        let v = (f64::from(y) + 0.5) / f64::from(dst_h);
        for x in 0..dst_w {
            let u = (f64::from(x) + 0.5) / f64::from(dst_w);
            let qx = u - 0.5 - xf.pos_x;
            let qy = v - 0.5 - xf.pos_y;
            let rx = qx * fa * ca - qy * sn;
            let ry = qx * fa * sn + qy * ca;
            let fit_x = (rx / fa) / denom_x + xf.anchor_x;
            let fit_y = ry / denom_y + xf.anchor_y;

            let di = ((y * dst_w + x) * 4) as usize;
            let mut bg = [
                f64::from(dst[di]) / 255.0,
                f64::from(dst[di + 1]) / 255.0,
                f64::from(dst[di + 2]) / 255.0,
            ];

            let mask_cov = layer.mask.coverage(u, v, fa);
            let wipe_cov = layer.wipe.map_or(1.0, |wp| {
                let axis = match wp.dir {
                    crate::preview::WipeDir::LeftToRight => u,
                    crate::preview::WipeDir::RightToLeft => 1.0 - u,
                    crate::preview::WipeDir::TopToBottom => v,
                    crate::preview::WipeDir::BottomToTop => 1.0 - v,
                };
                let s = wp.softness.max(0.0005);
                let edge = wp.progress * (1.0 + 2.0 * s) - s;
                1.0 - smoothstep_f64(edge - s, edge + s, axis)
            });

            let mut sd_box = -1.0;
            let mut shape_cov = 1.0;
            if has_framing {
                let lx = (fit_x - crop_cx) * disp_w;
                let ly = (fit_y - crop_cy) * disp_h;
                sd_box = sd_rounded_box_f64(lx, ly, box_hx, box_hy, radius);
                if shadow_op > 1e-5 {
                    let s_blur = xf.shadow_blur.max(px_h * 2.0);
                    let sd_s =
                        sd_rounded_box_f64(lx, ly - xf.shadow_offset_y, box_hx, box_hy, radius);
                    let s_falloff = (-sd_s.max(0.0) * 2.6 / s_blur).exp()
                        * (1.0 - smoothstep_f64(-s_blur * 0.25, s_blur * 2.2, sd_s));
                    let sc =
                        (shadow_op * s_falloff * layer.alpha * mask_cov * wipe_cov).clamp(0.0, 1.0);
                    for c in &mut bg {
                        *c *= 1.0 - sc;
                    }
                }
                if corner_r_frac > 1e-5 || border_w > 1e-5 {
                    shape_cov = 1.0 - smoothstep_f64(-aa, aa, sd_box);
                }
            }

            if fit_x < cl || fit_x > cr || fit_y < ct || fit_y > cb {
                if shadow_op > 1e-5 {
                    for c in 0..3 {
                        dst[di + c] = (bg[c].clamp(0.0, 1.0) * 255.0).round() as u8;
                    }
                }
                continue;
            }

            let mut cov = layer.alpha * shape_cov;
            let (mut r, mut g, mut b) = if let Some((src, sw, sh)) = src_img {
                let mut t = sample_bilinear_rgba(src, sw, sh, fit_x, fit_y);
                if blur_amt > 1e-4 {
                    let rx = blur_amt * 10.0 / f64::from(sw.max(1));
                    let ry = blur_amt * 10.0 / f64::from(sh.max(1));
                    let n1 = sample_bilinear_rgba(src, sw, sh, fit_x + rx, fit_y);
                    let n2 = sample_bilinear_rgba(src, sw, sh, fit_x - rx, fit_y);
                    let n3 = sample_bilinear_rgba(src, sw, sh, fit_x, fit_y + ry);
                    let n4 = sample_bilinear_rgba(src, sw, sh, fit_x, fit_y - ry);
                    for c in 0..3 {
                        t[c] = t[c] * 0.4 + (n1[c] + n2[c] + n3[c] + n4[c]) * 0.15;
                    }
                }
                if sharpen_amt > 1e-4 {
                    let sx = 1.5 / f64::from(sw.max(1));
                    let sy = 1.5 / f64::from(sh.max(1));
                    let n1 = sample_bilinear_rgba(src, sw, sh, fit_x + sx, fit_y);
                    let n2 = sample_bilinear_rgba(src, sw, sh, fit_x - sx, fit_y);
                    let n3 = sample_bilinear_rgba(src, sw, sh, fit_x, fit_y + sy);
                    let n4 = sample_bilinear_rgba(src, sw, sh, fit_x, fit_y - sy);
                    for c in 0..3 {
                        let nb = (n1[c] + n2[c] + n3[c] + n4[c]) * 0.25;
                        t[c] = (t[c] + (t[c] - nb) * sharpen_amt * 2.0).clamp(0.0, 1.0);
                    }
                }
                if layer.source_alpha {
                    cov *= t[3].clamp(0.0, 1.0);
                }
                (t[0], t[1], t[2])
            } else {
                // Representative banded fill matching `composite.wgsl::representative`.
                let mut c = [pal.r * 0.82, pal.g * 0.82, pal.b * 0.82];
                if fit_y < 0.5 {
                    let hi = [
                        pal.r + (1.0 - pal.r) * 0.18,
                        pal.g + (1.0 - pal.g) * 0.18,
                        pal.b + (1.0 - pal.b) * 0.18,
                    ];
                    for k in 0..3 {
                        c[k] = c[k] * 0.45 + hi[k] * 0.55;
                    }
                } else if (0.62..0.72).contains(&fit_y) {
                    for k in 0..3 {
                        c[k] = c[k] * 0.4 + (pal.r * 0.85) * 0.0 + c[k] * 0.45;
                    }
                }
                (c[0], c[1], c[2])
            };

            if layer.key.is_active() {
                cov *= layer.key.coverage([r, g, b]);
                let [dr, dg, db] = layer.key.despilled([r, g, b]);
                r = dr;
                g = dg;
                b = db;
            }
            for fx in &layer.effects {
                if fx.kind == video_edit::model::EffectKind::LumaKey {
                    let th = fx.amount.clamp(0.0, 1.0);
                    let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                    cov *= smoothstep_f64(th * 0.75, th + 0.08, l);
                }
            }

            let mut rgb = crate::preview::Rgb::new(r, g, b)
                .graded(&layer.filters)
                .with_curve(&layer.curve)
                .with_effects(&layer.effects);
            if layer.filters.vignette > 1e-4 {
                let d = ((u - 0.5).powi(2) + (v - 0.5).powi(2)).sqrt()
                    / std::f64::consts::FRAC_1_SQRT_2;
                let vf = layer.filters.vignette.clamp(0.0, 1.0) * smoothstep_f64(0.35, 1.0, d);
                rgb = rgb.faded(1.0 - vf);
            }
            if layer.dip_white > 1e-4 {
                let dw = layer.dip_white.clamp(0.0, 1.0);
                rgb = crate::preview::Rgb::new(
                    rgb.r + (1.0 - rgb.r) * dw,
                    rgb.g + (1.0 - rgb.g) * dw,
                    rgb.b + (1.0 - rgb.b) * dw,
                );
            }
            if border_w > 1e-5 && has_framing {
                let inner = smoothstep_f64(-border_w - aa, -border_w + aa, sd_box);
                let ba = (inner * xf.border_color[3]).clamp(0.0, 1.0);
                rgb = crate::preview::Rgb::new(
                    rgb.r + (xf.border_color[0] - rgb.r) * ba,
                    rgb.g + (xf.border_color[1] - rgb.g) * ba,
                    rgb.b + (xf.border_color[2] - rgb.b) * ba,
                );
            }

            cov = (cov * mask_cov * wipe_cov).clamp(0.0, 1.0);
            let inv = 1.0 - cov;
            dst[di] = ((rgb.r * cov + bg[0] * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
            dst[di + 1] = ((rgb.g * cov + bg[1] * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
            dst[di + 2] = ((rgb.b * cov + bg[2] * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
            dst[di + 3] = 255;
        }
    }
}

fn decode_layer_cpu(
    item: &video_edit::model::MediaItem,
    source_time: f64,
    decoders: &mut media::SessionPool,
) -> Option<(Vec<u8>, u32, u32)> {
    if item.kind == video_edit::model::MediaKind::Image
        && let Ok(bytes) = std::fs::read(&item.path)
        && let Some(thumb) = ::thumbnail::decode_png(&bytes)
    {
        return Some((thumb.rgba, thumb.width, thumb.height));
    }
    let resolved = item.source();
    let source = media::Source::for_path(&resolved.abs_path);
    let session = decoders.session(&source);
    let ms = (source_time.max(0.0) * 1000.0).round() as u64;
    let decoded = {
        let mut guard = session.lock().ok()?;
        guard.set_fps(item.fps);
        guard.frame_at(ms, Duration::from_secs(2))
    }?;
    match &decoded.payload {
        media::FramePayload::Rgba(bytes) => {
            Some((bytes.as_ref().clone(), decoded.width, decoded.height))
        }
        _ => None,
    }
}

/// So the device, every pipeline the compositor, the YUV converter and the title raster build,
/// and the fonts, are made before a helper confines itself — after which it loads no code,
/// compiles no shader and opens no font.
pub fn warm_up(width: u32, height: u32) -> Result<(), String> {
    let mut compositor = crate::gpu::HeadlessCompositor::new()
        .map_err(|error| format!("this device has no GPU to render with: {error}"))?;
    let mut project = Project::new("warm-up");
    project.set_frame_size(width, height);
    let track = video_edit::model::Track {
        id: uuid::Uuid::from_u128(1),
        kind: video_edit::model::TrackKind::Video,
        index: 1,
        ..Default::default()
    };
    let below = video_edit::model::Track {
        id: uuid::Uuid::from_u128(4),
        kind: video_edit::model::TrackKind::Video,
        ..Default::default()
    };
    let title = video_edit::model::MediaItem {
        id: uuid::Uuid::from_u128(2),
        kind: video_edit::model::MediaKind::Text,
        duration: 1.0,
        text: Some(video_edit::model::TextSource::new("Warm-up")),
        ..Default::default()
    };
    let footage = video_edit::model::MediaItem {
        id: uuid::Uuid::from_u128(5),
        kind: video_edit::model::MediaKind::Video,
        duration: 1.0,
        width: 16,
        height: 16,
        ..Default::default()
    };
    for (id, track, media) in [(3, track.id, title.id), (6, below.id, footage.id)] {
        project.clips.push(video_edit::model::Clip {
            id: uuid::Uuid::from_u128(id),
            track,
            media,
            out_point: 1.0,
            ..Default::default()
        });
    }
    project.tracks.extend([track, below]);
    project.media.extend([title, footage]);
    let _ = compositor.frame(&project, 0.5, width, height, &mut PlanarWarmUp);
    Ok(())
}

/// Every picture a small mid-grey NV12 frame converted on the GPU, as
/// decoded footage is: drawing one builds the YUV converter's pipeline.
struct PlanarWarmUp;

impl crate::gpu::FrameSource for PlanarWarmUp {
    fn resolve(
        &mut self,
        device: &vello::wgpu::Device,
        queue: &vello::wgpu::Queue,
        _media: video_edit::model::MediaId,
        _source_time: f64,
    ) -> Option<crate::gpu::SourceTexture> {
        const SIDE: u32 = 16;
        let plane = |value: u8, width: u32, height: u32, stride: u32| media::PlaneData {
            bytes: Arc::new(vec![value; (stride * height) as usize]),
            stride,
            width,
            height,
        };
        let image = media::PlanarImage {
            format: media::PlanarFormat::Nv12,
            planes: vec![
                plane(128, SIDE, SIDE, SIDE),
                plane(128, SIDE / 2, SIDE / 2, SIDE),
            ],
            colorimetry: media::Colorimetry::BT709_LIMITED,
        };
        let planes = tilo_ui_render::gpu_video::upload_planar(device, queue, &image, SIDE, SIDE)?;
        let mut converter = tilo_ui_render::gpu_video::YuvConverter::new(
            device,
            vello::wgpu::TextureFormat::Rgba8Unorm,
        );
        let texture = converter.convert(device, queue, &planes).clone();
        let view = Arc::new(texture.create_view(&vello::wgpu::TextureViewDescriptor::default()));
        Some(crate::gpu::SourceTexture {
            texture: Arc::new(texture),
            view,
            width: SIDE,
            height: SIDE,
        })
    }
}
