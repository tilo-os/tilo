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
        let parents = props.parents_only && props.segments.len() > 1;
        if parents {
            out.push_str(" data-parents");
        }
        ctx.write_key_attr(out);
        out.push('>');
        for (i, seg) in props.segments.iter().enumerate() {
            let current = i + 1 == props.segments.len();
            if i > 0 && !(parents && current) {
                let _ = write!(
                    out,
                    "<span class=\"w-bc-sep\" aria-hidden=\"true\">{}</span>",
                    ctx.icon_svg(tilo_ui_base::icons::Icon::ChevronRight)
                );
            }
            if current {
                let _ = write!(
                    out,
                    "<span class=\"w-bc-seg current\" aria-current=\"page\">{}</span>",
                    escape(&seg.label)
                );
            } else {
                let _ = write!(
                    out,
                    r#"<button type="button" class="w-bc-seg" data-a="fire" data-ev="activate" data-k="{}""#,
                    escape(&seg.key),
                );
                if parents
                    && i == 0
                    && let Some(icon) = props.leading_icon()
                {
                    let _ = write!(
                        out,
                        r#" title="{}"><span class="w-bc-sep" aria-hidden="true">{}</span>"#,
                        escape(&seg.label),
                        ctx.icon_svg(icon)
                    );
                } else {
                    out.push('>');
                }
                let _ = write!(out, "{}</button>", escape(&seg.label));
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
        let enabled = props.can_react.unwrap_or(true) && ctx.has_event("toggle");
        let mut rows: Vec<_> = ReactionsProps::groups(props.reactions, props.emoji, props.by)
            .into_iter()
            .map(|(emoji, people)| {
                let mine = people.iter().any(|person| {
                    matches!(person.identity.member_id(),
                        Some(tilo_actions::MemberId::Person(id)) if Some(id.as_str()) == ctx.viewer_id())
                });
                (
                    emoji,
                    mine,
                    people.into_iter().map(|p| p.name).collect::<Vec<_>>(),
                )
            })
            .collect();
        for (emoji, names) in ReactionsProps::relayed_names(props.relayed) {
            if let Some((_, _, existing)) = rows.iter_mut().find(|(key, _, _)| *key == emoji) {
                existing.extend(names);
            } else {
                rows.push((emoji, false, names));
            }
        }
        for (emoji, mine, names) in rows {
            if names.is_empty() {
                continue;
            }
            out.push_str(r#"<button type="button" class="w-reaction""#);
            if enabled {
                ctx.write_event_attrs("toggle", out);
                let _ = write!(out, r#" data-val="{}""#, escape(&emoji));
            } else {
                out.push_str(" disabled");
            }
            let _ = write!(
                out,
                r#" aria-pressed="{mine}" title="{}">{} <span>{}</span></button>"#,
                escape(&names.join(", ")),
                escape(&emoji),
                names.len()
            );
        }
        if enabled {
            emoji_button(None, "toggle", ctx, out);
        }
        out.push_str("</div>");
    }
}

impl WebRender for EmojiPickerButton {
    fn render_web(props: EmojiPickerProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        emoji_button(props.label, "pick", ctx, out);
    }
}

fn emoji_button(label: Option<String>, event: &str, ctx: &WebRenderCtx<'_>, out: &mut String) {
    let label =
        label.unwrap_or_else(|| tilo_ui_base::i18n::widget_text("emoji-picker-add-reaction"));
    let _ = write!(
        out,
        r#"<button type="button" class="w-btn plain icon-only" data-emoji-picker aria-haspopup="dialog" aria-label="{}" title="{}""#,
        escape(&label),
        escape(&label)
    );
    ctx.write_key_attr(out);
    if ctx.has_event(event) {
        let _ = write!(out, r#" data-a="fire" data-ev="{event}""#);
    }
    let _ = write!(
        out,
        ">{}</button>",
        ctx.icon_svg(tilo_ui_base::icons::Icon::SmilePlus)
    );
}

impl WebRender for Quote {
    fn render_web(props: QuoteProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str(r#"<blockquote class="w-quote">"#);
        let action = ctx.has_event("activate");
        if action {
            out.push_str(r#"<button type="button" class="w-quote-lines""#);
            ctx.write_event_attrs("activate", out);
            out.push('>');
        } else {
            out.push_str(r#"<div class="w-quote-lines">"#);
        }
        if let Some(cap) = props.caption.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(out, r#"<span class="w-quote-cap">{}</span>"#, escape(cap));
        }
        if let Some(author) = props.author.as_ref() {
            let _ = write!(
                out,
                r#"<span class="w-quote-author">{}</span>"#,
                escape(&author.name)
            );
        }
        let _ = write!(
            out,
            r#"<span class="w-quote-body">{}</span>"#,
            escape(&props.excerpt)
        );
        out.push_str(if action { "</button>" } else { "</div>" });
        if ctx.has_event("dismiss") {
            let label = tilo_ui_base::i18n::I18nManager::lookup_plain("quote-dismiss");
            let _ = write!(
                out,
                r#"<button type="button" class="w-btn plain icon-only" aria-label="{}""#,
                escape(&label)
            );
            ctx.write_event_attrs("dismiss", out);
            let _ = write!(
                out,
                ">{}</button>",
                ctx.icon_svg(tilo_ui_base::icons::Icon::X)
            );
        }
        out.push_str("</blockquote>");
    }
}

impl WebRender for TabStrip {
    fn render_web(props: TabStripProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str(r#"<div class="w-tab-strip w-seg-group" role="tablist""#);
        ctx.write_key_attr(out);
        out.push('>');
        // The body falls back to the first place when selection is absent or stale.
        let selected = props
            .active
            .as_ref()
            .and_then(|active| {
                props
                    .tabs
                    .iter()
                    .position(|tab| tab.item.as_ref() == Some(active))
            })
            .unwrap_or(0);
        for (index, tab) in props.tabs.iter().enumerate() {
            let active = selected == index;
            let cls = if active { " active" } else { "" };
            let title = escape(tab.title.as_deref().unwrap_or(&tab.key));
            let _ = write!(
                out,
                r#"<button type="button" class="w-tab w-seg{cls}" role="tab" aria-selected="{active}" title="{title}""#
            );
            ctx.write_event_attrs("activate", out);
            let _ = write!(
                out,
                r#" data-val="{}"><span>{title}</span></button>"#,
                escape(&tab.key)
            );
            if active && props.tabs.len() > 1 && tab.item.is_some() && ctx.has_event("close") {
                let label = tilo_ui_base::i18n::I18nManager::format(
                    "tab-close-named",
                    &[(
                        "title",
                        tab.title.as_ref().unwrap_or(&tab.key).clone().into(),
                    )],
                );
                let _ = write!(
                    out,
                    r#"<button type="button" class="w-tab-close" aria-label="{}""#,
                    escape(&label)
                );
                ctx.write_event_attrs("close", out);
                let _ = write!(
                    out,
                    r#" data-val="{}">{}</button>"#,
                    escape(&tab.key),
                    ctx.icon_svg(tilo_ui_base::icons::Icon::X)
                );
            }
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
        if props.square_leading {
            out.push_str(" data-square-leading");
        }
        if props.square_trailing {
            out.push_str(" data-square-trailing");
        }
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
        } else if let Some(target) = props.destination.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(out, r#" data-flight-from="{}""#, escape(target));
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
