//! The analyzer and the sealed record must agree on the exact source IDs.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use super::{normalize_single_line, truncate_utf8};

const MAX_BYTES: usize = 220;

fn tokens(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut cursor = 0;
    std::iter::from_fn(move || {
        loop {
            let rest = text.get(cursor..)?;
            let offset = rest
                .as_bytes()
                .windows(4)
                .position(|s| s.eq_ignore_ascii_case(b"src:"))?;
            let start = cursor.saturating_add(offset);
            let token = text
                .get(start..)?
                .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, ':' | '-' | '_'))
                .next()?;
            cursor = start.saturating_add(token.len());
            if token.len() > 4 {
                return Some((start, token));
            }
        }
    })
}

/// Unique source IDs in citation order. The analyzer separately checks each
/// ID against the references issued for the current scan.
#[must_use]
pub fn scan_src_tokens(text: &str) -> Vec<String> {
    let mut seen = BTreeSet::new();
    tokens(text)
        .map(|(_, id)| id.to_ascii_lowercase())
        .filter(|id| seen.insert(id.clone()))
        .collect()
}

/// Keep short, already-cited text intact. Otherwise reserve room for every
/// citation and shorten only the explanation. Never publish a partial proof.
pub(super) fn completion(raw: &str) -> Option<String> {
    let line = normalize_single_line(raw);
    if line.is_empty() {
        return None;
    }
    let mut preserve = line.len() <= MAX_BYTES;
    let mut seen = BTreeSet::new();
    let mut suffix = String::new();
    let mut prose = String::new();
    let mut cursor = 0;
    for (at, token) in tokens(&line) {
        let before = line.get(cursor..at)?;
        cursor = at.saturating_add(token.len());
        let bracketed = before.ends_with('[') && line.get(cursor..)?.starts_with(']');
        if bracketed {
            prose.push_str(before.strip_suffix('[')?);
            cursor = cursor.saturating_add(1);
        } else {
            prose.push_str(before);
        }
        prose.push(' ');
        let id = token.to_ascii_lowercase();
        let first = seen.insert(id.clone());
        preserve &= bracketed && first && token == id;
        if first {
            write!(suffix, " [{id}]").ok()?;
            if suffix.trim_start().len() > MAX_BYTES {
                return None;
            }
        }
    }
    if preserve {
        return Some(line);
    }
    prose.push_str(line.get(cursor..)?);
    let prose = normalize_single_line(&prose);
    let room = MAX_BYTES.saturating_sub(suffix.len());
    let clipped = prose.len() > room;
    let space = if clipped {
        room.saturating_sub('…'.len_utf8())
    } else {
        room
    };
    let mut text = truncate_utf8(&prose, space);
    if text.is_empty() {
        // The review supplies the verbatim proof separately. When the
        // explanation does not fit, all the original references still can.
        return (!suffix.is_empty()).then(|| suffix.trim_start().to_owned());
    }
    text.truncate(text.trim_end().len());
    if clipped {
        text.push('…');
    }
    text.push_str(&suffix);
    Some(text)
}

#[test]
fn a_completion_can_use_the_full_space_for_references() {
    let id = format!("[src:{}]", "a".repeat(MAX_BYTES - 6));
    assert_eq!(id.len(), MAX_BYTES);
    assert_eq!(completion(&format!("Done {id} {id}")), Some(id));
    assert_eq!(
        completion("[src:note-001] [src:note-001]").as_deref(),
        Some("[src:note-001]")
    );
    assert!(completion("  ").is_none());
}
