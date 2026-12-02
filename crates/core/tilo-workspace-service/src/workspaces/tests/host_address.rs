//! Where a host answers, as the workspaces it hosts name it: the relay its
//! endpoint is reached through when it has one, and the address it has when
//! it has none.

use super::*;

/// A host answers through a server from the moment it opens: it waited for its
/// endpoint to name one, so the address its first workspace names for it is
/// the one it had as it opened, relay included.
#[tokio::test]
async fn a_host_reached_through_a_relay_names_it_from_the_start() {
    use tilo_delivery_protocol::workspace_join::{WorkspaceDeviceHintV1, reachable};
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let relay = test_host(dir.path(), &key, &cert).await;
    let addr = relay.node_addr();
    assert_eq!(
        addr.relay_urls().count(),
        1,
        "a host that opened names the relay it is reached through: {addr:?}"
    );
    let workspaces = relay.workspaces();
    let created = workspaces.create("Demo").await.unwrap();
    // What the workspace's governance took down of its host as it was created.
    let hosts = workspaces
        .workspace(&created.workspace)
        .await
        .unwrap()
        .lock()
        .await
        .peer()
        .governance()
        .keeping_devices();
    assert_eq!(hosts.len(), 1, "{hosts:?}");
    let hint = WorkspaceDeviceHintV1::from_transport_hint(&hosts[0]).unwrap();
    // A workspace says of its host what a stranger can dial of the address
    // the host opened with.
    let named = reachable(&addr);
    assert_eq!(hint.endpoint_addr, named);
    assert_eq!(
        hint.packet_relay_url,
        named
            .relay_urls()
            .next()
            .map_or_else(|| "iroh:direct".to_owned(), ToString::to_string)
    );
    relay.shutdown().await;
}

/// A host that comes back answering somewhere else names its new address in
/// the workspace it kept before it serves it: once, in place of the address
/// it named before, and what it answers a joiner is what the workspace says.
#[tokio::test]
async fn a_host_that_comes_back_elsewhere_names_its_new_address_in_the_workspace_it_kept() {
    use tilo_delivery_protocol::workspace_join::{WorkspaceDeviceHintV1, reachable};
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let server = test_host(dir.path(), &key, &cert).await;
    let first = server.node_addr();
    let workspace = server.workspaces().create("Demo").await.unwrap().workspace;
    server.shutdown().await;

    // The same host on the same state, behind another relay and another port.
    let server = test_host(dir.path(), &key, &cert).await;
    let second = server.node_addr();
    assert_ne!(first, second, "the host came back where it left");
    let workspaces = server.workspaces();
    let hosts = workspaces
        .workspace(&workspace)
        .await
        .unwrap()
        .lock()
        .await
        .peer()
        .governance()
        .keeping_devices();
    assert_eq!(hosts.len(), 1, "the host is named once: {hosts:?}");
    assert_eq!(hosts[0].host.device_public_key, cert.device_public_key);
    let hint = WorkspaceDeviceHintV1::from_transport_hint(&hosts[0]).unwrap();
    assert_eq!(hint.endpoint_addr, reachable(&second));
    assert_ne!(hint.endpoint_addr, reachable(&first));
    let answered = workspaces.hosts(&workspace).await.unwrap();
    assert_eq!(
        answered, hosts,
        "a joiner is answered what the workspace names"
    );
    server.shutdown().await;
}

/// A host whose endpoint has no relay to reach waits no longer for one than a
/// net report takes, then opens all the same and names the address it has: a
/// desktop on a network with no relay still serves its workspaces.
#[tokio::test]
async fn a_host_whose_endpoint_reaches_no_relay_opens_and_names_the_address_it_has() {
    use tilo_delivery_protocol::workspace_join::{WorkspaceDeviceHintV1, reachable};
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let endpoint = iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
        .secret_key(iroh::SecretKey::from_bytes(&key.to_bytes()))
        .bind()
        .await
        .expect("a loopback endpoint binds");
    let keeper = WorkspaceService::open(
        // The fixture's own setting: a host serving other people's workspaces
        // takes their work in them.
        ServiceConfig::new(
            dir.path().to_owned(),
            tilo_server_protocol::WorkSetting {
                from: tilo_server_protocol::WorkFrom::Anyone,
                ..tilo_server_protocol::WorkSetting::own_person()
            },
        ),
        ServiceIdentity {
            user_public_key: cert.user_public_key,
            device_signing_key: key.clone(),
            device_cert: cert.clone(),
            revocations: RevocationList::new(),
        },
        endpoint.clone(),
        Some(crate::workspaces::DeviceKeyGroups {
            keys: crate::workspaces::fixtures::founding_device(),
            sink: None,
        }),
    )
    .await
    .expect("a host with no relay to reach opens");
    let addr = keeper.node_addr();
    assert_eq!(addr.relay_urls().count(), 0, "{addr:?}");
    assert!(addr.ip_addrs().next().is_some(), "{addr:?}");
    let workspaces = keeper.workspaces();
    let created = workspaces.create("Demo").await.unwrap();
    let hosts = workspaces.hosts(&created.workspace).await.unwrap();
    assert_eq!(hosts.len(), 1, "{hosts:?}");
    let hint = WorkspaceDeviceHintV1::from_transport_hint(&hosts[0]).unwrap();
    assert_eq!(hint.endpoint_addr, reachable(&addr));
    assert_eq!(hint.packet_relay_url, "iroh:direct");
    keeper.shutdown().await;
    endpoint.close().await;
}

/// A keeper names itself and whether its machine is rented in the address it
/// signs, and the workspace's owners read both back with what it can read of
/// the workspace; renaming it re-signs the address every holder reads.
#[tokio::test]
async fn a_keeper_names_itself_and_its_rented_machine_in_the_address_it_signs() {
    use tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1;
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let endpoint = iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
        .secret_key(iroh::SecretKey::from_bytes(&key.to_bytes()))
        .bind()
        .await
        .expect("a loopback endpoint binds");
    let keeper = WorkspaceService::open(
        ServiceConfig {
            label: "tilo.sh".to_owned(),
            rented: true,
            origin: Some("https://eu1.tilo.sh".to_owned()),
            founding_registries: crate::service::RegistriesFile::default(),
            ..ServiceConfig::new(
                dir.path().to_owned(),
                tilo_server_protocol::WorkSetting::none(),
            )
        },
        ServiceIdentity {
            user_public_key: cert.user_public_key,
            device_signing_key: key.clone(),
            device_cert: cert.clone(),
            revocations: RevocationList::new(),
        },
        endpoint.clone(),
        Some(crate::workspaces::DeviceKeyGroups {
            keys: crate::workspaces::fixtures::founding_device(),
            sink: None,
        }),
    )
    .await
    .expect("a keeper opens");
    let workspaces = keeper.workspaces();
    let created = workspaces.create("Demo").await.unwrap();
    let hint = WorkspaceDeviceHintV1::from_transport_hint(
        &workspaces.hosts(&created.workspace).await.unwrap()[0],
    )
    .unwrap();
    assert_eq!(hint.label, "tilo.sh");
    assert_eq!(
        hint.origin.as_deref(),
        Some("https://eu1.tilo.sh"),
        "a site's keeper signs where its site answers"
    );
    assert!(hint.cloud, "a rented machine says its provider can read it");

    let listed = workspaces
        .keeping_devices(&created.workspace)
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].label, "tilo.sh");
    assert!(listed[0].reads, "a keeper holds the workspace's keys");
    assert!(listed[0].cloud);

    // Its person renames it in their admin workspace: every workspace it
    // holds names it by the new name from then on.
    workspaces.name_holder("Kitchen NAS").await;
    let renamed = WorkspaceDeviceHintV1::from_transport_hint(
        &workspaces.hosts(&created.workspace).await.unwrap()[0],
    )
    .unwrap();
    assert_eq!(renamed.label, "Kitchen NAS");
    assert!(renamed.cloud, "a name does not change the machine under it");
    keeper.shutdown().await;
    endpoint.close().await;
}

/// A host whose person takes anyone's work signs, in each workspace it serves, that it runs the
/// members' work there, and runs a member's shortcuts for them; switched to its own person's
/// devices, it signs its address anew without it, and runs them no longer.
#[tokio::test]
async fn a_host_signs_whether_it_takes_the_members_work_as_its_setting_changes() {
    use tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1;
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let host = test_host(dir.path(), &key, &cert).await;
    let workspaces = host.workspaces();
    let created = workspaces.create("Demo").await.unwrap();
    let signed = async || {
        WorkspaceDeviceHintV1::from_transport_hint(
            &workspaces.hosts(&created.workspace).await.unwrap()[0],
        )
        .unwrap()
    };
    let runs_members = async || {
        workspaces
            .state(&created.workspace)
            .await
            .unwrap()
            .runs_shortcuts_of(
                &cert.device_public_key,
                &hex::encode(cert.user_public_key),
                &hex::encode([0x4d; 32]),
            )
    };
    let first = signed().await;
    assert!(first.runs_work && first.takes_members_work, "{first:?}");
    assert!(runs_members().await, "it runs a member's shortcuts");

    assert!(workspaces.takes_members_work_in(&created.workspace));

    // Taking less is the host's own to sign, whatever its person's role: nothing waits.
    let answered = std::sync::Arc::new(std::sync::Mutex::new(None));
    let answer = {
        let answered = std::sync::Arc::clone(&answered);
        move |waiting| *answered.lock().unwrap() = Some(waiting)
    };
    workspaces
        .take_work(tilo_server_protocol::WorkSetting::own_person, answer)
        .await;
    assert_eq!(*answered.lock().unwrap(), Some(Vec::<String>::new()));
    assert!(
        !workspaces.takes_members_work_in(&created.workspace),
        "what arms and runs a member's shortcut here reads the setting as it is now"
    );
    let after = signed().await;
    assert!(after.runs_work, "it still runs its own person's work");
    assert!(
        !after.takes_members_work,
        "and signs that it runs no member's"
    );
    assert!(
        !runs_members().await,
        "a member's shortcuts no longer run here"
    );
    host.shutdown().await;
}

/// A person who switches the work setting twice in quick succession ends on what they chose
/// last. The first change is taken while the second is made: the second waits for the first
/// to be signed and answered, then reads the setting as it stands, so neither signs over the
/// other and the last answer given is the one for the last choice.
#[tokio::test]
async fn two_quick_changes_of_the_work_setting_end_on_the_last() {
    use std::sync::{Arc, Mutex};
    use tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1;
    use tilo_server_protocol::{WorkFrom, WorkSetting};
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let host = test_host(dir.path(), &key, &cert).await;
    let workspaces = host.workspaces();
    let created = workspaces.create("Demo").await.unwrap();
    assert!(workspaces.takes_members_work_in(&created.workspace));
    let anyone = WorkSetting {
        from: WorkFrom::Anyone,
        ..WorkSetting::own_person()
    };
    // What each change did, in order: the setting it read, and its answer.
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let saved = Arc::new(Mutex::new(WorkSetting::own_person()));
    let change = |name: &'static str| {
        let (saved, read, answered) = (Arc::clone(&saved), Arc::clone(&seen), Arc::clone(&seen));
        let workspaces = workspaces.clone();
        tokio::spawn(async move {
            workspaces
                .take_work(
                    move || {
                        let work = saved.lock().unwrap().clone();
                        read.lock()
                            .unwrap()
                            .push(format!("{name} read {:?}", work.from));
                        work
                    },
                    move |_| answered.lock().unwrap().push(format!("{name} answered")),
                )
                .await;
        })
    };
    // The person takes only their own devices' work: that change starts signing the address
    // anew. Before it is done they choose anyone's work again.
    let first = change("first");
    while seen.lock().unwrap().is_empty() {
        tokio::task::yield_now().await;
    }
    *saved.lock().unwrap() = anyone;
    let second = change("second");
    let (first, second) = tokio::join!(first, second);
    first.unwrap();
    second.unwrap();
    assert_eq!(
        *seen.lock().unwrap(),
        [
            "first read OwnDevices",
            "first answered",
            "second read Anyone",
            "second answered"
        ],
        "each change is taken and answered before the next reads the setting"
    );
    assert!(
        workspaces.takes_members_work_in(&created.workspace),
        "the last choice, anyone's work, is the one it takes"
    );
    let signed = WorkspaceDeviceHintV1::from_transport_hint(
        &workspaces.hosts(&created.workspace).await.unwrap()[0],
    )
    .unwrap();
    assert!(
        signed.takes_members_work,
        "and the one it signs: {signed:?}"
    );
    host.shutdown().await;
}

/// A host whose key its person's root no longer certifies, and another person's root does, runs
/// the work of the person the workspace knows it as, its person there, and not that of the
/// person its certificate names now: it takes no member's work, and to the workspace the second
/// person is no one of this device's.
#[tokio::test]
async fn a_host_certified_for_another_person_runs_the_work_of_the_one_the_workspace_knows() {
    use crate::work::{Actor, Ineligible, Turn, eligible};
    let dir = tempfile::tempdir().unwrap();
    let (host, workspace, (first, second)) =
        super::super::fixtures::certified_for_another(dir.path(), Vec::new()).await;
    let workspaces = host.workspaces();
    assert_eq!(
        workspaces.device_cert().user_public_key,
        second,
        "the host's certificate names the second person"
    );
    let as_person = |person: [u8; 32]| {
        Turn::once("shortcuts.shortcut:tidy#run", serde_json::json!({}))
            .acting_as(Actor::Person(hex::encode(person)))
    };
    assert_eq!(
        eligible(workspaces, &workspace, &as_person(first)).await,
        Ok(()),
        "it runs the work of the person the workspace knows it as"
    );
    assert!(
        matches!(
            eligible(workspaces, &workspace, &as_person(second)).await,
            Err(Ineligible::CannotActAs(_))
        ),
        "and not that of the person its certificate names"
    );
    host.shutdown().await;
}
