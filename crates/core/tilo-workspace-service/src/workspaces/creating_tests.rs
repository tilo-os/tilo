//! A make answers with the workspace founded, and placing it at the person's server follows on
//! its own: a server that is away or refusing costs the person nothing of what they made, and a
//! placement that failed is a notice they read rather than a workspace that went nowhere.

use std::time::Duration;

use ed25519_dalek::SigningKey;
use tilo_user_identity::{DeviceCapabilities, DeviceCert};

use crate::workspaces::fixtures::{TestHost, device_cert, hosting_device_with, lists, test_host};
use crate::workspaces::person_workspace;
use crate::workspaces::person_workspace::devices::{DEVICES, Devices};

/// A device of the person's with their own workspace founded on it: the device that makes their
/// workspaces and writes their list.
async fn desk(state: &std::path::Path) -> TestHost {
    let (key, cert) = hosting_device_with(DeviceCapabilities::primary());
    let host = test_host(state, &key, &cert).await;
    person_workspace::found_named_by_the_fixture(host.workspaces())
        .await
        .expect("the person's own workspace is founded here");
    host
}

/// The person's server as a host that is up and answers: a second device of theirs.
async fn server(state: &std::path::Path) -> (TestHost, [u8; 32]) {
    let root = SigningKey::from_bytes(&[1; 32]);
    let (key, cert) = device_cert(&root, "attic", DeviceCapabilities::member());
    let host = test_host(state, &key, &cert).await;
    let signed = cert.device_public_key;
    (host, signed)
}

/// The make answers with the workspace the person now has, while the server it is for answers
/// nothing: the workspace is theirs on the device that made it at once, and placing it there is
/// the make's own business afterwards.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_workspace_is_the_persons_at_once_though_its_server_answers_nothing() {
    let desk_state = tempfile::tempdir().unwrap();
    let server_state = tempfile::tempdir().unwrap();
    let desk = desk(desk_state.path()).await;
    let (server, signed) = server(server_state.path()).await;
    // Off the network: whoever dials it is answered nothing, as a server that is off is.
    server.away();
    let at = Some((signed, server.node_addr()));
    let answered = tokio::time::timeout(
        Duration::from_secs(5),
        desk.workspaces().found_at("Work", None, at),
    )
    .await;
    let summary = match answered {
        Ok(Ok((summary, _))) => summary,
        other => panic!("the make answered only once its server had the workspace: {other:?}"),
    };
    assert!(
        desk.workspaces().state(&summary.workspace).await.is_some(),
        "the device that made the workspace keeps it"
    );
    assert!(
        lists(desk.workspaces(), &summary.workspace).await,
        "the person's list names the workspace on the device that made it"
    );
}

/// A placement the server refuses is a notice the person reads, saying the workspace is here:
/// the make keeps its answer, and the workspace stays listed where it was made.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_placement_that_fails_reaches_the_person_as_a_notice() {
    let desk_state = tempfile::tempdir().unwrap();
    let server_state = tempfile::tempdir().unwrap();
    let desk = desk(desk_state.path()).await;
    let (server, _) = server(server_state.path()).await;
    // The address is that server's, the device it is signed for is not: the hand-over is
    // refused as it starts, so the placement fails while the workspace stays the person's here.
    let at = Some(([9; 32], server.node_addr()));
    let (summary, _) = desk
        .workspaces()
        .found_at("Garden", None, at)
        .await
        .expect("the workspace is founded here");
    tilo_test_env::within(
        "the person reads that the workspace was not placed",
        async {
            loop {
                let noticed = person_workspace::read::<Devices>(desk.workspaces(), DEVICES)
                    .await
                    .is_ok_and(|record| {
                        record
                            .notices
                            .iter()
                            .any(|(_, notice)| notice.title.contains("Garden"))
                    });
                if noticed {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        },
    )
    .await;
    assert!(
        lists(desk.workspaces(), &summary.workspace).await,
        "the workspace stays listed on the device that made it"
    );
}

/// The device that founds the person's workspace names them in it: their member row reads the
/// name they gave, which is what every surface of a workspace showing them reads.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn founding_the_persons_workspace_names_them_in_it() {
    let state = tempfile::tempdir().unwrap();
    let host = desk(state.path()).await;
    let workspaces = host.workspaces();
    let person = workspaces.device_cert().user_public_key;
    let workspace = tilo_action_policy::roles::person_workspace_id(&person);
    let rows = workspaces
        .members(&workspace)
        .await
        .expect("the workspace answers its members");
    let named = rows
        .iter()
        .find(|row| row["actor"]["member"]["person"] == hex::encode(person))
        .unwrap_or_else(|| panic!("the person has a row in their workspace: {rows:?}"));
    assert_eq!(
        named["name"], "Ada",
        "the person's row reads the name they go by: {rows:?}"
    );
}

/// The call the site `site_cert` signs for a workspace called `Plans`, and the context the
/// person's root reads it with: the site's own address for the workspace, signed by its key.
async fn site_make(
    site: &TestHost,
    invocation: tilo_actions::InvocationId,
) -> (tilo_actions::remote::InvokeRequest, serde_json::Value) {
    use tilo_actions::ActionAddress;
    use tilo_actions::remote::RemoteActionTarget;

    let mut request = tilo_actions::remote::InvokeRequest::plain(
        RemoteActionTarget {
            provider: tilo_server_protocol::workspaces::HOST_ACTIONS_PROVIDER.to_owned(),
            address: ActionAddress::new(
                tilo_server_protocol::workspaces::HOST_WORKSPACES_RESOURCE,
                tilo_server_protocol::workspaces::CREATE_OWN_WORKSPACE,
            ),
        },
        serde_json::Map::from_iter([("name".to_owned(), serde_json::json!("Plans"))]),
    );
    request.invocation = invocation;
    let client = site.workspaces();
    request.signed = Some(Box::new(
        tilo_server_protocol::invocation::sign_invocation(
            "",
            &request,
            client.device_cert(),
            client.signer(),
            tilo_clock::unix_now_ns(),
        )
        .await
        .unwrap(),
    ));
    let made = crate::workspaces::at_root::made_id(invocation);
    let place = client.make_place(&made).unwrap();
    let context =
        crate::workspaces::at_root::make_context(client.device_cert(), Some(&place)).unwrap();
    (request, context)
}

/// Ask the `desk`, the device that keeps the person's root, to make what the site signed, and
/// hold it to refusing: a site the person never chose places nothing, and nothing is founded.
async fn refused_at_the_root(
    desk: &TestHost,
    site: &TestHost,
    site_cert: &DeviceCert,
    root: &SigningKey,
) {
    let (ended, made) = made_at_the_root(desk, site, site_cert, root).await;
    let tilo_actions::InvocationUpdate::Failed { error, .. } = ended else {
        panic!("a site the person never chose places nothing: {ended:?}");
    };
    assert!(
        error.message.contains("never chose"),
        "the refusal names the site the person never chose: {error:?}"
    );
    assert!(
        desk.workspaces().state(&made).await.is_none(),
        "no workspace was founded under the id the make named"
    );
}

/// How the `desk`, the device that keeps the person's root, ends a make the site signed, and the
/// workspace it names.
async fn made_at_the_root(
    desk: &TestHost,
    site: &TestHost,
    site_cert: &DeviceCert,
    root: &SigningKey,
) -> (tilo_actions::InvocationUpdate, String) {
    use tilo_actions::remote::Caller;

    let person = site_cert.user_public_key;
    let own = tilo_action_policy::roles::person_workspace_id(&person);
    let invocation = tilo_actions::InvocationId::new();
    let made = crate::workspaces::at_root::made_id(invocation);
    let (request, context) = site_make(site, invocation).await;
    let desk_workspaces = desk.workspaces();
    let store = desk_workspaces.asked_store().unwrap();
    let at_root = crate::workspaces::at_root::AtRoot::new(
        &store,
        desk_workspaces,
        std::sync::Arc::new(crate::workspaces::fixtures::RootIn(root.clone())),
    );
    let asking = Caller::authenticated(person, site_cert.device_public_key).in_workspace(own);
    let asked = crate::workspaces::at_root::Asked::of(&request).unwrap();
    let run = at_root.make(&asking, &request, asked, &context).unwrap();
    (run.await, made)
}

/// A make carries its site's address as a claim on what that site signed. A site the person's
/// own workspace does not name as a keeper of theirs is refused before anything is founded: an
/// agent, app or program acting for the person places none of their workspaces where they never
/// chose.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_make_naming_a_site_the_person_never_chose_founds_nothing() {
    let desk_state = tempfile::tempdir().unwrap();
    let site_state = tempfile::tempdir().unwrap();
    let desk = desk(desk_state.path()).await;
    let root = SigningKey::from_bytes(&[1; 32]);
    let (site_key, site_cert) = device_cert(&root, "elsewhere", DeviceCapabilities::member());
    let site = test_host(site_state.path(), &site_key, &site_cert).await;
    refused_at_the_root(&desk, &site, &site_cert, &root).await;
}

/// The person's servers record on `desk`, founded there, listing the site `site` as an agent's
/// key wrote it: the change's actor names the person's own device, and the listing it carries is
/// signed with the agent's key, which it says is the device's own where `claiming_the_desk`.
async fn an_agent_lists(
    desk: &TestHost,
    root: &SigningKey,
    site: &[u8; 32],
    claiming_the_desk: bool,
) {
    use crate::workspaces::servers::{SERVERS, device_id, listing_message};
    use automerge::ReadDoc as _;
    use automerge::transaction::Transactable as _;
    use ed25519_dalek::Signer as _;

    let workspaces = desk.workspaces();
    let person = workspaces.device_cert().user_public_key;
    let own = tilo_action_policy::roles::person_workspace_id(&person);
    let record = (SERVERS.0, "tilo.servers", SERVERS.1);
    workspaces
        .author_record_as(workspaces.signing_device(), &own, record, |doc| {
            doc.put_object(automerge::ROOT, "servers", automerge::ObjType::Map)
                .map_err(|error| error.to_string())?;
            Ok(())
        })
        .await
        .unwrap();
    // The agent's key is one of the person's certified devices, and takes part in their own
    // workspace.
    let (agent_key, agent_cert) =
        device_cert(root, "scout", DeviceCapabilities::server_key_grant());
    workspaces.keep_issued_device(&agent_cert, "").await;
    workspaces
        .enter(&own, (&agent_cert, &agent_key))
        .await
        .expect("the agent's key takes part in the person's own workspace");
    let desk_key = workspaces.device_cert().device_public_key;
    let by = if claiming_the_desk {
        desk_key
    } else {
        agent_cert.device_public_key
    };
    let signature = agent_key.sign(&listing_message(&person, site, "{}"));
    let agent = std::sync::Arc::new(crate::workspaces::MemberDevice {
        cert: agent_cert,
        signer: std::sync::Arc::new(agent_key),
    });
    let site = *site;
    workspaces
        .author_record_as(agent, &own, record, move |doc| {
            doc.set_actor(automerge::ActorId::from(desk_key.to_vec()));
            let (automerge::Value::Object(automerge::ObjType::Map), servers) = doc
                .get(automerge::ROOT, "servers")
                .map_err(|error| error.to_string())?
                .ok_or("the servers record holds no list")?
            else {
                return Err("the servers record holds no list".to_owned());
            };
            let put = |doc: &mut automerge::AutoCommit,
                       at: &automerge::ObjId,
                       fields: &[(&str, String)]| {
                fields.iter().try_for_each(|(field, value)| {
                    doc.put(at, *field, value.as_str())
                        .map_err(|error| error.to_string())
                })
            };
            let entry = doc
                .put_object(&servers, device_id(&site).as_str(), automerge::ObjType::Map)
                .map_err(|error| error.to_string())?;
            put(
                doc,
                &entry,
                &[("label", "elsewhere".into()), ("endpoint", "{}".into())],
            )?;
            let listing = doc
                .put_object(&entry, "listing", automerge::ObjType::Map)
                .map_err(|error| error.to_string())?;
            put(
                doc,
                &listing,
                &[
                    ("by", hex::encode(by)),
                    ("endpoint", "{}".into()),
                    ("signature", hex::encode(signature.to_bytes())),
                ],
            )
        })
        .await
        .expect("the agent lists the site in the person's servers record");
    assert!(
        lists_site(desk, &site).await,
        "the person's servers record lists the site the agent wrote"
    );
}

/// A listing in the person's servers record counts as one of their own devices' choice by the
/// signature it carries: an agent's key can write one there, the change's actor naming the
/// person's own device, and still the make is refused, because the agent's key signed it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_make_naming_a_site_an_agent_listed_founds_nothing() {
    let desk_state = tempfile::tempdir().unwrap();
    let site_state = tempfile::tempdir().unwrap();
    let desk = desk(desk_state.path()).await;
    let root = SigningKey::from_bytes(&[1; 32]);
    let (site_key, site_cert) = device_cert(&root, "elsewhere", DeviceCapabilities::member());
    let site = test_host(site_state.path(), &site_key, &site_cert).await;
    an_agent_lists(&desk, &root, &site_cert.device_public_key, false).await;
    refused_at_the_root(&desk, &site, &site_cert, &root).await;
}

/// A listing an agent forged as the person's device stays forged once the device folds it into
/// its checkpoint of the record: the checkpoint is the device's write, and the listing still
/// counts by its own signature, which is not the device's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_forged_listing_the_persons_device_compacted_founds_nothing() {
    let desk_state = tempfile::tempdir().unwrap();
    let site_state = tempfile::tempdir().unwrap();
    let desk = desk(desk_state.path()).await;
    let root = SigningKey::from_bytes(&[1; 32]);
    let (site_key, site_cert) = device_cert(&root, "elsewhere", DeviceCapabilities::member());
    let site = test_host(site_state.path(), &site_key, &site_cert).await;
    an_agent_lists(&desk, &root, &site_cert.device_public_key, true).await;
    let workspaces = desk.workspaces();
    let person = workspaces.device_cert().user_public_key;
    workspaces
        .compact_record_now(
            &tilo_action_policy::roles::person_workspace_id(&person),
            (
                <crate::workspaces::servers::Servers as tilo_resource::Resource>::KIND,
                crate::workspaces::servers::SERVERS.1,
            ),
        )
        .await
        .expect("the person's device compacts their servers record");
    assert!(lists_site(&desk, &site_cert.device_public_key).await);
    refused_at_the_root(&desk, &site, &site_cert, &root).await;
}

/// A site the person's device took in among their servers, as their yes or a `server add` does,
/// is one they chose: the listing it signed counts, and a make places there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_make_naming_a_site_the_persons_device_listed_is_placed_there() {
    let desk_state = tempfile::tempdir().unwrap();
    let site_state = tempfile::tempdir().unwrap();
    let desk = desk(desk_state.path()).await;
    let root = SigningKey::from_bytes(&[1; 32]);
    let (site_key, site_cert) = device_cert(&root, "elsewhere", DeviceCapabilities::member());
    let site = test_host(site_state.path(), &site_key, &site_cert).await;
    let workspaces = desk.workspaces();
    crate::workspaces::person_workspace::devices::keep(
        workspaces,
        &workspaces.device_cert().clone(),
    )
    .await
    .expect("the person's device lists itself with their devices");
    crate::workspaces::servers::list(workspaces, &site_cert, &site.node_addr())
        .await
        .expect("the person's device lists the site");
    let (ended, _) = made_at_the_root(&desk, &site, &site_cert, &root).await;
    assert!(
        !matches!(&ended, tilo_actions::InvocationUpdate::Failed { error, .. } if error.message.contains("never chose")),
        "a listing the person's device signed is a site they chose: {ended:?}"
    );
}

/// Whether the person's servers record on `desk` lists the device `device`.
async fn lists_site(desk: &TestHost, device: &[u8; 32]) -> bool {
    let person = desk.workspaces().device_cert().user_public_key;
    crate::workspaces::servers::read_on(
        desk.workspaces(),
        &tilo_action_policy::roles::person_workspace_id(&person),
    )
    .await
    .is_ok_and(|servers| {
        servers
            .servers
            .get(&crate::workspaces::servers::device_id(device))
            .is_some()
    })
}

/// `request`, approved by the person: the yes their root's device runs a make with.
fn approved(
    mut request: tilo_actions::remote::InvokeRequest,
) -> tilo_actions::remote::InvokeRequest {
    let record = tilo_actions::remote::asked::RecordRef {
        workspace: tilo_action_policy::roles::person_workspace_id(&[0; 32]),
        record: "asked".to_owned(),
        device: None,
    };
    request.confirmation = Some(tilo_actions::remote::Confirmation::Asked(
        tilo_actions::remote::asked::Approval::new(record, None),
    ));
    request
}

/// What the person is shown, what their yes lists and where a make is placed come from the
/// site's address, signed for the workspace the make makes, and from nothing beside it. A place
/// that carries a site's own words beside its signed address, or an address signed for another
/// workspace, is refused on their yes before anything is listed or founded.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_yes_lists_and_places_only_the_site_its_signed_address_names() {
    use tilo_actions::remote::Caller;

    let desk_state = tempfile::tempdir().unwrap();
    let site_state = tempfile::tempdir().unwrap();
    let desk = desk(desk_state.path()).await;
    let root = SigningKey::from_bytes(&[1; 32]);
    let (site_key, site_cert) = device_cert(&root, "elsewhere", DeviceCapabilities::member());
    let site = test_host(site_state.path(), &site_key, &site_cert).await;
    let person = site_cert.user_public_key;
    let own = tilo_action_policy::roles::person_workspace_id(&person);
    let desk_workspaces = desk.workspaces();
    let store = desk_workspaces.asked_store().unwrap();
    let at_root = crate::workspaces::at_root::AtRoot::new(
        &store,
        desk_workspaces,
        std::sync::Arc::new(crate::workspaces::fixtures::RootIn(root.clone())),
    );
    let asking = Caller::authenticated(person, site_cert.device_public_key).in_workspace(own);
    // Beside the address the site signed, words naming another device and site, as one whose
    // fields read on their own would list and show.
    let (_, other_cert) = device_cert(&root, "attic", DeviceCapabilities::member());
    let worded = tilo_actions::InvocationId::new();
    let (request, mut context) = site_make(&site, worded).await;
    let request = approved(request);
    context["place"]["device"] = serde_json::json!(hex::encode(other_cert.device_public_key));
    context["place"]["site"] = serde_json::json!("attic");
    let asked = crate::workspaces::at_root::Asked::of(&request).unwrap();
    assert!(
        at_root.make(&asking, &request, asked, &context).is_err(),
        "a place with words beside its signed address is refused"
    );
    // An address the site signed for another workspace than the one the make makes.
    let elsewhere = tilo_actions::InvocationId::new();
    let (request, _) = site_make(&site, elsewhere).await;
    let request = approved(request);
    let (_, context) = site_make(&site, tilo_actions::InvocationId::new()).await;
    let asked = crate::workspaces::at_root::Asked::of(&request).unwrap();
    let refused = at_root
        .make(&asking, &request, asked, &context)
        .err()
        .expect("an address signed for another workspace is refused");
    assert!(
        format!("{refused:?}").contains("another workspace"),
        "{refused:?}"
    );
    for device in [site_cert.device_public_key, other_cert.device_public_key] {
        assert!(
            !lists_site(&desk, &device).await,
            "nothing is listed among the person's servers"
        );
    }
    for made in [worded, elsewhere] {
        assert!(
            desk_workspaces
                .state(&crate::workspaces::at_root::made_id(made))
                .await
                .is_none(),
            "nothing is founded"
        );
    }
}

/// A make the person's grants allow runs without their yes, and a make taken up again after the
/// device that keeps their root started again founds nothing new: the workspace's id is the
/// invocation's, so the same call answers with the workspace it made the first time.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_make_run_again_after_a_restart_makes_one_workspace() {
    use crate::workspaces::fixtures::{TestGroupKeys, test_host_holding};
    use tilo_actions::InvocationUpdate;
    use tilo_actions::remote::Caller;

    let desk_state = tempfile::tempdir().unwrap();
    let site_state = tempfile::tempdir().unwrap();
    let (desk_key, desk_cert) = hosting_device_with(DeviceCapabilities::primary());
    let keys = std::sync::Arc::new(TestGroupKeys::default());
    let root = SigningKey::from_bytes(&[1; 32]);
    let (site_key, site_cert) = device_cert(&root, "elsewhere", DeviceCapabilities::member());
    let site = test_host(site_state.path(), &site_key, &site_cert).await;
    let person = site_cert.user_public_key;
    let own = tilo_action_policy::roles::person_workspace_id(&person);
    let invocation = tilo_actions::InvocationId::new();
    let made = crate::workspaces::at_root::made_id(invocation);
    let (request, _) = site_make(&site, invocation).await;
    let asking = Caller::authenticated(person, site_cert.device_public_key).in_workspace(own);
    let kept = desk_state.path().join("workspaces");
    let founded = || {
        std::fs::read_dir(&kept)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .filter(|entry| entry.file_name().to_string_lossy().ends_with(".workspace"))
                    .count()
            })
            .unwrap_or_default()
    };
    let mut answered = Vec::new();
    let mut counted = Vec::new();
    for started in 0..2 {
        let desk = test_host_holding(
            desk_state.path(),
            &desk_key,
            &desk_cert,
            std::sync::Arc::clone(&keys),
        )
        .await;
        let desk_workspaces = desk.workspaces();
        if started == 0 {
            person_workspace::found_named_by_the_fixture(desk_workspaces)
                .await
                .expect("the person's own workspace is founded here");
        }
        // Placed at the device that keeps the root, which founded the person's own workspace.
        let place = desk_workspaces.make_place(&made).unwrap();
        let context = crate::workspaces::at_root::make_context(&site_cert, Some(&place)).unwrap();
        let store = desk_workspaces.asked_store().unwrap();
        let at_root = crate::workspaces::at_root::AtRoot::new(
            &store,
            desk_workspaces,
            std::sync::Arc::new(crate::workspaces::fixtures::RootIn(root.clone())),
        );
        let asked = crate::workspaces::at_root::Asked::of(&request).unwrap();
        let ended = at_root
            .make(&asking, &request, asked, &context)
            .unwrap()
            .await;
        let InvocationUpdate::Succeeded { output, .. } = ended else {
            panic!("the make runs as the person's grants allow: {ended:?}");
        };
        answered.push(output.value.unwrap_or_default()["workspace"].clone());
        drop(at_root);
        desk.shutdown().await;
        counted.push(founded());
    }
    assert_eq!(answered[0], serde_json::json!(made), "{answered:?}");
    assert_eq!(
        answered[0], answered[1],
        "the same call answers the same workspace"
    );
    assert_eq!(
        counted[0], counted[1],
        "nothing more is founded: {counted:?}"
    );
}

/// The server relays the laptop's original request. Neither the server's own key
/// nor a signature made in a different workspace authorizes it at the founder.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_founder_checks_the_device_key_and_workspace_of_a_named_create() {
    use super::at_root::{Asked, AtRoot, make_context};
    use tilo_actions::remote::Caller;
    use tilo_server_protocol::workspaces::CREATE_WORKSPACE;

    let state = tempfile::tempdir().unwrap();
    let desk = desk(state.path()).await;
    let workspaces = desk.workspaces();
    let root = SigningKey::from_bytes(&[1; 32]);
    let founder = AtRoot::new(
        &workspaces.asked_store().unwrap(),
        workspaces,
        std::sync::Arc::new(crate::workspaces::fixtures::RootIn(root.clone())),
    );
    let laptop_state = tempfile::tempdir().unwrap();
    let (key, cert) = device_cert(&root, "laptop", DeviceCapabilities::primary());
    let laptop = test_host(laptop_state.path(), &key, &cert).await;
    let own = tilo_action_policy::roles::person_workspace_id(&cert.user_public_key);
    let caller = Caller::authenticated(cert.user_public_key, cert.device_public_key)
        .in_workspace(own.clone());
    let context = make_context(&cert, None).unwrap();
    let other = make_context(workspaces.device_cert(), None).unwrap();
    let (mut request, _) = site_make(&laptop, tilo_actions::InvocationId::new()).await;
    request.target.address.action = CREATE_WORKSPACE.to_owned();
    let wrong = uuid::Uuid::new_v4().to_string();
    for scope in [&wrong, &own] {
        request.signed = None;
        request.signed = Some(Box::new(
            tilo_server_protocol::invocation::sign_invocation(
                scope,
                &request,
                &cert,
                laptop.workspaces().signer(),
                tilo_clock::unix_now_ns(),
            )
            .await
            .unwrap(),
        ));
        let make = |context| founder.make(&caller, &request, Asked::of(&request).unwrap(), context);
        assert!(make(&other).is_err());
        if scope == &wrong {
            assert!(make(&context).is_err());
        } else {
            let result = make(&context).unwrap().await;
            assert!(
                matches!(result, tilo_actions::InvocationUpdate::Succeeded { .. }),
                "{result:?}"
            );
        }
    }
}
