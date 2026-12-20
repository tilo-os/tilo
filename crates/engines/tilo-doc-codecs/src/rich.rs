//! A Markdown document as the blocks a rich-text field holds, and back: a codec's Markdown is
//! imported into a scratch document and read as its blocks, and blocks are exported as Markdown.
//!
//! Two blocks are stored the way a view draws them: a picture is the Markdown it is written as,
//! `![alt](source)`, in a paragraph of its own, a table is one paragraph of its Markdown
//! source marked with [`TABLE_SOURCE`], and a table of contents is `[TOC]`, stored as the field
//! block a layout fills with the document's headings.

use std::collections::BTreeMap;

use tilo_doc::document::{MarkSpan, MarkValue};
use tilo_doc::snapshot::{AttrVal, BlockView};

use crate::format::CodecError;

pub const TABLE_SOURCE: &str = tilo_doc::table_source::ATTR;

/// The attribute a table's paragraph keeps its cells' marks under, as JSON: one list of
/// [`MarkSpan`] a cell, in the order the cells stand in the paragraph's Markdown source. The
/// source says the cells' words; this says what a file put over those words (a comment, a
/// tracked change), so a table written back into a file keeps both.
const TABLE_CELL_MARKS: &str = "table-cell-marks";

/// The scheme a picture's bytes read at in the Markdown the editor keeps it as:
/// `![](tilo-blob://<hash>)`.
const BLOB_SCHEME: &str = "tilo-blob://";

/// The attribute a picture's paragraph keeps under, as JSON: the size, placement and words the
/// file gave the picture, so a save writes it back with them.
const PICTURE_ATTRS: &str = "picture-attrs";

/// The line a table of contents is written as, in Markdown: what a person types and what a
/// document written out carries, in the one form every Markdown reader keeps as text.
pub use tilo_doc::schema::TOC_LINE;

/// A Markdown document as the blocks a rich-text field holds: headings, paragraphs, lists,
/// checklists, quotes, callouts, code (a formula is a fenced block of its own language), a
/// divider, tables, pictures and the inline marks Markdown carries.
///
/// # Errors
///
/// Why the text is not a document: more than [`crate::convert::MAX_DOCUMENT_BYTES`].
pub fn blocks_of_markdown(markdown: &str) -> Result<Vec<BlockView>, CodecError> {
    let (document, _) = crate::convert::import("md", markdown.as_bytes())?;
    Ok(editor_blocks(&document.as_ref().materialize().blocks))
}

/// An HTML document as the blocks a rich-text field holds, read by the one HTML importer
/// ([`crate::html`]): a book's chapter, a saved page and pasted markup all read the same way.
///
/// # Errors
///
/// Why the text is not a document: more than [`crate::convert::MAX_DOCUMENT_BYTES`].
#[cfg(feature = "html")]
pub fn blocks_of_html(html: &str) -> Result<Vec<BlockView>, CodecError> {
    let (document, _) = crate::convert::import("html", html.as_bytes())?;
    Ok(editor_blocks(&document.as_ref().materialize().blocks))
}

/// Everything a document file (Word, `OpenDocument`, RTF, HTML, Markdown or plain text) carries
/// for a rich-text editor: its blocks (with comments and tracked changes stamped as marks), its
/// named style table (`word/styles.xml` / `styles.xml`), and any embedded media (images) keyed by
/// content hash so the host can place them in its content store.
pub struct RichDocumentImport {
    pub blocks: Vec<BlockView>,
    pub styles: BTreeMap<String, BTreeMap<String, AttrVal>>,
    pub media: tilo_content::ContentInputs,
}

#[cfg(feature = "docx")]
fn editable_word(
    bytes: &[u8],
    document: &mut tilo_doc::Document,
    media: &mut tilo_content::ContentInputs,
) -> Result<crate::docx::CommentRanges, CodecError> {
    crate::convert::check_size(bytes)?;
    let ranges = crate::DocxCodec::import_ranges(bytes, &mut document.as_mut(), media)?;
    if ranges.unsupported || !ranges.points.is_empty() {
        return Err(CodecError::Parse("This Word file has ambiguous or unsupported comment boundaries. The original file is unchanged.".into()));
    }
    Ok(ranges)
}

/// Keep Word's complete range list during this conversion only. The shared
/// document model can otherwise retain just one comment on overlapping words.
fn imported_snapshot(
    ext: &str,
    bytes: &[u8],
) -> Result<(tilo_doc::snapshot::DocSnapshot, tilo_content::ContentInputs), CodecError> {
    #[cfg(feature = "docx")]
    if ext.eq_ignore_ascii_case("docx") {
        let mut document = tilo_doc::Document::new();
        let mut media = tilo_content::ContentInputs::new();
        let ranges = editable_word(bytes, &mut document, &mut media)?.spans;
        return Ok((word_snapshot(&document, ranges)?, media));
    }
    let (document, media) = crate::convert::import(ext, bytes)?;
    Ok((document.as_ref().materialize(), media))
}

#[cfg(feature = "docx")]
fn word_snapshot(
    document: &tilo_doc::Document,
    ranges: Vec<(String, usize, usize, String)>,
) -> Result<tilo_doc::snapshot::DocSnapshot, CodecError> {
    let mut snapshot = document.as_ref().materialize();
    if ranges.is_empty() {
        return Ok(snapshot);
    }
    let mut blocks: BTreeMap<_, _> = snapshot
        .blocks
        .iter_mut()
        .map(|block| {
            block
                .marks
                .retain(|m| m.name != tilo_doc::schema::MARK_COMMENT);
            (block.id.clone(), (block.text.chars().count(), block))
        })
        .collect();
    let mut first = BTreeMap::new();
    for (id, start, end, comment) in ranges {
        let Some((_, block)) = blocks
            .get_mut(&id)
            .filter(|(len, _)| start < end && end <= *len)
        else {
            return Err(CodecError::Parse(
                "A Word comment points outside its paragraph. The original file is unchanged."
                    .into(),
            ));
        };
        first.entry(comment.clone()).or_insert((id, start, end));
        block.marks.push(MarkSpan {
            start,
            end,
            name: tilo_doc::schema::MARK_COMMENT.into(),
            value: MarkValue::Str(comment),
        });
    }
    for comment in &mut snapshot.comments {
        comment.range = first.remove(&comment.id);
    }
    Ok(snapshot)
}
/// A document file (Word, `OpenDocument`, RTF, HTML, Markdown or plain text) read with its
/// blocks, named styles, and embedded media.
///
/// # Errors
///
/// Why the file is not a document: a format this build has no codec for, or more than
/// [`crate::convert::MAX_DOCUMENT_BYTES`].
pub fn import_document_rich(ext: &str, bytes: &[u8]) -> Result<RichDocumentImport, CodecError> {
    let (snapshot, media) = imported_snapshot(ext, bytes)?;
    // The file's comments and changes are stamped on its blocks before a table's cells are
    // gathered into the paragraph the editor keeps a table as, so a comment or a change inside a
    // cell is carried into that paragraph with the cell's words.
    let mut blocks = snapshot.blocks.clone();
    stamp_marks(&mut blocks, &snapshot);
    let mut blocks = editor_blocks(&blocks);
    if crate::convert::reading(ext) == crate::convert::Reading::Text {
        // Plain text is one paragraph a line, as a word processor reads one: a blank line ends
        // a paragraph rather than standing as an empty one.
        blocks.retain(|block| {
            !(block.kind == "paragraph"
                && block.text.trim().is_empty()
                && block.marks.is_empty()
                && block.children.is_empty())
        });
    }
    Ok(RichDocumentImport {
        blocks,
        styles: snapshot.styles,
        media,
    })
}

/// A document file (Word, `OpenDocument`, RTF, HTML, Markdown or plain text) as the blocks a
/// rich-text field holds, with what the file carries about its words: a comment is a `comment`
/// mark over the words it is about, valued with a [`CommentStamp`]; a tracked change is an `ins`
/// or `del` mark valued with a [`ChangeStamp`]. The editor keeps both when it edits the words, so
/// [`document_of_blocks`] writes them back out.
///
/// # Errors
///
/// Why the file is not a document: a format this build has no codec for, or more than
/// [`crate::convert::MAX_DOCUMENT_BYTES`].
pub fn blocks_of_document(ext: &str, bytes: &[u8]) -> Result<Vec<BlockView>, CodecError> {
    import_document_rich(ext, bytes).map(|imported| imported.blocks)
}

// For a read-only preview only. Positions refer to the original document,
// since Markdown can omit empty paragraphs. Never turn a point into a span.
#[cfg(feature = "docx")]
fn preview_threads(
    snapshot: &tilo_doc::snapshot::DocSnapshot,
    points: Vec<(String, usize, String)>,
) -> Result<String, CodecError> {
    use std::fmt::Write as _;
    let blocks: BTreeMap<_, _> = snapshot
        .blocks
        .iter()
        .enumerate()
        .map(|(i, b)| (b.id.as_str(), (i.saturating_add(1), b.text.chars().count())))
        .collect();
    let points: BTreeMap<_, _> = points
        .into_iter()
        .map(|(b, at, id)| (id, (b, at, at)))
        .collect();
    let mut threads = Vec::new();
    for c in &snapshot.comments {
        let Some((block, start, end)) = points.get(&c.id).or(c.range.as_ref()) else {
            return Err(CodecError::Parse("Missing comment position".into()));
        };
        let Some((paragraph, _)) = blocks.get(block.as_str()).filter(|(_, len)| end <= len) else {
            return Err(CodecError::Parse("Invalid comment position".into()));
        };
        let mut text = format!("¶{paragraph} · {start}");
        if start != end {
            let _ = write!(text, "–{end}");
        }
        for b in &c.blocks {
            let _ = write!(text, "\n{}", b.text);
        }
        for reply in &c.replies {
            let _ = write!(text, "\n↳ {} · {}", reply.author, reply.date);
            for b in &reply.blocks {
                let _ = write!(text, "\n{}", b.text);
            }
        }
        threads.push(serde_json::json!({"author":c.author,"date":c.date,"text":text,"block":block,"start":start,"end":end}));
    }
    serde_json::to_string(&threads).map_err(|e| CodecError::Export(e.to_string()))
}

/// The comments `bytes` carry, as JSON: each one's author, when it was written, what it says, and
/// the words of the body it is about — the paragraph and the range in it, or nothing when the
/// text it commented on is gone. What a view lists beside a document a file brought with it.
///
/// # Errors
///
/// Why the file is not a document: a format this build has no codec for, or more than
/// [`crate::convert::MAX_DOCUMENT_BYTES`].
pub fn comments_json(ext: &str, bytes: &[u8]) -> Result<String, CodecError> {
    #[cfg(feature = "docx")]
    let snapshot = if ext.eq_ignore_ascii_case("docx") {
        crate::convert::check_size(bytes)?;
        let mut doc = tilo_doc::Document::new();
        let ranges = crate::DocxCodec::import_ranges(
            bytes,
            &mut doc.as_mut(),
            &mut tilo_content::ContentInputs::new(),
        )?;
        if ranges.unsupported {
            return Err(CodecError::Parse(
                "Unsupported Word comment boundaries".into(),
            ));
        }
        let snapshot = word_snapshot(&doc, ranges.spans)?;
        if !ranges.points.is_empty() {
            return preview_threads(&snapshot, ranges.points);
        }
        snapshot
    } else {
        imported_snapshot(ext, bytes)?.0
    };
    #[cfg(not(feature = "docx"))]
    let snapshot = imported_snapshot(ext, bytes)?.0;
    let comments: Vec<serde_json::Value> = snapshot
        .comments
        .iter()
        .map(|comment| {
            let (block, start, end) = comment
                .range
                .as_ref()
                .map_or((String::new(), 0, 0), |(block, start, end)| {
                    (block.clone(), *start, *end)
                });
            serde_json::json!({
                "author": comment.author,
                "date": comment.date,
                "text": comment
                    .blocks
                    .iter()
                    .map(|block| block.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
                "block": block,
                "start": start,
                "end": end,
            })
        })
        .collect();
    serde_json::to_string(&comments).map_err(|error| CodecError::Export(error.to_string()))
}

/// Blocks as a file of `ext`: a document format (Word, `OpenDocument`, RTF, HTML) written from
/// the words and the comment and change marks they carry, or Markdown and plain text.
///
/// A comment mark whose value is not a [`CommentStamp`] — one the app made in this document, whose
/// words live in the workspace — is written out as the plain words it covers: what is a resource
/// here has no place in a file another writer opens.
///
/// # Errors
///
/// Why the blocks cannot be written: a format this build has no codec for, or codec failures.
pub fn document_of_blocks(blocks: &[BlockView], ext: &str) -> Result<Vec<u8>, CodecError> {
    document_of_blocks_with(blocks, ext, &tilo_content::NoContent)
}

/// [`document_of_blocks`], its pictures read through `content`: the bytes of a picture the editor
/// keeps as the Markdown of its address lie wherever the caller keeps them.
///
/// # Errors
///
/// Why the blocks cannot be written, or a picture's bytes cannot be read: a format this build has
/// no codec for, or codec failures.
pub fn document_of_blocks_with(
    blocks: &[BlockView],
    ext: &str,
    content: &dyn tilo_content::ContentSource,
) -> Result<Vec<u8>, CodecError> {
    document_of_blocks_tracking(blocks, ext, content, None)
}

/// [`document_of_blocks_with`] with `track`: whether the document records the changes its
/// writers make, which the file keeps (`track-revisions` in a Word file, `TrackChanges` in an
/// `OpenDocument` one). `None` leaves the flag out, as a document that never chose one.
///
/// # Errors
///
/// As [`document_of_blocks_with`].
pub fn document_of_blocks_tracking(
    blocks: &[BlockView],
    ext: &str,
    content: &dyn tilo_content::ContentSource,
    track: Option<bool>,
) -> Result<Vec<u8>, CodecError> {
    document_of_blocks_tracking_with_styles(blocks, None, ext, content, track)
}

/// `blocks` written as a file of `ext`, into `from` — the file the page was read from, whose
/// parts the editor never shows are kept — when it is one, and as a document of the blocks alone
/// when it is not. A picture's bytes are read through `content`: what the file carried, and what
/// the page placed since.
///
/// # Errors
///
/// Why the file cannot be read, or the blocks cannot be written: a format this build has no codec
/// for, a file over [`crate::convert::MAX_DOCUMENT_BYTES`], or codec failures.
pub fn document_written(
    blocks: &[BlockView],
    ext: &str,
    from: Option<&[u8]>,
    content: &dyn tilo_content::ContentSource,
) -> Result<Vec<u8>, CodecError> {
    document_written_tracking(blocks, ext, from, content, None)
}

/// [`document_written`] with `track` and optional named `styles` from the editor's style table.
///
/// # Errors
///
/// As [`document_written`].
pub fn document_written_full(
    blocks: &[BlockView],
    styles: Option<&BTreeMap<String, BTreeMap<String, AttrVal>>>,
    ext: &str,
    from: Option<&[u8]>,
    content: &dyn tilo_content::ContentSource,
    track: Option<bool>,
) -> Result<Vec<u8>, CodecError> {
    match from {
        Some(original) => {
            document_into_tracking_with_styles(original, ext, blocks, styles, content, track)
        }
        None => document_of_blocks_tracking_with_styles(blocks, styles, ext, content, track),
    }
}

/// [`document_written`] with `track`: whether the document records the changes its writers make,
/// written into the file (see [`document_of_blocks_tracking`]).
///
/// # Errors
///
/// As [`document_written`].
pub fn document_written_tracking(
    blocks: &[BlockView],
    ext: &str,
    from: Option<&[u8]>,
    content: &dyn tilo_content::ContentSource,
    track: Option<bool>,
) -> Result<Vec<u8>, CodecError> {
    document_written_full(blocks, None, ext, from, content, track)
}

fn document_of_blocks_tracking_with_styles(
    blocks: &[BlockView],
    styles: Option<&BTreeMap<String, BTreeMap<String, AttrVal>>>,
    ext: &str,
    content: &dyn tilo_content::ContentSource,
    track: Option<bool>,
) -> Result<Vec<u8>, CodecError> {
    let (mut document, written) = prepared_document(blocks, styles)?;
    set_tracking(&mut document, track);
    #[cfg(feature = "epub")]
    if ext.eq_ignore_ascii_case("epub") {
        return crate::export_epub::render_epub(&document.as_ref().materialize(), content)
            .map_err(|why| CodecError::Export(why.to_string()));
    }
    export_editor(&document, content, ext, &written)
}

/// Whether the document file `bytes` of `ext` records the changes its writers make: Word's
/// `w:trackRevisions` in its settings, an `OpenDocument` file's `TrackChanges`, or a file whose
/// content carries change regions. A format that keeps no such flag answers `false`.
#[must_use]
pub fn tracks_changes(ext: &str, bytes: &[u8]) -> bool {
    let Ok(container) = crate::package::ZipPackage::read(bytes) else {
        return false;
    };
    match ext.to_ascii_lowercase().as_str() {
        #[cfg(feature = "docx")]
        "docx" => container
            .get(crate::docx::settings::PART)
            .is_some_and(crate::docx::settings::tracks_changes),
        #[cfg(feature = "odt")]
        "odt" => {
            let settings = container.get(crate::odt::settings::PART);
            let content = container.get("content.xml").unwrap_or_default();
            crate::odt::settings::tracks_changes(settings, content)
        }
        _ => false,
    }
}

/// `document` told whether it records its changes, for the codecs that keep the flag.
fn set_tracking(document: &mut tilo_doc::Document, track: Option<bool>) {
    let Some(track) = track else {
        return;
    };
    document
        .as_mut()
        .set_doc_prop(PROPERTY, if track { "true" } else { "false" });
}

/// The document property a file's tracked-changes flag is written from.
pub const PROPERTY: &str = "track-changes";

/// [`document_from_blocks`], also writing the editor's named `styles` into the document's style
/// table when present.
///
/// # Errors
///
/// As [`document_from_blocks`].
pub fn document_from_blocks_with_styles(
    blocks: &[BlockView],
    styles: Option<&BTreeMap<String, BTreeMap<String, AttrVal>>>,
) -> Result<tilo_doc::Document, CodecError> {
    prepared_document(blocks, styles).map(|(doc, _)| doc)
}

fn export_editor(
    document: &tilo_doc::Document,
    content: &dyn tilo_content::ContentSource,
    ext: &str,
    written: &[BlockView],
) -> Result<Vec<u8>, CodecError> {
    #[cfg(feature = "docx")]
    if ext.eq_ignore_ascii_case("docx")
        && written.iter().any(|b| {
            b.marks
                .iter()
                .any(|m| m.name == tilo_doc::schema::MARK_COMMENT)
        })
    {
        return crate::docx::export::export(document.as_ref(), content, Some(written));
    }
    #[cfg(not(feature = "docx"))]
    let _ = written;
    crate::convert::export(document, content, ext)
}

fn prepared_document(
    blocks: &[BlockView],
    styles: Option<&BTreeMap<String, BTreeMap<String, AttrVal>>>,
) -> Result<(tilo_doc::Document, Vec<BlockView>), CodecError> {
    let expanded = expand_tables(blocks)?;
    let mut document = tilo_doc::Document::new();
    let written = {
        let mut dm = document.as_mut();
        if let Some(styles) = styles {
            for (name, props) in styles {
                dm.set_style(name, props);
            }
        }
        let marks = register_marks(&mut dm, &expanded);
        marks.applied(&expanded)
    };
    {
        let mut dm = document.as_mut();
        tilo_doc::reconcile::reconcile_body(&mut dm, &written);
    }
    Ok((document, written))
}

/// The document `blocks` say, with the comments and tracked changes their marks carry, as the
/// format codecs write: a file of one of those formats, a PDF rendered from it, or what a caller
/// reads of it before writing.
///
/// # Errors
///
/// Why the blocks cannot be a document: a table's source is not a table, or a mark's stamp is not
/// one the export can write.
pub fn document_from_blocks(blocks: &[BlockView]) -> Result<tilo_doc::Document, CodecError> {
    document_from_blocks_with_styles(blocks, None)
}

/// `blocks` written into the document `original` says, of `ext`: the words, comments and tracked
/// changes of the editor, and every part of the file the editor never shows — its header, its
/// footer, its footnotes, its bookmarks, its page setup and the pictures it carries — as the file
/// had them.
///
/// The file is read as a document, its comments and changes are replaced by the ones the blocks
/// name, its body is reconciled to the blocks, and it is written out again: what a person did not
/// edit is written back untouched, rather than lost to a document built from the body alone.
///
/// # Errors
///
/// Why the file cannot be read, or the blocks cannot be written: a format this build has no codec
/// for, a file over [`crate::convert::MAX_DOCUMENT_BYTES`], or codec failures.
pub fn document_into(
    original: &[u8],
    ext: &str,
    blocks: &[BlockView],
) -> Result<Vec<u8>, CodecError> {
    document_into_with(original, ext, blocks, &tilo_content::NoContent)
}

/// [`document_into`], the pictures the page placed since read through `content` beside the ones the
/// file carried.
///
/// # Errors
///
/// Why the file cannot be read, or the blocks cannot be written: a format this build has no codec
/// for, a file over [`crate::convert::MAX_DOCUMENT_BYTES`], or codec failures.
pub fn document_into_with(
    original: &[u8],
    ext: &str,
    blocks: &[BlockView],
    content: &dyn tilo_content::ContentSource,
) -> Result<Vec<u8>, CodecError> {
    document_into_tracking(original, ext, blocks, content, None)
}

/// [`document_into_with`] with `track`: whether the document records the changes its writers
/// make, written into the file (see [`document_of_blocks_tracking`]).
///
/// # Errors
///
/// As [`document_into_with`].
pub fn document_into_tracking(
    original: &[u8],
    ext: &str,
    blocks: &[BlockView],
    content: &dyn tilo_content::ContentSource,
    track: Option<bool>,
) -> Result<Vec<u8>, CodecError> {
    document_into_tracking_with_styles(original, ext, blocks, None, content, track)
}

fn import_for_edit(
    ext: &str,
    bytes: &[u8],
) -> Result<(tilo_doc::Document, tilo_content::ContentInputs), CodecError> {
    #[cfg(feature = "docx")]
    if ext.eq_ignore_ascii_case("docx") {
        let mut doc = tilo_doc::Document::new();
        let mut media = tilo_content::ContentInputs::new();
        editable_word(bytes, &mut doc, &mut media)?;
        return Ok((doc, media));
    }
    crate::convert::import(ext, bytes)
}

fn document_into_tracking_with_styles(
    original: &[u8],
    ext: &str,
    blocks: &[BlockView],
    styles: Option<&BTreeMap<String, BTreeMap<String, AttrVal>>>,
    content: &dyn tilo_content::ContentSource,
    track: Option<bool>,
) -> Result<Vec<u8>, CodecError> {
    let expanded = expand_tables(blocks)?;
    let (mut document, inputs) = import_for_edit(ext, original)?;
    let written = {
        let mut dm = document.as_mut();
        if let Some(styles) = styles {
            for (name, props) in styles {
                dm.set_style(name, props);
            }
        }
        // The body's marks carry every comment and change the file had, stamped, and every one
        // the page made; the records the file was read with are written again from those marks.
        dm.clear_comments();
        dm.clear_changes();
        register_marks(&mut dm, &expanded).applied(&expanded)
    };
    {
        let mut dm = document.as_mut();
        tilo_doc::reconcile::reconcile_body(&mut dm, &written);
    }
    set_tracking(&mut document, track);
    export_editor(&document, &Held::new(&inputs, content), ext, &written)
}

/// Two places a picture's bytes may be: what reading the file it was opened from put aside, and
/// what the caller keeps — the page's own content, for a picture placed since.
struct Held<'a> {
    held: &'a tilo_content::ContentInputs,
    caller: &'a dyn tilo_content::ContentSource,
}

impl<'a> Held<'a> {
    fn new(
        held: &'a tilo_content::ContentInputs,
        caller: &'a dyn tilo_content::ContentSource,
    ) -> Self {
        Self { held, caller }
    }
}

impl tilo_content::ContentSource for Held<'_> {
    fn content(&self, hash: &str) -> Option<std::borrow::Cow<'_, [u8]>> {
        tilo_content::ContentSource::content(self.held, hash).or_else(|| self.caller.content(hash))
    }
}

/// Distinguish equal authored content without exporting a workspace resource id.
/// The ordinal only groups anchors during conversion. The file assigns its own ids.
#[derive(serde::Serialize)]
struct AnchoredComment<'a> {
    anchor: (&'static str, usize),
    #[serde(flatten)]
    stamp: &'a CommentStamp,
}

/// `blocks` with each comment mark valued by a thread's id — a comment the page made, whose words
/// are a resource of the workspace rather than a file's — valued instead with the stamp the
/// thread's words make, so the export writes it as the file's comment. A mark over no thread of
/// `threads` stays as it is.
#[must_use]
pub fn stamp_threads(
    blocks: &[BlockView],
    threads: &BTreeMap<String, CommentStamp>,
) -> Vec<BlockView> {
    let mut anchors = BTreeMap::new();
    let mut out = blocks.to_vec();
    for block in &mut out {
        for mark in &mut block.marks {
            if mark.name != tilo_doc::schema::MARK_COMMENT {
                continue;
            }
            let Some(id) = mark.value.as_str() else {
                continue;
            };
            let Some(stamp) = threads.get(id) else {
                continue;
            };
            let next = anchors.len();
            let ordinal = *anchors.entry(id.to_owned()).or_insert(next);
            if let Ok(json) = serde_json::to_string(&AnchoredComment {
                anchor: ("thread", ordinal),
                stamp,
            }) {
                mark.value = MarkValue::Str(json);
            }
        }
    }
    out
}

/// One comment as a document body carries it: its author, when it was written, what it says and
/// the answers under it. A comment mark's value is this as JSON, so the body alone holds
/// everything a comment needs to be written back into a file.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CommentStamp {
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub blocks: Vec<BlockView>,
    #[serde(default)]
    pub replies: Vec<ReplyStamp>,
}

/// One answer under a comment, as a [`CommentStamp`] carries it.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ReplyStamp {
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub blocks: Vec<BlockView>,
}

/// One tracked change as a document body carries it: who made it and when. Whether it inserted
/// or deleted words is the mark's own name (`ins` or `del`).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ChangeStamp {
    /// Who made it, as a person reads the name: the workspace member's display name, written
    /// into the file as its author.
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub date: String,
    /// The member who made it, as the workspace names them, when a member of the workspace made
    /// it: a file names its author in words only and reads back without one.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub identity: String,
    /// The page's own name for the change, so each gesture it records is a change of its own; a
    /// file names its changes itself and reads back without one.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
}

/// The comment a mark's value stamps, when it is one this carried in rather than a resource id.
#[must_use]
pub fn comment_stamp(value: &str) -> Option<CommentStamp> {
    serde_json::from_str(value).ok()
}

/// The change a mark's value stamps, when it is one this carried in.
#[must_use]
pub fn change_stamp(value: &str) -> Option<ChangeStamp> {
    serde_json::from_str(value).ok()
}

/// Replace each comment and change mark's file id with the stamp of what the file says about it.
fn stamp_marks(blocks: &mut [BlockView], snapshot: &tilo_doc::snapshot::DocSnapshot) {
    use tilo_doc::schema::{MARK_COMMENT, MARK_DEL, MARK_INS};
    let comments: BTreeMap<_, _> = snapshot
        .comments
        .iter()
        .enumerate()
        .map(|(index, comment)| (comment.id.as_str(), (index, comment)))
        .collect();
    let changes: BTreeMap<&str, &tilo_doc::snapshot::ChangeView> = snapshot
        .changes
        .iter()
        .map(|change| (change.id.as_str(), change))
        .collect();
    for block in blocks {
        for mark in &mut block.marks {
            let Some(id) = mark.value.as_str() else {
                continue;
            };
            if mark.name == MARK_COMMENT {
                let Some(&(ordinal, comment)) = comments.get(id) else {
                    continue;
                };
                let stamp = CommentStamp {
                    author: comment.author.clone(),
                    date: comment.date.clone(),
                    blocks: comment.blocks.clone(),
                    replies: comment
                        .replies
                        .iter()
                        .map(|reply| ReplyStamp {
                            author: reply.author.clone(),
                            date: reply.date.clone(),
                            blocks: reply.blocks.clone(),
                        })
                        .collect(),
                };
                if let Ok(json) = serde_json::to_string(&AnchoredComment {
                    anchor: ("file", ordinal),
                    stamp: &stamp,
                }) {
                    mark.value = MarkValue::Str(json);
                }
            } else if mark.name == MARK_INS || mark.name == MARK_DEL {
                let Some(change) = changes.get(id) else {
                    continue;
                };
                let stamp = ChangeStamp {
                    author: change.author.clone(),
                    date: change.date.clone(),
                    identity: String::new(),
                    id: String::new(),
                };
                if let Ok(json) = serde_json::to_string(&stamp) {
                    mark.value = MarkValue::Str(json);
                }
            }
        }
    }
}

/// The comments and changes the marks name, as containers a document holds, with each mark's value
/// replaced by the id the container gave it.
struct Registered {
    comments: BTreeMap<String, String>,
    changes: BTreeMap<String, String>,
}

impl Registered {
    /// `blocks` with each stamp mark valued by the id its comment or change was kept under.
    fn applied(&self, blocks: &[BlockView]) -> Vec<BlockView> {
        let mut out = blocks.to_vec();
        for block in &mut out {
            for mark in &mut block.marks {
                let Some(value) = mark.value.as_str() else {
                    continue;
                };
                // An insertion and a deletion made by one person at one moment stamp the same
                // words, and are two changes: the mark's own name tells them apart.
                let kept = self
                    .comments
                    .get(value)
                    .or_else(|| self.changes.get(&change_key(&mark.name, value)));
                if let Some(id) = kept {
                    mark.value = MarkValue::Str(id.clone());
                }
            }
        }
        out
    }
}

/// The key a change mark is registered under: its kind and what the file said of it, so an
/// insertion and a deletion of one person at one moment are two changes.
fn change_key(name: &str, value: &str) -> String {
    format!("{name}\u{1}{value}")
}

fn register_marks(dm: &mut tilo_doc::model::DocMut<'_>, blocks: &[BlockView]) -> Registered {
    use tilo_doc::schema::{MARK_COMMENT, MARK_DEL, MARK_INS};
    let mut registered = Registered {
        comments: BTreeMap::new(),
        changes: BTreeMap::new(),
    };
    for block in blocks {
        for mark in &block.marks {
            let Some(value) = mark.value.as_str() else {
                continue;
            };
            if mark.name == MARK_COMMENT {
                if registered.comments.contains_key(value) {
                    continue;
                }
                let Some(stamp) = comment_stamp(value) else {
                    continue;
                };
                let id = dm.insert_comment(&stamp.author, &stamp.date);
                write_comment_body(dm, &id, &stamp.blocks);
                for reply in &stamp.replies {
                    let Some(reply_id) = dm.insert_comment_reply(&id, &reply.author, &reply.date)
                    else {
                        continue;
                    };
                    write_reply_body(dm, &id, &reply_id, &reply.blocks);
                }
                registered.comments.insert(value.to_owned(), id);
            } else if mark.name == MARK_INS || mark.name == MARK_DEL {
                let key = change_key(&mark.name, value);
                if registered.changes.contains_key(&key) {
                    continue;
                }
                let Some(stamp) = change_stamp(value) else {
                    continue;
                };
                let kind = if mark.name == MARK_DEL {
                    tilo_doc::snapshot::ChangeKind::Del
                } else {
                    tilo_doc::snapshot::ChangeKind::Ins
                };
                let id = dm.insert_change(kind, &stamp.author, &stamp.date);
                registered.changes.insert(key, id);
            }
        }
    }
    registered
}

/// The blocks of a comment's own words, written under the comment `id`.
fn write_comment_body(dm: &mut tilo_doc::model::DocMut<'_>, id: &str, blocks: &[BlockView]) {
    let mut previous: Option<String> = None;
    for block in blocks {
        if let Some(block_id) = dm.insert_comment_block(id, previous.as_deref(), &block.kind) {
            dm.splice_comment_text(id, &block_id, 0, 0, &block.text);
            previous = Some(block_id);
        }
    }
}

/// The blocks of a reply's own words, written under the reply `reply` of the comment `id`.
fn write_reply_body(
    dm: &mut tilo_doc::model::DocMut<'_>,
    id: &str,
    reply: &str,
    blocks: &[BlockView],
) {
    let mut previous: Option<String> = None;
    for block in blocks {
        if let Some(block_id) =
            dm.insert_comment_reply_block(id, reply, previous.as_deref(), &block.kind)
        {
            dm.splice_comment_reply_text(id, reply, &block_id, 0, 0, &block.text);
            previous = Some(block_id);
        }
    }
}

/// `blocks` with each table's stored Markdown source replaced by the cells it says: what a
/// document format writes a table from.
fn expand_tables(blocks: &[BlockView]) -> Result<Vec<BlockView>, CodecError> {
    let mut out = Vec::with_capacity(blocks.len());
    for block in blocks {
        if !block.attrs.contains_key(TABLE_SOURCE) {
            // A picture the editor keeps as the Markdown of its address is the picture block a
            // document writes, with the size and placement the file gave it.
            out.push(picture_block(block).unwrap_or_else(|| block.clone()));
            continue;
        }
        let (table, _) = crate::convert::import("md", block.text.as_bytes())?;
        let cells: Vec<BlockView> = table
            .as_ref()
            .materialize()
            .blocks
            .into_iter()
            .filter(|view| view.kind == "cell")
            .collect();
        if cells.is_empty() {
            out.push(block.clone());
            continue;
        }
        // Each table's cells and its table id are named apart from every other table's, so two
        // tables do not merge when the document takes them.
        let stem = if block.id.is_empty() {
            format!("table{}", out.len())
        } else {
            block.id.clone()
        };
        let table_id = format!("{stem}.table");
        // What the file put over the cells' words, kept with the paragraph when it was read:
        // the cells' Markdown is written back into the file with them.
        let kept: Option<Vec<Vec<MarkSpan>>> = block
            .str_attr(TABLE_CELL_MARKS)
            .and_then(|json| serde_json::from_str(json).ok());
        for (index, mut cell) in cells.into_iter().enumerate() {
            cell.id = format!("{stem}.{index}");
            if cell.attrs.contains_key("table") {
                cell.attrs
                    .insert("table".to_owned(), AttrVal::Str(table_id.clone()));
            }
            if let Some(marks) = kept.as_ref().and_then(|kept| kept.get(index)) {
                cell.marks = marks_within(marks, cell.text.len());
            }
            out.push(cell);
        }
    }
    Ok(out)
}

#[must_use]
pub fn markdown_of_blocks(blocks: &[BlockView]) -> String {
    let written: Vec<BlockView> = blocks.iter().map(written_block).collect();
    String::from_utf8_lossy(&crate::markdown::export_views(
        &BTreeMap::new(),
        &written,
        &[],
    ))
    .into_owned()
}

/// `blocks` as a document stores them: a run of table cells gathered into the one paragraph a
/// table is kept as, a `[TOC]` line the field block a layout fills, and every other block as it
/// is.
fn editor_blocks(blocks: &[BlockView]) -> Vec<BlockView> {
    let mut out = Vec::with_capacity(blocks.len());
    let mut index = 0;
    while let Some(block) = blocks.get(index) {
        if block.kind == "image" {
            out.push(picture_paragraph(block));
            index = index.saturating_add(1);
            continue;
        }
        let table = table_of(block);
        let Some(table) = table else {
            out.push(if is_toc_line(block) {
                toc_block(block)
            } else {
                block.clone()
            });
            index = index.saturating_add(1);
            continue;
        };
        let start = index;
        while blocks
            .get(index)
            .is_some_and(|cell| table_of(cell).as_deref() == Some(table.as_str()))
        {
            index = index.saturating_add(1);
        }
        let cells = blocks.get(start..index).unwrap_or_default();
        out.push(table_paragraph(cells));
    }
    out
}

/// Whether `block` is a paragraph whose whole text is a table of contents line.
fn is_toc_line(block: &BlockView) -> bool {
    block.kind == "paragraph" && block.text.trim().eq_ignore_ascii_case(TOC_LINE)
}

/// The field block a table of contents is kept as: one placeholder character, marked with the
/// field a layout draws the headings into. It keeps the paragraph's id, so a document that keeps
/// it keeps the block where a person put it.
fn toc_block(block: &BlockView) -> BlockView {
    BlockView {
        id: block.id.clone(),
        kind: "paragraph".to_owned(),
        text: tilo_doc::schema::FIELD_PLACEHOLDER.to_string(),
        marks: vec![MarkSpan {
            start: 0,
            end: 1,
            name: tilo_doc::schema::MARK_FIELD.to_owned(),
            value: MarkValue::Str(tilo_doc::schema::FIELD_TOC.to_owned()),
        }],
        attrs: block.attrs.clone(),
        children: Vec::new(),
    }
}

/// Whether `block` is a table of contents field: the one placeholder character under the field
/// mark that names it.
#[must_use]
pub fn is_toc(block: &BlockView) -> bool {
    block.text == tilo_doc::schema::FIELD_PLACEHOLDER.to_string()
        && block.marks.iter().any(|mark| {
            mark.name == tilo_doc::schema::MARK_FIELD
                && mark.value.as_str() == Some(tilo_doc::schema::FIELD_TOC)
        })
}

/// `block` as it is written out as Markdown: a table of contents field as the `[TOC]` line.
fn written_block(block: &BlockView) -> BlockView {
    if !is_toc(block) {
        return block.clone();
    }
    let mut written = block.clone();
    TOC_LINE.clone_into(&mut written.text);
    written.marks.clear();
    written
}

/// `block` as the picture block a document holds, when it is a paragraph whose whole text is the
/// Markdown of a picture the workspace keeps: `![](tilo-blob://<hash>)`. A paragraph that names a
/// picture elsewhere, or holds other words, stays a paragraph.
fn picture_block(block: &BlockView) -> Option<BlockView> {
    if block.kind != "paragraph" {
        return None;
    }
    let trimmed = block.text.trim();
    let rest = trimmed.strip_prefix("![")?;
    let (alt, after_bracket) = rest.split_once("](")?;
    let address = after_bracket.strip_suffix(')')?;
    let hash = address.strip_prefix(BLOB_SCHEME)?;
    if hash.is_empty() || hash.contains(' ') || hash.contains(')') {
        return None;
    }
    let mut image = block.clone();
    "image".clone_into(&mut image.kind);
    image.text = String::new();
    image.marks.clear();
    image.attrs.remove(TABLE_SOURCE);
    image
        .attrs
        .insert("blob".to_owned(), AttrVal::Str(hash.to_owned()));
    if !alt.is_empty() {
        image
            .attrs
            .insert("alt".to_owned(), AttrVal::Str(alt.to_owned()));
    }
    if let Some(kept) = block
        .str_attr(PICTURE_ATTRS)
        .and_then(|json| serde_json::from_str::<BTreeMap<String, AttrVal>>(json).ok())
    {
        image.attrs.remove(PICTURE_ATTRS);
        for (key, value) in kept {
            image.attrs.insert(key, value);
        }
    }
    Some(image)
}

/// `block`, a picture a document holds, as the editor keeps it: the Markdown of its address in a
/// paragraph of its own, with what the file said of its size and placement kept beside the words.
fn picture_paragraph(block: &BlockView) -> BlockView {
    let blob = block.str_attr("blob").unwrap_or_default();
    // A picture the workspace keeps is named by its blob; one a file only named keeps the address
    // it named, so reading the document never reaches outside and the address is not lost.
    let address = if blob.is_empty() {
        block.str_attr("src").unwrap_or_default().to_owned()
    } else {
        format!("{BLOB_SCHEME}{blob}")
    };
    let kept: BTreeMap<String, AttrVal> = block
        .attrs
        .iter()
        .filter(|(key, _)| key.as_str() != "blob" && key.as_str() != "src")
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let mut attrs = BTreeMap::new();
    if !kept.is_empty()
        && let Ok(json) = serde_json::to_string(&kept)
    {
        attrs.insert(PICTURE_ATTRS.to_owned(), AttrVal::Str(json));
    }
    BlockView {
        id: block.id.clone(),
        kind: "paragraph".to_owned(),
        text: format!("![]({address})"),
        marks: Vec::new(),
        attrs,
        children: Vec::new(),
    }
}

fn table_of(block: &BlockView) -> Option<String> {
    (block.kind == "cell").then(|| block.str_attr("table").unwrap_or_default().to_owned())
}

/// `cells`, one table's cells in order, as the paragraph a table is kept as: its first cell names
/// the block, so the table keeps the identity the document gave it, and the cells' marks are kept
/// beside the Markdown their words are written as.
fn table_paragraph(cells: &[BlockView]) -> BlockView {
    let source =
        String::from_utf8_lossy(&crate::markdown::export_views(&BTreeMap::new(), cells, &[]))
            .trim_end()
            .to_owned();
    let mut attrs = BTreeMap::from([(TABLE_SOURCE.to_owned(), AttrVal::Bool(true))]);
    if cells.iter().any(|cell| !cell.marks.is_empty()) {
        let kept: Vec<&[MarkSpan]> = cells.iter().map(|cell| cell.marks.as_slice()).collect();
        if let Ok(json) = serde_json::to_string(&kept) {
            attrs.insert(TABLE_CELL_MARKS.to_owned(), AttrVal::Str(json));
        }
    }
    BlockView {
        id: cells
            .first()
            .map(|cell| cell.id.clone())
            .unwrap_or_default(),
        kind: "paragraph".to_owned(),
        text: source,
        marks: Vec::new(),
        attrs,
        children: Vec::new(),
    }
}

/// `marks` as they stand over a cell whose words are now `len` characters: a mark that reached
/// past the words' end stops at it, and one whose words are gone goes. A cell a person edited
/// keeps the comment or change over the words that remain, as the document does when its
/// paragraphs are edited.
fn marks_within(marks: &[MarkSpan], len: usize) -> Vec<MarkSpan> {
    marks
        .iter()
        .filter_map(|mark| {
            if mark.start >= len {
                return None;
            }
            let mut mark = mark.clone();
            mark.end = mark.end.min(len);
            (mark.end > mark.start).then_some(mark)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn word_comment_boundaries_from_file() {
        let original = commented_with_an_answer("docx");
        let blocks = blocks_of_document("docx", &original).unwrap();
        for mode in ["point", "overlap", "empty"] {
            let file = edit_xml(&original, |text| {
                let begin = text.find("<w:commentRangeStart ").unwrap();
                let start = text
                    .get(begin..)
                    .unwrap()
                    .split_once("/>")
                    .unwrap()
                    .0
                    .to_owned()
                    + "/>";
                let finish = text.find("<w:commentRangeEnd ").unwrap();
                let end = text
                    .get(finish..)
                    .unwrap()
                    .split_once("/>")
                    .unwrap()
                    .0
                    .to_owned()
                    + "/>";
                match mode {
                    "point" => text.replace(&start, "").replace(&end, ""),
                    "overlap" => text
                        .replace(&start, &start.repeat(2))
                        .replace(&end, &end.repeat(2)),
                    _ => text
                        .replace(&end, "")
                        .replace(&start, &format!("{start}{end}")),
                }
            });
            let (doc, _) = crate::convert::import("docx", &file).unwrap();
            let snapshot = doc.as_ref().materialize();
            assert_eq!(snapshot.comments.len(), 1);
            if mode == "point" {
                assert!(snapshot.comments.first().unwrap().range.is_none());
            }
            assert!(blocks_of_document("docx", &file).is_err());
            assert!(document_into(&file, "docx", &blocks).is_err());
        }
    }

    fn check_comment_xml(file: &[u8]) {
        let mut zip =
            bounded_zip::BoundedArchive::from_bytes(file, bounded_zip::ZipLimits::default())
                .unwrap();
        let xml = zip.read_text("word/document.xml", 1_000_000).unwrap();
        let events = xml
            .split("<w:comment")
            .skip(1)
            .map(|s| {
                (
                    s.split_whitespace().next().unwrap(),
                    s.split('"').nth(1).unwrap(),
                )
            })
            .collect::<Vec<_>>();
        let id = events.first().unwrap().1;
        let next = events.get(3).unwrap().1;
        assert_ne!(id, next);
        assert_eq!(
            events,
            [
                ("RangeStart", id),
                ("RangeEnd", id),
                ("Reference", id),
                ("RangeStart", next),
                ("RangeEnd", next),
                ("Reference", next),
                ("RangeStart", id),
                ("RangeEnd", id),
                ("Reference", id)
            ]
        );
        let comments = zip.read_text("word/comments.xml", 1_000_000).unwrap();
        assert_eq!(comments.matches("Which Monday?").count(), 2);
        assert_eq!(comments.matches("The second one: Tuesday.").count(), 2);
    }
    #[test]
    fn word_comment_boundaries() {
        let original = commented_with_an_answer("docx");
        let mut blocks = blocks_of_document("docx", &original).unwrap();
        let block = blocks.first_mut().unwrap();
        block.text = "A🦊é plan!".into();
        let mark = block
            .marks
            .iter_mut()
            .find(|m| m.name == "comment")
            .unwrap();
        mark.start = 1;
        mark.end = 3;
        let mut other = mark.clone();
        other.start = 5;
        other.end = 9;
        block.marks.push(other);
        let mut neighbor = block.marks.first().unwrap().clone();
        let stamp = comment_stamp(neighbor.value.as_str().unwrap()).unwrap();
        neighbor.value = MarkValue::Str("second-thread".into());
        neighbor.start = 3;
        neighbor.end = 5;
        block.marks.push(neighbor);
        block.marks.push(MarkSpan {
            start: 1,
            end: 9,
            name: "strong".into(),
            value: MarkValue::Bool(true),
        });
        blocks = stamp_threads(
            &blocks,
            &BTreeMap::from([("second-thread".to_owned(), stamp)]),
        );
        let mut file = original;
        for _ in 0..2 {
            file = document_into(&file, "docx", &blocks).unwrap();
            blocks = blocks_of_document("docx", &file).unwrap();
            let first = blocks.first().unwrap();
            assert_eq!(first.text, "A🦊é plan!");
            assert!(
                first
                    .marks
                    .iter()
                    .any(|m| m.name == "strong" && (m.start, m.end) == (1, 9))
            );
            check_comment_xml(&file);
            let spans = first
                .marks
                .iter()
                .filter(|m| m.name == "comment")
                .collect::<Vec<_>>();
            assert_eq!(
                spans.iter().map(|m| (m.start, m.end)).collect::<Vec<_>>(),
                [(1, 3), (3, 5), (5, 9)]
            );
            assert_eq!(spans.first().unwrap().value, spans.last().unwrap().value);
            assert_eq!(
                comment_stamp(spans.first().unwrap().value.as_str().unwrap())
                    .unwrap()
                    .replies
                    .len(),
                1
            );
        }
        let mut accepted = vec![];
        for (start, end) in [(3, 3), (4, 2), (5, 10), (2, 6)] {
            let mut edit = blocks.clone();
            let mark = edit
                .first_mut()
                .unwrap()
                .marks
                .iter_mut()
                .find(|m| m.name == "comment")
                .unwrap();
            mark.start = start;
            mark.end = end;
            if document_into(&file, "docx", &edit).is_ok() {
                accepted.push((start, end));
            }
        }
        assert!(accepted.is_empty(), "{accepted:?}");
    }

    fn document() -> Vec<BlockView> {
        blocks_of_markdown(
            "# Groceries\n\n- [ ] oat milk\n- [x] eggs\n\nText with **bold**, `code` and \
             [a link](https://example.test).\n\n```rust\nfn main() {}\n```\n\n| a | b |\n| --- | \
             --- |\n| 1 | 2 |\n\n![a fox](fox.png)\n\n> a quote\n\n---\n",
        )
        .expect("Markdown reads")
    }

    fn a_document_reads_as_the_blocks_an_editor_draws() {
        let blocks = document();
        let kinds: Vec<&str> = blocks.iter().map(|block| block.kind.as_str()).collect();
        assert_eq!(
            kinds,
            [
                "heading",
                "list_item",
                "list_item",
                "paragraph",
                "paragraph",
                "paragraph",
                "paragraph",
                "quote",
                "divider",
            ],
            "a fence, a table and a picture are paragraphs: {kinds:?}"
        );
        assert_eq!(blocks[1].bool_attr("checked"), Some(false));
        assert_eq!(blocks[2].bool_attr("checked"), Some(true));
        assert!(
            blocks[3].marks.iter().any(|mark| mark.name == "strong"
                && mark.value == tilo_doc::document::MarkValue::Bool(true)),
            "bold is a mark: {:?}",
            blocks[3].marks
        );
        assert!(
            blocks[3]
                .marks
                .iter()
                .any(|mark| mark.name == "link"
                    && mark.value.as_str() == Some("https://example.test")),
            "a link is a mark: {:?}",
            blocks[3].marks
        );
        assert_eq!(blocks[4].bool_attr("code"), Some(true));
        assert!(blocks[5].flag(TABLE_SOURCE));
        assert!(
            blocks[5].text.starts_with("| a | b |"),
            "{}",
            blocks[5].text
        );
        assert_eq!(blocks[6].text, "![a fox](fox.png)");
    }

    fn a_documents_blocks_write_as_the_markdown_they_were_read_from() {
        let markdown = concat!(
            "# Groceries\n",
            "\n",
            "- [ ] oat milk\n",
            "- [x] eggs\n",
            "\n",
            "Text with **bold**, `code` and [a link](https://example.test).\n",
            "\n",
            "```rust\n",
            "fn main() {}\n",
            "```\n",
            "\n",
            "| a | b |\n",
            "| --- | --- |\n",
            "| 1 | 2 |\n",
            "\n",
            "![a fox](fox.png)\n",
            "\n",
            "> a quote\n",
            "\n",
            "---\n",
        );
        assert_eq!(markdown_of_blocks(&document()), markdown);
        assert_eq!(
            markdown_of_blocks(&blocks_of_markdown(markdown).expect("Markdown reads")),
            markdown,
            "a round trip keeps the document"
        );
    }

    /// A Word file with a comment over its words and an inserted and a deleted run, as one a
    /// colleague sends: what the app opens and writes back.
    fn commented_docx() -> Vec<u8> {
        let mut document = tilo_doc::Document::new();
        {
            let mut dm = document.as_mut();
            let first = dm.insert_block(None, "paragraph");
            dm.splice_text(&first, 0, 0, "The plan holds. We ship on Monday.");
            let comment = dm.insert_comment("Ada Lovelace", "2026-03-02T10:00:00Z");
            if let Some(words) = dm.insert_comment_block(&comment, None, "paragraph") {
                dm.splice_comment_text(&comment, &words, 0, 0, "The plan holds a date.");
            }
            dm.add_comment_mark(&first, 4, 8, &comment);
            let second = dm.insert_block(Some(&first), "paragraph");
            dm.splice_text(&second, 0, 0, "We ship on Tuesday.");
            let inserted = dm.insert_change(
                tilo_doc::snapshot::ChangeKind::Ins,
                "Grace Hopper",
                "2026-03-02T11:00:00Z",
            );
            dm.add_change_mark(
                tilo_doc::snapshot::ChangeKind::Ins,
                &second,
                3,
                7,
                &inserted,
            );
            let deleted = dm.insert_change(
                tilo_doc::snapshot::ChangeKind::Del,
                "Grace Hopper",
                "2026-03-02T11:00:00Z",
            );
            dm.add_change_mark(
                tilo_doc::snapshot::ChangeKind::Del,
                &second,
                11,
                18,
                &deleted,
            );
        }
        crate::convert::export(&document, &tilo_content::NoContent, "docx").expect("a Word file")
    }

    /// A document file of `ext` whose one comment has an answer under it, as the page made it.
    fn commented_with_an_answer(ext: &str) -> Vec<u8> {
        let mut document = tilo_doc::Document::new();
        {
            let mut dm = document.as_mut();
            let first = dm.insert_block(None, "paragraph");
            dm.splice_text(&first, 0, 0, "The plan holds. We ship on Monday.");
            let comment = dm.insert_comment("Ada Lovelace", "2026-03-02T10:00:00Z");
            if let Some(words) = dm.insert_comment_block(&comment, None, "paragraph") {
                dm.splice_comment_text(&comment, &words, 0, 0, "Which Monday?");
            }
            dm.add_comment_mark(&first, 4, 8, &comment);
            let reply = dm
                .insert_comment_reply(&comment, "Grace Hopper", "2026-03-02T11:00:00Z")
                .expect("the comment takes an answer");
            if let Some(words) = dm.insert_comment_reply_block(&comment, &reply, None, "paragraph")
            {
                dm.splice_comment_reply_text(
                    &comment,
                    &reply,
                    &words,
                    0,
                    0,
                    "The second one: Tuesday.",
                );
            }
        }
        crate::convert::export(&document, &tilo_content::NoContent, ext).expect("a document file")
    }

    /// A comment's answer is written into a docx or an odt file as the answer it is, and read back
    /// under the comment it answers rather than as a remark of its own.
    #[test]
    fn a_comments_answer_is_written_into_the_file_and_read_back_under_it() {
        for ext in ["docx", "odt"] {
            let bytes = commented_with_an_answer(ext);
            let blocks = blocks_of_document(ext, &bytes).expect("the document file reads");
            let stamp = blocks
                .iter()
                .flat_map(|block| block.marks.iter())
                .find(|mark| mark.name == tilo_doc::schema::MARK_COMMENT)
                .and_then(|mark| mark.value.as_str())
                .and_then(comment_stamp)
                .expect("the comment is a stamp");
            assert_eq!(stamp.author, "Ada Lovelace", "{ext}");
            assert_eq!(stamp.replies.len(), 1, "{ext}: {stamp:?}");
            let answer = &stamp.replies[0];
            assert_eq!(answer.author, "Grace Hopper", "{ext}");
            assert_eq!(answer.date, "2026-03-02T11:00:00Z", "{ext}");
            assert!(
                answer
                    .blocks
                    .iter()
                    .any(|block| block.text.contains("The second one")),
                "{ext}: the answer's words travel: {answer:?}"
            );
            let (saved, _) = crate::convert::import(ext, &bytes).expect("the file reads");
            assert_eq!(
                saved.as_ref().materialize().comments.len(),
                1,
                "{ext}: the answer is not a comment of its own"
            );
        }
    }

    /// `bytes`, a Word file, with `body` put at the start of its document body: the part of a
    /// file a colleague sends that the editor models nothing of.
    fn with_body(bytes: &[u8], body: &str) -> Vec<u8> {
        edit_xml(bytes, |text| {
            let (before, rest) = text.split_at(text.find("<w:body>").expect("a body"));
            let after = rest.strip_prefix("<w:body>").unwrap_or(rest);
            format!("{before}<w:body>{body}{after}")
        })
    }
    fn edit_xml(bytes: &[u8], edit: impl Fn(&str) -> String) -> Vec<u8> {
        use std::io::{Cursor, Read as _, Write as _};
        let mut archive =
            zip::ZipArchive::new(Cursor::new(bytes.to_vec())).expect("a Word file is a zip");
        let mut written = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index).expect("an entry");
            let name = entry.name().expect("an entry's name").to_string();
            let mut held = Vec::new();
            entry.read_to_end(&mut held).expect("the entry reads");
            if name == "word/document.xml" {
                let text = String::from_utf8(held).expect("XML is text");
                held = edit(&text).into_bytes();
            }
            written
                .start_file(name, zip::write::SimpleFileOptions::default())
                .expect("an entry starts");
            written.write_all(&held).expect("the entry writes");
        }
        written.finish().expect("a zip").into_inner()
    }

    /// A part of a Word file the editor models nothing of — a content control around a paragraph a
    /// form fills — is kept verbatim in the page, and written back as it was when the page's words
    /// are edited and saved into that file.
    #[test]
    fn a_content_control_kept_verbatim_survives_a_save_into_the_file() {
        let control = r#"<w:sdt><w:sdtPr><w:alias w:val="Client"/></w:sdtPr><w:sdtContent><w:p><w:r><w:t>Filled by a form</w:t></w:r></w:p></w:sdtContent></w:sdt>"#;
        let original = with_body(&a_word_file_with_parts(), control);
        let mut blocks = blocks_of_document("docx", &original).expect("the Word file reads");
        assert!(
            blocks.iter().any(|block| block.kind == "fidelity"
                && block
                    .str_attr("xml")
                    .is_some_and(|xml| xml.contains("w:sdt"))),
            "the content control is kept as it was written: {blocks:?}"
        );
        let paragraph = blocks
            .iter_mut()
            .find(|block| block.text.contains("We ship on Monday"))
            .expect("the file's words are a paragraph");
        paragraph.text = "We ship on Tuesday.".to_owned();

        let written = document_into(&original, "docx", &blocks).expect("a Word file");
        let (saved, _) = crate::convert::import("docx", &written).expect("the saved file reads");
        let kept = saved.as_ref().materialize();
        assert!(
            kept.blocks.iter().any(|block| block.kind == "fidelity"
                && block
                    .str_attr("xml")
                    .is_some_and(|xml| xml.contains("w:sdt"))),
            "the content control is written back as it was: {:?}",
            kept.blocks
        );
        assert!(
            kept.blocks
                .iter()
                .any(|block| block.text.contains("We ship on Tuesday")),
            "the edit is written too: {:?}",
            kept.blocks
        );
    }

    #[test]
    fn a_word_files_comments_and_changes_round_trip_through_the_editors_blocks() {
        let bytes = commented_docx();
        let blocks = blocks_of_document("docx", &bytes).expect("the Word file reads");
        let comment = blocks
            .iter()
            .flat_map(|block| block.marks.iter())
            .find(|mark| mark.name == tilo_doc::schema::MARK_COMMENT)
            .and_then(|mark| mark.value.as_str())
            .and_then(comment_stamp)
            .expect("the comment is a stamp");
        assert_eq!(comment.author, "Ada Lovelace");
        assert_eq!(comment.date, "2026-03-02T10:00:00Z");
        assert!(
            comment
                .blocks
                .iter()
                .any(|block| block.text.contains("The plan holds")),
            "the comment's own words travel: {comment:?}"
        );
        let stamps: Vec<(String, ChangeStamp)> = blocks
            .iter()
            .flat_map(|block| block.marks.iter())
            .filter(|mark| mark.name == "ins" || mark.name == "del")
            .map(|mark| {
                (
                    mark.name.clone(),
                    change_stamp(mark.value.as_str().expect("a stamped change"))
                        .expect("the change is a stamp"),
                )
            })
            .collect();
        assert_eq!(stamps.len(), 2, "{stamps:?}");
        assert!(
            stamps
                .iter()
                .all(|(_, stamp)| stamp.author == "Grace Hopper"),
            "the changes keep their author: {stamps:?}"
        );

        // Edited, then written back: the file still holds the comment and both changes.
        let written = document_of_blocks(&blocks, "docx").expect("a Word file");
        let reopened = blocks_of_document("docx", &written).expect("the saved file reads");
        let comment = reopened
            .iter()
            .flat_map(|block| block.marks.iter())
            .find_map(|mark| {
                (mark.name == tilo_doc::schema::MARK_COMMENT)
                    .then(|| mark.value.as_str())
                    .flatten()
                    .and_then(comment_stamp)
            })
            .expect("the comment came back");
        assert_eq!(comment.author, "Ada Lovelace");
        let changes: Vec<String> = reopened
            .iter()
            .flat_map(|block| block.marks.iter())
            .filter(|mark| mark.name == "ins" || mark.name == "del")
            .filter_map(|mark| mark.value.as_str().and_then(change_stamp))
            .map(|stamp| format!("{} {}", stamp.author, stamp.date))
            .collect();
        assert_eq!(changes.len(), 2, "{changes:?}");
        assert!(
            reopened.iter().any(|block| block.text.contains("Tuesday")),
            "the words stay: {reopened:?}"
        );
    }

    /// A Word file whose table holds a comment and a tracked change in one of its cells, as one a
    /// colleague sends back: the editor keeps a table as the Markdown its cells are written as.
    fn commented_table_docx() -> Vec<u8> {
        let (document, _) =
            crate::convert::import("md", b"| a | b |\n| --- | --- |\n| one | two |\n")
                .expect("Markdown reads");
        let cells: Vec<String> = document
            .as_ref()
            .materialize()
            .blocks
            .iter()
            .filter(|block| block.kind == "cell")
            .map(|block| block.id.clone())
            .collect();
        assert_eq!(cells.len(), 4, "a head row and a body row: {cells:?}");
        let mut document = document;
        {
            let mut dm = document.as_mut();
            let comment = dm.insert_comment("Ada Lovelace", "2026-03-02T10:00:00Z");
            if let Some(words) = dm.insert_comment_block(&comment, None, "paragraph") {
                dm.splice_comment_text(&comment, &words, 0, 0, "Two is the wrong figure.");
            }
            dm.add_comment_mark(&cells[3], 0, 3, &comment);
            let inserted = dm.insert_change(
                tilo_doc::snapshot::ChangeKind::Ins,
                "Grace Hopper",
                "2026-03-02T11:00:00Z",
            );
            dm.add_change_mark(
                tilo_doc::snapshot::ChangeKind::Ins,
                &cells[3],
                0,
                3,
                &inserted,
            );
        }
        crate::convert::export(&document, &tilo_content::NoContent, "docx").expect("a Word file")
    }

    #[test]
    fn a_comments_words_inside_a_table_cell_survive_save() {
        let bytes = commented_table_docx();
        let blocks = blocks_of_document("docx", &bytes).expect("the Word file reads");
        let table = blocks
            .iter()
            .find(|block| block.flag(TABLE_SOURCE))
            .expect("a table is one paragraph");
        let kept: Vec<Vec<MarkSpan>> = serde_json::from_str(
            table
                .str_attr(TABLE_CELL_MARKS)
                .expect("the cells' marks are kept beside their words"),
        )
        .expect("the cells' marks are JSON");
        assert!(
            kept.iter()
                .flatten()
                .any(|mark| mark.name == tilo_doc::schema::MARK_COMMENT
                    && mark
                        .value
                        .as_str()
                        .and_then(comment_stamp)
                        .is_some_and(|stamp| stamp.author == "Ada Lovelace")),
            "the comment is kept in its cell: {kept:?}"
        );
        assert!(
            kept.iter()
                .flatten()
                .any(|mark| mark.name == tilo_doc::schema::MARK_INS),
            "the change is kept in its cell: {kept:?}"
        );

        // Written back, the comment and the change stand over the words of a cell again.
        let written = document_of_blocks(&blocks, "docx").expect("a Word file");
        let reopened = blocks_of_document("docx", &written).expect("the saved file reads");
        let table = reopened
            .iter()
            .find(|block| block.flag(TABLE_SOURCE))
            .expect("the table came back");
        let kept: Vec<Vec<MarkSpan>> = serde_json::from_str(
            table
                .str_attr(TABLE_CELL_MARKS)
                .expect("the cells' marks came back"),
        )
        .expect("the cells' marks are JSON");
        assert!(
            kept.iter()
                .flatten()
                .any(|mark| mark.name == tilo_doc::schema::MARK_COMMENT
                    && mark
                        .value
                        .as_str()
                        .and_then(comment_stamp)
                        .is_some_and(|stamp| stamp.author == "Ada Lovelace")),
            "the comment came back in its cell: {kept:?}"
        );
        assert!(
            kept.iter().flatten().any(|mark| {
                mark.name == tilo_doc::schema::MARK_INS
                    && mark
                        .value
                        .as_str()
                        .and_then(change_stamp)
                        .is_some_and(|stamp| stamp.author == "Grace Hopper")
            }),
            "the change came back in its cell: {kept:?}"
        );
    }

    /// A one-pixel picture, as a file carries one.
    const TINY_PNG: [u8; 69] = [
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xde, 0x00, 0x00, 0x00, 0x0c, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0xf8,
        0xcf, 0xc0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0xf7, 0x03, 0x41, 0x43, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];

    /// A Word file as one a colleague sends with everything the page never shows: its header and
    /// footer, a footnote, a bookmark, two columns and a picture, beside one paragraph.
    fn a_word_file_with_parts() -> Vec<u8> {
        let mut document = tilo_doc::Document::new();
        let mut inputs = tilo_content::ContentInputs::new();
        let first = document.insert_block(None, "paragraph");
        document.splice_text(&first, 0, 0, "The plan holds. We ship on Monday.");
        document.add_bookmark(&first, 4, 8, "plan");
        let header = document.insert_header_block(None, "paragraph");
        document.splice_header_text(&header, 0, 0, "Quarterly report");
        let footer = document.insert_footer_block(None, "paragraph");
        document.splice_footer_text(&footer, 0, 0, "Confidential");
        let note = document.insert_footnote(&first, 14);
        if let Some(words) = document.insert_note_block(&note, None, "paragraph") {
            document.splice_note_text(&note, &words, 0, 0, "Monday is the planned day.");
        }
        document.as_mut().set_columns(2, None);
        let hash = document.attach(&TINY_PNG, &mut inputs);
        let picture = document.insert_block(Some(&first), "image");
        {
            let mut dm = document.as_mut();
            dm.set_attr(&picture, "blob", hash.as_str());
            dm.set_attr(&picture, "width", 16_i64);
            dm.set_attr(&picture, "height", 16_i64);
        }
        let store = tilo_content::ContentStore::memory();
        store.put_inputs(&inputs).unwrap();
        crate::convert::export(&document, &store, "docx").expect("a Word file")
    }

    #[test]
    fn a_save_into_the_file_it_was_read_from_keeps_what_the_page_never_shows() {
        let original = a_word_file_with_parts();
        let mut blocks = blocks_of_document("docx", &original).expect("the Word file reads");
        let paragraph = blocks
            .iter_mut()
            .find(|block| block.text.contains("The plan holds"))
            .expect("the file's words are a paragraph");
        paragraph.text = "The plan holds. We ship on Tuesday.".to_owned();

        let written = document_into(&original, "docx", &blocks).expect("a Word file");
        let (document, _) = crate::convert::import("docx", &written).expect("the saved file reads");
        let saved = document.as_ref().materialize();
        assert_eq!(
            saved.header.first().map(|block| block.text.as_str()),
            Some("Quarterly report"),
            "the header is kept"
        );
        assert_eq!(
            saved.footer.first().map(|block| block.text.as_str()),
            Some("Confidential"),
            "the footer is kept"
        );
        assert!(
            saved
                .notes
                .iter()
                .flat_map(|note| note.blocks.iter())
                .any(|block| block.text.contains("Monday is the planned day")),
            "the footnote is kept: {:?}",
            saved.notes
        );
        assert!(
            saved
                .bookmarks
                .iter()
                .any(|bookmark| bookmark.name == "plan"),
            "the bookmark is kept: {:?}",
            saved.bookmarks
        );
        assert_eq!(saved.columns, 2, "the page setup is kept");
        let pictures: Vec<&tilo_doc::snapshot::BlockView> = saved
            .blocks
            .iter()
            .filter(|block| block.kind == "image")
            .collect();
        assert_eq!(
            pictures.len(),
            1,
            "the picture keeps its place: {pictures:?}"
        );
        assert!(
            saved
                .blocks
                .iter()
                .any(|block| block.text.contains("We ship on Tuesday")),
            "the words written here are the ones saved: {saved:?}"
        );
        assert!(
            !saved
                .blocks
                .iter()
                .any(|block| block.text.contains("We ship on Monday")),
            "the words the person replaced are gone: {saved:?}"
        );
    }

    #[test]
    fn a_save_into_the_file_does_not_write_its_comments_twice() {
        let original = commented_docx();
        let blocks = blocks_of_document("docx", &original).expect("the Word file reads");
        let written = document_into(&original, "docx", &blocks).expect("a Word file");
        let (document, _) = crate::convert::import("docx", &written).expect("the saved file reads");
        let saved = document.as_ref().materialize();
        assert_eq!(saved.comments.len(), 1, "{:?}", saved.comments);
        assert_eq!(saved.changes.len(), 2, "{:?}", saved.changes);
        assert_eq!(
            saved.comments.first().map(|comment| comment.replies.len()),
            Some(0),
            "the comment keeps the answers it had: {:?}",
            saved.comments
        );
    }

    #[test]
    fn a_document_reads_as_blocks_and_writes_back_as_its_markdown() {
        let cases: [(&str, fn()); 8] = [
            (
                "a document reads as the blocks an editor draws",
                a_document_reads_as_the_blocks_an_editor_draws,
            ),
            (
                "a documents blocks write as the markdown they were read from",
                a_documents_blocks_write_as_the_markdown_they_were_read_from,
            ),
            (
                "a word files comments and changes round trip through the editors blocks",
                a_word_files_comments_and_changes_round_trip_through_the_editors_blocks,
            ),
            (
                "a comment's words inside a table cell survive save",
                a_comments_words_inside_a_table_cell_survive_save,
            ),
            (
                "a save into the file it was read from keeps what the page never shows",
                a_save_into_the_file_it_was_read_from_keeps_what_the_page_never_shows,
            ),
            (
                "a save into the file does not write its comments twice",
                a_save_into_the_file_does_not_write_its_comments_twice,
            ),
            (
                "a comment's answer is written into the file and read back under it",
                a_comments_answer_is_written_into_the_file_and_read_back_under_it,
            ),
            (
                "a content control kept verbatim survives a save into the file",
                a_content_control_kept_verbatim_survives_a_save_into_the_file,
            ),
        ];
        for (case, run) in cases {
            eprintln!("case: {case}");
            run();
        }
    }

    #[test]
    fn markdown_has_no_recording_flag() {
        let blocks = blocks_of_markdown("Orchard plan").unwrap();
        for recording in [true, false] {
            let bytes = document_of_blocks_tracking(
                &blocks,
                "md",
                &tilo_content::NoContent,
                Some(recording),
            )
            .unwrap();
            assert_eq!(std::str::from_utf8(&bytes).unwrap().trim(), "Orchard plan");
            assert!(!tracks_changes("md", &bytes));
        }
    }

    #[test]
    /// The page records the changes it is told to: a Word file keeps the answer in its settings
    /// (`w:trackRevisions`) and an `OpenDocument` one in its `TrackChanges`, and both keep each
    /// recorded change with who made it, as the workspace names them, and when.
    fn a_recorded_change_and_the_flag_round_trip_through_word_and_opendocument() {
        let stamp = ChangeStamp {
            author: "Ada Lovelace".to_owned(),
            date: "2026-11-28T10:00:00Z".to_owned(),
            identity: "u-ada".to_owned(),
            id: "ada-1".to_owned(),
        };
        let valued = serde_json::to_string(&stamp).expect("a stamp");
        let mut blocks = blocks_of_markdown("The cat sat.").expect("Markdown reads");
        blocks[0].marks.push(MarkSpan {
            start: 4,
            end: 7,
            name: tilo_doc::schema::MARK_DEL.to_owned(),
            value: MarkValue::Str(valued.clone()),
        });
        blocks[0].marks.push(MarkSpan {
            start: 8,
            end: 11,
            name: tilo_doc::schema::MARK_INS.to_owned(),
            value: MarkValue::Str(valued),
        });
        for ext in ["docx", "odt"] {
            let bytes =
                document_of_blocks_tracking(&blocks, ext, &tilo_content::NoContent, Some(true))
                    .unwrap_or_else(|why| panic!("{ext} writes: {why}"));
            assert!(
                tracks_changes(ext, &bytes),
                "{ext} keeps the recording flag"
            );
            let part = crate::package::ZipPackage::read(&bytes).expect("a package");
            if ext == "docx" {
                let xml =
                    String::from_utf8_lossy(part.get("word/document.xml").expect("the document"))
                        .into_owned();
                assert!(
                    xml.contains("w:author=\"Ada Lovelace\""),
                    "the file names the member: {xml}"
                );
                assert!(xml.contains("w:date=\"2026-11-28T10:00:00Z\""), "{xml}");
                let settings = String::from_utf8_lossy(
                    part.get("word/settings.xml").expect("a settings part"),
                )
                .into_owned();
                assert!(settings.contains("<w:trackRevisions"), "{settings}");
            } else {
                let content =
                    String::from_utf8_lossy(part.get("content.xml").expect("the content"))
                        .into_owned();
                assert!(
                    content.contains("Ada Lovelace"),
                    "the file names the member: {content}"
                );
                let settings =
                    String::from_utf8_lossy(part.get("settings.xml").expect("a settings part"))
                        .into_owned();
                assert!(settings.contains("TrackChanges"), "{settings}");
            }
            let read = blocks_of_document(ext, &bytes).expect("the file reads");
            let changes: Vec<ChangeStamp> = read
                .iter()
                .flat_map(|block| block.marks.iter())
                .filter_map(|mark| mark.value.as_str().and_then(change_stamp))
                .collect();
            assert_eq!(changes.len(), 2, "{ext} keeps both changes: {changes:?}");
            assert!(
                changes.iter().all(|change| change.author == "Ada Lovelace"),
                "{ext} names the member: {changes:?}"
            );
            // A save that turns recording off takes the flag out of the file.
            let quiet = document_written_tracking(
                &read,
                ext,
                Some(&bytes),
                &tilo_content::NoContent,
                Some(false),
            )
            .unwrap_or_else(|why| panic!("{ext} writes: {why}"));
            assert!(
                !tracks_changes(ext, &quiet),
                "{ext} keeps no flag once it is off"
            );
        }
    }

    #[test]
    /// A file that records changes without a settings flag still tells a writer it does: its
    /// change regions say so.
    fn a_file_with_change_regions_records_changes() {
        let mut blocks = blocks_of_markdown("Said.").expect("Markdown reads");
        blocks[0].marks.push(MarkSpan {
            start: 0,
            end: 4,
            name: tilo_doc::schema::MARK_INS.to_owned(),
            value: MarkValue::Str(
                serde_json::to_string(&ChangeStamp {
                    author: "Grace".to_owned(),
                    date: "2026-11-28T09:00:00Z".to_owned(),
                    identity: String::new(),
                    id: String::new(),
                })
                .expect("a stamp"),
            ),
        });
        let odt = document_of_blocks(&blocks, "odt").expect("OpenDocument writes");
        let mut package = crate::package::ZipPackage::read(&odt).expect("a package");
        package.parts.retain(|(name, _)| name != "settings.xml");
        let bytes = package.write_odf().expect("the package writes");
        assert!(tracks_changes("odt", &bytes));
    }

    #[test]
    /// Full `.docx` and `.odt` export + import preserve both named styles (`word/styles.xml` /
    /// `styles.xml`) and embedded images (`tilo-blob://<hash>` -> `ContentInputs`).
    fn docx_and_odt_preserve_named_styles_and_embedded_images() {
        // Minimal 1x1 PNG so image embedding and decoding work without external assets.
        let png: Vec<u8> = vec![
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00,
            0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];
        let mut blobs = tilo_content::ContentInputs::new();
        let hash = blobs.add(png);
        let blob_url = format!("{BLOB_SCHEME}{hash}");

        let mut blocks = blocks_of_markdown(&format!(
            "# Title\n\nStyled body.\n\n![pixel]({blob_url})\n"
        ))
        .expect("markdown parses");
        blocks[1]
            .attrs
            .insert("style".to_owned(), AttrVal::Str("Callout".to_owned()));

        let mut styles = BTreeMap::new();
        styles.insert(
            "Callout".to_owned(),
            BTreeMap::from([
                (
                    tilo_doc::schema::STYLE_FONT.to_owned(),
                    AttrVal::Str("serif".to_owned()),
                ),
                (
                    tilo_doc::schema::STYLE_SIZE.to_owned(),
                    AttrVal::Float(13.0),
                ),
                (tilo_doc::schema::STYLE_BOLD.to_owned(), AttrVal::Bool(true)),
            ]),
        );

        for ext in ["docx", "odt"] {
            let written = document_written_full(&blocks, Some(&styles), ext, None, &blobs, None)
                .unwrap_or_else(|why| panic!("{ext} exports: {why}"));
            let imported = import_document_rich(ext, &written)
                .unwrap_or_else(|why| panic!("{ext} imports: {why}"));
            assert!(
                imported.media.get(&hash).is_some(),
                "{ext} round-tripped the embedded PNG image"
            );
            assert!(
                imported.blocks.iter().any(|b| b.text.contains(&blob_url)),
                "{ext} kept the picture reference {blob_url}: {:?}",
                imported.blocks
            );
            assert!(
                imported.styles.contains_key("Callout"),
                "{ext} preserved the named style Callout: {:?}",
                imported.styles
            );
        }
    }
}
