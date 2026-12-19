//! An unsupported conclusion is a failed review, not evidence that work is done.
use super::super::{DeviceContextSections, DistillOutput, OpenLoopItem, OpenLoopState, sources};
use super::{DeterministicAudit, scan_src_tokens};
use std::collections::HashSet;

// A conservative contradiction check, never authority to create a task.
// Read direct first-person statements, not questions or attributed quotations.
pub(super) fn outstanding(text: &str) -> bool {
    // A soft line break can split either the promise or its condition.
    // Keep the existing line-based check for lists of explicit obligations.
    if text.split_inclusive(['.', '!', '?']).any(direct_follow_up) {
        return true;
    }
    text.split_inclusive(['.', '!', '?', '\n']).any(|sentence| {
        let line = sentence
            .trim()
            .trim_start_matches(['-', '*', '•'])
            .trim()
            .to_lowercase();
        !line.ends_with('?')
            && !line.contains(" if ")
            && !line.contains(" unless ")
            && [
                "i owe ",
                "i still owe ",
                "i must ",
                "i need to ",
                "i still need to ",
                "i have to ",
                "i promised to ",
                "i committed to ",
            ]
            .iter()
            .any(|prefix| {
                line.strip_prefix(*prefix).is_some_and(|rest| {
                    !rest.starts_with("not ")
                        && !rest.starts_with("nothing ")
                        && rest.split_whitespace().count() >= 2
                })
            })
    })
}

fn direct_follow_up(sentence: &str) -> bool {
    // A heading can precede a marked commitment without a full stop.
    // Keep an attribution or condition attached, as well as soft wraps.
    if promised_action(sentence) {
        return true;
    }
    if let Some((heading, body)) = sentence.trim().split_once('\n')
        && !heading.trim_end().ends_with(':')
        && !super::super::timing::contingent(heading)
        && body
            .trim_start()
            .strip_prefix(['-', '*', '•'])
            .is_some_and(|text| text.starts_with(char::is_whitespace))
    {
        return promised_action(body);
    }
    false
}

fn promised_action(sentence: &str) -> bool {
    let line = sentence
        .trim()
        .trim_start_matches(['-', '*', '•'])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
        .replace('’', "'");
    let Some(action) = line
        .strip_prefix("i will ")
        .or_else(|| line.strip_prefix("i'll "))
    else {
        return false;
    };
    if line.ends_with('?') || super::super::timing::contingent(&line) {
        return false;
    }
    let mut words = action.trim_end_matches(['.', '!']).split_whitespace();
    match (words.next(), words.next()) {
        (Some("reply"), _) | (Some("follow"), Some("up")) => true,
        (Some("get"), Some("back")) => words.next() == Some("to"),
        (Some("let"), Some(_)) => words.next() == Some("know"),
        (Some("report"), Some("to")) | (_, Some("no" | "nothing")) => false,
        (Some("send" | "deliver" | "update" | "share" | "report"), Some(_)) => true,
        _ => false,
    }
}

impl DeterministicAudit {
    pub(in crate::agents::device_context) fn review_references_valid(
        &self,
        out: &DistillOutput,
    ) -> bool {
        let mut ids = HashSet::new();
        out.resolved_loop_ids.iter().all(|hint| {
            let refs = scan_src_tokens(&hint.evidence);
            !hint.loop_id.trim().is_empty()
                && ids.insert(&hint.loop_id)
                && !refs.is_empty()
                && refs.iter().all(|id| self.is_valid_ref(id))
        }) && out.calls_to_action.iter().all(|item| {
            item.source_refs.iter().all(|id| self.is_valid_ref(id))
                && scan_src_tokens(&item.evidence)
                    .iter()
                    .all(|id| self.is_valid_ref(id))
        })
    }

    pub(in crate::agents::device_context) fn grounded_review(
        &self,
        sections: &DeviceContextSections,
        prior: &[OpenLoopItem],
        out: &DistillOutput,
        workspace: &str,
        now: i64,
    ) -> bool {
        let active = |id: &str| {
            prior.iter().find(|item| {
                item.id == id
                    && item.state.is_active()
                    && item
                        .linked_task
                        .as_ref()
                        .is_none_or(|link| link.workspace == workspace)
            })
        };
        if out.calls_to_action.iter().any(|call| {
            call.prior_loop_id
                .as_deref()
                .is_some_and(|id| !id.is_empty() && active(id).is_none())
        }) {
            return false;
        }
        for hint in &out.resolved_loop_ids {
            let Some(item) = active(&hint.loop_id) else {
                return false;
            };
            let refs = scan_src_tokens(&hint.evidence);
            // The same quote cannot stand for two incompatible observations.
            // Keep the loop until a new, unambiguous source establishes closure.
            if self.conflicts.iter().any(|conflict| {
                refs.contains(&conflict.source_ref_a) || refs.contains(&conflict.source_ref_b)
            }) || out
                .calls_to_action
                .iter()
                .any(|call| call.prior_loop_id.as_ref() == Some(&hint.loop_id))
                || !self.confirms_completion(sections, item, hint, now)
            {
                return false;
            }
        }

        // A new explicit obligation cannot disappear behind an empty answer
        // or an unrelated suggestion. A previously reviewed, identical passage
        // already has a human-visible disposition. Do not reopen it.
        let notes = sections
            .notes
            .iter()
            .flatten()
            .take(250)
            .enumerate()
            .filter(|(_, note)| outstanding(&note.excerpt))
            .map(|(index, _)| format!("src:note-{:03}", index.saturating_add(1)));
        let sent = self
            .outgoing
            .iter()
            .filter(|(_, body)| outstanding(body))
            .map(|(id, _)| id.clone());
        for id in notes.chain(sent) {
            if self.closed_refs.contains(&id)
                || out.calls_to_action.iter().any(|call| {
                    call.source_refs.contains(&id)
                        && !call.title.trim().is_empty()
                        && OpenLoopState::parse(&call.status).is_some_and(OpenLoopState::is_active)
                })
            {
                continue;
            }
            if out.resolved_loop_ids.iter().any(|hint| {
                active(&hint.loop_id).is_some_and(|item| {
                    self.completion_sources(sections, item, hint, now)
                        .any(|proof| proof == id)
                })
            }) {
                continue;
            }
            let hashes = sources::observed_passages(sections, &[id]);
            if !prior.iter().any(|item| {
                item.linked_task
                    .as_ref()
                    .is_none_or(|link| link.workspace == workspace)
                    && hashes
                        .keys()
                        .any(|hash| item.passage_digests.contains(hash))
            }) {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_actions::remote::person_device_context::NoteItem;

    #[test]
    fn an_empty_review_cannot_hide_a_direct_follow_up() {
        for text in [
            "I’ll follow up with the venue tomorrow.",
            "I will send an update even if the results are pending.",
            "I still owe the team a reply.",
            "I owe the supplier a receipt for the materials provided.",
        ] {
            assert!(outstanding(text), "{text}");
        }
        for text in [
            "I will reply if the venue accepts.",
            "I’ll send an update unless the order is cancelled.",
            "I will not send a reply.",
            "I will be away tomorrow.",
            "She said, ‘I will send a reply.’",
            "I sent the team a reply.",
        ] {
            assert!(!outstanding(text), "{text}");
        }
    }

    #[test]
    fn a_review_reads_the_whole_promise_before_deciding_it_is_missing() {
        for (text, expected) in [
            ("I WILL\nsend the venue a revised plan.", true),
            ("I’ll follow up.", true),
            ("I’ll reply.", true),
            ("The venue needs an answer. I’ll reply.", true),
            ("The venue needs an answer. I’ll follow up.", true),
            ("I’ll reply\n- The taxi will arrive.", true),
            ("If the venue agrees\n- I’ll reply.", false),
            ("I’ll reply\n- if the venue agrees.", false),
            ("Venue booking\n- I’ll reply?", false),
            ("Venue booking\n- I’ll reply\nif the deposit clears.", false),
            ("Venue booking\n- “I’ll reply.”", false),
            ("The supplier wrote:\n- I’ll reply.", false),
            ("Venue booking\n- The taxi will arrive.", false),
            ("Venue booking\n- I’ll reply.", true),
            ("Venue booking\n• I’ll follow up.", true),
            ("I’ll get back to the caterer by Friday.", true),
            ("I will let you know either way.", true),
            ("I will send the plan\nif the deposit clears.", false),
            ("I’ll reply tomorrow\nunless the event is cancelled.", false),
            ("The supplier wrote:\nI will send the plan tomorrow.", false),
            ("“I will reply tomorrow,” she wrote.", false),
            ("I will report to the front desk.", false),
            ("I will send the estimate?", false),
            ("I will send no further updates.", false),
        ] {
            let sections = DeviceContextSections {
                notes: Some(vec![NoteItem {
                    excerpt: text.into(),
                    ..Default::default()
                }]),
                ..Default::default()
            };
            let audit = DeterministicAudit::analyze(&sections);
            assert_eq!(
                audit.grounded_review(&sections, &[], &DistillOutput::default(), "home", 1),
                !expected,
                "{text}"
            );
        }
    }

    #[test]
    fn an_owed_result_is_not_a_completion_or_an_empty_review() {
        let note = "I owe the organizer a seating plan.";
        let sections = DeviceContextSections {
            notes: Some(vec![NoteItem {
                excerpt: note.into(),
                ..Default::default()
            }]),
            ..Default::default()
        };
        let audit = DeterministicAudit::analyze(&sections);
        let empty = DistillOutput::default();
        assert!(!audit.grounded_review(&sections, &[], &empty, "home", 1));
        let mut guessed: DistillOutput = serde_json::from_value(serde_json::json!({
            "resolvedLoopIds":[{"loopId":"note-001","evidence":"[src:note-001]","quote":note}]
        }))
        .unwrap();
        assert!(audit.review_references_valid(&guessed));
        assert!(!audit.grounded_review(&sections, &[], &guessed, "home", 1));
        assert!(!super::super::completion_passage(note, note));
        guessed.resolved_loop_ids[0]
            .evidence
            .push_str(" [src:note-999]");
        assert!(!audit.review_references_valid(&guessed));
        let quiet = DeviceContextSections::default();
        assert!(DeterministicAudit::analyze(&quiet).grounded_review(
            &quiet,
            &[],
            &empty,
            "home",
            1
        ));
    }
}
