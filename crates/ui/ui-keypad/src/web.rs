//! Co-located Web (semantic HTML) renderer for [`KeyPad`].

use std::fmt::Write as _;

use tilo_ui_base::component::{WebRender, WebRenderCtx};
use tilo_ui_base::page_css::escape;

use crate::{KeyPad, KeyPadProps};

impl WebRender for KeyPad {
    fn render_web(props: KeyPadProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<div class=\"w-keypad\" role=\"group\"");
        ctx.write_key_attr(out);
        if let Some(l) = props.label.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(l));
        }
        out.push('>');
        for key in &props.keys {
            let dis = if !props.enabled { " disabled" } else { "" };
            let val = if key.name.is_empty() {
                key.label.as_str()
            } else {
                key.name.as_str()
            };
            let _ = write!(
                out,
                "<button type=\"button\" class=\"w-btn secondary w-keypad-key\"{dis} \
                 data-a=\"fire\" data-ev=\"press\" data-k=\"{}\" data-val=\"{}\">{}</button>",
                escape(ctx.key()),
                escape(val),
                escape(&key.label)
            );
        }
        out.push_str("</div>");
    }
}
