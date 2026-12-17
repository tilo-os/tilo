//! Co-located Web (semantic HTML) renderers for [`SearchButton`], [`DescribedActivityTimeline`],
//! and the optional `WebView`.

use std::fmt::Write as _;

use tilo_ui_base::component::{WebRender, WebRenderCtx};
use tilo_ui_base::icons::Icon;
use tilo_ui_base::page_css::escape;

use crate::search::{SearchButton, SearchButtonProps};
use crate::widget::{ActivityTimelineProps, DescribedActivityTimeline};
#[cfg(feature = "webview")]
use crate::widget::{WebView, WebViewProps};

impl WebRender for SearchButton {
    fn render_web(props: SearchButtonProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let label = props.label.as_deref().unwrap_or("Search");
        let _ = write!(
            out,
            "<button type=\"button\" class=\"w-btn plain icon-only\" aria-label=\"{}\" title=\"{}\" data-a=\"search\"",
            escape(label),
            escape(label)
        );
        ctx.write_key_attr(out);
        out.push('>');
        out.push_str(&ctx.icon_svg(Icon::Search));
        out.push_str("</button>");
    }
}

impl WebRender for DescribedActivityTimeline {
    fn render_web(props: ActivityTimelineProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<div class=\"w-activity-timeline\"");
        ctx.write_key_attr(out);
        out.push('>');
        if props.entries.is_empty() {
            out.push_str("<div class=\"w-timeline-empty\">No activity yet</div>");
        } else {
            for entry in &props.entries {
                let _ = write!(
                    out,
                    "<div class=\"w-activity-entry\"><span class=\"w-activity-summary\">{}</span></div>",
                    escape(&entry.summary)
                );
            }
        }
        out.push_str("</div>");
    }
}

#[cfg(feature = "webview")]
impl WebRender for WebView {
    fn render_web(props: WebViewProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let title = props.title.as_deref().unwrap_or("Web view");
        let uri = props.uri.as_deref().unwrap_or("");
        out.push_str("<div class=\"w-webview\"");
        ctx.write_key_attr(out);
        out.push('>');
        if uri.starts_with("https://") || uri.starts_with("http://") {
            let _ = write!(
                out,
                "<iframe class=\"w-webview-frame\" referrerpolicy=\"no-referrer\" src=\"{}\" title=\"{}\" sandbox=\"allow-scripts allow-forms allow-popups\"></iframe>",
                escape(uri),
                escape(title)
            );
        } else {
            let _ = write!(
                out,
                "<div class=\"w-webview-empty\">{}</div>",
                escape(if uri.is_empty() { title } else { uri })
            );
        }
        out.push_str("</div>");
    }
}
