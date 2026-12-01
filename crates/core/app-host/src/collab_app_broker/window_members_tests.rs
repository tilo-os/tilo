// The store an app window reads: a window's instance on a device that joined someone else's
// workspace sends its reads on the app channel, and they are answered from that device's copy of
// the workspace. An app's own records read through the same channel in two-person sessions
// (`e2e/two-people`'s mail proof: Bo's window lists the messages delivered to the workspace);
// what this test holds is the workspace's members' resource, the one built answer a window reads
// of a workspace it joined rather than hosts.
//
// An app process's records are decided against the device's one record reader; this test asks
// only the read every window makes with no reader at all, since a window's members' resource is
// answered from the workspace's governance whichever app asks.

/// A member's device answers who is in the workspace through the app channel its window's
/// instance sends on: both people the workspace names, from the member copy it holds, on a
/// connection attested as the window's launch.
#[tokio::test(flavor = "current_thread")]
async fn window_members_read_through_the_app_channel() {
    use tilo_workspace_service::workspaces::fixtures;
    tokio::task::LocalSet::new()
        .run_until(async {
            let serving_state = tempfile::tempdir().unwrap();
            let member_state = tempfile::tempdir().unwrap();
            let (serving, device, created, invitation) =
                fixtures::shared(serving_state.path(), "Windows", 61).await;
            let workspace = created.workspace.clone();
            let member = fixtures::member_service(member_state.path(), device.clone()).await;
            member
                .workspaces()
                .join_member(&invitation)
                .await
                .expect("the member's device joins the workspace");

            // The broker the member's device serves, with its own copy as the one store, as the
            // daemon gives it: the window's connection is attested as the member's own device.
            let cert = member.workspaces().device_cert().clone();
            let fanout = Arc::new(FanoutState::new());
            let channels = Arc::new(Mutex::new(BrokerChannels::default()));
            let services = crate::services::ProcessServices {
                resources: Some(Arc::new(member.workspaces().clone())),
                workspace_memberships: Some(
                    tilo_workspace_service::workspaces::ProfileMemberships::new(
                        member.workspaces().clone(),
                        Arc::new(member.workspaces().clone())
                            as crate::services::WorkspaceAuthorityHandle,
                    ),
                ),
                ..Default::default()
            };
            let (state, bridge_rx) = AppBrokerState::new_configured(
                &fanout,
                channels,
                PeerPublisher::disabled(),
                Some(Arc::new(member.workspaces().clone())),
                None,
                None,
                services,
            );
            state
                .attach_certificate_authority(Some(Arc::new(DeviceOf(cert.clone()))))
                .unwrap();
            let directories = Rc::new(LocalActionDirectoryRegistry::new(bridge_rx));
            let (client, _served, _carried) =
                certified_rpc(&state, &directories, state.next_peer_id(), cert, None);
            let route = CrdtRoute::record("so.tilo.chat", workspace.clone(), "main");
            let channel = client.record(&route.channel_key(), "");
            channel
                .sealed()
                .await
                .expect("the window's connection opens the app's record");

            // Who is in the workspace, as the window's `workspace.members` read asks it: the
            // member's copy holds the workspace's governance from its join, and the read names
            // both people.
            let members = collab_types::store::wire::Command::Content {
                kind: tilo_resource_store::WORKSPACE_MEMBERS_KIND.to_owned(),
                id: tilo_resource_store::WORKSPACE_MEMBERS_ID.to_owned(),
            };
            let question = channel.clone();
            let people = tilo_test_env::within("the window reads the workspace's members", async {
                loop {
                    let reply = question
                        .resource_command(&serde_json::to_vec(&members).unwrap())
                        .await
                        .expect("the store answers the members read");
                    if let collab_types::store::wire::Reply::Content(Some(content)) =
                        serde_json::from_slice(&reply).expect("the store's answer")
                    {
                        let people = content
                            .get("people")
                            .and_then(serde_json::Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        if people.len() >= 2 {
                            return people;
                        }
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
            })
            .await;
            let named = |key: &[u8; 32]| {
                let person = hex::encode(key);
                people.iter().any(|row| {
                    serde_json::to_string(row)
                        .unwrap_or_default()
                        .contains(&person)
                })
            };
            assert!(
                named(&serving.workspaces().device_cert().user_public_key),
                "the window names the workspace's owner: {people:?}"
            );
            assert!(
                named(&device.1.user_public_key),
                "the window names its own person: {people:?}"
            );
            drop(serving);
        })
        .await;
}
