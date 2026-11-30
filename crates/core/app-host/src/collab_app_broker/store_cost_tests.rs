// What one store command costs an app: the command an app's process sends over its
// collaboration connection, through the device's dispatch, to the workspace's real store and
// back. An app holds no store of its own, so an action that names many resources makes as many
// trips; a trip that costs milliseconds makes an import of a few hundred rows take seconds.

use tilo_broker_core::services::ResourceServices as _;
use tilo_workspace_service::workspaces::fixtures;

/// How many commands the trip is measured over.
const ASKS: u32 = 100;

/// The median, 95th percentile and longest of `samples`, by nearest rank.
fn percentiles(
    mut samples: Vec<std::time::Duration>,
) -> (
    std::time::Duration,
    std::time::Duration,
    std::time::Duration,
) {
    samples.sort_unstable();
    let at = |percent: usize| {
        samples
            .get(samples.len().saturating_sub(1).saturating_mul(percent) / 100)
            .copied()
            .unwrap_or_default()
    };
    (at(50), at(95), samples.last().copied().unwrap_or_default())
}

#[allow(
    clippy::future_not_send,
    reason = "the connection tasks and its wire run on the test LocalSet"
)]
#[tokio::test(flavor = "current_thread")]
async fn a_store_command_round_trip_to_the_workspace_store_is_a_local_trip() {
    tokio::task::LocalSet::new()
        .run_until(Box::pin(async {
            let directory = tempfile::tempdir().unwrap();
            let (key, cert) = fixtures::hosting_device();
            let server = fixtures::test_host(directory.path(), &key, &cert).await;
            let workspaces = server.workspaces();
            workspaces
                .offer_own_workspaces(tilo_workspace_service::workspaces::OwnWorkspaceOffer::free(
                    "tilo.test",
                ))
                .unwrap();
            let workspace = workspaces.create("Cost").await.unwrap().workspace;

            // The device's one store, as the daemon hands it to the app connections: the workspaces'
            // own, not a fixture that answers without a store at all.
            let fanout = Arc::new(FanoutState::new());
            let channels = Arc::new(Mutex::new(BrokerChannels::default()));
            // Receipts commit through the device's workspace service, as a session's do.
            let receipts = crate::test_support::ServiceReceipts::of(workspaces.clone());
            let publisher = PeerPublisher::with_commits(Arc::new(receipts));
            let services = crate::services::ProcessServices {
                resources: Some(Arc::new(server.workspaces().clone())),
                ..Default::default()
            };
            let (state, bridge_rx) = AppBrokerState::new_configured(
                &fanout,
                channels,
                publisher,
                Some(Arc::new(workspaces.clone())),
                None,
                None,
                services,
            );
            state
                .attach_certificate_authority(Some(Arc::new(DeviceOf(cert.clone()))))
                .unwrap();
            let directories = Rc::new(LocalActionDirectoryRegistry::new(bridge_rx));
            let (client, _served, _carried) = certified_rpc(
                &state,
                &directories,
                state.next_peer_id(),
                cert.clone(),
                None,
            );

            let route = CrdtRoute::record("so.tilo.cost", workspace, "cost");
            let channel = client.record(&route.channel_key(), "");
            let command = serde_json::to_vec(&collab_types::store::wire::Command::Count {
                kind: "cost.item".to_owned(),
                filters: Vec::new(),
            })
            .unwrap();
            // The first command opens the record on the connection; the trip is measured over
            // the ones after it, which is what an action's loop makes.
            let opening = std::time::Instant::now();
            channel
                .resource_command(&command)
                .await
                .unwrap_or_else(|error| panic!("the store answered no command: {error}"));
            let first = opening.elapsed();
            let mut samples = Vec::new();
            for ask in 0..ASKS {
                let started = std::time::Instant::now();
                channel
                    .resource_command(&command)
                    .await
                    .unwrap_or_else(|error| panic!("ask {ask} was not answered: {error}"));
                samples.push(started.elapsed());
            }
            let (median, p95, longest) = percentiles(samples);
            eprintln!(
                "a store command through the daemon: first {first:?}, then median {median:?}, \
                 p95 {p95:?}, max {longest:?} over {ASKS} commands"
            );
            assert!(
                p95 < std::time::Duration::from_millis(2),
                "one store command over the connection has a p95 of {p95:?} (median {median:?}, \
                 max {longest:?}): a local wire answers in well under a millisecond, and an app \
                 makes one trip per resource its action touches"
            );
        }))
        .await;
}

/// An app on a device that is not its workspace's host asks the store to drop the fields its
/// build retired when it opens. That ask reaches the device's one store through the same dispatch
/// as every store command, on the service's writes thread. The fields' documents are sealed to a
/// group whose keys the key service is still founding, so the work waits at the keys; the app's
/// command is answered all the same, and the retire lands once the keys are here.
#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one app's open on a member copy, from the record the earlier build wrote to the ask"
)]
async fn a_retire_away_from_the_workspace_host_is_answered_while_its_keys_are_founded() {
    use tilo_workspace_service::workspaces::fixtures;

    const APP: &str = "test.retiring";
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, invitation) =
        fixtures::shared(serving_state.path(), "Retiring", 42).await;
    let workspace = created.workspace.clone();
    let member = fixtures::member_service(member_state.path(), device.clone()).await;
    let copies = member.workspaces().clone();
    copies
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    // The app runs in the workspace, and both devices judge its record kind: the host's store
    // takes the earlier build's write, and the member copy's knows what the build retired.
    let kind = fixtures::declare_naming_kind(serving.workspaces(), APP);
    fixtures::declare_naming_kind(member.workspaces(), APP);
    fixtures::runs_app(serving.workspaces(), &workspace, APP)
        .await
        .expect("the workspace runs the app");
    let host = hex::encode(serving.workspaces().device_cert().user_public_key);
    fixtures::write_store(
        serving.workspaces(),
        &workspace,
        APP,
        fixtures::names_content(
            &kind,
            "letter",
            "name",
            blake3::hash(b"kept").to_hex().as_str(),
            collab_types::EVERY_MEMBER,
            &host,
        ),
    )
    .await
    .expect("the earlier build's record is written");
    // The copy reads the version the workspace runs before the app asks.
    let surface = collab_types::app_surface::hash_of(APP).expect("the app has a surface");
    let reading = copies.clone();
    let id = tilo_server_protocol::WorkspaceId::parse(&workspace).unwrap();
    tilo_test_env::within(
        "the member copy reads the app the workspace runs",
        async move {
            loop {
                let running = reading
                    .copy_now(id)
                    .is_some_and(|copy| copy.peer.running_surface(APP) == Some(surface));
                if running {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        },
    )
    .await;
    let services = member.workspaces().clone();
    let cert = member.workspaces().device_cert().clone();
    let caller =
        tilo_actions::remote::Caller::authenticated(cert.user_public_key, cert.device_public_key)
            .in_workspace(&workspace);
    let context =
        tilo_broker_core::services::ResourceRequestContext::authenticated(APP, &workspace, caller)
            .of_app_process();
    // The copy holds the record the earlier build wrote before the app asks to drop its field.
    let get = || collab_types::store::wire::Command::Get {
        kind: kind.clone(),
        id: "letter".to_owned(),
    };
    tilo_test_env::within("the member copy holds the earlier build's record", async {
        loop {
            let read = services
                .command(crate::services::Decided::by_the_test_device(
                    context.clone(),
                    get(),
                ))
                .await;
            if matches!(
                read,
                Ok(collab_types::store::wire::Reply::Resource(Some(_)))
            ) {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    let asked = || collab_types::store::wire::Command::Retire {
        app: APP.to_owned(),
        active_ids: Vec::new(),
        active_names: Vec::new(),
        retired: vec![("Kept.name".to_owned(), "f0001".to_owned())],
        surface: Some(surface),
        invoker: hex::encode(cert.user_public_key),
    };
    // The keys of the documents the retire writes are being founded: the work waits at the key
    // service, as it does on a device the group has yet to let in.
    let keys = fixtures::group_keys();
    keys.hold_openings();
    let began = std::time::Instant::now();
    let answered = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        services.command(crate::services::Decided::by_the_test_device(
            context.clone(),
            asked(),
        )),
    )
    .await
    .expect("the retire is answered while the app still waits")
    .expect("the retire is taken");
    assert!(
        matches!(
            answered,
            collab_types::store::wire::Reply::Retire { waiting: true, .. }
        ),
        "the fields are not dropped yet: {answered:?}"
    );
    assert!(
        began.elapsed() < std::time::Duration::from_secs(1),
        "the answer waits for nothing the store is doing behind it: {began:?}"
    );
    // The retire is where the wait is: at the group's founding.
    tilo_test_env::within(
        "the retire waits at the group's founding",
        keys.opening_waits(),
    )
    .await;
    let again = tokio::time::timeout(
        std::time::Duration::from_secs(1),
        services.command(crate::services::Decided::by_the_test_device(
            context.clone(),
            asked(),
        )),
    )
    .await
    .expect("the app asks again without waiting for the first to land")
    .expect("an ask already under way is taken");
    assert!(
        matches!(
            again,
            collab_types::store::wire::Reply::Retire { waiting: true, .. }
        ),
        "the first retire is carried out once, behind the answer: {again:?}"
    );
    // The keys arrive: the retire lands, and the app's next ask finds nothing left to drop.
    keys.let_openings_go();
    tilo_test_env::within("the retire lands behind the app's ask", async {
        loop {
            match services
                .command(crate::services::Decided::by_the_test_device(
                    context.clone(),
                    asked(),
                ))
                .await
            {
                Ok(collab_types::store::wire::Reply::Retire { waiting: false, .. }) => return,
                Ok(_) => {}
                Err(why) => panic!("the retire was refused: {why}"),
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    drop(serving);
}
