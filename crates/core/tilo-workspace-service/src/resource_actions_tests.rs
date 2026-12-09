//! A resource's action is decided as whoever asks for it: the person, or the agent of theirs their
//! shell names as the one asking, bounded as that agent is, never as the person alone.

use serde_json::json;
use tilo_action_policy::agent_answers::{self, AnswerScope};
use tilo_action_policy::{Answer, Grant, Grantee, TreePath};
use tilo_action_types::{ActionKind, KindSet};
use tilo_actions::remote::{
    ActionCallError, Caller, InvokeArgument, InvokeRequest, ReceiptStatus, RemoteActionTarget,
};

use crate::workspaces::OwnWorkspaceOffer;
use crate::workspaces::fixtures::{answer_grant, hosting_device, record_grants, test_host};

/// The contact directory's type, as every caller names its record.
const CONTACTS: &str = "tilo.contacts.identities";

/// A contact added to the workspace's directory as `invoker` asks, where one does.
fn add_contact(label: &str, invoker: Option<tilo_actions::ActionInvoker>) -> InvokeRequest {
    let arguments = json!({"person": uuid::Uuid::new_v4().to_string(), "label": label});
    let address = tilo_actions::ActionAddress::new(CONTACTS, "project-contact");
    call(tilo_app_id::apps::CONTACTS, address, &arguments, invoker)
}

/// The call of `address` in `app`'s records with `arguments`, as `invoker` asks, where one does.
fn call(
    app: &str,
    address: tilo_actions::ActionAddress,
    arguments: &serde_json::Value,
    invoker: Option<tilo_actions::ActionInvoker>,
) -> InvokeRequest {
    InvokeRequest {
        asks: false,
        invocation: tilo_actions::InvocationId::new(),
        target: RemoteActionTarget {
            provider: app.to_owned(),
            address,
        },
        argument: InvokeArgument::Json(arguments.as_object().cloned().unwrap_or_default()),
        context: invoker
            .map(|invoker| tilo_actions::ActionContext::default().with_invoker(invoker)),
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    }
}

/// How `request`, asked by `caller` on this device, ended.
async fn status(
    workspaces: &crate::workspaces::Workspaces,
    caller: &Caller,
    request: InvokeRequest,
) -> ReceiptStatus {
    workspaces
        .providers()
        .invoke(caller, request)
        .expect("the device applies the directory's actions")
        .await
        .expect("the action answers")
        .expect("the action was taken")
        .status
}

fn agent(id: &str, person: &str) -> tilo_actions::ActionInvoker {
    tilo_actions::ActionInvoker::member(tilo_actions::MemberId::agent(id, person))
}

fn refused(status: &ReceiptStatus) -> bool {
    matches!(
        status,
        ReceiptStatus::Rejected {
            error: ActionCallError::NotPermitted
        }
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_the_shell_names_is_decided_as_itself_not_as_its_person() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let server = test_host(dir.path(), &key, &cert).await;
    let workspaces = server.workspaces();
    workspaces
        .offer_own_workspaces(OwnWorkspaceOffer::free("tilo.test"))
        .unwrap();
    let workspace = workspaces.create("Kitchen").await.unwrap().workspace;
    super::register(workspaces);
    let person = hex::encode(cert.user_public_key);
    let shell = Caller::authenticated(cert.user_public_key, cert.device_public_key)
        .in_workspace(workspace.clone());

    let own = status(workspaces, &shell, add_contact("Grace", None)).await;
    assert!(
        matches!(own, ReceiptStatus::Completed { .. }),
        "the person adds a contact: {own:?}"
    );

    // The workspace keeps Contacts from the agent: refused outright.
    record_grants(
        workspaces,
        &workspace,
        &[Grant::new(
            "scribe-contacts",
            Grantee::agent("scribe", person.clone()),
            TreePath::workspace(workspace.clone()).app(tilo_app_id::apps::CONTACTS),
            KindSet::ALL,
            Answer::Deny,
            Grantee::person(person.clone()),
        )],
    )
    .await;
    let denied = status(
        workspaces,
        &shell,
        add_contact("Ada", Some(agent("scribe", &person))),
    )
    .await;
    assert!(
        refused(&denied),
        "a rule on Contacts' node refuses the agent: {denied:?}"
    );

    // Its person narrowed another agent to Notes: it takes only what they answered.
    answer_grant(
        workspaces,
        &workspace,
        agent_answers::grant(
            &workspace,
            ("ranger", &person),
            (&AnswerScope::app("so.tilo.notes"), ActionKind::Outside),
            Answer::Allow,
            Grantee::person(person.clone()),
        ),
    )
    .await
    .expect("the person answers for their agent");
    let narrowed = status(
        workspaces,
        &shell,
        add_contact("Ada", Some(agent("ranger", &person))),
    )
    .await;
    assert!(
        refused(&narrowed),
        "an agent its person narrowed to Notes is refused Contacts: {narrowed:?}"
    );

    // Someone the shell names who is neither the person nor an agent of theirs asks nothing.
    let other = Some(tilo_actions::ActionInvoker::member(
        tilo_actions::MemberId::agent("scribe", "b0b"),
    ));
    let posing = status(workspaces, &shell, add_contact("Ada", other)).await;
    assert!(refused(&posing), "another person's agent: {posing:?}");

    let own = status(workspaces, &shell, add_contact("Lin", None)).await;
    assert!(
        matches!(own, ReceiptStatus::Completed { .. }),
        "the person's own change still goes: {own:?}"
    );
    server.shutdown().await;
}

/// A record is called by its app and the path its kind publishes, as every caller names one: the
/// person's devices are `so.tilo.devices` `tilo.devices#name-device`, which changes the record.
/// An action the record does not have is no such action, and a caller the person's workspace does
/// not admit is refused before anything of it is read.
#[tokio::test(flavor = "multi_thread")]
async fn a_record_is_called_by_its_app_and_the_path_it_publishes() {
    use crate::workspaces::person_workspace::{
        self,
        devices::{DEVICES, Devices},
    };
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let server = test_host(dir.path(), &key, &cert).await;
    let workspaces = server.workspaces();
    super::register(workspaces);
    let own = person_workspace::found_named_by_the_fixture(workspaces)
        .await
        .unwrap();
    person_workspace::apply_when_held(workspaces, DEVICES, Devices::keeping(&cert).unwrap())
        .await
        .unwrap();
    let device = hex::encode(cert.device_public_key);
    let named = json!({"device": device, "name": "Hallway server"});
    let call = |action: &str| {
        let address = tilo_actions::ActionAddress::new("tilo.devices", action);
        call(DEVICES.0, address, &named, None)
    };
    let person = Caller::authenticated(cert.user_public_key, cert.device_public_key)
        .in_workspace(own.clone());

    let named = status(workspaces, &person, call("name-device")).await;
    assert!(
        matches!(named, ReceiptStatus::Completed { .. }),
        "the person names their device by the record's app and path: {named:?}"
    );
    let record = person_workspace::read::<Devices>(workspaces, DEVICES)
        .await
        .unwrap();
    assert!(
        record
            .devices
            .iter()
            .any(|(_, kept)| kept.name.as_deref() == Some("Hallway server")),
        "the record calls the device what the person named it"
    );
    // The change is this device's own, under its key, while its history names the person: each
    // of the person's devices numbers its own changes, so two of them writing the record before
    // they sync make two changes that merge, never two first changes of one person's sequence.
    let document = workspaces
        .resource_document(&own, DEVICES.0, DEVICES.1)
        .await
        .unwrap()
        .expect("the record is kept");
    let mut document = automerge::AutoCommit::load(&document).unwrap();
    let person_actor = automerge::ActorId::from(
        tilo_actions::MemberId::person(hex::encode(cert.user_public_key)).actor_bytes(),
    );
    let device_actor = automerge::ActorId::from(cert.device_public_key.as_slice());
    assert!(
        document
            .get_changes(&[])
            .iter()
            .all(|change| *change.actor_id() != person_actor),
        "no change is written as the person, whom every device of theirs would number alike"
    );
    let heads = document.get_heads();
    let naming = heads
        .iter()
        .filter_map(|head| document.get_change_by_hash(head))
        .map(|change| change.actor_id().clone())
        .collect::<Vec<_>>();
    assert_eq!(naming, [device_actor], "the naming is this device's change");

    let unknown = status(workspaces, &person, call("explode")).await;
    assert!(
        matches!(
            unknown,
            ReceiptStatus::Rejected {
                error: ActionCallError::UnknownAction
            }
        ),
        "an action the record does not have is no such action: {unknown:?}"
    );

    let (_, stranger) = crate::workspaces::fixtures::guest_device();
    let outsider = Caller::authenticated(stranger.user_public_key, stranger.device_public_key)
        .in_workspace(own);
    let refused_outsider = status(workspaces, &outsider, call("name-device")).await;
    assert!(
        refused(&refused_outsider),
        "someone the workspace does not admit is refused: {refused_outsider:?}"
    );
    server.shutdown().await;
}

/// The read of `app`'s record of `kind`, as a walk calls it by `named`, one of the app's
/// providers.
fn read_of(named: &str, kind: &str) -> InvokeRequest {
    InvokeRequest {
        argument: InvokeArgument::None,
        ..call(
            named,
            tilo_actions::ActionAddress::new(kind, "read"),
            &json!({}),
            None,
        )
    }
}

/// The actions the provider `provider` lists for `caller`, each as its app, its resource and its
/// id.
async fn listed(
    workspaces: &crate::workspaces::Workspaces,
    caller: &Caller,
    provider: &str,
) -> Vec<(String, String, String)> {
    let query = tilo_actions::remote::CatalogueQuery {
        provider: Some(provider.to_owned()),
        max_results: tilo_actions::remote::MAX_CATALOGUE_PAGE,
        ..tilo_actions::remote::CatalogueQuery::default()
    };
    let page = workspaces
        .providers()
        .query(caller, query)
        .expect("the record's provider answers a listing")
        .await
        .expect("the listing answers")
        .expect("the listing is read");
    page.rows
        .iter()
        .filter_map(|row| {
            let action = row.action.as_ref()?;
            Some((
                row.app_id.clone(),
                action.address.resource.clone(),
                action.address.action.clone(),
            ))
        })
        .collect()
}

/// A record lists itself with its read beside its actions, and the read answers what it holds,
/// decided as every read of it is: called by its app or by the provider that listed it.
#[tokio::test(flavor = "multi_thread")]
async fn a_record_lists_and_answers_its_read() {
    use crate::workspaces::person_workspace::{
        self,
        devices::{DEVICES, Devices},
    };
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let server = test_host(dir.path(), &key, &cert).await;
    let workspaces = server.workspaces();
    super::register(workspaces);
    let own = person_workspace::found_named_by_the_fixture(workspaces)
        .await
        .unwrap();
    person_workspace::apply_when_held(workspaces, DEVICES, Devices::keeping(&cert).unwrap())
        .await
        .unwrap();
    let person = Caller::authenticated(cert.user_public_key, cert.device_public_key)
        .in_workspace(own.clone());
    let devices = "tilo.devices";

    let kept = listed(workspaces, &person, devices).await;
    assert!(
        kept.iter().any(|(app, resource, action)| app == DEVICES.0
            && resource == devices
            && action == "read"),
        "the devices list their read as their app's: {kept:?}"
    );
    assert!(
        kept.iter().any(|(_, _, action)| action != "read"),
        "and the actions this device answers on them: {kept:?}"
    );

    for named in [DEVICES.0, devices] {
        let ReceiptStatus::Completed { output } =
            status(workspaces, &person, read_of(named, devices)).await
        else {
            panic!("the person reads their devices through {named}");
        };
        let record = output.value.expect("the read answers the record");
        assert!(
            record["devices"]
                .as_object()
                .is_some_and(|kept| kept.contains_key(&hex::encode(cert.device_public_key))),
            "the read answers what the record holds: {record}"
        );
    }

    let (_, stranger) = crate::workspaces::fixtures::guest_device();
    let outsider = Caller::authenticated(stranger.user_public_key, stranger.device_public_key)
        .in_workspace(own);
    let refused_read = status(workspaces, &outsider, read_of(DEVICES.0, devices)).await;
    assert!(
        matches!(refused_read, ReceiptStatus::Rejected { .. }),
        "someone the workspace does not admit reads nothing of it: {refused_read:?}"
    );
    server.shutdown().await;
}

/// Settings answers the accounts' actions: their record lists its read alone, a read reaches it,
/// and any other action is Settings' own, never this record's.
#[tokio::test(flavor = "multi_thread")]
async fn a_record_its_app_answers_lists_and_answers_its_read_alone() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let server = test_host(dir.path(), &key, &cert).await;
    let workspaces = server.workspaces();
    super::register(workspaces);
    let own = crate::workspaces::person_workspace::found_named_by_the_fixture(workspaces)
        .await
        .unwrap();
    let person =
        Caller::authenticated(cert.user_public_key, cert.device_public_key).in_workspace(own);
    let settings = tilo_app_id::apps::SETTINGS;
    let accounts = accounts::person::AccountList::kind();
    let record = collab_types::workspace_document_id(accounts);

    assert_eq!(
        listed(workspaces, &person, &record).await,
        [(settings.to_owned(), accounts.to_owned(), "read".to_owned())],
        "the accounts list their read alone"
    );
    let read = status(workspaces, &person, read_of(settings, accounts)).await;
    assert!(
        matches!(read, ReceiptStatus::Completed { .. }),
        "the person reads their accounts by Settings and the record's path: {read:?}"
    );
    let change = RemoteActionTarget {
        provider: settings.to_owned(),
        address: tilo_actions::ActionAddress::new(accounts, "add"),
    };
    assert!(
        workspaces
            .providers()
            .answering(&change, crate::workspaces::providers::Reach::ThisDevice)
            .is_none(),
        "an action Settings answers on the accounts is not their record's here"
    );
    let named = status(
        workspaces,
        &person,
        InvokeRequest {
            target: RemoteActionTarget {
                provider: record,
                ..change
            },
            ..read_of(settings, accounts)
        },
    )
    .await;
    assert!(
        matches!(
            named,
            ReceiptStatus::Rejected {
                error: ActionCallError::UnknownAction
            }
        ),
        "named by its own provider, the record answers no action but its read: {named:?}"
    );
    server.shutdown().await;
}

/// The person's list of devices, as `tilo device ls` reads it through the record's read, shows a
/// device revoked though a raw write took the revocation out of the record since: the read holds
/// what this host saw revoked, and nothing writes it back into the record.
#[tokio::test(flavor = "multi_thread")]
async fn a_list_shows_a_device_revoked_after_a_raw_write_took_it_out_of_the_record() {
    use crate::workspaces::person_workspace::{
        self,
        devices::{DEVICES, Devices},
    };
    use tilo_user_identity::{RevocationEntry, RevocationReason, sign_revocation_entry};
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let server = test_host(dir.path(), &key, &cert).await;
    let workspaces = server.workspaces();
    super::register(workspaces);
    let own = person_workspace::found_named_by_the_fixture(workspaces)
        .await
        .unwrap();
    let root = ed25519_dalek::SigningKey::from_bytes(&[1; 32]);
    let person = cert.user_public_key;
    let (_, laptop) = crate::workspaces::fixtures::device_cert(
        &root,
        "Laptop",
        tilo_user_identity::DeviceCapabilities::member(),
    );
    person_workspace::devices::keep(workspaces, &laptop)
        .await
        .unwrap();
    let mut entry = RevocationEntry {
        user_public_key: person,
        revoked_device_public_key: laptop.device_public_key,
        revoked_at_ns: laptop.issued_at_ns + 1,
        reason: RevocationReason::Stolen,
        signature: [0; 64],
    };
    sign_revocation_entry(&mut entry, &root).unwrap();
    workspaces
        .announce_revocations(vec![entry.clone()])
        .await
        .unwrap();
    workspaces.refresh_blocked().await;
    let kind = <Devices as tilo_resource::Resource>::KIND;
    workspaces
        .author_record_kept(
            &own,
            (DEVICES.0, kind, DEVICES.1),
            crate::workspaces::fixtures::strip_revocations,
        )
        .await
        .unwrap();
    let caller = Caller::authenticated(person, cert.device_public_key).in_workspace(own);
    let ReceiptStatus::Completed { output } =
        status(workspaces, &caller, read_of(DEVICES.0, "tilo.devices")).await
    else {
        panic!("the person reads their devices");
    };
    let record = output.value.expect("the read answers the record");
    let (_, revocation) = tilo_server_protocol::devices::kept(
        &record,
        &hex::encode(laptop.device_public_key),
        &person,
    )
    .expect("the laptop is listed");
    assert_eq!(revocation, Some(entry), "the list shows the laptop revoked");
    server.shutdown().await;
}

/// The person's list of devices, as `tilo device ls` reads it through the record's read, shows a
/// device revoked though the record never held the revocation: the read holds what this host saw
/// revoked.
#[tokio::test(flavor = "multi_thread")]
async fn a_list_shows_a_device_revoked_that_the_record_never_held() {
    use crate::workspaces::person_workspace::{self, devices::DEVICES};
    use tilo_user_identity::{RevocationEntry, RevocationReason, sign_revocation_entry};
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let server = test_host(dir.path(), &key, &cert).await;
    let workspaces = server.workspaces();
    super::register(workspaces);
    let own = person_workspace::found_named_by_the_fixture(workspaces)
        .await
        .unwrap();
    let root = ed25519_dalek::SigningKey::from_bytes(&[1; 32]);
    let person = cert.user_public_key;
    let (_, laptop) = crate::workspaces::fixtures::device_cert(
        &root,
        "Laptop",
        tilo_user_identity::DeviceCapabilities::member(),
    );
    person_workspace::devices::keep(workspaces, &laptop)
        .await
        .unwrap();
    let mut entry = RevocationEntry {
        user_public_key: person,
        revoked_device_public_key: laptop.device_public_key,
        revoked_at_ns: laptop.issued_at_ns + 1,
        reason: RevocationReason::Stolen,
        signature: [0; 64],
    };
    sign_revocation_entry(&mut entry, &root).unwrap();
    crate::workspaces::fixtures::revoked_past_the_record(workspaces, &own, &entry).await;
    let caller = Caller::authenticated(person, cert.device_public_key).in_workspace(own);
    let ReceiptStatus::Completed { output } =
        status(workspaces, &caller, read_of(DEVICES.0, "tilo.devices")).await
    else {
        panic!("the person reads their devices");
    };
    let record = output.value.expect("the read answers the record");
    let (_, revocation) = tilo_server_protocol::devices::kept(
        &record,
        &hex::encode(laptop.device_public_key),
        &person,
    )
    .expect("the laptop is listed");
    assert_eq!(revocation, Some(entry), "the list shows the laptop revoked");
    server.shutdown().await;
}

/// The system record of `kind`, as its own device's `tilo do` on `device` calls `action` on it
/// with `arguments`: the record's own action, applied as the call's caller, the device's person,
/// and written as that device's change, which this host then judges as every member's change.
async fn called_on_their_device(
    workspaces: &crate::workspaces::Workspaces,
    workspace: &str,
    (device, key): (&tilo_user_identity::DeviceCert, &ed25519_dalek::SigningKey),
    (kind, action): (&str, &str),
    arguments: &serde_json::Value,
) -> Result<(), String> {
    let declared = super::Declared::all()
        .into_iter()
        .find(|declared| declared.kind.kind() == kind)
        .expect("the system keeps the record");
    let app = declared.app;
    let mut registry = tilo_actions::ActionRegistry::new();
    declared.kind.register(&mut registry);
    let person = tilo_actions::MemberId::person(hex::encode(device.user_public_key));
    let ambient = tilo_actions::ActionContext::default()
        .with_invoker(tilo_actions::ActionInvoker::member(person))
        .with_app(app, app);
    let address = tilo_actions::ActionAddress::new(declared.kind.kind(), action);
    let arguments = arguments.as_object().cloned().unwrap_or_default();
    let member = std::sync::Arc::new(crate::workspaces::MemberDevice {
        cert: device.clone(),
        signer: std::sync::Arc::new(key.clone()),
    });
    let names = (app, declared.kind.kind(), declared.id.as_str());
    workspaces
        .author_record_as(member, workspace, names, |doc| {
            let tree = declared
                .kind
                .publish(declared.kind.kind(), doc)
                .map_err(|error| error.to_string())?;
            let actor = doc.get_actor().to_bytes().to_vec();
            tilo_actions::api::invoke_json(
                doc,
                &[tree],
                &address,
                &arguments,
                (
                    tilo_actions::api::InvocationProvenance::caller(&actor).within(&ambient),
                    false,
                ),
                &registry,
                &mut tilo_actions::LocalTransport::new(),
            )
            .map(drop)
            .map_err(|error| format!("{error:?}"))
        })
        .await
}

/// Every member may ask the workspace to take a record in, a viewer too: the asks are written by
/// the record's actions alone. A viewer's field edit of their own ask, as `tilo do` on their
/// device makes it, that says someone else asked, swaps what the record held or answers the ask,
/// is refused, and the ask stays as its action wrote it.
#[tokio::test(flavor = "multi_thread")]
async fn a_viewers_field_edit_of_an_ask_is_refused() {
    use crate::workspaces::fixtures;
    use crate::workspaces::record_offers::{APP, KIND, RecordOffers};
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces();
    let (workspace, _, _) = fixtures::hosted_permissions(workspaces).await;
    let (viewer_key, viewer) = fixtures::admit_device(workspaces, &workspace, &owner, 3).await;
    let viewing = tilo_action_policy::Change::SetRole {
        person: hex::encode(viewer.user_public_key),
        role: tilo_workspace_join::Role::Viewer,
    };
    workspaces
        .change(&workspace, (&owner, [4; 32]), viewing)
        .await
        .unwrap();
    let viewers = async |action: &str, arguments: serde_json::Value| {
        let device = (&viewer, &viewer_key);
        called_on_their_device(workspaces, &workspace, device, (KIND, action), &arguments).await
    };
    let ask = json!({
        "id": "o1", "from_workspace": "w", "from_name": "Elsewhere", "app": "so.tilo.notes",
        "kind": "note", "record": "r1", "title": "Plans", "keep": true, "content": "AAAA",
    });
    viewers("offer-record", ask).await.expect("the viewer asks");
    let held = async || {
        let id = crate::workspaces::record_offers::record();
        let held = workspaces
            .read_resource::<RecordOffers>(&workspace, (APP, &id))
            .await
            .expect("the asks read")
            .expect("the asks are kept");
        held.offers.get("o1").cloned().expect("the viewer's ask")
    };
    let asked = held().await;
    let owners = tilo_actions::MemberId::person(hex::encode(owner.user_public_key));
    for (field, value) in [
        ("from", serde_json::to_value(owners).unwrap()),
        ("content", json!("BBBB")),
        ("state", json!("accepted")),
    ] {
        let edit = json!({"edit": {
            "path": [{"field": "offers"}, {"key": "o1"}, {"field": field}],
            "op": "set", "value": value,
        }});
        let forged = viewers("field-edit", edit).await;
        assert!(
            forged.is_err(),
            "a viewer's field edit of the ask's {field} is refused: {forged:?}"
        );
    }
    assert_eq!(held().await, asked, "the ask is as its action wrote it");
    server.shutdown().await;
}

/// An editor may make the workspace's agents and rename them, but who an agent acts for, what it
/// may spend and whether it works are its actions' alone. An editor's field edit of those, as
/// `tilo do` on their device makes it, is refused; the agent's name still edits.
#[tokio::test(flavor = "multi_thread")]
async fn an_editors_field_edit_of_an_agents_principal_is_refused() {
    use crate::workspaces::fixtures;
    use tilo_workspace_agent::{KIND, OWNER, WorkspaceAgents};
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = server.workspaces();
    let (workspace, _, _) = fixtures::hosted_permissions(workspaces).await;
    let (editor_key, editor) = fixtures::admit_device(workspaces, &workspace, &owner, 3).await;
    let editors = async |action: &str, arguments: serde_json::Value| {
        let device = (&editor, &editor_key);
        called_on_their_device(workspaces, &workspace, device, (KIND, action), &arguments).await
    };
    editors("create-agent", json!({"name": "Scout"}))
        .await
        .expect("the editor makes an agent");
    let held = async || {
        let id = collab_types::workspace_document_id(KIND);
        let held = workspaces
            .read_resource::<WorkspaceAgents>(&workspace, (OWNER, &id))
            .await
            .expect("the agents read")
            .expect("the agents are kept");
        held.agents
            .iter()
            .next()
            .cloned()
            .expect("the editor's agent")
    };
    let made = held().await;
    let edit = |field: &str, value: serde_json::Value| {
        json!({"edit": {
            "path": [{"field": "agents"}, {"item": made.id.0}, {"field": field}],
            "op": "set", "value": value,
        }})
    };
    let owners = hex::encode(owner.user_public_key);
    for (field, value) in [
        ("acts_for", json!(owners)),
        ("spend_limit_micros", json!(1_000_000_000_u64)),
        ("state", json!("paused")),
    ] {
        let forged = editors("field-edit", edit(field, value)).await;
        assert!(
            forged.is_err(),
            "an editor's field edit of the agent's {field} is refused: {forged:?}"
        );
    }
    assert_eq!(held().await, made, "the agent is as its action made it");
    editors("field-edit", edit("name", json!("Scout two")))
        .await
        .expect("an editor renames the agent");
    assert_eq!(held().await.name, "Scout two", "the agent's name edits");
    server.shutdown().await;
}
