//! `word/settings.xml`'s tracked-changes flag: whether the document records the changes its
//! writers make (`w:trackRevisions`). Word keeps it with the document, so a document opened with
//! it on goes on recording, and one saved with it on tells the next writer to.

/// The document property the flag is carried in, as [`super::super::rich`] reads and writes it.
pub const PROPERTY: &str = crate::rich::PROPERTY;

/// The part the flag stands in.
pub const PART: &str = "word/settings.xml";

/// The part's content type, as `[Content_Types].xml` declares it.
pub const CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml";

/// Whether the settings `xml` say the document records its changes.
#[must_use]
pub fn tracks_changes(xml: &[u8]) -> bool {
    let text = String::from_utf8_lossy(xml);
    let Some(at) = text.find("<w:trackRevisions") else {
        return false;
    };
    let Some(tail) = text.get(at..) else {
        return false;
    };
    let Some(close) = tail.find('>') else {
        return false;
    };
    let tag = tail.get(..close).unwrap_or_default();
    let off = ["w:val=\"false\"", "w:val=\"0\"", "w:val=\"off\""];
    !off.iter().any(|off| tag.contains(off))
}

/// `xml` with the tracked-changes flag set to `track`: the flag added to a settings part, taken
/// out of one that has it, or a settings part made where there is none.
#[must_use]
pub fn settings_with_tracking(xml: Option<&[u8]>, track: bool) -> Vec<u8> {
    let Some(existing) = xml else {
        let flag = if track { "<w:trackRevisions/>" } else { "" };
        return format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{flag}</w:settings>"#
        )
        .into_bytes();
    };
    let mut text = String::from_utf8_lossy(existing).into_owned();
    while let Some(at) = text.find("<w:trackRevisions") {
        let Some(tail) = text.get(at..) else {
            break;
        };
        let Some(close) = tail.find('>') else {
            break;
        };
        let end = if tail.get(..close).is_some_and(|tag| tag.ends_with('/')) {
            at.saturating_add(close).saturating_add(1)
        } else {
            let rest = tail.get(close..).unwrap_or_default();
            match rest.find("</w:trackRevisions>") {
                Some(inner) => at
                    .saturating_add(close)
                    .saturating_add(inner)
                    .saturating_add("</w:trackRevisions>".len()),
                None => at.saturating_add(close).saturating_add(1),
            }
        };
        text.replace_range(at..end.min(text.len()), "");
    }
    if track && let Some(at) = text.find("</w:settings>") {
        text.insert_str(at, "<w:trackRevisions/>");
    }
    text.into_bytes()
}
