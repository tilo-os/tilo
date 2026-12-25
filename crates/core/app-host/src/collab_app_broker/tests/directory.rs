#![allow(
    clippy::similar_names,
    reason = "sk/pk and owner/editor pairings are the conventional, intentional names for a keypair and a two-role fixture"
)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::unreachable,
    clippy::panic_in_result_fn,
    clippy::arithmetic_side_effects,
    clippy::missing_errors_doc,
    clippy::missing_panics_doc,
    clippy::wildcard_imports,
    clippy::used_underscore_binding,
    clippy::needless_pass_by_value,
    clippy::too_many_lines,
    clippy::items_after_statements,
    clippy::significant_drop_tightening,
    clippy::future_not_send,
    clippy::large_futures,
    clippy::await_holding_lock,
    clippy::await_holding_refcell_ref,
    reason = "test scenarios and fixtures: a failed unwrap is the assertion, and each scenario keeps its setup, guards and awaits in one readable body"
)]

use super::*;
use tilo_actions::remote::Caller;

/// The fixture's owner asking as themselves, and the actor the broker reads them as.
fn fixture_caller(fixture: &LocalDirectoryFixture) -> (Caller, BrokerActor) {
    let caller = Caller::local_person("fixture-owner")
        .in_workspace(fixture.cluster_id.clone())
        .in_new_execution();
    let actor = fixture.state.caller_actor(&caller);
    (caller, actor)
}

/// One page of `fixture`'s directory as `cursor` names it, asked by `actor`.
async fn directory_page(
    fixture: &LocalDirectoryFixture,
    actor: &BrokerActor,
    cursor: &[u8],
) -> Result<runtime_collab::ActionDirectoryPage, String> {
    fixture
        .state
        .query_action_directory_for_actor(
            &fixture.directories,
            actor,
            &fixture.cluster_id,
            &page_query(fixture.peer_id, cursor),
        )
        .await
}

tilo_test_env::scenario! {
    fn the_local_directory_bounds_its_wire_and_cleans_up_after_a_connection;

    phase connection_exit_cleanup_is_idempotent_and_preserves_survivors_and_replacements;
    {
        let fixture = local_directory_fixture();
        let survivor = fixture.peer_id + 1;
        let replacement = survivor + 1;
        let survivor_root = ActionDirectoryRoot {
            peer_id: survivor,
            app_id: fixture.route.app_id.clone(),
            cluster_id: fixture.cluster_id.clone(),
            document_id: "survivor".into(),
        };
        fixture
            .state
            .action_directory_roots
            .lock()
            .expect("directory roots")
            .insert(survivor, survivor_root);
        fixture.directories.directories.borrow_mut().insert(
            survivor,
            RegisteredActionDirectory {
                registration: Rc::new(uuid::Uuid::new_v4()),
                pagination: directory_pagination::DirectoryPagination::default(),
                publishing_person: Some("fixture-owner".into()),
                app_id: fixture.route.app_id.clone(),
                route: fixture.route.clone(),
                directory: Rc::clone(&fixture.directory),
            },
        );
        for peer_id in [fixture.peer_id, survivor] {
            fixture
                .state
                .publishers.surfaces
                .lock()
                .expect("published surfaces")
                .insert(
                    peer_id,
                    PublishedSurface {
                        peer_id,
                        app_id: fixture.route.app_id.clone(),
                        route: fixture.route.clone(),
                        actions: Vec::new(),
                        live: true,
                    },
                );
        }

        drop(ConnectionExit {
            state: Arc::clone(&fixture.state),
            directories: Rc::clone(&fixture.directories),
            peer_id: fixture.peer_id,
        });
        drop(ConnectionLease {
            local_media: None,
            state: Arc::clone(&fixture.state),
            directories: Rc::clone(&fixture.directories),
            peer_id: fixture.peer_id,
        });

        assert!(
            !fixture
                .state
                .publishers.surfaces
                .lock()
                .expect("published surfaces")
                .contains_key(&fixture.peer_id)
        );
        assert!(
            !fixture
                .directories
                .directories
                .borrow()
                .contains_key(&fixture.peer_id)
        );
        assert!(
            fixture
                .state
                .publishers.surfaces
                .lock()
                .expect("published surfaces")
                .contains_key(&survivor)
        );
        assert!(
            fixture
                .directories
                .directories
                .borrow()
                .contains_key(&survivor)
        );

        fixture
            .state
            .action_directory_roots
            .lock()
            .expect("directory roots")
            .insert(
                replacement,
                ActionDirectoryRoot {
                    peer_id: replacement,
                    app_id: fixture.route.app_id.clone(),
                    cluster_id: fixture.cluster_id.clone(),
                    document_id: "replacement".into(),
                },
            );
        fixture.state.refresh_action_directory_root_snapshot();
        let peer_ids = fixture
            .state
            .action_directory_roots()
            .into_iter()
            .map(|root| root.peer_id)
            .collect::<std::collections::HashSet<_>>();
        assert!(!peer_ids.contains(&fixture.peer_id));
        assert!(peer_ids.contains(&survivor));
        assert!(peer_ids.contains(&replacement));
    }

    phase directory_queue_refuses_oversized_query_text_and_cursor_before_contacting_the_app;
    {
        let fixture = local_directory_fixture();
        let queue = fixture.state.action_directory_request_queue();
        let mut oversized_text = runtime_collab::ActionDirectoryQuery {
            peer_id: fixture.peer_id,
            revision: String::new(),
            cursor: Vec::new(),
            needle: "x".repeat(DIRECTORY_MAX_QUERY_NEEDLE_BYTES.saturating_add(1)),
            parent_resource: String::new(),
            max_results: 1,
            max_bytes: 1,
            max_work: 1,
            max_depth: 1,
            resource_name: String::new(),
        };
        assert!(matches!(
            queue.try_query_pending(
                BrokerActor::person("actor-a"),
                &fixture.cluster_id,
                oversized_text.clone()
            ),
            Err(ActionDirectoryBridgeError::InvalidRequest)
        ));
        oversized_text.needle.clear();
        oversized_text.cursor = vec![0; DIRECTORY_MAX_CURSOR_BYTES.saturating_add(1)];
        assert!(matches!(
            queue.try_query_pending(
                BrokerActor::person("actor-a"),
                &fixture.cluster_id,
                oversized_text
            ),
            Err(ActionDirectoryBridgeError::InvalidRequest)
        ));
        assert!(matches!(
            queue.try_resolve_pending(
                BrokerActor::person("actor-a"),
                "x".repeat(DIRECTORY_MAX_IDENTIFIER_BYTES.saturating_add(1)),
                fixture.peer_id,
                "directory-r1",
                "workspace:atlas",
                "open",
            ),
            Err(ActionDirectoryBridgeError::InvalidRequest)
        ));
        assert_eq!(
            fixture.directory_state.borrow().query_count,
            0,
            "invalid local requests are rejected before a directory capability is contacted"
        );
    }

    phase published_semantic_identity_retains_exact_directory_address_and_refuses_bad_wire;
    {
        let fixture = local_directory_fixture();
        let mut row = fixture.directory_state.borrow().row();
        let identity = tilo_actions::ResourceSemanticIdentity {
            kind: "workspace".into(),
            key: "source-workspace:atlas".into(),
        };
        row.descriptor.as_mut().unwrap().semantic_identity = Some(identity);
        let action = published_directory_action(&row).unwrap();
        assert_eq!(action.address.resource, row.resource);
        assert_eq!(action.address.action, row.action.as_deref().unwrap());
        assert_eq!(
            action.semantic_identity,
            tilo_actions::ResourceSemanticIdentity::new("workspace", "source-workspace:atlas")
        );

        let decode = |kind: &str, key: &str| {
            let mut descriptor = row.descriptor.clone().unwrap();
            descriptor.resource_kind = "chat.agent".into();
            descriptor.semantic_identity = Some(tilo_actions::ResourceSemanticIdentity {
                kind: kind.into(),
                key: key.into(),
            });
            descriptor.check()
        };
        assert_eq!(decode("chat.agent", "chat.person:scribe"), Ok(()));
        assert!(decode("chat.person", "chat.person:scribe").is_err());
        assert!(decode("chat.agent", "key\nsecret").is_err());
        assert!(decode("chat.agent", &"x".repeat(4097)).is_err());
        row.descriptor
            .as_mut()
            .unwrap()
            .semantic_identity
            .as_mut()
            .unwrap()
            .kind = "person".into();
        assert!(published_directory_action(&row).is_err());
    }

    phase directory_wire_rows_refuse_control_framing_in_identifiers_before_policy_or_invocation;
    {
        let fixture = local_directory_fixture();
        let mut row = fixture.directory_state.borrow().row();
        row.resource = "workspace:atlas\u{1f}admin".into();
        assert!(
            permits_directory_row(
                &fixture.state,
                &fixture.cluster_id,
                &BrokerActor::person("actor-a"),
                &fixture.route.app_id,
                None,
                &row,
            )
            .is_err(),
            "a resource cannot inject the shell result-id separator"
        );
        let mut row = fixture.directory_state.borrow().row();
        row.action = Some("open\nadmin".into());
        assert!(
            permits_directory_row(
                &fixture.state,
                &fixture.cluster_id,
                &BrokerActor::person("actor-a"),
                &fixture.route.app_id,
                None,
                &row,
            )
            .is_err(),
            "control characters cannot turn one wire action into several shell fields"
        );
    }

    phase retained_directory_root_pages_reach_exact_bound_and_tail_without_query_sorting;
    {
        let fixture = local_directory_fixture();
        {
            let mut roots = fixture
                .state
                .action_directory_roots
                .lock()
                .expect("directory roots");
            for peer_id in 1..=129_u64 {
                roots.insert(
                    peer_id,
                    ActionDirectoryRoot {
                        peer_id,
                        app_id: "so.tilo.test".into(),
                        cluster_id: fixture.cluster_id.clone(),
                        document_id: format!("root-{peer_id}"),
                    },
                );
            }
            drop(roots);
        }
        fixture.state.refresh_action_directory_root_snapshot();
        let first = fixture.state.action_directory_root_page(None, 128);
        assert_eq!(first.roots.len(), 128);
        assert_eq!(first.next_after_peer, Some(128));
        let second = fixture
            .state
            .action_directory_root_page(first.next_after_peer, 128);
        assert_eq!(second.roots.len(), 1);
        assert_eq!(second.roots[0].peer_id, 129);
        assert_eq!(second.next_after_peer, None);
        let repeat = fixture.state.action_directory_root_page(None, 1);
        assert_eq!(repeat.roots[0].peer_id, 1);
        assert_eq!(repeat.generation, second.generation);
        fixture.state.remove_connection(129);
        let after_disconnect = fixture.state.action_directory_root_page(Some(128), 1);
        assert!(after_disconnect.roots.is_empty());
        assert!(after_disconnect.generation > second.generation);
    }

    // A listing's revision names what the catalogue lists: a rebuild of the same directory
    // roots, as every connection that ends and comes back makes, moves it only when they differ.
    phase a_rebuild_of_the_same_directory_roots_moves_no_revision;
    {
        let fixture = local_directory_fixture();
        fixture.state.refresh_action_directory_root_snapshot();
        let first = fixture.state.action_directory_root_page(None, 128);
        assert!(!first.roots.is_empty(), "a directory root is published");
        fixture.state.refresh_action_directory_root_snapshot();
        fixture.state.refresh_action_directory_root_snapshot();
        let again = fixture.state.action_directory_root_page(None, 128);
        assert_eq!(again.roots, first.roots);
        assert_eq!(
            again.generation, first.generation,
            "the same roots moved the revision of what the catalogue lists"
        );
    }
}

/// A surface offset issued before the app published its directory must
/// restart the listing without ever being sent to the app as a continuation.
#[tokio::test(flavor = "current_thread")]
async fn an_app_publishing_its_directory_restarts_a_surface_listing() {
    use tilo_actions::remote::{CataloguePage, CatalogueQuery};
    tokio::task::LocalSet::new()
        .run_until(async {
            let fixture = local_directory_fixture();
            let (caller, _) = fixture_caller(&fixture);
            let query = CatalogueQuery {
                provider: Some(fixture.peer_id.to_string()),
                max_results: 1,
                ..CatalogueQuery::default()
            };
            let list = |q| fixture.state.action_query(&caller, q);
            let live = fixture.drive(list(&query)).await.unwrap();
            let root = fixture
                .state
                .action_directory_roots
                .lock()
                .unwrap()
                .remove(&fixture.peer_id)
                .unwrap();
            fixture.state.refresh_action_directory_root_snapshot();
            let surface = fixture.drive(list(&query)).await.unwrap();
            let first =
                CataloguePage::from_rows(surface.revision, vec![live.rows[0].clone(); 2], &query);
            assert!(!first.next_cursor.is_empty());
            fixture
                .state
                .action_directory_roots
                .lock()
                .unwrap()
                .insert(fixture.peer_id, root);
            fixture.state.refresh_action_directory_root_snapshot();
            let next = CatalogueQuery {
                cursor: first.next_cursor,
                revision: Some(first.revision),
                ..query.clone()
            };
            let answer = fixture.drive(list(&next)).await.unwrap();
            assert!(answer.stale_cursor && answer.rows.is_empty());
            let fresh = fixture.drive(list(&query)).await.unwrap();
            assert_eq!(fresh.rows, live.rows);
        })
        .await;
}

/// The visibility contract is the permission that discloses a container
/// row. One the broker cannot decode refuses the page: the row is never
/// listed without its check, and nothing on that page is listed past it.
#[tokio::test(flavor = "current_thread")]
async fn a_row_whose_visibility_cannot_be_decoded_is_not_listed() {
    use tilo_actions::remote::CatalogueQuery;
    tokio::task::LocalSet::new()
        .run_until(async {
            let fixture = local_directory_fixture();
            let (caller, _) = fixture_caller(&fixture);
            let query = CatalogueQuery {
                provider: Some(fixture.peer_id.to_string()),
                max_results: 8,
                ..CatalogueQuery::default()
            };
            let list = || async {
                fixture
                    .drive(fixture.state.action_query(&caller, &query))
                    .await
            };
            let listed = list().await.expect("a well-formed directory lists");
            assert_eq!(
                listed.rows.len(),
                1,
                "the fixture row is visible to its owner"
            );

            let row = fixture.directory_state.borrow().row();
            fixture
                .directories
                .directories
                .borrow_mut()
                .get_mut(&fixture.peer_id)
                .expect("fixture directory")
                .directory = Rc::new(UndecodableVisibilityDirectory { row });
            let refused = list().await;
            assert!(refused.is_err(), "{refused:?}");
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_call_made_while_the_directory_is_republished_is_answered_from_the_next_one() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let fixture = local_directory_fixture();
            let (_, actor) = fixture_caller(&fixture);
            // The app answers two asks as it does while it publishes a change, then its new
            // directory answers.
            fixture.directory_state.borrow_mut().publishing = 2;
            let listed = tilo_test_env::within(
                "the listing made while the app republishes",
                directory_page(&fixture, &actor, &[]),
            )
            .await
            .expect("the listing is answered from the app's next directory");
            assert_eq!(listed.rows.len(), 1);
            assert_eq!(
                fixture.query_count(),
                3,
                "two answers from the app publishing, then the directory"
            );

            fixture.directory_state.borrow_mut().publishing = 1;
            let resolved = tilo_test_env::within(
                "the resolution made while the app republishes",
                fixture.state.resolve_action_directory_for_actor(
                    &fixture.directories,
                    &actor,
                    &fixture.cluster_id,
                    fixture.peer_id,
                    ("directory-r1", "workspace:atlas", "open"),
                    false,
                ),
            )
            .await
            .expect("the resolution is answered from the app's next directory");
            assert!(matches!(
                resolved,
                runtime_collab::ActionDirectoryResolution::Found { .. }
            ));
            assert_eq!(fixture.resolve_count(), 2);
        })
        .await;
}

/// A provider that kept its action-directory queue from before a broker
/// replacement asks the broker that replaced it, and is answered: the queue
/// resolves the session's live broker when the ask is made.
#[tokio::test(flavor = "current_thread")]
async fn a_queue_kept_from_before_the_host_replaced_its_owner_asks_the_live_one() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let fanout = std::sync::Arc::new(crate::collab_broker::FanoutState::new());
            let first = local_directory_fixture_on(std::sync::Arc::clone(&fanout));
            let queue = first.state.action_directory_request_queue();
            // The broker this queue was made under stops; the next live one
            // takes its place on the same session's fanout.
            first.state.stop();
            let live = local_directory_fixture_on(std::sync::Arc::clone(&fanout));
            let (_, actor) = fixture_caller(&live);
            let asked = live.drive(
                queue
                    .try_query_pending(actor, &live.cluster_id, page_query(live.peer_id, &[]))
                    .expect("the live broker takes the kept queue's ask"),
            );
            let answered = asked.await.expect("the live broker answers");
            let ActionDirectoryBridgeResponse::Page(page) = answered else {
                panic!("the live broker answers the ask with a page");
            };
            assert_eq!(
                page.rows.len(),
                1,
                "the broker that replaced the queue's own answers it"
            );
        })
        .await;
}

/// A continuation this host issued for a page read before a change is
/// refused as stale, in words the caller acts on; bytes it never issued are
/// refused as malformed. Neither is read as the level's first page.
#[tokio::test(flavor = "current_thread")]
async fn a_continuation_read_before_a_change_is_refused_and_one_never_issued_is_malformed() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let fixture = local_directory_fixture();
            let (_, actor) = fixture_caller(&fixture);
            let malformed =
                directory_page(&fixture, &actor, b"a page this host never issued").await;
            assert_eq!(
                malformed.err().as_deref(),
                Some("the directory cursor is malformed"),
                "bytes no continuation of ours carries are malformed"
            );
            // One this host issued, for a page read at a revision the app has
            // since left: the app's source cursor belongs to that revision.
            let stale = directory_page(
                &fixture,
                &actor,
                b"continuation-v1:an entry this host has dropped",
            )
            .await;
            assert_eq!(
                stale.err().as_deref(),
                Some(super::super::directory_pagination::STALE_CONTINUATION),
                "a page read before a change is refused as stale, read from the start"
            );
        })
        .await;
}

fn directory_request(fixture: &LocalDirectoryFixture) -> tilo_actions::remote::InvokeRequest {
    use tilo_actions::remote::{InvokeArgument, InvokeRequest, RemoteActionTarget};
    InvokeRequest {
        asks: false,
        invocation: tilo_actions::InvocationId::new(),
        target: RemoteActionTarget {
            provider: fixture.peer_id.to_string(),
            address: tilo_actions::ActionAddress::new("workspace:atlas", "open"),
        },
        argument: InvokeArgument::None,
        context: None,
        confirmation: None,
        revision: Some("directory-r1".into()),
        on_behalf_of: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    }
}

#[tokio::test(flavor = "current_thread")]
async fn directory_fixture_preserves_scoped_uuid_through_actual_completion() {
    use tilo_actions::remote::InvokeRequest;
    tokio::task::LocalSet::new()
        .run_until(async {
            let mut fixture = local_directory_fixture();
            let (caller, _) = fixture_caller(&fixture);
            let request = directory_request(&fixture);
            let exact =
                tilo_actions::remote::CatalogueQuery::resolve(&request.target, "directory-r1");
            let found = fixture
                .drive(fixture.state.action_query(&caller, &exact))
                .await
                .unwrap();
            assert_eq!(found.revision, "directory-r1");
            assert_eq!(found.rows.len(), 1);
            assert_eq!(
                found.rows[0].action.as_ref().unwrap().address,
                request.target.address
            );
            let pending = fixture.state.action_invoke(&caller, None, None, &request);
            let admitted = fixture.drive(pending).await;
            admitted.expect("full-envelope consumer supports scoped invocation UUIDs");
            let (job, delivered) = fixture.take_invocation_identity().expect("actual delivery");
            assert_eq!(delivered, request.invocation);
            assert_ne!(delivered.0, uuid::Uuid::from_u128(u128::from(job)));
            fixture
                .complete_invocation(
                    job,
                    &tilo_actions::InvocationUpdate::Succeeded {
                        invocation: delivered,
                        output: tilo_actions::ActionOutput::default(),
                    },
                )
                .await
                .expect("actual peer-bound completion accepts the delivered UUID");
            // After completion the old request cannot reach a new recipient.
            fixture.directory_state.borrow_mut().revision = "directory-r2".into();
            let stale = fixture
                .drive(fixture.state.action_query(&caller, &exact))
                .await
                .unwrap();
            assert!(stale.stale_cursor && stale.rows.is_empty());
            let replacement = InvokeRequest {
                invocation: tilo_actions::InvocationId::new(),
                ..request
            };
            let pending = fixture
                .state
                .action_invoke(&caller, None, None, &replacement);
            assert!(matches!(
                fixture.drive(pending).await,
                Err(tilo_actions::remote::ActionCallError::UnknownAction)
            ));
            assert!(fixture.take_invocation_identity().is_none());
            assert!(fixture.take_invocation_identity().is_none());
        })
        .await;
}

/// What the caller sees once the app has reported success over its own invocation channel.
async fn answered(
    fixture: &mut LocalDirectoryFixture,
    channel: &runtime_collab::RecordHandle,
    value: serde_json::Value,
) -> Result<(), tilo_actions::ActionFailure> {
    use tilo_actions::{ActionOutput, InvocationUpdate};
    fixture.directory_state.borrow_mut().result = tilo_actions::ResultSpec::Json {
        schema: serde_json::json!({"type": "object"}),
    };
    let (caller, _) = fixture_caller(fixture);
    let request = directory_request(fixture);
    let pending = fixture.state.action_invoke(&caller, None, None, &request);
    fixture.drive(pending).await.unwrap();
    let (job, invocation) = fixture.take_invocation_identity().unwrap();
    assert_eq!(invocation, request.invocation);
    let update = InvocationUpdate::Succeeded {
        invocation,
        output: ActionOutput {
            value: Some(value),
            resources: vec![],
        },
    };
    channel
        .update_invocation(job, &serde_json::to_string(&update).unwrap())
        .await
        .unwrap();
    let result = fixture.state.invocation_status(job).unwrap();
    assert_eq!(result.invocation(), request.invocation);
    if let InvocationUpdate::Failed { error, .. } = result {
        assert_eq!(error.code, "action_failed");
        assert!(!error.retryable);
        return Err(error);
    }
    assert_eq!(result, update);
    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn a_file_answer_needs_every_file_in_the_callers_workspace() {
    use serde_json::json;
    use tilo_workspace_service::content::{
        ContentScope, ContentShelf, fixtures::Shelf, shelf_puts_from,
    };

    tokio::task::LocalSet::new()
        .run_until(async {
            let membership = directory_workspace_membership();
            let workspace = Arc::new(Shelf::default());
            let apps = Arc::new(Shelf::default());
            let source = Arc::clone(&apps);
            let refused = tilo_content::hash_bytes(b"refused");
            let denied = refused.clone();
            let services = ProcessServices {
                content_store: Some(shelf_puts_from(workspace.clone(), move |scope, hash| {
                    if hash == denied {
                        return Err("read refused".into());
                    }
                    Ok(source.read(scope, hash))
                })),
                ..membership.services()
            };
            let mut fixture = local_directory_fixture_with_authority(
                membership.authority(),
                services,
                None,
                None,
            );
            // Closing the peer's channel retires its directory and any work still on it.
            let channel = fixture.invocation_channel();
            let app = ContentScope::of(&fixture.route);
            let put = ContentScope {
                workspace: fixture.cluster_id.clone(),
                app: crate::services::CONTENT_PUT_SCOPE.into(),
            };
            let bytes = b"# Picnic\n\nPack lunch";
            let hash = tilo_content::hash_bytes(bytes);
            let file = json!({"content": format!("tilo.content:{hash}"), "name": "Picnic.md"});
            apps.keep(&app, &hash, bytes).unwrap();
            assert!(!workspace.has(&put, &hash));
            answered(&mut fixture, &channel, file.clone())
                .await
                .unwrap();
            assert_eq!(workspace.read(&put, &hash).unwrap(), bytes);

            let other = b"Only in another scope";
            let missing = tilo_content::hash_bytes(other);
            for scope in [
                ContentScope {
                    app: "so.tilo.other".into(),
                    ..app.clone()
                },
                ContentScope {
                    workspace: "elsewhere".into(),
                    ..app
                },
            ] {
                apps.keep(&scope, &missing, other).unwrap();
            }
            let files = json!({"files": [file, {"content": format!("tilo.content:{missing}")}]});
            let error = answered(&mut fixture, &channel, files).await.unwrap_err();
            assert!(
                error
                    .message
                    .ends_with("neither the app nor the workspace holds the file")
            );
            assert!(!workspace.has(&put, &missing));

            let refused_file = json!({"content": format!("tilo.content:{refused}")});
            let error = answered(&mut fixture, &channel, refused_file.clone())
                .await
                .unwrap_err();
            assert!(error.message.ends_with("read refused"));
            assert!(!workspace.has(&put, &refused));

            // If the workspace already holds it, the app need not supply it again.
            workspace.keep(&put, &refused, b"refused").unwrap();
            answered(&mut fixture, &channel, refused_file)
                .await
                .unwrap();
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_file_answer_without_a_content_store_fails_but_plain_results_still_arrive() {
    use serde_json::json;

    tokio::task::LocalSet::new()
        .run_until(async {
            let mut fixture = local_directory_fixture();
            let channel = fixture.invocation_channel();
            let hash = tilo_content::hash_bytes(b"unavailable");
            let file = json!({"content": format!("tilo.content:{hash}")});
            let error = answered(&mut fixture, &channel, file).await.unwrap_err();
            assert!(error.message.ends_with("the content store is unavailable"));
            answered(&mut fixture, &channel, json!({"content": "ordinary text"}))
                .await
                .unwrap();
        })
        .await;
}

tilo_test_env::scenario! {
    fn the_dispatch_listing_follows_each_callers_authority;

    phase a_row_is_listed_to_its_owner_and_never_in_another_workspace;
    {
        let ListingFixture {
            state,
            tree,
            cluster,
            ..
        } = listing_state("same");
        state
            .publishers.surfaces
            .lock()
            .unwrap()
            .insert(11, catalogue_surface(11, &cluster, "files.entry:owner"));
        // A window that takes invocations: what a catalogue lists.
        std::mem::forget(state.capture_invocations_for_test(11));
        let mut other = crate::test_support::Workspace::new(
            crate::test_support::WorkspaceId::from_u128(30),
            "Other catalogue workspace",
        );
        other.policy.set_owner("same");
        let other_cluster = other.id().to_string();
        tree.lock().unwrap().workspaces.push(other);
        assert!(lists(&state, "same", &cluster, "files.entry:owner"));
        assert!(!lists(&state, "same", &other_cluster, "files.entry:owner"));
    }

    phase a_changed_authority_is_read_on_the_next_listing;
    {
        let ListingFixture {
            state,
            tree,
            cluster,
            ..
        } = listing_state("owner");
        state
            .publishers.surfaces
            .lock()
            .unwrap()
            .insert(11, catalogue_surface(11, &cluster, "files.entry:owner"));
        // A window that takes invocations: what a catalogue lists.
        std::mem::forget(state.capture_invocations_for_test(11));
        assert!(lists(&state, "owner", &cluster, "files.entry:owner"));

        {
            let mut tree = tree.lock().unwrap();
            tree.workspaces[0].policy.set_owner("replacement");
            tree.workspaces[0].policy.dismiss("owner");
        }
        assert!(!lists(&state, "owner", &cluster, "files.entry:owner"));
    }

    phase a_listing_whose_authority_fails_lists_nothing;
    {
        let ListingFixture {
            state,
            failed,
            cluster,
            ..
        } = listing_state("owner");
        state
            .publishers.surfaces
            .lock()
            .unwrap()
            .insert(11, catalogue_surface(11, &cluster, "files.entry:owner"));
        // A window that takes invocations: what a catalogue lists.
        std::mem::forget(state.capture_invocations_for_test(11));
        assert!(
            lists(&state, "owner", &cluster, "files.entry:owner"),
            "the current authorized listing is available"
        );
        failed.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(!lists(&state, "owner", &cluster, "files.entry:owner"));
    }
}

/// Whether the dispatch's listing offers `person`, in `workspace`, an action of `resource`.
fn lists(state: &AppBrokerState, person: &str, workspace: &str, resource: &str) -> bool {
    let caller = tilo_actions::remote::Caller::local_person(person).in_workspace(workspace);
    state
        .eager_catalogue(&caller, super::super::action_provider::RowScope::All)
        .0
        .iter()
        .filter(|row| row.action.is_some())
        .any(|row| row.resource.id == resource)
}

#[tokio::test(flavor = "current_thread")]
async fn history_on_an_earlier_page_reaches_the_same_directory_once() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let mut fixture = local_directory_fixture();
            let (caller, _) = fixture_caller(&fixture);
            {
                let mut owner = fixture.directory_state.borrow_mut();
                owner.resolve_mode = DirectoryResolveMode::History;
                owner.operation = tilo_actions::OperationKind::Effect;
                owner.params.push(tilo_actions::ActionParam::optional(
                    "invocation",
                    tilo_actions::ParamType::Text,
                    "The run",
                ));
            }
            let route = (super::super::device_host(fixture.state.clone()), caller);
            let provider = fixture.peer_id.to_string();
            let mut answer = tilo_invocations::take_back_run(
                &route,
                &tilo_invocations::TakeBack {
                    at: &provider,
                    root: None,
                    near: None,
                },
                "fictional",
                None,
            );
            let delivered = tilo_test_env::within("history delivery", async {
                loop {
                    drain_directory_bridge(&fixture).await;
                    if let Some(delivered) = fixture.take_invocation() {
                        break delivered;
                    }
                    assert!(
                        matches!(
                            answer.poll_ready(),
                            tilo_actions::remote::PendingPoll::Waiting
                        ),
                        "history ended before delivery"
                    );
                }
            })
            .await;
            assert_eq!(delivered.action, "undo");
            assert_eq!(fixture.query_count(), 2);
            assert_eq!(fixture.resolve_count(), 2);
            fixture
                .complete_invocation(
                    delivered.id,
                    &tilo_actions::InvocationUpdate::Succeeded {
                        invocation: delivered.invocation,
                        output: tilo_actions::ActionOutput::default(),
                    },
                )
                .await
                .unwrap();
            assert!(fixture.drive(answer).await.is_ok());
            assert!(fixture.take_invocation().is_none());
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_replacement_at_the_same_address_refuses_the_earlier_revision() {
    use tilo_actions::remote::{InvokeRequest, RemoteActionTarget};
    tokio::task::LocalSet::new()
        .run_until(async {
            let mut fixture = local_directory_fixture();
            let (caller, _) = fixture_caller(&fixture);
            let request = InvokeRequest::plain(
                RemoteActionTarget {
                    provider: fixture.peer_id.to_string(),
                    address: tilo_actions::ActionAddress::new("workspace:atlas", "open"),
                },
                serde_json::Map::new(),
            );
            let exact =
                tilo_actions::remote::CatalogueQuery::resolve(&request.target, "directory-r1");
            let found = fixture
                .drive(fixture.state.action_query(&caller, &exact))
                .await
                .unwrap();
            assert_eq!(found.revision, "directory-r1");
            assert_eq!(found.rows.len(), 1);
            assert_eq!(
                found.rows[0].action.as_ref().unwrap().address,
                request.target.address
            );
            // The new revision still offers the same address. Neither exact
            // resolution nor admission may relabel it with the old revision.
            fixture.directory_state.borrow_mut().revision = "directory-r2".into();
            let stale = fixture
                .drive(fixture.state.action_query(&caller, &exact))
                .await
                .unwrap();
            assert!(stale.stale_cursor && stale.rows.is_empty());
            let replacement = InvokeRequest {
                invocation: tilo_actions::InvocationId::new(),
                revision: Some(found.revision),
                ..request
            };
            let pending = fixture
                .state
                .action_invoke(&caller, None, None, &replacement);
            assert!(matches!(
                fixture.drive(pending).await,
                Err(tilo_actions::remote::ActionCallError::StaleRevision)
            ));
            assert_eq!(fixture.resolve_count(), 3);
            assert!(fixture.take_invocation_identity().is_none());
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn an_older_directory_can_only_confirm_a_named_revision() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let mut fixture = local_directory_fixture();
            let (_, actor) = fixture_caller(&fixture);
            fixture.directory_state.borrow_mut().resolve_mode = DirectoryResolveMode::Legacy;
            for (requested, expected) in [("", None), ("directory-r1", Some("directory-r1"))] {
                let answer = fixture
                    .state
                    .resolve_action_directory_for_actor(
                        &fixture.directories,
                        &actor,
                        &fixture.cluster_id,
                        fixture.peer_id,
                        (requested, "workspace:atlas", "open"),
                        false,
                    )
                    .await
                    .unwrap();
                let runtime_collab::ActionDirectoryResolution::Found { revision, .. } = answer
                else {
                    panic!("eligible older owner")
                };
                assert_eq!(revision.as_deref(), expected);
            }
            assert_eq!(fixture.resolve_count(), 2);
            assert!(fixture.take_invocation_identity().is_none());
        })
        .await;
}
