//! What one agent may do in the workspace, app by app: Allow, Ask first or Deny for reading,
//! changes and outside effects.
//! Each answer is a grant of the workspace's on the agent's member id ([`answers_set`]), which
//! every device and the workspace's host decide its calls by; without one the agent's admission
//! decides, and the view says so. Actions whose contract asks
//! for confirmation (sending, publishing, deleting for good) still ask first under an app-wide
//! Allow; only an Allow on the action itself lifts that, and those exceptions are listed here to
//! take back.

pub use tilo_action_policy::agent_answers::Preset;
use tilo_action_policy::agent_answers::{self, AnswerScope};
use tilo_action_policy::{Answer, Grant, Grantee, PolicyEdit};
use tilo_action_types::ActionKind;
use tilo_desktop_model::Workspace;
use tilo_sort::CompactSort as _;

use super::{AppDirectory, action_name, app_display_name, grant_recipients};
use crate::desktop::i18n::{t, t_args};

/// The three kinds of action, in column order.
pub const KINDS: [ActionKind; 3] = [ActionKind::Read, ActionKind::Undoable, ActionKind::Outside];

/// The three answers, in segment order.
pub const ANSWERS: [Answer; 3] = [Answer::Allow, Answer::Ask, Answer::Deny];

/// The key a kind of action is asked for by at the API.
#[must_use]
pub const fn kind_key(kind: ActionKind) -> &'static str {
    match kind {
        ActionKind::Read => "read",
        ActionKind::Undoable => "change",
        ActionKind::Outside => "outside",
    }
}

/// The kind of action a [`kind_key`] names, if it names one.
#[must_use]
pub fn kind_from_key(key: &str) -> Option<ActionKind> {
    KINDS.into_iter().find(|kind| kind_key(*kind) == key)
}

/// The kind's name, as the access view heads its line.
#[must_use]
pub fn kind_label(kind: ActionKind) -> String {
    t(match kind {
        ActionKind::Read => "workspace-settings-agent-access-read",
        ActionKind::Undoable => "workspace-settings-agent-access-change",
        ActionKind::Outside => "workspace-settings-agent-access-outside",
    })
}

/// One answer the agent has for one kind of action at one scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnswerCell {
    pub kind: ActionKind,
    pub answer: Answer,
    /// The workspace keeps an answer for the agent at this scope; otherwise it follows the
    /// agent's admission or a broader answer.
    pub explicit: bool,
    /// Its person answered other scopes for it and none here, so it is refused here though its
    /// admission alone would give it more: what the person has not allowed, the agent does not do.
    pub narrowed: bool,
}

/// One application's row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentAccessRow {
    /// The app whose answers these are, for its mark.
    pub app: String,
    pub scope: AnswerScope,
    pub label: String,
    /// What the row's outside effects are, in one line, for the person's own account rows whose
    /// name does not say what reaching outside them means: creating and deleting their
    /// workspaces, inviting people. `None` for an app's own row.
    pub effects: Option<String>,
    pub cells: [AnswerCell; 3],
}

impl AgentAccessRow {
    /// Whether any of its answers was set here.
    #[must_use]
    pub fn customised(&self) -> bool {
        self.cells.iter().any(|cell| cell.explicit)
    }

    /// The answers offered for `cell`, by their place in [`ANSWERS`]: the one it holds, and every
    /// one its person may give it at the row's scope ([`agent_answers::may_give`]).
    #[must_use]
    pub fn choices(&self, cell: &AnswerCell) -> Vec<usize> {
        ANSWERS
            .iter()
            .enumerate()
            .filter(|(_, answer)| {
                **answer == cell.answer
                    || agent_answers::may_give(Some(&self.scope), cell.kind, **answer)
            })
            .map(|(index, _)| index)
            .collect()
    }
}

/// An action the person always allows the agent, without asking first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentException {
    pub scope: AnswerScope,
    pub kind: ActionKind,
    pub label: String,
}

/// The answer `agent` holds for `kind` at `scope`, as admission decides it
/// ([`tilo_action_policy::WorkspacePolicy::party_of_answered_agent`]): the turn's own grants
/// (`admission`, [`tilo_member_types::Acting::handed_preset`]) and the workspace's grants naming
/// it, until its person answers anything for it. From then on it takes only what their answers
/// name, and a scope they named nothing for is refused, which the cell says ([`AnswerCell::narrowed`]).
#[must_use]
pub fn answer_at(
    ws: &Workspace,
    agent: (&str, &str),
    admission: &[tilo_action_policy::Grant],
    scope: &AnswerScope,
    kind: ActionKind,
) -> AnswerCell {
    let kept_at = scope.kept_at();
    if kept_at.len() > 1 {
        // A row kept at several scopes holds what all of them hold: its most careful answer,
        // set here only where each is.
        let cells: Vec<AnswerCell> = kept_at
            .iter()
            .map(|scope| answer_at(ws, agent, admission, scope, kind))
            .collect();
        return AnswerCell {
            kind,
            answer: cells
                .iter()
                .map(|cell| cell.answer)
                .min()
                .unwrap_or(Answer::Deny),
            explicit: cells.iter().all(|cell| cell.explicit),
            narrowed: cells.iter().any(|cell| cell.narrowed),
        };
    }
    let cx = tilo_action_policy::Context::at_secs(tilo_clock::unix_now());
    let node = scope.node(&ws.policy.workspace);
    let decision = ws
        .policy
        .party_of_answered_agent(agent.0, agent.1, admission)
        .decide(&node, kind, &cx);
    let explicit = decision
        .grant()
        .is_some_and(|grant| answers(grant, agent) && grant.node == node);
    // What it would hold had its person answered nothing: more than it holds, only because their
    // answers name nothing here.
    let narrowed = !explicit
        && ws.policy.answers_narrow(agent.0, agent.1, &cx)
        && ws
            .policy
            .party_of_agent(agent.0, agent.1)
            .with_grants(admission)
            .decide(&node, kind, &cx)
            .answer
            > decision.answer;
    AnswerCell {
        kind,
        answer: decision.answer,
        explicit,
        narrowed,
    }
}

/// Whether `grant` is an answer the workspace keeps for `agent`.
fn answers(grant: &Grant, agent: (&str, &str)) -> bool {
    agent_answers::is_answer(grant) && grant.grantee == Grantee::agent(agent.0, agent.1)
}

/// The apps an agent's answers are offered for: every app installed for the workspace, every app
/// it shows or holds capabilities for, and every app an answer for it names, by display name;
/// then the person's own account.
#[must_use]
pub fn agent_access_rows(
    ws: &Workspace,
    agent: (&str, &str),
    admission: &[tilo_action_policy::Grant],
    apps: &dyn AppDirectory,
) -> Vec<AgentAccessRow> {
    let mut ids: Vec<String> = grant_recipients(ws)
        .into_iter()
        .filter(|candidate| candidate.kind == super::RecipientKind::App)
        .map(|candidate| candidate.id)
        .collect();
    // Every app installed here is answered for, not only those with a window open: a person sets
    // what the agent may do in an app before it first reaches for it.
    ids.extend(apps.installed_apps());
    ids.extend(
        ws.policy
            .grants
            .iter()
            .filter(|grant| answers(grant, agent))
            .filter_map(|grant| match AnswerScope::of_node(&grant.node)? {
                AnswerScope::App { app }
                | AnswerScope::Kind { app, .. }
                | AnswerScope::Action { app, .. }
                | AnswerScope::Resource { app, .. } => Some(app),
                AnswerScope::Workspace => None,
            }),
    );
    ids.compact_sort();
    ids.dedup();
    ids.retain(|app| !ACCOUNT.iter().any(|(own, ..)| own == app));
    let row = |app: String, label: String, effects: Option<String>| {
        let scope = AnswerScope::app(&app);
        AgentAccessRow {
            cells: KINDS.map(|kind| answer_at(ws, agent, admission, &scope, kind)),
            label,
            scope,
            app,
            effects,
        }
    };
    let mut rows: Vec<AgentAccessRow> = ids
        .into_iter()
        .map(|app| {
            let label = app_display_name(apps, &app);
            row(app, label, None)
        })
        .collect();
    rows.compact_sort_by_key(|row| row.label.to_lowercase());
    // What the person's own account holds follows the apps, in every workspace: the agent
    // makes and deletes their workspaces, and administers this one, as these rows answer.
    rows.extend(
        ACCOUNT
            .iter()
            .map(|(app, label, effects)| row((*app).to_owned(), t(label), Some(t(effects)))),
    );
    rows
}

/// The person's own account, as the rows after the apps name it, with a line naming the
/// outside effects the row covers.
const ACCOUNT: [(&str, &str, &str); 2] = [
    (
        agent_answers::ACCOUNT_APP,
        "workspace-settings-agent-access-workspaces",
        "workspace-settings-agent-access-workspaces-effects",
    ),
    (
        agent_answers::WORKSPACE_APP,
        "workspace-settings-agent-access-members",
        "workspace-settings-agent-access-members-effects",
    ),
];

/// The actions the workspace always allows `agent`, without asking first.
#[must_use]
pub fn agent_exceptions(
    ws: &Workspace,
    agent: (&str, &str),
    apps: &dyn AppDirectory,
) -> Vec<AgentException> {
    let mut out: Vec<AgentException> = ws
        .policy
        .grants
        .iter()
        .filter(|grant| answers(grant, agent) && grant.answer == Answer::Allow)
        .flat_map(|grant| {
            let scope = AnswerScope::of_node(&grant.node);
            grant.kinds.iter().filter_map(move |kind| {
                let scope = scope.clone()?;
                let AnswerScope::Action { app, action, .. } = &scope else {
                    return None;
                };
                let label = t_args(
                    "workspace-settings-agent-exception",
                    &[
                        ("app", app_display_name(apps, app).into()),
                        ("action", action_name(apps, app, action).into()),
                    ],
                );
                Some(AgentException { scope, kind, label })
            })
        })
        .collect();
    out.compact_sort_by(|a, b| a.label.cmp(&b.label));
    out
}

/// Set each of `answers` for `agent` in `ws`, as `writer` gives them: for a kind at a scope, the
/// answer, or (`None`) none, so the admission and broader answers decide there again. An answer
/// is kept per scope and kind, so setting one again replaces the one `writer` gave. The
/// workspace's governance decides whether the change stands when it is written
/// ([`PolicyEdit`]).
pub fn answers_set(
    ws: &mut Workspace,
    agent: (&str, &str),
    writer: &str,
    answers: &[(AnswerScope, ActionKind, Option<Answer>)],
) -> PolicyEdit {
    let workspace = ws.policy.workspace.clone();
    let given_by = Grantee::person(writer.to_owned());
    let mut edit = PolicyEdit::default();
    // An answer kept at several scopes ([`AnswerScope::kept_at`]) is written at each, and one
    // the person gave at the row's own scope before goes: what it reached beyond them is asked
    // again.
    let answers = answers.iter().flat_map(|(scope, kind, answer)| {
        let kept_at = scope.kept_at();
        let before = (kept_at.len() > 1).then(|| (scope.clone(), *kind, None));
        before.into_iter().chain(
            kept_at
                .into_iter()
                .map(move |scope| (scope, *kind, *answer)),
        )
    });
    for (scope, kind, answer) in answers {
        let (scope, kind, answer) = (&scope, &kind, &answer);
        let node = scope.node(&workspace);
        let set = answer.map(|answer| {
            agent_answers::grant(&workspace, agent, (scope, *kind), answer, given_by.clone())
        });
        let ended: Vec<_> = ws
            .policy
            .grants
            .iter()
            .filter(|grant| {
                answers_kind(grant, agent, &node, *kind)
                    && grant.granted_by == given_by
                    && set.as_ref().is_none_or(|set| set.id != grant.id)
            })
            .map(|grant| grant.id.clone())
            .collect();
        ws.policy.grants.retain(|grant| !ended.contains(&grant.id));
        edit.revoked.extend(ended);
        if let Some(set) = set
            && !ws.policy.grants.contains(&set)
        {
            ws.policy.grants.retain(|grant| grant.id != set.id);
            edit.granted.push(set.id.clone());
            ws.policy.grants.push(set);
        }
    }
    edit
}

/// The answers the workspace holds for `agent` on the whole workspace, one per kind of action in
/// [`KINDS`] order: what a card says an agent the workspace already knows may do, and what its
/// person last chose for it.
#[must_use]
pub fn answers_at(ws: &Workspace, agent: (&str, &str), admission: &[Grant]) -> [AnswerCell; 3] {
    KINDS.map(|kind| answer_at(ws, agent, admission, &AnswerScope::Workspace, kind))
}

/// Set `preset`'s answers for `agent` in `ws`, as `writer` gives them: one on the whole workspace
/// per kind of action, written like any answer the person gives ([`answers_set`]), so history,
/// undo and every device's decisions read them the same. Setting another preset later replaces
/// these, for they are the same answers at the same scopes.
pub fn preset_set(
    ws: &mut Workspace,
    agent: (&str, &str),
    writer: &str,
    preset: Preset,
) -> PolicyEdit {
    let answers: Vec<(AnswerScope, ActionKind, Option<Answer>)> = KINDS
        .into_iter()
        .map(|kind| (AnswerScope::Workspace, kind, Some(preset.answer(kind))))
        .collect();
    answers_set(ws, agent, writer, &answers)
}

/// Whether `grant` is an answer for `agent` for actions of `kind` at `node`.
fn answers_kind(
    grant: &Grant,
    agent: (&str, &str),
    node: &tilo_action_policy::TreePath,
    kind: ActionKind,
) -> bool {
    answers(grant, agent) && grant.node == *node && grant.kinds.contains(kind)
}

/// A model of the person's providers that an agent may plan with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentModelOption {
    pub profile: String,
    pub model: String,
    /// The model's and its provider's names, as Settings shows them.
    pub label: String,
}

impl AgentModelOption {
    /// What the model is chosen by: its profile and its model's id, which read back to this option.
    #[must_use]
    pub fn key(&self) -> String {
        format!("{}/{}", self.profile, self.model)
    }
}

/// The models the person may choose for one agent, from their Settings,
/// and the one it plans with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentModels {
    /// The default's label; `None` while Settings names no default.
    pub default: Option<String>,
    /// The model chosen for this agent; `None` follows the default.
    pub chosen: Option<AgentModelOption>,
    /// Every model of the person's switched-on providers.
    pub offered: Vec<AgentModelOption>,
}

/// The models of `config` the person may choose for `agent` , and the one it plans with; `None`
/// while they have no switched-on model at all.
#[must_use]
pub fn agent_models(
    config: &agent_provider_config::ProviderConfig,
    agent: &str,
) -> Option<AgentModels> {
    let option =
        |profile: &agent_provider_config::ProviderProfile,
         model: &agent_provider_config::ModelDescriptor| AgentModelOption {
            profile: profile.id.clone(),
            model: model.id.clone(),
            label: t_args(
                "workspace-settings-agent-model-option",
                &[
                    ("model", model.display_label().into()),
                    ("provider", profile.display_label().into()),
                ],
            ),
        };
    let offered: Vec<_> = config
        .profiles
        .iter()
        .filter(|profile| profile.enabled)
        .flat_map(|profile| {
            profile
                .models
                .iter()
                .map(move |model| option(profile, model))
        })
        .collect();
    if offered.is_empty() {
        return None;
    }
    let default = config.active_profile().and_then(|profile| {
        let default = profile.default_model.as_ref()?;
        let model = profile.models.iter().find(|model| &model.id == default)?;
        Some(option(profile, model).label)
    });
    let chosen = config.agent_models.get(agent).and_then(|chosen| {
        offered
            .iter()
            .find(|option| option.profile == chosen.profile && option.model == chosen.model)
            .cloned()
    });
    Some(AgentModels {
        default,
        chosen,
        offered,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_action_policy::ActingPolicy as _;
    use tilo_desktop_model::WorkspaceId;

    const OWNER: &str = "owner-user";
    const AGENT: &str = "scribe";
    const MAIL: &str = "so.tilo.mail";

    /// A workspace where the agent may change it all and asks before reaching outside.
    fn ws() -> Workspace {
        let mut ws = Workspace::new(WorkspaceId::from_u128(31), "access");
        ws.policy.set_owner(OWNER);
        ws
    }

    /// The grants the agent's certificate gives it in the workspace.
    fn admission(ws: &Workspace) -> Vec<tilo_action_policy::Grant> {
        tilo_member_types::Acting::handed_agent(AGENT, OWNER).handed_preset(&ws.policy.workspace)
    }

    /// The answers the workspace keeps for the agent.
    fn kept(ws: &Workspace) -> Vec<&Grant> {
        ws.policy
            .grants
            .iter()
            .filter(|grant| answers(grant, (AGENT, OWNER)))
            .collect()
    }

    /// "Members and settings" is kept at the kinds it names: it lets the agent manage the
    /// workspace's agents and governance as before, and reaches nothing else the workspace's app
    /// keeps, so the agent is asked before it adds an emoji; an answer given there earlier, at
    /// the app as a whole, goes when the row is set. An agent allowed Chat is asked for an emoji
    /// too, until its person always allows that action.
    #[test]
    fn members_and_settings_names_its_kinds_and_the_emoji_are_asked_for() {
        use agent_answers::WORKSPACE_APP;
        let mut ws = ws();
        let decide = |ws: &Workspace, scope: &AnswerScope, kind| {
            answer_at(ws, (AGENT, OWNER), &admission(ws), scope, kind).answer
        };
        let add_emoji = AnswerScope::action(WORKSPACE_APP, "workspace.emoji", "add-emoji");
        // The person asks to be asked before any change, and gave the workspace's own app as a
        // whole an Allow before its row named its kinds: that answer decides nothing now.
        let edit = |ws: &mut Workspace, scope: AnswerScope, answer| {
            answers_set(
                ws,
                (AGENT, OWNER),
                OWNER,
                &[(scope, ActionKind::Undoable, Some(answer))],
            )
        };
        edit(&mut ws, AnswerScope::Workspace, Answer::Ask);
        ws.policy.grants.push(agent_answers::grant(
            &ws.policy.workspace,
            (AGENT, OWNER),
            (&AnswerScope::app(WORKSPACE_APP), ActionKind::Undoable),
            Answer::Allow,
            Grantee::person(OWNER),
        ));
        assert_eq!(
            decide(&ws, &add_emoji, ActionKind::Undoable),
            Answer::Ask,
            "the answer stored at the app as a whole lets no emoji through"
        );

        let set = edit(&mut ws, AnswerScope::app(WORKSPACE_APP), Answer::Allow);
        let app_wide = AnswerScope::app(WORKSPACE_APP).node(&ws.policy.workspace);
        assert!(
            !ws.policy.grants.iter().any(|grant| grant.node == app_wide),
            "the answer at the app as a whole goes: {set:?}"
        );
        assert_eq!(set.granted.len(), agent_answers::WORKSPACE_KINDS.len());
        let row = answer_at(
            &ws,
            (AGENT, OWNER),
            &admission(&ws),
            &AnswerScope::app(WORKSPACE_APP),
            ActionKind::Undoable,
        );
        assert_eq!(
            (row.answer, row.explicit),
            (Answer::Allow, true),
            "the row reads as the person set it"
        );
        for managed in [
            AnswerScope::action(WORKSPACE_APP, "tilo.workspace.agent", "create-agent"),
            AnswerScope::action(WORKSPACE_APP, "workspace.permissions", "member.add"),
            AnswerScope::action(WORKSPACE_APP, "workspace.members", "read"),
            AnswerScope::action(WORKSPACE_APP, "workspace.apps", "install"),
        ] {
            assert_eq!(
                decide(&ws, &managed, ActionKind::Undoable),
                Answer::Allow,
                "{managed:?} goes unasked, as before"
            );
        }
        assert_eq!(
            decide(&ws, &add_emoji, ActionKind::Undoable),
            Answer::Ask,
            "the agent is asked before it adds an emoji"
        );

        // Allowed Chat, it is asked for an emoji still, which is the workspace's and not
        // Chat's, until its person always allows adding one.
        edit(&mut ws, AnswerScope::app("so.tilo.chat"), Answer::Allow);
        assert_eq!(decide(&ws, &add_emoji, ActionKind::Undoable), Answer::Ask);
        edit(&mut ws, add_emoji.clone(), Answer::Allow);
        assert_eq!(
            decide(&ws, &add_emoji, ActionKind::Undoable),
            Answer::Allow,
            "after the person's Always it goes through"
        );
    }

    /// A Deny its person kept at the workspace's own app as a whole, before "Members and
    /// settings" named its kinds, still refuses: an agent allowed everything in the workspace is
    /// refused the workspace's members and its emoji alike.
    #[test]
    fn a_deny_kept_at_the_workspaces_app_still_refuses() {
        use agent_answers::WORKSPACE_APP;
        let mut ws = ws();
        answers_set(
            &mut ws,
            (AGENT, OWNER),
            OWNER,
            &[(
                AnswerScope::Workspace,
                ActionKind::Undoable,
                Some(Answer::Allow),
            )],
        );
        ws.policy.grants.push(agent_answers::grant(
            &ws.policy.workspace,
            (AGENT, OWNER),
            (&AnswerScope::app(WORKSPACE_APP), ActionKind::Undoable),
            Answer::Deny,
            Grantee::person(OWNER),
        ));
        for refused in [
            AnswerScope::action(WORKSPACE_APP, "workspace.permissions", "member.add"),
            AnswerScope::action(WORKSPACE_APP, "workspace.emoji", "add-emoji"),
        ] {
            assert_eq!(
                answer_at(
                    &ws,
                    (AGENT, OWNER),
                    &admission(&ws),
                    &refused,
                    ActionKind::Undoable
                )
                .answer,
                Answer::Deny,
                "{refused:?} stays refused"
            );
        }
    }

    tilo_test_env::scenario! {
        fn an_agents_answers_are_the_workspaces_grants_on_it;

        phase answers_follow_the_admission_until_the_workspace_keeps_one;
        {
            let mut ws = ws();
            let mail = AnswerScope::app(MAIL);
            let read = answer_at(&ws, (AGENT, OWNER), &admission(&ws), &mail, ActionKind::Read);
            let outside = answer_at(&ws, (AGENT, OWNER), &admission(&ws), &mail, ActionKind::Outside);
            assert_eq!((read.answer, read.explicit), (Answer::Allow, false));
            assert_eq!((outside.answer, outside.explicit), (Answer::Ask, false));

            let edit = answers_set(
                &mut ws,
                (AGENT, OWNER),
                OWNER,
                &[(mail.clone(), ActionKind::Outside, Some(Answer::Deny))],
            );
            assert_eq!(edit.granted.len(), 1, "the answer is a grant of the workspace's");
            assert_eq!(kept(&ws).len(), 1);
            let outside = answer_at(&ws, (AGENT, OWNER), &admission(&ws), &mail, ActionKind::Outside);
            assert_eq!((outside.answer, outside.explicit), (Answer::Deny, true));
            let notes = answer_at(
                &ws,
                (AGENT, OWNER),
                &admission(&ws),
                &AnswerScope::app("so.tilo.notes"),
                ActionKind::Outside,
            );
            // Once its person answered anything for it, the agent takes only what their answers
            // name: Notes, which they named nothing for, is refused, and the cell says so
            // rather than showing the Ask the admission alone would give.
            assert_eq!(
                (notes.answer, notes.explicit, notes.narrowed),
                (Answer::Deny, false, true)
            );
            let notes_read = answer_at(
                &ws,
                (AGENT, OWNER),
                &admission(&ws),
                &AnswerScope::app("so.tilo.notes"),
                ActionKind::Read,
            );
            assert_eq!(
                (notes_read.answer, notes_read.narrowed),
                (Answer::Deny, true),
                "even reading where nothing was allowed"
            );
            assert!(!outside.narrowed, "the answer they gave is theirs, not a narrowing");

            // Taking their only answer back, the admission decides everywhere again.
            answers_set(&mut ws, (AGENT, OWNER), OWNER, &[(mail, ActionKind::Outside, None)]);
            let notes = answer_at(
                &ws,
                (AGENT, OWNER),
                &admission(&ws),
                &AnswerScope::app("so.tilo.notes"),
                ActionKind::Outside,
            );
            assert_eq!((notes.answer, notes.narrowed), (Answer::Ask, false));
        }

        phase setting_again_replaces_and_clearing_returns_to_the_admission;
        {
            let mut ws = ws();
            let mail = AnswerScope::app(MAIL);
            let set = |ws: &mut Workspace, answer| {
                answers_set(
                    ws,
                    (AGENT, OWNER),
                    OWNER,
                    &[(mail.clone(), ActionKind::Undoable, answer)],
                );
            };
            set(&mut ws, Some(Answer::Ask));
            set(&mut ws, Some(Answer::Deny));
            let held = kept(&ws);
            assert_eq!(held.len(), 1, "one answer per scope and kind");
            assert_eq!(held[0].answer, Answer::Deny);
            set(&mut ws, None);
            assert!(kept(&ws).is_empty(), "cleared, the admission decides again");
            let cell = answer_at(
                &ws,
                (AGENT, OWNER),
                &admission(&ws),
                &mail,
                ActionKind::Undoable,
            );
            assert_eq!((cell.answer, cell.explicit), (Answer::Allow, false));
        }

        phase a_preset_is_the_workspaces_answers_on_the_whole_workspace;
        {
            let mut ws = ws();
            let first = preset_set(&mut ws, (AGENT, OWNER), OWNER, Preset::Observer);
            assert_eq!(
                first.granted.len(),
                KINDS.len(),
                "an agent new here is given an answer for each kind"
            );
            assert_eq!(kept(&ws).len(), KINDS.len());
            for preset in Preset::ALL {
                preset_set(&mut ws, (AGENT, OWNER), OWNER, preset);
                assert_eq!(
                    kept(&ws).len(),
                    KINDS.len(),
                    "one answer per kind, the next preset replacing the one before"
                );
                let held = answers_at(&ws, (AGENT, OWNER), &admission(&ws));
                assert_eq!(held.map(|cell| cell.answer), preset.answers(), "{preset:?}");
                assert!(
                    held.iter().all(|cell| cell.explicit),
                    "the workspace keeps them, rather than following the admission"
                );
                assert_eq!(Preset::matching(held.map(|cell| cell.answer)), Some(preset));
            }
        }

        phase rows_list_the_apps_an_answer_names_and_exceptions_only_action_allows;
        {
            let mut ws = ws();
            let send = AnswerScope::action(MAIL, "mail.mailbox", "send_message");
            let purge = AnswerScope::action(MAIL, "mail.mailbox", "purge");
            answers_set(
                &mut ws,
                (AGENT, OWNER),
                OWNER,
                &[
                    (send.clone(), ActionKind::Outside, Some(Answer::Allow)),
                    (purge, ActionKind::Undoable, Some(Answer::Deny)),
                ],
            );
            let rows = agent_access_rows(
                &ws,
                (AGENT, OWNER),
                &admission(&ws),
                &super::super::NoAppDirectory,
            );
            assert_eq!(rows.len(), 3, "Mail, then the person's own account");
            assert_eq!(rows[0].scope, AnswerScope::app(MAIL));
            assert_eq!(rows[0].app, MAIL);
            assert_eq!(rows[0].label, "Mail", "an app is named, not shown by id");
            assert!(!rows[0].customised(), "an action's answer is not the app's");
            // The person may let it go unasked within their own account, never elsewhere.
            let outside = |row: &AgentAccessRow| row.choices(&row.cells[2]);
            assert_eq!(outside(&rows[0]), [1, 2], "Mail's outside effects ask or are denied");
            assert_eq!(rows[0].effects, None, "an app's own name says what it is");
            assert_eq!(
                (rows[1].app.as_str(), rows[1].label.as_str()),
                (agent_answers::ACCOUNT_APP, "Your workspaces")
            );
            assert_eq!(outside(&rows[1]), [0, 1, 2], "making a workspace may be allowed");
            assert_eq!(
                rows[1].effects.as_deref(),
                Some("Creating, branching, entering and deleting your workspaces."),
                "its row says what reaching outside it is"
            );
            assert_eq!(rows[2].app, agent_answers::WORKSPACE_APP);
            assert_eq!(outside(&rows[2]), [0, 1, 2]);
            assert!(
                rows[2]
                    .effects
                    .as_deref()
                    .is_some_and(|effects| effects.contains("Inviting")),
                "its row says what reaching outside it is"
            );
            let exceptions =
                agent_exceptions(&ws, (AGENT, OWNER), &super::super::NoAppDirectory);
            assert_eq!(exceptions.len(), 1, "a Deny is no exception to list");
            assert_eq!(exceptions[0].scope, send);
            assert_eq!(exceptions[0].kind, ActionKind::Outside);
            assert_eq!(exceptions[0].label, "Send message in Mail");
            answers_set(
                &mut ws,
                (AGENT, OWNER),
                OWNER,
                &[(send, ActionKind::Outside, None)],
            );
            assert!(
                agent_exceptions(&ws, (AGENT, OWNER), &super::super::NoAppDirectory).is_empty()
            );
        }
    }
}
