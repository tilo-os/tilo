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
        for (reached, first) in apps.answered_reach() {
            if matches!(reached, Reached::Declined) {
                // A window that stands already says why itself: only a launch the decline
                // stopped is told, in the window it would have had or as a notice.
                if !first.opened && !apps.refuse_reached(&first) {
                    self.tell_refused(&first);
                }
                continue;
            }
            if matches!(reached, Reached::Answered) {
                apps.start_reached(&first);
                continue;
            }
            let Some(workspace) = WorkspaceId::parse(&first.workspace) else {
                apps.start_reached(&first);
                continue;
            };
            let grants = grants(&first, &self.person);
            let page = crate::apps::window_is_its_page(&first.app);
            let app = crate::app_names::claimant(&first.app);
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
            // The answer's grant is written where the workspace keeps its grants, never into the
            // shell alone: until the workspace's governance reaches this device the launch waits,
            // as the question did.
            let landed = {
                let (apps, held, start) = (Rc::clone(apps), Rc::clone(&held), start.clone());
                let notifications = Rc::clone(&self.notifications);
                move |landed: Result<(), String>| match landed {
                    Ok(()) => start(),
                    // This computer is not in that workspace: nowhere to write the grant, so
                    // nothing starts and the person reads why.
                    Err(reason) if reason == crate::governance::NOT_HELD => {
                        if let Some(first) = held.take()
                            && !apps.refuse_not_here(&first)
                        {
                            tell(
                                &notifications,
                                &app,
                                "app-network-not-here-title",
                                crate::i18n::t("app-network-not-here"),
                            );
                        }
                    }
                    // The person said yes and the app starts, but the workspace did not take the
                    // answer: the app reaches nothing, and the person reads why.
                    Err(reason) => {
                        tracing::warn!(%reason, "the workspace refused an app's network grant");
                        tell(&notifications, &app, "app-network-not-kept-title", reason);
                        start();
                    }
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
            match crate::governance::govern_for_launch(&at, workspace, edit, landed, page) {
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
}

/// Tell the person, by a notice titled `title` (which names the app), what became of `app`'s
/// network answer.
fn tell(
    notifications: &std::cell::RefCell<crate::notifications::SessionNotifications>,
    app: &str,
    title: &str,
    body: String,
) {
    let notice = crate::platform::notice::Notice::new(
        app.to_owned(),
        1,
        crate::i18n::t_args(title, &[("app", app.to_owned().into())]),
        body,
    );
    notifications.borrow().tell(&notice);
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
