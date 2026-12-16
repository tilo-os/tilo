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
        out.push_str("<input type=\"search\" class=\"w-input\" data-a=\"edit\"");
        ctx.write_key_attr(out);
        let _ = write!(out, " value=\"{}\" placeholder=\"Find…\">", escape(&query));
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
        if !props.steps.is_empty() {
            out.push_str(r#"<ol class="w-guided-steps">"#);
            for (index, label) in props.steps.iter().enumerate() {
                let current = props.current.and_then(|n| usize::try_from(n).ok());
                out.push_str("<li><button type=\"button\"");
                if current == Some(index) {
                    out.push_str(r#" aria-current="step""#);
                }
                if ctx.has_event("station") && current.is_some_and(|n| index < n) {
                    ctx.write_event_attrs("station", out);
                    let _ = write!(out, r#" data-ev-int="{index}""#);
                } else {
                    out.push_str(" disabled");
                }
                let _ = write!(out, ">{}</button></li>", escape(label));
            }
            out.push_str("</ol>");
        } else if props.stage.is_some() || props.position.is_some() || props.progress.is_some() {
            out.push_str(r#"<header class="w-guided-head">"#);
            let stage = props.stage.as_deref().unwrap_or_default();
            let _ = write!(
                out,
                "<strong>{}</strong><span>{}</span>",
                escape(stage),
                escape(props.position.as_deref().unwrap_or_default())
            );
            if let Some(progress) = props.progress {
                let percent = progress.clamp(0., 1.) * 100.;
                let _ = write!(
                    out,
                    r#"<div class="w-progress-track" role="progressbar" aria-label="{}" aria-valuenow="{percent:.0}"><div class="w-progress-fill" style="width:{percent}%"></div></div>"#,
                    escape(props.progress_name.as_deref().unwrap_or(stage))
                );
            }
            out.push_str("</header>");
        }
        if ctx.has_part("body") {
            out.push_str(r#"<div class="w-guided-body""#);
            if let Some(label) = props.scroll_label {
                let _ = write!(
                    out,
                    r#" role="region" aria-label="{}" tabindex="0""#,
                    escape(&label)
                );
            }
            out.push('>');
            ctx.render_part("body", out);
            out.push_str("</div>");
        }
        ctx.render_part("notice", out);
        if ctx.has_part("actions") {
            out.push_str("<div class=\"w-guided-actions\">");
            ctx.render_part("actions", out);
            out.push_str("</div>");
        }
        out.push_str("</section>");
    }
}
