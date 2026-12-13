//! Co-located Web (semantic HTML + media) renderers for every described component in
//! `tilo-ui-media-widgets`.

use std::fmt::Write as _;

use tilo_ui_base::component::{WebRender, WebRenderCtx};
use tilo_ui_base::page_css::escape;

use crate::ZoomableImage;
use crate::call_tile::{CallTile, CallTileProps};
use crate::image_viewer_component::ImageViewerProps;
use crate::level_meter::{LevelMeter, LevelMeterProps};
use crate::screen_mirror::{ScreenMirror, ScreenMirrorProps};
use crate::slideshow_component::{Slideshow, SlideshowProps};

fn safe_img_src(src: &str) -> Option<&str> {
    let s = src.trim();
    if s.starts_with("https://")
        || s.starts_with("http://")
        || s.starts_with("data:image/")
        || s.starts_with("blob:")
        || s.starts_with('/')
    {
        Some(s)
    } else {
        None
    }
}

impl WebRender for CallTile {
    fn render_web(props: CallTileProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let name = props
            .name
            .as_deref()
            .or_else(|| props.who.as_ref().map(|p| p.name.as_str()))
            .unwrap_or("Participant");
        let initials: String = name
            .split_whitespace()
            .filter_map(|w| w.chars().next())
            .take(2)
            .collect::<String>()
            .to_uppercase();
        let speaking = if props.speaking { " speaking" } else { "" };
        let muted = if props.muted { " muted" } else { "" };
        let _ = write!(out, "<div class=\"w-call-tile{speaking}{muted}\"");
        ctx.write_key_attr(out);
        let _ = write!(
            out,
            "><div class=\"w-avatar size-large\">{}</div><span class=\"w-call-name\">{}</span></div>",
            escape(if initials.is_empty() { "?" } else { &initials }),
            escape(name)
        );
    }
}

impl WebRender for ZoomableImage {
    fn render_web(props: ImageViewerProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let alt = props.alt.as_deref().unwrap_or("Image");
        let zoom = props.zoom.unwrap_or(1.0).clamp(0.25, 8.0);
        let aspect_style = props
            .aspect
            .filter(|a| a.is_finite() && *a > 0.05)
            .map(|a| format!(" style=\"aspect-ratio:{a:.4}\""))
            .unwrap_or_default();
        let _ = write!(
            out,
            "<figure class=\"w-image-viewer\"{aspect_style} data-zoom=\"{zoom:.2}\""
        );
        ctx.write_key_attr(out);
        out.push('>');
        if let Some(src) = safe_img_src(&props.image.src) {
            let _ = write!(
                out,
                "<img class=\"w-image-el\" src=\"{}\" alt=\"{}\" style=\"transform:scale({zoom:.3})\" decoding=\"async\">",
                escape(src),
                escape(alt)
            );
        } else {
            let _ = write!(
                out,
                "<div class=\"w-image-placeholder\" role=\"img\" aria-label=\"{}\">\
                 <span class=\"w-caption\">{}</span></div>",
                escape(alt),
                escape(alt)
            );
        }
        let pct = (zoom * 100.0).round() as i64;
        let _ = write!(
            out,
            "<figcaption class=\"w-image-zoom-badge\">{pct}%</figcaption></figure>"
        );
    }
}

impl WebRender for LevelMeter {
    fn render_web(props: LevelMeterProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let label = props.label.as_deref().unwrap_or("Audio level");
        let running = if props.running { " running" } else { "" };
        let dir = if props.output { "Output" } else { "Input" };
        let active_segs = if props.running { 10 } else { 0 };
        let _ = write!(
            out,
            "<div class=\"w-level-meter{running}\" role=\"meter\" aria-label=\"{}\" \
             aria-valuemin=\"0\" aria-valuemax=\"100\" aria-valuenow=\"{}\" data-source=\"{}\"",
            escape(label),
            if props.running { 62 } else { 0 },
            escape(&props.source)
        );
        ctx.write_key_attr(out);
        let _ = write!(
            out,
            "><div class=\"w-level-head\"><span class=\"w-caption\">{}</span><span class=\"w-caption\">{dir}</span></div>\
             <div class=\"w-level-bars\" aria-hidden=\"true\">",
            escape(label)
        );
        for i in 0..16 {
            let zone = if i >= 13 {
                "peak"
            } else if i >= 10 {
                "warn"
            } else {
                "ok"
            };
            let on = if i < active_segs { " on" } else { "" };
            let _ = write!(out, "<span class=\"w-level-seg {zone}{on}\"></span>");
        }
        out.push_str("</div></div>");
    }
}

impl WebRender for ScreenMirror {
    fn render_web(props: ScreenMirrorProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<div class=\"w-screen-mirror\" role=\"img\"");
        ctx.write_key_attr(out);
        let _ = write!(
            out,
            " aria-label=\"{}\"><canvas class=\"w-screen-mirror-canvas\" width=\"1280\" height=\"720\"></canvas>\
             <div class=\"w-screen-mirror-overlay\"><span class=\"w-badge tone-info\">Live stream</span>\
             <span class=\"w-caption\">{}</span></div></div>",
            escape(&props.label),
            escape(&props.label)
        );
    }
}

impl WebRender for Slideshow {
    fn render_web(props: SlideshowProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let alt = props.alt.as_deref().unwrap_or("Slideshow");
        let secs = props.seconds.unwrap_or(5.0).max(1.0);
        let _ = write!(
            out,
            "<div class=\"w-slideshow\" role=\"region\" aria-label=\"{}\" data-interval=\"{secs:.1}\"",
            escape(alt)
        );
        ctx.write_key_attr(out);
        out.push('>');
        if let Some(src) = safe_img_src(&props.image.src) {
            let _ = write!(
                out,
                "<img class=\"w-slideshow-img\" src=\"{}\" alt=\"{}\" decoding=\"async\">",
                escape(src),
                escape(alt)
            );
        } else {
            let _ = write!(
                out,
                "<div class=\"w-image-placeholder\">{}</div>",
                escape(alt)
            );
        }
        if ctx.has_event("next") {
            out.push_str(
                "<button type=\"button\" class=\"w-btn secondary size-small w-slideshow-next\"",
            );
            ctx.write_event_attrs("next", out);
            out.push_str(">Next</button>");
        }
        out.push_str("</div>");
    }
}
