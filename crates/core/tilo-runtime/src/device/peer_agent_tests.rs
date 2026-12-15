//! Admission from the workspace's peer dispatcher, through the runtime's real key sessions,
//! workspace roster and broker. Only the final read action is a fixture.

use std::sync::Arc;

use ed25519_dalek::SigningKey;
use tilo_actions::remote::{
    Caller, CataloguePage, CatalogueQuery, CatalogueRow, InvokeArgument, InvokeRequest,
    ReceiptStatus, RemoteActionMessage, TestProvider, device_agent_id,
};
use tilo_desktop_model::WorkspaceId;
use tilo_user_identity::{AgentScope, DeviceCapabilities, DeviceCert};
use tilo_workspace_service::app_serving::AppActionServer as _;

use super::{Daemon, RuntimeServices as _, device_root_record, tests::isolated_root};
use crate::device::test_support::invoke_action;

const APP: &str = "so.example.page";
const NAME: &str = "Reader";

struct Link {
    daemon: Arc<Daemon>,
    workspace: WorkspaceId,
    id: String,
    key: SigningKey,
    cert: DeviceCert,
    caller: Caller,
}

impl Link {
    fn start(test: &str) -> Option<Self> {
        let root = isolated_root(test)?;
        let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
        let workspace = WorkspaceId::parse(&daemon.workspace().unwrap()).unwrap();
        let identity = tilo_identity::store::load_from_path(device_root_record().unwrap()).unwrap();
        let person = identity.group_public_key();
        let id = device_agent_id(&person, NAME);
        let key = SigningKey::from_bytes(&[0x75; 32]);
        let now = tilo_clock::unix_now_ns();
        let mut cert = DeviceCert {
            user_public_key: person,
            device_public_key: key.verifying_key().to_bytes(),
            device_label: NAME.to_owned(),
            capabilities: DeviceCapabilities::agent_grant(AgentScope::agent_in(
                *workspace.as_uuid().as_bytes(),
                &id,
            )),
            issued_at_ns: now.saturating_sub(60_000_000_000),
            expires_at_ns: Some(now.saturating_add(3_600_000_000_000)),
            signature: [0; 64],
            issuer: None,
        };
        tilo_user_identity::sign_device_cert(&mut cert, &identity).unwrap();
        tilo_rt::app()
            .handle()
            .block_on(daemon.workspaces().enter_agent_key(
                (&key, &cert),
                &workspace.to_string(),
                NAME,
            ))
            .expect("the named agent enters with its own key");
        let access = daemon
            .serving()
            .peer(workspace)
            .unwrap()
            .permissions(cert.device_public_key, tilo_clock::wall())
            .unwrap();
        assert_eq!(access.acting.agent_id(), Some(id.as_str()));
        let caller = Caller::delegated_agent(&id, person, cert.device_public_key)
            .granting(access.granted)
            .in_workspace(workspace.to_string())
            .from_another_device()
            .in_new_execution();
        Some(Self {
            daemon,
            workspace,
            id,
            key,
            cert,
            caller,
        })
    }

    async fn open(
        &self,
    ) -> (
        iroh::Endpoint,
        tilo_peer_state::actions::RemoteDevice,
        Caller,
        Caller,
    ) {
        use crate::device::test_support::endpoint;
        use tilo_peer_state::actions::{ActionService, NoActions};
        let remote = endpoint(&self.key).await;
        let host = self.daemon.serving().endpoint();
        let addr = iroh::EndpointAddr::new(host.id()).with_ip_addr(std::net::SocketAddr::from((
            std::net::Ipv4Addr::LOCALHOST,
            host.bound_sockets().first().unwrap().port(),
        )));
        let asking = ActionService::new(self.key.clone(), Arc::new(NoActions));
        let actions = asking.remote(&remote, &addr, &self.workspace.to_string());
        let list = RemoteActionMessage::CatalogueRequest {
            correlation: 1,
            query: CatalogueQuery::default(),
        };
        let listed = tilo_test_env::within("the peer lists", actions.ask_message(list))
            .await
            .expect("the device answered")
            .expect("the link reached the broker");
        assert!(
            matches!(
                &listed,
                RemoteActionMessage::CatalogueResponse { result: Ok(_), .. }
            ),
            "the existing peer agent lists: {listed:?}"
        );
        let (peer, caller) = self
            .daemon
            .key_runs
            .get()
            .unwrap()
            .admitted_peer(self.workspace, self.cert.device_public_key)
            .expect("the app broker admitted the peer link");
        (remote, actions, peer, caller)
    }

    fn list_agent(&self) {
        let person = self
            .daemon
            .person()
            .unwrap()
            .provider(&self.workspace.to_string())
            .unwrap()
            .admission_caller()
            .unwrap();
        tilo_rt::app()
            .handle()
            .block_on(tilo_app_host::agents::workspace_agent_named(
                self.daemon.workspaces(),
                self.workspace,
                NAME,
                &self.caller,
                &person,
            ))
            .unwrap();
    }

    fn send(
        &self,
        caller: &Caller,
        cert: &DeviceCert,
        message: RemoteActionMessage,
    ) -> RemoteActionMessage {
        self.daemon
            .key_runs
            .get()
            .unwrap()
            .serve_certified(self.workspace, caller, cert, message)
            .expect("the request takes an answer")
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .expect("the key service answered")
    }

    fn lists(
        &self,
        caller: &Caller,
        cert: &DeviceCert,
    ) -> Result<CataloguePage, tilo_actions::remote::ActionCallError> {
        let asked = RemoteActionMessage::CatalogueRequest {
            correlation: 1,
            query: CatalogueQuery::default(),
        };
        let RemoteActionMessage::CatalogueResponse { result, .. } = self.send(caller, cert, asked)
        else {
            panic!("the broker answers with a catalogue or a refusal");
        };
        result
    }

    fn signed_read(&self) -> InvokeRequest {
        let mut request = invoke_action(APP, "page", "read", InvokeArgument::None);
        request.wait_ms = Some(10_000);
        request.signed = Some(Box::new(
            tilo_server_protocol::invocation::sign_invocation_now(
                &self.workspace.to_string(),
                &request,
                &self.cert,
                &self.key,
                tilo_clock::unix_now_ns(),
            )
            .unwrap(),
        ));
        request
    }

    fn invoke(&self, request: InvokeRequest) -> ReceiptStatus {
        let RemoteActionMessage::Receipt(receipt) = self.send(
            &self.caller,
            &self.cert,
            RemoteActionMessage::Invoke(request),
        ) else {
            panic!("the broker answers a call with a receipt");
        };
        receipt.status
    }

    fn denies_other_connection(&self, invocation: tilo_actions::InvocationId) {
        let state = self.send(
            &self.caller,
            &self.cert,
            RemoteActionMessage::observe(invocation),
        );
        assert!(
            matches!(state, RemoteActionMessage::Update { state: None, .. }),
            "a sibling link observes nothing"
        );
        let cancel = self.send(
            &self.caller,
            &self.cert,
            RemoteActionMessage::Cancel { invocation },
        );
        assert!(
            matches!(
                &cancel,
                RemoteActionMessage::CancelResponse { result: Err(_), .. }
            ),
            "a sibling link cannot cancel the action: {cancel:?}"
        );
    }

    fn revoke(&self) {
        let identity = tilo_identity::store::load_from_path(device_root_record().unwrap()).unwrap();
        let mut entry = tilo_user_identity::RevocationEntry {
            user_public_key: self.cert.user_public_key,
            revoked_device_public_key: self.cert.device_public_key,
            revoked_at_ns: tilo_clock::unix_now_ns(),
            reason: tilo_user_identity::RevocationReason::Compromised,
            signature: [0; 64],
        };
        tilo_user_identity::sign_revocation_entry(&mut entry, &identity).unwrap();
        tilo_rt::app()
            .handle()
            .block_on(self.daemon.workspaces().announce_revocations(vec![entry]))
            .unwrap();
    }
}

fn page_provider() -> TestProvider {
    TestProvider::new().with_catalogue(|_, query| {
        let action = tilo_actions::ActionDescriptor {
            did: None,
            state: tilo_actions::ActionState::default(),
            semantic_identity: None,
            address: tilo_actions::ActionAddress::new("page", "read"),
            resource_kind: "page".into(),
            resource_label: "Page".into(),
            action_label: "Read".into(),
            keywords: Vec::new(),
            icon: None,
            description: None,
            locus: tilo_actions::ExecutionLocus::default(),
            kind: tilo_actions::OperationKind::Document,
            contract: tilo_actions::ActionContract {
                kind: tilo_actions::ActionKind::Read,
                ..tilo_actions::ActionContract::default()
            },
            input: tilo_actions::InputSpec::None,
            params: Vec::new(),
            view: None,
        };
        Ok(CataloguePage::from_rows(
            "1".into(),
            vec![CatalogueRow::for_action(APP, APP, action)],
            &query,
        ))
    })
}

#[test]
fn a_named_peer_agent_keeps_its_author_and_its_lifetime() {
    let Some(link) = Link::start(
        "device::services::peer_agent_tests::a_named_peer_agent_keeps_its_author_and_its_lifetime",
    ) else {
        return;
    };
    let page = Arc::new(page_provider());
    let copies = link.daemon.workspaces();
    copies.providers().provide(
        APP,
        APP,
        tilo_workspace_service::workspaces::providers::Reach::Devices,
        Arc::clone(&page) as _,
    );
    assert!(
        link.lists(&link.caller, &link.cert).is_err(),
        "a valid grant cannot create a roster entry"
    );
    for id in [
        &link.id,
        &tilo_member_types::key_agent_id(&link.cert.device_public_key),
    ] {
        assert!(
            tilo_rt::app()
                .handle()
                .block_on(copies.agent_name(&link.workspace.to_string(), id))
                .is_none()
        );
    }
    link.list_agent();
    link.lists(&link.caller, &link.cert)
        .expect("the existing agent is admitted");

    let read = link.signed_read();
    let signature = read.signed.clone();
    let receipt = link.invoke(read);
    assert!(
        matches!(receipt, ReceiptStatus::Completed { .. }),
        "the signed read completes: {receipt:?}"
    );
    assert_eq!(page.asked().len(), 1);
    assert_eq!(
        page.asked().first().unwrap().signed,
        signature,
        "the executor did not re-sign the call"
    );
    let caller = page.callers().last().unwrap().clone();
    assert_eq!(caller.acting().agent_id(), Some(link.id.as_str()));
    assert_eq!(
        caller.acting().acted_for_person(),
        Some(hex::encode(link.cert.user_public_key).as_str())
    );
    assert_eq!(
        caller.device_public_key(),
        Some(&link.cert.device_public_key)
    );
    assert!(caller.is_from_another_device() && caller.is_foreign_device());
    assert!(!caller.is_session_delegated() && !caller.is_own_connection());
    assert_eq!(caller.granted(), link.caller.granted());

    let mut unsigned = link.signed_read();
    unsigned.signed = None;
    let mut changed = link.signed_read();
    changed.target.address.action = "replace".into();
    for request in [unsigned, changed] {
        assert!(matches!(
            link.invoke(request),
            ReceiptStatus::Rejected { .. }
        ));
    }
    link.revoke();
    assert!(link.lists(&link.caller, &link.cert).is_err());
    assert!(matches!(
        link.invoke(link.signed_read()),
        ReceiptStatus::Rejected { .. }
    ));
    assert_eq!(page.asked().len(), 1);
}

#[test]
fn a_named_peer_agent_refuses_another_caller_even_on_an_open_link() {
    let Some(link) = Link::start(
        "device::services::peer_agent_tests::a_named_peer_agent_refuses_another_caller_even_on_an_open_link",
    ) else {
        return;
    };
    link.list_agent();
    let caller = &link.caller;
    let cert = &link.cert;
    let person = cert.user_public_key;
    let key = cert.device_public_key;
    let same_link = |id: &str, root, key| {
        Caller::delegated_agent(id, root, key)
            .granting(caller.granted())
            .in_execution(caller.execution_lease().unwrap())
            .in_workspace(link.workspace.to_string())
            .from_another_device()
    };
    let other = [
        same_link("different", person, key),
        same_link(&tilo_member_types::key_agent_id(&key), person, key),
        same_link(&link.id, [9; 32], key),
        same_link(&link.id, person, [8; 32]),
        caller.clone().through_app("so.example.other"),
        caller.clone().session_handed(),
        caller
            .clone()
            .in_workspace(uuid::Uuid::new_v4().to_string()),
        caller.clone().forwarded_by([8; 32]),
        caller.clone().in_process(),
    ];
    let mut bad = cert.clone();
    bad.signature = [0; 64];
    assert!(link.lists(caller, &bad).is_err());
    for _ in 0..2 {
        for wrong in &other {
            assert!(
                link.lists(wrong, cert).is_err(),
                "a different caller borrowed the run: {wrong:?}"
            );
        }
        link.lists(caller, cert).expect("the real peer still lists");
    }
    let provider = link
        .daemon
        .provider_for(&link.workspace.to_string())
        .unwrap();
    let time = link.daemon.policy_origin.capture().unwrap();
    let (run, admitted) = provider
        .member_session(&link.workspace.to_string(), cert, &time, Some(caller))
        .unwrap();
    let broker = &provider.broker;
    assert!(
        broker
            .certified_agent_run(
                &admitted,
                tilo_app_host::collab_broker::AgentsPerson::Key(cert),
                (&link.id, Some(cert))
            )
            .is_err()
    );
    assert!(broker.certified_key_run(&admitted, cert).is_err());
    caller.retire_execution();
    assert!(link.lists(caller, cert).is_err());
    assert!(
        run.session
            .as_ref()
            .unwrap()
            .check(&admitted, link.daemon.serving())
            .is_err()
    );
    link.lists(&caller.clone().in_new_execution(), cert)
        .expect("another live link has its own run");
}

#[test]
fn a_named_peer_agent_needs_the_exact_live_grant() {
    let Some(link) = Link::start(
        "device::services::peer_agent_tests::a_named_peer_agent_needs_the_exact_live_grant",
    ) else {
        return;
    };
    link.list_agent();
    let caller = &link.caller;
    link.lists(caller, &link.cert).unwrap();
    let identity = tilo_identity::store::load_from_path(device_root_record().unwrap()).unwrap();
    let workspace = *link.workspace.as_uuid().as_bytes();
    for scope in [
        AgentScope::AllWorkspaces,
        AgentScope::Workspace(workspace),
        AgentScope::agent_in([0x22; 16], &link.id),
        AgentScope::agent_in(workspace, "someone-else"),
    ] {
        let mut wrong = link.cert.clone();
        wrong.capabilities = DeviceCapabilities::agent_grant(scope);
        tilo_user_identity::sign_device_cert(&mut wrong, &identity).unwrap();
        assert!(
            link.lists(caller, &wrong).is_err(),
            "another grant was accepted for this link"
        );
    }

    let other_root = SigningKey::from_bytes(&[0x77; 32]);
    let mut foreign = link.cert.clone();
    foreign.user_public_key = other_root.verifying_key().to_bytes();
    tilo_user_identity::sign_device_cert(&mut foreign, &other_root).unwrap();
    let other =
        Caller::delegated_agent(&link.id, foreign.user_public_key, foreign.device_public_key)
            .in_workspace(link.workspace.to_string())
            .from_another_device()
            .in_new_execution();
    assert!(
        link.lists(&other, &foreign).is_err(),
        "another person's agent has no run here"
    );

    let mut expired = link.cert.clone();
    expired.expires_at_ns = Some(tilo_clock::unix_now_ns().saturating_sub(1_000_000_000));
    tilo_user_identity::sign_device_cert(&mut expired, &identity).unwrap();
    assert!(link.lists(caller, &expired).is_err());
    link.lists(caller, &link.cert)
        .expect("the actual grant remains live");

    let less = Caller::delegated_agent(
        &link.id,
        link.cert.user_public_key,
        link.cert.device_public_key,
    )
    .in_workspace(link.workspace.to_string())
    .from_another_device()
    .in_execution(caller.execution_lease().unwrap());
    assert!(!caller.granted().is_empty());
    assert!(
        link.lists(&less, &link.cert).is_err(),
        "a narrowed caller cannot reuse wider grants"
    );
    assert!(link.lists(&less.in_new_execution(), &link.cert).is_err());
}

/// An unscoped catalogue goes through the workspace's app broker. A provider registered
/// with Reach::Devices answers directly on the device service, so use a device-only action
/// here to also prove this peer cannot acquire the host's own access.
#[test]
fn a_named_peer_agent_keeps_the_scope_of_its_signed_connection() {
    let Some(link) = Link::start(
        "device::services::peer_agent_tests::a_named_peer_agent_keeps_the_scope_of_its_signed_connection",
    ) else {
        return;
    };
    link.list_agent();
    let page = Arc::new(page_provider());
    link.daemon.workspaces().providers().provide(
        APP,
        APP,
        tilo_workspace_service::workspaces::providers::Reach::ThisDevice,
        Arc::clone(&page) as _,
    );
    tilo_rt::app().handle().block_on(async {
        let (remote, actions, _, caller) = link.open().await;
        assert_eq!(caller.acting().agent_id(), Some(link.id.as_str()));
        assert!(caller.is_from_another_device() && caller.is_foreign_device());
        assert_eq!(caller.device_public_key(), Some(&link.cert.device_public_key));
        assert_eq!(caller.granted(), link.caller.granted());
        let lease = caller.execution_lease().expect("the host admitted a run");
        assert!(lease.is_live());
        let answer = tilo_test_env::within(
            "the peer answers",
            actions.ask_message(RemoteActionMessage::Invoke(link.signed_read())),
        ).await.expect("the device answered").expect("the link reached the broker");
        assert!(
            matches!(&answer, RemoteActionMessage::Receipt(receipt) if matches!(receipt.status, ReceiptStatus::Rejected { .. })),
            "a foreign caller must not reach a device-only action: {answer:?}",
        );
        assert!(page.asked().is_empty());
        remote.close().await;
        tilo_test_env::within("closing the peer link retires the workspace run", lease.closed()).await;
    });
}

/// The window answers after the initial receipt. The transport must carry that answer to the
/// link that started it, even if a second connection to the same agent asks at the same time.
#[test]
fn a_named_peer_agent_observes_its_deferred_answer_only_on_its_link() {
    use tilo_actions::remote::{InvocationReceipt, UpdateMark};
    use tilo_actions::{ActionOutput, InvocationUpdate};
    let Some(link) = Link::start(
        "device::services::peer_agent_tests::a_named_peer_agent_observes_its_deferred_answer_only_on_its_link",
    ) else {
        return;
    };
    link.list_agent();
    let (finish, pending) = tilo_actions::remote::pending();
    let waiting = std::sync::Mutex::new(Some(pending));
    let page = Arc::new(page_provider().answering(move |_, _| {
        waiting
            .lock()
            .unwrap()
            .take()
            .expect("the action runs only once")
    }));
    link.daemon.workspaces().providers().provide(
        APP,
        APP,
        tilo_workspace_service::workspaces::providers::Reach::Devices,
        Arc::clone(&page) as _,
    );
    let rt = tilo_rt::app().handle();
    let (remote, actions, peer, caller) = rt.block_on(link.open());
    // Submit at the certified app boundary. A registered test provider would take a
    // direct device invocation before it reached the app broker.
    let mut request = link.signed_read();
    request.wait_ms = None;
    let invocation = request.invocation;
    let reply = link.send(&peer, &link.cert, RemoteActionMessage::Invoke(request));
    assert!(
        matches!(&reply, RemoteActionMessage::Receipt(receipt) if matches!(receipt.status, ReceiptStatus::Accepted)),
        "{reply:?}"
    );
    assert_eq!(page.asked().len(), 1);
    assert_eq!(
        page.callers().last().unwrap().execution_id(),
        caller.execution_id()
    );
    let observed = |ask| {
        actions
            .ask_message(ask)
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .expect("the transport answered")
            .expect("the invocation can be followed")
    };
    let state = observed(RemoteActionMessage::observe(invocation));
    let RemoteActionMessage::Update {
        state: Some(state), ..
    } = &state
    else {
        panic!("the peer could not observe its pending action: {state:?}");
    };
    assert!(!state.is_terminal() && state.invocation() == invocation);

    link.denies_other_connection(invocation);
    let waiting = actions.ask_message(RemoteActionMessage::Observe {
        correlation: 2,
        invocation,
        wait_ms: Some(5000),
        seen: Some(UpdateMark::of(&state.update)),
    });
    finish.complete(Ok(InvocationReceipt {
        invocation,
        status: ReceiptStatus::Completed {
            output: ActionOutput {
                value: Some(serde_json::json!({"value": 42})),
                resources: Vec::new(),
            },
        },
    }));
    let reply = waiting
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("a held observation wakes")
        .expect("the same caller receives the update");
    let completed = |message: &RemoteActionMessage| {
        matches!(
            message,
            RemoteActionMessage::Update { state: Some(state), .. }
                if state.invocation() == invocation && matches!(&state.update, InvocationUpdate::Succeeded { output, .. }
                    if output.value == Some(serde_json::json!({"value":42})))
        )
    };
    assert!(completed(&reply), "the action's answer: {reply:?}");
    assert!(completed(&observed(RemoteActionMessage::observe(
        invocation
    ))));
    link.denies_other_connection(invocation);
    assert_eq!(page.asked().len(), 1, "following never repeats an action");
    rt.block_on(remote.close());
}
