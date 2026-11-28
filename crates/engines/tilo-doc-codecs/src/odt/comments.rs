//! Comments ⇄ ODF `office:annotation`. ODF places a comment inline at the start of its
//! range as `<office:annotation office:name="…">` (author/date/body); a ranged comment
//! also emits `<office:annotation-end office:name="…"/>` at the range end, tied to the
//! start via the shared `office:name`. This maps onto a `comment` mark over the body range.
//!
//! ODF has no annotation of an annotation, so an answer to a comment is written as an
//! `office:annotation` of its own inside the answered comment's range, saying which it answers
//! (`tilo:reply-to`, in Tilo's own namespace, which a reader that does not know it shows as a
//! comment of its own rather than losing it). Read back, it is the answer it is.

use super::plain_paragraphs;
use crate::xml_escape::{escape_attr, escape_text};
use quick_xml::events::Event;
use quick_xml::reader::Reader;
use std::fmt::Write as _;
use tilo_doc::model::DocMut;
use tilo_doc::snapshot::CommentView;

pub(super) fn import_annotation(raw: &str, doc: &mut DocMut) -> (Option<String>, String) {
    let name = annotation_name(raw);
    let (author, date) = annotation_meta(raw);
    let comment_id = doc.insert_comment(&author, &date);
    plain_paragraphs::import(
        raw,
        None,
        doc,
        |doc, prev| doc.insert_comment_block(&comment_id, prev, "paragraph"),
        |doc, block, at, text| doc.splice_comment_text(&comment_id, block, at, 0, text),
        |_, _, _| None,
    );
    (name, comment_id)
}

/// The comment an annotation answers (`tilo:reply-to`): the `office:name` of the annotation it
/// stands under, or none when it is a comment of its own.
pub(super) fn annotation_reply_to(raw: &str) -> Option<String> {
    let mut reader = Reader::from_str(raw);
    loop {
        match reader.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) if e.name().as_ref() == b"office:annotation" => {
                return e
                    .attributes()
                    .flatten()
                    .find(|a| a.key.as_ref() == b"tilo:reply-to")
                    .and_then(|a| crate::unescape_attr(&a));
            }
            Ok(Event::Eof) | Err(_) => return None,
            _ => {}
        }
    }
}

/// One annotation that answers the comment `comment_id`: who said it, when, and its body.
pub(super) fn import_reply(raw: &str, doc: &mut DocMut, comment_id: &str) {
    let (author, date) = annotation_meta(raw);
    let Some(reply_id) = doc.insert_comment_reply(comment_id, &author, &date) else {
        return;
    };
    plain_paragraphs::import(
        raw,
        None,
        doc,
        |doc, prev| doc.insert_comment_reply_block(comment_id, &reply_id, prev, "paragraph"),
        |doc, block, at, text| {
            doc.splice_comment_reply_text(comment_id, &reply_id, block, at, 0, text);
        },
        |_, _, _| None,
    );
}

pub(super) fn annotation_name(raw: &str) -> Option<String> {
    let mut reader = Reader::from_str(raw);
    loop {
        match reader.read_event() {
            Ok(Event::Start(e) | Event::Empty(e))
                if matches!(
                    e.name().as_ref(),
                    b"office:annotation" | b"office:annotation-end"
                ) =>
            {
                return e
                    .attributes()
                    .flatten()
                    .find(|a| a.key.as_ref() == b"office:name")
                    .and_then(|a| crate::unescape_attr(&a));
            }
            Ok(Event::Eof) | Err(_) => return None,
            _ => {}
        }
    }
}

fn annotation_meta(raw: &str) -> (String, String) {
    let mut reader = Reader::from_str(raw);
    let mut author = String::new();
    let mut date = String::new();
    let mut collecting: Option<bool> = None; // Some(true)=creator, Some(false)=date
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => match e.name().as_ref() {
                b"dc:creator" => collecting = Some(true),
                b"dc:date" => collecting = Some(false),
                _ => {}
            },
            Ok(Event::Text(t)) => {
                if let (Some(is_author), Ok(txt)) = (collecting, t.xml10_content()) {
                    if is_author {
                        author.push_str(&txt);
                    } else {
                        date.push_str(&txt);
                    }
                }
            }
            Ok(Event::GeneralRef(r)) => {
                let target = match collecting {
                    Some(true) => &mut author,
                    Some(false) => &mut date,
                    None => continue,
                };
                target.extend(crate::resolve_general_ref(&r));
            }
            Ok(Event::End(e)) => match e.name().as_ref() {
                b"dc:creator" | b"dc:date" => collecting = None,
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    (author, date)
}

pub(super) fn render_annotation_start(comment: &CommentView) -> String {
    let name = escape_attr(&comment.id);
    let date = if comment.date.is_empty() {
        String::new()
    } else {
        format!("<dc:date>{}</dc:date>", escape_text(&comment.date))
    };
    let mut out = format!(
        r#"<office:annotation office:name="{name}"><dc:creator>{}</dc:creator>{date}{}</office:annotation>"#,
        escape_text(&comment.author),
        plain_paragraphs::render(&comment.blocks),
    );
    for (n, reply) in comment.replies.iter().enumerate() {
        let reply_name = escape_attr(&format!("{}-answer-{n}", comment.id));
        let date = if reply.date.is_empty() {
            String::new()
        } else {
            format!("<dc:date>{}</dc:date>", escape_text(&reply.date))
        };
        let _ = write!(
            out,
            r#"<office:annotation office:name="{reply_name}" tilo:reply-to="{name}" xmlns:tilo="https://tilo.sh/ns/annotations"><dc:creator>{}</dc:creator>{date}{}</office:annotation>"#,
            escape_text(&reply.author),
            plain_paragraphs::render(&reply.blocks),
        );
    }
    out
}

pub(super) fn render_annotation_end(comment: &CommentView) -> String {
    format!(
        r#"<office:annotation-end office:name="{}"/>"#,
        escape_attr(&comment.id)
    )
}
