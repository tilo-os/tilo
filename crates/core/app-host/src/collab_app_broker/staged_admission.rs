//! Journal transitions nobody hears of before they are durable: an admitted
//! invocation, delivered and acknowledged once its admission is written,
//! and a definite outcome, published once its terminal record is.

use crate::BrokerError;
use std::sync::Arc;

use tokio::sync::mpsc;

use super::{
    AppBrokerState, InvocationCompletion, InvocationEnvelope, InvocationJob, PendingInvocation,
    offload_api,
};

/// An invocation admitted in the journal, which nobody hears of (neither
/// its application nor its asker) before the admission is durable.
#[must_use = "an admission is acknowledged and delivered only by starting it"]
pub struct StagedJob {
    pub(super) admitted: tilo_invocation_journal::Durable,
    pub(super) start: Admitted,
}

pub(super) enum Admitted {
    /// Kept only as a report of the application's own local run.
    Reported(InvocationJob),
    /// To be handed to the application.
    Delivered(Box<Delivery>),
}

pub(super) struct Delivery {
    pub(super) id: u64,
    pub(super) completion: std::sync::mpsc::Receiver<InvocationCompletion>,
    pub(super) pending: PendingInvocation,
    pub(super) envelope: InvocationEnvelope,
    pub(super) sender: mpsc::UnboundedSender<InvocationEnvelope>,
    pub(super) offload: Option<(
        Arc<dyn tilo_actions::offload::ActionOffload>,
        tilo_actions::offload::OffloadRequest,
        tilo_actions::remote::InvokeRequest,
    )>,
    pub(super) untrusted: bool,
}

impl StagedJob {
    /// The job's handle, known before it starts.
    pub(crate) fn id(&self) -> u64 {
        match &self.start {
            Admitted::Reported(job) => job.id,
            Admitted::Delivered(delivery) => delivery.id,
        }
    }

    /// Wait for the admission without holding the broker's loop, then
    /// deliver it: only now may the asker be told it was accepted.
    pub async fn start(self, state: &AppBrokerState) -> Result<InvocationJob, String> {
        self.admitted.wait().await?;
        state.start_admitted(self.start)
    }

    /// Start it once durable and hand `then` the outcome, without waiting
    /// here: for a caller answered through a [`Pending`]. The journal resolves
    /// its write on a thread of its own, which must not take the broker, so the
    /// work goes to the turn that owns it.
    pub(crate) fn start_then(
        self,
        state: &Arc<AppBrokerState>,
        then: impl FnOnce(Result<InvocationJob, String>) + Send + 'static,
    ) {
        let start = self.start;
        state.when_durable(self.admitted, move |state, outcome| {
            then(outcome.and_then(|()| state.start_admitted(start)));
        });
    }

    /// [`Self::start`] on a thread that may block, never the broker's loop.
    ///
    /// # Errors
    /// As [`Self::start`].
    pub fn start_blocking(self, state: &AppBrokerState) -> Result<InvocationJob, String> {
        self.admitted.wait_blocking()?;
        state.start_admitted(self.start)
    }
}

/// A definite outcome staged in the journal, heard by nobody before it is
/// durable.
#[must_use = "a definite outcome is heard only once settled"]
pub(super) struct DefiniteOutcome<'a> {
    pub(super) state: &'a AppBrokerState,
    pub(super) id: Option<u64>,
    pub(super) durable: tilo_invocation_journal::Durable,
}

impl DefiniteOutcome<'_> {
    /// Wait for the write without holding the broker's loop, then tell the
    /// caller. The invocation is left to expiry and disconnects again.
    pub(super) async fn settle(mut self) -> Result<(), String> {
        let durable = std::mem::replace(
            &mut self.durable,
            tilo_invocation_journal::Durable::settled(),
        );
        durable.wait().await
    }
}

impl Drop for DefiniteOutcome<'_> {
    fn drop(&mut self) {
        if let Some(id) = self.id
            && let Ok(mut committing) = self.state.committing_invocations.lock()
        {
            committing.remove(&id);
        }
    }
}

impl AppBrokerState {
    /// The journal write invocation `invocation` waits for, if any: the
    /// last of its transitions staged.
    pub(super) fn journal_in_flight(
        &self,
        invocation: &tilo_actions::InvocationId,
    ) -> tilo_invocation_journal::Durable {
        self.journal
            .lock()
            .ok()
            .and_then(|journal| {
                journal
                    .as_ref()
                    .ok()?
                    .as_ref()
                    .map(|journal| journal.in_flight(invocation))
            })
            .unwrap_or_else(tilo_invocation_journal::Durable::settled)
    }

    /// Run `work` with this broker for `durable`'s outcome: now when nothing is
    /// in flight, else on the turn. The journal resolves a write on a thread of
    /// its own, which must not take the broker, so work that needs it goes
    /// there.
    pub(super) fn when_durable(
        self: &Arc<Self>,
        durable: tilo_invocation_journal::Durable,
        work: impl FnOnce(&Self, Result<(), String>) + Send + 'static,
    ) {
        if durable.is_settled() {
            return work(self, Ok(()));
        }
        let turn_work = Arc::clone(&self.turn_work);
        durable.then(move |outcome| {
            turn_work.hand(Box::new(move |state| work(state, outcome)));
        });
    }

    /// Write `update`, invocation `id`'s definite outcome, if `peer_id`'s
    /// invocation still stands at `staged`; heard by nobody, and the loop
    /// free, until it is durable.
    #[expect(
        clippy::significant_drop_tightening,
        reason = "the pending entry borrows the registry until it is staged; the lint misreads the borrow"
    )]
    pub(super) async fn settle_definite_outcome(
        &self,
        peer_id: u64,
        id: u64,
        staged: &tilo_actions::InvocationUpdate,
        update: &tilo_actions::InvocationUpdate,
    ) -> Result<(), BrokerError> {
        let outcome = {
            let registry = self
                .pending_invocations
                .lock()
                .map_err(|_| BrokerError::failed("invocation registry unavailable".into()))?;
            let pending = registry
                .get(&id)
                .filter(|pending| pending.peer_id == peer_id && &pending.update == staged)
                .ok_or_else(|| {
                    BrokerError::failed(
                        "invocation changed while committing; outcome unknown".into(),
                    )
                })?;
            self.stage_definite_outcome(id, pending, update)
                .map_err(BrokerError::failed)?
        };
        outcome.settle().await.map_err(BrokerError::failed)
    }

    pub(super) fn start_admitted(&self, admitted: Admitted) -> Result<InvocationJob, String> {
        match admitted {
            Admitted::Reported(job) => Ok(job),
            Admitted::Delivered(delivery) => self.deliver_admitted(*delivery),
        }
    }

    /// The page withdrew while the journal was writing the approval. No application
    /// received the call, so the terminal record can be cancelled without running it.
    fn retire_withdrawn_question(
        &self,
        id: u64,
        pending: &PendingInvocation,
    ) -> Result<(), String> {
        let broker = self.itself.upgrade().ok_or("the broker has stopped")?;
        let invocation = pending.update.invocation();
        let owner = pending.completion_owner();
        let cancelled = tilo_actions::InvocationUpdate::Cancelled {
            invocation,
            message: None,
        };
        let mut outcome = self.stage_definite_outcome(id, pending, &cancelled)?;
        let durable = std::mem::replace(
            &mut outcome.durable,
            tilo_invocation_journal::Durable::settled(),
        );
        // This id never entered the pending registry. No expiry or disconnect can take
        // it, and the journal's writer still orders and confirms the cancellation.
        drop(outcome);
        broker.when_durable(durable, move |state, result| {
            let update = match result {
                Ok(()) => cancelled,
                Err(error) => {
                    tracing::warn!(%error, "the journal did not confirm the cancelled page request");
                    tilo_invocation_journal::unknown(invocation)
                }
            };
            state.record_completion(id, owner, update);
        });
        Ok(())
    }

    /// Hand admission `delivery`, now durable, to its application.
    fn deliver_admitted(&self, delivery: Delivery) -> Result<InvocationJob, String> {
        let Delivery {
            id,
            completion,
            pending,
            envelope,
            sender,
            offload,
            untrusted,
        } = delivery;
        let invocation = envelope.invocation;
        // Only the original page's pending question can raise this fence before a job
        // is registered. Ordinary calls have a fresh fence, including an agent's calls.
        if pending.device_only
            && pending
                .cancellation_fence
                .load(std::sync::atomic::Ordering::Acquire)
        {
            self.retire_withdrawn_question(id, &pending)?;
            return Err("the page no longer waits for this answer".to_owned());
        }
        if untrusted {
            self.untrusted_jobs
                .lock()
                .map_err(|_| "untrusted job registry unavailable")?
                .insert(id);
        }
        let peer_id = pending.peer_id;
        // Keep acceptance before an immediately completing application's first
        // update. Sending to the unbounded app queue and bounded observation
        // bus never waits or calls back into the broker.
        let mut registry = self
            .pending_invocations
            .lock()
            .map_err(|_| "the invocation registry is unavailable".to_string())?;
        registry.insert(id, pending);
        self.invocation_changed();
        let envelope = match (offload, self.offloads.lock()) {
            (Some((route, request, invocation)), Ok(mut queued)) => {
                queued.push(offload_api::QueuedOffload {
                    id,
                    peer_id,
                    request,
                    invocation,
                    route,
                    envelope,
                    app: sender.clone(),
                });
                None
            }
            _ => Some(envelope),
        };
        if let Some(envelope) = envelope
            && sender.send(envelope).is_err()
        {
            let removed = registry.remove(&id);
            drop(registry);
            self.invocation_changed();
            if let Some(pending) = removed
                && let Err(error) = self.persist_uncertain_outcome(
                    &pending,
                    &tilo_invocation_journal::unknown(invocation),
                )
            {
                tracing::warn!(%invocation, %error, "failed to persist uncertain outcome after staged delivery closed");
            }
            return Err("the application invocation stream closed; outcome unknown".into());
        }
        if let Some(pending) = registry.get(&id) {
            self.publish_activity(pending.activity.as_ref(), &pending.update);
        }
        drop(registry);
        self.local_turn.notify_one();
        Ok(InvocationJob { id, completion })
    }
}
