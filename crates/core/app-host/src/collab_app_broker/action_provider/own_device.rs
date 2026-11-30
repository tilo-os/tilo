//! An application's action on another of the person's own devices.
//!
//! The broker admits the request here — the person at this device, for an
//! application's own action — and hands it to the host's network, which
//! sends it to the other device as an ordinary invocation and follows it
//! there. The other device's outcome becomes this invocation's, so the
//! application observes it like any of its own invocations.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use tilo_action_calls::Reservation;
use tilo_action_services::own_device;
use tilo_actions::remote::{ActionCallError, Caller, InvocationReceipt, InvokeRequest};

use super::super::AppBrokerState;

/// Whether `caller` is the person at this device acting themselves: not
/// another device, not an agent, bot or app, not a Shortcut's step. Only
/// they reach their other devices, so nobody gains a reach across devices
/// they lack here.
pub(super) fn is_person_here(
    caller: &Caller,
    origin: Option<&super::super::published_invocation::InvocationCaller>,
) -> bool {
    // The person at this device, also when they act through one of their apps here
    // (`Caller::through_app`): what that app may reach is the workspace's grant to decide.
    // Never another device, an agent, a bot or a Shortcut's step.
    caller.acting().is_person()
        && super::super::provided::is_local_host_caller(caller, origin)
        && (caller.acting().app().is_some() || caller.acting_for_person().is_none())
        && !caller.is_foreign_device()
}

impl AppBrokerState {
    /// Whether the workspace's policy grants `app` the right to drive `device`, as the person
    /// made it in Settings › Access: a live grant naming the app on the device's node, of `kind`
    /// where a call of that kind is decided, of any kind where only whether the app drives the
    /// device at all is ([`tilo_action_policy::roles::drives`]).
    fn drive_granted(
        &self,
        caller: &Caller,
        workspace: &str,
        app: &str,
        (device, kind): (&[u8; 32], Option<tilo_actions::ActionKind>),
    ) -> bool {
        self.decide_for(caller, workspace, |workspace, _actor, now| {
            tilo_action_policy::roles::drives(
                &workspace.policy.grants,
                (workspace.policy.workspace.as_str(), app, device),
                kind,
                &tilo_action_policy::Context::at_secs(now),
            )
        })
        .unwrap_or(false)
    }

    /// Refuse a call of `target_app`'s action of `kind` that `caller` drives this device with
    /// from another device through its app, where the grant letting that app drive this device
    /// does not cover the kind: at once, in words naming the grant, whatever the kind. Nothing
    /// waits on an answer the grant already gave, and no person is asked to stand in for it.
    pub(in super::super) fn refuse_beyond_drive(
        &self,
        caller: &Caller,
        workspace: &str,
        (target_app, kind): (&str, tilo_actions::ActionKind),
    ) -> Result<(), ActionCallError> {
        let (Some(here), Some(app)) = (self.driven_device(caller), caller.acting().app()) else {
            return Ok(());
        };
        if target_app == app.as_ref()
            || self.drive_granted(caller, workspace, app.as_ref(), (&here, Some(kind)))
        {
            return Ok(());
        }
        Err(ActionCallError::Refused {
            reason: own_device::missing_drive_grant(&self.app_title(app.as_ref()), true),
        })
    }

    /// This device's key, when `caller` drives it from another device: a call another of its
    /// person's devices sent here over its link, through an app, which names the app it was
    /// signed through ([`tilo_server_protocol::invocation::signed_app`]). Such a caller stays
    /// whoever acts through that app, and the app reaches here its own node and what this
    /// device's workspace grants it on this device's node
    /// ([`tilo_broker_core::actor::BrokerActor::driving`]). A caller on this device is never
    /// one, whatever key it signs with: an agent the person runs here signs with a key of its
    /// own, and an app carrying out its step calls through that app.
    pub(in super::super) fn driven_device(&self, caller: &Caller) -> Option<[u8; 32]> {
        if !caller.is_from_another_device() {
            return None;
        }
        caller.acting().app()?;
        let here = self
            .certificate_authority
            .get()
            .and_then(|authority| authority.device())?;
        caller
            .device_public_key()
            .is_some_and(|device| *device != here)
            .then_some(here)
    }

    /// Refuse `request`, another app's action on this device that `caller` asks from another
    /// device through its app, where this device's workspace holds no grant naming that app
    /// here: in words naming the grant, never as an action that does not exist. The grant's kinds
    /// decide the calls it lets through, as any decision of the caller here does.
    pub(in super::super) fn refuse_undriven(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Result<(), ActionCallError> {
        let (Some(here), Some(app)) = (self.driven_device(caller), caller.acting().app()) else {
            return Ok(());
        };
        let Some((workspace, target_app)) =
            tilo_actions::remote::application_provider(&request.target.provider)
        else {
            return Ok(());
        };
        if target_app == app.as_ref()
            || self.drive_granted(caller, workspace, app.as_ref(), (&here, None))
        {
            return Ok(());
        }
        Err(ActionCallError::Refused {
            reason: own_device::missing_drive_grant(&self.app_title(app.as_ref()), true),
        })
    }

    /// The flag that stops `admitted`, a step whose work runs on another device: its caller
    /// cancelling it here sets the flag and tells `service`, which tells that device to stop it.
    fn stopped_elsewhere(
        &self,
        admitted: &super::super::host_action_admission::AdmittedHostAction,
        (service, caller, checked): (
            &Arc<dyn crate::services::OwnDeviceActions>,
            &Caller,
            &own_device::Checked,
        ),
        workspace: &str,
    ) -> Arc<AtomicBool> {
        let stop = Arc::new(AtomicBool::new(false));
        let app = checked.app.clone();
        let (service, caller, checked) = (Arc::clone(service), caller.clone(), checked.clone());
        let invocation = admitted.invocation;
        let tell = move || {
            service
                .cancel(&caller, &checked, invocation)
                .then(|answer| {
                    if let Some(Err(error)) = answer {
                        tracing::warn!(%error, "the other device was not told to stop");
                    }
                });
        };
        if let Ok(mut stops) = self.host_step_stops.lock() {
            stops.insert(
                admitted.id,
                super::super::HostStepStop {
                    stop: Arc::clone(&stop),
                    owner: admitted.owner.clone(),
                    key: super::super::JobKey {
                        app,
                        workspace: workspace.to_owned(),
                        invocation,
                    },
                    continues: None,
                    elsewhere: Some(Arc::new(tell)),
                },
            );
        }
        stop
    }

    /// Admit one own-device invocation for `caller` and send it on.
    ///
    /// The caller must be the person at this device, confined to a workspace
    /// they may act in (an application reaches this as its person only for
    /// its own actions, which its api decides). The host's network then
    /// decides whether the device is one of theirs and carries the request.
    /// The invocation answers `Accepted` at once and records the other
    /// device's outcome when it arrives; a retry under the same id observes
    /// the first.
    pub(super) fn invoke_own_device(
        self: &Arc<Self>,
        caller: &Caller,
        origin: Option<&super::super::published_invocation::InvocationCaller>,
        request: &InvokeRequest,
    ) -> Result<InvocationReceipt, ActionCallError> {
        let abandon = |error: ActionCallError| {
            if let Ok(mut log) = self.remote_invocations.lock() {
                log.abandon(&request.invocation);
            }
            error
        };
        let reservation = self.reserve_invocation(caller, request)?;
        if matches!(reservation, Reservation::Admitted) {
            return self
                .remote_job(caller, &request.invocation)
                .map(|job| self.receipt_for(request.invocation, job))
                .ok_or(ActionCallError::UnknownInvocation);
        }
        let Some(service) = self.services.own_device.as_ref() else {
            return Err(abandon(ActionCallError::UnknownAction));
        };
        if request.target != own_device::target() {
            return Err(abandon(ActionCallError::UnknownAction));
        }
        if !is_person_here(caller, origin) {
            return Err(abandon(ActionCallError::NotPermitted));
        }
        let Some(workspace) = caller.workspace() else {
            return Err(abandon(ActionCallError::NotPermitted));
        };
        let Some(()) = self.decide_for(caller, workspace, |_, _, _| ()) else {
            return Err(abandon(ActionCallError::NotPermitted));
        };
        let checked = own_device::Invocation::from_argument(&request.argument)
            .and_then(|invocation| invocation.check())
            .map_err(abandon)?;
        // Another app's actions on the device are reached only where the
        // workspace grants this app on the device's node. The person's own
        // actions there need no such grant, as they always did. A missing one
        // is refused in words naming it, never as an action that does not exist.
        if let Some(app) = caller.acting().app()
            && checked.app != app.as_ref()
            && !self.drive_granted(caller, workspace, app.as_ref(), (&checked.device, None))
        {
            return Err(abandon(ActionCallError::Refused {
                reason: own_device::missing_drive_grant(&self.app_title(app.as_ref()), false),
            }));
        }
        let descriptor = forwarding_descriptor();
        let admitted = self
            .admit_host_action(
                caller,
                origin,
                super::super::host_action_admission::HostActionAdmission {
                    workspace,
                    app_id: &checked.app,
                    descriptor: &descriptor,
                    request,
                },
            )
            .map_err(abandon)?;
        let id = admitted.id;
        if let Ok(mut log) = self.remote_invocations.lock() {
            log.complete(&request.invocation, id);
        }
        // The journal barrier can block while ownership or workspace policy changes.
        // Resolve the original admission again immediately before forwarding.
        self.framework_effect_ready(&admitted, || {
            let (workspace, actor, now) =
                self.current_framework_authority(caller, origin, workspace)?;
            self.admit_answer(
                (&workspace, &actor, now),
                &checked.app,
                &descriptor,
                (None, request.confirmation.as_ref()),
            )
        })?;
        match service.invoke(caller, &checked, request) {
            Ok(started) => {
                // Its caller cancelling it here stops it where it runs: the other device is told,
                // and answers it as cancelled.
                let stop =
                    self.stopped_elsewhere(&admitted, (service, caller, &checked), workspace);
                self.follow_admitted_host_step(admitted, started, stop);
            }
            Err(error) => {
                self.complete_host_action(
                    &admitted,
                    tilo_actions::InvocationUpdate::Failed {
                        invocation: request.invocation,
                        error: tilo_actions::ActionFailure {
                            code: own_device::REFUSED.into(),
                            message: error.to_string(),
                            details: None,
                            retryable: true,
                        },
                    },
                )?;
                return Err(error);
            }
        }
        Ok(self.receipt_for(request.invocation, id))
    }
}

/// What forwarding an invocation to one of the person's own devices is, as
/// one descriptor: forwarding, not the target action's contract, which the
/// receiving device resolves and authorizes independently.
fn forwarding_descriptor() -> tilo_actions::ActionDescriptor {
    tilo_actions::ActionDescriptor {
        did: None,
        state: tilo_actions::ActionState::default(),
        semantic_identity: None,
        address: own_device::target().address,
        resource_kind: own_device::RESOURCE.into(),
        resource_label: "Device".into(),
        action_label: "Invoke".into(),
        keywords: Vec::new(),
        icon: None,
        description: None,
        locus: tilo_actions::ExecutionLocus::default(),
        kind: tilo_actions::OperationKind::Effect,
        contract: tilo_actions::ActionContract {
            kind: tilo_actions::ActionKind::Outside,
            ..Default::default()
        },
        input: tilo_actions::InputSpec::None,
        params: Vec::new(),
        view: None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::AppBrokerState;
    use crate::services::{OwnDeviceActions, OwnDeviceOutcome};
    use crate::test_support::{Workspace, WorkspaceId, WorkspaceTree};
    use std::sync::{Arc, Mutex};
    use tilo_action_services::own_device;
    use tilo_actions::remote::{
        ActionCallError, Caller, Completer, InvokeArgument, InvokeRequest, Pending,
        RemoteActionMessage, pending,
    };

    const SETTINGS: &str = tilo_app_id::apps::SETTINGS;

    /// The host's network, in its place: it records what it was asked to
    /// send and answers when the test completes it.
    #[derive(Default)]
    struct Network {
        sent: Mutex<Vec<(own_device::Checked, InvokeRequest)>>,
        callers: Mutex<Vec<Caller>>,
        answers: Mutex<Vec<Completer<OwnDeviceOutcome>>>,
        refuse: Option<ActionCallError>,
        admission_check: Mutex<Option<Box<dyn Fn() + Send>>>,
        /// The invocations the device was told to stop.
        cancelled: Mutex<Vec<tilo_actions::InvocationId>>,
    }

    impl OwnDeviceActions for Network {
        fn invoke(
            &self,
            caller: &Caller,
            checked: &own_device::Checked,
            request: &InvokeRequest,
        ) -> Result<Pending<OwnDeviceOutcome>, ActionCallError> {
            if let Some(check) = self.admission_check.lock().unwrap().as_ref() {
                check();
            }
            if let Some(refused) = &self.refuse {
                return Err(refused.clone());
            }
            self.callers.lock().unwrap().push(caller.clone());
            self.sent
                .lock()
                .unwrap()
                .push((checked.clone(), request.clone()));
            let (answer, pending) = pending();
            self.answers.lock().unwrap().push(answer);
            Ok(pending)
        }

        /// The device stops what it runs and says so, as another device does.
        fn cancel(
            &self,
            _caller: &Caller,
            _checked: &own_device::Checked,
            invocation: tilo_actions::InvocationId,
        ) -> Pending<Result<(), ActionCallError>> {
            self.cancelled.lock().unwrap().push(invocation);
            let answer = self.answers.lock().unwrap().pop();
            if let Some(answer) = answer {
                answer.complete(Err(Box::new(tilo_actions::ActionFailure {
                    code: "cancelled".into(),
                    message: "the action was cancelled on that device".into(),
                    details: None,
                    retryable: true,
                })));
            }
            Pending::ready(Ok(()))
        }
    }

    fn broker(network: Arc<Network>) -> (Arc<AppBrokerState>, String, String) {
        let owner = hex::encode([41; 32]);
        let mut workspace = Workspace::new(WorkspaceId::from_u128(9), "Devices");
        workspace.policy.set_owner(owner.clone());
        let workspace_id = workspace.id().to_string();
        let mut tree = WorkspaceTree::default();
        tree.workspaces.push(workspace);
        let (state, _bridge_rx) = AppBrokerState::test_state(
            Some(tree.shared().authority()),
            crate::services::ProcessServices {
                own_device: Some(network),
                ..Default::default()
            },
        );
        (state, owner, workspace_id)
    }

    /// A broker whose workspace grants `app` the right to drive device `[42; 32]`, as the person
    /// makes it in Settings › Access: one ordinary grant on the device's node.
    fn granting_state(network: Arc<Network>, app: &str) -> (Arc<AppBrokerState>, String, String) {
        let owner = hex::encode([41; 32]);
        let mut workspace = Workspace::new(WorkspaceId::from_u128(9), "Devices");
        workspace.policy.set_owner(owner.clone());
        let workspace_id = workspace.id().to_string();
        workspace
            .policy
            .grant(tilo_action_policy::roles::drive_grant(
                &workspace_id,
                app,
                &[42; 32],
                tilo_action_types::KindSet::ALL,
                tilo_action_policy::Grantee::person(owner.clone()),
            ));
        let mut tree = WorkspaceTree::default();
        tree.workspaces.push(workspace);
        let (state, _bridge_rx) = AppBrokerState::test_state(
            Some(tree.shared().authority()),
            crate::services::ProcessServices {
                own_device: Some(network),
                ..Default::default()
            },
        );
        (state, owner, workspace_id)
    }

    fn invocation(app: &str) -> own_device::Invocation {
        own_device::Invocation {
            device: hex::encode([42; 32]),
            app: app.into(),
            resource: "settings.root".into(),
            action: "storage-summary".into(),
            arguments: None,
        }
    }

    fn request(invocation: &own_device::Invocation) -> InvokeRequest {
        InvokeRequest {
            asks: false,
            on_behalf_of: None,
            invocation: tilo_actions::InvocationId::new(),
            target: own_device::target(),
            argument: invocation.argument(),
            context: None,
            confirmation: None,
            revision: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        }
    }

    fn invoked(
        state: &Arc<AppBrokerState>,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Result<tilo_actions::remote::InvocationReceipt, ActionCallError> {
        state
            .action_invoke(caller, None, None, request)
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .expect("admission answers at once")
    }

    tilo_test_env::scenario! {
        #[allow(
            clippy::significant_drop_tightening,
            reason = "the test keeps its fixture and guards alive through its assertions"
        )]
        fn a_certified_own_device_invocation_is_signed_journaled_and_fail_closed;

        phase certified_own_device_refuses_foreign_and_unproven_device_callers;
        {
            for foreign in [false, true] {
                let network = Arc::new(Network::default());
                let services = crate::services::ProcessServices {
                    own_device: Some(network.clone()),
                    ..Default::default()
                };
                let f = super::super::super::provided::signed_test_support::Fixture::certified(
                    services, foreign,
                );
                let asked = request(&invocation(SETTINGS));
                if foreign {
                    assert!(f.invoke(&asked).is_err());
                } else {
                    assert!(invoked(&f.state, &f.caller, &asked).is_err());
                }
                assert!(network.sent.lock().unwrap().is_empty());
            }
        }

        phase certified_own_device_preserves_service_caller_and_signed_ownership;
        {
            let network = Arc::new(Network::default());
            let f = super::super::super::provided::signed_test_support::Fixture::new_certified(
                crate::services::ProcessServices {
                    own_device: Some(network.clone()),
                    ..Default::default()
                },
            );
            let asked = request(&invocation(SETTINGS));
            *network.admission_check.lock().unwrap() = Some(f.admission_check(&asked));
            f.invoke(&asked).unwrap();
            f.assert_signed(&asked, false);
            assert_eq!(
                network.callers.lock().unwrap().as_slice(),
                std::slice::from_ref(&f.caller)
            );
            assert!(
                f.caller.device_public_key().is_some(),
                "certificate ownership is retained"
            );
            network
                .answers
                .lock()
                .unwrap()
                .pop()
                .unwrap()
                .complete(Ok(tilo_actions::ActionOutput::default()));
            f.assert_signed(&asked, true);
            f.invoke(&asked).unwrap();
            assert_eq!(network.sent.lock().unwrap().len(), 1);
            f.authority
                .revoked
                .store(true, std::sync::atomic::Ordering::SeqCst);
            assert!(f.invoke(&request(&invocation(SETTINGS))).is_err());
            assert_eq!(network.sent.lock().unwrap().len(), 1);
        }

        phase own_device_rechecks_authority_after_blocked_durable_admission;
        {
            use std::sync::{atomic::Ordering, mpsc};
            use tilo_actions::InvocationUpdate;

            for certified in [false, true] {
                for change in [
                    "unchanged",
                    "certificate",
                    "execution",
                    "permission",
                    "time",
                ] {
                    let network = Arc::new(Network::default());
                    let services = crate::services::ProcessServices {
                        own_device: Some(network.clone()),
                        ..Default::default()
                    };
                    let mut f = if certified {
                        super::super::super::provided::signed_test_support::Fixture::new_certified(
                            services,
                        )
                    } else {
                        super::super::super::provided::signed_test_support::Fixture::new(services, false)
                    };
                    f.caller = f.caller.clone().in_new_execution();
                    let asked = request(&invocation(SETTINGS));
                    let (entered, blocked) = mpsc::sync_channel(0);
                    let (release, resume) = mpsc::sync_channel(0);
                    f.state
                        .journal
                        .lock()
                        .unwrap()
                        .as_mut()
                        .unwrap()
                        .as_mut()
                        .unwrap()
                        .after_admission = Some(Box::new(move || {
                        entered.send(()).unwrap();
                        resume.recv_timeout(tilo_test_env::hang_bound()).unwrap();
                    }));
                    let result = std::thread::scope(|scope| {
                        let state = f.state.clone();
                        let caller = f.caller.clone();
                        let origin = f.origin.clone();
                        let asked = &asked;
                        let worker =
                            scope.spawn(move || state.invoke_own_device(&caller, Some(&origin), asked));
                        blocked.recv_timeout(tilo_test_env::hang_bound()).unwrap();
                        match change {
                            "certificate" => f.authority.revoked.store(true, Ordering::SeqCst),
                            "execution" => f.caller.retire_execution(),
                            "permission" => f.tree.write().workspaces[0].policy.set_owner("someone-else"),
                            "time" => f.retire_policy_origin(),
                            _ => {}
                        }
                        release.send(()).unwrap();
                        worker.join().unwrap()
                    });
                    if change == "unchanged" {
                        result.expect("unchanged ownership must still forward");
                        assert_eq!(network.sent.lock().unwrap().len(), 1);
                        network
                            .answers
                            .lock()
                            .unwrap()
                            .pop()
                            .unwrap()
                            .complete(Ok(tilo_actions::ActionOutput::default()));
                        let record = f.assert_signed(&asked, true);
                        assert!(matches!(record.update, InvocationUpdate::Succeeded { .. }));
                    } else {
                        assert!(result.is_err(), "{certified}/{change}");
                        assert!(
                            network.sent.lock().unwrap().is_empty(),
                            "{certified}/{change}"
                        );
                        let record = f.assert_signed(&asked, true);
                        assert!(!record.uncertain);
                        assert!(
                            matches!(record.update, InvocationUpdate::Failed { ref error, .. }
                            if error.code == "host_action_refused")
                        );
                    }
                }
            }
        }

        phase own_device_signs_before_send_and_preserves_uuid_through_completion;
        {
            let network = Arc::new(Network::default());
            let f = super::super::super::provided::signed_test_support::Fixture::new(
                crate::services::ProcessServices {
                    own_device: Some(network.clone()),
                    ..Default::default()
                },
             false);
            let asked = request(&invocation(SETTINGS));
            *network.admission_check.lock().unwrap() = Some(f.admission_check(&asked));
            let receipt = f.invoke(&asked).unwrap();
            let accepted = f.assert_signed(&asked, false);
            assert_eq!(receipt.invocation, asked.invocation);
            let repeated = f.invoke(&asked).unwrap();
            assert_eq!(receipt, repeated);
            assert_eq!(network.sent.lock().unwrap().len(), 1);
            let mut changed = asked.clone();
            changed.argument = invocation("so.tilo.notes").argument();
            assert!(
                f.invoke(&changed).is_err(),
                "changed target cannot reuse an admitted id"
            );
            network
                .answers
                .lock()
                .unwrap()
                .pop()
                .unwrap()
                .complete(Ok(tilo_actions::ActionOutput {
                    value: Some(serde_json::json!({"workspaces": []})),
                    resources: Vec::new(),
                }));
            let completed = f.assert_signed(&asked, true);
            assert_eq!(completed.admission, accepted.admission);
            assert!(
                matches!(completed.update, tilo_actions::InvocationUpdate::Succeeded { invocation, .. } if invocation == asked.invocation)
            );
            assert_eq!(
                completed.terminal.as_ref().unwrap().category,
                tilo_invocation_journal::action_evidence::TerminalCategory::Succeeded
            );
            f.reopen_journal();
            assert_eq!(f.assert_signed(&asked, true), completed);
        }

        phase own_device_signs_failure_and_a_lost_remote_answer_without_resending;
        {
            for dropped in [false, true] {
                let network = Arc::new(Network::default());
                let f = super::super::super::provided::signed_test_support::Fixture::new(
                    crate::services::ProcessServices {
                        own_device: Some(network.clone()),
                        ..Default::default()
                    },
                 false);
                let asked = request(&invocation(SETTINGS));
                f.invoke(&asked).unwrap();
                let answer = network.answers.lock().unwrap().pop().unwrap();
                if dropped {
                    drop(answer);
                } else {
                    answer.complete(Err(Box::new(tilo_actions::ActionFailure {
                        code: "device_unreachable".into(),
                        message: "the device disconnected".into(),
                        details: None,
                        retryable: true,
                    })));
                }
                let completed = f.assert_signed(&asked, true);
                assert!(
                    matches!(completed.update, tilo_actions::InvocationUpdate::Failed { invocation, .. } if invocation == asked.invocation)
                );
                assert_eq!(
                    completed.terminal.unwrap().category,
                    if dropped {
                        tilo_invocation_journal::action_evidence::TerminalCategory::Uncertain
                    } else {
                        tilo_invocation_journal::action_evidence::TerminalCategory::Failed
                    }
                );
                f.invoke(&asked).unwrap();
                assert_eq!(network.sent.lock().unwrap().len(), 1);
            }
        }

        phase own_device_journal_barriers_precede_dispatch_and_reported_success;
        {
            for admission_failure in [false, true] {
                let network = Arc::new(Network::default());
                let f = super::super::super::provided::signed_test_support::Fixture::new(
                    crate::services::ProcessServices {
                        own_device: Some(network.clone()),
                        ..Default::default()
                    },
                 false);
                let asked = request(&invocation(SETTINGS));
                if admission_failure {
                    f.fail_next_barrier();
                    assert!(f.invoke(&asked).is_err());
                    assert!(network.sent.lock().unwrap().is_empty());
                    assert!(f.state.remote_job(&f.caller, &asked.invocation).is_none());
                } else {
                    let receipt = f.invoke(&asked).unwrap();
                    let job = f.state.remote_job(&f.caller, &receipt.invocation).unwrap();
                    f.fail_next_barrier();
                    network
                        .answers
                        .lock()
                        .unwrap()
                        .pop()
                        .unwrap()
                        .complete(Ok(tilo_actions::ActionOutput::default()));
                    assert!(
                        matches!(f.state.invocation_status(job), Some(
                        tilo_actions::InvocationUpdate::Accepted { invocation }
                    ) if invocation == asked.invocation),
                        "failed durability must not publish success"
                    );
                }
            }
        }

        phase own_device_immediate_refusal_is_signed_and_replayed_without_sending;
        {
            let network = Arc::new(Network {
                refuse: Some(ActionCallError::Refused {
                    reason: "the device is not enrolled".into(),
                }),
                ..Default::default()
            });
            let f = super::super::super::provided::signed_test_support::Fixture::new(
                crate::services::ProcessServices {
                    own_device: Some(network.clone()),
                    ..Default::default()
                },
             false);
            let asked = request(&invocation(SETTINGS));
            *network.admission_check.lock().unwrap() = Some(f.admission_check(&asked));
            assert!(matches!(
                f.invoke(&asked),
                Err(ActionCallError::Refused { .. })
            ));
            let completed = f.assert_signed(&asked, true);
            assert_eq!(
                completed.terminal.unwrap().category,
                tilo_invocation_journal::action_evidence::TerminalCategory::Failed
            );
            assert!(
                f.invoke(&asked).is_ok(),
                "retry observes the durable refusal"
            );
            assert!(network.sent.lock().unwrap().is_empty());
        }

        phase own_device_missing_signer_and_revoked_ownership_never_reach_the_network;
        {
            for revoked in [false, true] {
                let network = Arc::new(Network::default());
                // A workspace of this fixture's own: no host opened it, so it signs nothing.
                let f = super::super::super::provided::signed_test_support::Fixture::new(
                    crate::services::ProcessServices {
                        own_device: Some(network.clone()),
                        ..Default::default()
                    },
                    true,
                );
                if revoked {
                    f.authority
                        .revoked
                        .store(true, std::sync::atomic::Ordering::SeqCst);
                }
                let asked = request(&invocation(SETTINGS));
                assert!(f.invoke(&asked).is_err());
                assert!(network.sent.lock().unwrap().is_empty());
                assert!(f.state.remote_job(&f.caller, &asked.invocation).is_none());
            }
        }
    }

    tilo_test_env::scenario! {
        fn an_own_device_invocation_is_for_the_person_here_and_their_apps;

        phase own_device_refuses_every_caller_but_the_person_here;
        // Nobody but the person at this device reaches another device: not a
        // remote device (of theirs or anyone's), an agent, a bot, an app under its own
        // identity, a Shortcut's step, a foreign device, or a caller in no
        // workspace. Nothing is sent for any of them. (Which person this device
        // belongs to, and whether the target is one of theirs, the host's
        // network decides.)
        {
            let network = Arc::new(Network::default());
            let (state, owner, workspace) = broker(Arc::clone(&network));
            let asked = request(&invocation(SETTINGS));
            let refused = [
                Caller::authenticated([41; 32], [43; 32]).in_workspace(workspace.clone()),
                Caller::authenticated([77; 32], [78; 32]).in_workspace(workspace.clone()),
                Caller::local_agent("assistant", owner.clone()).in_workspace(workspace.clone()),
                Caller::delegated_agent("assistant", [41; 32], [44; 32])
                    .in_workspace(workspace.clone()),
                Caller::bot("helper", [41; 32], [45; 32]).in_workspace(workspace.clone()),
                Caller::local_app(SETTINGS).in_workspace(workspace.clone()),
                Caller::local_person(owner.clone())
                    .delegated_to("assistant")
                    .in_workspace(workspace.clone()),
                Caller::local_person(owner.clone())
                    .running_shortcut("nightly")
                    .in_workspace(workspace.clone()),
                Caller::local_person(owner.clone())
                    .from_foreign_device(true)
                    .in_workspace(workspace),
                Caller::local_person(owner),
            ];
            for caller in refused {
                let mut fresh = asked.clone();
                fresh.invocation = tilo_actions::InvocationId::new();
                assert!(
                    invoked(&state, &caller, &fresh).is_err(),
                    "{:?} must not reach another device",
                    caller.acting()
                );
            }
            assert!(network.sent.lock().unwrap().is_empty(), "nothing was sent");
        }

        phase own_device_sends_once_per_invocation_and_follows_the_other_device;
        // The person reaches the service once per invocation id, a retry
        // observes the first run, and the other device's outcome becomes the
        // invocation's.
        {
            let network = Arc::new(Network::default());
            let (state, owner, workspace) = broker(Arc::clone(&network));
            let person = Caller::local_person(owner).in_workspace(workspace);
            let asked = request(&invocation(SETTINGS));

            let receipt = invoked(&state, &person, &asked).expect("admitted");
            let again = invoked(&state, &person, &asked).expect("the retry is the same run");
            assert_eq!(again.invocation, receipt.invocation);
            let sent = network.sent.lock().unwrap().clone();
            assert_eq!(sent.len(), 1, "a retry is not sent again");
            let (checked, forwarded) = &sent[0];
            assert_eq!(checked.device, [42; 32]);
            assert_eq!(checked.app, SETTINGS);
            assert_eq!(checked.address.action, "storage-summary");
            assert_eq!(forwarded.invocation, asked.invocation);

            let job = state
                .remote_job(&person, &receipt.invocation)
                .expect("the invocation has a job");
            assert!(matches!(
                state.invocation_status(job),
                Some(tilo_actions::InvocationUpdate::Accepted { .. })
            ));
            let summary = serde_json::json!({"workspaces": []});
            network
                .answers
                .lock()
                .unwrap()
                .pop()
                .expect("sent")
                .complete(Ok(tilo_actions::ActionOutput {
                    value: Some(summary.clone()),
                    resources: Vec::new(),
                }));
            let Some(tilo_actions::InvocationUpdate::Succeeded { output, .. }) =
                state.invocation_status(job)
            else {
                panic!("the other device's answer is the invocation's outcome");
            };
            assert_eq!(output.value, Some(summary));
        }

        phase a_device_the_host_refuses_retains_a_failed_invocation;
        // A device the host does not recognise as one of the person's is
        // refused by the host, and the refusal remains the invocation's outcome.
        // A retry observes that refusal rather than attempting another dispatch.
        {
            let network = Arc::new(Network {
                refuse: Some(ActionCallError::Refused {
                    reason: "the device is not one of the person's enrolled devices".into(),
                }),
                ..Network::default()
            });
            let (state, owner, workspace) = broker(network);
            let person = Caller::local_person(owner).in_workspace(workspace);
            let asked = request(&invocation(SETTINGS));
            assert!(matches!(
                invoked(&state, &person, &asked),
                Err(ActionCallError::Refused { .. })
            ));
            let job = state
                .remote_job(&person, &asked.invocation)
                .expect("refusal is retained");
            assert!(matches!(
                state.invocation_status(job),
                Some(tilo_actions::InvocationUpdate::Failed { invocation, .. }) if invocation == asked.invocation
            ));
            let repeated = invoked(&state, &person, &asked).expect("retry observes retained failure");
            assert_eq!(repeated.invocation, asked.invocation);
            let mut malformed = asked;
            malformed.invocation = tilo_actions::InvocationId::new();
            malformed.argument = InvokeArgument::Text("aa".into());
            assert!(matches!(
                invoked(&state, &person, &malformed),
                Err(ActionCallError::InvalidRequest { .. })
            ));
        }

        phase an_app_reaches_another_apps_action_on_a_device_only_with_its_grant;
        // Its own actions there need no grant. Another app's action needs the
        // workspace's grant naming this app on the device's node; without it
        // the call is refused in words naming the grant, never as an action
        // that does not exist.
        {
            let network = Arc::new(Network::default());
            let (state, owner, workspace) = broker(Arc::clone(&network));
            let person = Caller::local_person(owner).in_workspace(workspace);
            // Its own action is reached; no grant is asked for.
            let own = request(&invocation(SETTINGS));
            let own_caller = state
                .app_api(&person, SETTINGS, &RemoteActionMessage::Invoke(own.clone()))
                .expect("an app reaches its own action on another device");
            invoked(&state, &own_caller, &own).expect("its own action is forwarded");
            // Another app's action is admitted to be decided, then refused for
            // the missing grant.
            let other = request(&invocation("so.tilo.notes"));
            let other_caller = state
                .app_api(&person, SETTINGS, &RemoteActionMessage::Invoke(other.clone()))
                .expect("the call is admitted and the grant decides it");
            match invoked(&state, &other_caller, &other) {
                Err(ActionCallError::Refused { reason }) => assert_eq!(
                    reason,
                    own_device::missing_drive_grant(SETTINGS, false),
                    "the refusal names the missing grant"
                ),
                other => panic!("expected a refusal naming the grant, got {other:?}"),
            }
            assert_eq!(
                network.sent.lock().unwrap().len(),
                1,
                "only its own action left this device"
            );
        }

        phase a_grant_lets_the_app_drive_the_device_and_its_absence_refuses;
        {
            // With the person's grant naming the app on the device's node, the
            // app drives another app's action there.
            let network = Arc::new(Network::default());
            let (state, owner, workspace) = granting_state(Arc::clone(&network), SETTINGS);
            let person = Caller::local_person(owner).in_workspace(workspace);
            let other = request(&invocation("so.tilo.notes"));
            let caller = state
                .app_api(&person, SETTINGS, &RemoteActionMessage::Invoke(other.clone()))
                .expect("admitted");
            invoked(&state, &caller, &other).expect("the grant lets it drive the device");
            let sent = network.sent.lock().unwrap().clone();
            assert_eq!(sent.len(), 1);
            assert_eq!(sent[0].0.app, "so.tilo.notes");
            assert_eq!(sent[0].0.device, [42; 32]);

            // Taking the grant back (a workspace with no such grant) refuses the
            // same call in words; nothing is sent.
            let revoked = Arc::new(Network::default());
            let (state, owner, workspace) = broker(Arc::clone(&revoked));
            let person = Caller::local_person(owner).in_workspace(workspace);
            let caller = state
                .app_api(&person, SETTINGS, &RemoteActionMessage::Invoke(other.clone()))
                .expect("admitted");
            assert!(matches!(
                invoked(&state, &caller, &other),
                Err(ActionCallError::Refused { .. })
            ));
            assert!(revoked.sent.lock().unwrap().is_empty());

            // A device that is not the person's is refused by the host, in words.
            let refusing = Arc::new(Network {
                refuse: Some(ActionCallError::Refused {
                    reason: "the device is not one of the person's enrolled devices".into(),
                }),
                ..Network::default()
            });
            let (state, owner, workspace) = granting_state(Arc::clone(&refusing), SETTINGS);
            let person = Caller::local_person(owner).in_workspace(workspace);
            let caller = state
                .app_api(&person, SETTINGS, &RemoteActionMessage::Invoke(other.clone()))
                .expect("admitted");
            match invoked(&state, &caller, &other) {
                Err(ActionCallError::Refused { reason }) => {
                    assert!(reason.contains("not one of"), "{reason}");
                }
                other => panic!("a device that is not theirs is refused: {other:?}"),
            }
        }

        phase code_calls_another_devices_action_by_its_address_on_the_same_path;
        {
            // What tilolang's `actions.call(address:, arguments:, device:)` sends: the
            // registry's own verb, naming the device. It goes out as the app's own-device
            // invocation, decided by the same grant.
            let by_address = || InvokeRequest {
                target: tilo_actions::remote::RemoteActionTarget {
                    provider: tilo_actions::remote::ACTIONS_PROVIDER.into(),
                    address: tilo_actions::api::ActionAddress::new("tl:tilo.actions", "call"),
                },
                argument: InvokeArgument::Json(
                    serde_json::json!({
                        "address": "so.tilo.notes/settings.root#storage-summary",
                        "arguments": {},
                        "device": hex::encode([42; 32]),
                    })
                    .as_object()
                    .cloned()
                    .unwrap(),
                ),
                ..request(&invocation(SETTINGS))
            };
            let network = Arc::new(Network::default());
            let (state, owner, workspace) = granting_state(Arc::clone(&network), SETTINGS);
            let person = Caller::local_person(owner).in_workspace(workspace);
            let caller = state
                .app_api(&person, SETTINGS, &RemoteActionMessage::Invoke(by_address()))
                .expect("admitted");
            // The call answers once the device did, with what it answered: the code that made it
            // reads the output, as it would of an action here.
            let asked = by_address();
            let answer = state.action_invoke(&caller, None, None, &asked);
            tilo_test_env::wait_until("the device is asked", || {
                !network.answers.lock().unwrap().is_empty()
            });
            let sent = network.sent.lock().unwrap().clone();
            assert_eq!(sent.len(), 1, "one invocation left this device");
            assert_eq!(sent[0].0.app, "so.tilo.notes");
            assert_eq!(sent[0].0.device, [42; 32]);
            assert_eq!(sent[0].0.address.action, "storage-summary");
            assert_eq!(sent[0].1.target, own_device::target());
            network.answers.lock().unwrap().pop().unwrap().complete(Ok(
                tilo_actions::ActionOutput {
                    value: Some(serde_json::json!({"free": 12})),
                    resources: Vec::new(),
                },
            ));
            let receipt = answer
                .wait_timeout(tilo_test_env::hang_bound())
                .ok()
                .flatten()
                .expect("the call answers once the device did")
                .expect("the grant lets it through");
            let tilo_actions::remote::ReceiptStatus::Completed { output } = receipt.status else {
                panic!("the call ended with the device's answer: {receipt:?}");
            };
            let record = output.value.expect("the invocation record");
            assert_eq!(record["status"], "ended", "{record}");
            assert_eq!(record["output"], serde_json::json!({"free": 12}), "{record}");

            // Whoever made the call going away stops it on the device.
            let asked = by_address();
            let answer = state.action_invoke(&caller, None, None, &asked);
            tilo_test_env::wait_until("the device is asked again", || {
                !network.answers.lock().unwrap().is_empty()
            });
            drop(answer);
            tilo_test_env::wait_until("the device is told to stop", || {
                !network.cancelled.lock().unwrap().is_empty()
            });
            let sent = network.sent.lock().unwrap().clone();
            assert_eq!(
                network.cancelled.lock().unwrap().as_slice(),
                &[sent[1].1.invocation],
                "the device stops the invocation it was sent"
            );

            // Without the grant the same call is refused in words naming it; nothing is sent.
            let revoked = Arc::new(Network::default());
            let (state, owner, workspace) = broker(Arc::clone(&revoked));
            let person = Caller::local_person(owner).in_workspace(workspace);
            let asked = by_address();
            let caller = state
                .app_api(&person, SETTINGS, &RemoteActionMessage::Invoke(asked.clone()))
                .expect("admitted");
            match invoked(&state, &caller, &asked).map(|receipt| receipt.status) {
                Ok(tilo_actions::remote::ReceiptStatus::Rejected {
                    error: ActionCallError::Refused { reason },
                }) => assert_eq!(
                    reason,
                    own_device::missing_drive_grant(SETTINGS, false),
                    "the refusal names the missing grant"
                ),
                other => panic!("expected a refusal naming the grant, got {other:?}"),
            }
            assert!(revoked.sent.lock().unwrap().is_empty());
        }
    }
}
