//! Two programs the same person let in through their seat. Every case uses
//! the device's real admissions, signed agent keys and workspace service.

use std::sync::Arc;

use tilo_actions::remote::{
    ActionCallError, ActionProvider as _, Caller, CataloguePage, CatalogueQuery, InvocationReceipt,
    InvokeArgument, InvokeRequest, ReceiptStatus, TestProvider, WORKSPACE_INVOCATIONS_PROVIDER,
    device_agent_id,
};
use tilo_actions::{ActionOutput, InvocationId};
use tilo_desktop_model::WorkspaceId;
use tilo_resource::search_index::{IndexDelta, IndexEntry};
use tilo_workspace_records::search::{self, SearchAction};

use super::{
    AgentOrigin, Daemon, RuntimeActionProvider, RuntimeServices as _, tests::isolated_root,
};
use crate::device::test_support::invoke_action;

struct Program {
    run: RuntimeActionProvider,
    caller: Caller,
}

impl Program {
    fn open(daemon: &Daemon, workspace: &str, path: &str) -> Self {
        let host = daemon.provider_for(workspace).unwrap();
        let (run, caller, _, _) = host
            .agent_session_as(
                host.admission().unwrap(),
                &daemon.policy_origin.capture().unwrap(),
                |person| (device_agent_id(person, path), path.to_owned()),
                AgentOrigin::Program { seat: 7, path },
            )
            .unwrap();
        Self { run, caller }
    }

    fn invoke(&self, request: InvokeRequest) -> Result<InvocationReceipt, ActionCallError> {
        self.run
            .invoke(&self.caller, request)
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .unwrap()
    }

    fn find(&self) -> Result<Vec<String>, ActionCallError> {
        let receipt = self.invoke(search::request(&SearchAction::Find {
            needle: "juneboard".to_owned(),
            within: None,
        }))?;
        Ok(search::found(receipt)?
            .into_iter()
            .map(|hit| hit.label)
            .collect())
    }

    fn list(&self) -> Result<CataloguePage, ActionCallError> {
        self.run
            .query(
                &self.caller,
                CatalogueQuery {
                    provider: Some(WORKSPACE_INVOCATIONS_PROVIDER.into()),
                    parent_resource: Some(
                        tilo_action_services::workspace_invocations::RESOURCE.into(),
                    ),
                    ..CatalogueQuery::default()
                },
            )
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .unwrap()
    }

    fn ask(&self) -> InvocationId {
        let request = invoke_action("so.example.design", "cover", "print", InvokeArgument::None);
        let id = request.invocation;
        let agent = self.run.session.as_ref().unwrap().acting();
        let run = crate::device::asked::Run::Agent {
            workspace: self.run.workspace.clone(),
            agent: agent.acting().agent_id().unwrap().into(),
            name: agent.agent_called().unwrap().into(),
        };
        let receipt = self
            .run
            .asked
            .as_ref()
            .unwrap()
            .send(
                run,
                &self.caller,
                (Arc::new(TestProvider::new()), agent.clone()),
                request,
                Some(tilo_actions::remote::asked::AskedFacts {
                    verb: "print".into(),
                    ..Default::default()
                }),
            )
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .unwrap()
            .unwrap();
        assert!(matches!(receipt.status, ReceiptStatus::Accepted));
        id
    }
}

#[test]
fn a_program_searches_only_its_workspace_and_respects_home_denial() {
    use tilo_action_policy::{Answer, roles::agent_device_grant};
    use tilo_desktop_model::ownership::{DESKTOP_APP, DESKTOP_DOCUMENT};
    use tilo_peer_state::workspace_membership::WorkspaceMembershipCommand;
    use tilo_workspace_search::IndexKey;

    let Some(root) = isolated_root(
        "device::services::program_scope_tests::a_program_searches_only_its_workspace_and_respects_home_denial",
    ) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let here = daemon.workspace().unwrap();
    let elsewhere = WorkspaceId::new();
    tilo_rt::app()
        .handle()
        .block_on(daemon.serving().found(elsewhere, "Other"))
        .unwrap();
    let elsewhere = elsewhere.to_string();
    let run = daemon.provider_for(&here).unwrap();
    let owner = Program {
        caller: run.admission_caller().unwrap(),
        run,
    };
    let reader = Program::open(&daemon, &here, "/test/reader");
    let cert = daemon.serving().device_cert();
    let user = hex::encode(cert.user_public_key);
    let search = daemon.serving().search().unwrap();
    for (ws, title) in [
        (&here, "Juneboard here"),
        (&elsewhere, "Juneboard elsewhere"),
    ] {
        search.index().apply(
            &IndexKey::new(DESKTOP_APP, ws, DESKTOP_DOCUMENT),
            IndexDelta {
                upsert: vec![IndexEntry {
                    key: title.to_owned(),
                    resource: title.to_owned(),
                    title: title.to_owned(),
                    ..IndexEntry::default()
                }],
                ..IndexDelta::default()
            },
        );
    }
    // The seat is a recorder. No real folder is opened.
    let seat = Arc::new(TestProvider::new().completing(|_| ActionOutput {
        value: Some(serde_json::json!([])),
        ..ActionOutput::default()
    }));
    daemon
        .workspaces()
        .providers()
        .serve_seat(seat.clone(), None, Some(7));
    let home_reads = || {
        seat.take_asked()
            .into_iter()
            .filter(|ask| ask.target.address.resource == tilo_app_host::seat::calls::HOME_FILES)
            .count()
    };
    let all = owner.find().unwrap();
    assert!(all.iter().any(|s| s == "Juneboard here"), "{all:?}");
    assert!(all.iter().any(|s| s == "Juneboard elsewhere"), "{all:?}");
    assert_eq!(home_reads(), 1);
    let permitted = reader.find().unwrap();
    assert!(
        permitted.iter().any(|s| s == "Juneboard here"),
        "{permitted:?}"
    );
    assert!(
        !permitted.iter().any(|s| s == "Juneboard elsewhere"),
        "{permitted:?}"
    );
    // The later denial applies on the already-open session.
    assert_eq!(home_reads(), 1, "the agent was granted the device");
    let grant = agent_device_grant(
        &here,
        (
            &device_agent_id(&cert.user_public_key, "/test/reader"),
            &user,
        ),
        &cert.device_public_key,
        Answer::Deny,
        &user,
    );
    tilo_rt::app()
        .handle()
        .block_on(daemon.workspaces().commit_own_change(
            &here,
            WorkspaceMembershipCommand::Grant { grant },
            None,
        ))
        .unwrap();
    let visible = reader.find().unwrap();
    assert_eq!(home_reads(), 0, "the agent was denied this device's home");
    assert!(
        !visible.iter().any(|s| s == "Juneboard elsewhere"),
        "{visible:?}"
    );
}

#[test]
fn a_program_follows_and_withdraws_its_own_question_only() {
    let Some(root) = isolated_root(
        "device::services::program_scope_tests::a_program_follows_and_withdraws_its_own_question_only",
    ) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let first = Program::open(&daemon, &workspace, "/test/first");
    let second = Program::open(&daemon, &workspace, "/test/second");
    let id = first.ask();
    let store = daemon.workspaces().asked_store().unwrap();
    let waiting = |caller: &Caller| {
        store
            .waiting_for_caller(&workspace, caller)
            .iter()
            .any(|question| question.invocation == id)
    };
    let cancel = || {
        invoke_action(
            WORKSPACE_INVOCATIONS_PROVIDER,
            id.0.to_string(),
            tilo_action_services::workspace_invocations::CANCEL,
            InvokeArgument::None,
        )
    };
    let owner = daemon
        .provider_for(&workspace)
        .unwrap()
        .admission_caller()
        .unwrap();
    assert!(waiting(&owner));
    assert!(waiting(&first.caller));
    assert!(!waiting(&second.caller));
    let reads_question = |run: &Program| {
        use tilo_actions::remote::{ResourceAddress, ResourceCopy};
        let address = ResourceAddress {
            workspace: workspace.clone(),
            app: WORKSPACE_INVOCATIONS_PROVIDER.into(),
            record: id.0.to_string(),
        };
        let reads = run.run.resource_reads().unwrap();
        match tilo_rt::app()
            .handle()
            .block_on(reads.read(&run.caller, &address))
            .unwrap()
        {
            ResourceCopy::Reading { value, .. } => !value["asked"].is_null(),
            ResourceCopy::Absent => false,
            _ => panic!("the question must be a reading"),
        }
    };
    let row = |run: &Program| {
        run.list()
            .unwrap()
            .rows
            .into_iter()
            .filter(|row| row.resource.id == id.0.to_string())
            .collect::<Vec<_>>()
    };
    let own = row(&first);
    assert_eq!(own.len(), 1);
    assert!(
        own.iter().all(|row| row.action.is_none()),
        "only the person may answer"
    );
    assert!(row(&second).is_empty());
    assert!(reads_question(&first));
    assert!(!reads_question(&second));
    assert!(matches!(
        second.invoke(cancel()).unwrap().status,
        ReceiptStatus::Rejected { .. }
    ));
    assert!(waiting(&owner));
    assert!(matches!(
        first.invoke(cancel()).unwrap().status,
        ReceiptStatus::Completed { .. }
    ));
    assert!(!waiting(&owner));
}

#[test]
fn stopping_a_program_ends_its_search_and_listing_alone() {
    let Some(root) = isolated_root(
        "device::services::program_scope_tests::stopping_a_program_ends_its_search_and_listing_alone",
    ) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().unwrap();
    let first = Program::open(&daemon, &workspace, "/test/first");
    let second = Program::open(&daemon, &workspace, "/test/second");
    let id = first.caller.execution_id().unwrap().to_string();
    let copies = daemon.workspaces();
    copies.agent_opened(
        &id,
        &workspace,
        "First",
        None,
        &Arc::new(tokio::sync::Notify::new()),
    );
    first.find().unwrap();
    first.list().unwrap();
    assert!(copies.stop_agent(&workspace, "First"));
    assert!(first.find().is_err());
    assert!(first.list().is_err());
    second.list().unwrap();
    second.find().unwrap();
    copies.agent_closed(&id);
    first.caller.retire_execution();
    assert!(first.find().is_err());
    assert!(first.list().is_err());
}
