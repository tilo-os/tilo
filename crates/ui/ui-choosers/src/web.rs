//! Co-located Web (semantic HTML) renderers for [`FindControls`] and [`GuidedPage`].

use std::fmt::Write as _;

use tilo_ui_base::component::{WebRender, WebRenderCtx};
use tilo_ui_base::page_css::escape;

use crate::find_controls::{FindControls, FindControlsProps};
use crate::guided_page::{GuidedPage, GuidedPageProps};

impl WebRender for FindControls {
    fn render_web(props: FindControlsProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let query = ctx
            .binding_text()
            .unwrap_or_else(|| props.query.state.get());
        out.push_str("<div class=\"w-find-controls\" role=\"search\"");
        ctx.write_key_attr(out);
        out.push('>');
        let _ = write!(
            out,
            "<input type=\"search\" class=\"w-input\" data-a=\"edit\" data-k=\"{}\" value=\"{}\" placeholder=\"Find…\">",
            escape(ctx.key()),
            escape(&query)
        );
        if let Some(total) = props.total.filter(|&n| n > 0) {
            let _ = write!(
                out,
                "<span class=\"w-text secondary numeric\">{} / {total}</span>",
                props.current.unwrap_or(0) + 1
            );
        }
        out.push_str("</div>");
    }
}

impl WebRender for GuidedPage {
    fn render_web(props: GuidedPageProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<section class=\"w-guided-page\"");
        ctx.write_key_attr(out);
        out.push('>');
        if let Some(stage) = props.stage.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(
                out,
                "<h1 class=\"w-text role-title\">{}</h1>",
                escape(stage)
            );
        }
        if ctx.has_part("notice") {
            ctx.render_part("notice", out);
        }
        if ctx.has_part("body") {
            out.push_str("<div class=\"w-guided-body\">");
            ctx.render_part("body", out);
            out.push_str("</div>");
        }
        if ctx.has_part("actions") {
            out.push_str("<div class=\"w-guided-actions\">");
            ctx.render_part("actions", out);
            out.push_str("</div>");
        }
        out.push_str("</section>");
    }
}
