//! Co-located Web (semantic HTML) renderers for [`BlockEditor`], [`Reading`], [`RichInput`],
//! and [`DeclaredLine`].

use std::fmt::Write as _;

use tilo_doc::table_source;
use tilo_ui_base::component::{WebRender, WebRenderCtx};
use tilo_ui_base::page_css::escape;

use crate::DeclaredLine;
use crate::block_editor::{BlockEditor, ZOOM_MAX, ZOOM_MIN};
use crate::reading::{Reading, ReadingProps};
use crate::rich_input::{RichInput, RichInputProps};

fn rich_plain_text(doc: &tilo_ui_graph::rich::RichText) -> String {
    doc.blocks
        .iter()
        .map(|b| b.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

// Scale the text inside the available width. Both editing hosts use
// the same zoom, including when a styled paragraph becomes plain text.
fn write_editor_style(out: &mut String, zoom: Option<f64>, size: Option<f64>, lines: Option<i64>) {
    let lines = BlockEditor::writing_lines(lines);
    let zoom = zoom
        .filter(|value| value.is_finite())
        .map_or(1.0, tilo_ui_base::num::f32_of_f64);
    let zoom = zoom.clamp(ZOOM_MIN, ZOOM_MAX);
    let size = size.filter(|px| px.is_finite() && *px > 0.0);
    let zoomed = (zoom - 1.0).abs() > 1e-4;
    if size.is_none() && !zoomed && lines == 0 {
        return;
    }
    out.push_str(" style=\"");
    if lines > 0 {
        let _ = write!(out, "min-height:max(36px, {lines}lh);");
    }
    if zoomed {
        let _ = write!(out, "--tilo-document-zoom:{zoom}");
    }
    if let Some(px) = size {
        if zoomed {
            out.push(';');
        }
        let _ = write!(out, "font-size:calc({px}px * var(--tilo-document-zoom, 1))");
    }
    out.push('"');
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
        let rich = props.rich.state.get();
        let prose = ctx.has_binding() && editable_prose(&rich, &text);
        // Keep the bound textarea under the same parent across redraws.
        // Losing the optional styled preview must not discard focus or undo.
        if ctx.has_binding() {
            out.push_str(r#"<div class="w-prose-field">"#);
        }
        out.push_str(
            "<textarea class=\"w-block-editor\" rows=\"1\" data-autogrow=\"1\" data-a=\"edit\"",
        );
        ctx.write_key_attr(out);
        write_editor_style(out, props.zoom, props.size, props.min_lines);
        if props.focus == Some(true) && !prose && props.read_only != Some(true) {
            out.push_str(" autofocus");
        }
        // HTML consumes the first newline immediately inside a textarea.
        let _ = write!(
            out,
            " placeholder=\"{}\">{}{}</textarea>",
            escape(ph),
            if text.starts_with('\n') { "\n" } else { "" },
            escape(&text)
        );
        if prose {
            // One browser editing host preserves selection across paragraphs.
            // The bound textarea remains the fallback and the action receiver.
            out.push_str(
                r#"<div class="w-block-prose" hidden role="textbox" aria-multiline="true""#,
            );
            write_editor_style(out, props.zoom, props.size, props.min_lines);
            let _ = write!(out, r#" aria-label="{}">"#, escape(ph));
            for block in &rich.blocks {
                if let Some(level) = heading_level(block) {
                    let _ = write!(out, r#"<div role="heading" aria-level="{level}">"#);
                } else {
                    out.push_str("<div>");
                }
                render_rich_inline(&block.text, &block.marks, &rich, out);
                out.push_str("</div>");
            }
            out.push_str("</div>");
        }
        if ctx.has_binding() {
            out.push_str("</div>");
        }
    }
}

// The browser's signed paragraph edits address one line per block. Never
// substitute a display label for a resource reference or flatten a table.
fn editable_prose(doc: &tilo_ui_graph::rich::RichText, text: &str) -> bool {
    let mut styled = false;
    let mut lines = text.split('\n');
    for block in &doc.blocks {
        let heading = heading_level(block).is_some();
        if (!heading && !matches!(block.kind.as_str(), "paragraph" | "text" | ""))
            || block.text.is_empty()
            || lines.next() != Some(block.text.as_str())
            || block.marks.iter().any(|mark| {
                !matches!(
                    mark.name.as_str(),
                    "bold" | "strong" | "italic" | "em" | "code" | "strikethrough" | "strike"
                )
            })
        {
            return false;
        }
        styled |= heading || !block.marks.is_empty();
    }
    styled && lines.next().is_none()
}

fn heading_level(block: &tilo_ui_graph::rich::Block) -> Option<i64> {
    Some(match block.kind.as_str() {
        "heading1" => 1,
        "heading2" => 2,
        "heading3" => 3,
        "heading4" => 4,
        "heading" => match block.attrs.get("level") {
            Some(tilo_ui_graph::rich::Attr::Int(n)) => (*n).clamp(1, 4),
            _ => 2,
        },
        _ => return None,
    })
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

/// Writer stores a code line as a paragraph with the code attribute.
/// An explicit code block can instead carry a complete multiline snippet.
fn code_line(block: &tilo_ui_graph::rich::Block) -> bool {
    matches!(block.kind.as_str(), "code" | "code_block")
        || (block.kind == "paragraph"
            && matches!(
                block.attrs.get("code"),
                Some(tilo_ui_graph::rich::Attr::Bool(true))
            ))
}

fn code_language(block: &tilo_ui_graph::rich::Block) -> Option<&str> {
    match block
        .attrs
        .get("lang")
        .or_else(|| block.attrs.get("language"))
    {
        Some(tilo_ui_graph::rich::Attr::Text(name)) => Some(name),
        _ => None,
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

    let blocks = &doc.blocks;
    let mut idx = 0;
    while idx < blocks.len() {
        let block = &blocks[idx];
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
            let task = kind == "task"
                || matches!(
                    block.attrs.get("checked"),
                    Some(tilo_ui_graph::rich::Attr::Bool(_))
                );
            if task {
                // Use the rendered words for the accessible name. The source
                // run of a reference can differ from what this reader sees.
                out.push_str("<label>");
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
            if task {
                out.push_str("</label>");
            }
            out.push_str("</li>");
            idx += 1;
            continue;
        }
        close_lists(&mut in_ul, &mut in_ol, out);
        if let Some(lvl) = heading_level(block) {
            let _ = write!(out, "<h{lvl}>");
            render_rich_inline(&block.text, &block.marks, doc, out);
            let _ = write!(out, "</h{lvl}>");
            idx += 1;
            continue;
        }
        match kind {
            _ if code_line(block) => {
                let language = code_language(block);
                out.push_str(r#"<div class="w-code-block">"#);
                tilo_ui_base::page_css::write_code_header(out, language);
                out.push_str(r#"<pre class="w-reading-code" dir="ltr"><code>"#);
                let start = idx;
                while let Some(line) = blocks.get(idx) {
                    if idx != start {
                        if !code_line(line)
                            || line.kind != block.kind
                            || (block.kind != "paragraph"
                                && !block.attrs.contains_key("code_group"))
                            || line.attrs.get("code_group") != block.attrs.get("code_group")
                            || line.attrs.get("nesting") != block.attrs.get("nesting")
                            || code_language(line) != language
                        {
                            break;
                        }
                        out.push('\n');
                    }
                    if line.marks.is_empty() {
                        out.push_str(&escape(&line.text));
                    } else {
                        let reading = crate::rich_doc::reading_here();
                        out.push_str(&escape(
                            &crate::rich_doc::read_view(doc, idx, line, &reading).text,
                        ));
                    }
                    idx += 1;
                }
                out.push_str("</code></pre></div>");
            }
            "table" => {
                render_markdown_table_lines(&block.text.lines().collect::<Vec<_>>(), out);
                idx += 1;
            }
            "quote" | "blockquote" => {
                out.push_str("<blockquote>");
                render_rich_inline(&block.text, &block.marks, doc, out);
                out.push_str("</blockquote>");
                idx += 1;
            }
            "divider" | "rule" => {
                out.push_str("<hr class=\"w-rule\">");
                idx += 1;
            }
            _ => {
                // Check if consecutive pipe-delimited paragraph blocks form a markdown table
                if is_pipe_table_line(&block.text)
                    && idx + 1 < blocks.len()
                    && is_table_separator_line(&blocks[idx + 1].text)
                {
                    let mut lines = vec![block.text.as_str(), blocks[idx + 1].text.as_str()];
                    let mut end = idx + 2;
                    while end < blocks.len()
                        && matches!(blocks[end].kind.as_str(), "paragraph" | "text" | "")
                        && is_pipe_table_line(&blocks[end].text)
                    {
                        lines.push(blocks[end].text.as_str());
                        end += 1;
                    }
                    render_markdown_table_lines(&lines, out);
                    idx = end;
                    continue;
                }
                // Check if a multi-line paragraph itself holds a pipe-delimited markdown table
                let raw_lines: Vec<&str> = block.text.lines().collect();
                if raw_lines.len() >= 2
                    && is_pipe_table_line(raw_lines[0])
                    && is_table_separator_line(raw_lines[1])
                {
                    let end = 2 + raw_lines[2..]
                        .iter()
                        .take_while(|line| line.contains('|'))
                        .count();
                    render_markdown_table_lines(&raw_lines[..end], out);
                    for line in &raw_lines[end..] {
                        let _ = write!(out, "<p>{}</p>", escape(line));
                    }
                    idx += 1;
                    continue;
                }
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
                idx += 1;
            }
        }
    }
    close_lists(&mut in_ul, &mut in_ol, out);
}

fn is_pipe_table_line(line: &str) -> bool {
    let t = line.trim();
    !t.contains('\n') && t.trim_matches('|').contains('|')
}

fn is_table_separator_line(line: &str) -> bool {
    !line.contains('\n')
        && line.contains('-')
        && line.contains('|')
        && table_source::rows(line)
            .first()
            .is_some_and(|cells| is_rule(cells))
}

fn is_rule(cells: &[&str]) -> bool {
    // Assistant replies also use short Markdown rules such as "| - | :-: |".
    table_source::is_separator(cells)
        || (!cells.is_empty()
            && cells.iter().all(|cell| {
                let rule = cell.trim_matches(':');
                !rule.is_empty() && rule.bytes().all(|b| b == b'-')
            }))
}

fn render_markdown_table_lines(lines: &[&str], out: &mut String) {
    let rows: Vec<_> = lines
        .iter()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        .map(|line| table_source::rows(line).pop().unwrap_or_else(|| vec![line]))
        .collect();
    if rows.is_empty() {
        return;
    }
    let rule = rows.get(1).filter(|cells| is_rule(cells));
    let cell = |out: &mut String, tag: &str, column: usize, value: &str| {
        let align = match rule.and_then(|cells| cells.get(column)) {
            Some(r) if r.starts_with(':') && r.ends_with(':') => r#" data-align="center""#,
            Some(r) if r.ends_with(':') => r#" data-align="right""#,
            Some(r) if r.starts_with(':') => r#" data-align="left""#,
            _ => "",
        };
        let text = escape(&table_source::decode_cell(value));
        let _ = write!(out, "<{tag}{align}>{text}</{tag}>");
    };
    out.push_str(r#"<div class="w-table-wrap"><table class="w-table">"#);
    if rule.is_some() {
        out.push_str("<thead><tr>");
        for (column, value) in rows[0].iter().enumerate() {
            cell(out, "th", column, value);
        }
        out.push_str("</tr></thead>");
    }
    out.push_str("<tbody>");
    for row in &rows[if rule.is_some() { 2 } else { 0 }..] {
        out.push_str("<tr>");
        for (column, value) in row.iter().enumerate() {
            cell(out, "td", column, value);
        }
        out.push_str("</tr>");
    }
    out.push_str("</tbody></table></div>");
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
        Some(tilo_ui_graph::rich::InlineView::Unreadable) => {
            out.push_str(&escape(&crate::rich_doc::unreadable_phrase()));
            return;
        }
        _ => (fallback_text, None),
    };
    let _ = write!(
        out,
        "<div class=\"w-embed-card\" data-a=\"open\" data-open=\"{}\">",
        escape(reference)
    );
    let _ = write!(
        out,
        "<div class=\"w-embed-head\"><span class=\"w-embed-title\">{}</span><div class=\"w-embed-actions\">",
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
    let _ = write!(
        out,
        "<button type=\"button\" class=\"w-btn plain icon-only small w-embed-split\" data-split-open=\"{}\" data-stop-prop=\"true\" aria-label=\"Open beside\" title=\"Open beside\">{}</button></div></div>",
        escape(reference),
        tilo_ui_base::icons::glyph_svg(tilo_ui_base::icons::Icon::PanelRight)
    );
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
                Some(tilo_ui_graph::rich::InlineView::Unreadable) => {
                    out.push_str(&escape(&crate::rich_doc::unreadable_phrase()));
                    continue;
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
        let link_href = link_href.filter(|href| ui::widget::marks::opens_safely(href));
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
        let dis = if props.enabled { "" } else { " disabled" };
        out.push_str(
            "<textarea class=\"w-input w-rich-input\" rows=\"1\" data-autogrow=\"1\" data-a=\"edit\" data-submit=\"1\"",
        );
        ctx.write_key_attr(out);
        if props.autofocus && props.enabled {
            out.push_str(" autofocus");
        }
        if ctx.has_event("cancel") {
            out.push_str(" data-field-cancel");
        }
        if let Some(command) = props.format {
            let _ = write!(out, " data-rich-format=\"{}\"", escape(&command));
        }
        let _ = write!(
            out,
            " placeholder=\"{}\"{dis}>{}</textarea>",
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
            "<input type=\"text\" class=\"w-input{mono}\" data-a=\"edit\""
        );
        ctx.write_key_attr(out);
        let _ = write!(
            out,
            " value=\"{}\" placeholder=\"{}\">",
            escape(&text),
            escape(ph)
        );
    }
}

#[cfg(test)]
mod tests {
    use tilo_ui_graph::rich::{Attr, Block, RichText};

    #[test]
    fn editor_zoom_uses_native_limits_and_leaves_default_sizes_alone() {
        let style = |zoom| {
            let mut out = String::new();
            super::write_editor_style(&mut out, zoom, None, None);
            out
        };
        assert!(style(None).is_empty());
        for value in [1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(style(Some(value)).is_empty());
        }
        assert_eq!(style(Some(-1.0)), r#" style="--tilo-document-zoom:0.4""#);
        assert_eq!(style(Some(f64::MAX)), r#" style="--tilo-document-zoom:3""#);
    }

    #[test]
    fn reading_names_task_states_without_turning_ordinary_bullets_into_controls() {
        let reply = RichText {
            blocks: vec![
                Block {
                    kind: "task".into(),
                    text: "Review <draft>".into(),
                    ..Block::default()
                },
                Block {
                    kind: "list_item".into(),
                    text: r#"Ship "Preview""#.into(),
                    attrs: [("checked".into(), Attr::Bool(true))].into(),
                    ..Block::default()
                },
                Block {
                    kind: "bullet".into(),
                    text: "Next week".into(),
                    ..Block::default()
                },
            ],
            ..RichText::default()
        };
        let mut html = String::new();
        super::render_rich_doc(&reply, &mut html);
        assert!(html.contains("disabled> Review &lt;draft&gt;</label>"));
        assert!(html.contains("disabled checked> Ship &quot;Preview&quot;</label>"));
        assert!(html.contains("<li>Next week</li>"));
    }

    #[test]
    fn tasks_and_cards_never_repeat_a_withheld_reference_title() {
        use tilo_ui_graph::rich::{Embed, InlineView, Mark};
        for (kind, name) in [("task", "mention"), ("paragraph", "embed")] {
            let reply = RichText {
                blocks: vec![Block {
                    kind: kind.into(),
                    text: "Secret".into(),
                    marks: vec![Mark {
                        start: 0,
                        end: 6,
                        name: name.into(),
                        value: Attr::Text("ref-id".into()),
                    }],
                    ..Block::default()
                }],
                embeds: vec![Embed {
                    reference: "ref-id".into(),
                    view: InlineView::Unreadable,
                    preview: None,
                }],
                ..RichText::default()
            };
            let mut html = String::new();
            super::render_rich_doc(&reply, &mut html);
            assert!(html.contains(&crate::rich_doc::unreadable_phrase()));
            assert!(!html.contains("Secret") && !html.contains("ref-id"));
        }
    }

    #[test]
    fn a_reply_keeps_escaped_cells_in_their_columns_and_prose_outside_the_table() {
        let reply = RichText {
            blocks: vec![Block {
                kind: "paragraph".into(),
                text: "| Run | Mode | Time |\n| --- | :---: | ---: |\n| A \\| B | Cold<br>start | &lt;50 ms |\n\nTry <again>.".into(),
                ..Block::default()
            }],
            ..RichText::default()
        };
        let mut html = String::new();
        super::render_rich_doc(&reply, &mut html);
        assert!(html.contains("<td>A | B</td>"));
        assert!(html.contains("<td data-align=\"center\">Cold\nstart</td>"));
        assert!(html.contains(r#"<th data-align="right">Time</th>"#));
        assert!(html.contains(r#"<td data-align="right">&lt;50 ms</td>"#));
        assert!(html.ends_with("</table></div><p></p><p>Try &lt;again&gt;.</p>"));
    }

    #[test]
    fn reading_keeps_authored_code_together_without_joining_neighbouring_examples() {
        let line = |group: &str, text: &str| Block {
            kind: "paragraph".into(),
            text: text.into(),
            attrs: [
                ("code".into(), Attr::Bool(true)),
                ("lang".into(), Attr::Text("Rust".into())),
                ("code_group".into(), Attr::Text(group.into())),
            ]
            .into(),
            ..Block::default()
        };
        let reply = RichText {
            blocks: vec![
                line("first", "if x < y {"),
                line("first", ""),
                line("first", "    run();"),
                line("first", "}"),
                line("second", "end();"),
            ],
            ..RichText::default()
        };
        let mut html = String::new();
        super::render_rich_doc(&reply, &mut html);
        assert_eq!(html.matches("data-copy-code=").count(), 2);
        assert!(html.contains("<code>if x &lt; y {\n\n    run();\n}</code>"));
        assert!(html.contains("<code>end();</code>"));
    }
}
