//! The broker's test fixtures: managers wired to a fake broker in each state
//! a route can be in, for the tests here and in crates that test against the
//! `test-support` feature.

use std::sync::Arc;

use super::tests::{self, FakeBroker};
use super::{
    CollabRequest, CollaborationManager, JoiningProbe, RouteSpec, SdkConnectSource,
    SdkIdentitySource, SdkJoinIdentity, Uuid, harness_document_signer,
};

impl CollaborationManager {
    /// A socket-backed ordering fixture on an acknowledged named route whose broker admits
    /// the connection's own invocations against the surface it published;
    /// the probe lists each invocation as it arrived and whether it was
    /// offered then. It refuses every committed read of the `refused`
    /// routes, so they never open.
    #[allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "a fixture for the toolkit's tests"
    )]
    pub fn native_initial_named_invocation_fixture_for_test(
        route: RouteSpec,
        history: Vec<u8>,
        refused: &[RouteSpec],
    ) -> (
        Self,
        Box<dyn Fn() -> Vec<(tilo_actions::ActionAddress, bool)>>,
    ) {
        let (mut manager, invocations) = tests::native_initial_invocation_fixture(
            &route.app_id,
            route.cluster_id,
            history,
            refused.iter().map(RouteSpec::channel_id).collect(),
        );
        assert!(manager.send(CollabRequest::Hello {
            app_id: route.app_id,
            cluster_id: route.cluster_id,
            record: route.document,
            resource_type: None,
            handle: None,
        }));
        manager
            .await_primary_route()
            .expect("actual named route acknowledgement");
        (manager, invocations)
    }

    /// A connection whose host hands it `heard`, each a member's word in the workspace's live
    /// presence, as the session's broker hands an app what others said.
    pub fn heard_fixture_for_test(
        app: &str,
        heard: Vec<(collab_types::MemberId, collab_types::presence::Presence)>,
    ) -> Self {
        let presence_backlog = heard
            .into_iter()
            .map(|(member, frame)| tests::SeedPresence { member, frame })
            .collect();
        let broker = FakeBroker {
            presence_backlog,
            ..FakeBroker::default()
        };
        let (fd, _captures, _thread) = tests::stand_up_fake_broker(broker);
        Self::from_sdk_fd_for_test(fd, app, Uuid::new_v4())
    }

    /// A native app's manager joining `route` in the background as
    /// [`Self::join_native`] does, over a fake broker that holds the join
    /// until the probe answers or refuses it, as a loaded broker does. The
    /// route's committed history is `history`, of the record kind `kind`;
    /// the workspace stands as `workspace` until the probe says otherwise. Make it in
    /// the app's wake scope, as a launch does.
    #[allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "a fixture for the toolkit's tests"
    )]
    pub fn native_joining_fixture_for_test(
        route: RouteSpec,
        kind: &str,
        history: Vec<u8>,
        workspace: runtime_collab::WorkspaceStatus,
    ) -> (Self, JoiningProbe) {
        let (answer, hold) = tokio::sync::oneshot::channel();
        let (workspace_status, status) = tokio::sync::watch::channel(Ok(workspace));
        let broker = tests::FakeBroker {
            record: tests::history_changes(&history),
            captures: Arc::new(std::sync::Mutex::new(tests::Captures {
                join_holds: std::collections::VecDeque::from([hold]),
                workspace_status: Some(status),
                // The session's answer to the app's private requests, as the
                // owner gives it: sealing stores, release answers with
                // the secret, anything else is not the session's.
                service_sessions: Some(Arc::new(|command| match command {
                    runtime_collab::BrowserServiceSessionCommand::StoreAccountSecret {
                        account,
                        ..
                    } => Ok(
                        runtime_collab::BrowserServiceSessionReply::AccountSecretStored {
                            account: account.clone(),
                            item: "vault.item:0123456789abcdef0123456789abcdef".into(),
                        },
                    ),
                    runtime_collab::BrowserServiceSessionCommand::ReleaseAccountSecret { item } => {
                        Ok(runtime_collab::BrowserServiceSessionReply::AccountSecret {
                            item: item.clone(),
                            secret: zeroize::Zeroizing::new("released-secret".into()),
                        })
                    }
                    _ => Err("the session serves no such request".into()),
                })),
                ..tests::Captures::default()
            })),
            ..FakeBroker::default()
        };
        let (fd, captures, _thread) = tests::stand_up_fake_broker(broker);
        let manager = Self::connect_in_background(
            SdkConnectSource::Fd(fd),
            SdkIdentitySource::Ready(Some(SdkJoinIdentity {
                member_kind: "person",
                signer: harness_document_signer(),
            })),
            route,
            Some(kind.to_owned()),
            None,
        );
        let probe = JoiningProbe {
            answer: std::sync::Mutex::new(Some(answer)),
            workspace: workspace_status,
            sent: Box::new(move || captures.lock().unwrap().record_writes.len()),
        };
        (manager, probe)
    }
}
