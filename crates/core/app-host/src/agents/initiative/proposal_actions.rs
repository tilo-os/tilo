//! Remote actions on proposals: proposing, listing, reconciling, accepting, declining, and learning.

use std::collections::BTreeMap;
use std::sync::{Arc, Weak};

use serde_json::{Value, json};
use tilo_action_services::workspace_events::{self, EventView};
use tilo_actions::MemberId;
use tilo_actions::remote::person_device_context::{OpenLoopItem, OpenLoopState};
use tilo_actions::remote::person_initiative::{
    self, Accept, ContextSuggestions, Decline, OfKind, Proposal, Proposals, Propose, State,
};
use tilo_actions::remote::{ActionCallError, Caller, InvokeRequest};
use tilo_lock::MutexRecover as _;
use tilo_person_services::person_device_context::PendingDeviceDistillation;
use tilo_server_protocol::WorkspaceId;
use tokio::sync::Mutex as AsyncMutex;

use super::actions::{Asked, argument, heard, refused, said, unavailable};
use super::proposals::{InTracker, Source};
use super::store::Owner;
use super::{Asker, Initiative, proposals, tracker};
use crate::agents::device_context::ConfirmedFact;

impl Initiative {
    /// Protect the interval between reading an undecided proposal and recording the Tasks
    /// receipt. Synchronous storage locks are never held across a provider call.
    pub(super) fn proposal_lock(&self, owner: &Owner) -> Arc<AsyncMutex<()>> {
        let mut locks = self.inner.proposal_locks.lock_recover();
        if let Some(lock) = locks.get(owner).and_then(Weak::upgrade) {
            return lock;
        }
        locks.retain(|_, lock| lock.strong_count() > 0);
        let lock = Arc::new(AsyncMutex::new(()));
        locks.insert(owner.clone(), Arc::downgrade(&lock));
        drop(locks);
        lock
    }

    pub(super) async fn proposing(
        &self,
        workspace_id: WorkspaceId,
        caller: &Caller,
        request: &InvokeRequest,
        device: Option<&super::manual::VerifiedOwner>,
    ) -> Result<Value, ActionCallError> {
        let mut asked = Self::asked(workspace_id, caller)?;
        asked.device = device;
        let lock = self.proposal_lock(&asked.owner);
        let _guard = lock.lock().await;
        match request.target.address.action.as_str() {
            person_initiative::LIST => {}
            person_initiative::SET_CONTEXT_SUGGESTIONS => {
                let wanted: ContextSuggestions = argument(
                    request,
                    "choose whether to suggest tasks from device context",
                )?;
                self.set_context_suggestions(&asked, wanted).await?;
            }
            person_initiative::PROPOSE => {
                asked.only(
                    Asker::Assistant,
                    "a proposal is the assistant's to make: its person gives it a task in the tracker",
                )?;
                let wanted: Propose = argument(
                    request,
                    "a proposal names its kind, a title and one line of why",
                )?;
                // The nested Tasks call must have a different id from this
                // invocation, and the same one after a retry or a restart.
                let key = format!("tilo.initiative.task\0{}\0{}", asked.owner.0, asked.owner.1);
                let id = uuid::Uuid::new_v5(&request.invocation.0, key.as_bytes());
                return said(&self.propose(&asked, wanted, id, Source::Assistant).await?);
            }
            person_initiative::ACCEPT => {
                asked.only(Asker::Person, "only the person themselves gives their nod")?;
                let nod: Accept = argument(request, "a nod names the proposal it is for")?;
                return said(&self.accept(&asked, &nod).await?);
            }
            person_initiative::DECLINE => {
                asked.only(
                    Asker::Person,
                    "only the person themselves declines a proposal",
                )?;
                let no: Decline = argument(request, "turning one down names the proposal")?;
                return said(&self.decline(&asked, &no).await?);
            }
            action @ (person_initiative::ASK_FIRST | person_initiative::PROPOSE_AGAIN) => {
                asked.only(
                    Asker::Person,
                    "only the person themselves says what a kind of work may do",
                )?;
                let named: OfKind = argument(request, "a kind is named by its word")?;
                let kind = person_initiative::kind_word(&named.kind)
                    .ok_or_else(|| refused("a kind is named by its word".into()))?;
                self.change(&asked.owner, |k| {
                    if action == person_initiative::ASK_FIRST {
                        k.book.ask_first(&kind);
                    } else {
                        k.book.propose_again(&kind);
                    }
                })
                .map_err(unavailable)?;
            }
            _ => return Err(ActionCallError::UnknownAction),
        }
        said(&self.listed(&asked.owner).await)
    }

    async fn listed(&self, owner: &Owner) -> Proposals {
        self.reconcile(owner).await;
        let kept = self.kept(owner);
        Proposals {
            context_suggestions: kept.context_suggestions.is_some(),
            draft_seconds: kept.draft_seconds,
            ..kept.book.listed()
        }
    }

    pub(super) async fn reconcile(&self, owner: &Owner) {
        let book = self.kept(owner).book;
        let mut decisions = BTreeMap::new();
        for (proposal, task) in book.waiting_tasks() {
            let Some(proposer) = book.proposer(&proposal.id) else {
                continue;
            };
            let state =
                tracker::in_tracker(&self.inner.workspaces, &owner.0, &task.issue, proposer).await;
            if matches!(state, InTracker::Given | InTracker::Dropped) {
                decisions.insert(task.issue.as_str(), state);
            }
        }
        if decisions.is_empty() {
            return;
        }
        let now_ms = tilo_clock::unix_now_ms_i64();
        if let Err(error) = self.change(owner, |k| {
            k.book.reconcile(
                |id| decisions.get(id).copied().unwrap_or(InTracker::Unknown),
                now_ms,
            )
        }) {
            tracing::warn!(workspace = %owner.0, %error, "what a person decided in the tracker is not kept");
        }
    }

    pub(super) fn tracker(&self, asked: &Asked<'_>) -> Option<tracker::Tracker> {
        Some(tracker::Tracker {
            workspaces: self.inner.workspaces.clone(),
            dispatch: match asked.device {
                Some(owner) => Arc::clone(&owner.through),
                None => Arc::new(crate::agents::WorkspaceActionProvider::new(
                    self.inner.actions.clone()?,
                    asked.workspace_id,
                )),
            },
            workspace: asked.owner.0.clone(),
            caller: asked.caller.clone(),
        })
    }

    pub(crate) async fn propose_from_context(
        &self,
        workspace_id: WorkspaceId,
        caller: &Caller,
        wanted: Propose,
    ) -> Result<Proposal, ActionCallError> {
        let asked = Self::asked(workspace_id, caller)?;
        asked.only(
            Asker::Assistant,
            "a context proposal must be filed on behalf of the assistant",
        )?;
        if wanted.event.is_some() || caller.turn().is_some() {
            return Err(ActionCallError::UnknownAction);
        }
        let lock = self.proposal_lock(&asked.owner);
        let _guard = lock.lock().await;
        if !self.may_publish_as(&asked).await {
            return Err(ActionCallError::UnknownAction);
        }
        self.propose(&asked, wanted, uuid::Uuid::new_v4(), Source::Observation)
            .await
    }

    /// An open item that needs our reply can get a first pass immediately.
    /// A suggestion and a draft for the same item would ask the person twice.
    pub(in crate::agents) async fn start_context_draft(
        &self,
        workspace: WorkspaceId,
        caller: &Caller,
        input: &tilo_person_services::person_device_context::PendingDeviceDistillation,
        item: &OpenLoopItem,
        kind: &str,
        fact: Option<&ConfirmedFact>,
    ) -> Result<bool, ActionCallError> {
        let asked = Self::asked(workspace, caller)?;
        let lock = self.proposal_lock(&asked.owner);
        let _guard = lock.lock().await;
        self.write_context_draft(&asked, input, item, kind, fact)
            .await
    }

    /// Called under the owner's proposal lock, including on worker settlement.
    pub(super) async fn write_context_draft(
        &self,
        asked: &Asked<'_>,
        input: &PendingDeviceDistillation,
        item: &OpenLoopItem,
        kind: &str,
        fact: Option<&ConfirmedFact>,
    ) -> Result<bool, ActionCallError> {
        let kept = self.kept(&asked.owner);
        if kept.draft_seconds == 0 || kept.book.quiet_and_always().0.contains(&kind) {
            return Ok(false);
        }
        let services = tilo_person_services::PersonServices::of(&self.inner.workspaces);
        if asked.caller.turn().is_some()
            || !self.may_publish_as(asked).await
            || !services.is_current_device_distillation(&asked.person, input)
        {
            return Err(ActionCallError::UnknownAction);
        }
        if !services.is_current_open_loop(&asked.person, input, item) {
            return Ok(false);
        }
        let tracker = self.tracker(asked).ok_or(ActionCallError::UnknownAction)?;
        let (task, started) = match tracker
            .draft(item, &input.sections, kept.draft_seconds, fact)
            .await
            .map_err(unavailable)?
        {
            tracker::Draft::Busy => {
                self.defer(&asked.owner, item, Some(&input.record_hash), None)?;
                return Ok(true);
            }
            tracker::Draft::NeedsFact => {
                if let Some(key) = crate::agents::device_context::late_question(
                    self,
                    &self.inner.workspaces,
                    &asked.owner.0,
                    asked.caller,
                    item,
                    input,
                )
                .await
                {
                    self.defer(&asked.owner, item, Some(&input.record_hash), Some(key))?;
                    services.retry_busy_device_review(&asked.person);
                } else {
                    self.forget_change(&asked.owner, item)?;
                }
                return Ok(false);
            }
            tracker::Draft::Waiting => {
                self.forget_change(&asked.owner, item)?;
                return Ok(false);
            }
            tracker::Draft::AlreadySeen(task) => (task, false),
            tracker::Draft::Offered(task) => (task, true),
        };
        if !services
            .bind_device_open_loop_task(&asked.person, input, &asked.owner.0, item, &task)
            .await
            .map_err(unavailable)?
        {
            return Err(unavailable(
                "the source changed while the task was starting".into(),
            ));
        }
        self.forget_change(&asked.owner, item)?;
        Ok(started)
    }

    /// Only the analyzer's verified completions can withdraw unattended drafts.
    /// A new device sync, a reopened commitment or a changed grant supersedes the
    /// observation, even if it still points at the same Tasks resource.
    pub(crate) async fn resolve_context_drafts(
        &self,
        workspace: WorkspaceId,
        caller: &Caller,
        input: &tilo_person_services::person_device_context::PendingDeviceDistillation,
        items: &[tilo_actions::remote::person_device_context::OpenLoopItem],
    ) -> usize {
        let Ok(asked) = Self::asked(workspace, caller) else {
            return 0;
        };
        let Some(tracker) = self.tracker(&asked) else {
            return 0;
        };
        let services = tilo_person_services::PersonServices::of(&self.inner.workspaces);
        let lock = self.proposal_lock(&asked.owner);
        let mut retired = 0_usize;
        for item in items.iter().filter(|item| Self::confirmed_completion(item)) {
            let _guard = lock.lock().await;
            if caller.turn().is_some()
                || self.kept(&asked.owner).draft_seconds == 0
                || !self.may_publish_as(&asked).await
                || !services.is_current_device_distillation(&asked.person, input)
            {
                break;
            }
            if !services
                .read_device_open_loops(&asked.person)
                .items
                .contains(item)
            {
                continue;
            }
            match self.withdraw_context_draft(&asked, &tracker, item).await {
                Ok(true) => retired = retired.saturating_add(1),
                Ok(false) => {}
                Err(error) => {
                    tracing::warn!(workspace = %asked.owner.0, %error, "could not withdraw a resolved draft");
                }
            }
        }
        retired
    }

    pub(super) fn confirmed_completion(item: &OpenLoopItem) -> bool {
        item.state == OpenLoopState::Resolved
            && item.resolved_by == "distillation"
            && item.resolved_at_ms.is_some()
            && !item.resolved_evidence.trim().is_empty()
            && item.linked_proposal_id.is_none()
            && item.linked_task.is_some()
    }

    pub(super) async fn withdraw_context_draft(
        &self,
        asked: &Asked<'_>,
        tracker: &tracker::Tracker,
        item: &OpenLoopItem,
    ) -> Result<bool, ActionCallError> {
        match tracker.retire_draft(item).await.map_err(unavailable)? {
            tracker::Withdrawal::Busy => {
                self.defer(&asked.owner, item, None, None)?;
                Ok(false)
            }
            decision => {
                self.forget_change(&asked.owner, item)?;
                let retired = matches!(decision, tracker::Withdrawal::Retired);
                if retired && let Some(link) = &item.linked_task {
                    crate::agents::task_work::withdraw_draft_notices(
                        &self.inner.workspaces,
                        &asked.owner.0,
                        asked.person,
                        &link.task_id,
                    )
                    .await;
                }
                Ok(retired)
            }
        }
    }

    /// A resolved observation can retire only its own linked proposal. Matching a title
    /// (even exactly) cannot distinguish independent tasks with the same wording.
    pub(crate) async fn resolve_context_proposals(
        &self,
        workspace_id: WorkspaceId,
        caller: &Caller,
        proposal_ids: &[String],
    ) -> usize {
        if proposal_ids.is_empty() {
            return 0;
        }
        let Ok(asked) = Self::asked(workspace_id, caller) else {
            return 0;
        };
        let Some(tracker) = self.tracker(&asked) else {
            return 0;
        };
        let lock = self.proposal_lock(&asked.owner);
        let book = {
            let _guard = lock.lock().await;
            if !self.may_publish_as(&asked).await {
                return 0;
            }
            self.reconcile(&asked.owner).await;
            self.kept(&asked.owner).book
        };
        let mut removed = 0_usize;
        for (proposal, _) in book.waiting_tasks() {
            let Some(proposer) = book.proposer(&proposal.id) else {
                continue;
            };
            if !proposal.from_context
                || !proposal_ids.contains(&proposal.id)
                || caller.acting().member_id() != Some(proposer)
            {
                continue;
            }
            // Let an opt-out or a person's decision take effect between
            // withdrawals, even when one Tasks call takes a long time.
            let _guard = lock.lock().await;
            let current = self.kept(&asked.owner).book;
            if current.get(&proposal.id) != Ok(proposal)
                || current.proposer(&proposal.id) != Some(proposer)
            {
                continue;
            }
            if !self.may_publish_as(&asked).await {
                break;
            }
            if let Err(error) = tracker.decide(proposal, proposer, false).await {
                tracing::warn!(workspace = %asked.owner.0, %error, "could not withdraw a resolved task");
                continue;
            }
            match self.change(&asked.owner, |k| k.book.withdraw(&proposal.id)) {
                Ok(()) => removed = removed.saturating_add(1),
                Err(error) => {
                    tracing::warn!(workspace = %asked.owner.0, %error, "could not withdraw resolved proposal");
                }
            }
        }
        removed
    }

    async fn propose(
        &self,
        asked: &Asked<'_>,
        wanted: Propose,
        id: uuid::Uuid,
        source: Source,
    ) -> Result<Proposal, ActionCallError> {
        if wanted.event.is_some() && self.inner.events.get().is_none() {
            return Err(unavailable("this device cannot set up events".into()));
        }
        let wanted = proposals::checked(wanted).map_err(refused)?;
        let proposer = asked
            .caller
            .acting()
            .member_id()
            .filter(|member| {
                member
                    .agent_person()
                    .is_some_and(|p| p.as_str() == asked.owner.1)
            })
            .ok_or_else(|| {
                refused("only an agent acting for this person can propose work".into())
            })?;
        let tracker = self.tracker(asked);
        if wanted.event.is_none() && tracker.is_none() {
            return Err(unavailable(
                "this device cannot file proposals in Tasks".into(),
            ));
        }
        self.reconcile(&asked.owner).await;
        let (id, now_ms) = (id.to_string(), tilo_clock::unix_now_ms_i64());
        // Content deduplication covers simultaneous proposals still awaiting a
        // decision. Replaying the original invocation must also be safe after
        // acceptance, decline, or automatic assignment under standing consent.
        let book = self.kept(&asked.owner).book;
        if let Ok(prior) = book.get(&id) {
            if prior.from_context != (source == Source::Observation)
                || !book.matches(prior, &wanted, proposer)
            {
                return Err(ActionCallError::InvocationConflict);
            }
            if prior.task.is_some() || prior.event.is_some() || !prior.state.waits() {
                return Ok(prior.clone());
            }
        }
        // Reconciliation can await another device. Check the current actor,
        // workspace and grants again before reserving or filing anything.
        if source == Source::Observation && !self.may_publish_as(asked).await {
            return Err(ActionCallError::UnknownAction);
        }
        let (proposal, start) = self
            .change(&asked.owner, |k| {
                k.book
                    .propose(wanted, id, None, now_ms, proposer, source)
                    .map(|p| {
                        let start = k.book.starts_on_filing(&p);
                        (p, start)
                    })
            })
            .map_err(unavailable)?
            .map_err(refused)?;
        let Some(tracker) = tracker.filter(|_| proposal.task.is_none() && proposal.event.is_none())
        else {
            return Ok(proposal);
        };
        // Leave the reservation intact if the receipt is lost: retrying the same proposal
        // asks Tasks for the original invocation instead of filing a second task.
        let task = tracker
            .file(&proposal, proposer, start)
            .await
            .map_err(unavailable)?;
        self.change(&asked.owner, |k| {
            k.book.stands_as(&proposal.id, task, start)
        })
        .map_err(unavailable)?
        .map_err(refused)
    }

    /// A person's explicit decision settles only the exact task created by the proposing
    /// agent. A legacy record that cannot prove its target cannot be reassigned automatically.
    async fn decide_task(
        &self,
        asked: &Asked<'_>,
        proposal: &Proposal,
        proposer: Option<&MemberId>,
        accept: bool,
    ) -> Result<(), ActionCallError> {
        let Some(proposer) = proposer.filter(|member| {
            member
                .agent_person()
                .is_some_and(|p| p.as_str() == asked.owner.1)
        }) else {
            return Err(refused(
                "the original agent is unknown; decide the task in Tasks".into(),
            ));
        };
        let tracker = self
            .tracker(asked)
            .ok_or_else(|| unavailable("this device cannot reach Tasks".into()))?;
        tracker
            .decide(proposal, proposer, accept)
            .await
            .map_err(unavailable)
    }

    async fn accept(&self, asked: &Asked<'_>, nod: &Accept) -> Result<Proposal, ActionCallError> {
        self.reconcile(&asked.owner).await;
        let book = self.kept(&asked.owner).book;
        let proposal = book.get(&nod.proposal).map_err(refused)?;
        match proposal.state {
            State::Declined => return Err(refused("the proposal was declined".to_owned())),
            State::Accepted | State::Started => return Ok(proposal.clone()),
            State::Proposed => {}
        }
        if proposal.from_context && (nod.always || proposal.event.is_some()) {
            return Err(refused(
                "approve a context suggestion as an individual task".to_owned(),
            ));
        }
        let setup = if let Some(event) = &proposal.event {
            if nod.always {
                return Err(refused(
                    "approving an event does not authorize other tasks".to_owned(),
                ));
            }
            let made: EventView = heard(
                self.of_events(asked, workspace_events::SET_UP, &said(event)?)
                    .await?,
            )?;
            Some(made.id)
        } else {
            self.decide_task(asked, proposal, book.proposer(&proposal.id), true)
                .await?;
            None
        };
        // Commit both the decision and any standing consent only after the app accepts it.
        let accepted = self
            .change(&asked.owner, |k| {
                if let Some(id) = setup {
                    k.book.set_up_as(&nod.proposal, id);
                }
                k.book
                    .accept(&nod.proposal, nod.always, tilo_clock::unix_now_ms_i64())
            })
            .map_err(unavailable)?
            .map_err(refused)?;
        self.learn(asked, &accepted, None).await;
        Ok(accepted)
    }

    async fn decline(&self, asked: &Asked<'_>, no: &Decline) -> Result<Proposal, ActionCallError> {
        self.reconcile(&asked.owner).await;
        let book = self.kept(&asked.owner).book;
        let proposal = book.get(&no.proposal).map_err(refused)?;
        match proposal.state {
            State::Accepted | State::Started => {
                return Err(refused("its work has already begun".into()));
            }
            State::Declined => return Ok(proposal.clone()),
            State::Proposed => {}
        }
        if proposal.task.is_some() && book.proposer(&proposal.id).is_some() {
            self.decide_task(asked, proposal, book.proposer(&proposal.id), false)
                .await?;
        }
        let declined = self
            .change(&asked.owner, |k| {
                k.book.decline(&no.proposal, tilo_clock::unix_now_ms_i64())
            })
            .map_err(unavailable)?
            .map_err(refused)?;
        self.learn(asked, &declined, no.why.as_deref()).await;
        Ok(declined)
    }

    async fn learn(&self, asked: &Asked<'_>, proposal: &Proposal, why: Option<&str>) {
        let Some(event) = self.kept(&asked.owner).event else {
            return;
        };
        if self.inner.events.get().is_none() {
            return;
        }
        let mut example = format!("{}: {}", proposal.kind, proposal.title);
        if let Some(w) = why.map(str::trim).filter(|w| !w.is_empty()) {
            example.push_str(" (they said: ");
            example.extend(w.chars().take(person_initiative::MAX_WHY_CHARS));
            example.push(')');
        }
        let field = if proposal.state == State::Declined {
            "rejected"
        } else {
            "accepted"
        };
        if let Err(error) = self
            .of_events(
                asked,
                workspace_events::CHANGE,
                &json!({"event": event, field: example}),
            )
            .await
        {
            tracing::warn!(workspace = %asked.owner.0, ?error, "could not record proposal example on look-round event");
        }
    }
}
