//! The smallest change between two texts, and a change of one text laid over another's.

/// How long a run `a` and `b` share at their start, and how long a run they
/// share at their end after it (the two never overlap).
#[must_use]
pub fn common_ends<T: PartialEq>(a: &[T], b: &[T]) -> (usize, usize) {
    let prefix = a
        .iter()
        .zip(b)
        .take_while(|(left, right)| left == right)
        .count();
    let room = a.len().min(b.len()).saturating_sub(prefix);
    let suffix = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take(room)
        .take_while(|(left, right)| left == right)
        .count();
    (prefix, suffix)
}

/// [`common_ends`] of two texts, in bytes, on character boundaries: the
/// texts are compared byte by byte, never decoded into characters.
#[must_use]
pub fn common_text_ends(a: &str, b: &str) -> (usize, usize) {
    let mut prefix = a
        .bytes()
        .zip(b.bytes())
        .take_while(|(left, right)| left == right)
        .count();
    while !(a.is_char_boundary(prefix) && b.is_char_boundary(prefix)) {
        prefix = prefix.saturating_sub(1);
    }
    let ((_, a), (_, b)) = (a.split_at(prefix), b.split_at(prefix));
    let mut suffix = a
        .bytes()
        .rev()
        .zip(b.bytes().rev())
        .take_while(|(left, right)| left == right)
        .count();
    while !(a.is_char_boundary(a.len().saturating_sub(suffix))
        && b.is_char_boundary(b.len().saturating_sub(suffix)))
    {
        suffix = suffix.saturating_sub(1);
    }
    (prefix, suffix)
}

/// A splice in characters: at `at`, `delete` characters give way to `insert`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Splice {
    pub at: usize,
    pub delete: usize,
    pub insert: String,
}

/// The smallest splice, in characters, that turns `before` into `after`:
/// what the two share at their start and end is kept.
#[must_use]
pub fn splice_between(before: &str, after: &str) -> Option<Splice> {
    if before == after {
        return None;
    }
    let (start, end) = common_text_ends(before, after);
    let (kept, deleted) = before.split_at(start);
    let (deleted, _) = deleted.split_at(deleted.len().saturating_sub(end));
    let (_, inserted) = after.split_at(start);
    let (inserted, _) = inserted.split_at(inserted.len().saturating_sub(end));
    Some(Splice {
        at: kept.chars().count(),
        delete: deleted.chars().count(),
        insert: inserted.to_owned(),
    })
}

/// `ours`, a splice of a text as it was, placed in that text after `theirs`, another splice of
/// the same text, changed it: a place before what they changed stays, one after it moves by
/// what they changed, and one inside it goes after what they wrote there. What they wrote is
/// never deleted, as the writer of `ours` never saw it: a run deleted around it goes on either
/// side of it. Ascending and disjoint, in characters.
#[must_use]
pub fn rebased(ours: &Splice, theirs: &Splice) -> Vec<Splice> {
    let wrote = theirs.insert.chars().count();
    let changed = theirs.at.saturating_add(theirs.delete);
    let written = theirs.at.saturating_add(wrote);
    let place = |at: usize| {
        if at < theirs.at {
            at
        } else if at >= changed {
            at.saturating_sub(theirs.delete).saturating_add(wrote)
        } else {
            written
        }
    };
    let from = place(ours.at);
    let to = place(ours.at.saturating_add(ours.delete)).max(from);
    if wrote > 0 && from < theirs.at && to >= written {
        return vec![
            Splice {
                at: from,
                delete: theirs.at.saturating_sub(from),
                insert: ours.insert.clone(),
            },
            Splice {
                at: written,
                delete: to.saturating_sub(written),
                insert: String::new(),
            },
        ];
    }
    vec![Splice {
        at: from,
        delete: to.saturating_sub(from),
        insert: ours.insert.clone(),
    }]
}

/// The splices that make of `now` what the change from `was` to `new` makes of `was`, where
/// `now` is `was` as someone else changed it since: their change stays, and this one is placed
/// where it was made among the characters both hold. Ascending and disjoint, in characters of
/// `now`; none when the change changes nothing.
#[must_use]
pub fn splices_over(was: &str, now: &str, new: &str) -> Vec<Splice> {
    let Some(ours) = splice_between(was, new) else {
        return Vec::new();
    };
    match splice_between(was, now) {
        Some(theirs) => rebased(&ours, &theirs),
        None => vec![ours],
    }
}

/// `now` with the change from `was` to `new` laid over it ([`splices_over`]).
#[must_use]
pub fn merged(was: &str, now: &str, new: &str) -> String {
    let mut chars: Vec<char> = now.chars().collect();
    for splice in splices_over(was, now, new).iter().rev() {
        let at = splice.at.min(chars.len());
        let end = at.saturating_add(splice.delete).min(chars.len());
        chars.splice(at..end, splice.insert.chars());
    }
    chars.into_iter().collect()
}

/// Return a UTF-8 prefix of `s` of at most `max_bytes` bytes.
#[must_use]
pub fn clip_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        s
    } else {
        s.get(..s.floor_char_boundary(max_bytes))
            .unwrap_or_default()
    }
}

/// Return a UTF-8 prefix of `s` of at most `max_bytes` bytes, appending `…` when truncated.
#[must_use]
pub fn clip_bytes_ellipsis(s: &str, max_bytes: usize) -> (String, bool) {
    if s.len() <= max_bytes {
        return (s.to_owned(), false);
    }
    let ellipsis_len = '…'.len_utf8();
    if max_bytes < ellipsis_len {
        return (clip_bytes(s, max_bytes).to_owned(), true);
    }
    (
        format!(
            "{}…",
            clip_bytes(s, max_bytes.saturating_sub(ellipsis_len)).trim_end()
        ),
        true,
    )
}

/// Return at most `max_chars` Unicode scalar values from `s`, replacing the last with `…` when
/// truncated.
#[must_use]
pub fn clip_chars_ellipsis(s: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let mut indices = s.char_indices();
    let Some((cut_at, _)) = indices.nth(max_chars.saturating_sub(1)) else {
        return s.to_owned();
    };
    if indices.next().is_none() {
        return s.to_owned();
    }
    format!("{}…", s.get(..cut_at).unwrap_or_default())
}

/// Retain only the trailing UTF-8 bytes of `s` within `max_bytes`.
pub fn clip_tail_bytes(s: &mut String, max_bytes: usize) {
    if s.len() > max_bytes {
        s.drain(..s.ceil_char_boundary(s.len().saturating_sub(max_bytes)));
    }
}

/// Minimal XML/HTML text and attribute escaping shared across crates.
pub mod xml_escape {
    fn push_text_char(out: &mut String, c: char) {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }

    fn escape(s: &str, quot: Option<&str>, apos: Option<&str>) -> String {
        let mut out = String::with_capacity(s.len());
        for c in s.chars() {
            match (c, quot, apos) {
                ('"', Some(e), _) | ('\'', _, Some(e)) => out.push_str(e),
                _ => push_text_char(&mut out, c),
            }
        }
        out
    }

    #[must_use]
    pub fn escape_text(s: &str) -> String {
        escape(s, None, None)
    }

    #[must_use]
    pub fn escape_attr(s: &str) -> String {
        escape(s, Some("&quot;"), None)
    }

    #[must_use]
    pub fn escape_attr_quotes(s: &str) -> String {
        escape(s, Some("&quot;"), Some("&apos;"))
    }

    #[must_use]
    pub fn escape_html_attr(s: &str) -> String {
        escape(s, Some("&quot;"), Some("&#39;"))
    }

    pub fn push_text(out: &mut String, s: &str) {
        for c in s.chars() {
            push_text_char(out, c);
        }
    }
}

/// Standard or URL-safe base64 encoding with optional `=` padding.
#[must_use]
pub fn base64_encode(bytes: &[u8], url_safe: bool, pad: bool) -> String {
    const STANDARD: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    const URL_SAFE: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let alphabet = if url_safe { URL_SAFE } else { STANDARD };
    let mut out = String::with_capacity(bytes.len().div_ceil(3).saturating_mul(4));
    for chunk in bytes.chunks(3) {
        let b = |at: usize| u32::from(chunk.get(at).copied().unwrap_or(0));
        let g = b(0).wrapping_shl(16) | b(1).wrapping_shl(8) | b(2);
        let d = |shift: u32| {
            usize::try_from(g.wrapping_shr(shift) & 63)
                .ok()
                .and_then(|i| alphabet.get(i).copied())
                .map_or('=', char::from)
        };
        out.push(d(18));
        out.push(d(12));
        if chunk.len() > 1 {
            out.push(d(6));
        } else if pad {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(d(0));
        } else if pad {
            out.push('=');
        }
    }
    out
}

#[cfg(test)]
mod merged_tests {
    use super::merged;

    #[test]
    fn typing_at_either_end_keeps_both() {
        let was = "Buy milk and bread";
        assert_eq!(
            merged(was, "Oat Buy milk and bread", "Buy milk and bread today"),
            "Oat Buy milk and bread today"
        );
        assert_eq!(
            merged(was, "Buy milk and bread today", "Oat Buy milk and bread"),
            "Oat Buy milk and bread today"
        );
    }

    #[test]
    fn a_deletion_around_words_written_meanwhile_keeps_them() {
        // The run "cut " is deleted, and the X written inside it meanwhile stays.
        assert_eq!(
            merged("keep cut keep", "keep cXut keep", "keep keep"),
            "keep Xkeep"
        );
    }

    #[test]
    fn an_unchanged_base_is_the_change_itself() {
        assert_eq!(merged("abc", "abc", "abXc"), "abXc");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_and_xml_escape_preserve_utf8_and_entities() {
        assert_eq!(
            (
                clip_bytes("éé", 3),
                clip_bytes("a😀b", 4),
                clip_bytes("a😀b", 5)
            ),
            ("é", "a", "a😀")
        );
        assert_eq!(
            (
                clip_bytes_ellipsis("hello   world", 10),
                clip_bytes_ellipsis("hello", 2)
            ),
            (("hello…".into(), true), ("he".into(), true))
        );
        assert_eq!(
            (
                clip_chars_ellipsis("hello", 4),
                clip_chars_ellipsis("😀😁😂😃", 3)
            ),
            ("hel…".into(), "😀😁…".into())
        );
        let mut s = "aéé".to_owned();
        clip_tail_bytes(&mut s, 3);
        const ALL: &str = r#"a&b<c>d"e'f"#;
        assert_eq!(
            (
                s.as_str(),
                xml_escape::escape_text(ALL).as_str(),
                xml_escape::escape_attr(ALL).as_str(),
                xml_escape::escape_attr_quotes(ALL).as_str(),
                xml_escape::escape_html_attr(ALL).as_str()
            ),
            (
                "é",
                r#"a&amp;b&lt;c&gt;d"e'f"#,
                r"a&amp;b&lt;c&gt;d&quot;e'f",
                "a&amp;b&lt;c&gt;d&quot;e&apos;f",
                "a&amp;b&lt;c&gt;d&quot;e&#39;f"
            )
        );
        assert_eq!(base64_encode(b"hi", false, true), "aGk=");
        assert_eq!(base64_encode(b"hi", true, false), "aGk");
    }
}
