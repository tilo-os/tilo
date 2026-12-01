//! A call another of the person's devices sends through an app, reaching an app running on this
//! device: this device's workspace decides it, by the grant naming that app on this device, and
//! the call stays its caller's through that app wherever it is recorded.

use super::*;
use crate::test_support::{Grantee, KindSet};
use tilo_action_services::own_device;

/// The person whose devices these are.
const PERSON: [u8; 32] = [41; 32];
/// The laptop the calls come from.
const LAPTOP: [u8; 32] = [7; 32];
/// This device.
const HERE: [u8; 32] = [42; 32];
/// The app the person drives this device through.
const REMOTE: &str = tilo_app_id::apps::SETTINGS;
/// An app nobody granted this device.
const STRANGER: &str = "so.tilo.writer";

/// This device's authority: it runs on [`HERE`] and admits every certificate.
struct Here;

impl crate::certificate_authority::CertificateAuthority for Here {
    fn authorize(&self, _: uuid::Uuid, _: &tilo_user_identity::DeviceCert) -> Result<(), String> {
        Ok(())
    }

    fn device(&self) -> Option<[u8; 32]> {
        Some(HERE)
    }
}

/// A view on the app's files: a read, as a drive grant of reads covers.
fn look() -> ActionDescriptor {
    let mut look = action("look", tilo_actions::ConfirmationPolicy::None);
    look.kind = tilo_actions::OperationKind::View;
    look.contract.kind = tilo_actions::ActionKind::Read;
    look.contract.risk = tilo_actions::RiskLevel::None;
    look
}

/// This device, running Files, its workspace the person's with `grants` in it, as Settings ›
/// Access makes them; and the stream the running Files reads its invocations from.
fn device(
    grants: &[(Grantee, String, KindSet)],
) -> (
    Arc<AppBrokerState>,
    String,
    tokio::sync::mpsc::UnboundedReceiver<InvocationEnvelope>,
) {
    let (state, workspace, stream, _) = device_kept(grants);
    (state, workspace, stream)
}

/// [`device`], with the workspaces it holds, which a test changes as Settings › Access does.
fn device_kept(
    grants: &[(Grantee, String, KindSet)],
) -> (
    Arc<AppBrokerState>,
    String,
    tokio::sync::mpsc::UnboundedReceiver<InvocationEnvelope>,
    crate::test_support::WorkspaceTreeHandle,
) {
    let person = hex::encode(PERSON);
    let mut workspace = Workspace::new(WorkspaceId::from_u128(52), "Driven");
    workspace.policy.set_owner(person.clone());
    let at = workspace.policy.node();
    for (index, (grantee, node, kinds)) in grants.iter().enumerate() {
        workspace.policy.grant(tilo_action_policy::Grant::new(
            format!("grant-{index}"),
            grantee.clone(),
            if node.is_empty() {
                at.clone()
            } else {
                at.clone().resource(node.as_str())
            },
            *kinds,
            crate::test_support::Answer::Allow,
            Grantee::person(person.clone()),
        ));
    }
    let workspace_id = workspace.id().to_string();
    let mut tree = WorkspaceTree::default();
    tree.desktop.workspaces.push(workspace);
    let tree = tree.shared();
    let (state, _bridge) = AppBrokerState::new_configured(
        &Arc::new(FanoutState::new()),
        Arc::new(Mutex::new(BrokerChannels::default())),
        PeerPublisher::disabled(),
        Some(tree.authority()),
        None,
        None,
        tree.services(),
    );
    assert!(state.certificate_authority.set(Arc::new(Here)).is_ok());
    let mut files = surface(7, &workspace_id);
    files.actions.push(look());
    let stream = serve(&state, files);
    (state, workspace_id, stream, tree)
}

/// The grant naming `app` on this device, of `kinds`.
fn drive(app: &str, kinds: KindSet) -> (Grantee, String, KindSet) {
    (
        Grantee::app(app),
        tilo_action_policy::roles::device_resource(&HERE),
        kinds,
    )
}

/// The person on the laptop, through `app`, as the laptop's link brings the call.
fn person_through(workspace: &str, app: &str) -> Caller {
    Caller::authenticated(PERSON, LAPTOP)
        .from_another_device()
        .in_workspace(workspace.to_owned())
        .through_app(app.to_owned())
}

/// The person's agent `planner` on the laptop, through `app`, as the laptop's link brings the
/// call.
fn agent_through(workspace: &str, app: &str) -> Caller {
    Caller::delegated_agent("planner", PERSON, LAPTOP)
        .from_another_device()
        .in_workspace(workspace.to_owned())
        .through_app(app.to_owned())
}

/// Files' `verb`, asked by `caller`.
fn call(
    state: &Arc<AppBrokerState>,
    workspace: &str,
    caller: &Caller,
    verb: &str,
) -> Result<tilo_actions::remote::InvocationReceipt, ActionCallError> {
    let target = tilo_actions::remote::application_action_target(workspace, APP, "files.app", verb);
    invoke(state, caller, &target.provider, verb, None)
}

/// Who the running Files was told asked its next invocation.
fn recorded(
    stream: &mut tokio::sync::mpsc::UnboundedReceiver<InvocationEnvelope>,
) -> tilo_actions::Acting {
    stream
        .try_recv()
        .expect("the call reached the app")
        .context()
        .and_then(|context| context.invoker.clone())
        .expect("the host records the invoker")
        .acting
}

tilo_test_env::scenario! {
    fn another_devices_call_through_an_app_is_decided_by_this_devices_grant;

    phase a_drive_grant_lets_the_app_reach_another_apps_action_as_its_person_through_it;
    // With a grant naming Settings on this device, the person's call through Settings reaches
    // Files' action, and Files is told it is the person's through Settings.
    {
        let (state, workspace, mut files) = device(&[drive(REMOTE, KindSet::ALL)]);
        call(&state, &workspace, &person_through(&workspace, REMOTE), "new-window")
            .expect("the grant lets Settings drive this device");
        let acting = recorded(&mut files);
        assert_eq!(acting.person_id(), Some(hex::encode(PERSON).as_str()));
        assert_eq!(acting.app().map(tilo_member_types::AppId::as_str), Some(REMOTE));
    }

    phase without_the_grant_the_call_is_refused_in_words_naming_it;
    {
        let (state, workspace, mut files) = device(&[]);
        assert_eq!(
            call(&state, &workspace, &person_through(&workspace, REMOTE), "new-window"),
            Err(ActionCallError::Refused {
                reason: own_device::missing_drive_grant("Settings", true),
            })
        );
        assert!(files.try_recv().is_err(), "nothing reached the app");
        // The person's own call from the laptop, through no app, needs no grant.
        call(
            &state,
            &workspace,
            &Caller::authenticated(PERSON, LAPTOP)
                .from_another_device()
                .in_workspace(workspace.clone()),
            "new-window",
        )
        .expect("the person's own call");
        let delivered = files.try_recv().expect("the call reached the app");
        assert!(
            delivered
                .context()
                .and_then(|context| context.invoker.as_ref())
                .is_none_or(|invoker| invoker.acting.app().is_none()),
            "the person's own call names no app"
        );
    }

    phase a_grant_naming_one_app_never_lets_another_through;
    {
        let (state, workspace, mut files) = device(&[drive(REMOTE, KindSet::ALL)]);
        assert_eq!(
            call(&state, &workspace, &person_through(&workspace, STRANGER), "new-window"),
            Err(ActionCallError::Refused {
                reason: own_device::missing_drive_grant("Writer", true),
            })
        );
        assert!(files.try_recv().is_err(), "nothing reached the app");
    }

    phase a_narrow_grant_stays_narrow;
    // A grant of reads lets Settings read Files here, and nothing that changes it.
    {
        let (state, workspace, mut files) = device(&[drive(REMOTE, KindSet::READ)]);
        let caller = person_through(&workspace, REMOTE);
        // Settings is not let change Files here, so the change is not one it is offered.
        assert_eq!(
            call(&state, &workspace, &caller, "new-window"),
            Err(ActionCallError::UnknownAction)
        );
        assert!(files.try_recv().is_err(), "nothing reached the app");
        call(&state, &workspace, &caller, "look").expect("a read the grant covers");
        assert_eq!(recorded(&mut files).app().map(tilo_member_types::AppId::as_str), Some(REMOTE));
    }

    phase an_agents_call_through_the_app_is_both_the_agents_and_the_apps;
    // Settings carries out the person's agent's request: what the agent may do and what this
    // device grants Settings both bound it, and Files is told the agent asked through Settings.
    {
        let planner = || Grantee::agent("planner", hex::encode(PERSON).as_str());
        // The app may do everything here; the agent only read.
        let (state, workspace, mut files) = device(&[
            drive(REMOTE, KindSet::ALL),
            (planner(), String::new(), KindSet::READ),
        ]);
        let caller = agent_through(&workspace, REMOTE);
        assert!(call(&state, &workspace, &caller, "new-window").is_err());
        assert!(files.try_recv().is_err(), "the agent may not change Files");
        call(&state, &workspace, &caller, "look").expect("the agent may read");
        let acting = recorded(&mut files);
        assert!(acting.is_agent());
        assert_eq!(acting.app().map(tilo_member_types::AppId::as_str), Some(REMOTE));

        // The agent may do everything; the app here only read.
        let (state, workspace, mut files) = device(&[
            drive(REMOTE, KindSet::READ),
            (planner(), String::new(), KindSet::ALL),
        ]);
        let caller = agent_through(&workspace, REMOTE);
        assert!(call(&state, &workspace, &caller, "new-window").is_err());
        assert!(files.try_recv().is_err(), "the app may not change Files here");
        call(&state, &workspace, &caller, "look").expect("both may read");
        assert!(recorded(&mut files).is_agent());

        // No grant names the app here: the agent's own grants don't open the device to it.
        let (state, workspace, mut files) =
            device(&[(planner(), String::new(), KindSet::ALL)]);
        assert_eq!(
            call(&state, &workspace, &agent_through(&workspace, REMOTE), "look"),
            Err(ActionCallError::Refused {
                reason: own_device::missing_drive_grant("Settings", true),
            })
        );
        assert!(files.try_recv().is_err());
    }

    phase an_agent_the_person_runs_here_is_no_other_device;
    // An agent the person runs on this device signs with a key of its own, which is no device of
    // theirs: its step through an app reaches another app's action by what the workspace grants
    // the agent and the app, never asking for a grant to drive this device. The same agent's
    // call from the laptop's link still needs one.
    {
        let planner = || Grantee::agent("planner", hex::encode(PERSON).as_str());
        let (state, workspace, mut files) = device(&[
            (planner(), String::new(), KindSet::ALL),
            (Grantee::app(REMOTE), String::new(), KindSet::ALL),
        ]);
        let here = Caller::delegated_agent("planner", PERSON, [44; 32])
            .session_handed()
            .in_workspace(workspace.clone())
            .through_app(REMOTE.to_owned());
        call(&state, &workspace, &here, "new-window").expect("the agent's step on this device");
        let acting = recorded(&mut files);
        assert!(acting.is_agent());
        assert_eq!(acting.app().map(tilo_member_types::AppId::as_str), Some(REMOTE));
        assert_eq!(
            call(&state, &workspace, &agent_through(&workspace, REMOTE), "new-window"),
            Err(ActionCallError::Refused {
                reason: own_device::missing_drive_grant("Settings", true),
            })
        );
        assert!(files.try_recv().is_err(), "nothing from the laptop reached the app");
    }

    phase the_grant_settings_writes_lets_the_call_through_and_revoking_it_refuses;
    // The grant Settings › Access writes, and nothing else, lets Settings drive Files here; once
    // it is taken back in Settings, the next call is refused in words naming it.
    {
        let (state, workspace, mut files, tree) = device_kept(&[]);
        let grant = tilo_action_policy::roles::drive_grant(
            &workspace,
            REMOTE,
            &HERE,
            KindSet::ALL,
            Grantee::person(hex::encode(PERSON)),
        );
        let person = hex::encode(PERSON);
        let change = |change: tilo_action_policy::Change| {
            tree.write().desktop.workspaces[0]
                .policy
                .change_all_as_at(&person, vec![change], tilo_clock::unix_now())
                .expect("the person changes their own workspace's grants");
        };
        change(tilo_action_policy::Change::Grant(grant.clone()));
        call(&state, &workspace, &person_through(&workspace, REMOTE), "new-window")
            .expect("the grant lets Settings drive this device");
        assert_eq!(recorded(&mut files).app().map(tilo_member_types::AppId::as_str), Some(REMOTE));

        change(tilo_action_policy::Change::Revoke(grant.id));
        assert_eq!(
            call(&state, &workspace, &person_through(&workspace, REMOTE), "new-window"),
            Err(ActionCallError::Refused {
                reason: own_device::missing_drive_grant("Settings", true),
            })
        );
        assert!(files.try_recv().is_err(), "nothing reached the app once it was taken back");
    }
}
