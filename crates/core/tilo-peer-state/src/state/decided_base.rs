//! The record a sealed write is decided over.
//!
//! A device holds a sealed record's history, not its plaintext: the copy it keeps of a record
//! sealed from its start is empty. A write's changes are decided by the units of the record they
//! write, so an opened write is decided over the record its history's earlier writes build, in
//! the order the history holds them. Every device holding the same history reaches the same
//! verdicts. Only what was taken in builds it: a write the workspace's rules refuse stays out,
//! and every write after it is decided without it, as a reader reads the record.

use automerge::AutoCommit;
use collab_types::DocumentMutation;

use super::sealed_compaction::{WriteMerge, merge_write};

/// A sealed record's plaintext as the writes of its history taken in so far build it, in the
/// history's order: what the next write is decided over.
#[derive(Clone, Default)]
pub(crate) struct DecidedBase {
    record: AutoCommit,
    /// Writes taken in whose own base is not in `record` yet: merged once a later write brings it.
    waiting: Vec<DocumentMutation>,
}

impl DecidedBase {
    /// The record before any write of its history: the cleartext part the history opens onto.
    pub(super) fn over(record: AutoCommit) -> Self {
        Self {
            record,
            waiting: Vec::new(),
        }
    }

    /// The record the next write is decided over.
    pub(crate) const fn record(&self) -> &AutoCommit {
        &self.record
    }

    /// The record, to decide writes over apart from this.
    pub(crate) fn into_record(self) -> AutoCommit {
        self.record
    }

    /// Take in `mutation`: a write decided and taken in, or what a checkpoint reads as. One that
    /// builds on changes not here yet waits for a later write to bring them. One that does not
    /// merge is read without, as a reader of the record reads it.
    ///
    /// # Errors
    /// This device could not merge it: the record it builds would differ from every other
    /// device's.
    pub(crate) fn take(&mut self, mutation: &DocumentMutation) -> Result<(), String> {
        match merge_write(&mut self.record, mutation) {
            WriteMerge::Applied => self.merge_waiting(),
            WriteMerge::Waiting => {
                self.waiting.push(mutation.clone());
                Ok(())
            }
            WriteMerge::AlreadyHeld { .. } | WriteMerge::Refused(_) => Ok(()),
            WriteMerge::Device(why) => Err(why),
        }
    }

    /// Merge the writes that waited, until none of them merges any more.
    fn merge_waiting(&mut self) -> Result<(), String> {
        loop {
            let before = self.waiting.len();
            let mut still = Vec::with_capacity(before);
            for mutation in std::mem::take(&mut self.waiting) {
                match merge_write(&mut self.record, &mutation) {
                    WriteMerge::Waiting => still.push(mutation),
                    WriteMerge::Applied
                    | WriteMerge::AlreadyHeld { .. }
                    | WriteMerge::Refused(_) => {}
                    WriteMerge::Device(why) => return Err(why),
                }
            }
            self.waiting = still;
            if self.waiting.is_empty() || self.waiting.len() == before {
                return Ok(());
            }
        }
    }
}
