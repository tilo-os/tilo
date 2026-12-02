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

/// Each record under a lock of its own: opening one record's history never holds up a write of
/// another, which opens its own meanwhile. The map is held only to find a record, to note what
/// a use of it left kept, and to let the least recently used ones go.
#[derive(Default)]
struct Records {
    records: BTreeMap<Route, Slot>,
    /// A count of uses, the last of each record's kept beside it.
    uses: u64,
}

/// A record kept opened, with its last use and the bytes that use left kept: read without the
/// record's own lock, which a use of it may hold meanwhile.
#[derive(Default)]
struct Slot {
    decided: Arc<Mutex<Decided>>,
    used: u64,
    size: usize,
}

#[derive(Default)]
struct Decided {
    kept: KeptDocument,
}

/// A write of a sealed record this device's verdict refuses: the write, and the refusal.
pub(crate) type Verdict = (SignedOp, Box<crate::ChangeRefused>);

impl DecidedRecords {
    /// `route`'s record, kept or new, marked as used now.
    fn record(&self, route: &Route) -> Arc<Mutex<Decided>> {
        let mut records = self.0.lock();
        records.uses = records.uses.saturating_add(1);
        let uses = records.uses;
        let slot = records.records.entry(route.clone()).or_default();
        slot.used = uses;
        let decided = Arc::clone(&slot.decided);
        drop(records);
        decided
    }

    /// `route`'s record where one is kept.
    fn kept(&self, route: &Route) -> Option<Arc<Mutex<Decided>>> {
        self.0
            .lock()
            .records
            .get(route)
            .map(|slot| Arc::clone(&slot.decided))
    }

    /// Note that a use of `route`'s record left `size` bytes kept, and let go of the least
    /// recently used records, `route` aside, until what is kept fits. A record another use holds
    /// now is passed over: a later trim lets it go once it is not held.
    #[allow(
        clippy::significant_drop_tightening,
        reason = "the records are let go of under the map's lock, which no other use may take meanwhile"
    )]
    fn trim(&self, route: &Route, size: usize) {
        let mut records = self.0.lock();
        if let Some(slot) = records.records.get_mut(route) {
            slot.size = size;
        }
        let mut kept: usize = records.records.values().map(|slot| slot.size).sum();
        if kept <= MAX_KEPT_BYTES {
            return;
        }
        let mut idle: Vec<(u64, &mut Slot)> = records
            .records
            .iter_mut()
            .filter(|(at, slot)| *at != route && slot.size > 0)
            .map(|(_, slot)| (slot.used, slot))
            .collect();
        idle.sort_by_key(|(used, _)| *used);
        for (_, slot) in idle {
            if kept <= MAX_KEPT_BYTES {
                return;
            }
            if let Some(mut decided) = slot.decided.try_lock() {
                kept = kept.saturating_sub(slot.size);
                decided.kept.forget();
                slot.size = 0;
            }
        }
    }
}

impl Decided {
    /// The record opened as far as its history goes, for `device` to decide over: `None` where it
    /// is kept in the clear, or its history does not open here now.
    fn opened(
        &mut self,
        peer: &StatePeer,
        device: [u8; 32],
        route: &Route,
        now: SystemTime,
        open: OpenSealed<'_>,
    ) -> Option<&mut Self> {
        let opened = peer
            .open_document(
                device,
                (&route.app, &route.record),
                now,
                usize::MAX,
                Some(open),
                &mut self.kept,
            )
            .is_ok();
        (opened && self.kept.is_open()).then_some(self)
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
        let record = self.decided.record(&route);
        let (decided, size) = {
            let mut record = record.lock();
            let opened = record.opened(self, device, &route, now, open);
            let at = opened.as_ref().and_then(|decided| decided.kept.opened_to());
            let decided = (decide(opened.and_then(|decided| decided.kept.record())), at);
            (decided, record.kept.size())
        };
        self.decided.trim(&route, size);
        decided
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
        let decided = if at == OpenedTo::NOTHING {
            Some(self.decided.record(&route))
        } else {
            self.decided.kept(&route)
        };
        if let Some(decided) = decided {
            decided
                .lock()
                .kept
                .keep_drafted(at, DraftedWrite::of(write, plaintext));
        }
    }

    /// The writes of `record` of `app` the workspace's rules refuse, as this device (`device`)
    /// opens its history with `open`. A refused write its author wrote past (a later write of
    /// theirs was taken in) is no longer said: a refusal shows until its author's next write
    /// lands.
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
        let (verdicts, size) = self.verdicts_opened(device, &route, now, open);
        self.decided.trim(&route, size);
        verdicts
    }

    /// [`Self::opened_verdicts`] of `route`, opened as far as its history goes, and the bytes the
    /// record keeps opened now.
    #[allow(
        clippy::significant_drop_tightening,
        reason = "what is kept is read under its lock, which no other use of it may take meanwhile"
    )]
    fn verdicts_opened(
        &self,
        device: [u8; 32],
        route: &Route,
        now: SystemTime,
        open: OpenSealed<'_>,
    ) -> (Vec<Verdict>, usize) {
        let Some(document) = self.core.documents.get(route) else {
            return (Vec::new(), 0);
        };
        let record = self.decided.record(route);
        let mut record = record.lock();
        let Some(decided) = record.opened(self, device, route, now, open) else {
            return (Vec::new(), record.kept.size());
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
        (verdicts, decided.kept.size())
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
