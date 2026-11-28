//! Comments / annotations ⇄ OOXML `word/comments.xml`: `<w:comment w:id w:author w:date>`
//! elements of `w:p` paragraphs, referenced from the body by `<w:commentRangeStart/End
//! w:id="N"/>` bracketing the range and a `<w:commentReference w:id="N"/>` run. This maps
//! a comment onto a `comment` mark over the body range carrying the comment id, plus its
//! author/date/content in the `comments` container.
//!
//! An answer to a comment is a `w:comment` of its own whose last paragraph names the answered
//! comment's last paragraph (`w15:paraIdParent` against `w14:paraId`), as Word writes a thread:
//! every reader of the file sees the answer under the remark it answers, and a reply is read
//! back as the answer it is.

use super::side_part;
use super::styles::attr_val;
use crate::xml_escape::escape_attr;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use tilo_doc::model::{DocMut, DocRef, materialize_comments};

pub(super) const COMMENTS_PART: &str = "word/comments.xml";

/// Import `word/comments.xml`, returning a `docx_id → qdoc_comment_id` map so the body
/// parser can wire each `commentRangeStart/End` onto the canonical comment. Each `w:p` of
/// a comment becomes a paragraph block.
///
/// A comment whose last paragraph names another's (`w15:paraIdParent`) is that comment's answer:
/// it is held until the comment it answers is read, then kept as its reply rather than as a
/// comment of its own.
pub(super) fn import_comments_part(xml: &[u8], doc: &mut DocMut) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    // The comments read by the last paragraph of their body, so an answer naming one finds it.
    let mut by_paragraph: BTreeMap<String, String> = BTreeMap::new();
    // The answers read before the comment each names: its paragraph, who said it, when, its body.
    let mut answers: Vec<(String, String, String, String)> = Vec::new();
    side_part::scan_items(
        xml,
        b"w:comment",
        |e| {
            let id = attr_val(e, b"w:id")?;
            let author = attr_val(e, b"w:author").unwrap_or_default();
            let date = attr_val(e, b"w:date").unwrap_or_default();
            let answers = attr_val(e, b"w15:paraIdParent").unwrap_or_default();
            Some((id, author, date, answers))
        },
        |(id, author, date, answered), raw| {
            if !answered.is_empty() {
                answers.push((answered, author, date, raw.to_owned()));
                return;
            }
            let comment_id = doc.insert_comment(&author, &date);
            if let Some(paragraph) = last_paragraph_id(raw) {
                by_paragraph.insert(paragraph, comment_id.clone());
            }
            side_part::import_paragraphs(
                raw,
                doc,
                |doc, prev| doc.insert_comment_block(&comment_id, prev, "paragraph"),
                |doc, block, at, text| doc.splice_comment_text(&comment_id, block, at, 0, text),
            );
            map.insert(id, comment_id);
        },
    );
    for (answered, author, date, raw) in answers {
        let Some(comment_id) = by_paragraph.get(&answered) else {
            continue;
        };
        let Some(reply_id) = doc.insert_comment_reply(comment_id, &author, &date) else {
            continue;
        };
        side_part::import_paragraphs(
            &raw,
            doc,
            |doc, prev| doc.insert_comment_reply_block(comment_id, &reply_id, prev, "paragraph"),
            |doc, block, at, text| {
                doc.splice_comment_reply_text(comment_id, &reply_id, block, at, 0, text);
            },
        );
    }
    map
}

/// The paragraph id of the last `w:p` in a comment's XML (`w14:paraId`), which a thread answers
/// with `w15:paraIdParent`: none when the paragraph carries none.
fn last_paragraph_id(raw: &str) -> Option<String> {
    raw.split(" w14:paraId=\"")
        .skip(1)
        .filter_map(|after| after.split('"').next())
        .last()
        .map(str::to_owned)
}

/// The `w14:paraId` a comment's body is written under, so an answer can name it: eight upper-case
/// hex digits, never zero, as Word writes them.
fn paragraph_id_of(comment_id: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in comment_id.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{:08X}", (hash & 0x7fff_ffff) | 1)
}

/// `blocks` as the paragraphs of a comment whose last paragraph carries `paragraph`: what an
/// answer names to stand under it. A comment of no words still gets a paragraph, so a thread
/// under it is not lost.
fn render_answerable(blocks: &[tilo_doc::snapshot::BlockView], paragraph: &str) -> String {
    let rendered = side_part::render_paragraphs(blocks);
    match rendered.rfind("<w:p>") {
        Some(at) => {
            let (before, first) = rendered.split_at(at);
            let after = first.strip_prefix("<w:p>").unwrap_or(first);
            format!("{before}<w:p w14:paraId=\"{paragraph}\">{after}")
        }
        None => format!("<w:p w14:paraId=\"{paragraph}\"/>"),
    }
}

pub(super) struct ExportedComments {
    pub comments_xml: Option<Vec<u8>>,
    pub id_map: BTreeMap<String, i64>,
}

pub(super) fn export_comments(doc: &DocRef) -> ExportedComments {
    let comments = materialize_comments(doc.doc, doc.c);
    let mut id_map = BTreeMap::new();
    if comments.is_empty() {
        return ExportedComments {
            comments_xml: None,
            id_map,
        };
    }
    let mut inner = String::new();
    // The id the next `w:comment` written takes: a comment, then each of its answers, so an answer
    // stands under the remark it answers wherever the word processor lists them.
    let mut next_id = 0_i64;
    for c in &comments {
        let docx_id = next_id;
        next_id = next_id.saturating_add(1);
        id_map.insert(c.id.clone(), docx_id);
        let date = if c.date.is_empty() {
            String::new()
        } else {
            format!(r#" w:date="{}""#, escape_attr(&c.date))
        };
        let paragraph = paragraph_id_of(&c.id);
        let _ = write!(
            inner,
            r#"<w:comment w:id="{docx_id}" w:author="{}"{date} w:initials="">{}</w:comment>"#,
            escape_attr(&c.author),
            render_answerable(&c.blocks, &paragraph),
        );
        for reply in &c.replies {
            let reply_id = next_id;
            next_id = next_id.saturating_add(1);
            let date = if reply.date.is_empty() {
                String::new()
            } else {
                format!(r#" w:date="{}""#, escape_attr(&reply.date))
            };
            let _ = write!(
                inner,
                r#"<w:comment w:id="{reply_id}" w:author="{}"{date} w:initials="" w15:paraIdParent="{paragraph}">{}</w:comment>"#,
                escape_attr(&reply.author),
                side_part::render_paragraphs(&reply.blocks),
            );
        }
    }
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:comments xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml" xmlns:w15="http://schemas.microsoft.com/office/word/2012/wordml">{inner}</w:comments>"#
    );
    ExportedComments {
        comments_xml: Some(xml.into_bytes()),
        id_map,
    }
}

pub(super) fn comment_reference_run(
    comment_id: &str,
    id_map: &BTreeMap<String, i64>,
) -> Option<String> {
    let docx_id = id_map.get(comment_id)?;
    Some(format!(
        r#"<w:r><w:rPr><w:rStyle w:val="CommentReference"/></w:rPr><w:commentReference w:id="{docx_id}"/></w:r>"#
    ))
}

pub(super) fn comment_range_start(
    comment_id: &str,
    id_map: &BTreeMap<String, i64>,
) -> Option<String> {
    let docx_id = id_map.get(comment_id)?;
    Some(format!(r#"<w:commentRangeStart w:id="{docx_id}"/>"#))
}

pub(super) fn comment_range_end(
    comment_id: &str,
    id_map: &BTreeMap<String, i64>,
) -> Option<String> {
    let docx_id = id_map.get(comment_id)?;
    Some(format!(r#"<w:commentRangeEnd w:id="{docx_id}"/>"#))
}
