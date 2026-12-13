#![expect(
    clippy::future_not_send,
    reason = "the broker's Rc-backed channel handles stay on the test LocalSet"
)]
use super::*;
use crate::certificate_authority::CertificateAuthority;
use crate::policy_clock::{OwnerPolicyClock, PolicyOrigin};
use crate::services::{WorkspaceAuthority, WorkspaceMemberships};
use ed25519_dalek::{Signer as _, SigningKey};
use tilo_action_types::KindSet;
use tilo_actions::ActionDescriptor;
use tilo_broker_core::workspace_commits::{EffectFuture, WorkspaceCommits};
use tilo_peer_state::workspace_membership::WorkspaceMembershipCommand;
use tilo_workspace_service::workspaces::providers::Providers;

use tilo_peer_state::fixture::primary_cert;
#[path = "agent_session_tests.rs"]
mod agent_session;

struct Native {
    owner: tilo_peer_state::owner::DeviceWorkspaces,
    key: SigningKey,
    certificate: tilo_user_identity::DeviceCert,
    origin: PolicyOrigin,
    cached_projection: Mutex<Option<tilo_desktop_model::Layout>>,
    spent_grants: Mutex<Vec<tilo_action_policy::GrantId>>,
    /// The agent sessions going, each with what its person allowed it.
    sessions: Mutex<Vec<(String, crate::services::GoingSession)>>,
    /// The steps each agent session took, as the host was told of them.
    steps: Mutex<Vec<(String, crate::services::AgentStep)>>,
    /// The agents the workspace's record of its agents names.
    listed: Mutex<Vec<crate::services::ListedAgent>>,
}

/// The session the fixture's agent works in.
const SESSION: &str = "so.tilo.session/agent-session/release";
/// The grant admitting the fixture's agent to read the workspace.
const AGENT_GRANT: &str = "agent-member:scribe";
fn workspace_id() -> tilo_desktop_model::WorkspaceId {
    tilo_desktop_model::WorkspaceId::parse(crate::test_support::FIXTURE_WORKSPACE).unwrap()
}
impl crate::services::AgentRoster for Native {
    fn listed(&self, _: &str) -> Vec<crate::services::ListedAgent> {
        self.listed.lock().unwrap().clone()
    }

    fn lists(&self, workspace: &str, agent: &tilo_member_types::MemberId) -> bool {
        let mut granted = false;
        let read = self.with_tree(&mut |tree| {
            granted = crate::services::workspace_in(tree, workspace).is_some_and(|held| {
                held.policy.grants.iter().any(|grant| {
                    grant.node == held.policy.node()
                        && grant.answer == Answer::Allow
                        && grant.grantee.as_member() == Some(agent)
                })
            });
        });
        read.is_ok()
            && (granted
                || self.listed(workspace).iter().any(|listed| {
                    Some((listed.id.as_str(), listed.acts_for.as_str()))
                        == agent.as_agent().map(|(id, person)| (id, person.as_str()))
                }))
    }
}

impl WorkspaceAuthority for Native {
    fn with_tree(&self, read: &mut dyn FnMut(&tilo_desktop_model::Layout)) -> Result<(), String> {
        let tree = WorkspaceAuthority::snapshot(self)?;
        read(&tree);
        Ok(())
    }

    fn snapshot(&self) -> Result<tilo_desktop_model::Layout, String> {
        let cached = self.cached_projection.lock().unwrap().clone();
        if let Some(cached) = cached {
            return Ok(cached);
        }
        self.owner.with_current(workspace_id(), |view| {
            let doc = view
                .peer()
                .admitted_workspace()
                .ok_or("native document unavailable")?;
            let mut workspace =
                tilo_desktop_model::Workspace::new(workspace_id(), "Native execution");
            workspace.policy =
                tilo_peer_state::workspace::policy_of(doc, &workspace_id().to_string());
            workspace
                .policy
                .grants
                .retain(|grant| !self.spent_grants.lock().unwrap().contains(&grant.id));
            let mut tree = tilo_desktop_model::Layout {
                active: workspace.id(),
                ..Default::default()
            };
            tree.workspaces.push(workspace);
            Ok(tree)
        })
    }
}
impl CertificateAuthority for Native {
    fn policy_time(&self) -> Result<Option<crate::policy_clock::PolicyTime>, String> {
        self.origin
            .capture()
            .map(Some)
            .map_err(|error| error.to_string())
    }
    fn authorize(
        &self,
        requested: uuid::Uuid,
        cert: &tilo_user_identity::DeviceCert,
    ) -> Result<(), String> {
        if requested.to_string() != workspace_id().to_string() {
            return Err("foreign workspace".into());
        }
        self.owner.with_current(workspace_id(), |view| {
            if !view.peer().certificates().contains(cert) {
                return Err("certificate removed".into());
            }
            view.peer()
                .permissions(cert.device_public_key, std::time::SystemTime::now())
                .map(|_| ())
                .map_err(|error| error.to_string())
        })
    }
}
impl WorkspaceCommits for Native {
    fn projects_workspace(&self, requested: tilo_desktop_model::WorkspaceId) -> bool {
        requested == workspace_id()
    }

    fn health(&self) -> Result<(), String> {
        self.owner.health()
    }

    fn effect(&self, workspace: String, redacted: Vec<u8>) -> EffectFuture {
        let owner = self.owner.clone();
        let certificate = self.certificate.clone();
        Box::pin(async move {
            tokio::task::yield_now().await;
            let workspace = tilo_desktop_model::WorkspaceId::parse(&workspace)
                .ok_or_else(|| "invalid workspace".to_owned())?;
            let receipt: tilo_actions::receipt::WorkspaceEffectReceipt =
                serde_json::from_slice(&redacted).map_err(|error| error.to_string())?;
            owner.record_effect(
                workspace,
                &certificate,
                &receipt,
                std::time::SystemTime::now(),
            )
        })
    }
}

impl crate::services::WorkspaceGrants for Native {
    fn spend(&self, requested: &str, grant: &str) -> bool {
        assert_eq!(requested, workspace_id().to_string());
        // Like the shell's grant service, update the broker's live policy
        // projection synchronously without re-entering the task mutation turn.
        let grant = tilo_action_policy::GrantId::new(grant);
        let mut spent = self.spent_grants.lock().unwrap();
        if spent.contains(&grant) {
            return false;
        }
        spent.push(grant);
        true
    }
}

impl WorkspaceMemberships for Native {
    fn requires_workspace(&self, requested: &str) -> bool {
        requested == workspace_id().to_string()
    }
    fn health(&self) -> Result<(), String> {
        self.owner.health()
    }
}
impl crate::services::AgentSessions for Native {
    fn going(
        &self,
        _workspace: &str,
        _agent: &str,
        session: &str,
    ) -> Option<crate::services::GoingSession> {
        self.sessions
            .lock()
            .unwrap()
            .iter()
            .find(|(id, _)| id == session)
            .map(|(_, going)| going.clone())
    }

    fn keep_answer(&self, session: &str, grant: tilo_action_policy::Grant) {
        if let Some((_, going)) = self
            .sessions
            .lock()
            .unwrap()
            .iter_mut()
            .find(|(id, _)| id == session)
        {
            going.answers.push(grant);
        }
    }

    fn acting(&self, session: &str, step: &crate::services::AgentStep) {
        self.steps
            .lock()
            .unwrap()
            .push((session.to_owned(), step.clone()));
    }
}
struct Fixture {
    /// The fixture's home and device key, kept for as long as the fixture lives.
    _home: crate::test_support::ProvisionedHome,
    _fanout: Arc<FanoutState>,
    native: Arc<Native>,
    state: Arc<AppBrokerState>,
    directories: Rc<LocalActionDirectoryRegistry>,
}
impl Fixture {
    fn new() -> Self {
        Self::with_launcher(None)
    }
    fn with_launcher(launcher: Option<Arc<dyn crate::services::LauncherServices>>) -> Self {
        Self::with_services(
            launcher,
            tilo_workspace_service::workspaces::providers::Providers::default(),
        )
    }
    /// The fixture with the providers `providers` registered on this device beside the apps.
    #[allow(
        clippy::too_many_lines,
        reason = "one scenario, end to end, reads as one test"
    )]
    fn with_services(
        launcher: Option<Arc<dyn crate::services::LauncherServices>>,
        providers: tilo_workspace_service::workspaces::providers::Providers,
    ) -> Self {
        Self::built(launcher, providers, false, None, None)
    }
    /// The fixture with `service` as the workspace's governance.
    fn with_governance(service: Arc<dyn crate::services::WorkspaceGovernanceServices>) -> Self {
        Self::built(None, Providers::default(), false, Some(service), None)
    }
    /// The fixture, its signed device `foreign` to this host or one of its own.
    #[allow(
        clippy::too_many_lines,
        reason = "one scenario, end to end, reads as one test"
    )]
    fn built(
        launcher: Option<Arc<dyn crate::services::LauncherServices>>,
        providers: tilo_workspace_service::workspaces::providers::Providers,
        foreign: bool,
        governance: Option<Arc<dyn crate::services::WorkspaceGovernanceServices>>,
        published: Option<Arc<dyn crate::services::PublishedResources>>,
    ) -> Self {
        let home = crate::test_support::ProvisionedHome::new();
        let owner = tilo_peer_state::owner::open_file(&home.root().join("native.json")).unwrap();
        let key = SigningKey::from_bytes(&[92; 32]);
        let mut certificate = primary_cert(&SigningKey::from_bytes(&[91; 32]), &key, "Host");
        // A device of the person's own runs the agents: a foreign one is held to the
        // workspace's cap, which no agent runs under.
        certificate.capabilities.foreign = foreign;
        tilo_user_identity::sign_device_cert(&mut certificate, &SigningKey::from_bytes(&[91; 32]))
            .unwrap();
        tilo_peer_state::owner::testing::add_interactive_device(&owner, &key, &certificate)
            .unwrap();
        let native = Arc::new(Native {
            owner,
            key,
            certificate,
            origin: OwnerPolicyClock::new().unwrap().new_origin(),
            cached_projection: Mutex::new(None),
            spent_grants: Mutex::new(Vec::new()),
            sessions: Mutex::new(Vec::new()),
            steps: Mutex::new(Vec::new()),
            listed: Mutex::new(Vec::new()),
        });
        let command = WorkspaceMembershipCommand::Grant {
            grant: tilo_action_policy::Grant::new(
                AGENT_GRANT,
                tilo_action_policy::Grantee::agent(
                    "scribe",
                    hex::encode(native.certificate.user_public_key),
                ),
                tilo_action_policy::TreePath::workspace(workspace_id().to_string()),
                tilo_action_types::KindSet::READ,
                tilo_action_policy::Answer::Allow,
                tilo_action_policy::Grantee::person(hex::encode(
                    native.certificate.user_public_key,
                )),
            ),
        };
        futures::executor::block_on(native.owner.commit_membership(
            workspace_id(),
            &native.certificate,
            &command,
            &native.key,
            std::time::SystemTime::now(),
        ))
        .unwrap();
        // The host serves this workspace's calls: its device signs its receipts there, as a
        // host that settled the workspace it holds does.
        tilo_invocation_journal::serve_as(native.certificate.clone(), Arc::new(native.key.clone()));
        tilo_invocation_journal::opened(&workspace_id().to_string());
        let fanout = Arc::new(FanoutState::new());
        let config = crate::NativePeerBrokerConfig {
            journal_root: home.root().join("journal"),
            certificate_authority: native.clone(),
        };
        let (state, rx) = AppBrokerState::new_configured(
            &fanout,
            PeerPublisher::with_commits(native.clone()),
            Some(native.clone()),
            None,
            Some(&config),
            ProcessServices {
                launcher,
                workspace_grants: Some(native.clone()),
                agents: Some(native.clone()),
                agent_sessions: Some(native.clone()),
                workspace_governance: governance,
                workspace_memberships: Some(native.clone()),
                providers: Some(providers),
                published,
                ..Default::default()
            },
        );
        Self {
            _home: home,
            _fanout: fanout,
            native,
            state,
            directories: Rc::new(LocalActionDirectoryRegistry::new(rx)),
        }
    }
    /// The workspace's record of its agents names the fixture's agent, kept by its person.
    fn list_scribe(&self) {
        let mut listed = self.native.listed.lock().unwrap();
        if !listed.iter().any(|agent| agent.id == "scribe") {
            listed.push(crate::services::ListedAgent {
                avatar: None,
                id: "scribe".into(),
                name: "Scribe".into(),
                acts_for: String::new(),
            });
        }
    }
    fn signed_presentation(&self) -> Vec<u8> {
        let workspace = workspace_id().to_string();
        runtime_collab::CertifiedJoinIdentity {
            workspace_id: workspace.clone(),
            device_certificate: serde_json::to_vec(&self.native.certificate).unwrap(),
            proof: self
                .native
                .key
                .sign(&tilo_identity_client::collaboration_join_digest(&workspace).unwrap())
                .to_bytes()
                .to_vec(),
        }
        .encode()
        .unwrap()
    }
    fn app_handle(&self, peer: u64, app: &str, agent: bool) -> JoinedChannel {
        let workspace = workspace_id().to_string();
        let mut admitted = self
            .state
            .verify_action_caller(&workspace, &self.signed_presentation())
            .unwrap()
            .admitted;
        let route = CrdtRoute::record(app, workspace, "main");
        if agent {
            let kept = crate::test_support::KeptAgents::default()
                .listing(&route.cluster_id, ("scribe", &admitted.actor_key));
            admit_listed_agent(&kept, &route.cluster_id, &mut admitted, "scribe").unwrap();
        }
        self.admitted_handle(peer, &route, admitted)
    }
    /// The handle a channel on `route` is served over, admitted as
    /// `admitted`, on `fixture`'s broker.
    fn admitted_handle(
        &self,
        peer: u64,
        route: &CrdtRoute,
        admitted: AdmittedJoinIdentity,
    ) -> JoinedChannel {
        JoinedChannel {
            state: self.state.clone(),
            directories: self.directories.clone(),
            channel_id: route.channel_key(),
            peer_id: peer,
            connection_id: peer,
            verified_identity: admitted,
            resource_type: None,
            lease: None,
            _hold: None,
        }
    }
}

/// The Notes app's published append action, the agent's target.
fn notes_append() -> runtime_collab::ActionDescriptor {
    runtime_collab::ActionDescriptor {
        did: None,
        semantic_identity: None,
        address: tilo_actions::ActionAddress::new("notes:release", "append"),
        resource_kind: "document".into(),
        resource_label: "Release notes".into(),
        action_label: "Append".into(),
        keywords: Vec::new(),
        icon: None,
        description: None,
        state: tilo_actions::ActionState::default(),
        locus: tilo_actions::ExecutionLocus::ClientLocal,
        kind: tilo_actions::OperationKind::Effect,
        params: Vec::new(),
        contract: tilo_actions::ActionContract {
            kind: tilo_actions::ActionKind::Undoable,
            execution: tilo_actions::ExecutionMode::Background { cancellable: true },
            result: tilo_actions::ResultSpec::Job,
            ..Default::default()
        },
        input: runtime_collab::InputSpec::None,
        view: None,
    }
}

/// The Notes app as peer 200: its channel, and its invocation feed read on
/// the broker's side so what it was not handed stays countable.
async fn notes_target(f: &Fixture) -> (runtime_collab::RecordHandle, InvocationStreamServer) {
    let handle = Rc::new(f.app_handle(200, "so.tilo.notes", false));
    let target = wire_channel_rc(Rc::clone(&handle));
    target.publish_actions(&[notes_append()]).await.unwrap();
    let (stream, _end) = handle.invocation_feed(true).unwrap();
    (target, stream)
}
fn put_grant(f: &Fixture, grant: tilo_action_policy::Grant) {
    f.native
        .spent_grants
        .lock()
        .unwrap()
        .retain(|id| id != &grant.id);
    let now = std::time::SystemTime::now();
    let messages = f
        .native
        .owner
        .with_current(workspace_id(), |view| {
            let mut next = view.peer().clone();
            next.governance_mut()
                .put_member_grants(&[grant], &f.native.key, now)?;
            Ok(vec![next.workspace_message()])
        })
        .unwrap();
    for message in messages {
        f.native
            .owner
            .receive(
                workspace_id(),
                tilo_peer_state::TransportOrigin::RetainedServerDelta(
                    f.native.key.verifying_key().to_bytes(),
                ),
                message,
                now,
            )
            .unwrap();
    }
}
use tilo_actions::remote::{ActionCallError, Caller, InvocationReceipt, InvokeRequest, Pending};

/// A step that is a turn's (registered for turns): the session's layout, out here.
#[derive(Default)]
struct TurnSteps {
    taken: Mutex<Vec<tilo_actions::Actor>>,
    /// The turn each step was taken on, as the session reads it to stand what the step shows
    /// beside the turn that asked.
    on_turns: Mutex<Vec<Option<tilo_action_policy::turn::Turn>>>,
}

impl tilo_actions::remote::Admits for TurnSteps {
    const PROVIDER: &'static str = tilo_action_services::session_actions::PROVIDER;
    const APP: &'static str = tilo_action_services::session_actions::PROVIDER;

    fn rows(&self) -> Vec<tilo_actions::api::PlacedAction> {
        tilo_actions::remote::admitted::top_level(TurnSteps::descriptors())
    }

    fn start(
        &self,
        caller: &Caller,
        _request: &InvokeRequest,
        _admitted: &tilo_actions::remote::Admitted,
    ) -> Result<tilo_actions::remote::Pending<tilo_actions::remote::Outcome>, String> {
        let actor = tilo_broker_core::BrokerActor::for_caller(caller);
        self.taken.lock().unwrap().push(actor.actor().clone());
        self.on_turns.lock().unwrap().push(actor.turn().cloned());
        Ok(Pending::ready(Ok(tilo_actions::ActionOutput::default())))
    }
}

impl TurnSteps {
    fn descriptors() -> Vec<tilo_actions::ActionDescriptor> {
        vec![tilo_actions::ActionDescriptor {
            did: None,
            state: tilo_actions::ActionState::default(),
            semantic_identity: None,
            address: tilo_actions::ActionAddress::new("shell:layout", "place"),
            resource_kind: "shell".into(),
            resource_label: "The person's layout".into(),
            action_label: "Put a resource on the canvas".into(),
            keywords: Vec::new(),
            icon: None,
            description: None,
            locus: tilo_actions::ExecutionLocus::default(),
            kind: tilo_actions::OperationKind::Effect,
            contract: tilo_actions::ActionContract {
                kind: tilo_actions::ActionKind::Undoable,
                ..tilo_actions::ActionContract::default()
            },
            input: tilo_actions::InputSpec::None,
            params: Vec::new(),
            view: None,
        }]
    }

    /// `steps`, this device's turn steps provider.
    fn providers(steps: Arc<Self>) -> tilo_workspace_service::workspaces::providers::Providers {
        let providers = tilo_workspace_service::workspaces::providers::Providers::default();
        providers.provide(
            tilo_action_services::session_actions::PROVIDER,
            tilo_action_services::session_actions::PROVIDER,
            tilo_workspace_service::workspaces::providers::Reach::Turns,
            steps as Arc<dyn tilo_actions::remote::ActionProvider + Send + Sync>,
        );
        providers
    }
}

/// A step marked for turns is an agent session's step, as an app action is: the agent takes it on
/// the workspace's grants while its session goes, and an agent in no session that goes — or one
/// the grants refuse — takes none.
#[tokio::test(flavor = "current_thread")]
async fn an_agents_session_steps_are_taken_while_it_goes_and_nobody_elses_are() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let steps = Arc::new(TurnSteps::default());
            let f = Fixture::with_services(None, TurnSteps::providers(Arc::clone(&steps)));
            f.list_scribe();
            f.native
                .sessions
                .lock()
                .unwrap()
                .push((SESSION.into(), crate::services::GoingSession::default()));
            grant_the_layout(&f, true);
            let person = hex::encode(f.native.certificate.user_public_key);

            // The agent working in its session, answering for the person.
            let agent = Caller::local_person(person.clone())
                .delegated_to("scribe")
                .in_workspace(workspace_id().to_string())
                .in_agent_session(SESSION)
                .in_new_execution();
            stray_invoke(&f.state, &agent, 92).expect("the session takes the session's step");
            assert_eq!(
                steps.taken.lock().unwrap().as_slice(),
                [tilo_actions::Actor::from(tilo_actions::MemberId::agent(
                    "scribe",
                    person.clone()
                ))],
                "the step ran once, as the session's agent"
            );

            // A turn's step is listed to the agent working in its session, and to the person at
            // this device as their other steps are: the REPL types what the agent would.
            let listed = |caller: &Caller| {
                f.state
                    .eager_catalogue(caller, action_provider::RowScope::All)
                    .0
                    .iter()
                    .any(|row| row.provider == tilo_action_services::session_actions::PROVIDER)
            };
            assert!(
                listed(&agent),
                "the agent working in its session is offered the session's step"
            );
            let local =
                Caller::local_person(person.clone()).in_workspace(workspace_id().to_string());
            assert!(
                listed(&local),
                "the person at this device is offered the session's step too"
            );

            // An agent whose session is over takes no step.
            let ended = Caller::local_person(person)
                .delegated_to("scribe")
                .in_workspace(workspace_id().to_string())
                .in_agent_session("so.tilo.session/agent-session/over")
                .in_new_execution();
            let refused = stray_invoke(&f.state, &ended, 93);
            assert!(
                matches!(refused, Err(ActionCallError::Refused { .. })),
                "an agent whose session is over takes no step: {refused:?}"
            );
            assert_eq!(steps.taken.lock().unwrap().len(), 1, "nothing ran for it");

            // The grants refuse it: the same refusal an app action hears.
            grant_the_layout(&f, false);
            let refused = stray_invoke(&f.state, &agent, 94);
            assert!(
                matches!(
                    refused,
                    Err(ActionCallError::Refused { .. } | ActionCallError::NotPermitted)
                ),
                "the grants refuse the step: {refused:?}"
            );
            assert_eq!(steps.taken.lock().unwrap().len(), 1, "nothing ran for it");
            drop(f);
        })
        .await;
}

/// Let the turn's agent `place` on the session's layout, or refuse it, as the person who
/// started the turn.
fn grant_the_layout(f: &Fixture, may: bool) {
    use tilo_action_policy::{Answer, Grant, Grantee, TreePath};
    let node = tilo_actions::action_node(
        &TreePath::workspace(workspace_id().to_string()),
        tilo_action_services::session_actions::PROVIDER,
        "shell",
        "shell:layout",
        None,
        "place",
    );
    put_grant(
        f,
        Grant::new(
            if may {
                "fixture-layout-place"
            } else {
                "fixture-layout-deny"
            },
            Grantee::agent("scribe", hex::encode(f.native.certificate.user_public_key)),
            node,
            if may { KindSet::UNDOABLE } else { KindSet::ALL },
            if may { Answer::Allow } else { Answer::Deny },
            Grantee::person(hex::encode(f.native.certificate.user_public_key)),
        ),
    );
}

/// The step of [`TurnSteps`], invoked by `caller` through the broker as the `invocation`.
fn stray_invoke(
    state: &Arc<AppBrokerState>,
    caller: &Caller,
    invocation: u128,
) -> Result<InvocationReceipt, ActionCallError> {
    state
        .action_invoke(
            caller,
            None,
            None,
            &InvokeRequest {
                asks: false,
                invocation: tilo_actions::InvocationId(uuid::Uuid::from_u128(invocation)),
                target: tilo_actions::remote::RemoteActionTarget {
                    provider: tilo_action_services::session_actions::PROVIDER.into(),
                    address: tilo_actions::ActionAddress::new("shell:layout", "place"),
                },
                argument: tilo_actions::remote::InvokeArgument::None,
                context: None,
                confirmation: None,
                revision: None,
                on_behalf_of: None,
                appearance: None,
                wait_ms: None,
                signed: None,
            },
        )
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("admission answers at once")
}

/// The workspace's contact directory as the provider applying its typed actions answers it: one
/// action, and who reached it.
#[derive(Default)]
struct ContactDirectory {
    reached: Mutex<Vec<tilo_actions::Actor>>,
}

/// The contact directory's own type, as every caller names its record.
const CONTACT_KIND: &str = "tilo.contacts.identities";

impl ContactDirectory {
    fn provider() -> String {
        tilo_app_id::apps::CONTACTS.to_owned()
    }

    fn address() -> tilo_actions::ActionAddress {
        tilo_actions::ActionAddress::new(CONTACT_KIND, "project-contact")
    }

    /// `directory`, registered as a device registers the provider of every built-in record.
    fn providers(directory: Arc<Self>) -> tilo_workspace_service::workspaces::providers::Providers {
        let providers = tilo_workspace_service::workspaces::providers::Providers::default();
        providers.provide(
            tilo_app_id::apps::CONTACTS,
            tilo_app_id::apps::CONTACTS,
            tilo_workspace_service::workspaces::providers::Reach::Devices,
            directory as Arc<dyn tilo_actions::remote::ActionProvider + Send + Sync>,
        );
        providers
    }
}

impl tilo_actions::remote::ActionProvider for ContactDirectory {
    fn query(
        &self,
        _caller: &Caller,
        query: tilo_actions::remote::CatalogueQuery,
    ) -> Pending<Result<tilo_actions::remote::CataloguePage, ActionCallError>> {
        Pending::ready(Ok(tilo_actions::remote::CataloguePage::from_rows(
            "0".to_owned(),
            Vec::new(),
            &query,
        )))
    }

    fn invocation(
        &self,
        address: &tilo_actions::ActionAddress,
        _argument: Option<&str>,
    ) -> Option<tilo_actions::ActionDescriptor> {
        (address == &Self::address()).then(|| tilo_actions::ActionDescriptor {
            did: None,
            state: tilo_actions::ActionState::default(),
            semantic_identity: None,
            address: Self::address(),
            resource_kind: CONTACT_KIND.into(),
            resource_label: "Contacts".into(),
            action_label: "Add a contact".into(),
            keywords: Vec::new(),
            icon: None,
            description: None,
            locus: tilo_actions::ExecutionLocus::default(),
            kind: tilo_actions::OperationKind::Effect,
            contract: tilo_actions::ActionContract {
                kind: tilo_actions::ActionKind::Undoable,
                ..tilo_actions::ActionContract::default()
            },
            input: tilo_actions::InputSpec::None,
            params: Vec::new(),
            view: None,
        })
    }

    fn invoke(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let actor = tilo_broker_core::BrokerActor::for_caller(caller);
        self.reached.lock().unwrap().push(actor.actor().clone());
        Pending::ready(Ok(InvocationReceipt {
            invocation: request.invocation,
            status: tilo_actions::remote::ReceiptStatus::Completed {
                output: tilo_actions::ActionOutput::default(),
            },
        }))
    }

    fn observe(
        &self,
        _caller: &Caller,
        _id: &tilo_actions::InvocationId,
    ) -> Option<tilo_actions::remote::InvocationState> {
        None
    }

    fn cancel(
        &self,
        _caller: &Caller,
        _id: &tilo_actions::InvocationId,
    ) -> Pending<Result<(), ActionCallError>> {
        Pending::ready(Err(ActionCallError::UnknownInvocation))
    }
}

/// A write to the contact directory record, made by `caller` through the broker as `invocation`.
fn write_contacts(
    state: &Arc<AppBrokerState>,
    caller: &Caller,
    invocation: u128,
) -> Result<InvocationReceipt, ActionCallError> {
    state
        .action_invoke(
            caller,
            None,
            None,
            &InvokeRequest {
                asks: false,
                invocation: tilo_actions::InvocationId(uuid::Uuid::from_u128(invocation)),
                target: tilo_actions::remote::RemoteActionTarget {
                    provider: ContactDirectory::provider(),
                    address: ContactDirectory::address(),
                },
                argument: tilo_actions::remote::InvokeArgument::Json(serde_json::Map::new()),
                context: None,
                confirmation: None,
                revision: None,
                on_behalf_of: None,
                appearance: None,
                wait_ms: None,
                signed: None,
            },
        )
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("admission answers at once")
}

/// Whether the broker took the write and handed it to the directory: it answers it accepted,
/// and follows it there.
fn taken(wrote: &Result<InvocationReceipt, ActionCallError>) -> bool {
    matches!(
        wrote,
        Ok(InvocationReceipt {
            status: tilo_actions::remote::ReceiptStatus::Accepted
                | tilo_actions::remote::ReceiptStatus::Completed { .. },
            ..
        })
    )
}

/// A record's typed actions are decided under the record's own app, whichever provider applies
/// them: a rule on Contacts' node holds for a write to the contact directory record, for an
/// agent and for a key the workspace otherwise lets do anything, and the person's own write
/// still goes.
#[tokio::test(flavor = "current_thread")]
async fn a_rule_on_an_apps_node_holds_for_its_record_whoever_applies_it() {
    use tilo_action_policy::{Answer, Grant, Grantee, TreePath};
    tokio::task::LocalSet::new()
        .run_until(async {
            let directory = Arc::new(ContactDirectory::default());
            let f =
                Fixture::with_services(None, ContactDirectory::providers(Arc::clone(&directory)));
            f.list_scribe();
            f.native
                .sessions
                .lock()
                .unwrap()
                .push((SESSION.into(), crate::services::GoingSession::default()));
            let person = hex::encode(f.native.certificate.user_public_key);
            let workspace = workspace_id().to_string();
            let agent = Caller::local_person(person.clone())
                .delegated_to("scribe")
                .in_workspace(workspace.clone())
                .in_agent_session(SESSION)
                .in_new_execution();
            // A key is a grant like any agent's, with what its person gave it.
            let key = Caller::local_agent("deploy-key", person.clone())
                .in_workspace(workspace.clone())
                .in_new_execution();
            let own = Caller::local_person(person.clone())
                .in_workspace(workspace.clone())
                .in_new_execution();
            let contacts = TreePath::workspace(workspace.clone()).app(tilo_app_id::apps::CONTACTS);
            let rule = |id: &str, member: &str, node: TreePath, answer: Answer| {
                Grant::new(
                    id,
                    Grantee::agent(member, person.clone()),
                    node,
                    KindSet::ALL,
                    answer,
                    Grantee::person(person.clone()),
                )
            };
            for (id, member) in [("scribe-all", "scribe"), ("key-all", "deploy-key")] {
                put_grant(
                    &f,
                    rule(
                        id,
                        member,
                        TreePath::workspace(workspace.clone()),
                        Answer::Allow,
                    ),
                );
            }
            for (invocation, caller) in [(1, &agent), (2, &key)] {
                let wrote = write_contacts(&f.state, caller, invocation);
                assert!(
                    taken(&wrote),
                    "the workspace's grants let it write the directory: {wrote:?}"
                );
            }
            assert_eq!(directory.reached.lock().unwrap().len(), 2);

            // Contacts' node denies them: the directory record is Contacts', refused outright.
            for (id, member) in [
                ("scribe-contacts", "scribe"),
                ("key-contacts", "deploy-key"),
            ] {
                put_grant(&f, rule(id, member, contacts.clone(), Answer::Deny));
            }
            for (invocation, caller) in [(3, &agent), (4, &key)] {
                let refused = write_contacts(&f.state, caller, invocation);
                assert!(
                    matches!(
                        refused,
                        Err(ActionCallError::NotPermitted | ActionCallError::Refused { .. })
                    ),
                    "a rule on Contacts' node refuses the write to its record: {refused:?}"
                );
            }
            assert_eq!(directory.reached.lock().unwrap().len(), 2, "nothing ran");

            // Contacts' node asks first: the write waits for the person's answer.
            for (id, member) in [
                ("scribe-contacts", "scribe"),
                ("key-contacts", "deploy-key"),
            ] {
                put_grant(&f, rule(id, member, contacts.clone(), Answer::Ask));
            }
            for (invocation, caller) in [(5, &agent), (6, &key)] {
                let asked = write_contacts(&f.state, caller, invocation);
                assert!(
                    matches!(asked, Err(ActionCallError::ConfirmationRequired(_))),
                    "a rule on Contacts' node that asks first asks: {asked:?}"
                );
            }
            assert_eq!(directory.reached.lock().unwrap().len(), 2, "nothing ran");

            // The person's own write is theirs, as before.
            let wrote = write_contacts(&f.state, &own, 7);
            assert!(
                taken(&wrote),
                "the person writes their workspace's directory: {wrote:?}"
            );
            assert_eq!(
                directory.reached.lock().unwrap().last(),
                Some(&tilo_actions::Actor::from(tilo_actions::MemberId::person(
                    person
                ))),
            );
            drop(f);
        })
        .await;
}

/// An agent session's admitted step is said where the session is shown: what it does, in which
/// app, and the record it changed. Nobody else's step is, and a session the host does not serve
/// says nothing because it takes nothing.
#[tokio::test(flavor = "current_thread")]
async fn an_agent_sessions_step_says_what_it_does_and_which_record_it_changed() {
    use tilo_action_policy::{Answer, Grant, Grantee, TreePath};
    tokio::task::LocalSet::new()
        .run_until(async {
            let directory = Arc::new(ContactDirectory::default());
            let f =
                Fixture::with_services(None, ContactDirectory::providers(Arc::clone(&directory)));
            f.list_scribe();
            f.native
                .sessions
                .lock()
                .unwrap()
                .push((SESSION.into(), crate::services::GoingSession::default()));
            let person = hex::encode(f.native.certificate.user_public_key);
            let workspace = workspace_id().to_string();
            put_grant(
                &f,
                Grant::new(
                    "scribe-workspace",
                    Grantee::agent("scribe", person.clone()),
                    TreePath::workspace(workspace.clone()),
                    KindSet::ALL,
                    Answer::Allow,
                    Grantee::person(person.clone()),
                ),
            );
            let agent = Caller::local_person(person.clone())
                .delegated_to("scribe")
                .in_workspace(workspace.clone())
                .in_agent_session(SESSION)
                .in_new_execution();
            let wrote = write_contacts(&f.state, &agent, 1);
            assert!(taken(&wrote), "the session's write goes: {wrote:?}");
            assert_eq!(
                *f.native.steps.lock().unwrap(),
                [(
                    SESSION.to_owned(),
                    crate::services::AgentStep {
                        action: "Add a contact".to_owned(),
                        step: None,
                        app: Some(tilo_app_id::apps::CONTACTS.to_owned()),
                        changed: Some((tilo_app_id::apps::CONTACTS.to_owned(), String::new())),
                    },
                )],
                "its step is said once, on the record it changed"
            );

            // The person's own write is their own step, said of no session.
            let own = Caller::local_person(person.clone())
                .in_workspace(workspace.clone())
                .in_new_execution();
            let wrote = write_contacts(&f.state, &own, 2);
            assert!(taken(&wrote), "the person's write goes: {wrote:?}");
            assert_eq!(
                f.native.steps.lock().unwrap().len(),
                1,
                "no session's step is said of the person's own write"
            );

            // A session this host does not serve takes nothing, so says nothing.
            let ended = Caller::local_person(person)
                .delegated_to("scribe")
                .in_workspace(workspace)
                .in_agent_session("so.tilo.session/agent-session/over")
                .in_new_execution();
            assert!(
                write_contacts(&f.state, &ended, 3).is_err(),
                "it takes nothing"
            );
            assert_eq!(
                f.native.steps.lock().unwrap().len(),
                1,
                "a session that took no step says nothing"
            );
            drop(f);
        })
        .await;
}

/// The workspace's grants as the host's own governance service answers them: a grant's change.
struct Grants;

impl crate::services::WorkspaceGovernanceServices for Grants {
    fn app_id(&self) -> &'static str {
        tilo_actions::remote::WORKSPACE_GOVERNANCE_PROVIDER
    }
    fn handles(&self, action: &str) -> bool {
        action == "grant"
    }
    fn descriptors(&self, workspace: &tilo_desktop_model::Workspace) -> Vec<ActionDescriptor> {
        vec![ActionDescriptor {
            did: None,
            state: tilo_actions::ActionState::default(),
            semantic_identity: None,
            address: tilo_actions::ActionAddress::new(
                tilo_actions::remote::workspace_governance_resource(&workspace.id().to_string()),
                "grant",
            ),
            resource_kind: tilo_actions::remote::WORKSPACE_GOVERNANCE_KIND.into(),
            resource_label: "Workspace".into(),
            action_label: "Change a grant".into(),
            keywords: Vec::new(),
            icon: None,
            description: None,
            locus: tilo_actions::ExecutionLocus::default(),
            kind: tilo_actions::OperationKind::Effect,
            contract: tilo_actions::ActionContract {
                kind: tilo_actions::ActionKind::Undoable,
                step: Some(tilo_actions::StepKind::Edit),
                ..tilo_actions::ActionContract::default()
            },
            input: tilo_actions::InputSpec::None,
            params: Vec::new(),
            view: None,
        }]
    }
    fn invoke(&self, _: &crate::services::WorkspaceGovernanceRequest<'_>) -> Result<(), String> {
        Ok(())
    }
}

/// A workspace-level step is an agent session's as an app's step is: said beside its face with the
/// action's name, the kind it declares and the app it acts in.
#[tokio::test(flavor = "current_thread")]
async fn an_agent_sessions_grant_change_says_what_it_does() {
    use tilo_action_policy::{Answer, Grant, Grantee, TreePath};
    tokio::task::LocalSet::new()
        .run_until(async {
            let f = Fixture::with_governance(Arc::new(Grants));
            f.list_scribe();
            f.native
                .sessions
                .lock()
                .unwrap()
                .push((SESSION.into(), crate::services::GoingSession::default()));
            let person = hex::encode(f.native.certificate.user_public_key);
            let workspace = workspace_id().to_string();
            put_grant(
                &f,
                Grant::new(
                    "scribe-workspace",
                    Grantee::agent("scribe", person.clone()),
                    TreePath::workspace(workspace.clone()),
                    KindSet::ALL,
                    Answer::Allow,
                    Grantee::person(person.clone()),
                ),
            );
            let agent = Caller::local_person(person)
                .delegated_to("scribe")
                .in_workspace(workspace.clone())
                .in_agent_session(SESSION)
                .in_new_execution();
            let changed = f
                .state
                .action_invoke(
                    &agent,
                    None,
                    None,
                    &InvokeRequest {
                        asks: false,
                        invocation: tilo_actions::InvocationId(uuid::Uuid::from_u128(1)),
                        target: tilo_actions::remote::RemoteActionTarget {
                            provider: tilo_actions::remote::workspace_provider(&workspace),
                            address: tilo_actions::ActionAddress::new(
                                tilo_actions::remote::workspace_governance_resource(&workspace),
                                "grant",
                            ),
                        },
                        argument: tilo_actions::remote::InvokeArgument::None,
                        context: None,
                        confirmation: None,
                        revision: None,
                        on_behalf_of: None,
                        appearance: None,
                        wait_ms: None,
                        signed: None,
                    },
                )
                .wait_timeout(tilo_test_env::hang_bound())
                .ok()
                .flatten()
                .expect("admission answers at once");
            assert!(taken(&changed), "the grant change goes: {changed:?}");
            assert_eq!(
                *f.native.steps.lock().unwrap(),
                [(
                    SESSION.to_owned(),
                    crate::services::AgentStep {
                        action: "Change a grant".to_owned(),
                        step: Some(tilo_actions::StepKind::Edit),
                        app: Some(tilo_actions::remote::WORKSPACE_GOVERNANCE_PROVIDER.to_owned()),
                        changed: None,
                    },
                )],
                "its step is said once, of the workspace's own action"
            );
            drop(f);
        })
        .await;
}

/// What the session's services publish under the session, as they list it to the daemon: two
/// records titled Tasks and one titled Notes, each read by its `read` action and renamed by
/// another, and inside the first Tasks two lists.
#[derive(Default)]
struct SessionRecords;

impl SessionRecords {
    const KIND: &'static str = "tl.so.tilo.tasks.Tasks";

    /// The rows of `resource`, titled `label` under `parent`: its read and its rename.
    fn rows(parent: &str, resource: &str, label: &str) -> Vec<tilo_actions::remote::CatalogueRow> {
        let action =
            |id: &str, contract: tilo_actions::ActionContract| tilo_actions::ActionDescriptor {
                did: None,
                state: tilo_actions::ActionState::default(),
                semantic_identity: None,
                address: tilo_actions::ActionAddress::new(resource, id),
                resource_kind: Self::KIND.into(),
                resource_label: label.into(),
                action_label: id.into(),
                keywords: Vec::new(),
                icon: None,
                description: None,
                locus: tilo_actions::ExecutionLocus::default(),
                kind: if contract.kind == tilo_actions::ActionKind::Read {
                    tilo_actions::OperationKind::View
                } else {
                    tilo_actions::OperationKind::Effect
                },
                contract,
                input: tilo_actions::InputSpec::None,
                params: Vec::new(),
                view: None,
            };
        let mut read = tilo_actions::ActionContract::view();
        read.tags.push(tilo_actions::RESOURCE_READ_TAG.to_owned());
        let rename = tilo_actions::ActionContract {
            kind: tilo_actions::ActionKind::Undoable,
            ..tilo_actions::ActionContract::default()
        };
        [action("read", read), action("rename", rename)]
            .into_iter()
            .map(|action| tilo_actions::remote::CatalogueRow {
                provider: runtime_collab::wire::shell::SESSION_SERVICES.into(),
                app_id: tilo_action_services::session_actions::PROVIDER.into(),
                parent_resource: parent.into(),
                resource: tilo_actions::remote::CatalogueResource {
                    id: resource.into(),
                    kind: Self::KIND.into(),
                    label: label.into(),
                    presentation: None,
                },
                has_children: parent.is_empty(),
                action: Some(action),
                ..tilo_actions::remote::CatalogueRow::default()
            })
            .collect()
    }

    /// The services, registered under the session's app for this device, as the session's are.
    fn providers(records: Arc<Self>) -> tilo_workspace_service::workspaces::providers::Providers {
        let providers = tilo_workspace_service::workspaces::providers::Providers::default();
        providers.provide(
            runtime_collab::wire::shell::SESSION_SERVICES,
            tilo_action_services::session_actions::PROVIDER,
            tilo_workspace_service::workspaces::providers::Reach::ThisDevice,
            records as Arc<dyn tilo_actions::remote::ActionProvider + Send + Sync>,
        );
        providers
    }
}

impl tilo_actions::remote::ActionProvider for SessionRecords {
    fn query(
        &self,
        _caller: &Caller,
        query: tilo_actions::remote::CatalogueQuery,
    ) -> Pending<Result<tilo_actions::remote::CataloguePage, ActionCallError>> {
        let rows = match query.parent_resource.as_deref().unwrap_or_default() {
            "" => [
                Self::rows("", "tl:so.tilo.tasks:home", "Tasks"),
                Self::rows("", "tl:so.tilo.tasks:work", "Tasks"),
                Self::rows("", "tl:so.tilo.notes:home", "Notes"),
            ]
            .concat(),
            "tl:so.tilo.tasks:home" => [
                Self::rows(
                    "tl:so.tilo.tasks:home",
                    "tl:so.tilo.tasks:home/inbox",
                    "Inbox",
                ),
                Self::rows(
                    "tl:so.tilo.tasks:home",
                    "tl:so.tilo.tasks:home/kept",
                    "Inbox",
                ),
            ]
            .concat(),
            _ => Vec::new(),
        };
        Pending::ready(Ok(tilo_actions::remote::CataloguePage::from_rows(
            "0".to_owned(),
            rows,
            &query,
        )))
    }

    fn invoke(
        &self,
        _caller: &Caller,
        _request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        Pending::ready(Err(ActionCallError::UnknownAction))
    }

    fn observe(
        &self,
        _caller: &Caller,
        _id: &tilo_actions::InvocationId,
    ) -> Option<tilo_actions::remote::InvocationState> {
        None
    }

    fn cancel(
        &self,
        _caller: &Caller,
        _id: &tilo_actions::InvocationId,
    ) -> Pending<Result<(), ActionCallError>> {
        Pending::ready(Err(ActionCallError::UnknownInvocation))
    }
}

/// A record of the session's services the workspace keeps an agent from reading is not listed to
/// it at all: not at the session's level, not inside a record it reads, not by its title and not
/// in the places the titles it shares are counted in. What it reads is listed and named as if the
/// kept record were not there; the person still lists everything.
#[tokio::test(flavor = "current_thread")]
#[allow(
    clippy::too_many_lines,
    reason = "one scenario, end to end, reads as one test"
)]
async fn a_services_record_an_agent_may_not_read_is_listed_to_it_nowhere() {
    use tilo_action_policy::{Answer, Grant, Grantee, TreePath};
    tokio::task::LocalSet::new()
        .run_until(async {
            let f =
                Fixture::with_services(None, SessionRecords::providers(Arc::new(SessionRecords)));
            f.list_scribe();
            let person = hex::encode(f.native.certificate.user_public_key);
            let workspace = workspace_id().to_string();
            // The agent the person's shell handed the API's socket to, as the session's listing
            // is reached.
            let scribe = Caller::local_agent("scribe", person.clone())
                .in_workspace(workspace.clone())
                .in_new_execution()
                .handed_by_seat(7, "scribe");
            let own = Caller::local_person(person.clone())
                .in_workspace(workspace.clone())
                .in_new_execution()
                .handed_by_seat(7, "program");
            let grant = |id: &str, node: TreePath, kinds: KindSet, answer: Answer| {
                Grant::new(
                    id,
                    Grantee::agent("scribe", person.clone()),
                    node,
                    kinds,
                    answer,
                    Grantee::person(person.clone()),
                )
            };
            put_grant(
                &f,
                grant(
                    "scribe-all",
                    TreePath::workspace(workspace.clone()),
                    KindSet::ALL,
                    Answer::Allow,
                ),
            );
            // The work list and one list inside home are kept from its reads: it may still rename
            // them, which is no read of them.
            for (id, record) in [
                ("scribe-work", "tl:so.tilo.tasks:work"),
                ("scribe-kept", "tl:so.tilo.tasks:home/kept"),
            ] {
                let node = tilo_actions::resource_node(
                    &TreePath::workspace(workspace.clone()),
                    tilo_action_services::session_actions::PROVIDER,
                    SessionRecords::KIND,
                    record,
                );
                put_grant(&f, grant(id, node, KindSet::READ, Answer::Deny));
            }
            let listed = |caller: &Caller, parent: Option<&str>| {
                let page = f
                    .state
                    .action_query(
                        caller,
                        &tilo_actions::remote::CatalogueQuery {
                            provider: Some(runtime_collab::wire::shell::SESSION_SERVICES.into()),
                            parent_resource: parent.map(str::to_owned),
                            max_results: tilo_actions::remote::MAX_CATALOGUE_PAGE,
                            ..tilo_actions::remote::CatalogueQuery::default()
                        },
                    )
                    .wait_timeout(tilo_test_env::hang_bound())
                    .ok()
                    .flatten()
                    .expect("the listing answers at once")
                    .expect("the listing is answered");
                page.rows
            };
            let resources = |rows: &[tilo_actions::remote::CatalogueRow]| {
                let mut ids: Vec<String> = rows.iter().map(|row| row.resource.id.clone()).collect();
                ids.dedup();
                ids
            };
            // The names a path gives what is listed: each title's place counted among what the
            // caller is listed alone.
            let named = |rows: &[tilo_actions::remote::CatalogueRow], parent: &str| {
                let level = tilo_actions::tree::level_of(rows, parent);
                level
                    .children
                    .iter()
                    .map(|node| (node.id.clone(), node.name(&level.children)))
                    .collect::<Vec<_>>()
            };

            let top = listed(&scribe, None);
            assert_eq!(
                resources(&top),
                ["tl:so.tilo.tasks:home", "tl:so.tilo.notes:home"],
                "the work list is not listed to the agent, by no row of it"
            );
            assert!(
                top.iter()
                    .all(|row| row.resource.id != "tl:so.tilo.tasks:work"),
                "not even its rename"
            );
            assert_eq!(
                named(&top, ""),
                [
                    ("tl:so.tilo.tasks:home".to_owned(), "Tasks".to_owned()),
                    ("tl:so.tilo.notes:home".to_owned(), "Notes".to_owned()),
                ],
                "the one Tasks it reads is Tasks, counted among what it reads"
            );
            let inside = listed(&scribe, Some("tl:so.tilo.tasks:home"));
            assert_eq!(
                resources(&inside),
                ["tl:so.tilo.tasks:home/inbox"],
                "inside a record it reads, the list it may not read is not listed"
            );
            assert_eq!(
                named(&inside, "tl:so.tilo.tasks:home"),
                [("tl:so.tilo.tasks:home/inbox".to_owned(), "Inbox".to_owned())],
            );

            let all = listed(&own, None);
            assert_eq!(
                resources(&all),
                [
                    "tl:so.tilo.tasks:home",
                    "tl:so.tilo.tasks:work",
                    "tl:so.tilo.notes:home"
                ],
                "the person lists every record"
            );
            assert_eq!(
                named(&all, "")
                    .into_iter()
                    .map(|(_, name)| name)
                    .collect::<Vec<_>>(),
                ["Tasks", "Tasks 2", "Notes"],
            );
            drop(f);
        })
        .await;
}

/// An app launched as the workspace agent `agent` on the person's device, or on one the workspace
/// caps (`foreign`), reading what the device publishes: what it read, and whom it was read for.
async fn launched_as(
    agent: &str,
    foreign: bool,
) -> (
    Result<runtime_collab::Snapshot, String>,
    Vec<crate::services::Caller>,
    String,
) {
    let provider = Arc::new(super::published::tests::Provider::default());
    let f = Fixture::built(
        None,
        Providers::default(),
        foreign,
        None,
        Some(provider.clone()),
    );
    let workspace = workspace_id().to_string();
    let launched = Some((agent, f.native.certificate.clone()));
    let app = super::published::tests::connected(
        &f.state,
        f.directories.clone(),
        (tilo_app_id::apps::FILE_EXPLORER, &workspace),
        launched,
    );
    let read = app.client.services().snapshot("sound").await;
    let read_for = provider.read_for.lock().unwrap().clone();
    let person = hex::encode(f.native.certificate.user_public_key);
    (read.map_err(|error| error.to_string()), read_for, person)
}

/// An app launched as a workspace agent reads what the device publishes as that agent, admitted
/// as its records are: on its person's own device, handed the session as its person's devices
/// hand their agents one. An agent the workspace's record of its agents doesn't name, or one on a
/// device the workspace caps, is refused, never read for as the device's person.
#[tokio::test(flavor = "current_thread")]
async fn an_app_launched_as_an_agent_reads_as_the_agent_its_records_admit() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let (read, read_for, person) = launched_as("scribe", false).await;
            read.expect("the handed agent reads");
            let opened: Vec<_> = read_for
                .iter()
                .filter_map(|at| at.opened_for.as_ref())
                .collect();
            let handed = opened
                .iter()
                .all(|at| at.is_session_delegated() && !at.is_foreign_device());
            assert!(opened.len() == 1 && handed, "{read_for:?}");
            let actor = BrokerActor::for_caller(opened[0]);
            let agent = tilo_member_types::MemberId::agent("scribe", person.clone());
            assert_eq!(
                (actor.member_id(), actor.for_person.as_deref()),
                (Some(&agent), Some(person.as_str()))
            );
            for (agent, foreign) in [("stranger", false), ("scribe", true)] {
                let (read, read_for, _) = launched_as(agent, foreign).await;
                assert!(
                    read.is_err() && read_for.is_empty(),
                    "{agent}: {read:?} {read_for:?}"
                );
            }
        })
        .await;
}
