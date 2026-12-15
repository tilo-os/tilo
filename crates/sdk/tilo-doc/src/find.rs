//! Finding words in a document's text.
//!
//! One matcher, used by the editor that paints the matches and by the app that answers a
//! find for a person or an agent: what a find says it found is what the window shows.

/// How a find matches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FindOptions {
    /// Match the words as they are written, not as their case folds.
    pub case: bool,
    /// Match only where neither side of the words touches a letter or a digit.
    pub whole: bool,
}

/// What a find found and where it stands: the state one window keeps of its find, which its bar
/// reads and its document paints, and what the find answers its caller.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FindState {
    /// The words looked for.
    pub query: String,
    /// How they were matched.
    pub options: FindOptions,
    /// What the search acts on: `document` while the matches are stepped.
    pub acts_on: String,
    /// The match the document stands on, counting from one; `0` while nothing is current.
    pub current: usize,
    /// How many it found.
    pub total: usize,
    /// The document's find replaces what it matches.
    pub replaces: bool,
    /// And matches a regular expression (not this document's).
    pub regex: bool,
    /// And reads its content as bytes, searched in hex (not this document's).
    pub hex: bool,
    /// Every match, in reading order.
    pub matches: Vec<Match>,
}

/// One match of a find: the block it stands in, its span there, and the words around it.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Match {
    /// The block's place in the document, counted from zero, as the paragraphs are numbered.
    pub block: usize,
    /// The match's start in that block's text, in bytes.
    pub start: usize,
    /// Its end, in bytes.
    pub end: usize,
    /// The words it was found among, short enough to read.
    pub snippet: String,
}

/// The byte ranges of `needle` in `haystack`, in the order they read.
///
/// Case-insensitive matching does not assume case folding keeps a character's byte length (for
/// example dotted I and sharp S): every candidate end is a character boundary, and a slice that
/// folds to the needle is the match.
#[must_use]
pub fn ranges(haystack: &str, needle: &str, options: FindOptions) -> Vec<(usize, usize)> {
    if needle.is_empty() {
        return Vec::new();
    }
    let found = if options.case {
        haystack
            .match_indices(needle)
            .map(|(start, matched)| (start, start.saturating_add(matched.len())))
            .collect()
    } else {
        case_folded_ranges(haystack, needle)
    };
    found
        .into_iter()
        .filter(|&(start, end)| !options.whole || whole_word(haystack, start, end))
        .collect()
}

fn case_folded_ranges(haystack: &str, needle: &str) -> Vec<(usize, usize)> {
    let folded = needle.to_lowercase();
    // ASCII folding preserves byte offsets, so the standard substring search can
    // handle the entire paragraph without allocating a string per candidate.
    if haystack.is_ascii() {
        return haystack
            .to_ascii_lowercase()
            .match_indices(&folded)
            .map(|(start, matched)| (start, start.saturating_add(matched.len())))
            .collect();
    }
    let boundaries = haystack
        .char_indices()
        .map(|(index, _)| index)
        .chain(std::iter::once(haystack.len()))
        .collect::<Vec<_>>();
    let mut found = Vec::new();
    let mut start_slot = 0usize;
    while start_slot < boundaries.len().saturating_sub(1) {
        let Some(&start) = boundaries.get(start_slot) else {
            break;
        };
        let mut matched_end = None;
        for &end in boundaries.iter().skip(start_slot.saturating_add(1)) {
            let Some(candidate) = haystack.get(start..end) else {
                continue;
            };
            let candidate_folded = candidate.to_lowercase();
            if candidate_folded == folded {
                matched_end = Some(end);
                break;
            }
            if candidate_folded.len() > folded.len().saturating_add(4) {
                break;
            }
        }
        match matched_end {
            Some(end) => {
                found.push((start, end));
                start_slot = boundaries.partition_point(|boundary| *boundary < end);
            }
            None => start_slot = start_slot.saturating_add(1),
        }
    }
    found
}

fn whole_word(text: &str, start: usize, end: usize) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let before = text.get(..start).and_then(|head| head.chars().next_back());
    let after = text.get(end..).and_then(|tail| tail.chars().next());
    !before.is_some_and(word) && !after.is_some_and(word)
}

#[cfg(test)]
mod tests {
    use super::{FindOptions, ranges};

    #[test]
    fn case_folding_finds_words_however_they_are_written() {
        let options = FindOptions::default();
        assert_eq!(
            ranges("İstanbul CAFÉ café", "i\u{307}", options),
            vec![(0, 2)]
        );
        assert_eq!(
            ranges("İstanbul CAFÉ café", "CAFÉ", options),
            vec![(10, 15), (16, 21)]
        );
        assert_eq!(
            ranges(
                "İstanbul CAFÉ café",
                "CAFÉ",
                FindOptions {
                    case: true,
                    whole: false
                }
            ),
            vec![(10, 15)]
        );
    }

    #[test]
    fn whole_words_stop_at_letters_and_digits() {
        let options = FindOptions {
            case: false,
            whole: true,
        };
        assert_eq!(
            ranges("ship shipped Ship", "ship", options),
            vec![(0, 4), (13, 17)]
        );
    }
}
