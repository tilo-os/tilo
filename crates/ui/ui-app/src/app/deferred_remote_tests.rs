// Included in the actual App/record-owner action-API fixture.
fn deferred_counter_resource(
    calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    server: bool,
) -> ResourceSpec {
    use tilo_actions::{ContinuationEvidence, ContinuationKey, ContinuationQuery};
    ResourceSpec::new("test.counter", "test.counter", "Counter").with_action(
        ActionSpec::deferred(
            "create",
            "Create counter",
            if server {
                ExecutionLocus::ServerPreferred
            } else {
                ExecutionLocus::ClientLocal
            },
            COUNTER_TYPE,
            move || {
                calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                EncodedAction::encode(
                    COUNTER_TYPE,
                    &if server {
                        CounterAction::HostBump
                    } else {
                        CounterAction::Bump
                    },
                )
                .unwrap()
            },
        )
        .with_continuation_identity(|query| {
            matches!(query, ContinuationQuery::Draft).then(|| ContinuationEvidence::Draft {
                resolution_domain: ContinuationKey::new("counter-create", [b"owner"]),
                handler: ContinuationKey::new("counter-create", [b"v1"]),
            })
        }),
    )
}
#[test]
fn deferred_server_preferred_client_routes_address_without_minting() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let calls = Arc::new(AtomicUsize::new(0));
    let resource = deferred_counter_resource(calls.clone(), true);
    let mut app = App::new_with_controlled_inputs(
        State::new(),
        Box::new(CounterCard::with_lazy_resource(resource)),
    );
    app.action_registry_mut()
        .register::<CounterAction>(COUNTER_TYPE);
    app.init_layout();
    let sent = std::rc::Rc::new(RefCell::new(vec![]));
    app.collaboration.manager =
        CollaborationManager::with_peer_transport(HostedModelTransport(sent.clone()));
    let actor = tilo_actions::Actor::Member(app.local_author.clone());
    let result = app
        .invoke_resource_action(
            ResourceInvocation::new(
                &tilo_actions::ActionAddress::new("test.counter", "create"),
                &actor,
            )
            .approval(Some(&crate::app_core::TEST_APPROVAL)),
        )
        .unwrap();
    assert!(matches!(
        result,
        tilo_ui_base::widget::ResourceOperationStart::Accepted
    ));
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "the client cannot mint the remote owner's operation"
    );
    // The broker is asked through the remote action protocol.
    assert!(sent.borrow().iter().any(|request| matches!(
        request,
        CollabRequest::RemoteAction {
            message: tilo_actions::remote::RemoteActionMessage::Invoke(invoke),
            ..
        } if invoke.target.address.resource == "test.counter"
            && invoke.target.address.action == "create"
            && matches!(&invoke.argument, tilo_actions::remote::InvokeArgument::Json(arguments) if arguments.is_empty())
    )));
    assert_eq!(counter(&app), 0);
}

/// A control's action the window does not offer here goes to the device's dispatch as the call the person's
/// press made: the press the window routed to the control goes with it, though routing it marked
/// it taken.
#[test]
fn a_routed_press_goes_with_the_call_the_dispatch_runs() {
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut app = App::new_with_controlled_inputs(
        State::new(),
        Box::new(CounterCard::with_lazy_resource(deferred_counter_resource(
            calls, true,
        ))),
    );
    app.action_registry_mut()
        .register::<CounterAction>(COUNTER_TYPE);
    app.init_layout();
    let sent = std::rc::Rc::new(RefCell::new(vec![]));
    app.collaboration.manager =
        CollaborationManager::with_peer_transport(HostedModelTransport(sent.clone()));
    let create = tilo_actions::ActionAddress::new("test.counter", "create");
    tilo_ui_base::press::forget();
    tilo_ui_base::press::note(7);
    let routed = tilo_ui_base::press::routing(Some(7), || {
        tilo_ui_base::press::reached([create.clone()]);
        tilo_ui_base::press::routed(&create)
    });
    let actor = tilo_actions::Actor::Member(app.local_author.clone());
    app.invoke_resource_action(
        ResourceInvocation::new(&create, &actor)
            .approval(Some(&crate::app_core::TEST_APPROVAL))
            .press(routed),
    )
    .unwrap();
    tilo_ui_base::press::forget();
    let presses: Vec<_> = sent
        .borrow()
        .iter()
        .filter_map(|request| match request {
            CollabRequest::RemoteAction { press, .. } => Some(*press),
            _ => None,
        })
        .collect();
    assert_eq!(presses, [Some(7)]);
}
