fn deferred_palette_resource(calls: Arc<std::sync::atomic::AtomicUsize>) -> ResourceSpec {
    use tilo_actions::{ContinuationEvidence, ContinuationKey, ContinuationQuery};
    ResourceSpec::new("test.thing:1", "test.thing", "Thing").with_action(
        ActionSpec::deferred(
            "create",
            "Create",
            tilo_actions::ExecutionLocus::ClientLocal,
            NOTE_TYPE,
            move || {
                let value = calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                EncodedAction::encode(
                    NOTE_TYPE,
                    &Note {
                        key: "created".into(),
                        value: value.to_string(),
                    },
                )
                .unwrap()
            },
        )
        .with_continuation_identity(|query| {
            matches!(query, ContinuationQuery::Draft).then(|| ContinuationEvidence::Draft {
                resolution_domain: ContinuationKey::new("palette-create", [b"thing"]),
                handler: ContinuationKey::new("palette-create", [b"v1"]),
            })
        }),
    )
}
tilo_test_env::scenario! {
    fn a_deferred_palette_action_mints_only_at_final_dispatch;

    phase deferred_palette_listing_activation_and_take_intent_never_mint;
    {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = Arc::new(AtomicUsize::new(0));
        let resource = deferred_palette_resource(calls.clone());
        let mut palette = ActionPalette::with_inputs(tilo_ui_base::font_catalog::fixture_renderer(), || {
            SearchField::with_language("en_US")
        });
        for _ in 0..3 {
            palette.load_open_resources(std::slice::from_ref(&resource));
            palette.open();
        }
        assert!(palette.activate_address("test.thing:1", "create"));
        let pending = palette.take_operation().expect("current retained intent");
        assert!(pending.encoded().is_none(), "no fake encoded value exists");
        assert_eq!(pending.wire_argument(), None);
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    phase deferred_palette_final_local_dispatch_mints_once_per_new_activation;
    {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = Arc::new(AtomicUsize::new(0));
        let resource = deferred_palette_resource(calls.clone());
        let mut palette = ActionPalette::with_inputs(tilo_ui_base::font_catalog::fixture_renderer(), || {
            SearchField::with_language("en_US")
        });
        palette.load_open_resources(&[resource]);
        let mut doc = automerge::AutoCommit::new();
        let mut tx = LocalTransport::new();
        for expected in 0..2 {
            palette.open();
            assert!(palette.activate_address("test.thing:1", "create"));
            assert_eq!(calls.load(Ordering::SeqCst), expected);
            assert!(matches!(
                palette
                    .take_dispatch(
                        &mut tilo_ui_base::widget::Edits::lend(&mut doc),
                        &registry(),
                        &mut tx
                    )
                    .unwrap()
                    .unwrap(),
                Dispatched::AppliedLocal(_)
            ));
            assert_eq!(calls.load(Ordering::SeqCst), expected + 1);
            assert_eq!(
                doc.get(ROOT, "created").unwrap().unwrap().0.as_str(),
                Some(expected.to_string().as_str())
            );
        }
    }

    phase deferred_palette_changed_declaration_discards_intent_without_mint;
    {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = Arc::new(AtomicUsize::new(0));
        let mut resource = deferred_palette_resource(calls.clone());
        let mut palette = ActionPalette::with_inputs(tilo_ui_base::font_catalog::fixture_renderer(), || {
            SearchField::with_language("en_US")
        });
        palette.load_open_resources(std::slice::from_ref(&resource));
        palette.open();
        assert!(palette.activate_address("test.thing:1", "create"));
        resource.actions[0].type_mut().label = "Changed meaning".into();
        palette.load_open_resources(&[resource]);
        assert!(palette.take_operation().is_none());
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    phase an_immediate_action_replaced_by_a_creator_cannot_mint_on_revalidation;
    {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = Arc::new(AtomicUsize::new(0));
        let mut palette = ActionPalette::with_inputs(tilo_ui_base::font_catalog::fixture_renderer(), || {
            SearchField::with_language("en_US")
        });
        let mut original = thing_resource();
        original.actions[0].type_mut().id = "create".into();
        palette.load_open_resources(std::slice::from_ref(&original));
        palette.open();
        assert!(palette.activate_address("test.thing:1", "create"));
        palette.load_open_resources(&[deferred_palette_resource(calls.clone())]);
        assert!(palette.take_operation().is_none());
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        palette.load_open_resources(&[original]);
        assert!(palette.take_operation().is_none(), "a refused activation is spent");
    }
}
