//! Apply the signed input boundary once, before the ordinary profile pipeline.
//! Preserve positions: a withheld row must never shift another row's citation.
use std::collections::BTreeSet;

use super::{
    DistillOutput, DistilledFact, MAX_FACT, MAX_FACTS_PER_DISTILL, clean_single_line, sources,
};
use tilo_actions::remote::person_device_context::{
    AnalysisHold::{self, Incomplete},
    AppUsageItem, AppsData, CalendarData, CalendarEventItem, DeviceContextSections,
    FileProjectItem, MAX_PROFILE_NOTES, MAX_SUMMARY_BYTES, NoteItem, NoteOrigin, ProfileData,
    ReminderItem, shareable_profile_field as shareable,
};
use tilo_person_services::person_device_context::{
    PendingDeviceDistillation, analysis::supported_relations, open_loops::scan_src_tokens,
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

fn field(text: &str) -> String {
    if shareable(text) {
        text.to_owned()
    } else {
        String::new()
    }
}

fn approved_note(note: &NoteItem, observed: i64) -> NoteItem {
    // The enabled Notes collection includes imports. Preserve the signed
    // position and actual origin. Neither establishes who wrote a passage.
    if !note.documentary_excerpt(observed) {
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
    let sections = profile_evidence(s, observed);
    check_coverage(&sections)?;
    Ok(sections)
}

// A fresh scan may have very little to say. Only a paid saved-version
// repair needs a minimum amount of evidence before dispatch.
pub(super) fn profile_evidence(s: &DeviceContextSections, observed: i64) -> DeviceContextSections {
    DeviceContextSections {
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
                .take(MAX_PROFILE_NOTES)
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
                .usage()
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
    }
}

fn check_coverage(sections: &DeviceContextSections) -> Result<(), AnalysisHold> {
    // Keep documentary context in the prompt. Only a row eligible for
    // reviewed_note can justify offering a paid review on its own.
    let now = tilo_clock::unix_now_ms_i64();
    let note = sections
        .note_slots()
        .any(|(_, n)| n.profile_excerpt(now) && sources::usable_statement(&n.excerpt));
    let repeated = sections
        .calendar
        .iter()
        .flat_map(|c| &c.events)
        .any(|e| e.recurring && !e.title.trim().is_empty());
    let usage = sections.apps.iter().any(|a| a.usage().next().is_some());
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
    ground_profile(sections, None, Some(draft), review)?;
    if review.facts.is_empty() {
        return Err(Incomplete);
    }
    Ok(())
}

pub(super) fn ground_profile(
    sections: &DeviceContextSections,
    upload: Option<&PendingDeviceDistillation>,
    draft: Option<&DistillOutput>,
    review: &mut DistillOutput,
) -> Result<(), AnalysisHold> {
    let disputed = |id: &str| {
        draft
            .into_iter()
            .flat_map(|d| &d.source_conflicts)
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
                    ..Default::default()
                };
                if let Some(("note", index)) = sources::slot(id)
                    && let Some(note) = sections.notes.as_ref().and_then(|rows| rows.get(index))
                    // An ordinary upload can inform the analysis, but has no
                    // explicit saved-copy grant to retain imported quotations.
                    && (upload.is_none() || note.origin.is_some())
                    && let Some(text) = sources::reviewed_note(sections, id, &claim)
                {
                    claim.text = text;
                    selected.push((NoteOrigin::attribution(note.origin), claim));
                } else if let Some(upload) = upload
                    && id.starts_with("src:file-")
                    && shareable(sentence)
                    && let Some(text) =
                        sources::observations(&upload.device_id, &upload.sections, &claim)
                            .and_then(|mut items| items.pop()?.text)
                {
                    // Only the ordinary review sees file bodies. Keep the
                    // same dated, editable properties as a later quick pass.
                    claim.text = text;
                    selected.push(("File excerpts (author unknown)", claim));
                }
            }
        }
    }
    // The narrative may omit a citation or be entirely absent. It can
    // order independently grounded facts but cannot authorize any of them.
    selected.sort_by_key(|(_, f)| review.life_summary.find(&f.source).unwrap_or(usize::MAX));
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
