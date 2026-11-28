//! The agents each workspace keeps, as its own record names them.
//! An agent works in a workspace because Chat's record of the workspace's agents
//! ([`tilo_app::tilo_workspace_agent`]) names it and names the person who keeps it. That record is
//! the agent's admission: the session reads it every pass, as the person sitting here, and the
//! broker admits an agent's session only for the person the record names
//! ([`tilo_broker_core::services::AgentRoster`]). Nothing here keeps state of its own beyond the
//! record this device has open: who works here is the record's.
//! The MCP server adds a member to that record between two passes, and tells its client it may
//! join at once: the member it added is listed for the broker there
//! ([`crate::Shared::mcp_member`]) before anyone is told to join as it, and a pass that cannot
//! read the record keeps that listing.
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
use tilo_session_core::desktop::workspace_settings::agent_access;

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
    /// List `agent` in `workspace` for the broker, as the workspace's record names it: the member
    /// the MCP server just answered for, which the broker reads before the pass that reads the
    /// record again.
    pub(crate) fn list(&self, workspace: &str, agent: tilo_broker_core::services::ListedAgent) {
        if let Ok(mut held) = self.listed.lock() {
            let listed = held.entry(workspace.to_owned()).or_default();
            match listed.iter_mut().find(|kept| kept.id == agent.id) {
                Some(kept) => *kept = agent,
                None => listed.push(agent),
            }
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
                    spend.retain(|(held, _), _| held != workspace);
                    continue;
                }
                // Not readable this pass: what it named stays listed.
                Held::Unknown => continue,
                Held::Open(record) => record,
            };
            let state = record.get();
            spend.retain(|(held, _), _| held != workspace);
            let mut named = Vec::new();
            // Every agent the workspace's list names, retired ones too: a retired agent takes
            // no work, but what it said before it retired is still read by its name.
            for agent in state
                .agents
                .iter()
                .filter(|agent| !agent.name.trim().is_empty())
            {
                every.push(Listed {
                    workspace: workspace.clone(),
                    member: agent.member(),
                    name: agent.name.clone(),
                    avatar: agent.avatar.clone(),
                    retired: !agent.is_active(),
                });
                if !agent.is_active() {
                    continue;
                }
                named.push(tilo_broker_core::services::ListedAgent {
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
            listed.insert(workspace.clone(), named);
        }
        if let Ok(mut held) = self.roster.listed.lock() {
            *held = listed;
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

    /// The person's agent member for the MCP client `client` in `workspace`, by id and by the name
    /// the workspace calls it, as the MCP server
    /// admits a connection ([`crate::mcp_server::Members`]): the one the workspace's record of its
    /// agents lists, else a new one ([`crate::workspace_settings::Feeding::mcp_agent`]), listed
    /// for the broker as the record names it. A `preset` the person chose on the card admitting a
    /// client the workspace did not know is written into the workspace for the agent, as their own
    /// answers, so its calls are decided by them from its first one. The server tells the
    /// connection it may join on this answer, and the connection joins the broker on a thread of
    /// its own, at once — before any pass reads the record again — so the member is listed here,
    /// from what the record said.
    ///
    /// # Errors
    /// The member could not be found or added: the client is refused here, told so, and not at its
    /// join.
    pub(crate) fn mcp_member(
        &self,
        workspace: &str,
        client: &str,
        preset: Option<agent_access::Preset>,
    ) -> Result<(String, String), String> {
        let (agent, name) = self
            .workspace_settings_feed()
            .mcp_agent(workspace, client, preset)?;
        self.agents.roster().list(
            workspace,
            tilo_broker_core::services::ListedAgent {
                avatar: None,
                id: agent.clone(),
                name: name.clone(),
                acts_for: self.person.clone(),
            },
        );
        Ok((agent, name))
    }

    /// The agent the person already keeps for the MCP client `client` in `workspace`, with the
    /// answers the workspace holds for it, one per kind of action: what the card admitting it
    /// again says it may do now. `None` for a client the workspace has not admitted, which is
    /// asked what it joins as.
    #[cfg(target_os = "linux")]
    pub(crate) fn mcp_known(
        &self,
        workspace: &str,
        client: &str,
    ) -> Option<(String, [tilo_action_policy::Answer; 3])> {
        self.workspace_settings_feed().mcp_known(workspace, client)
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
        let record = self.record().ok_or_else(|| ApiError::Unavailable {
            code: "unavailable".to_owned(),
            reason: "the workspace's agents are not read here now".to_owned(),
        })?;
        // The arguments are bound here first, so a call that cannot bind says why before it
        // reaches the daemon.
        tilo_resource::resource::build_action::<Record>(
            action,
            arguments,
            tilo_resource::origin_now_ms(),
        )
        .map_err(ApiError::InvalidArguments)?;
        record
            .invoke_as(invoker, action, arguments.clone())
            .map_err(ApiError::Failed)?;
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
    /// The MCP client whose agent the person approves.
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

    /// The MCP server tells a connection it may join as soon as the session answers it the
    /// person's agent member for its client, and the connection joins the broker on a thread of
    /// its own, at once. So the answer itself lists the member where the broker reads who works in
    /// the workspace: a member added to the workspace's list is the person's in the broker's
    /// roster when the call returns, with no pass of the session in between. On a machine no agent
    /// worked on, that is the first client the person approves.
    #[test]
    fn a_clients_agent_member_is_listed_when_the_mcp_server_answers() {
        let _settled = tilo_ui_base::motion::testing::settled();
        let _home = tilo_test_env::TestHome::new().expect("a home");
        let state = tempfile::tempdir().expect("a state directory");
        let daemon = TestDaemon::start();
        let workspace = WorkspaceId::parse(STUDIO).expect("a workspace id");
        daemon.found(workspace, "Studio");
        let person = hex::encode(daemon.certificate().user_public_key);
        let session = session(state.path(), &daemon);
        let roster = session.shared.agents.roster();
        assert!(
            roster.listed(STUDIO).is_empty(),
            "nobody set an agent up in this workspace yet"
        );

        // Before any pass: what the MCP server answers is all the broker has when the connection
        // joins.
        let (member, name) = session
            .shared
            .mcp_member(STUDIO, CLIENT, None)
            .expect("the person's agent member for the client is added");
        let listed = roster.listed(STUDIO);
        assert_eq!(listed.len(), 1, "one member for the client: {listed:?}");
        assert_eq!(listed[0].id, member);
        assert_eq!(
            listed[0].acts_for, person,
            "the broker lists the member {member} as the person's before its client is told it may \
             join"
        );
        assert_eq!(
            name, CLIENT,
            "the workspace names the member for its client"
        );

        // The same client again is the same member, found and still listed: no second one.
        assert_eq!(
            session.shared.mcp_member(STUDIO, CLIENT, None),
            Ok((member.clone(), name))
        );
        assert_eq!(
            roster.listed(STUDIO).len(),
            1,
            "one member for the client, whichever connection it comes in on"
        );
        let recorded = held(&daemon, STUDIO);
        assert_eq!(
            recorded.len(),
            1,
            "the workspace's list holds one: {recorded:?}"
        );
        assert_eq!(recorded[0].0, member);
        assert_eq!(recorded[0].2.as_deref(), Some(CLIENT));

        // The passes that follow read the list again and keep the one listing: the member the MCP
        // server answered for stays the broker's, and no second row for it appears.
        tilo_test_env::wait_until("the workspace's list is read again", || {
            session.shared.feed_agents();
            roster.listed(STUDIO).len() == 1
        });
        let listed = roster.listed(STUDIO);
        assert_eq!(listed.len(), 1, "one member after the pass: {listed:?}");
        assert_eq!(listed[0].id, member);
        assert_eq!(listed[0].acts_for, person);
        assert_eq!(
            held(&daemon, STUDIO).len(),
            1,
            "and one agent in the workspace's list"
        );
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
        let _home = tilo_test_env::TestHome::new().expect("a home");
        let state = tempfile::tempdir().expect("a state directory");
        let daemon = TestDaemon::start();
        daemon.found(
            WorkspaceId::parse(STUDIO).expect("a workspace id"),
            "Studio",
        );
        let person = hex::encode(daemon.certificate().user_public_key);
        let session = session(state.path(), &daemon);
        assert!(
            session.shared.mcp_known(STUDIO, CLIENT).is_none(),
            "the workspace keeps no agent for this client yet, so the card asks what it joins as"
        );

        let (member, _name) = session
            .shared
            .mcp_member(STUDIO, CLIENT, Some(Preset::Observer))
            .expect("the client is admitted as its own agent");
        // The person's answers are the workspace's own, written through its governance: they land
        // on a pass after the workspace took them.
        tilo_test_env::wait_until("the person's answers land in the workspace", || {
            session.shared.landings.land();
            session
                .shared
                .mcp_known(STUDIO, CLIENT)
                .is_some_and(|(known, answers)| {
                    known == member && answers == Preset::Observer.answers()
                })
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

    /// The agent card the shell draws lists the sessions `session:agents` publishes, and its Stop
    /// ends one: a session the person admitted is on the card while it works, and the press takes
    /// it off.
    #[test]
    fn the_agents_card_lists_a_session_and_stopping_it_ends_it() {
        use tilo_mcp::session_api::Consent;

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
        let agents = std::sync::Arc::clone(&session.shared.agent_sessions);

        // A client connects at the session's MCP server, and the person admits it as the agent
        // they keep for it: what `session:agents` then lists, and the card draws.
        let agent_session = agents.joining(None);
        let consent = Consent::Admit {
            workspace: STUDIO.to_owned(),
            agent: "agent-member:scout".to_owned(),
            person,
            name: "Claude Code".to_owned(),
        };
        agents.admit(&agent_session, &consent, CLIENT, "Studio");
        let listed = agents.readings();
        assert_eq!(listed.len(), 1, "the card shows it: {listed:?}");
        assert_eq!(listed[0].key, agent_session.0);
        assert_eq!(listed[0].name, "Claude Code");
        assert_eq!(listed[0].state, "running");
        assert_eq!(listed[0].doing, "Studio");

        // The card's Stop, as `session:agents` publishes it: the session ends and leaves the list.
        assert!(
            agents.stop(&agent_session),
            "the person's Stop ends the session"
        );
        assert!(agents.readings().is_empty(), "and takes it off the card");
    }
}
