//! Co-located Web (semantic HTML) renderer for [`DescribedConversationList`].

use std::fmt::Write as _;

use tilo_ui_base::component::{WebRender, WebRenderCtx};
use tilo_ui_base::page_css::escape;

use crate::{ConversationListProps, DescribedConversationList};

impl WebRender for DescribedConversationList {
    fn render_web(props: ConversationListProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<div class=\"w-conversation\" role=\"log\"");
        ctx.write_key_attr(out);
        if let Some(name) = props.name.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(out, " aria-label=\"{}\"", escape(name));
        }
        out.push('>');
        if ctx.has_part("lines") || ctx.has_part("") {
            ctx.render_part("lines", out);
        } else {
            ctx.render_rows("lines", out);
        }
        out.push_str("</div>");
    }
}
