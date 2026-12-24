//! Co-located Web (semantic HTML) renderers for all 16 described components in
//! `tilo-ui-window-widgets`.

use std::fmt::Write as _;

use tilo_ui_base::component::{WebRender, WebRenderCtx};
use tilo_ui_base::page_css::escape;

use crate::swapped::SwappedProps;
use crate::{
    Board, BoardProps, ChromeBody, ChromeProps, DeclaredRail, DisclosureBand, DisclosureBandProps,
    Docked, DockedProps, DrawnWindow, DrawnWindowProps, FollowFrame, FollowFrameProps, Fullscreen,
    FullscreenProps, Magnify, MagnifyProps, PagePreview, PagePreviewProps, PageSidebarProps,
    PageSlide, PageSlideProps, PeerPointers, PeerPointersProps, Rule, RuleProps, Stage, StageProps,
    Swapped, WindowPreview, WindowPreviewProps,
};

impl WebRender for Board {
    fn render_web(props: BoardProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<div class=\"w-board\" role=\"region\"");
        ctx.write_key_attr(out);
        if let Some(n) = props.name.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(n));
        }
        out.push('>');
        if ctx.has_part("lists") || ctx.has_part("") {
            ctx.render_part("lists", out);
        } else {
            for list in &props.lists {
                let _ = write!(
                    out,
                    "<section class=\"w-board-col\" data-k=\"{}\"><header class=\"w-board-col-head\">{}</header></section>",
                    escape(&list.key),
                    escape(list.title.as_deref().unwrap_or(""))
                );
            }
        }
        out.push_str("</div>");
    }
}

impl WebRender for ChromeBody {
    fn render_web(props: ChromeProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let edge = match props.edge.unwrap_or_default() {
            crate::ChromeEdge::Top => "top",
            crate::ChromeEdge::Bottom => "bottom",
            crate::ChromeEdge::Leading => "leading",
            crate::ChromeEdge::Trailing => "trailing",
        };
        let shape = if props.shape == Some(crate::ChromeShape::Rounded) {
            " rounded"
        } else {
            ""
        };
        let _ = write!(
            out,
            "<div class=\"w-chrome-body{shape}\" data-edge=\"{edge}\""
        );
        if props.selected {
            out.push_str(" data-selected");
        }
        if props.reserve {
            out.push_str(" data-reserve");
        }
        if props.bare {
            out.push_str(" data-bare");
        }
        if props.material == Some(tilo_ui_base::tokens::ChromeMaterial::Glass) {
            out.push_str(" data-glass");
        }
        ctx.write_key_attr(out);
        if let Some(n) = props.name.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(n));
        }
        out.push('>');
        ctx.render_part("body", out);
        out.push_str("</div>");
    }
}

impl WebRender for DisclosureBand {
    fn render_web(_props: DisclosureBandProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<div class=\"w-disclosure-band\"");
        ctx.write_key_attr(out);
        out.push('>');
        ctx.render_part("content", out);
        out.push_str("</div>");
    }
}

impl WebRender for Docked {
    fn render_web(props: DockedProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<div class=\"w-docked\"");
        if props.centre {
            out.push_str(" data-centre");
        }
        ctx.write_key_attr(out);
        out.push('>');
        out.push_str("<div class=\"w-docked-content\">");
        ctx.render_part("content", out);
        out.push_str("</div>");
        if ctx.has_part("foot") {
            out.push_str("<div class=\"w-docked-foot\">");
            ctx.render_part("foot", out);
            out.push_str("</div>");
        }
        out.push_str("</div>");
    }
}

impl WebRender for DrawnWindow {
    fn render_web(_props: DrawnWindowProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<div class=\"w-drawn-window\"");
        ctx.write_key_attr(out);
        out.push('>');
        ctx.render_part("body", out);
        out.push_str("</div>");
    }
}

impl WebRender for FollowFrame {
    fn render_web(props: FollowFrameProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let _ = write!(
            out,
            "<div class=\"w-follow-frame\" style=\"border-color:{}\"",
            escape(&props.colour)
        );
        ctx.write_key_attr(out);
        out.push_str("></div>");
    }
}

impl WebRender for Fullscreen {
    fn render_web(props: FullscreenProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        if !props.showing {
            return;
        }
        out.push_str("<div class=\"w-fullscreen\"");
        ctx.write_key_attr(out);
        if let Some(n) = props.name.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(n));
        }
        out.push('>');
        ctx.render_part("body", out);
        out.push_str("</div>");
    }
}

impl WebRender for Magnify {
    fn render_web(props: MagnifyProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let scale = props.scale.unwrap_or(1.0).clamp(0.75, 2.5);
        let zoom = if props.growth.is_some() {
            0.0
        } else {
            props.zoom.clamp(0.0, 3.0)
        };
        let axis = if props.axis == Some(crate::magnify::MagnifyAxis::Vertical) {
            " vertical"
        } else {
            ""
        };
        let tiled = if props.tile.is_some() { " tiled" } else { "" };
        let _ = write!(
            out,
            "<div class=\"w-magnify{tiled}{axis}\" style=\"zoom:{scale};--grow:{zoom};"
        );
        if let Some(growth) = props.growth {
            let _ = write!(out, "transform:scale({});", 1.0 + growth.clamp(0.0, 3.0));
        }
        if let Some(identity) = &props.tile {
            tilo_ui_base::icons::tile::write_stops(out, identity);
        }
        out.push('"');
        ctx.write_key_attr(out);
        // A computed run can reuse a slot for another app as windows close.
        if let Some(identity) = &props.tile {
            let _ = write!(out, r#" data-dock-art="{}""#, escape(identity));
        }
        if let Some(name) = props.keep.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(out, r#" data-keep="{}""#, escape(name));
        }
        if props.active {
            out.push_str(" data-active");
        }
        if zoom == 0.0 {
            out.push_str(" data-fixed");
        }
        let destination = props.destination.as_deref().filter(|s| !s.is_empty());
        if let Some(target) = destination {
            let _ = write!(out, r#" data-landing="{}""#, escape(target));
        }
        out.push('>');
        ctx.render_part("body", out);
        if destination.is_some() && props.tile.is_some() {
            out.push_str(r#"<span class="w-dock-miniature" aria-hidden="true">"#);
            if let Some(key) = props
                .preview
                .as_deref()
                .filter(|key| Some(*key) == destination)
            {
                window_picture(out, key);
            }
            out.push_str("</span>");
        }
        out.push_str("</div>");
    }
}

impl WebRender for PagePreview {
    fn render_web(props: PagePreviewProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<div class=\"w-page-preview\"");
        ctx.write_key_attr(out);
        let _ = write!(
            out,
            "><span>{}</span><span class=\"w-text secondary numeric\">{} / {}</span></div>",
            escape(&props.label),
            props.page,
            props.page_count
        );
    }
}

impl WebRender for DeclaredRail {
    fn render_web(props: PageSidebarProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<aside class=\"w-page-rail\"");
        ctx.write_key_attr(out);
        out.push('>');
        if let Some(h) = props.header.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(out, "<div class=\"w-nav-pane-head\">{}</div>", escape(h));
        }
        for i in 0..props.count.max(0) {
            let active = if i == props.current { " selected" } else { "" };
            let _ = write!(
                out,
                "<button type=\"button\" class=\"w-page-thumb{active}\" data-a=\"fire\" data-ev=\"select\" data-k=\"{}\" data-val=\"{i}\">{}</button>",
                escape(ctx.key()),
                i + 1
            );
        }
        out.push_str("</aside>");
    }
}

impl WebRender for PageSlide {
    fn render_web(_props: PageSlideProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<div class=\"w-page-slide\"");
        ctx.write_key_attr(out);
        out.push('>');
        ctx.render_part("page", out);
        out.push_str("</div>");
    }
}

impl WebRender for PeerPointers {
    fn render_web(_props: PeerPointersProps, _ctx: &mut WebRenderCtx<'_>, _out: &mut String) {
        // Peer cursor overlay is rendered by the live multiplayer layer.
    }
}

impl WebRender for Rule {
    fn render_web(props: RuleProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<hr class=\"w-rule\"");
        ctx.write_key_attr(out);
        if let Some(l) = props.label.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(l));
        }
        out.push('>');
    }
}

impl WebRender for Stage {
    fn render_web(props: StageProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<div class=\"w-stage\"");
        ctx.write_key_attr(out);
        if let Some(n) = props.name.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(n));
        }
        out.push('>');
        ctx.render_default_children(out);
        out.push_str("</div>");
    }
}

impl WebRender for Swapped {
    fn render_web(props: SwappedProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<div class=\"w-swapped\"");
        ctx.write_key_attr(out);
        if let Some(name) = props.name {
            let _ = write!(out, r#" role="group" aria-label="{}""#, escape(&name));
        }
        if let Some(shown) = props.shown {
            use tilo_ui_base::motion::{SWAP, Transient};
            let motion = props.motion.unwrap_or_default().over(ctx.theme().motion());
            let duration = Transient::enter_time(SWAP, motion).as_millis();
            let _ = write!(
                out,
                r#" data-swap="{}" data-swap-ms="{duration}""#,
                escape(&shown)
            );
        }
        out.push('>');
        ctx.render_part("body", out);
        out.push_str("</div>");
    }
}

// The host paints only windows the session still offers. An empty canvas
// leaves the shell's fallback visible, including its withheld indicator.
fn window_picture(out: &mut String, key: &str) {
    let _ = write!(
        out,
        r#"<canvas class="w-window-picture" data-window-picture="{}" width="320" height="200" aria-hidden="true"></canvas>"#,
        escape(key)
    );
}

impl WebRender for WindowPreview {
    fn render_web(props: WindowPreviewProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<div class=\"w-window-preview\"");
        ctx.write_key_attr(out);
        out.push('>');
        window_picture(out, &props.window);
        out.push_str("</div>");
    }
}
