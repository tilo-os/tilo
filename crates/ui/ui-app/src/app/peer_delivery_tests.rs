//! A peer's change and the words this window is typing.
//!
//! Delivery is one moment between two people: a merge is an action
//! boundary of this window's document, so what the person here is typing
//! becomes its own step and the peer's change lands at once — never
//! republished as this window's echo, never a step of this window's undo.
//! What no action owns is held back, because a step no action names cannot
//! be committed, and a queue that overflows says so and recovers from a
//! fresh snapshot.

use super::*;

tilo_test_env::scenario! {
    fn a_peers_delivery_lands_without_echo_or_lost_typing;

    phase remote_delivery_lands_at_the_burst_boundary_and_recovers_overflow;
    {
        // A peer's change and this person's words arrive at the same moment. A
        // merge is an action boundary, so a burst an action owns is closed and the
        // change lands; a burst no action owns is not a step anyone can commit, so
        // the change waits for the person's own boundary rather than being
        // committed unnamed. Either way what was typed here keeps its place.
        {
            // No action owns these words, so there is no step to end: the change
            // waits, and lands at the person's next boundary without taking the
            // words with it.
            for incremental in [false, true] {
                let mut fixture = RoutedOwners::new();
                let incoming = fixture.remote(0, "remote-key", incremental);
                let checkout = &fixture.bindings[0].checkout;
                let before = fixture
                    .records
                    .read_checked(&checkout.id, |doc| doc.base_heads())
                    .unwrap();
                fixture
                    .records
                    .with_action_state(&checkout.id, |doc, _, _| {
                        doc.put(ROOT, "local-draft", "unfinished").unwrap();
                    })
                    .unwrap();
                fixture.app.apply_document_event(&incoming);
                fixture
                    .records
                    .read_checked(&checkout.id, |doc| {
                        assert_eq!(doc.base_heads(), before);
                        assert!(doc.pending_ops() > 0);
                    })
                    .unwrap();
                assert_eq!(fixture.value(0, "remote-key"), None);
                assert!(
                    fixture
                        .app
                        .document_sync_status()
                        .unwrap()
                        .contains("edit finishes")
                );
                fixture
                    .records
                    .with_history(&checkout.id, |doc, history| {
                        history.commit_action_authored(
                            doc,
                            None,
                            None,
                            Some(fixture.bindings[0].author.clone()),
                        );
                    })
                    .unwrap();
                let undo_revision = fixture
                    .records
                    .read_history(&checkout.id, |_, history| history.revision())
                    .unwrap();
                fixture.app.drain_document_routes();
                assert_eq!(fixture.value(0, "remote-key").as_deref(), Some("remote"));
                assert_eq!(
                    fixture.value(0, "local-draft").as_deref(),
                    Some("unfinished")
                );
                assert_eq!(
                    fixture
                        .records
                        .read_history(&checkout.id, |_, history| history.revision())
                        .unwrap(),
                    undo_revision,
                    "remote merge creates no local undo entry"
                );
            }
        }

        {
            use automerge::ReadDoc;
            let mut fixture = RoutedOwners::new();
            fixture.app.collaboration.manager = CollaborationManager::disabled();
            fixture.app.actions.bound_broker_route_for_test = None;
            fixture.app.refresh_document_routes();
            fixture
                .records
                .with_history(&fixture.bindings[0].checkout.id, |doc, history| {
                    doc.put(ROOT, "offline", "restored locally").unwrap();
                    history.commit_action_authored(
                        doc,
                        None,
                        None,
                        Some(fixture.bindings[0].author.clone()),
                    );
                })
                .unwrap();
            fixture.app.publish_owned_documents();
            assert!(fixture.app.document_routes.sent.is_empty());
            fixture.app.actions.bound_broker_route_for_test =
                Some(::collaboration::AcceptedRoute {
                    route: ::collaboration::RouteSpec::app(
                        "outer-shell",
                        fixture.bindings[0].broker_route().unwrap().cluster_id,
                    ),
                    epoch: uuid::Uuid::new_v4(),
                });
            fixture.app.collaboration.manager = CollaborationManager::connected_for_lifecycle_test();
            // Resolve the broker's document mode on the new secondary route before
            // any document is eligible for publication. Production retries each frame.
            let deadline = tilo_test_env::hang_deadline();
            loop {
                fixture.app.publish_owned_documents();
                if fixture
                    .app
                    .document_routes
                    .sent
                    .iter()
                    .any(|(route, _)| Some(route) == fixture.bindings[0].broker_route().as_ref())
                {
                    break;
                }
                assert!(
                    tilo_process_services::time::now() < deadline,
                    "reconnected route did not become publishable"
                );
                std::thread::sleep(tilo_process_services::time::Duration::from_millis(10));
            }
            let (_, request) = fixture
                .app
                .document_routes
                .sent
                .iter()
                .find(|(route, _)| Some(route) == fixture.bindings[0].broker_route().as_ref())
                .unwrap();
            let CollabRequest::Document {
                mutation: collab_types::DocumentMutation::Snapshot(data),
                ..
            } = request
            else {
                panic!("reconnect needs fresh snapshot")
            };
            let doc = automerge::AutoCommit::load(data).unwrap();
            assert_eq!(
                doc.get(ROOT, "offline").unwrap().unwrap().0.as_str(),
                Some("restored locally")
            );
        }

        // An action owns these words and its burst is still open: the merge
        // ends that step as an action boundary, so the change lands now
        // instead of after the person's next click, and the words are the step
        // the merge ended. A publication commits the words typed so far without
        // ending their step: the change lands whether or not they went out.
        for published in [false, true] {
            let mut fixture = RoutedOwners::new();
            let incoming = fixture.remote(0, "remote-logical", true);
            let binding = fixture.bindings[0].clone();
            binding
                .with_document(&mut fixture.app.state.doc, |doc, _| {
                    doc.put(ROOT, "logical-draft", "unfinished").unwrap();
                })
                .unwrap();
            if published {
                let id = &binding.checkout.id;
                let records = &fixture.records;
                let commit = records.with_action_state(id, |doc, _, state| {
                    state.commit_for_save(
                        doc,
                        &tilo_member_types::AppId::from(crate::application_test_support::APP),
                    )
                });
                commit.unwrap();
            }
            let before = fixture
                .records
                .read_checked(&binding.checkout.id, |doc| doc.base_heads())
                .unwrap();
            let authored = fixture
                .records
                .read_history(&binding.checkout.id, |_, history| history.revision())
                .unwrap();
            fixture.app.apply_document_event(&incoming);
            assert_eq!(
                fixture.value(0, "remote-logical").as_deref(),
                Some("remote"),
                "the change lands while the burst is open (published: {published})"
            );
            assert_eq!(
                fixture.value(0, "logical-draft").as_deref(),
                Some("unfinished"),
                "and the words typed here are not lost with it"
            );
            assert_ne!(
                fixture
                    .records
                    .read_checked(&binding.checkout.id, |doc| doc.base_heads())
                    .unwrap(),
                before,
                "the record took the peer's change in"
            );
            // The burst is the one step the merge authored: the words the person
            // typed, which they can still take back. The peer's change is its
            // author's step and joins none of this window's.
            let merged = fixture
                .records
                .read_history(&binding.checkout.id, |_, history| history.revision())
                .unwrap();
            assert_eq!(
                merged,
                authored + 1,
                "closing the burst authors the words, and nothing else"
            );
            assert!(
                binding
                    .history_request(&mut fixture.app.state.doc, tilo_ui_base::widget::undo_access::UndoRequest::Undo)
                    .unwrap()
                    .is_some_and(|step| step.author == Some(fixture.bindings[0].author.clone())),
                "taking the words back takes back this person's step, not the peer's change"
            );
            let undo_revision = fixture
                .records
                .read_history(&binding.checkout.id, |_, history| history.revision())
                .unwrap();
            fixture.app.drain_document_routes();
            assert_eq!(
                fixture.value(0, "remote-logical").as_deref(),
                Some("remote"),
                "the change landed once, and is still there"
            );
            assert_eq!(
                fixture
                    .records
                    .read_history(&binding.checkout.id, |_, history| history.revision())
                    .unwrap(),
                undo_revision,
                "network applies no new authored undo boundary"
            );
        }

        {
            let mut fixture = RoutedOwners::new();
            fixture.install_history();
            let incoming = fixture.remote(0, "remote-key", false);
            let checkout = &fixture.bindings[0].checkout;
            fixture
                .records
                .with_action_state(&checkout.id, |doc, _, _| {
                    doc.put(ROOT, "draft", "pending").unwrap();
                })
                .unwrap();
            for _ in 0..65 {
                fixture.app.apply_document_event(&incoming);
            }
            assert!(
                fixture
                    .app
                    .document_sync_status()
                    .unwrap()
                    .contains("Too many changes from others")
            );
            layout(&mut fixture.app);
            assert!(
                fixture
                    .app
                    .build_a11y_tree_update(1.0)
                    .nodes
                    .iter()
                    .any(|(_, node)| node
                        .label()
                        .is_some_and(|label| label.contains("Too many changes from others"))),
                "recovery is visible in shared History chrome"
            );
            fixture
                .records
                .with_history(&checkout.id, |doc, history| {
                    history.commit_action_authored(
                        doc,
                        None,
                        None,
                        Some(fixture.bindings[0].author.clone()),
                    );
                })
                .unwrap();
            fixture.app.drain_document_routes();
            assert_eq!(
                fixture.value(0, "remote-key").as_deref(),
                Some("remote"),
                "previously admitted entries were retained"
            );
            assert!(
                fixture
                    .app
                    .document_sync_status()
                    .unwrap()
                    .contains("Too many changes from others")
            );
            fixture.app.apply_document_event(&incoming);
            assert_eq!(fixture.app.document_sync_status(), None);
        }
    }

    phase native_owned_remote_merge_is_not_republished_as_an_echo;
    {
        let mut fixture = RoutedOwners::new();
        let id = fixture.bindings[0].checkout.id.clone();
        let route = fixture.bindings[0].broker_route().unwrap();
        // Only the first owner is under test; the second may publish its own
        // initial snapshot whenever its asynchronous route join completes.
        let sent = |fixture: &RoutedOwners| {
            fixture
                .app
                .document_routes
                .sent
                .iter()
                .filter(|(sent, _)| *sent == route)
                .map(|(_, request)| request.clone())
                .collect::<Vec<_>>()
        };
        let heads = |fixture: &RoutedOwners| {
            fixture
                .records
                .read_checked(&id, |doc| doc.base_heads())
                .unwrap()
        };
        let published = |fixture: &RoutedOwners| match &sent(fixture)[..] {
            [request] => match request {
                CollabRequest::Document {
                    mutation: collab_types::DocumentMutation::Incremental(bytes),
                    ..
                } => bytes.clone(),
                other => panic!("expected an incremental publication, got {other:?}"),
            },
            other => panic!("expected exactly one publication, got {}", other.len()),
        };
        let commit_local = |fixture: &RoutedOwners, value: &str| {
            fixture
                .records
                .with_history(&id, |doc, history| {
                    doc.put(ROOT, "local", value).unwrap();
                    history.commit_action_authored(
                        doc,
                        None,
                        None,
                        Some(fixture.bindings[0].author.clone()),
                    );
                })
                .unwrap();
        };

        // The initial snapshot carries an authored change (the bare factory
        // record has no publishable provenance).
        commit_local(&fixture, "initial");
        // The fake broker admits the route join asynchronously; publication is
        // refused (and retried) until the route is publishable.
        let deadline = tilo_test_env::hang_deadline();
        while sent(&fixture).is_empty() {
            fixture.app.publish_owned_documents();
            assert!(
                tilo_process_services::time::now() < deadline,
                "route never became publishable"
            );
            std::thread::sleep(tilo_process_services::time::Duration::from_millis(5));
        }
        assert_eq!(sent(&fixture).len(), 1, "initial snapshot");
        fixture.app.document_routes.sent.clear();

        // Fully published before the merge: the merged remote history is held by
        // its sender and owner, so it is not echoed back as our Incremental.
        for incremental in [true, false] {
            let incoming = fixture.remote(0, &format!("remote-{incremental}"), incremental);
            fixture.app.apply_document_event(&incoming);
            assert_eq!(
                fixture
                    .value(0, &format!("remote-{incremental}"))
                    .as_deref(),
                Some("remote")
            );
            fixture.app.publish_owned_documents();
            assert!(
                sent(&fixture).is_empty(),
                "a merged remote change must not be republished"
            );
        }

        // A later local edit publishes exactly its own change.
        let before = heads(&fixture);
        commit_local(&fixture, "after merge");
        fixture.app.publish_owned_documents();
        let expected = fixture
            .records
            .read_checked(&id, |doc| doc.clone().save_after(&before))
            .unwrap();
        assert_eq!(published(&fixture), expected);
        fixture.app.document_routes.sent.clear();

        // Unsent local history interleaved with a merge is still published on its
        // own: the merged remote change is held by the route already and carrying
        // it back would be an echo no action names.
        let before = heads(&fixture);
        commit_local(&fixture, "unsent before merge");
        let expected = fixture
            .records
            .read_checked(&id, |doc| doc.clone().save_after(&before))
            .unwrap();
        let incoming = fixture.remote(0, "interleaved-remote", true);
        fixture.app.apply_document_event(&incoming);
        assert_eq!(
            fixture.value(0, "interleaved-remote").as_deref(),
            Some("remote")
        );
        fixture.app.publish_owned_documents();
        assert_eq!(
            published(&fixture),
            expected,
            "the next publication carries this replica's unsent change only"
        );
    }
}

tilo_test_env::scenario! {
    fn one_typed_word_is_one_change_on_the_wire;

    phase a_typed_word_goes_out_once;
    // The window's own record is published on its owner's route: a word typed
    // into it is one change on the wire, not that change again as the
    // window's primary document.
    {
        let mut fixture = RoutedOwners::new();
        let binding = fixture.bindings[0].clone();
        let route = binding.broker_route().unwrap();
        fixture.app.actions.bound_broker_route_for_test =
            Some(::collaboration::AcceptedRoute {
                route: route.clone(),
                epoch: uuid::Uuid::new_v4(),
            });
        let deadline = tilo_test_env::hang_deadline();
        loop {
            fixture.app.publish_owned_documents();
            if fixture.app.document_routes.owners.iter().all(|owner| !owner.needs_snapshot) {
                break;
            }
            assert!(tilo_process_services::time::now() < deadline, "the route never opened");
            std::thread::sleep(tilo_process_services::time::Duration::from_millis(5));
        }
        fixture.app.broadcast_doc_delta();
        fixture.app.document_routes.sent.clear();
        let before = fixture
            .records
            .read_checked(&binding.checkout.id, |doc| doc.base_heads())
            .unwrap();
        binding
            .with_document(&mut fixture.app.state.doc, |doc, _| {
                doc.put(ROOT, "word", "ada0x").unwrap();
            })
            .unwrap();
        // The store's save commits the words typed so far, then a frame's
        // passes publish: the owner routes, and the primary document.
        let id = &binding.checkout.id;
        let records = &fixture.records;
        let commit = records.with_action_state(id, |doc, _, state| {
            state.commit_for_save(
                doc,
                &tilo_member_types::AppId::from(crate::application_test_support::APP),
            )
        });
        commit.unwrap();
        fixture.app.publish_owned_documents();
        let primary = fixture.app.pending_primary_document().unwrap();
        let expected = fixture
            .records
            .read_checked(&binding.checkout.id, |doc| doc.clone().save_after(&before))
            .unwrap();
        assert!(!expected.is_empty(), "the word was committed for publication");
        let mut sent: Vec<Vec<u8>> = fixture
            .app
            .document_routes
            .sent
            .iter()
            .filter(|(sent, _)| *sent == route)
            .filter_map(|(_, request)| match request {
                CollabRequest::Document { mutation, .. } => Some(mutation.data().to_vec()),
                _ => None,
            })
            .collect();
        sent.extend(primary.map(|(mutation, _, _)| mutation.data().to_vec()));
        assert_eq!(sent, [expected], "one typed word is one change on the wire");

        // Each letter goes out under the action of the person who typed it,
        // the next letters of a word too.
        let gesture = tilo_actions::ActionId(uuid::Uuid::new_v4());
        let typed = |text: &str| tilo_actions::ActionContext {
            action: Some(tilo_actions::EncodedAction {
                type_id: "notes.type".into(),
                payload: format!("{text:?}").into_bytes(),
            }),
            invoker: Some(tilo_actions::ActionInvoker::person("alice")),
            ..tilo_actions::ActionContext::default().in_gesture(Some(gesture))
        };
        for (text, message) in [
            ("a", typed("a").entry_in(&automerge::AutoCommit::new()).unwrap()),
            ("ab", typed("ab").continuation_of(&typed("a")).unwrap()),
        ] {
            fixture.app.document_routes.sent.clear();
            fixture
                .records
                .with_history(id, |doc, _| {
                    doc.put(ROOT, "body", text).unwrap();
                    doc.commit_with(
                        automerge::transaction::CommitOptions::default().with_message(message),
                    );
                })
                .unwrap();
            fixture.app.publish_owned_documents();
            match &fixture.app.document_routes.sent[..] {
                [(_, CollabRequest::Document { commit: Some(commit), .. })] => assert_eq!(
                    commit.author.actor,
                    Some(tilo_actions::MemberId::person("alice").into()),
                    "every letter travels under its action"
                ),
                other => panic!("expected one change under its action, got {other:?}"),
            }
        }
    }
}
