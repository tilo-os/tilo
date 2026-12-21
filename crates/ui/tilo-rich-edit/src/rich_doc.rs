//! Between tilo-doc's paragraphs and the block editor's blocks, both ways.

use tilo_doc::document::MarkValue;
use tilo_doc::snapshot::BlockView;

use crate::{BlockContent, ParagraphStyle};
use crate::{BlockKind, CalloutKind};
use ui::widget::marks::{Mark, MarkSpan};

pub const MAX_INDENT: i64 = 5;

/// The byte offset of character `chars` in `text`.
pub fn byte_of_char(text: &str, chars: usize) -> usize {
    text.char_indices()
        .nth(chars)
        .map_or(text.len(), |(byte, _)| byte)
}

/// The character offset of byte `byte` in `text`: [`byte_of_char`]'s inverse.
pub fn char_of_byte(text: &str, byte: usize) -> usize {
    text.char_indices().take_while(|(at, _)| *at < byte).count()
}

/// The integer attribute `key` of a paragraph.
pub fn int_attr(view: &BlockView, key: &str) -> Option<i64> {
    view.int_attr(key)
}

/// The boolean attribute `key` of a paragraph.
pub fn bool_attr(view: &BlockView, key: &str) -> Option<bool> {
    match view.attrs.get(key) {
        Some(tilo_doc::AttrVal::Bool(value)) => Some(*value),
        _ => None,
    }
}

fn str_attr<'a>(view: &'a BlockView, key: &str) -> Option<&'a str> {
    view.str_attr(key)
}

/// The kind of field the paragraph is, when it is one: a `field` mark's value.
fn field_of(view: &BlockView) -> Option<&str> {
    view.marks
        .iter()
        .find(|mark| mark.name == tilo_doc::schema::MARK_FIELD)
        .and_then(|mark| mark.value.as_str())
}

fn indent_of(view: &BlockView) -> u8 {
    u8::try_from(int_attr(view, "level").unwrap_or(0).clamp(0, MAX_INDENT)).unwrap_or(0)
}

pub fn kind_of(view: &BlockView) -> BlockKind {
    // A table of contents is a field block: the placeholder is marked with the field a layout
    // fills with the document's headings, so the block is that field, never its placeholder.
    if field_of(view) == Some(tilo_doc::schema::FIELD_TOC) {
        return BlockKind::Toc;
    }
    match view.kind.as_str() {
        "heading" => BlockKind::Heading(
            u8::try_from(int_attr(view, "level").unwrap_or(1).clamp(1, 6)).unwrap_or(1),
        ),
        "quote" | "blockquote" => str_attr(view, CALLOUT)
            .and_then(CalloutKind::from_name)
            .map_or(BlockKind::Quote, BlockKind::Callout),
        "list_item" => {
            let indent = indent_of(view);
            match bool_attr(view, "checked") {
                Some(done) => BlockKind::Checklist { indent, done },
                None if bool_attr(view, "ordered") == Some(true) => BlockKind::Numbered { indent },
                None => BlockKind::Bullet { indent },
            }
        }
        "divider" => BlockKind::Divider,
        _ if bool_attr(view, "code") == Some(true) => BlockKind::CodeBlock {
            lang: str_attr(view, "lang").map(str::to_owned),
        },
        _ => match bool_attr(view, TABLE_SOURCE) {
            Some(visual) => BlockKind::Table { visual },
            None => BlockKind::Paragraph,
        },
    }
}

/// A table the editor keeps as its Markdown source is a paragraph of that
/// source with this attribute, `true` while it shows as a grid.
pub const TABLE_SOURCE: &str = tilo_doc::table_source::ATTR;

/// The attribute that makes a quote a callout: the alert's name (`warning`).
pub const CALLOUT: &str = "alert";

/// An internal link to another page is a `link` to this fragment prefix and
/// the page's id, which the document's link validation accepts.
pub const PAGE_LINK_PREFIX: &str = "#page-";

/// The scheme a resource link is written with in a `link` mark's target, in the one form every
/// document codec already round-trips: `tilo://open#…`, the native link
/// `tilo_reference::link::Link::to_native` makes.
pub const RESOURCE_LINK_SCHEME: &str = "tilo://open#";

pub fn editor_mark(name: &str, value: &MarkValue) -> Option<Mark> {
    match (name, value) {
        (_, MarkValue::Bool(false)) => None,
        ("strong", _) => Some(Mark::Bold),
        ("em", _) => Some(Mark::Italic),
        ("underline", _) => Some(Mark::Underline),
        ("strike", _) => Some(Mark::Strikethrough),
        ("super", _) => Some(Mark::Superscript),
        ("sub", _) => Some(Mark::Subscript),
        ("size", MarkValue::Int(points)) if *points > 0 => Some(Mark::Size(
            u16::try_from(*points).unwrap_or(u16::MAX).max(1),
        )),
        (name, MarkValue::Str(xml)) if tilo_doc::schema::KEPT_INLINE_MARKS.contains(&name) => {
            Some(Mark::Kept {
                name: (*name).to_owned(),
                value: xml.clone(),
            })
        }
        ("ins", MarkValue::Str(id)) => Some(Mark::Insertion(id.clone())),
        ("del", MarkValue::Str(id)) => Some(Mark::Deletion(id.clone())),
        (tilo_doc::schema::MARK_COMMENT, MarkValue::Str(id)) => Some(Mark::Comment(id.clone())),
        (tilo_doc::schema::MARK_FIELD, MarkValue::Str(kind)) => Some(Mark::Field(kind.clone())),
        ("size", MarkValue::Str(size)) => size
            .trim()
            .trim_end_matches("pt")
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|points| *points > 0.0)
            .map(|points| Mark::Size(points.round().max(1.0) as u16)),
        ("font", MarkValue::Str(family)) => family_of(family).map(Mark::Font),
        ("color", MarkValue::Str(rgb)) => rgb_of(rgb).map(Mark::Color),
        ("highlight", MarkValue::Str(rgb)) => rgb_of(rgb).map(Mark::Highlight),
        ("fontFamily", MarkValue::Str(family)) if family == "mono" => Some(Mark::Code),
        ("link", MarkValue::Str(target)) => Some(
            target
                .strip_prefix(PAGE_LINK_PREFIX)
                .and_then(|id| id.parse().ok())
                .map_or_else(
                    || {
                        if is_resource_link(target) {
                            Mark::ResourceLink(target.clone())
                        } else {
                            Mark::ExternalLink(target.clone())
                        }
                    },
                    Mark::Link,
                ),
        ),
        // A live projection: of a host's own page when it names one by id, and of
        // whatever a record's reference names (`tilo_reference::embed`) otherwise.
        ("transclusion", MarkValue::Str(what)) => what.parse().ok().map_or_else(
            || (!what.is_empty()).then(|| Mark::Embed(what.clone())),
            |page| Some(Mark::Transclusion(page)),
        ),
        ("mention", MarkValue::Str(value)) => Mark::of_reference(value),
        _ => None,
    }
}

/// Whether a `link` target names a resource of this shell
/// ([`RESOURCE_LINK_SCHEME`]) rather than a web address.
pub fn is_resource_link(target: &str) -> bool {
    target
        .strip_prefix(RESOURCE_LINK_SCHEME)
        .is_some_and(|route| !route.is_empty())
}

/// The face a stored `font` mark names: the three the toolkit sets, or a CSS
/// stack a codec brought in, read as the family it names first.
pub fn family_of(family: &str) -> Option<tilo_ui_base::richtext::FontFamily> {
    let name = family.trim().to_lowercase();
    if name == "mono" || name.contains("mono") || name.contains("courier") {
        Some(tilo_ui_base::richtext::FontFamily::Mono)
    } else if name == "serif"
        || name.contains("serif") && !name.contains("sans")
        || name.contains("times")
        || name.contains("georgia")
    {
        Some(tilo_ui_base::richtext::FontFamily::Serif)
    } else if name.is_empty() {
        None
    } else {
        Some(tilo_ui_base::richtext::FontFamily::Sans)
    }
}

/// The face's stored name: the one a `font` mark holds.
pub fn family_name(family: tilo_ui_base::richtext::FontFamily) -> &'static str {
    match family {
        tilo_ui_base::richtext::FontFamily::Sans => "sans",
        tilo_ui_base::richtext::FontFamily::Serif => "serif",
        tilo_ui_base::richtext::FontFamily::Mono => "mono",
    }
}

/// The colour `#rrggbb` (or `rrggbb`) names.
pub fn rgb_of(value: &str) -> Option<[u8; 3]> {
    let hex = value.trim().trim_start_matches('#');
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let at = |range: std::ops::Range<usize>| u8::from_str_radix(hex.get(range)?, 16).ok();
    Some([at(0..2)?, at(2..4)?, at(4..6)?])
}

/// The colour a mark stores: `#rrggbb`, the form every codec writes.
pub fn hex_of(rgb: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

/// The alignment a paragraph attribute names, as the document codecs write it.
pub fn align_of(name: &str) -> Option<tilo_ui_base::richtext::TextAlign> {
    match name.trim().to_lowercase().as_str() {
        "left" => Some(tilo_ui_base::richtext::TextAlign::Left),
        "center" | "centre" => Some(tilo_ui_base::richtext::TextAlign::Center),
        "right" => Some(tilo_ui_base::richtext::TextAlign::Right),
        "justify" | "justified" => Some(tilo_ui_base::richtext::TextAlign::Justified),
        _ => None,
    }
}

/// The name a paragraph's alignment is stored as: [`align_of`]'s inverse.
pub fn align_name(align: tilo_ui_base::richtext::TextAlign) -> &'static str {
    match align {
        tilo_ui_base::richtext::TextAlign::Left => "left",
        tilo_ui_base::richtext::TextAlign::Center => "center",
        tilo_ui_base::richtext::TextAlign::Right => "right",
        tilo_ui_base::richtext::TextAlign::Justified => "justify",
    }
}

/// The number a paragraph attribute holds, whether the document stored it as a float or a
/// whole number.
fn number_attr(view: &BlockView, key: &str) -> Option<f32> {
    match view.attrs.get(key) {
        Some(tilo_doc::AttrVal::Float(number)) => Some(*number as f32),
        Some(tilo_doc::AttrVal::Int(number)) => Some(*number as f32),
        _ => None,
    }
}

struct CharByteIndex(Option<Vec<usize>>, usize);

impl CharByteIndex {
    fn new(text: &str) -> Self {
        Self(
            (!text.is_ascii()).then(|| text.char_indices().map(|(b, _)| b).collect()),
            text.len(),
        )
    }

    fn byte_of_char(&self, c: usize) -> usize {
        self.0
            .as_ref()
            .map_or_else(|| c.min(self.1), |o| o.get(c).copied().unwrap_or(self.1))
    }

    fn char_of_byte(&self, b: usize) -> usize {
        self.0
            .as_ref()
            .map_or_else(|| b.min(self.1), |o| o.partition_point(|&x| x < b))
    }
}

pub fn content_of(view: &BlockView) -> BlockContent {
    let text = view.text.clone();
    let author_ranges = tilo_doc::document::author_runs(&view.marks);
    let ci = (view.marks.len() > 1 || author_ranges.len() > 1).then(|| CharByteIndex::new(&text));
    let byte_at = |c: usize| {
        ci.as_ref()
            .map_or_else(|| byte_of_char(&text, c), |i| i.byte_of_char(c))
    };
    let mut marks: Vec<MarkSpan> = view
        .marks
        .iter()
        .filter(|span| span.start < span.end)
        .filter_map(|span| {
            let mark = editor_mark(&span.name, &span.value)?;
            let start = byte_at(span.start);
            let end = byte_at(span.end);
            (start < end).then(|| MarkSpan::new(start..end, mark))
        })
        .collect();
    marks.sort_by_key(|span| (span.range.start, span.range.end));
    let kind = kind_of(view);
    let nesting = if kind.supports_indent() {
        0
    } else {
        u8::try_from(int_attr(view, "nesting").unwrap_or(0).clamp(0, MAX_INDENT)).unwrap_or(0)
    };
    let code_group = matches!(kind, BlockKind::CodeBlock { .. })
        .then(|| str_attr(view, "code_group").map(str::to_owned))
        .flatten();
    let authors = author_ranges
        .into_iter()
        .map(|(start, end, author)| (byte_at(start)..byte_at(end), author))
        .filter(|(range, _)| range.start < range.end)
        .collect();
    let paragraph = ParagraphStyle {
        align: str_attr(view, "align").and_then(align_of),
        space_before: number_attr(view, "space_before"),
        space_after: number_attr(view, "space_after"),
        indent: number_attr(view, "indent"),
        first_line_indent: number_attr(view, "first_line_indent"),
        line_spacing: number_attr(view, "line_spacing"),
        style: str_attr(view, "style").map(str::to_owned),
    };
    BlockContent {
        id: view.id.clone(),
        kind,
        text,
        marks,
        paragraph,
        nesting,
        code_group,
        authors,
    }
}

pub const REFERENCE_MARK: &str = tilo_reference::embed::MARK;

/// The stored mark of a paragraph projecting a reference (`Mark::Transclusion`,
/// `Mark::Embed`): what the paragraph is, rather than how its text is drawn.
pub const EMBED_MARK: &str = tilo_doc::schema::MARK_PROJECTION;

pub(crate) fn mark_value(value: &tilo_ui_graph::rich::Attr) -> MarkValue {
    use tilo_ui_graph::rich::Attr;
    match value {
        Attr::Bool(flag) => MarkValue::Bool(*flag),
        Attr::Int(number) => MarkValue::Int(*number),
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a mark's number is a small count"
        )]
        Attr::Float(number) => MarkValue::Int(*number as i64),
        Attr::Text(text) => MarkValue::Str(text.clone()),
    }
}

#[must_use]
pub fn view_of(block: &tilo_ui_graph::rich::Block, id: String) -> BlockView {
    use tilo_ui_graph::rich::Attr;
    BlockView {
        id,
        kind: block.kind.clone(),
        text: block.text.clone(),
        marks: block
            .marks
            .iter()
            .map(|mark| tilo_doc::document::MarkSpan {
                start: mark.start,
                end: mark.end,
                name: mark.name.clone(),
                value: mark_value(&mark.value),
            })
            .collect(),
        attrs: block
            .attrs
            .iter()
            .map(|(key, value)| {
                let value = match value {
                    Attr::Bool(flag) => tilo_doc::AttrVal::Bool(*flag),
                    Attr::Int(number) => tilo_doc::AttrVal::Int(*number),
                    Attr::Float(number) => tilo_doc::AttrVal::Float(*number),
                    Attr::Text(text) => tilo_doc::AttrVal::Str(text.clone()),
                };
                (key.clone(), value)
            })
            .collect(),
        children: Vec::new(),
    }
}

/// The document mark a run kept verbatim is stored under: the one its name is, and Word's own
/// for a name this build does not know.
fn kept_mark_name(name: &str) -> &'static str {
    if name == tilo_doc::schema::MARK_ODT_XML {
        tilo_doc::schema::MARK_ODT_XML
    } else {
        tilo_doc::schema::MARK_DOCX_XML
    }
}

/// The stored name and value the editor mark `mark` is written as: [`editor_mark`]'s inverse.
pub(crate) fn stored_mark(mark: &Mark) -> Option<(&'static str, MarkValue)> {
    Some(match mark {
        Mark::Bold => ("strong", MarkValue::Bool(true)),
        Mark::Italic => ("em", MarkValue::Bool(true)),
        Mark::Underline => ("underline", MarkValue::Bool(true)),
        Mark::Strikethrough => ("strike", MarkValue::Bool(true)),
        Mark::Code => ("fontFamily", MarkValue::Str("mono".to_owned())),
        Mark::Link(page) => ("link", MarkValue::Str(format!("{PAGE_LINK_PREFIX}{page}"))),
        Mark::Transclusion(page) => ("transclusion", MarkValue::Str(page.to_string())),
        Mark::Embed(reference) => ("transclusion", MarkValue::Str(reference.clone())),
        Mark::ExternalLink(target) | Mark::ResourceLink(target) => {
            ("link", MarkValue::Str(target.clone()))
        }
        Mark::Mention(_) | Mark::Reference(_) => (
            "mention",
            MarkValue::Str(mark.reference().filter(|value| !value.is_empty())?),
        ),
        Mark::Insertion(id) => ("ins", MarkValue::Str(id.clone())),
        Mark::Deletion(id) => ("del", MarkValue::Str(id.clone())),
        Mark::Superscript => ("super", MarkValue::Bool(true)),
        Mark::Subscript => ("sub", MarkValue::Bool(true)),
        Mark::Size(points) => ("size", MarkValue::Int(i64::from(*points))),
        Mark::Font(family) => ("font", MarkValue::Str(family_name(*family).to_owned())),
        Mark::Color(rgb) => ("color", MarkValue::Str(hex_of(*rgb))),
        Mark::Highlight(rgb) => ("highlight", MarkValue::Str(hex_of(*rgb))),
        Mark::Comment(id) => (tilo_doc::schema::MARK_COMMENT, MarkValue::Str(id.clone())),
        Mark::Field(kind) => (tilo_doc::schema::MARK_FIELD, MarkValue::Str(kind.clone())),
        Mark::Kept { name, value } => (kept_mark_name(name), MarkValue::Str(value.clone())),
    })
}

/// The paragraph the editor block `content` is stored as: [`content_of`]'s inverse, in
/// tilo-doc's names, a list's depth in `level`, and offsets counted in characters.
#[must_use]
pub fn view_of_content(content: &BlockContent) -> BlockView {
    let mut attrs: std::collections::BTreeMap<String, tilo_doc::AttrVal> = Default::default();
    let mut level = |depth: u8| {
        attrs.insert("level".to_owned(), tilo_doc::AttrVal::Int(i64::from(depth)));
    };
    let kind = match &content.kind {
        BlockKind::Quote => "quote",
        BlockKind::Callout(callout) => {
            attrs.insert(
                CALLOUT.to_owned(),
                tilo_doc::AttrVal::Str(callout.name().to_owned()),
            );
            "quote"
        }
        BlockKind::Heading(depth) => {
            level((*depth).clamp(1, 6));
            "heading"
        }
        BlockKind::Bullet { indent } => {
            level(*indent);
            attrs.insert("ordered".to_owned(), tilo_doc::AttrVal::Bool(false));
            "list_item"
        }
        BlockKind::Numbered { indent } => {
            level(*indent);
            attrs.insert("ordered".to_owned(), tilo_doc::AttrVal::Bool(true));
            "list_item"
        }
        BlockKind::Checklist { indent, done } => {
            level(*indent);
            attrs.insert("ordered".to_owned(), tilo_doc::AttrVal::Bool(false));
            attrs.insert("checked".to_owned(), tilo_doc::AttrVal::Bool(*done));
            "list_item"
        }
        BlockKind::Divider => "divider",
        BlockKind::CodeBlock { lang } => {
            attrs.insert("code".to_owned(), tilo_doc::AttrVal::Bool(true));
            if let Some(lang) = lang {
                attrs.insert("lang".to_owned(), tilo_doc::AttrVal::Str(lang.clone()));
            }
            if let Some(group) = &content.code_group {
                attrs.insert(
                    "code_group".to_owned(),
                    tilo_doc::AttrVal::Str(group.clone()),
                );
            }
            "paragraph"
        }
        BlockKind::Table { visual } => {
            attrs.insert(TABLE_SOURCE.to_owned(), tilo_doc::AttrVal::Bool(*visual));
            "paragraph"
        }
        // The field the block is: its placeholder and the `field` mark its content carries are
        // what stores it, so it is a paragraph as a document keeps one.
        BlockKind::Paragraph | BlockKind::Toc => "paragraph",
    };
    if content.nesting > 0 && !content.kind.supports_indent() {
        attrs.insert(
            "nesting".to_owned(),
            tilo_doc::AttrVal::Int(i64::from(content.nesting)),
        );
    }
    if let Some(align) = content.paragraph.align {
        attrs.insert(
            "align".to_owned(),
            tilo_doc::AttrVal::Str(align_name(align).to_owned()),
        );
    }
    for (key, value) in [
        ("space_before", content.paragraph.space_before),
        ("space_after", content.paragraph.space_after),
        ("indent", content.paragraph.indent),
        ("first_line_indent", content.paragraph.first_line_indent),
        ("line_spacing", content.paragraph.line_spacing),
    ] {
        if let Some(number) = value {
            attrs.insert(key.to_owned(), tilo_doc::AttrVal::Float(f64::from(number)));
        }
    }
    if let Some(style) = &content.paragraph.style {
        attrs.insert("style".to_owned(), tilo_doc::AttrVal::Str(style.clone()));
    }
    let ci = (content.marks.len() > 1).then(|| CharByteIndex::new(&content.text));
    let char_at = |b: usize| {
        ci.as_ref()
            .map_or_else(|| char_of_byte(&content.text, b), |i| i.char_of_byte(b))
    };
    let marks = content
        .marks
        .iter()
        .filter_map(|span| {
            let (name, value) = stored_mark(&span.mark)?;
            let start = char_at(span.range.start);
            let end = char_at(span.range.end);
            (start < end).then(|| tilo_doc::document::MarkSpan {
                start,
                end,
                name: name.to_owned(),
                value,
            })
        })
        .collect();
    BlockView {
        id: content.id.clone(),
        kind: kind.to_owned(),
        text: content.text.clone(),
        marks,
        attrs,
        children: Vec::new(),
    }
}

pub(crate) fn mark_attr(value: &MarkValue) -> tilo_ui_graph::rich::Attr {
    use tilo_ui_graph::rich::Attr;
    match value {
        MarkValue::Bool(flag) => Attr::Bool(*flag),
        MarkValue::Int(number) => Attr::Int(*number),
        MarkValue::Str(text) => Attr::Text(text.clone()),
    }
}

/// The paragraph a component is given for `view`: [`view_of`]'s inverse, its marks and
/// attributes in the one form a window reads.
#[must_use]
pub fn block_of_view(view: &BlockView) -> tilo_ui_graph::rich::Block {
    use tilo_ui_graph::rich::Attr;
    tilo_ui_graph::rich::Block {
        kind: view.kind.clone(),
        text: view.text.clone(),
        marks: view
            .marks
            .iter()
            .map(|mark| tilo_ui_graph::rich::Mark {
                start: mark.start,
                end: mark.end,
                name: mark.name.clone(),
                value: mark_attr(&mark.value),
            })
            .collect(),
        attrs: view
            .attrs
            .iter()
            .map(|(key, value)| {
                let value = match value {
                    tilo_doc::AttrVal::Bool(flag) => Attr::Bool(*flag),
                    tilo_doc::AttrVal::Int(number) => Attr::Int(*number),
                    tilo_doc::AttrVal::Float(number) => Attr::Float(*number),
                    tilo_doc::AttrVal::Str(text) => Attr::Text(text.clone()),
                };
                (key.clone(), value)
            })
            .collect(),
    }
}

/// `rich` as a person reading it with no markup shown reads it: the words an insertion wrote are
/// words, the words a deletion removed are not there, and neither reads as a change. Every other
/// mark stays over the words it covers.
#[must_use]
pub fn accepted(rich: &tilo_ui_graph::rich::RichText) -> tilo_ui_graph::rich::RichText {
    let mut out = rich.clone();
    let mut blocks = Vec::with_capacity(rich.blocks.len());
    for block in &rich.blocks {
        let total = block.text.chars().count();
        let mut gone = vec![false; total];
        let mut changed = false;
        for mark in &block.marks {
            match mark.name.as_str() {
                "del" => {
                    changed = true;
                    for index in mark.start.min(total)..mark.end.min(total) {
                        if let Some(flag) = gone.get_mut(index) {
                            *flag = true;
                        }
                    }
                }
                "ins" => changed = true,
                _ => {}
            }
        }
        if !changed {
            blocks.push(block.clone());
            continue;
        }
        let mut text = String::with_capacity(block.text.len());
        for (index, ch) in block.text.chars().enumerate() {
            if gone.get(index).copied().unwrap_or(false) {
                continue;
            }
            text.push(ch);
        }
        let place = |at: usize| -> usize {
            (0..at.min(total))
                .filter(|index| !gone.get(*index).copied().unwrap_or(false))
                .count()
        };
        let mut marks = Vec::with_capacity(block.marks.len());
        for mark in &block.marks {
            if mark.name == "ins" || mark.name == "del" {
                continue;
            }
            let (start, end) = (place(mark.start), place(mark.end));
            if start < end {
                marks.push(tilo_ui_graph::rich::Mark {
                    start,
                    end,
                    name: mark.name.clone(),
                    value: mark.value.clone(),
                });
            }
        }
        // A paragraph every word of which was deleted reads empty, and keeps its place: the
        // paragraph is still the document's until someone accepts its removal, and an edit made
        // here is placed on it by the place it stands in.
        blocks.push(tilo_ui_graph::rich::Block {
            kind: block.kind.clone(),
            text,
            marks,
            attrs: block.attrs.clone(),
        });
    }
    out.blocks = blocks;
    out
}

/// The blocks of `rich` as the editor that edits it holds them: each paragraph as its writer
/// wrote it, every reference as its run (never as what a reader reads for it), and a block id
/// that stands for its place, so the editor keeps a block's widget from one presentation to the
/// next.
#[must_use]
pub fn blocks_as_written(rich: &tilo_ui_graph::rich::RichText) -> Vec<BlockContent> {
    rich.blocks
        .iter()
        .enumerate()
        .map(|(index, block)| content_of(&view_of(block, paragraph_place(index))))
        .collect()
}

/// The name of a document's `index`th paragraph by its place: the id [`blocks_as_written`] gives
/// its block, and what [`rich_of_blocks`] reads back as that place. Every editor of the document
/// names the paragraph so, whatever block id its own widget holds.
#[must_use]
pub fn paragraph_place(index: usize) -> String {
    format!("p{index}")
}

fn same_block_content(a: &BlockContent, b: &BlockContent) -> bool {
    a.kind == b.kind
        && a.text == b.text
        && a.marks == b.marks
        && a.paragraph == b.paragraph
        && a.nesting == b.nesting
        && a.code_group == b.code_group
        && a.authors == b.authors
}

fn content_hash(c: &BlockContent) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (
        std::mem::discriminant(&c.kind),
        &c.text,
        c.marks.len(),
        c.paragraph.align.as_ref().map(std::mem::discriminant),
        &c.paragraph.style,
        c.nesting,
        &c.code_group,
        &c.authors,
    )
        .hash(&mut h);
    h.finish()
}

/// `rich` with the paragraphs `blocks` are: everything an editor's document writes back
/// ([`blocks_as_written`]'s inverse).
#[must_use]
pub fn rich_of_blocks(
    blocks: &[BlockContent],
    rich: &tilo_ui_graph::rich::RichText,
) -> tilo_ui_graph::rich::RichText {
    use std::collections::{HashMap, HashSet, VecDeque};
    // The kinds an editor block is written back as ([`view_of_content`]): a block of any other
    // kind — the file's own XML the editor models nothing of, kept verbatim — reads here as a
    // paragraph, so an empty paragraph reads as it and only the place it was given tells the two
    // apart.
    let modelled = |kind: &str| {
        matches!(
            kind,
            "paragraph" | "quote" | "heading" | "list_item" | "divider"
        )
    };
    let place = |id: &str| id.strip_prefix('p').and_then(|n| n.parse::<usize>().ok());
    let wanted: HashSet<&str> = blocks.iter().map(|b| b.text.as_str()).collect();
    let mut taken = vec![false; rich.blocks.len()];
    let (mut next_orig, mut written) = (0_usize, Vec::with_capacity(blocks.len()));
    let mut pending: HashMap<u64, VecDeque<(usize, BlockContent)>> = HashMap::new();
    for content in blocks {
        let unmodelled_match = place(&content.id).filter(|&idx| {
            !taken.get(idx).copied().unwrap_or(true)
                && rich.blocks.get(idx).is_some_and(|block| {
                    !modelled(&block.kind)
                        && block.text == content.text
                        && same_block_content(&content_of(&view_of(block, String::new())), content)
                })
        });
        let limit = unmodelled_match.unwrap_or(rich.blocks.len());
        let mut matched = pending.get_mut(&content_hash(content)).and_then(|b| {
            let pos = b
                .iter()
                .position(|(idx, c)| *idx < limit && same_block_content(c, content))?;
            b.remove(pos).map(|(idx, _)| idx)
        });
        while matched.is_none() && next_orig < limit {
            let idx = next_orig;
            next_orig += 1;
            let Some(orig) = rich.blocks.get(idx) else {
                break;
            };
            if !modelled(&orig.kind) || !wanted.contains(orig.text.as_str()) {
                continue;
            }
            let orig_c = content_of(&view_of(orig, String::new()));
            if same_block_content(&orig_c, content) {
                matched = Some(idx);
            } else {
                pending
                    .entry(content_hash(&orig_c))
                    .or_default()
                    .push_back((idx, orig_c));
            }
        }
        let chosen = matched.or_else(|| {
            let idx = unmodelled_match?;
            if let Some(slot) = taken.get_mut(idx) {
                *slot = true;
            }
            Some(idx)
        });
        let block = chosen
            .and_then(|i| rich.blocks.get(i))
            .cloned()
            .unwrap_or_else(|| block_of_view(&view_of_content(content)));
        written.push(block);
    }
    tilo_ui_graph::rich::RichText {
        blocks: written,
        embeds: rich.embeds.clone(),
        styles: rich.styles.clone(),
    }
}

/// What a reference reads as for the person reading, by how the text says it reads
/// ([`tilo_ui_graph::rich::InlineView`]): a person as `@` and what the workspace calls them, a
/// resource by its title now (after what its type shows beside it, a task's number), one kept
/// elsewhere as its run, and one the reader cannot read as only that something is there.
#[must_use]
pub fn reference_label(view: &tilo_ui_graph::rich::InlineView, run: &str) -> String {
    use tilo_ui_graph::rich::InlineView;
    match view {
        InlineView::Person { name, .. } if !name.is_empty() => format!("@{name}"),
        InlineView::Resource { title, detail, .. } if !title.is_empty() => match detail {
            Some(detail) if !detail.is_empty() => format!("{detail} {title}"),
            _ => title.clone(),
        },
        InlineView::Unreadable => unreadable_phrase(),
        InlineView::Person { .. } | InlineView::Resource { .. } | InlineView::Elsewhere => {
            run.to_owned()
        }
    }
}

/// How a reference the reader cannot read reads: as being there, without anything of it.
#[must_use]
pub fn unreadable_phrase() -> String {
    tilo_ui_base::i18n::widget_text("rich-text-reference-unreadable")
}

pub const TIME_MARK: &str = tilo_doc::inline_time::MARK;

pub use tilo_doc::inline_time::Show as TimeShow;

/// A moment written into rich text (`tilo_doc::inline_time`), read: every reader sees it as
/// [`time_label`] reads it for them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InlineTime {
    pub at: jiff::Timestamp,
    pub show: TimeShow,
}

impl InlineTime {
    #[must_use]
    pub fn of_mark(value: &str) -> Option<Self> {
        let written = tilo_doc::inline_time::InlineTime::of_mark(value)?;
        let at = written.at.parse::<jiff::Timestamp>().ok()?;
        Some(Self {
            at,
            show: written.show,
        })
    }

    #[must_use]
    pub fn mark_value(&self) -> String {
        tilo_doc::inline_time::InlineTime {
            at: format!("{:.0}", self.at),
            show: self.show,
        }
        .mark_value()
    }

    /// How long until what it reads as changes, at `now`: a countdown each
    /// second, a relative time each minute, an absolute one never.
    #[must_use]
    pub fn changes_in(&self, now: jiff::Timestamp) -> Option<std::time::Duration> {
        let ahead = self.at.duration_since(now).as_secs();
        match self.show {
            TimeShow::Absolute => None,
            TimeShow::Countdown if ahead > 0 && ahead < 86_400 => {
                Some(std::time::Duration::from_secs(1))
            }
            TimeShow::Countdown | TimeShow::Relative => Some(std::time::Duration::from_secs(60)),
        }
    }
}

/// What `time` reads as for a person at `now`, in `zone` and `formats`.
#[must_use]
pub fn time_label(
    time: &InlineTime,
    now: jiff::Timestamp,
    zone: &tilo_ui_base::clock::Zone,
    formats: tilo_ui_base::format::Formats,
) -> String {
    let ahead = time.at.duration_since(now).as_secs();
    match time.show {
        TimeShow::Absolute => formats.timestamp(zone.at(time.at).datetime()),
        TimeShow::Countdown if ahead > 0 && ahead < 86_400 => {
            tilo_ui_base::format::timecode(u64::try_from(ahead).unwrap_or_default())
        }
        TimeShow::Relative | TimeShow::Countdown if ahead > 0 => {
            tilo_ui_base::format::relative_ahead(ahead)
        }
        TimeShow::Relative | TimeShow::Countdown => tilo_ui_base::format::relative(-ahead),
    }
}

/// Where, at `now`, a person reads rich text: their zone and formats.
#[derive(Clone, Debug)]
pub struct Reading {
    pub now: jiff::Timestamp,
    pub zone: tilo_ui_base::clock::Zone,
    pub formats: tilo_ui_base::format::Formats,
}

#[must_use]
pub fn reading_here() -> Reading {
    Reading {
        now: tilo_ui_base::clock::local_now().timestamp(),
        zone: tilo_ui_base::clock::Zone::here(),
        formats: tilo_ui_base::format::Formats::current(),
    }
}

/// The blocks rich text shows as for the person reading here, now ([`blocks_at`]).
#[must_use]
pub fn blocks_of(rich: &tilo_ui_graph::rich::RichText) -> Vec<BlockContent> {
    blocks_at(rich, &reading_here())
}

/// The blocks rich text shows as for `reading`: each reference as the text says it reads for
/// the person ([`reference_label`]), each time as it reads for them ([`time_label`]);
/// paragraph ids are their places.
#[must_use]
pub fn blocks_at(rich: &tilo_ui_graph::rich::RichText, reading: &Reading) -> Vec<BlockContent> {
    rich.blocks
        .iter()
        .enumerate()
        .map(|(index, block)| content_of(&read_view(rich, index, block, reading)))
        .collect()
}

/// The text rich text says to the person reading here, now, a line per paragraph: each
/// reference and time as [`blocks_at`] shows it, never a run as written (a reference's run
/// keeps the title its resource had then, which the reader may not be allowed to read).
#[must_use]
pub fn plain_text(rich: &tilo_ui_graph::rich::RichText) -> String {
    let reading = reading_here();
    rich.blocks
        .iter()
        .enumerate()
        .map(|(index, block)| read_view(rich, index, block, &reading).text)
        .collect::<Vec<_>>()
        .join("\n")
}

/// The paragraph `block` (the `index`th of `rich`) as it reads for `reading`.
pub(crate) fn read_view(
    rich: &tilo_ui_graph::rich::RichText,
    index: usize,
    block: &tilo_ui_graph::rich::Block,
    reading: &Reading,
) -> BlockView {
    let mut view = view_of(block, paragraph_place(index));
    // The read-only renderer accepts both explicit list kinds and the
    // document's attributed list items. Leave the stored blocks untouched.
    match block.kind.as_str() {
        "task" => {
            view.kind = "list_item".into();
            view.attrs
                .entry("checked".into())
                .or_insert(tilo_doc::AttrVal::Bool(false));
        }
        "numbered" => {
            view.kind = "list_item".into();
            view.attrs
                .insert("ordered".into(), tilo_doc::AttrVal::Bool(true));
        }
        "bullet" => view.kind = "list_item".into(),
        _ => {}
    }
    relabel(&mut view, |name, value, run| match name {
        REFERENCE_MARK | EMBED_MARK => rich.embed(value).map(|embed| reference_label(embed, run)),
        TIME_MARK => InlineTime::of_mark(value)
            .map(|time| time_label(&time, reading.now, &reading.zone, reading.formats)),
        _ => None,
    });
    view
}

/// How soon, at `now`, any time in `rich` reads differently.
#[must_use]
pub fn changes_in(
    rich: &tilo_ui_graph::rich::RichText,
    now: jiff::Timestamp,
) -> Option<std::time::Duration> {
    rich.blocks
        .iter()
        .flat_map(|block| &block.marks)
        .filter(|mark| mark.name == TIME_MARK)
        .filter_map(|mark| match &mark.value {
            tilo_ui_graph::rich::Attr::Text(value) => InlineTime::of_mark(value),
            _ => None,
        })
        .filter_map(|time| time.changes_in(now))
        .min()
}

/// Rewrite each run of `view` that `label` reads otherwise (given the mark's name, its value
/// and the run), shifting the marks after it.
fn relabel(view: &mut BlockView, label: impl Fn(&str, &str, &str) -> Option<String>) {
    if view.marks.is_empty() {
        return;
    }
    let ci = CharByteIndex::new(&view.text);
    let char_len = ci.0.as_ref().map_or(ci.1, Vec::len);
    let mut references: Vec<(usize, usize, String)> = view
        .marks
        .iter()
        .filter(|mark| mark.start < mark.end)
        .filter_map(|mark| match &mark.value {
            MarkValue::Str(value) => {
                let s = view
                    .text
                    .get(ci.byte_of_char(mark.start)..ci.byte_of_char(mark.end))
                    .unwrap_or("");
                label(&mark.name, value, s).map(|lbl| (mark.start, mark.end, lbl))
            }
            MarkValue::Bool(_) | MarkValue::Int(_) => None,
        })
        .collect();
    if references.is_empty() {
        return;
    }
    references.sort_by_key(|(start, _, _)| std::cmp::Reverse(*start));
    let mut prev_end = 0_usize;
    let disjoint = references.iter().rev().all(|&(s, e, _)| {
        let ok = s < e && s >= prev_end && e <= char_len;
        prev_end = e;
        ok
    });
    if disjoint {
        let mut out_text = String::with_capacity(view.text.len());
        let (mut edits, mut old_cur, mut new_cur) = (Vec::with_capacity(references.len()), 0, 0);
        for &(start, end, ref lbl) in references.iter().rev() {
            let new_len = lbl.chars().count();
            new_cur += start - old_cur;
            let pre = view
                .text
                .get(ci.byte_of_char(old_cur)..ci.byte_of_char(start))
                .unwrap_or("");
            out_text.push_str(pre);
            out_text.push_str(lbl);
            edits.push((start, end, new_cur, new_len));
            (new_cur, old_cur) = (new_cur + new_len, end);
        }
        out_text.push_str(view.text.get(ci.byte_of_char(old_cur)..).unwrap_or(""));
        let map_pos = |p: usize| {
            let e = edits
                .partition_point(|e| e.0 <= p)
                .checked_sub(1)
                .and_then(|i| edits.get(i));
            match e {
                None => p,
                Some(&(s, e, ns, nl)) => ns + if p < e { nl.min(p - s) } else { nl + (p - e) },
            }
        };
        view.text = out_text;
        for m in &mut view.marks {
            let exact = edits
                .get(edits.partition_point(|e| e.0 < m.start))
                .filter(|e| e.0 == m.start && e.1 == m.end);
            (m.start, m.end) =
                exact.map_or_else(|| (map_pos(m.start), map_pos(m.end)), |e| (e.2, e.2 + e.3));
        }
        return;
    }
    for (start, end, label) in references {
        let chars: Vec<char> = view.text.chars().collect();
        if end > chars.len() {
            continue;
        }
        let new_len = label.chars().count();
        let old_len = end.saturating_sub(start);
        let mut text: String = chars.iter().take(start).collect();
        text.push_str(&label);
        text.extend(chars.iter().skip(end));
        view.text = text;
        let shift = |at: usize| {
            if at >= end {
                at.saturating_add(new_len).saturating_sub(old_len)
            } else if at > start {
                start.saturating_add(new_len.min(at.saturating_sub(start)))
            } else {
                at
            }
        };
        for mark in &mut view.marks {
            if mark.start == start && mark.end == end {
                mark.end = start.saturating_add(new_len);
            } else {
                mark.start = shift(mark.start);
                mark.end = shift(mark.end);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_ui_base::clock::TimeStyle;
    use tilo_ui_base::{format::DateStyle, format::Formats, format::RegionFormats};
    use tilo_ui_graph::rich::{Attr, Block, Mark as RichMark, RichText};

    fn at(text: &str) -> jiff::Timestamp {
        text.parse().expect("a moment")
    }

    /// `Standup ⟨time⟩, release ⟨time⟩, launch ⟨time⟩.` with the three ways a time is shown.
    fn three_times() -> RichText {
        let mark = |start: usize, end: usize, time: InlineTime| RichMark {
            start,
            end,
            name: TIME_MARK.into(),
            value: Attr::Text(time.mark_value()),
        };
        let standup = InlineTime {
            at: at("2026-10-29T23:30:00Z"),
            show: TimeShow::Absolute,
        };
        let release = InlineTime {
            at: at("2026-10-29T12:00:00Z"),
            show: TimeShow::Relative,
        };
        let launch = InlineTime {
            at: at("2026-10-29T11:04:59Z"),
            show: TimeShow::Countdown,
        };
        let text = "Standup 23:30 UTC, release noon, launch 11:05.";
        RichText {
            blocks: vec![Block {
                kind: "paragraph".into(),
                text: text.into(),
                marks: vec![
                    mark(8, 17, standup),
                    mark(27, 31, release),
                    mark(40, 45, launch),
                ],
                ..Block::default()
            }],
            styles: Default::default(),
            embeds: Vec::new(),
        }
    }

    fn reading(zone: tilo_ui_base::clock::Zone) -> Reading {
        Reading {
            now: at("2026-10-29T10:00:00Z"),
            zone,
            formats: Formats::with(RegionFormats {
                date: DateStyle::Iso,
                time: TimeStyle::H24,
                ..RegionFormats::default()
            }),
        }
    }

    #[test]
    fn a_time_reads_for_each_reader_in_their_zone_and_ticks_toward_it() {
        let rich = three_times();
        assert_eq!(
            InlineTime::of_mark(
                &InlineTime {
                    at: at("2026-10-29T12:00:00Z"),
                    show: TimeShow::Relative
                }
                .mark_value()
            ),
            Some(InlineTime {
                at: at("2026-10-29T12:00:00Z"),
                show: TimeShow::Relative
            })
        );
        let utc = blocks_at(
            &rich,
            &reading(tilo_ui_base::clock::Zone::of(jiff::tz::TimeZone::UTC)),
        );
        let tokyo = blocks_at(
            &rich,
            &reading(tilo_ui_base::clock::Zone::of(jiff::tz::TimeZone::fixed(
                jiff::tz::offset(9),
            ))),
        );
        let (utc, tokyo) = (utc[0].text.as_str(), tokyo[0].text.as_str());
        assert!(utc.contains("2026-10-29") && utc.contains("23:30"), "{utc}");
        assert!(
            tokyo.contains("2026-10-30") && tokyo.contains("08:30"),
            "the next morning in Tokyo: {tokyo}"
        );
        assert!(utc.contains("release in 2 hr,"), "{utc}");
        assert!(utc.contains("launch 1:04:59."), "a countdown: {utc}");
        assert!(
            !utc.contains("noon"),
            "nobody reads the writer's words for it"
        );

        let mut later = reading(tilo_ui_base::clock::Zone::of(jiff::tz::TimeZone::UTC));
        later.now = at("2026-10-29T11:08:00Z");
        assert!(
            blocks_at(&rich, &later)[0]
                .text
                .contains("launch 3 min ago."),
            "{}",
            blocks_at(&rich, &later)[0].text
        );
        assert_eq!(
            changes_in(&rich, at("2026-10-29T10:00:00Z")),
            Some(std::time::Duration::from_secs(1)),
            "a running countdown changes every second"
        );
        assert_eq!(
            changes_in(&rich, at("2026-10-29T12:30:00Z")),
            Some(std::time::Duration::from_secs(60))
        );
    }

    #[test]
    fn a_time_reads_in_the_readers_language() {
        use tilo_ui_base::i18n::I18nManager;
        let rich = three_times();
        I18nManager::init("en-US");
        I18nManager::add_resource("de-DE", "window = Fenster".to_owned());
        I18nManager::register_widget_messages();
        I18nManager::set_locale("de-DE");
        let german = blocks_at(
            &rich,
            &reading(tilo_ui_base::clock::Zone::of(jiff::tz::TimeZone::UTC)),
        )[0]
        .text
        .clone();
        I18nManager::set_locale("en-US");
        assert!(german.contains("in 2 Std."), "{german}");
    }

    #[test]
    fn a_document_round_trips_through_the_editor() {
        let attrs = |pairs: &[(&str, Attr)]| {
            pairs
                .iter()
                .map(|(key, value)| ((*key).to_owned(), value.clone()))
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        let written = RichText {
            blocks: vec![
                Block {
                    kind: "heading".into(),
                    text: "Title".into(),
                    attrs: attrs(&[("level", Attr::Int(3))]),
                    ..Block::default()
                },
                Block {
                    kind: "list_item".into(),
                    text: "one".into(),
                    ..Block::default()
                },
                Block {
                    kind: "list_item".into(),
                    text: "two".into(),
                    attrs: attrs(&[("level", Attr::Int(2)), ("checked", Attr::Bool(true))]),
                    ..Block::default()
                },
                Block {
                    kind: "quote".into(),
                    text: "careful".into(),
                    attrs: attrs(&[(CALLOUT, Attr::Text("warning".into()))]),
                    ..Block::default()
                },
                Block {
                    kind: "paragraph".into(),
                    text: "fn main() {}".into(),
                    attrs: attrs(&[
                        ("code", Attr::Bool(true)),
                        ("lang", Attr::Text("rust".into())),
                    ]),
                    ..Block::default()
                },
                Block {
                    kind: "divider".into(),
                    ..Block::default()
                },
                Block {
                    kind: "paragraph".into(),
                    text: "Héllo wörld".into(),
                    marks: vec![
                        RichMark {
                            start: 0,
                            end: 5,
                            name: "strong".into(),
                            value: Attr::Bool(true),
                        },
                        RichMark {
                            start: 6,
                            end: 11,
                            name: "em".into(),
                            value: Attr::Bool(true),
                        },
                    ],
                    ..Block::default()
                },
            ],
            styles: Default::default(),
            embeds: Vec::new(),
        };
        let blocks = blocks_as_written(&written);
        assert_eq!(
            blocks[0].kind,
            BlockKind::Heading(3),
            "the stored form as the editor holds it"
        );
        assert_eq!(
            blocks[2].kind,
            BlockKind::Checklist {
                indent: 2,
                done: true
            }
        );
        assert_eq!(blocks[3].kind, BlockKind::Callout(CalloutKind::Warning));
        assert_eq!(
            blocks[4].kind,
            BlockKind::CodeBlock {
                lang: Some("rust".into())
            }
        );
        assert_eq!(
            blocks[6].marks,
            vec![
                MarkSpan::new(0..6, Mark::Bold),
                MarkSpan::new(7..13, Mark::Italic),
            ],
            "offsets count characters, the editor counts bytes"
        );

        let back = rich_of_blocks(&blocks, &written);
        assert_eq!(blocks_as_written(&back), blocks);
        let stored = view_of_content(&blocks[6]);
        let spans: Vec<(usize, usize, &str)> = stored
            .marks
            .iter()
            .map(|mark| (mark.start, mark.end, mark.name.as_str()))
            .collect();
        assert_eq!(
            spans,
            [(0, 5, "strong"), (6, 11, "em")],
            "the stored marks are the ones written, counted in characters again"
        );
        assert_eq!(stored.text, "Héllo wörld");
        assert_eq!(view_of_content(&blocks[2]).kind, "list_item");
        assert_eq!(
            view_of_content(&blocks[2]).attrs.get("checked"),
            Some(&tilo_doc::AttrVal::Bool(true))
        );
        assert_eq!(view_of_content(&blocks[0]).kind, "heading");
        assert_eq!(
            view_of_content(&blocks[0]).attrs.get("level"),
            Some(&tilo_doc::AttrVal::Int(3))
        );
        assert_eq!(view_of_content(&blocks[5]).kind, "divider");
        assert_eq!(block_of_view(&stored).text, "Héllo wörld");

        // A mark the editor cannot draw is the document's, not the editor's: a paragraph the
        // person did not touch keeps it, and one they changed writes what the editor shows.
        let mut timed = written.clone();
        timed.blocks[6].marks.push(RichMark {
            start: 0,
            end: 5,
            name: "time".into(),
            value: Attr::Text("2026-11-02T09:00:00Z".into()),
        });
        let untouched = blocks_as_written(&timed);
        let back = rich_of_blocks(&untouched, &timed);
        assert_eq!(
            back.blocks[6], timed.blocks[6],
            "the paragraph is kept as it was written"
        );
        let mut edited = untouched.clone();
        edited[6].text = "Héllo again".into();
        let back = rich_of_blocks(&edited, &timed);
        assert_eq!(back.blocks[6].text, "Héllo again");
        assert!(
            back.blocks[6].marks.iter().all(|mark| mark.name != "time"),
            "what the editor shows is what a changed paragraph is written as"
        );
        let mut renamed = untouched.clone();
        renamed[6].id = "split-3".into();
        renamed.insert(6, BlockContent::paragraph("made way for it", ""));
        let back = rich_of_blocks(&renamed, &timed);
        assert_eq!(
            back.blocks[7], timed.blocks[6],
            "the paragraph still reads as it was written, its mark with it"
        );
    }

    #[test]
    fn plain_text_reads_each_reference_as_its_reader_does() {
        use tilo_ui_graph::rich::{Embed, InlineView};
        const TASK: &str =
            r#"{"app":"so.tilo.lang.board","id":"tl:so.tilo.lang.board:d/f:t1","kind":""}"#;
        let read_as = |view: InlineView| RichText {
            blocks: vec![Block {
                kind: "paragraph".into(),
                text: "Notes in Acquisition plan".into(),
                marks: vec![RichMark {
                    start: 9,
                    end: 25,
                    name: REFERENCE_MARK.into(),
                    value: Attr::Text(TASK.into()),
                }],
                attrs: std::collections::BTreeMap::new(),
            }],
            styles: Default::default(),
            embeds: vec![Embed {
                reference: TASK.into(),
                view,
                preview: None,
            }],
        };
        let holder = read_as(InlineView::Resource {
            title: "Merger timeline".into(),
            icon: None,
            detail: None,
        });
        assert_eq!(plain_text(&holder), "Notes in Merger timeline");
        let other = plain_text(&read_as(InlineView::Unreadable));
        assert_eq!(other, "Notes in Not shared with you");
    }

    /// A block the editor models nothing of — a Word content control or a text box, kept verbatim
    /// as a `fidelity` block — is written back as the block it was when another paragraph is
    /// edited beside it, rather than as an empty paragraph.
    #[test]
    fn a_kept_block_survives_an_edit_of_another_paragraph() {
        let xml = "<w:sdt><w:sdtContent><w:p/></w:sdtContent></w:sdt>";
        let rich = RichText {
            blocks: vec![
                Block {
                    kind: "paragraph".into(),
                    text: "The plan holds.".into(),
                    ..Block::default()
                },
                Block {
                    kind: "fidelity".into(),
                    text: String::new(),
                    attrs: [
                        ("format".to_owned(), Attr::Text("docx".to_owned())),
                        ("xml".to_owned(), Attr::Text(xml.to_owned())),
                    ]
                    .into(),
                    ..Block::default()
                },
                Block {
                    kind: "paragraph".into(),
                    text: "We ship.".into(),
                    ..Block::default()
                },
            ],
            ..RichText::default()
        };
        let mut blocks = blocks_as_written(&rich);
        blocks[2].text.push_str(" On Tuesday.");
        let written = rich_of_blocks(&blocks, &rich);
        assert_eq!(written.blocks.len(), 3, "{:?}", written.blocks);
        assert_eq!(
            written.blocks[1].kind, "fidelity",
            "{:?}",
            written.blocks[1]
        );
        assert_eq!(
            written.blocks[1].attrs.get("xml"),
            Some(&Attr::Text(xml.to_owned())),
            "{:?}",
            written.blocks[1]
        );
        assert_eq!(written.blocks[2].text, "We ship. On Tuesday.");
    }

    /// A paragraph the person made since — an empty one, as pressing Enter at the end of a
    /// paragraph leaves — reads as the kept block does, and does not take it: the block the file
    /// wrote is written back where it was, its XML with it.
    #[test]
    fn a_kept_block_is_not_taken_by_the_empty_paragraph_the_person_made() {
        let xml = "<w:sdt><w:sdtContent><w:p/></w:sdtContent></w:sdt>";
        let rich = RichText {
            blocks: vec![
                Block {
                    kind: "paragraph".into(),
                    text: "The plan holds.".into(),
                    ..Block::default()
                },
                Block {
                    kind: "fidelity".into(),
                    text: String::new(),
                    attrs: [
                        ("format".to_owned(), Attr::Text("docx".to_owned())),
                        ("xml".to_owned(), Attr::Text(xml.to_owned())),
                    ]
                    .into(),
                    ..Block::default()
                },
            ],
            ..RichText::default()
        };
        let mut blocks = blocks_as_written(&rich);
        blocks.insert(1, BlockContent::paragraph("made-since", ""));
        let written = rich_of_blocks(&blocks, &rich);
        assert_eq!(written.blocks.len(), 3, "{:?}", written.blocks);
        assert_eq!(
            written.blocks[2].kind, "fidelity",
            "the kept block stands where it was: {:?}",
            written.blocks
        );
        assert_eq!(
            written.blocks[2].attrs.get("xml"),
            Some(&Attr::Text(xml.to_owned())),
            "{:?}",
            written.blocks[2]
        );
    }

    /// A run a file writes as its own XML — a text box, a content control, a formula — is kept
    /// through the editor's blocks under the mark's own name, so a save writes it back as the
    /// file had it rather than losing it to an edit of the paragraph around it.
    #[test]
    fn a_run_the_editor_models_nothing_of_keeps_its_xml_through_its_blocks() {
        let xml = "<w:r><w:drawing><w:txbxContent/></w:drawing></w:r>";
        let block = BlockView {
            id: "kept".into(),
            kind: "paragraph".into(),
            text: "one \u{FFFC} two".into(),
            marks: vec![tilo_doc::document::MarkSpan {
                start: 4,
                end: 5,
                name: tilo_doc::schema::MARK_DOCX_XML.into(),
                value: MarkValue::Str(xml.into()),
            }],
            attrs: Default::default(),
            children: Vec::new(),
        };
        let content = content_of(&block);
        assert_eq!(
            content.marks.first().map(|span| span.mark.clone()),
            Some(Mark::Kept {
                name: tilo_doc::schema::MARK_DOCX_XML.into(),
                value: xml.into()
            }),
            "the run is kept, not dropped: {:?}",
            content.marks
        );
        let stored = view_of_content(&content);
        assert_eq!(
            stored.marks.first().map(|mark| mark.name.as_str()),
            Some(tilo_doc::schema::MARK_DOCX_XML)
        );
        assert_eq!(
            stored.marks.first().and_then(|mark| mark.value.as_str()),
            Some(xml)
        );
        assert_eq!(
            stored.marks.first().map(|mark| (mark.start, mark.end)),
            Some((4, 5))
        );
    }

    #[test]
    fn a_comment_anchor_and_a_toc_field_keep_their_marks() {
        let comment = BlockView {
            id: "anchor".into(),
            kind: "paragraph".into(),
            text: "one two three".into(),
            marks: vec![tilo_doc::document::MarkSpan {
                start: 4,
                end: 7,
                name: tilo_doc::schema::MARK_COMMENT.into(),
                value: MarkValue::Str("c-1".into()),
            }],
            attrs: Default::default(),
            children: Vec::new(),
        };
        let content = content_of(&comment);
        assert_eq!(content.marks[0].mark, Mark::Comment("c-1".into()));
        let stored = view_of_content(&content);
        assert_eq!(stored.marks[0].name, tilo_doc::schema::MARK_COMMENT);
        assert_eq!(stored.marks[0].value.as_str(), Some("c-1"));

        let toc = BlockView {
            id: "contents".into(),
            kind: "paragraph".into(),
            text: tilo_doc::schema::FIELD_PLACEHOLDER.to_string(),
            marks: vec![tilo_doc::document::MarkSpan {
                start: 0,
                end: 1,
                name: tilo_doc::schema::MARK_FIELD.into(),
                value: MarkValue::Str(tilo_doc::schema::FIELD_TOC.into()),
            }],
            attrs: Default::default(),
            children: Vec::new(),
        };
        let content = content_of(&toc);
        assert_eq!(content.kind, BlockKind::Toc, "the field is the block");
        let stored = view_of_content(&content);
        assert_eq!(stored.kind, "paragraph");
        assert_eq!(stored.text, tilo_doc::schema::FIELD_PLACEHOLDER.to_string());
        assert_eq!(stored.marks[0].name, tilo_doc::schema::MARK_FIELD);
        assert_eq!(
            stored.marks[0].value.as_str(),
            Some(tilo_doc::schema::FIELD_TOC)
        );
    }

    /// With no markup shown, the page reads as accepting every change leaves it: the words a
    /// deletion removed are not there, the words an insertion wrote are words, and neither reads
    /// as a change. Nothing is written: the document keeps every one.
    #[test]
    fn the_accepted_reading_leaves_the_deleted_words_out() {
        let deep = RichText {
            blocks: vec![
                Block {
                    kind: "paragraph".into(),
                    text: "The cat sat.".into(),
                    marks: vec![
                        RichMark {
                            start: 4,
                            end: 7,
                            name: "del".into(),
                            value: Attr::Text("{\"author\":\"Ada\",\"date\":\"\"}".into()),
                        },
                        RichMark {
                            start: 0,
                            end: 3,
                            name: "strong".into(),
                            value: Attr::Bool(true),
                        },
                    ],
                    attrs: Default::default(),
                },
                Block {
                    kind: "paragraph".into(),
                    text: "Gone entirely.".into(),
                    marks: vec![RichMark {
                        start: 0,
                        end: 14,
                        name: "del".into(),
                        value: Attr::Text("{\"author\":\"Ada\",\"date\":\"\"}".into()),
                    }],
                    attrs: Default::default(),
                },
                Block {
                    kind: "paragraph".into(),
                    text: "New words.".into(),
                    marks: vec![RichMark {
                        start: 0,
                        end: 3,
                        name: "ins".into(),
                        value: Attr::Text("{\"author\":\"Ada\",\"date\":\"\"}".into()),
                    }],
                    attrs: Default::default(),
                },
            ],
            embeds: Vec::new(),
            styles: Default::default(),
        };
        let read = accepted(&deep);
        assert_eq!(read.blocks.len(), 3, "every paragraph keeps its place");
        assert_eq!(
            read.blocks[1].text, "",
            "the paragraph every word of was deleted reads empty"
        );
        assert_eq!(read.blocks[0].text, "The  sat.");
        assert!(
            read.blocks[0]
                .marks
                .iter()
                .all(|mark| mark.name != "ins" && mark.name != "del"),
            "no change reads as a change: {:?}",
            read.blocks[0].marks
        );
        assert_eq!(
            (read.blocks[0].marks[0].start, read.blocks[0].marks[0].end),
            (0, 3),
            "the look around the words stays over the words that are left"
        );
        assert_eq!(
            read.blocks[2].text, "New words.",
            "the words written are words"
        );
        assert!(read.blocks[2].marks.is_empty());
    }
}
