//! Workspace settings: what their tabs show of the workspace in front, and what a person's
//! choices there change.

use super::*;
use tilo_device_surfaces::workspace_settings::{self as settings, WorkspaceSettings};

/// The workspace in front, which the session has taken as the person's own,
/// with `members` already in it.
fn own_workspace(session: &Session, members: &[&str]) {
    let mut tree = session.handle().read(Clone::clone);
    let workspace = tree.active_workspace_mut().expect("a workspace in front");
    // The person at this session, as the workspace's own policy names them: a computer's
    // session is its identity's person, not the id a session with none runs as.
    let person = workspace
        .policy
        .owner
        .clone()
        .expect("the workspace has its person as owner");
    for member in members {
        tilo_session_core::desktop::workspace_settings::set_member_role(
            workspace,
            &person,
            member,
            tilo_action_policy::Role::Viewer,
        )
        .expect("the person may admit a member");
    }
    session.handle().replace_tree(tree);
}

/// Put a workspace of the person's team in front: founded on `device`'s daemon as the person, as
/// another of their devices' daemons founds one, and gone to through the shell's own verb. Their
/// own workspace gives no one else a place or a grant, so what the people of a workspace do is
/// done in one of these.
fn team_workspace_in_front(device: &crate::common::Device, session: &mut Session) -> String {
    let team = tilo_desktop_model::WorkspaceId::new().to_string();
    crate::common::found_workspace(&crate::common::person_shell(device), &team, "Studio");
    crate::common::until(session, "the daemon holds the workspace", |session| {
        session.held_workspaces().contains(&team)
    });
    crate::common::until(session, "the shell shows the workspace", |session| {
        session
            .handle()
            .read(|tree| (tree.workspaces.iter()).any(|held| held.id().to_string() == team))
    });
    crate::common::helpers::invoke(
        session,
        tilo_session_core::desktop::verbs::CHROME_RESOURCE,
        "switch-workspace",
        serde_json::json!({"workspace": team.clone()}),
    );
    crate::common::until(session, "the session stands in the workspace", |session| {
        front_workspace(session) == team
    });
    team
}

/// Ask the settings for `effect`, as a press in the shell's view does: the person's own gesture,
/// which a change that asks first (a revoke, leaving) has already confirmed.
fn ask(session: &mut Session, effect: &WorkspaceSettingsEffect) {
    session
        .workspace_settings()
        .expect("workspace settings")
        .ask(effect.clone());
    settle(session);
}

/// Let the session answer what the settings asked.
fn settle(session: &mut Session) {
    for _ in 0..3 {
        session.step(Duration::from_millis(1)).unwrap();
    }
}

/// What the settings show now, as the session publishes them.
fn shown(session: &Session) -> WorkspaceSettings {
    let published = session
        .read(tilo_session::workspace_settings::WORKSPACE_SETTINGS)
        .expect("the session publishes workspace settings");
    serde_json::from_value(published).expect("the reading reads as the shell's view reads it")
}

/// Open workspace settings on the workspace in front, as the workspace's name on the bar does,
/// on `tab`.
fn open_on(session: &mut Session, tab: &str) {
    invoke(session, CHROME_RESOURCE, "workspace-settings");
    settle(session);
    ask(
        session,
        &WorkspaceSettingsEffect::ShowTab {
            tab: tab.to_owned(),
        },
    );
    let settings = shown(session);
    assert!(settings.open, "the settings are up");
    assert_eq!(
        settings.tab.key(),
        tab,
        "the settings show the tab asked for"
    );
}

/// The Agents tab as the settings show it now.
fn agents_shown(session: &Session) -> settings::AgentsPane {
    shown(session).agents
}

/// The agent `key` as the Agents tab lists it.
fn listed_agent(session: &Session, key: &str) -> settings::WorkspaceAgent {
    agents_shown(session)
        .agents
        .into_iter()
        .find(|agent| agent.key == key)
        .expect("the settings list the agent")
}

/// The id of the workspace in front.
fn front_workspace(session: &Session) -> String {
    session.handle().read(|tree| {
        tree.active_workspace()
            .expect("a workspace in front")
            .id()
            .to_string()
    })
}

/// Step until the workspace in front is the one this device's daemon holds: a session starts on
/// a workspace of its own until its daemon's list reaches it, and what is written into the other
/// is nobody's.
fn wait_for_the_daemons_workspace(session: &mut Session) {
    crate::common::until(session, "the workspace its device holds", |session| {
        session
            .stored_record(
                tilo_app::tilo_workspace_agent::OWNER,
                &front_workspace(session),
                &collab_types::workspace_document_id(tilo_app::tilo_workspace_agent::KIND),
            )
            .is_ok()
    });
}

/// The People tab gives each member another role, and the workspace holds both afterwards, with the
/// sheet's rows saying so.
#[test]
fn workspace_settings_sets_each_members_role() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = session();
    session.step(Duration::from_millis(1)).unwrap();
    own_workspace(&session, &["ada", "bo"]);
    open_on(&mut session, "people");
    for (member, role) in [("ada", "editor"), ("bo", "commenter")] {
        assert!(
            shown(&session)
                .people
                .roles
                .iter()
                .any(|choice| choice.key == role),
            "a member's role button offers {role}"
        );
        ask(
            &mut session,
            &WorkspaceSettingsEffect::SetRole {
                member: member.to_owned(),
                role: role.to_owned(),
            },
        );
    }
    let roles = session.handle().read(|tree| {
        let workspace = tree.active_workspace().expect("a workspace in front");
        (
            workspace.policy.role_of("ada"),
            workspace.policy.role_of("bo"),
        )
    });
    assert_eq!(
        roles,
        (
            Some(tilo_action_policy::Role::Editor),
            Some(tilo_action_policy::Role::Commenter)
        ),
        "the workspace holds each member's new role"
    );
    let listed = session
        .workspace_settings()
        .expect("workspace settings")
        .settings()
        .people
        .people;
    for (member, key) in [("ada", "editor"), ("bo", "commenter")] {
        let row = listed
            .iter()
            .find(|person| person.key == member)
            .unwrap_or_else(|| panic!("the sheet lists {member}"));
        assert_eq!(
            row.role_key.as_deref(),
            Some(key),
            "the sheet's row for {member} says which role they have"
        );
    }
}

#[test]
fn workspace_settings_assigns_a_custom_role_and_uses_it_for_document_access() {
    use tilo_action_policy::{Answer, Context};
    use tilo_action_types::ActionKind;

    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = session();
    session.step(Duration::from_millis(1)).unwrap();
    own_workspace(&session, &["ada", "bo"]);
    open_on(&mut session, "people");

    ask(
        &mut session,
        &WorkspaceSettingsEffect::SaveCustomRole {
            role: String::new(),
            name: "Reviewers".into(),
        },
    );
    settle(&mut session);
    let role = session.handle().read(|tree| {
        let workspace = tree.active_workspace().unwrap();
        workspace
            .policy
            .custom_roles
            .iter()
            .find_map(|(id, name)| (name == "Reviewers").then(|| id.clone()))
            .expect("the People action created a role")
    });
    for effect in [
        WorkspaceSettingsEffect::SetCustomRole {
            member: "ada".into(),
            role: role.clone(),
            assigned: true,
        },
        WorkspaceSettingsEffect::SetDocumentAccess {
            who: "everyone".into(),
            app: String::new(),
            document: String::new(),
            access: "no-access".into(),
        },
        WorkspaceSettingsEffect::SetDocumentAccess {
            who: format!("role:{role}"),
            app: String::new(),
            document: "so.tilo.notes".into(),
            access: "view".into(),
        },
        WorkspaceSettingsEffect::SetDocumentAccess {
            who: format!("role:{role}"),
            app: "so.tilo.notes".into(),
            document: "review".into(),
            access: "edit".into(),
        },
    ] {
        ask(&mut session, &effect);
        settle(&mut session);
    }

    session.handle().read(|tree| {
        let workspace = tree.active_workspace().unwrap();
        let id = workspace.id().to_string();
        let document = collab_types::document_node(&id, "so.tilo.notes", "review");
        let action = tilo_action_policy::TreePath::workspace(&id)
            .app("so.tilo.notes")
            .kind("notes.note")
            .resource("review")
            .action("field-edit");
        let context = Context::at_time(tilo_clock::wall());
        for node in [document, action] {
            for (person, expected) in [("ada", Answer::Allow), ("bo", Answer::Deny)] {
                assert_eq!(
                    workspace
                        .policy
                        .party(person)
                        .decide(&node, ActionKind::Undoable, &context)
                        .answer,
                    expected,
                    "{person} at {node}",
                );
            }
        }
        let other_note = collab_types::document_node(&id, "so.tilo.notes", "other");
        let file = collab_types::document_node(&id, "so.tilo.files", "other");
        let reviewer = workspace.policy.party("ada");
        assert_eq!(
            reviewer
                .decide(&other_note, ActionKind::Read, &context)
                .answer,
            Answer::Allow
        );
        assert_eq!(
            reviewer
                .decide(&other_note, ActionKind::Undoable, &context)
                .answer,
            Answer::Deny
        );
        assert_eq!(
            reviewer.decide(&file, ActionKind::Read, &context).answer,
            Answer::Deny
        );
        let targets = collab_types::document_access_scopes(
            &workspace.policy,
            &[("so.tilo.notes".into(), "review".into())],
            [],
        );
        let rules = collab_types::document_access_rules(&workspace.policy, &targets);
        let rule_at = |app: &str, doc: &str| {
            rules
                .iter()
                .find(|rule| rule.app == app && rule.document == doc)
                .unwrap()
        };
        assert_eq!(rule_at("", "").access, "no-access");
        assert_eq!(rule_at("", "so.tilo.notes").access, "view");
        assert_eq!(
            rule_at("so.tilo.notes", "review").recipient,
            format!("role:{role}")
        );
        assert_eq!(rule_at("so.tilo.notes", "review").access, "edit");
    });
}

/// This device's Settings offer one model the agents may plan with.
fn settings_offer_a_model() {
    let profile = "local".to_owned();
    let config = agent_provider_config::ProviderConfig {
        profiles: vec![agent_provider_config::ProviderProfile {
            id: profile.clone(),
            label: "Anthropic".to_owned(),
            models: vec![agent_provider_config::ModelDescriptor {
                id: "sonnet".to_owned(),
                label: "Sonnet".to_owned(),
                ..agent_provider_config::ModelDescriptor::default()
            }],
            default_model: Some("sonnet".to_owned()),
            ..agent_provider_config::ProviderProfile::local_vllm()
        }],
        default_profile: Some(profile),
        ..agent_provider_config::ProviderConfig::default()
    };
    config
        .save()
        .expect("save the providers this device offers");
}

/// The device the sheet's records are kept on, and a session of its person's there: this
/// computer's own identity, its daemon serving the person, and the models it offers linked into
/// the workspace the session shows as the daemon follows this computer's choice.
fn session_keeping_workspaces() -> (crate::common::Device, Session) {
    let device = crate::common::device_daemon(crate::common::device_home(), None);
    let mut session = device.session_with(Options {
        collab: false,
        state: Some(device.home.state().to_path_buf()),
        ..Options::default()
    });
    session.step(Duration::from_millis(1)).unwrap();
    wait_for_the_daemons_workspace(&mut session);
    (device, session)
}

/// A session of a device's daemon of the test's own, whose person's workspaces the daemon keeps:
/// the records the Settings sheet writes are read and written through it.
fn session_on_its_daemon() -> Session {
    let mut session = crate::common::on_its_daemon(
        &[OutputConfig::new(
            "HEADLESS-1",
            crate::common::WIDTH,
            crate::common::HEIGHT,
        )],
        Options {
            collab: false,
            ..Options::default()
        },
    );
    session.step(Duration::from_millis(1)).unwrap();
    wait_for_the_daemons_workspace(&mut session);
    session
}

/// The General tab's name field hands over the name a person typed, and the workspace in front
/// is named it: the same change the workspace menu's Rename asks for.
#[test]
fn workspace_settings_renames_the_workspace() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = session();
    session.step(Duration::from_millis(1)).unwrap();
    own_workspace(&session, &[]);
    open_on(&mut session, "general");
    assert!(
        shown(&session).general.can_rename,
        "the person who owns the workspace may name it"
    );
    ask(
        &mut session,
        &WorkspaceSettingsEffect::Rename {
            name: "Shared lab".to_owned(),
        },
    );
    assert_eq!(
        shown(&session).name,
        "Shared lab",
        "the workspace in front took the typed name"
    );
}

/// Leaving from the General tab takes the workspace off this device's shell,
/// as the same choice in the workspace menu does.
#[test]
fn workspace_settings_general_leaves_the_workspace() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = session();
    session.step(Duration::from_millis(1)).unwrap();
    invoke(&mut session, CHROME_RESOURCE, "new-workspace");
    // Leaving is for a workspace that stays with the people in it: the new one has someone else in
    // it, so leaving it means something.
    own_workspace(&session, &["ada"]);
    invoke(&mut session, CHROME_RESOURCE, "workspace-settings");
    assert_eq!(
        session.handle().read(|tree| tree.workspaces.len()),
        2,
        "two workspaces to choose from"
    );
    settle(&mut session);
    ask(&mut session, &WorkspaceSettingsEffect::Delete);
    assert_eq!(
        session.handle().read(|tree| tree.workspaces.len()),
        1,
        "the workspace left this device's shell"
    );
}

/// One agent as Chat's record of `workspace` holds it: its id, its name, the model it plans with,
/// whether it still works here, what it may spend a day and the day it last counted, with what it
/// spent.
type StoredAgent = (
    String,
    String,
    Option<String>,
    bool,
    Option<u64>,
    Option<(String, u64)>,
);

/// What Chat's record of `workspace` 's agents holds, as the device's store keeps it: read without
/// taking its writer (Chat owns the record), the changes a window made committed as the store
/// writes them.
fn chat_agents(session: &Session, workspace: &str) -> Result<Option<Vec<StoredAgent>>, String> {
    let Some(stored) = session.stored_record(
        tilo_app::tilo_workspace_agent::OWNER,
        workspace,
        &collab_types::workspace_document_id(tilo_app::tilo_workspace_agent::KIND),
    )?
    else {
        return Ok(None);
    };
    let options = automerge::LoadOptions::new().on_partial_load(automerge::OnPartialLoad::Ignore);
    let doc = automerge::AutoCommit::load_with_options(&stored, options)
        .map_err(|error| format!("Chat's agents record does not open: {error}"))?;
    let state =
        tilo_app::tilo_resource::Reader::<tilo_app::tilo_workspace_agent::WorkspaceAgents>::read(
            &doc,
        )
        .map_err(|error| format!("Chat's agents record does not read: {error}"))?;
    Ok(Some(
        state
            .state()
            .agents
            .iter()
            .map(|agent| {
                (
                    agent.id.0.clone(),
                    agent.name.clone(),
                    agent.model.clone(),
                    agent.is_active(),
                    agent.spend_limit_micros,
                    agent
                        .spent
                        .as_ref()
                        .map(|spent| (spent.day.clone(), spent.cost_micros)),
                )
            })
            .collect(),
    ))
}

/// What Chat's record of `workspace` holds once `done` says it does, stepping the session
/// meanwhile: the store commits a window's change after a debounce.
fn held_agents(
    session: &mut Session,
    workspace: &str,
    mut done: impl FnMut(Option<&[StoredAgent]>) -> bool,
) -> Result<Option<Vec<StoredAgent>>, String> {
    let deadline = tilo_test_env::hang_deadline();
    loop {
        let held = chat_agents(session, workspace);
        if done(held.as_ref().ok().and_then(Option::as_deref))
            || std::time::Instant::now() >= deadline
        {
            return held;
        }
        session.step(Duration::from_millis(100)).expect("step");
    }
}

/// `name` named in the Agents tab's form and created: the tab makes an agent where Chat's record
/// keeps it, and lists it.
fn make_agent(session: &mut Session, name: &str) {
    ask(
        session,
        &WorkspaceSettingsEffect::AddAgent {
            name: name.to_owned(),
            model: String::new(),
        },
    );
    crate::common::until(session, "the tab lists the new agent", |session| {
        agents_shown(session)
            .agents
            .iter()
            .any(|agent| agent.name == name)
    });
}

/// The Agents tab makes an agent named in its field, where Chat's record keeps it, admits it to the
/// workspace, and a member chooses the model it plans with.
#[test]
fn workspace_settings_makes_the_workspaces_agents() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (_device, mut session) = session_keeping_workspaces();
    // The settings are the running session's, installed for everything in its process.
    settings_offer_a_model();
    session.step(Duration::from_millis(1)).unwrap();
    own_workspace(&session, &[]);
    let workspace = front_workspace(&session);
    open_on(&mut session, "agents");
    make_agent(&mut session, "Analyst");
    let row = listed_agent(&session, "analyst");
    assert_eq!(row.name, "Analyst");
    assert_eq!(
        row.status, "Added by you",
        "the row says who added it, in one line"
    );
    // The workspace carries this computer's linked choice, so an agent with none of its own
    // plans with the workspace's default.
    assert_eq!(row.model, "Model: Sonnet from Anthropic");
    // A member chooses the model it plans with, of the ones the workspace keeps once this
    // computer's choice reached it, and the row says which.
    ask(
        &mut session,
        &WorkspaceSettingsEffect::ReviewAgent {
            agent: "analyst".to_owned(),
        },
    );
    crate::common::until(
        &mut session,
        "the workspace offers this computer's model",
        |session| {
            agents_shown(session).review.is_some_and(|review| {
                review.models.is_some_and(|models| {
                    models
                        .choices
                        .iter()
                        .any(|choice| choice.key == "local/sonnet")
                })
            })
        },
    );
    ask(
        &mut session,
        &WorkspaceSettingsEffect::SetAgentModel {
            agent: "analyst".to_owned(),
            model: "local/sonnet".to_owned(),
        },
    );
    ask(&mut session, &WorkspaceSettingsEffect::EndReview);
    crate::common::until(
        &mut session,
        "the row shows the model it chose",
        |session| {
            agents_shown(session).agents.iter().any(|agent| {
                agent.key == "analyst" && agent.model == "Model: Sonnet from Anthropic"
            })
        },
    );
    let row = listed_agent(&session, "analyst");
    assert_eq!(row.model, "Model: Sonnet from Anthropic");
    let admitted = session.handle().read(|tree| {
        tree.active_workspace()
            .unwrap()
            .policy
            .agent_members_at(tilo_clock::unix_now())
            .is_empty()
    });
    assert!(
        admitted,
        "the record is the whole admission: the workspace's grants name no agent"
    );
    let held = held_agents(&mut session, &workspace, |held| {
        held.is_some_and(|agents| {
            agents
                .iter()
                .any(|(id, name, _, active, ..)| id == "analyst" && name == "Analyst" && *active)
        })
    });
    assert!(
        matches!(&held, Ok(Some(agents)) if agents
            .iter()
            .any(|(id, name, _, active, ..)| id == "analyst" && name == "Analyst" && *active)),
        "Chat's record holds the agent the tab made: {held:?}"
    );
}

/// Removing an agent takes it out of the roster and out of the workspace,
/// and the record keeps it, retired, with its name.
#[test]
fn workspace_settings_retires_the_workspaces_agents() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = session_on_its_daemon();
    // The settings are the running session's, installed for everything in its process.
    settings_offer_a_model();
    session.step(Duration::from_millis(1)).unwrap();
    own_workspace(&session, &[]);
    let workspace = front_workspace(&session);
    open_on(&mut session, "agents");
    make_agent(&mut session, "Analyst");
    ask(
        &mut session,
        &WorkspaceSettingsEffect::RemoveAgent {
            agent: "analyst".to_owned(),
        },
    );
    crate::common::until(&mut session, "the tab lists the agent no more", |session| {
        !agents_shown(session)
            .agents
            .iter()
            .any(|agent| agent.name == "Analyst")
    });
    let held = held_agents(&mut session, &workspace, |held| {
        held.is_some_and(|agents| {
            agents
                .iter()
                .any(|(id, name, _, active, ..)| id == "analyst" && name == "Analyst" && !active)
        })
    });
    assert!(
        matches!(&held, Ok(Some(agents)) if agents
            .iter()
            .any(|(id, name, _, active, ..)| id == "analyst" && name == "Analyst" && !active)),
        "Chat's record keeps the retired agent and its name: {held:?}"
    );
    let live = session.handle().read(|tree| {
        tree.active_workspace()
            .unwrap()
            .policy
            .agent_members_at(tilo_clock::unix_now())
            .len()
    });
    assert_eq!(live, 0, "the workspace holds nothing of the agent again");
}

/// An agent admitted to the workspace before Chat kept agents of its own is listed in its place
/// when a member who may change the workspace's agents opens the tab: under the id its grants
/// carry, numbered around the names the workspace uses. The agents are the workspace's, so
/// another member's admission is listed as well as the person's own.
#[test]
fn workspace_settings_reads_an_agents_admission_into_chats_record() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (device, mut session) = session_keeping_workspaces();
    session.step(Duration::from_millis(1)).unwrap();
    let workspace = team_workspace_in_front(&device, &mut session);
    own_workspace(&session, &["ada"]);
    // The admissions as workspaces stored them before Chat kept agents of its own: grants naming
    // each agent, held by the workspace, given by the person who admitted it: one the person's
    // here, one ada's. They are written where the workspace keeps them, as the People tab writes
    // the people it admits, so every member's shell reads them.
    let person = session
        .handle()
        .read(|tree| {
            tree.active_workspace()
                .and_then(|workspace| workspace.policy.owner.clone())
        })
        .expect("the workspace has its person as owner");
    let shell = crate::common::person_shell(&device);
    for (agent, admitted_by) in [("helper", person.as_str()), ("analyst", "ada")] {
        crate::common::admit(
            &shell,
            &workspace,
            tilo_action_policy::Grant::new(
                format!("agent-member:{agent}:observer"),
                tilo_action_policy::Grantee::agent(agent, admitted_by.to_owned()),
                tilo_action_policy::TreePath::workspace(workspace.as_str()),
                tilo_action_types::KindSet::READ,
                tilo_action_policy::Answer::Allow,
                tilo_action_policy::Grantee::person(admitted_by.to_owned()),
            ),
        );
    }
    // The shell shows a workspace's governance as the workspace keeps it: the admissions reach
    // this session's copy before the tab reads them.
    crate::common::until(
        &mut session,
        "the workspace keeps the admissions",
        |session| {
            session.handle().read(|tree| {
                tree.active_workspace().is_some_and(|workspace| {
                    workspace
                        .policy
                        .agent_members_at(tilo_clock::unix_now())
                        .len()
                        == 2
                })
            })
        },
    );
    open_on(&mut session, "agents");

    let held = held_agents(&mut session, &workspace, |held| {
        held.is_some_and(|agents| agents.len() == 2)
    });
    let held = held
        .expect("Chat's agents in the workspace")
        .expect("Chat's record of them");
    let mut ids: Vec<&str> = held.iter().map(|(id, ..)| id.as_str()).collect();
    ids.sort_unstable();
    assert_eq!(
        ids,
        ["analyst", "helper"],
        "each admission is given an agent of the workspace's, whoever gave it: {held:?}"
    );
    let mut names: Vec<&str> = held.iter().map(|(_, name, ..)| name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        ["Agent 1", "Agent 2"],
        "Chat numbers the admitted agents around the names here: {held:?}"
    );
    assert!(held.iter().all(|(_, _, _, active, ..)| *active), "{held:?}");
}
/// The review the Agents tab shows now.
fn shown_review(session: &Session) -> settings::AgentReview {
    agents_shown(session).review.expect("the review is up")
}
/// The Agents tab shows an agent's answers, changes one, returns them to what its admission says,
/// chooses its model and takes the agent out of the workspace.
#[test]
fn workspace_settings_answers_for_an_agent_and_takes_it_out() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (_device, mut session) = session_keeping_workspaces();
    // The settings are the running session's, installed for everything in its process.
    settings_offer_a_model();
    session.step(Duration::from_millis(1)).unwrap();
    // Nothing of Notes is open or held here: an installed app is answered for before an agent
    // ever reaches for it.
    own_workspace(&session, &[]);
    open_on(&mut session, "agents");
    ask(
        &mut session,
        &WorkspaceSettingsEffect::AddAgent {
            name: "helper".to_owned(),
            model: String::new(),
        },
    );
    // The tab's write is the device daemon's to make: the row shows once the record is written.
    crate::common::until(&mut session, "the agent's row", |session| {
        agents_shown(session)
            .agents
            .iter()
            .any(|agent| agent.key == "helper")
    });
    let row = listed_agent(&session, "helper");
    assert_eq!(
        row.name, "helper",
        "the row names the agent the record keeps"
    );
    assert_eq!(
        row.status, "Added by you",
        "the row says who added it, in one line"
    );
    // The workspace carries this computer's linked choice, so an agent with none of its own
    // plans with the workspace's default.
    assert_eq!(row.model, "Model: Sonnet from Anthropic");
    // This computer's choice reaches the workspace's models, which the review offers: the
    // device's daemon follows the settings it saved and links the choice into its workspace.
    ask(
        &mut session,
        &WorkspaceSettingsEffect::ReviewAgent {
            agent: "helper".to_owned(),
        },
    );
    crate::common::until(
        &mut session,
        "the workspace offers this computer's model",
        |session| {
            agents_shown(session).review.is_some_and(|review| {
                review.models.is_some_and(|models| {
                    models
                        .choices
                        .iter()
                        .any(|choice| choice.key == "local/sonnet")
                })
            })
        },
    );
    let review = shown_review(&session);
    assert!(
        review
            .apps
            .iter()
            .any(|row| row.scope == "app:so.tilo.notes"),
        "the review lists the installed app though no window of it is open: {review:?}"
    );
    // An agent never carries out an outside effect unasked: that line offers no Allow.
    let notes = listed_app(&session, "app:so.tilo.notes");
    let choices = |kind: &str| {
        notes
            .kinds
            .iter()
            .find(|line| line.kind == kind)
            .map(|line| {
                line.choices
                    .iter()
                    .map(|choice| choice.key.clone())
                    .collect::<Vec<_>>()
            })
    };
    assert_eq!(
        choices("change"),
        Some(vec![
            "allow".to_owned(),
            "ask".to_owned(),
            "deny".to_owned()
        ]),
        "{notes:?}"
    );
    assert_eq!(
        choices("outside"),
        Some(vec!["ask".to_owned(), "deny".to_owned()]),
        "{notes:?}"
    );
    assert_eq!(
        notes.kinds[2].caption, None,
        "an app's own name says what reaching outside it means"
    );
    // The person's own account rows say what their outside effects are, which their names do
    // not, and the review's line says what an app's outside effects may be given.
    let workspaces = listed_app(
        &session,
        &format!("app:{}", tilo_action_policy::agent_answers::ACCOUNT_APP),
    );
    assert_eq!(workspaces.label, "Your workspaces");
    assert_eq!(
        workspaces.kinds[2].caption.as_deref(),
        Some("Creating, branching, entering and deleting your workspaces.")
    );
    // The row that serves the workspace's people wears the people's mark, not another
    // window.
    let members = listed_app(
        &session,
        &format!("app:{}", tilo_action_policy::agent_answers::WORKSPACE_APP),
    );
    assert_eq!(members.label, "Members and settings");
    assert_eq!(members.icon, tilo_ui_base::icons::Icon::Users.name());
    assert_eq!(
        review.note,
        "In apps, outside effects ask you first or are denied; in your own account you may allow them."
    );
    // Notes' changes answer Ask first.
    ask(
        &mut session,
        &WorkspaceSettingsEffect::SetAgentAnswer {
            agent: "helper".to_owned(),
            scope: "app:so.tilo.notes".to_owned(),
            kind: "change".to_owned(),
            answer: "ask".to_owned(),
        },
    );
    // The answer is a grant the workspace keeps: the review shows it once the workspace landed
    // it, and the tab redraws on the workspace's grants changing.
    crate::common::until(&mut session, "the review shows the answer", |session| {
        changes_answer(session, "so.tilo.notes") == ("ask".to_owned(), true)
    });
    assert_eq!(
        changes_answer(&session, "so.tilo.notes"),
        ("ask".to_owned(), true),
        "the review shows the person's answer, and that it was set here"
    );
    let answers = answers_of(&session, "helper");
    assert_eq!(
        answers.len(),
        1,
        "the answer is a grant of the workspace's on the agent: {answers:?}"
    );
    assert!(
        answers[0].node.to_string().ends_with("/app:so.tilo.notes")
            && answers[0].answer == tilo_action_policy::Answer::Ask,
        "{answers:?}"
    );

    // change its agents, and the review says it chose.
    // review says it chose.
    assert!(
        review
            .models
            .as_ref()
            .is_some_and(|models| models.can_choose),
        "a member who may change the workspace's agents chooses the model"
    );
    ask(
        &mut session,
        &WorkspaceSettingsEffect::SetAgentModel {
            agent: "helper".to_owned(),
            model: "local/sonnet".to_owned(),
        },
    );
    crate::common::until(
        &mut session,
        "the review shows the model it chose",
        |session| {
            shown_review(session)
                .models
                .is_some_and(|models| models.summary == "Sonnet from Anthropic")
        },
    );
    let chosen = shown_review(&session)
        .models
        .expect("the review offers models");
    assert_eq!(chosen.summary, "Sonnet from Anthropic");

    ask(
        &mut session,
        &WorkspaceSettingsEffect::ResetAgentApp {
            agent: "helper".to_owned(),
            scope: "app:so.tilo.notes".to_owned(),
        },
    );
    crate::common::until(&mut session, "the workspace drops the answer", |session| {
        changes_answer(session, "so.tilo.notes") == ("allow".to_owned(), false)
            && answers_of(session, "helper").is_empty()
    });
    assert_eq!(
        changes_answer(&session, "so.tilo.notes"),
        ("allow".to_owned(), false),
        "the app follows the admission again, whose cap admits changes in it"
    );
    assert!(
        answers_of(&session, "helper").is_empty(),
        "the workspace keeps no answer for it again"
    );

    ask(
        &mut session,
        &WorkspaceSettingsEffect::RemoveAgent {
            agent: "helper".to_owned(),
        },
    );
    crate::common::until(
        &mut session,
        "the agent leaves the list and the workspace",
        |session| {
            let listed = agents_shown(session).agents.is_empty();
            let held = session.handle().read(|tree| {
                tree.active_workspace()
                    .unwrap()
                    .policy
                    .agent_members_at(tilo_clock::unix_now())
                    .is_empty()
            });
            listed && held
        },
    );
    let after = agents_shown(&session);
    assert!(after.review.is_none(), "retiring ends the review");
    assert!(after.agents.is_empty(), "the sheet lists no agent again");
}

/// A member sets what the workspace's agent may spend a day from its review: the record keeps
/// the limit, and the row counts the day against it.
#[test]
fn workspace_settings_sets_what_an_agent_may_spend_a_day() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = session_on_its_daemon();
    // The settings are the running session's, installed for everything in its process.
    settings_offer_a_model();
    session.step(Duration::from_millis(1)).unwrap();
    own_workspace(&session, &[]);
    let workspace = front_workspace(&session);
    open_on(&mut session, "agents");
    make_agent(&mut session, "Analyst");
    ask(
        &mut session,
        &WorkspaceSettingsEffect::ReviewAgent {
            agent: "analyst".to_owned(),
        },
    );
    let limit = shown_review(&session).limit.expect("the day's limit");
    assert_eq!(limit.summary, "No limit", "nobody set a day yet");
    assert_eq!(limit.today, "$0 today");
    assert!(
        limit.can_choose,
        "the person here may change the workspace's agents"
    );
    ask(
        &mut session,
        &WorkspaceSettingsEffect::SetAgentSpendLimit {
            agent: "analyst".to_owned(),
            dollars: "5".to_owned(),
        },
    );
    crate::common::until(
        &mut session,
        "the review shows the day's limit",
        |session| {
            shown_review(session)
                .limit
                .is_some_and(|limit| limit.summary == "$5 a day")
        },
    );
    let limit = shown_review(&session).limit.expect("the day's limit");
    assert_eq!(limit.summary, "$5 a day", "the limit is the record's now");
    assert_eq!(limit.today, "$0 today");
    ask(&mut session, &WorkspaceSettingsEffect::EndReview);
    let row = listed_agent(&session, "analyst");
    assert_eq!(
        row.spend, "$0 of $5 today",
        "the row counts the day against what the workspace allows"
    );
    let held = held_agents(&mut session, &workspace, |held| {
        held.is_some_and(|agents| {
            agents
                .iter()
                .any(|(id, _, _, _, limit, _)| id == "analyst" && *limit == Some(5_000_000))
        })
    });
    assert!(
        matches!(&held, Ok(Some(agents)) if agents
            .iter()
            .any(|(id, _, _, _, limit, _)| id == "analyst" && *limit == Some(5_000_000))),
        "Chat's record keeps the day's limit: {held:?}"
    );
}
/// The General tab reads the servers keeping the workspace from the workspace's own action, and
/// a removal asked there reaches it: the sheet says what the workspace answered of it, in the
/// workspace's own words.
#[test]
fn workspace_settings_takes_a_server_out_through_the_workspace() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = session_on_its_daemon();
    session.step(Duration::from_millis(1)).unwrap();
    own_workspace(&session, &[]);
    open_on(&mut session, "general");
    crate::common::until(&mut session, "the servers the workspace keeps", |session| {
        shown(session).general.servers.is_some()
    });
    let servers = shown(&session)
        .general
        .servers
        .expect("the servers the workspace keeps");
    assert!(
        servers.refused.is_some() || !servers.rows.is_empty(),
        "the group shows the servers or why this device cannot read them"
    );
    ask(
        &mut session,
        &WorkspaceSettingsEffect::RemoveServer {
            server: "nobody.example".to_owned(),
            now: Some(true),
        },
    );
    crate::common::until(&mut session, "the workspace's answer", |session| {
        shown(session).notice.is_some()
    });
    let notice = shown(&session).notice.expect("the workspace answered");
    assert!(
        !notice.done,
        "no server goes by that name, so nothing was taken out"
    );
    let said = notice.detail.unwrap_or(notice.title);
    let unavailable = tilo_session_core::desktop::i18n::t("workspace-settings-servers-unavailable");
    assert_ne!(said, unavailable, "the workspace itself answered");
    assert!(
        said.to_lowercase().contains("server"),
        "the workspace's words are about the server asked of it: {said}"
    );
}

/// The app `scope` 's row in the review the Agents tab shows now.
fn listed_app(session: &Session, scope: &str) -> settings::AccessApp {
    shown_review(session)
        .apps
        .into_iter()
        .find(|row| row.scope == scope)
        .expect("the review lists the app")
}

/// The answer the review shows for changes in `app` (`allow`, `ask` or `deny`), and whether the
/// agent's bound sets the app's answers.
fn changes_answer(session: &Session, app: &str) -> (String, bool) {
    let row = listed_app(session, &format!("app:{app}"));
    let line = row
        .kinds
        .iter()
        .find(|line| line.kind == "change")
        .expect("the app's line for changes");
    (line.answer.clone(), row.customised)
}

/// The answers the workspace's policy keeps for `agent`.
fn answers_of(session: &Session, agent: &str) -> Vec<tilo_action_policy::Grant> {
    // The person the sheet acts as is the session's own, read from its device's certificate.
    let person = tilo_session::identity::own_person(&Options::default());
    session.handle().read(|tree| {
        let workspace = tree.active_workspace().expect("a workspace");
        workspace
            .policy
            .grants
            .iter()
            .filter(|grant| {
                tilo_action_policy::agent_answers::is_answer(grant)
                    && grant.grantee == tilo_action_policy::Grantee::agent(agent, person.as_str())
            })
            .cloned()
            .collect()
    })
}
