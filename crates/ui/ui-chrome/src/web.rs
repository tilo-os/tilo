//! Co-located Web (semantic HTML) renderers for every described component in `tilo-ui-chrome`.

use std::fmt::Write as _;

use tilo_ui_base::component::{WebRender, WebRenderCtx};
use tilo_ui_base::page_css::escape;

use crate::widget::{
    Breadcrumb, BreadcrumbProps, EmojiPickerButton, EmojiPickerProps, Quote, QuoteProps,
    ReactionStripWidget, ReactionsProps, TabStrip, TabStripProps, WindowFrame, WindowFrameProps,
};

impl WebRender for Breadcrumb {
    fn render_web(props: BreadcrumbProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<nav class=\"w-breadcrumb\" aria-label=\"Breadcrumb\"");
        ctx.write_key_attr(out);
        out.push('>');
        for (i, seg) in props.segments.iter().enumerate() {
            if i > 0 {
                let _ = write!(
                    out,
                    "<span class=\"w-bc-sep\" aria-hidden=\"true\">{}</span>",
                    ctx.icon_svg(tilo_ui_base::icons::Icon::ChevronRight)
                );
            }
            let current = i + 1 == props.segments.len();
            if current {
                let _ = write!(
                    out,
                    "<span class=\"w-bc-seg current\" aria-current=\"page\">{}</span>",
                    escape(&seg.label)
                );
            } else {
                let _ = write!(
                    out,
                    "<button type=\"button\" class=\"w-bc-seg\" data-a=\"fire\" data-ev=\"activate\" data-k=\"{}\">{}</button>",
                    escape(&seg.key),
                    escape(&seg.label)
                );
            }
        }
        out.push_str("</nav>");
    }
}

impl WebRender for ReactionStripWidget {
    fn render_web(props: ReactionsProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<div class=\"w-reactions\"");
        ctx.write_key_attr(out);
        out.push('>');
        for (emoji, people) in &props.reactions {
            if people.is_empty() {
                continue;
            }
            let _ = write!(
                out,
                "<button type=\"button\" class=\"w-reaction\" data-a=\"fire\" data-ev=\"toggle\" data-k=\"{}\" data-val=\"{}\">{} <span>{}</span></button>",
                escape(ctx.key()),
                escape(emoji),
                escape(emoji),
                people.len()
            );
        }
        for (i, emoji) in props.emoji.iter().enumerate() {
            let count = props.by.get(i).map_or(1, Vec::len);
            let _ = write!(
                out,
                "<button type=\"button\" class=\"w-reaction\" data-a=\"fire\" data-ev=\"toggle\" data-k=\"{}\" data-val=\"{}\">{} <span>{}</span></button>",
                escape(ctx.key()),
                escape(emoji),
                escape(emoji),
                count
            );
        }
        out.push_str("</div>");
    }
}

impl WebRender for EmojiPickerButton {
    fn render_web(props: EmojiPickerProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let label = props.label.as_deref().unwrap_or("Add reaction");
        let _ = write!(
            out,
            "<button type=\"button\" class=\"w-btn plain icon-only\" aria-label=\"{}\" title=\"{}\"",
            escape(label),
            escape(label)
        );
        ctx.write_key_attr(out);
        ctx.write_event_attrs("pick", out);
        let _ = write!(
            out,
            ">{}</button>",
            ctx.icon_svg(tilo_ui_base::icons::Icon::SmilePlus)
        );
    }
}

impl WebRender for Quote {
    fn render_web(props: QuoteProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<blockquote class=\"w-quote\"");
        ctx.write_key_attr(out);
        if ctx.has_event("activate") {
            ctx.write_event_attrs("activate", out);
        }
        out.push('>');
        if let Some(author) = props.author.as_ref() {
            let _ = write!(
                out,
                "<div class=\"w-quote-author\">{}</div>",
                escape(&author.name)
            );
        }
        let _ = write!(
            out,
            "<div class=\"w-quote-body\">{}</div>",
            escape(&props.excerpt)
        );
        if let Some(cap) = props.caption.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(out, "<div class=\"w-quote-cap\">{}</div>", escape(cap));
        }
        out.push_str("</blockquote>");
    }
}

impl WebRender for TabStrip {
    fn render_web(props: TabStripProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<div class=\"w-tab-strip\" role=\"tablist\"");
        ctx.write_key_attr(out);
        out.push('>');
        for tab in &props.tabs {
            let active = props
                .active
                .as_ref()
                .zip(tab.item.as_ref())
                .is_some_and(|(a, b)| a == b);
            let cls = if active { "w-tab active" } else { "w-tab" };
            let _ = write!(
                out,
                "<button type=\"button\" class=\"{cls}\" role=\"tab\" aria-selected=\"{active}\" data-a=\"fire\" data-ev=\"activate\" data-k=\"{}\">{}</button>",
                escape(&tab.key),
                escape(tab.title.as_deref().unwrap_or(&tab.key))
            );
        }
        out.push_str("</div>");
    }
}

impl WebRender for WindowFrame {
    fn render_web(props: WindowFrameProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let focused = if props.focused { " focused" } else { "" };
        let edge = if props.controls_leading {
            " controls-leading"
        } else {
            ""
        };
        let _ = write!(out, "<section class=\"w-window-frame{focused}{edge}\"");
        ctx.write_key_attr(out);
        if props.leaving {
            out.push_str(" inert");
            let _ = write!(
                out,
                r#" data-flight-to="{}""#,
                escape(props.destination.as_deref().unwrap_or_default())
            );
            if let [x, y] = props.control.as_slice() {
                let _ = write!(out, r#" data-control-point="{x},{y}""#);
            }
            if ctx.has_event("departed") {
                out.push_str(" data-departed");
            }
        }
        out.push('>');
        if !props.bar_in_shell
            && (props.name.is_some() || ctx.has_part("tabs") || ctx.has_part("controls"))
        {
            out.push_str(r#"<header class="w-window-bar""#);
            if props.carries.is_some() {
                let _ = write!(out, r#" data-carries="{}""#, escape(ctx.key()));
            }
            if ctx.has_event("press") {
                ctx.write_event_attrs("press", out);
            }
            out.push('>');
            if props.controls_leading && ctx.has_part("controls") {
                ctx.render_part("controls", out);
            }
            if let Some(name) = props.name.as_deref().filter(|s| !s.is_empty()) {
                let _ = write!(
                    out,
                    "<span class=\"w-window-title\">{}</span>",
                    escape(name)
                );
            }
            if ctx.has_part("tabs") {
                ctx.render_part("tabs", out);
            }
            if !props.controls_leading && ctx.has_part("controls") {
                ctx.render_part("controls", out);
            }
            out.push_str("</header>");
        }
        out.push_str("<div class=\"w-window-body\">");
        ctx.render_part("body", out);
        out.push_str("</div></section>");
    }
}
