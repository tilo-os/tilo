//! Plain-text gestures over a range of top-level rich paragraphs.
use tilo_ui_graph::rich::Block;
use tilolang_runtime::textdiff::diff;

const CONFLICT: &str = "This passage changed. Copy your edit before reopening the note.";

/// Change the heading level of one displayed paragraph, retaining inline marks.
///
/// # Errors
/// Rejects a stale line, a structured block or a level outside the editor's range.
pub fn set_heading(block: &mut Block, before: &str, level: i64) -> Result<(), &'static str> {
    if block.text != before || !matches!(block.kind.as_str(), "paragraph" | "text" | "" | "heading")
    {
        return Err(CONFLICT);
    }
    match level {
        0 => {
            block.kind = "paragraph".into();
            block.attrs.remove("level");
        }
        1..=6 => {
            block.kind = "heading".into();
            block
                .attrs
                .insert("level".into(), tilo_ui_graph::rich::Attr::Int(level));
        }
        _ => return Err("A heading level must be between 1 and 6, or 0 for body text."),
    }
    Ok(())
}

fn edge_matches(before: &str, current: &str, at: usize, len: usize) -> bool {
    // A boundary insertion has no deleted characters to overlap. A common
    // character (the final s of Crates and Labels) is not enough to attach
    // it to a replacement paragraph. Concurrent insertions keep all the
    // original text and can still be ordered by the usual offset transform.
    if at == 0 {
        before
            .split_whitespace()
            .next()
            .is_none_or(|word| current.trim_start().starts_with(word))
    } else if at == len {
        before
            .split_whitespace()
            .next_back()
            .is_none_or(|word| current.trim_end().ends_with(word))
    } else {
        true
    }
}

/// Apply a textarea change to the current paragraphs, keeping their marks.
/// Independent splices use offsets in the common, displayed text.
///
/// # Errors
/// Refuses overlapping replacements and changes to incompatible block kinds.
pub fn splice(blocks: &[Block], before: &str, written: &str) -> Result<Vec<Block>, &'static str> {
    let mut block = blocks.first().cloned().unwrap_or_else(|| Block {
        kind: "paragraph".to_owned(),
        ..Block::default()
    });
    for next in blocks.iter().skip(1) {
        if next.kind != block.kind || next.attrs != block.attrs {
            return Err(CONFLICT);
        }
        let offset = block.text.chars().count().checked_add(1).ok_or(CONFLICT)?;
        block.text.push('\n');
        block.text.push_str(&next.text);
        for mut m in next.marks.iter().cloned() {
            m.start = m.start.checked_add(offset).ok_or(CONFLICT)?;
            m.end = m.end.checked_add(offset).ok_or(CONFLICT)?;
            block.marks.push(m);
        }
    }
    let remote = diff(before, &block.text);
    let removed = remote.iter().any(|change| change.delete != 0);
    let len = before.chars().count();
    for change in diff(before, written).iter().rev() {
        if removed && change.delete == 0 && !edge_matches(before, &block.text, change.at, len) {
            return Err(CONFLICT);
        }
        let mut at = change.at;
        for other in &remote {
            // A zero-width insertion overlaps no deleted range. If the live
            // text already has this exact splice at the same original offset,
            // the displayed edit is stale. Distinct insertions still compose.
            if change == other {
                return Err(CONFLICT);
            }
            if other.at.checked_add(other.delete).ok_or(CONFLICT)? <= change.at {
                at = at
                    .checked_add(other.insert.chars().count())
                    .and_then(|n| n.checked_sub(other.delete))
                    .ok_or(CONFLICT)?;
            } else if other.at < change.at.checked_add(change.delete).ok_or(CONFLICT)? {
                return Err(CONFLICT);
            }
        }
        let end = at.checked_add(change.delete).ok_or(CONFLICT)?;
        let count = change.insert.chars().count();
        let shift = |n: usize| {
            n.checked_sub(change.delete)
                .and_then(|v| v.checked_add(count))
                .ok_or(CONFLICT)
        };
        for mark in &mut block.marks {
            if mark.end <= at {
                continue;
            }
            if mark.start >= end {
                mark.start = shift(mark.start)?;
            } else {
                mark.start = mark.start.min(at);
            }
            mark.end = shift(mark.end.max(end))?;
        }
        block.marks.retain(|mark| mark.start < mark.end);
        let byte = |i| {
            block
                .text
                .char_indices()
                .nth(i)
                .map_or(block.text.len(), |(n, _)| n)
        };
        block
            .text
            .replace_range(byte(at)..byte(end), &change.insert);
    }
    let mut offset: usize = 0;
    Ok(block
        .text
        .split('\n')
        .map(|line| {
            let end = offset.saturating_add(line.chars().count());
            let mut part = Block {
                kind: block.kind.clone(),
                attrs: block.attrs.clone(),
                text: line.to_owned(),
                ..Block::default()
            };
            for mark in &block.marks {
                if mark.start.max(offset) < mark.end.min(end) {
                    let mut m = mark.clone();
                    m.start = m.start.saturating_sub(offset);
                    m.end = m.end.min(end).saturating_sub(offset);
                    part.marks.push(m);
                }
            }
            offset = end.saturating_add(1);
            part
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_ui_graph::rich::RichText;
    use tilolang_runtime::rich::{RichValue, value_of, wire_of};

    #[test]
    fn split_join_and_concurrent_typing_preserve_the_marked_words() {
        let original = wire_of(&RichValue::from_markdown("**Blue🌲tree**").unwrap());
        let lines = splice(&original.blocks, "Blue🌲tree", "Blue🌲\ntree").unwrap();
        assert_eq!(lines[0].marks[0].end, 5);
        assert_eq!(lines[1].marks[0].end, 4);
        let mut joined = splice(&lines, "Blue🌲\ntree", "Blue🌲tree").unwrap();
        joined[0].text.push_str(" east");
        let merged = splice(&joined, "Blue🌲tree", "A Blue🌲tree").unwrap();
        assert_eq!(merged[0].text, "A Blue🌲tree east");
        assert_eq!(merged[0].marks[0].start, 2);
        let out = value_of(&RichText {
            blocks: merged,
            ..Default::default()
        });
        assert!(out.markdown().contains(" east"));
    }

    #[test]
    fn empty_lines_survive_and_overlapping_replacements_are_refused() {
        let lines = splice(&[], "", "\n").unwrap();
        assert_eq!(lines.len(), 2);
        let remote = splice(&lines, "\n", "Lake\n").unwrap();
        assert!(splice(&remote[..1], "Hill", "Pond").is_err());
    }

    #[test]
    fn a_stale_insertion_needs_its_paragraph() {
        let blocks = |text: &str| wire_of(&RichValue::from_markdown(text).unwrap()).blocks;
        assert!(splice(&blocks("Stage"), "Doors", "Doors Ada").is_err());
        assert!(splice(&blocks("Stage"), "Doors", "Ada Doors").is_err());
        assert!(splice(&blocks("Labels"), "Crates", "Crates packed").is_err());
        assert_eq!(
            splice(&blocks("Doors Mia"), "Doors", "Doors Ada").unwrap()[0].text,
            "Doors Mia Ada"
        );
        assert_eq!(
            splice(&blocks("Front doors"), "Side doors", "Side doors open").unwrap()[0].text,
            "Front doors open"
        );
    }
}
