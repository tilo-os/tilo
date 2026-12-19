//! A plain press of Photos' destructive "Remove from library" waits for confirmation.
//! The system's Undo brings back exactly the photo the person chose.

use super::*;

use tilo_actions::remote::{InvokeArgument, InvokeRequest, application_provider, asked};
use tilo_actions::{Actor, InvocationId, InvocationUpdate};
use tilo_ui_model::host_chrome::edit::EDIT_RESOURCE;
use tilolang_tilo::runtime::ResourceRef;
use tilolang_tilo::runtime::ids::MemberId;

const PHOTOS: &str = "so.tilo.photos";

/// The library's pictures, by their resources.
fn photos(host: &TilolangProcess) -> Vec<ResourceRef> {
    let hosted = super::sole_hosted(&host);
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

/// Every removal the instance sent to the dispatch, including any accidental repeat.
fn removals(sent: &Sent) -> Vec<InvokeRequest> {
    press_asks::invokes(sent)
        .into_iter()
        .filter(|call| call.target.address.action == "remove")
        .collect()
}

/// Return the actual asked call to the instance as the dispatch does on approval, and
/// pass its result back to the waiting press.
fn confirm(
    host: &mut TilolangProcess,
    window: &mut Window,
    sent: &Sent,
    inbox: &Inbox,
    call: &InvokeRequest,
) {
    let invocation = call.invocation;
    let (workspace, _) = application_provider(&call.target.provider).expect("Photos' provider");
    let record = asked::RecordRef {
        workspace: workspace.to_owned(),
        record: format!("tilo.invocations/{}", invocation.0),
        device: None,
    };
    inbox.borrow_mut().push_back(CollabEvent::Invocation {
        role: None,
        id: 73,
        invocation,
        resource: call.target.address.resource.clone(),
        action: call.target.address.action.clone(),
        argument: call.argument.to_slot(),
        actor: Actor::Member(MemberId::person("ada")),
        context: Some(Box::new(tilo_actions::ActionContext {
            approval: Some(asked::Approval::new(record, None)),
            ..tilo_actions::ActionContext::default()
        })),
    });
    settle(host, window);
    let result = answered(sent, 73).expect("the confirmed removal answered");
    assert!(
        matches!(&result, InvocationUpdate::Succeeded { invocation: id, .. } if *id == invocation)
    );
    press_asks::ended(inbox, invocation, result);
    settle(host, window);
}

#[test]
fn a_press_of_photos_remove_waits_for_confirmation_and_the_system_undo_brings_the_picture_back() {
    let (app, bundle) = shipped(&shipped_dir().join("photos"));
    let (mut host, mut window, sent, inbox, route) = running_app("ada", &app, bundle);
    super::sole_hosted_mut(&mut host)
        .stage("a library")
        .unwrap_or_else(|why| panic!("{why}"));
    settle(&mut host, &mut window);

    // The library a capture stages holds four pictures; the person removes the first.
    let before = photos(&host);
    assert_eq!(before.len(), 4, "the staged library holds four pictures");
    let gone = before[0].clone();
    let address = super::sole_hosted(&host)
        .published()
        .iter()
        .find(|action| action.address.action == "remove")
        .map(|action| action.address.clone())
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
        resource: address.resource.clone(),
        action: address.action.clone(),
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

    assert_eq!(photos(&host), before, "the press alone removes nothing");
    assert!(!answered(&sent, 71).is_some_and(|update| update.is_terminal()));
    let calls = removals(&sent);
    let [call] = calls.as_slice() else {
        panic!("one removal must ask exactly once");
    };
    assert!(call.asks);
    assert_eq!(call.on_behalf_of, Some(removed));
    let workspace = route.cluster_id.to_string();
    assert_eq!(
        application_provider(&call.target.provider),
        Some((workspace.as_str(), PHOTOS))
    );
    assert_eq!(call.target.address, address);
    let InvokeArgument::Json(args) = &call.argument else {
        panic!("the call names a picture")
    };
    assert_eq!(args["p"]["id"], gone.id_string());
    assert_eq!(args["p"]["kind"], picture["kind"]);
    assert_eq!(args["p"]["app"], PHOTOS);
    confirm(&mut host, &mut window, &sent, &inbox, call);
    assert_eq!(removals(&sent).len(), 1, "no second dispatch");
    assert!(
        matches!(
            answered(&sent, 71),
            Some(InvocationUpdate::Succeeded { invocation, .. }) if invocation == removed
        ),
        "the person's press ran: {:?}",
        answered(&sent, 71)
    );
    let after = photos(&host);
    assert_eq!(after.len(), 3, "the picture is gone");
    assert!(!after.contains(&gone), "the one she removed");
    assert_eq!(after, before[1..], "every other photo remains in order");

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
            Some(InvocationUpdate::Succeeded { invocation, .. }) if invocation == served
        ),
        "the system's undo ran: {:?}",
        answered(&sent, 72)
    );
    let back = photos(&host);
    assert_eq!(back.len(), 4, "the picture is back");
    assert!(back.contains(&gone), "the one she removed");
    assert_eq!(back, before, "Undo restored the same library");
}
