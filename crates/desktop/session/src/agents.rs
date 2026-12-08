//! The agents each workspace keeps, as its own record names them.
//! An agent works in a workspace because Chat's record of the workspace's agents
//! ([`tilo_app::tilo_workspace_agent`]) names it and names the person who keeps it. That record is
//! the agent's admission: the session reads it every pass, as the person sitting here, and the
//! broker admits an agent's session only for the person the record names
//! ([`tilo_broker_core::services::AgentRoster`]). Nothing here keeps state of its own beyond the
//! record this device has open: who works here is the record's.
//! The agents the person here keeps ([`Kept`]) are whom what they type is handed to. Their turns
//! are worked by the workspace's agent engine, which this device's workspace service runs.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value};
use tilo_actions::{ActionAddress, ActionInvoker, ApiError, ResourceSpec};
use tilo_app::tilo_workspace_agent::{KIND, OWNER, WorkspaceAgents as Record};
use tilo_service::{Service, Started};
use tilo_session_core::desktop::state::DesktopHandle;

use crate::followed_resource::FollowedResource;

/// An agent the person sitting here keeps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Kept {
    /// The workspace whose record names it.
    pub workspace: String,
    /// The member it is: its id, of the person here.
    pub member: tilo_member_types::MemberId,
    /// Its name, as people read it.
    pub name: String,
}

pub(crate) use crate::search::ListedAgent as Listed;

/// Who keeps each of the workspaces' agents, and what each may spend today,
/// as the session last read their records: every pass, and when its MCP server added a member.
#[derive(Default)]
pub(crate) struct Roster {
    listed: Mutex<BTreeMap<String, Vec<tilo_broker_core::services::ListedAgent>>>,
    /// Every agent each workspace's list names, by workspace, paused and retired ones too: whom
    /// history names a change by, long after the agent stopped working.
    named: Mutex<BTreeMap<String, Vec<Listed>>>,
    /// What each agent may spend today and has, by workspace and agent: what a run of its is
    /// admitted with.
    spend: Mutex<BTreeMap<(String, String), runtime_collab::AgentSpend>>,
    /// Woken whenever the listing was read again: what the device's daemon follows it by.
    changed: tokio::sync::Notify,
}

impl tilo_broker_core::services::AgentRoster for Roster {
    fn listed(&self, workspace: &str) -> Vec<tilo_broker_core::services::ListedAgent> {
        self.listed
            .lock()
            .ok()
            .and_then(|listed| listed.get(workspace).cloned())
            .unwrap_or_default()
    }

    fn spend(&self, workspace: &str, agent: &str) -> Option<runtime_collab::AgentSpend> {
        self.spend
            .lock()
            .ok()?
            .get(&(workspace.to_owned(), agent.to_owned()))
            .cloned()
    }
}

impl Roster {
    /// List `agent` in `workspace`, as a pass that read the workspace's record would.
    #[cfg(test)]
    pub(crate) fn list(&self, workspace: &str, agent: tilo_broker_core::services::ListedAgent) {
        if let Ok(mut listed) = self.listed.lock() {
            listed.entry(workspace.to_owned()).or_default().push(agent);
        }
        self.changed.notify_waiters();
    }

    /// Every agent listed, with what it may spend, as the device's daemon is handed them.
    pub(crate) fn seat_agents(&self) -> Vec<tilo_app_host::seat::SeatAgent> {
        let listed = self
            .listed
            .lock()
            .map(|held| held.clone())
            .unwrap_or_default();
        let spend = self
            .spend
            .lock()
            .map(|held| held.clone())
            .unwrap_or_default();
        listed
            .into_iter()
            .flat_map(|(workspace, agents)| {
                agents
                    .into_iter()
                    .map(move |agent| (workspace.clone(), agent))
            })
            .map(|(workspace, agent)| tilo_app_host::seat::SeatAgent {
                spend: spend.get(&(workspace.clone(), agent.id.clone())).cloned(),
                workspace,
                id: agent.id,
                name: agent.name,
                avatar: agent.avatar,
                acts_for: agent.acts_for,
            })
            .collect()
    }

    /// Every agent `workspace`'s list names, as last read, retired ones included: who a change
    /// in its history was made by.
    pub(crate) fn named(&self, workspace: &str) -> Vec<Listed> {
        self.named
            .lock()
            .ok()
            .and_then(|named| named.get(workspace).cloned())
            .unwrap_or_default()
    }

    /// Once the listing is read again.
    pub(crate) fn moved(&self) -> tokio::sync::futures::Notified<'_> {
        self.changed.notified()
    }
}

/// The workspaces' agents, read from each workspace's record of them.
pub(crate) struct Agents {
    roster: Arc<Roster>,
    /// The device's daemon, where each workspace's list of its agents is read.
    daemon: tilo_session_client::daemon_documents::DaemonShell,
    /// Wakes the session's loop when a list moved.
    wake: tilo_service::Wake,
    /// Each workspace's list of its agents, followed here.
    open: RefCell<BTreeMap<String, FollowedResource<Record>>>,
}

/// What a workspace's list of its agents is to a reader this pass.
enum Held {
    /// The workspace has no list of its agents: this reads one, never writes one.
    None,
    /// It is not read yet: what it says is not known this pass.
    Unknown,
    Open(FollowedResource<Record>),
}

impl Agents {
    /// The workspaces' agents, read at the device's `daemon`, waking the session's loop through
    /// `wake` when a list moved.
    pub(crate) fn new(
        daemon: tilo_session_client::daemon_documents::DaemonShell,
        wake: tilo_service::Wake,
    ) -> Self {
        Self {
            roster: Arc::default(),
            daemon,
            wake,
            open: RefCell::default(),
        }
    }

    /// Who keeps each workspace's agents, as the broker reads them.
    pub(crate) fn roster(&self) -> Arc<Roster> {
        Arc::clone(&self.roster)
    }

    /// Read each workspace's agents record as `person` , hand who keeps each agent to the broker,
    /// and answer the agents `person` keeps beside every agent each workspace lists, whoever
    /// keeps it.
    pub(crate) fn feed(&self, person: &str, workspaces: &[String]) -> (Vec<Kept>, Vec<Listed>) {
        let day = tilo_ui_base::clock::today().to_string();
        // Who keeps each agent, as the broker reads them, started from what it read last: a
        // workspace whose record cannot be read this pass keeps its listing, so a read that
        // failed never says an agent it named before is gone.
        let mut listed: BTreeMap<String, Vec<tilo_broker_core::services::ListedAgent>> = self
            .roster
            .listed
            .lock()
            .map(|held| held.clone())
            .unwrap_or_default();
        listed.retain(|workspace, _| workspaces.iter().any(|held| held == workspace));
        let mut named: BTreeMap<String, Vec<Listed>> = self
            .roster
            .named
            .lock()
            .map(|held| held.clone())
            .unwrap_or_default();
        named.retain(|workspace, _| workspaces.iter().any(|held| held == workspace));
        // What each agent may spend, kept the same way: a workspace read this pass replaces it.
        let mut spend: BTreeMap<(String, String), runtime_collab::AgentSpend> = self
            .roster
            .spend
            .lock()
            .map(|held| held.clone())
            .unwrap_or_default();
        spend.retain(|(workspace, _), _| workspaces.iter().any(|held| held == workspace));
        let mut kept = Vec::new();
        let mut every = Vec::new();
        for workspace in workspaces {
            let record = match self.record(workspace, person) {
                Held::None => {
                    listed.remove(workspace);
                    named.remove(workspace);
                    spend.retain(|(held, _), _| held != workspace);
                    continue;
                }
                // Not readable this pass: what it named stays listed.
                Held::Unknown => continue,
                Held::Open(record) => record,
            };
            let state = record.get();
            spend.retain(|(held, _), _| held != workspace);
            let mut active = Vec::new();
            let mut ever = Vec::new();
            // Every agent the workspace's list names, retired ones too: a retired agent takes
            // no work, but what it said before it retired is still read by its name.
            for agent in state
                .agents
                .iter()
                .filter(|agent| !agent.name.trim().is_empty())
            {
                ever.push(Listed {
                    workspace: workspace.clone(),
                    member: agent.member(),
                    name: agent.name.clone(),
                    avatar: agent.avatar.clone(),
                    retired: !agent.is_active(),
                });
                if !agent.is_active() {
                    continue;
                }
                active.push(tilo_broker_core::services::ListedAgent {
                    id: agent.id.0.clone(),
                    name: agent.name.clone(),
                    avatar: agent.avatar.clone(),
                    acts_for: agent.acts_for.clone(),
                });
                spend.insert(
                    (workspace.clone(), agent.id.0.clone()),
                    runtime_collab::AgentSpend {
                        day: day.clone(),
                        limit_micros: agent.spend_limit_micros,
                        spent_micros: agent.spent_on(&day),
                    },
                );
                // An MCP agent connects on its own: what the person types goes to the others.
                if agent.mcp_client.is_none() && agent.acts_for == person {
                    kept.push(Kept {
                        workspace: workspace.clone(),
                        member: agent.member(),
                        name: agent.name.clone(),
                    });
                }
            }
            listed.insert(workspace.clone(), active);
            every.extend(ever.iter().cloned());
            named.insert(workspace.clone(), ever);
        }
        if let Ok(mut held) = self.roster.listed.lock() {
            *held = listed;
        }
        if let Ok(mut held) = self.roster.named.lock() {
            *held = named;
        }
        if let Ok(mut held) = self.roster.spend.lock() {
            *held = spend;
        }
        self.roster.changed.notify_waiters();
        (kept, every)
    }

    /// The workspace's own agent in `workspace`, as `(member, name)`, read as `person`: the one no MCP
    /// client connects as that the record lists first, by its own order — the agent the canvas
    /// asks (shell.md §8.1). `None` where the workspace has none.
    pub(crate) fn assistant(
        &self,
        workspace: &str,
        person: &str,
    ) -> Option<(tilo_member_types::MemberId, String)> {
        let Held::Open(record) = self.record(workspace, person) else {
            return None;
        };
        let state = record.get();
        state
            .made_by_people()
            .find(|agent| agent.mcp_client.is_none())
            .map(|agent| (agent.member(), agent.name.clone()))
    }

    /// The workspace's list of its agents, followed here where it is not, and read as it stands now: a workspace that keeps none is given none, so one nobody
    /// set an agent up in costs no list.
    fn record(&self, workspace: &str, person: &str) -> Held {
        let followed = self.followed(workspace, person);
        match followed.held() {
            Some(true) => Held::Open(followed),
            Some(false) => Held::None,
            None => Held::Unknown,
        }
    }

    /// The workspace's list of its agents, followed here where it is not. Its first state while the workspace keeps none: what the session publishes of it,
    /// and what the workspace founds when an app first changes it.
    pub(crate) fn followed(&self, workspace: &str, person: &str) -> FollowedResource<Record> {
        let mut open = self.open.borrow_mut();
        let followed = open.entry(workspace.to_owned()).or_insert_with(|| {
            FollowedResource::follow(
                &self.daemon,
                (workspace, OWNER, &collab_types::workspace_document_id(KIND)),
                person,
                Arc::clone(&self.wake),
            )
        });
        // A write to it (the MCP server's, the person's Settings') reaches the follow, which
        // wakes the session to read it: a pass asks the daemon for nothing, so an idle session
        // keeps the broker asleep.
        followed.clone()
    }
}

impl crate::Shared {
    /// Feed the agents every pass what their work is decided against: every workspace with the
    /// grants its people gave. Who keeps each workspace's agents
    /// is read from the workspace's own record of them, as the broker admits an agent's session on,
    /// and its actions are admitted as the grants of the person it acts for say.
    pub(crate) fn feed_agents(&self) {
        let workspaces: Vec<String> = self.handle.read(|tree| {
            tree.workspaces
                .iter()
                .map(|held| held.id().to_string())
                .collect()
        });
        let (kept, listed) = self.agents.feed(&self.person, &workspaces);
        self.search.set_kept_agents(&kept);
        self.search.set_listed_agents(&listed);
        // A turn the person asked on the canvas stands where they asked once Chat's record holds
        // the agent's answer to the message Chat posted for the ask (canvas.md §3).
        if self.layout.borrow().awaits_turns() {
            let services = self.services.borrow();
            self.layout.borrow_mut().stand_asked(
                &|sent| {
                    let message = self.sends.posted(sent)?;
                    crate::asked_turns::asked_turn(&services, &message)
                },
                tilo_session_core::layout::Busy::default(),
            );
        }
    }
}

/// Who a request typed in a workspace goes to: the agent the person keeps there, and a new one —
/// named as the workspace names its agent — where they keep none. Text typed on the canvas that
/// asks and search's row that hands an agent a request both send to it (shell.md §8.1).
pub(crate) fn agent_recipient(
    kept: Option<(tilo_member_types::MemberId, String)>,
) -> ui::floating_surface::Recipient {
    use ui::floating_surface::{Recipient, RecipientKind};
    match kept {
        Some((member, name)) => Recipient::found(
            RecipientKind::Agent,
            crate::search::recipient_id(&member),
            name,
        ),
        None => Recipient::new_agent(crate::i18n::t("session-agent-name")),
    }
}

/// The resource the workspace's agents are published as: the record's own fields and the verbs
/// it declares, which a view of another language reads and calls as the workspace's app does.
pub(crate) const RESOURCE: &str = "workspace:tilo.workspace.agent";
/// The label a reader sees for it.
const LABEL: &str = "Agents";

/// The workspace's agents, as this session publishes them: the workspace in front's record as a
/// reading, its verbs the record's own, answered here for a tilolang view of any app of the
/// workspace, an agent and a script.
pub(crate) struct Served {
    /// The workspaces' lists of their agents, followed through the session's one read.
    agents: Rc<Agents>,
    /// The layout, where the workspace in front and its grants are read.
    handle: DesktopHandle,
    /// Who sits here: whose grants are read.
    person: String,
    /// The resource published last, and the reading it was built at.
    published: RefCell<Option<(u64, ResourceSpec)>>,
    /// The reading last published, so a move is told once.
    seen: Cell<u64>,
}

impl Served {
    /// The workspace's agents as `person` sees them wherever `handle` says they are, waking the
    /// session's loop when the workspace's list of them moves.
    pub(crate) fn new(agents: Rc<Agents>, handle: DesktopHandle, person: &str) -> Self {
        Self {
            agents,
            handle,
            person: person.to_owned(),
            published: RefCell::new(None),
            seen: Cell::new(0),
        }
    }

    /// The workspace in front.
    fn workspace(&self) -> Option<String> {
        self.handle
            .read(|tree| tree.active_workspace().map(|held| held.id().to_string()))
    }

    /// The workspace's record of its agents, followed here: its first state while the workspace
    /// keeps none.
    fn record(&self) -> Option<FollowedResource<Record>> {
        let workspace = self.workspace()?;
        Some(self.agents.followed(&workspace, &self.person))
    }

    /// What the record reads as now: its agents, each with its name, who it acts for, its model,
    /// what it spent and, for a sub-agent, what it was started for and how it stands.
    fn reading(&self) -> Option<Value> {
        let record = self.record()?;
        Some(tilo_resource::read::reading::<Record>(&*record.get()))
    }

    /// The reading as the record's resource publishes it: its actions, each the record's own.
    fn resource(&self) -> ResourceSpec {
        let Some(record) = self.record() else {
            return tilo_resource::resource::unreadable_parts::<Record>(
                RESOURCE,
                LABEL,
                "the workspace's agents are not read here now",
            );
        };
        let revision = record.revision();
        if let Some((at, published)) = self.published.borrow().as_ref()
            && *at == revision
        {
            return published.clone();
        }
        let published = tilo_resource::publish::<Record>(RESOURCE, LABEL, &*record.get());
        *self.published.borrow_mut() = Some((revision, published.clone()));
        published
    }

    /// Carry out `action` on the record as `invoker`.
    fn act(
        &self,
        invoker: &ActionInvoker,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        let address = ActionAddress::new(resource, action);
        if resource != RESOURCE {
            return Err(ApiError::Unknown(address));
        }
        let (Some(workspace), Some(record)) = (self.workspace(), self.record()) else {
            return Err(ApiError::Unavailable {
                code: "unavailable".to_owned(),
                reason: "the workspace's agents are not read here now".to_owned(),
            });
        };
        // The arguments are bound here first, so a call that cannot bind says why before it
        // reaches the daemon.
        tilo_resource::resource::build_action::<Record>(
            action,
            arguments,
            tilo_resource::origin_now_ms(),
        )
        .map_err(ApiError::InvalidArguments)?;
        // The record changes only through the workspace's own actions on it, decided there by
        // its grants, as the Agents tab asks for them.
        let change =
            crate::workspace_settings::agents::AgentsChange::of_action(action, arguments.clone());
        let request = crate::workspace_settings::agents::governance_request(
            &workspace,
            change,
            Some(invoker.clone()),
        );
        // Asked of the workspace's service on the link, never from the session's loop: the tab
        // reads the change on the pass the follow next sees it, and a refusal is said in the log.
        let daemon = self.agents.daemon.clone();
        let message = tilo_actions::remote::RemoteActionMessage::Invoke(request);
        if tilo_session_client::daemon_documents::on_the_loop() {
            let runtime = daemon.runtime().clone();
            runtime.spawn(async move {
                if let Err(refusal) = daemon.dispatch(None, &message).await {
                    tracing::warn!(%refusal, "an agent's change was refused");
                }
            });
            record.changed();
            return Ok(Started::Done(tilo_actions::ActionOutput::default()));
        }
        // A caller off the loop — a test, or a part of the session on a thread of its own — is
        // answered once the workspace made the change, as the followed resources are: what it
        // reads next is the list's, not what the daemon held before the change.
        let call = tilo_session_client::daemon_documents::action_call(None, &message)
            .map_err(ApiError::Failed)?;
        let answered = daemon.act_blocking(call).map_err(ApiError::Failed)?;
        tilo_session_client::daemon_documents::action_value(answered).map_err(ApiError::Failed)?;
        record.changed();
        Ok(Started::Done(tilo_actions::ActionOutput::default()))
    }
}

impl Service for Served {
    fn resources(&self) -> Vec<ResourceSpec> {
        vec![self.resource()]
    }

    fn read(&self, resource: &str) -> Option<Value> {
        (resource == RESOURCE).then(|| {
            self.reading().unwrap_or_else(|| {
                // A workspace no one set an agent up in reads as none: a view reads its agents
                // as absent rather than failing on one, and the way to make the first stands.
                Value::Object(Map::from_iter([(
                    "agents".to_owned(),
                    Value::Array(Vec::new()),
                )]))
            })
        })
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        let invoker = ActionInvoker::member(tilo_actions::MemberId::person(self.person.clone()));
        self.act(&invoker, resource, action, arguments)
    }

    fn invoke_as(
        &mut self,
        invoker: &ActionInvoker,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        self.act(invoker, resource, action, arguments)
    }

    /// Whose changes the workspace's list of agents is: the person sitting here, through
    /// whichever app asked.
    fn person_at_this_device(&self) -> Option<&str> {
        Some(&self.person)
    }

    /// What moved in the record, from this device or another: the reading is published again.
    fn poll(&mut self) -> bool {
        let Some(record) = self.record() else {
            return false;
        };
        let revision = record.revision();
        let was = self.seen.replace(revision);
        was != revision
    }
}

#[cfg(test)]
mod tests {
    use tilo_broker_core::services::AgentRoster as _;
    use tilo_desktop_model::{Layout, Workspace, WorkspaceId};

    use super::*;
    use crate::daemon_fixture::TestDaemon;

    /// The workspace the person works in, where nobody set an agent up yet.
    const STUDIO: &str = "8b0e8f5e-6c1f-4f4e-9d4a-1f2e3d4c5b6a";
    /// The program an agent session is of.
    const CLIENT: &str = "claude-code";

    /// A headless session at the daemon `daemon`, its tree one workspace of the person's: the
    /// workspace's list of its agents is read and changed there, as a desktop's is.
    fn session(state: &std::path::Path, daemon: &TestDaemon) -> crate::Session {
        let person = hex::encode(daemon.certificate().user_public_key);
        let session = crate::Session::headless(
            crate::Options {
                person: person.clone(),
                presentation: ui::headless::fixture_runner_inputs,
                collab: false,
                state: Some(state.to_path_buf()),
                shell_link: Some(daemon.shell_link()),
                ..crate::Options::default()
            },
            &[tilo_compositor::OutputConfig::new("HEADLESS-1", 1280, 800)],
        )
        .expect("a session");
        let mut studio = Workspace::new(
            WorkspaceId::parse(STUDIO).expect("a workspace id"),
            "Studio",
        );
        studio.policy.set_owner(person);
        session.handle().replace_tree(Layout {
            active: studio.id(),
            workspaces: vec![studio],
            ..Layout::default()
        });
        session
    }

    /// The id, name and MCP client of every agent the workspace's list holds at `daemon`.
    fn held(daemon: &TestDaemon, workspace: &str) -> Vec<(String, String, Option<String>)> {
        let record = collab_types::workspace_document_id(KIND);
        let Some(bytes) = tilo_rt::app()
            .block_on(
                daemon
                    .workspaces()
                    .resource_document(workspace, OWNER, &record),
            )
            .expect("the session's runtime runs the read")
            .expect("the daemon reads the workspace")
        else {
            return Vec::new();
        };
        let doc = automerge::AutoCommit::load(&bytes).expect("a document");
        let reader = tilo_resource::Reader::<Record>::read(&doc).expect("the list of agents reads");
        reader
            .state()
            .agents
            .iter()
            .map(|agent| {
                (
                    agent.id.0.clone(),
                    agent.name.clone(),
                    agent.mcp_client.clone(),
                )
            })
            .collect()
    }

    /// A client the workspace does not know joins as the preset the person chose on the card: the
    /// workspace keeps those answers for the agent through its governance, a card admitting it
    /// again says what they are, and the calls it decides are the person's — an Observer's write is
    /// refused. What each preset's answers decide is proven in `crates/core/action-policy`.
    #[test]
    fn a_client_the_workspace_does_not_know_joins_as_the_preset_the_person_chose() {
        use tilo_action_policy::agent_answers::Preset;
        use tilo_action_policy::{Answer, Authority, Context, TreePath};
        use tilo_action_types::ActionKind;

        let _settled = tilo_ui_base::motion::testing::settled();
        let mut home = tilo_test_env::TestHome::new().expect("a home");
        let state = tempfile::tempdir().expect("a state directory");
        let daemon = TestDaemon::start();
        // The session is this device's, so it sees the workspaces its daemon holds.
        daemon.serve_identity(&mut home);
        daemon.found(
            WorkspaceId::parse(STUDIO).expect("a workspace id"),
            "Studio",
        );
        let person = hex::encode(daemon.certificate().user_public_key);
        let mut session = session(state.path(), &daemon);
        let member =
            tilo_actions::remote::device_agent_id(&daemon.certificate().user_public_key, CLIENT);
        assert!(
            session
                .shared
                .workspace_settings_feed()
                .agent_answers(STUDIO, &member)
                .is_none(),
            "the workspace keeps no answers for this agent yet, so the card asks what it joins as"
        );

        // The person admits the agent once this device holds the workspace's governance, as a
        // device does once its daemon published the workspace.
        let view = session
            .shared
            .view
            .clone()
            .expect("the session sees its daemon's workspaces");
        tilo_test_env::wait_until("the workspace's governance reaches this device", || {
            view.policy(STUDIO).is_ok()
        });
        session.shared.workspace_settings_feed().admit_as(
            STUDIO,
            (&member, CLIENT),
            Preset::Observer,
        );
        // The person's answers are the workspace's own, written through its governance: they land
        // on a pass after the workspace took them.
        // The session runs on while the workspace takes them, as a desktop does.
        tilo_test_env::wait_until("the person's answers land in the workspace", || {
            session
                .step(std::time::Duration::from_millis(10))
                .expect("the session steps");
            session.shared.landings.land();
            session
                .shared
                .workspace_settings_feed()
                .agent_answers(STUDIO, &member)
                == Some(Preset::Observer.answers())
        });

        // What the workspace decides its agent's calls by, from the policy it holds now.
        let workspace = session
            .shared
            .handle
            .read(|tree| {
                tree.workspaces
                    .iter()
                    .find(|held| held.id().to_string() == STUDIO)
                    .cloned()
            })
            .expect("the workspace is on the shell");
        let authority = Authority::person(workspace.policy.party_of_agent(&member, &person));
        let call = |action: &str, kind: ActionKind| {
            let node = TreePath::workspace(&workspace.policy.workspace)
                .app("so.tilo.mail")
                .kind("mail.mailbox")
                .resource("inbox")
                .action(action);
            authority.decide(&node, kind, &Context::at(1_000)).answer
        };
        assert_eq!(call("list", ActionKind::Read), Answer::Allow);
        assert_eq!(
            call("archive", ActionKind::Undoable),
            Answer::Deny,
            "an observer's write is refused"
        );
        assert_eq!(call("send_message", ActionKind::Outside), Answer::Deny);
    }

    /// An agent's persona, made and pictured through the record's own actions, reaches the
    /// names the broker hands a window: its name and its picture are what an author's face
    /// draws, wherever the workspace shows that agent.
    #[test]
    fn an_agents_persona_is_what_the_member_list_names_and_pictures_it_by() {
        /// A picture a persona may carry: a 1-by-1 PNG.
        const PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAMAAAAoyzS7AAAAA1BMVEX///+nxBvIAAAAAXRSTlMAQObYZgAAAAxJREFUeNoBgAEAAP//AwABWgH+AAAAAElFTkSuQmCC";

        let _settled = tilo_ui_base::motion::testing::settled();
        let _home = tilo_test_env::TestHome::new().expect("a home");
        let state = tempfile::tempdir().expect("a state directory");
        let daemon = TestDaemon::start();
        daemon.found(
            WorkspaceId::parse(STUDIO).expect("a workspace id"),
            "Studio",
        );
        let session = session(state.path(), &daemon);
        let person = hex::encode(daemon.certificate().user_public_key);
        let workspace = session
            .handle()
            .read(Clone::clone)
            .workspaces
            .into_iter()
            .find(|workspace| workspace.id().to_string() == STUDIO)
            .expect("the workspace in front");

        let roster = session.shared.agents.roster();
        // The Agents tab Settings shows: it makes an agent and pictures it through the
        // workspace's own actions, as the sheet's Add and picture buttons ask.
        let tab = crate::workspace_settings::AgentsTab::new(
            daemon.shell(),
            None,
            std::sync::Arc::new(|| ()),
        );
        // The id the workspace minted is the record's own; this device reads it from the list
        // the tab's Add leaves.
        tab.create(Some(&workspace), &person, ("Scout", None), "")
            .expect("the workspace makes the agent");
        tilo_test_env::wait_until("the workspace's list holds the agent", || {
            session.shared.feed_agents();
            roster.listed(STUDIO).len() == 1
        });
        let listed = roster.listed(STUDIO);
        assert_eq!(listed.len(), 1, "one agent: {listed:?}");
        assert_eq!(listed[0].name, "Scout");
        assert_eq!(listed[0].avatar, None, "she set no picture yet");
        let agent = listed[0].id.clone();

        tab.set_avatar(Some(&workspace), &agent, Some(PNG))
            .expect("the workspace pictures the agent");
        tilo_test_env::wait_until("the list names the picture it wears", || {
            session.shared.feed_agents();
            roster.listed(STUDIO)[0].avatar.as_deref() == Some(PNG)
        });
        let listed = roster.listed(STUDIO);
        assert_eq!(listed[0].name, "Scout", "the persona keeps its name");
        assert_eq!(
            listed[0].avatar.as_deref(),
            Some(PNG),
            "and the picture it wears"
        );
    }

    /// An agent taken out of the workspace works no more, but history still names its changes
    /// by it: the members history reads hold it under its name after it stopped working.
    #[test]
    fn a_taken_out_agent_is_still_named_by_history() {
        let _settled = tilo_ui_base::motion::testing::settled();
        let _home = tilo_test_env::TestHome::new().expect("a home");
        let state = tempfile::tempdir().expect("a state directory");
        let daemon = TestDaemon::start();
        daemon.found(
            WorkspaceId::parse(STUDIO).expect("a workspace id"),
            "Studio",
        );
        let session = session(state.path(), &daemon);
        let person = hex::encode(daemon.certificate().user_public_key);
        let workspace = session
            .handle()
            .read(Clone::clone)
            .workspaces
            .into_iter()
            .find(|workspace| workspace.id().to_string() == STUDIO)
            .expect("the workspace in front");
        let roster = session.shared.agents.roster();
        let tab = crate::workspace_settings::AgentsTab::new(
            daemon.shell(),
            None,
            std::sync::Arc::new(|| ()),
        );
        tab.create(Some(&workspace), &person, ("Scout", None), "")
            .expect("the workspace makes the agent");
        tilo_test_env::wait_until("the workspace's list holds the agent", || {
            session.shared.feed_agents();
            roster.listed(STUDIO).len() == 1
        });
        let agent = roster.listed(STUDIO)[0].id.clone();

        tab.retire(Some(&workspace), &agent)
            .expect("the person takes the agent out");
        tilo_test_env::wait_until("the agent works no more", || {
            session.shared.feed_agents();
            roster.listed(STUDIO).is_empty()
        });
        let named = roster.named(STUDIO);
        assert!(
            named
                .iter()
                .any(|named| named.member.id() == agent && named.name == "Scout" && named.retired),
            "history still names it: {named:?}"
        );
    }

    /// A change told to the workspace answers the action's own value, and a refusal the record
    /// answers is the caller's error: the tab has the id of the agent it made, and says why a
    /// retirement did not happen.
    #[test]
    fn a_change_of_the_agents_record_answers_its_value_and_a_refusal_says_why() {
        let _settled = tilo_ui_base::motion::testing::settled();
        let _home = tilo_test_env::TestHome::new().expect("a home");
        let state = tempfile::tempdir().expect("a state directory");
        let daemon = TestDaemon::start();
        daemon.found(
            WorkspaceId::parse(STUDIO).expect("a workspace id"),
            "Studio",
        );
        let session = session(state.path(), &daemon);
        let person = hex::encode(daemon.certificate().user_public_key);
        let workspace = session
            .handle()
            .read(Clone::clone)
            .workspaces
            .into_iter()
            .find(|workspace| workspace.id().to_string() == STUDIO)
            .expect("the workspace in front");
        let tab = crate::workspace_settings::AgentsTab::new(
            daemon.shell(),
            None,
            std::sync::Arc::new(|| ()),
        );

        let (agent, name) = tab
            .create(Some(&workspace), &person, ("Scout", None), "")
            .expect("the workspace makes the agent");
        assert!(
            !agent.is_empty(),
            "the answer names the agent the record made of {name}"
        );
        let recorded: Vec<String> = held(&daemon, STUDIO)
            .into_iter()
            .map(|(id, ..)| id)
            .collect();
        assert_eq!(
            recorded,
            vec![agent],
            "the value is the id the record holds"
        );

        // The record refuses to retire an agent it does not list, and the tab reads its own
        // words rather than an empty answer.
        let refusal = tab
            .retire(Some(&workspace), "no-such-agent")
            .expect_err("the record refuses a retirement of an agent it does not hold");
        assert!(
            refusal.contains("no-such-agent"),
            "the refusal names what it refused: {refusal:?}"
        );
    }

    /// A view of any app makes the workspace's agent through the resource the session publishes,
    /// as Chat's Create assistant does: the workspace's own action makes it, and its list holds
    /// the agent by the name the view gave.
    #[test]
    fn a_view_makes_the_workspaces_agent_through_the_published_resource() {
        let _settled = tilo_ui_base::motion::testing::settled();
        let _home = tilo_test_env::TestHome::new().expect("a home");
        let state = tempfile::tempdir().expect("a state directory");
        let daemon = TestDaemon::start();
        daemon.found(
            WorkspaceId::parse(STUDIO).expect("a workspace id"),
            "Studio",
        );
        let session = session(state.path(), &daemon);
        let person = hex::encode(daemon.certificate().user_public_key);
        let mut served = Served::new(
            Rc::clone(&session.shared.agents),
            session.handle().clone(),
            &person,
        );

        let invoker = ActionInvoker::member(tilo_actions::MemberId::person(person));
        let asked = Map::from_iter([("name".to_owned(), Value::from("Assistant"))]);
        served
            .invoke_as(&invoker, RESOURCE, "create-agent", &asked)
            .expect("the workspace makes the agent");
        let names: Vec<String> = held(&daemon, STUDIO)
            .into_iter()
            .map(|(_, name, _)| name)
            .collect();
        assert_eq!(names, vec!["Assistant".to_owned()]);
    }

    /// A turn this device's daemon takes is held in the workspace's work, read through the
    /// daemon's own workspaces, for as long as the turn runs, and is let go of when it ends.
    #[test]
    fn a_turn_the_daemon_takes_is_held_until_it_ends() {
        use tilo_workspace_service::work::{Actor, Turn, takes_turn};

        let _settled = tilo_ui_base::motion::testing::settled();
        let _home = tilo_test_env::TestHome::new().expect("a home");
        let state = tempfile::tempdir().expect("a state directory");
        let daemon = TestDaemon::start();
        let workspace = WorkspaceId::parse(STUDIO).expect("a workspace id");
        daemon.found(workspace, "Studio");
        let _session = session(state.path(), &daemon);
        // The person's own automation: the daemon runs the turn as the person whose workspace it
        // hosts, which the daemon's workspaces admit without an agent engine of their own.
        let person = hex::encode(daemon.certificate().user_public_key);
        let device = daemon.certificate().device_public_key;
        let turn = Turn::once(
            "agents.agent:scout#answer",
            serde_json::json!({ "asked": "what changed" }),
        )
        .acting_as(Actor::Person(person));
        let lease = turn.lease();
        let runtime = tilo_rt::try_app().expect("the session's runtime");
        let claim = runtime
            .block_on(takes_turn(daemon.workspaces(), STUDIO, &turn))
            .expect("the session's runtime runs the claim")
            .expect("this device takes the turn");
        assert_eq!(
            runtime
                .block_on(daemon.workspaces().lease_holder(STUDIO, &lease))
                .expect("the session's runtime runs the read")
                .expect("the workspace reads"),
            Some(device),
            "the daemon holds the turn it took, for as long as it runs"
        );

        runtime
            .block_on(claim.release())
            .expect("the session's runtime lets go of the claim");
        assert_eq!(
            runtime
                .block_on(daemon.workspaces().lease_holder(STUDIO, &lease))
                .expect("the session's runtime runs the read")
                .expect("the workspace reads"),
            None,
            "an ended turn is let go of"
        );
    }
}
