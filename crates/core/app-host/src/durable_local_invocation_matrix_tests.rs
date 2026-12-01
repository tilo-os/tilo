mod durable_local_matrix {
    use super::signed_worker::{
        Connection, CurrentHost, DurableDirectory, directory_state, join_worker, presentation,
        rpc_pair,
    };
    use super::*;
    struct Environment {
        home: crate::test_support::ProvisionedHome,
        cert: tilo_user_identity::DeviceCert,
        key: SigningKey,
        person: SigningKey,
        route: CrdtRoute,
        membership: WorkspaceTreeHandle,
        publisher: Arc<PeerPublisher>,
        authority: Arc<CurrentHost>,
        origin: crate::policy_clock::PolicyOrigin,
        control: crate::policy_clock::PolicyClockTestControl,
        /// Whether this host opened its workspaces: a host that opened none signs nothing.
        served: bool,
    }

    /// The person the fixture's workspaces are founded for: every environment's device is a
    /// device of theirs, as the service's shared participant is.
    const MEMBER_SEED: u8 = 0x5a;

    /// The device serving the fixture's workspaces and the service taking part in them, opened
    /// once for the whole test binary: opening a host costs seconds, a workspace in one costs
    /// little.
    struct SharedHosts {
        serving: tilo_workspace_service::workspaces::Workspaces,
        serving_cert: tilo_user_identity::DeviceCert,
        member: tilo_workspace_service::workspaces::Workspaces,
        member_cert: tilo_user_identity::DeviceCert,
        /// Workspaces made and joined before the fixtures ask for them: a fixture then waits
        /// only for one already made.
        ahead: tokio::sync::Mutex<tokio::sync::mpsc::Receiver<String>>,
        /// The state both hosts keep, for as long as this process runs.
        _root: tempfile::TempDir,
    }

    /// How many workspaces are made ahead of the fixtures asking for them.
    const AHEAD: usize = 32;
    /// How many workspaces a test binary can have made ahead before a fixture makes its own.
    const AHEAD_AT_MOST: usize = 240;

    impl SharedHosts {
        /// A workspace of the serving device that the member service already joined, made here
        /// when the fixtures ran ahead of the queue.
        async fn workspace(&self) -> String {
            let mut ahead = self.ahead.lock().await;
            if let Some(workspace) = ahead.recv().await {
                return workspace;
            }
            drop(ahead);
            make_workspace(
                &self.serving,
                &self.serving_cert,
                &self.member,
                &self.member_cert,
            )
            .await
        }
    }

    /// [`SharedHosts`], opened on their own runtime the first time a fixture asks: the hosts'
    /// work must outlive the test that opened them, and a test's runtime ends with the test.
    fn shared_hosts() -> &'static SharedHosts {
        use std::sync::OnceLock;
        static HOSTS: OnceLock<SharedHosts> = OnceLock::new();
        HOSTS.get_or_init(|| {
            let (ready, open) = std::sync::mpsc::channel();
            std::thread::Builder::new()
                .name("durable-fixture-hosts".into())
                .spawn(move || {
                    use tilo_workspace_service::workspaces::fixtures;
                    let runtime = tokio::runtime::Builder::new_multi_thread()
                        .worker_threads(4)
                        .enable_all()
                        .build()
                        .expect("the fixture hosts' runtime opens");
                    let root = tempfile::tempdir().expect("the fixture hosts' state");
                    let (serving_key, serving_cert) = fixtures::hosting_device();
                    let (serving, member, member_cert) = runtime.block_on(async {
                        let serving = fixtures::test_host_holding(
                            &root.path().join("serving"),
                            &serving_key,
                            &serving_cert,
                            fixtures::group_keys(),
                        )
                        .await;
                        let (_, member_cert) = fixtures::laptop(MEMBER_SEED);
                        let member = fixtures::member_service(
                            &root.path().join("member"),
                            fixtures::laptop(MEMBER_SEED),
                        )
                        .await;
                        (serving, member, member_cert)
                    });
                    let (workspaces, ahead) = tokio::sync::mpsc::channel(AHEAD);
                    let hosts = SharedHosts {
                        serving: serving.workspaces().clone(),
                        serving_cert,
                        member: member.workspaces().clone(),
                        member_cert,
                        ahead: tokio::sync::Mutex::new(ahead),
                        _root: root,
                    };
                    runtime.spawn(make_ahead(
                        hosts.serving.clone(),
                        hosts.serving_cert.clone(),
                        hosts.member.clone(),
                        hosts.member_cert.clone(),
                        workspaces,
                    ));
                    let _ = ready.send(hosts);
                    // The runtime and the hosts on it stay for the process's life.
                    runtime.block_on(async move {
                        let _kept = (serving, member);
                        std::future::pending::<()>().await;
                    });
                })
                .expect("the fixture hosts' thread starts");
            open.recv().expect("the fixture hosts open")
        })
    }

    /// Make workspaces ahead of the fixtures asking for them, as many as a binary can need.
    async fn make_ahead(
        serving: tilo_workspace_service::workspaces::Workspaces,
        serving_cert: tilo_user_identity::DeviceCert,
        member: tilo_workspace_service::workspaces::Workspaces,
        member_cert: tilo_user_identity::DeviceCert,
        ready: tokio::sync::mpsc::Sender<String>,
    ) {
        use futures::StreamExt as _;
        let mut made = 0;
        while made < AHEAD_AT_MOST {
            let batch = AHEAD.min(AHEAD_AT_MOST - made);
            let mut workspaces = futures::stream::iter(0..batch)
                .map(|_| make_workspace(&serving, &serving_cert, &member, &member_cert))
                .buffer_unordered(16);
            while let Some(workspace) = workspaces.next().await {
                if ready.send(workspace).await.is_err() {
                    return;
                }
            }
            made += batch;
        }
    }

    /// A new workspace of `serving` that `member` joins, and its id.
    async fn make_workspace(
        serving: &tilo_workspace_service::workspaces::Workspaces,
        serving_cert: &tilo_user_identity::DeviceCert,
        member: &tilo_workspace_service::workspaces::Workspaces,
        member_cert: &tilo_user_identity::DeviceCert,
    ) -> String {
        let created = serving
            .create("Durable actual RPC")
            .await
            .expect("the serving device makes the workspace");
        let invitation = invitation_into(serving, serving_cert, &created.workspace, member_cert).await;
        member
            .join_member(&invitation)
            .await
            .expect("this device joins the workspace it serves");
        created.workspace
    }

    /// The invitation `member_cert`'s device redeems into a new `workspace` of the serving
    /// device, as [`fixtures::invitation`] issues one for a host opened here.
    async fn invitation_into(
        serving: &tilo_workspace_service::workspaces::Workspaces,
        serving_cert: &tilo_user_identity::DeviceCert,
        workspace: &str,
        recipient: &tilo_user_identity::DeviceCert,
    ) -> String {
        use ed25519_dalek::Signer as _;
        use tilo_workspace_service::workspaces::PreAdmitRequest;
        static SEEDS: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
        let seed = SEEDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 254 + 1;
        let mut grant = tilo_workspace_service::workspaces::fixtures::signed_pre_admission_as(
            workspace,
            &[seed; 8],
            tilo_server_protocol::workspaces::Role::Editor,
        );
        let owner = SigningKey::from_bytes(&[1; 32]);
        grant.owner_user_public_key = owner.verifying_key().to_bytes();
        grant.signature = owner.sign(&grant.digest().unwrap()).to_bytes();
        let issued = serving
            .pre_admit(
                serving_cert,
                PreAdmitRequest {
                    request_id: [seed; 32],
                    grant,
                    recipient_user_public_key: Some(recipient.user_public_key),
                    inviter_name: None,
                },
            )
            .await
            .expect("the serving device issues an invitation");
        tilo_workspace_service::workspaces::fixtures::invitation_text(&issued.signed_invitation)
    }

    impl Environment {
        /// The person's agent `id`: an agent their certified device runs.
        fn agent(&self, id: &str) -> tilo_actions::MemberId {
            tilo_actions::MemberId::agent(id, person_id_for_root(self.cert.user_public_key))
        }
        /// The person's agent `scribe`.
        fn scribe(&self) -> tilo_actions::MemberId {
            self.agent("scribe")
        }
        /// Let the person's agent `id` take actions of `reads` across the workspace and every
        /// action of `apps`; answers the grant across the workspace.
        fn agent_may(
            &self,
            id: &str,
            reads: crate::test_support::KindSet,
            apps: &[&str],
        ) -> tilo_action_policy::GrantId {
            use crate::test_support::{Grants as _, KindSet, TreePath};
            let scribe = || tilo_action_policy::Grantee::member(self.agent(id));
            let mut membership = self.membership.write();
            let Some(workspace) = membership.workspaces.first_mut() else {
                unreachable!("the fixture's membership holds its workspace");
            };
            let across = workspace.allow(scribe(), &TreePath::root(), reads);
            for app in apps {
                workspace.allow_app(scribe(), app, KindSet::ALL);
            }
            across
        }
        /// The fixture's environment, whose host signs and opened its workspaces when `served`
        /// and signs nothing when not.
        async fn new(served: bool) -> Self {
            use tilo_workspace_service::workspaces::fixtures;
            let home = crate::test_support::ProvisionedHome::new();
            let person = SigningKey::from_bytes(&[MEMBER_SEED; 32]);
            let (key, cert) = fixtures::device_cert(
                &person,
                "Governing device",
                tilo_user_identity::DeviceCapabilities::primary(),
            );
            let workspace_id = if served {
                shared_hosts().workspace().await
            } else {
                // A host that opened no workspaces names no signer, and the service would open
                // this one: such a fixture keeps no service at all.
                uuid::Uuid::new_v4().to_string()
            };
            // The evidence of a call this host admits is signed as its device, as a host that
            // opened its workspaces names it; a fixture whose host opened none names no signer.
            if served {
                tilo_invocation_journal::serve_as(cert.clone(), std::sync::Arc::new(key.clone()));
                tilo_invocation_journal::opened(&workspace_id);
            }
            let start = cert.issued_at_ns + 1_000_000_000;
            let (clock, control) = crate::policy_clock::OwnerPolicyClock::for_test(start);
            let origin = clock.new_origin();
            let mut workspace = crate::test_support::Workspace::new(
                tilo_desktop_model::WorkspaceId::parse(&workspace_id).unwrap(),
                "Durable actual RPC",
            );
            // Someone the workspace grants everything until 50 seconds after the
            // start, and nothing after.
            let actor = person_id_for_root(cert.user_public_key);
            let changes = tilo_action_policy::Grant::new(
                "changes-for-a-while",
                tilo_action_policy::Grantee::person(actor.clone()),
                workspace.policy.node(),
                tilo_action_types::KindSet::ALL,
                tilo_action_policy::Answer::Allow,
                tilo_action_policy::Grantee::person(actor),
            )
            .with_lifetime(tilo_action_types::Lifetime::Until(
                (start / 1_000_000_000 + 50) * 1000,
            ));
            workspace.policy.grant(changes);
            let route = CrdtRoute::record(
                "so.tilo.word-processor",
                workspace.id().to_string(),
                "document-1",
            );
            let mut tree = WorkspaceTree::default();
            tree.workspaces.push(workspace);
            tree.persist_path = Some(home.root().join("workspace.json"));
            let membership = tree.shared();
            let publisher = if served {
                PeerPublisher::with_commits(Arc::new(crate::test_support::ServiceReceipts::of(
                    shared_hosts().member.clone(),
                )))
            } else {
                PeerPublisher::with_commits(Arc::new(super::HealthyOwner))
            };
            let authority = CurrentHost::new(&route, &cert, Some(origin.capture().unwrap()));
            Self {
                home,
                cert,
                key,
                person,
                route,
                membership,
                publisher,
                authority,
                origin,
                control,
                served,
            }
        }
        /// The home the fixture's files live under.
        fn root(&self) -> &std::path::Path {
            self.home.root()
        }
    }
    impl Environment {
        /// Moves the environment to its own person's cluster.
        fn rehome_personal(&mut self) {
            let personal = collab_types::person_workspace(&self.cert.user_public_key).to_string();
            self.rehome(&personal);
        }

        /// Moves the environment's one workspace to `workspace`, its policy
        /// rehomed with it.
        fn rehome(&mut self, workspace: &str) {
            self.route.cluster_id = workspace.to_string();
            let workspace_id = tilo_desktop_model::WorkspaceId::parse(workspace).unwrap();
            let mut membership = self.membership.write();
            let before = membership
                .workspaces
                .first()
                .cloned()
                .expect("the environment has one workspace");
            let mut moved = tilo_desktop_model::Workspace::new(workspace_id, before.name);
            moved.strips = before.strips;
            moved.policy = before.policy;
            moved.policy.rehome(workspace_id.to_string());
            *membership
                .workspaces
                .first_mut()
                .expect("the environment has one workspace") = moved;
        }
    }
    struct Rig {
        /// Held as a session holds it: the broker's own reference to it is weak.
        fanout: Arc<FanoutState>,
        state: Arc<AppBrokerState>,
        directories: Rc<LocalActionDirectoryRegistry>,
        worker: Connection,
        stream: Option<runtime_collab::InvocationStream>,
        originals: crate::collab_app_broker::OriginalLookup,
        bridge_task: tokio::task::JoinHandle<()>,
    }
    impl Rig {
        async fn new(env: &Environment) -> Self {
            let services = if env.served {
                env.membership.services()
            } else {
                env.membership.services_unserved()
            };
            Self::with_services(env, services).await
        }
        async fn with_services(env: &Environment, services: ProcessServices) -> Self {
            Self::configured(env, services, None).await
        }
        /// A rig whose broker is given its own journal
        /// (`durable_owner_required`), as a session keeping its state gives
        /// its broker one.
        async fn with_own_journal(
            env: &Environment,
            services: ProcessServices,
            config: &crate::NativePeerBrokerConfig,
        ) -> Self {
            Self::configured(env, services, Some(config)).await
        }
        async fn configured(
            env: &Environment,
            services: ProcessServices,
            config: Option<&crate::NativePeerBrokerConfig>,
        ) -> Self {
            let fanout = Arc::new(FanoutState::new());
            // A host that opened no workspace hands its tree as it is: the authority that
            // serves a fixture's workspaces is what opens them.
            let membership = if env.served {
                Some(env.membership.authority())
            } else {
                Some(Arc::new(env.membership.clone()) as crate::services::WorkspaceAuthorityHandle)
            };
            let (state, bridge_rx) = AppBrokerState::new_configured(
                &fanout,
                Arc::new(Mutex::new(BrokerChannels::default())),
                env.publisher.clone(),
                membership,
                None,
                config,
                services,
            );
            if config.is_none() {
                assert!(
                    state
                        .certificate_authority
                        .set(env.authority.clone())
                        .is_ok()
                );
            }
            fanout.attach_app_broker(Arc::clone(&state));
            assert!(fanout.app_broker().is_some(), "the fanout holds its broker");
            state
                .invocation_host()
                .expect("actual broker journal available after normal stop/open");
            let directories = Rc::new(LocalActionDirectoryRegistry::new(bridge_rx));
            let (worker, originals) =
                join_worker(&state, &directories, &env.route, &env.cert, 903).await;
            let handle = &worker.handle;
            publish_directory(handle).await;
            let stream = handle.subscribe_stable_invocations().await.unwrap();
            // Mirror the production accept loop: later continuations can queue
            // another eager admission after the caller's first explicit drain.
            let bridge_state = Arc::downgrade(&state);
            let bridge_directories = directories.clone();
            let turn = state.action_directory_requests.turn.clone();
            let bridge_task = tokio::task::spawn_local(async move {
                loop {
                    turn.notified().await;
                    let Some(state) = bridge_state.upgrade() else {
                        break;
                    };
                    state.take_turn(&bridge_directories);
                }
            });
            Self {
                fanout,
                state,
                directories,
                worker,
                stream: Some(stream),
                originals,
                bridge_task,
            }
        }
        /// A connection for `app_id`, which publishes the actions it reaches
        /// through its own api: the application a person launched.
        async fn app_caller(
            &self,
            env: &Environment,
            peer: u64,
            app_id: &str,
            agent: Option<&str>,
        ) -> Connection {
            let (rpc, server, client) = certified_rpc(
                &self.state,
                &self.directories,
                peer,
                env.cert.clone(),
                agent,
            );
            let route = CrdtRoute::app(app_id, env.route.cluster_id.clone());
            let handle = opened(&rpc, &route.channel_key()).await.unwrap();
            Connection {
                handle,
                server,
                client,
            }
        }
        async fn caller(&self, env: &Environment, peer: u64, agent: Option<&str>) -> Connection {
            let (rpc, server, client) = certified_rpc(
                &self.state,
                &self.directories,
                peer,
                env.cert.clone(),
                agent,
            );
            let route = CrdtRoute::cluster(env.route.cluster_id.clone());
            let handle = opened(&rpc, &route.channel_key()).await.unwrap();
            Connection {
                handle,
                server,
                client,
            }
        }
        async fn stop(mut self) {
            self.bridge_task.abort();
            let _ = (&mut self.bridge_task).await;
            self.worker.server.abort();
            self.worker.client.abort();
            let _ = (&mut self.worker.server).await;
            let _ = (&mut self.worker.client).await;
            self.state.stop();
            assert!(
                self.fanout.app_broker().is_none(),
                "a stopped broker answers no ask"
            );
        }
        /// Stop this broker and open the host's journal again in a new one.
        async fn restarted(self, env: &Environment) -> Self {
            let gone = self.state.gone();
            self.stop().await;
            super::broker_gone(gone).await;
            Self::new(env).await
        }
        async fn delivered_effect(&self, env: &Environment, id: tilo_actions::InvocationId) -> u64 {
            let delivered = self.stream.as_ref().unwrap().read().await.unwrap();
            assert_eq!(delivered.invocation_uuid, *id.0.as_bytes());
            let request = crate::collab_app_broker::InvocationRequest {
                wire_id: delivered.id,
                invocation: id,
                address: tilo_actions::ActionAddress {
                    resource: delivered.resource,
                    action: delivered.action,
                },
                argument: delivered.argument,
                actor: delivered.actor,
                presence: None,
            };
            let original_call = (self.originals)(&request).unwrap();
            original_call.check_lifecycle().unwrap();
            let path = env.root().join("effect-count");
            let prior = std::fs::read_to_string(&path).map_or(0, |n| n.parse::<usize>().unwrap());
            std::fs::write(path, (prior + 1).to_string()).unwrap();
            delivered.id
        }
    }
    async fn publish_directory(
        handle: &runtime_collab::RecordHandle,
    ) -> Rc<RefCell<TestActionDirectory>> {
        let state = directory_state("original-r1");
        handle
            .publish_action_directory(crate::collab_app_broker::wire_answerer(Rc::new(
                DurableDirectory {
                    state: state.clone(),
                },
            )))
            .await
            .unwrap();
        state
    }
    /// The rig's application's (peer 903) action, as invocation `id`.
    fn durable_request(id: tilo_actions::InvocationId) -> tilo_actions::remote::InvokeRequest {
        tilo_actions::remote::InvokeRequest {
            asks: false,
            invocation: id,
            target: tilo_actions::remote::RemoteActionTarget {
                provider: "903".into(),
                address: tilo_actions::ActionAddress::new("workspace:atlas", "open"),
            },
            argument: tilo_actions::remote::InvokeArgument::None,
            context: None,
            confirmation: None,
            revision: Some("original-r1".into()),
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        }
    }
    /// Ask the rig's application (peer 903) for its action as `handle`'s
    /// caller, the way a person's or agent's press reaches it.
    async fn invoke(
        handle: &runtime_collab::RecordHandle,
        id: tilo_actions::InvocationId,
    ) -> Result<tilo_actions::remote::InvocationReceipt, String> {
        invoke_with(handle, durable_request(id)).await
    }
    /// Send `request` as `handle`'s caller: the receipt, or why it was refused.
    async fn invoke_with(
        handle: &runtime_collab::RecordHandle,
        request: tilo_actions::remote::InvokeRequest,
    ) -> Result<tilo_actions::remote::InvocationReceipt, String> {
        use tilo_actions::remote::{ReceiptStatus, RemoteActionFrame, RemoteActionMessage};
        let frame = RemoteActionFrame::new(RemoteActionMessage::Invoke(request))
            .encode()
            .map_err(|error| error.to_string())?;
        let answer = handle
            .remote_action(&frame)
            .await
            .map_err(|error| error.to_string())?;
        match RemoteActionFrame::decode(&answer)
            .map_err(|error| error.to_string())?
            .message
        {
            RemoteActionMessage::Receipt(receipt) => match &receipt.status {
                ReceiptStatus::Rejected { error } => Err(format!("{error:?}")),
                _ => Ok(receipt),
            },
            other => Err(format!("unexpected answer {other:?}")),
        }
    }
    fn id(value: u128) -> tilo_actions::InvocationId {
        tilo_actions::InvocationId(uuid::Uuid::from_u128(value))
    }
    /// Nothing reached the rig's application: a round trip on its
    /// connection carries anything the broker handed it ahead of the answer.
    async fn no_delivery(rig: &Rig) {
        let _ = rig.worker.handle.invocation_cancellation(u64::MAX).await;
        if let Some(stream) = rig.stream.as_ref() {
            assert!(
                futures::FutureExt::now_or_never(stream.read()).is_none(),
                "the application was handed an invocation"
            );
        }
    }

    include!("display_control_tests.rs");
    include!("admitted_local_provider_tests.rs");
    include!("certified_lifecycle_tests.rs");
    include!("dispatcher_receipt_tests.rs");
    include!("durable_local_wire_tests.rs");
    include!("local_document_action_rpc_tests.rs");
    include!("packaged_app_worker_tests.rs");
    include!("kept_agent_route_tests.rs");
    include!("app_open_api_tests.rs");
    include!("app_child_request_tests.rs");
    include!("app_call_by_address_tests.rs");
}
