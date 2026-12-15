//! The same passages back a context search and a person's review. A passage
//! can be reopened at the same committed revision without retaining its query.

use std::collections::BTreeMap;

use super::{
    ContextSource, DeviceContextSections, MAX_SEARCH_HITS, RESOURCE, SearchHit, truncate_utf8,
};

const PASSAGE: usize = 512;

/// Distinct words in the activity the person chose to look up. Whole words
/// matter here, since a partial name is usually a poor link between activities.
#[derive(Clone)]
pub struct ActivityQuery(Vec<String>);

impl ActivityQuery {
    #[must_use]
    pub fn new(text: &str) -> Option<Self> {
        // Keep a short reference such as AB-7 whole. Dropping the one-digit
        // suffix would make it match unrelated work under the same prefix.
        let text = text.trim();
        if let Some((prefix, number)) = text.split_once(['-', '_'])
            && prefix.len() >= 2
            && prefix.bytes().all(|c| c.is_ascii_alphabetic())
            && !number.is_empty()
            && number.bytes().all(|c| c.is_ascii_digit())
        {
            return Some(Self(vec![text.to_ascii_lowercase()]));
        }
        let mut words = Vec::new();
        for word in text.split(|c: char| !c.is_alphanumeric()) {
            if word.len() < 2 || (word.len() == 2 && !text.contains(['-', '_'])) {
                continue;
            }
            let word = word.to_lowercase();
            if !words.contains(&word) {
                words.push(word);
            }
        }
        words.sort_by_key(|word| std::cmp::Reverse(word.len()));
        words.truncate(12);
        let first = words.first()?;
        let qualifies = if words.len() == 1 {
            first.len() >= 6 && first.chars().any(char::is_alphabetic)
        } else {
            first.len() >= 4 || words.iter().any(|word| word.chars().any(char::is_numeric))
        };
        qualifies.then_some(Self(words))
    }

    #[must_use]
    pub fn words(&self) -> &[String] {
        &self.0
    }

    /// A score and the start of the matching passage, on a UTF-8 boundary.
    /// Require corroboration within the passage itself, not a stray word in
    /// one paragraph and another in an unrelated part of the document.
    #[must_use]
    pub fn matching(&self, title: &str, detail: &str) -> Option<(u32, usize)> {
        let mut headings = 0_u32;
        self.each_match(title, |_, bit| headings |= bit);
        let mut positions = [None; 12];
        let mut best = (headings.count_ones(), 0);
        let mut at = 0;
        self.each_match(detail, |offset, bit| {
            if let Some(position) = positions.get_mut(bit.trailing_zeros() as usize) {
                *position = Some(offset);
            }
            let mut mask = 0_u32;
            let mut start = offset;
            for (i, &position) in positions.iter().enumerate() {
                if let Some(at) = position
                    && offset.saturating_sub(at) <= PASSAGE / 2
                {
                    mask |= 1_u32 << i;
                    start = start.min(at);
                }
            }
            let score = ((headings | mask).count_ones(), mask.count_ones());
            if score > best {
                best = score;
                at = start;
            }
        });
        let needed = self.0.len().div_ceil(3).max(2).min(self.0.len());
        if (best.0 as usize) < needed {
            return None;
        }
        let score = best
            .0
            .saturating_mul(10)
            .saturating_add(headings.count_ones());
        Some((score, passage_start(detail, at)))
    }

    fn each_match(&self, text: &str, mut found: impl FnMut(usize, u32)) {
        let mut offset = 0_usize;
        let compound = matches!(self.0.as_slice(), [id] if id.contains(['-', '_']));
        let separator = |c: char| !(c.is_alphanumeric() || compound && matches!(c, '-' | '_'));
        for part in text.split_inclusive(separator) {
            let word = part.trim_end_matches(separator);
            let folded = (!word.is_ascii()).then(|| word.to_lowercase());
            if !word.is_empty()
                && let Some(i) = self
                    .0
                    .iter()
                    .position(|term| term.eq_ignore_ascii_case(folded.as_deref().unwrap_or(word)))
            {
                found(offset, 1_u32 << i);
            }
            offset = offset.saturating_add(part.len());
        }
    }
}

fn passage_start(detail: &str, at: usize) -> usize {
    // When the last passage starts inside a multi-byte character, skip
    // that character instead of pushing the end of the match out of view.
    detail.ceil_char_boundary(
        at.saturating_sub(96)
            .min(detail.len().saturating_sub(PASSAGE)),
    )
}

enum Match {
    Keywords(Vec<String>),
    Activity(ActivityQuery),
    Selected(Vec<String>),
}

/// Bounded results over all included devices, regardless of upload order.
pub struct ContextSearch {
    query: Match,
    filter: Option<ContextSource>,
    cap: usize,
    hits: Vec<SearchHit>,
    total: u32,
}

impl ContextSearch {
    fn new(query: Match, filter: Option<ContextSource>, limit: usize) -> Self {
        Self {
            query,
            filter,
            cap: limit.clamp(1, MAX_SEARCH_HITS),
            hits: Vec::new(),
            total: 0,
        }
    }

    #[must_use]
    pub fn keywords(query: &str, source: Option<ContextSource>, limit: usize) -> Self {
        let words = query.split_whitespace().map(str::to_lowercase).collect();
        Self::new(Match::Keywords(words), source, limit)
    }

    #[must_use]
    pub fn activity(query: ActivityQuery, limit: usize) -> Self {
        Self::new(Match::Activity(query), None, limit)
    }

    /// A private review only reopens passages the person kept.
    #[must_use]
    pub fn selected(references: Vec<String>) -> Self {
        let limit = references.len();
        Self::new(Match::Selected(references), None, limit)
    }

    #[must_use]
    pub fn is_activity(&self) -> bool {
        !matches!(self.query, Match::Keywords(_))
    }

    #[must_use]
    pub fn uses_revision(&self, revision: &str) -> bool {
        match &self.query {
            Match::Selected(wanted) => {
                let prefix = format!("{RESOURCE}#{revision}/");
                wanted
                    .iter()
                    .any(|reference| reference.starts_with(&prefix))
            }
            _ => true,
        }
    }

    pub fn include(&mut self, device: &str, revision: &str, sections: &DeviceContextSections) {
        let mut sink = SearchSink {
            search: self,
            device,
            revision,
            counts: BTreeMap::new(),
        };
        if !sink.activity() {
            sections.search_personal(&mut sink);
        }
        sections.search_schedule(&mut sink);
        sections.search_activity(&mut sink);
    }

    #[must_use]
    pub fn finish(self) -> (Vec<SearchHit>, u32) {
        (self.hits, self.total)
    }
}

pub(super) struct SearchSink<'a> {
    search: &'a mut ContextSearch,
    device: &'a str,
    revision: &'a str,
    counts: BTreeMap<ContextSource, usize>,
}

impl SearchSink<'_> {
    pub(super) fn activity(&self) -> bool {
        self.search.is_activity()
    }

    pub(super) fn allows(&self, source: ContextSource) -> bool {
        if self.search.filter.is_some_and(|wanted| wanted != source)
            || (self.activity() && source == ContextSource::Apps)
        {
            return false;
        }
        if let Match::Selected(wanted) = &self.search.query {
            let prefix = format!("{RESOURCE}#{}/activity/{source}/", self.revision);
            return wanted
                .iter()
                .any(|reference| reference.starts_with(&prefix));
        }
        true
    }

    pub(super) fn check(
        &mut self,
        source: ContextSource,
        haystack: &str,
        title: &str,
        detail: &str,
        date_iso: &str,
    ) {
        self.attributed(source, haystack, title, detail, date_iso, "");
    }

    pub(super) fn attributed(
        &mut self,
        source: ContextSource,
        haystack: &str,
        title: &str,
        detail: &str,
        date_iso: &str,
        attribution: &str,
    ) {
        let mode = if self.activity() {
            "activity"
        } else {
            "search"
        };
        let n = self.counts.entry(source).or_default();
        *n = n.saturating_add(1);
        let reference = || format!("{RESOURCE}#{}/{mode}/{source}/{n}/", self.revision);
        let (rank, start) = match &self.search.query {
            Match::Keywords(terms) => {
                let lower = haystack.to_lowercase();
                if terms.is_empty() || !terms.iter().all(|term| lower.contains(term)) {
                    return;
                }
                let lower = detail.to_lowercase();
                let at = terms
                    .iter()
                    .filter_map(|word| lower.find(word))
                    .min()
                    .unwrap_or_default();
                let heading = title.to_lowercase();
                let count = terms.iter().filter(|word| heading.contains(*word)).count();
                (
                    u32::try_from(count).unwrap_or_default(),
                    passage_start(detail, at),
                )
            }
            Match::Activity(query) => {
                // A participant is provenance, never the reason to include a thread.
                let heading = if source == ContextSource::Messages {
                    ""
                } else {
                    title
                };
                let Some(matched) = query.matching(heading, detail) else {
                    return;
                };
                matched
            }
            Match::Selected(wanted) => {
                let prefix = reference();
                let Some(at) = wanted
                    .iter()
                    .find_map(|r| r.strip_prefix(&prefix)?.parse().ok())
                else {
                    return;
                };
                (0, at)
            }
        };
        let Some(rest) = detail.get(start..) else {
            return;
        };
        let passage = truncate_utf8(rest, PASSAGE);
        let hit = SearchHit {
            device_name: self.device.to_owned(),
            source,
            title: truncate_utf8(title, 180),
            partial: title.len() > 180 || detail.len() > passage.len(),
            detail: passage,
            date_iso: truncate_utf8(date_iso, 64),
            reference: if self.revision.is_empty() {
                String::new()
            } else {
                format!("{}{start}", reference())
            },
            rank,
            attribution: truncate_utf8(attribution.trim(), 96),
        };
        self.search.total = self.search.total.saturating_add(1);
        let score = |hit: &SearchHit| (hit.rank, hit.date_iso.parse::<jiff::Timestamp>().ok());
        let key = score(&hit);
        let at = self
            .search
            .hits
            .partition_point(|current| score(current) >= key);
        if at < self.search.cap {
            self.search.hits.insert(at, hit);
            self.search.hits.truncate(self.search.cap);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{MailThreadItem, NoteItem};
    use super::*;

    #[test]
    fn snapshot_search_ranks_across_devices_and_recovers_the_matching_unicode_passage() {
        let mut notes = DeviceContextSections {
            notes: Some(vec![NoteItem {
                title: "Project status".into(),
                excerpt: "Nordlicht bearings requested".into(),
                modified_iso: "2026-02-02T04:00:00Z".into(),
                ..NoteItem::default()
            }]),
            ..DeviceContextSections::default()
        };
        let mail = DeviceContextSections {
            mail: Some(vec![MailThreadItem {
                subject: "Nordlicht bearings".into(),
                body: format!(
                    "Other text {} Nordlicht bearings delivered.",
                    "話 ".repeat(300)
                ),
                date_iso: "2026-02-03T11:00:00+01:00".into(),
                ..MailThreadItem::default()
            }]),
            ..DeviceContextSections::default()
        };
        let query = ActivityQuery::new("Nordlicht bearings").unwrap();
        let mut search = ContextSearch::activity(query.clone(), 1);
        search.include("First", "revision-1", &notes);
        search.include("Second", "revision-2", &mail);
        let (hits, total) = search.finish();
        assert_eq!(total, 2);
        let hit = hits.first().unwrap();
        assert_eq!(hit.device_name, "Second");
        assert!(hit.partial && hit.detail.contains("bearings delivered."));
        assert!(!hit.detail.contains("Other text"));
        let mut selected = ContextSearch::selected(vec![hit.reference.clone()]);
        assert!(!selected.uses_revision("revision-1"));
        selected.include("Second", "revision-2", &mail);
        assert_eq!(selected.finish().0.first().unwrap().detail, hit.detail);

        notes.notes.as_mut().unwrap()[0].excerpt =
            format!("Nordlicht {} bearings", "x ".repeat(500));
        let mut search = ContextSearch::activity(query, 6);
        search.include("First", "revision-3", &notes);
        assert!(search.finish().0.is_empty());
        assert!(ActivityQuery::new("the and").is_none());
        let id = ActivityQuery::new("AB-7").unwrap();
        assert!(id.matching("Corrected ab-7.", "").is_some());
        assert!(id.matching("AB-72", "AB and 7").is_none());
        assert!(
            ActivityQuery::new("AB-42")
                .unwrap()
                .matching("ab-42", "")
                .is_some()
        );
    }
}
