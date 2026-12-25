//! Apply the signed input boundary once, before the ordinary profile pipeline.
//! Preserve positions: a withheld row must never shift another row's citation.
use std::collections::BTreeSet;

use super::super::{
    DistillOutput, DistilledFact, MAX_FACT, MAX_FACTS_PER_DISTILL, clean_single_line, sources,
};
use tilo_actions::remote::person_device_context::{
    AnalysisHold::{self, Incomplete},
    AppUsageItem, AppsData, CalendarData, CalendarEventItem, DeviceContextSections,
    FileProjectItem, MAX_SUMMARY_BYTES, NoteItem, NoteOrigin, ProfileData, ReminderItem,
};
use tilo_person_services::person_device_context::{
    analysis::supported_relations, open_loops::scan_src_tokens,
};

pub(super) fn coverage(s: &DeviceContextSections) -> String {
    let calls = s
        .messages
        .iter()
        .flatten()
        .map(|m| u64::from(m.message_count_30d))
        .sum::<u64>();
    format!(
        "\nInventory only. {} messages across {} threads in the recorded 30 days, {} mail records, {} domains, {} AI chats. Speakers unassigned.\n",
        calls,
        s.messages.as_ref().map_or(0, Vec::len),
        s.mail.as_ref().map_or(0, Vec::len),
        s.browsing.as_ref().map_or(0, |b| b.top_domains.len()),
        s.ai_chats.as_ref().map_or(0, Vec::len)
    )
}

// An enabled source does not make every field suitable for a private
// profile. Omit a whole excerpt on attribution or disclosure concerns.
// Never edit out a qualifier or truncate a conflicting statement.
fn shareable(text: &str) -> bool {
    if text.trim().is_empty()
        || text.contains(['@', '/', '\\', '<', '>', '\u{200b}', '\u{feff}'])
        || text.chars().any(|c| (c.is_control() && !matches!(c,'\n'|'\t'))
            || matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
    {
        return false;
    }
    let lower = text.to_lowercase();
    ![
        "src:",
        "passcode",
        "password",
        "passphrase",
        "passwort",
        "secret",
        "token",
        "credential",
        "recovery",
        "backup code",
        "verification code",
        "private key",
        "api_key",
        "api-key",
        "api key",
        "pin:",
        "pin code",
        "otp",
        "one-time",
        "bearer ",
        "authorization:",
        "ghp_",
        "sk-",
        "code:",
        "forwarded",
        "forwarding",
        "quoted",
        "wrote:",
        "said:",
        "from:",
        "schrieb:",
        "weitergeleitet",
        "copied from",
    ]
    .iter()
    .any(|tag| lower.contains(tag))
}

fn field(text: &str) -> String {
    if shareable(text) {
        text.to_owned()
    } else {
        String::new()
    }
}

fn approved_note(note: &NoteItem, observed: i64) -> NoteItem {
    // The historical Notes bucket also holds transcripts, screenshots and
    // other imports. Only a direct collector marks a row. Never guess based
    // on a folder, a title or a plausible-looking first-person statement.
    if note.origin != Some(NoteOrigin::AppleNotes)
        || !note
            .modified_iso
            .parse::<jiff::Timestamp>()
            .is_ok_and(|at| (1..=observed).contains(&at.as_millisecond()))
        || !shareable(&note.title)
        || !shareable(&note.excerpt)
        || note.excerpt.len() > 8192
        || note.excerpt.chars().count() > 1_500
        || note.excerpt.contains(['"', '“', '”', '«', '»'])
    {
        return NoteItem::default();
    }
    NoteItem {
        origin: note.origin,
        title: note.title.clone(),
        modified_iso: field(&note.modified_iso),
        excerpt: note.excerpt.clone(),
        ..Default::default()
    }
}

fn approved_profile(p: &ProfileData) -> ProfileData {
    ProfileData {
        full_name: field(&p.full_name),
        nickname: field(&p.nickname),
        job_title: field(&p.job_title),
        organization: field(&p.organization),
        timezone: if jiff::tz::TimeZone::get(&p.timezone).is_ok() {
            p.timezone.clone()
        } else {
            String::new()
        },
        locale: field(&p.locale),
        languages: p
            .languages
            .iter()
            .filter(|l| shareable(l))
            .cloned()
            .collect(),
        ..Default::default()
    }
}

pub(super) fn approved(
    s: &DeviceContextSections,
    observed: i64,
) -> Result<DeviceContextSections, AnalysisHold> {
    let sections = DeviceContextSections {
        profile: s.profile.as_ref().map(approved_profile),
        files: s.files.as_ref().map(|items| {
            items
                .iter()
                .take(150)
                .map(|f| FileProjectItem {
                    name: field(&f.name),
                    stack: f
                        .stack
                        .iter()
                        .filter(|tool| shareable(tool))
                        .cloned()
                        .collect(),
                    modified_iso: field(&f.modified_iso),
                    ..Default::default()
                })
                .collect()
        }),
        notes: s.notes.as_ref().map(|items| {
            items
                .iter()
                .take(250)
                .map(|n| approved_note(n, observed))
                .collect()
        }),
        calendar: s.calendar.as_ref().map(|c| CalendarData {
            events: c
                .events
                .iter()
                .take(300)
                .map(|e| CalendarEventItem {
                    title: field(&e.title),
                    start_iso: field(&e.start_iso),
                    recurring: e.recurring,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }),
        reminders: s.reminders.as_ref().map(|items| {
            items
                .iter()
                .take(200)
                .map(|r| {
                    if r.completed {
                        ReminderItem::default()
                    } else {
                        ReminderItem {
                            title: field(&r.title),
                            due_iso: field(&r.due_iso),
                            ..Default::default()
                        }
                    }
                })
                .collect()
        }),
        apps: s.apps.as_ref().map(|a| AppsData {
            apps: a
                .apps
                .iter()
                .filter(|x| x.minutes_30d > 0)
                .take(120)
                .map(|app| AppUsageItem {
                    name: field(&app.name),
                    minutes_30d: app.minutes_30d,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }),
        ..Default::default()
    };
    check_coverage(&sections)?;
    Ok(sections)
}

fn check_coverage(sections: &DeviceContextSections) -> Result<(), AnalysisHold> {
    let note = sections.notes.iter().flatten().any(|n| {
        sources::usable_statement(&n.excerpt)
            && !n
                .modified_iso
                .parse::<jiff::Timestamp>()
                .is_ok_and(|at| at.as_millisecond() > tilo_clock::unix_now_ms_i64())
    });
    let repeated = sections
        .calendar
        .iter()
        .flat_map(|c| &c.events)
        .any(|e| e.recurring && !e.title.trim().is_empty());
    let usage = sections
        .apps
        .iter()
        .flat_map(|a| &a.apps)
        .any(|a| a.minutes_30d > 0 && !a.name.trim().is_empty());
    if !note && !repeated && !usage && supported_relations(sections).is_empty() {
        return Err(Incomplete);
    }
    Ok(())
}

// A reviewer may describe the same routine in different words. Resolve
// both selections against the typed fields and derive the count locally.
fn activity(sections: &DeviceContextSections, source: &str, value: &str) -> Option<String> {
    if value.trim().is_empty() {
        return None;
    }
    if source == "[src:apps]" {
        let mut apps = sections
            .apps
            .as_ref()?
            .apps
            .iter()
            .filter(|a| a.name == value);
        let app = apps.next()?;
        if app.minutes_30d == 0 || apps.next().is_some() {
            return None;
        }
        return Some(format!(
            "You used {value} for {} minutes in the recorded 30 days.",
            app.minutes_30d
        ));
    }
    let id = source.strip_prefix('[')?.strip_suffix(']')?;
    let ("cal", i) = sources::slot(id)? else {
        return None;
    };
    let events = &sections.calendar.as_ref()?.events;
    let event = events.get(i)?;
    if !event.recurring || event.title != value {
        return None;
    }
    let count = events
        .iter()
        .filter(|e| e.recurring && e.title == value)
        .count();
    Some(format!(
        "Your calendar lists “{value}” as recurring ({count} entries in this scan)."
    ))
}

// Preserve the review's ordering and references, including multiple
// properties of the same project. Never publish an unverified narrative or
// turn a reference alone into proof of arbitrary free-form text.
pub(super) fn ground(
    sections: &DeviceContextSections,
    draft: &DistillOutput,
    review: &mut DistillOutput,
) -> Result<(), AnalysisHold> {
    let disputed = |id: &str| {
        draft
            .source_conflicts
            .iter()
            .chain(&review.source_conflicts)
            .any(|conflict| {
                [&conflict.source_ref_a, &conflict.source_ref_b]
                    .into_iter()
                    .any(|reference| scan_src_tokens(reference).iter().any(|r| r == id))
            })
    };
    let mut selected = Vec::new();
    let mut edges = Vec::new();
    for (text, edge) in supported_relations(sections) {
        let id = edge.source_refs.first().ok_or(Incomplete)?;
        if disputed(id) {
            continue;
        }
        // A critique may correct the plan or supply a finding it missed.
        // Match a typed edge or a sourced fact against the source itself.
        let typed = review.relations.iter().any(|r| {
            r.subject == edge.subject
                && r.predicate == edge.predicate
                && r.object_entity == edge.object_entity
                && r.object_literal.is_empty()
                && r.source_refs == edge.source_refs
        });
        let explicit = review.facts.iter().any(|f| {
            scan_src_tokens(&f.source) == edge.source_refs
                && f.text
                    .trim()
                    .trim_end_matches('.')
                    .eq_ignore_ascii_case(text.trim_end_matches('.'))
        });
        if typed || explicit {
            let source = format!("[{id}]");
            selected.push((
                if edge.predicate == "works_at" {
                    "Your work"
                } else {
                    "Projects and tools"
                },
                DistilledFact {
                    text,
                    source,
                    ..Default::default()
                },
            ));
            edges.push(edge);
        }
    }
    for mut fact in std::mem::take(&mut review.facts) {
        let refs = scan_src_tokens(&fact.source);
        let [id] = refs.as_slice() else { continue };
        if disputed(id) {
            continue;
        }
        fact.source = format!("[{id}]");
        if let Some(text) = activity(sections, &fact.source, &fact.value) {
            selected.push(("Routines", DistilledFact { text, ..fact }));
        } else {
            // Resolve grouped facts one whole statement at a time, just
            // as on an ordinary upload. Reuse the signed citation only.
            let mut sentences = sources::statements(&fact.text).peekable();
            let mut grouped = false;
            while let Some(sentence) = sentences.next() {
                grouped |= sentences.peek().is_some();
                let mut claim = DistilledFact {
                    text: sentence.to_owned(),
                    source: fact.source.clone(),
                    value: if grouped {
                        String::new()
                    } else {
                        fact.value.clone()
                    },
                };
                if let Some(text) = sources::reviewed_note(sections, id, &claim) {
                    claim.text = text;
                    selected.push(("Apple Notes excerpts (author unknown)", claim));
                }
            }
        }
    }
    // The narrative may omit a citation or be entirely absent. It can
    // order independently grounded facts but cannot authorize any of them.
    selected.sort_by_key(|(_, f)| review.life_summary.find(&f.source).unwrap_or(usize::MAX));
    if selected.is_empty() {
        return Err(Incomplete);
    }
    review.relations = edges;
    publish(selected, review)
}

fn publish(
    selected: Vec<(&str, DistilledFact)>,
    review: &mut DistillOutput,
) -> Result<(), AnalysisHold> {
    let mut sections: Vec<(&str, Vec<String>)> = Vec::new();
    let mut seen = BTreeSet::new();
    for (heading, fact) in selected {
        if !seen.insert(fact.text.to_lowercase()) {
            continue;
        }
        if seen.len() > MAX_FACTS_PER_DISTILL
            || fact.text.contains("src:")
            || clean_single_line(&fact.text, MAX_FACT) != fact.text
            || fact.text.chars().any(char::is_control)
        {
            return Err(Incomplete);
        }
        let item = format!("- {} {}", fact.text, fact.source);
        if let Some((_, items)) = sections.iter_mut().find(|(h, _)| *h == heading) {
            items.push(item);
        } else {
            sections.push((heading, vec![item]));
        }
        review.facts.push(fact);
    }
    let brief = sections
        .into_iter()
        .map(|(heading, items)| format!("## {heading}\n{}", items.join("\n")))
        .collect::<Vec<_>>()
        .join("\n\n");
    if brief.len() > MAX_SUMMARY_BYTES {
        return Err(Incomplete);
    }
    review.life_summary = brief;
    Ok(())
}
