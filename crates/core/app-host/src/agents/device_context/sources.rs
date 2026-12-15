//! A handoff can use a few original passages from the same private scan.
//! References are local to that scan. Never resolve them against a later one.

use serde::Serialize;

use super::{DeviceContextSections, clean_single_line, join_limited};

#[derive(Serialize)]
pub(in crate::agents) struct Passage<'a> {
    pub(super) id: &'a str,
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

const PASSAGE_BYTES: usize = 20 * 1024;

/// Keep every eligible passage with its original ID and date. Short sources
/// give their spare space to longer ones. A late correction can be the last
/// source in the list, so never drop the tail to make the prefix fit.
pub(in crate::agents) fn cited_sources<'a>(
    sections: &'a DeviceContextSections,
    refs: &'a [String],
) -> Result<Vec<Passage<'a>>, &'static str> {
    const TOO_MANY: &str = "The cited sources do not fit in one private draft.";
    let mut out: Vec<_> = refs.iter().filter_map(|id| passage(sections, id)).collect();
    let mut lengths = Vec::with_capacity(out.len());
    // Account for JSON delimiters, separators, quotes and escaped metadata.
    let mut bytes = PASSAGE_BYTES.saturating_sub(2);
    for (index, row) in out.iter().enumerate() {
        let empty = Passage {
            id: row.id,
            at: row.at,
            text: String::new(),
        };
        let space = serde_json::to_vec(&empty)
            .map_err(|_| TOO_MANY)?
            .len()
            // Reserve a full RFC 3339 time even for an undated passage so
            // a later fetch cannot move the cut in another source.
            .saturating_add(36_usize.saturating_sub(row.at.len()))
            .saturating_add(usize::from(index > 0));
        bytes = bytes.checked_sub(space).ok_or(TOO_MANY)?;
        lengths.push((
            serde_json::to_vec(&row.text)
                .map_err(|_| TOO_MANY)?
                .len()
                .saturating_sub(2),
            index,
        ));
    }
    lengths.sort_unstable();
    let mut left = out.len();
    let mut limit = usize::MAX;
    for (size, index) in lengths {
        let share = limit.min(bytes.checked_div(left).ok_or(TOO_MANY)?);
        left = left.saturating_sub(1);
        let row = out.get_mut(index).ok_or(TOO_MANY)?;
        if size > share {
            // Give every remaining long passage the same allowance. Assigning
            // the spare bytes by position would make a reorder look like an edit.
            limit = share;
            // clean_single_line has already replaced controls. Leave whole
            // UTF-8 characters and measure any escaping in the encoded text.
            if share < 32 {
                return Err(TOO_MANY);
            }
            let mut available = share.saturating_sub('…'.len_utf8());
            row.text = row
                .text
                .chars()
                .take_while(|c| {
                    let width = c
                        .len_utf8()
                        .saturating_add(usize::from(matches!(c, '"' | '\\')));
                    let Some(next) = available.checked_sub(width) else {
                        return false;
                    };
                    available = next;
                    true
                })
                .collect();
            row.text.push('…');
        }
        bytes = bytes.saturating_sub(size.min(share));
    }
    if serde_json::to_vec(&out).map_err(|_| TOO_MANY)?.len() > PASSAGE_BYTES {
        return Err(TOO_MANY);
    }
    Ok(out)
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
    fn the_final_correction_keeps_its_passage_even_after_long_escaped_text() {
        let mut notes = vec![
            NoteItem {
                excerpt: "Søren \"文書\" \\ ".repeat(180),
                ..NoteItem::default()
            };
            26
        ];
        notes.push(NoteItem {
            excerpt: "Use the side gate.".into(),
            ..NoteItem::default()
        });
        let refs: Vec<_> = (1..=notes.len())
            .map(|i| format!("src:note-{i:03}"))
            .collect();
        let sections = DeviceContextSections {
            notes: Some(notes),
            ..DeviceContextSections::default()
        };
        let result = cited_sources(&sections, &refs).unwrap();
        assert!(serde_json::to_vec(&result).unwrap().len() <= PASSAGE_BYTES);
        assert_eq!(result.len(), refs.len());
        for (row, id) in result.iter().zip(&refs) {
            assert_eq!(row.id, id);
            assert!(!row.text.is_empty());
        }
        assert!(result.last().unwrap().text.contains("Use the side gate."));
        let crowded = DeviceContextSections {
            notes: Some(vec![
                NoteItem {
                    modified_iso: "x".repeat(180),
                    ..NoteItem::default()
                };
                250
            ]),
            ..DeviceContextSections::default()
        };
        let too_many: Vec<_> = (1..=250).map(|i| format!("src:note-{i:03}")).collect();
        assert!(cited_sources(&crowded, &too_many).is_err());
    }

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
        let snippets = cited_sources(&sections, &refs).unwrap();
        assert_eq!(snippets.len(), 2);
        let text = serde_json::to_string(&snippets).unwrap();
        assert!(text.contains("One box per order") && text.contains("17 orders"));
        assert!(!text.contains("private") && !text.contains("Hidden"));
    }
}
