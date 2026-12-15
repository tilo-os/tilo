//! A source can change while Tasks is waiting for the assistant's answer.
//! Retry that one change at settlement, without another model review or sync.

use tilo_actions::remote::person_device_context::OpenLoopItem;
use tilo_actions::remote::{ActionCallError, Caller};
use tilo_person_services::PersonServices;
use tilo_server_protocol::WorkspaceId;

use super::Initiative;
use super::actions::unavailable;
use super::store::{Deferred, Owner};
use crate::agents::device_context::proposal_for_item;

fn observation(item: &OpenLoopItem) -> Result<String, ActionCallError> {
    let bytes = serde_json::to_vec(item).map_err(|error| unavailable(error.to_string()))?;
    Ok(blake3::hash(&bytes).to_hex().to_string())
}

impl Initiative {
    pub(super) fn defer(
        &self,
        owner: &Owner,
        item: &OpenLoopItem,
        source: Option<&str>,
    ) -> Result<(), ActionCallError> {
        let link = item
            .linked_task
            .as_ref()
            .filter(|link| link.workspace == owner.0)
            .ok_or(ActionCallError::UnknownAction)?;
        let change = Deferred {
            source: source.map(str::to_owned),
            observation: observation(item)?,
        };
        self.change(owner, |kept| {
            kept.after_work.insert(link.task_id.clone(), change);
        })
        .map_err(unavailable)
    }

    fn forget_task(&self, owner: &Owner, task: &str) -> Result<(), ActionCallError> {
        if self.kept(owner).after_work.contains_key(task) {
            self.change(owner, |kept| {
                kept.after_work.remove(task);
            })
            .map_err(unavailable)?;
        }
        Ok(())
    }

    pub(super) fn forget_change(
        &self,
        owner: &Owner,
        item: &OpenLoopItem,
    ) -> Result<(), ActionCallError> {
        if let Some(link) = &item.linked_task {
            self.forget_task(owner, &link.task_id)?;
        }
        Ok(())
    }

    pub(in crate::agents) fn deferred_tasks(
        &self,
        workspace: &str,
        person: &[u8; 32],
    ) -> Vec<String> {
        self.kept(&(workspace.to_owned(), hex::encode(person)))
            .after_work
            .into_keys()
            .collect()
    }

    pub(in crate::agents) async fn resume_after_work(
        &self,
        workspace: WorkspaceId,
        caller: &Caller,
        task: &str,
    ) -> Result<bool, ActionCallError> {
        let asked = Self::asked(workspace, caller)?;
        // Settlement can race the "busy" response. Wait for the sender to
        // save that response before checking whether there is work to do.
        let lock = self.proposal_lock(&asked.owner);
        let _guard = lock.lock().await;
        let kept = self.kept(&asked.owner);
        let Some(change) = kept.after_work.get(task) else {
            return Ok(false);
        };
        if caller.turn().is_some() || !self.may_publish_as(&asked).await {
            return Err(ActionCallError::UnknownAction);
        }
        let services = PersonServices::of(&self.inner.workspaces);
        if kept.draft_seconds > 0
            && let Some(item) = services
                .read_device_open_loops(&asked.person)
                .items
                .into_iter()
                .find(|item| {
                    item.linked_task
                        .as_ref()
                        .is_some_and(|link| link.workspace == asked.owner.0 && link.task_id == task)
                        && observation(item).is_ok_and(|digest| digest == change.observation)
                })
        {
            // A later, unrelated upload does not undo an already verified
            // completion. Reopening, clearing or changing the item breaks the
            // match above. No text or citations travel with a withdrawal.
            if Self::confirmed_completion(&item) {
                let tracker = self.tracker(&asked).ok_or(ActionCallError::UnknownAction)?;
                return self.withdraw_context_draft(&asked, &tracker, &item).await;
            }
            if let Some(wanted) = proposal_for_item(&item)
                && !kept
                    .book
                    .quiet_and_always()
                    .0
                    .contains(&wanted.kind.as_str())
                && let Some(version) = change.source.as_deref()
                && let Some(input) = services.context_for_revision(&asked.person, version).await
                && services.is_current_open_loop(&asked.person, &input, &item)
            {
                return self
                    .write_context_draft(&asked, &input, &item, &wanted.kind, None)
                    .await;
            }
        }
        self.forget_task(&asked.owner, task)?;
        Ok(false)
    }
}
