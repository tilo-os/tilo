//! Stateful, encrypted-at-rest Open Loops ledger for `so.tilo.assistant/assistant.context`.

use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use tilo_actions::remote::person_device_context::{
    CompanyBlueprintRecord, ExecutiveDossierRecord, MAX_OPEN_LOOPS, MAX_RESOLVED_LOOPS,
    OpenLoopItem, OpenLoopState, OpenLoopsResult, OperationalBlockerItem, ResolveLoopRequest,
    ResolveLoopResult, Stage2SortSummaryRecord, StrategicPlanItem, truncate_utf8,
};

use crate::person_doc_store::short_id;

pub(super) const OPEN_LOOPS_BLOB_KEY: &str = "_open_loops";
pub(super) const MAX_OPEN_LOOPS_BYTES: usize = 1024 * 1024;
const MAX_AI_CHAT_SCORE_CACHE: usize = 6_000;
const PRIOR_CTA_HEADING: &str = "## Open Calls to Action";

#[derive(Clone, Debug, Default)]
pub struct DistilledOpenLoop {
    pub area: String,
    pub sub_area: String,
    pub title: String,
    pub state: OpenLoopState,
    pub source: String,
    pub opened_evidence: String,
    pub watch_for: String,
    pub suggested_action: String,
    pub evidence_date_iso: String,
    pub source_refs: Vec<String>,
    pub provenance: String,
    pub whose_move: String,
    pub deadline_kind: String,
}

#[derive(Clone, Debug, Default)]
pub struct DistilledResolution {
    pub loop_id: String,
    pub evidence: String,
}

#[derive(Clone, Debug, Default)]
pub struct ReconciledOpenLoops {
    pub active: Vec<OpenLoopItem>,
    pub newly_opened: Vec<OpenLoopItem>,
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
    #[serde(default)]
    pub items: Vec<OpenLoopItem>,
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
    format!("loop-{}", hash.as_str().get(..10).unwrap_or(hash.as_str()))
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

#[allow(dead_code, reason = "used by date formatting helpers and tests")]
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

fn parse_iso_day_end_ms(raw: &str) -> Option<i64> {
    let mut parts = raw.trim().get(..10)?.split('-');
    let (year, month, day): (i32, u32, u32) = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    if !(1970..=2200).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    Some(
        days_from_civil(year, month, day)
            .saturating_mul(86_400_000)
            .saturating_add(86_399_000),
    )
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
    }
    item.resolved_by = clean_line(actor, 64);
    if !evidence.is_empty() {
        evidence.clone_into(&mut item.resolved_evidence);
    } else if item.resolved_evidence.is_empty() {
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
    pub fn wake_expired_snoozes(&mut self, now_ms: i64) {
        for item in &mut self.items {
            if item.state == OpenLoopState::Snoozed
                && item.snoozed_until_ms.is_some_and(|u| now_ms >= u)
            {
                (item.state, item.snoozed_until_ms, item.updated_at_ms) =
                    (OpenLoopState::Open, None, now_ms);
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

    fn merge_distilled_candidate(
        &mut self,
        cand: &DistilledOpenLoop,
        now_ms: i64,
        matched: &mut HashSet<String>,
        newly_opened: &mut Vec<OpenLoopItem>,
    ) {
        if !cand.state.is_active() {
            return;
        }
        let (title, fp) = {
            let t = clean_line(&cand.title, 140);
            let f = loop_fingerprint(&t);
            (t, f)
        };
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

        if let Some(ex) = self
            .items
            .iter_mut()
            .find(|it| it.fingerprint == fp || titles_match(&it.title, &title))
        {
            matched.insert(ex.id.clone());
            if ex.state == OpenLoopState::Snoozed && ex.snoozed_until_ms.is_some_and(|u| now_ms < u)
            {
                ex.last_verified_at_ms = now_ms;
                return;
            }
            if ex.state.is_closed() {
                let reopened = ex
                    .resolved_at_ms
                    .zip(parse_iso_day_end_ms(&evidence_date_iso))
                    .is_some_and(|(closed_ms, ev_ms)| {
                        ev_ms > closed_ms.saturating_add(12 * 3_600_000)
                    });
                if !reopened {
                    ex.last_verified_at_ms = now_ms;
                    return;
                }
                (ex.opened_at_ms, ex.resolved_at_ms, ex.linked_proposal_id) = (now_ms, None, None);
                ex.resolved_evidence.clear();
                ex.resolved_by.clear();
            }
            (ex.area, ex.sub_area, ex.title, ex.state) = (area, sub_area, title, cand.state);
            apply_non_empty(&mut ex.source, source);
            apply_non_empty(&mut ex.opened_evidence, opened_evidence);
            apply_non_empty(&mut ex.watch_for, watch_for);
            apply_non_empty(&mut ex.suggested_action, suggested_action);
            apply_non_empty(&mut ex.evidence_date_iso, evidence_date_iso);
            if !cand.source_refs.is_empty() {
                ex.source_refs.clone_from(&cand.source_refs);
            }
            apply_non_empty(&mut ex.provenance, clean_line(&cand.provenance, 32));
            apply_non_empty(&mut ex.whose_move, clean_line(&cand.whose_move, 32));
            apply_non_empty(&mut ex.deadline_kind, clean_line(&cand.deadline_kind, 32));
            (ex.updated_at_ms, ex.last_verified_at_ms) = (now_ms, now_ms);
            if ex.linked_proposal_id.is_none() {
                newly_opened.push(ex.clone());
            }
        } else {
            let mut id = stable_loop_id(&fp);
            if self.items.iter().any(|it| it.id == id) {
                id = short_id("loop-", 10);
            }
            let item = OpenLoopItem {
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
                linked_proposal_id: None,
                source_refs: cand.source_refs.clone(),
                provenance: clean_line(&cand.provenance, 32),
                whose_move: clean_line(&cand.whose_move, 32),
                deadline_kind: clean_line(&cand.deadline_kind, 32),
            };
            matched.insert(item.id.clone());
            newly_opened.push(item.clone());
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
        let (mut newly_resolved, mut newly_opened) = (Vec::new(), Vec::new());

        let explicit_map: BTreeMap<String, String> = explicit_resolved
            .iter()
            .filter_map(|r| {
                let key = r.loop_id.trim().to_ascii_lowercase();
                (!key.is_empty()).then(|| (key, clean_line(&r.evidence, 220)))
            })
            .collect();
        for item in &mut self.items {
            if item.state.is_active()
                && let Some(ev) = explicit_map.get(&item.id.to_ascii_lowercase())
            {
                close_item(
                    item,
                    OpenLoopState::Resolved,
                    now_ms,
                    "distillation",
                    ev,
                    "Verified completed in newer evidence.",
                );
                newly_resolved.push(item.clone());
            }
        }
        let mut matched = HashSet::new();
        for cand in incoming {
            self.merge_distilled_candidate(cand, now_ms, &mut matched, &mut newly_opened);
        }
        for item in &mut self.items {
            if item.state.is_active() && !matched.contains(&item.id) {
                close_item(
                    item,
                    OpenLoopState::Resolved,
                    now_ms,
                    "distillation",
                    "",
                    "No longer open in latest audited Mac & live context.",
                );
                newly_resolved.push(item.clone());
            }
        }
        self.trim();
        ReconciledOpenLoops {
            active: self.view(false, now_ms).active,
            newly_opened,
            newly_resolved,
        }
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
        let (ref_lower, ref_fp) = (raw_ref.to_ascii_lowercase(), loop_fingerprint(raw_ref));
        let matches_ref = |it: &OpenLoopItem| {
            it.fingerprint == ref_fp
                || it.title.to_ascii_lowercase().contains(&ref_lower)
                || titles_match(&it.title, raw_ref)
        };
        let found_idx = self
            .items
            .iter()
            .position(|it| it.id.eq_ignore_ascii_case(raw_ref))
            .or_else(|| {
                self.items
                    .iter()
                    .position(|it| it.state.is_active() && matches_ref(it))
            })
            .or_else(|| self.items.iter().position(matches_ref));
        let default_ev = format!("Marked {} by {actor}.", target_state.as_str());

        let item = if let Some(ex) = found_idx.and_then(|i| self.items.get_mut(i)) {
            ex.snoozed_until_ms = snoozed_until_ms;
            close_item(ex, target_state, now_ms, actor, &evidence, &default_ev);
            ex.clone()
        } else {
            let fp = if ref_fp.is_empty() { ref_lower } else { ref_fp };
            let created = OpenLoopItem {
                id: stable_loop_id(&fp),
                fingerprint: fp,
                area: "General".to_owned(),
                sub_area: String::new(),
                title: clean_line(raw_ref, 140),
                state: target_state,
                source: "Resolved directly".to_owned(),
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
                linked_proposal_id: None,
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
        item.linked_proposal_id = Some(proposal_id.to_owned());
        true
    }

    fn trim(&mut self) {
        let (mut active, mut rest): (Vec<_>, Vec<_>) =
            self.items.drain(..).partition(|it| it.state.is_active());
        active.sort_by(|l, r| {
            state_rank(l.state)
                .cmp(&state_rank(r.state))
                .then_with(|| r.updated_at_ms.cmp(&l.updated_at_ms))
        });
        active.truncate(MAX_OPEN_LOOPS);
        rest.sort_by_key(|it| std::cmp::Reverse(it.updated_at_ms));
        rest.truncate(MAX_RESOLVED_LOOPS);
        self.items = active;
        self.items.extend(rest);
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
        "\n## Longitudinal Operational Ledger (Prior Plans, Blockers, Loops & Dismissals)\n(Use this to track multi-week drift, persistent blockers, and closing signals. Emit `resolvedLoopIds` for any active loop proven done. NEVER resurrect closed/dismissed loops unless a genuinely NEW event happened AFTER closure.)\n",
    );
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
            let _ = writeln!(
                out,
                "- [{}] ({}) [{} / {}] {} — {} (watch: {})",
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
    fn open_loops_lifecycle_reconcile_dismiss_and_old_strip() {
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

        let disappeared = book.reconcile_distillation(&[], &[], t1 + 31 * 86_400_000);
        assert!(
            disappeared.active.is_empty()
                && disappeared.newly_resolved[0].linked_proposal_id.as_deref() == Some("prop-2")
        );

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
