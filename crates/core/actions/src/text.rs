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
