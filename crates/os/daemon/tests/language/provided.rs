//! A provider the device registers ([`Daemon::provide`](tilo_runtime::device::services::Daemon::provide))
//! answers every caller the same: a key's agent calling `tilo_do` on the device, and another
//! device of the person's over the device link (`tilo-actions/1`), each admitted by the
//! workspace's grants before the provider sees the call.

use std::sync::Arc;

use serde_json::json;
use tilo_actions::remote::{
    ActionCallError, RemoteActionTarget, TestProvider, WORKSPACE_AGENT_DELETE,
    WORKSPACE_GOVERNANCE_PROVIDER,
};
use tilo_actions::remote::{CataloguePage, CatalogueProvider, CatalogueRow, InvokeArgument};
use tilo_actions::{ActionAddress, ActionOutput, InvocationUpdate};
use tilo_user_identity::{AgentScope, DeviceCapabilities};

use crate::language::host;
use crate::language::host::said;

const PROVIDER: &str = "so.tilo.probe";

/// A provider offering `probe#ping`, answering each call with what it was asked to echo.
fn probe() -> Arc<TestProvider> {
    Arc::new(
        TestProvider::new()
            .with_catalogue(|caller, query| {
                let row = CatalogueRow::for_action(
                    PROVIDER,
                    PROVIDER,
                    tilo_actions::ActionDescriptor {
                        did: None,
                        state: tilo_actions::ActionState::default(),
                        semantic_identity: None,
                        address: ActionAddress::new("probe", "ping"),
                        resource_kind: "probe".into(),
                        resource_label: "Probe".into(),
                        action_label: "Ping".into(),
                        keywords: Vec::new(),
                        icon: None,
                        description: None,
                        locus: tilo_actions::ExecutionLocus::ClientLocal,
                        kind: tilo_actions::OperationKind::Effect,
                        contract: tilo_actions::ActionContract::default(),
                        input: tilo_actions::InputSpec::None,
                        params: vec![tilo_actions::ActionParam::required(
                            "echo",
                            tilo_actions::ParamType::Text,
                            "What the probe answers",
                        )],
                        view: None,
                    },
                );
                let mut page = CataloguePage::from_rows("1".into(), vec![row], &query);
                if query.provider.is_none() {
                    page.providers.push(CatalogueProvider {
                        provider: PROVIDER.into(),
                        app_id: PROVIDER.into(),
                        workspace: caller.workspace().unwrap_or_default().to_owned(),
                        document_id: String::new(),
                        browsable: true,
                        live: false,
                    });
                }
                Ok(page)
            })
            .completing(|request| {
                let echo = match &request.argument {
                    InvokeArgument::Json(arguments) => arguments.get("echo").cloned(),
                    _ => None,
                };
                ActionOutput {
                    value: echo,
                    ..ActionOutput::default()
                }
            }),
    )
}

/// A key's agent on the device runs a registered provider's action with `tilo_do`, as
/// `tilo do -w` does: the device's dispatch hands it to the provider.
#[test]
fn a_registered_provider_answers_a_call_made_on_the_device() {
    host::run(|host| async move {
        let probe = probe();
        host.daemon().provide(PROVIDER, Arc::clone(&probe) as _);
        let workspace = host.workspace().to_owned();
        let key = host.key("Ada's script");

        let (done, failed) = said(
            &key.tool(
                "tilo_do",
                &json!({"workspace": workspace, "path": "probe#ping", "args": {"echo": "here"}}),
            )
            .await,
        );

        assert!(!failed, "{done}");
        assert!(done.contains("here"), "the provider's answer: {done}");
        let asked = probe.asked();
        assert_eq!(asked.len(), 1, "the provider was asked once: {asked:?}");
        assert_eq!(asked[0].target.provider, PROVIDER);
        // The call is the key's, as its run was admitted, not the person's at this desktop: the
        // workspace's grants and who is here see the key's own device.
        let callers = probe.callers();
        assert!(
            callers[0].device_public_key().is_some(),
            "the provider is called as the key's admitted run: {callers:?}"
        );
    });
}

/// Another device of the person's asks the same provider over the device link and is answered
/// the same.
#[test]
fn a_registered_provider_answers_the_same_call_from_another_device() {
    host::run(|host| async move {
        let probe = probe();
        host.daemon().provide(PROVIDER, Arc::clone(&probe) as _);
        let workspace = host.workspace().to_owned();
        let laptop = host.member("Ada's laptop", &workspace).await;

        let answered = laptop
            .call(
                PROVIDER,
                ActionAddress::new("probe", "ping"),
                &json!({"echo": "there"}),
            )
            .await;

        let Ok(InvocationUpdate::Succeeded { output, .. }) = answered else {
            panic!("the laptop's call is answered: {answered:?}");
        };
        assert_eq!(output.value, Some(json!("there")));
        assert_eq!(probe.asked().len(), 1, "the provider was asked once");
    });
}

/// An agent's key calls as the agent its workspace lists, whether its program calls the API or
/// dials the device link and signs each call with the key: the provider is called by the key's
/// agent, `grant-<key>`, named as the key is, never by its person. Once the person takes the
/// agent out of the workspace, the key's next call on either path is refused in words and never
/// reaches the provider. A stranger's agent key is listed nowhere.
#[test]
fn an_agent_keys_calls_are_its_listed_agents_until_its_person_takes_it_out() {
    host::run(|host| async move {
        let probe = probe();
        host.daemon().provide(PROVIDER, Arc::clone(&probe) as _);
        let workspace = host.workspace().to_owned();
        let (key, cert) = host.certify(
            "Ada's backend",
            DeviceCapabilities::agent_grant(AgentScope::AllWorkspaces),
        );
        let agent = tilo_member_types::key_agent_id(&cert.device_public_key);
        let api = host.key_held(key.clone(), cert.clone());
        let ping = |echo: &str| json!({"workspace": workspace, "path": "probe#ping", "args": {"echo": echo}});
        let link = host.dial(key.clone(), Some(cert.clone()), &workspace).await;
        let signed_ping = |echo: &str| {
            let mut request = host::call(
                PROVIDER,
                ActionAddress::new("probe", "ping"),
                &json!({"echo": echo}),
            );
            request.signed = Some(Box::new(
                tilo_server_protocol::invocation::sign_invocation_now(
                    &workspace,
                    &request,
                    &cert,
                    &key,
                    tilo_clock::unix_now_ns(),
                )
                .unwrap(),
            ));
            request
        };

        let (done, failed) = said(&api.tool("tilo_do", &ping("on the api")).await);
        assert!(!failed, "the key's agent calls on the API: {done}");
        assert_eq!(
            probe.asked().len(),
            1,
            "the API's call reached the provider: {done}"
        );
        let linked = link.send(signed_ping("over the link")).await;
        let Ok(InvocationUpdate::Succeeded { output, .. }) = &linked else {
            panic!("the key's agent calls over the device link: {linked:?}");
        };
        assert_eq!(output.value, Some(json!("over the link")), "{linked:?}");
        assert_eq!(probe.asked().len(), 2, "both calls reached the provider");
        let callers = probe.callers();
        for caller in &callers {
            assert_eq!(
                caller.acting().agent_id(),
                Some(agent.as_str()),
                "the provider is called by the key's agent: {caller:?}"
            );
        }
        assert_eq!(
            host.daemon()
                .workspaces()
                .agent_name(&workspace, &agent)
                .await
                .as_deref(),
            Some("Ada's backend"),
            "the workspace lists the key's agent under the key's name"
        );

        // A stranger's agent key is refused and listed nowhere.
        let stranger = ed25519_dalek::SigningKey::from_bytes(&[42; 32]);
        let (stranger_key, stranger_cert) = host::certified(
            &stranger,
            stranger.verifying_key().to_bytes(),
            "Ada's backend",
            DeviceCapabilities::agent_grant(AgentScope::AllWorkspaces),
        );
        let strangers = tilo_member_types::key_agent_id(&stranger_cert.device_public_key);
        let answered = host
            .key_held(stranger_key, stranger_cert)
            .tool("tilo_do", &ping("a stranger"))
            .await;
        assert!(
            answered.is_null() || answered["isError"] == true,
            "a stranger's key calls nothing: {answered}"
        );
        assert_eq!(
            probe.asked().len(),
            2,
            "a stranger's call reached no provider"
        );
        assert_eq!(
            host.daemon()
                .workspaces()
                .agent_name(&workspace, &strangers)
                .await,
            None,
            "a stranger's key is not listed"
        );

        let computer = host.member("Ada's computer", &workspace).await;
        let retired = computer
            .call(
                WORKSPACE_GOVERNANCE_PROVIDER,
                RemoteActionTarget::workspace_governance(&workspace, WORKSPACE_AGENT_DELETE)
                    .address,
                &json!({"agent": agent}),
            )
            .await;
        assert!(
            matches!(retired, Ok(InvocationUpdate::Succeeded { .. })),
            "the person takes the agent out: {retired:?}"
        );
        let (refused, failed) = said(&api.tool("tilo_do", &ping("after")).await);
        assert!(failed, "the taken-out agent's key calls nothing: {refused}");
        assert!(
            refused.contains("taken out of the workspace"),
            "the refusal says the agent is not the workspace's: {refused}"
        );
        let linked = link.send(signed_ping("after, over the link")).await;
        assert!(
            matches!(
                &linked,
                Err(ActionCallError::Refused { reason }) if reason.contains("taken out of the workspace")
            ),
            "the taken-out agent's key calls nothing over the link, and is told why: {linked:?}"
        );
        // Each signed call is decided on its own, on the record as it is now: none gets through.
        let again = link.send(signed_ping("once more, over the link")).await;
        assert!(
            matches!(
                &again,
                Err(ActionCallError::Refused { reason }) if reason.contains("taken out of the workspace")
            ),
            "{again:?}"
        );
        assert_eq!(
            probe.asked().len(),
            2,
            "no call of the taken-out agent's reached the provider"
        );
    });
}
