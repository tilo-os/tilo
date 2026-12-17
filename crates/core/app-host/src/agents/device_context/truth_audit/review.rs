//! An unsupported conclusion is a failed review, not evidence that work is done.
use super::super::{DeviceContextSections, DistillOutput, OpenLoopItem, OpenLoopState, sources};
use super::{DeterministicAudit, scan_src_tokens};
use std::collections::HashSet;

// A conservative contradiction check, never authority to create a task.
// Read direct first-person statements, not questions or attributed quotations.
pub(super) fn outstanding(text: &str) -> bool {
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
