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
        Some(InvocationUpdate::Succeeded { invocation, .. }) => {
            assert_eq!(invocation, served, "the call the broker served is answered");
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
