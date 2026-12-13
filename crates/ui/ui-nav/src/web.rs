//! Co-located Web (semantic HTML) and Android (`PlatformNode` IR) renderers for [`NavShell`].

use std::fmt::Write as _;

use tilo_ui_base::component::{
    AndroidRender, PlatformNode, PlatformRenderCtx, WebRender, WebRenderCtx,
};
use tilo_ui_base::page_css::escape;

use crate::{NavShell, NavShellProps};

impl WebRender for NavShell {
    fn render_web(props: NavShellProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let has_sidebar = ctx.has_part("sidebar");
        let has_overview = ctx.has_part("overview") && !props.nothing_listed;
        let has_inspector = ctx.has_part("inspector") && !props.nothing_listed;
        let has_actions = ctx.has_part("actions");
        let has_sidebar_actions = ctx.has_part("sidebar_actions");
        let has_overview_actions = ctx.has_part("overview_actions");
        let has_band = ctx.has_part("band");

        let (vw, _) = ctx.viewport();
        let compact = vw < 768;
        let medium = vw < 1100;

        let mut cls = String::from("w-nav-shell");
        if has_sidebar {
            cls.push_str(" has-sidebar");
        }
        if has_overview {
            cls.push_str(" has-overview");
        }
        if has_inspector {
            cls.push_str(" has-inspector");
        }
        if compact {
            cls.push_str(" compact");
        } else if medium {
            cls.push_str(" medium");
        }

        let _ = write!(out, "<div class=\"{cls}\"");
        ctx.write_key_attr(out);
        if props.sidebar_open == Some(false) {
            out.push_str(" data-sidebar-collapsed=\"1\"");
        }
        out.push('>');

        out.push_str("<div class=\"w-nav-columns\">");

        // 1. Sidebar column
        if has_sidebar {
            out.push_str("<aside class=\"w-nav-sidebar\" aria-label=\"Sidebar\">");
            if props.sidebar_title.is_some() || has_sidebar_actions {
                out.push_str("<div class=\"w-nav-pane-head\">");
                if let Some(st) = props.sidebar_title.as_deref().filter(|s| !s.is_empty()) {
                    let _ = write!(
                        out,
                        "<span class=\"w-nav-pane-title\">{}</span>",
                        escape(st)
                    );
                }
                if has_sidebar_actions {
                    out.push_str("<div class=\"w-nav-pane-actions\">");
                    ctx.render_part("sidebar_actions", out);
                    out.push_str("</div>");
                }
                out.push_str("</div>");
            }
            out.push_str("<div class=\"w-nav-pane-body\">");
            ctx.render_part("sidebar", out);
            out.push_str("</div></aside>");
        }

        // 2. Overview column
        if has_overview {
            out.push_str("<section class=\"w-nav-overview\" aria-label=\"Overview\">");
            if props.overview_title.is_some()
                || props.overview_count.is_some()
                || has_overview_actions
            {
                out.push_str("<div class=\"w-nav-pane-head\">");
                out.push_str("<div class=\"w-nav-pane-title-wrap\">");
                if let Some(ot) = props.overview_title.as_deref().filter(|s| !s.is_empty()) {
                    let _ = write!(
                        out,
                        "<span class=\"w-nav-pane-title\">{}</span>",
                        escape(ot)
                    );
                }
                if let Some(cnt) = props.overview_count
                    && cnt > 0
                {
                    let _ = write!(out, "<span class=\"w-badge tone-neutral\">{cnt}</span>");
                }
                out.push_str("</div>");
                if has_overview_actions {
                    out.push_str("<div class=\"w-nav-pane-actions\">");
                    ctx.render_part("overview_actions", out);
                    out.push_str("</div>");
                }
                out.push_str("</div>");
            }
            out.push_str("<div class=\"w-nav-pane-body\">");
            ctx.render_part("overview", out);
            out.push_str("</div></section>");
        }

        // 3. Main content column
        out.push_str("<main class=\"w-nav-main\">");
        let show_head = props.title.is_some()
            || props.can_go_back
            || props.page
            || has_actions
            || (has_sidebar && compact);
        if show_head {
            out.push_str("<header class=\"w-nav-head\">");
            out.push_str("<div class=\"w-nav-head-lead\">");
            if has_sidebar {
                let _ = write!(
                    out,
                    "<button type=\"button\" class=\"w-btn plain icon-only w-sidebar-toggle\" \
                     data-a=\"toggle_sidebar\" aria-label=\"Toggle sidebar\">{}</button>",
                    ctx.icon_svg(tilo_ui_base::icons::Icon::PanelLeft)
                );
            }
            if props.can_go_back || props.page {
                out.push_str("<button type=\"button\" class=\"w-btn plain\"");
                if ctx.has_event("back") {
                    ctx.write_event_attrs("back", out);
                } else {
                    out.push_str(" data-a=\"back\"");
                }
                let _ = write!(
                    out,
                    " aria-label=\"Back\">{}<span>Back</span></button>",
                    ctx.icon_svg(tilo_ui_base::icons::Icon::ChevronLeft)
                );
            }
            let title = if compact {
                props.title_short.as_deref().or(props.title.as_deref())
            } else {
                props.title.as_deref()
            };
            if let Some(t) = title.filter(|s| !s.is_empty()) {
                let _ = write!(out, "<h1 class=\"w-nav-title\">{}</h1>", escape(t));
            }
            if let Some(cnt) = props.count
                && cnt > 0
            {
                let _ = write!(out, "<span class=\"w-badge tone-neutral\">{cnt}</span>");
            }
            out.push_str("</div>");
            if has_actions {
                let _ = write!(
                    out,
                    "<div class=\"w-nav-actions\">\
                     <details class=\"w-overflow-menu\">\
                     <summary class=\"w-btn plain icon-only\" aria-label=\"More actions\" title=\"More actions\">{}</summary>\
                     <div class=\"w-menu-popup\" role=\"menu\">",
                    ctx.icon_svg(tilo_ui_base::icons::Icon::MoreHorizontal)
                );
                ctx.render_part("actions", out);
                out.push_str("</div></details></div>");
            }
            out.push_str("</header>");
        }
        let kind_attr = match props.content_kind {
            tilo_ui_base::widget::ContentKind::List => "list",
            tilo_ui_base::widget::ContentKind::Reading => "reading",
            tilo_ui_base::widget::ContentKind::Page => "page",
            tilo_ui_base::widget::ContentKind::Grid => "grid",
            tilo_ui_base::widget::ContentKind::Document => "document",
            tilo_ui_base::widget::ContentKind::Canvas => "canvas",
        };
        let _ = write!(
            out,
            "<div class=\"w-nav-content\" data-kind=\"{kind_attr}\">"
        );
        if ctx.has_part("content") {
            ctx.render_part("content", out);
        } else {
            ctx.render_default_children(out);
        }
        out.push_str("</div></main>");

        // 4. Inspector column
        if has_inspector {
            out.push_str("<aside class=\"w-nav-inspector\" aria-label=\"Inspector\">");
            ctx.render_part("inspector", out);
            out.push_str("</aside>");
        }

        out.push_str("</div>"); // .w-nav-columns

        if has_band {
            out.push_str("<div class=\"w-nav-band\">");
            ctx.render_part("band", out);
            out.push_str("</div>");
        }
        out.push_str("</div>");
    }
}

impl AndroidRender for NavShell {
    fn render_android(props: NavShellProps, ctx: &mut PlatformRenderCtx<'_>) -> PlatformNode {
        let mut node = PlatformNode::new("tilo.android.NavShell", ctx.key())
            .flag("canGoBack", props.can_go_back)
            .flag("page", props.page)
            .flag("nothingListed", props.nothing_listed)
            .part("sidebar", ctx.render_part("sidebar"))
            .part("overview", ctx.render_part("overview"))
            .part("content", ctx.render_part("content"))
            .part("actions", ctx.render_part("actions"))
            .part("inspector", ctx.render_part("inspector"))
            .part("band", ctx.render_part("band"));
        if let Some(title) = props.title {
            node = node.text("title", title);
        }
        if ctx.has_event("back") {
            node = node.event("back");
        }
        node
    }
}
