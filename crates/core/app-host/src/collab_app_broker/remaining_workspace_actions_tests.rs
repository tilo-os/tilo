#![allow(
    clippy::significant_drop_tightening,
    reason = "every test here keeps its fixture and guards alive through its assertions"
)]
use super::*;
use crate::services::{ProcessServices, WorkspaceGovernanceRequest, WorkspaceGovernanceServices};
use crate::test_support::WorkspaceId;
use std::sync::Mutex;
use tilo_actions::remote::{InvokeArgument, RemoteActionTarget};

thread_local! {
    static EFFECT_BARRIER: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = std::cell::RefCell::default();
}

pub(super) fn at_effect_barrier() {
    let hook = EFFECT_BARRIER.with(|hook| hook.borrow_mut().take());
    if let Some(hook) = hook {
        hook();
    }
}

tilo_test_env::scenario! {
    fn registered_services_and_library_recheck_after_ownership;

    phase registered_services_recheck_original_certificate_after_signed_admission;
    {
        use super::super::provided::signed_test_support::Fixture;
        for kind in 0..3 {
            let governance = Arc::new(Governance::default());
            let keyboard = Arc::new(Keyboard::default());
            let library = Arc::new(Library::default());
            let services = ProcessServices {
                workspace_governance: Some(governance.clone()),
                keyboard_shortcuts: Some(keyboard.clone()),
                shortcut_library: Some(library.clone()),
                ..Default::default()
            };
            let f = if kind == 1 {
                Fixture::new(services, false)
            } else {
                Fixture::new_certified(services)
            };
            let directory = tempfile::tempdir().unwrap();
            let (_, _, _, _, mut request) = fixture(directory.path());
            request.target.provider = tilo_actions::remote::workspace_provider(&f.workspace);
            request.target.address = match kind {
                0 => tilo_actions::ActionAddress::new("workspace", "inspect"),
                1 => tilo_actions::ActionAddress::new("keyboard-shortcuts", "rebind"),
                _ => tilo_actions::ActionAddress::new(crate::automation::LIBRARY_RESOURCE, "list"),
            };
            let admitted = f.admission_check(&request);
            let authority = f.authority.clone();
            EFFECT_BARRIER.with(|hook| {
                *hook.borrow_mut() = Some(Box::new(move || {
                    admitted();
                    authority
                        .revoked
                        .store(true, std::sync::atomic::Ordering::SeqCst);
                }));
            });
            let (workspace, actor, now) = f
                .state
                .decide_for(&f.caller, &f.workspace, |workspace, actor, now| {
                    (workspace.clone(), actor.clone(), now)
                })
                .unwrap();
            assert!(
                f.state
                    .start_remaining_workspace_action(
                        &f.caller,
                        Some(&f.origin),
                        (&workspace, &actor, now),
                        &request,
                        None
                    )
                    .unwrap()
                    .is_err()
            );
            assert!(governance.0.lock().unwrap().is_empty());
            assert_eq!(keyboard.0.load(std::sync::atomic::Ordering::Relaxed), 0);
            assert!(library.0.lock().unwrap().is_empty());
            let record = f.assert_signed(&request, true);
            assert!(!record.uncertain);
            assert!(
                matches!(record.update, InvocationUpdate::Failed { ref error, .. } if error.code == "host_action_refused")
            );
            assert!(EFFECT_BARRIER.with(|hook| hook.borrow().is_none()));
        }
    }

    phase library_replans_after_ownership_instead_of_applying_a_stale_delete;
    {
        let directory = tempfile::tempdir().unwrap();
        let (_, _, mut workspace, caller, mut request) = fixture(directory.path());
        workspace.shortcuts.push(
            serde_json::from_value(serde_json::json!({"id":"saved","name":"Saved","steps":[]}))
                .unwrap(),
        );
        let mut tree = crate::test_support::WorkspaceTree::default();
        tree.workspaces.push(workspace.clone());
        let tree = tree.shared();
        let library = Arc::new(Library::default());
        let (state, _) = AppBrokerState::test_state(
            Some(tree.authority()),
            ProcessServices {
                shortcut_library: Some(library.clone()),
                ..Default::default()
            },
        );
        *state.journal.lock().unwrap() = Ok(Some(
            tilo_invocation_journal::InvocationJournal::open(
                &directory.path().join("library"),
            )
            .unwrap(),
        ));
        request.target.address =
            tilo_actions::ActionAddress::new(crate::automation::LIBRARY_RESOURCE, "delete");
        request.confirmation = Some(crate::collab_app_broker::person_approved("workspace", tilo_actions::InvocationId::new()));
        request.argument =
            InvokeArgument::Json(serde_json::from_value(serde_json::json!({"id": "saved"})).unwrap());
        let argument = request.argument.to_slot();
        let current = tree.clone();
        EFFECT_BARRIER.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                current.write().workspaces[0].shortcuts.clear();
            }));
        });
        let actor = BrokerActor::for_caller(&caller);
        assert!(
            state
                .start_remaining_workspace_action(
                    &caller,
                    None,
                    (&workspace, &actor, 0),
                    &request,
                    argument.as_deref()
                )
                .unwrap()
                .is_err()
        );
        assert!(library.0.lock().unwrap().is_empty());
        assert!(tree.read().workspaces[0].shortcuts.is_empty());
        assert!(EFFECT_BARRIER.with(|hook| hook.borrow().is_none()));
    }

    phase keyboard_and_library_effects_require_admission_and_keep_request_identity;
    {
        use tilo_invocation_journal::{BarrierFailure, InvocationJournal};
        for failure in [
            Some(BarrierFailure::File),
            Some(BarrierFailure::Directory),
            Some(BarrierFailure::AfterAdmission),
            None,
        ] {
            for keyboard in [false, true] {
                let root = tempfile::tempdir().unwrap();
                let (_, _, mut workspace, caller, mut request) = fixture(root.path());
                let keys = Arc::new(Keyboard::default());
                let library = Arc::new(Library::default());
                workspace.shortcuts.push(
                    serde_json::from_value(serde_json::json!({"id":"saved","name":"Saved","steps":[]}))
                        .unwrap(),
                );
                let mut tree = crate::test_support::WorkspaceTree::default();
                tree.workspaces.push(workspace.clone());
                let (state, _) = AppBrokerState::test_state(
                    Some(tree.shared().authority()),
                    ProcessServices {
                        keyboard_shortcuts: Some(keys.clone()),
                        shortcut_library: Some(library.clone()),
                        ..Default::default()
                    },
                );
                let mut journal = InvocationJournal::open(&root.path().join("effects")).unwrap();
                journal.fail_at = failure;
                *state.journal.lock().unwrap() = Ok(Some(journal));
                let (resource, action) = if keyboard {
                    ("keyboard-shortcuts", "rebind")
                } else {
                    request.argument = InvokeArgument::Json(
                        serde_json::from_value(serde_json::json!({"id": "saved"})).unwrap(),
                    );
                    (crate::automation::LIBRARY_RESOURCE, "delete")
                };
                let argument = request.argument.to_slot();
                request.target.address = tilo_actions::ActionAddress::new(resource, action);
                if !keyboard {
                    request.confirmation = Some(crate::collab_app_broker::person_approved("workspace", tilo_actions::InvocationId::new()));
                }
                let actor = BrokerActor::for_caller(&caller);
                let result = state
                    .start_remaining_workspace_action(
                        &caller,
                        None,
                        (&workspace, &actor, 0),
                        &request,
                        argument.as_deref(),
                    )
                    .unwrap();
                assert_eq!(
                    result.is_ok(),
                    failure.is_none(),
                    "keyboard={keyboard}: {result:?}"
                );
                assert_eq!(
                    keys.0.load(std::sync::atomic::Ordering::Relaxed),
                    usize::from(keyboard && failure.is_none())
                );
                let stored = library.0.lock().unwrap();
                if !keyboard && failure.is_none() {
                    assert_eq!(stored.len(), 1);
                    assert_eq!(stored[0].0, request.invocation);
                    assert_eq!(stored[0].1, request.context.clone().unwrap());
                } else {
                    assert!(stored.is_empty());
                }
            }
        }
    }
}

/// An agent of the person never reaches the person's reach by presenting the person's
/// admission: a registered workspace action the person may run, and the agent holds no grant
/// for, is refused to it and never runs. The certified host refuses to serve the agent at all;
/// and a call that still arrived with the person's admission as its origin is refused.
#[test]
fn an_agent_on_the_persons_admission_never_acts_as_the_person() {
    use super::super::provided::signed_test_support::Fixture;
    let governance = Arc::new(Governance::default());
    let f = Fixture::new_certified(ProcessServices {
        workspace_governance: Some(governance.clone()),
        ..Default::default()
    });
    let directory = tempfile::tempdir().unwrap();
    let (_, _, _, _, mut request) = fixture(directory.path());
    request.target.provider = tilo_actions::remote::workspace_provider(&f.workspace);
    let run = |caller: &Caller, request: &InvokeRequest| {
        // The workspace is decided for this caller, as a provider decides it; one it may not act
        // in at all is refused there.
        let Some((workspace, actor, now)) =
            f.state
                .decide_for(caller, &f.workspace, |workspace, actor, now| {
                    (workspace.clone(), actor.clone(), now)
                })
        else {
            return Err(ActionCallError::NotPermitted);
        };
        f.state
            .start_remaining_workspace_action(
                caller,
                Some(&f.origin),
                (&workspace, &actor, now),
                request,
                None,
            )
            .expect("registered governance is handled")
    };
    run(&f.caller, &request).expect("the person runs it");
    assert_eq!(
        governance.0.lock().unwrap().len(),
        1,
        "the person's own call runs"
    );

    // The person's agent key: a certificate their identity issued an agent, presented with its
    // own key, the caller the agent it is.
    let person = tilo_identity::store::load_from_path(
        tilo_identity::store::resolve_active_identity(
            &tilo_identity::store::account_identity_dir_from_env().unwrap(),
        )
        .unwrap(),
    )
    .unwrap();
    let key = ed25519_dalek::SigningKey::from_bytes(&[0x4b; 32]);
    let now = tilo_clock::unix_now_ns();
    let mut certificate = tilo_user_identity::DeviceCert {
        user_public_key: person.group_public_key(),
        device_public_key: key.verifying_key().to_bytes(),
        device_label: "Ada's backend".into(),
        capabilities: tilo_user_identity::DeviceCapabilities::agent_grant(
            tilo_user_identity::AgentScope::AllWorkspaces,
        ),
        issued_at_ns: now.saturating_sub(60_000_000_000),
        expires_at_ns: Some(now.saturating_add(3_600_000_000_000)),
        signature: [0; 64],
        issuer: None,
    };
    tilo_user_identity::sign_device_cert(&mut certificate, &person).unwrap();
    let presentation =
        crate::collab_app_broker::tests::presentation(&f.workspace, &certificate, &key);
    let agent = Caller::delegated_agent(
        tilo_member_types::key_agent_id(&certificate.device_public_key),
        certificate.user_public_key,
        certificate.device_public_key,
    )
    .in_workspace(&f.workspace)
    .in_new_execution();
    let served = f
        .state
        .certified_local_action_provider(&agent, &presentation, false)
        .err();
    let mut request = request;
    request.invocation = tilo_actions::InvocationId::new();
    let answer = run(&agent, &request);
    assert!(answer.is_err(), "the agent acted as the person: {answer:?}");
    assert_eq!(
        governance.0.lock().unwrap().len(),
        1,
        "the agent's call never ran as the person's"
    );
    assert_eq!(
        served.as_deref(),
        Some("an agent acts in its own run, never on the person's admission"),
        "the person's certified host serves no agent, on its own key's admission either"
    );
}

#[test]
fn keyboard_rechecks_live_policy_and_execution_after_ownership() {
    for change in ["policy", "execution", "workspace"] {
        let directory = tempfile::tempdir().unwrap();
        let (_, _, workspace, caller, mut request) = fixture(directory.path());
        let caller = caller.in_new_execution();
        let mut tree = crate::test_support::WorkspaceTree::default();
        tree.workspaces.push(workspace.clone());
        let tree = tree.shared();
        let keyboard = Arc::new(Keyboard::default());
        let (state, _) = AppBrokerState::test_state(
            Some(tree.authority()),
            ProcessServices {
                keyboard_shortcuts: Some(keyboard.clone()),
                ..Default::default()
            },
        );
        *state.journal.lock().unwrap() = Ok(Some(
            tilo_invocation_journal::InvocationJournal::open(&directory.path().join("keyboard"))
                .unwrap(),
        ));
        request.target.address = tilo_actions::ActionAddress::new("keyboard-shortcuts", "rebind");
        let current = tree.clone();
        let execution = caller.clone();
        let workspace_id = workspace.id().to_string();
        EFFECT_BARRIER.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || match change {
                "execution" => execution.retire_execution(),
                "workspace" => current.write().workspaces.clear(),
                _ => {
                    let mut tree = current.write();
                    tree.workspaces[0].policy.set_owner("other");
                    tree.workspaces[0]
                        .policy
                        .grants
                        .push(tilo_action_policy::Grant::new(
                            "keyboard-denied",
                            tilo_action_policy::Grantee::person("owner"),
                            tilo_action_policy::TreePath::workspace(workspace_id)
                                .app("so.tilo.settings"),
                            tilo_action_types::KindSet::READ,
                            tilo_action_policy::Answer::Deny,
                            tilo_action_policy::Grantee::person("owner"),
                        ));
                }
            }));
        });
        let actor = BrokerActor::for_caller(&caller);
        assert!(
            state
                .start_remaining_workspace_action(
                    &caller,
                    None,
                    (&workspace, &actor, 0),
                    &request,
                    None
                )
                .unwrap()
                .is_err()
        );
        assert_eq!(keyboard.0.load(std::sync::atomic::Ordering::Relaxed), 0);
    }
}

struct LostGovernance;
impl WorkspaceGovernanceServices for LostGovernance {
    fn app_id(&self) -> &'static str {
        "tilo.workspace"
    }
    fn handles(&self, action: &str) -> bool {
        action == "inspect"
    }
    fn descriptors(&self, workspace: &Workspace) -> Vec<ActionDescriptor> {
        Governance::default().descriptors(workspace)
    }
    fn start(
        &self,
        _: &WorkspaceGovernanceRequest<'_>,
    ) -> Result<tilo_actions::remote::Pending<crate::services::WorkspaceGovernanceOutcome>, String>
    {
        let (answer, pending) = tilo_actions::remote::pending();
        drop(answer);
        Ok(pending)
    }
}

tilo_test_env::scenario! {
    fn registered_governance_runs_through_durable_admission;

    phase lost_governance_answer_has_signed_uncertain_terminal;
    {
        use super::super::provided::signed_test_support::Fixture;
        let f = Fixture::new_certified(ProcessServices {
            workspace_governance: Some(Arc::new(LostGovernance)),
            ..Default::default()
        });
        let directory = tempfile::tempdir().unwrap();
        let (_, _, _, _, mut request) = fixture(directory.path());
        request.target.provider = tilo_actions::remote::workspace_provider(&f.workspace);
        let (workspace, actor, now) = f
            .state
            .decide_for(&f.caller, &f.workspace, |workspace, actor, now| {
                (workspace.clone(), actor.clone(), now)
            })
            .unwrap();
        // Exercise the registered service, not a published app's action directory.
        f.state
            .start_remaining_workspace_action(
                &f.caller,
                Some(&f.origin),
                (&workspace, &actor, now),
                &request,
                None,
            )
            .expect("registered governance is handled")
            .unwrap();
        let record = f.assert_signed(&request, true);
        assert!(record.uncertain);
        assert!(
            matches!(record.update, InvocationUpdate::Failed { ref error, .. } if error.code == "host_step_stopped")
        );
        f.reopen_journal();
        let record = f.assert_signed(&request, true);
        assert!(record.uncertain);
    }

    phase registered_governance_never_runs_before_durable_admission;
    {
        use tilo_invocation_journal::BarrierFailure;
        for failure in [
            BarrierFailure::File,
            BarrierFailure::Directory,
            BarrierFailure::AfterAdmission,
        ] {
            let root = tempfile::tempdir().unwrap();
            let (state, service, workspace, caller, request) = fixture(root.path());
            state
                .journal
                .lock()
                .unwrap()
                .as_mut()
                .unwrap()
                .as_mut()
                .unwrap()
                .fail_at = Some(failure);
            let actor = BrokerActor::for_caller(&caller);
            assert!(
                state
                    .start_remaining_workspace_action(
                        &caller,
                        None,
                        (&workspace, &actor, 0),
                        &request,
                        None
                    )
                    .expect("registered governance is handled")
                    .is_err()
            );
            assert!(service.0.lock().unwrap().is_empty());
            assert!(state.completed_invocations.lock().unwrap().is_empty());
        }
    }

    phase registered_governance_keeps_original_uuid_context_and_terminal_owner;
    {
        let root = tempfile::tempdir().unwrap();
        let (state, service, workspace, caller, request) = fixture(root.path());
        let actor = BrokerActor::for_caller(&caller);
        let id = state
            .start_remaining_workspace_action(&caller, None, (&workspace, &actor, 0), &request, None)
            .unwrap()
            .unwrap();
        assert_eq!(*service.0.lock().unwrap(), vec![(request.invocation, true)]);
        let owner = super::super::InvocationOwner::Local {
            actor: tilo_actions::Actor::from(tilo_actions::MemberId::person("owner")),
        };
        let guard = state.journal.lock().unwrap();
        let journal = guard.as_ref().unwrap().as_ref().unwrap();
        let record = journal
            .lookup(&super::super::InvocationKey {
                workspace: workspace.id().to_string(),
                host: journal.host(),
                owner: owner.clone(),
                invocation: request.invocation,
            })
            .unwrap()
            .unwrap();
        assert_eq!(record.wire_id, id);
        assert_eq!(
            record.intent["context"],
            serde_json::to_value(&request.context).unwrap()
        );
        assert!(
            matches!(record.update, InvocationUpdate::Succeeded { invocation, .. } if invocation == request.invocation)
        );
        assert_eq!(
            state
                .completed_invocations
                .lock()
                .unwrap()
                .get(&id)
                .unwrap()
                .0,
            owner
        );
    }

    phase registered_governance_does_not_upgrade_a_transport_label_into_ownership;
    {
        let root = tempfile::tempdir().unwrap();
        let (state, service, workspace, _, request) = fixture(root.path());
        let caller = Caller::authenticated([7; 32], [8; 32]).in_workspace(workspace.id().to_string());
        let actor = BrokerActor::for_caller(&caller);
        // Even a permission-bearing actor is not the caller's original certificate.
        let mut workspace = workspace;
        workspace.policy.set_owner(actor.actor().person_id().unwrap());
        assert!(
            state
                .start_remaining_workspace_action(
                    &caller,
                    None,
                    (&workspace, &actor, 0),
                    &request,
                    None
                )
                .unwrap()
                .is_err()
        );
        assert!(service.0.lock().unwrap().is_empty());
        assert!(state.completed_invocations.lock().unwrap().is_empty());
    }
}

#[derive(Default)]
struct Governance(Mutex<Vec<(tilo_actions::InvocationId, bool)>>);
impl WorkspaceGovernanceServices for Governance {
    fn app_id(&self) -> &'static str {
        "tilo.workspace"
    }
    fn handles(&self, action: &str) -> bool {
        action == "inspect"
    }
    fn descriptors(&self, _: &Workspace) -> Vec<ActionDescriptor> {
        vec![ActionDescriptor {
            did: None,
            state: tilo_actions::ActionState::default(),
            semantic_identity: None,
            address: tilo_actions::ActionAddress::new("workspace", "inspect"),
            resource_kind: "workspace".into(),
            resource_label: "Workspace".into(),
            action_label: "Inspect".into(),
            keywords: Vec::new(),
            icon: None,
            description: None,
            locus: tilo_actions::ExecutionLocus::default(),
            kind: tilo_actions::OperationKind::View,
            contract: tilo_actions::ActionContract::view(),
            input: tilo_actions::InputSpec::None,
            params: Vec::new(),
            view: None,
        }]
    }
    fn invoke(&self, request: &WorkspaceGovernanceRequest<'_>) -> Result<(), String> {
        self.0
            .lock()
            .unwrap()
            .push((request.invocation, request.local_device));
        Ok(())
    }
}

fn fixture(
    root: &std::path::Path,
) -> (
    Arc<AppBrokerState>,
    Arc<Governance>,
    Workspace,
    Caller,
    InvokeRequest,
) {
    let service = Arc::new(Governance::default());
    let mut workspace = Workspace::new(WorkspaceId::from_u128(96), "Governance");
    workspace.policy.set_owner("owner");
    let mut tree = crate::test_support::WorkspaceTree::default();
    tree.workspaces.push(workspace.clone());
    let (state, _) = AppBrokerState::test_state(
        Some(tree.shared().authority()),
        ProcessServices {
            workspace_governance: Some(service.clone()),
            ..Default::default()
        },
    );
    *state.journal.lock().unwrap() = Ok(Some(
        tilo_invocation_journal::InvocationJournal::open(&root.join("journal")).unwrap(),
    ));
    let caller = Caller::local_person("owner").in_workspace(workspace.id().to_string());
    let request = InvokeRequest {
        asks: false,
        invocation: tilo_actions::InvocationId::new(),
        target: RemoteActionTarget {
            provider: tilo_actions::remote::workspace_provider(&workspace.id().to_string()),
            address: tilo_actions::ActionAddress::new("workspace", "inspect"),
        },
        argument: InvokeArgument::None,
        context: Some(tilo_actions::ActionContext {
            purpose: Some("Inspect this workspace".into()),
            ..Default::default()
        }),
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        appearance: None,
        wait_ms: None,
        signed: None,
    };
    (state, service, workspace, caller, request)
}

#[derive(Default)]
struct Keyboard(std::sync::atomic::AtomicUsize);
impl crate::services::KeyboardShortcutServices for Keyboard {
    fn app_id(&self) -> &'static str {
        "so.tilo.settings"
    }
    fn is_resource(&self, resource: &str) -> bool {
        resource == "keyboard-shortcuts"
    }
    fn catalogue_rows(
        &self,
        _: &str,
        _: &settings_store::hardware::ShortcutConfig,
    ) -> Vec<tilo_actions::remote::CatalogueRow> {
        Vec::new()
    }
    fn descriptor(
        &self,
        _: &settings_store::hardware::ShortcutConfig,
        address: &tilo_actions::ActionAddress,
    ) -> Option<ActionDescriptor> {
        let mut descriptor = Governance::default()
            .descriptors(&Workspace::new(WorkspaceId::from_u128(97), "Keyboard"))
            .remove(0);
        descriptor.address = address.clone();
        Some(descriptor)
    }
    fn apply(
        &self,
        _: &settings_store::hardware::ShortcutConfig,
        _: &tilo_actions::ActionAddress,
        _: Option<&str>,
    ) -> Result<tilo_actions::ActionOutput, Box<ActionFailure>> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(tilo_actions::ActionOutput::default())
    }
}

struct Library(
    Mutex<Vec<(tilo_actions::InvocationId, tilo_actions::ActionContext)>>,
    tokio::runtime::Runtime,
);
impl Default for Library {
    fn default() -> Self {
        Self(
            Mutex::default(),
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        )
    }
}
impl crate::services::ShortcutLibraryServices for Library {
    fn keymap(&self) -> settings_store::hardware::ShortcutConfig {
        settings_store::hardware::ShortcutConfig::default()
    }
    fn store(
        &self,
        request: crate::services::ShortcutLibraryRequest,
    ) -> crate::services::ShortcutStore {
        self.0
            .lock()
            .unwrap()
            .push((request.invocation, request.context));
        Box::pin(async { Ok(()) })
    }
    fn runtime(&self) -> Result<tokio::runtime::Handle, String> {
        Ok(self.1.handle().clone())
    }
}
