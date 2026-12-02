//! The system Edit actions an instance publishes on its connection: the broker lists
//! `tilo.host:edit` for whoever calls it, offering Undo and Redo as the person's own history says
//! they can run, and a call of either takes back or brings back the caller's step on the one
//! history the window's shortcut uses.

use super::*;

use tilo_actions::remote::InvokeArgument;
use tilo_actions::{Availability, InvocationId, InvocationUpdate};
use tilo_ui_model::host_chrome::edit::EDIT_RESOURCE;

/// What the broker holds of `action` (`undo` or `redo`) on the surface the instance published:
/// the action as a descriptor, or why it is not there.
fn published_undo(sent: &Sent, action: &str) -> Option<tilo_actions::ActionDescriptor> {
    let mut table = collaboration::SurfaceTable::default();
    for request in sent.borrow().iter() {
        if let CollabRequest::PublishActionSurface { delta, .. } = request {
            table.apply(delta).expect("the broker takes every delta");
        }
    }
    table
        .actions()
        .into_iter()
        .find(|row| row.address.resource == EDIT_RESOURCE && row.address.action == action)
}

/// Whether `action` on `tilo.host:edit` is offered as available: `Some(true)`, unavailable with
/// why (`Some(false)`), or not offered at all (`None`).
fn undo_available(sent: &Sent, action: &str) -> Option<bool> {
    published_undo(sent, action).map(|row| row.contract.availability == Availability::Available)
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one flow end to end: fresh, typed, undone, and refused with nothing left"
)]
fn the_published_surface_offers_the_undo_the_person_can_take_back() {
    let (app, bundle) = shipped(&shipped_dir().join("scratchpad"));
    let (mut host, mut window, sent, inbox, _route) = running_app("ada", &app, bundle);
    settle(&mut host, &mut window);

    // A window just opened has nothing of ada's to take back, and nothing to bring back: the
    // broker lists the Edit actions, and both say why they cannot run.
    assert_eq!(
        undo_available(&sent, "undo"),
        Some(false),
        "a fresh window offers Undo unavailable: {:?}",
        published_undo(&sent, "undo")
    );
    assert_eq!(
        undo_available(&sent, "redo"),
        Some(false),
        "and Redo unavailable: {:?}",
        published_undo(&sent, "redo")
    );

    // The person types a key into the note's editor: a step their Undo takes back.
    let field = node_with(
        window.root.as_ref().expect("the scratchpad is shown"),
        "placeholder",
        "Start writing",
    )
    .expect("the scratchpad's editor is shown")
    .key
    .clone();
    let rich = match window.bound.get(&field) {
        Some(patch::Value::Rich(_)) => true,
        Some(_) => false,
        None => panic!("the instance says what the field holds"),
    };
    let target = window
        .root_target
        .clone()
        .expect("the level shows the note");
    window.send(&[key_edit(rich, Level::Root, &target, &field, 0, 0, "a", 'a')]);
    settle(&mut host, &mut window);
    assert_eq!(
        undo_available(&sent, "undo"),
        Some(true),
        "what ada typed is a step the broker offers her Undo for: {:?}",
        published_undo(&sent, "undo")
    );
    assert_eq!(
        undo_available(&sent, "redo"),
        Some(false),
        "and nothing stands for Redo to bring back"
    );

    // A caller names the window's Undo through the broker, as the person: the instance takes back
    // her step and answers that it did.
    let served = InvocationId::new();
    inbox.borrow_mut().push_back(CollabEvent::Invocation {
        role: None,
        id: 91,
        invocation: served,
        resource: EDIT_RESOURCE.to_owned(),
        action: "undo".to_owned(),
        argument: InvokeArgument::None.to_slot(),
        actor: tilo_actions::Actor::Member(tilolang_tilo::runtime::ids::MemberId::person("ada")),
        context: None,
    });
    settle(&mut host, &mut window);

    let answer = sent
        .borrow()
        .iter()
        .rev()
        .find_map(|request| match request {
            CollabRequest::UpdateInvocation { id: 91, update } => Some(update.clone()),
            _ => None,
        });
    match answer {
        Some(InvocationUpdate::Succeeded {
            invocation, output, ..
        }) => {
            assert_eq!(invocation, served, "the call the broker served is answered");
            // The broker refuses an answer its action did not declare, so the undo's answer is
            // one the published Edit contract admits.
            let offered =
                published_undo(&sent, "undo").expect("the broker lists the window's Edit");
            assert_eq!(
                offered.contract.result.validate(&output),
                Ok(()),
                "the undo answers what its contract declares: {output:?}"
            );
        }
        other => panic!("the undo that found her step succeeded: {other:?}"),
    }
    // The step is gone: nothing left for Undo, and Redo brings it back.
    assert_eq!(
        undo_available(&sent, "undo"),
        Some(false),
        "the step is taken back, so Undo has nothing left: {:?}",
        published_undo(&sent, "undo")
    );
    assert_eq!(
        undo_available(&sent, "redo"),
        Some(true),
        "and Redo stands for the step it took back"
    );
    assert_eq!(
        window.undoable,
        Some((false, true)),
        "the window's Undo and Redo follow the call it made"
    );

    // A second Undo has nothing to take back, and is refused rather than answered with a step
    // that did not happen.
    let served = InvocationId::new();
    inbox.borrow_mut().push_back(CollabEvent::Invocation {
        role: None,
        id: 92,
        invocation: served,
        resource: EDIT_RESOURCE.to_owned(),
        action: "undo".to_owned(),
        argument: InvokeArgument::None.to_slot(),
        actor: tilo_actions::Actor::Member(tilolang_tilo::runtime::ids::MemberId::person("ada")),
        context: None,
    });
    settle(&mut host, &mut window);
    let answer = sent
        .borrow()
        .iter()
        .rev()
        .find_map(|request| match request {
            CollabRequest::UpdateInvocation { id: 92, update } => Some(update.clone()),
            _ => None,
        });
    match answer {
        Some(InvocationUpdate::Failed { error, .. }) => assert!(
            error.message.contains("nothing to undo"),
            "the refusal says what there was nothing of: {error:?}"
        ),
        other => panic!("an undo with nothing to take back is refused: {other:?}"),
    }
}

/// Taking a step back changes the workspace's records, where the step was, and nothing outside
/// it: a member who may edit the workspace, who is not its owner, runs the window's Undo and Redo
/// through the broker unasked, as they run the edit the step was. Asked as an outside effect, an
/// editor's undo would wait for a yes nobody at the window is shown, and take nothing back. Running
/// unasked changes only that: whose step it takes back is still the caller's own, so the editor's
/// undo of another member's step is refused, and that step stands.
#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one flow: admitted unasked, then refused another member's step"
)]
fn an_editor_takes_a_step_back_through_the_published_undo_unasked() {
    use tilo_action_policy::{
        Admission, Context, Invocation, MemberAccess, Role, WorkspacePolicy, admit_invocation,
    };
    let (app, bundle) = shipped(&shipped_dir().join("scratchpad"));
    let (mut host, mut window, sent, inbox, route) = running_app("ada", &app, bundle);
    settle(&mut host, &mut window);
    let mut policy = WorkspacePolicy::new(route.cluster_id.to_string(), "ada");
    policy.add_member("bob", Role::Editor);
    let bob = MemberAccess::person(policy, "bob");
    for action in ["undo", "redo"] {
        let offered = published_undo(&sent, action).expect("the broker lists the window's Edit");
        let need = offered.contract.need();
        let node = tilo_actions::action_node(
            &bob.policy.node(),
            &app,
            &offered.resource_kind,
            &offered.address.resource,
            need.field.as_deref(),
            &offered.address.action,
        );
        let admitted = admit_invocation(
            &bob.authority(),
            bob.asker(true),
            Invocation {
                node: &node,
                kind: need.kind,
                privileged: need.privileged,
                attended: offered.contract.is_attended(),
                resource: None,
                ceiling: None,
            },
            &Context::at_secs(10),
        )
        .map(|(admission, _)| admission);
        assert_eq!(
            admitted,
            Ok(Admission::Runs),
            "an editor's {action} runs without asking: {offered:?}"
        );
    }

    // Ada types a key into the note: her step, which bob's undo does not take back.
    let field = node_with(
        window.root.as_ref().expect("the scratchpad is shown"),
        "placeholder",
        "Start writing",
    )
    .expect("the scratchpad's editor is shown")
    .key
    .clone();
    let rich = matches!(window.bound.get(&field), Some(patch::Value::Rich(_)));
    let target = window
        .root_target
        .clone()
        .expect("the level shows the note");
    window.send(&[key_edit(rich, Level::Root, &target, &field, 0, 0, "a", 'a')]);
    settle(&mut host, &mut window);
    inbox.borrow_mut().push_back(CollabEvent::Invocation {
        role: None,
        id: 93,
        invocation: InvocationId::new(),
        resource: EDIT_RESOURCE.to_owned(),
        action: "undo".to_owned(),
        argument: InvokeArgument::None.to_slot(),
        actor: tilo_actions::Actor::Member(tilolang_tilo::runtime::ids::MemberId::person("bob")),
        context: None,
    });
    settle(&mut host, &mut window);
    let answer = sent
        .borrow()
        .iter()
        .rev()
        .find_map(|request| match request {
            CollabRequest::UpdateInvocation { id: 93, update } => Some(update.clone()),
            _ => None,
        });
    match answer {
        Some(InvocationUpdate::Failed { error, .. }) => assert!(
            error.message.contains("nothing to undo"),
            "bob is told he has no step of his own to take back: {error:?}"
        ),
        other => panic!("bob's undo of ada's step is refused, not answered done: {other:?}"),
    }
    assert_eq!(
        undo_available(&sent, "undo"),
        Some(true),
        "ada's step stands, and her Undo still takes it back"
    );
}

/// Type one key at the start of the scratchpad's note in `window`, as its person.
fn type_a_key(host: &mut TilolangProcess, window: &mut Window) {
    let field = node_with(
        window.root.as_ref().expect("the scratchpad is shown"),
        "placeholder",
        "Start writing",
    )
    .expect("the scratchpad's editor is shown")
    .key
    .clone();
    let rich = matches!(window.bound.get(&field), Some(patch::Value::Rich(_)));
    let target = window
        .root_target
        .clone()
        .expect("the level shows the note");
    window.send(&[key_edit(rich, Level::Root, &target, &field, 0, 0, "a", 'a')]);
    settle(host, window);
}

/// Undo takes back the person's own steps, so it is offered as they can run it: in a note two
/// members share, a member who wrote nothing yet sees Undo and Redo unavailable however much the
/// other wrote, and Undo becomes available once they type themselves.
#[test]
fn another_members_steps_leave_undo_unavailable_until_the_person_types() {
    let (app, bundle) = shipped(&shipped_dir().join("scratchpad"));
    let bus = Rc::<Bus>::default();
    let route = RouteSpec::app(&app, uuid::Uuid::new_v4());
    let mut ada_host = TilolangProcess::new(wake());
    let (mut ada, ada_sent, _) = instance_on(
        &mut ada_host,
        spec(1, "ada", &route),
        bundle.clone(),
        &route,
        Rc::default(),
        &bus,
    );
    settle(&mut ada_host, &mut ada);
    type_a_key(&mut ada_host, &mut ada);
    assert_eq!(
        undo_available(&ada_sent, "undo"),
        Some(true),
        "ada's Undo takes back what she typed"
    );

    // Bob opens the note ada wrote in: none of its steps are his.
    let mut bob_host = TilolangProcess::new(wake());
    let (mut bob, bob_sent, _) = instance_on(
        &mut bob_host,
        spec(2, "bob", &route),
        bundle,
        &route,
        Rc::default(),
        &bus,
    );
    settle(&mut bob_host, &mut bob);
    assert_eq!(
        undo_available(&bob_sent, "undo"),
        Some(false),
        "bob has no step to take back, so his Undo is unavailable: {:?}",
        published_undo(&bob_sent, "undo")
    );
    assert_eq!(
        undo_available(&bob_sent, "redo"),
        Some(false),
        "and nothing for his Redo to bring back"
    );

    // Bob types: a step of his own, which his Undo now takes back.
    type_a_key(&mut bob_host, &mut bob);
    assert_eq!(
        undo_available(&bob_sent, "undo"),
        Some(true),
        "what bob typed is a step his Undo is offered for: {:?}",
        published_undo(&bob_sent, "undo")
    );
}
