//! Tracking documents and live views shown or worked on during an agent turn.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tilo_lock::MutexRecover as _;

const MAX_TITLE_CHARS: usize = 120;
const MAX_LINE_CHARS: usize = 200;
const MAX_KEPT_PER_TURN: usize = 16;

/// One document shared live with the person during a turn.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedDocument {
    pub app: String,
    pub record: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// One thing produced or shown by a turn: either a live document or a generated view.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Item {
    Document(SharedDocument),
    View { title: String, source_bytes: usize },
}

/// Everything shown or worked on during a single turn, deduplicated in order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Worked {
    items: Vec<Item>,
}

impl Worked {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_document(&mut self, mut doc: SharedDocument) {
        doc.title = sanitize_title(&doc.title);
        if let Some(existing) = self.items.iter_mut().find_map(|item| match item {
            Item::Document(d) if d.app == doc.app && d.record == doc.record => Some(d),
            _ => None,
        }) {
            if !doc.title.is_empty() {
                existing.title = doc.title;
            }
            if doc.path.is_some() {
                existing.path = doc.path;
            }
            return;
        }
        if self.items.len() < MAX_KEPT_PER_TURN {
            self.items.push(Item::Document(doc));
        }
    }

    pub fn push_view(&mut self, title: &str, source_bytes: usize) {
        let title = sanitize_title(title);
        if self.items.len() < MAX_KEPT_PER_TURN {
            self.items.push(Item::View {
                title,
                source_bytes,
            });
        }
    }

    #[must_use]
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    #[must_use]
    pub fn documents(&self) -> Vec<SharedDocument> {
        self.items
            .iter()
            .filter_map(|i| match i {
                Item::Document(d) => Some(d.clone()),
                Item::View { .. } => None,
            })
            .collect()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// Per-conversation registry of documents recently shown across turns.
#[derive(Clone, Default)]
pub struct Turns {
    by_conversation: Arc<Mutex<HashMap<String, Vec<SharedDocument>>>>,
}

impl Turns {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(&self, conversation: &str, shown: &[SharedDocument]) {
        if shown.is_empty() {
            return;
        }
        let key = conversation.to_owned();
        self.by_conversation
            .lock_recover()
            .entry(key)
            .and_modify(|existing| *existing = merge_shared_lists(existing, shown))
            .or_insert_with(|| merge_shared_lists(&[], shown));
    }

    #[must_use]
    pub fn shown_in(&self, conversation: &str) -> Vec<SharedDocument> {
        self.by_conversation
            .lock_recover()
            .get(conversation)
            .cloned()
            .unwrap_or_default()
    }

    pub fn note_document(&self, conversation: &str, doc: SharedDocument) {
        self.record(conversation, &[doc]);
    }
}

/// Pinned record path (`<app>@record:<app>:<record>`) for an app document.
#[must_use]
pub fn document_path(app: &str, record: &str) -> String {
    format!("{app}@{}:{app}:{record}", super::RESOURCE_PROVIDER)
}

/// Collapse whitespace, remove control characters, and clip a single line.
#[must_use]
pub fn sanitize_line(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let normalized = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    tilo_actions::text::clip_chars_ellipsis(&normalized, MAX_LINE_CHARS)
}

/// Sanitize a document or card title into one bounded line.
#[must_use]
pub fn sanitize_title(raw: &str) -> String {
    let line = sanitize_line(raw);
    tilo_actions::text::clip_chars_ellipsis(&line, MAX_TITLE_CHARS)
}

/// Merge two shared-document lists without duplicating `(app, record)`, updating titles in place.
#[must_use]
pub fn merge_shared_lists(
    existing: &[SharedDocument],
    incoming: &[SharedDocument],
) -> Vec<SharedDocument> {
    let mut out = existing.to_vec();
    for doc in incoming {
        keep_shown(&mut out, doc.clone());
    }
    out
}

/// Append `doc` to `list`, or refresh its title/path if `(app, record)` is already present.
pub fn keep_shown(list: &mut Vec<SharedDocument>, mut doc: SharedDocument) {
    doc.title = sanitize_title(&doc.title);
    if let Some(found) = list
        .iter_mut()
        .find(|d| d.app == doc.app && d.record == doc.record)
    {
        if !doc.title.is_empty() {
            found.title = doc.title;
        }
        if doc.path.is_some() {
            found.path = doc.path;
        }
        return;
    }
    if list.len() >= MAX_KEPT_PER_TURN {
        list.remove(0);
    }
    list.push(doc);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(app: &str, record: &str, title: &str) -> SharedDocument {
        SharedDocument {
            app: app.into(),
            record: record.into(),
            title: title.into(),
            path: None,
        }
    }

    #[test]
    fn worked_deduplicates_documents_and_sanitizes_titles() {
        let mut w = Worked::new();
        w.push_document(doc("so.tilo.notes", "n1", "  Roadmap\n\tQ4  "));
        w.push_document(doc("so.tilo.notes", "n1", "Roadmap Q4 Final"));
        w.push_view("Summary", 420);
        assert_eq!(w.documents().len(), 1);
        assert_eq!(w.documents()[0].title, "Roadmap Q4 Final");
        assert_eq!(w.items().len(), 2);

        let turns = Turns::new();
        turns.record("conv-1", &w.documents());
        turns.record("conv-1", &[doc("so.tilo.sheets", "s1", "Budget")]);
        let shown = turns.shown_in("conv-1");
        assert_eq!(shown.len(), 2);
        assert_eq!(shown[1].record, "s1");
    }
}
