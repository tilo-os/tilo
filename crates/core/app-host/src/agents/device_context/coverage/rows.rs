//! Only the renderer knows the boundaries of untrusted, possibly multiline rows.
//! Keep offsets into its UTF-8 output, never parse headings or IDs back out.
use std::collections::{BTreeMap, HashSet};
use std::ops::{Deref, DerefMut, Range};

use super::Failure;

#[derive(Default)]
pub(in crate::agents::device_context) struct Block {
    text: String,
    rows: Vec<Row>,
}

struct Row {
    span: Range<usize>,
    kind: &'static str,
    index: usize,
    signal: bool,
    detail: Option<Range<usize>>,
}

impl Row {
    fn id(&self) -> String {
        if self.kind == "browsing" {
            return "src:browsing".into();
        }
        format!("src:{}-{:03}", self.kind, self.index.saturating_add(1))
    }

    fn size(&self) -> usize {
        self.span
            .len()
            .saturating_sub(self.detail.as_ref().map_or(0, ExactSizeIterator::len))
    }
}

impl From<String> for Block {
    fn from(text: String) -> Self {
        Self {
            text,
            rows: Vec::new(),
        }
    }
}

impl Deref for Block {
    type Target = String;
    fn deref(&self) -> &String {
        &self.text
    }
}

impl DerefMut for Block {
    fn deref_mut(&mut self) -> &mut String {
        &mut self.text
    }
}

pub(in crate::agents::device_context) struct Selection {
    pub text: String,
    pub omitted: HashSet<String>,
    pub partial: bool,
}

const NOTICE: &str = "\nPartial coverage. Some rows or optional details are omitted. Use only visible evidence. Gaps do not establish absence.\n";

impl Block {
    pub(in crate::agents::device_context) fn redundant(&mut self, text: &str) {
        let start = self.len();
        self.push_str(text);
        self.row(start, "", 0, false, Some(start..self.len()));
    }

    pub(in crate::agents::device_context) fn row(
        &mut self,
        start: usize,
        kind: &'static str,
        index: usize,
        signal: bool,
        detail: Option<Range<usize>>,
    ) {
        self.rows.push(Row {
            span: start..self.text.len(),
            kind,
            index,
            signal,
            detail,
        });
    }

    pub(in crate::agents::device_context) fn append(&mut self, part: &Self) {
        let shift =
            |r: &Range<usize>| self.len().saturating_add(r.start)..self.len().saturating_add(r.end);
        let rows = part
            .rows
            .iter()
            .map(|r| Row {
                span: shift(&r.span),
                detail: r.detail.as_ref().map(shift),
                ..*r
            })
            .collect::<Vec<_>>();
        self.rows.extend(rows);
        self.text.push_str(part);
    }

    pub(in crate::agents::device_context) fn ids(&self) -> impl Iterator<Item = String> + '_ {
        self.rows.iter().map(Row::id)
    }

    pub(in crate::agents::device_context) fn finish(self) -> String {
        self.text
    }

    pub(super) fn select(
        &self,
        limit: usize,
        required: &HashSet<&str>,
        cited: &HashSet<&str>,
    ) -> Result<Selection, Failure> {
        if self.len() <= limit {
            return Ok(Selection {
                text: self.text.clone(),
                omitted: HashSet::new(),
                partial: false,
            });
        }
        let fixed = self
            .rows
            .iter()
            .fold(self.len(), |n, r| n.saturating_sub(r.span.len()));
        let mut room = limit
            .checked_sub(fixed.saturating_add(NOTICE.len()))
            .ok_or(Failure::Capacity)?;
        let mut groups = BTreeMap::<_, Vec<_>>::new();
        let mut keep = HashSet::new();
        for r in &self.rows {
            if r.kind.is_empty() {
                continue;
            }
            if required.contains(r.id().as_str()) {
                room = room.checked_sub(r.size()).ok_or(Failure::Capacity)?;
                keep.insert(r.span.start);
            } else {
                groups.entry(r.kind).or_default().push(r);
            }
        }
        // Give each source a byte share, redistributing unused space. Within
        // each, prefer audited pointers, strong signals and both ends, then
        // interleave positions (bit reversal visits successively finer gaps).
        for group in groups.values_mut() {
            let last = group.last().map(|r| r.index);
            let first = group.first().map(|r| r.index);
            group.sort_by_key(|r| {
                (
                    !cited.contains(r.id().as_str()),
                    Some(r.index) != first && Some(r.index) != last,
                    !r.signal,
                    r.index.reverse_bits(),
                )
            });
        }
        while !groups.is_empty() {
            let share = room.checked_div(groups.len()).ok_or(Failure::Capacity)?;
            let before = room;
            groups.retain(|_, rows| {
                let mut left = share;
                rows.retain(|r| {
                    if r.size() > left {
                        return r.size() <= room;
                    }
                    keep.insert(r.span.start);
                    left = left.saturating_sub(r.size());
                    room = room.saturating_sub(r.size());
                    false
                });
                !rows.is_empty()
            });
            if before == room {
                // A remaining whole record can exceed its equal share.
                for row in groups.values().flatten() {
                    if let Some(left) = room.checked_sub(row.size()) {
                        room = left;
                        keep.insert(row.span.start);
                    }
                }
                break;
            }
        }
        self.render(&keep)
    }

    fn render(&self, keep: &HashSet<usize>) -> Result<Selection, Failure> {
        let mut text = NOTICE.to_owned();
        let mut start = 0;
        let mut omitted = HashSet::new();
        let mut visible = HashSet::new();
        for r in &self.rows {
            let skip = if keep.contains(&r.span.start) {
                visible.insert(r.id());
                let Some(detail) = &r.detail else { continue };
                detail
            } else {
                if !r.kind.is_empty() {
                    omitted.insert(r.id());
                }
                &r.span
            };
            text.push_str(self.get(start..skip.start).ok_or(Failure::Capacity)?);
            start = skip.end;
        }
        text.push_str(self.get(start..).ok_or(Failure::Capacity)?);
        if !omitted.is_empty() && visible.is_empty() {
            return Err(Failure::Capacity);
        }
        omitted.retain(|id| !visible.contains(id));
        Ok(Selection {
            text,
            omitted,
            partial: true,
        })
    }
}
