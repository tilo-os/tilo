//! `RichText` values: tilo-doc's rich text, the one rich-text model of the platform.
//!
//! A value is the body's paragraphs as tilo-doc reads them ([`BlockView`]: kind, text, marks,
//! attributes and, once stored, the paragraph's id). A field of type `RichText` is stored as
//! tilo-doc's rich text under the field ([`store_under`]), and writing a value over it brings
//! the stored text to read as the value by splices and marks ([`tilo_doc::reconcile_body_under`]),
//! so a concurrent edit by someone else merges instead of being replaced.
//!
//! A reference inside the text is a run marked `mention`, as native apps mark one: the run is
//! what the text says (`@Ada`, `#general`), the mark's value names what it refers to. A person
//! is named by their member id, as native Chat always named one; any other resource by
//! its reference ([`Reference`]). Search, notifications and backlinks read the marks,
//! never the prose.
//!
//! The run keeps the title its resource had when the text was written. Plain text shown to a
//! reader is read for them ([`RichValue::read_text`]): a resource they hold by its title now,
//! one they cannot read as only being there, as the reference's chip reads; the run as written
//! ([`RichValue::written_text`]) is never shown.
//!
//! Paragraphs are cited by anchor, `¶2`, or `¶2.1` for the first item of the list that is the
//! second top-level paragraph ([`RichValue::anchors`]).

use automerge::transaction::Transactable as _;
use automerge::{AutoCommit, ObjId, ObjType};
use serde::{Deserialize, Serialize};
use tilo_doc::document::{MarkSpan, MarkValue};
use tilo_doc::model::Region;
use tilo_doc::schema::{MARK_DEL, MARK_INS};
use tilo_doc::snapshot::BlockView;
pub use tilo_doc_codecs::rich::ChangeStamp;

/// The mark a reference's run carries, valued with what it refers to (`tilo_doc`'s and
/// ui-core's `mention`).
pub const MENTION: &str = tilo_reference::embed::MARK;

/// The mark a paragraph projecting another resource carries: one level deep, what a card of it
/// shows of its own content (`tilo_doc`'s and ui-core's `Mark::Transclusion`).
pub const PROJECTION: &str = tilo_doc::schema::MARK_PROJECTION;

/// What a `mention` mark refers to: a person, or a resource by the catalogue's reference
/// (`tilo_reference::embed`), the one form native apps write too.
pub use tilo_reference::Embed as Reference;

/// How a reference reads in plain text for one reader (`tilo_reference::embed::Reading`).
pub use tilo_reference::embed::{Reading, UNSHARED, UNSHARED_PHRASE};

/// The catalogue's id of the tilolang resource `id` of `app`, as its app publishes it
/// (`tilolang_tilo::naming::resource_id`).
#[must_use]
pub fn published_id(app: &str, id: &str) -> String {
    format!("tl:{app}:{id}")
}

/// The catalogue's resource kind of the tilolang type `ty` of `app`
/// (`tilolang_tilo::meta::MetaExt::kind_of`).
#[must_use]
pub fn published_kind(app: &str, ty: &str) -> String {
    format!("tl.{app}.{ty}")
}

/// The reference to the tilolang resource `target`, of the type named `ty`, of the app `app`:
/// the catalogue's reference to it, as its app publishes it.
#[must_use]
pub fn resource_reference(app: &str, ty: &str, target: &crate::value::ResourceRef) -> Reference {
    Reference::resource(
        app,
        published_kind(app, ty),
        published_id(app, &target.id_string()),
    )
}

/// The resource id (`ResourceRef::id_string`) a reference names, when it names a tilolang
/// resource.
#[must_use]
pub fn resource_id(reference: &Reference) -> Option<&str> {
    let at = reference.as_resource()?;
    at.reference
        .id
        .strip_prefix("tl:")?
        .strip_prefix(at.app.as_str())?
        .strip_prefix(':')
        .filter(|id| !id.is_empty())
}

/// A `RichText` value (see the module docs).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RichValue {
    pub blocks: Vec<BlockView>,
    /// The document's named styles, by the name a paragraph's `style` names: each one's look
    /// (`font`, `size`, `bold`, `italic`, `color`, `align`, `space_before`, `space_after`,
    /// `indent`, `line_spacing`), which every paragraph set in it takes. `Some` for a text read
    /// from a field, whose table a write brings the field's to; `None` for one made from words
    /// (`RichText.from_markdown`), whose write leaves the field's styles as they are.
    #[serde(default)]
    pub styles: Option<Styles>,
}

/// A document's style table: each style's look by its name ([`RichValue::styles`]).
pub type Styles =
    std::collections::BTreeMap<String, std::collections::BTreeMap<String, tilo_doc::AttrVal>>;

/// The styles every document has, which a paragraph is set in without the table naming them and
/// which are never deleted: their look in the table only changes how they read.
pub const BUILT_IN_STYLES: [&str; 6] = [
    "Body",
    "Heading 1",
    "Heading 2",
    "Heading 3",
    "Quote",
    "List item",
];

/// `path` as a page in `from` reaches it: the folders it shares with `from` left out,
/// and one `..` for each folder of `from` above them — `../Plan.md` for a page in `Home` naming
/// one in `Work`, `Monday.md` for a page in `Home/Standups` naming the one beside it.
#[must_use]
pub fn relative_path(from: &str, path: &str) -> String {
    let from_parts: Vec<&str> = from.split('/').filter(|part| !part.is_empty()).collect();
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    let shared = from_parts
        .iter()
        .zip(&parts)
        .take_while(|(a, b)| a == b)
        .count();
    let up = "../".repeat(from_parts.len().saturating_sub(shared));
    format!("{up}{}", parts.get(shared..).unwrap_or_default().join("/"))
}

/// The page `href` names, as the page in `from` reaches it: its own path a page of the
/// same bundle holds, or none for a link to anywhere else (one with a scheme, or one that
/// climbs above the bundle's own folder).
#[must_use]
pub fn bundle_path(from: &str, href: &str) -> Option<String> {
    let href = href.trim();
    if href.is_empty() || href.contains("://") || href.starts_with('/') {
        return None;
    }
    let mut parts: Vec<&str> = from.split('/').filter(|part| !part.is_empty()).collect();
    for part in href.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            name => parts.push(name),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn paragraph(text: &str) -> BlockView {
    BlockView {
        id: String::new(),
        kind: "paragraph".to_owned(),
        text: text.to_owned(),
        marks: Vec::new(),
        attrs: std::collections::BTreeMap::new(),
        children: Vec::new(),
    }
}

/// Whether `block` is one projection of a resource (an embed) and nothing else: a card of it
/// where the text is drawn.
fn projects(block: &BlockView) -> bool {
    let len = block.text.chars().count();
    block
        .marks
        .iter()
        .any(|mark| mark.name == PROJECTION && mark.start == 0 && mark.end == len)
}

/// Whether `block` is the empty paragraph a line break left open, and nothing more: the place
/// the next line starts. Text continues it; a block of its own (an embed) takes it, since the
/// break already ended the paragraph before it, while a paragraph somebody left empty (two line
/// breaks) stands on its own and the block comes after it.
fn left_open(block: &BlockView) -> bool {
    block.kind == "paragraph"
        && block.text.trim().is_empty()
        && block.marks.is_empty()
        && block.attrs.is_empty()
        && block.children.is_empty()
}

/// The paragraph `b` as one reader reads it ([`RichValue::read_text`]).
fn read_block(
    b: &BlockView,
    read: &mut dyn FnMut(&Reference) -> Reading,
    unshared: &str,
) -> String {
    let runs = b.marks.iter().filter_map(|m| match &m.value {
        MarkValue::Str(value) if m.name == MENTION || m.name == PROJECTION => {
            Some((m.start, m.end, value.as_str()))
        }
        _ => None,
    });
    tilo_reference::embed::read_text(&b.text, runs, read, unshared)
}

/// The source a block's picture names: an `image` block by its `src`, the address it is read
/// from, or by the `blob` it was kept as where its bytes came with it; a paragraph that is
/// `![alt](source)` alone by that source, which is how a Markdown picture reads.
#[must_use]
pub fn picture_source(block: &tilo_doc::snapshot::BlockView) -> Option<String> {
    if block.kind == "image" {
        let held = |key: &str| match block.attrs.get(key) {
            Some(tilo_doc::AttrVal::Str(value)) => Some(value.clone()),
            _ => None,
        };
        return held("src").or_else(|| held("blob"));
    }
    if block.kind != "paragraph" || !block.text.starts_with("![") || !block.text.ends_with(')') {
        return None;
    }
    let open = block.text.rfind("](")?;
    block
        .text
        .get(open.saturating_add(2)..block.text.len().saturating_sub(1))
        .map(str::to_owned)
}

impl RichValue {
    /// The text a Markdown document says, as `RichText.from_markdown(text)` reads one, without a
    /// bundle of pages to resolve its links against.
    ///
    /// # Errors
    /// When the text is not a document.
    pub fn from_markdown(markdown: &str) -> Result<Self, String> {
        tilo_doc_codecs::rich::blocks_of_markdown(markdown)
            .map(|blocks| Self {
                blocks,
                styles: None,
            })
            .map_err(|why| format!("this text is not a document: {why}"))
    }

    /// The text an HTML document says, as `RichText.from_html(text)` reads one: a message its
    /// sender formatted, an article, a page someone copied. A script or a style is not part of
    /// it, and a picture keeps the address it names, so reading it never reaches outside.
    ///
    /// # Errors
    /// When the text is not a document.
    pub fn from_html(html: &str) -> Result<Self, String> {
        tilo_doc_codecs::rich::blocks_of_html(html)
            .map(|blocks| Self {
                blocks,
                styles: None,
            })
            .map_err(|why| format!("this text is not an HTML document: {why}"))
    }

    /// The markdown this text writes back as the same text (`RichText.from_markdown`'s
    /// other side): what a record's reader gets, so text an agent writes reads back as it was
    /// written.
    #[must_use]
    pub fn markdown(&self) -> String {
        let markdown = tilo_doc_codecs::rich::markdown_of_blocks(&self.blocks);
        markdown.trim_end_matches('\n').to_owned()
    }

    /// `RichText("…")`: the text, a paragraph per line, unformatted.
    #[must_use]
    pub fn from_text(text: &str) -> Self {
        if text.is_empty() {
            return Self::default();
        }
        Self {
            blocks: text.split('\n').map(paragraph).collect(),
            styles: None,
        }
    }

    /// The sources its pictures name, in the order they stand: a document's picture is a
    /// paragraph that is `![alt](source)` alone. One a host kept is an address of the workspace's
    /// content; one a sender wrote is the address it names, which nothing is read from until a
    /// person asks.
    #[must_use]
    pub fn images(&self) -> Vec<String> {
        self.blocks.iter().filter_map(picture_source).collect()
    }

    /// The addresses its links name, in the order they stand, each once: a page of a bundle
    /// (`#page-…`), a resource (`tilo://open#…`), or one outside (`https://…`, `mailto:`). What
    /// a reader opens among them is its own rule.
    #[must_use]
    pub fn links(&self) -> Vec<String> {
        let mut found: Vec<String> = Vec::new();
        for block in &self.blocks {
            for mark in &block.marks {
                if mark.name != tilo_doc::schema::MARK_LINK {
                    continue;
                }
                let Some(target) = mark.value.as_str().map(str::trim) else {
                    continue;
                };
                if target.is_empty() || found.iter().any(|seen| seen == target) {
                    continue;
                }
                found.push(target.to_owned());
            }
        }
        found
    }

    /// Whether it says nothing: no paragraph holds text, and none is something other than
    /// text (an image, a divider).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.blocks
            .iter()
            .all(|b| b.text.trim().is_empty() && b.kind == "paragraph" && b.children.is_empty())
    }

    /// The text as written, a line per paragraph: each reference as its run, which keeps the
    /// title its resource had when it was written. Never what a reader is shown: they read
    /// [`Self::read_text`].
    #[must_use]
    pub fn written_text(&self) -> String {
        self.blocks
            .iter()
            .map(|b| b.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The words a write of this text over `was` took away and the words it put there, each
    /// as one line: whitespace as a single space, the words outside the change marked off
    /// with an ellipsis, and a long change cut. What history shows of a body edit, in place
    /// of the whole body either side of it.
    #[must_use]
    pub fn changed_words(&self, was: &Self) -> (String, String) {
        let before: Vec<char> = was.written_text().chars().collect();
        let after: Vec<char> = self.written_text().chars().collect();
        let (prefix, suffix) = tilo_resource::text::common_ends(&before, &after);
        let span = |text: &[char]| -> String {
            let end = text.len().saturating_sub(suffix);
            let words = text.get(prefix..end).unwrap_or_default();
            one_line(words, prefix > 0, suffix > 0)
        };
        (span(&before), span(&after))
    }

    /// The text as one reader reads it, a line per paragraph: each reference as `read` says it
    /// reads for them (a resource they hold by its title now, one they cannot read as
    /// `unshared`), as its chip does (`tilo_reference::embed::read_text`). What search, rows,
    /// notifications and agents read of it.
    #[must_use]
    pub fn read_text(&self, read: &mut dyn FnMut(&Reference) -> Reading, unshared: &str) -> String {
        self.blocks
            .iter()
            .map(|b| read_block(b, read, unshared))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// What a row shows of it to one reader: the first line with text of
    /// [`Self::read_text`].
    #[must_use]
    pub fn read_excerpt(
        &self,
        read: &mut dyn FnMut(&Reference) -> Reading,
        unshared: &str,
    ) -> String {
        for b in &self.blocks {
            if b.text.trim().is_empty() {
                continue;
            }
            let text = read_block(b, read, unshared);
            if let Some(line) = text.lines().map(str::trim).find(|line| !line.is_empty()) {
                return line.to_owned();
            }
        }
        String::new()
    }

    /// Whether any run of it is a `mention` mark naming `member` (`tilo_reference::embed::MARK`):
    /// what a mention count counts, read the way the system's mention notices read it.
    #[must_use]
    pub fn mentions(&self, member: &crate::ids::MemberId) -> bool {
        self.blocks.iter().any(|b| {
            b.marks.iter().any(|m| {
                m.name == MENTION
                    && matches!(&m.value, MarkValue::Str(value)
                        if Reference::of_mark(value).as_ref().and_then(Reference::as_member) == Some(member))
            })
        })
    }

    /// Every reference it holds, in the order the text says them, each once: a run mentioning
    /// one, and a paragraph projecting one (an embed), which links it here as a mention does.
    #[must_use]
    pub fn references(&self) -> Vec<Reference> {
        let mut out: Vec<Reference> = Vec::new();
        for b in &self.blocks {
            let mut marks: Vec<&MarkSpan> = b
                .marks
                .iter()
                .filter(|m| m.name == MENTION || m.name == PROJECTION)
                .collect();
            marks.sort_by_key(|m| m.start);
            for m in marks {
                if let MarkValue::Str(v) = &m.value
                    && let Some(r) = Reference::of_mark(v)
                    && !out.contains(&r)
                {
                    out.push(r);
                }
            }
        }
        out
    }

    /// The references the text projects (an embed): what a card of it shows of itself, one
    /// level deep. Empty for text that only mentions and links.
    #[must_use]
    pub fn projections(&self) -> Vec<Reference> {
        let mut out: Vec<Reference> = Vec::new();
        for block in &self.blocks {
            for mark in &block.marks {
                if mark.name != PROJECTION {
                    continue;
                }
                if let MarkValue::Str(value) = &mark.value
                    && let Some(reference) = Reference::of_mark(value)
                    && !out.contains(&reference)
                {
                    out.push(reference);
                }
            }
        }
        out
    }

    /// The paragraph more text continues: the last one, or a new one when there is none or the
    /// last is a block of its own (an embed), which text never runs on into.
    fn open_paragraph(&mut self) -> Option<&mut BlockView> {
        if self.blocks.last().is_none_or(projects) {
            self.blocks.push(paragraph(""));
        }
        self.blocks.last_mut()
    }

    /// Append `text` as a run of the paragraph the text continues ([`Self::open_paragraph`]),
    /// named by `mark` when it is more than words.
    fn push_run(&mut self, text: &str, mark: Option<(&str, MarkValue)>) {
        let Some(last) = self.open_paragraph() else {
            return;
        };
        let start = last.text.chars().count();
        last.text.push_str(text);
        let end = last.text.chars().count();
        if let Some((name, value)) = mark
            && start < end
        {
            last.marks.push(MarkSpan {
                start,
                end,
                name: name.to_owned(),
                value,
            });
        }
    }

    /// Append `block`, which is a block of its own (an embed): it takes the place of the empty
    /// paragraph a line break left open ([`left_open`]), since that break already ended the
    /// paragraph it followed.
    fn push_own_block(&mut self, block: BlockView) {
        match self.blocks.last_mut() {
            Some(last) if left_open(last) => *last = block,
            _ => self.blocks.push(block),
        }
    }

    /// Append `label` as a run referring to `to`, after the text so far, in the last paragraph
    /// (a new one when there is none).
    pub fn push_reference(&mut self, label: &str, to: &Reference) {
        self.push_run(label, Some((MENTION, MarkValue::Str(to.mark_value()))));
    }

    /// Append the moment `at` (RFC 3339) as a run every reader reads in their own zone and
    /// language (`tilo_doc::inline_time`); the run is the moment as written, for a reader that
    /// shows text as it is.
    pub fn push_time(&mut self, at: &str) {
        self.push_run(
            at,
            Some((
                tilo_doc::inline_time::MARK,
                MarkValue::Str(
                    tilo_doc::inline_time::InlineTime {
                        at: at.to_owned(),
                        show: tilo_doc::inline_time::Show::default(),
                    }
                    .mark_value(),
                ),
            )),
        );
    }

    /// Append `label` as a paragraph of its own projecting `to` (an embed): what a card of it
    /// shows where the text is drawn, opening it.
    pub fn push_projection(&mut self, label: &str, to: &Reference) {
        self.push_own_block(BlockView {
            id: String::new(),
            kind: "paragraph".to_owned(),
            text: label.to_owned(),
            marks: vec![MarkSpan {
                start: 0,
                end: label.chars().count(),
                name: PROJECTION.to_owned(),
                value: MarkValue::Str(to.mark_value()),
            }],
            attrs: std::collections::BTreeMap::new(),
            children: Vec::new(),
        });
    }

    /// This text with `other` following it as paragraphs of its own
    /// (`r.appended(other)`): each paragraph of `other` starts one, the way appending a
    /// document to another reads, where [`Self::push_rich`] continues the last paragraph when it
    /// holds text. An empty paragraph a trailing line break left open is the place `other`'s
    /// first paragraph starts ([`left_open`]).
    #[must_use]
    pub fn appended(&self, other: &Self) -> Self {
        let mut out = self.clone();
        let mut blocks = other.blocks.iter();
        if let Some(first) = blocks.next() {
            out.push_own_block(BlockView {
                id: String::new(),
                ..first.clone()
            });
        }
        out.blocks.extend(blocks.map(|b| BlockView {
            id: String::new(),
            ..b.clone()
        }));
        out
    }

    /// Append `other` with its formatting: its first paragraph continues the last one, the
    /// rest follow it. A paragraph that is one projection (an embed) is a block of its own, so
    /// it never continues the paragraph before it, and text never runs on into it.
    pub fn push_rich(&mut self, other: &Self) {
        let mut blocks = other.blocks.iter();
        let Some(first) = blocks.next() else {
            return;
        };
        let own = BlockView {
            id: String::new(),
            ..first.clone()
        };
        if projects(first) {
            self.push_own_block(own);
        } else if self.blocks.is_empty() {
            self.blocks.push(own);
        } else {
            let Some(last) = self.open_paragraph() else {
                return;
            };
            let shift = last.text.chars().count();
            last.text.push_str(&first.text);
            last.marks.extend(first.marks.iter().map(|m| MarkSpan {
                start: m.start.saturating_add(shift),
                end: m.end.saturating_add(shift),
                ..m.clone()
            }));
        }
        self.blocks.extend(blocks.map(|b| BlockView {
            id: String::new(),
            ..b.clone()
        }));
    }

    /// Append `text`, unformatted, to the last paragraph; a line break starts a new one. Text a
    /// paragraph ends with (`"…\n"`) leaves the next line open: the paragraph after it holds
    /// only what comes next, and a block of its own takes its place rather than after
    /// an empty one. An empty text alone adds no paragraph, so `RichText("")` is the empty text
    /// a field shows no line of, not a line of its own.
    pub fn push_text(&mut self, text: &str) {
        let mut lines = text.split('\n');
        match lines.next() {
            Some("") if self.blocks.is_empty() && lines.clone().next().is_none() => {}
            Some(first) => self.push_run(first, None),
            None => {}
        }
        for line in lines {
            self.blocks.push(paragraph(line));
        }
    }

    /// This text with the mark `name` valued `value` over `start..end` of the paragraph at
    /// `anchor`: what an app writes when a comment anchors to the words it is about, in the same
    /// change that makes the comment, so the two can never disagree. The range is counted in
    /// characters of the paragraph's words, and one past its end reaches its end.
    ///
    /// # Errors
    /// When the text holds no paragraph at that anchor, or the range covers no words.
    pub fn marked(
        &self,
        name: &str,
        value: &str,
        anchor: &str,
        start: usize,
        end: usize,
    ) -> Result<Self, String> {
        let block = self
            .at_anchor(anchor)
            .ok_or_else(|| format!("this text holds no paragraph at {anchor}"))?;
        let index = self
            .anchors()
            .iter()
            .position(|(_, at)| std::ptr::eq(*at, block))
            .ok_or_else(|| format!("this text holds no paragraph at {anchor}"))?;
        let len = block.text.chars().count();
        let start = start.min(len);
        let end = end.clamp(start, len);
        if start == end {
            return Err(format!(
                "the mark at {anchor} covers no words: {start}..{end} of {len}"
            ));
        }
        let mut out = self.clone();
        if let Some(target) = out.blocks.get_mut(index) {
            target.marks.push(MarkSpan {
                start,
                end,
                name: name.to_owned(),
                value: MarkValue::Str(value.to_owned()),
            });
        }
        Ok(out)
    }

    /// The document's styles a person may set a paragraph in: the built-in ones, then the ones
    /// its table adds, by name.
    #[must_use]
    pub fn style_names(&self) -> Vec<String> {
        let mut names: Vec<String> = BUILT_IN_STYLES.iter().map(|s| (*s).to_owned()).collect();
        for name in self.styles.iter().flat_map(|t| t.keys()) {
            if !names.contains(name) {
                names.push(name.clone());
            }
        }
        names
    }

    /// One part of the look of the style `style`, as words (`"serif"`, `"14"`, `"true"`,
    /// `"#cf222e"`), and nothing where the style does not set it.
    #[must_use]
    pub fn style_look(&self, style: &str, key: &str) -> String {
        match self
            .styles
            .as_ref()
            .and_then(|t| t.get(style))
            .and_then(|look| look.get(key))
        {
            Some(tilo_doc::AttrVal::Str(text)) => text.clone(),
            Some(tilo_doc::AttrVal::Float(n)) => format!("{n}"),
            Some(tilo_doc::AttrVal::Int(n)) => n.to_string(),
            Some(tilo_doc::AttrVal::Bool(b)) => b.to_string(),
            _ => String::new(),
        }
    }

    /// This text with the style `style` setting `key` to `value`: the style is made if the
    /// table has none of that name. Every paragraph set in it takes the look.
    ///
    /// # Errors
    /// When `key` is no part of a style's look, or `value` is not one it takes.
    pub fn style_set(&self, style: &str, key: &str, value: &str) -> Result<Self, String> {
        let style = style.trim();
        if style.is_empty() {
            return Err("a style needs a name".to_owned());
        }
        let number = |what: &str| {
            value
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite() && *n >= 0.0)
                .map(tilo_doc::AttrVal::Float)
                .ok_or_else(|| format!("a style's {what} is a number of points, not {value}"))
        };
        let attr = match key {
            "font" => match value {
                "sans" | "serif" | "mono" => tilo_doc::AttrVal::Str(value.to_owned()),
                _ => {
                    return Err(format!(
                        "a style's face is sans, serif or mono, not {value}"
                    ));
                }
            },
            "size" | "space_before" | "space_after" | "indent" => number(key)?,
            "line_spacing" => number("line spacing")?,
            "bold" | "italic" => match value {
                "true" => tilo_doc::AttrVal::Bool(true),
                "false" => tilo_doc::AttrVal::Bool(false),
                _ => {
                    return Err(format!(
                        "a style is {key} or not: true or false, not {value}"
                    ));
                }
            },
            "color"
                if value.strip_prefix('#').is_some_and(|hex| {
                    hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit())
                }) =>
            {
                tilo_doc::AttrVal::Str(value.to_owned())
            }
            "color" => return Err(format!("a style's colour is #rrggbb, not {value}")),
            "align" => match value {
                "left" | "center" | "right" | "justify" => tilo_doc::AttrVal::Str(value.to_owned()),
                _ => {
                    return Err(format!(
                        "a style aligns left, center, right or justify, not {value}"
                    ));
                }
            },
            _ => return Err(format!("a style has no {key}")),
        };
        let mut out = self.clone();
        out.styles
            .get_or_insert_with(Styles::new)
            .entry(style.to_owned())
            .or_default()
            .insert(key.to_owned(), attr);
        Ok(out)
    }

    /// This text with a new style `named` that looks as `style` does: what a person edits to
    /// make a variant of a style without changing the paragraphs set in it.
    ///
    /// # Errors
    /// When a style of that name is already there.
    pub fn style_copied(&self, style: &str, named: &str) -> Result<Self, String> {
        let named = named.trim();
        if named.is_empty() {
            return Err("a style needs a name".to_owned());
        }
        if self.style_names().iter().any(|n| n == named) {
            return Err(format!("the document already has a style called {named}"));
        }
        let look = self
            .styles
            .as_ref()
            .and_then(|t| t.get(style))
            .cloned()
            .unwrap_or_default();
        let mut out = self.clone();
        out.styles
            .get_or_insert_with(Styles::new)
            .insert(named.to_owned(), look);
        Ok(out)
    }

    /// This text without the style `style`: its paragraphs go back to the body's look, keeping
    /// their own. A built-in style is never deleted.
    ///
    /// # Errors
    /// When `style` is built in, or the document has no style of that name.
    pub fn style_removed(&self, style: &str) -> Result<Self, String> {
        if BUILT_IN_STYLES.contains(&style) {
            return Err(format!("{style} is one of the styles every document has"));
        }
        let mut out = self.clone();
        let held = out.styles.as_mut().and_then(|t| t.remove(style));
        if held.is_none() {
            return Err(format!("the document has no style called {style}"));
        }
        for block in &mut out.blocks {
            if block.str_attr("style") == Some(style) {
                block.attrs.remove("style");
            }
        }
        Ok(out)
    }

    /// The places of this text's tables in [`Self::blocks`], in order: the paragraphs that are a
    /// table's Markdown source.
    fn table_places(&self) -> Vec<usize> {
        self.blocks
            .iter()
            .enumerate()
            .filter(|(_, b)| b.attrs.contains_key(tilo_doc::table_source::ATTR))
            .map(|(at, _)| at)
            .collect()
    }

    /// This text with its `table`th table (counted from 1) changed by `edit` at the cell at
    /// `row` (its head 0) and `column` (from 0): `add-row`, `add-column`, `delete-row`,
    /// `delete-column`, or `delete-table` for the whole of it. Only that table's paragraph
    /// changes, as the editor's own grid changes it, so the words around it, their marks and
    /// the comments anchored in them stay as they are. A row or column added past the last
    /// is added after the last.
    ///
    /// # Errors
    /// When the text holds no such table or cell, the edit is not one of these, or it would take
    /// a table's last row or column.
    pub fn table_edited(
        &self,
        table: usize,
        edit: &str,
        row: usize,
        column: usize,
    ) -> Result<Self, String> {
        let at = self.table_at(table)?;
        let mut out = self.clone();
        if edit == "delete-table" {
            out.blocks.remove(at);
            return Ok(out);
        }
        let kind = tilo_doc::table_source::TableEdit::named(edit).ok_or_else(|| {
            format!(
                "a table is edited by add-row, add-column, delete-row, delete-column or \
                 delete-table, not {edit}"
            )
        })?;
        let block = self
            .blocks
            .get(at)
            .ok_or_else(|| format!("table {table} is not in this text"))?;
        let rows = tilo_doc::table_source::data_rows(&block.text);
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        let adding = matches!(
            kind,
            tilo_doc::table_source::TableEdit::AddRow
                | tilo_doc::table_source::TableEdit::AddColumn
        );
        let (row, column) = if adding {
            (
                row.min(rows.len().saturating_sub(1)),
                column.min(columns.saturating_sub(1)),
            )
        } else {
            (row, column)
        };
        let made = tilo_doc::table_source::restructured(&block.text, row, column, kind)
            .ok_or_else(|| {
                format!(
                    "table {table} has no row {row} and column {column} to {edit}, or it is the \
                     last one"
                )
            })?;
        out.blocks
            .get_mut(at)
            .ok_or_else(|| format!("table {table} is not in this text"))?
            .text = made.source;
        Ok(out)
    }

    /// This text with the cell at `row` (the head 0) and `column` of its `table`th table reading
    /// `text`: only that cell's words are rewritten.
    ///
    /// # Errors
    /// When the text holds no such table or cell.
    pub fn cell_written(
        &self,
        table: usize,
        row: usize,
        column: usize,
        text: &str,
    ) -> Result<Self, String> {
        let at = self.table_at(table)?;
        let mut out = self.clone();
        let block = self
            .blocks
            .get(at)
            .ok_or_else(|| format!("table {table} is not in this text"))?;
        let rows = tilo_doc::table_source::data_rows(&block.text);
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        if row >= rows.len() || column >= columns {
            return Err(format!(
                "table {table} has {} rows and {columns} columns, so no cell at {row}, {column}",
                rows.len()
            ));
        }
        if let Some(written) = tilo_doc::table_source::with_cell(&block.text, row, column, text) {
            out.blocks
                .get_mut(at)
                .ok_or_else(|| format!("table {table} is not in this text"))?
                .text = written;
        }
        Ok(out)
    }

    /// The place of the `table`th table, counted from 1.
    fn table_at(&self, table: usize) -> Result<usize, String> {
        let places = self.table_places();
        table
            .checked_sub(1)
            .and_then(|i| places.get(i).copied())
            .ok_or_else(|| match places.len() {
                0 => "this text holds no table".to_owned(),
                n => format!("this text holds {n} tables, so no table {table}"),
            })
    }

    /// This text with `find` replaced by `with`, the first time it stands or every time, in each
    /// paragraph's own words: a paragraph's marks stay over the words that stay, a mark around
    /// the replaced words covers what replaced them, and a paragraph without `find` is left as it
    /// was. Answers the text and how many were replaced; `find` never spans two paragraphs.
    #[must_use]
    pub fn replaced(&self, find: &str, with: &str, all: bool) -> (Self, usize) {
        let mut out = self.clone();
        let mut count = 0usize;
        if find.is_empty() {
            return (out, 0);
        }
        let found_chars = find.chars().count();
        let with_chars = with.chars().count();
        for block in &mut out.blocks {
            if !all && count > 0 {
                break;
            }
            if !block.text.contains(find) {
                continue;
            }
            let mut text = String::with_capacity(block.text.len());
            let mut rest = block.text.as_str();
            // Where each replacement stands, in characters of the words as they are written now.
            let mut chars_before = 0usize;
            let mut edits: Vec<usize> = Vec::new();
            while let Some((head, tail)) = rest.split_once(find) {
                if !all && count > 0 {
                    break;
                }
                text.push_str(head);
                chars_before = chars_before.saturating_add(head.chars().count());
                edits.push(chars_before);
                text.push_str(with);
                chars_before = chars_before.saturating_add(with_chars);
                rest = tail;
                count = count.saturating_add(1);
            }
            text.push_str(rest);
            block.text = text;
            for at in edits {
                // `at` is where the replacement starts in the new words; marks are still counted
                // in the old ones from there on.
                let old_end = at.saturating_add(found_chars);
                let shift = |pos: usize, is_end: bool| -> usize {
                    if pos <= at {
                        pos
                    } else if pos >= old_end {
                        pos.saturating_sub(found_chars).saturating_add(with_chars)
                    } else if is_end {
                        at.saturating_add(with_chars)
                    } else {
                        at
                    }
                };
                for mark in &mut block.marks {
                    mark.start = shift(mark.start, false);
                    mark.end = shift(mark.end, true);
                }
            }
            block.marks.retain(|m| m.start < m.end);
        }
        (out, count)
    }

    /// Each paragraph's anchor and its block: `¶1`, `¶2`, …, with the items of a list counted
    /// under the list's own number (`¶2.1`, `¶2.2`), as agents and quotes cite them.
    #[must_use]
    pub fn anchors(&self) -> Vec<(String, &BlockView)> {
        let mut out = Vec::with_capacity(self.blocks.len());
        let mut top = 0usize;
        let mut item = 0usize;
        let mut in_list = false;
        for b in &self.blocks {
            if b.kind == "list_item" {
                if !in_list {
                    top = top.saturating_add(1);
                    item = 0;
                    in_list = true;
                }
                item = item.saturating_add(1);
                out.push((format!("¶{top}.{item}"), b));
            } else {
                in_list = false;
                top = top.saturating_add(1);
                out.push((format!("¶{top}"), b));
            }
        }
        out
    }

    /// The paragraph `anchor` (`¶2`, `¶2.1`, with or without the `¶`) names; a list's own
    /// number names its first item.
    #[must_use]
    pub fn at_anchor(&self, anchor: &str) -> Option<&BlockView> {
        let wanted = anchor.trim().trim_start_matches('¶');
        let anchors = self.anchors();
        anchors
            .iter()
            .find(|(a, _)| a.trim_start_matches('¶') == wanted)
            .or_else(|| {
                let first = format!("{wanted}.1");
                anchors
                    .iter()
                    .find(|(a, _)| a.trim_start_matches('¶') == first)
            })
            .map(|(_, b)| *b)
    }

    /// The anchor of the paragraph whose id is `block`.
    #[must_use]
    pub fn anchor_of(&self, block: &str) -> Option<String> {
        self.anchors()
            .into_iter()
            .find(|(_, b)| !b.id.is_empty() && b.id == block)
            .map(|(a, _)| a)
    }

    /// How many paragraphs it holds, the paragraphs a list item holds counted with it
    /// ([`Self::with_block`]'s places).
    #[must_use]
    pub fn paragraph_count(&self) -> usize {
        fn count(blocks: &[BlockView]) -> usize {
            blocks
                .iter()
                .map(|block| 1usize.saturating_add(count(&block.children)))
                .sum()
        }
        // A text that says nothing still holds the one paragraph a person writes into, which
        // every editor shows and an agent names as paragraph 0.
        count(&self.blocks).max(1)
    }

    /// The way from the text's own paragraphs down to the one at `place`: the index of each
    /// block to walk, from the top. The place is counted as block search counts it: each
    /// paragraph before the paragraphs it holds, in the order they are read.
    fn path_to(&self, place: usize) -> Option<Vec<usize>> {
        fn walk(blocks: &[BlockView], place: &mut usize, path: &mut Vec<usize>) -> bool {
            for (index, block) in blocks.iter().enumerate() {
                path.push(index);
                if *place == 0 {
                    return true;
                }
                *place = place.saturating_sub(1);
                if walk(&block.children, place, path) {
                    return true;
                }
                path.pop();
            }
            false
        }
        let mut path = Vec::new();
        let mut place = place;
        walk(&self.blocks, &mut place, &mut path).then_some(path)
    }

    /// This text with the paragraph at `place` changed as `change` says: the place counted as
    /// block search counts it ([`Self::paragraph_count`]), which is what a paragraph's address
    /// in a record (`tl:<app>:<id>#<field>.<place>`) names. A paragraph that holds other
    /// paragraphs is the text's own; one inside another, and the paragraphs it holds, are not
    /// changed here.
    ///
    /// # Errors
    /// When the text holds no paragraph at that place, or the place names a paragraph nested in
    /// another.
    pub fn with_block(&self, place: usize, change: &BlockChange) -> Result<Self, String> {
        // A text that says nothing still holds one paragraph: the empty one a person's caret
        // stands in, and the one an agent writes a new note's heading into. Writing it, putting
        // words before it or deleting it leaves the text saying what was written.
        if self.blocks.is_empty() {
            if place != 0 {
                return Err(format!(
                    "the text has no paragraph {place}: it holds {}",
                    self.paragraph_count()
                ));
            }
            let mut out = self.clone();
            match change {
                BlockChange::Replace(blocks) | BlockChange::Insert(blocks) => {
                    out.blocks.clone_from(blocks);
                }
                BlockChange::Delete => {}
            }
            return Ok(out);
        }
        let Some(path) = self.path_to(place) else {
            return Err(format!(
                "the text has no paragraph {place}: it holds {}",
                self.paragraph_count()
            ));
        };
        let Some(index) = path.first().copied().filter(|_| path.len() == 1) else {
            return Err(format!(
                "paragraph {place} is inside another; a paragraph of the text itself is the one changed"
            ));
        };
        let mut out = self.clone();
        if matches!(change, BlockChange::Replace(_))
            && out
                .blocks
                .get(index)
                .is_some_and(|block| !block.children.is_empty())
        {
            return Err(format!(
                "paragraph {place} holds paragraphs of its own; delete it or change one of them"
            ));
        }
        match change {
            BlockChange::Replace(blocks) => {
                out.blocks.splice(index..=index, blocks.iter().cloned());
            }
            BlockChange::Insert(blocks) => {
                out.blocks.splice(index..index, blocks.iter().cloned());
            }
            BlockChange::Delete => {
                out.blocks.remove(index);
            }
        }
        Ok(out)
    }
}

/// How [`RichValue::with_block`] changes the paragraph at a place.
#[derive(Clone, Debug, PartialEq)]
pub enum BlockChange {
    /// The paragraph reads as these blocks do, in its place.
    Replace(Vec<BlockView>),
    /// These blocks come before the paragraph, which keeps its place after them.
    Insert(Vec<BlockView>),
    /// The paragraph is removed from the text.
    Delete,
}

/// Write `value` as the rich text under the map `obj` of `doc`, making the rich text there
/// first when there is none: as splices and marks of the paragraphs that differ.
pub fn store_under(doc: &mut AutoCommit, obj: &ObjId, value: &RichValue) -> Result<(), String> {
    if tilo_doc::model::open(doc, obj).is_err() {
        tilo_doc::model::init(doc, obj);
    }
    tilo_doc::reconcile_body_under(doc, obj, &value.blocks).map_err(|e| e.to_string())?;
    if let Some(styles) = &value.styles {
        tilo_doc::reconcile_styles_under(doc, obj, styles).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Make the field `key` of the map `parent` hold rich text, empty, when it holds none yet.
pub fn ensure_field(doc: &mut AutoCommit, parent: &ObjId, key: &str) -> Result<ObjId, String> {
    use automerge::ReadDoc as _;
    if let Ok(Some((automerge::Value::Object(ObjType::Map), obj))) = doc.get(parent, key) {
        return Ok(obj);
    }
    let obj = doc
        .put_object(parent, key, ObjType::Map)
        .map_err(|e| e.to_string())?;
    tilo_doc::model::init(doc, &obj);
    Ok(obj)
}

/// The rich text under the map `obj`, as a value; empty when there is none.
#[must_use]
pub fn read_under(doc: &AutoCommit, obj: &ObjId) -> RichValue {
    match tilo_doc::model::open(doc, obj) {
        Ok(c) => RichValue {
            blocks: tilo_doc::model::materialize_region(doc, &c, Region::Body),
            styles: Some(tilo_doc::model::all_styles(doc, &c)).filter(|t| !t.is_empty()),
        },
        Err(_) => RichValue::default(),
    }
}

/// Rich text as a field of a record: `pub body: RichText` stores the body under the field and
/// reads it back as a value, its edits at the field's path.
impl tilo_resource::Settable for RichValue {}

impl tilo_resource::Model for RichValue {
    tilo_resource::leaf_paths!();
    tilo_resource::__own_table!(RichValue);

    fn field_type(_: &mut tilo_resource::TypeSet) -> tilo_resource::FieldType {
        tilo_resource::FieldType::RichText
    }

    fn to_json(&self) -> serde_json::Value {
        serde_json::Value::String(self.markdown())
    }

    fn from_json(value: &serde_json::Value) -> Result<Self, tilo_resource::ModelError> {
        match value {
            serde_json::Value::String(markdown) => {
                Self::from_markdown(markdown).map_err(tilo_resource::ModelError::invalid)
            }
            serde_json::Value::Null => Ok(Self::default()),
            _ => Err(tilo_resource::ModelError::shape("rich text as markdown")),
        }
    }

    fn load(
        doc: &tilo_resource::Doc,
        value: &automerge::Value<'_>,
        id: &ObjId,
    ) -> Result<Self, tilo_resource::ModelError> {
        if !matches!(value, automerge::Value::Object(ObjType::Map)) {
            return Err(tilo_resource::ModelError::shape("rich text"));
        }
        Ok(read_under(doc, id))
    }

    fn missing() -> Result<Self, tilo_resource::ModelError> {
        Ok(Self::default())
    }

    /// Every paragraph's words, for search and a record's own text.
    fn collect_text(&self, out: &mut Vec<String>) {
        out.extend(self.blocks.iter().map(|block| block.text.clone()));
    }

    /// The schema, made with the map holding the value: the body is written into it when the
    /// value is stored, rather than under a map inserted on its own.
    fn fresh(&self, _: automerge::TextEncoding) -> tilo_resource::Fresh {
        tilo_resource::Fresh::Made(tilo_doc::model::schema())
    }

    fn store(
        &self,
        doc: &mut tilo_resource::Doc,
        at: tilo_resource::Slot<'_>,
    ) -> Result<(), tilo_resource::ModelError> {
        let obj = match at.current(doc)? {
            Some((automerge::Value::Object(ObjType::Map), obj)) => obj,
            _ => at.make(doc, &tilo_doc::model::schema())?,
        };
        store_under(doc, &obj, self).map_err(tilo_resource::ModelError::invalid)
    }
}

/// The mark a run the change inserted carries (`tilo_doc`'s and ui-core's `strong`, drawn
/// bold) and the one a run it deleted carries (`strike`, drawn struck): the two ways a
/// diff marks its runs, in the one form the editor and every reader of rich text know.
pub const INSERTED: &str = "strong";
pub const DELETED: &str = "strike";

impl RichValue {
    /// This text with each paragraph cut to what its own marking leaves: the marked runs,
    /// with `words` words of the paragraph around each, so a change deep in a long paragraph
    /// reads with its context and not with the paragraph. A paragraph with no marked run is
    /// no part of the change and is left out.
    #[must_use]
    pub fn related(&self, words: usize) -> Self {
        let blocks = self
            .blocks
            .iter()
            .map(|block| {
                let mut out = block.clone();
                let chars: Vec<char> = block.text.chars().collect();
                let marked: Vec<(usize, usize)> = block
                    .marks
                    .iter()
                    .filter(|m| m.name == INSERTED || m.name == DELETED)
                    .map(|m| (m.start, m.end))
                    .collect();
                if marked.is_empty() {
                    out.text.clear();
                    out.marks.clear();
                    return out;
                }
                let (mut from, mut to) = (
                    marked.iter().map(|(s, _)| *s).min().unwrap_or(0),
                    marked.iter().map(|(_, e)| *e).max().unwrap_or(0),
                );
                for _ in 0..words {
                    from = from.saturating_sub(1);
                    while from > 0 && chars.get(from).is_some_and(|c| c.is_whitespace()) {
                        from = from.saturating_sub(1);
                    }
                }
                for _ in 0..words {
                    to = to.saturating_add(1).min(chars.len());
                    while to < chars.len() && chars.get(to).is_some_and(|c| !c.is_whitespace()) {
                        to = to.saturating_add(1);
                    }
                }
                let mut window: String = String::new();
                if from > 0 {
                    window.push('…');
                    window.push(' ');
                }
                window.extend(chars.get(from..to).unwrap_or_default());
                if to < chars.len() {
                    window.push(' ');
                    window.push('…');
                }
                let prefix: usize = if from > 0 { 2 } else { 0 };
                out.text = window;
                out.marks = block
                    .marks
                    .iter()
                    .filter(|m| m.start >= from && m.end <= to)
                    .map(|m| MarkSpan {
                        start: m.start.saturating_sub(from).saturating_add(prefix),
                        end: m.end.saturating_sub(from).saturating_add(prefix),
                        ..m.clone()
                    })
                    .collect();
                out
            })
            .filter(|block| !block.text.is_empty())
            .collect();
        Self {
            blocks,
            styles: None,
        }
    }
}

/// The words one line of history shows of a change: whitespace as a single space, the words
/// outside the change marked off with an ellipsis, and past [`CHANGED_WORDS`] the start of
/// them and an ellipsis, so a large paste reads as a glance rather than as itself.
fn one_line(words: &[char], before: bool, after: bool) -> String {
    let text: String = words.iter().collect();
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return collapsed;
    }
    let mut out = String::new();
    if before {
        out.push('…');
    }
    out.extend(collapsed.chars().take(CHANGED_WORDS));
    if after || collapsed.chars().count() > CHANGED_WORDS {
        out.push('…');
    }
    out
}

/// How many characters of a change history shows before it cuts the rest.
const CHANGED_WORDS: usize = 80;

impl RichValue {
    /// This text with the recorded change `only` — the value its `ins` or `del` mark carries, or
    /// every change when it names none — accepted or rejected: accepting keeps the words a change
    /// wrote and takes away the words it removed; rejecting does the other way. The words taken
    /// away go, and every mark and comment around them moves with the words that stay. A change
    /// nobody asked about, and every other mark, stays as it is.
    #[must_use]
    pub fn resolved(&self, only: &str, accept: bool) -> Self {
        let mut out = self.clone();
        for block in &mut out.blocks {
            let mine = |span: &MarkSpan| {
                (span.name == MARK_INS || span.name == MARK_DEL)
                    && (only.is_empty() || span.value.as_str() == Some(only))
            };
            if !block.marks.iter().any(mine) {
                continue;
            }
            // The words that go: an accepted deletion's, or a rejected insertion's.
            let mut gone: Vec<std::ops::Range<usize>> = block
                .marks
                .iter()
                .filter(|span| {
                    mine(span)
                        && if accept {
                            span.name == MARK_DEL
                        } else {
                            span.name == MARK_INS
                        }
                })
                .map(|span| span.start..span.end)
                .collect();
            let (text, shifts) = strip_ranges(&block.text, &mut gone);
            block.text = text;
            let kept: Vec<MarkSpan> = block
                .marks
                .iter()
                .filter(|span| !mine(span))
                .filter_map(|span| {
                    let start = shifted(span.start, &shifts);
                    let end = shifted(span.end, &shifts);
                    (start < end).then(|| MarkSpan {
                        start,
                        end,
                        name: span.name.clone(),
                        value: span.value.clone(),
                    })
                })
                .collect();
            block.marks = kept;
        }
        out
    }
}

/// The words `text` left once the ranges `removed` (sorted, merged on the way) are taken out,
/// with where each removal stood beside the shift it made: `(the place it began at, how many
/// characters went)`, in order.
fn strip_ranges(
    text: &str,
    removed: &mut Vec<std::ops::Range<usize>>,
) -> (String, Vec<(usize, isize)>) {
    removed.sort_by_key(|range| range.start);
    let mut merged: Vec<std::ops::Range<usize>> = Vec::with_capacity(removed.len());
    for range in removed.drain(..) {
        if let Some(last) = merged.last_mut()
            && range.start <= last.end
        {
            last.end = last.end.max(range.end);
            continue;
        }
        merged.push(range);
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<char> = Vec::with_capacity(chars.len());
    let mut shifts: Vec<(usize, isize)> = Vec::with_capacity(merged.len());
    let mut cursor = 0usize;
    let mut removed_total = 0isize;
    for range in merged {
        let (start, end) = (range.start.min(chars.len()), range.end.min(chars.len()));
        out.extend(chars.iter().take(start).skip(cursor).copied());
        let length = isize::try_from(end.saturating_sub(start)).unwrap_or(isize::MAX);
        removed_total = removed_total.saturating_add(length);
        shifts.push((start, removed_total.saturating_neg()));
        cursor = end;
    }
    out.extend(chars.iter().skip(cursor).copied());
    (out.into_iter().collect(), shifts)
}

/// Where a character `at` of the words before a stripping stands after it.
fn shifted(at: usize, shifts: &[(usize, isize)]) -> usize {
    let shift = shifts
        .iter()
        .rev()
        .find(|(start, _)| *start <= at)
        .map_or(0, |(_, shift)| *shift);
    at.saturating_add_signed(shift)
}

/// The value a window's rich text says, as the runtime holds it: its paragraphs with their marks
/// and attributes. The paragraphs have no names here — the store gives each its own when the text
/// is written — so an edit of one is matched to the stored one by what it says.
#[must_use]
pub fn value_of(rich: &tilo_ui_graph::rich::RichText) -> RichValue {
    let attr = |value: &tilo_ui_graph::rich::Attr| match value {
        tilo_ui_graph::rich::Attr::Int(number) => tilo_doc::AttrVal::Int(*number),
        tilo_ui_graph::rich::Attr::Bool(flag) => tilo_doc::AttrVal::Bool(*flag),
        tilo_ui_graph::rich::Attr::Text(text) => tilo_doc::AttrVal::Str(text.clone()),
        tilo_ui_graph::rich::Attr::Float(number) => tilo_doc::AttrVal::Float(*number),
    };
    let mark = |value: &tilo_ui_graph::rich::Attr| match value {
        tilo_ui_graph::rich::Attr::Bool(flag) => MarkValue::Bool(*flag),
        tilo_ui_graph::rich::Attr::Int(number) => MarkValue::Int(*number),
        tilo_ui_graph::rich::Attr::Text(text) => MarkValue::Str(text.clone()),
        tilo_ui_graph::rich::Attr::Float(number) => MarkValue::Str(number.to_string()),
    };
    RichValue {
        styles: None,
        blocks: rich
            .blocks
            .iter()
            .map(|block| BlockView {
                id: String::new(),
                kind: block.kind.clone(),
                text: block.text.clone(),
                marks: block
                    .marks
                    .iter()
                    .map(|span| MarkSpan {
                        start: span.start,
                        end: span.end,
                        name: span.name.clone(),
                        value: mark(&span.value),
                    })
                    .collect(),
                attrs: block
                    .attrs
                    .iter()
                    .map(|(key, value)| (key.clone(), attr(value)))
                    .collect(),
                children: Vec::new(),
            })
            .collect(),
    }
}

/// The value `rich` as a window's rich text says it: its paragraphs, marks and attributes, as a
/// control hands them back with a gesture.
#[must_use]
pub fn wire_of(rich: &RichValue) -> tilo_ui_graph::rich::RichText {
    let attr = |value: &tilo_doc::AttrVal| match value {
        tilo_doc::AttrVal::Int(number) => tilo_ui_graph::rich::Attr::Int(*number),
        tilo_doc::AttrVal::Bool(flag) => tilo_ui_graph::rich::Attr::Bool(*flag),
        tilo_doc::AttrVal::Str(text) => tilo_ui_graph::rich::Attr::Text(text.clone()),
        tilo_doc::AttrVal::Float(number) => tilo_ui_graph::rich::Attr::Float(*number),
    };
    let mark = |value: &MarkValue| match value {
        MarkValue::Int(number) => tilo_ui_graph::rich::Attr::Int(*number),
        MarkValue::Bool(flag) => tilo_ui_graph::rich::Attr::Bool(*flag),
        MarkValue::Str(text) => tilo_ui_graph::rich::Attr::Text(text.clone()),
    };
    tilo_ui_graph::rich::RichText {
        blocks: rich
            .blocks
            .iter()
            .map(|block| tilo_ui_graph::rich::Block {
                kind: block.kind.clone(),
                text: block.text.clone(),
                marks: block
                    .marks
                    .iter()
                    .map(|span| tilo_ui_graph::rich::Mark {
                        start: span.start,
                        end: span.end,
                        name: span.name.clone(),
                        value: mark(&span.value),
                    })
                    .collect(),
                attrs: block
                    .attrs
                    .iter()
                    .map(|(key, value)| (key.clone(), attr(value)))
                    .collect(),
            })
            .collect(),
        embeds: Vec::new(),
        styles: rich
            .styles
            .iter()
            .flatten()
            .map(|(name, look)| {
                let look = look.iter().map(|(k, v)| (k.clone(), attr(v))).collect();
                (name.clone(), look)
            })
            .collect(),
    }
}

/// What a field holds after an editor's gesture: the difference between the value the editor was
/// shown (`edits.base`) and the value the gesture made (`edits.now`), spliced paragraph by
/// paragraph into `current`, the value the field holds now.
///
/// A paragraph the gesture did not change is not written, so a change another member made to it
/// meanwhile stays; a paragraph both changed keeps both, spliced where each edited. With
/// `edits.record` the difference is written as tracked changes: the words the gesture wrote are
/// marked `ins` and the words it removed are kept, marked `del`, each stamped with `stamp` — the
/// acting member and when.
#[must_use]
pub fn merged(
    current: &RichValue,
    edits: &tilo_ui_graph::rich::RichEdits,
    stamp: Option<&ChangeStamp>,
) -> RichValue {
    let base = value_of(&edits.base).blocks;
    let now = value_of(&edits.now).blocks;
    let gesture = aligned(&base, &now);
    let mut to_current: Vec<Option<usize>> = vec![None; base.len()];
    for (old, at) in aligned(&base, &current.blocks) {
        if let (Some(old), Some(at)) = (old, at)
            && let Some(slot) = to_current.get_mut(old)
        {
            *slot = Some(at);
        }
    }
    let mut out: Vec<BlockView> = Vec::with_capacity(current.blocks.len());
    let mut cursor = 0usize;
    for (old, made) in gesture {
        match (old, made) {
            (Some(old), Some(made)) => {
                let (Some(before), Some(after)) = (base.get(old), now.get(made)) else {
                    continue;
                };
                if before == after {
                    if let Some(at) = to_current.get(old).copied().flatten() {
                        copied(&mut out, &mut cursor, current, at);
                        if let Some(block) = current.blocks.get(at) {
                            out.push(block.clone());
                        }
                        cursor = at.saturating_add(1);
                    }
                    continue;
                }
                match to_current.get(old).copied().flatten() {
                    Some(at) => {
                        copied(&mut out, &mut cursor, current, at);
                        if let Some(block) = current.blocks.get(at) {
                            out.push(changed(block, before, after, edits.accepted, stamp));
                        }
                        cursor = at.saturating_add(1);
                    }
                    // Someone else removed the paragraph: what the gesture made stands in its
                    // place.
                    None => out.push(inserted(after, stamp)),
                }
            }
            // The gesture removed the paragraph. A recorded removal keeps its words, struck
            // through, until the person accepts it.
            (Some(old), None) => {
                let Some(at) = to_current.get(old).copied().flatten() else {
                    continue;
                };
                copied(&mut out, &mut cursor, current, at);
                if let Some(block) = current.blocks.get(at)
                    && stamp.is_some()
                {
                    out.push(removed(block, stamp));
                }
                cursor = at.saturating_add(1);
            }
            (None, Some(made)) => {
                if let Some(block) = now.get(made) {
                    out.push(inserted(block, stamp));
                }
            }
            (None, None) => {}
        }
    }
    copied(&mut out, &mut cursor, current, current.blocks.len());
    RichValue {
        blocks: out,
        styles: current.styles.clone(),
    }
}

/// The paragraphs of `current` before `until` that nothing has taken yet, in their place.
fn copied(out: &mut Vec<BlockView>, cursor: &mut usize, current: &RichValue, until: usize) {
    while *cursor < until {
        if let Some(block) = current.blocks.get(*cursor) {
            out.push(block.clone());
        }
        *cursor = cursor.saturating_add(1);
    }
}

/// How the paragraphs of two texts pair, in document order: a paragraph that says the same (its
/// kind and its words) on both sides is an anchor, and between two anchors paragraphs pair one to
/// one, a side with more of them left over. `None` on a side is a paragraph only the other has.
fn aligned(old: &[BlockView], new: &[BlockView]) -> Vec<(Option<usize>, Option<usize>)> {
    use std::collections::BTreeMap;
    let mut places: BTreeMap<(&str, &str), Vec<usize>> = BTreeMap::new();
    for (index, block) in old.iter().enumerate() {
        places
            .entry((block.kind.as_str(), block.text.as_str()))
            .or_default()
            .push(index);
    }
    // The anchors: each paragraph of `new` with a twin in `old` after the last one paired.
    let mut anchors: Vec<(usize, usize)> = Vec::new();
    let mut from = 0usize;
    for (index, block) in new.iter().enumerate() {
        let Some(candidates) = places.get(&(block.kind.as_str(), block.text.as_str())) else {
            continue;
        };
        let Some(at) = candidates.iter().find(|candidate| **candidate >= from) else {
            continue;
        };
        anchors.push((*at, index));
        from = at.saturating_add(1);
    }
    let mut out: Vec<(Option<usize>, Option<usize>)> = Vec::new();
    let (mut old_at, mut new_at) = (0usize, 0usize);
    for (old_index, new_index) in anchors
        .into_iter()
        .chain(std::iter::once((old.len(), new.len())))
    {
        let olds: Vec<usize> = (old_at..old_index).collect();
        let news: Vec<usize> = (new_at..new_index).collect();
        let paired = olds.len().min(news.len());
        for step in 0..paired {
            if let (Some(old), Some(new)) = (olds.get(step), news.get(step)) {
                out.push((Some(*old), Some(*new)));
            }
        }
        for index in olds.get(paired..).unwrap_or_default() {
            out.push((Some(*index), None));
        }
        for index in news.get(paired..).unwrap_or_default() {
            out.push((None, Some(*index)));
        }
        if old_index < old.len() {
            out.push((Some(old_index), Some(new_index)));
        }
        old_at = old_index.saturating_add(1);
        new_at = new_index.saturating_add(1);
    }
    out
}

/// A paragraph the gesture wrote: as it reads, with its words marked as the acting member's
/// insertion when the document records changes.
fn inserted(block: &BlockView, stamp: Option<&ChangeStamp>) -> BlockView {
    let mut out = block.clone();
    let Some(stamp) = stamp.and_then(stamp_value) else {
        return out;
    };
    let len = out.text.chars().count();
    if len > 0 {
        out.marks.push(MarkSpan {
            start: 0,
            end: len,
            name: MARK_INS.to_owned(),
            value: stamp,
        });
    }
    out
}

/// A paragraph the gesture removed, kept as it was with its words struck through as the acting
/// member's deletion: the person reads what they took away until they accept it.
fn removed(block: &BlockView, stamp: Option<&ChangeStamp>) -> BlockView {
    let mut out = block.clone();
    let Some(stamp) = stamp.and_then(stamp_value) else {
        return out;
    };
    let len = out.text.chars().count();
    if len > 0 {
        out.marks.push(MarkSpan {
            start: 0,
            end: len,
            name: MARK_DEL.to_owned(),
            value: stamp,
        });
    }
    out
}

/// The value a change mark carries, as the file's change record reads it back.
fn stamp_value(stamp: &ChangeStamp) -> Option<MarkValue> {
    serde_json::to_string(stamp).ok().map(MarkValue::Str)
}

/// What the paragraph `wanted` makes of the stored paragraph `current`: the words it changed
/// spliced where they changed, its kind and look taken from what the gesture made, and with a
/// `stamp` the words written marked as the member's insertion and the words removed kept, marked
/// as their deletion.
#[expect(
    clippy::too_many_lines,
    reason = "a paragraph's words, its marks and its stamp are one change, kept in one place to read"
)]
fn changed(
    current: &BlockView,
    before: &BlockView,
    wanted: &BlockView,
    accepted: bool,
    stamp: Option<&ChangeStamp>,
) -> BlockView {
    let mut out = current.clone();
    out.kind.clone_from(&wanted.kind);
    out.attrs.clone_from(&wanted.attrs);
    // What the person edited, in the words they saw: with no markup shown, the words read as the
    // changes leave them, so the edit is placed on the text as it is written.
    let (have, places) = if accepted {
        accepted_text(&current.text, &current.marks)
    } else {
        (
            current.text.clone(),
            (0..=current.text.chars().count()).collect(),
        )
    };
    // The gesture, as the person made it: what the paragraph said when they were shown it is
    // what their edit is placed by, so a change another member made elsewhere in it stays.
    let (gesture_at, gesture_gone, written) = char_splice(&before.text, &wanted.text);
    let (other_at, other_gone, other_written) = char_splice(&before.text, &have);
    let other_written = other_written.chars().count();
    let at = if gone_stays_put(gesture_at, gesture_gone, other_at) {
        gesture_at
    } else {
        // The words the other member wrote before the gesture push it along.
        gesture_at
            .saturating_sub(other_gone)
            .saturating_add(other_written)
    };
    let gone = gesture_gone;
    let (start, end) = if accepted {
        (
            places
                .get(at)
                .copied()
                .unwrap_or_else(|| have.chars().count()),
            places
                .get(at.saturating_add(gone))
                .copied()
                .unwrap_or_else(|| have.chars().count()),
        )
    } else {
        (at, at.saturating_add(gone))
    };
    let chars: Vec<char> = current.text.chars().collect();
    let kept: String = chars
        .get(start.min(chars.len())..end.min(chars.len()))
        .unwrap_or_default()
        .iter()
        .collect();
    let kept_len = kept.chars().count();
    let written_len = written.chars().count();
    let mut text = String::new();
    text.extend(chars.iter().take(start).copied());
    let started = text.chars().count();
    let mut marks: Vec<MarkSpan> = Vec::new();
    if stamp.is_some() {
        text.push_str(&kept);
        if kept_len > 0
            && let Some(value) = stamp.and_then(stamp_value)
        {
            marks.push(MarkSpan {
                start: started,
                end: started.saturating_add(kept_len),
                name: MARK_DEL.to_owned(),
                value,
            });
        }
    }
    let written_at = text.chars().count();
    text.push_str(&written);
    text.extend(chars.iter().skip(end).copied());
    let total = text.chars().count();
    // Where a position of the words the person saw stands in the text as it is written: the
    // words before it stay, the words written stand past the words a recorded removal keeps, and
    // the words after them move by what was written.
    let place_of = |position: usize| -> usize {
        let tracked = |at: usize| {
            if accepted {
                places
                    .get(at)
                    .copied()
                    .unwrap_or_else(|| have.chars().count())
            } else {
                at
            }
        };
        if position <= at {
            tracked(position)
        } else if position >= at.saturating_add(written_len) {
            tracked(position).saturating_add(written_len)
        } else {
            written_at.saturating_add(position.saturating_sub(at))
        }
    };
    // The look the gesture left: its marks over the words it shows.
    for span in &wanted.marks {
        let (from, to) = (
            place_of(span.start).min(total),
            place_of(span.end).min(total),
        );
        if from < to {
            marks.push(MarkSpan {
                start: from,
                end: to,
                name: span.name.clone(),
                value: span.value.clone(),
            });
        }
    }
    // What the stored paragraph already records stays recorded: another member's changes are not
    // this gesture's to unmark (a view showing no markup does not carry them at all).
    for span in &current.marks {
        if span.name != MARK_INS && span.name != MARK_DEL {
            continue;
        }
        let mapped = if span.end <= start {
            Some((span.start, span.end))
        } else if span.start >= end {
            // The words it covers stay after the words written.
            Some((
                span.start.saturating_add(written_len),
                span.end.saturating_add(written_len),
            ))
        } else {
            None
        };
        if let Some((from, to)) = mapped {
            let (from, to) = (from.min(total), to.min(total));
            if from < to
                && !marks.iter().any(|mark| {
                    mark.name == span.name
                        && mark.value == span.value
                        && mark.start == from
                        && mark.end == to
                })
            {
                marks.push(MarkSpan {
                    start: from,
                    end: to,
                    name: span.name.clone(),
                    value: span.value.clone(),
                });
            }
        }
    }
    if written_len > 0
        && let Some(value) = stamp.and_then(stamp_value)
    {
        marks.push(MarkSpan {
            start: written_at,
            end: written_at.saturating_add(written_len),
            name: MARK_INS.to_owned(),
            value,
        });
    }
    marks.sort_by_key(|mark| (mark.start, mark.end));
    out.text = text;
    out.marks = marks;
    out
}

/// The words `text` reads as when its markup is taken off: the runs marked deleted are not
/// there, and `places[i]` is where the character `i` of the words left stands in the text as it
/// is written (`places[n]` its end).
fn accepted_text(text: &str, marks: &[MarkSpan]) -> (String, Vec<usize>) {
    let total = text.chars().count();
    let mut gone = vec![false; total];
    for span in marks {
        if span.name != MARK_DEL {
            continue;
        }
        for index in span.start.min(total)..span.end.min(total) {
            if let Some(flag) = gone.get_mut(index) {
                *flag = true;
            }
        }
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut places = Vec::with_capacity(total.saturating_add(1));
    for (index, ch) in chars.iter().enumerate() {
        if gone.get(index).copied().unwrap_or(false) {
            continue;
        }
        out.push(*ch);
        places.push(index);
    }
    places.push(total);
    (out, places)
}

/// Whether the gesture `(at, gone)` stands before the change another member made,
/// `(other_at, other_gone)`: the two touch different words, so the other's writing moves the
/// gesture along without touching it.
fn gone_stays_put(at: usize, gone: usize, other_at: usize) -> bool {
    at.saturating_add(gone) <= other_at
}

/// The change from `have` to `wanted` as one splice: how many characters before it, how many of
/// `have` it removes and the characters it writes in their place.
fn char_splice(have: &str, wanted: &str) -> (usize, usize, String) {
    let have: Vec<char> = have.chars().collect();
    let wanted: Vec<char> = wanted.chars().collect();
    let prefix = have
        .iter()
        .zip(&wanted)
        .take_while(|(held, made)| held == made)
        .count();
    let suffix = have
        .iter()
        .rev()
        .zip(wanted.iter().rev())
        .take(
            have.len()
                .saturating_sub(prefix)
                .min(wanted.len().saturating_sub(prefix)),
        )
        .take_while(|(held, made)| held == made)
        .count();
    let removed = have.len().saturating_sub(prefix).saturating_sub(suffix);
    let written: String = wanted
        .iter()
        .skip(prefix)
        .take(wanted.len().saturating_sub(prefix).saturating_sub(suffix))
        .collect();
    (prefix, removed, written)
}

#[cfg(test)]
mod change_tests {
    use super::*;
    use tilo_ui_graph::rich::{Block as WireBlock, RichEdits, RichText};

    fn paragraph(text: &str) -> WireBlock {
        WireBlock {
            kind: "paragraph".to_owned(),
            text: text.to_owned(),
            ..WireBlock::default()
        }
    }

    fn edited(paragraphs: &[&str]) -> RichText {
        RichText {
            blocks: paragraphs.iter().map(|text| paragraph(text)).collect(),
            embeds: Vec::new(),
            styles: std::collections::BTreeMap::new(),
        }
    }

    fn held(paragraphs: &[&str]) -> RichValue {
        RichValue {
            blocks: paragraphs
                .iter()
                .enumerate()
                .map(|(index, text)| BlockView {
                    id: format!("b{index}"),
                    kind: "paragraph".to_owned(),
                    text: (*text).to_owned(),
                    marks: Vec::new(),
                    attrs: std::collections::BTreeMap::new(),
                    children: Vec::new(),
                })
                .collect(),
            styles: None,
        }
    }

    fn ada() -> ChangeStamp {
        ChangeStamp {
            author: "Ada".to_owned(),
            date: "2026-11-28T10:00:00Z".to_owned(),
            identity: "u-ada".to_owned(),
            id: "ada-1".to_owned(),
        }
    }

    fn stamped(value: &MarkValue, identity: &str) -> bool {
        let MarkValue::Str(json) = value else {
            return false;
        };
        let Some(stamp) = tilo_doc_codecs::rich::change_stamp(json) else {
            return false;
        };
        stamp.identity == identity
    }

    fn gesture(base: &[&str], now: &[&str], record: bool) -> RichEdits {
        RichEdits {
            base: edited(base),
            now: edited(now),
            record,
            accepted: false,
        }
    }

    #[test]
    fn an_empty_text_is_no_paragraph_and_a_line_break_opens_one() {
        let mut empty = RichValue::default();
        empty.push_text("");
        assert!(empty.blocks.is_empty(), "an empty text adds no paragraph");

        let mut parted = RichValue::default();
        parted.push_text("");
        parted.push_text("words");
        assert_eq!(
            texts(&parted),
            ["words"],
            "an empty part does not open a line"
        );

        let mut broke = RichValue::default();
        broke.push_text("\n");
        assert_eq!(texts(&broke), ["", ""], "a line break opens a second line");

        let mut continued = RichValue::default();
        continued.push_text("words");
        continued.push_text("");
        assert_eq!(
            texts(&continued),
            ["words"],
            "an empty text does not split its paragraph"
        );
    }

    fn texts(value: &RichValue) -> Vec<&str> {
        value
            .blocks
            .iter()
            .map(|block| block.text.as_str())
            .collect()
    }

    #[test]
    fn a_recorded_gesture_marks_the_words_it_wrote_and_keeps_the_words_it_removed() {
        let current = held(&["The cat sat."]);
        let merged = merged(
            &current,
            &gesture(&["The cat sat."], &["The dog sat."], true),
            Some(&ada()),
        );
        assert_eq!(merged.blocks.len(), 1);
        let block = &merged.blocks[0];
        assert_eq!(
            block.text, "The catdog sat.",
            "the removed words stay, the written ones stand after them"
        );
        let deletion = block
            .marks
            .iter()
            .find(|mark| mark.name == MARK_DEL)
            .expect("the words removed are marked");
        assert_eq!(
            (deletion.start, deletion.end),
            (4, 7),
            "`cat`, struck through"
        );
        assert!(
            stamped(&deletion.value, "u-ada"),
            "the deletion carries the member's identity"
        );
        let insertion = block
            .marks
            .iter()
            .find(|mark| mark.name == MARK_INS)
            .expect("the words written are marked");
        assert_eq!(
            (insertion.start, insertion.end),
            (7, 10),
            "`dog`, underlined"
        );
        assert!(stamped(&insertion.value, "u-ada"));
        let MarkValue::Str(json) = &insertion.value else {
            panic!("a stamp");
        };
        let stamp = tilo_doc_codecs::rich::change_stamp(json).unwrap();
        assert_eq!(
            stamp.author, "Ada",
            "the file names the member as the workspace does"
        );
        assert_eq!(stamp.date, "2026-11-28T10:00:00Z");
    }

    #[test]
    fn a_paragraph_the_gesture_wrote_is_marked_as_its_members() {
        let current = held(&["One."]);
        let merged = merged(
            &current,
            &gesture(&["One."], &["One.", "Two."], true),
            Some(&ada()),
        );
        assert_eq!(merged.blocks.len(), 2);
        let written = &merged.blocks[1];
        assert_eq!(written.text, "Two.");
        let insertion = written
            .marks
            .iter()
            .find(|mark| mark.name == MARK_INS)
            .expect("marked");
        assert_eq!((insertion.start, insertion.end), (0, 4));
        assert!(stamped(&insertion.value, "u-ada"));
    }

    #[test]
    fn a_paragraph_the_gesture_removed_goes_when_nothing_is_recorded() {
        let current = held(&["One.", "Two."]);
        let merged = merged(
            &current,
            &gesture(&["One.", "Two."], &["One."], false),
            None,
        );
        assert_eq!(merged.blocks.len(), 1, "the paragraph is gone");
        assert_eq!(merged.blocks[0].text, "One.");
    }

    #[test]
    fn a_paragraph_the_gesture_removed_is_kept_struck_through() {
        let current = held(&["One.", "Two."]);
        let merged = merged(
            &current,
            &gesture(&["One.", "Two."], &["One."], true),
            Some(&ada()),
        );
        assert_eq!(
            merged.blocks.len(),
            2,
            "the paragraph stays until someone accepts its removal"
        );
        let gone = &merged.blocks[1];
        assert_eq!(gone.text, "Two.");
        let deletion = gone
            .marks
            .iter()
            .find(|mark| mark.name == MARK_DEL)
            .expect("marked");
        assert_eq!((deletion.start, deletion.end), (0, 4));
        assert!(stamped(&deletion.value, "u-ada"));
    }

    #[test]
    fn two_members_editing_apart_keep_both_changes() {
        // Ada's gesture was made against the text before Ben's edit reached her.
        let current = held(&["one two three four"]);
        let merged = merged(
            &current,
            &gesture(&["one two three"], &["one X two three"], true),
            Some(&ada()),
        );
        // Ben's own edit is the same paragraph's tail: the gesture's splice is placed against
        // what the field holds now, not against what Ada was shown.
        let block = &merged.blocks[0];
        assert!(
            block.text.contains('X'),
            "Ada's words are written: {}",
            block.text
        );
        assert!(
            block.text.ends_with("four") || block.text.contains("four"),
            "Ben's words stay: {}",
            block.text
        );
    }

    #[test]
    fn a_gesture_touches_only_the_paragraphs_it_changed() {
        let current = held(&["One, as Ben left it.", "Two."]);
        let merged = merged(
            &current,
            &gesture(&["One.", "Two."], &["One.", "Two, as Ada left it."], false),
            None,
        );
        assert_eq!(
            merged.blocks[0].text, "One, as Ben left it.",
            "the paragraph Ada did not touch stays"
        );
        assert_eq!(merged.blocks[1].text, "Two, as Ada left it.");
    }

    #[test]
    fn without_recording_no_word_is_marked_and_the_edit_merges() {
        let current = held(&["The cat sat."]);
        let merged = merged(
            &current,
            &gesture(&["The cat sat."], &["The dog sat."], false),
            None,
        );
        assert_eq!(merged.blocks[0].text, "The dog sat.");
        assert!(
            merged.blocks[0]
                .marks
                .iter()
                .all(|mark| mark.name != MARK_INS && mark.name != MARK_DEL),
            "nothing is marked: {:?}",
            merged.blocks[0].marks
        );
    }

    #[test]
    fn an_edit_of_the_accepted_reading_lands_on_the_text_as_it_is_written() {
        let mut current = held(&["The cat sat."]);
        current.blocks[0].marks.push(MarkSpan {
            start: 4,
            end: 7,
            name: MARK_DEL.to_owned(),
            value: stamp_value(&ada()).unwrap(),
        });
        // No markup shown: the person reads "The  sat." and writes "The  sit.".
        let base = tilo_ui_graph::rich::RichEdits {
            base: edited(&["The  sat."]),
            now: edited(&["The  sit."]),
            record: true,
            accepted: true,
        };
        let merged = merged(&current, &base, Some(&ada()));
        let block = &merged.blocks[0];
        assert_eq!(
            block.text, "The cat sait.",
            "the word replaced stands as its deletion and its insertion: {}",
            block.text
        );
        assert!(
            block
                .marks
                .iter()
                .any(|mark| mark.name == MARK_DEL && mark.start == 4 && mark.end == 7),
            "the earlier member's deletion stays recorded: {:?}",
            block.marks
        );
        assert!(
            block
                .marks
                .iter()
                .any(|mark| mark.name == MARK_INS && mark.start == 10 && mark.end == 11),
            "the new word is marked where it landed: {:?}",
            block.marks
        );
    }

    #[test]
    fn accepting_a_change_keeps_what_it_wrote_and_takes_away_what_it_removed() {
        let mut value = held(&["The catdog sat."]);
        value.blocks[0].marks.push(MarkSpan {
            start: 4,
            end: 7,
            name: MARK_DEL.to_owned(),
            value: stamp_value(&ada()).unwrap(),
        });
        value.blocks[0].marks.push(MarkSpan {
            start: 7,
            end: 10,
            name: MARK_INS.to_owned(),
            value: stamp_value(&ada()).unwrap(),
        });
        let accepted = value.resolved("", true);
        assert_eq!(accepted.blocks[0].text, "The dog sat.");
        assert!(
            accepted.blocks[0].marks.is_empty(),
            "the change reads as words"
        );
        let rejected = value.resolved("", false);
        assert_eq!(rejected.blocks[0].text, "The cat sat.");
        assert!(rejected.blocks[0].marks.is_empty());
    }

    #[test]
    fn accepting_every_change_takes_the_marks_of_every_gesture() {
        let mut value = held(&["The catdog sat."]);
        value.blocks[0].marks.push(MarkSpan {
            start: 4,
            end: 7,
            name: MARK_DEL.to_owned(),
            value: stamp_value(&ada()).unwrap(),
        });
        value.blocks[0].marks.push(MarkSpan {
            start: 7,
            end: 10,
            name: MARK_INS.to_owned(),
            value: stamp_value(&ada()).unwrap(),
        });
        value.blocks[0].marks.push(MarkSpan {
            start: 12,
            end: 15,
            name: MARK_INS.to_owned(),
            value: MarkValue::Str("another".to_owned()),
        });
        let accepted = value.resolved("", true);
        assert_eq!(accepted.blocks[0].text, "The dog sat.");
        assert!(
            accepted.blocks[0].marks.is_empty(),
            "{:?}",
            accepted.blocks[0].marks
        );
    }

    #[test]
    fn one_change_is_taken_alone() {
        let mut value = held(&["oldnew"]);
        value.blocks[0].marks.push(MarkSpan {
            start: 0,
            end: 3,
            name: MARK_DEL.to_owned(),
            value: MarkValue::Str("d1".to_owned()),
        });
        value.blocks[0].marks.push(MarkSpan {
            start: 3,
            end: 6,
            name: MARK_INS.to_owned(),
            value: MarkValue::Str("i1".to_owned()),
        });
        let one = value.resolved("d1", true);
        assert_eq!(one.blocks[0].text, "new");
        assert_eq!(
            one.blocks[0].marks.len(),
            1,
            "the insertion still stands as a change"
        );
        let both = one.resolved("i1", false);
        assert_eq!(both.blocks[0].text, "");
        assert!(both.blocks[0].marks.is_empty());
    }
}
