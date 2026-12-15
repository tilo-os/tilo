//! A handoff can use a few original passages from the same private scan.
//! References are local to that scan. Never resolve them against a later one.

use std::collections::BTreeMap;

use serde::Serialize;

use super::{DeviceContextSections, clean_single_line, join_limited};

#[derive(Serialize)]
pub(in crate::agents) struct Passage<'a> {
    pub(super) id: &'a str,
    pub(super) at: &'a str,
    pub(super) text: String,
    /// A due time or the last message in an aggregated thread cannot date
    /// the quoted observation. Keep those passages available as background.
    #[serde(skip)]
    pub(super) observed_ms: Option<i64>,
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
                    e.title,
                    instant(&e.end_iso),
                    e.location,
                    e.notes_excerpt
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
    let dated = match kind {
        "cal" | "rem" => false,
        "msg" => sections.messages.as_ref()?.get(i)?.recent_snippets.len() == 1,
        _ => true,
    };
    Some(Passage {
        id,
        at,
        text: clean_single_line(&text, 1_500),
        observed_ms: if dated {
            tilo_failure::ignored!(
                "An undated source cannot prove a later change",
                at.parse::<jiff::Timestamp>().ok()
            )
            .map(jiff::Timestamp::as_millisecond)
        } else {
            None
        },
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
            observed_ms: None,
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

fn instant(value: &str) -> String {
    value
        .parse::<jiff::Timestamp>()
        .map_or_else(|_| value.to_owned(), |at| at.to_string())
}

/// Only compare text actually offered to the worker. Keep each date with its
/// passage so a fresh timestamp on an unchanged sibling cannot reopen work.
pub(super) fn observed_passages(
    sections: &DeviceContextSections,
    refs: &[String],
) -> BTreeMap<String, Option<i64>> {
    let mut parts = BTreeMap::<String, Option<i64>>::new();
    let Ok(passages) = cited_sources(sections, refs) else {
        // Publishing the selection checks this same bound and returns the error.
        return parts;
    };
    for p in passages {
        let Some((kind, _)) = p.id.split_once('-') else {
            continue;
        };
        let mut hash = blake3::Hasher::new();
        hash.update(kind.as_bytes());
        hash.update(&[0]);
        if matches!(kind, "src:cal" | "src:rem") {
            // An appointment or due time is part of the material, not a receipt.
            hash.update(instant(p.at).as_bytes());
            hash.update(&[0]);
        }
        let observed = p.observed_ms;
        hash.update(p.text.as_bytes());
        let fingerprint = hash.finalize().to_hex().to_string();
        parts
            .entry(fingerprint)
            .and_modify(|at| *at = (*at).max(observed))
            .or_insert(observed);
    }
    parts
}

pub(super) fn latest_observation(
    passages: &BTreeMap<String, Option<i64>>,
    now_ms: i64,
) -> Option<String> {
    let at = passages
        .values()
        .flatten()
        .copied()
        .filter(|at| *at <= now_ms)
        .max()?;
    jiff::Timestamp::from_millisecond(at)
        .ok()
        .map(|at| at.to_string())
}

#[cfg(test)]
mod tests {
    use tilo_actions::remote::person_device_context::{FileProjectItem, NoteItem, ProfileData};

    use super::*;

    #[test]
    fn revision_tracks_only_the_cited_facts_not_their_positions_or_fetch_times() {
        let note = |text: &str, at: &str| NoteItem {
            excerpt: text.into(),
            modified_iso: at.into(),
            ..NoteItem::default()
        };
        let before = note(
            "Zone   J. Deliver at the north gate.",
            "2026-10-12T11:05:00Z",
        );
        let same = note("Zone J. Deliver at the north gate.", "2026-10-12T12:10:00Z");
        let sibling = note("A separate request.", "2026-10-12T12:10:00Z");
        let unrelated = note("No connection to these facts.", "2026-10-12T13:00:00Z");
        let changed = note("Zone J. Deliver at the south gate.", "2026-10-12T12:10:00Z");
        let digest = |notes: Vec<NoteItem>, ids: &[usize]| {
            let sections = DeviceContextSections {
                notes: Some(notes),
                ..Default::default()
            };
            let refs: Vec<_> = ids.iter().map(|i| format!("src:note-{i:03}")).collect();
            observed_passages(&sections, &refs)
                .into_keys()
                .collect::<Vec<_>>()
        };
        let initial = digest(vec![before, sibling.clone()], &[1, 2]);
        assert_eq!(initial.len(), 2);
        assert_eq!(
            initial,
            digest(vec![unrelated, sibling.clone(), same], &[2, 3, 2])
        );
        assert_ne!(initial, digest(vec![sibling, changed], &[1, 2]));
    }

    #[test]
    fn equivalent_calendar_offsets_do_not_change_an_appointment() {
        use tilo_actions::remote::person_device_context::{CalendarData, CalendarEventItem};
        let event = |start: &str, end: &str| {
            let sections = DeviceContextSections {
                calendar: Some(CalendarData {
                    events: vec![CalendarEventItem {
                        title: "Route inspection".into(),
                        start_iso: start.into(),
                        end_iso: end.into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            };
            observed_passages(&sections, &["src:cal-001".into()])
        };
        let original = event("2026-07-09T11:00:00Z", "2026-07-09T12:00:00Z");
        assert_eq!(original.len(), 1);
        assert_eq!(original.values().next(), Some(&None));
        assert_eq!(
            original,
            event("2026-07-09T13:00:00+02:00", "2026-07-09T14:00:00+02:00")
        );
        assert_ne!(
            original,
            event("2026-07-09T11:00:00Z", "2026-07-09T12:15:00Z")
        );
    }

    #[test]
    fn a_recent_chat_does_not_date_every_snippet_in_the_thread() {
        use tilo_actions::remote::person_device_context::MessageThreadItem;
        let mut sections = DeviceContextSections {
            messages: Some(vec![MessageThreadItem {
                last_message_iso: "2026-04-01T13:00:00Z".into(),
                recent_snippets: vec!["Original detail".into(), "An unrelated topic".into()],
                ..Default::default()
            }]),
            ..Default::default()
        };
        let shared = passage(&sections, "src:msg-001").unwrap();
        assert!(shared.text.contains("Original detail"));
        assert_eq!(shared.observed_ms, None);
        sections.messages.as_mut().unwrap()[0]
            .recent_snippets
            .remove(0);
        assert!(
            passage(&sections, "src:msg-001")
                .unwrap()
                .observed_ms
                .is_some()
        );
    }

    #[test]
    fn a_difference_outside_the_shared_excerpt_cannot_trigger_identical_work() {
        let text = "0123456789".repeat(120);
        let notes = (1..=30)
            .map(|i| NoteItem {
                title: format!("Guide {i}"),
                excerpt: text.clone(),
                ..Default::default()
            })
            .collect();
        let mut sections = DeviceContextSections {
            notes: Some(notes),
            ..Default::default()
        };
        let refs: Vec<_> = (1..=30).map(|i| format!("src:note-{i:03}")).collect();
        let original = observed_passages(&sections, &refs);
        assert_eq!(original.len(), 30);
        sections.notes.as_mut().unwrap().reverse();
        assert_eq!(observed_passages(&sections, &refs), original);
        sections.notes.as_mut().unwrap()[5]
            .excerpt
            .push_str("Unseen appendix");
        assert_eq!(observed_passages(&sections, &refs), original);
        "New starting point".clone_into(&mut sections.notes.as_mut().unwrap()[5].title);
        assert_ne!(observed_passages(&sections, &refs), original);
    }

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
