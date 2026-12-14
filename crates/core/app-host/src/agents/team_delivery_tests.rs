//! Exercise the team's real roster and shortcut writes against a workspace with a single
//! certified agent. Only Chat's provider and its rich text encoder stand in for an app.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a failing fixture fails its test"
)]

use std::sync::atomic::Ordering;

use ed25519_dalek::SigningKey;
use tilo_actions::remote::TestProvider;
use tilo_user_identity::{AgentScope, DeviceCapabilities, DeviceCert};
use tilo_workspace_service::tl_records::RichText;
use tilo_workspace_service::workspaces::fixtures::{TestHost, device_cert};

use super::*;
use crate::agents::{self, agent_keys::AgentKeys, device_turn_tests, going};

/// A grant for Scout alone. A child trying to obtain a grant of its own is refused.
struct ScoutKey(SigningKey, DeviceCert, AtomicBool);

impl AgentKeys for ScoutKey {
    fn grant(
        &self,
        _: WorkspaceId,
        agent: &str,
        _: &str,
        person: [u8; 32],
    ) -> Result<[u8; 32], String> {
        if agent == "scout" && person == self.1.user_public_key && !self.2.load(Ordering::SeqCst) {
            Ok(self.1.device_public_key)
        } else {
            Err("no live grant".into())
        }
    }

    fn sign(
        &self,
        workspace: WorkspaceId,
        key: &[u8; 32],
        request: &mut InvokeRequest,
    ) -> Result<(), String> {
        self.made(key).ok_or("no live grant")?;
        agents::FixedKeys.sign(workspace, key, request)
    }

    fn made(&self, key: &[u8; 32]) -> Option<(DeviceCert, SigningKey)> {
        (*key == self.1.device_public_key && !self.2.load(Ordering::SeqCst))
            .then(|| (self.1.clone(), self.0.clone()))
    }
}

struct Text;

impl RichText for Text {
    fn reference(&self, _: &str, _: &tilo_reference::Embed) -> Result<Value, String> {
        Err("this test sends only mentions".to_owned())
    }

    fn mention(&self, _: &str, to: &tilo_reference::Embed, text: &str) -> Result<Value, String> {
        let tilo_reference::Embed::Member(member) = to else {
            return Err("a worker is a workspace member".into());
        };
        Ok(json!({"member": member.mark_value(), "text": text}))
    }
}

struct Team {
    _scratch: tempfile::TempDir,
    host: TestHost,
    keys: Arc<ScoutKey>,
    service: Arc<TurnTeam>,
    caller: Caller,
}

impl Team {
    async fn new(chat: Arc<TestProvider>, in_chat: bool) -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let (host, workspace, person) = device_turn_tests::scout_on_a_device(scratch.path()).await;
        let workspaces = host.workspaces().clone();
        let who = workspaces.device_cert().user_public_key;
        let workspace_id = WorkspaceId::parse(&workspace).unwrap();
        let (key, cert) = device_cert(
            &SigningKey::from_bytes(&[1; 32]),
            "Scout",
            DeviceCapabilities::agent_grant(AgentScope::agent_in(
                *workspace_id.as_uuid().as_bytes(),
                "scout",
            )),
        );
        let keys = Arc::new(ScoutKey(key, cert, AtomicBool::default()));
        let engine = ServerAgents::on_device(workspaces.clone(), chat, keys.clone());
        let mut turn = going::tests::wrote("Delegate this");
        turn.person = person;
        if !in_chat {
            let agents::Ask::Triggered(place) = &mut turn.ask;
            place.app = agent_shortcuts::TASKS.to_owned();
            place.kind = agent_shortcuts::TASK.to_owned();
        }
        let doc = collab_types::workspace_document_id(KIND);
        let roster = workspaces
            .read_resource::<WorkspaceAgents>(&workspace, (OWNER, &doc))
            .await
            .unwrap()
            .unwrap();
        turn.agent = roster
            .get(&Id::from_raw("scout".to_owned()))
            .unwrap()
            .clone();
        let agent = engine
            .agent_caller(workspace_id, &turn.agent, who)
            .await
            .unwrap();
        let scope = TurnScope {
            provider: agents::WorkspaceActionProvider::new(engine.actions.clone(), workspace_id),
            workspace: workspace.clone(),
            workspace_id,
            agent: agent.clone(),
            rich_text: Some(Arc::new(Text)),
            replies: Arc::clone(&engine.replies),
        };
        let caller = scope.reply(&turn).caller;
        let inline = InlineContext::new(
            engine,
            workspace,
            workspace_id,
            turn.clone(),
            agent,
            Arc::default(),
            false,
        );
        let service = TurnTeam::for_turn(&workspaces, &turn, &scope, inline, None).await;
        Self {
            _scratch: scratch,
            host,
            keys,
            service,
            caller,
        }
    }

    async fn ask(&self, verb: &str, args: Value) -> InvocationUpdate {
        let request = agents::invocation_of(
            RemoteActionTarget {
                provider: PROVIDER.to_owned(),
                address: tilo_actions::ActionAddress::new(TEAM, verb),
            },
            InvokeArgument::json(args),
        );
        self.service
            .take(&self.caller, &request)
            .await
            .expect("an authorized team call")
    }

    async fn start(&self) -> InvocationUpdate {
        self.ask(
            START,
            json!({"id":"reviewer","name":"Reviewer","job":"Check the sources"}),
        )
        .await
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_chat_route_refuses_before_registering_a_worker() {
    let team = Box::pin(Team::new(Arc::new(TestProvider::new()), false)).await;
    let InvocationUpdate::Failed { error, .. } = team.start().await else {
        panic!("no conversation exists to deliver a job")
    };
    assert_eq!(error.message, NO_ROUTE);
    assert!(
        team.service
            .list()
            .await
            .unwrap()
            .get(&Id::from_raw("reviewer".to_owned()))
            .is_none()
    );
    team.host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn chat_denial_releases_the_place_and_removes_only_the_new_trigger() {
    let chat = Arc::new(TestProvider::new().answering(|_, _| {
        Pending::ready(Err(NotTaken::Refused {
            reason: "Chat refused the assignment".to_owned(),
        }))
    }));
    let team = Box::pin(Team::new(chat.clone(), true)).await;
    let InvocationUpdate::Failed { error, .. } = team.start().await else {
        panic!("a refused delivery must not report success")
    };
    assert!(
        error.message.contains("Chat refused the assignment"),
        "{}",
        error.message
    );
    assert_eq!(chat.asked().len(), 1);
    assert_eq!(
        team.service.one("reviewer").await.unwrap()["stands"],
        "stopped"
    );
    assert!(
        team.service
            .saved_trigger(&agent_shortcuts::mention_shortcut_id("reviewer"))
            .await
            .unwrap()
            .is_none()
    );
    team.host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worker_receives_its_own_mentions_and_runs_only_under_the_heads_current_grant() {
    let chat = Arc::new(TestProvider::new());
    let team = Box::pin(Team::new(chat.clone(), true)).await;
    let started = team.start().await;
    assert!(
        matches!(started, InvocationUpdate::Succeeded { .. }),
        "{started:?}"
    );
    let service = &team.service;
    let trigger_id = agent_shortcuts::mention_shortcut_id("reviewer");
    let (trigger, signature) = service.saved_trigger(&trigger_id).await.unwrap().unwrap();
    assert_eq!(signature.unwrap().agent.as_deref(), Some("scout"));
    assert!(agents::sub_agents::is_mention_trigger(&trigger));
    let roster = service.list().await.unwrap();
    let child = roster.get(&Id::from_raw("reviewer".to_owned())).unwrap();
    let engine = &service.inline.agents;
    let mut known = None;
    engine.read_answering(&mut known).await;
    assert!(
        service
            .saved_trigger(&agent_shortcuts::shortcut_id("reviewer"))
            .await
            .unwrap()
            .is_none(),
        "the worker must not receive inbox or other default triggers"
    );
    let eligibility = service.workspaces.agent_keys().unwrap();
    eligibility
        .acts_as(&service.workspace, "reviewer")
        .await
        .unwrap();
    let person = service.workspaces.device_cert().user_public_key;
    let worker = engine
        .agent_caller(service.workspace_id, child, person)
        .await
        .unwrap();
    assert_eq!(worker.approved_agent(), Some("scout"));
    assert_eq!(worker.acting().agent_id(), Some("reviewer"));
    let note = team
        .ask(NOTE, json!({"agent":"reviewer","text":"Check dates too"}))
        .await;
    assert!(
        matches!(note, InvocationUpdate::Succeeded { .. }),
        "{note:?}"
    );
    assert_eq!(chat.asked().len(), 2);
    let mut paused = trigger;
    paused.paused = true;
    team.keys
        .sign_shortcut(
            service.workspace_id,
            &team.keys.1.device_public_key,
            "scout",
            &mut paused,
        )
        .unwrap();
    service
        .change_trigger(ShortcutChange::Save(Box::new(paused)))
        .await
        .unwrap();
    let note = team
        .ask(NOTE, json!({"agent":"reviewer","text":"Do not send"}))
        .await;
    assert!(matches!(note, InvocationUpdate::Failed { .. }));
    assert_eq!(chat.asked().len(), 2);
    team.keys.2.store(true, Ordering::SeqCst);
    assert!(
        eligibility
            .acts_as(&service.workspace, "reviewer")
            .await
            .is_err()
    );
    assert!(
        engine
            .agent_caller(service.workspace_id, child, person)
            .await
            .is_err()
    );
    let retired =
        WorkspaceAgents::RETIRE_AGENT.with(tilo_workspace_agent::workspace_agents::RetireAgent {
            agent: Id::from_raw("reviewer".to_owned()),
        });
    let owner = Caller::local_person(hex::encode(person)).in_workspace(service.workspace.clone());
    service.on_list(retired, &owner).await.unwrap();
    engine.read_answering(&mut known).await;
    assert!(service.saved_trigger(&trigger_id).await.unwrap().is_none());
    team.host.shutdown().await;
}
