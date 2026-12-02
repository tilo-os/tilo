//! The sealed records this device decides writes over, kept opened between writes.
//!
//! A write of a sealed record is decided over the record the writes before it build
//! ([`super::sealed_compaction::take_write`]). Opening the whole history for every write this
//! device drafts or receives made each write cost the record's history; the record is kept opened
//! here instead, as a reader keeps it ([`KeptDocument`]), and each use opens only the writes
//! sealed since. It is a cache of what was decided: a history that was compacted or replaced is
//! opened again from its start, a write the workspace's rules refuse never enters it, and nothing
//! of it is stored.
//!
//! What it holds is plaintext this device's keys opened, so it lives in this device's memory,
//! shared by every copy of its state, and decides only this device's own drafts and verdicts.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use automerge::AutoCommit;
use collab_types::SignedOp;
use parking_lot::Mutex;
use web_time::SystemTime;

use super::document_capture::{DraftedWrite, OpenSealed, OpenedTo};
use super::{KeptDocument, Route, StatePeer};

/// Most bytes kept opened across every record, the least recently used let go first: one that is
/// let go is opened again from its history when it is next used.
const MAX_KEPT_BYTES: usize = 64 * 1024 * 1024;

/// The sealed records this device keeps opened to decide writes over.
#[derive(Clone, Default)]
pub(crate) struct DecidedRecords(Arc<Mutex<Records>>);

#[derive(Default)]
struct Records {
    records: BTreeMap<Route, Decided>,
    /// A count of uses, the last of each record's kept beside it.
    uses: u64,
}

#[derive(Default)]
struct Decided {
    kept: KeptDocument,
    used: u64,
}

/// A write of a sealed record this device's verdict refuses: the write, and the refusal.
pub(crate) type Verdict = (SignedOp, Box<crate::ChangeRefused>);

impl Records {
    /// `route` opened as far as its history goes, for `device` to decide over: `None` where it is
    /// kept in the clear, or its history does not open here now.
    fn opened(
        &mut self,
        peer: &StatePeer,
        device: [u8; 32],
        route: &Route,
        now: SystemTime,
        open: OpenSealed<'_>,
    ) -> Option<&mut Decided> {
        self.uses = self.uses.saturating_add(1);
        let uses = self.uses;
        let decided = self.records.entry(route.clone()).or_default();
        decided.used = uses;
        let opened = peer
            .open_document(
                device,
                (&route.app, &route.record),
                now,
                usize::MAX,
                Some(open),
                &mut decided.kept,
            )
            .is_ok();
        self.trim(route);
        let decided = self.records.get_mut(route)?;
        (opened && decided.kept.is_open()).then_some(decided)
    }

    /// Let go of the least recently used records, `route` aside, until what is kept fits.
    fn trim(&mut self, route: &Route) {
        let mut kept: usize = self
            .records
            .values()
            .map(|decided| decided.kept.size())
            .sum();
        while kept > MAX_KEPT_BYTES {
            let Some(oldest) = self
                .records
                .iter()
                .filter(|(at, decided)| *at != route && decided.kept.is_open())
                .min_by_key(|(_, decided)| decided.used)
                .map(|(at, _)| at.clone())
            else {
                return;
            };
            if let Some(decided) = self.records.get_mut(&oldest) {
                kept = kept.saturating_sub(decided.kept.size());
                decided.kept.forget();
            }
        }
    }
}

impl StatePeer {
    /// `decide`, given `record` of `app` as this device (`device`) opens its history with `open`:
    /// the record a write of it is decided over. `None` where the record is kept in the clear, or
    /// its history does not open here now, and the write is decided where it is read. Answers
    /// where in the history the record it was given stands, for [`Self::keep_own_draft`].
    #[allow(
        clippy::significant_drop_tightening,
        reason = "what is kept is read under its lock, which no other use of it may take meanwhile"
    )]
    pub(crate) fn over_decided_record<R>(
        &self,
        device: [u8; 32],
        (app, record): (&str, &str),
        now: SystemTime,
        open: OpenSealed<'_>,
        decide: impl FnOnce(Option<&AutoCommit>) -> R,
    ) -> (R, Option<OpenedTo>) {
        // A record this device holds nothing of has no history yet: a write of it founds it, over
        // the empty record every reader opens its first write onto.
        if !self.holds_document(app, record) {
            return (decide(Some(&AutoCommit::new())), Some(OpenedTo::NOTHING));
        }
        let route = Route {
            app: app.into(),
            record: record.into(),
        };
        let mut records = self.decided.0.lock();
        let opened = records.opened(self, device, &route, now, open);
        let at = opened.as_ref().and_then(|decided| decided.kept.opened_to());
        (decide(opened.and_then(|decided| decided.kept.record())), at)
    }

    /// Keep `write`, this device's own write of `record` of `app` drafted as `plaintext` and
    /// decided over the record as it stood at `at` ([`Self::over_decided_record`]), for the next
    /// read of the record: once the history holds it just there, it is taken as drafted, never
    /// opened and decided again. A write that does not land there, or lands refused, is opened
    /// and decided as every other write is.
    pub(crate) fn keep_own_draft(
        &self,
        (app, record): (&str, &str),
        at: OpenedTo,
        write: &SignedOp,
        plaintext: Vec<u8>,
    ) {
        let route = Route {
            app: app.into(),
            record: record.into(),
        };
        let mut records = self.decided.0.lock();
        let decided = if at == OpenedTo::NOTHING {
            Some(records.records.entry(route).or_default())
        } else {
            records.records.get_mut(&route)
        };
        if let Some(decided) = decided {
            decided
                .kept
                .keep_drafted(at, DraftedWrite::of(write, plaintext));
        }
    }

    /// The writes of `record` of `app` the workspace's rules refuse, as this device (`device`)
    /// opens its history with `open`. A refused write its author wrote past (a later write of
    /// theirs was taken in) is no longer said: a refusal shows until its author's next write
    /// lands.
    #[allow(
        clippy::significant_drop_tightening,
        reason = "what is kept is read under its lock, which no other use of it may take meanwhile"
    )]
    pub(crate) fn opened_verdicts(
        &self,
        device: [u8; 32],
        (app, record): (&str, &str),
        now: SystemTime,
        open: OpenSealed<'_>,
    ) -> Vec<Verdict> {
        let route = Route {
            app: app.into(),
            record: record.into(),
        };
        let Some(document) = self.core.documents.get(&route) else {
            return Vec::new();
        };
        let mut records = self.decided.0.lock();
        let Some(decided) = records.opened(self, device, &route, now, open) else {
            return Vec::new();
        };
        let refused: BTreeSet<usize> = decided
            .kept
            .verdicts()
            .iter()
            .map(|(index, _)| *index)
            .collect();
        let sealed: Vec<super::backend::Written> = document.sealed.written().collect();
        let mut verdicts = Vec::new();
        for (index, refusal) in decided.kept.verdicts() {
            let Some(write) = sealed.get(*index) else {
                continue;
            };
            let written_past = sealed.iter().enumerate().any(|(at, later)| {
                later.author == write.author && later.seq > write.seq && !refused.contains(&at)
            });
            if !written_past && let Some(write) = document.sealed.get(*index) {
                verdicts.push((write.into_owned(), refusal.clone()));
            }
        }
        verdicts
    }

    /// The sealed records this state holds, by app and record.
    pub(crate) fn sealed_records(&self) -> Vec<(String, String)> {
        self.core
            .documents
            .iter()
            .filter(|(_, document)| document.encryption_required)
            .map(|(route, _)| (route.app.clone(), route.record.clone()))
            .collect()
    }
}
