//! Co-located Web (semantic HTML5 `<video>`) renderer for [`DeclaredVideo`].

use std::fmt::Write as _;

use tilo_ui_base::component::{WebRender, WebRenderCtx};
use tilo_ui_base::page_css::escape;

use crate::{DeclaredVideo, VideoPlayerProps};

impl WebRender for DeclaredVideo {
    fn render_web(props: VideoPlayerProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let title = props.title.as_deref().unwrap_or("Video");
        out.push_str("<div class=\"w-video\"");
        ctx.write_key_attr(out);
        out.push('>');
        if let Some(src) = props.source.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(
                out,
                "<video class=\"w-video-el\" controls src=\"{}\" aria-label=\"{}\"",
                escape(src),
                escape(title)
            );
            if props.muted {
                out.push_str(" muted");
            }
            if let Some(poster) = props.poster.as_deref().filter(|s| !s.is_empty()) {
                let _ = write!(out, " poster=\"{}\"", escape(poster));
            }
            out.push_str("></video>");
        } else {
            let _ = write!(out, "<div class=\"w-video-empty\">{}</div>", escape(title));
        }
        out.push_str("</div>");
    }
}
