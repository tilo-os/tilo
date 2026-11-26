//! Text: a sequence of characters, each with an id, so edits made at the same time combine
//! the same way whatever order they arrive in.
//!
//! A character's id is `(lamport, device)`. An insert names the character it follows and
//! is placed after every character already following that one whose id is greater
//! (replicated growable array): later inserts at the same place go first, and a typed run
//! stays together. Deleted characters stay, marked, so an insert can still name them.
//!
//! Characters are kept in runs: one insert of `n` characters by one device is one run with
//! consecutive lamports, and a person typing extends their run, so a document typed in the
//! usual way has few runs and every operation walks runs, not characters.

use serde::{Deserialize, Serialize};

use crate::id::DeviceKey;

/// A character's id.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Debug)]
pub struct CharId {
    pub lamport: u64,
    pub device: DeviceKey,
}

impl CharId {
    fn offset(self, n: usize) -> Self {
        Self {
            lamport: self.lamport.saturating_add(n as u64),
            device: self.device,
        }
    }
}

/// A range of characters by id: the character `start` and the `len - 1` after it in its
/// insert.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Debug)]
pub struct CharSpan {
    pub start: CharId,
    pub len: u64,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Debug)]
struct Run {
    /// The first character's id; the i-th has `lamport + i`.
    first: CharId,
    chars: Vec<char>,
    /// Which characters are deleted. Empty when none is.
    deleted: Vec<bool>,
}

impl Run {
    fn len(&self) -> usize {
        self.chars.len()
    }

    fn contains(&self, id: CharId) -> Option<usize> {
        if id.device != self.first.device || id.lamport < self.first.lamport {
            return None;
        }
        let offset = usize::try_from(id.lamport.saturating_sub(self.first.lamport)).ok()?;
        (offset < self.len()).then_some(offset)
    }

    fn is_deleted(&self, i: usize) -> bool {
        self.deleted.get(i).copied().unwrap_or(false)
    }

    fn visible(&self) -> usize {
        if self.deleted.is_empty() {
            self.len()
        } else {
            self.deleted.iter().filter(|d| !**d).count()
        }
    }

    /// Splits off the characters from `at` on.
    fn split(&mut self, at: usize) -> Self {
        let chars = self.chars.split_off(at);
        let mut deleted = if self.deleted.is_empty() {
            Vec::new()
        } else {
            self.deleted.split_off(at)
        };
        // Keep "nothing deleted" one form, so equal texts compare equal.
        for d in [&mut self.deleted, &mut deleted] {
            if d.iter().all(|x| !*x) {
                d.clear();
            }
        }
        Self {
            first: self.first.offset(at),
            chars,
            deleted,
        }
    }
}

/// Appends a run, joining it to the last when it continues it: same device, the next
/// ids. Joined runs are the same characters in the same order, in fewer runs.
fn push_joined(out: &mut Vec<Run>, run: Run) {
    if let Some(last) = out.last_mut()
        && last.first.device == run.first.device
        && last.first.lamport.saturating_add(last.len() as u64) == run.first.lamport
    {
        if !last.deleted.is_empty() || !run.deleted.is_empty() {
            last.deleted.resize(last.len(), false);
            let mut more = run.deleted;
            more.resize(run.chars.len(), false);
            last.deleted.extend(more);
        }
        last.chars.extend(run.chars);
        return;
    }
    out.push(run);
}

/// Why a text edit cannot apply.
#[derive(Clone, PartialEq, Eq, Debug, thiserror::Error)]
pub enum TextError {
    #[error("the text has no character the edit follows")]
    UnknownAnchor,
    #[error("the inserted characters' ids are already in the text")]
    DuplicateId,
}

/// A text field's value.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize, Debug)]
pub struct Text {
    runs: Vec<Run>,
}

impl Text {
    /// A text written by one insert, for initial values.
    pub fn from_str(first: CharId, text: &str) -> Self {
        let mut out = Self::default();
        if !text.is_empty() {
            out.runs.push(Run {
                first,
                chars: text.chars().collect(),
                deleted: Vec::new(),
            });
        }
        out
    }

    /// Inserts `text` after the character `after` (at the start when `None`); its
    /// characters get ids `first`, `first + 1`, …
    pub fn insert(
        &mut self,
        after: Option<CharId>,
        first: CharId,
        text: &str,
    ) -> Result<(), TextError> {
        if text.is_empty() {
            return Ok(());
        }
        if self.locate(first).is_some() {
            return Err(TextError::DuplicateId);
        }
        let chars: Vec<char> = text.chars().collect();
        // (run, offset) of the first character after the anchor.
        let (mut run, mut offset) = match after {
            None => (0, 0),
            Some(anchor) => {
                let (r, o) = self.locate(anchor).ok_or(TextError::UnknownAnchor)?;
                // Typing on: the anchor ends its own run, which the same device extends.
                if let Some(cur) = self.runs.get_mut(r)
                    && o.saturating_add(1) == cur.len()
                    && cur.first.device == first.device
                    && cur.first.lamport.saturating_add(cur.len() as u64) == first.lamport
                    && self
                        .runs
                        .get(r.saturating_add(1))
                        .is_none_or(|next| next.first < first)
                {
                    if let Some(cur) = self.runs.get_mut(r) {
                        if !cur.deleted.is_empty() {
                            cur.deleted
                                .resize(cur.len().saturating_add(chars.len()), false);
                        }
                        cur.chars.extend_from_slice(&chars);
                    }
                    return Ok(());
                }
                (r, o.saturating_add(1))
            }
        };
        // Skip what follows the anchor with a greater id: inserted later at the same
        // place, or inside such an insert.
        while let Some(cur) = self.runs.get(run) {
            if offset >= cur.len() {
                run = run.saturating_add(1);
                offset = 0;
                continue;
            }
            // Ids rise along a run, so one greater character means the rest are too.
            if cur.first.offset(offset) > first {
                run = run.saturating_add(1);
                offset = 0;
            } else {
                break;
            }
        }
        let new = Run {
            first,
            chars,
            deleted: Vec::new(),
        };
        if offset > 0 {
            if let Some(cur) = self.runs.get_mut(run) {
                let tail = cur.split(offset);
                self.runs.insert(run.saturating_add(1), tail);
            }
            run = run.saturating_add(1);
        }
        self.runs.insert(run.min(self.runs.len()), new);
        Ok(())
    }

    /// Marks the characters of `span` deleted. Characters it names that the text does not
    /// hold are skipped: they belong to an insert this device has not applied. Returns the
    /// spans this changed, the characters that were visible, to take the deletion back.
    pub fn delete(&mut self, span: CharSpan) -> Vec<CharSpan> {
        let mut changed: Vec<CharSpan> = Vec::new();
        let mut remaining = span.len;
        let mut at = span.start;
        while remaining > 0 {
            let Some((r, o)) = self.locate(at) else { break };
            let Some(cur) = self.runs.get_mut(r) else {
                break;
            };
            if cur.deleted.is_empty() {
                cur.deleted = vec![false; cur.len()];
            }
            let available = cur.len().saturating_sub(o) as u64;
            let n = remaining.min(available);
            let end = o
                .saturating_add(usize::try_from(n).unwrap_or(usize::MAX))
                .min(cur.len());
            let first = cur.first;
            if let Some(slice) = cur.deleted.get_mut(o..end) {
                for (k, d) in slice.iter_mut().enumerate() {
                    if !*d {
                        *d = true;
                        let id = first.offset(o.saturating_add(k));
                        match changed.last_mut() {
                            Some(last)
                                if last.start.device == id.device
                                    && last.start.lamport.saturating_add(last.len)
                                        == id.lamport =>
                            {
                                last.len = last.len.saturating_add(1);
                            }
                            _ => changed.push(CharSpan { start: id, len: 1 }),
                        }
                    }
                }
            }
            remaining = remaining.saturating_sub(n);
            at = at.offset(usize::try_from(n).unwrap_or(usize::MAX));
        }
        changed
    }

    /// Takes back a deletion: the characters of `span` are visible again.
    pub fn undelete(&mut self, span: CharSpan) {
        let mut remaining = span.len;
        let mut at = span.start;
        while remaining > 0 {
            let Some((r, o)) = self.locate(at) else {
                return;
            };
            let Some(cur) = self.runs.get_mut(r) else {
                return;
            };
            let available = cur.len().saturating_sub(o) as u64;
            let n = remaining.min(available);
            let end = o
                .saturating_add(usize::try_from(n).unwrap_or(usize::MAX))
                .min(cur.len());
            if let Some(slice) = cur.deleted.get_mut(o..end) {
                slice.fill(false);
            }
            if cur.deleted.iter().all(|d| !*d) {
                cur.deleted.clear();
            }
            remaining = remaining.saturating_sub(n);
            at = at.offset(usize::try_from(n).unwrap_or(usize::MAX));
        }
    }

    /// Takes back an insert: removes the `len` characters from `first` on, wherever runs
    /// split them since, and joins runs that become neighbours in id order again.
    pub fn uninsert(&mut self, first: CharId, len: u64) {
        let end = first.lamport.saturating_add(len);
        let mut out: Vec<Run> = Vec::with_capacity(self.runs.len());
        for mut run in std::mem::take(&mut self.runs) {
            let run_end = run.first.lamport.saturating_add(run.len() as u64);
            if run.first.device != first.device
                || run_end <= first.lamport
                || run.first.lamport >= end
            {
                push_joined(&mut out, run);
                continue;
            }
            let cut_from =
                usize::try_from(first.lamport.saturating_sub(run.first.lamport)).unwrap_or(0);
            let cut_to = usize::try_from(end.saturating_sub(run.first.lamport))
                .unwrap_or(usize::MAX)
                .min(run.len());
            let tail = run.split(cut_to);
            let _gone = run.split(cut_from);
            if run.len() > 0 {
                push_joined(&mut out, run);
            }
            if tail.len() > 0 {
                push_joined(&mut out, tail);
            }
        }
        self.runs = out;
    }

    /// Whether the text holds the character `id`, deleted or not.
    pub fn contains(&self, id: CharId) -> bool {
        self.locate(id).is_some()
    }

    fn locate(&self, id: CharId) -> Option<(usize, usize)> {
        self.runs
            .iter()
            .enumerate()
            .find_map(|(r, run)| run.contains(id).map(|o| (r, o)))
    }

    /// The visible text.
    pub fn content(&self) -> String {
        let mut out = String::new();
        for run in &self.runs {
            for (i, c) in run.chars.iter().enumerate() {
                if !run.is_deleted(i) {
                    out.push(*c);
                }
            }
        }
        out
    }

    /// The number of visible characters.
    pub fn len(&self) -> usize {
        self.runs.iter().map(Run::visible).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The id of the visible character at `index`, for turning a cursor into an edit.
    pub fn id_at(&self, index: usize) -> Option<CharId> {
        let mut left = index;
        for run in &self.runs {
            // A run with nothing deleted is skipped or indexed whole.
            if run.deleted.is_empty() {
                if left < run.len() {
                    return Some(run.first.offset(left));
                }
                left = left.saturating_sub(run.len());
                continue;
            }
            for i in 0..run.len() {
                if run.is_deleted(i) {
                    continue;
                }
                if left == 0 {
                    return Some(run.first.offset(i));
                }
                left = left.saturating_sub(1);
            }
        }
        None
    }

    /// The spans covering visible characters `start..start + len`, for a deletion.
    pub fn spans(&self, start: usize, len: usize) -> Vec<CharSpan> {
        let mut out: Vec<CharSpan> = Vec::new();
        let mut index = 0_usize;
        let end = start.saturating_add(len);
        for run in &self.runs {
            for i in 0..run.len() {
                if run.is_deleted(i) {
                    continue;
                }
                if index >= start && index < end {
                    let id = run.first.offset(i);
                    match out.last_mut() {
                        Some(last)
                            if last
                                .start
                                .offset(usize::try_from(last.len).unwrap_or(usize::MAX))
                                == id =>
                        {
                            last.len = last.len.saturating_add(1);
                        }
                        _ => out.push(CharSpan { start: id, len: 1 }),
                    }
                }
                index = index.saturating_add(1);
            }
        }
        out
    }

    /// The highest lamport any character holds.
    pub fn max_lamport(&self) -> u64 {
        self.runs
            .iter()
            .map(|r| {
                r.first
                    .lamport
                    .saturating_add(r.len() as u64)
                    .saturating_sub(1)
            })
            .max()
            .unwrap_or(0)
    }

    /// The number of runs, a measure of how fragmented the text is.
    pub fn runs(&self) -> usize {
        self.runs.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(lamport: u64, device: u8) -> CharId {
        CharId {
            lamport,
            device: DeviceKey([device; 32]),
        }
    }

    #[test]
    fn typing_extends_one_run() {
        let mut t = Text::default();
        t.insert(None, id(1, 1), "h").unwrap();
        for (i, c) in "ello".chars().enumerate() {
            t.insert(
                Some(id(1 + i as u64, 1)),
                id(2 + i as u64, 1),
                &c.to_string(),
            )
            .unwrap();
        }
        assert_eq!(t.content(), "hello");
        assert_eq!(t.runs(), 1);
        assert_eq!(t.max_lamport(), 5);
    }

    #[test]
    fn concurrent_inserts_at_one_place_combine_in_any_order() {
        let base = || Text::from_str(id(1, 9), "ac");
        let a = (Some(id(1, 9)), id(5, 1), "XX");
        let b = (Some(id(1, 9)), id(5, 2), "yy");
        let c = (Some(id(6, 1)), id(7, 3), "z");
        // `c` follows a character of `a`, so it never arrives before `a`.
        let orders = [[a, b, c], [b, a, c], [a, c, b]];
        let mut results = Vec::new();
        for order in orders {
            let mut t = base();
            for (after, first, s) in order {
                t.insert(after, first, s).unwrap();
            }
            results.push(t.content());
        }
        assert!(results.windows(2).all(|w| w[0] == w[1]), "{results:?}");
        assert_eq!(results[0], "ayyXXzc");
    }

    #[test]
    fn deletes_and_inserts_after_deleted_characters() {
        let mut t = Text::from_str(id(1, 1), "hello world");
        t.delete(CharSpan {
            start: id(6, 1),
            len: 6,
        });
        assert_eq!(t.content(), "hello");
        t.insert(Some(id(11, 1)), id(20, 2), "!").unwrap();
        assert_eq!(t.content(), "hello!");
        assert_eq!(
            t.spans(1, 3),
            vec![CharSpan {
                start: id(2, 1),
                len: 3
            }]
        );
        assert_eq!(t.id_at(5), Some(id(20, 2)));
    }

    #[test]
    fn an_insert_and_a_delete_are_taken_back_exactly() {
        let mut t = Text::from_str(id(1, 1), "hello world");
        let before = t.clone();
        t.insert(Some(id(5, 1)), id(20, 2), ", dear").unwrap();
        let changed = t.delete(CharSpan {
            start: id(7, 1),
            len: 5,
        });
        assert_eq!(t.content(), "hello, dear ");
        assert_eq!(
            t.delete(CharSpan {
                start: id(7, 1),
                len: 5
            }),
            vec![],
            "deleting again changes nothing"
        );
        for span in changed {
            t.undelete(span);
        }
        t.uninsert(id(20, 2), 6);
        assert_eq!(t, before);
        // Typing then taking the typing back leaves one run.
        t.insert(Some(id(11, 1)), id(12, 1), "!").unwrap();
        t.uninsert(id(12, 1), 1);
        assert_eq!(t, before);
    }

    #[test]
    fn unknown_anchor_is_refused() {
        let mut t = Text::default();
        assert_eq!(
            t.insert(Some(id(3, 3)), id(4, 4), "x"),
            Err(TextError::UnknownAnchor)
        );
    }
}
