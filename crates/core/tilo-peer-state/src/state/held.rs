//! The prerequisite queue: app messages held while what they wait for is
//! still in flight. A held message is never let go to make room: this device
//! answered its sender that it keeps it, and the queue is part of the
//! replica's durable state, so it lives on disk with the replica until what it
//! waits for lands and it is decided again.
use super::Route;
use super::{
    AdmissionError, AdmissionReport, DroppedInput, InputDisposition, MissingPrerequisite,
    NeighbourMsg, ReceiveOutcome, StatePeer, SystemTime,
};
use crate::admission::DropReason;

/// How a message is held: what it waits for, and whether it came as
/// retained history.
pub(super) struct Held {
    pub(super) retained_replay: bool,
    pub(super) prerequisite: MissingPrerequisite,
}

/// The authors whose certificate a held message waits for, the workspace's
/// host asked once each for the state that carries it. Not persisted: a device
/// that restarts subscribes afresh, and its host sends it that state anyway.
#[derive(Clone, Default)]
pub(super) struct CertificatesAsked {
    authors: std::collections::BTreeSet<[u8; 32]>,
}

pub(super) fn dropped_input(
    author: &[u8; 32],
    message: &NeighbourMsg,
    waiting_for: Option<MissingPrerequisite>,
    reason: DropReason,
) -> DroppedInput {
    let (app, record, sequence) = match message {
        NeighbourMsg::AppDocument {
            app_id,
            document_id,
            envelope,
            ..
        } => (app_id.clone(), document_id.clone(), envelope.seq),
        _ => (String::new(), String::new(), 0),
    };
    DroppedInput {
        author: *author,
        app,
        record,
        sequence,
        waiting_for,
        reason,
    }
}

impl StatePeer {
    /// Hold `message` until `prerequisite` arrives: every later workspace change
    /// and admitted document retries what is held. Every message is held, however
    /// many wait already: one let go to make room would be a change this device
    /// told its sender it keeps, and lost once the sender stops keeping it.
    pub(super) fn defer(
        &mut self,
        source: [u8; 32],
        message: NeighbourMsg,
        held: Held,
    ) -> Result<AdmissionReport, AdmissionError> {
        let Held {
            retained_replay,
            prerequisite,
        } = held;
        let bytes = crate::postcard_sink::encoded_len(&message, usize::MAX)
            .map_err(crate::AdmissionError::malformed)?;
        // A write held for the changes or the checkpoint its record builds on
        // waits for history: its sender holds it, and is asked for it. Held
        // already, it was asked for when it first came.
        let lacks_history = matches!(
            prerequisite,
            MissingPrerequisite::CausalDependencies | MissingPrerequisite::DocumentCheckpoint
        );
        let deferred = |lacks_history| {
            AdmissionReport::new(
                InputDisposition::RetryLater(prerequisite.clone()),
                ReceiveOutcome {
                    deferred: true,
                    lacks_history,
                    ..Default::default()
                },
            )
        };
        if self.core.pending.iter().any(|(key, prior, replayed)| {
            key == &source && *prior == message && *replayed == retained_replay
        }) {
            return Ok(deferred(false));
        }
        let mut report = deferred(lacks_history);
        if self.asks_state_for_certificate(&prerequisite, source) {
            report.summary.replay_wanted = true;
        }
        self.core.pending_bytes = self.core.pending_bytes.saturating_add(bytes);
        self.core
            .pending
            .push_back((source, message, retained_replay));
        Ok(report)
    }
    /// Whether a message waiting for `prerequisite` has this device ask the workspace's host
    /// for its state, `source`'s certificate being what it waits for: that certificate is in the
    /// state, and nothing this device holds carries it. Once per device: the host is not asked
    /// again while the same certificate is missing.
    fn asks_state_for_certificate(
        &mut self,
        prerequisite: &MissingPrerequisite,
        source: [u8; 32],
    ) -> bool {
        matches!(prerequisite, MissingPrerequisite::Certificate)
            && self.certificates_asked.authors.insert(source)
    }

    /// Let go `source`'s `message`, held here before: nothing of it is kept, and no number it was
    /// drafted under is taken by it, so its author's next write takes that number and is the one
    /// kept. A held write is decided here when what it waits for lands, so a local write that its
    /// author was told to write again would otherwise be applied under the number its retry took.
    pub(super) fn forget_held(&mut self, source: [u8; 32], message: &NeighbourMsg) {
        let held = self
            .core
            .pending
            .iter()
            .any(|(author, waiting, _)| *author == source && waiting == message);
        if !held {
            return;
        }
        let size = crate::postcard_sink::encoded_len(message, usize::MAX).unwrap_or_default();
        self.core
            .pending
            .retain(|(author, waiting, _)| !(*author == source && waiting == message));
        self.core.pending_bytes = self.core.pending_bytes.saturating_sub(size);
    }
    /// Decide every held message again now that the apps the workspace runs changed
    /// ([`crate::WorkspaceApps`]): a change set aside for the surface it names is taken in once
    /// the workspace has run that surface, and waits on otherwise. What each takes in is in the
    /// report, released writes included.
    pub fn redecide_set_aside(&mut self, now: SystemTime) -> AdmissionReport {
        let mut report = AdmissionReport::metadata(ReceiveOutcome::default());
        if !self.core.pending.is_empty() {
            self.retry_held(&mut report, now, false);
        }
        report
    }
    /// Whether `message` is a write sealed under its record's group: one that can seal the
    /// record, and so waits behind the record's cleartext writes.
    fn seals(message: &NeighbourMsg) -> bool {
        matches!(
            message,
            NeighbourMsg::AppDocument { envelope, .. } if envelope.encryption.is_some()
        )
    }

    /// Decide every held message again now that the input `into` reports on
    /// landed: what each takes in is added to `into`, released writes
    /// included, and one that still waits is held again.
    ///
    /// They are decided by record, cleartext before sealed, sequence and author, never in the
    /// order this copy received them: every copy holding the same messages decides them in the
    /// same order, so no two take in different ones.
    pub(super) fn retry_held(
        &mut self,
        into: &mut AdmissionReport,
        now: SystemTime,
        strict_report: bool,
    ) {
        let mut pending: Vec<_> = std::mem::take(&mut self.core.pending).into();
        // A write that seals a record waits behind the record's cleartext writes
        // ([`StatePeer::holds_cleartext_of`]). Decided together, the cleartext ones go first: held
        // none of them any more, the seal would otherwise be taken before the base it waits
        // behind, and the cleartext write it stands over would then be refused as one after the
        // seal.
        pending.sort_by_cached_key(|(author, message, replayed)| {
            let (route, sequence) = match super::written_route(message) {
                Some((route, sequence)) => (Some(route), sequence),
                None => (None, 0),
            };
            (route, Self::seals(message), sequence, *author, *replayed)
        });
        self.core.pending_bytes = 0;
        for (author, message, replayed) in pending {
            let held = message.clone();
            match self.receive_with_context(author, message, now, replayed, strict_report) {
                Ok(applied) => {
                    if let InputDisposition::RetryLater(waiting_for) = &applied.primary {
                        tracing::debug!(
                            author = %hex::encode(&author[..4]),
                            message = held.kind(),
                            %waiting_for,
                            "a held message still waits"
                        );
                        into.still_held.push(crate::admission::StillHeld {
                            message: held.clone(),
                            waiting_for: waiting_for.clone(),
                        });
                    }
                    into.changed |= applied.changed;
                    into.metadata_changed |= applied.metadata_changed;
                    into.rejected = into.rejected.saturating_add(applied.rejected);
                    into.released
                        .extend(applied.taken_in(author, held, replayed));
                    into.settled.extend(applied.settled);
                    into.summary.dropped.extend(applied.summary.dropped);
                }
                Err(error) => {
                    tracing::warn!(
                        author = %hex::encode(&author[..4]),
                        message = held.kind(),
                        %error,
                        "a message that waited was refused when it was decided again"
                    );
                    into.rejected = into.rejected.saturating_add(1);
                }
            }
        }
        into.deferred = !self.core.pending.is_empty();
    }
    /// Whether a cleartext write of `route` is held here for what it builds
    /// on. A write sealing the record waits behind it
    /// ([`MissingPrerequisite::CausalDependencies`]).
    /// Whether a change of `record` of `app` waits here for what it builds on: the record is the
    /// workspace's already, and lands once that arrives.
    #[must_use]
    pub fn holds_waiting(&self, app: &str, record: &str) -> bool {
        self.core.pending.iter().any(|(_, message, _)| {
            matches!(message, NeighbourMsg::AppDocument { app_id, document_id, .. }
                if app_id == app && document_id == record)
        })
    }

    /// Whether a change of a record whose id `record` says yes to waits here for what it builds
    /// on, whichever app's it is: a reader that names a record by its kind and id, and not by the
    /// readers its id starts with, asks this.
    #[must_use]
    pub fn holds_waiting_where(&self, record: impl Fn(&str) -> bool) -> bool {
        self.core.pending.iter().any(|(_, message, _)| {
            matches!(message, NeighbourMsg::AppDocument { document_id, .. } if record(document_id))
        })
    }

    pub(super) fn holds_cleartext_of(&self, route: &Route) -> bool {
        self.core.pending.iter().any(|(_, message, _)| {
            matches!(message, NeighbourMsg::AppDocument { app_id, document_id, envelope, .. }
                if *app_id == route.app && *document_id == route.record && envelope.encryption.is_none())
        })
    }
    /// Forget the authors whose certificate has landed since: a held write of
    /// theirs is decided again as any held message is, and the next write of
    /// an author missing one again asks for the state anew.
    pub(super) fn forget_certified(&mut self) {
        let certificates = &self.core.certificates;
        self.certificates_asked
            .authors
            .retain(|author| !certificates.contains_key(author));
    }
}
