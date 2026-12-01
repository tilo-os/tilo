//! Remote actions on proposals: proposing, listing, reconciling, accepting, declining, and learning.

use serde_json::{Value, json};
use tilo_action_services::workspace_events::{self, EventView};
use tilo_actions::remote::person_initiative::{
    self, Accept, Decline, OfKind, Proposal, Proposals, Propose, State,
};
use tilo_actions::remote::{ActionCallError, Caller, InvokeRequest};
use tilo_server_protocol::WorkspaceId;

use super::actions::{Asked, argument, heard, refused, said, unavailable};
use super::store::Owner;
use super::{Asker, Initiative, proposals, tracker};

impl Initiative {
    pub(super) async fn proposing(
        &self,
        workspace_id: WorkspaceId,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Result<Value, ActionCallError> {
        let asked = Self::asked(workspace_id, caller)?;
        match request.target.address.action.as_str() {
            person_initiative::LIST => {}
            person_initiative::PROPOSE => {
                asked.only(
                    Asker::Assistant,
                    "a proposal is the assistant's to make: its person gives it a task in the tracker",
                )?;
                let wanted: Propose = argument(
                    request,
                    "a proposal names its kind, a title and one line of why",
                )?;
                return said(&self.propose(&asked, wanted).await?);
            }
            person_initiative::ACCEPT => {
                asked.only(Asker::Person, "only the person themselves gives their nod")?;
                let nod: Accept = argument(request, "a nod names the proposal it is for")?;
                return said(&self.accept(&asked, &nod).await?);
            }
            person_initiative::DECLINE => {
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
        self.kept(owner).book.listed()
    }

    pub(super) async fn reconcile(&self, owner: &Owner) {
        let mut book = self.kept(owner).book;
        if !book.waits_in_tracker() {
            return;
        }
        let Ok(issues) = tracker::issues(&self.inner.workspaces, &owner.0).await else {
            return;
        };
        let now_ms = tilo_clock::unix_now_ms_i64();
        if !book.reconcile(|i| tracker::in_tracker(&issues, i), now_ms) {
            return;
        }
        if let Err(error) = self.change(owner, |k| {
            k.book
                .reconcile(|i| tracker::in_tracker(&issues, i), now_ms)
        }) {
            tracing::warn!(workspace = %owner.0, %error, "what a person decided in the tracker is not kept");
        }
    }

    fn tracker(&self, asked: &Asked<'_>) -> Option<tracker::Tracker> {
        Some(tracker::Tracker {
            workspaces: self.inner.workspaces.clone(),
            actions: self.inner.actions.clone()?,
            workspace_id: asked.workspace_id,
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
        self.propose(&asked, wanted).await
    }

    pub(crate) async fn resolve_context_proposals(
        &self,
        workspace_id: WorkspaceId,
        caller: &Caller,
        proposal_ids: &[String],
        resolved_titles: &[String],
    ) -> usize {
        if proposal_ids.is_empty() && resolved_titles.is_empty() {
            return 0;
        }
        let Ok(asked) = Self::asked(workspace_id, caller) else {
            return 0;
        };
        self.reconcile(&asked.owner).await;
        let Ok(removed) = self.change(&asked.owner, |k| {
            k.book
                .withdraw_resolved_waiting(proposal_ids, resolved_titles)
        }) else {
            return 0;
        };
        let count = removed.len();
        if let Some(tracker) = self.tracker(&asked) {
            for p in removed {
                if let Some(task) = &p.task
                    && let Err(error) = tracker.cancel(&task.issue).await
                {
                    tracing::debug!(workspace = %asked.owner.0, %error, "resolved proposal task cancel skipped");
                }
            }
        }
        count
    }

    async fn propose(
        &self,
        asked: &Asked<'_>,
        wanted: Propose,
    ) -> Result<Proposal, ActionCallError> {
        let wanted = proposals::checked(wanted).map_err(refused)?;
        self.reconcile(&asked.owner).await;
        let (id, now_ms) = (
            uuid::Uuid::new_v4().to_string(),
            tilo_clock::unix_now_ms_i64(),
        );
        let proposal = self
            .change(&asked.owner, |k| k.book.propose(wanted, id, None, now_ms))
            .map_err(unavailable)?
            .map_err(refused)?;
        let Some(tracker) = self
            .tracker(asked)
            .filter(|_| proposal.task.is_none() && proposal.event.is_none())
        else {
            return Ok(proposal);
        };
        let assistant = asked.caller.acting().agent_id().unwrap_or_default();
        match tracker
            .file(assistant, &asked.owner.1, &proposal.title, &proposal.why)
            .await
        {
            Ok(task) => self
                .change(&asked.owner, |k| {
                    k.book.stands_as(&proposal.id, task);
                    k.book.get(&proposal.id).cloned()
                })
                .map_err(unavailable)?
                .map_err(refused),
            Err(why) => {
                if let Err(error) = self.change(&asked.owner, |k| k.book.withdraw(&proposal.id)) {
                    tracing::warn!(workspace = %asked.owner.0, %error, "could not withdraw unfiled proposal");
                }
                Err(unavailable(format!(
                    "the proposal could not be filed as a task: {why}"
                )))
            }
        }
    }

    async fn decide_waiting(
        &self,
        owner: &Owner,
        proposal_id: &str,
        apply: impl FnOnce(&mut proposals::Book, i64) -> Result<Proposal, String>,
    ) -> Result<(Proposal, bool), ActionCallError> {
        self.reconcile(owner).await;
        let now_ms = tilo_clock::unix_now_ms_i64();
        self.change(owner, |k| {
            let waited = k.book.get(proposal_id).is_ok_and(|p| p.state.waits());
            apply(&mut k.book, now_ms).map(|p| (p, waited))
        })
        .map_err(unavailable)?
        .map_err(refused)
    }

    async fn accept(&self, asked: &Asked<'_>, nod: &Accept) -> Result<Proposal, ActionCallError> {
        let (accepted, first) = self
            .decide_waiting(&asked.owner, &nod.proposal, |b, now| {
                b.accept(&nod.proposal, nod.always, now)
            })
            .await?;
        if !first {
            return Ok(accepted);
        }
        match self.carry_out(asked, &accepted).await {
            Ok(carried) => {
                self.learn(asked, &carried, None).await;
                Ok(carried)
            }
            Err(error) => {
                if let Err(rollback) =
                    self.change(&asked.owner, |k| k.book.waits_again(&nod.proposal))
                {
                    tracing::warn!(workspace = %asked.owner.0, %rollback, "could not roll back accepted proposal");
                }
                Err(error)
            }
        }
    }

    async fn carry_out(
        &self,
        asked: &Asked<'_>,
        accepted: &Proposal,
    ) -> Result<Proposal, ActionCallError> {
        if let Some(event) = &accepted.event {
            let made: EventView = heard(
                self.of_events(asked, workspace_events::SET_UP, &said(event)?)
                    .await?,
            )?;
            return self
                .change(&asked.owner, |k| {
                    k.book.set_up_as(&accepted.id, made.id);
                    k.book.get(&accepted.id).cloned()
                })
                .map_err(unavailable)?
                .map_err(refused);
        }
        if let (Some(task), Some(tracker)) = (&accepted.task, self.tracker(asked)) {
            tracker.give(&task.issue).await.map_err(unavailable)?;
        }
        Ok(accepted.clone())
    }

    async fn decline(&self, asked: &Asked<'_>, no: &Decline) -> Result<Proposal, ActionCallError> {
        let (declined, first) = self
            .decide_waiting(&asked.owner, &no.proposal, |b, now| {
                b.decline(&no.proposal, now)
            })
            .await?;
        if first {
            if let (Some(task), Some(tracker)) = (&declined.task, self.tracker(asked))
                && let Err(error) = tracker.cancel(&task.issue).await
            {
                tracing::warn!(workspace = %asked.owner.0, %error, "declined proposal task not cancelled");
            }
            self.learn(asked, &declined, no.why.as_deref()).await;
        }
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
