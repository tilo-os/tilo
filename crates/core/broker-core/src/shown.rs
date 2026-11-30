//! What a host says of an action a window shows ([`tilo_actions::shown`]): every host decides
//! it this way, with the actor's ordinary answer in the workspace that keeps the node.

use tilo_action_policy::Answer;
use tilo_actions::shown::{ActionVerdict, NOT_HERE, REFUSED, Refusal, ShownAction};
use tilo_desktop_model::Workspace;

use crate::BrokerActor;

impl BrokerActor {
    /// What `workspace`, which keeps the node `action` asks about (`None` where this host does
    /// not keep it), says of this actor taking the action at `now`: the actor's ordinary answer
    /// there. One that relies on a grant given once asks first: the window sends it through this
    /// host's dispatch, which spends the grant as it admits the call, so the window never runs
    /// it on its own.
    #[must_use]
    pub fn shown_verdict(
        &self,
        workspace: Option<&Workspace>,
        action: &ShownAction,
        now: u64,
    ) -> ActionVerdict {
        let Some(workspace) = workspace else {
            return ActionVerdict::Refused(Refusal::unnamed(NOT_HERE));
        };
        // Whether the app reaches outside is the workspace's say over the app.
        if let Some(verdict) = tilo_actions::shown::reach_verdict(
            action,
            &workspace.policy.workspace,
            &workspace.policy.grants,
            &tilo_action_policy::Context::at_secs(now),
        ) {
            return verdict;
        }
        // The role the actor holds, as the workspace's answers for them describe it.
        if let Some(verdict) =
            tilo_actions::shown::role_verdict(action, || Some(self.role_in(workspace, now)))
        {
            return verdict;
        }
        let node = workspace.policy.node().join(&action.node);
        // Who can allow a refusal: the member who gave the grant that refused it, or the
        // workspace's owners where none names one. The person who owns the workspace can allow
        // their own rules themselves.
        let owners = workspace.policy.owner_members();
        let actor = self.acts_as_person().map(tilo_actions::MemberId::person);
        let (answer, spent, allow) = self.with_authority_in(workspace, |authority| {
            let verdict = tilo_action_policy::verdict_at(
                authority,
                (&node, action.kind_needed, action.privileged),
                self.ceiling,
                &tilo_action_policy::Context::at_secs(now),
            );
            let allow = tilo_actions::shown::allowance(&verdict, actor.as_ref(), owners.clone());
            (verdict.answer, verdict.spent(), allow)
        });
        match (answer, spent) {
            (Answer::Allow, spent) if spent.is_empty() => ActionVerdict::Allowed,
            (Answer::Allow | Answer::Ask, _) => ActionVerdict::AsksFirst,
            _ => ActionVerdict::Refused(Refusal {
                why: REFUSED.into(),
                allow,
            }),
        }
    }

    /// What the device answers of `action` besides itself, shown in a window of `workspace`: the
    /// action as declared, and at each node below that a grant of this actor's names, where the
    /// answer may differ. A record the window had not asked about takes the nearest of them.
    #[must_use]
    pub fn shown_around(
        &self,
        workspace: Option<&Workspace>,
        action: &ShownAction,
    ) -> Vec<ShownAction> {
        let Some(workspace) = workspace else {
            return Vec::new();
        };
        let mut around = vec![action.declared()];
        self.with_authority_in(workspace, |authority| {
            around.extend(
                authority
                    .nodes()
                    .into_iter()
                    .filter_map(|node| action.at_node(&node.within_workspace())),
            );
        });
        around.sort();
        around.dedup();
        around.retain(|around| around != action);
        around
    }
}
