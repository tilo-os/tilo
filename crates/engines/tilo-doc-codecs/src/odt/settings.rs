//! `settings.xml`'s tracked-changes flag: whether the document records the changes its writers
//! make. `OpenDocument` keeps it as `LibreOffice` writes it, a `config:config-item` named
//! `TrackChanges`; a file that records changes without it (`text:tracked-changes` in its content)
//! was saved by a writer that did record them.

/// The document property the flag is carried in, as [`super::super::rich`] reads and writes it.
pub const PROPERTY: &str = crate::rich::PROPERTY;

/// The part the flag stands in.
pub const PART: &str = "settings.xml";

const ITEM: &str = "TrackChanges";

/// Whether the settings `settings` say the document records its changes, and whether the
/// `content` carries change regions though they say nothing.
#[must_use]
pub fn tracks_changes(settings: Option<&[u8]>, content: &[u8]) -> bool {
    if let Some(settings) = settings
        && let Some(value) = config_item(settings, ITEM)
    {
        return value != "false" && value != "0";
    }
    let content = String::from_utf8_lossy(content);
    content.contains("<text:tracked-changes")
}

/// `settings` with the tracked-changes flag set to `track`: the item added to the settings, set
/// where it stands, or a settings part made where there is none.
#[must_use]
pub fn settings_with_tracking(settings: Option<&[u8]>, track: bool) -> Vec<u8> {
    let item = format!(
        r#"<config:config-item config:name="{ITEM}" config:type="boolean">{}</config:config-item>"#,
        if track { "true" } else { "false" }
    );
    let Some(existing) = settings else {
        return format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-settings xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:config="urn:oasis:names:tc:opendocument:xmlns:config:1.0" office:version="1.3"><office:settings>{item}</office:settings></office:document-settings>"#
        )
        .into_bytes();
    };
    let mut text = String::from_utf8_lossy(existing).into_owned();
    match item_range(&text, ITEM) {
        Some((start, end)) => text.replace_range(start..end, &item),
        None => {
            if let Some(at) = text.find("</office:settings>") {
                text.insert_str(at, &item);
            } else if let Some(at) = text.rfind("</office:document-settings>") {
                text.insert_str(at, &format!("<office:settings>{item}</office:settings>"));
            }
        }
    }
    text.into_bytes()
}

/// The value of the `config:config-item` named `name`, when the settings hold one.
fn config_item(settings: &[u8], name: &str) -> Option<String> {
    let text = String::from_utf8_lossy(settings);
    let (start, end) = item_range(&text, name)?;
    let element = text.get(start..end)?;
    let open = element.find('>')?;
    let close = element.rfind('<')?;
    Some(
        element
            .get(open.saturating_add(1)..close)?
            .trim()
            .to_owned(),
    )
}

/// Where the `config:config-item` named `name` stands in `text`: from its open tag to past its
/// close.
fn item_range(text: &str, name: &str) -> Option<(usize, usize)> {
    let probe = format!(r#"config:name="{name}""#);
    let at = text.find(&probe)?;
    let start = text.get(..at)?.rfind("<config:config-item")?;
    let tail = text.get(start..)?;
    let open = tail.find('>')?;
    let after = tail.get(open..)?;
    let end = after.find("</config:config-item>").map_or_else(
        || start.saturating_add(open).saturating_add(1),
        |inner| {
            start
                .saturating_add(open)
                .saturating_add(inner)
                .saturating_add("</config:config-item>".len())
        },
    );
    Some((start, end))
}
