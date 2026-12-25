//! A handoff can use a few original passages from the same private scan.
//! References are local to that scan. Never resolve them against a later one.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use tilo_actions::remote::person_device_context::NoteOrigin;
use tilo_person_services::person_device_context::open_loops::scan_src_tokens;
use tilo_person_services::person_learned::ObservedFact;
use tilo_workspace_agent::learned::{MAX_FACT, Observation};

use super::{DeviceContextSections, DistilledFact, clean_single_line, join_limited, truth_audit};

pub(in crate::agents) type Passage<'a> = Selected<&'a str>;

#[derive(Deserialize, Serialize)]
pub(in crate::agents) struct Selected<T> {
    pub(super) id: T,
    pub(super) at: T,
    pub(super) text: String,
    /// A due time or the last message in an aggregated thread cannot date
    /// the quoted observation. Keep those passages available as background.
    #[serde(skip)]
    pub(super) observed_ms: Option<i64>,
}

pub(super) fn slot(id: &str) -> Option<(&str, usize)> {
    let (kind, index) = id.strip_prefix("src:")?.split_once('-')?;
    let number = index.parse::<usize>().ok()?;
    let max = match kind {
        "cal" => 300,
        "rem" => 200,
        "note" => 250,
        "file" | "msg" => 150,
        "mail" => 400,
        _ => return None,
    };
    if index != format!("{number:03}") || number > max {
        return None;
    }
    Some((kind, number.checked_sub(1)?))
}

/// Use structured indices, not markers found in the text of a mail or document.
/// Leave out account metadata, paths, remote URLs and unrelated profile fields.
pub(super) fn passage<'a>(sections: &'a DeviceContextSections, id: &'a str) -> Option<Passage<'a>> {
    let (kind, i) = slot(id)?;
    let (at, text) = match kind {
        "cal" => {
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
        "rem" => {
            let r = sections.reminders.as_ref()?.get(i)?;
            (
                &r.due_iso,
                format!(
                    "{} (completed={}) {}",
                    r.title, r.completed, r.notes_excerpt
                ),
            )
        }
        "note" => {
            let n = sections.notes.as_ref()?.get(i)?;
            (&n.modified_iso, format!("{} — {}", n.title, n.excerpt))
        }
        "file" => {
            let f = sections.files.as_ref()?.get(i)?;
            (
                &f.modified_iso,
                format!("{} — {} {}", f.name, f.detail, f.readme_excerpt),
            )
        }
        "mail" => {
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
        "msg" => {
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

/// A scan's numbered citation can move or be reused. Match the document
/// by its name within its folder, as the device merger does. Two documents
/// with the same name cannot establish which one changed.
fn document<'a>(
    sections: &'a DeviceContextSections,
    kind: &str,
    index: usize,
) -> Option<(&'a str, &'a str)> {
    fn unique<'a>(
        names: impl Iterator<Item = (&'a str, &'a str)> + Clone,
        index: usize,
    ) -> Option<(&'a str, &'a str)> {
        let name = names.clone().nth(index)?;
        (!name.1.trim().is_empty() && names.filter(|n| *n == name).take(2).count() == 1)
            .then_some(name)
    }
    match kind {
        "note" => unique(
            sections
                .notes
                .as_ref()?
                .iter()
                .map(|n| (n.folder.as_str(), n.title.as_str())),
            index,
        ),
        "file" => unique(
            sections
                .files
                .as_ref()?
                .iter()
                .map(|f| (f.folder.as_str(), f.name.as_str())),
            index,
        ),
        _ => None,
    }
}

pub(super) use tilo_workspace_agent::learned::statements;

/// A dated qualification belongs in the property key. A complete field
/// value can have spaces, but a review cannot silently absorb a period of
/// validity into that value. Keep the existing single-token identifiers
/// (which can themselves look like dates) intact.
fn field_value(value: &str) -> bool {
    !value.is_empty()
        && (!value.contains(char::is_whitespace) || !super::timing::time_qualified(value))
}

/// Keep qualifiers either side of the value. With no hint, a literal
/// assignment still supplies the whole value up to the sentence boundary.
fn property<'a>(text: &'a str, hint: &str) -> Option<(&'a str, &'a str)> {
    let statement = text.trim_end_matches('.');
    if let Some(value) = assignment(statement)
        .map(|(_, v)| v.trim())
        .filter(|v| !v.contains(char::is_whitespace) || hint.is_empty())
    {
        let left = statement.strip_suffix(value)?;
        return (field_value(value) && left.chars().any(char::is_alphanumeric))
            .then_some((left, ""));
    }
    let (left, right) = statement.split_once(hint)?;
    if hint.is_empty() || right.contains(hint) || !left.chars().any(char::is_alphanumeric) {
        return None;
    }
    Some((left, right))
}

pub(super) fn usable_statement(body: &str) -> bool {
    statements(body).any(|s| {
        s.len() <= MAX_FACT
            && s.chars().any(char::is_alphanumeric)
            && !s.ends_with('？')
            && truth_audit::completion_passage(body, s)
    })
}

fn assignment(text: &str) -> Option<(&str, &str)> {
    [": ", " = ", " is "]
        .iter()
        .find_map(|sep| text.split_once(sep))
}

pub(super) fn reviewed_note(
    sections: &DeviceContextSections,
    id: &str,
    fact: &DistilledFact,
) -> Option<String> {
    let ("note", i) = slot(id)? else { return None };
    let notes = sections.notes.as_ref()?;
    let note = notes.get(i)?;
    if note
        .modified_iso
        .parse::<jiff::Timestamp>()
        .is_ok_and(|at| at.as_millisecond() > tilo_clock::unix_now_ms_i64())
    {
        return None;
    }
    let plain = |s: &str| clean_single_line(s.trim_end_matches(['.', '!', '。', '！']), usize::MAX);
    let quote = plain(fact.text.trim());
    let sentence = statements(&note.excerpt).find(|s| plain(s).eq_ignore_ascii_case(&quote))?;
    if !usable_statement(sentence) || !truth_audit::completion_passage(&note.excerpt, sentence) {
        return None;
    }
    let text = clean_single_line(sentence, MAX_FACT);
    let value = fact.value.trim();
    if !value.is_empty() && !text.contains(value) {
        return None;
    }
    // A competing value or an explicit denial about the same subject
    // needs clarification. An unrelated sentence is not a correction.
    let key = assignment(&text)
        .map(|(prefix, _)| prefix)
        .or_else(|| property(&text, value).map(|(prefix, _)| prefix.trim_end()))
        .filter(|k| !k.is_empty());
    let subject = truth_audit::topic_tokens(&text);
    for other in notes.iter().flat_map(|n| statements(&n.excerpt)) {
        if plain(other).eq_ignore_ascii_case(&quote) {
            continue;
        }
        let same_subject =
            truth_audit::shares_entity_topic(&subject, &truth_audit::topic_tokens(other));
        if key.is_some_and(|k| {
            other
                .get(..k.len())
                .is_some_and(|p| p.eq_ignore_ascii_case(k))
                && other
                    .get(k.len()..)
                    .is_some_and(|tail| tail.starts_with([' ', ':', '=']))
        }) || (same_subject
            && (!truth_audit::completion_passage(other, other)
                || text
                    .split_whitespace()
                    .zip(other.split_whitespace())
                    .take_while(|(a, b)| a.eq_ignore_ascii_case(b))
                    .count()
                    >= 3))
        {
            return None;
        }
    }
    Some(text)
}

/// Only canonical citations resolved against a signed row reach memory.
pub(super) fn attribute_document(sections: &DeviceContextSections, source: &mut String) {
    if let [id] = scan_src_tokens(source).as_slice()
        && let Some(("note", index)) = slot(id)
        && let Some(note) = sections.notes.as_ref().and_then(|notes| notes.get(index))
    {
        let label = NoteOrigin::attribution(note.origin);
        *source = format!("{label} {source}");
    }
}

/// A model can select several statements in one entry or put each in a
/// separate entry. Resolve each against the original document. Never use a
/// scan-local citation as a permanent key or a reminder due time as evidence.
/// None leaves a general inference for the full review only.
pub(super) fn observations(
    device: &str,
    sections: &DeviceContextSections,
    fact: &DistilledFact,
) -> Option<Vec<ObservedFact>> {
    // A matching title and folder on a later unmarked import cannot
    // transfer the identity of a directly collected editable note.
    if let [id] = scan_src_tokens(&fact.source).as_slice()
        && let Some(("note", index)) = slot(id)
        && sections.notes.as_ref()?.get(index)?.origin != Some(NoteOrigin::AppleNotes)
    {
        return Some(Vec::new());
    }
    scoped_observations(device, sections, sections, fact)
}

/// Resolve the statement only in the approved evidence. A private folder
/// contributes to the ordinary durable document key, never to a prompt.
pub(super) fn scoped_observations(
    device: &str,
    sections: &DeviceContextSections,
    originals: &DeviceContextSections,
    fact: &DistilledFact,
) -> Option<Vec<ObservedFact>> {
    let refs = scan_src_tokens(&fact.source);
    if refs.iter().any(|id| id.starts_with("src:rem-")) {
        return Some(Vec::new());
    }
    let [id] = refs.as_slice() else { return None };
    let (kind, index) = slot(id)?;
    // Use the signed body, including text after the display excerpt.
    // The title and folder identify the document, never a statement in it.
    let body = match kind {
        "note" => {
            let note = sections.notes.as_ref()?.get(index)?;
            if !note.profile_excerpt(tilo_clock::unix_now_ms_i64()) {
                return Some(Vec::new());
            }
            // The approved review may keep a grounded quotation with its
            // attribution. An import has no editable document identity and
            // must never update a direct note with the same folder and title.
            if note.origin.is_none() {
                return None;
            }
            note.excerpt.clone()
        }
        "file" => {
            let f = sections.files.as_ref()?.get(index)?;
            format!("{} {}", f.detail, f.readme_excerpt)
        }
        _ => return None,
    };
    let quotes: Vec<_> = statements(&fact.text).collect();
    let hint = if quotes.len() == 1 {
        fact.value.trim()
    } else {
        ""
    };
    let mut selected = quotes
        .into_iter()
        .filter_map(|quote| property(quote, hint).map(|key| (quote, key)))
        .peekable();
    selected.peek()?;
    let Some(name) = document(originals, kind, index) else {
        return Some(Vec::new());
    };
    let Some(observed_ms) = passage(sections, id)?
        .observed_ms
        .filter(|at| *at <= tilo_clock::unix_now_ms_i64())
    else {
        return Some(Vec::new());
    };
    let body = clean_single_line(&body, body.len());
    let mut updates = Vec::new();
    for (quote, (left, right)) in selected {
        let same_statement = |line: &str| line.trim_end_matches('.') == quote.trim_end_matches('.');
        let Some(confirmed) = statements(&body).find(|line| same_statement(line)) else {
            continue;
        };
        if confirmed.len() > MAX_FACT || !truth_audit::completion_passage(&body, confirmed) {
            continue;
        }
        // Check the whole passage even if the answer picked just one of
        // two conflicting values. Neither wins by appearing first.
        let conflict = statements(&body).any(|line| {
            !same_statement(line)
                && line
                    .trim_end_matches('.')
                    .strip_prefix(left)
                    .and_then(|rest| rest.strip_suffix(right))
                    .is_some_and(field_value)
                && truth_audit::completion_passage(&body, line)
        });
        let property = serde_json::json!([device, kind, name, left.trim(), right.trim()]);
        let key = blake3::hash(property.to_string().as_bytes())
            .to_hex()
            .to_string();
        updates.push(ObservedFact {
            source: format!("[{id}]"),
            observation: Observation { key, observed_ms },
            text: (!conflict).then(|| confirmed.to_owned()),
        });
    }
    Some(updates)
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

impl<T: AsRef<str>> Selected<T> {
    fn kind(&self) -> &str {
        let id = self.id.as_ref();
        id.split_once('-').map_or(id, |(kind, _)| kind)
    }

    fn fingerprint(&self) -> String {
        let mut hash = blake3::Hasher::new();
        hash.update(self.kind().as_bytes());
        hash.update(&[0]);
        if matches!(self.kind(), "src:cal" | "src:rem") {
            // An appointment or due time is part of the material, not a receipt.
            hash.update(instant(self.at.as_ref()).as_bytes());
            hash.update(&[0]);
        }
        hash.update(self.text.as_bytes());
        hash.finalize().to_hex().to_string()
    }
}

/// The authenticated Tasks read supplies exactly what the earlier worker saw.
/// Older selections could list more references than they had room to quote.
#[derive(Deserialize)]
pub(super) struct AcceptedPassages {
    references: Vec<String>,
    sources: Vec<Selected<String>>,
}

impl AcceptedPassages {
    pub(super) fn from_snapshot(snapshot: &str) -> Option<Self> {
        let saved: Self = serde_json::from_str(snapshot).ok()?;
        let mut seen = BTreeSet::new();
        if saved.sources.is_empty()
            || serde_json::to_vec(&saved.sources).ok()?.len() > PASSAGE_BYTES
            || saved.sources.iter().any(|s| {
                slot(&s.id).is_none()
                    || !saved.references.contains(&s.id)
                    || !seen.insert(&s.id)
                    || s.text.trim().is_empty()
                    || s.text.strip_suffix('…').unwrap_or(&s.text).len() > 1_500
            })
        {
            return None;
        }
        Some(saved)
    }

    pub(super) fn fingerprints(&self) -> Vec<String> {
        self.sources
            .iter()
            .map(Selected::fingerprint)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    pub(super) fn texts(&self) -> impl Iterator<Item = &str> {
        self.sources.iter().map(|p| p.text.as_str())
    }
}

/// An ellipsis in a short sentence is ordinary prose. Only the longest
/// passages in a saturated selection can carry a clipping marker. Each
/// clipped row can leave three bytes for UTF-8 and one from division.
fn clipping_floor<T: AsRef<str> + Serialize>(rows: &[Selected<T>]) -> Option<usize> {
    let mut used = serde_json::to_vec(rows).ok()?.len();
    let mut longest = 0;
    let mut markers = 0_usize;
    for row in rows {
        used = used.saturating_add(36_usize.saturating_sub(row.at.as_ref().len()));
        longest = longest.max(serde_json::to_vec(&row.text).ok()?.len().saturating_sub(2));
        markers = markers.saturating_add(usize::from(row.text.ends_with('…')));
    }
    (PASSAGE_BYTES.checked_sub(used)? < markers.saturating_mul(4))
        .then_some(longest.saturating_sub(3).max(29))
}

fn prefix(text: &str, floor: Option<usize>) -> Option<&str> {
    let prefix = text.strip_suffix('…')?;
    (serde_json::to_vec(text).ok()?.len().saturating_sub(2) >= floor?).then_some(prefix)
}

fn same_time(first: &str, second: &str) -> bool {
    if first.is_empty() && second.is_empty() {
        return true;
    }
    let (Ok(a), Ok(b)) = (
        first.parse::<jiff::Timestamp>(),
        second.parse::<jiff::Timestamp>(),
    ) else {
        return false;
    };
    a == b
}

/// Reuse a clipped fingerprint only for an unambiguous subset. If anything
/// was actually added or edited, store the new selection's own fingerprints.
fn equivalent_subset(rows: &[Passage<'_>], saved: &AcceptedPassages) -> Option<Vec<String>> {
    if rows.len() > saved.sources.len() {
        return None;
    }
    let was_cut = clipping_floor(&saved.sources);
    let now_cut = clipping_floor(rows);
    if was_cut.is_none() && now_cut.is_none() {
        return None;
    }
    let mut used = BTreeSet::new();
    rows.iter()
        .map(|row| {
            let current = prefix(&row.text, now_cut);
            let mut matches = saved.sources.iter().filter(|old| {
                if row.kind() != old.kind() {
                    return false;
                }
                if old.text == row.text {
                    return !matches!(row.kind(), "src:cal" | "src:rem")
                        || instant(row.at) == instant(&old.at);
                }
                (prefix(&old.text, was_cut).is_some_and(|s| row.text.starts_with(s))
                    || current.is_some_and(|s| old.text.starts_with(s)))
                    && same_time(row.at, &old.at)
            });
            let old = matches.next()?;
            (matches.next().is_none() && used.insert(&old.id)).then(|| old.fingerprint())
        })
        .collect()
}

fn fingerprints(
    rows: &[Passage<'_>],
    earlier: Option<&AcceptedPassages>,
) -> BTreeMap<String, Option<i64>> {
    let mapped = earlier.and_then(|saved| equivalent_subset(rows, saved));
    let mut parts = BTreeMap::<String, Option<i64>>::new();
    for (i, p) in rows.iter().enumerate() {
        let fingerprint = mapped
            .as_ref()
            .and_then(|m| m.get(i))
            .cloned()
            .unwrap_or_else(|| p.fingerprint());
        parts
            .entry(fingerprint)
            .and_modify(|at| *at = (*at).max(p.observed_ms))
            .or_insert(p.observed_ms);
    }
    parts
}

/// Only compare text actually offered to the worker. Keep each date with its
/// passage so a fresh timestamp on an unchanged sibling cannot reopen work.
pub(super) fn observed_passages(
    sections: &DeviceContextSections,
    refs: &[String],
) -> BTreeMap<String, Option<i64>> {
    // Publishing the selection checks this same bound and returns the error.
    cited_sources(sections, refs)
        .map(|rows| fingerprints(&rows, None))
        .unwrap_or_default()
}

pub(super) fn compared_passages(
    sections: &DeviceContextSections,
    refs: &[String],
    accepted: Option<&AcceptedPassages>,
) -> BTreeMap<String, Option<i64>> {
    if accepted.is_none() {
        return observed_passages(sections, refs);
    }
    cited_sources(sections, refs)
        .map(|rows| fingerprints(&rows, accepted))
        .unwrap_or_default()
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
    fn an_observation_follows_the_cited_document_and_its_qualifiers_across_scans() {
        let note = |title: &str, excerpt: &str| NoteItem {
            origin: Some(NoteOrigin::AppleNotes),
            title: title.into(),
            modified_iso: "2025-01-03T08:00:00Z".into(),
            excerpt: excerpt.into(),
            ..Default::default()
        };
        let key = |notes, id: &str, text: &str, value: &str| {
            let sections = DeviceContextSections {
                notes: Some(notes),
                ..Default::default()
            };
            let fact = DistilledFact {
                text: text.into(),
                source: id.into(),
                value: value.into(),
                ..Default::default()
            };
            observations("studio", &sections, &fact)?
                .pop()
                .filter(|o| o.text.is_some())
                .map(|o| o.observation.key)
        };
        let first = "[src:note-001]";
        let old = "Farbe: Blau im Januar.";
        let new = "Farbe: Grün im Januar.";
        let later = "Farbe: Grün im Februar.";
        let original = key(vec![note("Plan", old)], first, old, "Blau").unwrap();
        let updated = note("Plan", new);
        assert_eq!(
            key(
                vec![note("Other", old), updated.clone()],
                "[src:note-002]",
                new,
                "Grün"
            )
            .unwrap(),
            original
        );
        assert_ne!(
            key(vec![note("Other", new)], first, new, "Grün").unwrap(),
            original
        );
        assert_ne!(
            key(vec![note("Plan", later)], first, later, "Grün").unwrap(),
            original
        );
        assert!(
            key(
                vec![note("Plan", &format!("{old} {new}"))],
                first,
                new,
                "Grün"
            )
            .is_none()
        );
        assert_eq!(
            key(
                vec![note("Plan", &format!("{later} {new}"))],
                first,
                new,
                "Grün"
            )
            .unwrap(),
            original
        );
        assert!(key(vec![updated.clone()], first, old, "Blau").is_none());
        assert!(key(vec![updated.clone()], first, new, "").is_none());
        assert!(key(vec![updated.clone(), updated.clone()], first, new, "Grün").is_none());
        assert!(key(vec![updated.clone()], first, "Farbe: Grün", "Grün").is_none());
        assert!(key(vec![updated.clone()], "[src:note-002]", new, "Grün").is_none());
        let missing_time = NoteItem {
            modified_iso: String::new(),
            ..updated
        };
        assert!(key(vec![missing_time], first, new, "Grün").is_none());
    }

    #[test]
    fn only_complete_backed_statements_can_refresh_a_property() {
        let check = |excerpt: &str, text: &str| {
            let sections = DeviceContextSections {
                notes: Some(vec![NoteItem {
                    origin: Some(NoteOrigin::AppleNotes),
                    title: "Plan".into(),
                    modified_iso: "2025-01-03T08:00:00Z".into(),
                    excerpt: excerpt.into(),
                    ..Default::default()
                }]),
                ..Default::default()
            };
            observations(
                "desk",
                &sections,
                &DistilledFact {
                    text: text.into(),
                    source: "Notes, [src:note-001]".into(),
                    ..Default::default()
                },
            )
            .unwrap()
        };
        let line = "Version: 1.2.3.";
        let partial = check(
            "Version: 1.2.3. Fach = C7 bis Freitag.",
            "Version: 1.2.3. Fach = C7. Farbe: Rot.",
        );
        assert_eq!(partial.len(), 1);
        assert_eq!(partial[0].text.as_deref(), Some(line));
        assert!(check("Version: 1.2.3.4.", line).is_empty());
        for body in ["Version: 1.2.3. Version: 2.", "Version: 2. Version: 1.2.3."] {
            let conflict = check(body, line);
            assert_eq!(conflict.len(), 1);
            assert_eq!(conflict[0].observation, partial[0].observation);
            assert!(conflict[0].text.is_none());
        }
        let repeated = check("Version: 1.2.3. Version: 1.2.3.", line);
        assert_eq!(repeated[0].text.as_deref(), Some(line));
    }

    #[test]
    fn multiword_values_disagree_only_within_the_same_qualified_property() {
        let read = |body: &str, quote: &str, hint: &str| {
            let sections = DeviceContextSections {
                notes: Some(vec![NoteItem {
                    origin: Some(NoteOrigin::AppleNotes),
                    title: "Work spaces".into(),
                    modified_iso: "2025-01-03T08:00:00Z".into(),
                    excerpt: body.into(),
                    ..Default::default()
                }]),
                ..Default::default()
            };
            observations(
                "desk",
                &sections,
                &DistilledFact {
                    text: quote.into(),
                    source: "[src:note-001]".into(),
                    value: hint.into(),
                    ..Default::default()
                },
            )
            .unwrap_or_default()
        };
        let january = "Room: Upper Hall in January.";
        let february = "Room: Lower Hall in February.";
        let both = format!("{january} {february}");
        let first = read(&both, january, "Upper Hall");
        let later = read(&both, february, "Lower Hall");
        assert_eq!(first[0].text.as_deref(), Some(january));
        assert_eq!(later[0].text.as_deref(), Some(february));
        assert_ne!(first[0].observation.key, later[0].observation.key);
        let same_period = format!("Room: Lower Hall in January. {january}");
        let conflict = read(&same_period, january, "Upper Hall");
        assert_eq!(conflict[0].observation, first[0].observation);
        assert!(conflict[0].text.is_none());

        let current = "Room: Upper Hall.";
        let body = format!("{february} {current} Room: Not assigned. Room: Lower Hall?");
        assert_eq!(
            read(&body, current, "Upper Hall")[0].text.as_deref(),
            Some(current)
        );
        for period in ["in 2025", "on 2025-01-03", "im Januar"] {
            let dated = format!("{current} Room: Lower Hall {period}.");
            assert_eq!(
                read(&dated, current, "Upper Hall")[0].text.as_deref(),
                Some(current)
            );
        }
        for other in ["Floor A-12", "Room 1024", "West"] {
            let body = format!("{current} Room: {other}.");
            assert!(read(&body, current, "Upper Hall")[0].text.is_none());
        }
        assert!(read(january, current, "Upper Hall").is_empty());
        assert!(read("Example: “Room: Upper Hall.”", current, "Upper Hall").is_empty());
        assert!(read("Room: Lower Hall.", current, "Upper Hall").is_empty());

        // Repetition and an unrelated field can occur in the same quote.
        let grouped = "Room: Upper Hall. Desk = Second Row.";
        let accepted = read(&format!("{grouped} {current}"), grouped, "");
        assert_eq!(accepted.len(), 2);
        assert_eq!(accepted[0].text.as_deref(), Some(current));
        assert_eq!(accepted[1].text.as_deref(), Some("Desk = Second Row."));
        assert_eq!(
            accepted[0].observation,
            read(current, current, "Upper Hall")[0].observation
        );
        let mixed = "Room: Upper Hall. Room: Annex. Desk = Second Row.";
        let disputed = read(mixed, mixed, "");
        assert!(disputed[0].text.is_none() && disputed[1].text.is_none());
        assert_eq!(disputed[2].text, accepted[1].text);
    }

    fn saved(sections: &DeviceContextSections, refs: &[String]) -> AcceptedPassages {
        let snapshot = serde_json::json!({
            "references": refs,
            "sources": cited_sources(sections, refs).unwrap(),
            "subject": "Tour guide"
        });
        AcceptedPassages::from_snapshot(&snapshot.to_string()).unwrap()
    }

    #[test]
    fn dropping_a_citation_only_changes_the_space_available_to_each_passage() {
        let notes = (1..=20)
            .map(|i| NoteItem {
                title: format!("Stop {i:02}"),
                modified_iso: "2027-06-01T12:00:00Z".into(),
                excerpt: "Begin here. ".repeat(110),
                ..Default::default()
            })
            .collect();
        let mut sections = DeviceContextSections {
            notes: Some(notes),
            ..Default::default()
        };
        let mut refs: Vec<_> = (1..=20).map(|i| format!("src:note-{i:03}")).collect();
        let prior = saved(&sections, &refs);
        let original = prior.fingerprints();
        assert_eq!(
            original,
            observed_passages(&sections, &refs)
                .into_keys()
                .collect::<Vec<_>>()
        );
        assert!(prior.texts().all(|text| text.ends_with('…')));
        refs.pop();
        sections.notes.as_mut().unwrap().reverse();
        let raw = observed_passages(&sections, &refs);
        assert!(raw.keys().any(|k| !original.contains(k)));
        let compare = |data: &DeviceContextSections| compared_passages(data, &refs, Some(&prior));
        let after = compare(&sections);
        assert_eq!(after.len(), 19);
        assert!(after.keys().all(|k| original.contains(k)));
        let remaining = saved(&sections, &refs);
        let mut all = refs.clone();
        all.push("src:note-020".to_owned());
        assert_eq!(
            compared_passages(&sections, &all, Some(&remaining)),
            observed_passages(&sections, &all)
        );
        sections.notes.as_mut().unwrap()[2]
            .excerpt
            .insert_str(0, "Use a detour. ");
        let revised = compare(&sections);
        assert_ne!(revised, after);
        assert_eq!(revised, observed_passages(&sections, &refs));
    }

    #[test]
    fn a_literal_ellipsis_and_ambiguous_prefixes_cannot_swallow_real_edits() {
        let refs = ["src:note-001".to_owned()];
        let notes = |excerpt: &str, count| DeviceContextSections {
            notes: Some(vec![
                NoteItem {
                    title: "Transport".into(),
                    excerpt: excerpt.into(),
                    ..Default::default()
                };
                count
            ]),
            ..Default::default()
        };
        let prior = saved(&notes("Choose a train…", 1), &refs);
        let current = notes("Choose a train from Newton.", 1);
        let actual = compared_passages(&current, &refs, Some(&prior));
        assert!(
            !prior
                .fingerprints()
                .contains(actual.first_key_value().unwrap().0)
        );
        let text = "Shared passage. ".repeat(80);
        let many: Vec<_> = (1..=20).map(|i| format!("src:note-{i:03}")).collect();
        let ambiguous = saved(&notes(&text, 20), &many);
        assert!(ambiguous.texts().all(|t| t.ends_with('…')));
        let one = notes(&text, 1);
        assert_eq!(
            compared_passages(&one, &refs, Some(&ambiguous)),
            observed_passages(&one, &refs)
        );
    }

    #[test]
    fn only_stored_valid_passages_can_establish_a_baseline() {
        for bad in [
            "not JSON",
            "{}",
            r#"{"references":["src:note-001"],"sources":[]}"#,
            r#"{"references":[],"sources":[{"id":"src:note-001","at":"","text":"Uncited"}]}"#,
            r#"{"references":["src:profile"],"sources":[{"id":"src:profile","at":"","text":"Unsupported"}]}"#,
            r#"{"references":["src:note-999"],"sources":[{"id":"src:note-999","at":"","text":"Out of range"}]}"#,
        ] {
            assert!(AcceptedPassages::from_snapshot(bad).is_none());
        }
        let old = r#"{"references":["src:note-002","src:note-003"],"sources":[{"id":"src:note-002","at":"","text":"Earlier text"}]}"#;
        let prior = AcceptedPassages::from_snapshot(old).unwrap();
        assert_eq!(prior.texts().collect::<Vec<_>>(), ["Earlier text"]);
        assert_eq!(prior.fingerprints().len(), 1);
    }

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
