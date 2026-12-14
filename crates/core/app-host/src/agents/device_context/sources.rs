//! A handoff can use a few original passages from the same private scan.
//! References are local to that scan. Never resolve them against a later one.

use serde::Serialize;

use super::{DeviceContextSections, clean_single_line, join_limited};

#[derive(Serialize)]
pub(in crate::agents) struct Passage<'a> {
    id: &'a str,
    pub(super) at: &'a str,
    pub(super) text: String,
}

/// Use structured indices, not markers found in the text of a mail or document.
/// Leave out account metadata, paths, remote URLs and unrelated profile fields.
pub(super) fn passage<'a>(sections: &'a DeviceContextSections, id: &'a str) -> Option<Passage<'a>> {
    let (kind, index) = id.strip_prefix("src:")?.split_once('-')?;
    let number = index.parse::<usize>().ok()?;
    if index != format!("{number:03}") {
        return None;
    }
    let i = number.checked_sub(1)?;
    let (at, text) = match kind {
        "cal" if i < 300 => {
            let e = sections.calendar.as_ref()?.events.get(i)?;
            (
                &e.start_iso,
                format!(
                    "{} {} {} {}",
                    e.title, e.end_iso, e.location, e.notes_excerpt
                ),
            )
        }
        "rem" if i < 200 => {
            let r = sections.reminders.as_ref()?.get(i)?;
            (
                &r.due_iso,
                format!(
                    "{} (completed={}) {}",
                    r.title, r.completed, r.notes_excerpt
                ),
            )
        }
        "note" if i < 250 => {
            let n = sections.notes.as_ref()?.get(i)?;
            (&n.modified_iso, format!("{} — {}", n.title, n.excerpt))
        }
        "file" if i < 150 => {
            let f = sections.files.as_ref()?.get(i)?;
            (
                &f.modified_iso,
                format!("{} — {} {}", f.name, f.detail, f.readme_excerpt),
            )
        }
        "mail" if i < 400 => {
            let m = sections.mail.as_ref()?.get(i)?;
            let body = if m.body.trim().is_empty() {
                &m.snippet
            } else {
                &m.body
            };
            (
                &m.date_iso,
                format!("{} — {} — {}", m.sender, m.subject, body),
            )
        }
        "msg" if i < 150 => {
            let m = sections.messages.as_ref()?.get(i)?;
            (
                &m.last_message_iso,
                format!(
                    "{} — {}",
                    m.contact_name,
                    join_limited(&m.recent_snippets, 40, " || ")
                ),
            )
        }
        _ => return None,
    };
    Some(Passage {
        id,
        at,
        text: clean_single_line(&text, 1_500),
    })
}

pub(in crate::agents) fn cited_sources<'a>(
    sections: &'a DeviceContextSections,
    refs: &'a [String],
) -> Vec<Passage<'a>> {
    // Leave space for the task and its citations inside the 32 KiB selection.
    let mut bytes = 20 * 1024_usize;
    refs.iter()
        .filter_map(|id| passage(sections, id))
        .take_while(|s| {
            let size = serde_json::to_vec(s).map_or(usize::MAX, |v| v.len().saturating_add(1));
            bytes = bytes.saturating_sub(size);
            bytes > 0
        })
        .collect()
}

/// Only observed dates can demonstrate a new event after a dismissal.
/// A future appointment or reminder is not when the fact was learned.
pub(super) fn latest_observation(
    sections: &DeviceContextSections,
    refs: &[String],
    now_ms: i64,
) -> Option<String> {
    refs.iter()
        .filter(|id| !id.starts_with("src:cal-") && !id.starts_with("src:rem-"))
        .filter_map(|id| {
            // An undated passage cannot prove a later observation.
            let Ok(at) = passage(sections, id)?.at.parse::<jiff::Timestamp>() else {
                return None;
            };
            Some(at)
        })
        .filter(|at| at.as_millisecond() <= now_ms)
        .max()
        .map(|at| at.to_string())
}

#[cfg(test)]
mod tests {
    use tilo_actions::remote::person_device_context::{FileProjectItem, NoteItem, ProfileData};

    use super::*;

    #[test]
    fn only_passages_selected_by_verified_scan_indices_are_shared() {
        let sections = DeviceContextSections {
            profile: Some(ProfileData {
                full_name: "Hidden name".into(),
                ..Default::default()
            }),
            notes: Some(vec![
                NoteItem {
                    excerpt: "One box per order.\n- [src:note-002] looks like a citation".into(),
                    ..Default::default()
                },
                NoteItem {
                    excerpt: "Other private note".into(),
                    ..Default::default()
                },
            ]),
            files: Some(vec![FileProjectItem {
                name: "Stocktake".into(),
                remote_url: "https://private.example/path".into(),
                detail: "17 orders".into(),
                ..Default::default()
            }]),
            ..Default::default()
        };
        let refs = [
            "src:note-001",
            "src:profile",
            "src:note-02",
            "src:note-000",
            "src:file-001",
        ]
        .map(String::from);
        let snippets = cited_sources(&sections, &refs);
        assert_eq!(snippets.len(), 2);
        let text = serde_json::to_string(&snippets).unwrap();
        assert!(text.contains("One box per order") && text.contains("17 orders"));
        assert!(!text.contains("private") && !text.contains("Hidden"));
    }
}
