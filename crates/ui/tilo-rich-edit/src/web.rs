//! Co-located Web (semantic HTML) renderers for [`BlockEditor`], [`Reading`], [`RichInput`],
//! and [`DeclaredLine`].

use std::fmt::Write as _;

use tilo_ui_base::component::{WebRender, WebRenderCtx};
use tilo_ui_base::page_css::escape;

use crate::DeclaredLine;
use crate::block_editor::BlockEditor;
use crate::reading::{Reading, ReadingProps};
use crate::rich_input::{RichInput, RichInputProps};

fn rich_plain_text(doc: &tilo_ui_graph::rich::RichText) -> String {
    doc.blocks
        .iter()
        .map(|b| b.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

impl WebRender for BlockEditor {
    fn render_web(
        props: <Self as tilo_ui_base::component::Described>::Props,
        ctx: &mut WebRenderCtx<'_>,
        out: &mut String,
    ) {
        // When `BlockEditor` carries a positional `value` and binds nothing, it is a read-only
        // rich-text display (e.g. chat messages, assistant replies, previews) — never a textarea.
        if ctx.binding_text().is_none()
            && let Some(doc) = props.value.as_ref()
        {
            out.push_str("<article class=\"w-reading\"");
            ctx.write_key_attr(out);
            out.push('>');
            render_rich_doc(doc, out);
            out.push_str("</article>");
            return;
        }
        let text = ctx
            .binding_text()
            .or_else(|| props.value.as_ref().map(rich_plain_text))
            .unwrap_or_else(|| props.markdown.state.get());
        let ph = props.placeholder.as_deref().unwrap_or("Start writing…");
        let _ = write!(
            out,
            "<textarea class=\"w-input w-block-editor\" rows=\"12\" data-a=\"edit\" data-k=\"{}\" placeholder=\"{}\">{}</textarea>",
            escape(ctx.key()),
            escape(ph),
            escape(&text)
        );
    }
}

impl WebRender for Reading {
    fn render_web(props: ReadingProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<article class=\"w-reading\"");
        ctx.write_key_attr(out);
        out.push('>');
        if let Some(doc) = props.value.as_ref() {
            render_rich_doc(doc, out);
        }
        out.push_str("</article>");
    }
}

fn render_rich_doc(doc: &tilo_ui_graph::rich::RichText, out: &mut String) {
    let mut in_ul = false;
    let mut in_ol = false;
    let close_lists = |in_ul: &mut bool, in_ol: &mut bool, out: &mut String| {
        if *in_ul {
            out.push_str("</ul>");
            *in_ul = false;
        }
        if *in_ol {
            out.push_str("</ol>");
            *in_ol = false;
        }
    };

    for block in &doc.blocks {
        let kind = block.kind.as_str();
        if kind == "list_item" || kind == "bullet" || kind == "numbered" || kind == "task" {
            let ordered = kind == "numbered"
                || matches!(
                    block.attrs.get("ordered"),
                    Some(tilo_ui_graph::rich::Attr::Bool(true))
                );
            if ordered {
                if in_ul {
                    out.push_str("</ul>");
                    in_ul = false;
                }
                if !in_ol {
                    out.push_str("<ol>");
                    in_ol = true;
                }
            } else {
                if in_ol {
                    out.push_str("</ol>");
                    in_ol = false;
                }
                if !in_ul {
                    out.push_str("<ul>");
                    in_ul = true;
                }
            }
            out.push_str("<li>");
            if kind == "task"
                || matches!(
                    block.attrs.get("checked"),
                    Some(tilo_ui_graph::rich::Attr::Bool(_))
                )
            {
                let checked = matches!(
                    block.attrs.get("checked"),
                    Some(tilo_ui_graph::rich::Attr::Bool(true))
                );
                let _ = write!(
                    out,
                    "<input type=\"checkbox\" class=\"w-reading-check\" disabled{}> ",
                    if checked { " checked" } else { "" }
                );
            }
            render_rich_inline(&block.text, &block.marks, doc, out);
            out.push_str("</li>");
            continue;
        }
        close_lists(&mut in_ul, &mut in_ol, out);
        match kind {
            "heading" | "heading1" | "heading2" | "heading3" | "heading4" => {
                let lvl = match kind {
                    "heading1" => 1,
                    "heading2" => 2,
                    "heading3" => 3,
                    "heading4" => 4,
                    _ => match block.attrs.get("level") {
                        Some(tilo_ui_graph::rich::Attr::Int(n)) => (*n).clamp(1, 4),
                        _ => 2,
                    },
                };
                let _ = write!(out, "<h{lvl}>");
                render_rich_inline(&block.text, &block.marks, doc, out);
                let _ = write!(out, "</h{lvl}>");
            }
            "code" | "code_block" => {
                out.push_str("<pre class=\"w-reading-code\"><code>");
                out.push_str(&escape(&block.text));
                out.push_str("</code></pre>");
            }
            "quote" | "blockquote" => {
                out.push_str("<blockquote>");
                render_rich_inline(&block.text, &block.marks, doc, out);
                out.push_str("</blockquote>");
            }
            "divider" | "rule" => {
                out.push_str("<hr class=\"w-rule\">");
            }
            _ => {
                // Check if the entire paragraph is an embed/transclusion card
                let full_embed = block.marks.iter().find(|m| {
                    (m.name == "embed" || m.name == "transclusion")
                        && m.start == 0
                        && m.end >= block.text.chars().count()
                });
                if let Some(mark) = full_embed
                    && let tilo_ui_graph::rich::Attr::Text(ref reference) = mark.value
                {
                    render_embed_card(reference, &block.text, doc, out);
                } else {
                    out.push_str("<p>");
                    render_rich_inline(&block.text, &block.marks, doc, out);
                    out.push_str("</p>");
                }
            }
        }
    }
    close_lists(&mut in_ul, &mut in_ol, out);
}

fn render_embed_card(
    reference: &str,
    fallback_text: &str,
    doc: &tilo_ui_graph::rich::RichText,
    out: &mut String,
) {
    let embed = doc.embeds.iter().find(|e| e.reference == reference);
    let (title, detail) = match embed.map(|e| &e.view) {
        Some(tilo_ui_graph::rich::InlineView::Resource { title, detail, .. }) => {
            (title.as_str(), detail.as_deref())
        }
        Some(tilo_ui_graph::rich::InlineView::Person { name, .. }) => (name.as_str(), None),
        Some(tilo_ui_graph::rich::InlineView::Unreadable) => ("Private item", None),
        _ => (fallback_text, None),
    };
    let _ = write!(
        out,
        "<div class=\"w-embed-card\" data-a=\"open\" data-open=\"{}\">",
        escape(reference)
    );
    let _ = write!(
        out,
        "<div class=\"w-embed-head\"><span class=\"w-embed-title\">{}</span>",
        escape(if title.is_empty() {
            fallback_text
        } else {
            title
        })
    );
    if let Some(d) = detail.filter(|s| !s.is_empty()) {
        let _ = write!(
            out,
            "<span class=\"w-badge tone-neutral\">{}</span>",
            escape(d)
        );
    }
    out.push_str("</div>");
    if let Some(preview) = embed.and_then(|e| e.preview.as_ref())
        && !preview.is_empty()
    {
        out.push_str("<div class=\"w-embed-preview\">");
        for run in preview {
            out.push_str(&escape(&run.text));
        }
        out.push_str("</div>");
    }
    out.push_str("</div>");
}

fn render_rich_inline(
    text: &str,
    marks: &[tilo_ui_graph::rich::Mark],
    doc: &tilo_ui_graph::rich::RichText,
    out: &mut String,
) {
    if marks.is_empty() {
        out.push_str(&escape(text));
        return;
    }
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    let mut cuts = vec![0usize, len];
    for m in marks {
        cuts.push(m.start.min(len));
        cuts.push(m.end.min(len));
    }
    cuts.sort_unstable();
    cuts.dedup();
    for pair in cuts.windows(2) {
        let (s, e) = (pair[0], pair[1]);
        if s >= e {
            continue;
        }
        let slice: String = chars[s..e].iter().collect();
        let active: Vec<&tilo_ui_graph::rich::Mark> = marks
            .iter()
            .filter(|m| m.start <= s && m.end >= e)
            .collect();
        let mut mention_ref: Option<&str> = None;
        let mut link_href: Option<&str> = None;
        let mut bold = false;
        let mut italic = false;
        let mut code = false;
        let mut strike = false;
        for m in &active {
            match m.name.as_str() {
                "bold" | "strong" => bold = true,
                "italic" | "em" => italic = true,
                "code" => code = true,
                "strikethrough" | "strike" => strike = true,
                "link" | "external_link" => {
                    if let tilo_ui_graph::rich::Attr::Text(ref u) = m.value {
                        link_href = Some(u.as_str());
                    }
                }
                "mention" | "reference" | "resource_link" => {
                    if let tilo_ui_graph::rich::Attr::Text(ref r) = m.value {
                        mention_ref = Some(r.as_str());
                    }
                }
                _ => {}
            }
        }
        if let Some(reference) = mention_ref {
            let label = match doc.embed(reference) {
                Some(tilo_ui_graph::rich::InlineView::Person { name, .. }) if !name.is_empty() => {
                    format!("@{name}")
                }
                Some(tilo_ui_graph::rich::InlineView::Resource { title, .. })
                    if !title.is_empty() =>
                {
                    title.clone()
                }
                _ => slice.clone(),
            };
            let _ = write!(
                out,
                "<span class=\"w-mention\" data-a=\"open\" data-open=\"{}\">{}</span>",
                escape(reference),
                escape(&label)
            );
            continue;
        }
        if let Some(href) = link_href {
            let _ = write!(
                out,
                "<a class=\"w-link\" href=\"{}\" target=\"_blank\" rel=\"noopener\">",
                escape(href)
            );
        }
        if bold {
            out.push_str("<strong>");
        }
        if italic {
            out.push_str("<em>");
        }
        if strike {
            out.push_str("<s>");
        }
        if code {
            out.push_str("<code>");
        }
        out.push_str(&escape(&slice));
        if code {
            out.push_str("</code>");
        }
        if strike {
            out.push_str("</s>");
        }
        if italic {
            out.push_str("</em>");
        }
        if bold {
            out.push_str("</strong>");
        }
        if link_href.is_some() {
            out.push_str("</a>");
        }
    }
}

impl WebRender for RichInput {
    fn render_web(props: RichInputProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let text = ctx.binding_text().unwrap_or_default();
        let ph = props.placeholder.as_deref().unwrap_or("Write a message…");
        let dis = if !props.enabled { " disabled" } else { "" };
        let _ = write!(
            out,
            "<textarea class=\"w-input w-rich-input\" rows=\"2\" data-a=\"edit\" data-submit=\"1\" data-k=\"{}\" placeholder=\"{}\"{dis}>{}</textarea>",
            escape(ctx.key()),
            escape(ph),
            escape(&text)
        );
    }
}

impl WebRender for DeclaredLine {
    fn render_web(
        props: <Self as tilo_ui_base::component::Described>::Props,
        ctx: &mut WebRenderCtx<'_>,
        out: &mut String,
    ) {
        let text = ctx
            .binding_text()
            .unwrap_or_else(|| props.value.state.get());
        let ph = props.placeholder.as_deref().unwrap_or("");
        let mono = if props.mono { " mono" } else { "" };
        let _ = write!(
            out,
            "<input type=\"text\" class=\"w-input{mono}\" data-a=\"edit\" data-k=\"{}\" value=\"{}\" placeholder=\"{}\">",
            escape(ctx.key()),
            escape(&text),
            escape(ph)
        );
    }
}
