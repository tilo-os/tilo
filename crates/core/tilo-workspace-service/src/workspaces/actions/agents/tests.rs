//! An agent's call of a workspace's governance is decided by its grants there,
//! asking its person first by default; a key a person made for their own
//! programs acts as them for what it writes, and changes no place.

use ed25519_dalek::SigningKey;
use serde_json::{Value, json};
use tilo_action_policy::agent_answers::{self, AnswerScope};
use tilo_action_policy::{Answer, Grantee};
use tilo_action_types::ActionKind;
use tilo_actions::remote::{
    ActionCallError, ActionProvider as _, Caller, ReceiptStatus, SignFacts,
    WORKSPACE_GOVERNANCE_KIND, WORKSPACE_GOVERNANCE_PROVIDER,
};
use tilo_peer_state::asked_signing::signed_again;
use tilo_peer_state::workspace_membership::MemberPlace::Administrator;
use tilo_peer_state::workspace_membership::{SettingsChange, WorkspaceMembershipCommand};
use tilo_user_identity::{DeviceCapabilities, DeviceCert, sign_device_cert};

use super::super::tests::{Answering, admit, answered, caller, hosted, offered, request, settled};
use super::super::{ADD_MEMBER, ServiceWorkspaceActions};
use crate::workspaces::fixtures::{admitted_key, awaited_signature, device_cert, given, made_as};
use crate::workspaces::tests::{hosting_device, signed_pre_admission, test_host};
use crate::workspaces::{PreAdmitRequest, Workspaces};
use tilo_server_protocol::WorkspaceId;

/// The agent `claude` a device of `person`'s own was handed its session to.
fn agent_of(person: &DeviceCert) -> Caller {
    Caller::authenticated(person.user_public_key, person.device_public_key).delegated_to("claude")
}

/// `caller` moving `member` to Commenter: what it produced, or why not.
async fn demote(
    actions: &ServiceWorkspaceActions,
    (workspace, workspace_id): (&str, WorkspaceId),
    caller: &Caller,
    member: &DeviceCert,
) -> Result<Value, ActionCallError> {
    let asked = request(
        workspace,
        ADD_MEMBER,
        json!({"person": hex::encode(member.user_public_key), "role": "commenter"}),
    );
    in_workspace(actions, workspace_id, caller, asked).await
}

/// `request` by `caller` over the workspace's own line, answered by its person where it waits
/// for them and one answers ([`Answering`]): what it produced, or why not.
async fn in_workspace(
    actions: &ServiceWorkspaceActions,
    workspace_id: WorkspaceId,
    caller: &Caller,
    request: tilo_actions::remote::InvokeRequest,
) -> Result<Value, ActionCallError> {
    let first = settled(
        actions
            .in_workspace(workspace_id)
            .invoke(caller, request.clone()),
    )
    .await;
    let workspaces = actions
        .shared
        .workspaces
        .get()
        .and_then(crate::workspaces::WeakWorkspaces::upgrade)
        .unwrap();
    let receipt = answered(
        &workspaces,
        (Some(workspace_id), None),
        caller,
        &request,
        first,
    )
    .await?;
    match receipt.status {
        ReceiptStatus::Completed { output } => Ok(output.value.unwrap_or(Value::Null)),
        ReceiptStatus::Failed { error } => Err(ActionCallError::refused(error.message)),
        other => panic!("governance completes: {other:?}"),
    }
}

/// `answer`, given by `owner` to the agent `claude` for moving members.
async fn answer_moving(
    workspaces: &Workspaces,
    workspace: &str,
    owner: &DeviceCert,
    answer: Answer,
) {
    let scope = AnswerScope::action(
        WORKSPACE_GOVERNANCE_PROVIDER,
        WORKSPACE_GOVERNANCE_KIND,
        ADD_MEMBER,
    );
    let grant = agent_answers::grant(
        workspace,
        ("claude", &hex::encode(owner.user_public_key)),
        (&scope, ActionKind::Outside),
        answer,
        Grantee::person(hex::encode(owner.user_public_key)),
    );
    given(workspaces, workspace, owner, vec![grant]).await;
}

#[tokio::test]
async fn an_agent_governs_as_its_grants_answer_and_asks_its_person_by_default() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces();
    let (workspace, workspace_id, actions) = hosted(workspaces).await;
    let here = (workspace.as_str(), workspace_id);
    let ada = admit(workspaces, &workspace, &owner, 1).await;
    let agent = agent_of(&owner);

    // An agent nobody handed a session to holds no grant here.
    let allowing = Answering::approving();
    let stranger =
        Caller::delegated_agent("stranger", owner.user_public_key, owner.device_public_key);
    let refused = demote(&actions, here, &stranger, &ada).await;
    assert!(refused.is_err(), "{refused:?}");
    assert!(allowing.asked().is_empty());

    // By default the agent asks its person first: allowed, it is done.
    demote(&actions, here, &agent, &ada).await.unwrap();
    let asked = allowing.asked();
    assert_eq!(asked.len(), 1, "the person is asked once");
    assert!(
        matches!(&asked[0].by, tilo_actions::remote::asked::AskedBy::Agent(named) if named.id == "claude"),
        "{asked:?}"
    );
    // Their no admits nothing.
    let declining = Answering::declining();
    let refused = demote(&actions, here, &agent, &ada).await;
    assert!(
        matches!(&refused, Err(ActionCallError::ConfirmationRequired(_))),
        "{refused:?}"
    );

    // Allowed in the workspace's settings, it goes unasked.
    answer_moving(workspaces, &workspace, &owner, Answer::Allow).await;
    demote(&actions, here, &agent, &ada).await.unwrap();
    assert_eq!(declining.asked().len(), 1, "allowed, nobody is asked");

    // Refused there, it is refused unasked and not offered.
    answer_moving(workspaces, &workspace, &owner, Answer::Deny).await;
    let refused = demote(&actions, here, &agent, &ada).await;
    assert!(
        matches!(&refused, Err(ActionCallError::Refused { reason }) if reason.contains("Agents")),
        "{refused:?}"
    );
    assert_eq!(declining.asked().len(), 1, "refused, nobody is asked");
    let verbs = offered(&actions, workspace_id, &agent).await;
    assert!(!verbs.iter().any(|verb| verb == ADD_MEMBER), "{verbs:?}");
    let grants = workspaces.agent_grants(Some(workspace_id), &agent).await;
    let reads = grants.answer(&super::MEMBERS_READ, tilo_clock::unix_now_ns());
    assert_ne!(reads, Answer::Deny, "it still reads who is in");
    server.shutdown().await;
}

/// A device of `person`'s root with `capabilities`.
fn device_of(
    person: &SigningKey,
    label: &str,
    capabilities: DeviceCapabilities,
) -> (SigningKey, DeviceCert) {
    let key = SigningKey::from_bytes(&rand::random());
    let mut cert = DeviceCert {
        user_public_key: person.verifying_key().to_bytes(),
        device_public_key: key.verifying_key().to_bytes(),
        device_label: label.into(),
        capabilities,
        issued_at_ns: 1,
        expires_at_ns: None,
        signature: [0; 64],
        issuer: None,
    };
    sign_device_cert(&mut cert, person).unwrap();
    (key, cert)
}

/// `device` let into `workspace` by its owner, under `seed`.
async fn let_in(
    workspaces: &Workspaces,
    workspace: &str,
    owner: &DeviceCert,
    (key, device): (&SigningKey, &DeviceCert),
    seed: u8,
) {
    let token = [seed; 8];
    let issued = workspaces
        .pre_admit(
            owner,
            PreAdmitRequest {
                request_id: [seed; 32],
                grant: signed_pre_admission(workspace, &token),
                recipient_user_public_key: Some(device.user_public_key),
                inviter_name: None,
            },
        )
        .await
        .unwrap();
    let reply = workspaces
        .admit_proven(
            issued.signed_invitation,
            (device.clone(), key),
            rand::random(),
            &device.device_label,
            Some(token.as_slice()),
        )
        .await;
    assert!(
        matches!(
            reply,
            tilo_server_protocol::workspaces::JoinReply::Admitted { .. }
        ),
        "{reply:?}"
    );
}

#[tokio::test]
async fn a_persons_own_key_removes_no_member_however_they_may() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces();
    let (workspace, workspace_id, actions) = hosted(workspaces).await;
    let ada = admit(workspaces, &workspace, &owner, 1).await;

    // Quinten administers the workspace; his scripts' key is him for what it writes.
    let quinten = SigningKey::from_bytes(&rand::random());
    let (laptop_signer, laptop) = device_of(&quinten, "laptop", DeviceCapabilities::member());
    let_in(workspaces, &workspace, &owner, (&laptop_signer, &laptop), 2).await;
    workspaces
        .change(
            &workspace,
            (&owner, rand::random()),
            (laptop.user_public_key, Administrator),
        )
        .await
        .unwrap();
    let (scripts_signer, scripts) =
        device_of(&quinten, "scripts", DeviceCapabilities::server_key_grant());
    let_in(
        workspaces,
        &workspace,
        &owner,
        (&scripts_signer, &scripts),
        3,
    )
    .await;
    // The laptop is a device of his own: it signs the change it asks for.
    crate::workspaces::fixtures::remember_admitted(&laptop, &laptop_signer);
    let remove = async |caller: &Caller, member: &DeviceCert| {
        let asked = request(
            &workspace,
            tilo_action_policy::roles::governance::REMOVE_MEMBER,
            json!({"person": hex::encode(member.user_public_key)}),
        );
        super::super::tests::invoke(&actions, workspace_id, caller, asked).await
    };
    // A key is no device of the person's own: it changes no place, so an administrator's key
    // removes nobody, however they may. Its session says it acts for him, as every key's does.
    let refused = remove(&caller(&scripts).delegated_to("scripts"), &ada).await;
    assert!(
        matches!(
            &refused,
            Err(ActionCallError::Refused { reason })
                if reason.contains("this computer is not one of the person's own Tilo devices")
        ),
        "{refused:?}"
    );

    // A device of theirs removes the member they may: the refusal is the key's, not the rule's.
    let removed = remove(&caller(&laptop), &ada).await;
    assert!(removed.is_ok(), "{removed:?}");

    // An Editor's own key removes nobody either: neither may they.
    let bo = SigningKey::from_bytes(&rand::random());
    let (bo_key_signer, bo_key) =
        device_of(&bo, "bo's scripts", DeviceCapabilities::server_key_grant());
    let_in(workspaces, &workspace, &owner, (&bo_key_signer, &bo_key), 4).await;
    let refused = remove(&caller(&bo_key).delegated_to("scripts"), &laptop).await;
    assert!(refused.is_err(), "{refused:?}");
    server.shutdown().await;
}

/// `answer` for every outside effect of `app`, set for the agent `claude` by
/// `owner` in the workspace's settings, under Agents: the bound the
/// workspace's list of its agents keeps for it, at the scopes the row keeps it
/// at (the workspace's own row at the kinds it names).
async fn set_under_agents(
    workspaces: &Workspaces,
    workspace: &str,
    owner: &DeviceCert,
    app: &str,
    answer: &str,
) {
    use tilo_action_policy::agent_answers::{self, AnswerScope};
    let person = hex::encode(owner.user_public_key);
    let answer = tilo_action_policy::Answer::parse(answer).expect("an answer");
    let grants: Vec<_> = AnswerScope::app(app)
        .kept_at()
        .iter()
        .map(|scope| {
            agent_answers::grant(
                workspace,
                ("claude", &person),
                (scope, tilo_action_types::ActionKind::Outside),
                answer,
                tilo_action_policy::Grantee::person(person.clone()),
            )
        })
        .collect();
    crate::workspaces::fixtures::record_grants(workspaces, workspace, &grants).await;
}

#[tokio::test]
async fn what_its_person_allows_under_agents_runs_unasked_within_their_account() {
    use tilo_action_policy::agent_answers::ACCOUNT_APP;
    use tilo_server_protocol::workspaces::CREATE_WORKSPACE;
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces();
    // The device that founded its person's own workspace founds the ones they make.
    crate::workspaces::person_workspace::found_named_by_the_fixture(workspaces)
        .await
        .expect("the device founds its person's own workspace");
    let (workspace, workspace_id, actions) = hosted(workspaces).await;
    let here = (workspace.as_str(), workspace_id);
    let ada = admit(workspaces, &workspace, &owner, 1).await;
    let agent = agent_of(&owner);
    let declining = Answering::declining();
    let make = || {
        let mut asked = request("", CREATE_WORKSPACE, json!({"name": "The agent's"}));
        asked.target = tilo_actions::remote::RemoteActionTarget {
            provider: ACCOUNT_APP.into(),
            address: tilo_actions::api::ActionAddress::new(
                tilo_server_protocol::workspaces::HOST_WORKSPACES_RESOURCE,
                CREATE_WORKSPACE,
            ),
        };
        asked
    };
    let in_workspace = actions.device_page(workspace_id, &owner);

    // By default it asks its person first, who says no here.
    assert!(demote(&actions, here, &agent, &ada).await.is_err());
    let making = make();
    let first = settled(in_workspace.invoke(&agent, making.clone())).await;
    let refused = answered(
        workspaces,
        (Some(workspace_id), Some(&owner)),
        &agent,
        &making,
        first,
    )
    .await;
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(declining.asked().len(), 2);

    // Allowed under Agents for the workspace's members and for their own
    // workspaces, it moves a member and makes a workspace unasked: what the
    // person may do themselves.
    set_under_agents(
        workspaces,
        &workspace,
        &owner,
        WORKSPACE_GOVERNANCE_PROVIDER,
        "allow",
    )
    .await;
    demote(&actions, here, &agent, &ada).await.unwrap();
    set_under_agents(workspaces, &workspace, &owner, ACCOUNT_APP, "allow").await;
    let making = make();
    let first = settled(in_workspace.invoke(&agent, making.clone())).await;
    let created = answered(
        workspaces,
        (Some(workspace_id), Some(&owner)),
        &agent,
        &making,
        first,
    )
    .await;
    assert!(created.is_ok(), "{created:?}");
    assert_eq!(declining.asked().len(), 2, "allowed, nobody is asked");
    server.shutdown().await;
}

/// An agent's `workspace.create` reaches the device of its person's that runs it: that device
/// founds the workspace itself, once its person said yes, and what they were asked names the
/// agent, not them.
#[tokio::test]
async fn an_agents_create_is_founded_on_its_persons_device_and_names_the_agent() {
    use tilo_action_policy::agent_answers::ACCOUNT_APP;
    use tilo_server_protocol::workspaces::CREATE_WORKSPACE;
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let device = test_host(dir.path(), &key, &owner).await;
    let workspaces = device.workspaces();
    // The device that founded its person's own workspace founds the ones they make.
    crate::workspaces::person_workspace::found_named_by_the_fixture(workspaces)
        .await
        .expect("the device founds its person's own workspace");
    let (_, workspace_id, actions) = hosted(workspaces).await;
    let agent = agent_of(&owner);
    let approving = Answering::approving();
    let mut making = request("", CREATE_WORKSPACE, json!({"name": "The agent's"}));
    making.target = tilo_actions::remote::RemoteActionTarget {
        provider: ACCOUNT_APP.into(),
        address: tilo_actions::api::ActionAddress::new(
            tilo_server_protocol::workspaces::HOST_WORKSPACES_RESOURCE,
            CREATE_WORKSPACE,
        ),
    };
    let first = settled(
        actions
            .device_page(workspace_id, &owner)
            .invoke(&agent, making.clone()),
    )
    .await;
    let created = answered(
        workspaces,
        (Some(workspace_id), Some(&owner)),
        &agent,
        &making,
        first,
    )
    .await;
    assert!(created.is_ok(), "{created:?}");
    assert!(
        workspaces
            .list()
            .await
            .iter()
            .any(|made| made.name == "The agent's"),
        "the person's device founds the agent's workspace"
    );
    let asked = approving.asked();
    assert!(
        matches!(&asked[..], [facts]
            if matches!(&facts.by, tilo_actions::remote::asked::AskedBy::Agent(named)
                if named.id == "claude")),
        "what the person answered names the agent: {asked:?}"
    );
    device.shutdown().await;
}

#[tokio::test]
async fn its_person_is_asked_last_once_their_own_checks_pass() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces();
    let (workspace, workspace_id, actions) = hosted(workspaces).await;
    let ada = admit(workspaces, &workspace, &owner, 1).await;
    let bo = admit(workspaces, &workspace, &owner, 2).await;
    let allowing = Answering::approving();

    // Ada removes nobody herself, so her agent is refused before she is asked:
    // her yes would be refused after.
    let remove = || {
        request(
            &workspace,
            tilo_action_policy::roles::governance::REMOVE_MEMBER,
            json!({"person": hex::encode(bo.user_public_key)}),
        )
    };
    let refused = in_workspace(&actions, workspace_id, &agent_of(&ada), remove()).await;
    assert!(refused.is_err(), "{refused:?}");
    assert!(allowing.asked().is_empty(), "{:?}", allowing.asked());

    // An administrator may remove Bo, and their agent's grants answer Ask: it
    // asks them first, and what they refuse leaves the member in place.
    workspaces
        .change(
            &workspace,
            (&owner, rand::random()),
            (ada.user_public_key, Administrator),
        )
        .await
        .unwrap();
    let refusing = Answering::declining();
    let refused = in_workspace(&actions, workspace_id, &agent_of(&ada), remove()).await;
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(refusing.asked().len(), 1, "the administrator is asked");
    let members = workspaces.summary(&workspace).await.unwrap().members;
    assert!(
        members
            .iter()
            .any(|member| member.root() == Some(bo.user_public_key) && !member.removed),
        "what she refused leaves Bo in place: {members:?}"
    );

    // What passes her checks is hers to answer, and the change hers to sign: her yes has the host
    // wait for her device, which asked, and never sign in its place. A device gone silent leaves
    // the call to end in plain words, nothing written; her device signs no other change.
    let silent = Answering::approving_unsigned();
    actions.sign_within(std::time::Duration::from_millis(300));
    let agent = agent_of(&ada);
    let before = workspaces.member_role(&workspace, bo.user_public_key).await;
    let to_viewer = request(
        &workspace,
        ADD_MEMBER,
        json!({"person": hex::encode(bo.user_public_key), "role": "viewer"}),
    );
    let here = actions.in_workspace(workspace_id);
    let (unsigned, facts) = tokio::join!(
        in_workspace(&actions, workspace_id, &agent, to_viewer.clone()),
        awaited_signature(&here, &agent, &to_viewer.invocation),
    );
    assert!(
        matches!(&unsigned, Err(ActionCallError::Refused { reason })
            if reason == tilo_peer_state::asked_signing::NOT_SIGNED_IN_TIME),
        "{unsigned:?}"
    );
    assert_eq!(
        workspaces.member_role(&workspace, bo.user_public_key).await,
        before
    );
    let rename = SettingsChange::Rename {
        name: "Taken".to_owned(),
    };
    let change = serde_json::to_value(WorkspaceMembershipCommand::Settings(rename)).unwrap();
    let other = SignFacts {
        change,
        ..facts.expect("the host waits for her device")
    };
    let key = admitted_key(&ada).expect("her device's key");
    let refused = signed_again(&to_viewer, &other, (&ada, &key), tilo_clock::wall()).await;
    assert_eq!(
        refused.unwrap_err(),
        tilo_peer_state::own_admission::NOT_ASKED
    );

    // Allowed again, her device signs it and it is written.
    let allowing = Answering::approving();
    actions.sign_within(tilo_peer_state::asked_signing::SIGN_WAIT);
    demote(&actions, (&workspace, workspace_id), &agent, &bo)
        .await
        .unwrap();
    assert_eq!(
        workspaces.member_role(&workspace, bo.user_public_key).await,
        Some(tilo_action_policy::Role::Commenter)
    );
    assert_eq!((silent.asked().len(), allowing.asked().len()), (1, 1));
    server.shutdown().await;
}

/// The kinds an agent's "Members and settings" answer names are the ones the workspace's own
/// actions are decided at: its governance, its members, its agents and its apps.
#[test]
fn the_members_and_settings_answer_names_the_workspaces_own_kinds() {
    assert_eq!(
        agent_answers::WORKSPACE_KINDS,
        [
            WORKSPACE_GOVERNANCE_KIND,
            tilo_resource_store::WORKSPACE_MEMBERS_KIND,
            tilo_actions::remote::WORKSPACE_AGENTS_KIND,
            tilo_resource_store::apps::KIND,
        ]
    );
}

/// Nobody but a person answers for their agent. Ada's answer letting her agent read and change
/// what the seat's account serves is refused when Carol, whom the owner made an administrator,
/// writes it in Ada's name, as a grant or as a member change, and when the agent's own key that
/// Ada's root certified writes it: the workspace holds no answer the agent reaches anything by.
/// Ada's own answer is taken, and so is the owner's for an agent of their own.
#[tokio::test]
async fn nobody_but_its_person_answers_for_their_agent() {
    use tilo_action_policy::Change;
    use tilo_actions::remote::SERVER_ACCOUNT_PROVIDER;
    use tilo_user_identity::AgentScope;
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces();
    let (workspace, workspace_id, _actions) = hosted(workspaces).await;
    let ada_root = SigningKey::from_bytes(&rand::random());
    let ada = device_of(&ada_root, "Ada's laptop", DeviceCapabilities::member());
    let carol = device_of(
        &SigningKey::from_bytes(&rand::random()),
        "Carol's laptop",
        DeviceCapabilities::member(),
    );
    let scope = AgentScope::agent_in(*workspace_id.as_uuid().as_bytes(), "scout");
    let scout = device_cert(&ada_root, "scout", DeviceCapabilities::agent_grant(scope));
    for (seed, (signer, device)) in [(2, &ada), (3, &carol), (4, &scout)] {
        let_in(workspaces, &workspace, &owner, (signer, device), seed).await;
        crate::workspaces::fixtures::remember_admitted(device, signer);
    }
    let made = (carol.1.user_public_key, Administrator);
    workspaces
        .change(&workspace, (&owner, rand::random()), made)
        .await
        .unwrap();
    let person = hex::encode(ada.1.user_public_key);
    let answer = |kind| {
        agent_answers::grant(
            &workspace,
            ("scout", &person),
            (&AnswerScope::app(SERVER_ACCOUNT_PROVIDER), kind),
            Answer::Allow,
            Grantee::person(person.clone()),
        )
    };
    let answers = async |agent: &str, person: &str| {
        let policy = workspaces.policy_of(&workspace).await.unwrap();
        policy.grants_of_agent(agent, person).count()
    };
    let (read, change) = (answer(ActionKind::Read), answer(ActionKind::Undoable));
    let member = |grant| WorkspaceMembershipCommand::Member {
        change: Change::Grant(grant),
    };
    for (writer, command) in [
        (
            &carol.1,
            WorkspaceMembershipCommand::Grant {
                grant: read.clone(),
            },
        ),
        (&carol.1, member(change.clone())),
        (&scout.1, member(read.clone())),
    ] {
        let written = made_as(workspaces, &workspace, writer, command).await;
        assert!(written.is_err(), "{} answers for Ada", writer.device_label);
    }
    assert_eq!(answers("scout", &person).await, 0, "Ada answered nothing");

    for grant in [read, change] {
        let written = made_as(workspaces, &workspace, &ada.1, member(grant)).await;
        assert!(written.is_ok(), "Ada answers for her own agent");
    }
    assert_eq!(
        answers("scout", &person).await,
        2,
        "Ada answers for her own"
    );
    answer_moving(workspaces, &workspace, &owner, Answer::Allow).await;
    let owners = hex::encode(owner.user_public_key);
    assert_eq!(answers("claude", &owners).await, 1, "the owner for theirs");
    server.shutdown().await;
}

/// An agent shares only what it reads itself: once a rule keeps it from the workspace's files, it
/// shares none of them, though the person it acts for reads and shares them.
#[cfg(feature = "files")]
#[tokio::test]
async fn an_agent_shares_no_folder_it_cannot_read() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces();
    let (workspace, workspace_id, actions) = hosted(workspaces).await;
    let ada = admit(workspaces, &workspace, &owner, 1).await;
    let paths = crate::files::paths::Paths::new(
        workspaces.clone(),
        None,
        tokio::runtime::Handle::current(),
    );
    let made = workspace.clone();
    tokio::task::spawn_blocking(move || {
        paths.make_folder(&made, "trip").unwrap();
        paths.make_folder(&made, "trip/private").unwrap();
    })
    .await
    .unwrap();
    let _allowing = Answering::approving();
    let share = |path: &str| {
        request(
            &workspace,
            tilo_actions::remote::WORKSPACE_SHARE_FILE,
            json!({
                "path": path,
                "member": {"person": hex::encode(ada.user_public_key)},
                "role": "viewer",
            }),
        )
    };
    let agent = agent_of(&owner);
    in_workspace(&actions, workspace_id, &agent, share("trip"))
        .await
        .expect("an agent shares a folder it reads");

    let owner_hex = hex::encode(owner.user_public_key);
    let [files, ..] = crate::files::access::nodes(&workspace);
    let kept_out = tilo_action_policy::Grant::new(
        "keep-claude-from-the-files",
        Grantee::agent("claude", owner_hex.clone()),
        files,
        tilo_action_types::KindSet::ALL,
        Answer::Deny,
        Grantee::person(owner_hex),
    );
    given(workspaces, &workspace, &owner, vec![kept_out]).await;
    let refused = in_workspace(&actions, workspace_id, &agent, share("trip/private")).await;
    assert!(
        matches!(&refused, Err(ActionCallError::Refused { reason }) if reason.ends_with("You can share only what you can read")),
        "{refused:?}"
    );
    in_workspace(
        &actions,
        workspace_id,
        &caller(&owner),
        share("trip/private"),
    )
    .await
    .expect("its person shares the folder");
    server.shutdown().await;
}

/// `trip` and `trip/private` made in `workspace`'s tree, and the node each stands at.
#[cfg(feature = "files")]
async fn trip_folders(workspaces: &Workspaces, workspace: &str, id: WorkspaceId) -> [String; 2] {
    let paths = crate::files::paths::Paths::new(
        workspaces.clone(),
        None,
        tokio::runtime::Handle::current(),
    );
    let made = workspace.to_owned();
    tokio::task::spawn_blocking(move || {
        paths.make_folder(&made, "trip").unwrap();
        paths.make_folder(&made, "trip/private").unwrap();
    })
    .await
    .unwrap();
    let tree = workspaces
        .tree_items(id)
        .await
        .expect("the tree is held here");
    ["trip", "trip/private"].map(|path| {
        tree.iter()
            .find(|(_, at, _)| at == path)
            .map(|(node, ..)| node.clone())
            .expect("the folder is made")
    })
}

/// `caller`'s share of `path` with `member` to view, as the workspace's line answers it.
#[cfg(feature = "files")]
async fn share_as(
    actions: &ServiceWorkspaceActions,
    (workspace, id): (&str, WorkspaceId),
    caller: &Caller,
    (path, member): (&str, &DeviceCert),
) -> Result<Value, ActionCallError> {
    let asked = request(
        workspace,
        tilo_actions::remote::WORKSPACE_SHARE_FILE,
        json!({
            "path": path,
            "member": {"person": hex::encode(member.user_public_key)},
            "role": "viewer",
        }),
    );
    in_workspace(actions, id, caller, asked).await
}

/// Whether `answer` is the refusal a share of something its caller does not read gets.
#[cfg(feature = "files")]
fn not_theirs_to_share(answer: &Result<Value, ActionCallError>) -> bool {
    matches!(answer, Err(ActionCallError::Refused { reason }) if reason.ends_with("You can share only what you can read"))
}

/// An agent kept from the workspace's files shares none of them through a share made to its
/// person: what reaches the person does not reach the agent.
#[cfg(feature = "files")]
#[tokio::test]
async fn a_share_made_to_its_person_does_not_reach_an_agent() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces();
    let (workspace, workspace_id, actions) = hosted(workspaces).await;
    let ada = admit(workspaces, &workspace, &owner, 1).await;
    let [trip, _] = trip_folders(workspaces, &workspace, workspace_id).await;
    let _allowing = Answering::approving();
    let owner_hex = hex::encode(owner.user_public_key);
    let [files, ..] = crate::files::access::nodes(&workspace);
    let rule = |id: &str, grantee: Grantee, at, answer| {
        tilo_action_policy::Grant::new(
            id,
            grantee,
            at,
            tilo_action_types::KindSet::ALL,
            answer,
            Grantee::person(owner_hex.clone()),
        )
    };
    let trip = fs_protocol::file_action::node_scope(&workspace, &trip);
    let grants = vec![
        rule(
            "keep-claude-from-the-files",
            Grantee::agent("claude", owner_hex.clone()),
            files,
            Answer::Deny,
        ),
        rule(
            "trip-to-its-person",
            Grantee::person(owner_hex.clone()),
            trip,
            Answer::Allow,
        ),
    ];
    given(workspaces, &workspace, &owner, grants).await;
    let here = (workspace.as_str(), workspace_id);
    let refused = share_as(&actions, here, &agent_of(&owner), ("trip", &ada)).await;
    assert!(not_theirs_to_share(&refused), "{refused:?}");
    server.shutdown().await;
}

/// An agent shares only as far as its person reads, whatever its own delegation lets it: a person
/// the workspace keeps from its files has an agent that shares none of them.
#[cfg(feature = "files")]
#[tokio::test]
async fn an_agent_shares_nothing_its_person_does_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces();
    let (workspace, workspace_id, actions) = hosted(workspaces).await;
    let ada = admit(workspaces, &workspace, &owner, 1).await;
    trip_folders(workspaces, &workspace, workspace_id).await;
    let _allowing = Answering::approving();
    let kept_out = crate::files::access::nodes(&workspace).map(|node| {
        tilo_action_policy::Grant::new(
            format!("keep-ada-from-the-files:{node}"),
            Grantee::person(hex::encode(ada.user_public_key)),
            node,
            tilo_action_types::KindSet::ALL,
            Answer::Deny,
            Grantee::person(hex::encode(owner.user_public_key)),
        )
    });
    given(workspaces, &workspace, &owner, kept_out).await;
    let here = (workspace.as_str(), workspace_id);
    let bob = admit(workspaces, &workspace, &owner, 2).await;
    let refused = share_as(&actions, here, &agent_of(&ada), ("trip", &bob)).await;
    assert!(not_theirs_to_share(&refused), "{refused:?}");
    server.shutdown().await;
}

/// A share of an item is decided as the grant it is: one that lapsed, or one a Deny on the same
/// item stands beside, lets its holder share nothing of it.
#[cfg(feature = "files")]
#[tokio::test]
async fn a_lapsed_or_denied_share_is_not_shared_again() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces();
    let (workspace, workspace_id, actions) = hosted(workspaces).await;
    let ada = admit(workspaces, &workspace, &owner, 1).await;
    let [trip, private] = trip_folders(workspaces, &workspace, workspace_id).await;
    let _allowing = Answering::approving();
    let owner_hex = hex::encode(owner.user_public_key);
    let notes = Grantee::app("so.tilo.notes");
    let rule = |id: &str, node: &str, answer| {
        tilo_action_policy::Grant::new(
            id,
            notes.clone(),
            fs_protocol::file_action::node_scope(&workspace, node),
            tilo_action_types::KindSet::ALL,
            answer,
            Grantee::person(owner_hex.clone()),
        )
    };
    let lapsed = rule("trip-to-notes", &trip, Answer::Allow)
        .with_lifetime(tilo_action_types::Lifetime::Until(1));
    let grants = vec![
        lapsed,
        rule("private-to-notes", &private, Answer::Allow),
        rule("keep-notes-from-private", &private, Answer::Deny),
    ];
    given(workspaces, &workspace, &owner, grants).await;
    let here = (workspace.as_str(), workspace_id);
    let in_notes = caller(&owner).through_app("so.tilo.notes");
    for path in ["trip", "trip/private"] {
        let refused = share_as(&actions, here, &in_notes, (path, &ada)).await;
        assert!(not_theirs_to_share(&refused), "{path}: {refused:?}");
    }
    server.shutdown().await;
}

/// A person working in an app shares what the app reads too: an app the workspace gave none of
/// its files shares none of them, and one it gave them to shares them.
#[cfg(feature = "files")]
#[tokio::test]
async fn an_app_shares_only_what_it_reads_itself() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces();
    let (workspace, workspace_id, actions) = hosted(workspaces).await;
    let here = (workspace.as_str(), workspace_id);
    let ada = admit(workspaces, &workspace, &owner, 1).await;
    trip_folders(workspaces, &workspace, workspace_id).await;
    let _allowing = Answering::approving();
    let notes = caller(&owner).through_app("so.tilo.notes");

    let refused = share_as(&actions, here, &notes, ("trip", &ada)).await;
    assert!(not_theirs_to_share(&refused), "{refused:?}");

    let reads = crate::files::access::nodes(&workspace).map(|node| {
        tilo_action_policy::Grant::new(
            format!("files-to-notes:{node}"),
            Grantee::app("so.tilo.notes"),
            node,
            tilo_action_types::KindSet::ALL,
            Answer::Allow,
            Grantee::person(hex::encode(owner.user_public_key)),
        )
    });
    given(workspaces, &workspace, &owner, reads).await;
    share_as(&actions, here, &notes, ("trip", &ada))
        .await
        .expect("an app given the files shares them");
    server.shutdown().await;
}

/// A read of the tree asked once the device's part has ended is not made: nothing serves the
/// workspace's records any more, and a read that waited for them would never answer and would
/// keep the workspaces it reads alive.
#[cfg(feature = "files")]
#[test]
fn a_tree_read_asked_once_the_part_ended_is_not_made() {
    if !tilo_test_env::in_own_process_here(
        module_path!(),
        "a_tree_read_asked_once_the_part_ended_is_not_made",
    ) {
        return;
    }
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = hosting_device();
        let server = test_host(dir.path(), &key, &owner).await;
        let workspaces = server.workspaces();
        let (_, workspace_id, _) = hosted(workspaces).await;
        tilo_rt::Part::begin()
            .unwrap()
            .end(std::time::Duration::from_secs(5));
        let read = tilo_test_env::within(
            "a read asked after the part ended answers",
            workspaces.tree_items(workspace_id),
        )
        .await;
        assert!(read.is_none(), "the tree was read with no part serving it");
        server.shutdown().await;
    });
}
