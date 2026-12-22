//! Co-located Web (semantic HTML) and Android (`PlatformNode` IR) renderers for [`NavShell`].

use std::fmt::Write as _;

use tilo_ui_base::component::{
    AndroidRender, PlatformNode, PlatformRenderCtx, WebRender, WebRenderCtx,
};
use tilo_ui_base::i18n::I18nManager;
use tilo_ui_base::page_css::escape;

use crate::{NavShell, NavShellProps};

impl WebRender for NavShell {
    fn render_web(props: NavShellProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let has_sidebar = ctx.has_part("sidebar");
        let has_overview = ctx.has_part("overview") && !props.nothing_listed;
        let has_content = ctx.has_part("content");
        let overview_only = has_overview && !has_content;
        let has_inspector = ctx.has_part("inspector")
            && !props.nothing_listed
            && props.inspector_open != Some(false);
        let mut commands = String::new();
        if ctx.has_part("menu") {
            ctx.render_part("menu", &mut commands);
        }
        let has_actions = ctx.has_part("actions") || !commands.is_empty();
        let has_leading = ctx.has_part("leading");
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
        if overview_only {
            cls.push_str(" overview-only");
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

        if has_sidebar || has_inspector {
            out.push_str(
                "<div class=\"w-drawer-backdrop\" data-drawer-close=\"true\" aria-hidden=\"true\"></div>",
            );
        }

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
                if has_sidebar && overview_only {
                    let _ = write!(
                        out,
                        "<button type=\"button\" class=\"w-btn plain icon-only w-sidebar-toggle\" \
                         data-a=\"toggle_sidebar\" aria-label=\"Toggle sidebar\">{}</button>",
                        ctx.icon_svg(tilo_ui_base::icons::Icon::PanelLeft)
                    );
                }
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
                    header_actions(ctx, "overview_actions", false, "", out);
                    out.push_str("</div>");
                }
                out.push_str("</div>");
            }
            out.push_str("<div class=\"w-nav-pane-body\">");
            ctx.render_part("overview", out);
            out.push_str("</div></section>");
        }

        // 3. Main content column
        if overview_only {
            out.push_str("<main class=\"w-nav-main\" data-empty=\"1\">");
        } else {
            out.push_str("<main class=\"w-nav-main\">");
        }
        let show_head = has_overview && has_content
            || props.title.is_some()
            || has_leading
            || props.can_go_back
            || props.page
            || has_actions
            || (has_sidebar && compact)
            || has_inspector;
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
            if has_overview && has_content && !props.can_go_back && !props.page {
                let destination = props
                    .overview_title
                    .as_deref()
                    .filter(|t| !t.is_empty())
                    .unwrap_or("Back");
                let _ = write!(
                    out,
                    r#"<button type="button" class="w-btn plain icon-only w-list-back" aria-label="{}">{}</button>"#,
                    escape(destination),
                    ctx.icon_svg(tilo_ui_base::icons::Icon::ChevronLeft)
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
                props
                    .title_short
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .or(props.title.as_deref())
            } else {
                props.title.as_deref()
            };
            if let Some(t) = title.filter(|s| !has_leading && !s.is_empty()) {
                let _ = write!(out, "<h1 class=\"w-nav-title\">{}</h1>", escape(t));
            }
            if let Some(cnt) = props.count
                && cnt > 0
            {
                let _ = write!(out, "<span class=\"w-badge tone-neutral\">{cnt}</span>");
            }
            out.push_str("</div>");
            if has_leading {
                ctx.render_part("leading", out);
            }
            if has_actions {
                out.push_str(if has_leading {
                    r#"<div class="w-nav-actions" data-leading>"#
                } else {
                    r#"<div class="w-nav-actions">"#
                });
                header_actions(ctx, "actions", compact, &commands, out);
                out.push_str("</div>");
            }
            if has_inspector {
                let _ = write!(
                    out,
                    r#"<button type="button" class="w-btn plain icon-only w-inspector-toggle" data-a="toggle_inspector" aria-expanded="false" aria-label="{}">{}</button>"#,
                    escape(&I18nManager::lookup_plain("window-toolbar-show-inspector")),
                    ctx.icon_svg(tilo_ui_base::icons::Icon::PanelRight)
                );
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
        if has_content {
            ctx.render_part("content", out);
        } else {
            ctx.render_default_children(out);
        }
        out.push_str("</div></main>");

        // 4. Inspector column
        if has_inspector {
            let requested = if props.inspector_open == Some(true) {
                " data-inspector-requested"
            } else {
                ""
            };
            let placement = match props.inspector_collapse {
                crate::InspectorCollapse::Sheet => "sheet",
                crate::InspectorCollapse::Drawer => "drawer",
            };
            let _ = write!(
                out,
                r#"<aside class="w-nav-inspector" aria-label="Inspector" data-placement="{placement}"{requested}><div class="w-inspector-handle"><button type="button" class="w-btn plain icon-only" data-drawer-close="true" aria-label="{}">{}</button></div>"#,
                escape(&I18nManager::lookup_plain("window-toolbar-hide-inspector")),
                ctx.icon_svg(tilo_ui_base::icons::Icon::X)
            );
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

/// Render the same action menu on a page header or navigation group.
pub fn web_overflow_menu(out: &mut String, items: impl FnOnce(&mut String)) {
    let _ = write!(
        out,
        "<details class=\"w-overflow-menu\">\
                             <summary class=\"w-btn plain icon-only\" aria-label=\"More actions\" title=\"More actions\">{}</summary>\
                             <div class=\"w-menu-popup\" role=\"menu\">",
        tilo_ui_base::icons::glyph_svg(tilo_ui_base::icons::Icon::MoreHorizontal)
    );
    items(out);
    out.push_str("</div></details>");
}

fn header_actions(
    ctx: &mut WebRenderCtx<'_>,
    part: &str,
    compact: bool,
    commands: &str,
    out: &mut String,
) {
    let mut actions_html = String::new();
    ctx.render_part(part, &mut actions_html);
    let items = split_action_items(&actions_html);
    if items.is_empty() {
        out.push_str(&actions_html);
    }
    {
        // Keep primary calls-to-action, segmented view switchers (`tablist`), and
        // compact icon-only utilities inline; fold secondary root verbs (such as
        // Export…, Copy link, or pane-irrelevant root actions) into the overflow menu.
        let max_inline = if compact { 1 } else { 3 };
        let mut inline_items: Vec<&str> = Vec::new();
        let mut overflow_items: Vec<&str> = Vec::new();
        for item in items {
            if item.starts_with(r#"<details class="w-menu-group">"#) {
                overflow_items.push(item);
                continue;
            }
            let is_inline_eligible = item.contains("class=\"w-btn primary")
                || item.contains("role=\"tablist\"")
                || item.contains("class=\"w-seg\"")
                || (!compact && item.contains("icon-only"));
            // The catch-up opens its own popover. Nesting it inside More
            // would close its anchor as soon as its button is pressed.
            if item.starts_with(r#"<div class="w-menu-wrap w-catch-up"#) {
                out.push_str(item);
            } else if is_inline_eligible && inline_items.len() < max_inline {
                inline_items.push(item);
            } else {
                overflow_items.push(item);
            }
        }
        for item in inline_items {
            out.push_str(item);
        }
        if !commands.is_empty() || !overflow_items.is_empty() {
            web_overflow_menu(out, |out| {
                out.push_str(commands);
                if !commands.is_empty() && !overflow_items.is_empty() {
                    out.push_str(r#"<div class="w-menu-sep" role="separator"></div>"#);
                }
                for item in overflow_items {
                    out.push_str(item);
                }
            });
        }
    }
}

/// Split rendered header actions into top-level HTML elements so the first few can stand inline
/// in `.w-nav-actions` and the rest overflow into `.w-overflow-menu`. If the actions were wrapped
/// in a single layout container (`<div class="w-row"...>` or `<div class="w-box"...>`), unwrap it
/// once so individual buttons are counted cleanly.
fn split_action_items(html: &str) -> Vec<&str> {
    let mut items = split_top_level_elements(html);
    if items.len() == 1 {
        let single = items[0].trim();
        if (single.starts_with("<div class=\"w-row\"")
            || single.starts_with("<div class=\"w-box\"")
            || single.starts_with("<div class=\"w-col\""))
            && single.ends_with("</div>")
            && let Some(open_end) = single.find('>')
            && let Some(inner) = single.get(open_end + 1..single.len().saturating_sub(6))
        {
            let unwrapped = split_top_level_elements(inner);
            if unwrapped.len() > 1 {
                items = unwrapped;
            }
        }
    }
    items
}

fn split_top_level_elements(html: &str) -> Vec<&str> {
    let bytes = html.as_bytes();
    let len = bytes.len();
    let mut out = Vec::new();
    let mut i = 0;
    while i < len {
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len {
            break;
        }
        if bytes[i] != b'<' {
            let start = i;
            while i < len && bytes[i] != b'<' {
                i += 1;
            }
            let chunk = html.get(start..i).unwrap_or("").trim();
            if !chunk.is_empty() {
                out.push(chunk);
            }
            continue;
        }
        let start = i;
        let mut depth: usize = 0;
        while i < len {
            if bytes[i] == b'<' {
                let is_close = i + 1 < len && bytes[i + 1] == b'/';
                let name_start = if is_close { i + 2 } else { i + 1 };
                let mut name_end = name_start;
                while name_end < len
                    && (bytes[name_end].is_ascii_alphanumeric() || bytes[name_end] == b'-')
                {
                    name_end += 1;
                }
                let tag = html.get(name_start..name_end).unwrap_or("");
                let mut j = name_end;
                let mut in_quote: u8 = 0;
                while j < len {
                    let b = bytes[j];
                    if in_quote != 0 {
                        if b == in_quote {
                            in_quote = 0;
                        }
                    } else if b == b'"' || b == b'\'' {
                        in_quote = b;
                    } else if b == b'>' {
                        break;
                    }
                    j += 1;
                }
                let self_closing = j > 0 && bytes[j.saturating_sub(1)] == b'/';
                let is_void = matches!(
                    tag,
                    "input"
                        | "img"
                        | "br"
                        | "hr"
                        | "meta"
                        | "link"
                        | "source"
                        | "path"
                        | "circle"
                        | "rect"
                        | "line"
                        | "polygon"
                        | "polyline"
                );
                i = (j + 1).min(len);
                if is_close {
                    depth = depth.saturating_sub(1);
                } else if !self_closing && !is_void {
                    depth += 1;
                }
                if depth == 0 {
                    break;
                }
            } else {
                i += 1;
            }
        }
        let elem = html.get(start..i).unwrap_or("").trim();
        if !elem.is_empty() {
            out.push(elem);
        }
    }
    out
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
            .part("leading", ctx.render_part("leading"))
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
