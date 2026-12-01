//! What an app the person installed may reach, asked before it first starts in a workspace.
//!
//! The launcher lets an app reach only what its manifest declares and a network grant in the
//! workspace allows; the image's own apps reach what they declare
//! ([`launcher::egress_proxy::EgressDecision::resolve`]). So the first start of an installed app
//! whose network nobody in the workspace answered is held while the person is asked
//! ([`crate::apps::Apps::lend_questions`]). Allowing writes a network grant for each host it declares,
//! kept by the workspace, which every member sees and can revoke, and the app starts. Declining
//! starts nothing: the launch is refused, and says why where the person looks.

use std::cell::Cell;
use std::rc::Rc;

use serde::{Deserialize, Serialize};
use tilo_action_policy::Grantee;
use tilo_capabilities::Access;
use tilo_capabilities::CapOverride;
use tilo_capabilities::Scope;
use tilo_desktop_model::WorkspaceId;
use tilo_service::{AskSender, Asked, Question};

use crate::apps::{ReachFirst, Reached};

/// The question's kind, which the person is asked as an asked record ([`crate::program_asks`]).
pub(crate) const KIND: &str = "app.network";

/// What the question shows: the hosts the app declares, `*` for any, and whether it asks for
/// calls.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct ReachQuestion {
    pub(crate) hosts: Vec<String>,
    #[serde(default)]
    pub(crate) calls: bool,
}

/// Ask the person whether the app `first` starts may reach what it declares, in the workspace it
/// starts in.
pub(crate) fn ask(questions: &AskSender, first: &ReachFirst) -> Asked {
    // Asked in the workspace the app starts in, which keeps the grants an answer writes.
    questions.in_workspace(&first.workspace).ask(Question {
        handle: format!("{KIND}:{}:{}", first.workspace, first.app),
        kind: KIND.to_owned(),
        app_id: Some(first.app.clone()),
        label: crate::app_names::claimant(&first.app),
        details: serde_json::to_value(ReachQuestion {
            hosts: first.hosts.clone(),
            calls: first.calls,
        })
        .unwrap_or_default(),
    })
}

/// The grants allowing `first` 's app what it declares, as `person` gives them.
fn grants(first: &ReachFirst, person: &str) -> Vec<CapOverride> {
    let mut grants: Vec<CapOverride> = first
        .hosts
        .iter()
        .map(|host| {
            CapOverride::grant(
                Grantee::person(person.to_owned()),
                Scope::NetHost(host.clone()),
                Access::Read,
            )
            .through(first.app.as_str())
        })
        .collect();
    if first.calls {
        grants.push(
            CapOverride::grant(
                Grantee::person(person.to_owned()),
                Scope::NetCalls,
                Access::Read,
            )
            .through(first.app.as_str()),
        );
    }
    grants
}

impl crate::Shared {
    /// Start every app whose question the person answered since the last pass: with the
    /// workspace's grants for what it declares once they stand, when the person allowed it. What
    /// they declined starts nothing, and says why where they look.
    pub(crate) fn follow_reach(&self) {
        let Some(apps) = &self.launch else {
            return;
        };
        // Where the answer's grant can be written: the workspace's own governance, never the
        // shell alone. A workspace this session's view does not hold at all gets no grant and a
        // refusal, since a grant written here would land nowhere the launcher reads.
        let answer_where = |workspace: &str| policy_hold(self.view.as_deref(), workspace);
        let mut allowed: Vec<ReachFirst> = Vec::new();
        for (reached, first) in apps.answered_reach() {
            if matches!(reached, Reached::Declined) {
                // A window that stands already says why itself: only a launch the decline
                // stopped is told, in the window it would have had or as a notice.
                if !first.opened && !apps.refuse_reached(&first) {
                    self.tell_refused(&first);
                }
                continue;
            }
            allowed.push(first);
        }
        allowed
            .extend(apps.grants_ready(|workspace| answer_where(workspace) != PolicyHold::NotYet));
        for first in allowed {
            match answer_where(&first.workspace) {
                // The answer's grant waits for the workspace's own copy: a session that has not
                // read it yet writes nothing, and starts nothing, until it has.
                PolicyHold::NotYet => {
                    apps.await_workspace_policy(first);
                    continue;
                }
                // This computer is not in that workspace: nowhere to write the grant, so nothing
                // is written and the person reads why.
                PolicyHold::NotHere => {
                    if !apps.refuse_not_here(&first) {
                        self.tell_not_here(&first);
                    }
                    continue;
                }
                PolicyHold::Held => {}
            }
            let Some(workspace) = WorkspaceId::parse(&first.workspace) else {
                apps.start_reached(&first);
                continue;
            };
            let grants = grants(&first, &self.person);
            let held = Rc::new(Cell::new(Some(first)));
            let start = {
                let (apps, held) = (Rc::clone(apps), Rc::clone(&held));
                move || {
                    if let Some(first) = held.take() {
                        apps.start_reached(&first);
                    }
                }
            };
            let at = crate::governance::Governing {
                handle: &self.handle,
                person: &self.person,
                view: self.view.as_ref(),
                landings: &self.landings,
            };
            let landed = {
                let start = start.clone();
                move |landed: Result<(), String>| {
                    if let Err(reason) = landed {
                        tracing::warn!(%reason, "the workspace refused an app's network grant");
                    }
                    start();
                }
            };
            let edit = move |workspace: &mut tilo_desktop_model::Workspace, actor: &str| {
                let now = tilo_clock::unix_now();
                grants.iter().try_fold(
                    tilo_session_core::desktop::workspace_settings::PolicyEdit::default(),
                    |edit, cap| {
                        Ok(edit.and(tilo_capabilities::sandbox::grant_as_at(
                            &workspace.policy,
                            &mut workspace.sandbox,
                            actor,
                            cap.clone(),
                            now,
                        )?))
                    },
                )
            };
            // Refused at once, or nothing to write: the app starts as the workspace stands.
            match crate::governance::govern(&at, workspace, edit, landed) {
                Ok(true) => {}
                Ok(false) => start(),
                Err(refusal) => {
                    tracing::warn!(%refusal, "the person may not grant an app network here");
                    start();
                }
            }
        }
    }

    /// Tell the person a launch did not open because they declined what its app may reach: what a
    /// launch that held no window of its own has to say it in.
    fn tell_refused(&self, first: &ReachFirst) {
        let app = crate::app_names::claimant(&first.app);
        let notice = crate::platform::notice::Notice::new(
            app.clone(),
            1,
            crate::i18n::t_args("app-network-declined-title", &[("app", app.into())]),
            crate::i18n::t("app-network-declined"),
        );
        self.notifications.borrow().tell(&notice);
    }

    /// Tell the person a launch did not open because this computer is not in the workspace the app
    /// was opening in: the answer has nowhere to land.
    fn tell_not_here(&self, first: &ReachFirst) {
        let app = crate::app_names::claimant(&first.app);
        let notice = crate::platform::notice::Notice::new(
            app.clone(),
            1,
            crate::i18n::t_args("app-network-not-here-title", &[("app", app.into())]),
            crate::i18n::t("app-network-not-here"),
        );
        self.notifications.borrow().tell(&notice);
    }
}

/// Where a workspace's network answer can be written, as this session's view holds the workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PolicyHold {
    /// The workspace's policy has arrived: the grant is written there.
    Held,
    /// This session's view holds the workspace, but its policy has not arrived yet.
    NotYet,
    /// This computer is not in that workspace at all: a grant would land nowhere.
    NotHere,
}

impl PolicyHold {
    /// What `held` and whether the workspace's `policy` reads say: a workspace the view does not
    /// hold is [`Self::NotHere`], never a policy that has not arrived.
    const fn of(held: bool, policy: Option<bool>) -> Self {
        match (held, policy) {
            (false, _) => Self::NotHere,
            (true, Some(true)) => Self::Held,
            (true, _) => Self::NotYet,
        }
    }
}

/// [`PolicyHold`] for `workspace` as `view` holds it. A session with no workspace view at all has
/// nothing but its shell, which is where its own launches read the grant; a view that does not
/// hold the workspace is never "not arrived": the answer is refused in words rather than written
/// into the shell, where no launcher reads it.
pub(crate) fn policy_hold(
    view: Option<&crate::workspace_view::WorkspaceView>,
    workspace: &str,
) -> PolicyHold {
    let Some(view) = view else {
        return PolicyHold::Held;
    };
    let Some(id) = WorkspaceId::parse(workspace) else {
        return PolicyHold::of(false, None);
    };
    match view.reading(id, |reading| reading.policy.is_some()) {
        None => PolicyHold::of(false, None),
        Some(policy) => PolicyHold::of(true, Some(policy)),
    }
}

/// What a launch that did not open says where the person declined its app's network: what it shows
/// under the app's name.
pub(crate) fn declined() -> String {
    crate::i18n::t("app-network-declined")
}

/// What a launch that did not open says where this computer is not in the workspace the app was
/// opening in.
pub(crate) fn not_here() -> String {
    crate::i18n::t("app-network-not-here")
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        reason = "test fixtures: a failed assertion is the test's failure"
    )]

    use super::{PolicyHold, not_here, policy_hold};

    /// A view that does not hold the workspace is not a workspace whose policy has not arrived:
    /// there is nowhere to write the grant, so the answer is refused in words instead.
    #[test]
    fn a_workspace_the_view_does_not_hold_is_refused_not_waited_on() {
        assert_eq!(
            policy_hold(None, "0b7c7a52-6f7e-4a55-9a51-1c2f4b3f7e10"),
            PolicyHold::Held,
            "a session with no workspace view writes its own launches' grants into its shell"
        );
        assert_eq!(PolicyHold::of(false, None), PolicyHold::NotHere);
        assert_eq!(PolicyHold::of(false, None), PolicyHold::NotHere);
        assert_eq!(PolicyHold::of(false, Some(true)), PolicyHold::NotHere);
        assert_eq!(PolicyHold::of(true, None), PolicyHold::NotYet);
        assert_eq!(PolicyHold::of(true, Some(false)), PolicyHold::NotYet);
        assert_eq!(PolicyHold::of(true, Some(true)), PolicyHold::Held);
        assert!(
            !not_here().is_empty(),
            "the refusal is in words the person reads"
        );
    }
}
