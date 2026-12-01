//! Convert assistant Markdown into Linq Partner API v3 rich text + UTF-16 `text_decorations`.

use serde::{Deserialize, Serialize};

pub const MAX_TEXT_CHARS: usize = 10_000;
pub const MAX_DECORATIONS: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextStyle {
    Bold,
    Italic,
    Strikethrough,
    Underline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextAnimation {
    Big,
    Small,
    Shake,
    Nod,
    Explode,
    Ripple,
    Bloom,
    Jitter,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextDecoration {
    pub range: [usize; 2],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<TextStyle>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub animation: Option<TextAnimation>,
}

impl TextDecoration {
    #[must_use]
    pub const fn style(start: usize, end: usize, style: TextStyle) -> Self {
        Self {
            range: [start, end],
            style: Some(style),
            animation: None,
        }
    }

    #[must_use]
    pub const fn animation(start: usize, end: usize, animation: TextAnimation) -> Self {
        Self {
            range: [start, end],
            style: None,
            animation: Some(animation),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormattedBubble {
    pub text: String,
    pub decorations: Vec<TextDecoration>,
}

const INLINE_STYLES: &[(&str, &[TextStyle])] = &[
    ("***", &[TextStyle::Bold, TextStyle::Italic]),
    ("**", &[TextStyle::Bold]),
    ("__", &[TextStyle::Bold]),
    ("~~", &[TextStyle::Strikethrough]),
    ("*", &[TextStyle::Italic]),
    ("_", &[TextStyle::Italic]),
];

fn fits(b: &FormattedBubble) -> bool {
    b.text.chars().count() <= MAX_TEXT_CHARS && b.decorations.len() <= MAX_DECORATIONS
}

/// Render Markdown into one or more rich-text bubbles within Linq's limits.
#[must_use]
pub fn markdown_to_bubbles(markdown: &str, elide_url: Option<&str>) -> Vec<FormattedBubble> {
    let trimmed = markdown.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let single = render_single(trimmed, elide_url);
    if fits(&single) {
        return vec![single];
    }
    let (mut bubbles, mut cur) = (Vec::new(), String::new());
    for para in split_paragraphs(trimmed) {
        let cand = if cur.is_empty() {
            para.to_owned()
        } else {
            format!("{cur}\n\n{para}")
        };
        if fits(&render_single(&cand, elide_url)) {
            cur = cand;
            continue;
        }
        if !cur.is_empty() {
            bubbles.push(render_single(&cur, elide_url));
            cur.clear();
        }
        let pr = render_single(para, elide_url);
        if pr.text.chars().count() <= MAX_TEXT_CHARS {
            bubbles.push(pr);
            continue;
        }
        let (mut slice_start, mut count) = (0, 0);
        for (idx, _) in para.char_indices() {
            if count == MAX_TEXT_CHARS.saturating_sub(256) {
                if let Some(chunk) = para.get(slice_start..idx) {
                    bubbles.push(render_single(chunk, elide_url));
                }
                (slice_start, count) = (idx, 0);
            }
            count = count.saturating_add(1);
        }
        if let Some(tail) = para.get(slice_start..)
            && !tail.trim().is_empty()
        {
            bubbles.push(render_single(tail, elide_url));
        }
    }
    if !cur.is_empty() {
        bubbles.push(render_single(&cur, elide_url));
    }
    bubbles
}

/// Render Markdown into a single bubble (capping decorations at [`MAX_DECORATIONS`]).
#[must_use]
pub fn render_single(markdown: &str, elide_url: Option<&str>) -> FormattedBubble {
    let (mut out, mut in_fence) = (Builder::default(), false);
    for raw_line in markdown.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if !out.text.is_empty() {
            out.push_str("\n");
        }
        if in_fence {
            out.push_str(line);
        } else if is_horizontal_rule(trimmed) {
            out.push_str("———");
        } else if let Some(heading) = strip_heading(trimmed) {
            out.push_styled_inline(heading, elide_url, TextStyle::Bold);
        } else if let Some(quoted) = trimmed.strip_prefix('>') {
            out.push_str("│ ");
            out.push_styled_inline(
                quoted.strip_prefix(' ').unwrap_or(quoted),
                elide_url,
                TextStyle::Italic,
            );
        } else if let Some((prefix, rest)) = strip_bullet(line) {
            out.push_str(prefix);
            render_inline(rest, elide_url, &mut out);
        } else {
            render_inline(line, elide_url, &mut out);
        }
    }
    FormattedBubble {
        text: out.text,
        decorations: out.decorations,
    }
}

fn split_paragraphs(text: &str) -> Vec<&str> {
    let (mut parts, mut start, mut i, mut in_fence) = (Vec::new(), 0, 0, false);
    while i < text.len() {
        let end = text
            .get(i..)
            .and_then(|s| s.find('\n'))
            .map_or(text.len(), |o| i.saturating_add(o));
        let line = text.get(i..end).unwrap_or_default().trim();
        if line.starts_with("```") {
            in_fence = !in_fence;
        } else if !in_fence && line.is_empty() {
            if let Some(chunk) = text.get(start..i).map(str::trim).filter(|s| !s.is_empty()) {
                parts.push(chunk);
            }
            start = end.saturating_add(1);
        }
        i = end.saturating_add(1);
    }
    if let Some(tail) = text.get(start..).map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(tail);
    }
    parts
}

fn is_horizontal_rule(trimmed: &str) -> bool {
    let mut chars = trimmed.chars().filter(|c| !c.is_whitespace());
    let Some(first) = chars.next().filter(|c| matches!(c, '-' | '*' | '_')) else {
        return false;
    };
    let mut count = 1usize;
    for c in chars {
        if c != first {
            return false;
        }
        count = count.saturating_add(1);
    }
    count >= 3
}

fn strip_heading(trimmed: &str) -> Option<&str> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    let after = (1..=6).contains(&hashes).then(|| trimmed.get(hashes..))??;
    if !after.starts_with(' ') && !after.starts_with('\t') {
        return None;
    }
    let title = after.trim().trim_end_matches('#').trim();
    (!title.is_empty()).then_some(title)
}

fn strip_bullet(line: &str) -> Option<(&'static str, &str)> {
    let trimmed = line.trim_start();
    let nested = line.len().saturating_sub(trimmed.len()) >= 2;
    let rest = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))?;
    if let Some(task) = rest
        .strip_prefix("[x] ")
        .or_else(|| rest.strip_prefix("[X] "))
    {
        return Some((if nested { "  ☑ " } else { "☑ " }, task));
    }
    if let Some(task) = rest.strip_prefix("[ ] ") {
        return Some((if nested { "  ☐ " } else { "☐ " }, task));
    }
    Some((if nested { "  ◦ " } else { "• " }, rest))
}

#[derive(Default)]
struct Builder {
    text: String,
    utf16_len: usize,
    decorations: Vec<TextDecoration>,
}

impl Builder {
    fn push_str(&mut self, s: &str) {
        self.text.push_str(s);
        self.utf16_len = self
            .utf16_len
            .saturating_add(s.chars().map(char::len_utf16).sum());
    }

    fn push_char(&mut self, c: char) {
        self.text.push(c);
        self.utf16_len = self.utf16_len.saturating_add(c.len_utf16());
    }

    fn push_style(&mut self, start: usize, end: usize, style: TextStyle) {
        if start < end
            && self.decorations.len() < MAX_DECORATIONS
            && !self
                .decorations
                .iter()
                .any(|d| d.range == [start, end] && d.style == Some(style))
        {
            self.decorations
                .push(TextDecoration::style(start, end, style));
        }
    }

    fn push_styled_inline(&mut self, input: &str, elide_url: Option<&str>, style: TextStyle) {
        let start = self.utf16_len;
        render_inline(input, elide_url, self);
        self.push_style(start, self.utf16_len, style);
    }
}

fn render_inline(input: &str, elide_url: Option<&str>, out: &mut Builder) {
    let mut i = 0;
    while i < input.len() {
        let rest = input.get(i..).unwrap_or_default();
        if rest.starts_with('\\')
            && let Some(ch) = rest.get(1..).and_then(|s| s.chars().next())
            && matches!(ch, '*' | '_' | '~' | '`' | '[' | ']' | '(' | ')' | '\\')
        {
            out.push_char(ch);
            i = i.saturating_add(1).saturating_add(ch.len_utf8());
            continue;
        }
        if rest.starts_with('`') {
            let ticks = rest.bytes().take_while(|&b| b == b'`').count();
            let delim = rest.get(..ticks).unwrap_or("`");
            if let Some(after) = rest.get(ticks..)
                && let Some(close) = after.find(delim)
                && close > 0
            {
                out.push_str(after.get(..close).unwrap_or_default());
                i = i
                    .saturating_add(ticks)
                    .saturating_add(close)
                    .saturating_add(ticks);
                continue;
            }
        }
        if rest.starts_with('[')
            && let Some((label, url, consumed)) = parse_link(rest)
        {
            render_inline(label, elide_url, out);
            if elide_url != Some(url) && label.trim() != url.trim() && !url.is_empty() {
                out.push_str(" (");
                out.push_str(url);
                out.push_char(')');
            }
            i = i.saturating_add(consumed);
            continue;
        }
        let mut styled = false;
        for &(delim, styles) in INLINE_STYLES {
            if rest.starts_with(delim)
                && !is_mid_word_underscore(input, i, delim)
                && let Some((inner, consumed)) = parse_delimited(rest, delim)
            {
                let start = out.utf16_len;
                render_inline(inner, elide_url, out);
                let end = out.utf16_len;
                for &style in styles {
                    out.push_style(start, end, style);
                }
                i = i.saturating_add(consumed);
                styled = true;
                break;
            }
        }
        if styled {
            continue;
        }
        let Some(ch) = rest.chars().next() else {
            break;
        };
        out.push_char(ch);
        i = i.saturating_add(ch.len_utf8());
    }
}

fn is_mid_word_underscore(full: &str, byte_pos: usize, delim: &str) -> bool {
    delim.starts_with('_')
        && full
            .get(..byte_pos)
            .and_then(|s| s.chars().next_back())
            .is_some_and(char::is_alphanumeric)
}

fn parse_delimited<'a>(rest: &'a str, delim: &str) -> Option<(&'a str, usize)> {
    let dlen = delim.len();
    let after = rest.get(dlen..)?;
    if after.is_empty() || after.starts_with(char::is_whitespace) {
        return None;
    }
    let mut from = 0;
    while let Some(rel) = after.get(from..)?.find(delim) {
        let close = from.saturating_add(rel);
        let inner = after.get(..close)?;
        let trail_ok = !delim.starts_with('_')
            || after
                .get(close.saturating_add(dlen)..)
                .and_then(|s| s.chars().next())
                .is_none_or(|c| !c.is_alphanumeric());
        if !inner.is_empty() && !inner.ends_with(char::is_whitespace) && trail_ok {
            return Some((inner, dlen.saturating_add(close).saturating_add(dlen)));
        }
        from = close.saturating_add(1);
    }
    None
}

fn parse_link(rest: &str) -> Option<(&str, &str, usize)> {
    let after_open = rest.strip_prefix('[')?;
    let close_b = after_open.find("](")?;
    let label = after_open.get(..close_b)?;
    if label.contains('\n') {
        return None;
    }
    let after_p = after_open.get(close_b.saturating_add(2)..)?;
    let close_p = after_p.find(')')?;
    let url = after_p.get(..close_p)?.trim();
    if url.contains(char::is_whitespace) {
        return None;
    }
    Some((
        label,
        url,
        close_b.saturating_add(close_p).saturating_add(4),
    ))
}
