//! Photos' "Remove from library" is a destructive action Undo takes back: a person's press runs
//! it at once with nobody asked, and the system's Undo brings the picture back.

use super::*;

use tilo_actions::remote::InvokeArgument;
use tilo_actions::{Actor, InvocationId, InvocationUpdate};
use tilo_ui_model::host_chrome::edit::EDIT_RESOURCE;
use tilolang_tilo::runtime::ResourceRef;
use tilolang_tilo::runtime::ids::MemberId;

const PHOTOS: &str = "so.tilo.photos";

/// The library's pictures, by their resources.
fn photos(host: &TilolangProcess) -> Vec<ResourceRef> {
    let hosted = host.instances().next().expect("the instance runs");
    let instance = hosted.instance();
    let host = instance.host().expect("the instance's store");
    let root = host.root_of(PHOTOS).expect("the app's root");
    match host
        .runtime()
        .read(&root, "photos")
        .expect("the library reads")
    {
        Value::List(items) => items
            .into_iter()
            .map(|item| match item {
                Value::Ref(photo) => (*photo.target).clone(),
                other => panic!("a photo is a resource: {other:?}"),
            })
            .collect(),
        other => panic!("the library's photos are a list: {other:?}"),
    }
}

/// The call `sent` carries on behalf of `invocation`: the one the press hands back to the
/// dispatch when it waits for the person's yes.
fn asking(sent: &Sent, invocation: InvocationId) -> Option<tilo_actions::remote::InvokeRequest> {
    sent.borrow().iter().find_map(|request| match request {
        CollabRequest::RemoteAction {
            message: tilo_actions::remote::RemoteActionMessage::Invoke(invoke),
            ..
        } if invoke.on_behalf_of == Some(invocation) => Some(invoke.clone()),
        _ => None,
    })
}

/// The update `sent` says `id` ended as, when it did.
fn answered(sent: &Sent, id: u64) -> Option<InvocationUpdate> {
    sent.borrow().iter().find_map(|request| match request {
        CollabRequest::UpdateInvocation { id: ended, update } if *ended == id => {
            Some(update.clone())
        }
        _ => None,
    })
}

#[test]
fn a_press_of_photos_remove_acts_at_once_and_the_system_undo_brings_the_picture_back() {
    let (app, bundle) = shipped(&shipped_dir().join("photos"));
    let (mut host, mut window, sent, inbox, _route) = running_app("ada", &app, bundle);
    host.instances_mut()
        .next()
        .expect("the instance runs")
        .stage("a library")
        .unwrap_or_else(|why| panic!("{why}"));
    settle(&mut host, &mut window);

    // The library a capture stages holds four pictures; the person removes the first.
    let before = photos(&host);
    assert_eq!(before.len(), 4, "the staged library holds four pictures");
    let gone = before[0].clone();
    let (resource, action) = host
        .instances()
        .next()
        .expect("the instance runs")
        .published()
        .iter()
        .find(|action| action.address.action == "remove")
        .map(|action| {
            (
                action.address.resource.clone(),
                action.address.action.clone(),
            )
        })
        .expect("the app publishes `remove`");
    let removed = InvocationId::new();
    // The picture as the catalogue names it: its app, kind, id and label.
    let picture = serde_json::json!({
        "app": PHOTOS,
        "kind": format!("tl.{PHOTOS}.Photo"),
        "id": gone.id_string(),
        "label": "",
    });
    inbox.borrow_mut().push_back(CollabEvent::Invocation {
        role: None,
        id: 71,
        invocation: removed,
        resource,
        action,
        argument: Some(format!(
            "{}{}",
            tilo_actions::ARGUMENTS_JSON_PREFIX,
            serde_json::json!({ "p": picture })
        )),
        actor: Actor::Member(MemberId::person("ada")),
        context: Some(Box::new(tilo_actions::ActionContext {
            pressed: true,
            ..tilo_actions::ActionContext::default()
        })),
    });
    settle(&mut host, &mut window);

    // Undo takes the removal back, so nobody is asked: the press runs at once and the picture is
    // gone.
    assert!(
        asking(&sent, removed).is_none(),
        "the destructive press asks nobody"
    );
    assert!(
        matches!(
            answered(&sent, 71),
            Some(InvocationUpdate::Succeeded { .. })
        ),
        "the person's press ran: {:?}",
        answered(&sent, 71)
    );
    let after = photos(&host);
    assert_eq!(after.len(), 3, "the picture is gone");
    assert!(!after.contains(&gone), "the one she removed");

    // The system's Undo, called as the person on the window's Edit surface, brings it back.
    let served = InvocationId::new();
    inbox.borrow_mut().push_back(CollabEvent::Invocation {
        role: None,
        id: 72,
        invocation: served,
        resource: EDIT_RESOURCE.to_owned(),
        action: "undo".to_owned(),
        argument: InvokeArgument::None.to_slot(),
        actor: Actor::Member(MemberId::person("ada")),
        context: None,
    });
    settle(&mut host, &mut window);
    assert!(
        matches!(
            answered(&sent, 72),
            Some(InvocationUpdate::Succeeded { .. })
        ),
        "the system's undo ran: {:?}",
        answered(&sent, 72)
    );
    let back = photos(&host);
    assert_eq!(back.len(), 4, "the picture is back");
    assert!(back.contains(&gone), "the one she removed");
}
