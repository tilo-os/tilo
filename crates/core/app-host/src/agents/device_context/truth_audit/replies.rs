//! A dependency can be settled while the original reply is still owed.
//! Never use a similar title or an old source position to join two jobs.

use super::super::{
    CallToAction, DeviceContextSections, DistillOutput, OpenLoopItem, sources, timing,
};
use super::{DeterministicAudit, instant};
use std::collections::BTreeMap;

/// Require a directed reply in each description. If the title and the
/// suggested action disagree about the addressee, neither can select a task.
fn addresses(title: &str, next: &str, contact: &str) -> bool {
    let address = contact.trim().to_lowercase();
    let recipient = address
        .split_once('@')
        .map_or(address.as_str(), |(name, _)| name);
    let mut named = false;
    for text in [title, next] {
        let text = text.trim().to_lowercase();
        let Some(to) = ["reply to ", "respond to ", "email ", "write back to "]
            .iter()
            .find_map(|verb| text.strip_prefix(verb))
        else {
            continue;
        };
        if ![address.as_str(), recipient].iter().any(|name| {
            !name.is_empty()
                && to
                    .strip_prefix(*name)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', ':', ',']))
        }) {
            return false;
        }
        named = true;
    }
    named
}

impl DeterministicAudit {
    fn reply_pair(
        &self,
        sections: &DeviceContextSections,
        call: &CallToAction,
    ) -> Option<([String; 2], &str)> {
        if call.provenance != "source-verified"
            || call.status != "open"
            || call.fact_update.is_some()
        {
            return None;
        }
        let mut promises = self.promise_sources(call);
        let sent = promises.next()?;
        if promises.next().is_some()
            || !timing::quotes_sentence(self.outgoing.get(sent)?, call.promised.trim())
        {
            return None;
        }
        let thread = self.thread_directions.iter().find(|t| {
            t.channel == "Mail"
                && !t.closed
                && t.last_outbound_ref == sent
                && call.source_refs.contains(&t.last_inbound_ref)
        })?;
        let who = thread.counterparty.as_str();
        if instant(&thread.last_inbound_iso)? >= instant(&thread.last_outbound_iso)?
            || !addresses(&call.title, &call.suggested_action, who)
        {
            return None;
        }
        let ids = [thread.last_inbound_ref.clone(), sent.to_owned()];
        let refs = sources::observed_passages(sections, &ids);
        Some((refs.into_keys().collect::<Vec<_>>().try_into().ok()?, who))
    }

    /// Propose an existing ID only for one unambiguous reply to the same person,
    /// citing the same request and sent promise. The caller must still verify
    /// both passages against the signed, unchanged assignment before a revision.
    pub(in crate::agents::device_context) fn continuing_replies(
        &self,
        sections: &DeviceContextSections,
        prior: &[OpenLoopItem],
        result: &mut DistillOutput,
        workspace: &str,
        now: i64,
    ) -> BTreeMap<usize, [String; 2]> {
        let mut matches = BTreeMap::new();
        let mut counts = BTreeMap::<&str, usize>::new();
        for (pos, call) in result.calls_to_action.iter().enumerate() {
            let Some((pair, who)) = self.reply_pair(sections, call) else {
                continue;
            };
            let mut possible = prior.iter().filter(|item| {
                item.state.is_active()
                    && item.provenance == "source-verified"
                    && item.area.eq_ignore_ascii_case(call.area.trim())
                    && item.sub_area.eq_ignore_ascii_case(call.sub_area.trim())
                    && item.linked_task.as_ref().is_some_and(|link| {
                        link.workspace == workspace
                            && item.material_digest.as_ref() == Some(&link.evidence_hash)
                    })
                    && pair.iter().all(|hash| item.passage_digests.contains(hash))
                    && addresses(&item.title, &item.suggested_action, who)
            });
            let Some(item) = possible.next() else {
                continue;
            };
            if possible.next().is_some()
                || call
                    .prior_loop_id
                    .as_ref()
                    .is_some_and(|id| !id.is_empty() && id != &item.id)
            {
                continue;
            }
            let count = counts.entry(&item.id).or_default();
            *count = count.saturating_add(1);
            let mut closures = result
                .resolved_loop_ids
                .iter()
                .filter(|hint| hint.loop_id == item.id);
            let hint = closures.next();
            if closures.next().is_some() {
                continue;
            }
            let mut proof = hint
                .into_iter()
                .flat_map(|hint| self.completion_sources(sections, item, hint, now));
            if let Some(id) = proof.next() {
                // A new message from the original requester or a sent
                // completion can still retire the reply. Only a unique
                // third-party observation can resolve the dependency alone.
                if proof.next().is_some()
                    || !call.source_refs.contains(&id)
                    || !self.thread_directions.iter().any(|t| {
                        t.channel == "Mail"
                            && t.last_inbound_ref == id
                            && !t.counterparty.is_empty()
                            && !t.counterparty.eq_ignore_ascii_case(who)
                    })
                {
                    continue;
                }
            } else {
                // The same answer can be described again after its first
                // revision. Do not repurpose an earlier task for a different
                // job merely because the same conversation was cited.
                let evidence = sources::observed_passages(sections, &call.source_refs);
                if call.title == item.title
                    || evidence.is_empty()
                    || evidence
                        .keys()
                        .any(|key| !item.passage_digests.contains(key))
                {
                    continue;
                }
            }
            matches.insert(pos, (item, pair));
        }
        let mut required = BTreeMap::new();
        for (pos, (item, pair)) in matches {
            if counts.get(item.id.as_str()) != Some(&1) {
                continue;
            }
            let Some(call) = result.calls_to_action.get_mut(pos) else {
                continue;
            };
            result
                .resolved_loop_ids
                .retain(|hint| hint.loop_id != item.id);
            call.prior_loop_id = Some(item.id.clone());
            call.title.clone_from(&item.title);
            required.insert(pos, pair);
        }
        required
    }
}
