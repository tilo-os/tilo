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
    let missing = crate::export::unreadable_sources(project);
    if let Some((name, _)) = missing.first() {
        return Err(format!("{name} cannot be read"));
    }
    let Ok(mut compositor) = crate::gpu::HeadlessCompositor::new() else {
        return render_still_cpu(project, frame);
    };
    let mut sources = crate::gpu::MediaFrameSource::new(project, crate::gpu::Fetch::Exact)
        .with_timeout(Duration::from_secs(2))
        .strict();
    let asked = tilo_process_services::time::now();
    let rgba = loop {
        let rgba = compositor.frame(project, frame.at, frame.width, frame.height, &mut sources);
        if sources.missing_pictures().is_empty() {
            break rgba;
        }
        if tilo_process_services::time::now().saturating_duration_since(asked) >= STILL_PATIENCE {
            return Err("the footage under that time gave no picture".to_owned());
        }
    };
    ::thumbnail::encode_png(&::thumbnail::RgbaThumb {
        rgba,
        width: frame.width,
        height: frame.height,
    })
    .ok_or_else(|| "the still could not be encoded as PNG".to_owned())
}

/// Pure-CPU still compositor used when a sandboxed worker has no GPU/Vulkan
/// adapter (for example `tilolang-process` without `/usr/share/vulkan`).
fn render_still_cpu(project: &Project, frame: &AgentFrameSettings) -> Result<Vec<u8>, String> {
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
        let opacity = layer.alpha.clamp(0.0, 1.0) as f32;
        if opacity <= 0.001 {
            continue;
        }
        if let Some(title) = &layer.title {
            if let Some(rgba) = titles.raster(title, width, height) {
                blend_scaled_rgba(
                    &mut canvas,
                    width,
                    height,
                    &rgba,
                    width,
                    height,
                    opacity,
                    true,
                );
            }
            continue;
        }
        let Some(item) = project.media.iter().find(|m| m.id == layer.media) else {
            continue;
        };
        if let Some((src_rgba, src_w, src_h)) =
            decode_layer_cpu(item, layer.source_time, &mut decoders)
        {
            blend_scaled_rgba(
                &mut canvas,
                width,
                height,
                &src_rgba,
                src_w,
                src_h,
                opacity,
                layer.source_alpha,
            );
        }
    }

    ::thumbnail::encode_png(&::thumbnail::RgbaThumb {
        rgba: canvas,
        width,
        height,
    })
    .ok_or_else(|| "the still could not be encoded as PNG".to_owned())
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

#[allow(
    clippy::too_many_arguments,
    reason = "CPU bilinear still-compositor helper takes source/destination geometry and blend flags"
)]
fn blend_scaled_rgba(
    dst: &mut [u8],
    dst_w: u32,
    dst_h: u32,
    src: &[u8],
    src_w: u32,
    src_h: u32,
    opacity: f32,
    use_source_alpha: bool,
) {
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return;
    }
    let scale = (f64::from(dst_w) / f64::from(src_w)).min(f64::from(dst_h) / f64::from(src_h));
    let fit_w = (f64::from(src_w) * scale).round().max(1.0) as u32;
    let fit_h = (f64::from(src_h) * scale).round().max(1.0) as u32;
    let off_x = (dst_w.saturating_sub(fit_w)) / 2;
    let off_y = (dst_h.saturating_sub(fit_h)) / 2;

    for dy in 0..fit_h {
        let out_y = off_y + dy;
        if out_y >= dst_h {
            continue;
        }
        let fy = ((f64::from(dy) + 0.5) / f64::from(fit_h) * f64::from(src_h) - 0.5)
            .clamp(0.0, f64::from(src_h - 1));
        let y0 = fy.floor() as u32;
        let y1 = (y0 + 1).min(src_h - 1);
        let wy = (fy - f64::from(y0)) as f32;
        for dx in 0..fit_w {
            let out_x = off_x + dx;
            if out_x >= dst_w {
                continue;
            }
            let fx = ((f64::from(dx) + 0.5) / f64::from(fit_w) * f64::from(src_w) - 0.5)
                .clamp(0.0, f64::from(src_w - 1));
            let x0 = fx.floor() as u32;
            let x1 = (x0 + 1).min(src_w - 1);
            let wx = (fx - f64::from(x0)) as f32;

            let i00 = ((y0 * src_w + x0) * 4) as usize;
            let i10 = ((y0 * src_w + x1) * 4) as usize;
            let i01 = ((y1 * src_w + x0) * 4) as usize;
            let i11 = ((y1 * src_w + x1) * 4) as usize;
            let (
                Some(&[r00, g00, b00, a00]),
                Some(&[r10, g10, b10, a10]),
                Some(&[r01, g01, b01, a01]),
                Some(&[r11, g11, b11, a11]),
            ) = (
                src.get(i00..i00 + 4),
                src.get(i10..i10 + 4),
                src.get(i01..i01 + 4),
                src.get(i11..i11 + 4),
            )
            else {
                continue;
            };
            let lerp_ch = |c00: u8, c10: u8, c01: u8, c11: u8| -> f32 {
                let top = f32::from(c00) * (1.0 - wx) + f32::from(c10) * wx;
                let bot = f32::from(c01) * (1.0 - wx) + f32::from(c11) * wx;
                (top * (1.0 - wy) + bot * wy) / 255.0
            };
            let sr = lerp_ch(r00, r10, r01, r11);
            let sg = lerp_ch(g00, g10, g01, g11);
            let sb = lerp_ch(b00, b10, b01, b11);
            let s_alpha = lerp_ch(a00, a10, a01, a11);
            let sa = if use_source_alpha {
                s_alpha * opacity
            } else {
                opacity
            };
            let inv = 1.0 - sa;
            let di = ((out_y * dst_w + out_x) * 4) as usize;
            if let Some(out_px) = dst.get_mut(di..di + 4) {
                let blend = |s_val: f32, bg_byte: u8| -> u8 {
                    let bg = f32::from(bg_byte) / 255.0;
                    ((s_val * sa + bg * inv).clamp(0.0, 1.0) * 255.0).round() as u8
                };
                if let [dr, dg, db, da] = out_px {
                    *dr = blend(sr, *dr);
                    *dg = blend(sg, *dg);
                    *db = blend(sb, *db);
                    *da = 255;
                }
            }
        }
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
