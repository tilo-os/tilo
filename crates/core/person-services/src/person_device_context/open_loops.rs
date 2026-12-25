//! Stateful, encrypted-at-rest Open Loops ledger for `so.tilo.assistant/assistant.context`.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use tilo_actions::remote::person_device_context::{
    CompanyBlueprintRecord, ContextSource, ExecutiveDossierRecord, MAX_OPEN_LOOPS,
    MAX_RESOLVED_LOOPS, OpenLoopItem, OpenLoopState, OpenLoopTask, OpenLoopsResult,
    OperationalBlockerItem, ResolveLoopRequest, ResolveLoopResult, Stage2SortSummaryRecord,
    StrategicPlanItem, truncate_utf8,
};

use crate::person_doc_store::short_id;

mod citations;
pub use citations::scan_src_tokens;

pub(super) const OPEN_LOOPS_BLOB_KEY: &str = "_open_loops";
pub(super) const MAX_OPEN_LOOPS_BYTES: usize = 1024 * 1024;
const MAX_AI_CHAT_SCORE_CACHE: usize = 6_000;
const PRIOR_CTA_HEADING: &str = "## Open Calls to Action";
const DIRECT_RESOLUTION: &str = "Resolved directly";
const LOOP_ID_DIGITS: usize = 10;

#[derive(Clone, Debug, Default)]
pub struct DistilledOpenLoop {
    /// A reference to an existing loop from the prior ledger. It may distinguish
    /// two corroborated matches but cannot override a conflicting subject.
    pub prior_loop_id: Option<String>,
    pub area: String,
    pub sub_area: String,
    pub title: String,
    pub state: OpenLoopState,
    pub source: String,
    pub opened_evidence: String,
    pub watch_for: String,
    pub suggested_action: String,
    pub evidence_date_iso: String,
    /// Fingerprints of the cited passages with the time each was observed.
    /// A calendar start or due date is not an observation time.
    pub passages: BTreeMap<String, Option<i64>>,
    /// Only from a signed read of the actual selection held by Tasks.
    pub accepted: Option<AcceptedMaterial>,
    pub review_at_ms: Option<i64>,
    /// Verified outgoing delivery promise, distinct from an exact check time.
    pub delivery: bool,
    pub source_refs: Vec<String>,
    pub provenance: String,
    pub whose_move: String,
    pub deadline_kind: String,
}

#[derive(Clone, Debug)]
pub struct AcceptedMaterial {
    pub task: OpenLoopTask,
    pub fingerprints: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct DistilledResolution {
    pub loop_id: String,
    pub evidence: String,
}

#[derive(Clone, Debug, Default)]
pub struct ReconciledOpenLoops {
    pub active: Vec<OpenLoopItem>,
    /// Confirmed by this pass and still eligible for a proposal. A proposal can fail
    /// to bind, so a later observation may offer the same loop again.
    pub newly_opened: Vec<OpenLoopItem>,
    /// New verified evidence for an existing task. It remains pending until that
    /// task acknowledges the evidence, even if another analysis runs meanwhile.
    pub follow_up: Vec<OpenLoopItem>,
    /// Only explicit, evidenced closures may withdraw a linked proposal.
    pub newly_resolved: Vec<OpenLoopItem>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DismissedLoopRule {
    pub area: String,
    #[serde(default)]
    pub sub_area: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub example_title: String,
    #[serde(default)]
    pub count: u32,
    #[serde(default)]
    pub last_dismissed_at_ms: i64,
}

#[derive(Clone, Debug, Default)]
pub struct DistilledPlan {
    pub scope: String,
    pub entity: String,
    pub horizon: String,
    pub title: String,
    pub status: String,
    pub target_date_iso: String,
    pub evidence: String,
    pub reality_check: String,
    pub source_refs: Vec<String>,
    pub provenance: String,
    pub deadline_kind: String,
}

#[derive(Clone, Debug, Default)]
pub struct DistilledBlocker {
    pub kind: String,
    pub scope: String,
    pub area: String,
    pub title: String,
    pub impact: String,
    pub owner_or_dependency: String,
    pub time_horizon: String,
    pub confidence: String,
    pub evidence: String,
    pub blind_spots: String,
    pub preventive_action: String,
    pub source_refs: Vec<String>,
    pub provenance: String,
    pub whose_move: String,
    pub deadline_kind: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WeeklyPulseSnapshot {
    pub captured_at_ms: i64,
    pub active_plans: u32,
    pub active_blockers: u32,
    pub predicted_blockers: u32,
    pub active_loops: u32,
    #[serde(default)]
    pub headline: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenLoopsBook {
    /// The last source withdrawal reflected in this sealed copy.
    #[serde(default)]
    pub withdrawn_through: u64,
    #[serde(default)]
    pub items: Vec<OpenLoopItem>,
    /// Private scheduler metadata. Preserve the actual deadline in the public ledger.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub preparation: BTreeMap<String, i64>,
    #[serde(default)]
    pub initialized: bool,
    #[serde(default)]
    pub dismissed_categories: Vec<DismissedLoopRule>,
    #[serde(default)]
    pub plans: Vec<StrategicPlanItem>,
    #[serde(default)]
    pub blockers: Vec<OperationalBlockerItem>,
    #[serde(default)]
    pub pulses: Vec<WeeklyPulseSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executive_dossier: Option<ExecutiveDossierRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub company_blueprint: Option<CompanyBlueprintRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sorted_universe: Option<Stage2SortSummaryRecord>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub ai_chat_decision_scores: BTreeMap<String, u8>,
}

#[must_use]
pub fn loop_fingerprint(title: &str) -> String {
    const STOP: &[&str] = &[
        "the", "a", "an", "to", "for", "of", "on", "in", "at", "by", "with", "and", "or", "your",
        "my", "this", "that", "from", "about", "still", "open", "verify", "please",
    ];
    let mut tokens: Vec<String> = title
        .split(|c: char| !c.is_alphanumeric())
        .map(str::to_ascii_lowercase)
        .filter(|t| t.len() >= 2 && !STOP.contains(&t.as_str()))
        .collect();
    tokens.sort();
    tokens.dedup();
    truncate_utf8(&tokens.join(" "), 120)
}

fn stable_loop_id(fingerprint: &str) -> String {
    let hash = blake3::hash(fingerprint.as_bytes()).to_hex();
    format!(
        "loop-{}",
        hash.as_str().get(..LOOP_ID_DIGITS).unwrap_or(hash.as_str())
    )
}

pub(crate) fn normalize_single_line(raw: &str) -> String {
    raw.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn clean_line(raw: &str, max_bytes: usize) -> String {
    truncate_utf8(&normalize_single_line(raw), max_bytes)
}

fn evidence_words<'a>(evidence: &'a str, refs: &'a [String]) -> impl Iterator<Item = &'a str> {
    evidence.split_whitespace().filter(move |word| {
        !word
            .trim_end_matches(['.', ',', ';', ':', '!', '?'])
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .is_some_and(|id| id.starts_with("src:") && refs.iter().any(|r| r == id))
    })
}

fn evidence_text(evidence: &str, refs: &[String]) -> String {
    evidence_words(evidence, refs).collect::<Vec<_>>().join(" ")
}

/// Identify the evidence that the task received. Citation positions are local to
/// a scan. Reordering those, reformatting whitespace, or refreshing the timestamp
/// should not cause another turn. Source authority is checked separately.
#[must_use]
pub fn evidence_hash(item: &OpenLoopItem) -> String {
    item.material_digest.clone().unwrap_or_else(|| {
        let text = evidence_text(&item.opened_evidence, &item.source_refs);
        blake3::hash(text.as_bytes()).to_hex().to_string()
    })
}

fn accepted_fingerprints<'a>(
    item: &OpenLoopItem,
    next: &'a DistilledOpenLoop,
) -> Option<&'a [String]> {
    let link = item.linked_task.as_ref()?;
    let saved = next.accepted.as_ref()?;
    (&saved.task == link && !saved.fingerprints.is_empty()).then_some(saved.fingerprints.as_slice())
}

/// Older assignments identify the accepted prose, not the passages. Learn
/// the original fingerprints from Tasks before merging the new observation.
/// Without that input we cannot tell a rephrasing from a missed correction.
fn recover_accepted_material(item: &mut OpenLoopItem, next: &DistilledOpenLoop) -> bool {
    let Some(link) = &item.linked_task else {
        return true;
    };
    if item.material_digest.is_some() || next.passages.is_empty() {
        return true;
    }
    let Some(accepted) = accepted_fingerprints(item, next) else {
        return false;
    };
    item.passage_digests = accepted.to_vec();
    item.material_digest = Some(link.evidence_hash.clone());
    true
}

fn prepare_observation(
    item: &mut OpenLoopItem,
    next: &DistilledOpenLoop,
    now_ms: i64,
    has_room: bool,
) -> bool {
    if item.state == OpenLoopState::Snoozed && item.snoozed_until_ms.is_some_and(|u| now_ms < u) {
        return false;
    }
    if !item.state.is_closed() {
        return recover_accepted_material(item, next);
    }
    if !has_room || !later_evidence(item, next, now_ms) {
        return false;
    }
    item.opened_at_ms = now_ms;
    item.resolved_at_ms = None;
    item.linked_proposal_id = None;
    item.linked_task = None;
    item.review_at_ms = None;
    item.material_digest = None;
    item.passage_digests.clear();
    item.resolved_evidence.clear();
    item.resolved_by.clear();
    true
}

fn already_seen(item: &OpenLoopItem, next: &DistilledOpenLoop) -> bool {
    let known = if item.material_digest.is_none() {
        accepted_fingerprints(item, next).unwrap_or(&item.passage_digests)
    } else {
        &item.passage_digests
    };
    !next.passages.is_empty() && next.passages.keys().all(|p| known.contains(p))
}

/// Keep the accepted revision intact when an older task first learns its
/// source fingerprints. After that, model phrasing is irrelevant. Omitting
/// one of several passages is not evidence of a change to any of them.
fn record_passages(item: &mut OpenLoopItem, next: &DistilledOpenLoop) {
    let delivered = item
        .linked_task
        .as_ref()
        .is_some_and(|link| item.material_digest.as_deref() == Some(link.evidence_hash.as_str()));
    if next.passages.is_empty()
        || (already_seen(item, next)
            && (next.passages.len() == item.passage_digests.len() || delivered))
    {
        return;
    }
    let mut hash = blake3::Hasher::new();
    for fingerprint in next.passages.keys() {
        hash.update(fingerprint.as_bytes());
        hash.update(&[0]);
    }
    item.material_digest = Some(hash.finalize().to_hex().to_string());
    item.passage_digests = next.passages.keys().cloned().collect();
}

fn draftable(item: &OpenLoopItem) -> bool {
    item.state == OpenLoopState::Open
        && item.linked_proposal_id.is_none()
        && item.provenance == "source-verified"
        && item.source_refs.iter().any(|r| !r.trim().is_empty())
        && evidence_words(&item.opened_evidence, &item.source_refs)
            .next()
            .is_some()
        && !matches!(
            item.whose_move.as_str(),
            "closed" | "counterparty-owes-reply"
        )
}

/// A person's ledger spans workspaces. A task address belongs to just one.
pub(super) fn scope_link(item: &mut OpenLoopItem, workspace: Option<&str>) {
    if item
        .linked_task
        .as_ref()
        .is_some_and(|task| Some(task.workspace.as_str()) != workspace)
    {
        item.linked_task = None;
    }
}

fn titles_match(left: &str, right: &str) -> bool {
    let (lf, rf) = (loop_fingerprint(left), loop_fingerprint(right));
    if lf.is_empty() || rf.is_empty() {
        return false;
    }
    if lf == rf {
        return true;
    }
    let (lt, rt): (HashSet<&str>, HashSet<&str>) = (
        lf.split_whitespace().collect(),
        rf.split_whitespace().collect(),
    );
    let (shared, min_len, union) = (
        lt.intersection(&rt).count(),
        lt.len().min(rt.len()),
        lt.union(&rt).count(),
    );
    (min_len >= 2 && shared == min_len)
        || (shared >= 2 && shared.saturating_mul(5) >= union.saturating_mul(3))
}

/// Keep word order, recipients, single-letter names and numbers. The sorted
/// search fingerprint can give two opposing requests the same value.
fn subject(title: &str) -> Vec<String> {
    let mut words = title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .peekable();
    let mut parts = Vec::new();
    while let Some(word) = words.next() {
        match word.as_str() {
            "the" | "please" | "still" | "overdue" => {}
            "past" if words.next_if(|next| next == "due").is_some() => {}
            _ => parts.push(word),
        }
    }
    parts
}

fn shares_phrase(left: &[String], right: &[String]) -> bool {
    left.windows(4)
        .any(|phrase| right.windows(4).any(|other| phrase == other))
}

fn restates_closure(old: &[String], new: &[String], cites_closure: bool) -> bool {
    if old.first() != new.first() {
        // Two different actions on exactly the same object are separate work.
        return cites_closure && old.get(1..) != new.get(1..) && shares_phrase(old, new);
    }
    // Dropping a modifier preserves order. Substituting a different object
    // (or person) does not, even if the rest of the title is identical.
    let (short, long) = if old.len() < new.len() {
        (old, new)
    } else {
        (new, old)
    };
    let mut remaining = long.iter();
    short.len() >= 4 && short.iter().all(|word| remaining.any(|w| w == word))
}

/// Keep the entire ordered request, including recipients. At most one word
/// may introduce it. A trailing qualifier must already have been evidenced.
fn expanded_request(short: &[String], long: &[String], evidence: &[String]) -> bool {
    if short.len() < 4 || short.len() >= long.len() || long.len() > short.len().saturating_mul(2) {
        return false;
    }
    let skip = usize::from(short.first() != long.first());
    let Some((request, extra)) = long
        .get(skip..)
        .and_then(|rest| rest.split_at_checked(short.len()))
    else {
        return false;
    };
    short
        .iter()
        .zip(request)
        .all(|(a, b)| a == b || matches!((a.as_str(), b.as_str()), ("for", "to") | ("to", "for")))
        && match extra {
            [] => true,
            [link, context @ ..] => {
                link != "to"
                    && context.len() >= 2
                    && context.iter().all(|word| evidence.contains(word))
            }
        }
}

/// Closing evidence can contradict a paraphrase that would be too imprecise
/// to send to an active worker. Protect named parties and their direction.
fn same_parties(left: &str, right: &str) -> bool {
    fn parties(title: &str) -> Vec<String> {
        let mut next_party = false;
        title
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .skip(1)
            .filter_map(|word| {
                let role = matches!(word, "to" | "for" | "from" | "with" | "by");
                let keep = role || next_party || word.starts_with(char::is_uppercase);
                next_party = role;
                keep.then(|| word.to_lowercase())
            })
            .collect()
    }
    parties(left) == parties(right)
}

fn matching_constraints(old: &[String], new: &[String]) -> bool {
    fn constraints(words: &[String]) -> impl Iterator<Item = &str> {
        words.iter().map(String::as_str).filter(|word| {
            word.contains(char::is_numeric)
                || matches!(*word, "and" | "or" | "not" | "never" | "without" | "from")
        })
    }
    constraints(old).eq(constraints(new))
}

fn domain(area: &str, sub_area: &str) -> String {
    area.split('/')
        .chain(sub_area.split('/'))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join("/")
}

fn unqualified(scope: &str) -> Option<&str> {
    scope
        .strip_prefix("work/")
        .or_else(|| scope.strip_prefix("personal/"))
}

/// Some scans omit the top-level category. Explicitly different categories must
/// stay separate, including after a previous scan omitted the category.
fn same_domain(left: &str, right: &str) -> bool {
    match (unqualified(left), unqualified(right)) {
        (Some(l), None) => l == right,
        (None, Some(r)) => left == r,
        _ => left == right,
    }
}

enum LoopMatch {
    New,
    Existing(usize),
    Ambiguous,
}

pub(super) fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year).saturating_sub(i64::from(month <= 2));
    let era = if y >= 0 { y } else { y.saturating_sub(399) } / 400;
    let yoe = y.saturating_sub(era.saturating_mul(400));
    let m = i64::from(month);
    let doy = (153_i64
        .saturating_mul(m.saturating_add(if m > 2 { -3 } else { 9 }))
        .saturating_add(2))
        / 5;
    let doy = doy.saturating_add(i64::from(day)).saturating_sub(1);
    let doe = yoe
        .saturating_mul(365)
        .saturating_add(yoe / 4)
        .saturating_sub(yoe / 100)
        .saturating_add(doy);
    era.saturating_mul(146_097)
        .saturating_add(doe)
        .saturating_sub(719_468)
}

pub(crate) fn civil_from_days(days: i64) -> (i64, u64, u64) {
    let z = days.saturating_add(719_468);
    let era = if z >= 0 { z } else { z.saturating_sub(146_096) } / 146_097;
    let doe = u64::try_from(z.saturating_sub(era.saturating_mul(146_097))).unwrap_or(0);
    let yoe = (doe
        .saturating_sub(doe / 1460)
        .saturating_add(doe / 36_524)
        .saturating_sub(doe / 146_096))
        / 365;
    let doy = doe.saturating_sub(
        yoe.saturating_mul(365)
            .saturating_add(yoe / 4)
            .saturating_sub(yoe / 100),
    );
    let mp = (doy.saturating_mul(5).saturating_add(2)) / 153;
    let d = doy
        .saturating_sub((mp.saturating_mul(153).saturating_add(2)) / 5)
        .saturating_add(1);
    let m = if mp < 10 {
        mp.saturating_add(3)
    } else {
        mp.saturating_sub(9)
    };
    (
        i64::try_from(yoe)
            .unwrap_or(0)
            .saturating_add(era.saturating_mul(400))
            .saturating_add(i64::from(m <= 2)),
        m,
        d,
    )
}

pub(crate) fn parse_iso_day(raw: &str) -> Option<i64> {
    let mut parts = raw.trim().get(..10)?.split('-');
    let (year, month, day): (i32, u32, u32) = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    if !(1970..=2200).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let days = days_from_civil(year, month, day);
    (civil_from_days(days) == (i64::from(year), u64::from(month), u64::from(day))).then_some(days)
}

/// The host supplies canonical UTC timestamps from cited observations. Older
/// records with only a day can never prove a change on the day of closure.
fn later_evidence(item: &OpenLoopItem, cand: &DistilledOpenLoop, now_ms: i64) -> bool {
    item.resolved_at_ms
        .is_some_and(|at| evidence_after(item, cand, at, now_ms))
}

// Reserve five minutes for private preparation, or half the remaining
// window for a short promise. Re-reading the same promise cannot slide it.
fn update_preparation(
    preparation: &mut BTreeMap<String, i64>,
    ex: &mut OpenLoopItem,
    cand: &DistilledOpenLoop,
    now_ms: i64,
) -> bool {
    let preparing = cand.delivery
        && cand.review_at_ms == ex.review_at_ms
        && preparation.get(&ex.id).is_some_and(|at| *at <= now_ms)
        && cand.passages.keys().any(|p| ex.passage_digests.contains(p));
    apply_review_time(ex, cand, now_ms);
    if preparing && ex.state == OpenLoopState::WaitingOnOther {
        ex.state = OpenLoopState::Open;
    }
    if cand.review_at_ms.is_some() {
        preparation.remove(&ex.id);
        if let Some(at) = preparation_time(ex, cand) {
            preparation.insert(ex.id.clone(), at);
        }
    }
    preparing
}

fn preparation_time(item: &OpenLoopItem, next: &DistilledOpenLoop) -> Option<i64> {
    let due = next.review_at_ms?;
    let lead = (due.saturating_sub(item.opened_at_ms) / 2).clamp(0, 300_000);
    next.delivery.then(|| due.saturating_sub(lead))
}

/// A routine restatement cannot wake a promise early. New evidence can
/// make real work possible before the scheduled update.
fn apply_review_time(item: &mut OpenLoopItem, next: &DistilledOpenLoop, now_ms: i64) {
    if item.review_at_ms.is_some_and(|at| at > now_ms)
        && next.review_at_ms.is_none()
        && next.state == OpenLoopState::Open
        && !evidence_after(item, next, item.last_verified_at_ms, now_ms)
    {
        item.state = OpenLoopState::WaitingOnOther;
        return;
    }
    if next.review_at_ms.is_some()
        || next.state != OpenLoopState::WaitingOnOther
        || item.state == OpenLoopState::Open
    {
        item.review_at_ms = next.review_at_ms;
    }
    item.state = next.state;
}

fn evidence_after(
    item: &OpenLoopItem,
    cand: &DistilledOpenLoop,
    after_ms: i64,
    now_ms: i64,
) -> bool {
    let date = cand.evidence_date_iso.trim();
    if date.len() == 10 && item.passage_digests.is_empty() && cand.passages.is_empty() {
        // Older observations record only the day. They cannot establish
        // that anything changed on the same day as the decision.
        return parse_iso_day(date).is_some_and(|day| {
            day > after_ms.div_euclid(86_400_000) && day <= now_ms.div_euclid(86_400_000)
        });
    }
    let mut words = evidence_words(&cand.opened_evidence, &cand.source_refs).peekable();
    if cand.provenance != "source-verified"
        || !cand.source_refs.iter().any(|id| id.starts_with("src:"))
        || words.peek().is_none()
    {
        return false;
    }
    if !item.passage_digests.is_empty() {
        // A new fetch time on old text cannot lend its date to an older edit.
        return cand.passages.iter().any(|(digest, at)| {
            !item.passage_digests.contains(digest)
                && at.is_some_and(|at| after_ms < at && at <= now_ms)
        });
    }
    if parse_iso_day(date).is_none()
        || words.eq(evidence_words(&item.opened_evidence, &item.source_refs))
        || date.get(10..11) != Some("T")
        || date.get(13..14) != Some(":")
        || date.get(16..17) != Some(":")
    {
        return false;
    }
    let Some(at) = super::parse_iso_utc_epoch_ms(date) else {
        return false;
    };
    let Some(suffix) = date.get(19..).and_then(|s| s.strip_suffix('Z')) else {
        return false;
    };
    let ms = match suffix.strip_prefix('.') {
        None if suffix.is_empty() => 0,
        Some(digits) if !digits.is_empty() && digits.bytes().all(|d| d.is_ascii_digit()) => {
            digits.bytes().chain([b'0'; 2]).take(3).fold(0_i64, |n, d| {
                n.saturating_mul(10)
                    .saturating_add(i64::from(d.saturating_sub(b'0')))
            })
        }
        _ => return false,
    };
    let observed = at.saturating_add(ms);
    after_ms < observed && observed <= now_ms
}

fn close_item(
    item: &mut OpenLoopItem,
    state: OpenLoopState,
    now_ms: i64,
    actor: &str,
    evidence: &str,
    default_ev: &str,
) {
    (item.state, item.updated_at_ms, item.last_verified_at_ms) = (state, now_ms, now_ms);
    if state.is_closed() {
        item.resolved_at_ms = Some(now_ms);
        item.review_at_ms = None;
    }
    let replaces_analysis = item.resolved_by == "distillation" && actor != "distillation";
    item.resolved_by = clean_line(actor, 64);
    if !evidence.is_empty() {
        evidence.clone_into(&mut item.resolved_evidence);
    } else if item.resolved_evidence.is_empty() || replaces_analysis {
        default_ev.clone_into(&mut item.resolved_evidence);
    }
}

fn apply_non_empty(dst: &mut String, src: String) {
    if !src.is_empty() {
        *dst = src;
    }
}

const fn state_rank(state: OpenLoopState) -> u8 {
    match state {
        OpenLoopState::Open => 0,
        OpenLoopState::WaitingOnOther => 1,
        OpenLoopState::NeedsVerification => 2,
        OpenLoopState::Snoozed => 3,
        OpenLoopState::Resolved => 4,
        OpenLoopState::Dismissed => 5,
    }
}

impl OpenLoopsBook {
    /// Mixed reports have no field-level provenance. Keep separately evidenced
    /// observations and the person's explicit decisions. A missing citation is
    /// never proof that the model did not use a withdrawn source.
    pub(super) fn retire_sources(&mut self, retired: &BTreeMap<ContextSource, u64>) {
        let removed: BTreeSet<_> = retired
            .iter()
            .filter_map(|(&source, &at)| (at > self.withdrawn_through).then_some(source))
            .collect();
        if removed.is_empty() {
            return;
        }
        self.withdrawn_through = retired.values().copied().max().unwrap_or_default();
        let independent = |refs: &[String]| {
            !refs.is_empty()
                && refs.iter().all(|reference| {
                    // These are the canonical raw reference kinds issued by the
                    // distillation audit. A profile may contain mixed-source reports.
                    let Some(raw) = reference.strip_prefix("src:") else {
                        return false;
                    };
                    let source = match raw.split('-').next() {
                        Some("mcp") => return true,
                        Some("wallet") => ContextSource::Profile,
                        Some("contact") => ContextSource::Contacts,
                        Some("cal") => ContextSource::Calendar,
                        Some("rem") => ContextSource::Reminders,
                        Some("msg") => ContextSource::Messages,
                        Some("note") => ContextSource::Notes,
                        Some("mail") => ContextSource::Mail,
                        Some("browsing") => ContextSource::Browsing,
                        Some("apps") => ContextSource::Apps,
                        Some("file" | "ai") => ContextSource::Files,
                        _ => return false,
                    };
                    !removed.contains(&source)
                })
        };
        self.items.retain_mut(|item| {
            // A completion can rely on a different source than the opening.
            // Older clipped evidence with no recoverable references is unknown.
            if independent(&item.source_refs)
                && (item.resolved_by != "distillation"
                    || independent(&scan_src_tokens(&item.resolved_evidence)))
            {
                return true;
            }
            if item.resolved_by.is_empty() || item.resolved_by == "distillation" {
                return false;
            }
            // Respect an explicit closure, dismissal or snooze. Its original
            // evidence and the model's proposed next steps are no longer usable.
            item.opened_evidence.clear();
            item.material_digest = None;
            item.passage_digests.clear();
            item.suggested_action.clear();
            item.watch_for.clear();
            item.source_refs.clear();
            item.evidence_date_iso.clear();
            item.review_at_ms = None;
            item.provenance.clear();
            item.linked_task = None;
            item.whose_move.clear();
            item.deadline_kind.clear();
            true
        });
        self.plans.retain(|plan| independent(&plan.source_refs));
        self.blockers
            .retain(|blocker| independent(&blocker.source_refs));
        self.pulses.clear();
        self.executive_dossier = None;
        self.company_blueprint = None;
        self.sorted_universe = None;
        if removed.contains(&ContextSource::Files) {
            self.ai_chat_decision_scores.clear();
        }
    }

    pub fn wake_expired_snoozes(&mut self, now_ms: i64) {
        for item in &mut self.items {
            if item.state == OpenLoopState::Snoozed
                && item.snoozed_until_ms.is_some_and(|u| now_ms >= u)
            {
                (item.state, item.snoozed_until_ms, item.updated_at_ms) =
                    (OpenLoopState::Open, None, now_ms);
                item.review_at_ms = None;
            }
        }
    }

    #[must_use]
    pub fn view(&self, include_closed: bool, now_ms: i64) -> OpenLoopsResult {
        let (mut active, mut closed) = (Vec::new(), Vec::new());
        for item in &self.items {
            let snoozed_now = item.state == OpenLoopState::Snoozed
                && item.snoozed_until_ms.is_some_and(|u| now_ms < u);
            if !snoozed_now && (item.state.is_active() || item.state == OpenLoopState::Snoozed) {
                active.push(item.clone());
            } else if include_closed {
                closed.push(item.clone());
            }
        }
        active.sort_by(|l, r| {
            state_rank(l.state)
                .cmp(&state_rank(r.state))
                .then_with(|| r.updated_at_ms.cmp(&l.updated_at_ms))
        });
        closed.sort_by_key(|item| std::cmp::Reverse(item.updated_at_ms));
        OpenLoopsResult {
            active,
            closed,
            plans: self.plans.clone(),
            blockers: self.blockers.clone(),
            executive_dossier: self.executive_dossier.clone(),
            company_blueprint: self.company_blueprint.clone(),
            sorted_universe: self.sorted_universe.clone(),
        }
    }

    pub fn reconcile_executive_intelligence(
        &mut self,
        sorted_universe: Option<Stage2SortSummaryRecord>,
        company_blueprint: Option<CompanyBlueprintRecord>,
        executive_dossier: Option<ExecutiveDossierRecord>,
    ) {
        if let Some(s) = sorted_universe {
            self.sorted_universe = Some(s);
        }
        if let Some(c) = company_blueprint {
            self.company_blueprint = Some(c);
        }
        if let Some(d) = executive_dossier {
            self.executive_dossier = Some(d);
        }
    }

    pub fn merge_ai_chat_decision_scores(&mut self, incoming: &BTreeMap<String, u8>) {
        if incoming.is_empty() {
            return;
        }
        for (hash, &pct) in incoming {
            if !hash.is_empty() {
                self.ai_chat_decision_scores
                    .insert(truncate_utf8(hash, 80), pct.min(100));
            }
        }
        while self.ai_chat_decision_scores.len() > MAX_AI_CHAT_SCORE_CACHE {
            let Some(first_key) = self.ai_chat_decision_scores.keys().next().cloned() else {
                break;
            };
            self.ai_chat_decision_scores.remove(&first_key);
        }
    }

    #[allow(
        clippy::too_many_lines,
        reason = "reconciles plans, blockers, and pulse snapshots together"
    )]
    pub fn reconcile_operational_intel(
        &mut self,
        incoming_plans: &[DistilledPlan],
        incoming_blockers: &[DistilledBlocker],
        pulse_headline: &str,
        now_ms: i64,
    ) {
        let norm_scope = |s: &str| {
            if s.trim().eq_ignore_ascii_case("personal") {
                "personal"
            } else {
                "work"
            }
            .to_owned()
        };
        let prev_plans = std::mem::take(&mut self.plans);
        self.plans = incoming_plans
            .iter()
            .take(24)
            .filter_map(|p| {
                let title = clean_line(&p.title, 140);
                let fp = loop_fingerprint(&title);
                if title.is_empty() || fp.is_empty() {
                    return None;
                }
                let ex = prev_plans
                    .iter()
                    .find(|e| e.fingerprint == fp || titles_match(&e.title, &title));
                let horizon = match p.horizon.trim().to_ascii_lowercase().as_str() {
                    "long-term" | "long" => "long-term",
                    "medium-term" | "medium" => "medium-term",
                    _ => "short-term",
                }
                .to_owned();
                let status_raw = p.status.trim().to_ascii_lowercase();
                let status = if matches!(
                    status_raw.as_str(),
                    "on-track" | "drifting" | "at-risk" | "blocked" | "completed"
                ) {
                    status_raw
                } else {
                    "on-track".to_owned()
                };
                Some(StrategicPlanItem {
                    id: ex.map_or_else(
                        || format!("plan-{}", stable_loop_id(&fp).trim_start_matches("loop-")),
                        |e| e.id.clone(),
                    ),
                    fingerprint: fp,
                    scope: norm_scope(&p.scope),
                    entity: clean_line(&p.entity, 64),
                    horizon,
                    title,
                    status,
                    target_date_iso: clean_line(&p.target_date_iso, 32),
                    evidence: clean_line(&p.evidence, 220),
                    reality_check: clean_line(&p.reality_check, 220),
                    first_seen_at_ms: ex.map_or(now_ms, |e| e.first_seen_at_ms),
                    updated_at_ms: now_ms,
                    source_refs: p.source_refs.clone(),
                    provenance: clean_line(&p.provenance, 32),
                    deadline_kind: clean_line(&p.deadline_kind, 32),
                })
            })
            .collect();

        let prev_blockers = std::mem::take(&mut self.blockers);
        self.blockers = incoming_blockers
            .iter()
            .take(20)
            .filter_map(|b| {
                let title = clean_line(&b.title, 140);
                let fp = loop_fingerprint(&title);
                if title.is_empty() || fp.is_empty() {
                    return None;
                }
                let ex = prev_blockers
                    .iter()
                    .find(|e| e.fingerprint == fp || titles_match(&e.title, &title));
                let kind = match b.kind.trim().to_ascii_lowercase().as_str() {
                    "predicted" | "emerging" | "future" | "risk" => "predicted",
                    _ => "current",
                }
                .to_owned();
                let conf_raw = b.confidence.trim().to_ascii_lowercase();
                let confidence = if matches!(conf_raw.as_str(), "high" | "medium" | "low") {
                    conf_raw
                } else {
                    "medium".to_owned()
                };
                Some(OperationalBlockerItem {
                    id: ex.map_or_else(
                        || format!("blk-{}", stable_loop_id(&fp).trim_start_matches("loop-")),
                        |e| e.id.clone(),
                    ),
                    fingerprint: fp,
                    kind,
                    scope: norm_scope(&b.scope),
                    area: clean_line(&b.area, 64),
                    title,
                    impact: clean_line(&b.impact, 200),
                    owner_or_dependency: clean_line(&b.owner_or_dependency, 100),
                    time_horizon: clean_line(&b.time_horizon, 48),
                    confidence,
                    evidence: clean_line(&b.evidence, 240),
                    blind_spots: clean_line(&b.blind_spots, 200),
                    preventive_action: clean_line(&b.preventive_action, 180),
                    first_seen_at_ms: ex.map_or(now_ms, |e| e.first_seen_at_ms),
                    updated_at_ms: now_ms,
                    source_refs: b.source_refs.clone(),
                    provenance: clean_line(&b.provenance, 32),
                    whose_move: clean_line(&b.whose_move, 32),
                    deadline_kind: clean_line(&b.deadline_kind, 32),
                })
            })
            .collect();

        let count_u32 = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        let snap = WeeklyPulseSnapshot {
            captured_at_ms: now_ms,
            active_plans: count_u32(
                self.plans
                    .iter()
                    .filter(|p| p.status != "completed")
                    .count(),
            ),
            active_blockers: count_u32(
                self.blockers.iter().filter(|b| b.kind == "current").count(),
            ),
            predicted_blockers: count_u32(
                self.blockers
                    .iter()
                    .filter(|b| b.kind == "predicted")
                    .count(),
            ),
            active_loops: count_u32(self.items.iter().filter(|it| it.state.is_active()).count()),
            headline: clean_line(pulse_headline, 240),
        };
        if self
            .pulses
            .last()
            .is_none_or(|p| now_ms.saturating_sub(p.captured_at_ms) >= 6 * 86_400_000)
        {
            self.pulses.push(snap);
            if self.pulses.len() > 8 {
                self.pulses.drain(..self.pulses.len().saturating_sub(8));
            }
        } else if let Some(last) = self.pulses.last_mut() {
            *last = snap;
        }
    }

    /// Snoozing a commitment must reserve its place for when it wakes. Limit admission
    /// instead of evicting older commitments when a new, incomplete scan fills the book.
    fn has_room(&self) -> bool {
        self.items.iter().filter(|it| !it.state.is_closed()).count() < MAX_OPEN_LOOPS
    }

    /// Only used when the ordered title has no match. References are positions
    /// within one scan, so require corroborating evidence and either a named
    /// prior loop or multiple citations. A looser closure match only stops replay.
    fn paraphrase_index(
        &self,
        candidate: &DistilledOpenLoop,
        words: &[String],
        scope: &str,
        now_ms: i64,
    ) -> LoopMatch {
        if candidate.provenance != "source-verified" || words.len() < 4 {
            return LoopMatch::New;
        }
        let refs: BTreeSet<_> = candidate
            .source_refs
            .iter()
            .filter(|id| id.starts_with("src:"))
            .collect();
        if refs.is_empty() {
            return LoopMatch::New;
        }
        let after = subject(&evidence_text(
            &candidate.opened_evidence,
            &candidate.source_refs,
        ));
        let mut found = LoopMatch::New;
        for (index, item) in self.items.iter().enumerate() {
            if item.provenance != "source-verified"
                || !same_domain(&domain(&item.area, &item.sub_area), scope)
            {
                continue;
            }
            let named = candidate.prior_loop_id.as_deref() == Some(item.id.as_str());
            let closing_ref = |id: &str| {
                item.state.is_closed() && item.resolved_evidence.contains(&format!("[{id}]"))
            };
            let shared = refs
                .iter()
                .filter(|id| item.source_refs.contains(id))
                .count();
            if shared == 0
                || (shared < 2
                    && !named
                    && !refs
                        .iter()
                        .any(|id| !item.source_refs.contains(id) && closing_ref(id)))
            {
                continue;
            }
            let old = subject(&item.title);
            if !matching_constraints(&old, words) {
                continue;
            }
            let closed = item.state.is_closed() || item.state == OpenLoopState::Snoozed;
            if closed && later_evidence(item, candidate, now_ms) {
                // A genuinely new episode must not inherit a task by paraphrase.
                continue;
            }
            let restated = (closed || named)
                && restates_closure(&old, words, refs.iter().any(|id| closing_ref(id)))
                && same_parties(&item.title, &candidate.title);
            if closed && restated {
                return LoopMatch::Ambiguous;
            }
            let before = subject(&evidence_text(&item.opened_evidence, &item.source_refs));
            if !(restated
                || expanded_request(&old, words, &before)
                || expanded_request(words, &old, &after))
                || !shares_phrase(&before, &after)
            {
                continue;
            }
            if closed
                || item.linked_proposal_id.is_some()
                || !item.resolved_by.is_empty()
                || !matches!(found, LoopMatch::New)
                || (candidate.prior_loop_id.is_some() && !named)
            {
                return LoopMatch::Ambiguous;
            }
            found = LoopMatch::Existing(index);
        }
        found
    }

    /// The source label is model-written prose. A change to that label needs
    /// corroboration by the same evidence. A citation alone is only a position
    /// in a scan, so it cannot establish identity without a matching subject.
    fn candidate_index(
        &self,
        candidate: &DistilledOpenLoop,
        title: &str,
        area: &str,
        sub_area: &str,
        source: &str,
        now_ms: i64,
    ) -> LoopMatch {
        let words = subject(title);
        if words.is_empty() {
            return LoopMatch::Ambiguous;
        }
        let scope = domain(area, sub_area);
        let prior = candidate
            .prior_loop_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty());
        let mut found = LoopMatch::New;
        for (index, item) in self.items.iter().enumerate() {
            if subject(&item.title) != words {
                continue;
            }
            let prior_scope = domain(&item.area, &item.sub_area);
            let exact = prior_scope == scope && item.source.eq_ignore_ascii_case(source);
            let verified =
                item.provenance == "source-verified" && candidate.provenance == "source-verified";
            let cited = verified
                && (candidate
                    .passages
                    .keys()
                    .any(|p| item.passage_digests.contains(p))
                    || candidate.source_refs.iter().any(|id| {
                        id.starts_with("src:")
                            && (item.source_refs.contains(id)
                                || (item.state.is_closed()
                                    && item.resolved_evidence.contains(&format!("[{id}]"))))
                    }));
            let repeated = verified
                && (already_seen(item, candidate)
                    || evidence_words(&item.opened_evidence, &item.source_refs)
                        .next()
                        .is_some()
                        && evidence_words(&item.opened_evidence, &item.source_refs).eq(
                            evidence_words(&candidate.opened_evidence, &candidate.source_refs),
                        ));
            // A person can close an item by title before its first observation.
            let compatible = exact || ((cited || repeated) && same_domain(&prior_scope, &scope));
            if item.source != DIRECT_RESOLUTION && !compatible {
                continue;
            }
            if (cited || repeated) && prior == Some(item.id.as_str()) {
                return LoopMatch::Existing(index);
            }
            // A complete turnover of citations can be renumbering, or a different
            // request with the same generic name. Avoid steering a bound task on
            // that basis alone. Unchanged evidence can safely retain its identity.
            if exact
                && verified
                && !cited
                && !item.state.is_closed()
                && item.linked_task.is_some()
                && !candidate.source_refs.is_empty()
                && !repeated
            {
                found = LoopMatch::Ambiguous;
                continue;
            }
            found = match found {
                LoopMatch::New => LoopMatch::Existing(index),
                _ => LoopMatch::Ambiguous,
            };
        }
        if prior.is_some() && matches!(found, LoopMatch::Existing(_)) {
            return LoopMatch::Ambiguous;
        }
        if matches!(found, LoopMatch::New) {
            return self.paraphrase_index(candidate, &words, &scope, now_ms);
        }
        found
    }

    fn merge_distilled_candidate(
        &mut self,
        cand: &DistilledOpenLoop,
        now_ms: i64,
        matched: &mut HashSet<String>,
    ) {
        if !cand.state.is_active() {
            return;
        }
        let title = clean_line(&cand.title, 140);
        let fp = loop_fingerprint(&title);
        if title.is_empty() || fp.is_empty() {
            return;
        }
        let area = match clean_line(&cand.area, 64) {
            a if a.is_empty() => "Personal".to_owned(),
            a => a,
        };
        let (sub_area, source) = (clean_line(&cand.sub_area, 48), clean_line(&cand.source, 80));
        let (opened_evidence, watch_for) = (
            clean_line(&cand.opened_evidence, 240),
            clean_line(&cand.watch_for, 160),
        );
        let (suggested_action, evidence_date_iso) = (
            clean_line(&cand.suggested_action, 140),
            clean_line(&cand.evidence_date_iso, 32),
        );

        let has_room = self.has_room();
        let existing = match self.candidate_index(cand, &title, &area, &sub_area, &source, now_ms) {
            LoopMatch::Existing(idx) => self.items.get_mut(idx),
            LoopMatch::Ambiguous => return,
            LoopMatch::New => None,
        };
        if let Some(ex) = existing {
            if !prepare_observation(ex, cand, now_ms, has_room) {
                return;
            }
            if unqualified(&domain(&ex.area, &ex.sub_area)).is_none() {
                (ex.area, ex.sub_area) = (area, sub_area);
            }
            let preparing = update_preparation(&mut self.preparation, ex, cand, now_ms);
            if ex.linked_task.is_none() {
                ex.title = title;
            }
            apply_non_empty(&mut ex.source, source);
            // An observation cannot borrow a previous citation or its verification
            // status. These three fields describe one piece of evidence.
            ex.opened_evidence = opened_evidence;
            ex.source_refs.clone_from(&cand.source_refs);
            record_passages(ex, cand);
            ex.provenance = clean_line(&cand.provenance, 32);
            apply_non_empty(&mut ex.watch_for, watch_for);
            ex.suggested_action = suggested_action;
            apply_non_empty(&mut ex.evidence_date_iso, evidence_date_iso);
            if preparing {
                "principal-owes-reply".clone_into(&mut ex.whose_move);
            } else {
                apply_non_empty(&mut ex.whose_move, clean_line(&cand.whose_move, 32));
            }
            apply_non_empty(&mut ex.deadline_kind, clean_line(&cand.deadline_kind, 32));
            (ex.updated_at_ms, ex.last_verified_at_ms) = (now_ms, now_ms);
            matched.insert(ex.id.clone());
        } else if has_room {
            let mut id = stable_loop_id(&fp);
            if self.items.iter().any(|it| it.id == id) {
                id = short_id("loop-", LOOP_ID_DIGITS);
            }
            let mut item = OpenLoopItem {
                id,
                fingerprint: fp,
                area,
                sub_area,
                title,
                state: cand.state,
                source,
                opened_evidence,
                watch_for,
                suggested_action,
                evidence_date_iso,
                opened_at_ms: now_ms,
                updated_at_ms: now_ms,
                last_verified_at_ms: now_ms,
                resolved_at_ms: None,
                resolved_evidence: String::new(),
                resolved_by: String::new(),
                snoozed_until_ms: None,
                review_at_ms: cand.review_at_ms,
                linked_proposal_id: None,
                linked_task: None,
                material_digest: None,
                passage_digests: Vec::new(),
                source_refs: cand.source_refs.clone(),
                provenance: clean_line(&cand.provenance, 32),
                whose_move: clean_line(&cand.whose_move, 32),
                deadline_kind: clean_line(&cand.deadline_kind, 32),
            };
            if let Some(at) = preparation_time(&item, cand) {
                self.preparation.insert(item.id.clone(), at);
            }
            record_passages(&mut item, cand);
            matched.insert(item.id.clone());
            self.items.push(item);
        }
    }

    pub fn reconcile_distillation(
        &mut self,
        incoming: &[DistilledOpenLoop],
        explicit_resolved: &[DistilledResolution],
        now_ms: i64,
    ) -> ReconciledOpenLoops {
        self.initialized = true;
        self.wake_expired_snoozes(now_ms);
        let mut newly_resolved = Vec::new();

        let mut explicit_map = BTreeMap::<String, String>::new();
        for hint in explicit_resolved {
            let key = hint.loop_id.trim().to_ascii_lowercase();
            if !key.is_empty() && !hint.evidence.trim().is_empty() {
                let text = explicit_map.entry(key).or_default();
                text.push(' ');
                text.push_str(&hint.evidence);
            }
        }
        for item in &mut self.items {
            if item.state.is_active()
                && let Some(raw) = explicit_map.get(&item.id.to_ascii_lowercase())
                && let Some(evidence) = citations::completion(raw)
            {
                close_item(
                    item,
                    OpenLoopState::Resolved,
                    now_ms,
                    "distillation",
                    &evidence,
                    "Verified completed in newer evidence.",
                );
                newly_resolved.push(item.clone());
            }
        }
        let mut matched = HashSet::new();
        for cand in incoming {
            self.merge_distilled_candidate(cand, now_ms, &mut matched);
        }
        // A distillation is a bounded set of observations. A source can be unavailable,
        // a scan truncated, or a model silent about a still-active commitment. Keep its
        // evidence, age and proposal binding intact until a later check settles it.
        for item in &mut self.items {
            if item.state.is_active() && !matched.contains(&item.id) {
                item.state = OpenLoopState::NeedsVerification;
            }
        }
        self.trim();
        let active = self.view(false, now_ms).active;
        let (mut newly_opened, mut follow_up) = (Vec::new(), Vec::new());
        for item in &active {
            if !matched.contains(&item.id) || item.linked_proposal_id.is_some() {
                continue;
            }
            match &item.linked_task {
                None => newly_opened.push(item.clone()),
                Some(task) if draftable(item) && task.evidence_hash != evidence_hash(item) => {
                    follow_up.push(item.clone());
                }
                Some(_) => {}
            }
        }
        ReconciledOpenLoops {
            active,
            newly_opened,
            follow_up,
            newly_resolved,
        }
    }

    /// IDs are definitive. A description is useful only if it identifies one obligation.
    fn resolution_index(&self, raw_ref: &str) -> Result<Option<usize>, String> {
        if let Some(i) = self
            .items
            .iter()
            .position(|it| it.id.eq_ignore_ascii_case(raw_ref))
        {
            return Ok(Some(i));
        }
        if raw_ref
            .to_ascii_lowercase()
            .strip_prefix("loop-")
            .is_some_and(|id| {
                id.len() == LOOP_ID_DIGITS && id.bytes().all(|b| b.is_ascii_hexdigit())
            })
        {
            return Err("That commitment is no longer available.".to_owned());
        }
        let words = subject(raw_ref);
        let mut matches = self.items.iter().enumerate().filter(|(_, it)| {
            it.title.eq_ignore_ascii_case(raw_ref)
                || (!words.is_empty() && subject(&it.title) == words)
        });
        let first = matches.next().map(|(idx, _)| idx);
        if matches.next().is_some() {
            return Err("Several commitments match. Use the loop id to select one.".to_owned());
        }
        Ok(first)
    }

    pub fn resolve(
        &mut self,
        req: &ResolveLoopRequest,
        actor: &str,
        now_ms: i64,
    ) -> Result<ResolveLoopResult, String> {
        let raw_ref = req.loop_ref.trim();
        if raw_ref.is_empty() {
            return Err("Give the loop id or title to resolve.".to_owned());
        }
        let bad_status = || "Use status \"resolved\", \"dismissed\", or \"snoozed\".".to_owned();
        let target_state = match req.status.as_deref() {
            Some(s) if !s.trim().is_empty() => OpenLoopState::parse(s).ok_or_else(bad_status)?,
            _ => OpenLoopState::Resolved,
        };
        if target_state.is_active() {
            return Err(bad_status());
        }
        let evidence = req
            .evidence
            .as_deref()
            .map(|e| clean_line(e, 220))
            .unwrap_or_default();
        let snoozed_until_ms = (target_state == OpenLoopState::Snoozed).then(|| {
            now_ms.saturating_add(
                i64::from(req.snooze_hours.unwrap_or(24).clamp(1, 720)).saturating_mul(3_600_000),
            )
        });
        let found_idx = self.resolution_index(raw_ref)?;
        if target_state == OpenLoopState::Snoozed
            && found_idx
                .and_then(|i| self.items.get(i))
                .is_none_or(|it| it.state.is_closed())
            && !self.has_room()
        {
            return Err("Finish an open commitment before snoozing another.".to_owned());
        }
        let default_ev = format!("Marked {} by {actor}.", target_state.as_str());

        let item = if let Some(ex) = found_idx.and_then(|i| self.items.get_mut(i)) {
            ex.snoozed_until_ms = snoozed_until_ms;
            close_item(ex, target_state, now_ms, actor, &evidence, &default_ev);
            ex.clone()
        } else {
            let mut fp = loop_fingerprint(raw_ref);
            if fp.is_empty() {
                fp = raw_ref.to_ascii_lowercase();
            }
            let created = OpenLoopItem {
                id: stable_loop_id(&fp),
                fingerprint: fp,
                area: "General".to_owned(),
                sub_area: String::new(),
                title: clean_line(raw_ref, 140),
                state: target_state,
                source: DIRECT_RESOLUTION.to_owned(),
                opened_evidence: String::new(),
                watch_for: String::new(),
                suggested_action: String::new(),
                evidence_date_iso: String::new(),
                opened_at_ms: now_ms,
                updated_at_ms: now_ms,
                last_verified_at_ms: now_ms,
                resolved_at_ms: target_state.is_closed().then_some(now_ms),
                resolved_evidence: if evidence.is_empty() {
                    default_ev
                } else {
                    evidence
                },
                resolved_by: clean_line(actor, 64),
                snoozed_until_ms,
                review_at_ms: None,
                linked_proposal_id: None,
                linked_task: None,
                material_digest: None,
                passage_digests: Vec::new(),
                source_refs: Vec::new(),
                provenance: String::new(),
                whose_move: String::new(),
                deadline_kind: String::new(),
            };
            self.items.push(created.clone());
            created
        };

        let linked_proposal_id = item.linked_proposal_id.clone();
        if target_state == OpenLoopState::Dismissed {
            self.record_dismissed_category(&item, now_ms);
        }
        self.trim();
        Ok(ResolveLoopResult {
            item,
            linked_proposal_id,
        })
    }

    fn record_dismissed_category(&mut self, item: &OpenLoopItem, now_ms: i64) {
        let (area, sub_area, source, example) = (
            clean_line(&item.area, 64),
            clean_line(&item.sub_area, 48),
            clean_line(&item.source, 80),
            clean_line(&item.title, 120),
        );
        if area.is_empty() && source.is_empty() && example.is_empty() {
            return;
        }
        if let Some(ex) = self.dismissed_categories.iter_mut().find(|r| {
            r.area.eq_ignore_ascii_case(&area)
                && r.sub_area.eq_ignore_ascii_case(&sub_area)
                && r.source.eq_ignore_ascii_case(&source)
        }) {
            ex.count = ex.count.saturating_add(1);
            ex.last_dismissed_at_ms = now_ms;
            apply_non_empty(&mut ex.example_title, example);
        } else {
            self.dismissed_categories.push(DismissedLoopRule {
                area,
                sub_area,
                source,
                example_title: example,
                count: 1,
                last_dismissed_at_ms: now_ms,
            });
        }
        self.dismissed_categories
            .sort_by_key(|c| std::cmp::Reverse(c.last_dismissed_at_ms));
        self.dismissed_categories.truncate(32);
    }

    pub fn bind_proposal(&mut self, loop_id: &str, proposal_id: &str) -> bool {
        let Some(item) = self.items.iter_mut().find(|it| it.id == loop_id) else {
            return false;
        };
        if item.linked_task.is_some() || !item.state.is_active() {
            return false;
        }
        item.linked_proposal_id = Some(proposal_id.to_owned());
        true
    }

    pub(super) fn current_open_loop(&self, observed: &OpenLoopItem) -> bool {
        draftable(observed)
            && self.items.contains(observed)
            && observed
                .linked_task
                .as_ref()
                .is_none_or(|task| task.evidence_hash != evidence_hash(observed))
    }

    /// Return acceptance and whether the sealed ledger needs writing. A replay
    /// of the same acknowledgement is successful without another write.
    pub(super) fn bind_task(
        &mut self,
        workspace: &str,
        observed: &OpenLoopItem,
        task_id: &str,
    ) -> (bool, bool) {
        if workspace.trim().is_empty() || task_id.trim().is_empty() || !draftable(observed) {
            return (false, false);
        }
        let Some(current) = self.items.iter_mut().find(|it| it.id == observed.id) else {
            return (false, false);
        };
        if !draftable(current) || current.opened_at_ms != observed.opened_at_ms {
            return (false, false);
        }
        let hash = evidence_hash(current);
        if let Some(task) = &current.linked_task {
            if task.workspace != workspace || task.task_id != task_id {
                return (false, false);
            }
            if task.evidence_hash == hash && evidence_hash(observed) == hash {
                return (true, false);
            }
        }
        // A user decision can change a loop without changing the device snapshot.
        // Only acknowledge the observation actually sent, including its original episode.
        if current != observed {
            return (false, false);
        }
        current.linked_task = Some(OpenLoopTask {
            workspace: workspace.to_owned(),
            task_id: task_id.to_owned(),
            evidence_hash: hash,
        });
        (true, true)
    }

    fn trim(&mut self) {
        let (mut active, mut rest): (Vec<_>, Vec<_>) =
            self.items.drain(..).partition(|it| !it.state.is_closed());
        active.sort_by(|l, r| {
            state_rank(l.state)
                .cmp(&state_rank(r.state))
                .then_with(|| r.updated_at_ms.cmp(&l.updated_at_ms))
        });
        rest.sort_by_key(|it| std::cmp::Reverse(it.updated_at_ms));
        rest.truncate(MAX_RESOLVED_LOOPS);
        self.items = active;
        self.items.extend(rest);
        self.preparation.retain(|id, _| {
            self.items
                .iter()
                .any(|item| item.id == *id && item.review_at_ms.is_some() && item.state.is_active())
        });
    }
}

#[must_use]
pub fn clean_summary_for_turn(summary: &str, book: &OpenLoopsBook) -> String {
    let trimmed = summary.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let Some(idx) = trimmed.find(PRIOR_CTA_HEADING) else {
        return trimmed.to_owned();
    };
    let head = trimmed.get(..idx).unwrap_or(trimmed).trim_end();
    if book.initialized {
        return head.to_owned();
    }
    let closed_titles: Vec<&str> = book
        .items
        .iter()
        .filter(|it| it.state.is_closed() || it.state == OpenLoopState::Snoozed)
        .map(|it| it.title.as_str())
        .collect();
    if closed_titles.is_empty() {
        return trimmed.to_owned();
    }
    let filtered: Vec<&str> = trimmed
        .get(idx..)
        .unwrap_or_default()
        .lines()
        .filter(|line| {
            let l = line.trim();
            if !l.starts_with("- [") {
                return true;
            }
            let lower = l.to_ascii_lowercase();
            !closed_titles.iter().any(|c| {
                let cl = c.to_ascii_lowercase();
                (!cl.is_empty() && lower.contains(&cl)) || titles_match(l, c)
            })
        })
        .collect();
    format!("{head}\n\n{}", filtered.join("\n"))
}

#[must_use]
#[allow(
    clippy::too_many_lines,
    reason = "formats open loops, plans, blockers, and pulse into turn prompt block"
)]
pub fn format_open_loops_for_turn(book: &OpenLoopsBook, now_ms: i64) -> String {
    let (mut sections, age_days) = (Vec::new(), |ms: i64| {
        now_ms.saturating_sub(ms).max(0) / 86_400_000
    });
    if let Some(co) = &book.company_blueprint {
        let mut lines = Vec::new();
        let p = &co.company_profile;
        if !p.name.is_empty() || !p.mission_and_product.is_empty() {
            let mut head = format!(
                "- Primary company: {} [{}]",
                if p.name.is_empty() {
                    "(unnamed)"
                } else {
                    p.name.as_str()
                },
                p.stage
            );
            if !p.mission_and_product.is_empty() {
                let _ = write!(head, " — {}", clean_line(&p.mission_and_product, 200));
            }
            if !p.other_entities.is_empty() {
                let _ = write!(head, " (Other entities: {})", p.other_entities.join(", "));
            }
            lines.push(head);
        }
        for member in co.org_members.iter().take(10) {
            let owned = if member.owned_systems_or_repos.is_empty() {
                String::new()
            } else {
                format!(
                    " | owns: {}",
                    member
                        .owned_systems_or_repos
                        .iter()
                        .take(3)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            lines.push(format!(
                "- Org [{} · {}]: {} ({}){owned}",
                member.relationship, member.department, member.name, member.role
            ));
        }
        for goal in co.company_goals.iter().take(10) {
            let owner = if goal.human_owner.is_empty() {
                "unowned"
            } else {
                goal.human_owner.as_str()
            };
            let agent = if goal.assigned_agent_name.is_empty() {
                String::new()
            } else {
                format!(" · agent: {}", goal.assigned_agent_name)
            };
            lines.push(format!(
                "- Company goal [{} · {}]: {} (owner: {owner}{agent})",
                goal.level, goal.status, goal.title
            ));
        }
        for agent in co.proposed_agents.iter().take(8) {
            lines.push(format!(
                "- Proposed Tilo Agent [{} · {}]: {} -> reports to {} — {}",
                agent.department,
                agent.autonomy_level,
                agent.name,
                agent.reports_to_human,
                clean_line(&agent.mission, 140)
            ));
        }
        for gap in co.org_gaps.iter().take(6) {
            lines.push(format!(
                "- Org gap [{}]: {} — Fix: {}",
                gap.kind,
                gap.title,
                clean_line(&gap.recommended_fix, 140)
            ));
        }
        if !lines.is_empty() {
            sections.push(format!(
                "## Company Diagram, Org Roster & Proposed Tilo Assistant Agents\n{}",
                lines.join("\n")
            ));
        }
    }
    if let Some(ex) = &book.executive_dossier {
        let mut chair_lines = Vec::new();
        if !ex.say_vs_do_audit.trim().is_empty() {
            chair_lines.push(format!(
                "- Say vs. Do Audit: {}",
                clean_line(&ex.say_vs_do_audit, 360)
            ));
        }
        for deb in ex.ownership_debate.iter().take(6) {
            chair_lines.push(format!(
                "- Ownership Debate [{} -> {}]: {} — CEO/Org: {} | Chairman: {}",
                deb.owner_type.to_ascii_uppercase(),
                deb.recommended_owner,
                deb.topic,
                clean_line(&deb.stage3_or_ceo_position, 140),
                clean_line(&deb.chairman_challenge, 180)
            ));
        }
        for ch in ex.chairman_brief.iter().take(4) {
            chair_lines.push(format!(
                "- Chairman Candor [{} · {} conf]: {} — {} | Move: {}",
                ch.theme,
                ch.confidence,
                ch.headline,
                clean_line(&ch.subtext, 180),
                clean_line(&ch.executive_move, 160)
            ));
        }
        if !chair_lines.is_empty() {
            sections.push(format!(
                "## Chairman Debate, Ownership Audit & Strategic Candor\n{}",
                chair_lines.join("\n")
            ));
        }
        if !ex.decisions.is_empty() {
            let dec_lines: Vec<String> = ex
                .decisions
                .iter()
                .take(8)
                .map(|d| {
                    format!(
                        "- [{} · {}] {} — Call: {} (Cost of delay: {})",
                        d.reversibility.to_ascii_uppercase(),
                        d.scope,
                        d.title,
                        clean_line(&d.recommended_call, 160),
                        clean_line(&d.cost_of_delay, 120)
                    )
                })
                .collect();
            sections.push(format!(
                "## CEO / Chairman Decision Queue\n{}",
                dec_lines.join("\n")
            ));
        }
        if !ex.meeting_briefs.is_empty() {
            let mtg_lines: Vec<String> = ex
                .meeting_briefs
                .iter()
                .take(6)
                .map(|m| {
                    let qs = if m.sharp_questions.is_empty() {
                        String::new()
                    } else {
                        format!(
                            " | Ask: {}",
                            m.sharp_questions
                                .iter()
                                .take(2)
                                .cloned()
                                .collect::<Vec<_>>()
                                .join(" / ")
                        )
                    };
                    format!(
                        "- [{}] {} — Outcome: {} (Tensions: {}){qs}",
                        m.start_iso,
                        m.title,
                        clean_line(&m.desired_outcome, 140),
                        clean_line(&m.open_promises_or_tensions, 140)
                    )
                })
                .collect();
            sections.push(format!(
                "## Pre-Meeting Executive Dossiers (Next 48-72h)\n{}",
                mtg_lines.join("\n")
            ));
        }
        if !ex.stakeholders.is_empty() {
            let st_lines: Vec<String> = ex
                .stakeholders
                .iter()
                .take(10)
                .map(|s| {
                    format!(
                        "- [{} · {}] {} ({}) last {} — {} | Next: {}",
                        s.trajectory.to_ascii_uppercase(),
                        s.scope,
                        s.name,
                        s.role_or_org,
                        s.last_touch_iso,
                        clean_line(&s.subtext, 140),
                        clean_line(&s.next_move, 120)
                    )
                })
                .collect();
            sections.push(format!(
                "## Stakeholder Health Radar\n{}",
                st_lines.join("\n")
            ));
        }
        if !ex.delegations.is_empty() {
            let del_lines: Vec<String> = ex
                .delegations
                .iter()
                .take(10)
                .map(|d| {
                    format!(
                        "- [{}] {} -> {} — Impact: {} | Draft: \"{}\"",
                        d.status.to_ascii_uppercase(),
                        d.owner,
                        d.deliverable,
                        clean_line(&d.downstream_impact, 120),
                        clean_line(&d.follow_up_draft, 160)
                    )
                })
                .collect();
            sections.push(format!(
                "## Delegation & Accountability Ledger\n{}",
                del_lines.join("\n")
            ));
        }
        if !ex.source_conflicts.is_empty() {
            let cf_lines: Vec<String> = ex
                .source_conflicts
                .iter()
                .take(8)
                .map(|c| {
                    format!(
                        "- [CONFLICT] {}: \"{}\" ({} {}) VS \"{}\" ({} {}){}",
                        c.topic,
                        clean_line(&c.claim_a, 100),
                        c.source_ref_a,
                        c.date_a,
                        clean_line(&c.claim_b, 100),
                        c.source_ref_b,
                        c.date_b,
                        if c.note.is_empty() {
                            String::new()
                        } else {
                            format!(" — {}", clean_line(&c.note, 100))
                        }
                    )
                })
                .collect();
            sections.push(format!(
                "## Unresolved Source Conflicts (surface both sides; do not silently pick one)\n{}",
                cf_lines.join("\n")
            ));
        }
    }
    let plan_lines: Vec<String> = book
        .plans
        .iter()
        .filter(|p| p.status != "completed")
        .take(12)
        .map(|p| {
            let entity = if p.entity.is_empty() {
                p.scope.as_str()
            } else {
                p.entity.as_str()
            };
            let target = if p.target_date_iso.is_empty() {
                String::new()
            } else {
                format!(" (target: {})", p.target_date_iso)
            };
            let drift = if p.reality_check.is_empty() {
                String::new()
            } else {
                format!(" — Reality: {}", p.reality_check)
            };
            format!(
                "- [{} · {} · {}] [{}] {}{target}{drift}",
                p.scope.to_ascii_uppercase(),
                entity,
                p.horizon,
                p.status.to_ascii_uppercase(),
                p.title
            )
        })
        .collect();
    if !plan_lines.is_empty() {
        sections.push(format!(
            "## Goals & Plans (Short- & Long-Term)\n{}",
            plan_lines.join("\n")
        ));
    }

    let blk_lines: Vec<String> = book
        .blockers
        .iter()
        .take(10)
        .map(|b| {
            let tag = if b.kind == "predicted" {
                "RISK/EARLY-WARNING"
            } else {
                "BLOCKED-NOW"
            };
            let days = age_days(b.first_seen_at_ms);
            let age_note = if days >= 2 {
                format!(", tracked {days}d")
            } else {
                String::new()
            };
            let mut line = format!(
                "- [{tag} | {} | {} conf{age_note}] {}",
                b.time_horizon, b.confidence, b.title
            );
            for (pfx, val, sfx) in [
                (" — Impact: ", &b.impact, ""),
                (" (dep: ", &b.owner_or_dependency, ")"),
                (" [Blind spot: ", &b.blind_spots, "]"),
                (" Next: ", &b.preventive_action, ""),
            ] {
                if !val.is_empty() {
                    let _ = write!(line, "{pfx}{val}{sfx}");
                }
            }
            line
        })
        .collect();
    if !blk_lines.is_empty() {
        sections.push(format!(
            "## Active Blockers & Emerging Risk Radar (verify blind spots before escalating externally)\n{}",
            blk_lines.join("\n")
        ));
    }

    let mut grouped: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for it in book.view(false, now_ms).active.iter().take(16) {
        let tag = match it.state {
            OpenLoopState::Open | OpenLoopState::Snoozed => "[OPEN]",
            OpenLoopState::WaitingOnOther => "[WAITING-ON-OTHER]",
            OpenLoopState::NeedsVerification => "[VERIFY]",
            OpenLoopState::Resolved | OpenLoopState::Dismissed => continue,
        };
        let area = if it.area.trim().is_empty() {
            "General".to_owned()
        } else {
            it.area.clone()
        };
        let mut line = if it.sub_area.trim().is_empty() {
            format!("- {tag} {} [id: {}]", it.title, it.id)
        } else {
            format!("- {tag} [{}] {} [id: {}]", it.sub_area, it.title, it.id)
        };
        for (pfx, val, sfx) in [
            (" (", &it.source, ")"),
            (" — ", &it.opened_evidence, ""),
            (" [Verify via: ", &it.watch_for, "]"),
        ] {
            if !val.is_empty() {
                let _ = write!(line, "{pfx}{val}{sfx}");
            }
        }
        grouped.entry(area).or_default().push(line);
    }
    if !grouped.is_empty() {
        let mut out = String::from(
            "## Tracked Open Loops (verify against live Mail/Calendar/MCPs before reminding; call `so.tilo.assistant/assistant.context#resolve-loop` immediately once done or confirmed)",
        );
        for (area, lines) in grouped {
            let _ = write!(out, "\n### {area}\n{}", lines.join("\n"));
        }
        sections.push(out);
    }
    sections.join("\n\n")
}

#[must_use]
#[allow(
    clippy::too_many_lines,
    reason = "formats open loops, plans, blockers, and dismissals for distillation"
)]
pub fn format_open_loops_for_distillation(book: &OpenLoopsBook, now_ms: i64) -> String {
    let view = book.view(true, now_ms);
    if view.active.is_empty()
        && view.closed.is_empty()
        && book.plans.is_empty()
        && book.blockers.is_empty()
        && book.pulses.is_empty()
    {
        return String::new();
    }
    let age_days = |ms: i64| now_ms.saturating_sub(ms).max(0) / 86_400_000;
    let mut out = String::from(
        "\n## Longitudinal Operational Ledger (Prior Plans, Blockers, Loops & Dismissals)\n(Use this to track multi-week drift, persistent blockers, and closing signals. NEVER resurrect closed/dismissed loops unless a genuinely NEW event happened AFTER closure.)\n",
    );
    if view.active.iter().any(|item| item.state.is_active()) {
        out.push_str("Emit `resolvedLoopIds` for any active loop proven done.\n");
    }
    if !book.plans.is_empty() {
        out.push_str(
            "### Previously Tracked Plans & Goals (update status/realityCheck if momentum shifted)\n",
        );
        for p in book.plans.iter().take(16) {
            let _ = writeln!(
                out,
                "- [{}] ({} / {} / {} | {} | tracked {}d) {} — {}",
                p.id,
                p.scope,
                p.entity,
                p.horizon,
                p.status,
                age_days(p.first_seen_at_ms),
                p.title,
                p.reality_check
            );
        }
    }
    if !book.blockers.is_empty() {
        out.push_str(
            "### Previously Tracked Blockers & Emerging Risks (drop if resolved; escalate if stalled multi-week)\n",
        );
        for b in book.blockers.iter().take(16) {
            let _ = writeln!(
                out,
                "- [{}] ({} / {} | {} | tracked {}d) {} — {}",
                b.id,
                b.kind,
                b.area,
                b.time_horizon,
                age_days(b.first_seen_at_ms),
                b.title,
                b.evidence
            );
        }
    }
    if !book.pulses.is_empty() {
        out.push_str("### Rolling Longitudinal Pulse History\n");
        for s in book.pulses.iter().rev().take(6) {
            let _ = writeln!(
                out,
                "- {}d ago: {} plans, {} current blockers, {} predicted risks, {} loops — {}",
                age_days(s.captured_at_ms),
                s.active_plans,
                s.active_blockers,
                s.predicted_blockers,
                s.active_loops,
                s.headline
            );
        }
    }
    if !view.active.is_empty() {
        out.push_str("### Currently Active Loops\n");
        for it in view.active.iter().take(24) {
            let review = it
                .review_at_ms
                .map_or_else(String::new, |ms| format!(" (review at {ms} Unix ms)"));
            let _ = writeln!(
                out,
                "- [{}] ({}) [{} / {}] {} — {} (watch: {}){review}",
                it.id,
                it.state.as_str(),
                it.area,
                it.sub_area,
                it.title,
                it.opened_evidence,
                it.watch_for
            );
        }
    }
    if !view.closed.is_empty() {
        out.push_str("### Recently Resolved / Dismissed / Snoozed (DO NOT RESURRECT)\n");
        for it in view.closed.iter().take(32) {
            let _ = writeln!(
                out,
                "- [{}] ({}) {} — {}",
                it.id,
                it.state.as_str(),
                it.title,
                it.resolved_evidence
            );
        }
    }
    if !book.dismissed_categories.is_empty() {
        out.push_str(
            "### Learned Dismissal Rules (User dismissed loops of these kinds — avoid proposing similar low-value/recurring items unless clearly urgent & brand new)\n",
        );
        for r in book.dismissed_categories.iter().take(16) {
            let scope = if r.sub_area.is_empty() {
                r.area.clone()
            } else {
                format!("{} / {}", r.area, r.sub_area)
            };
            let _ = writeln!(
                out,
                "- [{}] via {} (dismissed {}x; e.g. \"{}\")",
                scope,
                if r.source.is_empty() {
                    "unknown"
                } else {
                    &r.source
                },
                r.count.max(1),
                r.example_title
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn distilled(area: &str, sub: &str, title: &str, src: &str, date: &str) -> DistilledOpenLoop {
        DistilledOpenLoop {
            area: area.into(),
            sub_area: sub.into(),
            title: title.into(),
            state: OpenLoopState::Open,
            source: src.into(),
            opened_evidence: format!("Evidence on {date}"),
            evidence_date_iso: date.into(),
            ..DistilledOpenLoop::default()
        }
    }

    fn resolve_req(loop_ref: &str, status: &str, evidence: &str) -> ResolveLoopRequest {
        ResolveLoopRequest {
            loop_ref: loop_ref.into(),
            status: Some(status.into()),
            evidence: Some(evidence.into()),
            snooze_hours: None,
        }
    }

    #[test]
    fn a_closed_loop_only_reopens_for_new_evidence() {
        let (mut book, t1) = (OpenLoopsBook::default(), 1_795_900_000_000_i64);
        let rec1 = book.reconcile_distillation(
            &[distilled(
                "Company",
                "Finance",
                "Pay past-due Figma invoice",
                "Mail",
                "2026-11-27",
            )],
            &[],
            t1,
        );
        let id = rec1.active[0].id.clone();
        assert_eq!((rec1.active.len(), rec1.newly_opened.len()), (1, 1));
        assert!(book.bind_proposal(&id, "prop-1"));

        let res = book
            .resolve(
                &resolve_req("Pay Figma invoice", "resolved", "Paid"),
                "assistant",
                t1 + 3_600_000,
            )
            .expect("fuzzy");
        assert_eq!(
            (
                res.item.id,
                res.item.state,
                res.linked_proposal_id.as_deref()
            ),
            (id, OpenLoopState::Resolved, Some("prop-1"))
        );
        assert!(
            book.reconcile_distillation(
                &[distilled(
                    "Company",
                    "Finance",
                    "Pay Figma invoice",
                    "Mail",
                    "2026-11-27"
                )],
                &[],
                t1 + 5_400_000,
            )
            .active
            .is_empty()
        );
        let rec3 = book.reconcile_distillation(
            &[distilled(
                "Company",
                "Finance",
                "Pay Figma invoice",
                "Mail",
                "2026-12-27",
            )],
            &[],
            t1 + 30 * 86_400_000,
        );
        assert!(rec3.active.len() == 1 && book.bind_proposal(&rec3.active[0].id, "prop-2"));

        let paid = DistilledResolution {
            loop_id: rec3.active[0].id.clone(),
            evidence: "Receipt for the December invoice [src:mail-02]".into(),
        };
        let confirmed = book.reconcile_distillation(&[], &[paid], t1 + 31 * 86_400_000);
        assert!(confirmed.active.is_empty());
        assert_eq!(
            confirmed.newly_resolved[0].linked_proposal_id.as_deref(),
            Some("prop-2")
        );
    }

    #[test]
    fn dismissed_loops_stay_closed_in_older_summaries() {
        let (mut book, t1) = (OpenLoopsBook::default(), 1_795_900_000_000_i64);
        let promo = book.reconcile_distillation(
            &[distilled(
                "Personal",
                "Promotions",
                "Check airline points",
                "Notification",
                "2026-11-28",
            )],
            &[],
            t1 + 32 * 86_400_000,
        );
        let _ = book
            .resolve(
                &resolve_req(&promo.active[0].id, "dismissed", "Noise"),
                "person",
                t1 + 32 * 86_400_000 + 1_000,
            )
            .unwrap();
        let prompt = format_open_loops_for_distillation(&book, t1 + 32 * 86_400_000 + 2_000);
        assert!(
            prompt.contains("Learned Dismissal Rules") && prompt.contains("Personal / Promotions")
        );

        let mut legacy = OpenLoopsBook::default();
        let _ = legacy
            .resolve(
                &resolve_req("Pay Figma invoice", "resolved", "Paid"),
                "assistant",
                t1,
            )
            .unwrap();
        let cleaned = clean_summary_for_turn(
            "- Builds Tilo.\n\n## Open Calls to Action\n- [OPEN] Pay past-due Figma invoice (Mail)\n- [OPEN] Review PR (Mail)",
            &legacy,
        );
        assert!(!cleaned.contains("Figma") && cleaned.contains("Review PR"));
    }

    #[tokio::test]
    async fn missing_sources_preserve_the_commitment_until_evidenced_resolution() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = crate::fixtures::hosting_device();
        let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
        let services = crate::PersonServices::of(host.workspaces());
        let person = &owner.user_public_key;
        let pending = pending_analysis(&services, person).await;
        let job = distilled("Work", "Delivery", "Submit report", "Mail", "2026-11-27");
        let opening = services
            .reconcile_device_open_loops(person, &pending, None, &[job.clone(), job.clone()], &[])
            .await
            .unwrap();
        assert_eq!(opening.newly_opened.len(), 1);
        let first = &opening.newly_opened[0];
        assert!(
            services
                .bind_device_open_loop_proposal(person, &pending, &first.id, "proposal")
                .await
                .unwrap()
        );

        // Losing access to Mail, guessing by title, or receiving a bare loop ID
        // cannot establish that the work was completed.
        let hints = [
            DistilledResolution {
                loop_id: first.title.clone(),
                evidence: "Sent".into(),
            },
            DistilledResolution {
                loop_id: "loop-unknown".into(),
                evidence: "Sent".into(),
            },
            DistilledResolution {
                loop_id: first.id.clone(),
                evidence: "  ".into(),
            },
        ];
        let absent = services
            .reconcile_device_open_loops(person, &pending, None, &[], &hints)
            .await
            .unwrap();
        assert!(absent.newly_opened.is_empty() && absent.newly_resolved.is_empty());
        let loaded = services.read_device_open_loops(person);
        let [kept] = loaded.items.as_slice() else {
            panic!("expected one stored commitment")
        };
        assert_eq!(kept.state, OpenLoopState::NeedsVerification);
        assert_eq!(kept.id, first.id);
        assert_eq!(kept.linked_proposal_id.as_deref(), Some("proposal"));
        assert_eq!(kept.last_verified_at_ms, first.last_verified_at_ms);
        assert_eq!(kept.opened_evidence, first.opened_evidence);
        assert!(kept.resolved_at_ms.is_none());

        let returned = services
            .reconcile_device_open_loops(person, &pending, None, &[job], &[])
            .await
            .unwrap();
        assert_eq!(returned.active[0].state, OpenLoopState::Open);
        assert_eq!(returned.active[0].id, first.id);
        assert!(returned.newly_opened.is_empty());
        let evidence = [DistilledResolution {
            loop_id: first.id.clone(),
            evidence: "Submission receipt [src:mail-003]".into(),
        }];
        let closed = services
            .reconcile_device_open_loops(person, &pending, None, &[], &evidence)
            .await
            .unwrap();
        assert!(closed.active.is_empty());
        assert_eq!(
            closed.newly_resolved[0].linked_proposal_id.as_deref(),
            Some("proposal")
        );
        let retry = services
            .reconcile_device_open_loops(person, &pending, None, &[], &evidence)
            .await
            .unwrap();
        assert!(retry.newly_resolved.is_empty());
    }

    async fn pending_analysis(
        services: &crate::PersonServices,
        person: &[u8; 32],
    ) -> super::super::PendingDeviceDistillation {
        services
            .sync_device_context((person, None), super::super::tests::a_synced_device("mac"))
            .await
            .unwrap();
        services
            .person_pending_device_distillation(person, None)
            .await
            .unwrap()
    }

    fn observation(evidence: &str) -> DistilledOpenLoop {
        DistilledOpenLoop {
            opened_evidence: evidence.into(),
            provenance: "source-verified".into(),
            source_refs: vec!["src:note-001".into()],
            ..distilled("Work", "Review", "Review plan", "Notes", "2026-11-27")
        }
    }

    #[test]
    fn a_bounded_completion_keeps_its_own_citations_across_storage_and_withdrawal() {
        let mut book = OpenLoopsBook::default();
        let first = book.reconcile_distillation(&[observation("Check the artwork")], &[], 1);
        let item = &first.active[0];
        assert!(book.bind_task("work", item, "artwork").0);
        let proof = |evidence| DistilledResolution {
            loop_id: item.id.clone(),
            evidence,
        };
        let receipts = [
            proof(format!(
                "Approved [src:msg-001] {} [src:mail-009].",
                "図案を確認しました。".repeat(30)
            )),
            proof("Printed SRC:MAIL-009 and delivered [src:file-002]".into()),
        ];
        let changes = book.reconcile_distillation(&[], &receipts, 2);
        let [closed] = changes.newly_resolved.as_slice() else {
            panic!("one closure")
        };
        assert_eq!(closed.source_refs, item.source_refs);
        let evidence = &closed.resolved_evidence;
        assert!(evidence.len() <= 220 && evidence.starts_with("Approved"));
        assert!(evidence.ends_with("[src:msg-001] [src:mail-009] [src:file-002]"));
        assert_eq!(evidence.matches("src:").count(), 3);
        let mut loaded: OpenLoopsBook =
            serde_json::from_slice(&serde_json::to_vec(&book).unwrap()).unwrap();
        loaded.retire_sources(&BTreeMap::from([(ContextSource::Calendar, 1)]));
        assert_eq!(&loaded.view(true, 3).closed, &changes.newly_resolved);
        assert!(format_open_loops_for_distillation(&loaded, 3).contains(evidence));
        loaded.retire_sources(&BTreeMap::from([(ContextSource::Mail, 2)]));
        assert!(
            loaded.items.is_empty(),
            "mail was used only to close the item"
        );
    }

    #[test]
    fn excessive_completion_citations_cannot_retire_the_linked_task() {
        let mut book = OpenLoopsBook::default();
        let first = book.reconcile_distillation(&[observation("Review the proof")], &[], 1);
        let item = &first.active[0];
        assert!(book.bind_task("work", item, "proof").0);
        let many = (1..=20)
            .map(|n| format!("[src:mail-{n:03}]"))
            .collect::<Vec<_>>()
            .join(" ");
        let proof = DistilledResolution {
            loop_id: item.id.clone(),
            evidence: format!("Reviewed {many}"),
        };
        let result = book.reconcile_distillation(&[], &[proof], 2);
        assert!(result.newly_resolved.is_empty());
        assert_eq!(
            result.active[0].linked_task.as_ref().unwrap().task_id,
            "proof"
        );
        assert!(result.active[0].resolved_evidence.is_empty());
    }

    #[test]
    fn a_new_episode_and_a_persons_decision_leave_the_old_proof_behind() {
        let mut book = OpenLoopsBook::default();
        let now = 1_795_900_000_000;
        let first = book.reconcile_distillation(&[observation("Check latest plan")], &[], now);
        let id = first.active[0].id.clone();
        let sentence = "Delivery [src:mail-003] confirmed.";
        let proof = DistilledResolution {
            loop_id: id.clone(),
            evidence: sentence.into(),
        };
        let result = book.reconcile_distillation(&[], &[proof], now + 1);
        assert_eq!(result.newly_resolved[0].resolved_evidence, sentence);
        let mut explicit = book.clone();
        explicit
            .resolve(&resolve_req(&id, "dismissed", ""), "person", now + 2)
            .unwrap();
        let mut renewed = observation("The plan needs a follow-up");
        renewed.evidence_date_iso = "2026-12-01".to_owned();
        let reopened = book.reconcile_distillation(&[renewed], &[], now + 7 * 86_400_000);
        assert_eq!(reopened.newly_opened[0].id, id);
        let withdrawn = BTreeMap::from([(ContextSource::Mail, 1)]);
        book.retire_sources(&withdrawn);
        explicit.retire_sources(&withdrawn);
        assert!(book.items[0].resolved_evidence.is_empty());
        assert_eq!(explicit.items[0].state, OpenLoopState::Dismissed);
        assert_eq!(explicit.items[0].resolved_by, "person");
        assert!(!explicit.items[0].resolved_evidence.contains("src:mail"));
    }

    #[test]
    fn waiting_preserves_a_review_until_the_promise_is_due_or_closed() {
        let mut book = OpenLoopsBook::default();
        let mut waiting = DistilledOpenLoop {
            state: OpenLoopState::WaitingOnOther,
            review_at_ms: Some(100),
            ..observation("I will update you after the courier calls")
        };
        let start = book.reconcile_distillation(std::slice::from_ref(&waiting), &[], 1);
        assert_eq!(start.active[0].review_at_ms, Some(100));
        waiting.review_at_ms = None;
        book.reconcile_distillation(std::slice::from_ref(&waiting), &[], 2);
        assert!(format_open_loops_for_distillation(&book, 2).contains("review at 100 Unix ms"));
        waiting.review_at_ms = Some(150);
        book.reconcile_distillation(std::slice::from_ref(&waiting), &[], 3);
        assert_eq!(book.items[0].review_at_ms, Some(150));
        let mut closed = book.clone();
        let proof = DistilledResolution {
            loop_id: start.active[0].id.clone(),
            evidence: "Update sent [src:mail-002]".into(),
        };
        let resolved = closed.reconcile_distillation(&[], &[proof], 4);
        assert_eq!(resolved.newly_resolved[0].review_at_ms, None);
        waiting.state = OpenLoopState::Open;
        waiting.review_at_ms = None;
        let due = book.reconcile_distillation(&[waiting], &[], 150);
        assert_eq!(due.active[0].review_at_ms, None);
    }

    #[test]
    fn a_routine_scan_preserves_a_future_review_until_new_evidence_arrives() {
        let mut book = OpenLoopsBook::default();
        let start = super::super::parse_iso_utc_epoch_ms("2027-03-23T10:00:00Z").unwrap();
        let due = start.saturating_add(3_600_000);
        let mut status = DistilledOpenLoop {
            state: OpenLoopState::WaitingOnOther,
            review_at_ms: Some(due),
            evidence_date_iso: "2027-03-23T09:00:00Z".into(),
            ..observation("I promised an update after the inspection")
        };
        let first = book.reconcile_distillation(std::slice::from_ref(&status), &[], start);
        status.prior_loop_id = Some(first.active[0].id.clone());
        status.state = OpenLoopState::Open;
        status.review_at_ms = None;
        status.opened_evidence = "The inspection result is still pending.".into();
        let again = book.reconcile_distillation(
            std::slice::from_ref(&status),
            &[],
            start.saturating_add(60_000),
        );
        assert_eq!(again.active[0].state, OpenLoopState::WaitingOnOther);
        assert_eq!(again.active[0].review_at_ms, Some(due));
        status.opened_evidence = "The inspector provided the signed result.".into();
        status.evidence_date_iso = "2027-03-23T10:02:00Z".into();
        let answered = book.reconcile_distillation(&[status], &[], start.saturating_add(180_000));
        assert_eq!(answered.active[0].id, first.active[0].id);
        assert_eq!(answered.active[0].state, OpenLoopState::Open);
        assert_eq!(answered.active[0].review_at_ms, None);
    }

    #[test]
    fn an_expanded_request_can_continue_one_automatic_task_only() {
        let mut book = OpenLoopsBook::default();
        let first = DistilledOpenLoop {
            title: "Badge instructions for returning members".into(),
            source_refs: vec!["src:note-001".into(), "src:mail-001".into()],
            ..observation(
                "Friday workshop. Returning members need badge instructions before lunch. [src:note-001] [src:mail-001].",
            )
        };
        let start = book.reconcile_distillation(std::slice::from_ref(&first), &[], 1);
        let original = &start.newly_opened[0];
        let mut proposed = book.clone();
        assert!(proposed.bind_proposal(&original.id, "human-review"));
        assert_eq!(book.bind_task("work", original, "badges"), (true, true));
        let changed = DistilledOpenLoop {
            title: "Send badge instructions to returning members for Friday workshop".into(),
            source: "Membership correspondence".into(),
            source_refs: vec![
                "src:mail-001".into(),
                "src:mail-002".into(),
                "src:note-001".into(),
            ],
            ..observation("Returning members need badge instructions before breakfast now.")
        };
        let update = book
            .clone()
            .reconcile_distillation(std::slice::from_ref(&changed), &[], 2);
        assert!(update.newly_opened.is_empty());
        assert_eq!(update.follow_up.len(), 1);
        assert_eq!(update.follow_up[0].id, original.id);
        assert_eq!(
            update.follow_up[0].linked_task.as_ref().unwrap().task_id,
            "badges"
        );
        let protected = proposed.reconcile_distillation(std::slice::from_ref(&changed), &[], 2);
        assert!(protected.follow_up.is_empty() && protected.newly_opened.is_empty());
        assert_eq!(protected.active[0].title, original.title);
        assert_eq!(
            protected.active[0].opened_evidence,
            original.opened_evidence
        );
        for title in [
            "Send badge instructions to visiting staff for Friday workshop",
            "Send badge instructions to returning members and Kai",
            "Send badge instructions to returning members for workshop 2",
            "Collect badge instructions from returning members",
        ] {
            let separate = DistilledOpenLoop {
                title: title.into(),
                ..changed.clone()
            };
            let other = book.clone().reconcile_distillation(&[separate], &[], 2);
            assert_eq!(other.newly_opened.len(), 1);
            assert!(other.follow_up.is_empty());
        }
        let mut duplicate = changed.clone();
        duplicate.source_refs = vec!["src:mail-001".into(); 2];
        let mut named = changed.clone();
        named.prior_loop_id = Some(original.id.clone());
        named.source_refs = vec!["src:note-001".into()];
        let continued = book.clone().reconcile_distillation(&[named], &[], 2);
        assert_eq!(continued.follow_up[0].id, original.id);
        let mut unverified = changed.clone();
        unverified.provenance.clear();
        let mut unrelated = changed;
        unrelated.opened_evidence =
            "A different party is asking [src:note-001] [src:mail-001].".into();
        for candidate in [duplicate, unverified, unrelated] {
            let other = book.clone().reconcile_distillation(&[candidate], &[], 2);
            assert!(other.follow_up.is_empty());
            assert_eq!(other.newly_opened.len(), 1);
        }
    }

    #[test]
    fn a_verified_close_beats_a_rewording_but_not_another_recipient() {
        for (title, restatement, independent) in [
            (
                "Confirm latest delivery window for Arun",
                "Confirm delivery window for Arun",
                "Confirm delivery window for Ina",
            ),
            (
                "Confirm portable generator load test for Alder Station inspection",
                "Keep portable generator load test ready for Alder Station follow-up",
                "Keep portable generator load test ready for Birch Station follow-up",
            ),
            (
                "Review preliminary coastal habitat survey results",
                "Review coastal habitat survey results",
                "Publish preliminary coastal habitat survey results",
            ),
        ] {
            let mut book = OpenLoopsBook::default();
            let first = DistilledOpenLoop {
                title: title.into(),
                source_refs: vec!["src:note-001".into(), "src:mail-001".into()],
                ..observation("An outstanding request")
            };
            let opened = book.reconcile_distillation(&[first], &[], 1);
            let item = &opened.active[0];
            assert_eq!(book.bind_task("work", item, "draft"), (true, true));
            let proof = DistilledResolution {
                loop_id: item.id.clone(),
                evidence: "Accepted [src:mail-002]".into(),
            };
            let repeated = DistilledOpenLoop {
                title: restatement.into(),
                source: "Latest correspondence".into(),
                source_refs: vec![
                    "src:note-001".into(),
                    "src:mail-001".into(),
                    "src:mail-002".into(),
                ],
                ..observation("Confirmation received")
            };
            let other = DistilledOpenLoop {
                title: independent.into(),
                ..repeated.clone()
            };
            let closed = book.reconcile_distillation(&[repeated.clone(), other], &[proof], 2);
            assert_eq!(closed.newly_resolved.len(), 1);
            assert!(closed.follow_up.is_empty());
            assert_eq!(closed.newly_opened.len(), 1);
            assert_eq!(closed.newly_opened[0].title, independent);
            let retry = book.reconcile_distillation(&[repeated], &[], 3);
            assert!(retry.newly_opened.is_empty());
            assert_eq!(book.items.len(), 2);
        }
    }

    #[test]
    fn only_a_later_verified_event_can_reopen_on_the_same_day() {
        let mut book = OpenLoopsBook::default();
        let morning = 1_795_741_200_000_i64; // 2026-11-27 at 01:00 UTC.
        let opened = book.reconcile_distillation(&[observation("Initial plan")], &[], morning);
        let item = &opened.active[0];
        assert_eq!(book.bind_task("work", item, "old"), (true, true));
        book.resolve(
            &resolve_req(&item.id, "dismissed", "Already handled"),
            "person",
            morning + 50,
        )
        .unwrap();
        let mut revised = observation("The owners changed the plan");
        for date in [
            "2026-11-27",
            "2026-11-27T01:00:00.050Z",
            "2026-11-27T02:00:00Z",
        ] {
            revised.evidence_date_iso = date.into();
            assert!(
                book.reconcile_distillation(std::slice::from_ref(&revised), &[], morning + 100)
                    .active
                    .is_empty()
            );
        }
        revised.evidence_date_iso = "2026-11-27T01:00:00.075Z".into();
        let mut unverified = revised.clone();
        unverified.provenance.clear();
        let mut replay = revised.clone();
        replay.opened_evidence.clone_from(&item.opened_evidence);
        for stale in [unverified, replay] {
            assert!(
                book.reconcile_distillation(&[stale], &[], morning + 100)
                    .active
                    .is_empty()
            );
        }
        let fresh = book.reconcile_distillation(&[revised], &[], morning + 100);
        assert_eq!(fresh.newly_opened.len(), 1);
        assert_eq!(fresh.newly_opened[0].id, item.id);
        assert!(fresh.newly_opened[0].linked_task.is_none());
    }

    #[test]
    fn relabelled_sources_continue_the_same_task_and_a_confirmed_close_wins() {
        let mut book = OpenLoopsBook::default();
        let mut request = DistilledOpenLoop {
            area: "Work/Logistics".into(),
            title: "Confirm the equipment delivery slot".into(),
            source: "Request and calendar".into(),
            source_refs: vec!["src:cal-001".into(), "src:mail-001".into()],
            sub_area: String::new(),
            ..observation("The warehouse has two morning slots")
        };
        let now = 1_795_900_000_000;
        let opening = book.reconcile_distillation(std::slice::from_ref(&request), &[], now);
        let first = &opening.newly_opened[0];
        assert_eq!(book.bind_task("work", first, "delivery"), (true, true));

        request.title = "Confirm equipment delivery slot".into();
        request.area = "Logistics".into();
        request.source = "Dispatch record".into();
        request.source_refs.push("src:file-001".into());
        request.opened_evidence = "The last morning slot is at 9".into();
        let change = book.reconcile_distillation(std::slice::from_ref(&request), &[], now + 1);
        assert!(change.newly_opened.is_empty());
        assert_eq!(change.active.len(), 1);
        let [updated] = change.follow_up.as_slice() else {
            panic!("one continuation")
        };
        assert_eq!(updated.id, first.id);
        assert_eq!(updated.opened_at_ms, first.opened_at_ms);
        assert_eq!(book.bind_task("work", updated, "delivery"), (true, true));

        // A single report may both confirm completion and repeat the old request
        // with a new label and only the latest evidence.
        request.source = "Carrier confirmation".into();
        request.source_refs = vec!["src:mail-003".into()];
        request.opened_evidence = "The carrier confirmed delivery".into();
        request.state = OpenLoopState::WaitingOnOther;
        let proof = DistilledResolution {
            loop_id: first.id.clone(),
            evidence: "Delivery accepted [src:mail-003]".into(),
        };
        let closed = book.reconcile_distillation(std::slice::from_ref(&request), &[proof], now + 2);
        assert_eq!(closed.newly_resolved.len(), 1);
        assert!(
            closed.active.is_empty()
                && closed.newly_opened.is_empty()
                && closed.follow_up.is_empty()
        );
        let replay = book.reconcile_distillation(&[request], &[], now + 3);
        assert!(replay.active.is_empty() && replay.newly_resolved.is_empty());
        assert_eq!(book.items.len(), 1);
    }

    #[test]
    fn a_matching_citation_or_hint_cannot_cross_subject_or_domain_boundaries() {
        let mut book = OpenLoopsBook::default();
        let initial = DistilledOpenLoop {
            title: "Send sample 1 from Rene to Alex".into(),
            ..observation("The courier is waiting")
        };
        let opened = book.reconcile_distillation(std::slice::from_ref(&initial), &[], 1);
        let first = &opened.newly_opened[0];
        assert_eq!(book.bind_task("work", first, "job"), (true, true));
        for (area, title) in [
            ("Work", "Send sample 2 from Rene to Alex"),
            ("Work", "Send sample 1 from Alex to Rene"),
            ("Work", "Send sample 1 from Rene to Sam"),
            ("Personal", "Send sample 1 from Rene to Alex"),
            ("Work", "Send sample 1 from Rene to Alex and Kim"),
        ] {
            let other = DistilledOpenLoop {
                prior_loop_id: Some(first.id.clone()),
                area: area.into(),
                title: title.into(),
                opened_evidence: "A new pickup time".into(),
                ..initial.clone()
            };
            let changed = book.reconcile_distillation(&[other], &[], 2);
            assert!(changed.follow_up.is_empty() && changed.newly_resolved.is_empty());
            assert_eq!(changed.newly_opened.len(), 1);
            assert_ne!(changed.newly_opened[0].id, first.id);
        }
        let original = book.items.iter().find(|it| it.id == first.id).unwrap();
        assert_eq!(original.opened_evidence, initial.opened_evidence);
        assert_eq!(original.linked_task.as_ref().unwrap().task_id, "job");
    }

    #[test]
    fn two_plausible_targets_need_an_existing_evidenced_id() {
        let mut book = OpenLoopsBook::default();
        let first = observation("Morning rehearsal");
        let mut second = observation("Evening rehearsal");
        second.source = "Calendar".into();
        second.source_refs = vec!["src:cal-001".into()];
        let opened = book.reconcile_distillation(&[first, second], &[], 1);
        let [morning, evening] = opened.newly_opened.as_slice() else {
            panic!("two independent commitments")
        };
        assert_eq!(book.bind_task("work", morning, "morning"), (true, true));
        assert_eq!(book.bind_task("work", evening, "evening"), (true, true));
        let mut mixed = observation("The cast is ready");
        mixed.source = "Production schedule".into();
        mixed.source_refs.push("src:cal-001".into());
        for hint in [None, Some("loop-unknown".to_owned())] {
            mixed.prior_loop_id = hint;
            let uncertain = book.reconcile_distillation(std::slice::from_ref(&mixed), &[], 2);
            assert_eq!(uncertain.active.len(), 2);
            assert!(uncertain.newly_opened.is_empty() && uncertain.follow_up.is_empty());
        }
        mixed.prior_loop_id = Some(evening.id.clone());
        let decided = book.reconcile_distillation(&[mixed], &[], 3);
        assert!(decided.newly_opened.is_empty());
        let [update] = decided.follow_up.as_slice() else {
            panic!("one named task")
        };
        assert_eq!(update.id, evening.id);
        assert_eq!(update.linked_task.as_ref().unwrap().task_id, "evening");
        let untouched = decided
            .active
            .iter()
            .find(|it| it.id == morning.id)
            .unwrap();
        assert_eq!(untouched.opened_evidence, morning.opened_evidence);
    }

    #[test]
    fn a_relabelled_observation_stays_dismissed_until_a_later_day_of_evidence() {
        let mut book = OpenLoopsBook::default();
        let morning = 1_795_741_200_000_i64; // 2026-11-27 at 01:00 UTC.
        let mut request = observation("The tour guide is available");
        let opened = book.reconcile_distillation(std::slice::from_ref(&request), &[], morning);
        let id = &opened.active[0].id;
        book.resolve(
            &resolve_req(id, "dismissed", "Already handled"),
            "person",
            morning + 1,
        )
        .unwrap();
        request.source = "Group notes".into();
        let repeated =
            book.reconcile_distillation(std::slice::from_ref(&request), &[], morning + 2);
        assert!(repeated.active.is_empty());
        request.evidence_date_iso = "2026-11-28".into();
        request.opened_evidence = "The itinerary changed".into();
        let renewed = book.reconcile_distillation(&[request], &[], morning + 86_400_000);
        assert_eq!(renewed.newly_opened.len(), 1);
        assert_eq!(&renewed.newly_opened[0].id, id);
        assert!(renewed.newly_opened[0].resolved_at_ms.is_none());
    }

    #[tokio::test]
    async fn a_task_receives_changed_evidence_once_and_leaves_room_for_other_work() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = crate::fixtures::hosting_device();
        let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
        let services = crate::PersonServices::of(host.workspaces());
        let person = &owner.user_public_key;
        let pending = pending_analysis(&services, person).await;
        let mut inputs = [
            observation("One reviewer [src:note-001]"),
            observation("Two charts"),
        ];
        inputs[1].title = "Send charts".into();
        let observe = async |workspace: &str, items: &[DistilledOpenLoop]| {
            services
                .reconcile_device_open_loops(person, &pending, Some(workspace), items, &[])
                .await
                .unwrap()
        };
        let acknowledge = async |workspace: &str, item: &OpenLoopItem, task: &str| {
            services
                .bind_device_open_loop_task(person, &pending, workspace, item, task)
                .await
                .unwrap()
        };
        let start = observe("work", &inputs).await;
        let first = &start.newly_opened[0];
        assert!(services.is_current_open_loop(person, &pending, first));
        assert!(acknowledge("work", first, "task").await);
        assert!(acknowledge("work", first, "task").await);
        assert!(!services.is_current_open_loop(person, &pending, first));
        assert!(
            !services
                .bind_device_open_loop_proposal(person, &pending, &first.id, "duplicate")
                .await
                .unwrap()
        );

        // Row positions, collection dates, and generated suggestions can drift
        // even when no fact that the task is working from has changed.
        inputs[0].opened_evidence = " One   reviewer [src:note-002] ".into();
        inputs[0].source_refs = vec!["src:note-002".into()];
        inputs[0].evidence_date_iso = "2026-11-28".into();
        inputs[0].suggested_action = "Prepare a new note".into();
        let unchanged = observe("work", &inputs).await;
        assert!(unchanged.follow_up.is_empty());
        assert_eq!(unchanged.newly_opened.len(), 1);
        assert_eq!(unchanged.newly_opened[0].id, start.newly_opened[1].id);

        inputs[0].opened_evidence = "Two reviewers".into();
        let elsewhere = observe("other", &inputs).await;
        assert!(elsewhere.follow_up.is_empty());
        assert!(elsewhere.active.iter().all(|it| it.linked_task.is_none()));
        assert_eq!(elsewhere.newly_opened.len(), 1);
        let change = observe("work", &inputs).await;
        let [update] = change.follow_up.as_slice() else {
            panic!("one continuation")
        };
        assert!(services.is_current_open_loop(person, &pending, update));
        let linked = update.linked_task.as_ref().unwrap();
        assert_eq!(linked.task_id, "task");
        assert_eq!(linked.evidence_hash, evidence_hash(first));
        assert_ne!(linked.evidence_hash, evidence_hash(update));
        assert!(!acknowledge("work", first, "task").await);
        assert!(!acknowledge("work", update, "other-task").await);
        assert!(!acknowledge("other", update, "task").await);
        let retried = observe("work", &inputs).await;
        assert_eq!(retried.follow_up.len(), 1);
        assert!(acknowledge("work", &retried.follow_up[0], "task").await);
        assert!(observe("work", &inputs).await.follow_up.is_empty());
    }

    #[tokio::test]
    async fn an_owner_decision_or_source_withdrawal_blocks_a_late_task_update() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = crate::fixtures::hosting_device();
        let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
        let services = crate::PersonServices::of(host.workspaces());
        let person = &owner.user_public_key;
        let pending = pending_analysis(&services, person).await;
        let observe = async |text: &str| {
            services
                .reconcile_device_open_loops(
                    person,
                    &pending,
                    Some("work"),
                    &[observation(text)],
                    &[],
                )
                .await
                .unwrap()
        };
        let first = observe("Review due tomorrow").await;
        let item = &first.newly_opened[0];
        assert!(
            services
                .bind_device_open_loop_task(person, &pending, "work", item, "task")
                .await
                .unwrap()
        );
        let changed = observe("Review due today").await;
        let update = &changed.follow_up[0];
        services
            .resolve_device_open_loop(
                person,
                &resolve_req(&item.id, "dismissed", "Handled"),
                "person",
            )
            .await
            .unwrap();
        assert!(!services.is_current_open_loop(person, &pending, update));
        assert!(
            !services
                .bind_device_open_loop_task(person, &pending, "work", update, "task")
                .await
                .unwrap()
        );
        services
            .clear_device_context(
                (person, None),
                tilo_actions::remote::person_device_context::ClearDeviceContext {
                    device_id: None,
                    source: Some(ContextSource::Notes),
                },
            )
            .await
            .unwrap();
        assert!(
            services
                .bind_device_open_loop_task(person, &pending, "work", update, "task")
                .await
                .is_err()
        );
        let stored = services.read_device_open_loops(person);
        let [decision] = stored.items.as_slice() else {
            panic!("preserve the owner's decision")
        };
        assert_eq!(decision.state, OpenLoopState::Dismissed);
        assert!(decision.linked_task.is_none());
        assert!(decision.opened_evidence.is_empty());
    }

    fn upgrade_baseline() -> (OpenLoopsBook, DistilledOpenLoop, OpenLoopTask) {
        let mut book = OpenLoopsBook::default();
        let original = observation("Route length appears in the programme.");
        let item = book
            .reconcile_distillation(std::slice::from_ref(&original), &[], 1)
            .active
            .remove(0);
        assert!(book.bind_task("team", &item, "route").0);
        let old = serde_json::to_value(&book).unwrap();
        assert!(old["items"][0].get("materialDigest").is_none());
        assert!(old["items"][0].get("passageDigests").is_none());
        let book: OpenLoopsBook = serde_json::from_value(old).unwrap();
        let link = book.items[0].linked_task.clone().unwrap();
        (book, original, link)
    }

    #[test]
    fn a_reworded_first_scan_only_learns_the_accepted_material() {
        let (mut book, mut update, link) = upgrade_baseline();
        update.opened_evidence = "The guide lists the route length.".into();
        update.source = "Programme".into();
        update.source_refs = vec!["src:note-006".into()];
        update.prior_loop_id = Some(book.items[0].id.clone());
        update.passages.insert("original".into(), Some(2));
        update.accepted = Some(AcceptedMaterial {
            task: link.clone(),
            fingerprints: vec!["original".into()],
        });
        let first = book.reconcile_distillation(&[update], &[], 2);
        assert!(first.newly_opened.is_empty() && first.follow_up.is_empty());
        assert_eq!(first.active.len(), 1);
        assert_eq!(evidence_hash(&first.active[0]), link.evidence_hash);
        assert_eq!(first.active[0].passage_digests, ["original"]);
    }

    #[test]
    fn a_material_change_on_the_first_scan_keeps_the_same_task_even_with_identical_prose() {
        let (mut book, mut update, link) = upgrade_baseline();
        update.passages.insert("revised".into(), Some(2));
        update.accepted = Some(AcceptedMaterial {
            task: link.clone(),
            fingerprints: vec!["original".into()],
        });
        let first = book.reconcile_distillation(std::slice::from_ref(&update), &[], 2);
        assert!(first.newly_opened.is_empty());
        assert_eq!(first.follow_up.len(), 1);
        assert_eq!(first.follow_up[0].linked_task.as_ref(), Some(&link));
        assert_ne!(evidence_hash(&first.follow_up[0]), link.evidence_hash);
        assert!(book.bind_task("team", &first.follow_up[0], "route").0);
        assert!(
            book.reconcile_distillation(&[update], &[], 3)
                .follow_up
                .is_empty()
        );
    }

    #[test]
    fn an_unavailable_or_wrong_original_never_credits_unseen_material() {
        let (mut book, mut update, link) = upgrade_baseline();
        let original = update.opened_evidence.clone();
        update.opened_evidence = "A rewritten claim".into();
        update.passages.insert("candidate".into(), Some(2));
        let mut wrong = link.clone();
        wrong.task_id = "another".into();
        for proof in [
            None,
            Some(AcceptedMaterial {
                task: wrong,
                fingerprints: vec!["candidate".into()],
            }),
        ] {
            update.accepted = proof;
            let first = book.reconcile_distillation(std::slice::from_ref(&update), &[], 2);
            assert!(first.newly_opened.is_empty() && first.follow_up.is_empty());
            assert_eq!(first.active[0].opened_evidence, original);
            assert_eq!(first.active[0].linked_task.as_ref(), Some(&link));
            assert!(first.active[0].material_digest.is_none());
            assert!(first.active[0].passage_digests.is_empty());
        }
        update.accepted = Some(AcceptedMaterial {
            task: link,
            fingerprints: vec!["original".into()],
        });
        assert_eq!(
            book.reconcile_distillation(&[update], &[], 3)
                .follow_up
                .len(),
            1
        );
    }

    #[test]
    fn the_first_digest_does_not_resubmit_older_work_and_changed_material_needs_no_new_summary() {
        let mut book = OpenLoopsBook::default();
        let original = observation("The exact course length is listed in the schedule.");
        let initial = book
            .reconcile_distillation(std::slice::from_ref(&original), &[], 1)
            .active
            .remove(0);
        assert!(book.bind_task("team", &initial, "route").0);
        let old = serde_json::to_value(&book).unwrap();
        assert!(old["items"][0].get("materialDigest").is_none());
        let mut book: OpenLoopsBook = serde_json::from_value(old).unwrap();
        let mut current = original;
        current.passages.insert("first".into(), Some(1));
        current.accepted = Some(AcceptedMaterial {
            task: book.items[0].linked_task.clone().unwrap(),
            fingerprints: vec!["first".into()],
        });
        let observed = book.reconcile_distillation(std::slice::from_ref(&current), &[], 2);
        assert!(observed.follow_up.is_empty());
        let before = &observed.active[0];
        let link = before.linked_task.clone().unwrap();
        assert_eq!(evidence_hash(before), link.evidence_hash);
        assert_eq!(before.passage_digests, ["first"]);

        // Reload, rephrase the observation, relabel the source and move its slot.
        let mut book: OpenLoopsBook =
            serde_json::from_slice(&serde_json::to_vec(&book).unwrap()).unwrap();
        current.opened_evidence = "The distance is in the programme.".into();
        current.prior_loop_id = Some(initial.id.clone());
        current.source = "Route guide".into();
        current.source_refs = vec!["src:note-003".into()];
        current.passages.insert("first".into(), Some(3));
        let unchanged = book.reconcile_distillation(std::slice::from_ref(&current), &[], 3);
        assert!(unchanged.follow_up.is_empty() && unchanged.newly_opened.is_empty());
        assert_eq!(unchanged.active.len(), 1);
        assert_eq!(unchanged.active[0].linked_task.as_ref(), Some(&link));

        // Now only the underlying source changes. The summary is identical.
        current.passages = BTreeMap::from([("second".into(), Some(4))]);
        let revised = book.reconcile_distillation(std::slice::from_ref(&current), &[], 4);
        assert_eq!(revised.follow_up.len(), 1);
        let change = &revised.follow_up[0];
        assert_eq!(change.linked_task.as_ref(), Some(&link));
        assert_ne!(evidence_hash(change), link.evidence_hash);
        assert!(book.bind_task("team", change, "route").0);
        assert!(
            book.reconcile_distillation(&[current], &[], 5)
                .follow_up
                .is_empty()
        );
    }

    #[test]
    fn a_deferred_addition_cannot_be_acknowledged_after_it_disappears() {
        let mut book = OpenLoopsBook::default();
        let mut one = observation("Use the field guide.");
        one.passages.insert("guide".into(), Some(1));
        let first = book
            .reconcile_distillation(std::slice::from_ref(&one), &[], 1)
            .active
            .remove(0);
        assert!(book.bind_task("team", &first, "instructions").0);
        let mut both = one.clone();
        both.passages.insert("amendment".into(), Some(2));
        both.source_refs.push("src:note-002".into());
        let pending = book
            .reconcile_distillation(std::slice::from_ref(&both), &[], 2)
            .follow_up
            .remove(0);
        assert!(
            book.reconcile_distillation(std::slice::from_ref(&one), &[], 3)
                .follow_up
                .is_empty()
        );
        assert!(!book.bind_task("team", &pending, "instructions").0);
        let again = book
            .reconcile_distillation(&[both], &[], 4)
            .follow_up
            .remove(0);
        assert_eq!(evidence_hash(&pending), evidence_hash(&again));
        assert!(book.bind_task("team", &again, "instructions").0);
        assert!(
            book.reconcile_distillation(&[one], &[], 5)
                .follow_up
                .is_empty()
        );
    }

    #[test]
    fn reopening_needs_new_material_with_its_own_recent_date() {
        let mut book = OpenLoopsBook::default();
        let mut event = observation("Read the revised plan.");
        event.passages = BTreeMap::from([("a".into(), Some(1)), ("b".into(), Some(2))]);
        event.source_refs.push("src:note-002".into());
        let opened = book.reconcile_distillation(std::slice::from_ref(&event), &[], 3);
        let id = &opened.active[0].id;
        book.resolve(&resolve_req(id, "dismissed", "Already done"), "person", 4)
            .unwrap();
        event.opened_evidence = "A request to review the plan.".into();
        event.source_refs = vec!["src:note-008".into()];
        event.source = "Project outline".into();
        event.passages = BTreeMap::from([("a".into(), Some(5))]);
        let check = |book: &mut OpenLoopsBook, event: &DistilledOpenLoop| {
            let result = book.reconcile_distillation(std::slice::from_ref(event), &[], 6);
            assert!(result.active.is_empty() && result.newly_opened.is_empty());
        };
        check(&mut book, &event);
        event.source_refs.push("src:note-009".into());
        for at in [None, Some(2), Some(4), Some(7)] {
            event.passages.insert("changed".into(), at);
            check(&mut book, &event);
        }
        event.passages.insert("changed".into(), Some(6));
        let new = book.reconcile_distillation(&[event], &[], 6);
        assert_eq!(new.newly_opened.len(), 1);
        assert_eq!(&new.newly_opened[0].id, id);
    }

    #[test]
    fn an_older_ledger_loads_unlinked_and_new_episodes_do_not_reuse_a_task() {
        let mut book: OpenLoopsBook = serde_json::from_str(r#"{"items":[{"id":"loop-abc","title":"Review plan","fingerprint":"plan review","area":"Work","subArea":"Review","source":"Notes"}]}"#).unwrap();
        let now = 1_795_900_000_000;
        let mut event = observation("One reviewer");
        let start = book.reconcile_distillation(std::slice::from_ref(&event), &[], now);
        let item = &start.newly_opened[0];
        assert_eq!(item.id, "loop-abc");
        assert_eq!(book.bind_task("work", item, "task"), (true, true));
        let mut unverified = observation("Three reviewers");
        unverified.source_refs.clear();
        assert!(
            book.reconcile_distillation(&[unverified], &[], now + 1)
                .follow_up
                .is_empty()
        );
        assert!(
            book.reconcile_distillation(&[observation("[src:note-001]")], &[], now + 1)
                .follow_up
                .is_empty()
        );
        book.resolve(
            &resolve_req("loop-abc", "resolved", "Confirmed"),
            "person",
            now + 2,
        )
        .unwrap();
        event.evidence_date_iso = "2026-12-25".into();
        let reopened = book.reconcile_distillation(&[event], &[], now + 30 * 86_400_000);
        assert_eq!(reopened.newly_opened.len(), 1);
        assert!(reopened.newly_opened[0].linked_task.is_none());
        assert!(!book.current_open_loop(item));
    }

    #[tokio::test]
    async fn a_broken_ledger_cannot_be_overwritten_as_if_it_were_empty() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = crate::fixtures::hosting_device();
        let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
        let services = crate::PersonServices::of(host.workspaces());
        let person = &owner.user_public_key;
        let pending = pending_analysis(&services, person).await;
        let blob_dir = services.device_context_blob_dir(person);
        let vault_key = services.device_context_key(person);
        let damaged = b"{";
        accounts::sealed_blob::write(
            &blob_dir,
            &vault_key,
            OPEN_LOOPS_BLOB_KEY,
            damaged,
            MAX_OPEN_LOOPS_BYTES,
        )
        .unwrap();
        assert!(
            services
                .reconcile_device_open_loops(person, &pending, None, &[], &[])
                .await
                .is_err()
        );
        let bytes = accounts::sealed_blob::read(
            &blob_dir,
            &vault_key,
            OPEN_LOOPS_BLOB_KEY,
            MAX_OPEN_LOOPS_BYTES,
        )
        .unwrap()
        .unwrap();
        assert_eq!(bytes.as_slice(), damaged);
    }

    #[test]
    fn same_title_from_another_source_keeps_the_proposals_separate() {
        let mut book = OpenLoopsBook::default();
        let title = "Prepare quarterly report";
        let first = distilled("Work", "Finance", title, "Mail", "2026-11-27");
        let second = distilled("Work", "Finance", title, "Calendar", "2026-11-27");
        let original = book.reconcile_distillation(&[first], &[], 1);
        let id = &original.active[0].id;
        assert!(book.bind_proposal(id, "proposal"));
        let later = book.reconcile_distillation(&[second], &[], 2);
        assert_eq!(later.active.len(), 2);
        assert_eq!(later.newly_opened.len(), 1);
        assert_ne!(&later.newly_opened[0].id, id);
        assert!(later.newly_opened[0].linked_proposal_id.is_none());
        assert!(
            book.resolve(&resolve_req(title, "resolved", ""), "person", 3)
                .is_err()
        );
        assert!(
            book.resolve(&resolve_req("loop-0123456789", "resolved", ""), "person", 3)
                .is_err()
        );
        assert_eq!(book.items.len(), 2);
        let resolved = book
            .resolve(&resolve_req(id, "resolved", "Sent"), "person", 4)
            .unwrap();
        assert_eq!(resolved.linked_proposal_id.as_deref(), Some("proposal"));
        assert_eq!(book.view(false, 4).active, later.newly_opened);
    }

    #[test]
    fn a_full_scan_keeps_old_commitments_and_snoozes_until_a_place_opens() {
        let mut book = OpenLoopsBook::default();
        let incoming: Vec<_> = (0..MAX_OPEN_LOOPS)
            .map(|n| {
                distilled(
                    "Work",
                    "Review",
                    &format!("Review submission-{n:03}"),
                    "Mail",
                    "2026-11-27",
                )
            })
            .collect();
        let opened = book.reconcile_distillation(&incoming, &[], 1);
        assert_eq!(opened.active.len(), MAX_OPEN_LOOPS);
        let original = &opened.active[0].id;
        assert!(book.bind_proposal(original, "proposal"));
        let snoozed = &opened.active[1].id;
        book.resolve(&resolve_req(snoozed, "snoozed", ""), "person", 2)
            .unwrap();
        let another = distilled("Work", "Delivery", "New submission", "Mail", "2026-11-28");
        let capped = book.reconcile_distillation(std::slice::from_ref(&another), &[], 3);
        assert!(capped.newly_opened.is_empty() && capped.newly_resolved.is_empty());
        let next_day = 86_400_003;
        let woken = book.reconcile_distillation(&[], &[], next_day);
        assert_eq!(woken.active.len(), MAX_OPEN_LOOPS);
        assert!(woken.active.iter().any(|it| &it.id == snoozed));
        let closed = book
            .resolve(
                &resolve_req(original, "resolved", "Confirmed"),
                "person",
                next_day,
            )
            .unwrap();
        assert_eq!(closed.linked_proposal_id.as_deref(), Some("proposal"));
        let later = book.reconcile_distillation(&[another], &[], next_day + 1);
        assert_eq!(later.active.len(), MAX_OPEN_LOOPS);
        assert_eq!(later.newly_opened[0].title, "New submission");
    }

    #[test]
    fn operational_intel_tracks_plans_blockers_age_and_pulses() {
        let (mut book, t1) = (OpenLoopsBook::default(), 1_795_900_000_000_i64);
        let plan = DistilledPlan {
            scope: "work".into(),
            entity: "Acme".into(),
            horizon: "long-term".into(),
            title: "Expand into DACH enterprise".into(),
            status: "drifting".into(),
            target_date_iso: "2027-Q2".into(),
            evidence: "Strategy deck".into(),
            reality_check: "Zero customer calls in 14d".into(),
            ..DistilledPlan::default()
        };
        let blocker = DistilledBlocker {
            kind: "predicted".into(),
            scope: "work".into(),
            area: "Delivery".into(),
            title: "Review queue bottleneck before launch".into(),
            impact: "Slips Q1 release".into(),
            owner_or_dependency: "External security audit".into(),
            time_horizon: "1-2 weeks".into(),
            confidence: "medium".into(),
            evidence: "Unanswered thread 6d old".into(),
            blind_spots: "Slack not connected".into(),
            preventive_action: "Ping auditor today".into(),
            ..DistilledBlocker::default()
        };
        book.reconcile_operational_intel(
            std::slice::from_ref(&plan),
            std::slice::from_ref(&blocker),
            "Top risk: audit queue",
            t1,
        );
        assert_eq!(
            (book.plans.len(), book.blockers.len(), book.pulses.len()),
            (1, 1, 1)
        );
        let first_plan_seen = book.plans[0].first_seen_at_ms;
        let first_blk_seen = book.blockers[0].first_seen_at_ms;

        let t2 = t1 + 7 * 86_400_000;
        book.reconcile_operational_intel(&[plan], &[blocker], "Still waiting on auditor", t2);
        assert_eq!(
            (
                book.plans[0].first_seen_at_ms,
                book.blockers[0].first_seen_at_ms,
                book.pulses.len()
            ),
            (first_plan_seen, first_blk_seen, 2)
        );

        let turn_text = format_open_loops_for_turn(&book, t2);
        assert!(
            turn_text.contains("Goals & Plans")
                && turn_text.contains("RISK/EARLY-WARNING")
                && turn_text.contains("tracked 7d")
                && turn_text.contains("Slack not connected")
        );
        let distill_text = format_open_loops_for_distillation(&book, t2);
        assert!(
            distill_text.contains("Previously Tracked Plans")
                && distill_text.contains("Rolling Longitudinal Pulse History")
        );
    }
}
